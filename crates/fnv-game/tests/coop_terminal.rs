//! A co-op guest's choice in a terminal (`fnv_game::coop_terminal`): the host runs the item's
//! result script in its own world after its own checks, and what the script does to its user
//! stays with the guest. A synthetic plugin built in memory: a terminal whose item unlocks a
//! door, takes a pass from the user and gives it a note and experience, and a sub menu whose
//! item unlocks another door. No game data.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_party::{Refusal, Request};
use fnv_game::coop_terminal::TerminalPick;
use fnv_game::game::{Game, GameConfig};
use fnv_game::terminal::{self, Access};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;

const CELL: u32 = 0x200;
const PASS: u32 = 0x301;
const NOTE: u32 = 0x302;
const WORD: u32 = 0x303;
const DOOR: u32 = 0x400;
const TERM: u32 = 0x910;
const SUB: u32 = 0x911;
const OTHER: u32 = 0x912;
const R_TERM: u32 = 0xB00;
const R_DOOR: u32 = 0xB01;
const R_DOOR2: u32 = 0xB02;
const PLAYER: u32 = 0x14;

const REMOVE_ITEM: u16 = 0x1052;
const UNLOCK: u16 = 0x1073;
const REWARD_XP: u16 = 0x1177;
const ADD_NOTE: u16 = 0x117C;

fn u32b(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

/// `<slot>.<call>`.
fn on(slot: u16, call: Vec<u8>) -> Vec<u8> {
    [le16(0x1C), le16(slot), call].concat()
}

/// A condition `function(form) >= 1` run on the target (the player).
fn player_has(function: u16, form: u32) -> Subrecord {
    let mut d = vec![0x60u8, 0, 0, 0];
    d.extend(1f32.to_le_bytes());
    d.extend(function.to_le_bytes());
    d.extend([0, 0]);
    d.extend(form.to_le_bytes());
    d.extend([0u8; 4]);
    d.extend(1u32.to_le_bytes());
    d.extend([0u8; 4]);
    sub(b"CTDA", d)
}

fn placed(fid: u32, edid: &str, base: u32) -> Vec<u8> {
    record(b"REFR", 0, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", u32b(base)), sub(b"DATA", vec![0; 24])])
}

fn plugin_bytes() -> Vec<u8> {
    let take = [le16(2), vec![b'r'], le16(3), vec![b'n'], 1i32.to_le_bytes().to_vec()].concat();
    let open = [
        on(2, st(UNLOCK, &le16(0))),
        on(1, st(REMOVE_ITEM, &take)),
        st(ADD_NOTE, &[le16(1), vec![b'r'], le16(4)].concat()),
        st(REWARD_XP, &[le16(1), vec![b'n'], 50i32.to_le_bytes().to_vec()].concat()),
    ]
    .concat();
    let open2 = on(1, st(UNLOCK, &le16(0)));
    // Item 0: needs a pass. Item 1: the sub menu, no script. Item 2: needs a note.
    let main = [
        vec![sub(b"EDID", z("TestTerminal")), sub(b"DNAM", vec![1, 0, 0, 0]), sub(b"PNAM", u32b(WORD))],
        vec![sub(b"ITXT", z("Open the door")), sub(b"RNAM", z("Done.")), sub(b"ANAM", vec![0])],
        unit(0, &open, &[], &[PLAYER, R_DOOR, PASS, NOTE]),
        vec![player_has(47, PASS)],
        vec![sub(b"ITXT", z("More")), sub(b"RNAM", z("")), sub(b"ANAM", vec![0]), sub(b"TNAM", u32b(SUB))],
        unit(0, &[], &[], &[]),
        vec![sub(b"ITXT", z("As the note says")), sub(b"RNAM", z("")), sub(b"ANAM", vec![0])],
        unit(0, &open2, &[], &[R_DOOR2]),
        vec![player_has(382, NOTE)],
    ]
    .concat();
    let menu = |edid: &str| {
        [
            vec![sub(b"EDID", z(edid)), sub(b"DNAM", vec![1, 0, 0, 0]), sub(b"ITXT", z("Open the back door")), sub(b"RNAM", z("")), sub(b"ANAM", vec![0])],
            unit(0, &open2, &[], &[R_DOOR2]),
        ]
        .concat()
    };
    let terms = [record(b"TERM", 0, TERM, &main), record(b"TERM", 0, SUB, &menu("TestSub")), record(b"TERM", 0, OTHER, &menu("TestOther"))].concat();
    let notes = [record(b"NOTE", 0, NOTE, &[sub(b"EDID", z("TestNote"))]), record(b"NOTE", 0, WORD, &[sub(b"EDID", z("TestWord"))])].concat();
    let refs = [placed(R_TERM, "TestTerminalRef", TERM), placed(R_DOOR, "TestDoorRef", DOOR), placed(R_DOOR2, "TestDoor2Ref", DOOR)].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"MISC", &record(b"MISC", 0, PASS, &[sub(b"EDID", z("TestPass"))])),
        top(b"NOTE", &notes),
        top(b"DOOR", &record(b"DOOR", 0, DOOR, &[sub(b"EDID", z("TestDoor"))])),
        top(b"TERM", &terms),
        top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))])),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &cells))),
    ]
    .concat()
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopTerminal.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let schema = Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap();
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let table = FunctionTable::load(&p).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Fixture { data, forms, refs }
}

/// A game with both doors locked and the terminal hacked, and guest 1 standing `x` units
/// from the terminal.
fn game(f: &Fixture, x: f32) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = Game::new(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    for door in [R_DOOR, R_DOOR2] {
        g.world.lock(FormId(door), Some(50)).unwrap();
    }
    g.terminals.access.insert(FormId(R_TERM), Access::Hacked);
    let (space, mut pos) = g.space_pos(FormId(R_TERM)).expect("the terminal is placed");
    pos[0] += x;
    g.party.spots.insert(1, (space, pos));
    g
}

fn locked(g: &Game, door: u32) -> bool {
    g.world.lock_of(FormId(door)).is_some_and(|l| l.locked)
}

fn pick(menu: u32, item: usize) -> TerminalPick {
    TerminalPick { reference: FormId(R_TERM), menu: FormId(menu), item, password: false }
}

fn with_pass() -> BTreeMap<FormId, i32> {
    BTreeMap::from([(FormId(PASS), 1)])
}

#[test]
fn the_host_runs_the_items_script_and_leaves_its_own_player_alone() {
    let f = fixture();
    let mut g = game(&f, 100.0);
    g.world.add_item(FormId::PLAYER_REF, FormId(PASS), 3).unwrap();
    let xp = g.player.xp;
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 0)), Ok(()));
    assert!(!locked(&g, R_DOOR), "the door is unlocked in the host's world");
    assert!(locked(&g, R_DOOR2));
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, FormId(PASS)).unwrap(), 3, "the guest's pass was taken, not the host's");
    assert!(!g.player.notes.contains(&FormId(NOTE)), "the note is the guest's");
    assert_eq!(g.player.xp, xp, "so is the experience");
    assert!(g.party.acting.is_none() && g.party.acting_at.is_none() && g.party.terminal_unit.is_none());
    // The host's own choice still does all of it.
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 0).unwrap();
    assert!(g.player.notes.contains(&FormId(NOTE)) && g.player.xp > xp);
    assert!(g.party.out.is_empty(), "a host tells nobody");
}

#[test]
fn an_item_that_is_not_there_or_not_listed_is_refused() {
    let f = fixture();
    let mut g = game(&f, 100.0);
    let no = Err(Refusal::NotAvailable);
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 3)), no, "no such item");
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, usize::MAX)), no);
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 1)), no, "an item without a script");
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(OTHER, 0)), no, "a menu this terminal does not lead to");
    let door = TerminalPick { reference: FormId(R_DOOR), ..pick(TERM, 0) };
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), door), no, "not a terminal");
    // The host's own pass does not list the item for a guest without one.
    g.world.add_item(FormId::PLAYER_REF, FormId(PASS), 1).unwrap();
    assert_eq!(g.coop_terminal_choose(1, None, &BTreeMap::new(), pick(TERM, 0)), no, "its condition does not hold for the guest");
    assert!(locked(&g, R_DOOR) && locked(&g, R_DOOR2));
}

#[test]
fn a_far_guest_or_a_locked_terminal_is_refused() {
    let f = fixture();
    let mut g = game(&f, 5000.0);
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 0)), Err(Refusal::OutOfReach));
    assert_eq!(g.coop_terminal_choose(2, None, &with_pass(), pick(TERM, 0)), Err(Refusal::NoPlace), "a guest nobody has a place for");
    let mut g = game(&f, 100.0);
    g.terminals.access.clear();
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 0)), Err(Refusal::NotAvailable), "not hacked");
    assert!(locked(&g, R_DOOR));
    let told = TerminalPick { password: true, ..pick(TERM, 0) };
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), told), Ok(()), "the guest holds its password note");
    assert!(!locked(&g, R_DOOR));
}

#[test]
fn a_sub_menus_item_and_one_listed_by_the_guests_note_run() {
    let f = fixture();
    let none = BTreeMap::new();
    let mut g = game(&f, 100.0);
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(SUB, 0)), Ok(()));
    assert!(!locked(&g, R_DOOR2) && locked(&g, R_DOOR));
    let mut g = game(&f, 100.0);
    assert_eq!(terminal::items(&mut g, FormId(R_TERM), FormId(TERM)), vec![1], "not listed for the host, who lacks the note");
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(TERM, 2)), Ok(()));
    assert!(!locked(&g, R_DOOR2));
}

#[test]
fn a_guest_tells_the_host_what_it_carried_before_the_script_ran() {
    let f = fixture();
    let mut g = game(&f, 100.0);
    g.coop_guest = true;
    g.world.add_item(FormId::PLAYER_REF, FormId(PASS), 1).unwrap();
    g.party.out.clear();
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 0).unwrap();
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, FormId(PASS)).unwrap(), 0, "its own run took the pass");
    assert!(g.player.notes.contains(&FormId(NOTE)));
    let [Request::Terminal { pick: p, items, .. }] = g.party.out.as_slice() else { panic!("{:?}", g.party.out) };
    assert_eq!(*p, pick(TERM, 0));
    assert!(items.contains(&(FormId(PASS), 1)), "{items:?}");
    // An item without a script tells nothing.
    g.party.out.clear();
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 1).unwrap();
    assert!(g.party.out.is_empty());
}
