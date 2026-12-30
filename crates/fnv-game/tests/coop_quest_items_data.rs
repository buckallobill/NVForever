//! What the host's quests hand a co-op guest, over the masters' own quest records (`fnv_game::coop_rewards`): the host runs each quest of a matrix
//! (every stage's result scripts in order, then the result scripts of the quest's
//! dialogue lines), and two guests take what it handed out:
//! - guest A, a fresh game, gets every item: a gun with its rounds, quest items, keys and
//!   notes (a Caravan deck once);
//! - guest B, a game that played those quests itself (the same stages set in its own
//!   game, as console `SetStage` calls would), gets none of them again and nothing it
//!   holds stacks up.
//!
//! The quests are found by their names in the data (FULL), so the matrix is the masters'
//! own records, not FormIDs typed here: Doc Mitchell's and Sunny Smiles' quests, Ghost
//! Town Gunfight, the Platinum Chip, the Strip, each faction's ending, and each add-on's
//! first quests.
//!
//! Needs the game data, which is never in the repository: set `FNVLAB_DATA_DIR` to the
//! game's `Data` folder with the base game and the add-ons. Without it the test prints
//! why it was skipped and passes.

use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_game::coop::CheckpointGear;
use fnv_game::coop_rewards::Gift;
use fnv_game::game::{Game, GameConfig, RunCtx};
use fnv_game::GameData;
use fnv_script::FunctionTable;
use fnv_sim::forms::ItemKind;
use fnv_sim::world::EquipLock;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MASTERS: [&str; 10] = [
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
];

/// The matrix, by quest name as the data spells it.
const QUESTS: [&str; 18] = [
    // Doc Mitchell: the Pip-Boy, the Vault 21 jumpsuit and his gifts.
    "Ain't That a Kick in the Head",
    // Sunny Smiles: the varmint rifle and its rounds.
    "Back in the Saddle",
    "Ghost Town Gunfight",
    // Benny and the Platinum Chip.
    "They Went That-a-Way",
    "Ring-a-Ding-Ding!",
    "The House Always Wins, I",
    // Each faction's ending.
    "All or Nothing",
    "Eureka!",
    "Veni, Vidi, Vici",
    "No Gods, No Masters",
    // The add-ons' starts. Dead Money's collar, suit, holorifle and rounds are its
    // master quest's stage 5 (DeadMoney.esm QUST 0x01000FBF) [observed: the data].
    "Sierra Madre Grand Opening!",
    "MQ01 Master Quest",
    "Fires in the Sky",
    "Happy Trails Expedition",
    "Midnight Science-Fiction Feature!",
    // Old World Blues' lab coat: stage 10 (OldWorldBlues.esm QUST 0x01002FCB).
    "Welcome to the Big Empty",
    "The Job",
    "The Reunion",
];

fn data_dir() -> Option<PathBuf> {
    nvf_test_data::data_dir_with(&MASTERS)
}

struct Loaded {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn load(dir: &Path) -> Loaded {
    let plugins: Vec<Plugin> = MASTERS.iter().map(|m| Plugin::open(dir.join(m)).unwrap()).collect();
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let schema = Schema::load_dir(root.join("schemas/fnv")).unwrap();
    let fp = root.join("schemas/script/functions.json");
    let j: Json = serde_json::from_str(&std::fs::read_to_string(&fp).unwrap()).unwrap();
    let table = FunctionTable::load(&fp).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, table, &j, &refs);
    Loaded { data, forms, refs }
}

fn game(l: &Loaded) -> Game<'_> {
    let world = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut g = fnv_extender::new_game(&l.data, world, GameConfig::default());
    g.new_game();
    g
}

/// The quests of the matrix found in the data, by name (a name two quests share: each).
fn matrix(data: &GameData) -> Vec<(String, FormId)> {
    let mut out = Vec::new();
    for name in QUESTS {
        let found: Vec<FormId> = data.quests.iter().filter(|(_, q)| q.name.as_deref() == Some(name)).map(|(id, _)| *id).collect();
        if found.is_empty() {
            eprintln!("note: no quest named {name:?} in the data");
        }
        out.extend(found.into_iter().map(|q| (name.to_string(), q)));
    }
    out
}

/// A dialogue line: its FormID, fixed speaker and begin and end result scripts.
type Line = (FormId, Option<FormId>, Option<usize>, Option<usize>);

/// Play `quest` in `g`: each stage in order (its result scripts, as SetStage runs them),
/// then each of its dialogue lines' result scripts (begin, end), spoken by the line's
/// speaker when it names one.
fn play(g: &mut Game, quest: FormId) {
    let stages: Vec<i32> = g.data.quests[&quest].stages.keys().copied().collect();
    for s in stages {
        g.set_stage(quest, s);
    }
    let mut lines: Vec<Line> = g.data.infos.iter().filter(|(_, i)| i.quest == Some(quest)).map(|(id, i)| (*id, i.speaker, i.begin, i.end)).collect();
    lines.sort_by_key(|l| l.0);
    for (_, speaker, begin, end) in lines {
        for u in [begin, end].into_iter().flatten() {
            g.run_result(u, RunCtx { self_ref: speaker, action_ref: None, quest: Some(quest) });
        }
    }
}

fn kind(g: &Game, item: FormId) -> Option<ItemKind> {
    g.world.forms.item(item).map(|i| i.kind)
}

fn held(g: &mut Game, item: FormId) -> i32 {
    g.world.item_count(FormId::PLAYER_REF, item).unwrap_or(0)
}

#[test]
fn the_hosts_quest_items_reach_a_fresh_guest_and_not_one_that_played_them() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let quests = matrix(&l.data);
    assert!(quests.len() >= 12, "most of the matrix is in the data: {quests:?}");

    let mut host = game(&l);
    host.coop_rewards.on = true;
    let mut by_quest: BTreeMap<FormId, Vec<Gift>> = BTreeMap::new();
    for (_, q) in &quests {
        play(&mut host, *q);
        by_quest.entry(*q).or_default().extend(std::mem::take(&mut host.coop_rewards.gifts));
    }

    // Guest B played the same quests in its own game.
    let mut b = game(&l);
    for (_, q) in &quests {
        play(&mut b, *q);
    }

    let mut a = game(&l);
    let (mut a_last, mut b_last) = (None, None);
    let mut handed = 0;
    let mut gun_and_rounds = Vec::new();
    let mut refused: Vec<Gift> = Vec::new();
    for (name, q) in &quests {
        let gifts = &by_quest[q];
        let list: Vec<String> = gifts.iter().map(|g| format!("{} x{}{}", l.data.name(g.item), g.count, g.stage.map_or(String::new(), |s| format!(" (stage {s})")))).collect();
        eprintln!("{name} {q}: {} hand-out(s): {}", gifts.len(), list.join(", "));
        for gift in gifts {
            assert_eq!(gift.quest, Some(*q), "{name}: the batch names its quest");
            handed += 1;
            // Guest A: fresh, takes everything (a Caravan card goes to its cards, a note
            // to its notes).
            let before = held(&mut a, gift.item);
            let checkpoint = a.coop_checkpoint_of(*q);
            let n = a.take_coop_gift(gift, &mut a_last).unwrap();
            let k = kind(&a, gift.item);
            let card = k == Some(ItemKind::CaravanCard) || l.data.caravan_cards.contains_key(&gift.item);
            if checkpoint == CheckpointGear::Out {
                // Dead Money's gear: guest A is not in the Sierra Madre.
                assert_eq!((n, held(&mut a, gift.item)), (0, before), "{name}: guest A outside gets no {}", l.data.name(gift.item));
            } else if !a.coop_unique_allowed(gift.item) {
                // A unique reward, and guest A claimed no stage of its quest
                // (coop-shared-progress.md §4.1).
                assert_eq!((n, held(&mut a, gift.item)), (0, before), "{name}: guest A gets no unique {}", l.data.name(gift.item));
                assert!(!a.player.notes.contains(&gift.item), "{name}: nor its note");
                refused.push(*gift);
            } else if card {
                assert!(n > 0 || !a.player.caravan.cards.is_empty(), "{name}: guest A gets the deck");
            } else if k == Some(ItemKind::Note) {
                assert!(a.player.notes.contains(&gift.item), "{name}: guest A has the note {}", l.data.name(gift.item));
            } else if matches!(k, Some(ItemKind::Ammo | ItemKind::Aid | ItemKind::CasinoChip | ItemKind::CaravanMoney)) || before == 0 {
                assert!(n > 0 && held(&mut a, gift.item) > before, "{name}: guest A gets {} ({:?})", l.data.name(gift.item), k);
            }
            // Guest B: did it in its own game; takes nothing, holds no more than before.
            let b_before = held(&mut b, gift.item);
            assert!(b.coop_gift_done_here(gift), "{name}: guest B's own game did {q}");
            assert_eq!(b.take_coop_gift(gift, &mut b_last).unwrap(), 0, "{name}: guest B keeps its own {}", l.data.name(gift.item));
            assert_eq!(held(&mut b, gift.item), b_before, "{name}: nothing stacks on guest B");
        }
        // A gun and its rounds in one batch: guest A has both.
        let mut batches: BTreeMap<u32, Vec<&Gift>> = BTreeMap::new();
        for g in gifts {
            batches.entry(g.batch).or_default().push(g);
        }
        for items in batches.values() {
            let gun = items.iter().find(|g| kind(&a, g.item) == Some(ItemKind::Weapon));
            let ammo = items.iter().find(|g| kind(&a, g.item) == Some(ItemKind::Ammo));
            if let (Some(gun), Some(ammo)) = (gun, ammo) {
                if a.coop_checkpoint_of(*q) == CheckpointGear::Out {
                    continue;
                }
                assert!(held(&mut a, gun.item) > 0 && held(&mut a, ammo.item) >= ammo.count, "{name}: guest A has {} and its rounds", l.data.name(gun.item));
                gun_and_rounds.push(format!("{} + {} x{}", l.data.name(gun.item), l.data.name(ammo.item), ammo.count));
            }
        }
    }
    eprintln!("{handed} hand-outs over {} quests; gun and rounds together: {gun_and_rounds:?}", quests.len());
    assert!(handed > 0, "the matrix hands out items");
    assert!(!gun_and_rounds.is_empty(), "Sunny's varmint rifle and its rounds come as one batch");

    // A guest that claimed a stage of the quest gets its unique: Yes Man's bunker note
    // (Ring-a-Ding-Ding!).
    let note = l.data.by_edid("vYesManBunkerNote").expect("vYesManBunkerNote");
    let gift = refused.iter().copied().find(|g| g.item == note).expect("the note is a unique the fresh guest is refused");
    let mut claimer = game(&l);
    let claim = fnv_game::coop_joint::ClaimedStage { stage: 0, line: None };
    claimer.player.claims.stages.entry(gift.quest.expect("its quest")).or_default().push(claim);
    assert!(claimer.take_coop_gift(&gift, &mut None).unwrap() > 0);
    assert!(claimer.player.notes.contains(&note), "the claimer has the note");
}

/// Quest items are hand-outs now [design] (they were the host's before): a
/// quest item a stage's script gives the host is in the batch, and a guest that already
/// holds one gets no second.
#[test]
fn a_quest_item_is_handed_out_once() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut host = game(&l);
    host.coop_rewards.on = true;
    let mut quest_items = Vec::new();
    for (_, q) in matrix(&l.data) {
        play(&mut host, q);
        quest_items.extend(std::mem::take(&mut host.coop_rewards.gifts).into_iter().filter(|g| host.world.is_quest_item(g.item) && kind(&host, g.item) != Some(ItemKind::Note)));
    }
    eprintln!("quest items handed out: {:?}", quest_items.iter().map(|g| l.data.name(g.item)).collect::<Vec<_>>());
    assert!(!quest_items.is_empty(), "the matrix hands out quest items");
    let mut a = game(&l);
    let mut last = None;
    for g in &quest_items {
        let fresh = Gift { stage: None, quest: None, ..*g };
        a.take_coop_gift(&fresh, &mut last).unwrap();
        let once = held(&mut a, g.item);
        assert_eq!(a.take_coop_gift(&fresh, &mut last).unwrap(), 0, "a second {} is not given", l.data.name(g.item));
        assert_eq!(held(&mut a, g.item), once);
    }
}

/// Doc Mitchell's hand-out reaches a fresh guest whole: the 6 bobby pins (a misc stack,
/// once 1 on the guest [design: a found bug]) and every 9mm round his script adds one at a time.
#[test]
fn doc_mitchells_stacks_reach_a_guest_whole() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let Some(vcg01) = l.data.by_edid("VCG01") else { return };
    let mut host = game(&l);
    host.coop_rewards.on = true;
    play(&mut host, vcg01);
    let gifts = std::mem::take(&mut host.coop_rewards.gifts);
    let lockpick = l.data.by_edid("Lockpick").expect("the bobby pin's record");
    let ammo = l.data.by_edid("Ammo9mm").expect("the 9mm round's record");
    let total = |item: FormId| gifts.iter().filter(|g| g.item == item).map(|g| g.count).sum::<i32>();
    let (pins, rounds) = (total(lockpick), total(ammo));
    eprintln!("VCG01 hands out {pins} bobby pins and {rounds} 9mm rounds in {} gift(s)", gifts.iter().filter(|g| g.item == ammo).count());
    assert!(pins > 1 && rounds > 1, "Doc Mitchell hands out stacks: {pins} pins, {rounds} rounds");
    let mut a = game(&l);
    let (pins_before, rounds_before) = (held(&mut a, lockpick), held(&mut a, ammo));
    assert_eq!(pins_before, 0, "a new game has no bobby pins");
    let mut last = None;
    let mut taken = BTreeMap::new();
    for g in &gifts {
        let fresh = Gift { stage: None, quest: None, ..*g };
        *taken.entry(g.item).or_insert(0) += a.take_coop_gift(&fresh, &mut last).unwrap();
    }
    assert_eq!((taken[&lockpick], held(&mut a, lockpick)), (pins, pins), "the guest gets all {pins} bobby pins");
    assert_eq!((taken[&ammo], held(&mut a, ammo)), (rounds, rounds_before + rounds), "the guest gets all {rounds} rounds");
}

/// A guest that only half finished a quest in its own game (the stages before a stage
/// that hands something out set, the quest not completed) still gets what the host's
/// later stage hands out, and nothing of the stages it did (design).
#[test]
fn a_half_finished_quest_gives_the_later_stages_items() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut host = game(&l);
    host.coop_rewards.on = true;
    let mut checked = Vec::new();
    for (name, q) in matrix(&l.data) {
        play(&mut host, q);
        let gifts: Vec<Gift> = std::mem::take(&mut host.coop_rewards.gifts).into_iter().filter(|g| g.stage.is_some()).collect();
        let mut stages: Vec<i32> = gifts.iter().filter_map(|g| g.stage).collect();
        stages.sort();
        stages.dedup();
        if stages.is_empty() {
            continue;
        }
        // Guest C set the stages before the last stage that hands something out.
        let last = *stages.last().unwrap();
        let mut c = game(&l);
        let done: Vec<i32> = l.data.quests[&q].stages.keys().copied().filter(|s| *s < last).collect();
        for s in &done {
            c.set_stage(q, *s);
        }
        if done.is_empty() || c.quests.get(&q).is_some_and(|s| s.completed) {
            continue;
        }
        let mut lastb = None;
        for g in &gifts {
            let did = g.stage.is_some_and(|s| s < last);
            assert_eq!(c.coop_gift_done_here(g), did, "{name} stage {:?}", g.stage);
            let before = held(&mut c, g.item);
            let n = c.take_coop_gift(g, &mut lastb).unwrap();
            if did {
                assert_eq!(n, 0, "{name}: {} of a stage guest C did is not given again", l.data.name(g.item));
                assert_eq!(held(&mut c, g.item), before);
            } else if before == 0 && !matches!(kind(&c, g.item), Some(ItemKind::Note | ItemKind::CaravanCard)) {
                assert!(n > 0, "{name}: guest C gets {} of stage {last}, which it has not done", l.data.name(g.item));
            }
        }
        checked.push(format!("{name}: did {} stage(s) before {last}", done.len()));
    }
    eprintln!("half-finished quests checked: {checked:?}");
    assert!(!checked.is_empty(), "some quest of the matrix hands out items at a stage after others");
}

/// A guest that completed a quest in its own game still takes the host's completion XP
/// and caps for it (`coop_rewards::REPEAT_DONE_REWARDS` on) [design]: only
/// items keep the no-repeat rule.
#[test]
fn a_completed_quests_xp_and_caps_still_reach_the_guest() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let q = matrix(&l.data).into_iter().find(|(n, _)| n == "Back in the Saddle").expect("Back in the Saddle").1;
    let mut b = game(&l);
    play(&mut b, q);
    assert!(b.quests[&q].completed, "Back in the Saddle completes when all its stages are set");
    assert!(!b.coop_reward_done_here(q), "the reward is taken again");
    let caps = held(&mut b, fnv_game::coop_rewards::CAPS);
    let xp = b.take_coop_reward(100.0, 50).unwrap();
    assert!(xp > 0.0, "guest B gains the XP");
    assert_eq!(held(&mut b, fnv_game::coop_rewards::CAPS), caps + 50, "guest B gains the caps");
}

/// Items the add-ons' object scripts give the player (design: a fresh guest
/// gets every quest item, also those a quest's or a quest object's script gives).
/// Activated by the player on a fresh host, each row's script hands out for the quest it
/// names (Dead Money's Tampico prop, SCPT 0x0100FFD4: two items and NVDLC01MQ03b's
/// objective 15 [observed: the data]) or not at all (a pickup that names no quest).
#[test]
fn quest_objects_scripts_hand_out_for_their_quest() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    // (script, label) [observed: the add-ons' scripts that AddItem to the player].
    let rows: [(u32, &str); 5] = [
        (0x0100_FFD4, "Dead Money: Tampico props (names NVDLC01MQ03b)"),
        (0x0201_12F7, "Honest Hearts: OnActivate pickup"),
        (0x0301_2F01, "Old World Blues: OnActivate weapon pickup"),
        (0x0400_E106, "Lonesome Road: OnActivate pickup"),
        (0x0400_D792, "Lonesome Road: OnActivate pickup"),
    ];
    let mut out = Vec::new();
    let mut dm = None;
    for (script, label) in rows {
        let script = FormId(script);
        let Some(placed) = l.refs.refs.values().find(|r| l.data.script_of_base(r.base) == Some(script)).map(|r| r.id) else {
            out.push(format!("{label} {script}: no placed reference"));
            continue;
        };
        let mut host = game(&l);
        host.coop_rewards.on = true;
        let ctx = RunCtx { self_ref: Some(placed), action_ref: Some(FormId::PLAYER_REF), quest: None };
        host.run_event(fnv_game::game::InstKey::Ref { reference: placed }, script, fnv_game::game::event::ON_ACTIVATE, Some(fnv_script::vm::Value::Ref(FormId::PLAYER_REF.0)), ctx);
        let gifts = std::mem::take(&mut host.coop_rewards.gifts);
        let list: Vec<String> = gifts.iter().map(|g| format!("{} x{} for {}", l.data.name(g.item), g.count, g.quest.map_or("-".into(), |q| l.data.name(q)))).collect();
        out.push(format!("{label} {script} on {placed}: {} hand-out(s) {list:?}", gifts.len()));
        if script == FormId(0x0100_FFD4) {
            dm = Some(gifts);
        }
    }
    eprintln!("add-on object scripts:\n  {}", out.join("\n  "));
    let dm = dm.expect("Dead Money's Tampico prop is placed");
    assert!(!dm.is_empty() && dm.iter().all(|g| g.quest == Some(FormId(0x0101_3A43))), "the Tampico props hand out for NVDLC01MQ03b: {dm:?}");
    // Guest A takes them inside the Sierra Madre (its items in Dead Money's checkpoint,
    // [design]); guest B, whose game completed NVDLC01MQ03b, keeps its own.
    let (mut a, mut b) = (game(&l), game(&l));
    a.coop_check_in(DM_CHECKPOINT, -1, None);
    b.quest(FormId(0x0101_3A43)).completed = true;
    let (mut la, mut lb) = (None, None);
    for g in &dm {
        assert!(a.take_coop_gift(g, &mut la).unwrap() > 0, "guest A gets {}", l.data.name(g.item));
        assert_eq!(b.take_coop_gift(g, &mut lb).unwrap(), 0, "guest B keeps its own {}", l.data.name(g.item));
    }
}

/// Dead Money's checkpoint: where the bunker puts the player's items,
/// NVDLC01PlayerEquipmentContainerRef (SCPT 0x0100C59E) [observed: the data].
const DM_CHECKPOINT: FormId = FormId(0x0100_EFCC);

/// A script of this test's own that does what the bunker's does: all of the player's items go
/// into the checkpoint's container.
const BUNKER_STRIP: &str = "ref checkpoint\nBegin Function {}\nlet checkpoint := NVDLC01PlayerEquipmentContainerRef\nplayer.RemoveAllItems checkpoint\nEnd\n";

/// What the engine does on a guest with what the host's game recorded (`coop::replication`):
/// a strip only while nothing is held there, a give-back at the way out.
fn guest_hears(guest: &mut Game, told: &[(FormId, i32, Option<FormId>, bool)]) {
    for &(container, code, except, back) in told {
        if back {
            guest.coop_check_out_at_way_out(container);
        } else if !guest.coop_checked.contains_key(&container) {
            guest.coop_check_in(container, code, except);
        }
    }
}

/// The two-player run of 2026-12-22: the bunker stripped the host, the guest kept its gun and
/// 60 slugs, and all of NVDLC01MQ01 stage 5's hand-outs were refused to it. The host's own
/// script call now strips the guest too, so the hand-outs come; the way out returns the gear
/// once and takes the collar; a leave returns it, or keeps it with the bunker stage claimed.
#[test]
fn the_hosts_strip_reaches_its_guest_before_the_collar() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    assert_eq!(l.data.by_edid("NVDLC01PlayerEquipmentContainerRef"), Some(DM_CHECKPOINT));
    assert!(fnv_game::coop::weapon_checks_of(&l.data).iter().all(|c| c.container != DM_CHECKPOINT), "the bunker's door is no weapon check's");
    let (pistol, slugs, collar) = (FormId(0x000E_3778), FormId(0x0013_E447), FormId(0x0100_6E8F));
    let mq01 = FormId(0x0100_0FBF);
    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.coop_effects = Some(Vec::new());
    host.world.add_item(FormId::PLAYER_REF, slugs, 7).unwrap();
    host.run_query(BUNKER_STRIP, RunCtx::default()).unwrap();
    assert_eq!((held(&mut host, slugs), host.world.item_count(DM_CHECKPOINT, slugs).unwrap()), (0, 7));
    let strip = std::mem::take(&mut host.coop_checkpoints);
    host.set_stage(mq01, 5);
    let gifts = std::mem::take(&mut host.coop_rewards.gifts);
    assert!(gifts.iter().any(|g| g.item == collar));

    // `claimed`: sharing quest progress, a guest claims the stage before its hand-outs come.
    let stripped = |claimed: bool| {
        let mut g = game(&l);
        g.coop_guest = true;
        if claimed {
            g.player.claims.stages.entry(mq01).or_default().push(fnv_game::coop_joint::ClaimedStage { stage: 5, line: None });
        }
        g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
        g.world.add_item(FormId::PLAYER_REF, slugs, 60).unwrap();
        guest_hears(&mut g, &strip);
        assert_eq!((held(&mut g, pistol), held(&mut g, slugs)), (0, 0), "stripped before the hand-outs");
        let mut last = None;
        for gift in &gifts {
            let n = g.take_coop_gift(gift, &mut last).unwrap();
            // A unique reward needs the claim (`coop_uniques`); the collar is none.
            assert!(n > 0 || (!claimed && gift.item != collar), "{} comes", l.data.name(gift.item));
        }
        // The strip told again takes neither the collar nor the rest of the hand-outs.
        guest_hears(&mut g, &strip);
        assert_eq!((held(&mut g, collar), held(&mut g, pistol), held(&mut g, slugs)), (1, 0, 0));
        g
    };

    // The way out, by the trigger's own script on the host.
    host.set_stage(FormId(0x0100_0FC1), 100);
    let trigger = FormId(0x0101_3FB3);
    let ctx = RunCtx { self_ref: Some(trigger), action_ref: Some(FormId::PLAYER_REF), quest: None };
    host.run_event(fnv_game::game::InstKey::Ref { reference: trigger }, FormId(0x0101_3FB4), fnv_game::game::event::ON_TRIGGER, Some(fnv_script::vm::Value::Ref(FormId::PLAYER_REF.0)), ctx);
    let back = std::mem::take(&mut host.coop_checkpoints);
    assert_eq!(back, [(DM_CHECKPOINT, -1, None, true)]);
    assert_eq!(held(&mut host, slugs), 7);
    let mut out = stripped(true);
    for _ in 0..2 {
        guest_hears(&mut out, &back);
        assert_eq!((held(&mut out, collar), held(&mut out, pistol), held(&mut out, slugs)), (0, 1, 60), "back once, the collar gone");
    }

    // A leave with nothing shared, then one with the bunker stage claimed.
    let mut leaver = stripped(false);
    assert!(!leaver.coop_check_out_on_leave().1);
    assert_eq!((held(&mut leaver, collar), held(&mut leaver, pistol), held(&mut leaver, slugs)), (0, 1, 60));
    let mut sharer = stripped(true);
    assert_eq!(sharer.coop_check_out_on_leave(), (0, true));
    assert_eq!((held(&mut sharer, collar), held(&mut sharer, pistol), held(&mut sharer, slugs)), (1, 0, 0));
}

// [observed: FalloutNV.esm SCPT 0x0015E57A and INFO 0x000E2849, fnvtool script decompile, 2026-12-24].
const VALLEY_CHECKPOINT: FormId = FormId(0x000E_3669);

#[test]
fn a_guest_on_an_old_host_keeps_its_gear_and_leaves_both_bunker_lockers_alone() {
    let Some(dir) = data_dir() else { return };
    let mut l = load(&dir);
    let pistol = l.data.edids["weapnv9mmpistol"];
    for locker in [DM_CHECKPOINT, VALLEY_CHECKPOINT] {
        l.data.edids.insert("testlocker".into(), locker);
        let mut g = game(&l);
        g.coop_guest = true;
        g.coop_skip_weapon_checks = true;
        g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
        g.world.add_item(locker, pistol, 2).unwrap();
        let before = g.world.item_count(locker, pistol).unwrap();
        for line in ["player.RemoveAllItems TestLocker", "player.RemoveAllTypedItems TestLocker 1 1", "TestLocker.RemoveAllItems player"] {
            g.run_query(&format!("Begin Function {{ }}\n{line}\nEnd\n"), RunCtx::default()).unwrap();
            assert_eq!(held(&mut g, pistol), 1, "{locker} {line}");
            assert_eq!(g.world.item_count(locker, pistol).unwrap(), before);
            assert!(g.coop_checked.is_empty());
        }
        assert_eq!(g.coop_checkpoint_of(FormId(0x0100_0FBF)), CheckpointGear::Out);
        assert!(g.follow_story_gear(&[(FormId(0x0100_6E8F), true)]).0.is_empty());
    }
}

#[test]
fn a_dead_money_claim_cannot_keep_a_hidden_valley_strip() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut g = game(&l);
    let pistol = l.data.edids["weapnv9mmpistol"];
    let bunker = l.data.by_edid("NVDLC01MQ01").unwrap();
    g.player.claims.done.entry(bunker).or_default().insert(5);
    g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    g.coop_check_in(VALLEY_CHECKPOINT, -1, None);
    assert_eq!(held(&mut g, pistol), 0);
    assert!(g.coop_weapon_holds().is_empty());
    assert!(g.coop_dead_money_hold().is_none());
    g.coop_check_out_on_leave();
    assert_eq!(held(&mut g, pistol), 1);
    assert!(g.coop_checked.is_empty());
    assert_eq!(g.coop_check_out_except_dead_money(), 0);

    // Even a second strip in the same plugin has no way out at the bunker.
    let other = FormId(DM_CHECKPOINT.0 + 1);
    g.strip_containers.as_mut().unwrap().insert(other);
    g.coop_check_in(other, -1, None);
    assert_eq!(g.coop_check_out_on_leave(), (1, false));
    assert_eq!(held(&mut g, pistol), 1);

    // With both holds present, only the bunker can keep anything for the solo exit.
    g.coop_check_in(DM_CHECKPOINT, -1, None);
    g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    g.coop_check_in(VALLEY_CHECKPOINT, -1, None);
    assert_eq!(g.coop_check_out_on_leave(), (1, true));
    assert_eq!(held(&mut g, pistol), 1);
    assert_eq!(g.coop_dead_money_hold(), Some(DM_CHECKPOINT));
    assert!(!g.coop_checked.contains_key(&VALLEY_CHECKPOINT));
    g.coop_check_out(DM_CHECKPOINT);
    assert_eq!(held(&mut g, pistol), 2);
}

#[test]
fn refusal_returns_the_casino_and_unshared_bunker_holds_together() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut g = game(&l);
    let pistol = l.data.edids["weapnv9mmpistol"];
    let casino = FormId(0x0012_7D84); // [observed: Tops locker, coop_weapon_check_data.rs]
    let collar = FormId(0x0100_6E8F);
    g.coop_guest = true;
    g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    g.coop_check_in(casino, 40, None);
    g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    g.coop_check_in(DM_CHECKPOINT, -1, None);
    g.world.add_item(FormId::PLAYER_REF, collar, 1).unwrap();
    g.coop_checkpoint_gear.entry(DM_CHECKPOINT).or_default().push((collar, 1));
    g.coop_skip_weapon_checks = true;
    assert_eq!(held(&mut g, pistol), 0);
    assert_eq!(g.coop_weapon_holds(), [casino]);
    assert_eq!(held(&mut g, collar), 1);
    assert_eq!(g.coop_dead_money_hold(), Some(DM_CHECKPOINT));
    assert_eq!(g.coop_check_out_on_leave(), (2, false));
    assert_eq!(held(&mut g, pistol), 2);
    assert_eq!(held(&mut g, collar), 0);
    assert_eq!(g.coop_check_out_all(), 0);
}

/// The bunker stage equips the jumpsuit and locks the collar on the host's player: a stripped
/// guest that took them wears them the same way. The collar comes off with the rest when the
/// guest leaves with nothing shared, stays locked for its own way out when it claimed the
/// stage, and goes at the host's way out.
#[test]
fn a_guest_wears_the_bunker_stages_gear_until_it_leaves_or_walks_out() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let (mq01, collar, jumpsuit) = (FormId(0x0100_0FBF), FormId(0x0100_6E8F), FormId(0x0100_F3A4));
    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.set_stage(mq01, 5);
    let gifts = std::mem::take(&mut host.coop_rewards.gifts);
    let gear = host.story_gear();
    assert!(gear.contains(&(collar, true)) && gear.contains(&(jumpsuit, false)), "{gear:?}");
    let pistol = l.data.edids["weapnv9mmpistol"];
    let worn = |g: &Game, i: FormId| g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).is_some_and(|inv| inv.is_equipped(i));
    let lock = |g: &Game, i: FormId| g.world.equip_lock(FormId::PLAYER_REF, i);
    // `claimed`: a guest that shares quest progress; without the claim a unique reward among
    // the hand-outs does not come (`coop_uniques`), the collar does.
    let stripped = |claimed: bool| {
        let mut g = game(&l);
        g.coop_guest = true;
        if claimed {
            g.player.claims.stages.entry(mq01).or_default().push(fnv_game::coop_joint::ClaimedStage { stage: 5, line: None });
        }
        g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
        g.run_query(BUNKER_STRIP, RunCtx::default()).unwrap();
        let mut last = None;
        for gift in &gifts {
            g.take_coop_gift(gift, &mut last).unwrap();
        }
        g.coop_wear_hand_outs(&gear);
        assert!(worn(&g, collar));
        assert_eq!(worn(&g, jumpsuit), held(&mut g, jumpsuit) > 0);
        assert_eq!((lock(&g, collar), lock(&g, jumpsuit)), (Some(EquipLock::NoUnequip), None));
        g
    };

    // Left with nothing shared: the collar goes, its own pistol is back.
    let mut plain = stripped(false);
    assert!(!plain.coop_check_out_on_leave().1);
    assert_eq!((held(&mut plain, collar), lock(&plain, collar), held(&mut plain, pistol)), (0, None, 1));

    // Left with the stage claimed: the save keeps the collar locked for its own way out.
    let mut sharer = stripped(true);
    assert!(sharer.coop_check_out_on_leave().1);
    let mut save = sharer.snapshot();
    sharer.coop_story_to_undo().undo_on(&mut save);
    let me = &save.sim.refs[&FormId::PLAYER_REF];
    assert!(me.inventory.as_ref().is_some_and(|i| i.is_equipped(collar)));
    assert_eq!(me.equip_locks.get(&collar), Some(&EquipLock::NoUnequip));

    // The host's way out: the collar gone, the jumpsuit its own, nothing locked.
    let mut out = stripped(true);
    assert_eq!(out.coop_check_out_at_way_out(DM_CHECKPOINT), 1);
    assert_eq!((held(&mut out, collar), held(&mut out, jumpsuit), held(&mut out, pistol)), (0, 1, 1));
    assert_eq!((lock(&out, collar), lock(&out, jumpsuit)), (None, None));
}

/// The run p5990-off (2026-12-22): a guest that shares no quest progress was stripped and
/// then given nothing. It is lent the bunker stage's items, and they go as it leaves.
#[test]
fn an_unsynced_guest_is_lent_the_bunker_stages_gear_until_it_leaves() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let (mq01, collar) = (FormId(0x0100_0FBF), FormId(0x0100_6E8F));
    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.set_stage(mq01, 5);
    let gifts = std::mem::take(&mut host.coop_rewards.gifts);
    // What a guest that missed them is lent is read from the same script.
    let listed: Vec<(FormId, i32)> = gifts.iter().filter(|gift| kind(&host, gift.item) != Some(ItemKind::Note)).map(|gift| (gift.item, gift.count)).collect();
    assert_eq!(fnv_game::coop::stage_hand_outs_of(&l.data, mq01, 5), listed);
    let pistol = l.data.edids["weapnv9mmpistol"];
    let mut g = game(&l);
    g.coop_guest = true;
    g.player.quest_sync.on = Some(false);
    g.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    g.run_query(BUNKER_STRIP, RunCtx::default()).unwrap();
    let mut last = None;
    for gift in &gifts {
        // The note is no gear: it stays refused.
        let gear = kind(&g, gift.item) != Some(ItemKind::Note);
        assert_eq!(g.coop_checkpoint_lends(gift), gear, "{}", l.data.name(gift.item));
        if gear {
            assert!(g.take_coop_gift(gift, &mut last).unwrap() > 0, "{} comes", l.data.name(gift.item));
        }
    }
    g.coop_wear_hand_outs(&host.story_gear());
    assert_eq!(g.world.equip_lock(FormId::PLAYER_REF, collar), Some(EquipLock::NoUnequip));
    assert_eq!((held(&mut g, collar), held(&mut g, pistol)), (1, 0));
    assert!(g.player.claims.is_empty());
    // Everyone down: its save keeps the gear, worn and locked, while its own is held.
    let mut save = g.snapshot();
    g.coop_story_to_undo().undo_on(&mut save);
    let save = game(&l).snapshot().with_character_of(&save);
    let mut g = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &save.sim).unwrap(), g.cfg, &save).unwrap();
    g.coop_guest = true;
    assert_eq!(g.world.equip_lock(FormId::PLAYER_REF, collar), Some(EquipLock::NoUnequip));
    for gift in gifts.iter().filter(|gift| kind(&host, gift.item) != Some(ItemKind::Note)) {
        assert_eq!(held(&mut g, gift.item), gift.count, "{} after the load", l.data.name(gift.item));
    }
    assert_eq!(held(&mut g, pistol), 0);
    assert!(!g.coop_check_out_on_leave().1);
    for gift in &gifts {
        assert_eq!(held(&mut g, gift.item), 0, "{} is gone", l.data.name(gift.item));
    }
    assert_eq!((g.world.equip_lock(FormId::PLAYER_REF, collar), held(&mut g, pistol)), (None, 1));
}

/// Dead Money's gear lives in the Sierra Madre only [design]: the
/// collar, jumpsuit, holorifle and cells NVDLC01MQ01 stage 5 gives the host reach a
/// guest only while Dead Money's checkpoint holds that guest's items, as hand-outs and as
/// story gear; on the way out the guest loses the collar with the host's and keeps the
/// rest, its own items back (the original); a guest outside (a host that set the stage
/// in Goodsprings, a guest that joins later) gets none.
#[test]
fn dead_moneys_gear_stays_in_the_sierra_madre() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let strip = fnv_game::coop::strip_containers_of(&l.data);
    eprintln!("whole-inventory checkpoints: {strip:?}");
    assert!(strip.contains(&DM_CHECKPOINT), "the bunker's container is found from the scripts");
    let mq01 = FormId(0x0100_0FBF);
    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.set_stage(mq01, 5);
    let gifts = std::mem::take(&mut host.coop_rewards.gifts);
    let gear = host.story_gear();
    let names = |v: &[FormId]| v.iter().map(|i| l.data.name(*i)).collect::<Vec<_>>();
    eprintln!("stage 5 hands out {:?}; the host wears {:?}", names(&gifts.iter().map(|g| g.item).collect::<Vec<_>>()), names(&gear.iter().map(|g| g.0).collect::<Vec<_>>()));
    let collar = FormId(0x0100_6E8F);
    assert!(gifts.iter().any(|g| g.item == collar) && gear.iter().any(|g| g.0 == collar), "stage 5 gives and locks on the collar");

    // Outside the Sierra Madre (Goodsprings): nothing, as hand-out or story gear.
    let mut out = game(&l);
    let mut last = None;
    for g in &gifts {
        assert_eq!(out.take_coop_gift(g, &mut last).unwrap(), 0, "outside: no {}", l.data.name(g.item));
    }
    let (on, _) = out.follow_story_gear(&gear);
    assert!(on.iter().all(|i| !gear.iter().any(|g| g.0 == *i && i.0 >> 24 == 1)), "outside: no Dead Money gear worn: {:?}", names(&on));
    for g in &gifts {
        assert_eq!(held(&mut out, g.item), 0, "outside: {} not held", l.data.name(g.item));
    }

    // Through the bunker: the guest's own items go into the checkpoint, the gear comes.
    let mut inside = game(&l);
    let pistol = FormId(0x000E_3778);
    inside.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    inside.coop_guest = true;
    inside.run_query(BUNKER_STRIP, RunCtx::default()).unwrap();
    assert!(inside.coop_checked.contains_key(&DM_CHECKPOINT), "the guest hands over its own");
    assert_eq!(held(&mut inside, pistol), 0);
    // The story gear first, then the hand-outs, as in the game (observed: buckallobill, in game, FNV 1.4.0.525).
    inside.follow_story_gear(&gear);
    let mut last = None;
    for g in &gifts {
        assert!(inside.take_coop_gift(g, &mut last).unwrap() > 0 || held(&mut inside, g.item) > 0, "inside: {} comes", l.data.name(g.item));
    }
    assert!(held(&mut inside, collar) > 0, "inside: the collar");

    // The host's way out: NVDLC01MQ03 stage 100, then the return trigger (SCPT
    // 0x01013FB4 on REFR 0x01013FB3) gives the host's own items back: no hand-outs.
    host.world.add_item(DM_CHECKPOINT, pistol, 1).unwrap();
    host.set_stage(FormId(0x0100_0FC1), 100);
    std::mem::take(&mut host.coop_rewards.gifts);
    let ctx = RunCtx { self_ref: Some(FormId(0x0101_3FB3)), action_ref: Some(FormId::PLAYER_REF), quest: None };
    host.run_event(fnv_game::game::InstKey::Ref { reference: FormId(0x0101_3FB3) }, FormId(0x0101_3FB4), fnv_game::game::event::ON_TRIGGER, Some(fnv_script::vm::Value::Ref(FormId::PLAYER_REF.0)), ctx);
    assert!(held(&mut host, pistol) > 0, "the return trigger gives the host its items back");
    let back: Vec<String> = host.coop_rewards.gifts.iter().map(|g| l.data.name(g.item)).collect();
    assert!(back.is_empty(), "the host's own items given back are no hand-outs: {back:?}");

    // The way out as the original: NVDLC01MQ03 stage 100 takes the host's collar (its
    // story gear now lacks it), the guest loses it too; the checkpoint gives the guest's
    // own items back; the jumpsuit, holorifle and cells stay, the guest's own now.
    let gear_out = host.story_gear();
    assert!(!gear_out.iter().any(|g| g.0 == collar), "stage 100 takes the host's collar: {:?}", names(&gear_out.iter().map(|g| g.0).collect::<Vec<_>>()));
    inside.follow_story_gear(&gear_out);
    assert_eq!(held(&mut inside, collar), 0, "the collar goes with the host's");
    assert!(inside.coop_check_out(DM_CHECKPOINT) > 0);
    assert_eq!(held(&mut inside, pistol), 1, "the guest's own pistol is back");
    inside.follow_story_gear(&gear_out);
    let jumpsuit = FormId(0x0100_F3A4);
    for g in &gifts {
        let k = kind(&inside, g.item);
        if g.item != collar && k != Some(ItemKind::Note) {
            assert!(held(&mut inside, g.item) > 0, "out: the guest keeps {}", l.data.name(g.item));
        }
    }
    let worn = |g: &Game, i: FormId| g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).is_some_and(|inv| inv.is_equipped(i));
    assert!(worn(&inside, jumpsuit), "the jumpsuit stays on, as the host's");
    // A guest that wore its own collar into the checkpoint (a quest item RemoveAllItems
    // leaves it, [documented: GECK wiki RemoveAllItems]) loses it with the host's too.
    let mut own = game(&l);
    own.world.add_item(FormId::PLAYER_REF, collar, 1).unwrap();
    own.world.equip(FormId::PLAYER_REF, collar).unwrap();
    own.coop_check_in(DM_CHECKPOINT, -1, None);
    own.follow_story_gear(&gear);
    assert_eq!(held(&mut own, collar), 1, "its own collar, kept on");
    own.follow_story_gear(&gear_out);
    assert_eq!(held(&mut own, collar), 0, "its own collar goes with the host's");
    // A guest that joins after the way out: none of it.
    let mut late = game(&l);
    let mut last = None;
    for g in &gifts {
        assert_eq!(late.take_coop_gift(g, &mut last).unwrap(), 0, "a late guest gets no {}", l.data.name(g.item));
    }

    // A guest that saves inside the Sierra Madre and loads (design): its save
    // is its own game with the character as it is now (`with_character_of`), the
    // checkpoint's records with it; after the load the way out still gives its own back.
    let mut saver = game(&l);
    saver.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    saver.coop_check_in(DM_CHECKPOINT, -1, None);
    saver.follow_story_gear(&gear);
    let mut last = None;
    for g in &gifts {
        saver.take_coop_gift(g, &mut last).unwrap();
    }
    let base = game(&l).snapshot();
    let save = base.with_character_of(&saver.snapshot());
    let text = serde_json::to_string(&save).unwrap();
    let back: fnv_game::game::GameSnapshot = serde_json::from_str(&text).unwrap();
    assert!(back.coop_checked.contains_key(&DM_CHECKPOINT), "the save keeps what the checkpoint holds");
    assert!(!back.coop_checkpoint_gear.is_empty(), "the save keeps the checkpoint's gear handed out");
    let world = World::restore(&l.forms, &l.refs, &back.sim).unwrap();
    let mut loaded = fnv_extender::restore(&l.data, world, saver.cfg, &back).unwrap();
    assert_eq!(held(&mut loaded, pistol), 0, "loaded: the pistol is still in the checkpoint");
    assert!(held(&mut loaded, collar) > 0, "loaded: the collar is still on");
    loaded.follow_story_gear(&gear);
    loaded.follow_story_gear(&gear_out);
    assert_eq!(held(&mut loaded, collar), 0, "loaded: the collar goes with the host's");
    assert!(loaded.coop_check_out(DM_CHECKPOINT) > 0, "loaded: the checkpoint gives its items back");
    assert_eq!(held(&mut loaded, pistol), 1, "loaded: the guest's own pistol is back");
    assert!(held(&mut loaded, jumpsuit) > 0, "loaded: the jumpsuit is the guest's now");

    // The same save loaded solo (no host, no join): the strip is no weapon hold, and the
    // load keeps it only with shared progression at that quest state. This save shared
    // nothing (no claim of NVDLC01MQ01) and its own world never reached the bunker, so the
    // engine gives the add-on's held items back; before that, nothing else
    // moved [design, owner 2026-12-09].
    let mut solo = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &back.sim).unwrap(), saver.cfg, &back).unwrap();
    assert!(!solo.coop_checked.is_empty(), "solo: the save holds the strip");
    assert!(solo.coop_weapon_holds().is_empty(), "solo: the strip is no weapon hold, nothing to give back");
    assert_eq!(held(&mut solo, pistol), 0, "solo: the pistol is still in the checkpoint");
    assert!(held(&mut solo, collar) > 0, "solo: the collar is still on");
    assert!(solo.coop_checked.contains_key(&DM_CHECKPOINT) && !solo.coop_checkpoint_gear.is_empty(), "solo: the checkpoint's records are kept");
    assert!(!solo.coop_strip_kept_on_solo_load(), "solo: no shared progression, not at that state: given back");
    // Shared progression (a claim of the bunker quest) but an own world not at that state:
    // still given back, nobody soft-locked.
    solo.player.claims.done.entry(mq01).or_default().insert(5);
    assert!(!solo.coop_strip_kept_on_solo_load(), "solo: shared, but its own world never reached the bunker: given back");
    // Shared progression and its own world between the bunker and the way out: the strip
    // and the collar stay for the way out, as in the base game.
    solo.quest(mq01).stages_done.insert(5);
    assert!(solo.coop_strip_kept_on_solo_load(), "solo: shared and at that quest state: the strip is kept");
    // Kept, its own world plays the way out: NVDLC01MQ03 stage 100 takes the collar, and the
    // return trigger (SCPT 0x01013FB4) gives back what the guest handed over in the host's
    // game too (held by the game, not in its own world's container), so nothing is lost.
    let mut kept = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &back.sim).unwrap(), saver.cfg, &back).unwrap();
    kept.player.claims.done.entry(mq01).or_default().insert(5);
    kept.quest(mq01).stages_done.insert(5);
    assert!(kept.coop_strip_kept_on_solo_load(), "kept: shared and at that quest state");
    kept.set_stage(FormId(0x0100_0FC1), 100);
    let ctx = RunCtx { self_ref: Some(FormId(0x0101_3FB3)), action_ref: Some(FormId::PLAYER_REF), quest: None };
    kept.run_event(fnv_game::game::InstKey::Ref { reference: FormId(0x0101_3FB3) }, FormId(0x0101_3FB4), fnv_game::game::event::ON_TRIGGER, Some(fnv_script::vm::Value::Ref(FormId::PLAYER_REF.0)), ctx);
    assert_eq!(held(&mut kept, pistol), 1, "kept: its own way out gives the guest's own pistol back");
    assert!(!kept.coop_checked.contains_key(&DM_CHECKPOINT), "kept: the strip holds nothing any more");
    // Its own world already past the way out: nothing would give it back, so it is given back now.
    let way_out = l.data.by_edid("NVDLC01MQ03").expect("Dead Money's way-out quest");
    solo.quest(way_out).stages_done.insert(100);
    assert!(!solo.coop_strip_kept_on_solo_load(), "solo: shared, but past the way out: given back");

    // A guest that really leaves the host inside the Sierra Madre (no way out played): everything
    // every checkpoint holds, the strip's too, is given back (before its leaving save).
    let mut leaver = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &back.sim).unwrap(), saver.cfg, &back).unwrap();
    assert_eq!(held(&mut leaver, pistol), 0, "left: the pistol is in the checkpoint");
    assert!(held(&mut leaver, collar) > 0, "left: the collar is still on before");
    assert!(leaver.coop_check_out_all() > 0, "left: the checkpoints give the guest's items back");
    assert_eq!(held(&mut leaver, collar), 0, "left: the add-on's collar stays in the add-on");
    assert_eq!(held(&mut leaver, pistol), 1, "left: the guest's own pistol is back");
    assert!(leaver.coop_checked.is_empty(), "left: nothing is held any more");

    // The leave itself asks the same rule as the solo load. No claim of the bunker quest:
    // everything comes back, as above.
    let mut plain = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &back.sim).unwrap(), saver.cfg, &back).unwrap();
    assert!(!plain.coop_strip_kept_on_leave(), "leave, nothing shared: not kept");
    let (n, kept) = plain.coop_check_out_on_leave();
    assert!(n > 0 && !kept, "leave, nothing shared: everything back");
    assert_eq!(held(&mut plain, pistol), 1, "leave, nothing shared: the pistol is back");
    assert_eq!(held(&mut plain, collar), 0, "leave, nothing shared: the collar stays in the add-on");
    // Shared progression that claimed the bunker stage (replayed in its own world after the
    // leave): the strip and the collar stay for its own way out [design, owner 2026-12-09].
    let mut sharer = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &back.sim).unwrap(), saver.cfg, &back).unwrap();
    sharer.player.claims.stages.entry(mq01).or_default().push(fnv_game::coop_joint::ClaimedStage { stage: 5, line: None });
    assert!(sharer.coop_strip_kept_on_leave(), "leave, bunker stage claimed: kept");
    let (n, kept) = sharer.coop_check_out_on_leave();
    assert!(n == 0 && kept, "leave, bunker stage claimed: nothing comes back (no weapon check held anything)");
    assert_eq!(held(&mut sharer, pistol), 0, "leave, bunker stage claimed: the pistol stays in the checkpoint");
    assert!(held(&mut sharer, collar) > 0, "leave, bunker stage claimed: the collar stays on");
    assert!(sharer.coop_checked.contains_key(&DM_CHECKPOINT), "leave, bunker stage claimed: the checkpoint still holds its items");
    // A claim of the way out too: its own world is past it after the replay, so everything comes back.
    sharer.player.claims.done.entry(way_out).or_default().insert(100);
    assert!(!sharer.coop_strip_kept_on_leave(), "leave, way out claimed too: not kept");

    // The leaving save of a sharer, loaded in its own world: the claimed bunker stage is
    // replayed with where the original has the player at that stage, the Villa's start
    // marker (REFR 0x0100527B, where SCPT 0x01010AF0 moves the player), collared.
    let mut arrives = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &back.sim).unwrap(), saver.cfg, &back).unwrap();
    arrives.player.claims.stages.entry(mq01).or_default().push(fnv_game::coop_joint::ClaimedStage { stage: 5, line: None });
    arrives.player.claims.order.push(mq01);
    let (_, kept) = arrives.coop_check_out_on_leave();
    assert!(kept, "arrives: the leave keeps the strip");
    arrives.quests.remove(&mq01);
    let start = l.data.by_edid("DLC01StartMarker").expect("Dead Money's arrival marker");
    assert_eq!(start, FormId(0x0100_527B));
    let (marker_cell, marker_pos) = arrives.world.get(start).map(|m| (m.cell, m.pos)).expect("the marker is placed");
    arrives.replay_claims();
    assert!(arrives.quests.get(&mq01).is_some_and(|q| q.stages_done.contains(&5)), "arrives: the bunker stage is replayed");
    let at = arrives.world.peek(FormId::PLAYER_REF).map(|p| (p.cell, p.pos)).expect("the player");
    assert_eq!(at.1, marker_pos, "arrives: the player stands at the add-on's start marker");
    assert!(at.0.is_some() && marker_cell.is_some(), "arrives: in the Villa's cell");
    assert!(held(&mut arrives, collar) > 0, "arrives: collared");
    assert_eq!(held(&mut arrives, pistol), 0, "arrives: its own pistol is still held for the way out");
    // The strip and stage claim arrived, but the connection failed before the kit.
    let mut missed = game(&l);
    missed.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    missed.coop_check_in(DM_CHECKPOINT, -1, None);
    missed.player.claims.stages.entry(mq01).or_default().push(fnv_game::coop_joint::ClaimedStage { stage: 5, line: None });
    assert!(missed.coop_check_out_on_leave().1);
    missed.replay_claims();
    assert_eq!(missed.world.peek(FormId::PLAYER_REF).unwrap().pos, marker_pos);
    assert_eq!(held(&mut missed, collar), 1);
    assert_eq!(held(&mut missed, pistol), 0);
    assert!(!missed.set_stage(mq01, 5));
    assert_eq!(held(&mut missed, collar), 1);
    // Nothing shared: the replay moves nobody.
    let mut stays = fnv_extender::restore(&l.data, World::restore(&l.forms, &l.refs, &back.sim).unwrap(), saver.cfg, &back).unwrap();
    let before = stays.world.get(FormId::PLAYER_REF).map(|p| (p.cell, p.pos)).ok();
    stays.replay_claims();
    assert_eq!(stays.world.get(FormId::PLAYER_REF).map(|p| (p.cell, p.pos)).ok(), before, "nothing shared: the player stays where its own game was");

    // A sharer that was elsewhere while its host set the bunker stage: its own world gets
    // the stage replayed with the item lines muted, and they are owed. Its own trip to the
    // fountain (SCPT 0x010118E3, which sets that stage) hands them out there, once.
    let stage = gifts.iter().filter(|gift| gift.quest == Some(mq01)).find_map(|gift| gift.stage).expect("arrival stage");
    let inventory = |g: &Game| {
        let inv = g.world.inspect_inventory(FormId::PLAYER_REF).unwrap();
        inv.iter().map(|(item, n)| (item, (n, inv.is_equipped(item), g.world.equip_lock(FormId::PLAYER_REF, item)))).collect::<BTreeMap<_, _>>()
    };
    // Use the ordinary payout from this load order, including what the stage puts on.
    let mut local = game(&l);
    local.run_query(BUNKER_STRIP, RunCtx::default()).unwrap();
    let stripped = inventory(&local);
    assert!(local.set_stage(mq01, stage));
    let paid = inventory(&local);
    let ammo = paid
        .iter()
        .find_map(|(&item, &(n, _, _))| {
            let added = n > stripped.get(&item).map_or(0, |s| s.0);
            (added && kind(&local, item) == Some(ItemKind::Ammo) && !local.world.is_quest_item(item)).then_some(item)
        })
        .expect("transferable ammunition granted on arrival");

    let mut away = game(&l);
    away.world.add_item(FormId::PLAYER_REF, ammo, 1).unwrap();
    away.player.claims.stages.entry(mq01).or_default().push(fnv_game::coop_joint::ClaimedStage { stage, line: None });
    away.player.claims.order.push(mq01);
    let before = away.world.get(FormId::PLAYER_REF).map(|p| (p.cell, p.pos)).ok();
    let personal = inventory(&away);
    away.replay_claims();
    assert_eq!(away.world.get(FormId::PLAYER_REF).map(|p| (p.cell, p.pos)).ok(), before, "away: no strip held, so nobody is moved");
    assert_eq!(inventory(&away), personal, "replay leaves the personal stack alone");
    away.run_query(BUNKER_STRIP, RunCtx::default()).unwrap();
    assert_eq!(inventory(&away), stripped, "the strip takes the personal stack before payout");
    assert!(!away.set_stage(mq01, stage), "away: the stage is already done");
    assert_eq!(inventory(&away), paid, "the same changes in counts, equipment and locks as the ordinary stage");
    assert!(away.player.claims.owed.is_empty(), "away: paid and cleared");
    assert!(!away.set_stage(mq01, stage), "away: set again");
    assert_eq!(inventory(&away), paid, "away: never given twice");
    // Given live in the host's game: the replay owes nothing.
    let mut live = game(&l);
    live.player.claims.stages.entry(mq01).or_default().push(fnv_game::coop_joint::ClaimedStage { stage, line: None });
    live.player.claims.given.entry(mq01).or_default().insert(stage);
    live.replay_claims();
    assert!(live.player.claims.owed.is_empty(), "given live: nothing owed");
    // Kept through the leave (above): the arrival cleared what the replay noted.
    assert!(arrives.player.claims.owed.is_empty(), "arrives: strip and gear kept, nothing owed");
}

#[test]
fn a_solo_load_returning_dead_money_gear_keeps_the_hidden_valley_strip() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let footlocker = FormId(0x000E_3669);
    let pistol = FormId(0x000E_3778);
    let collar = FormId(0x0100_6E8F);
    let mut guest = game(&l);

    guest.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    assert!(guest.coop_check_in(footlocker, -1, None) > 0);
    assert_eq!(held(&mut guest, pistol), 0);
    guest.world.add_item(FormId::PLAYER_REF, pistol, 2).unwrap();
    assert!(guest.coop_check_in(DM_CHECKPOINT, -1, None) > 0);
    assert_eq!(held(&mut guest, pistol), 0);

    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.set_stage(FormId(0x0100_0FBF), 5);
    guest.follow_story_gear(&host.story_gear());
    // The stage hand-out registers the already-worn collar with the checkpoint.
    let mut last = None;
    for gift in &host.coop_rewards.gifts {
        guest.take_coop_gift(gift, &mut last).unwrap();
    }
    assert!(held(&mut guest, collar) > 0);

    let valley = l.data.by_edid("VMS55").unwrap();
    guest.player.claims.done.entry(valley).or_default().insert(1);
    let kept = guest.coop_strip_kept_on_solo_load();
    assert!(!kept);
    assert!(guest.coop_check_out_on_solo_load(kept) > 0);
    assert_eq!(held(&mut guest, pistol), 2);
    assert_eq!(held(&mut guest, collar), 0);
    assert!(!guest.coop_checked.contains_key(&DM_CHECKPOINT));
    assert!(guest.coop_checked[&footlocker].iter().any(|(item, count, _)| *item == pistol && *count == 1));

    assert!(guest.coop_check_out_all() > 0);
    assert_eq!(held(&mut guest, pistol), 3);
    assert!(guest.coop_checked.is_empty());
}

#[test]
fn another_addon_strip_returns_without_releasing_dead_moneys_gear() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut guest = game(&l);
    let other = FormId(0x0700_FFFF);
    let same_addon = FormId(0x0100_FFFF);
    let pistol = FormId(0x000E_3778);
    let mq01 = l.data.by_edid("NVDLC01MQ01").unwrap();
    guest.player.claims.done.entry(mq01).or_default().insert(5);
    guest.quest(mq01).stages_done.insert(5);
    guest.strip_containers = Some([DM_CHECKPOINT, other, same_addon].into_iter().collect());
    for (container, count) in [(DM_CHECKPOINT, 1), (other, 2), (same_addon, 3)] {
        guest.world.add_item(FormId::PLAYER_REF, pistol, count).unwrap();
        assert_eq!(guest.coop_check_in(container, -1, None), count);
    }

    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.set_stage(mq01, 5);
    guest.follow_story_gear(&host.story_gear());
    let mut last = None;
    for gift in &host.coop_rewards.gifts {
        guest.take_coop_gift(gift, &mut last).unwrap();
    }
    let collar = FormId(0x0100_6E8F);
    assert!(guest.coop_checkpoint_gear.contains_key(&DM_CHECKPOINT));
    let kept = guest.coop_strip_kept_on_solo_load();
    assert!(kept);
    assert_eq!(guest.coop_check_out_on_solo_load(kept), 5);
    assert_eq!(held(&mut guest, pistol), 5);
    assert_eq!(held(&mut guest, collar), 1);
    assert!(guest.coop_checked.contains_key(&DM_CHECKPOINT));
    assert!(guest.coop_checkpoint_gear.contains_key(&DM_CHECKPOINT));
    assert!(!guest.coop_checked.contains_key(&other));
    assert!(!guest.coop_checked.contains_key(&same_addon));

    // The host's story has handed this guest more than its pistols by now.
    let handed_over = guest.coop_check_in(other, -1, None);
    assert!(handed_over >= 5);
    assert_eq!(guest.coop_check_out_on_leave(), (handed_over, true));
    assert_eq!(held(&mut guest, pistol), 5);
    assert_eq!(held(&mut guest, collar), 1);
    assert!(guest.coop_checked.contains_key(&DM_CHECKPOINT));
}

#[test]
fn refusal_settles_the_casino_and_both_unshared_strips_together() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let mut guest = game(&l);
    guest.coop_guest = true;
    let pistol = FormId(0x000E_3778);
    let collar = FormId(0x0100_6E8F);
    let locker = FormId(0x0012_7D84);
    let footlocker = l.data.by_edid("HVStripContainer").unwrap();
    for (container, code, count) in [(locker, 40, 1), (footlocker, -1, 2), (DM_CHECKPOINT, -1, 3)] {
        guest.world.add_item(FormId::PLAYER_REF, pistol, count).unwrap();
        assert_eq!(guest.coop_check_in(container, code, None), count);
    }
    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.set_stage(FormId(0x0100_0FBF), 5);
    guest.follow_story_gear(&host.story_gear());
    let mut last = None;
    for gift in &host.coop_rewards.gifts {
        guest.take_coop_gift(gift, &mut last).unwrap();
    }
    guest.coop_skip_weapon_checks = true;
    assert_eq!(guest.coop_weapon_holds(), [locker]);
    assert_eq!(held(&mut guest, collar), 1);
    assert!(guest.coop_checkpoint_gear.contains_key(&DM_CHECKPOINT));
    assert!(guest.coop_checked.contains_key(&footlocker));
    assert_eq!(guest.coop_check_out_on_leave(), (6, false));
    assert_eq!(guest.coop_check_out_on_leave(), (0, false));
    assert_eq!(held(&mut guest, pistol), 6);
    assert_eq!(held(&mut guest, collar), 0);
    assert!(guest.coop_checked.is_empty());
}

#[test]
fn dead_moneys_local_trap_and_host_strip_use_one_guest_hold() {
    use fnv_game::functions::{lookup_name, Args, Ctx, Kind};
    use fnv_script::vm::{ArgValue, Value};

    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let pistol = FormId(0x000E_3778);
    let ctx = Ctx { unit: "test".into(), opcode: 0x10AD, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let Some(Kind::Impl(remove_all_items)) = lookup_name("RemoveAllItems") else { panic!("missing RemoveAllItems") };
    let args = [ArgValue::Value(Value::Ref(DM_CHECKPOINT.0))];

    for host_first in [true, false] {
        let mut guest = game(&l);
        guest.coop_guest = true;
        let before = guest.world.item_count(DM_CHECKPOINT, pistol).unwrap();
        guest.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
        if host_first {
            assert_eq!(guest.coop_check_in(DM_CHECKPOINT, -1, None), 1);
            guest.world.add_item(FormId::PLAYER_REF, pistol, 2).unwrap();
        }
        remove_all_items(&mut guest, &ctx, &Args(&args)).unwrap();
        assert!(guest.coop_checked.contains_key(&DM_CHECKPOINT), "a host strip arriving after the trap sees an existing hold");
        assert_eq!(guest.world.item_count(DM_CHECKPOINT, pistol).unwrap(), before);
        let remaining = if host_first { 2 } else { 0 };
        assert_eq!(held(&mut guest, pistol), remaining);
        assert_eq!(guest.coop_check_out(DM_CHECKPOINT), 1);
        assert_eq!(guest.coop_check_out(DM_CHECKPOINT), 0);
        assert_eq!(held(&mut guest, pistol), remaining + 1);

        // The host's return already arrived, but the guest's local script can still run
        // before the next update of the host's locker inventory.
        guest.world.add_item(DM_CHECKPOINT, pistol, 1).unwrap();
        let return_ctx = Ctx { on: Some(DM_CHECKPOINT), ..ctx.clone() };
        let return_args = [ArgValue::Value(Value::Ref(FormId::PLAYER_REF.0))];
        remove_all_items(&mut guest, &return_ctx, &Args(&return_args)).unwrap();
        assert_eq!(held(&mut guest, pistol), remaining + 1);
        assert_eq!(guest.world.item_count(DM_CHECKPOINT, pistol).unwrap(), before + 1);
    }
}

/// The host's own strip is told to its guests only into a container that gives them their own
/// back when it is opened.
#[test]
fn the_host_announces_a_strip_only_into_a_strip_container() {
    use fnv_game::functions::{lookup_name, Args, Ctx, Kind};
    use fnv_script::vm::{ArgValue, Value};

    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let footlocker = l.data.by_edid("HVStripContainer").expect("the bunker's strip container");
    let ctx = Ctx { unit: "test".into(), opcode: 0x10AD, on: Some(FormId::PLAYER_REF), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    let Some(Kind::Impl(remove_all_items)) = lookup_name("RemoveAllItems") else { panic!("missing RemoveAllItems") };
    let args = [ArgValue::Value(Value::Ref(footlocker.0))];
    for known in [true, false] {
        let mut host = game(&l);
        host.coop_effects = Some(Vec::new());
        if !known {
            host.strip_containers = Some([DM_CHECKPOINT].into_iter().collect());
        }
        host.world.add_item(FormId::PLAYER_REF, FormId(0x000E_3778), 1).unwrap();
        remove_all_items(&mut host, &ctx, &Args(&args)).unwrap();
        assert_eq!(host.coop_checkpoints.len(), usize::from(known), "told once: {known}");
        assert_eq!(host.coop_checkpoint_holds.contains(&footlocker), known);
    }
}

/// A host's loaded save says whether its player is stripped at Hidden Valley's container: the
/// quest past the strip and things in the container, never one alone (a guest that waits for a
/// return that cannot come would lose its gear for the session).
#[test]
fn a_loaded_host_is_stripped_by_its_quest_and_its_container() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let footlocker = l.data.by_edid("HVStripContainer").expect("the bunker's strip container");
    let quest = l.data.by_edid("VMS55").expect("Still in the Dark");
    let empty = World::new(&l.forms, &l.refs, SimConfig::default());
    let mut played = World::new(&l.forms, &l.refs, SimConfig::default());
    played.add_item(footlocker, FormId(0x000E_3778), 1).unwrap();

    let mut host = game(&l);
    assert!(!host.coop_host_stripped_in(&played, footlocker), "before the strip");
    host.quest(quest).stages_done.insert(1);
    assert!(!host.coop_host_stripped_in(&empty, footlocker), "the gear taken out again");
    assert!(host.coop_checkpoint_holds.is_empty());
    assert!(host.coop_host_stripped_in(&played, footlocker), "between the strip and the footlocker");
    assert!(host.coop_checkpoint_holds.contains(&footlocker), "recorded: opening it tells the guests");
    assert!(!host.coop_host_stripped_in(&played, DM_CHECKPOINT), "Dead Money's goes by the host's story");

    let mut former_guest = game(&l);
    former_guest.quest(quest).stages_done.insert(1);
    former_guest.player.claims.done.entry(quest).or_default().insert(1);
    former_guest.world.add_item(FormId::PLAYER_REF, FormId(0x000E_3778), 1).unwrap();
    assert!(former_guest.coop_check_in(footlocker, -1, None) > 0);
    assert!(former_guest.coop_strip_held_on_solo_load(footlocker));
    assert!(former_guest.coop_host_stripped_in(&empty, footlocker));
    assert!(former_guest.coop_checkpoint_holds.contains(&footlocker));

    // A guest can sit out Hidden Valley's strip with its questline; Dead Money's takes everyone.
    let lines = host.coop_strip_lines();
    let bit = fnv_game::coop_questlines::bit(fnv_game::coop_questlines::index("bos").unwrap());
    assert!(lines.iter().any(|(c, m)| *c == footlocker && m & bit != 0), "{lines:X?}");
    assert!(lines.iter().all(|(c, _)| *c != DM_CHECKPOINT), "{lines:X?}");
}

/// The Hidden Valley bunker's strip (bug 217): its container is found from the scripts, a
/// guest's gear goes in and comes back, and a solo load keeps it only with shared progression
/// in Still in the Dark, the own world past the strip and the footlocker open to it now or
/// after the deal (`Game::coop_hidden_valley_kept_on_solo_load`).
#[test]
fn hidden_valleys_strip_holds_a_guests_gear_and_a_solo_load_keeps_it_only_at_that_state() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let footlocker = l.data.by_edid("HVStripContainer").expect("the bunker's strip container");
    let quest = l.data.by_edid("VMS55").expect("Still in the Dark");
    assert!(fnv_game::coop::strip_containers_of(&l.data).contains(&footlocker), "the bunker's container is found from the scripts");

    // A sharing guest stripped with the host: its own gear goes in, and comes back.
    let mut guest = game(&l);
    let pistol = FormId(0x000E_3778);
    guest.world.add_item(FormId::PLAYER_REF, pistol, 1).unwrap();
    assert!(guest.coop_check_in(footlocker, -1, None) > 0, "the guest hands over its own");
    assert_eq!(held(&mut guest, pistol), 0);
    assert!(guest.coop_weapon_holds().is_empty(), "the strip is no weapon hold: no door out gives it back");
    assert!(guest.is_strip_container(footlocker));

    // A solo load of that save: no shared progression, given back.
    assert!(!guest.coop_strip_held_on_solo_load(footlocker), "no shared progression: given back");
    guest.player.claims.done.entry(quest).or_default().insert(0);
    assert!(!guest.coop_strip_held_on_solo_load(footlocker), "shared, but not at the strip in either world: given back");
    // As the load finds it (run n217b2): the strip's stage claimed in the host's world, not
    // yet replayed into this one (`replay_claims` runs with the engine's part of the load).
    guest.player.claims.stages.entry(quest).or_default().push(fnv_game::coop_joint::ClaimedStage { stage: 1, line: None });
    assert!(guest.coop_strip_held_on_solo_load(footlocker), "the strip's stage claimed, its replay still ahead: kept for the footlocker");
    guest.player.claims.stages.clear();
    assert!(!guest.coop_strip_held_on_solo_load(footlocker));
    guest.quest(quest).stages_done.insert(1);
    assert!(guest.coop_strip_held_on_solo_load(footlocker), "shared, past the strip, the deal ahead: kept for the footlocker");
    // Past the deal: kept only while its own world's footlocker can be opened.
    guest.quest(quest).stages_done.insert(10);
    let open = guest.world.peek(footlocker).is_some_and(|s| s.enabled());
    assert_eq!(guest.coop_strip_held_on_solo_load(footlocker), open, "past the deal: kept only with the footlocker open");
    // Dead Money's rule is not asked for the base game's container, nor Hidden Valley's for Dead Money's.
    assert!(!guest.coop_strip_held_on_solo_load(DM_CHECKPOINT), "not in Dead Money: given back");

    assert_eq!(guest.coop_check_out(footlocker), 1, "the footlocker gives its own back");
    assert_eq!(held(&mut guest, pistol), 1);
}

/// A quest the host fails (a Fail Quest stage) is kept for its guests, as a completion
/// is (the host showed 10 "Quest failed" [observed: buckallobill, in game, FNV 1.4.0.525]; the guest none [design: a found bug]). The
/// guest lists it once as failed, and a completed quest that fails after is told again.
#[test]
fn the_hosts_failed_quest_is_kept_for_the_guests() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    // Every named quest with a Fail Quest stage, from the data (VMS16's stage 110 among
    // them [observed: `L5.quest.stage_order`]).
    let failing: Vec<(FormId, i32)> = l
        .data
        .quests
        .iter()
        .filter(|(_, q)| q.name.as_deref().is_some_and(|n| !n.trim().is_empty()))
        .filter_map(|(id, q)| q.stages.iter().find(|(_, es)| es.iter().any(|e| e.flags & fnv_game::quest::STAGE_FAIL != 0)).map(|(s, _)| (*id, *s)))
        .collect();
    assert!(failing.len() >= 5, "named quests with a Fail Quest stage: {}", failing.len());
    let (q, stage) = failing[0];
    let mut host = game(&l);
    host.coop_rewards.on = true;
    host.set_stage(q, stage);
    assert!(host.quests[&q].failed, "the stage fails {q}");
    assert_eq!(host.coop_rewards.ended, vec![(q, true)], "the host keeps {q} for its guests");
    // Not twice: a second fail stage of the same quest is no news.
    host.coop_rewards.ended.clear();
    host.set_stage(q, stage);
    assert!(host.coop_rewards.ended.is_empty());
    // A solo game keeps nothing.
    let mut solo = game(&l);
    solo.set_stage(q, stage);
    assert!(solo.quests[&q].failed && solo.coop_rewards.ended.is_empty());

    let mut guest = game(&l);
    guest.coop_guest = true;
    guest.coop_set_host_quest(Some(fnv_game::coop::HostQuest { quest: q, objectives: BTreeMap::from([(10, true), (20, false)]), completed: false, failed: false }));
    guest.coop_set_host_quest(None);
    assert_eq!(guest.coop_host_objectives.get(&q), Some(&BTreeMap::from([(10, true), (20, false)])), "the objectives the host's view showed stay for the ended quest's page");
    assert!(guest.coop_host_quest_ended(q, true), "news the first time");
    assert!(!guest.coop_host_quest_ended(q, true), "not told twice");
    assert!(!guest.coop_host_quest_ended(q, false), "a completion after a failure is no news");
    assert_eq!(guest.coop_host_ended, vec![(q, true)]);
    let other = failing[1].0;
    assert!(guest.coop_host_quest_ended(other, false), "completed");
    assert!(guest.coop_host_quest_ended(other, true), "then failed: told");
    assert_eq!(guest.coop_host_ended, vec![(q, true), (other, true)]);
    guest.coop_forget_host_quests();
    assert!(guest.coop_host_ended.is_empty() && guest.coop_host_objectives.is_empty());
}

/// A quest completed reaches the guests though its completion pays nothing, and a Fail
/// Quest stage in the same frame adds no failure: a completed quest stays completed
/// (docs/spec-notes/scripts.md, "A Fail Quest stage on a quest already completed"). I
/// FORGOT TO REMEMBER TO FORGET (VMS39) has its Complete Quest flag on stage 70 and its Fail Quest flag on stage 80
/// [observed: FalloutNV.esm QUST 0x001349A7, fnvtool esm decode, 2026-12-24].
#[test]
fn a_quest_completed_then_given_its_fail_stage_reaches_the_guest_as_completed() {
    let Some(dir) = data_dir() else { return };
    let l = load(&dir);
    let q = l.data.by_edid("VMS39").expect("VMS39");
    let stages = &l.data.quests[&q].stages;
    let flagged = |f: u8| stages.iter().find(|(_, es)| es.iter().any(|e| e.flags & f != 0)).map(|(s, _)| *s);
    let complete = flagged(fnv_game::quest::STAGE_COMPLETE).expect("a Complete Quest stage");
    let fail = flagged(fnv_game::quest::STAGE_FAIL).expect("a Fail Quest stage");
    assert!(complete < fail, "VMS39 completes at {complete} before it fails at {fail}");
    let mut host = game(&l);
    host.coop_rewards.on = true;
    // Its first stage shows an objective (Travel to Bitter Springs with Boone
    // [observed: buckallobill, in game, FNV 1.4.0.525]).
    host.set_stage(q, *stages.keys().next().expect("a stage"));
    // Both stages in one frame: the host's sync takes them together.
    host.set_stage(q, complete);
    host.set_stage(q, fail);
    assert!(host.quests[&q].completed && !host.quests[&q].failed, "it stays completed");
    assert_eq!(host.coop_rewards.ended, vec![(q, false)], "the completion only");
    let mut guest = game(&l);
    guest.coop_guest = true;
    let told: Vec<bool> = std::mem::take(&mut host.coop_rewards.ended).into_iter().map(|(q, failed)| guest.coop_host_quest_ended(q, failed)).collect();
    assert_eq!(told, [true], "the guest tells it once");
    assert_eq!(guest.coop_host_ended, vec![(q, false)], "and lists it as completed");
    // The host's story, which every guest's quest list reads (a guest that joins later
    // too), carries it as ended with its objectives (design: the guest listed
    // only the host's active quest).
    let view = host.story_view();
    let s = &view.quests[&q];
    assert!(s.ended && !s.failed, "ended, not failed, in the story");
    assert!(!s.objectives.is_empty(), "with the objectives the host was shown");
    let shown: Vec<i32> = host.quests[&q].objectives.iter().filter(|(_, o)| o.displayed || o.completed).map(|(i, _)| *i).collect();
    assert_eq!(s.objectives.keys().copied().collect::<Vec<_>>(), shown);
}
