//! Items whose pickup moves the host's story, taken by a co-op guest
//! (`fnv_game::coop_story_items`, #6105). A synthetic plugin built in memory, its item
//! scripts compiled from source at load; no game data.
//!
//! A tape counts a quest variable and files a note; a mixed item also brings a thing into the
//! world, shows a message and gives the player caps, once by a variable of its own; a plain
//! item only does the last two; a caller item moves a thing to the player and kills a guard in
//! the player's name; a once item guards itself, counts and removes itself; a globe gives caps,
//! puts a thing up, counts and removes itself.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop_story_items::Pickup;
use fnv_game::game::{event, ActMode, Game, GameConfig, GameSnapshot, InstKey};
use fnv_game::trace::EventKind;
use fnv_game::GameData;
use fnv_script::vm::Value;
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;

const CELL: u32 = 0x200;
const QUEST: u32 = 0x310;
const NOTE: u32 = 0x320;
const MESSAGE: u32 = 0x331;
const S_QUEST: u32 = 0x900;
const S_TAPE: u32 = 0x901;
const S_MIXED: u32 = 0x902;
const S_PLAIN: u32 = 0x903;
const S_CALLER: u32 = 0x904;
const S_ONCE: u32 = 0x905;
const S_GLOBE: u32 = 0x906;
const GUARD: u32 = 0x8;
const TAPE: u32 = 0xA00;
const MIXED: u32 = 0xA01;
const PLAIN: u32 = 0xA02;
const CAP: u32 = 0xA03;
const BOX: u32 = 0xA04;
const CALLER: u32 = 0xA05;
const ONCE: u32 = 0xA06;
const GLOBE: u32 = 0xA07;
const R_TAPE_A: u32 = 0xB00;
const R_TAPE_B: u32 = 0xB01;
const R_MIXED: u32 = 0xB02;
const R_PLAIN: u32 = 0xB03;
const R_BROUGHT: u32 = 0xB04;
const R_BOX: u32 = 0xB05;
const R_MIXED_B: u32 = 0xB06;
const R_CALLER: u32 = 0xB07;
const R_GUARD: u32 = 0xB08;
const R_ONCE: [u32; 3] = [0xB09, 0xB0A, 0xB0B];
const R_GLOBE: u32 = 0xB0C;

/// A placed reference's "initially disabled" record flag.
const INITIALLY_DISABLED: u32 = 0x800;

/// A script compiled from its source at load (it declares a string variable, which
/// makes the build compile it).
fn source_script(fid: u32, edid: &str, source: &str) -> Vec<u8> {
    let mut subs = unit(0, &script(&[(0, None, Vec::new())]), &[(1, "sSource", 0)], &[]);
    subs.push(sub(b"SCTX", format!("scn {edid}\nstring_var sSource\n{source}").into_bytes()));
    record(b"SCPT", 0, fid, &[vec![sub(b"EDID", z(edid))], subs].concat())
}

fn misc(fid: u32, edid: &str, script: Option<u32>) -> Vec<u8> {
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 0.5f32.to_le_bytes()].concat())];
    subs.extend(script.map(|s| sub(b"SCRI", s.to_le_bytes().to_vec())));
    record(b"MISC", 0, fid, &subs)
}

fn placed(flags: u32, fid: u32, edid: &str, base: u32, x: f32) -> Vec<u8> {
    placed_as(b"REFR", flags, fid, edid, base, x)
}

fn placed_as(sig: &[u8; 4], flags: u32, fid: u32, edid: &str, base: u32, x: f32) -> Vec<u8> {
    let data = [x, 0.0, 0.0, 0.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    record(sig, flags, fid, &[sub(b"EDID", z(edid)), sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", data)])
}

fn plugin_bytes() -> Vec<u8> {
    let scripts = [
        record(b"SCPT", 0, S_QUEST, &[vec![sub(b"EDID", z("TestQuestScript"))], unit(1, &script(&[]), &[(1, "nTaken", 1)], &[])].concat()),
        source_script(S_TAPE, "TestTapeScript", "begin OnAdd player\nset TestQuest.nTaken to TestQuest.nTaken + 1\nAddNote TestNote\nend\n"),
        source_script(
            S_MIXED,
            "TestMixedScript",
            "short doonce\nbegin OnAdd player\nif doonce == 0\nset TestQuest.nTaken to TestQuest.nTaken + 1\nTestBroughtRef.Enable\nShowMessage TestMessage\nplayer.AddItem TestCap 5\nRewardXP 7\nSetStage TestQuest 10\nset doonce to 1\nendif\nend\n",
        ),
        source_script(S_PLAIN, "TestPlainScript", "begin OnAdd player\nShowMessage TestMessage\nplayer.AddItem TestCap 5\nend\n"),
        source_script(
            S_CALLER,
            "TestCallerScript",
            "begin OnAdd player\nset TestQuest.nTaken to TestQuest.nTaken + 1\nTestPlainRef.MoveTo player\nTestGuardRef.KillActor player\nend\n",
        ),
        source_script(
            S_ONCE,
            "TestOnceScript",
            "short nSeen\nbegin OnAdd player\nif nSeen == 0\nset nSeen to 1\nset TestQuest.nTaken to TestQuest.nTaken + 1\nRemoveMe\nset TestQuest.nTaken to TestQuest.nTaken + 100\nendif\nend\n",
        ),
        source_script(
            S_GLOBE,
            "TestGlobeScript",
            "ref rMade\nbegin OnAdd player\nplayer.AddItem TestCap 5\nset rMade to TestBoxRef.PlaceAtMe TestBox 1\nrMade.SetPos X 50\nset TestQuest.nTaken to TestQuest.nTaken + 1\nRemoveMe\nend\n",
        ),
    ]
    .concat();
    let mut acbs = 0u32.to_le_bytes().to_vec();
    acbs.extend([0u8; 20]);
    let person = |fid: u32, edid: &str| record(b"NPC_", 0, fid, &[sub(b"EDID", z(edid)), sub(b"ACBS", acbs.clone()), sub(b"DATA", [100i32.to_le_bytes().to_vec(), vec![5; 7]].concat())]);
    let npc = [person(0x7, "Player"), person(GUARD, "TestGuard")].concat();
    // Stage 10's result script shows the message (after it no format variables, a count of 0, and a duration of 0).
    let stage = st(0x1059, &[le16(1), var(b'r', 1), le16(0), 0i32.to_le_bytes().to_vec()].concat());
    let stage = [stage, st(0x1177, &[le16(1), vec![b'n'], 11i32.to_le_bytes().to_vec()].concat())].concat();
    let quest = record(
        b"QUST",
        0,
        QUEST,
        &[
            vec![
                sub(b"EDID", z("TestQuest")),
                sub(b"SCRI", S_QUEST.to_le_bytes().to_vec()),
                sub(b"DATA", [vec![1, 50, 0, 0], 0f32.to_le_bytes().to_vec()].concat()),
                sub(b"INDX", 10i16.to_le_bytes().to_vec()),
                sub(b"QSDT", vec![0]),
            ],
            unit(0, &stage, &[], &[MESSAGE]),
        ]
        .concat(),
    );
    let message = record(b"MESG", 0, MESSAGE, &[sub(b"EDID", z("TestMessage")), sub(b"DESC", z("...")), sub(b"DNAM", 0u32.to_le_bytes().to_vec()), sub(b"TNAM", 4u32.to_le_bytes().to_vec())]);
    let note = record(b"NOTE", 0, NOTE, &[sub(b"EDID", z("TestNote")), sub(b"FULL", z("Test Note"))]);
    let miscs = [misc(TAPE, "TestTape", Some(S_TAPE)), misc(MIXED, "TestMixed", Some(S_MIXED)), misc(PLAIN, "TestPlain", Some(S_PLAIN)), misc(CAP, "TestCap", None), misc(CALLER, "TestCaller", Some(S_CALLER)), misc(ONCE, "TestOnce", Some(S_ONCE)), misc(GLOBE, "TestGlobe", Some(S_GLOBE))].concat();
    let held = [TAPE.to_le_bytes(), 1i32.to_le_bytes()].concat();
    let cont = record(b"CONT", 0, BOX, &[sub(b"EDID", z("TestBox")), sub(b"CNTO", held), sub(b"DATA", [vec![0], 0f32.to_le_bytes().to_vec()].concat())]);
    let refs = [
        placed(0, R_TAPE_A, "TestTapeARef", TAPE, 0.0),
        placed(0, R_TAPE_B, "TestTapeBRef", TAPE, 100.0),
        placed(0, R_MIXED, "TestMixedRef", MIXED, 200.0),
        placed(0, R_PLAIN, "TestPlainRef", PLAIN, 300.0),
        placed(INITIALLY_DISABLED, R_BROUGHT, "TestBroughtRef", CAP, 400.0),
        placed(0, R_BOX, "TestBoxRef", BOX, 500.0),
        placed(0, R_MIXED_B, "TestMixedBRef", MIXED, 600.0),
        placed(0, R_CALLER, "TestCallerRef", CALLER, 700.0),
        placed(0, R_ONCE[0], "TestOnceARef", ONCE, 900.0),
        placed(0, R_ONCE[1], "TestOnceBRef", ONCE, 1000.0),
        placed(0, R_ONCE[2], "TestOnceCRef", ONCE, 1100.0),
        placed(0, R_GLOBE, "TestGlobeRef", GLOBE, 1200.0),
        placed_as(b"ACHR", 0, R_GUARD, "TestGuardRef", GUARD, 800.0),
    ]
    .concat();
    let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell"))]);
    let cells = [cell, group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &refs))].concat();
    [
        tes4(),
        top(b"MESG", &message),
        top(b"NOTE", &note),
        top(b"NPC_", &npc),
        top(b"MISC", &miscs),
        top(b"CONT", &cont),
        top(b"SCPT", &scripts),
        top(b"QUST", &quest),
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
    let plugins = vec![Plugin::parse(&plugin_bytes(), "CoopStoryItems.esm".into()).unwrap()];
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

fn game(f: &Fixture) -> Game<'_> {
    let world = World::new(&f.forms, &f.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&f.data, world, GameConfig::default());
    g.new_game();
    g.player_entered(Some(FormId(CELL)));
    g
}

/// What the quest counted.
fn taken(g: &Game) -> f64 {
    let index = g.data.script(FormId(S_QUEST)).and_then(|s| s.var_index("nTaken")).expect("the quest script's variable");
    g.var(InstKey::Quest { quest: FormId(QUEST) }, index).num()
}

fn messages(g: &Game) -> usize {
    g.events.iter().filter(|e| matches!(e.kind, EventKind::MessageShown { .. })).count()
}

fn caps(g: &mut Game) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, FormId(CAP)).unwrap()
}

/// The host's own player picks `r` up.
fn host_takes(g: &mut Game, r: u32) {
    g.activate(FormId::PLAYER_REF, FormId(r), ActMode::Hand).unwrap();
    assert!(g.world.peek(FormId(r)).is_some_and(|s| s.deleted()), "picked up");
}

/// A guest's take with per-player loot: the host's copy stays.
fn guest_takes(g: &mut Game, source: u32, item: u32) -> Option<bool> {
    g.guest_took(FormId(source), FormId(item), 1, Pickup::Private(1))
}

#[test]
fn taking_a_partly_counted_stack_runs_the_story_for_the_fresh_units() {
    let f = fixture();
    let mut g = game(&f);
    let (source, item) = (FormId(R_BOX), FormId(TAPE));
    g.world.add_item(source, item, 1).unwrap();
    assert_eq!(guest_takes(&mut g, R_BOX, TAPE), Some(true));
    assert_eq!(g.world.transfer(source, FormId::PLAYER_REF, item, 2).unwrap(), 2);
    g.menu_item_added(&[source], item, 2);
    assert_eq!(taken(&g), 2.0);
    assert!(g.coop_story_counted.is_empty());

    // The guest drops the counted tape and one brought from home together.
    let made = g.world.place(item, Some(FormId(CELL)), [0.0; 3], [0.0; 3], 2).unwrap();
    g.guest_put(made, item, 2);
    assert_eq!(g.coop_story_counted[&(made, item)], 1);
    host_takes(&mut g, made.0);
    assert_eq!(taken(&g), 3.0);
    assert!(g.coop_story_counted.is_empty());
}

#[test]
fn a_single_observation_spends_marks_from_every_contributing_source() {
    let f = fixture();
    let mut g = game(&f);
    let (source, item) = (FormId(R_BOX), FormId(TAPE));
    assert_eq!(guest_takes(&mut g, R_BOX, TAPE), Some(true));
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(true));
    assert_eq!(g.world.transfer(source, FormId::PLAYER_REF, item, 1).unwrap(), 1);
    g.world.activate(FormId::PLAYER_REF, FormId(R_TAPE_A)).unwrap();
    g.menu_item_added(&[source, FormId(R_TAPE_A)], item, 2);
    assert_eq!(taken(&g), 2.0);
    assert!(g.coop_story_counted.is_empty());
}

#[test]
fn a_counted_copy_keeps_direct_rewards_local_and_shares_the_nested_stage() {
    let f = fixture();
    let mut host = game(&f);
    host.coop_rewards.on = true;
    let before = host.player.xp;
    assert_eq!(guest_takes(&mut host, R_MIXED, MIXED), Some(true));
    assert_eq!(host.player.xp - before, 11.0);
    host_takes(&mut host, R_MIXED);
    assert_eq!(host.player.xp - before, 18.0);
    assert_eq!(caps(&mut host), 5);
    assert!(host.coop_rewards.gifts.is_empty());
    host.coop_rewards.send_loose_now = true;
    let awards = host.coop_rewards.due(host.frame);
    assert_eq!(awards.len(), 1);
    assert_eq!(awards[0].xp, 11.0);
}

#[test]
fn an_item_moves_a_story_by_what_its_script_does() {
    let f = fixture();
    let g = game(&f);
    assert!(g.story_item(FormId(TAPE)));
    assert!(g.story_item(FormId(MIXED)));
    assert!(!g.story_item(FormId(PLAIN)), "a message and caps are the taker's own");
    assert!(!g.story_item(FormId(CAP)), "no script");
}

#[test]
fn a_guests_take_counts_once_in_the_hosts_quest_whoever_takes_a_copy_after() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(true));
    assert_eq!(taken(&g), 1.0);
    assert!(g.player.notes.contains(&FormId(NOTE)), "the note is the host's story's too");
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, FormId(TAPE)).unwrap(), 0, "the item is the guest's");
    assert!(!g.world.peek(FormId(R_TAPE_A)).is_some_and(|s| s.deleted()), "the host's copy still lies there");
    // A second guest's copy, and the first one's again after it came back.
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(false));
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(false));
    assert_eq!(taken(&g), 1.0);
    // The host's own copy later.
    host_takes(&mut g, R_TAPE_A);
    assert_eq!(taken(&g), 1.0);
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, FormId(TAPE)).unwrap(), 1);
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(false), "the host's copy is gone");
    // Another reference of the same item is another count.
    assert_eq!(guest_takes(&mut g, R_TAPE_B, TAPE), Some(true));
    assert_eq!(taken(&g), 2.0);
}

#[test]
fn the_hosts_own_take_is_unchanged_and_a_guests_copy_after_it_counts_nothing() {
    let f = fixture();
    let mut g = game(&f);
    host_takes(&mut g, R_TAPE_A);
    assert_eq!(taken(&g), 1.0);
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(false));
    assert_eq!(taken(&g), 1.0);
    host_takes(&mut g, R_MIXED);
    assert_eq!((taken(&g), caps(&mut g), messages(&g)), (2.0, 5, 2), "the whole script, and the stage's message");
    assert!(g.coop_story_counted.is_empty());
    assert!(!serde_json::to_string(&g.snapshot()).unwrap().contains("coop_story_counted"), "nothing new in such a save");
}

#[test]
fn a_shared_item_counts_once_when_the_hosts_copy_goes_with_it() {
    let f = fixture();
    let mut g = game(&f);
    // Shared loot: the network side deleted the host's copy as it granted the take.
    g.world.set_deleted(FormId(R_TAPE_A), true).unwrap();
    assert_eq!(g.guest_took(FormId(R_TAPE_A), FormId(TAPE), 1, Pickup::Shared(0)), Some(true));
    assert_eq!(taken(&g), 1.0);
    // Counted with shared loot off, then taken again with it on: once.
    assert_eq!(guest_takes(&mut g, R_TAPE_B, TAPE), Some(true));
    g.world.set_deleted(FormId(R_TAPE_B), true).unwrap();
    assert_eq!(g.guest_took(FormId(R_TAPE_B), FormId(TAPE), 1, Pickup::Shared(0)), Some(false));
    assert_eq!(taken(&g), 2.0);
    assert!(g.coop_story_counted.is_empty(), "nothing left to remember");
}

#[test]
fn a_restored_private_stack_keeps_the_furthest_counted_unit() {
    let f = fixture();
    let mut g = game(&f);
    let (source, item) = (FormId(R_BOX), FormId(TAPE));
    g.world.add_item(source, item, 1).unwrap();
    assert_eq!(g.guest_took(source, item, 1, Pickup::Private(1)), Some(true));
    let saved = g.snapshot();
    let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
    let mut h = fnv_extender::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
    assert_eq!(h.guest_took(source, item, 1, Pickup::Private(1)), Some(false));
    assert_eq!(h.guest_took(source, item, 1, Pickup::Private(2)), Some(true));
    assert_eq!(taken(&h), 2.0);
    assert_eq!(h.coop_story_counted[&(source, item)], 2);
}

#[test]
fn a_disabled_pickup_does_not_mark_the_hosts_copy() {
    let f = fixture();
    let mut g = game(&f);
    let item = FormId(TAPE);
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(true));
    g.other.jip10.disabled_events.entry(item).or_default().insert(event::ON_ADD);
    assert_eq!(guest_takes(&mut g, R_TAPE_B, TAPE), Some(false));
    assert_eq!(g.snapshot().coop_story_counted, vec![(FormId(R_TAPE_A), item, 1)]);
    assert_eq!(g.coop_story_credit[&item], 1);
    g.other.jip10.disabled_events.remove(&item);
    host_takes(&mut g, R_TAPE_B);
    host_takes(&mut g, R_TAPE_A);
    assert_eq!(taken(&g), 2.0);
}

#[test]
fn an_item_without_a_story_does_nothing_in_the_hosts_game() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(guest_takes(&mut g, R_PLAIN, PLAIN), None);
    assert_eq!(guest_takes(&mut g, R_BROUGHT, CAP), None);
    assert_eq!((taken(&g), caps(&mut g), messages(&g)), (0.0, 0, 0));
    assert!(g.coop_story_counted.is_empty());
}

#[test]
fn a_take_of_what_the_host_does_not_hold_there_counts_nothing() {
    let f = fixture();
    let mut g = game(&f);
    // The reference is another item, the box holds no such item, and no such reference.
    for source in [R_MIXED, 0x00DE_AD00] {
        assert_eq!(guest_takes(&mut g, source, TAPE), Some(false));
    }
    assert_eq!(guest_takes(&mut g, R_BOX, MIXED), Some(false));
    assert_eq!(taken(&g), 0.0);
    assert!(g.coop_story_counted.is_empty());
}

#[test]
fn a_mixed_script_splits_the_worlds_half_for_the_guests_take_and_the_takers_for_the_hosts() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(guest_takes(&mut g, R_MIXED, MIXED), Some(true));
    assert_eq!(taken(&g), 1.0);
    assert!(g.world.is_enabled(FormId(R_BROUGHT)).unwrap(), "what the script brings in goes with the quest");
    assert_eq!(caps(&mut g), 0, "the caps are the guest's");
    assert!(g.quests.get(&FormId(QUEST)).is_some_and(|q| q.stages_done.contains(&10)));
    assert_eq!(messages(&g), 1, "not the item's message, but the stage's own script ran whole");
    // The host's own copy: its caps and message, and the story stays as it is.
    host_takes(&mut g, R_MIXED);
    assert_eq!((taken(&g), caps(&mut g)), (1.0, 5));
    assert_eq!(messages(&g), 2, "the item's message now, and the stage is not set again");
}

#[test]
fn a_take_out_of_a_container_counts_once_and_the_hosts_own_take_of_it_does_not_again() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(guest_takes(&mut g, R_BOX, TAPE), Some(true));
    assert_eq!(guest_takes(&mut g, R_BOX, TAPE), Some(false), "the box holds one");
    assert_eq!(taken(&g), 1.0);
    // The host picks another tape up from the world: its own count, the box's stays noted.
    host_takes(&mut g, R_TAPE_A);
    assert_eq!(taken(&g), 2.0);
    // The host empties the box, as its menu does; the engine then reports the item got.
    let player = FormId::PLAYER_REF;
    assert_eq!(g.world.remove_item(FormId(R_BOX), FormId(TAPE), 1).unwrap(), 1);
    g.world.add_item(player, FormId(TAPE), 1).unwrap();
    g.item_event(player, FormId(TAPE), event::ON_ADD, Some(Value::Ref(player.0)));
    assert_eq!(taken(&g), 2.0);
    assert!(g.coop_story_counted.is_empty());
}

#[test]
fn a_guests_drop_the_host_picks_up_does_not_count_again() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(true));
    let made = g.world.place(FormId(TAPE), Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
    g.guest_put(made, FormId(TAPE), 1);
    host_takes(&mut g, made.0);
    assert_eq!(taken(&g), 1.0);
}

/// What a guest drops here, made in the host's world.
fn guest_drops(g: &mut Game, item: u32) -> FormId {
    let made = g.world.place(FormId(item), Some(FormId(CELL)), [0.0; 3], [0.0; 3], 1).unwrap();
    g.guest_put(made, FormId(item), 1);
    made
}

#[test]
fn a_guests_drop_no_take_counted_counts_when_the_host_picks_it_up() {
    let f = fixture();
    let mut g = game(&f);
    // Bought, given or brought along: the story has not seen it.
    let made = guest_drops(&mut g, TAPE);
    assert!(g.coop_story_counted.is_empty());
    host_takes(&mut g, made.0);
    assert_eq!(taken(&g), 1.0);
    // One take counted, two dropped: one of them is new.
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(true));
    let (one, two) = (guest_drops(&mut g, TAPE), guest_drops(&mut g, TAPE));
    host_takes(&mut g, one.0);
    assert_eq!(taken(&g), 2.0);
    host_takes(&mut g, two.0);
    assert_eq!(taken(&g), 3.0);
}

#[test]
fn a_counted_drop_another_guest_takes_and_drops_again_stays_counted() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(true));
    let made = guest_drops(&mut g, TAPE);
    // The network side deleted it as it granted the take.
    g.world.set_deleted(made, true).unwrap();
    g.guest_took_drop(made, FormId(TAPE));
    let again = guest_drops(&mut g, TAPE);
    host_takes(&mut g, again.0);
    assert_eq!(taken(&g), 1.0);
    assert!(g.coop_story_credit.is_empty());
}

#[test]
fn a_script_that_guards_itself_counts_two_placed_items_once_in_any_order() {
    let f = fixture();
    // Guests take both.
    let mut g = game(&f);
    guest_takes(&mut g, R_MIXED, MIXED);
    guest_takes(&mut g, R_MIXED_B, MIXED);
    assert_eq!((taken(&g), caps(&mut g)), (1.0, 0));
    // The host first, then a guest.
    let mut g = game(&f);
    host_takes(&mut g, R_MIXED);
    guest_takes(&mut g, R_MIXED_B, MIXED);
    assert_eq!((taken(&g), caps(&mut g)), (1.0, 5));
    // A guest first, then the host: the host's player still gets its caps, once.
    let mut g = game(&f);
    guest_takes(&mut g, R_MIXED, MIXED);
    host_takes(&mut g, R_MIXED_B);
    assert_eq!((taken(&g), caps(&mut g)), (1.0, 5));
    host_takes(&mut g, R_MIXED);
    assert_eq!((taken(&g), caps(&mut g)), (1.0, 5));
    assert!(g.coop_story_locals.is_empty(), "both read the same again");
}

/// What the quest counts after three copies of the once item are taken, by a guest where
/// `guests` says so, with `held` more in the host player's inventory from before.
fn once_counted(f: &Fixture, guests: [bool; 3], held: i32) -> f64 {
    let mut g = game(f);
    if held > 0 {
        g.world.add_item(FormId::PLAYER_REF, FormId(ONCE), held).unwrap();
    }
    for (r, guest) in R_ONCE.into_iter().zip(guests) {
        if guest {
            guest_takes(&mut g, r, ONCE);
        } else {
            host_takes(&mut g, r);
        }
    }
    assert!(held > 0 || g.coop_story_credit.is_empty(), "no guest holds one that removed itself");
    taken(&g)
}

#[test]
fn a_script_that_guards_and_removes_itself_counts_each_copy_as_in_single_player() {
    let f = fixture();
    let alone = once_counted(&f, [false; 3], 0);
    assert_eq!(alone, 3.0, "each copy starts afresh, and nothing after the removal runs");
    for mix in 1..8u8 {
        let guests = [mix & 1 != 0, mix & 2 != 0, mix & 4 != 0];
        assert_eq!(once_counted(&f, guests, 0), alone, "guests took {guests:?}");
    }
}

#[test]
fn a_guard_stays_set_while_the_host_still_has_one_of_the_item() {
    let f = fixture();
    let alone = once_counted(&f, [false; 3], 1);
    assert_eq!(alone, 1.0, "the copy left keeps the variables");
    for guests in [[true, false, false], [true, true, false], [false, true, true]] {
        assert_eq!(once_counted(&f, guests, 1), alone, "guests took {guests:?}");
    }
}

#[test]
fn the_hosts_own_copy_of_a_counted_item_removes_itself_and_counts_nothing() {
    let f = fixture();
    let mut g = game(&f);
    guest_takes(&mut g, R_ONCE[0], ONCE);
    host_takes(&mut g, R_ONCE[0]);
    assert_eq!(taken(&g), 1.0);
    assert_eq!(g.world.item_count(FormId::PLAYER_REF, FormId(ONCE)).unwrap(), 0);
    // The next copy is new to both.
    host_takes(&mut g, R_ONCE[1]);
    assert_eq!(taken(&g), 2.0);
}

#[test]
fn a_thing_the_script_puts_up_is_put_up_once() {
    let f = fixture();
    let mut g = game(&f);
    let made = |g: &Game| g.world.created().filter(|(_, s)| s.base == FormId(BOX)).map(|(_, s)| s.pos[0]).collect::<Vec<_>>();
    assert_eq!(guest_takes(&mut g, R_GLOBE, GLOBE), Some(true));
    assert_eq!(made(&g), vec![50.0], "made and moved to its place");
    assert_eq!(caps(&mut g), 0);
    host_takes(&mut g, R_GLOBE);
    assert_eq!(made(&g), vec![50.0], "not a second one");
    assert_eq!(caps(&mut g), 5, "the caps are the host's too");
}

#[test]
fn a_call_that_names_the_player_is_the_takers_unless_the_player_is_only_the_killer() {
    let f = fixture();
    let mut g = game(&f);
    let x = |g: &mut Game| g.world.get(FormId(R_PLAIN)).unwrap().pos[0];
    assert_eq!(guest_takes(&mut g, R_CALLER, CALLER), Some(true));
    assert_eq!(taken(&g), 1.0);
    assert_eq!(x(&mut g), 300.0, "not moved to the host's player");
    assert!(g.is_dead(FormId(R_GUARD)), "the kill goes with the story");
    host_takes(&mut g, R_CALLER);
    assert_eq!(taken(&g), 1.0);
    assert_ne!(x(&mut g), 300.0, "moved to the host's player, who has the item now");
}

#[test]
fn the_count_and_what_was_counted_come_back_from_the_hosts_save() {
    let f = fixture();
    let mut g = game(&f);
    assert_eq!(guest_takes(&mut g, R_TAPE_A, TAPE), Some(true));
    assert_eq!(guest_takes(&mut g, R_MIXED, MIXED), Some(true));
    let text = serde_json::to_string(&g.snapshot()).unwrap();
    let saved: GameSnapshot = serde_json::from_str(&text).unwrap();
    let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
    let mut h = fnv_extender::restore(&f.data, world, GameConfig::default(), &saved).unwrap();
    assert_eq!(taken(&h), 2.0);
    assert_eq!(guest_takes(&mut h, R_TAPE_A, TAPE), Some(false), "a guest that comes back takes its copy again");
    host_takes(&mut h, R_TAPE_A);
    guest_takes(&mut h, R_MIXED_B, MIXED);
    assert_eq!(taken(&h), 2.0, "the script's own guard came back too");
    let made = guest_drops(&mut h, TAPE);
    host_takes(&mut h, made.0);
    assert_eq!(taken(&h), 2.0, "and so did what the guests hold counted");
}
