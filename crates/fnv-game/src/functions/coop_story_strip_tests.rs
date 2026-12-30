//! Dead Money's strip and its way out in co-op, run as the scripts run them
//! (`player.RemoveAllItems <container>` and back), over a made-up plugin: what the host
//! tells its guests, what a guest's game holds, and that each happens once. The same over
//! the game's own records is `tests/coop_quest_items_data.rs`.

use crate::common::*;
use crate::game::{Game, GameConfig, RunCtx};
use crate::GameData;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const BOX: u32 = 0x901;
const GEAR: FormId = FormId(0x902);
const COLLAR: FormId = FormId(0x903);
const CELL: u32 = 0x904;
const LOCKER: FormId = FormId(0x910);
const STASH: FormId = FormId(0x911);
const ME: FormId = FormId::PLAYER_REF;

const STRIP: &str = "player.RemoveAllItems TestLockerRef";
const WAY_OUT: &str = "TestLockerRef.RemoveAllItems player";

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let misc = |id: FormId, edid: &str| record(b"MISC", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"DATA", vec![0; 8])]);
    let placed = |id: FormId, edid: &str| record(b"REFR", 0x400, id.0, &[sub(b"EDID", z(edid)), sub(b"NAME", BOX.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let refs = [placed(LOCKER, "TestLockerRef"), placed(STASH, "TestStashRef")].concat();
    let cell = [
        record(b"CELL", 0, CELL, &[sub(b"EDID", z("TestCell")), sub(b"DATA", vec![1])]),
        group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 8, &refs)),
    ]
    .concat();
    let bytes = [
        tes4(),
        top(b"NPC_", &record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))])),
        top(b"MISC", &[misc(GEAR, "TestGear"), misc(COLLAR, "NVDLC01ExplosiveCollar")].concat()),
        top(b"CONT", &record(b"CONT", 0, BOX, &[sub(b"EDID", z("TestBox"))])),
        top(b"CELL", &cell),
    ]
    .concat();
    let plugins = [Plugin::parse(&bytes, "StoryStrip.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let mut data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    data.edids.insert("nvdlc01playerequipmentcontainerref".into(), LOCKER);
    Fixture { data, forms, refs }
}

/// A game whose player carries three of the gear.
fn game(f: &Fixture) -> Game<'_> {
    let mut g = Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig::default());
    g.world.add_item(ME, GEAR, 3).unwrap();
    g
}

fn host(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    // Set by the engine while a guest is in.
    g.coop_effects = Some(Vec::new());
    g
}

fn guest(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    g.coop_guest = true;
    g
}

fn run(g: &mut Game, line: &str) {
    g.run_query(&format!("Begin Function {{ }}\n{line}\nEnd\n"), RunCtx::default()).unwrap();
}

fn count(g: &mut Game, of: FormId, item: FormId) -> i32 {
    g.world.item_count(of, item).unwrap()
}

#[test]
fn a_solo_weapon_check_keeps_the_late_join_verdict_without_queuing_a_party() {
    let f = fixture();
    let check = "player.RemoveAllTypedItems TestStashRef 1 1 40";
    let mut g = game(&f);
    run(&mut g, check);
    assert!(g.coop_checkpoints.is_empty());
    assert!(g.coop_host_checked(STASH), "even an empty check counts for a late joiner");
    g.coop_effects = Some(Vec::new());
    run(&mut g, "TestStashRef.RemoveAllTypedItems player 1 1 40");
    assert_eq!(std::mem::take(&mut g.coop_checkpoints), [(STASH, -1, None, true)]);
    assert!(!g.coop_host_checked(STASH));
    run(&mut g, check);
    assert_eq!(g.coop_checkpoints, [(STASH, 40, None, false)]);
}

#[test]
fn the_hosts_strip_and_its_way_out_are_told_once_each() {
    let f = fixture();
    let mut g = host(&f);
    run(&mut g, STRIP);
    assert_eq!((count(&mut g, ME, GEAR), count(&mut g, LOCKER, GEAR)), (0, 3), "the host's own strip is the script's");
    assert_eq!(std::mem::take(&mut g.coop_checkpoints), [(LOCKER, -1, None, false)]);
    run(&mut g, WAY_OUT);
    assert_eq!((count(&mut g, ME, GEAR), count(&mut g, LOCKER, GEAR)), (3, 0));
    assert_eq!(std::mem::take(&mut g.coop_checkpoints), [(LOCKER, -1, None, true)]);
}

#[test]
fn an_empty_ordinary_strip_has_no_party_but_the_bunker_still_needs_a_hold() {
    let f = fixture();
    let mut g = host(&f);
    g.strip_containers = Some([STASH].into());
    g.world.set_quest_object(GEAR, true);
    run(&mut g, "player.RemoveAllItems TestStashRef");
    assert_eq!(count(&mut g, ME, GEAR), 3);
    assert!(g.coop_checkpoints.is_empty());
    assert!(g.coop_checkpoint_holds.contains(&STASH), "a local guest strip can still be returned");
    run(&mut g, STRIP);
    assert_eq!(g.coop_checkpoints, [(LOCKER, -1, None, false)]);
}

#[test]
fn a_host_that_loaded_since_the_strip_still_tells_its_way_out() {
    let f = fixture();
    let mut g = host(&f);
    g.world.add_item(LOCKER, GEAR, 1).unwrap();
    assert!(g.coop_checkpoint_holds.is_empty(), "a loaded run has no record of the strip");
    run(&mut g, WAY_OUT);
    assert_eq!(g.coop_checkpoints, [(LOCKER, -1, None, true)]);
}

#[test]
fn a_game_with_no_guest_tells_nothing_and_moves_the_same_items() {
    let f = fixture();
    let mut g = game(&f);
    run(&mut g, STRIP);
    assert_eq!((count(&mut g, ME, GEAR), count(&mut g, LOCKER, GEAR)), (0, 3));
    run(&mut g, WAY_OUT);
    assert_eq!((count(&mut g, ME, GEAR), count(&mut g, LOCKER, GEAR)), (3, 0));
    assert!(g.coop_checkpoints.is_empty() && g.coop_checkpoint_holds.is_empty() && g.coop_checked.is_empty());
}

#[test]
fn putting_everything_into_another_container_takes_no_guests_gear() {
    let f = fixture();
    for line in ["player.RemoveAllItems TestStashRef", "player.RemoveAllTypedItems TestStashRef 1 1"] {
        let mut g = host(&f);
        run(&mut g, line);
        assert_eq!(count(&mut g, STASH, GEAR), 3, "{line}");
        assert!(g.coop_checkpoints.is_empty(), "{line}");
    }
}

#[test]
fn a_guest_is_stripped_once_whichever_of_its_script_and_the_hosts_word_comes_first() {
    let f = fixture();
    for host_first in [true, false] {
        let mut g = guest(&f);
        if host_first {
            assert_eq!(g.coop_check_in(LOCKER, -1, None), 3);
        } else {
            run(&mut g, STRIP);
        }
        assert_eq!((count(&mut g, ME, GEAR), count(&mut g, LOCKER, GEAR)), (0, 0), "held by its game, not in its copy of the host's container");
        // This fixture has no compiled strip script. The named locker is still no casino.
        assert!(g.coop_weapon_holds().is_empty());
        // What the story hands out next is not swept in by the strip coming again.
        g.world.add_item(ME, COLLAR, 1).unwrap();
        run(&mut g, STRIP);
        assert_eq!(count(&mut g, ME, COLLAR), 1, "host first: {host_first}");
        // The way out, by its own script and by the host's word: the gear once, the collar gone.
        run(&mut g, WAY_OUT);
        assert_eq!(g.coop_check_out_at_way_out(LOCKER), 0);
        assert_eq!((count(&mut g, ME, GEAR), count(&mut g, ME, COLLAR)), (3, 0), "host first: {host_first}");
        // A repeat takes neither a collar the guest comes by later nor the host's items.
        g.world.add_item(ME, COLLAR, 1).unwrap();
        g.world.add_item(LOCKER, GEAR, 5).unwrap();
        run(&mut g, WAY_OUT);
        assert_eq!((count(&mut g, ME, GEAR), count(&mut g, ME, COLLAR), count(&mut g, LOCKER, GEAR)), (3, 1, 5));
        assert!(g.coop_checkpoints.is_empty(), "only a host tells");
    }
}

/// The hold gives the gear back; were the strip also counted as the host's story, the
/// guest's save would give it back a second time.
#[test]
fn a_guests_own_strip_is_not_given_back_a_second_time_by_its_save() {
    let f = fixture();
    let mut g = guest(&f);
    run(&mut g, STRIP);
    assert_eq!(g.coop_check_out_on_leave(), (3, false));
    let mut save = g.snapshot();
    g.coop_story_to_undo().undo_on(&mut save);
    let held = save.sim.refs[&ME].inventory.as_ref().map_or(0, |i| i.count(GEAR));
    assert_eq!(held, 3);
}

#[test]
fn a_closed_locker_cannot_wait_for_an_ended_quest() {
    let mut f = fixture();
    let q = FormId(0x955);
    f.data.edids.insert("vms55".into(), q);
    f.data.edids.insert("hvstripcontainer".into(), STASH);
    for failed in [false, true] {
        let mut g = game(&f);
        g.player.claims.stages.entry(q).or_default().push(crate::coop_joint::ClaimedStage { stage: 1, line: None });
        g.player.claims.order.push(q);
        g.quest(q).failed = failed;
        g.quest(q).completed = !failed;
        assert_eq!(g.coop_check_in(STASH, -1, None), 3);
        g.replay_claims();
        g.world.set_enabled(STASH, true).unwrap();
        assert_eq!(g.coop_check_out_on_solo_load(false), 0);
        assert!(g.coop_checked.contains_key(&STASH));
        g.world.set_enabled(STASH, false).unwrap();
        assert!(!g.world.peek(STASH).is_some_and(|s| s.enabled()));
        assert_eq!(g.coop_check_out_on_solo_load(false), 3);
        assert_eq!(g.coop_check_out_on_solo_load(false), 0);
        assert_eq!(count(&mut g, ME, GEAR), 3);
    }
}

#[test]
fn a_strip_in_flight_uses_the_latest_choice() {
    let f = fixture();
    let mut g = guest(&f);
    g.player.quest_sync.on = Some(true);
    assert!(g.coop_accepts_strip(STASH));
    for on in [Some(false), None] {
        g.player.quest_sync.on = on;
        assert!(!g.coop_accepts_strip(STASH));
        assert!(g.coop_accepts_strip(LOCKER));
    }
}

#[test]
fn a_local_strip_respects_sharing_except_at_the_add_on() {
    let f = fixture();
    for on in [Some(false), None, Some(true)] {
        let mut g = guest(&f);
        g.strip_containers = Some([STASH, LOCKER].into());
        g.player.quest_sync.on = on;
        run(&mut g, "player.RemoveAllItems TestStashRef");
        assert_eq!(g.coop_checked.contains_key(&STASH), on == Some(true));
        assert_eq!(count(&mut g, ME, GEAR), if on == Some(true) { 0 } else { 3 });
        assert_eq!(count(&mut g, STASH, GEAR), 0);
        g.coop_check_out(STASH);
        run(&mut g, STRIP);
        assert_eq!(count(&mut g, ME, GEAR), 0);
        assert_eq!(g.coop_check_out(LOCKER), 3);
    }
}

#[test]
fn a_lent_collar_comes_off_only_once_at_the_way_out() {
    let f = fixture();
    for granted in [false, true] {
        let mut g = guest(&f);
        assert_eq!(g.coop_check_in(LOCKER, -1, None), 3);
        g.world.add_item(ME, COLLAR, 2).unwrap();
        let copies = if granted { 2 } else { 1 };
        g.coop_checkpoint_gear.insert(LOCKER, vec![(COLLAR, 1); copies]);
        g.coop_checkpoint_lent.insert(COLLAR);
        g.coop_loan_stacks.insert(COLLAR, vec![1]);
        assert_eq!(g.coop_check_out_at_way_out(LOCKER), 3);
        assert_eq!(g.coop_check_out_at_way_out(LOCKER), 0);
        assert_eq!(count(&mut g, ME, COLLAR), if granted { 0 } else { 1 });
    }
}

#[test]
fn a_guest_on_a_link_without_checkpoints_keeps_its_gear() {
    let f = fixture();
    let mut g = guest(&f);
    g.coop_skip_weapon_checks = true;
    g.world.add_item(LOCKER, GEAR, 5).unwrap();
    run(&mut g, STRIP);
    run(&mut g, WAY_OUT);
    assert_eq!((count(&mut g, ME, GEAR), count(&mut g, LOCKER, GEAR)), (3, 5));
    assert!(g.coop_checked.is_empty());
}
