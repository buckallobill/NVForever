//! #9521: what a co-op guest loots, buys and wears in the host's world is in its own save,
//! through the file, after it leaves and joins again and after it hosts from that save;
//! what the host's story handed it is not, and the guest is told so once. Synthetic
//! records built in memory (no game data).

use super::*;
use crate::script_draw::tests::{play_over, record, sub, top};
use fnv_game::coop_rewards::Gift;
use fnv_game::functions::{items, Args, Ctx};
use fnv_script::vm::{ArgValue, Value};
use fnv_sim::inventory::Extra;
use fnv_sim::FormId;

const ME: FormId = FormId::PLAYER_REF;
const CAPS: FormId = FormId(0xF);
const RIFLE: FormId = FormId(0xA00);
const JACKET: FormId = FormId(0xA01);
const JUNK: FormId = FormId(0xA02);
const ROUNDS: FormId = FormId(0xA03);
const BERET: FormId = FormId(0xA04);
const CRATE: FormId = FormId(0xB00);
const SHOP: FormId = FormId(0xB01);
const QUEST: FormId = FormId(0x900);

fn z(s: &str) -> Vec<u8> {
    [s.as_bytes(), &[0]].concat()
}

/// A run of the game over the test's records with the save file `load` put back, as a load
/// does: a crate to loot, a shop's stock and nothing carried.
fn run(dir: &std::path::Path, load: Option<&std::path::Path>) -> World {
    let item = |sig: &[u8; 4], id: FormId, edid: &str, name: &str, data: Vec<u8>| record(sig, 0, id.0, &[sub(b"EDID", z(edid)), sub(b"FULL", z(name)), sub(b"DATA", data)]);
    // WEAP DATA: value, health, weight, damage, clip. ARMO DATA: value, health, weight.
    let weap = [100i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), 5f32.to_le_bytes().to_vec(), 20i16.to_le_bytes().to_vec(), vec![5]].concat();
    let armo = [100i32.to_le_bytes().to_vec(), 100i32.to_le_bytes().to_vec(), 5f32.to_le_bytes().to_vec()].concat();
    let misc = || [1i32.to_le_bytes().to_vec(), 0f32.to_le_bytes().to_vec()].concat();
    // BMDT: the body slots (0x04 the upper body, 0x400 the hat), then the flags.
    let worn = |id: FormId, edid: &str, name: &str, slots: u32| record(b"ARMO", 0, id.0, &[sub(b"EDID", z(edid)), sub(b"FULL", z(name)), sub(b"BMDT", [slots.to_le_bytes(), [0; 4]].concat()), sub(b"DATA", armo.clone())]);
    let armor = [worn(JACKET, "TJacket", "Test Jacket", 0x04), worn(BERET, "TBeret", "Test Beret", 0x400)].concat();
    let miscs = [item(b"MISC", CAPS, "Caps001", "Test Caps", misc()), item(b"MISC", JUNK, "TJunk", "Test Junk", misc()), item(b"MISC", ROUNDS, "TRounds", "Test Rounds", misc())].concat();
    let play = play_over(&[
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"WEAP", &item(b"WEAP", RIFLE, "TRifle", "Test Rifle", weap)),
        top(b"ARMO", &armor),
        top(b"MISC", &miscs),
        top(b"CONT", &[record(b"CONT", 0, CRATE.0, &[sub(b"EDID", z("TCrate"))]), record(b"CONT", 0, SHOP.0, &[sub(b"EDID", z("TShop"))])].concat()),
        top(b"QUST", &record(b"QUST", 0, QUEST.0, &[sub(b"EDID", z("TQuest")), sub(b"DATA", vec![0; 8])])),
    ]);
    let plugins = plugin_list(&play);
    let mut scripts = ScriptState::over_plugins(play.lo.plugins);
    let mut sim = SimState::new(play.lo, play.schema, play.index);
    let rt = scripts.rt.as_mut().unwrap();
    if let Some(path) = load {
        let (_, body, _) = read_for_load(path, &plugins).unwrap();
        rt.restore_save(&mut sim, body.game).unwrap();
    } else {
        crate::script::with_world(rt, &mut sim, |rt| rt.game.new_game());
    }
    let mut world = World::new();
    world.insert_resource(play);
    world.insert_resource(sim);
    world.insert_resource(scripts);
    world.insert_resource(SaveConfig::with_dir(Some(dir.to_path_buf())));
    world.init_resource::<SaveHooks>();
    world.init_resource::<SaveWrites>();
    world.init_resource::<crate::loading::Loading>();
    world.init_resource::<crate::corner_messages::CornerMessages>();
    world
}

fn on_game<R>(world: &mut World, f: impl FnOnce(&mut fnv_game::Game) -> R) -> R {
    world.resource_scope(|world, mut sim: Mut<SimState>| {
        let mut st = world.resource_mut::<ScriptState>();
        crate::script::with_world(st.rt.as_mut().unwrap(), &mut sim, |rt| f(&mut rt.game))
    })
}

fn join(world: &mut World) {
    world.insert_resource(KeepSolo);
    keep_solo(world);
    assert!(world.resource::<SoloBase>().0.is_some());
    on_game(world, |g| g.coop_guest = true);
}

/// Everything the player carries, with its condition, mods and whether it is worn.
fn carried(world: &mut World) -> Vec<(FormId, Extra, i32)> {
    on_game(world, |g| g.world.peek(ME).unwrap().inventory.as_ref().map(|i| i.groups().collect()).unwrap_or_default())
}

/// Save and write the file, as the writer thread does.
fn save(world: &mut World, name: &str) -> PathBuf {
    save_now(world, &SaveRequest { name: name.into(), kind: SaveKind::Manual }).unwrap();
    let u = world.resource_mut::<SaveWrites>().waiting.pop().unwrap();
    fnv_save::write(&u.path, &u.header, &[], &u.body.to_bytes(), false).unwrap();
    u.path
}

fn told(world: &mut World) -> Vec<String> {
    world.resource_mut::<crate::corner_messages::CornerMessages>().take_announced().into_iter().map(|(t, _, _)| t).collect()
}

fn script_ctx(on: FormId) -> Ctx {
    Ctx { unit: "test".into(), opcode: 0, on: Some(on), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false }
}

fn script_gift(g: &mut fnv_game::Game, health: f64) {
    let args = [ArgValue::Value(Value::Ref(RIFLE.0)), ArgValue::Value(Value::Num(1.0)), ArgValue::Value(Value::Num(health))];
    items::add_item_health_percent(g, &script_ctx(ME), &Args(&args)).unwrap();
}

/// The story's plain rifle was put away in the host's world. Taking the gift back must not
/// take the modded one the character brought from its own game.
#[test]
fn spending_a_plain_gift_keeps_the_modded_weapon_brought_from_home() {
    let dir = std::env::temp_dir().join(format!("nvf-own-weapon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    let rifle = Extra { condition: Some(0.4), mods: 3, ..Extra::default() };
    on_game(&mut world, |g| {
        g.world.add_item_extra(ME, RIFLE, 1, rifle).unwrap();
        g.world.equip(ME, RIFLE).unwrap();
    });
    let own = carried(&mut world);
    join(&mut world);
    on_game(&mut world, |g| {
        let crate_ref = g.world.place(CRATE, None, [0.0; 3], [0.0; 3], 1).unwrap();
        script_gift(g, 1.0);
        assert_eq!(g.world.transfer(ME, crate_ref, RIFLE, 1), Ok(1));
    });
    assert_eq!(carried(&mut world), own);
    let path = save(&mut world, "spent");
    assert!(told(&mut world).is_empty());
    assert_eq!(carried(&mut world), own);
    drop(world);
    assert_eq!(carried(&mut run(&dir, Some(&path))), own);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn spending_a_gift_then_refitting_the_second_own_weapon_keeps_both() {
    let dir = std::env::temp_dir().join(format!("nvf-refit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    let rifle = |mods| Extra { mods, ..Extra::default() };
    on_game(&mut world, |g| {
        for mods in [1, 2] {
            g.world.add_item_extra(ME, RIFLE, 1, rifle(mods)).unwrap();
        }
    });
    join(&mut world);
    on_game(&mut world, |g| {
        script_gift(g, 1.0);
        assert_eq!(g.world.remove_item(ME, RIFLE, 1), Ok(1));
        let inv = g.world.inventory_mut(ME).unwrap();
        assert!(inv.set_mods_one(RIFLE, rifle(2), 6));
    });
    let path = save(&mut world, "refitted");
    drop(world);
    let mut saved = carried(&mut run(&dir, Some(&path)));
    saved.sort_by_key(|(_, unit, _)| unit.mods);
    assert_eq!(saved, [(RIFLE, rifle(1), 1), (RIFLE, rifle(6), 1)]);
    let _ = std::fs::remove_dir_all(dir);
}

/// The same with the gift still carried, but fitted with other mods and worn: the gift
/// goes, whichever of the two is found first.
#[test]
fn a_story_gift_fitted_with_mods_is_taken_back_and_the_own_weapon_stays() {
    let dir = std::env::temp_dir().join(format!("nvf-modded-gift-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    let own = Extra { condition: Some(0.4), mods: 3, ..Extra::default() };
    on_game(&mut world, |g| g.world.add_item_extra(ME, RIFLE, 1, own).unwrap());
    join(&mut world);
    on_game(&mut world, |g| {
        script_gift(g, 1.0);
        let inv = g.world.inventory_mut(ME).unwrap();
        let gift = inv.groups().find(|(_, e, _)| e.mods == 0).unwrap().1;
        assert!(inv.set_mods_one(RIFLE, gift, 4));
        assert!(inv.set_equipped_at(RIFLE, fnv_sim::inventory::Pick::row(None, 4)));
    });
    let path = save(&mut world, "fitted");
    assert_eq!(carried(&mut world).len(), 2);
    assert_eq!(told(&mut world).len(), 1);
    save(&mut world, "again");
    assert!(told(&mut world).is_empty());
    drop(world);
    assert_eq!(carried(&mut run(&dir, Some(&path))), [(RIFLE, own, 1)]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_spent_script_gift_does_not_cost_a_plain_copy_or_a_later_pickup() {
    let dir = std::env::temp_dir().join(format!("nvf-spent-script-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    on_game(&mut world, |g| g.world.add_item(ME, RIFLE, 1).unwrap());
    join(&mut world);
    on_game(&mut world, |g| {
        script_gift(g, 1.0);
        assert_eq!(g.world.remove_item(ME, RIFLE, 1), Ok(1));
        g.world.add_item(ME, RIFLE, 1).unwrap();
    });
    let path = save(&mut world, "picked-up");
    assert_eq!(carried(&mut run(&dir, Some(&path))), [(RIFLE, Extra::default(), 2)]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn spending_one_of_two_identically_worn_rifles_keeps_the_guests_copy() {
    let dir = std::env::temp_dir().join(format!("nvf-identical-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    let own = Extra { condition: Some(0.5), ..Extra::default() };
    on_game(&mut world, |g| g.world.add_item_extra(ME, RIFLE, 1, own).unwrap());
    join(&mut world);
    on_game(&mut world, |g| {
        script_gift(g, 0.5);
        assert_eq!(g.world.remove_item(ME, RIFLE, 1), Ok(1));
    });
    let path = save(&mut world, "identical");
    assert_eq!(carried(&mut run(&dir, Some(&path))), [(RIFLE, own, 1)]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_the_unclaimed_weapon_leaves_even_after_the_guest_spends_its_original() {
    let dir = std::env::temp_dir().join(format!("nvf-claimed-weapon-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    on_game(&mut world, |g| g.world.add_item(ME, RIFLE, 1).unwrap());
    join(&mut world);
    on_game(&mut world, |g| {
        assert_eq!(g.world.remove_item(ME, RIFLE, 1), Ok(1));
        let gift = |stage| Gift { batch: stage as u32, item: RIFLE, count: 1, quest: Some(QUEST), stage: Some(stage) };
        assert_eq!(g.take_coop_gift(&gift(10), &mut None), Ok(1));
        let inv = g.world.inventory_mut(ME).unwrap();
        let first = inv.groups().next().unwrap().1;
        assert!(inv.set_mods_one(RIFLE, first, 4));
        // The ordinary guest accepts a second hand-out only while the first is stored.
        let stash = g.world.place(CRATE, None, [0.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(g.world.transfer(ME, stash, RIFLE, 1), Ok(1));
        assert_eq!(g.take_coop_gift(&gift(20), &mut None), Ok(1));
        assert_eq!(g.world.transfer(stash, ME, RIFLE, 1), Ok(1));
        g.player.claims.done.entry(QUEST).or_default().insert(20);
    });
    let path = save(&mut world, "claimed");
    assert_eq!(carried(&mut run(&dir, Some(&path))), [(RIFLE, Extra::default(), 1)]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_scripted_drop_resets_condition_but_the_gift_still_leaves_after_pickup() {
    let dir = std::env::temp_dir().join(format!("nvf-fresh-drop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    join(&mut world);
    on_game(&mut world, |g| {
        script_gift(g, 0.5);
        let dropped = g.world.drop_item_fresh(ME, RIFLE, 1).unwrap()[0];
        assert_eq!(g.world.peek(dropped).unwrap().extra.condition, None);
        g.world.activate(ME, dropped).unwrap();
    });
    assert_eq!(carried(&mut world).len(), 1);
    let path = save(&mut world, "picked-up");
    assert!(carried(&mut run(&dir, Some(&path))).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

fn refitted_hand_out(g: &mut fnv_game::Game) -> Extra {
    let gift = Gift { batch: 1, item: RIFLE, count: 1, quest: Some(QUEST), stage: Some(10) };
    assert_eq!(g.take_coop_gift(&gift, &mut None), Ok(1));
    let inv = g.world.inventory_mut(ME).unwrap();
    let unit = inv.groups().next().unwrap().1;
    assert!(inv.set_mods_one(RIFLE, unit, 4));
    assert!(inv.set_condition_one(RIFLE, Extra { mods: 4, ..unit }, 0.5));
    Extra { mods: 4, condition: Some(0.5), ..Extra::default() }
}

#[test]
fn a_confiscated_hand_out_comes_back_only_in_saves_that_claim_its_stage() {
    let dir = std::env::temp_dir().join(format!("nvf-confiscated-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    join(&mut world);
    let rifle = on_game(&mut world, |g| {
        let rifle = refitted_hand_out(g);
        let args = [ArgValue::Value(Value::Ref(RIFLE.0)), ArgValue::Value(Value::Num(1.0))];
        items::remove_item(g, &script_ctx(ME), &Args(&args)).unwrap();
        rifle
    });
    assert!(carried(&mut world).is_empty());
    let before = save(&mut world, "unclaimed");
    on_game(&mut world, |g| assert!(g.player.claims.done.entry(QUEST).or_default().insert(10)));
    let after = save(&mut world, "claimed");
    assert!(carried(&mut world).is_empty());
    assert!(told(&mut world).is_empty());
    assert!(carried(&mut run(&dir, Some(&before))).is_empty());
    assert_eq!(carried(&mut run(&dir, Some(&after))), [(RIFLE, rifle, 1)]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn returning_an_earned_hand_out_cancels_the_refund_and_selling_it_gets_none() {
    let dir = std::env::temp_dir().join(format!("nvf-returned-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    join(&mut world);
    let (rifle, stash) = on_game(&mut world, |g| {
        let rifle = refitted_hand_out(g);
        g.player.claims.done.entry(QUEST).or_default().insert(10);
        let stash = g.world.place(CRATE, None, [0.0; 3], [0.0; 3], 1).unwrap();
        items::remove_all_items(g, &script_ctx(ME), &Args(&[ArgValue::Value(Value::Ref(stash.0))])).unwrap();
        (rifle, stash)
    });
    assert!(carried(&mut world).is_empty());
    let held = save(&mut world, "held");
    assert_eq!(carried(&mut run(&dir, Some(&held))), [(RIFLE, rifle, 1)]);
    on_game(&mut world, |g| {
        items::remove_all_items(g, &script_ctx(stash), &Args(&[ArgValue::Value(Value::Ref(ME.0))])).unwrap();
    });
    let returned = save(&mut world, "returned");
    assert_eq!(carried(&mut run(&dir, Some(&returned))), [(RIFLE, rifle, 1)]);
    on_game(&mut world, |g| {
        let shop = g.world.place(SHOP, None, [0.0; 3], [0.0; 3], 1).unwrap();
        assert_eq!(g.world.transfer_at(ME, shop, RIFLE, 1, fnv_sim::inventory::Pick::row(rifle.condition, rifle.mods)), Ok(1));
    });
    let sold = save(&mut world, "sold");
    assert!(carried(&mut run(&dir, Some(&sold))).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

fn check_in_rifle(g: &mut fnv_game::Game) {
    let num = |v| ArgValue::Value(Value::Num(v));
    let args = [ArgValue::Value(Value::Ref(CRATE.0)), num(0.0), num(1.0), num(40.0)];
    items::remove_all_typed_items(g, &script_ctx(ME), &Args(&args)).unwrap();
}

fn checked_personal_rifle(dir: &std::path::Path, service: bool) -> (World, Extra) {
    let mut world = run(dir, None);
    let rifle = Extra { condition: Some(0.4), mods: 3, ..Extra::default() };
    on_game(&mut world, |g| g.world.add_item_extra(ME, RIFLE, 1, rifle).unwrap());
    join(&mut world);
    on_game(&mut world, |g| {
        // A guest's service line runs with story counting suspended.
        g.guest_service = u32::from(service);
        assert_eq!(g.story_counts(&script_ctx(ME)), !service);
        check_in_rifle(g);
        g.guest_service = 0;
    });
    assert!(carried(&mut world).is_empty());
    (world, rifle)
}

#[test]
fn a_counted_door_return_after_a_service_check_keeps_the_guests_rifle() {
    let dir = std::env::temp_dir().join(format!("nvf-door-return-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut world, rifle) = checked_personal_rifle(&dir, true);
    on_game(&mut world, |g| {
        assert!(g.story_counts(&script_ctx(CRATE)));
        items::remove_all_items(g, &script_ctx(CRATE), &Args(&[ArgValue::Value(Value::Ref(ME.0))])).unwrap();
    });
    let path = save(&mut world, "returned");
    assert_eq!(carried(&mut run(&dir, Some(&path))), [(RIFLE, rifle, 1)]);
    assert_eq!(carried(&mut world), [(RIFLE, rifle, 1)]);
    assert!(told(&mut world).is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

fn assert_one_rifle_on_checkout(world: &mut World, dir: &std::path::Path, rifle: Extra) {
    let path = save(world, "checked");
    let mut loaded = run(dir, Some(&path));
    assert!(carried(&mut loaded).is_empty());
    assert_eq!(on_game(&mut loaded, |g| g.coop_check_out(CRATE)), 1);
    assert_eq!(carried(&mut loaded), [(RIFLE, rifle, 1)]);
}

#[test]
fn a_counted_check_in_keeps_the_guests_only_rifle_in_the_locker_until_checkout() {
    let dir = std::env::temp_dir().join(format!("nvf-own-checked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (mut world, rifle) = checked_personal_rifle(&dir, false);
    assert_one_rifle_on_checkout(&mut world, &dir, rifle);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn taking_an_earned_rifle_back_by_hand_prevents_a_refund_even_at_a_checkpoint() {
    let dir = std::env::temp_dir().join(format!("nvf-recovered-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    join(&mut world);
    let rifle = on_game(&mut world, |g| {
        let rifle = refitted_hand_out(g);
        g.player.claims.done.entry(QUEST).or_default().insert(10);
        let stash = g.world.place(CRATE, None, [0.0; 3], [0.0; 3], 1).unwrap();
        items::remove_all_items(g, &script_ctx(ME), &Args(&[ArgValue::Value(Value::Ref(stash.0))])).unwrap();
        assert_eq!(g.world.transfer(stash, ME, RIFLE, 1), Ok(1));
        let inv = g.world.inventory_mut(ME).unwrap();
        let unit = inv.groups().next().unwrap().1;
        assert!(inv.set_mods_one(RIFLE, unit, 6));
        Extra { mods: 6, ..rifle }
    });
    let path = save(&mut world, "recovered");
    assert_eq!(carried(&mut run(&dir, Some(&path))), [(RIFLE, rifle, 1)]);
    on_game(&mut world, check_in_rifle);
    assert_one_rifle_on_checkout(&mut world, &dir, rifle);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_checkpoint_holds_the_earned_hand_out_without_a_second_copy_in_the_save() {
    let dir = std::env::temp_dir().join(format!("nvf-checked-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    join(&mut world);
    let rifle = on_game(&mut world, |g| {
        let rifle = refitted_hand_out(g);
        g.player.claims.done.entry(QUEST).or_default().insert(10);
        items::remove_all_typed_items(g, &script_ctx(ME), &Args(&[ArgValue::Value(Value::Ref(CRATE.0))])).unwrap();
        rifle
    });
    assert_one_rifle_on_checkout(&mut world, &dir, rifle);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_guests_loot_purchases_and_worn_gear_survive_leaving_joining_again_and_hosting() {
    let dir = std::env::temp_dir().join(format!("nvf-coop-items-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    on_game(&mut world, |g| g.world.add_item(ME, CAPS, 100).unwrap());
    join(&mut world);
    // The host's world: a used, modded rifle and rounds to loot, a jacket to buy.
    let rifle = Extra { condition: Some(0.4), mods: 3, ..Extra::default() };
    let jacket = Extra { condition: Some(0.7), ..Extra::default() };
    on_game(&mut world, |g| {
        let w = &mut g.world;
        let crate_ref = w.place(CRATE, None, [0.0; 3], [0.0; 3], 1).unwrap();
        let shop = w.place(SHOP, None, [0.0; 3], [0.0; 3], 1).unwrap();
        w.add_item_extra(crate_ref, RIFLE, 1, rifle).unwrap();
        w.add_item(crate_ref, ROUNDS, 24).unwrap();
        w.add_item_extra(shop, JACKET, 1, jacket).unwrap();
        // Looted, picked up and bought.
        assert_eq!((w.transfer(crate_ref, ME, RIFLE, 1), w.transfer(crate_ref, ME, ROUNDS, 24)), (Ok(1), Ok(24)));
        w.add_item(ME, JUNK, 3).unwrap();
        assert_eq!((w.transfer(shop, ME, JACKET, 1), w.transfer(ME, shop, CAPS, 60)), (Ok(1), Ok(60)));
        w.equip(ME, RIFLE).unwrap();
        w.equip(ME, JACKET).unwrap();
        // The host's story hands out a beret of a stage this guest did not claim, and a
        // rifle like the guest's own.
        let gift = |item, batch| Gift { batch, item, count: 1, quest: Some(QUEST), stage: Some(10) };
        assert_eq!(g.take_coop_gift(&gift(BERET, 1), &mut None), Ok(1));
        g.world.add_item(ME, RIFLE, 1).unwrap();
        g.coop_story.record_items(&[], &[(RIFLE, Extra::default(), 1)]);
    });
    let worn = |e: Extra| Extra { equipped: true, ..e };
    let none = Extra::default();
    let own = vec![(CAPS, none, 40), (RIFLE, worn(rifle), 1), (JACKET, worn(jacket), 1), (JUNK, none, 3), (ROUNDS, none, 24)];
    let path = save(&mut world, "first");
    let note = |items: &str| format!("Not kept in your own save, because the host's story gave it to you: {items}");
    assert_eq!(told(&mut world), [note("Test Rifle, Test Beret")]);
    assert_eq!(carried(&mut world).len(), own.len() + 2, "nothing is taken in the running game");
    // The next autosave leaves them out too and says nothing more.
    save(&mut world, "second");
    assert!(told(&mut world).is_empty(), "each item once");
    // Leave: its save loads in a new run. Then it joins again, and saves with nothing new.
    let mut world = run(&dir, Some(&path));
    assert_eq!(carried(&mut world), own, "back in its own game");
    join(&mut world);
    let path = save(&mut world, "rejoined");
    assert!(told(&mut world).is_empty(), "the host's story gave nothing this time");
    // And hosts from that save: no guest, its claims replayed, its own save.
    let mut world = run(&dir, Some(&path));
    replay_claims(&mut world);
    assert_eq!(carried(&mut world), own, "hosting from the save");
    let path = save(&mut world, "hosted");
    assert_eq!(carried(&mut run(&dir, Some(&path))), own);
    let _ = std::fs::remove_dir_all(&dir);
}
