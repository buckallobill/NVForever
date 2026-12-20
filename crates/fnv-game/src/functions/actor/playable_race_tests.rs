use crate::common::*;
use crate::cond::{Cmp, Condition, Operand, RunOn};
use crate::functions::Ctx;
use crate::game::{Game, GameConfig};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::vm::{Value, XVal};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, World};
use std::path::Path;

const PLAYABLE_RACE: FormId = FormId(0x800);
const OTHER_RACE: FormId = FormId(0x801);
const CELL: u32 = 0x900;
const NPC: u32 = 0x810;
const UNPLAYABLE_NPC: u32 = 0x811;
const MISSING_RACE_NPC: u32 = 0x812;
const LEVELED_NPC: u32 = 0x820;
const LEVELED_CREATURE: u32 = 0x821;
const CREATURE: u32 = 0x830;
const CONTAINER: u32 = 0x831;
const ACTIVATOR: u32 = 0x832;

fn race(id: FormId, flags: u32) -> Vec<u8> {
    let data = [vec![0; 16], [1.0_f32.to_le_bytes(); 4].concat(), flags.to_le_bytes().to_vec()].concat();
    record(b"RACE", 0, id.0, &[sub(b"DATA", data)])
}

fn npc(id: u32, race: FormId) -> Vec<u8> {
    record(b"NPC_", 0, id, &[sub(b"RNAM", race.0.to_le_bytes().to_vec())])
}

fn placed(sig: &[u8; 4], id: u32, base: u32) -> Vec<u8> {
    record(sig, 0, id, &[sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])])
}

fn list(sig: &[u8; 4], id: u32, entry: u32) -> Vec<u8> {
    record(sig, 0, id, &[sub(b"LVLO", u32s(&[1, entry, 1]))])
}

fn assert_playable(g: &mut Game, receiver: Option<FormId>, expected: f64) {
    let ctx = Ctx {
        unit: "playable race".into(),
        opcode: 0x10FE,
        on: receiver,
        self_ref: None,
        action_ref: None,
        quest: None,
        inst: None,
        in_condition: false,
    };
    assert_eq!(g.call_function(&ctx, &[]), Value::Num(expected), "{receiver:?}");
    for value in [0.0, 1.0] {
        let condition = Condition {
            cmp: Cmp::Eq,
            or: false,
            run_on: RunOn::Subject,
            function: 254,
            params: Vec::new(),
            rhs: Operand::Value(value),
        };
        assert_eq!(g.conditions_pass(&[condition], receiver, None, "playable race"), expected == value, "{receiver:?}");
    }
}

#[test]
fn script_and_condition_use_the_resolved_npcs_effective_race() {
    let refs = [
        placed(b"ACHR", 0x901, NPC),
        placed(b"ACHR", 0x902, LEVELED_NPC),
        placed(b"ACHR", 0x903, UNPLAYABLE_NPC),
        placed(b"ACHR", 0x904, MISSING_RACE_NPC),
        placed(b"ACRE", 0x905, CREATURE),
        placed(b"ACRE", 0x906, LEVELED_CREATURE),
        placed(b"REFR", 0x907, CONTAINER),
        placed(b"REFR", 0x908, ACTIVATOR),
    ].concat();
    let cells = [record(b"CELL", 0, CELL, &[]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    let npcs = [
        npc(FormId::PLAYER_BASE.0, OTHER_RACE),
        npc(NPC, PLAYABLE_RACE),
        npc(UNPLAYABLE_NPC, OTHER_RACE),
        npc(MISSING_RACE_NPC, FormId(0x8FF)),
    ].concat();
    let bytes = [
        tes4(),
        top(b"RACE", &[race(PLAYABLE_RACE, 1), race(OTHER_RACE, 4)].concat()),
        top(b"NPC_", &npcs),
        top(b"CREA", &record(b"CREA", 0, CREATURE, &[])),
        top(b"LVLN", &list(b"LVLN", LEVELED_NPC, NPC)),
        top(b"LVLC", &list(b"LVLC", LEVELED_CREATURE, CREATURE)),
        top(b"CONT", &record(b"CONT", 0, CONTAINER, &[])),
        top(b"ACTI", &record(b"ACTI", 0, ACTIVATOR, &[])),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ].concat();
    let plugins = [Plugin::parse(&bytes, "RaceFlags.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let path = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/script/functions.json"));
    let catalogue = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(path).unwrap(), &catalogue, &refs);
    let mut g = Game::new(&data, World::new(&forms, &refs, Default::default()), GameConfig { strict: true, ..Default::default() });
    let player = Some(FormId::PLAYER_REF);
    assert_playable(&mut g, player, 0.0);
    g.player.race = Some(PLAYABLE_RACE);
    assert_playable(&mut g, player, 1.0);
    assert_eq!(
        g.run_query("Begin Function {}\nSetFunctionValue (Player.GetIsPlayableRace)\nEnd\n", Default::default()).unwrap(),
        XVal::Num(1.0)
    );

    for npc in [0x901, 0x902] {
        assert_playable(&mut g, Some(FormId(npc)), 1.0);
    }
    for non_playable in [0x903, 0x904, 0x905, 0x906, 0x907, 0x908, 0, 0xFFF] {
        assert_playable(&mut g, Some(FormId(non_playable)), 0.0);
    }
    assert_playable(&mut g, None, 0.0);
}
