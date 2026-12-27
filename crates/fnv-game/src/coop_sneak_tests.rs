//! #8176: the host says what its actors know of each guest's stand-in, and a guest's sneak
//! word and sneak attacks read the host's word, not its own actors (whose AI is off).

use crate::awareness::{State, Target};
use crate::common::*;
use crate::coop_sneak::SneakSeen;
use crate::detection::{Band, Detection};
use crate::game::{Game, GameConfig};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const NPC_BASE: u32 = 0x100;
const FIGHTER: u32 = 0x101;
const SEARCHER: u32 = 0x102;
const WATCHER: u32 = 0x103;
const CELL: u32 = 0x400;
/// A guest's stand-in on the host: a created actor (`Game::coop_actors`).
const STAND_IN: FormId = FormId(0xFF00_0800);

fn game_fixture() -> (GameData, FormStore, RefTable) {
    let npc = record(b"NPC_", 0, NPC_BASE, &[sub(b"EDID", z("Fiend"))]);
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell")), sub(b"DATA", vec![1])]);
    let achr = |r: u32, edid: &str| record(b"ACHR", 0, r, &[sub(b"EDID", z(edid)), sub(b"NAME", u32s(&[NPC_BASE])), sub(b"DATA", vec![0; 24])]);
    let refs = [achr(FIGHTER, "FighterRef"), achr(SEARCHER, "SearcherRef"), achr(WATCHER, "WatcherRef")].concat();
    let bytes = [
        tes4(),
        top(b"NPC_", &[record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]), npc].concat()),
        top(b"CELL", &[cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &refs))].concat()),
    ]
    .concat();
    let plugins = vec![Plugin::parse(&bytes, "CoopSneak.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    (data, forms, refs)
}

fn detected(value: f64) -> (Detection, f64) {
    (Detection { value, band: Band::Detected, clear: true, ..Default::default() }, 0.0)
}

fn target(value: f64) -> Target {
    Target { band: Band::Detected, value, at: [0.0; 3], detected: Some(0.0), hidden_since: None }
}

/// `actor` in `state` with `who` on its target list.
fn aware_of(g: &mut Game, actor: u32, state: State, who: FormId) {
    let a = g.awareness.actors.entry(FormId(actor)).or_default();
    a.state = state;
    a.targets.insert(who, target(80.0));
}

#[test]
fn the_host_says_who_fights_searches_for_and_sees_a_guests_stand_in() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    g.coop_actors.insert(STAND_IN, "Guest".into());
    assert_eq!(g.sneak_seen(STAND_IN), SneakSeen::default(), "no one knows of it yet");

    aware_of(&mut g, FIGHTER, State::Combat, STAND_IN);
    aware_of(&mut g, SEARCHER, State::Alert, STAND_IN);
    g.detection.pairs.insert((FormId(FIGHTER), STAND_IN), detected(90.0));
    g.detection.pairs.insert((FormId(WATCHER), STAND_IN), detected(60.0));
    // The host's own player and the stand-in itself are not "the world's actors".
    g.detection.pairs.insert((FormId::PLAYER_REF, STAND_IN), detected(99.0));
    let seen = g.sneak_seen(STAND_IN);
    assert_eq!(seen.fighting, Some(FormId(FIGHTER)));
    assert_eq!(seen.searching, Some(FormId(SEARCHER)));
    assert_eq!(seen.detected_by, vec![FormId(FIGHTER), FormId(WATCHER)]);
    // None of it is about the host's own player.
    assert_eq!(g.sneak_seen(FormId::PLAYER_REF), SneakSeen::default());
    assert!(!g.fights_player(FormId(FIGHTER)));

    // One searching for a stand-in it detects cloaked is no caution (#9881), as for the
    // host's own player.
    let (cloaked, at) = detected(50.0);
    g.detection.pairs.insert((FormId(SEARCHER), STAND_IN), (Detection { cloaked: true, ..cloaked }, at));
    let seen = g.sneak_seen(STAND_IN);
    assert_eq!((seen.searching, seen.detected_by.contains(&FormId(SEARCHER))), (None, true));

    // A fighter whose AI is off takes no part.
    g.extra.entry(FormId(FIGHTER)).or_default().ai_off = true;
    assert_eq!(g.sneak_seen(STAND_IN).fighting, None);
}

#[test]
fn a_guest_reads_the_hosts_word_for_its_sneak_and_its_sneak_attacks() {
    let (data, forms, refs) = game_fixture();
    let world = World::new(&forms, &refs, SimConfig::default());
    let mut g = Game::new(&data, world, GameConfig { strict: true, ..GameConfig::default() });
    let (fighter, watcher) = (FormId(FIGHTER), FormId(WATCHER));

    // Single player: its own measure, unchanged.
    g.detection.pairs.insert((watcher, FormId::PLAYER_REF), detected(70.0));
    assert_eq!(g.player_sneak_seen(), SneakSeen { detected_by: vec![watcher], ..SneakSeen::default() });
    assert!(g.sees_player_for_sneak_attack(watcher));
    assert!(!g.sees_player_for_sneak_attack(fighter));
    g.detection.pairs.clear();

    // A guest: its own actors measure nothing (their AI is off), so it goes by the host.
    g.coop_guest = true;
    g.coop_sneak = Some(SneakSeen { fighting: Some(fighter), searching: None, detected_by: vec![watcher] });
    let seen = g.player_sneak_seen();
    assert_eq!((seen.fighting, seen.detected_by.clone()), (Some(fighter), vec![watcher]));
    // A foe fighting the guest sees it, whatever its band: no sneak attack on it (#8176).
    assert!(g.sees_player_for_sneak_attack(fighter));
    assert!(g.sees_player_for_sneak_attack(watcher));
    assert!(!g.sees_player_for_sneak_attack(FormId(SEARCHER)), "the host says this one does not see it");

    // The host's word says hidden: sneak attacks again.
    g.coop_sneak = Some(SneakSeen::default());
    assert_eq!(g.player_sneak_seen(), SneakSeen::default());
    assert!(!g.sees_player_for_sneak_attack(fighter));

    // Nothing heard from the host: each actor hostile to the players counts as searching
    // and seeing; the others as before.
    g.coop_sneak = None;
    g.coop_hostile.insert(fighter);
    let seen = g.player_sneak_seen();
    assert_eq!((seen.fighting, seen.searching, seen.detected_by.clone()), (None, Some(fighter), vec![fighter]));
    assert!(g.sees_player_for_sneak_attack(fighter));
    assert!(!g.sees_player_for_sneak_attack(watcher));
    g.coop_hostile.clear();
    assert_eq!(g.player_sneak_seen(), SneakSeen::default());
}
