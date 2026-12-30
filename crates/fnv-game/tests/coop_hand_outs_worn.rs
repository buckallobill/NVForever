//! A co-op guest wears what the host's quest script handed out and equipped in one stage
//! (`Game::coop_wear_hand_outs`), locked on as on the host's player, and never keeps a lock
//! of the host's story in its own save. A synthetic plugin built in memory; no game data.

use crate::common;

use common::*;
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop::HostQuestState;
use fnv_game::coop_joint::ClaimedStage;
use fnv_game::coop_rewards::Gift;
use fnv_game::game::{Game, GameConfig, GameSnapshot};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::world::EquipLock;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const Q: FormId = FormId(0x900);
/// Hands the same items out: one given by a single quest would be a unique reward, which a
/// guest gets only with a claim (`fnv_game::coop_uniques`).
const OTHER: FormId = FormId(0x901);
const SUIT: FormId = FormId(0xA00);
const COLLAR: FormId = FormId(0xA01);
const ME: FormId = FormId::PLAYER_REF;
const STAGE: i32 = 5;
const CELLS_PER_GRANT: i32 = 17;

const ADD_ITEM: u16 = 0x1002;
const EQUIP_ITEM: u16 = 0x10EE;

/// `player.<op> <ref slot> <number>`; reference 1 is the player.
fn call(op: u16, slot: u16, n: i32) -> Vec<u8> {
    let params = [le16(2), vec![b'r'], le16(slot), vec![b'n'], n.to_le_bytes().to_vec()].concat();
    [le16(0x1C), le16(1), st(op, &params)].concat()
}

fn quest(id: FormId, edid: &str) -> Vec<u8> {
    quest_giving(id, edid, SUIT, COLLAR, None)
}

/// A quest whose stage gives and equips the suit, and the collar with NoUnequipFlag 1; and
/// optionally gives a stack of cells.
fn quest_giving(id: FormId, edid: &str, suit: FormId, collar: FormId, cells: Option<FormId>) -> Vec<u8> {
    let mut body = [call(ADD_ITEM, 2, 1), call(ADD_ITEM, 3, 1), call(EQUIP_ITEM, 2, 0), call(EQUIP_ITEM, 3, 1)].concat();
    let mut refs = vec![ME.0, suit.0, collar.0];
    if let Some(cells) = cells {
        body.extend(call(ADD_ITEM, 4, CELLS_PER_GRANT));
        refs.push(cells.0);
    }
    let mut subs = vec![sub(b"EDID", z(edid)), sub(b"DATA", vec![0; 8]), sub(b"INDX", (STAGE as i16).to_le_bytes().to_vec()), sub(b"QSDT", vec![0])];
    subs.extend(unit(0, &body, &[], &refs));
    record(b"QUST", 0, id.0, &subs)
}

fn armour(id: FormId, edid: &str, slots: u32) -> Vec<u8> {
    let data = [u32s(&[1, 100]), 1f32.to_le_bytes().to_vec()].concat();
    record(b"ARMO", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"BMDT", [u32s(&[slots]), vec![0; 4]].concat()), sub(b"DATA", data)])
}

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let bytes = [
        tes4(),
        top(b"ARMO", &[armour(SUIT, "TestSuit", 1 << 2), armour(COLLAR, "TestCollar", 1 << 1)].concat()),
        top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))])),
        top(b"QUST", &[quest(Q, "TestQuest"), quest(OTHER, "TestOtherQuest")].concat()),
    ]
    .concat();
    build(&[Plugin::parse(&bytes, "Worn.esm".into()).unwrap()])
}

fn build(plugins: &[Plugin]) -> Fixture {
    let lo = LoadOrder::new(plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    let mut g = fnv_extender::new_game(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..GameConfig::default() });
    g.new_game();
    g
}

/// The add-on's items, quest and strip container: the second plugin's.
const LENT_SUIT: FormId = FormId(0x0100_0A00);
const LENT_COLLAR: FormId = FormId(0x0100_0A01);
const LENT_CELLS: FormId = FormId(0x0100_0A02);
const ADD_ON_QUEST: FormId = FormId(0x0100_0900);
const WAY_OUT_QUEST: FormId = FormId(0x0100_0901);
const TRAP_QUEST: FormId = FormId(0x0100_0902);
const STRIP: FormId = FormId(0x0100_0B00);

/// The quest and items in an add-on over an empty master, as Dead Money's bunker has them
/// (its quests by the Editor IDs the game looks them up with).
fn add_on() -> Fixture {
    let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
    let head = record(b"TES4", 1, 0, &[sub(b"HEDR", hedr), sub(b"MAST", z("Base.esm")), sub(b"DATA", vec![0; 8])]);
    let base = [tes4(), top(b"NPC_", &record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player"))]))].concat();
    let bytes = [
        head,
        top(b"ARMO", &[armour(LENT_SUIT, "TestSuit", 1 << 2), armour(LENT_COLLAR, "TestCollar", 1 << 1)].concat()),
        top(b"AMMO", &record(b"AMMO", 0, LENT_CELLS.0, &[sub(b"EDID", z("TestCells"))])),
        top(
            b"QUST",
            &[
                quest_giving(ADD_ON_QUEST, "NVDLC01MQ01", LENT_SUIT, LENT_COLLAR, Some(LENT_CELLS)),
                record(b"QUST", 0, WAY_OUT_QUEST.0, &[sub(b"EDID", z("NVDLC01MQ03")), sub(b"DATA", vec![0; 8])]),
                record(b"QUST", 0, TRAP_QUEST.0, &[sub(b"EDID", z("NVDLC01MQ00")), sub(b"DATA", vec![0; 8])]),
            ]
            .concat(),
        ),
    ]
    .concat();
    let mut f = build(&[Plugin::parse(&base, "Base.esm".into()).unwrap(), Plugin::parse(&bytes, "AddOn.esm".into()).unwrap()]);
    // The strip's container, by the Editor ID the game finds it with (`Game::coop_dead_money_strip`).
    f.data.edids.insert("nvdlc01playerequipmentcontainerref".into(), STRIP);
    f
}

/// A guest that shares no quest progress, its own suit handed over at the add-on's strip.
fn stripped_unsynced(f: &Fixture) -> Game<'_> {
    let mut g = guest(f);
    g.player.quest_sync.on = Some(false);
    g.strip_containers = Some([STRIP].into());
    g.world.add_item(ME, LENT_SUIT, 1).unwrap();
    assert_eq!(g.coop_check_in(STRIP, -1, None), 1);
    g
}

fn guest(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    g.coop_guest = true;
    g
}

/// The host sets the stage: its hand-outs, and what its scripts put on it.
fn host_stage(f: &Fixture) -> (Vec<Gift>, Vec<(FormId, bool)>) {
    let mut host = game(f);
    host.coop_rewards.on = true;
    host.set_stage(Q, STAGE);
    let gifts = std::mem::take(&mut host.coop_rewards.gifts);
    let gear = host.story_gear();
    assert_eq!(gifts.iter().map(|g| (g.item, g.quest, g.stage)).collect::<Vec<_>>(), [(SUIT, Some(Q), Some(STAGE)), (COLLAR, Some(Q), Some(STAGE))]);
    assert_eq!(gear, [(SUIT, false), (COLLAR, true)]);
    (gifts, gear)
}

/// The guest takes every hand-out; how many of each it was given.
fn take(g: &mut Game, gifts: &[Gift]) -> Vec<i32> {
    let mut last = None;
    gifts.iter().map(|gift| g.take_coop_gift(gift, &mut last).unwrap()).collect()
}

fn worn(g: &Game, item: FormId) -> bool {
    g.world.peek(ME).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.is_equipped(item))
}

fn count(g: &mut Game, item: FormId) -> i32 {
    g.world.item_count(ME, item).unwrap()
}

/// The guest's own save, as leaving writes it.
fn saved(g: &Game) -> GameSnapshot {
    let mut s = g.snapshot();
    g.coop_story_to_undo().undo_on(&mut s);
    s
}

#[test]
fn a_failed_inventory_add_does_not_mark_the_stage_as_received() {
    let f = fixture();
    let mut g = guest(&f);
    let missing = Gift { batch: 1, item: FormId(0xB99), count: 1, quest: Some(Q), stage: Some(STAGE) };
    assert!(g.take_coop_gift(&missing, &mut None).is_err());
    g.coop_guest = false;
    g.player.claims.stages.entry(Q).or_default().push(ClaimedStage { stage: STAGE, line: None });
    g.player.claims.order.push(Q);
    g.replay_claims();
    assert_eq!((count(&mut g, SUIT), count(&mut g, COLLAR)), (0, 0));
    for _ in 0..2 {
        g.set_stage(Q, STAGE);
        assert_eq!((count(&mut g, SUIT), count(&mut g, COLLAR)), (1, 1));
    }
}

#[test]
fn a_hand_out_the_same_stage_equips_is_worn_and_locked_on_the_guest_too() {
    let f = fixture();
    let (gifts, gear) = host_stage(&f);
    let mut g = guest(&f);
    // The host's word and its hand-outs travel apart: the word first equips nothing.
    g.coop_wear_hand_outs(&gear);
    assert_eq!((count(&mut g, SUIT), count(&mut g, COLLAR)), (0, 0));
    assert_eq!(take(&mut g, &gifts), [1, 1]);
    assert!(!worn(&g, SUIT) && !worn(&g, COLLAR));
    g.coop_wear_hand_outs(&gear);
    assert!(worn(&g, SUIT) && worn(&g, COLLAR));
    assert_eq!((g.world.equip_lock(ME, SUIT), g.world.equip_lock(ME, COLLAR)), (None, Some(EquipLock::NoUnequip)));
    assert!(g.world.unequip(ME, COLLAR).is_err(), "locked on");
    // The suit is not locked: taken off by hand it stays off.
    g.world.unequip(ME, SUIT).unwrap();
    g.coop_wear_hand_outs(&gear);
    assert!(!worn(&g, SUIT) && worn(&g, COLLAR));
    assert_eq!((count(&mut g, SUIT), count(&mut g, COLLAR)), (1, 1));
}

#[test]
fn the_lock_stays_while_the_hosts_does_and_goes_with_it() {
    let f = fixture();
    let (gifts, gear) = host_stage(&f);
    let mut g = guest(&f);
    take(&mut g, &gifts);
    g.coop_wear_hand_outs(&gear);
    g.time += 600.0;
    g.coop_wear_hand_outs(&gear);
    // One older word without it takes nothing off.
    g.time += 1.0;
    g.coop_wear_hand_outs(&[]);
    assert_eq!(g.world.equip_lock(ME, COLLAR), Some(EquipLock::NoUnequip));
    // The host's script took its own off.
    g.time += 5.0;
    g.coop_wear_hand_outs(&[(SUIT, false)]);
    assert!(!worn(&g, COLLAR) && worn(&g, SUIT));
    assert_eq!(g.world.equip_lock(ME, COLLAR), None);
    assert_eq!(count(&mut g, COLLAR), 1);
    assert!(!g.coop_hand_outs_wait());
}

#[test]
fn an_unlocked_host_sample_releases_only_the_tracked_lock_and_leaves_the_item_on() {
    let f = fixture();
    let (gifts, gear) = host_stage(&f);
    let mut g = guest(&f);
    take(&mut g, &gifts);
    g.coop_wear_hand_outs(&gear);
    assert_eq!(g.world.equip_lock(ME, COLLAR), Some(EquipLock::NoUnequip));
    g.world.lock_equip(ME, SUIT, Some(EquipLock::NoUnequip)).unwrap();
    for _ in 0..2 {
        g.time += 6.0;
        g.coop_wear_hand_outs(&[(SUIT, false), (COLLAR, false)]);
        assert!(worn(&g, COLLAR));
        assert_eq!(g.world.equip_lock(ME, COLLAR), None);
        assert_eq!(g.world.equip_lock(ME, SUIT), Some(EquipLock::NoUnequip));
        assert!(g.story_gear().contains(&(COLLAR, false)));
        assert!(!g.coop_story.locked.contains(&COLLAR) && !g.coop_hand_outs_wait());
    }
}

#[test]
fn a_vetoed_hand_out_removal_keeps_save_cleanup_and_retries_until_unlocked() {
    let f = fixture();
    let (gifts, gear) = host_stage(&f);
    let mut g = guest(&f);
    take(&mut g, &gifts);
    g.coop_wear_hand_outs(&gear);
    g.player.claims.stages.entry(Q).or_default().push(ClaimedStage { stage: STAGE, line: None });
    g.run_query(
        r#"Begin Function {}
SetModLocalData "keepWorn" 1
SetEventHandlerAlt "ShowOff:OnPreActivateInventoryItemAlt" (Begin Function {ref baseItem, ref itemRef, int allowed, int key, int eq}
if eval (GetModLocalData "keepWorn")
SetFunctionValue 0
endif
End) 0::player 1::TestCollar
End"#,
        Default::default(),
    )
    .unwrap();
    for _ in 0..2 {
        g.time += 6.0;
        g.coop_wear_hand_outs(&[]);
        assert!(worn(&g, COLLAR));
        assert_eq!(g.world.equip_lock(ME, COLLAR), Some(EquipLock::NoUnequip));
        assert!(g.coop_hand_outs_wait() && g.coop_story.locked.contains(&COLLAR));
        let save = saved(&g);
        let player = &save.sim.refs[&ME];
        assert!(!player.equip_locks.contains_key(&COLLAR));
        assert!(player.inventory.as_ref().is_some_and(|inv| inv.count(COLLAR) == 1 && !inv.is_equipped(COLLAR)));
    }
    g.run_query("Begin Function {}\nSetModLocalData \"keepWorn\" 0\nEnd", Default::default()).unwrap();
    g.time += 6.0;
    g.coop_wear_hand_outs(&[]);
    assert!(!worn(&g, COLLAR));
    assert_eq!(g.world.equip_lock(ME, COLLAR), None);
    assert!(!g.coop_hand_outs_wait() && !g.coop_story.locked.contains(&COLLAR));
}

#[test]
fn only_earned_hand_outs_survive_a_save_in_a_locker() {
    let f = fixture();
    let (gifts, _) = host_stage(&f);
    let mut g = guest(&f);
    assert_eq!(take(&mut g, &gifts), [1, 1]);
    assert_eq!(g.coop_check_in(STRIP, 24, None), 2);
    let mut back = reloaded(&f, &g);
    assert_eq!(back.coop_check_out_all(), 0);
    assert_eq!((count(&mut back, SUIT), count(&mut back, COLLAR)), (0, 0));
    g.player.claims.stages.entry(Q).or_default().push(ClaimedStage { stage: STAGE, line: None });
    assert_eq!(reloaded(&f, &g).coop_check_out_all(), 2);
    assert_eq!(g.coop_checked[&STRIP].len(), 2, "saving leaves the live hold alone");

    // A later unclaimed gift of the same form cannot use the first
    // stage's deposit once the guest has earned that stage.
    let mut later = gifts[0];
    later.quest = Some(OTHER);
    assert_eq!(take(&mut g, &[later]), [1]);
    g.world.remove_item(ME, SUIT, 1).unwrap();
    assert_eq!(reloaded(&f, &g).coop_check_out_all(), 2);

    let mut g = guest(&f);
    g.world.add_item(ME, SUIT, 1).unwrap();
    assert_eq!(g.coop_check_in(STRIP, 24, None), 1);
    assert_eq!(take(&mut g, &gifts), [1, 1]);
    g.world.remove_item(ME, SUIT, 1).unwrap();
    let mut back = reloaded(&f, &g);
    assert_eq!(back.coop_check_out_all(), 1);
    assert_eq!(count(&mut back, SUIT), 1, "the personal suit predates the gift");
}

#[test]
fn a_locked_hand_out_never_stays_locked_in_the_guests_own_save() {
    let f = fixture();
    let (gifts, gear) = host_stage(&f);
    let mut g = guest(&f);
    take(&mut g, &gifts);
    g.coop_wear_hand_outs(&gear);
    // Nothing shared: the save has neither the item nor the lock.
    let s = saved(&g);
    let me = &s.sim.refs[&ME];
    assert_eq!(me.inventory.as_ref().map_or(0, |i| i.count(COLLAR)), 0);
    assert!(me.equip_locks.is_empty(), "{:?}", me.equip_locks);
    // The stage claimed: the save keeps the item, off and unlocked.
    g.player.claims.stages.entry(Q).or_default().push(ClaimedStage { stage: STAGE, line: None });
    g.player.claims.order.push(Q);
    let s = saved(&g);
    let me = &s.sim.refs[&ME];
    assert!(me.inventory.as_ref().is_some_and(|i| i.count(COLLAR) == 1 && !i.is_equipped(COLLAR)));
    assert!(me.equip_locks.is_empty(), "{:?}", me.equip_locks);
    assert!(worn(&g, COLLAR), "the running game is as it was");
}

#[test]
fn a_checkpoint_obeys_runtime_armour_flags_and_clears_departing_locks() {
    let f = fixture();
    let mut g = guest(&f);
    g.world.add_item(ME, SUIT, 1).unwrap();
    g.world.add_item(ME, COLLAR, 1).unwrap();
    g.world.mutate_item_override(SUIT, |o| o.non_playable = Some(true));
    for item in [SUIT, COLLAR] {
        g.world.lock_equip(ME, item, Some(EquipLock::NoEquip)).unwrap();
    }
    assert_eq!(g.coop_check_in(STRIP, 24, None), 1);
    assert_eq!(count(&mut g, SUIT), 1);
    assert_eq!(g.world.equip_lock(ME, SUIT), Some(EquipLock::NoEquip));
    assert_eq!(g.world.equip_lock(ME, COLLAR), None);
    assert_eq!(g.coop_check_out(STRIP), 1);
    assert_eq!(count(&mut g, COLLAR), 1);
}

#[test]
fn a_hand_out_the_guest_did_not_take_is_not_equipped() {
    let f = fixture();
    let (gifts, gear) = host_stage(&f);
    // It has its own already: refused, and its own stays off and free.
    let mut g = guest(&f);
    for item in [SUIT, COLLAR] {
        g.world.add_item(ME, item, 1).unwrap();
    }
    assert_eq!(take(&mut g, &gifts), [0, 0]);
    g.coop_wear_hand_outs(&gear);
    assert!(!worn(&g, SUIT) && !worn(&g, COLLAR) && g.world.equip_lock(ME, COLLAR).is_none());
    // Sharing off: the engine takes no hand-out (`Game::coop_takes_quest`), so the host's
    // word equips and gives nothing.
    let mut g = guest(&f);
    g.player.quest_sync.on = Some(false);
    assert!(!g.coop_takes_quest(Some(Q)));
    g.coop_wear_hand_outs(&gear);
    assert_eq!((count(&mut g, SUIT), count(&mut g, COLLAR)), (0, 0));
    assert!(!g.coop_hand_outs_wait());
}

#[test]
fn an_equip_long_after_the_hand_out_is_another_scripts() {
    let f = fixture();
    let (gifts, gear) = host_stage(&f);
    let mut g = guest(&f);
    take(&mut g, &gifts);
    g.coop_wear_hand_outs(&[]);
    g.time += 60.0;
    g.coop_wear_hand_outs(&gear);
    assert!(!worn(&g, SUIT) && !worn(&g, COLLAR));
    assert!(!g.coop_hand_outs_wait());
}

/// The add-on's stage as an unsynced, stripped guest hears it: taken as the engine takes it
/// (only what the checkpoint lends), then worn.
fn lend(g: &mut Game, f: &Fixture) {
    let (gifts, gear) = add_on_stage(f);
    assert!(gifts.iter().all(|gift| !g.coop_takes_quest(gift.quest) && g.coop_checkpoint_lends(gift)));
    assert_eq!(take(g, &gifts), [1, 1, CELLS_PER_GRANT]);
    g.coop_wear_hand_outs(&gear);
}

/// The host sets the add-on's stage: its hand-outs, and what its scripts put on it.
fn add_on_stage(f: &Fixture) -> (Vec<Gift>, Vec<(FormId, bool)>) {
    let mut host = game(f);
    host.coop_rewards.on = true;
    host.set_stage(ADD_ON_QUEST, STAGE);
    let gifts = std::mem::take(&mut host.coop_rewards.gifts);
    assert_eq!(gifts.len(), 3);
    (gifts, host.story_gear())
}

/// The guest's save written and loaded, beside its host again.
fn reloaded<'a>(f: &'a Fixture, g: &Game) -> Game<'a> {
    let save = game(f).snapshot().with_character_of(&saved(g));
    let save: GameSnapshot = serde_json::from_str(&serde_json::to_string(&save).unwrap()).unwrap();
    let world = World::restore(&f.forms, &f.refs, &save.sim).unwrap();
    let mut back = fnv_extender::restore(&f.data, world, g.cfg, &save).unwrap();
    back.coop_guest = true;
    back.strip_containers = Some([STRIP].into());
    back
}

/// The host's story as its guest hears it: these stages of these quests are done.
fn hears_done(g: &mut Game, done: &[(FormId, i32)]) {
    for &(quest, stage) in done {
        g.coop_host_story.quests.insert(quest, HostQuestState { stage, running: true, done: vec![stage], ..Default::default() });
    }
}

/// What the guest carries of the suit, the collar and the cells.
fn gear_counts(g: &mut Game) -> (i32, i32, i32) {
    (count(g, LENT_SUIT), count(g, LENT_COLLAR), count(g, LENT_CELLS))
}

#[test]
fn personal_cells_before_the_strip_do_not_pay_for_the_arrival_grant() {
    let f = add_on();
    let mut g = game(&f);
    g.world.add_item(ME, LENT_CELLS, 3).unwrap();
    g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE, line: None });
    g.replay_claims();
    assert_eq!(gear_counts(&mut g), (0, 0, 3));
    assert_eq!(g.coop_check_in(STRIP, -1, None), 3);
    for _ in 0..2 {
        assert!(!g.set_stage(ADD_ON_QUEST, STAGE));
        assert_eq!(gear_counts(&mut g), (1, 1, CELLS_PER_GRANT));
        assert!(worn(&g, LENT_SUIT) && worn(&g, LENT_COLLAR));
    }
    assert_eq!(g.coop_check_out(STRIP), 3);
    assert_eq!(count(&mut g, LENT_CELLS), CELLS_PER_GRANT + 3);
}

#[test]
fn cells_paid_on_arrival_are_not_lent_again_on_rejoining() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    g.player.quest_sync.on = Some(true);
    g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE, line: None });
    g.coop_guest = false;
    g.replay_claims();
    assert_eq!(g.world.remove_item(ME, LENT_CELLS, CELLS_PER_GRANT).unwrap(), CELLS_PER_GRANT);
    let mut back = reloaded(&f, &g);
    hears_done(&mut back, &[(ADD_ON_QUEST, STAGE)]);
    back.coop_lend_missing_gear();
    back.time += 6.0;
    back.coop_lend_missing_gear();
    assert_eq!(gear_counts(&mut back), (1, 1, 0));
}

#[test]
fn a_stripped_character_that_missed_the_whole_batch_gets_it_on_arrival() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    g.player.quest_sync.on = Some(true);
    g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE, line: None });
    let mut g = reloaded(&f, &g);
    g.coop_guest = false;
    g.replay_claims();
    assert_eq!(gear_counts(&mut g), (1, 1, CELLS_PER_GRANT));
    assert_eq!(g.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
    assert!(g.coop_checked.contains_key(&STRIP));
    assert!(!g.set_stage(ADD_ON_QUEST, STAGE));
    assert_eq!(gear_counts(&mut g), (1, 1, CELLS_PER_GRANT));
}

#[test]
fn a_late_worn_list_cannot_relock_a_released_grant() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    g.player.quest_sync.on = Some(true);
    g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE, line: None });
    let suit = Gift { batch: 1, item: LENT_SUIT, count: 1, quest: Some(ADD_ON_QUEST), stage: Some(STAGE) };
    assert_eq!(take(&mut g, &[suit]), [1]);
    assert_eq!(g.coop_check_out_at_way_out(STRIP), 1);
    g.coop_wear_hand_outs(&[(LENT_SUIT, true)]);
    assert_eq!(count(&mut g, LENT_SUIT), 2);
    assert!(!worn(&g, LENT_SUIT));
    assert_ne!(g.world.equip_lock(ME, LENT_SUIT), Some(EquipLock::NoUnequip));
}

#[test]
fn an_interrupted_bunker_batch_owes_only_missing_items() {
    let f = add_on();
    let (gifts, _) = add_on_stage(&f);
    let mut g = stripped_unsynced(&f);
    g.player.quest_sync.on = Some(true);
    g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE, line: None });
    assert_eq!(take(&mut g, &gifts[..1]), [1]);
    assert_eq!(g.world.remove_item(ME, LENT_SUIT, 1).unwrap(), 1);
    let mut back = reloaded(&f, &g);
    back.coop_guest = false;
    back.replay_claims();
    assert_eq!(gear_counts(&mut back), (0, 1, CELLS_PER_GRANT));
    assert_eq!(back.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
}

#[test]
fn a_stored_loan_and_a_later_granted_collar_both_leave_on_exit_or_full_recovery() {
    let mut f = add_on();
    f.data.edids.insert("nvdlc01explosivecollar".into(), LENT_COLLAR);
    for (load, leave) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut g = stripped_unsynced(&f);
        let loan = Gift { batch: 1, item: LENT_COLLAR, count: 1, quest: Some(ADD_ON_QUEST), stage: Some(STAGE) };
        assert_eq!(take(&mut g, &[loan]), [1]);
        let stored = g.world.inventory_mut(ME).unwrap().take(LENT_COLLAR, 1);
        g.player.quest_sync.on = Some(true);
        g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE + 1, line: None });
        let grant = Gift { batch: 2, stage: Some(STAGE + 1), ..loan };
        assert_eq!(take(&mut g, &[loan, grant]), [0, 1]);
        for (extra, n) in stored {
            g.world.add_item_extra(ME, LENT_COLLAR, n, extra).unwrap();
        }
        let mut g = if load { reloaded(&f, &g) } else { g };
        assert_eq!(count(&mut g, LENT_COLLAR), 2);
        assert_eq!(g.coop_loan_stacks[&LENT_COLLAR], [1]);
        if leave {
            assert_eq!(g.coop_check_out_on_leave(), (1, false));
        } else {
            assert_eq!(g.coop_check_out_at_way_out(STRIP), 1);
        }
        assert_eq!(g.coop_check_out_all(), 0);
        assert_eq!(count(&mut g, LENT_SUIT), 1);
        assert_eq!(count(&mut g, LENT_COLLAR), 0);
        assert!(g.coop_story.hand_outs.iter().all(|h| h.item != LENT_COLLAR));
    }
}

#[test]
fn a_loan_does_not_cancel_an_equal_unclaimed_hand_out() {
    let f = add_on();
    for (load, spend, own) in [
        (false, 0, 0), (true, 0, 0),
        (false, CELLS_PER_GRANT + 5, 10), (true, CELLS_PER_GRANT + 5, 10),
        (false, 2 * CELLS_PER_GRANT, 10), (true, 2 * CELLS_PER_GRANT, 10),
    ] {
        let mut g = stripped_unsynced(&f);
        if own > 0 {
            g.world.add_item(ME, LENT_CELLS, own).unwrap();
            assert_eq!(g.coop_check_in(STRIP, -1, None), own);
        }
        lend(&mut g, &f);
        g.player.quest_sync.on = Some(true);
        // This quest's unique items are allowed, but this stage was missed.
        g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE + 2, line: None });
        let gift = Gift { batch: 2, item: LENT_CELLS, count: CELLS_PER_GRANT, quest: Some(ADD_ON_QUEST), stage: Some(STAGE + 1) };
        assert_eq!(take(&mut g, &[gift]), [CELLS_PER_GRANT]);
        if spend > 0 {
            g.world.remove_item(ME, LENT_CELLS, spend).unwrap();
        }
        let mut g = if load { reloaded(&f, &g) } else { g };
        assert_eq!(count(&mut g, LENT_CELLS), 2 * CELLS_PER_GRANT - spend);
        assert_eq!(g.coop_check_out(STRIP), 1 + own);
        assert_eq!(saved(&g).sim.refs[&ME].inventory.as_ref().unwrap().count(LENT_CELLS), own);
    }
}

#[test]
fn spending_an_unclaimed_grant_without_a_loan_never_costs_personal_cells() {
    let f = add_on();
    for spend in [5, CELLS_PER_GRANT] {
        let mut g = stripped_unsynced(&f);
        g.world.add_item(ME, LENT_CELLS, 10).unwrap();
        assert_eq!(g.coop_check_in(STRIP, -1, None), 10);
        g.player.quest_sync.on = Some(true);
        g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE + 2, line: None });
        let gift = Gift { batch: 2, item: LENT_CELLS, count: CELLS_PER_GRANT, quest: Some(ADD_ON_QUEST), stage: Some(STAGE + 1) };
        assert_eq!(take(&mut g, &[gift]), [CELLS_PER_GRANT]);
        g.world.remove_item(ME, LENT_CELLS, spend).unwrap();
        assert_eq!(g.coop_check_out(STRIP), 11);
        assert_eq!(saved(&g).sim.refs[&ME].inventory.as_ref().unwrap().count(LENT_CELLS), 10);
    }
}

#[test]
fn a_second_stages_earned_cells_survive_the_return_of_the_loan() {
    let f = add_on();
    for (load, spend, exit) in [(false, 0, 0), (true, 0, 0), (false, 0, 1), (true, 0, 2), (true, 5, 0), (false, 5, 1), (true, 5, 2)] {
        let mut g = stripped_unsynced(&f);
        lend(&mut g, &f);
        if spend > 0 {
            g.world.remove_item(ME, LENT_CELLS, spend).unwrap();
        }
        g.player.quest_sync.on = Some(true);
        let stage = STAGE + 1;
        g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage, line: None });
        let gift = Gift { batch: 2, item: LENT_CELLS, count: 7, quest: Some(ADD_ON_QUEST), stage: Some(stage) };
        assert_eq!(take(&mut g, &[gift]), [7]);
        let mut g = if load { reloaded(&f, &g) } else { g };
        assert_eq!(count(&mut g, LENT_CELLS), CELLS_PER_GRANT + 7 - spend);
        match exit {
            0 => assert_eq!(g.coop_check_out(STRIP), 1),
            1 => assert_eq!(g.coop_check_out_on_leave(), (1, false)),
            _ => {
                g.coop_guest = false;
                assert_eq!(g.coop_check_out_on_solo_load(false), 1);
            }
        }
        assert_eq!(g.coop_check_out(STRIP), 0);
        assert_eq!(count(&mut g, LENT_CELLS), 7);
        assert_eq!(saved(&g).sim.refs[&ME].inventory.as_ref().unwrap().count(LENT_CELLS), 7);
    }
}

#[test]
fn an_unsynced_guest_is_lent_the_checkpoints_gear_and_claims_nothing() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    // Its own game did that stage: the gear is only lent, so it comes all the same.
    g.quest(ADD_ON_QUEST).stages_done.insert(STAGE);
    lend(&mut g, &f);
    assert!(worn(&g, LENT_SUIT) && worn(&g, LENT_COLLAR));
    assert_eq!(g.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
    assert_eq!(g.coop_checkpoint_gear[&STRIP], [(LENT_SUIT, 1), (LENT_COLLAR, 1), (LENT_CELLS, CELLS_PER_GRANT)]);
    assert!(g.player.claims.is_empty(), "no stage claimed or marked as given: {:?}", g.player.claims);
}

#[test]
fn an_unsynced_guest_is_lent_nothing_else() {
    let f = add_on();
    let gift = |quest: Option<FormId>| Gift { batch: 1, item: LENT_COLLAR, count: 1, quest, stage: Some(STAGE) };
    let mut g = stripped_unsynced(&f);
    assert!(g.coop_checkpoint_lends(&gift(Some(ADD_ON_QUEST))));
    assert!(!g.coop_checkpoint_lends(&gift(Some(Q))), "a quest of another plugin");
    assert!(!g.coop_checkpoint_lends(&gift(None)), "no quest");
    g.coop_check_out(STRIP);
    assert!(!g.coop_checkpoint_lends(&gift(Some(ADD_ON_QUEST))), "nothing held any more");
}

#[test]
fn the_lent_gear_goes_when_the_guests_own_comes_back() {
    let f = add_on();
    for leaves in [true, false] {
        let mut g = stripped_unsynced(&f);
        lend(&mut g, &f);
        // Another checkpoint's return in between changes nothing.
        g.coop_check_out(FormId(0xB01));
        assert!(worn(&g, LENT_COLLAR));
        if leaves {
            assert_eq!(g.coop_check_out_on_leave(), (1, false));
        } else {
            assert_eq!(g.coop_check_out(STRIP), 1);
        }
        // The suit it has now is its own, off as it was handed over.
        assert_eq!((count(&mut g, LENT_SUIT), count(&mut g, LENT_COLLAR)), (1, 0), "leaves: {leaves}");
        assert!(!worn(&g, LENT_SUIT) && g.world.equip_lock(ME, LENT_COLLAR).is_none());
        assert!(g.coop_checked.is_empty() && g.coop_checkpoint_gear.is_empty() && !g.coop_hand_outs_wait());
        // The save written next does not take the own suit for the lent one.
        let s = saved(&g);
        let me = &s.sim.refs[&ME];
        assert_eq!(me.inventory.as_ref().map_or((0, 0), |i| (i.count(LENT_SUIT), i.count(LENT_COLLAR))), (1, 0));
        assert!(me.equip_locks.is_empty(), "{:?}", me.equip_locks);
    }
}

/// Everyone down, or a quickload in the lobby: the guest's save has its items held, so it has
/// the gear too, as it was, and nothing comes twice.
#[test]
fn a_guest_that_loads_inside_the_add_on_has_its_gear_once() {
    let f = add_on();
    let (gifts, gear) = add_on_stage(&f);
    for shares in [false, true] {
        let mut g = stripped_unsynced(&f);
        if shares {
            g.player.quest_sync.on = Some(true);
            g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE, line: None });
            assert_eq!(take(&mut g, &gifts), [1, 1, CELLS_PER_GRANT]);
            g.coop_wear_hand_outs(&gear);
        } else {
            lend(&mut g, &f);
        }
        // Some cells fired: they stay fired.
        g.world.remove_item(ME, LENT_CELLS, 5).unwrap();
        // Twice: the second save has no record of the hand-outs of its own.
        let mut back = reloaded(&f, &reloaded(&f, &g));
        assert_eq!(gear_counts(&mut back), (1, 1, CELLS_PER_GRANT - 5), "shares: {shares}");
        assert!(worn(&back, LENT_SUIT) && worn(&back, LENT_COLLAR));
        assert_eq!(back.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
        assert_eq!(back.coop_checkpoint_lent.is_empty(), shares);
        // Returning a second locker in this plugin must not refill the spent cells.
        let other = FormId(STRIP.0 + 1);
        assert_eq!(back.coop_check_in(other, 40, None), 0);
        assert_eq!(back.coop_check_out(other), 0);
        // The host's word, its story, and the stage played again by a host that loaded too.
        hears_done(&mut back, &[(ADD_ON_QUEST, STAGE)]);
        for _ in 0..3 {
            back.time += 6.0;
            back.coop_lend_missing_gear();
            back.coop_wear_hand_outs(&gear);
            assert_eq!(take(&mut back, &gifts), [0, 0, 0]);
        }
        assert_eq!(gear_counts(&mut back), (1, 1, CELLS_PER_GRANT - 5), "shares: {shares}");
        // The lock is followed after a load too.
        back.time += 6.0;
        back.coop_wear_hand_outs(&[]);
        assert!(!worn(&back, LENT_COLLAR) && back.world.equip_lock(ME, LENT_COLLAR).is_none());
        // Its own suit comes back once. What was only lent goes, now as before the load.
        assert_eq!(back.coop_check_out(STRIP), 1);
        assert_eq!(gear_counts(&mut back), if shares { (2, 1, CELLS_PER_GRANT - 5) } else { (1, 0, 0) }, "shares: {shares}");
        assert!(back.coop_checkpoint_handed.is_empty() && back.coop_checkpoint_lent.is_empty());
    }
}

#[test]
fn a_loaded_lock_expires_even_when_the_host_already_took_it_off() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    lend(&mut g, &f);
    let mut back = reloaded(&f, &g);
    back.coop_wear_hand_outs(&[]);
    assert!(worn(&back, LENT_COLLAR));
    back.time += 5.0;
    back.coop_wear_hand_outs(&[]);
    assert!(!worn(&back, LENT_COLLAR));
    assert_eq!(back.world.equip_lock(ME, LENT_COLLAR), None);
}

/// A save made before the host's word locked the collar on: the loaded game follows the word.
#[test]
fn gear_not_worn_yet_when_saved_is_worn_after_the_load() {
    let f = add_on();
    let (gifts, gear) = add_on_stage(&f);
    let mut g = stripped_unsynced(&f);
    take(&mut g, &gifts);
    let mut back = reloaded(&f, &g);
    assert!(!worn(&back, LENT_COLLAR) && back.coop_hand_outs_wait());
    back.coop_wear_hand_outs(&gear);
    assert!(worn(&back, LENT_COLLAR));
    assert_eq!(back.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
}

/// A save made between the strip and the stage, loaded beside a host past it: the host hands
/// nothing out again. So too a guest whose own game did the stage and took nothing.
#[test]
fn a_stripped_guest_past_the_stage_is_lent_what_it_missed_once() {
    let f = add_on();
    let (gifts, gear) = add_on_stage(&f);
    for shares in [false, true] {
        let mut before = stripped_unsynced(&f);
        before.player.quest_sync.on = Some(shares);
        let mut g = reloaded(&f, &before);
        if shares {
            g.quest(ADD_ON_QUEST).stages_done.insert(STAGE);
            assert_eq!(take(&mut g, &gifts), [0, 0, 0], "its own game did the stage");
        }
        assert!(!g.coop_gear_missing(), "the host is not at the stage yet");
        hears_done(&mut g, &[(ADD_ON_QUEST, STAGE)]);
        g.coop_lend_missing_gear();
        assert_eq!(gear_counts(&mut g), (0, 0, 0), "the host's own hand-outs may still come");
        g.time += 6.0;
        assert!(g.coop_gear_missing());
        g.coop_lend_missing_gear();
        g.coop_wear_hand_outs(&gear);
        assert_eq!(gear_counts(&mut g), (1, 1, CELLS_PER_GRANT), "shares: {shares}");
        assert!(worn(&g, LENT_SUIT) && worn(&g, LENT_COLLAR));
        assert_eq!(g.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
        // Once: not again later, after a load, or by hand-outs that come late.
        g.time += 60.0;
        assert!(!g.coop_gear_missing());
        let mut g = reloaded(&f, &g);
        hears_done(&mut g, &[(ADD_ON_QUEST, STAGE)]);
        g.coop_lend_missing_gear();
        g.time += 60.0;
        g.coop_lend_missing_gear();
        assert_eq!(take(&mut g, &gifts), [0, 0, 0]);
        assert_eq!(gear_counts(&mut g), (1, 1, CELLS_PER_GRANT), "shares: {shares}");
        // A leave takes it back and returns the guest's own suit.
        assert_eq!(g.coop_check_out_on_leave(), (1, false));
        assert_eq!(gear_counts(&mut g), (1, 0, 0), "shares: {shares}");
    }
}

#[test]
fn a_previous_hosts_exit_cannot_block_this_runs_loan() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    hears_done(&mut g, &[(ADD_ON_QUEST, STAGE), (WAY_OUT_QUEST, 100)]);
    g.coop_lend_missing_gear_in(false, |_| false);
    g.coop_lend_missing_gear_in(false, |q| q == ADD_ON_QUEST);
    g.time += 6.0;
    g.coop_lend_missing_gear_in(false, |q| q == ADD_ON_QUEST);
    assert_eq!(gear_counts(&mut g), (0, 0, 0), "the exit page may still be coming");
    g.coop_lend_missing_gear_in(true, |q| q == ADD_ON_QUEST);
    assert_eq!(gear_counts(&mut g), (0, 0, 0));
    g.time += 6.0;
    g.coop_lend_missing_gear_in(true, |q| q == ADD_ON_QUEST);
    assert_eq!(gear_counts(&mut g), (1, 1, CELLS_PER_GRANT));
}

#[test]
fn a_guest_that_is_not_stripped_or_past_the_way_out_is_lent_nothing() {
    let f = add_on();
    // Its own items on it: it joined a host in the add-on already, and nothing took them.
    let mut free = guest(&f);
    free.strip_containers = Some([STRIP].into());
    hears_done(&mut free, &[(ADD_ON_QUEST, STAGE)]);
    let mut out = stripped_unsynced(&f);
    hears_done(&mut out, &[(ADD_ON_QUEST, STAGE), (WAY_OUT_QUEST, 100)]);
    for g in [&mut free, &mut out] {
        assert!(!g.coop_gear_missing());
        g.time += 60.0;
        g.coop_lend_missing_gear();
        assert_eq!(gear_counts(g), (0, 0, 0));
    }
}

/// The host's own places: its cell outside the add-on, and one inside.
const OUTSIDE: FormId = FormId(0x500);
const INSIDE: FormId = FormId(0x0100_0C00);

/// The way out was told while this guest was away, or it joined a host never stripped: its
/// own comes back, the lent gear goes and nothing stays locked.
#[test]
fn a_guest_still_stripped_beside_a_host_with_no_strip_gets_its_own_back() {
    let f = add_on();
    let (gifts, gear) = add_on_stage(&f);
    let past: &[(FormId, i32)] = &[(TRAP_QUEST, 100), (ADD_ON_QUEST, STAGE), (WAY_OUT_QUEST, 100)];
    for host in [past, &[]] {
        for shares in [false, true] {
            let mut g = stripped_unsynced(&f);
            if shares {
                g.player.quest_sync.on = Some(true);
                g.player.claims.stages.entry(ADD_ON_QUEST).or_default().push(ClaimedStage { stage: STAGE, line: None });
                take(&mut g, &gifts);
                g.coop_wear_hand_outs(&gear);
            } else {
                lend(&mut g, &f);
            }
            let mut g = reloaded(&f, &g);
            assert_eq!(g.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
            hears_done(&mut g, host);
            if shares && host.is_empty() {
                // Its own story is at the strip, with a way out to play: the strip stays.
                assert_eq!(g.coop_strip_over(OUTSIDE, true, |_| true), None);
                assert_eq!(g.world.equip_lock(ME, LENT_COLLAR), Some(EquipLock::NoUnequip));
                continue;
            }
            assert_eq!(g.coop_strip_over(OUTSIDE, true, |_| true), Some(STRIP));
            assert_eq!(g.coop_check_out_at_way_out(STRIP), 1);
            // Shared, it keeps what the way out leaves it; lent, only its own suit is left.
            assert_eq!(gear_counts(&mut g), if shares { (2, 1, CELLS_PER_GRANT) } else { (1, 0, 0) }, "shares: {shares}");
            assert!(g.world.equip_lock(ME, LENT_COLLAR).is_none());
            assert_eq!(g.coop_strip_over(OUTSIDE, true, |_| true), None, "once");
        }
    }
}

#[test]
fn a_strip_in_force_or_not_known_yet_stays() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    // Nothing heard yet, or not all: a missing stage says nothing.
    assert_eq!(g.coop_strip_over(OUTSIDE, false, |_| false), None);
    // In the add-on, whatever its stages.
    assert_eq!(g.coop_strip_over(INSIDE, true, |_| true), None);
    // The trap sprung, the bunker's stage still to come: the host is still in the bunker.
    hears_done(&mut g, &[(TRAP_QUEST, 100)]);
    assert_eq!(g.coop_strip_over(OUTSIDE, true, |_| true), None);
    hears_done(&mut g, &[(ADD_ON_QUEST, STAGE)]);
    assert_eq!(g.coop_strip_over(OUTSIDE, true, |_| true), None);
    // The way out done: known at once, but not in the add-on, nor from the host's run before.
    hears_done(&mut g, &[(WAY_OUT_QUEST, 100)]);
    assert_eq!(g.coop_strip_over(INSIDE, true, |_| true), None);
    assert_eq!(g.coop_strip_over(OUTSIDE, false, |q| q != WAY_OUT_QUEST), None);
    assert_eq!(g.coop_strip_over(OUTSIDE, false, |_| true), Some(STRIP));
    // No guest: a solo game has its own rule.
    g.coop_guest = false;
    assert_eq!(g.coop_strip_over(OUTSIDE, true, |_| true), None);
}

/// The host's game stops while the guest is stripped, nothing shared: the save it makes then,
/// or its last one loaded alone when it could not save, has its own items and no lock.
#[test]
fn a_stripped_guest_whose_host_is_gone_has_its_own_back_in_its_save() {
    let f = add_on();
    let mut g = stripped_unsynced(&f);
    lend(&mut g, &f);
    // Down as the host went: no save. Its last one, loaded alone.
    let mut alone = reloaded(&f, &g);
    alone.coop_guest = false;
    assert!(!alone.coop_strip_kept_on_solo_load());
    assert_eq!(alone.coop_check_out_all(), 1);
    assert_eq!(g.coop_check_out_on_leave(), (1, false));
    let mut saved = reloaded(&f, &g);
    for g in [&mut alone, &mut saved] {
        assert_eq!(gear_counts(g), (1, 0, 0));
        assert!(!worn(g, LENT_SUIT) && g.world.equip_lock(ME, LENT_COLLAR).is_none());
        assert!(g.coop_checked.is_empty() && g.coop_checkpoint_gear.is_empty());
    }
}
