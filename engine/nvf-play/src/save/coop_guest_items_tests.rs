//! #9521: what a co-op guest loots, buys and wears in the host's world is in its own save,
//! through the file, after it leaves and joins again and after it hosts from that save;
//! what the host's story handed it is not, and the guest is told so once. Synthetic
//! records built in memory (no game data).

use super::*;
use crate::crime::ItemsTaken;
use crate::script_draw::tests::{group, play_over, record, sub, top};
use crate::RefChanged;
use fnv_game::coop_rewards::Gift;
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
const LOOSE: FormId = FormId(0x301);
const BOX: FormId = FormId(0x302);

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
    let placed = |id: FormId, base: FormId| record(b"REFR", 0x400, id.0, &[sub(b"NAME", base.0.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
    let cell = 0x200u32;
    let refs = [placed(LOOSE, JUNK), placed(BOX, CRATE)].concat();
    let interior = [record(b"CELL", 0, cell, &[sub(b"EDID", z("TLootCell")), sub(b"DATA", vec![1])]), group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 8, &refs))].concat();
    let play = play_over(&[
        top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
        top(b"WEAP", &item(b"WEAP", RIFLE, "TRifle", "Test Rifle", weap)),
        top(b"ARMO", &armor),
        top(b"MISC", &miscs),
        top(b"CONT", &[record(b"CONT", 0, CRATE.0, &[sub(b"EDID", z("TCrate"))]), record(b"CONT", 0, SHOP.0, &[sub(b"EDID", z("TShop"))])].concat()),
        top(b"QUST", &record(b"QUST", 0, QUEST.0, &[sub(b"EDID", z("TQuest")), sub(b"DATA", vec![0; 8])])),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &interior))),
    ]);
    let plugins = plugin_list(&play);
    let mut scripts = ScriptState::over_plugins(play.lo.plugins);
    let mut sim = SimState::new(play.lo, play.schema, &fnv_world::WorldIndex::build(play.lo, play.schema));
    let rt = scripts.rt.as_mut().unwrap();
    let mut world = World::new();
    if let Some(path) = load {
        let (_, body, order) = read_for_load(path, &plugins).unwrap();
        rt.restore_save(&mut sim, body.game).unwrap();
        world.insert_resource(PendingEngine(body.engine, path.to_owned(), order));
    } else {
        crate::script::with_world(rt, &mut sim, |rt| rt.game.new_game());
    }
    world.insert_resource(play);
    world.insert_resource(sim);
    world.insert_resource(scripts);
    world.insert_resource(SaveConfig::with_dir(Some(dir.to_path_buf())));
    world.init_resource::<SaveHooks>();
    world.init_resource::<SaveWrites>();
    world.init_resource::<crate::loading::Loading>();
    world.init_resource::<crate::corner_messages::CornerMessages>();
    world.init_resource::<SaveLog>();
    world.init_resource::<GuestLoot>();
    apply_engine(&mut world);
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

fn begin_visit(world: &mut World, host: &str) -> Schedule {
    use crate::coop_progress::{CoopProgress, Role};
    use crate::lobby_settings::LobbySettings;
    world.insert_resource(CoopProgress { role: Role::Guest, loot_peer: Some(host.into()), ..default() });
    join(world);
    let mut lobby = LobbySettings::default();
    lobby.set_host(Some(Vec::new()));
    world.insert_resource(lobby);
    world.init_resource::<Messages<RefChanged>>();
    world.init_resource::<Messages<ItemsTaken>>();
    let mut frame = Schedule::default();
    frame.add_systems(remember_guest_loot);
    frame
}

fn visit(world: &mut World, host: &str) -> Schedule {
    let mut frame = begin_visit(world, host);
    world.resource_mut::<crate::lobby_settings::LobbySettings>().set_host(Some(vec![("shared-loot".into(), "0".into())]));
    frame.run(world);
    frame
}

#[test]
fn delayed_loot_setting_protects_the_saved_character_and_remainder() {
    use crate::lobby_settings::LobbySettings;
    use crate::menu::{model::{Command, MenuModel, Side}, ActiveMenu};

    for left in [0, 2] {
        let dir = tempfile::tempdir().unwrap();
        let mut first = run(dir.path(), None);
        on_game(&mut first, |g| g.world.add_item(BOX, ROUNDS, 3).unwrap());
        let mut frame = visit(&mut first, "peer");
        let took = 3 - left;
        on_game(&mut first, |g| {
            g.world.activate(ME, LOOSE).unwrap();
            assert_eq!(g.world.transfer(BOX, ME, ROUNDS, took), Ok(took));
        });
        first.write_message(RefChanged::picked_up(LOOSE.0, ME.0));
        first.write_message(ItemsTaken { container: BOX, items: vec![(ROUNDS, took)] });
        frame.run(&mut first);
        let path = save(&mut first, "first");
        drop(first);

        let mut world = run(dir.path(), Some(&path));
        let mut frame = begin_visit(&mut world, "peer");
        // Already guarded between keep_solo and the very first history read.
        let mut menu = on_game(&mut world, |g| {
            assert_eq!(g.world.item_count(BOX, ROUNDS), Ok(3));
            g.world.activate(ME, LOOSE).unwrap();
            assert!(!g.world.get(LOOSE).unwrap().deleted());
            assert_eq!(g.world.item_count(ME, JUNK), Ok(1));
            MenuModel::open_container(&mut g.world, BOX).unwrap()
        });
        frame.run(&mut world);
        // Quick Loot's stack and single commands and the full menu's Take All.
        for cmd in [Command::Stack, Command::OneSingle, Command::One, Command::TakeAll] {
            let mut sim = world.resource_mut::<SimState>();
            let result = crate::menu::apply_in_play(&mut menu, &mut sim, None, cmd);
            assert!(!result.changed && result.taken.is_empty() && !result.close);
            assert_eq!(sim.world.item_count(ME, ROUNDS), Ok(took));
            assert_eq!(sim.world.item_count(BOX, ROUNDS), Ok(3));
        }
        world.insert_resource(ActiveMenu(Some(menu)));
        world.resource_mut::<LobbySettings>().set_host(Some(vec![("shared-loot".into(), "0".into())]));
        frame.run(&mut world);
        let mut menu = world.remove_resource::<ActiveMenu>().unwrap().0.unwrap();
        assert_eq!(menu.list(Side::Container).rows.iter().map(|r| r.count).sum::<i32>(), left);
        let result = on_game(&mut world, |g| {
            assert!(g.world.get(LOOSE).unwrap().deleted());
            assert_eq!(g.world.item_count(BOX, ROUNDS), Ok(left));
            menu.apply(&mut g.world, Command::TakeAll)
        });
        assert_eq!(result.taken.iter().map(|&(_, n)| n).sum::<i32>(), left);
        if left > 0 {
            world.write_message(ItemsTaken { container: BOX, items: result.taken });
        }
        frame.run(&mut world);
        let path = save(&mut world, "second");
        drop(world);
        let mut back = run(dir.path(), Some(&path));
        visit(&mut back, "peer");
        on_game(&mut back, |g| {
            assert_eq!(g.world.item_count(ME, ROUNDS), Ok(3));
            assert_eq!(g.world.item_count(ME, JUNK), Ok(1));
            assert_eq!(g.world.item_count(BOX, ROUNDS), Ok(0));
            assert!(g.world.get(LOOSE).unwrap().deleted());
        });
    }
}

#[test]
fn a_refill_between_the_pickup_reader_and_the_save_removes_the_last_ceiling() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = run(dir.path(), None);
    on_game(&mut world, |g| g.world.add_item(BOX, ROUNDS, 3).unwrap());
    let mut frame = visit(&mut world, "peer");
    on_game(&mut world, |g| assert_eq!(g.world.transfer(BOX, ME, ROUNDS, 3), Ok(3)));
    world.write_message(ItemsTaken { container: BOX, items: vec![(ROUNDS, 3)] });
    frame.run(&mut world);
    assert!(engine_snapshot(&world).extra.contains_key(guest_loot::KEY));
    on_game(&mut world, |g| assert!(g.world.reset_inventory(BOX).unwrap()));
    let path = save(&mut world, "refill");
    let mut next = run(dir.path(), Some(&path));
    visit(&mut next, "peer");
    assert_eq!(next.resource_mut::<SimState>().world.item_count(BOX, ROUNDS), Ok(3));
}

#[test]
fn flags_set_after_pickup_survive_story_undo_as_source_protection() {
    let dir = std::env::temp_dir().join(format!("nvf-late-flags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    on_game(&mut world, |g| g.world.add_item(BOX, ROUNDS, 3).unwrap());
    let mut frame = visit(&mut world, "peer");
    on_game(&mut world, |g| {
        g.world.activate(ME, LOOSE).unwrap();
        g.world.transfer(BOX, ME, ROUNDS, 3).unwrap();
    });
    world.write_message(RefChanged::picked_up(LOOSE.0, ME.0));
    world.write_message(ItemsTaken { container: BOX, items: vec![(ROUNDS, 3)] });
    frame.run(&mut world);
    on_game(&mut world, |g| {
        g.world.set_quest_object(JUNK, true);
        g.world.set_quest_object(ROUNDS, true);
        g.coop_story.record_items(&[], &[(JUNK, Extra::default(), 1), (ROUNDS, Extra::default(), 3)]);
    });
    let _ = save(&mut world, "flagged");
    on_game(&mut world, |g| {
        g.world.set_quest_object(JUNK, false);
        g.world.set_quest_object(ROUNDS, false);
    });
    save_now(&mut world, &SaveRequest { name: String::new(), kind: SaveKind::Auto }).unwrap();
    let u = world.resource_mut::<SaveWrites>().waiting.pop().unwrap();
    fnv_save::write(&u.path, &u.header, &[], &u.body.to_bytes(), true).unwrap();
    drop(world);
    let mut next = run(&dir, Some(&u.path));
    assert!(carried(&mut next).iter().all(|(id, _, _)| *id != JUNK && *id != ROUNDS));
    visit(&mut next, "peer");
    on_game(&mut next, |g| {
        assert!(!g.world.get(LOOSE).unwrap().deleted());
        assert_eq!(g.world.item_count(BOX, ROUNDS), Ok(3));
    });
    let _ = std::fs::remove_dir_all(dir);
}

/// Each new run has only the preceding save file to go on (#6098).
fn round_trip(case: &str, quest: bool) -> World {
    let dir = std::env::temp_dir().join(format!("nvf-loot-{case}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut world = run(&dir, None);
    on_game(&mut world, |g| g.world.add_item(BOX, ROUNDS, 3).unwrap());
    let mut frame = visit(&mut world, "peer");
    on_game(&mut world, |g| {
        if quest {
            // The host's quest flags and gifts are both absent on the next load.
            g.world.set_quest_object(JUNK, true);
            g.world.set_quest_object(ROUNDS, true);
        }
        g.world.activate(ME, LOOSE).unwrap();
        assert_eq!(g.world.transfer(BOX, ME, ROUNDS, 3), Ok(3));
        if quest {
            g.coop_story.record_items(&[], &[(JUNK, Extra::default(), 1), (ROUNDS, Extra::default(), 3)]);
        }
    });
    world.write_message(RefChanged::picked_up(LOOSE.0, ME.0));
    world.write_message(ItemsTaken { container: BOX, items: vec![(ROUNDS, 3)] });
    frame.run(&mut world);
    let path = save(&mut world, "visit");
    drop(world);
    let mut world = run(&dir, Some(&path));
    on_game(&mut world, |g| {
        assert!(!g.world.get(LOOSE).unwrap().deleted());
        assert_eq!(g.world.item_count(BOX, ROUNDS), Ok(3));
        assert_eq!(g.world.item_count(ME, JUNK), Ok(i32::from(!quest)));
        assert_eq!(g.world.item_count(ME, ROUNDS), Ok(if quest { 0 } else { 3 }));
    });
    // A solo save must carry the record without applying it.
    let path = save(&mut world, "solo");
    drop(world);
    let mut world = run(&dir, Some(&path));
    visit(&mut world, "peer");
    let _ = std::fs::remove_dir_all(dir);
    world
}

#[test]
fn loose_pickup_stays_taken_after_save_quit_and_rejoin() {
    let mut world = round_trip("loose", false);
    assert!(world.resource::<SimState>().world.peek(LOOSE).unwrap().deleted());
    restore_engine_for_test(&mut world);
    assert!(!engine_snapshot(&world).extra.contains_key(guest_loot::KEY), "a save without history clears it");
}

#[test]
fn emptied_container_stays_empty_after_save_quit_and_rejoin() {
    let mut world = round_trip("container", false);
    assert_eq!(world.resource_mut::<SimState>().world.item_count(BOX, ROUNDS), Ok(0));
}

#[test]
fn quest_items_removed_from_the_guest_save_can_be_taken_again() {
    let mut world = round_trip("quest", true);
    on_game(&mut world, |g| {
        assert!(!g.world.get(LOOSE).unwrap().deleted());
        assert_eq!(g.world.item_count(BOX, ROUNDS), Ok(3));
    });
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
