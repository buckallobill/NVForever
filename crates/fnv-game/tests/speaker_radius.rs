//! A speaker that counts the player into a radius with `GetDistance` (#8275, the shape of
//! Dead Money's collar speakers; script and records made up): in at the radius, out past
//! it, with no band between, in three dimensions and from the reference's own position.
//! The edges are those measured in the original (docs/spec-notes/radio.md §12).

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::game::{Game, GameConfig};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const SCRIPT: u32 = 0x900;
const RADIO: u32 = 0x901;
const SPEAKER: u32 = 0x902;
const RADIO_REF: u32 = 0x903;
const SPEAKER_REF: u32 = 0x904;
/// Where the radio stands (on the floor) and the speaker hangs.
const RADIO_AT: [f32; 3] = [1000.0, -300.0, 16.0];
const SPEAKER_AT: [f32; 3] = [-4000.0, 700.0, 220.0];

fn plugin_bytes() -> Vec<u8> {
    let source = "scn TestSpeakerScript
short near\nfloat reach\nstring_var unused\nbegin GameMode\nif GetIsID TestRadio\nset reach to 512\nelse\nset reach to 768\nendif\nif GetDistance player <= reach\nset near to 1\nelse\nset near to 0\nendif\nend\n";
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), &[], &[]);
    subs.push(sub(b"SCTX", source.as_bytes().to_vec()));
    let scpt = record(b"SCPT", 0, SCRIPT, &[vec![sub(b"EDID", z("TestSpeakerScript"))], subs].concat());
    let acti = |id: u32, edid: &str| record(b"ACTI", 0, id, &[sub(b"EDID", z(edid)), sub(b"SCRI", SCRIPT.to_le_bytes().to_vec())]);
    let refr = |id: u32, base: u32, at: [f32; 3]| {
        let data = [at[0], at[1], at[2], 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        record(b"REFR", 0, id, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
    };
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let refs = [refr(RADIO_REF, RADIO, RADIO_AT), refr(SPEAKER_REF, SPEAKER, SPEAKER_AT)].concat();
    let children = group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs));
    [
        tes4(),
        top(b"SCPT", &scpt),
        top(b"ACTI", &[acti(RADIO, "TestRadio"), acti(SPEAKER, "TestSpeaker")].concat()),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat()
}

#[test]
fn a_speaker_hears_the_player_at_its_radius_and_not_past_it() {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "Speaker.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g: Game = fnv_extender::new_game(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.player_entered(Some(FormId(CELL)));

    let mut near = |r: u32, from: [f32; 3], by: [f32; 3]| {
        let s = g.world.get(FormId::PLAYER_REF).unwrap();
        s.cell = Some(FormId(CELL));
        s.pos = [from[0] + by[0], from[1] + by[1], from[2] + by[2]];
        g.tick();
        g.ref_var_named(FormId(r), "near").unwrap() == 1.0
    };
    // Walking in along x and out again: the same edge both ways.
    for (x, inside) in [(516.0, false), (508.0, true), (512.0, true), (520.0, false)] {
        assert_eq!(near(RADIO_REF, RADIO_AT, [x, 0.0, 0.0]), inside, "radio at {x}");
    }
    for (x, inside) in [(772.9, false), (764.9, true), (768.9, false)] {
        assert_eq!(near(SPEAKER_REF, SPEAKER_AT, [x, 0.0, 0.0]), inside, "speaker at {x}");
    }
    // Height counts: 400 off, 300 or 400 above and below.
    for (z, inside) in [(300.0, true), (-300.0, true), (400.0, false), (-400.0, false)] {
        assert_eq!(near(RADIO_REF, RADIO_AT, [400.0, 0.0, z]), inside, "radio at 400, {z} up");
    }
}
