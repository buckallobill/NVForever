//! A co-op guest's choice in a terminal (`fnv_game::coop_terminal`): the host runs the item's
//! result script in its own world after its own checks, and what the script does to its user
//! stays with the guest. A synthetic plugin built in memory: a terminal whose item unlocks a
//! door, takes a pass from the user and gives it a note and experience, and a sub menu whose
//! items unlock another door and set a quest stage that pays, gives an item and ends the quest.
//! Who is paid what, and how often, is checked on both sides. No game data.

use crate::common;

use common::*;
use fnv_esm::raw::Subrecord;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_party::{Refusal, Request, Traits};
use fnv_game::coop_rewards::{QuestReward, AFTER, CHOICE_KEPT, SCRIPT_XP};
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
const CAPS: u32 = 0xF;
const GIFT: u32 = 0x304;
const QUEST: u32 = 0x920;
const REP: u32 = 0x930;

const ADD_ITEM: u16 = 0x1002;
const SET_STAGE: u16 = 0x1039;
const ADD_REPUTATION: u16 = 0x1239;
const REMOVE_ITEM: u16 = 0x1052;
const UNLOCK: u16 = 0x1073;
const REWARD_XP: u16 = 0x1177;
const REWARD_KARMA: u16 = 0x1204;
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
    // Unqualified ResetXP acts on the user even with a terminal as self.
    let open2 = [st(0x126D, &le16(0)), on(1, st(UNLOCK, &le16(0)))].concat();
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
    let int = |n: i32| [vec![b'n'], n.to_le_bytes().to_vec()].concat();
    let give = |slot: u16, n: i32| on(1, st(ADD_ITEM, &[le16(2), vec![b'r'], le16(slot), int(n)].concat()));
    // Stage 10 pays 40 XP and 25 caps, gives an item, karma and fame, and completes the quest.
    let pay = [
        st(REWARD_XP, &[le16(1), int(40)].concat()),
        give(2, 25),
        give(3, 1),
        st(REWARD_KARMA, &[le16(1), int(15)].concat()),
        st(ADD_REPUTATION, &[le16(3), vec![b'r'], le16(4), int(1), int(3)].concat()),
    ]
    .concat();
    let quest = [
        vec![sub(b"EDID", z("TestPayQuest")), sub(b"DATA", vec![0; 8]), sub(b"INDX", 10i16.to_le_bytes().to_vec()), sub(b"QSDT", vec![1])],
        unit(0, &pay, &[], &[PLAYER, CAPS, GIFT, REP]),
    ]
    .concat();
    let set_stage = st(SET_STAGE, &[le16(2), vec![b'r'], le16(1), int(10)].concat());
    let story = [vec![sub(b"ITXT", z("Go on")), sub(b"RNAM", z("")), sub(b"ANAM", vec![0])], unit(0, &set_stage, &[], &[QUEST])].concat();
    let menu = |edid: &str| {
        [
            vec![sub(b"EDID", z(edid)), sub(b"DNAM", vec![1, 0, 0, 0]), sub(b"ITXT", z("Open the back door")), sub(b"RNAM", z("")), sub(b"ANAM", vec![0])],
            unit(0, &open2, &[], &[R_DOOR2]),
        ]
        .concat()
    };
    let terms = [record(b"TERM", 0, TERM, &main), record(b"TERM", 0, SUB, &[menu("TestSub"), story].concat()), record(b"TERM", 0, OTHER, &menu("TestOther"))].concat();
    let notes = [record(b"NOTE", 0, NOTE, &[sub(b"EDID", z("TestNote"))]), record(b"NOTE", 0, WORD, &[sub(b"EDID", z("TestWord"))])].concat();
    // Another source makes the gift ordinary loot, not a quest unique.
    let refs = [placed(R_TERM, "TestTerminalRef", TERM), placed(R_DOOR, "TestDoorRef", DOOR), placed(R_DOOR2, "TestDoor2Ref", DOOR), placed(0xB03, "LooseGift", GIFT)].concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"MISC", &[(CAPS, "Caps001"), (PASS, "TestPass"), (GIFT, "TestGift")].map(|(id, edid)| record(b"MISC", 0, id, &[sub(b"EDID", z(edid))])).concat()),
        top(b"REPU", &record(b"REPU", 0, REP, &[sub(b"EDID", z("TestRep")), sub(b"DATA", 20f32.to_le_bytes().to_vec())])),
        top(b"NOTE", &notes),
        top(b"CONT", &record(b"CONT", 0, 0x401, &[sub(b"EDID", z("TestLocker")), sub(b"DATA", vec![0; 5])])),
        top(b"DOOR", &record(b"DOOR", 0, DOOR, &[sub(b"EDID", z("TestDoor"))])),
        top(b"TERM", &terms),
        top(b"QUST", &record(b"QUST", 0, QUEST, &quest)),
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
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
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
fn an_implicit_xp_reset_is_only_for_the_terminal_user() {
    let f = fixture();
    let mut g = guest(&f);
    let mut h = game(&f, 100.0);
    g.player.xp = 135.0;
    h.player.xp = 246.0;
    terminal::choose(&mut g, FormId(R_TERM), FormId(SUB), 0).unwrap();
    assert_eq!(g.player.xp, 0.0);
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 0)).unwrap();
    assert!(!locked(&h, R_DOOR2));
    assert_eq!(h.player.xp, 246.0);
}

#[test]
fn a_shifted_terminal_row_names_the_original_slot_or_is_refused() {
    let f = fixture();
    let mut g = guest(&f);
    g.other.jg9.terminal_slots.insert(FormId(TERM), vec![Some(2)]);
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 0).unwrap();
    let [Request::TerminalChoice { pick, .. }] = g.party.out.as_slice() else { panic!() };
    assert_eq!(pick.item, 2);
    for slots in [vec![Some(0), Some(1), Some(2)], vec![Some(0), Some(2)], vec![Some(0)]] {
        let mut h = game(&f, 100.0);
        let missing = slots.len() == 1;
        h.other.jg9.terminal_slots.insert(FormId(TERM), slots);
        let ran = h.coop_terminal_choose(1, None, &with_pass(), *pick);
        assert_eq!(ran, if missing { Err(Refusal::NotAvailable) } else { Ok(()) });
        assert!(locked(&h, R_DOOR));
        assert_eq!(locked(&h, R_DOOR2), missing);
    }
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
    g.party.terminal_child.insert(1, (FormId(R_TERM), [FormId(SUB)].into()));
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 0)), Err(Refusal::OutOfReach));
    assert!(g.party.terminal_child.is_empty(), "leaving reach ends the visit");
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
fn the_host_can_run_a_choice_at_a_terminal_created_at_runtime() {
    let f = fixture();
    let mut g = game(&f, 100.0);
    let reference = g.world.place(FormId(TERM), Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
    let choice = TerminalPick { reference, ..pick(TERM, 0) };
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), choice), Err(Refusal::NotAvailable));
    g.terminals.access.insert(reference, Access::Hacked);
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), choice), Ok(()));
    assert!(!locked(&g, R_DOOR));
}

#[test]
fn a_menu_cycle_cannot_hide_a_sibling_or_reach_an_unlinked_menu() {
    let mut f = fixture();
    let items = &mut f.data.terminals.get_mut(&FormId(TERM)).unwrap().items;
    let mut back = items[1].clone();
    back.submenu = Some(FormId(TERM));
    items.push(back);
    let mut g = game(&f, 100.0);
    let none = BTreeMap::new();
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(OTHER, 0)), Err(Refusal::NotAvailable));
    assert!(locked(&g, R_DOOR2));
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(SUB, 0)), Ok(()));
    assert!(!locked(&g, R_DOOR2));
}

#[test]
fn a_scripted_link_needs_a_listed_parent_or_the_same_guests_paid_entry() {
    let mut f = fixture();
    let items = &mut f.data.terminals.get_mut(&FormId(TERM)).unwrap().items;
    items[0].submenu = Some(FormId(SUB));
    items[1].submenu = None;
    let mut g = game(&f, 100.0);
    let spot = g.party.spots[&1];
    g.party.spots.insert(2, spot);
    let none = BTreeMap::new();
    let denied = Err(Refusal::NotAvailable);
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(SUB, 0)), denied);
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 0)), Ok(()));
    assert_eq!(g.coop_terminal_choose(2, None, &none, pick(SUB, 0)), denied);
    let other = g.world.place(FormId(TERM), Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
    g.terminals.access.insert(other, Access::Hacked);
    assert_eq!(g.coop_terminal_choose(1, None, &none, TerminalPick { reference: other, ..pick(SUB, 0) }), denied);
    assert!(locked(&g, R_DOOR2));
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(TERM, 0)), denied, "the pass was spent");
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(SUB, 0)), Ok(()));
    assert!(!locked(&g, R_DOOR2));
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(SUB, 0)), Ok(()));
}

#[test]
fn a_nested_scripted_link_keeps_the_paid_parent_menu_open() {
    let mut f = fixture();
    let items = &mut f.data.terminals.get_mut(&FormId(TERM)).unwrap().items;
    items[0].submenu = Some(FormId(SUB));
    items[1].submenu = None;
    f.data.terminals.get_mut(&FormId(SUB)).unwrap().items[0].submenu = Some(FormId(OTHER));
    let mut g = game(&f, 100.0);
    let none = BTreeMap::new();
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 0)), Ok(()));
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(SUB, 0)), Ok(()));
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(OTHER, 0)), Ok(()));
    let xp = g.player.xp;
    assert_eq!(g.coop_terminal_choose(1, None, &none, pick(SUB, 1)), Ok(()));
    assert_eq!(g.player.xp, xp + 40.0);
}

#[test]
fn the_host_rechecks_space_presence_and_lockout_before_running_a_choice() {
    let f = fixture();
    let mut g = game(&f, 100.0);
    let spot = g.party.spots[&1];
    g.party.spots.insert(1, (FormId(spot.0.0 + 1), spot.1));
    let choose = |g: &mut Game| g.coop_terminal_choose(1, None, &with_pass(), pick(TERM, 0));
    assert_eq!(choose(&mut g), Err(Refusal::OutOfReach));
    g.party.spots.insert(1, spot);
    g.terminals.access.insert(FormId(R_TERM), Access::LockedOut);
    assert_eq!(choose(&mut g), Err(Refusal::NotAvailable));
    g.terminals.access.insert(FormId(R_TERM), Access::Hacked);
    g.world.set_deleted(FormId(R_TERM), true).unwrap();
    assert_eq!(choose(&mut g), Err(Refusal::NotAvailable));
    assert!(locked(&g, R_DOOR));
}

#[test]
fn a_plain_link_to_a_submenu_must_be_listed_for_the_guest() {
    let mut f = fixture();
    let items = &mut f.data.terminals.get_mut(&FormId(TERM)).unwrap().items;
    items[1].conditions = items[0].conditions.clone();
    let mut g = game(&f, 100.0);
    g.world.add_item(FormId::PLAYER_REF, FormId(PASS), 1).unwrap();
    assert_eq!(g.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 0)), Err(Refusal::NotAvailable));
    assert!(locked(&g, R_DOOR2));
    assert_eq!(g.coop_terminal_choose(1, None, &with_pass(), pick(SUB, 0)), Ok(()));
    assert!(!locked(&g, R_DOOR2));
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
    let mut g = guest(&f);
    g.world.add_item(FormId::PLAYER_REF, FormId(PASS), 1).unwrap();
    g.party.out.clear();
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 0).unwrap();
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, FormId(PASS)).unwrap(), 0, "its own run took the pass");
    assert!(g.player.notes.contains(&FormId(NOTE)));
    let [Request::TerminalChoice { pick: p, items, .. }] = g.party.out.as_slice() else { panic!("{:?}", g.party.out) };
    assert_eq!(*p, pick(TERM, 0));
    assert!(items.contains(&(FormId(PASS), 1)), "{items:?}");
    // An item without a script tells nothing.
    g.party.out.clear();
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 1).unwrap();
    assert!(g.party.out.is_empty());
}

const STAGE_ITEM: (u32, usize) = (SUB, 1);

fn count(g: &mut Game, item: u32) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, FormId(item)).unwrap()
}

fn karma(g: &mut Game) -> f64 {
    fnv_game::functions::actor::actor_value(g, FormId::PLAYER_REF, fnv_game::actor_values::KARMA).unwrap()
}

/// A guest whose host runs its terminal choices.
fn guest(f: &Fixture) -> Game<'_> {
    let mut g = game(f, 100.0);
    g.coop_guest = true;
    g.party.terminals_shared = true;
    g
}

fn choose_stage(g: &mut Game) {
    terminal::choose(g, FormId(R_TERM), FormId(STAGE_ITEM.0), STAGE_ITEM.1).unwrap();
}

#[test]
fn an_oversized_snapshot_keeps_the_whole_choice_local() {
    use fnv_game::coop_terminal::ITEMS_MAX;

    let f = fixture();
    for extra in [0, 1] {
        let mut g = guest(&f);
        let inv = g.world.inventory_mut(FormId::PLAYER_REF).unwrap();
        let initial = inv.iter().filter(|(_, n)| *n > 0).count();
        for i in initial..ITEMS_MAX + extra {
            inv.add(FormId(0x8000 + i as u32), 1);
        }
        let xp = g.player.xp;
        choose_stage(&mut g);
        if extra == 0 {
            let [Request::TerminalChoice { items, .. }] = g.party.out.as_slice() else { panic!() };
            assert_eq!(items.len(), ITEMS_MAX);
            assert_eq!((g.player.xp, count(&mut g, CAPS)), (xp, 0));
        } else {
            assert!(g.party.out.is_empty());
            assert_eq!((g.player.xp, count(&mut g, CAPS)), (xp + 40.0, 25));
        }
    }
}

#[test]
fn a_refused_nonfinal_choice_cannot_spend_an_equal_loose_award() {
    let mut f = fixture();
    f.data.quests.get_mut(&FormId(QUEST)).unwrap().stages.get_mut(&10).unwrap()[0].flags = 0;
    let mut g = guest(&f);
    let start = g.player.xp;
    choose_stage(&mut g);
    assert_eq!(count(&mut g, CAPS), 0, "no spendable caps before acceptance");
    let [Request::TerminalChoice { pick, .. }] = g.party.out.as_slice() else { panic!() };
    assert_eq!(g.player.xp, start, "the host has not accepted the stage");
    let mut h = game(&f, 5000.0);
    h.coop_rewards.on = true;
    assert_eq!(h.coop_terminal_choose(1, None, &BTreeMap::new(), *pick), Err(Refusal::OutOfReach));
    h.coop_rewards.gain(1, 40.0, 0);
    let r = h.coop_rewards.due(1).pop().unwrap();
    assert_eq!(r.quest, SCRIPT_XP);
    assert_eq!(g.take_coop_award(r.quest, r.award, r.xp, 0).unwrap(), Some((40.0, 0)));
    assert_eq!(g.take_coop_award(r.quest, r.award, r.xp, 0).unwrap(), None);
    assert_eq!(g.player.xp, start + 40.0);
    // A fresh pick can still run on the host although the local stage is done.
    g.party.out.clear();
    choose_stage(&mut g);
    let [Request::TerminalChoice { pick, .. }] = g.party.out.as_slice() else { panic!() };
    h.party.spots = g.party.spots.clone();
    h.coop_terminal_choose(1, None, &BTreeMap::new(), *pick).unwrap();
    let retry = h.coop_rewards.due(2).pop().unwrap();
    assert_ne!(r.award, retry.award);
    assert_eq!(g.take_coop_award(retry.quest, retry.award, retry.xp, 0).unwrap(), Some((40.0, 0)));
    assert_eq!(g.player.xp, start + 80.0);
}

#[test]
fn an_accepted_nonfinal_choice_and_equal_neighbours_all_pay() {
    let mut f = fixture();
    f.data.quests.get_mut(&FormId(QUEST)).unwrap().stages.get_mut(&10).unwrap()[0].flags = 0;
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    let now = h.frame;
    let mut g = guest(&f);
    let start = g.player.xp;
    choose_stage(&mut g);
    assert_eq!(g.player.xp, start);
    h.coop_rewards.gain(now, 40.0, 0);
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 1)).unwrap();
    h.coop_rewards.gain(now, 40.0, 0);
    let r = h.coop_rewards.due(now).pop().unwrap();
    assert_eq!((r.quest, r.xp), (SCRIPT_XP, 120.0));
    assert_eq!(g.take_coop_award(r.quest, r.award, r.xp, 0).unwrap(), Some((120.0, 0)));
    // Running the same item again cannot offset anything if the host skips its stage.
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 1)).unwrap();
    h.coop_rewards.gain(now + 1, 40.0, 0);
    let next = h.coop_rewards.due(now + 1).pop().unwrap();
    assert_eq!(next.xp, 40.0);
    assert_ne!(next.award, r.award);
    g.take_coop_award(next.quest, next.award, next.xp, 0).unwrap();
    assert_eq!(g.player.xp, start + 160.0);
}

#[test]
fn two_guests_choosing_the_same_one_shot_stage_take_it_once_each() {
    for completes in [false, true] {
        let mut f = fixture();
        if !completes {
            f.data.quests.get_mut(&FormId(QUEST)).unwrap().stages.get_mut(&10).unwrap()[0].flags = 0;
        }
        let mut h = game(&f, 100.0);
        h.coop_rewards.on = true;
        let spot = h.party.spots[&1];
        h.party.spots.insert(2, spot);
        let start = h.player.xp;
        let mut guests = [guest(&f), guest(&f)];
        for (id, g) in [1, 2].into_iter().zip(&mut guests) {
            choose_stage(g);
            assert_eq!(g.player.xp, start);
            let [Request::TerminalChoice { pick, .. }] = g.party.out.as_slice() else { panic!() };
            h.coop_terminal_choose(id, None, &BTreeMap::new(), *pick).unwrap();
        }
        assert_eq!(h.player.xp, start + 40.0);
        let now = h.frame;
        let early = h.coop_rewards.early(now).pop();
        assert_eq!(early.as_ref().map(|r| r.xp), completes.then_some(40.0));
        h.coop_rewards.gain(now + 1, 10.0, 0);
        let due = h.coop_rewards.due(now + AFTER);
        let [r] = due.as_slice() else { panic!() };
        assert_eq!(r.xp, 50.0);
        for (i, g) in guests.iter_mut().enumerate() {
            if let Some(e) = early.as_ref().filter(|_| i == 0) {
                g.take_coop_early_reward(e.award, e.xp, 0).unwrap();
            }
            g.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap();
            if let Some(e) = &early {
                assert_eq!(g.take_coop_early_reward(e.award, e.xp, 0).unwrap(), None);
            }
            assert_eq!(g.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap(), None);
            assert_eq!(g.player.xp, start + 50.0);
        }
    }
}

#[test]
fn distinct_choices_after_an_early_send_pay_both_guests_and_a_bystander() {
    use fnv_script::vm::{ArgValue, Value};
    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    let mut guests = [guest(&f), guest(&f), guest(&f)];
    let start = h.player.xp;
    let now = h.frame;
    h.coop_rewards.completed(now, FormId(QUEST));
    h.coop_rewards.gain(now, 8.0, 0);
    let early = h.coop_rewards.early(now).pop().unwrap();
    for (g, n) in guests.iter_mut().zip([40.9, 7.9]) {
        let ctx = fnv_game::functions::Ctx {
            unit: "stage".into(), opcode: REWARD_XP, on: None, self_ref: None,
            action_ref: None, quest: Some(FormId(QUEST)), inst: None, in_condition: false,
        };
        let args = [ArgValue::Value(Value::Num(n))];
        g.coop_rewards.choice.unit = Some("choice".into());
        g.call_function(&ctx, &args);
        g.coop_rewards.choice.unit = None;
        assert_eq!(g.player.xp, start);
        h.call_function(&ctx, &args);
    }
    let full = h.coop_rewards.due(now + AFTER).pop().unwrap();
    assert_eq!((early.xp, full.xp, full.award), (8.0, 55.0, early.award));
    for g in &mut guests {
        g.take_coop_early_reward(early.award, early.xp, 0).unwrap();
        g.take_coop_award(full.quest, full.award, full.xp, 0).unwrap();
        assert_eq!(g.player.xp, start + 55.0);
    }
}

#[test]
fn a_shared_choice_keeps_challenge_xp_and_losses_private() {
    use fnv_script::vm::{ArgValue, Value};
    let f = fixture();
    let mut g = guest(&f);
    let start = g.player.xp;
    g.coop_rewards.choice.unit = Some("item".into());
    let mut ctx = fnv_game::functions::Ctx {
        unit: "nested".into(), opcode: REWARD_XP, on: None, self_ref: None,
        action_ref: None, quest: None, inst: None, in_condition: false,
    };
    let amount = |n| [ArgValue::Value(Value::Num(n))];
    g.call_function(&ctx, &amount(7.9));
    assert_eq!(g.player.xp, start, "an activated script also waits");
    g.call_function(&ctx, &amount(-2.9));
    ctx.inst = Some(fnv_game::game::InstKey::Challenge { challenge: FormId(0x991) });
    g.call_function(&ctx, &amount(7.9));
    assert_eq!(g.player.xp, start + 5.0);
    g.coop_rewards.choice.unit = None;
    ctx.inst = None;
    g.call_function(&ctx, &amount(7.9));
    assert_eq!(g.player.xp, start + 12.0);
}

#[test]
fn leaving_before_any_receipt_keeps_the_whole_award_due() {
    let f = fixture();
    let mut g = guest(&f);
    let own = g.snapshot();
    let start = g.player.xp;
    choose_stage(&mut g);
    let [Request::TerminalChoice { pick, .. }] = g.party.out.as_slice() else { panic!() };
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    h.coop_terminal_choose(1, None, &BTreeMap::new(), *pick).unwrap();
    let now = h.frame;
    let early = h.coop_rewards.early(now).pop().unwrap();
    assert_eq!((early.xp, early.caps), (40.0, 25));
    g.coop_forget_host_quests();
    let mut current = g.snapshot();
    g.coop_story_to_undo().undo_on(&mut current);
    let mut saved = own.with_character_of(&current);
    saved.player = serde_json::from_str(&serde_json::to_string(&saved.player).unwrap()).unwrap();
    let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
    let mut back = Game::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
    assert_eq!((back.player.xp, count(&mut back, CAPS)), (start, 0));
    h.coop_rewards.gain(now + 1, 10.0, 0);
    let r = h.coop_rewards.due(now + AFTER).pop().unwrap();
    assert_eq!((r.award, r.xp, r.caps), (early.award, 50.0, 25));
    assert_eq!(back.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap(), Some((50.0, 25)));
    assert_eq!(back.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap(), None);
    assert_eq!((back.player.xp, count(&mut back, CAPS)), (start + 50.0, 25));
}

/// What the host sends every guest after guest 1 chose the stage item: the rewards.
fn host_rewards(f: &Fixture) -> Vec<QuestReward> {
    let mut h = game(f, 100.0);
    h.coop_rewards.on = true;
    assert_eq!(h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)), Ok(()));
    let now = h.frame;
    h.coop_rewards.due(now + AFTER)
}

fn take(g: &mut Game, rewards: &[QuestReward]) {
    for r in rewards {
        g.take_coop_quest_reward(r.quest, r.xp, r.caps).unwrap();
    }
}

#[test]
fn host_restore_discards_pending_terminal_rewards_before_seeding() {
    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 1)).unwrap();
    assert_ne!(h.coop_rewards.last_award, 0);
    assert_eq!(h.coop_rewards.early(h.frame).len(), 1);
    assert_eq!(h.coop_rewards.gifts.len(), 1);
    let save = h.snapshot();
    let world = World::restore(&f.forms, &f.refs, &save.sim).unwrap();
    let mut loaded = Game::restore(&f.data, world, GameConfig::default(), &save).unwrap();
    assert!(!loaded.coop_rewards.on);
    assert_eq!(loaded.coop_rewards.last_award, 0);
    assert!(loaded.coop_rewards.due(loaded.frame + AFTER).is_empty());
    assert!(loaded.coop_rewards.gifts.is_empty());
}

#[test]
fn a_terminal_stage_checks_the_hosts_radiation() {
    use fnv_game::aid::RAD_LEVEL;
    use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
    use fnv_script::vm::ArgValue;

    let mut f = fixture();
    let quest = f.data.quests.get_mut(&FormId(QUEST)).unwrap();
    quest.stages.get_mut(&10).unwrap()[0].conditions.push(Condition {
        cmp: Cmp::Lt,
        or: false,
        run_on: RunOn::Subject,
        function: 14, // GetActorValue
        params: vec![ArgValue::Enum(RAD_LEVEL)],
        rhs: Operand::Value(100.0),
    });
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    fnv_game::functions::set_actor_value_current(&mut h, FormId::PLAYER_REF, RAD_LEVEL, 0.0).unwrap();
    h.party.traits.insert(1, Traits { body: BTreeMap::from([(RAD_LEVEL, 500.0)]), ..Default::default() });
    let before = h.player.xp;
    assert_eq!(h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)), Ok(()));
    assert_eq!(h.player.xp, before + 40.0);
    let gift = h.coop_rewards.gifts[0];
    let mut g = guest(&f);
    g.player.quest_sync.on = Some(true);
    assert!(!g.party.remote);
    let own = g.snapshot();
    fnv_game::functions::set_actor_value_current(&mut g, FormId::PLAYER_REF, RAD_LEVEL, 500.0).unwrap();
    choose_stage(&mut g);
    assert!(g.quests[&FormId(QUEST)].stages_done.contains(&10));
    assert_eq!(count(&mut g, GIFT), 0);
    let offer = fnv_game::coop_joint::StageOffer { quest: FormId(QUEST), stage: 10, line: None, prior: vec![], to: vec![] };
    g.take_joint_offer(&own.quests, &offer).unwrap();
    assert!(g.coop_takes_quest(gift.quest));
    assert_eq!(g.take_coop_gift(&gift, &mut None), Ok(1));
    assert_eq!(count(&mut g, GIFT), 1);
}

#[test]
fn only_units_actually_granted_by_a_new_shared_stage_offset_a_gift() {
    let f = fixture();
    let gift = fnv_game::coop_rewards::Gift { batch: 1, item: FormId(GIFT), count: 3, quest: Some(FormId(QUEST)), stage: Some(10) };
    let mut g = guest(&f);
    choose_stage(&mut g);
    assert_eq!(g.take_coop_gift(&gift, &mut None), Ok(2));
    assert_eq!(count(&mut g, GIFT), 3);

    let mut done = game(&f, 100.0);
    done.set_stage(FormId(QUEST), 10);
    done.world.remove_item(FormId::PLAYER_REF, FormId(GIFT), 1).unwrap();
    done.coop_guest = true;
    done.party.terminals_shared = true;
    choose_stage(&mut done);
    assert_eq!(done.take_coop_gift(&gift, &mut None), Ok(0));
    assert_eq!(count(&mut done, GIFT), 0);
}

#[test]
fn the_host_shares_a_stages_pay_and_keeps_its_own_items() {
    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    // The guest's character stands in while the script runs; the host's standing moves, not its.
    h.party.traits.insert(1, Traits { reps: BTreeMap::from([(FormId(REP), [0.0, 9.0])]), ..Default::default() });
    let (xp, had) = (h.player.xp, karma(&mut h));
    assert_eq!(h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)), Ok(()));
    assert_eq!(h.player.xp, xp + 40.0, "the host's story pays its player");
    assert_eq!(karma(&mut h), had + 15.0, "its karma is the host's too");
    assert!(h.party.changed.is_empty(), "the guest's own run changed its character: {:?}", h.party.changed);
    let fame = h.player.reputation.get(&FormId(REP)).map_or(0.0, |r| r[1]);
    assert!(fame > 0.0 && fame < 9.0, "the host's own standing grew: {fame}");
    assert_eq!((count(&mut h, CAPS), count(&mut h, GIFT)), (0, 0), "its items never change");
    assert_eq!(h.coop_rewards.ended, vec![(FormId(QUEST), false)], "one completed line");
    let gifts: Vec<_> = h.coop_rewards.gifts.iter().map(|g| (g.item, g.count, g.stage)).collect();
    assert_eq!(gifts, vec![(FormId(GIFT), 1, Some(10))], "for the guests that lack it");
    let now = h.frame;
    assert_eq!(h.coop_rewards.due(now + AFTER), vec![QuestReward { quest: FormId(QUEST), award: h.coop_rewards.last_award, xp: 40.0, caps: 25 }]);
    assert!(h.party.acting.is_none() && h.party.terminal_unit.is_none());
    // A stage the host's game had done pays nobody again.
    h.coop_rewards.gifts.clear();
    assert_eq!(h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)), Ok(()));
    let now = h.frame;
    assert!(h.coop_rewards.due(now + AFTER).is_empty() && h.coop_rewards.gifts.is_empty());
}

#[test]
fn a_terminal_stage_lends_only_to_guests_and_takes_back_once_in_either_order() {
    use fnv_game::coop_loans::Loan;

    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)).unwrap();
    let gift = h.coop_rewards.gifts[0];
    let loan = Loan { item: FormId(GIFT), count: 1, quest: Some(FormId(QUEST)) };
    assert_eq!(h.player.coop_lent, [loan]);
    assert!(h.player.coop_loans.lent.is_empty());
    for host_first in [false, true] {
        let mut g = guest(&f);
        if !host_first {
            choose_stage(&mut g);
        }
        assert_eq!(g.take_coop_gift(&gift, &mut None), Ok(i32::from(host_first)));
        if host_first {
            choose_stage(&mut g);
        }
        assert_eq!(g.player.coop_loans.lent, [loan]);
        g.world.add_item(FormId::PLAYER_REF, FormId(GIFT), 1).unwrap();
        assert_eq!(g.coop_take_back(1, loan), Ok(1));
        assert_eq!(g.coop_take_back(1, loan), Ok(0));
        let mut saved = g.snapshot();
        g.coop_story_to_undo().undo_on(&mut saved);
        assert_eq!(saved.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap().count(FormId(GIFT)), 1);
    }
}

#[test]
fn a_stage_moves_the_hosts_standing_when_the_party_shares_it() {
    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_standing.on = true;
    h.player.reputation.insert(FormId(REP), [0.0, 2.0]);
    h.party.traits.insert(1, Traits::default());
    assert_eq!(h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)), Ok(()));
    assert!(h.player.reputation[&FormId(REP)][1] > 2.0, "{:?}", h.player.reputation);
    assert!(h.party.changed.is_empty());
}

#[test]
fn a_second_chooser_cannot_spend_the_same_stage_caps_twice() {
    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    let spot = h.party.spots[&1];
    h.party.spots.insert(2, spot);
    let pick = pick(STAGE_ITEM.0, STAGE_ITEM.1);
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick).unwrap();
    let now = h.frame;
    let early = h.coop_rewards.early(now).pop().unwrap();
    let full = h.coop_rewards.due(now + AFTER).pop().unwrap();
    for early_first in [true, false] {
        let mut g = guest(&f);
        let start = g.player.xp;
        if early_first {
            g.take_coop_early_reward(early.award, early.xp, early.caps).unwrap();
        } else {
            g.take_coop_award(full.quest, full.award, full.xp, full.caps).unwrap();
        }
        // Its own game has not run this stage. The story page can still be in flight.
        choose_stage(&mut g);
        h.coop_terminal_choose(2, None, &BTreeMap::new(), pick).unwrap();
        assert!(h.coop_rewards.due(now + AFTER).is_empty());
        assert_eq!(count(&mut g, CAPS), 25, "one spendable grant before saving");
        assert_eq!(g.take_coop_award(full.quest, full.award, full.xp, full.caps).unwrap(), None);
        assert_eq!((g.player.xp, count(&mut g, CAPS)), (start + 40.0, 25));
        assert_eq!(g.world.remove_item(FormId::PLAYER_REF, FormId(CAPS), 50).unwrap(), 25);
        let mut saved = g.snapshot();
        g.coop_story_to_undo().undo_on(&mut saved);
        assert_eq!(saved.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap().count(FormId(CAPS)), 0);
    }
}

#[test]
fn a_stage_transfer_cannot_cancel_the_hosts_cap_grant() {
    use fnv_script::vm::{ArgValue, Value};

    let f = fixture();
    for opcode in [0x10AD, 0x1249] {
        let mut g = guest(&f);
        let locker = g.world.place(FormId(0x401), Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
        g.world.add_item(locker, FormId(CAPS), 10).unwrap();
        g.coop_rewards.choice.unit = Some("choice".into());
        g.coop_rewards.stage = Some((FormId(QUEST), 10));
        let ctx = fnv_game::functions::Ctx {
            unit: "stage".into(), opcode, on: Some(locker), self_ref: None,
            action_ref: None, quest: Some(FormId(QUEST)), inst: None, in_condition: false,
        };
        g.call_function(&ctx, &[ArgValue::Value(Value::Ref(PLAYER))]);
        g.coop_rewards.choice.unit = None;
        g.coop_rewards.stage = None;
        assert_eq!(count(&mut g, CAPS), 10);
        assert!(!g.coop_rewards.choice.pays(g.frame, FormId(QUEST)));
        assert_eq!(g.take_coop_award(FormId(QUEST), 9, 0.0, 25).unwrap(), Some((0.0, 25)));
        assert_eq!(count(&mut g, CAPS), 35);
    }
}

#[test]
fn a_terminal_stage_inside_another_completion_gets_only_the_hosts_caps() {
    let f = fixture();
    let mut g = guest(&f);
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    let now = h.frame;
    let other = FormId(0x9300);
    h.coop_rewards.completed(now, other);
    choose_stage(&mut g);
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)).unwrap();
    let due = h.coop_rewards.due(now + AFTER);
    let [r] = due.as_slice() else { panic!() };
    assert_eq!((r.quest, r.caps), (other, 25));
    g.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap();
    assert_eq!(count(&mut g, CAPS), 25);
    let mut local = guest(&f);
    local.party.terminals_shared = false;
    choose_stage(&mut local);
    assert_eq!(count(&mut local, CAPS), 25, "the local path still pays");
}

#[test]
fn a_guest_is_paid_once_for_the_stage_it_set() {
    let f = fixture();
    let rewards = host_rewards(&f);
    let mut g = guest(&f);
    let xp = g.player.xp;
    choose_stage(&mut g);
    assert_eq!((g.player.xp, count(&mut g, CAPS), count(&mut g, GIFT)), (xp, 0, 1), "stage XP and caps wait for the host");
    let now = g.frame;
    assert!(g.coop_rewards.choice.told(now, FormId(QUEST), false), "its own completed line shows");
    assert!(!g.coop_rewards.choice.told(now + CHOICE_KEPT + 1, FormId(QUEST), false));
    take(&mut g, &rewards);
    take(&mut g, &rewards);
    assert_eq!((g.player.xp, count(&mut g, CAPS), count(&mut g, GIFT)), (xp + 40.0, 25, 1), "the host pays XP and settles the caps");
    // The next pay is whole again.
    g.take_coop_quest_reward(SCRIPT_XP, 15.0, 0).unwrap();
    assert_eq!(g.player.xp, xp + 55.0);
}

#[test]
fn a_claimed_terminal_stage_keeps_one_gift_and_one_karma_gain_in_either_order() {
    use fnv_game::coop_joint::StageOffer;

    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 1)).unwrap();
    let gift = h.coop_rewards.gifts[0];
    let offer = StageOffer { quest: FormId(QUEST), stage: 10, line: None, prior: vec![], to: vec![] };
    for host_first in [false, true] {
        let mut g = guest(&f);
        g.player.quest_sync.on = Some(true);
        let own = g.snapshot();
        let before = karma(&mut g);
        assert!(g.coop_uniques().quest_of(FormId(GIFT)).is_none());
        if !host_first {
            choose_stage(&mut g);
        }
        g.take_joint_offer(&own.quests, &offer).unwrap();
        assert_eq!(g.take_coop_gift(&gift, &mut None).unwrap(), i32::from(host_first));
        if host_first {
            choose_stage(&mut g);
        }
        assert_eq!(count(&mut g, GIFT), 1);
        assert_eq!(karma(&mut g), before + 15.0);
        let mut current = g.snapshot();
        g.coop_story_to_undo().undo_on(&mut current);
        let mut saved = own.with_character_of(&current);
        saved.player = serde_json::from_str(&serde_json::to_string(&saved.player).unwrap()).unwrap();
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let mut back = Game::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
        assert!(!back.replay_claims().is_empty());
        assert!(back.player.claims.claimed(FormId(QUEST), 10));
        assert_eq!(count(&mut back, GIFT), 1);
        assert_eq!(karma(&mut back), before + 15.0);
    }
}

#[test]
fn a_spent_terminal_gift_matched_to_the_hosts_is_not_owed_again_by_the_replay() {
    use fnv_game::coop_joint::StageOffer;

    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 1)).unwrap();
    let gift = h.coop_rewards.gifts[0];
    let offer = StageOffer { quest: FormId(QUEST), stage: 10, line: None, prior: vec![], to: vec![] };
    for host_first in [false, true] {
        let mut g = guest(&f);
        g.player.quest_sync.on = Some(true);
        let own = g.snapshot();
        if !host_first {
            choose_stage(&mut g);
        }
        g.take_joint_offer(&own.quests, &offer).unwrap();
        assert_eq!(g.take_coop_gift(&gift, &mut None).unwrap(), i32::from(host_first));
        if host_first {
            choose_stage(&mut g);
        }
        assert_eq!(count(&mut g, GIFT), 1);
        // Used up before the guest leaves.
        g.world.remove_item(FormId::PLAYER_REF, FormId(GIFT), 1).unwrap();
        let mut current = g.snapshot();
        g.coop_story_to_undo().undo_on(&mut current);
        let saved = own.with_character_of(&current);
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let mut back = Game::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
        assert!(!back.replay_claims().is_empty());
        // Its own world comes to the stage.
        back.set_stage(FormId(QUEST), 10);
        assert_eq!(count(&mut back, GIFT), 0, "host first: {host_first}");
    }
}

#[test]
fn one_earlier_gift_covers_only_one_of_two_local_grants() {
    use fnv_game::coop_rewards::Gift;
    use fnv_script::vm::{ArgValue, Value};

    let f = fixture();
    let mut g = guest(&f);
    let quest = FormId(QUEST);
    let gift = Gift { batch: 1, item: FormId(GIFT), count: 1, quest: Some(quest), stage: Some(10) };
    assert_eq!(g.take_coop_gift(&gift, &mut None), Ok(1));
    g.coop_rewards.choice.unit = Some("choice".into());
    g.coop_rewards.stage = Some((quest, 10));
    let ctx = fnv_game::functions::Ctx {
        unit: "stage".into(), opcode: ADD_ITEM, on: Some(FormId::PLAYER_REF), self_ref: None,
        action_ref: None, quest: Some(quest), inst: None, in_condition: false,
    };
    for expected in [1, 2] {
        g.call_function(&ctx, &[ArgValue::Value(Value::Ref(GIFT)), ArgValue::Value(Value::Num(1.0))]);
        assert_eq!(count(&mut g, GIFT), expected);
    }
}

#[test]
fn an_unclaimed_conditioned_grant_leaves_the_guests_original_copy() {
    use fnv_script::vm::{ArgValue, Value};

    let f = fixture();
    let mut g = guest(&f);
    let player = FormId::PLAYER_REF;
    g.world.add_item(player, FormId(GIFT), 1).unwrap();
    g.coop_rewards.choice.unit = Some("choice".into());
    g.coop_rewards.stage = Some((FormId(QUEST), 10));
    let ctx = fnv_game::functions::Ctx {
        unit: "stage".into(), opcode: 0x11BC, on: Some(player), self_ref: None,
        action_ref: None, quest: Some(FormId(QUEST)), inst: None, in_condition: false,
    };
    g.call_function(&ctx, &[ArgValue::Value(Value::Ref(GIFT)), ArgValue::Value(Value::Num(1.0)), ArgValue::Value(Value::Num(0.5))]);
    assert_eq!(count(&mut g, GIFT), 2);
    let mut save = g.snapshot();
    g.coop_story_to_undo().undo_on(&mut save);
    let inv = save.sim.refs[&player].inventory.as_ref().unwrap();
    assert_eq!(inv.count(FormId(GIFT)), 1);
    assert!(inv.groups().any(|(i, e, _)| i == FormId(GIFT) && e.condition.is_none()));
}

#[test]
fn a_repeatable_stages_first_claim_survives_reload_and_each_run_matches_once() {
    let mut f = fixture();
    f.data.quests.get_mut(&FormId(QUEST)).unwrap().flags |= fnv_game::quest::ALLOW_REPEATED_STAGES;
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    for _ in 0..2 {
        h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(SUB, 1)).unwrap();
    }
    let gifts = &h.coop_rewards.gifts;
    assert_eq!(gifts.len(), 2);
    let offer = fnv_game::coop_joint::StageOffer { quest: FormId(QUEST), stage: 10, line: None, prior: vec![], to: vec![] };
    for host_first in [false, true] {
        let mut g = guest(&f);
        g.player.quest_sync.on = Some(true);
        let own = g.snapshot();
        assert!(g.coop_uniques().quest_of(FormId(GIFT)).is_none());
        if !host_first {
            choose_stage(&mut g);
        }
        g.take_joint_offer(&own.quests, &offer).unwrap();
        assert_eq!(g.take_coop_gift(&gifts[0], &mut None), Ok(i32::from(host_first)));
        if host_first {
            choose_stage(&mut g);
        }
        assert_eq!(count(&mut g, GIFT), 1);
        let mut current = g.snapshot();
        g.coop_story_to_undo().undo_on(&mut current);
        let saved = own.with_character_of(&current);
        let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
        let mut back = Game::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
        assert!(!back.replay_claims().is_empty());
        assert!(back.player.claims.claimed(FormId(QUEST), 10));
        assert_eq!(count(&mut back, GIFT), 1);

        // The second batch must neither pay for the first nor offset a third run.
        assert_eq!(g.take_coop_gift(&gifts[1], &mut None), Ok(1));
        choose_stage(&mut g);
        assert_eq!(count(&mut g, GIFT), 2);
        choose_stage(&mut g);
        assert_eq!(count(&mut g, GIFT), 3);
    }
}

#[test]
fn a_repeatable_stage_keeps_its_own_karma_and_any_pending_party_receipt() {
    use fnv_game::coop_joint::Source;

    let mut f = fixture();
    f.data.quests.get_mut(&FormId(QUEST)).unwrap().flags |= fnv_game::quest::ALLOW_REPEATED_STAGES;
    let mut g = guest(&f);
    let source = Source::Stage { quest: FormId(QUEST), stage: 10 };
    assert!(g.player.claims.replay_karma(source));
    let before = karma(&mut g);
    choose_stage(&mut g);
    assert_eq!(karma(&mut g), before + 15.0);
    assert!(!g.player.claims.karma_arrived(source));
}

#[test]
fn an_early_terminal_award_survives_leaving_before_the_full_reward() {
    let f = fixture();
    let mut h = game(&f, 100.0);
    h.coop_rewards.on = true;
    let mut g = guest(&f);
    let own = g.snapshot();
    let xp = g.player.xp;
    choose_stage(&mut g);
    h.coop_terminal_choose(1, None, &BTreeMap::new(), pick(STAGE_ITEM.0, STAGE_ITEM.1)).unwrap();
    let now = h.frame;
    let early = h.coop_rewards.early(now).pop().unwrap();
    assert_eq!((early.xp, early.caps), (40.0, 25));
    assert!(!g.coop_rewards.choice.pays(g.frame, early.quest));
    assert_eq!(g.take_coop_early_reward(early.award, early.xp, early.caps).unwrap(), Some(40.0));
    assert_eq!(g.take_coop_early_reward(early.award, early.xp, early.caps).unwrap(), None);
    g.coop_forget_host_quests();
    let mut current = g.snapshot();
    g.coop_story_to_undo().undo_on(&mut current);
    let mut saved = own.with_character_of(&current);
    saved.player = serde_json::from_str(&serde_json::to_string(&saved.player).unwrap()).unwrap();
    let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
    let mut back = Game::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
    assert_eq!((back.player.xp, count(&mut back, CAPS)), (xp + 40.0, 25));
    h.coop_rewards.gain(now + 1, 10.0, 0);
    let full = h.coop_rewards.due(now + AFTER).pop().unwrap();
    assert_eq!(full.award, early.award);
    assert_eq!(back.take_coop_award(full.quest, full.award, full.xp, full.caps).unwrap(), Some((10.0, 0)));
    assert_eq!(back.take_coop_award(full.quest, full.award, full.xp, full.caps).unwrap(), None);
    assert_eq!((back.player.xp, count(&mut back, CAPS)), (xp + 50.0, 25));
}

#[test]
fn a_completion_keeps_its_caps_in_the_save_and_leaves_other_xp_alone() {
    let f = fixture();
    let mut g = guest(&f);
    let xp = g.player.xp;
    choose_stage(&mut g);
    assert_eq!(g.take_coop_award(SCRIPT_XP, 71, 15.0, 0).unwrap(), Some((15.0, 0)));
    let q = FormId(QUEST);
    assert_eq!(g.take_coop_award(q, 72, 40.0, 25).unwrap(), Some((40.0, 25)));
    assert_eq!(g.take_coop_award(q, 72, 40.0, 25).unwrap(), None);
    assert_eq!(g.player.xp, xp + 55.0);
    let mut save = g.snapshot();
    g.coop_story_to_undo().undo_on(&mut save);
    let inv = save.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap();
    assert_eq!(inv.count(FormId(CAPS)), 25);
    assert_eq!(inv.count(FormId(GIFT)), 0, "unclaimed story item");
}

#[test]
fn direct_terminal_xp_stays_private() {
    let f = fixture();
    let mut g = guest(&f);
    g.world.add_item(FormId::PLAYER_REF, FormId(PASS), 1).unwrap();
    let start = g.player.xp;
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 0).unwrap();
    assert_eq!(g.player.xp, start + 50.0);
    assert!(matches!(g.party.out.as_slice(), [Request::TerminalChoice { .. }]));
}

/// The host's grant and later increases are both due, once.
#[test]
fn a_numbered_award_pays_the_whole_stage_grant_and_its_increase() {
    let f = fixture();
    let rewards = host_rewards(&f);
    let r = &rewards[0];
    assert!(r.award != 0);
    for (more_xp, more_caps) in [(0.0, 0), (10.0, 5)] {
        let mut g = guest(&f);
        let xp = g.player.xp;
        choose_stage(&mut g);
        let now = g.frame;
        assert!(!g.coop_rewards.choice.pays(now, r.quest), "no local grant to subtract");
        assert_eq!(g.take_coop_award(r.quest, r.award, r.xp + more_xp, r.caps + more_caps).unwrap(), Some((r.xp + more_xp, r.caps + more_caps)));
        assert_eq!(g.take_coop_award(r.quest, r.award, r.xp + more_xp, r.caps + more_caps).unwrap(), None, "a catch-up replay");
        assert!(!g.coop_rewards.choice.pays(now, r.quest), "no debt against a later award");
        assert_eq!((g.player.xp, count(&mut g, CAPS)), (xp + 40.0 + more_xp, 25 + more_caps));
    }
}

#[test]
fn a_guest_that_had_the_stage_takes_the_hosts_pay_whole() {
    let f = fixture();
    let rewards = host_rewards(&f);
    let mut g = guest(&f);
    g.set_stage(FormId(QUEST), 10);
    let (xp, caps) = (g.player.xp, count(&mut g, CAPS));
    choose_stage(&mut g);
    let now = g.frame;
    assert_eq!((g.player.xp, count(&mut g, CAPS)), (xp, caps), "its own run pays nothing");
    assert!(!g.coop_rewards.choice.told(now, FormId(QUEST), false), "the host's line is its only one");
    take(&mut g, &rewards);
    assert_eq!((g.player.xp, count(&mut g, CAPS), count(&mut g, GIFT)), (xp + 40.0, caps + 25, 1));
}

#[test]
fn a_guest_loses_no_later_pay_when_the_host_does_not_run_the_stage() {
    let f = fixture();
    let (q, reward) = (FormId(QUEST), 40.0);
    // A host without the feature, and one whose game has done the stage.
    let mut old = guest(&f);
    old.party.terminals_shared = false;
    let mut done = guest(&f);
    done.coop_host_story.quests.insert(q, fnv_game::coop::HostQuestState { stage: 10, done: [10].into_iter().collect(), ..Default::default() });
    for (mut g, local) in [(old, 40.0), (done, 0.0)] {
        let xp = g.player.xp;
        choose_stage(&mut g);
        assert_eq!(g.player.xp, xp + local);
        assert_eq!(g.party.out.is_empty(), !g.party.terminals_shared);
        g.take_coop_quest_reward(q, reward, 0).unwrap();
        assert_eq!(g.player.xp, xp + local + reward);
    }
    // The item's own experience is never the host's to pay.
    let mut g = guest(&f);
    g.world.add_item(FormId::PLAYER_REF, FormId(PASS), 1).unwrap();
    let xp = g.player.xp;
    terminal::choose(&mut g, FormId(R_TERM), FormId(TERM), 0).unwrap();
    g.take_coop_quest_reward(SCRIPT_XP, 15.0, 0).unwrap();
    assert_eq!(g.player.xp, xp + 65.0);
}
