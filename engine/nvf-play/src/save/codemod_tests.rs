use super::*;
use crate::codemods::{
    tests::{console, fixture, open_dev},
    Saved, Session,
};
use fnv_install::EngineHome;
use fnv_save::{CodeModRngState, CodeModSaveState};
use std::{io, path::Path};
use tracing_subscriber::util::SubscriberInitExt;

fn play_world(dir: &Path) -> World {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut world = World::new();
    world.insert_resource(ScriptState::over_plugins(play.lo.plugins));
    world.insert_resource(SimState::new(play.lo, play.schema, play.index));
    world.insert_resource(play);
    world.insert_resource(SaveConfig::with_dir(Some(dir.to_owned())));
    world.init_resource::<SaveHooks>();
    world.init_resource::<SaveWrites>();
    world
}

fn write_now(world: &mut World, name: &str, plugins: &[PluginEntry]) -> PathBuf {
    save_now(
        world,
        &SaveRequest {
            name: name.into(),
            kind: SaveKind::Manual,
        },
    )
    .unwrap();
    let mut queued = world.resource_mut::<SaveWrites>().waiting.pop().unwrap();
    queued.header.plugins = plugins.to_vec();
    fnv_save::write(
        &queued.path,
        &queued.header,
        &[],
        &queued.body.into_bytes().unwrap(),
        false,
    )
    .unwrap();
    queued.path
}

#[test]
#[ignore = "run with NVF_M3A_COMPONENT pointing to the compiled M3a fixture"]
fn gameplay_lifecycle_events_round_trip_through_the_code_mod_save_sidecar() {
    let component = std::env::var_os("NVF_M3A_COMPONENT").expect("compiled M3a fixture");
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("guest");
    std::fs::create_dir(&folder).unwrap();
    std::fs::copy(component, folder.join("mod.wasm")).unwrap();
    let manifest = r#"id = "lifecycle-budget"
name = "Lifecycle"
version = "0.1.0"
api = "0.1"
component = "mod.wasm"
authors = ["Fixture"]
license = "MIT"
description = "Records lifecycle events in save storage."
function-prefix = "Lifecycle_"
permissions = ["game.read", "game.write", "events", "hooks", "save", "ui", "config"]
"#;
    fnv_codemod::Manifest::parse(manifest).expect("valid lifecycle fixture manifest");
    std::fs::write(folder.join("codemod.toml"), manifest).unwrap();
    let launch = crate::codemods::Launch::discover(
        Some(&EngineHome::new(dir.path())),
        Arc::new(fnv_vfs::Vfs::open(dir.path(), &[]).unwrap()),
        &[],
        Some(&folder),
    ).unwrap();
    let mut world = play_world(dir.path());
    {
        let mut script = world.resource_mut::<ScriptState>();
        let rt = script.rt.as_mut().unwrap();
        rt.codemods = Session::start(Some(&launch), Saved::default(), &mut rt.game);
        rt.game.queue_code_mod_event(fnv_game::code_mod::Event::NewGame);
        rt.game.run_code_mod_stage(None);
    }
    let path = write_now(&mut world, "events", &[]);
    let (header, body, _) = read_for_load(&path, &[]).unwrap();
    assert_eq!(body.codemods["lifecycle-budget"].storage["trace"], b"NS");
    let mut restored = play_world(dir.path());
    restore_codemods(&mut restored, Some(&launch), header, body);
    let path = write_now(&mut restored, "events-reloaded", &[]);
    let (_, body, _) = read_for_load(&path, &[]).unwrap();
    assert_eq!(body.codemods["lifecycle-budget"].storage["trace"], b"NSLS");
}

fn inactive_record() -> CodeModSaveState {
    CodeModSaveState {
        version: "2.1.0".into(),
        storage: BTreeMap::from([
            ("ref".into(), vec![1, 4, 61, 255]),
            ("opaque".into(), vec![0, 255, 77]),
        ]),
        rng: CodeModRngState {
            seed: [42; 32],
            stream: 85,
            word_pos: (1_u128 << 67) + 907,
        },
    }
}

fn restore_codemods(
    world: &mut World,
    launch: Option<&crate::codemods::Launch>,
    header: SaveHeader,
    body: SaveBody,
) {
    let (_, crate::script::PendingGame(game, path, saved)) = PendingLoad {
        path: PathBuf::from("fixture.nvfsave"),
        body,
        code_mod_versions: header.codemods,
        order: None,
    }
    .into_parts();
    world.resource_scope(|world, mut sim: Mut<SimState>| {
        let mut script = world.resource_mut::<ScriptState>();
        let rt = script.rt.as_mut().unwrap();
        rt.restore_save(&mut sim, *game).unwrap();
        crate::script::with_world(rt, &mut sim, |rt| {
            rt.codemods = Session::start(launch, saved, &mut rt.game);
            crate::script::run_restored_hooks_for_test(rt, path);
        });
    });
}

#[test]
fn inactive_code_mod_records_survive_load_remapping_and_a_second_save() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = play_world(dir.path());
    let mut header = SaveHeader::new(SaveKind::Manual);
    header.codemods = vec![("unloaded".into(), "2.1.0".into())];
    header.plugins = ["A.esm", "B.esm"]
        .map(|name| PluginEntry {
            name: name.into(),
            size: 5,
        })
        .into();
    let game = &world.resource::<ScriptState>().rt.as_ref().unwrap().game;
    let mut body = SaveBody::new(game.snapshot(), EngineSnapshot::new());
    body.codemods.insert("unloaded".into(), inactive_record());
    let path = dir.path().join("original.nvfsave");
    fnv_save::write(
        &path,
        &header,
        &[],
        &serde_json::to_vec(&body).unwrap(),
        false,
    )
    .unwrap();

    let mut plugins = header.plugins.clone();
    plugins.reverse();
    let (header, remapped, order) = read_for_load(&path, &plugins).unwrap();
    assert!(order.is_some());
    assert_eq!(remapped.codemods, body.codemods);
    restore_codemods(&mut world, None, header, remapped);
    let saved = write_now(&mut world, "second-save", &plugins);
    let (header, resaved, _) = read_for_load(&saved, &plugins).unwrap();
    assert_eq!(header.codemods, [("unloaded".into(), "2.1.0".into())]);
    assert_eq!(resaved.codemods, body.codemods);
}

#[test]
fn disabled_mod_objects_survive_a_save_without_a_bridge() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = play_world(dir.path());
    let objects = guests_objects("carts");
    let game = &world.resource::<ScriptState>().rt.as_ref().unwrap().game;
    let mut body = SaveBody::new(game.snapshot(), EngineSnapshot::new());
    body.codemod_vehicles_v1 = Some(objects.clone());
    restore_codemods(&mut world, None, SaveHeader::new(SaveKind::Manual), body);
    let path = write_now(&mut world, "inactive", &[]);
    let (_, saved, _) = read_for_load(&path, &[]).unwrap();
    assert_eq!(saved.codemod_vehicles_v1, Some(objects));
}

#[test]
fn disabled_saddlebags_keep_item_extras() {
    use fnv_sim::FormId;
    let dir = tempfile::tempdir().unwrap();
    let world = play_world(dir.path());
    let game = &world.resource::<ScriptState>().rt.as_ref().unwrap().game;
    let mut body = SaveBody::new(game.snapshot(), EngineSnapshot::new());
    let base = fnv_save::CODEMOD_RUNTIME_FORM_BASE;
    let id = FormId::FIRST_DYNAMIC;
    let forms = fnv_save::RuntimeFormsSection::new(vec![fnv_save::RuntimeFormBinding {
        mod_id: "horse-test".into(), content_key: "horse_bags_box".into(),
        kind: "container".into(), form_id: base, fallback_name: None, fallback_base: None,
    }]);
    let mut bag: fnv_sim::world::RefState = serde_json::from_value(serde_json::json!({
        "base": FormId(base), "cell": null, "pos": [0,0,0], "rot": [0,0,0],
        "enabled": false, "deleted": false, "count": 1, "open": false
    })).unwrap();
    let mut inv = fnv_sim::Inventory::new();
    inv.add_extra(FormId(123), 1, fnv_sim::inventory::Extra {
        owner: Some(FormId(42)), condition: Some(0.25), mods: 3, magazine: Some(2),
        ..Default::default()
    });
    inv.add_extra(FormId(123), 2, Default::default());
    bag.inventory = Some(inv);
    body.game.sim.refs.insert(id, bag.clone());
    body.game.sim.next_dynamic = id.0 + 1;
    let gone = std::collections::BTreeSet::from([base]);
    let parked = ParkedContainers::capture(&body.game, &forms, &gone, None);
    let mut value = serde_json::to_value(&body.game).unwrap();
    fnv_save::rebind_runtime_forms_json(&mut value, &BTreeMap::new(), &gone);
    body.game = serde_json::from_value(value).unwrap();
    assert!(!body.game.sim.refs.contains_key(&id));
    parked.merge(&mut body);
    let saved: SaveBody = serde_json::from_slice(&serde_json::to_vec(&body).unwrap()).unwrap();
    assert_eq!(saved.game.sim.refs.get(&id), Some(&bag));
    assert_eq!(saved.runtime_forms_v1, Some(forms));
    // Another mod has the number now: the save still works, the box under a free one.
    body.game.sim.refs.remove(&id);
    body.runtime_forms_v1 = Some(fnv_save::RuntimeFormsSection::new(vec![fnv_save::RuntimeFormBinding {
        mod_id: "other".into(), content_key: "gun".into(),
        kind: "weapon".into(), form_id: base, fallback_name: None, fallback_base: None,
    }]));
    parked.merge(&mut body);
    let kept = &body.game.sim.refs[&id];
    assert_eq!((kept.base, &kept.inventory), (FormId(base + 1), &bag.inventory));
    let ids: Vec<u32> = body.runtime_forms_v1.as_ref().unwrap().bindings.iter().map(|b| b.form_id).collect();
    assert_eq!(ids, [base, base + 1]);

    // The same for the number of an item in it, and of the item's owner, though the box's own
    // is free: each gets another, and one that moves into another's old number is not mixed up.
    let binding = |mod_id: &str, key: &str, kind: &str, form_id| fnv_save::RuntimeFormBinding {
        mod_id: mod_id.into(), content_key: key.into(),
        kind: kind.into(), form_id, fallback_name: None, fallback_base: None,
    };
    let forms = fnv_save::RuntimeFormsSection::new(vec![
        binding("horse-test", "horse_bags_box", "container", base),
        binding("horse-test", "brush", "misc", base + 1),
        binding("horse-test", "riders", "faction", base + 2),
        binding("horse-test", "elsewhere", "misc", base + 3),
    ]);
    let filled = |item, owner| {
        let mut inv = fnv_sim::Inventory::new();
        inv.add_extra(FormId(item), 1, fnv_sim::inventory::Extra {
            owner: Some(FormId(owner)), condition: Some(0.25), ..Default::default()
        });
        Some(inv)
    };
    bag.inventory = filled(base + 1, base + 2);
    body.game.sim.refs.insert(id, bag);
    let parked = ParkedContainers::capture(&body.game, &forms, &(base..base + 4).collect(), None);
    body.game.sim.refs.remove(&id);
    body.runtime_forms_v1 = Some(fnv_save::RuntimeFormsSection::new(vec![binding("other", "gun", "weapon", base + 1)]));
    parked.merge(&mut body);
    let kept = &body.game.sim.refs[&id];
    assert_eq!((kept.base, &kept.inventory), (FormId(base), &filled(base + 2, base + 3)));
    assert_eq!(body.runtime_forms_v1.as_ref().unwrap().bindings.len(), 4);
}

#[test]
fn a_disabled_item_waits_in_the_same_surviving_box_across_two_saves() {
    use fnv_sim::FormId;
    let dir = tempfile::tempdir().unwrap();
    let world = play_world(dir.path());
    let game = world.resource::<ScriptState>().rt.as_ref().unwrap().game.snapshot();
    let mut body = SaveBody::new(game, EngineSnapshot::new());
    let item = FormId(fnv_save::CODEMOD_RUNTIME_FORM_BASE);
    let holder = FormId(0x302);
    let extra = fnv_sim::inventory::Extra { condition: Some(0.25), mods: 3, ..Default::default() };
    let mut inv = fnv_sim::Inventory::new();
    inv.add_extra(item, 2, extra);
    body.game.sim.refs.insert(holder, serde_json::from_value(serde_json::json!({
        "base": FormId(0x300), "cell": null, "pos": [0,0,0], "rot": [0,0,0],
        "enabled": true, "deleted": false, "count": 1, "open": false, "inventory": inv
    })).unwrap());
    body.runtime_forms_v1 = Some(fnv_save::RuntimeFormsSection::new(vec![fnv_save::RuntimeFormBinding {
        mod_id: "tools".into(), content_key: "coil".into(), kind: "weapon".into(),
        form_id: item.0, fallback_name: None, fallback_base: None,
    }]));
    let gone = std::collections::BTreeSet::from([item.0]);
    for count in 1..=2 {
        let forms = body.runtime_forms_v1.take().unwrap();
        let mut parked = ParkedContainers::capture(&body.game, &forms, &gone, None);
        parked.prepare(&mut body.game, None, None);
        let mut raw = serde_json::to_value(&body.game).unwrap();
        fnv_save::rebind_runtime_forms_json(&mut raw, &BTreeMap::new(), &gone);
        body.game = serde_json::from_value(raw).unwrap();
        let live = body.game.sim.refs.get_mut(&holder).unwrap().inventory.as_mut().unwrap();
        assert_eq!(live.count(item), 0);
        live.add(FormId(123), 1);
        parked.merge(&mut body);
        body = serde_json::from_slice(&serde_json::to_vec(&body).unwrap()).unwrap();
        let saved = body.game.sim.refs[&holder].inventory.as_ref().unwrap();
        assert!(saved.groups().any(|g| g == (item, extra, 2)));
        assert_eq!(saved.count(FormId(123)), count);
        assert_eq!(body.runtime_forms_v1.as_ref(), Some(&forms));
    }
}

#[test]
fn parked_ids_leave_holes_free_and_follow_numeric_trunk_cargo() {
    use fnv_codemod::phase2c::{Phase2cHost, RuntimeFormKind};
    let dir = tempfile::tempdir().unwrap();
    let world = play_world(dir.path());
    let mut game = world.resource::<ScriptState>().rt.as_ref().unwrap().game.snapshot();
    let bridge = crate::codemod_p2c::Phase2cBridge::default();
    let base = fnv_save::CODEMOD_RUNTIME_FORM_BASE;
    let last = fnv_save::CODEMOD_RUNTIME_FORM_END - 1;
    assert_eq!(bridge.allocate_runtime_form("other", "now", RuntimeFormKind::Misc).unwrap(), base);
    let binding = |key: &str, kind: &str, form_id| fnv_save::RuntimeFormBinding {
        mod_id: "old".into(), content_key: key.into(), kind: kind.into(), form_id,
        fallback_name: None, fallback_base: None,
    };
    let forms = fnv_save::RuntimeFormsSection::new(vec![
        binding("item", "misc", base), binding("owner", "faction", base + 2),
        binding("unused", "container", last),
    ]);
    let (_, gone) = bridge.plan_runtime_forms_restore(&forms, &Default::default());
    let mut cars = guests_objects("old");
    cars.vehicles[0].trunk_items[0].item = base;
    cars.vehicles[0].trunk_items[0].owner = Some(base + 2);
    let mut parked = ParkedContainers::capture(&game, &forms, &gone, Some(&cars));
    parked.prepare(&mut game, Some(&bridge), Some(&mut cars));
    assert_eq!(cars.vehicles[0].trunk_items[0].item, base + 1);
    assert_eq!(bridge.allocate_runtime_form("other", "next", RuntimeFormKind::Misc).unwrap(), base + 3);
    assert_eq!(bridge.resolve_runtime_form("old", "item"), None);
    let mut body = SaveBody::new(game, EngineSnapshot::new());
    body.codemod_vehicles_v1 = Some(cars);
    parked.merge(&mut body);
    parked.merge(&mut body);
    let ids: Vec<_> = body.runtime_forms_v1.unwrap().bindings.into_iter().map(|b| b.form_id).collect();
    assert_eq!(ids, [base + 1, base + 2]);
}

#[test]
fn a_mod_switched_on_in_the_running_game_gets_the_numbers_its_trunk_cargo_has() {
    use fnv_codemod::phase2c::{Phase2cHost, RuntimeFormKind};
    let dir = tempfile::tempdir().unwrap();
    let world = play_world(dir.path());
    let mut game = world.resource::<ScriptState>().rt.as_ref().unwrap().game.snapshot();
    let bridge = crate::codemod_p2c::Phase2cBridge::default();
    let base = fnv_save::CODEMOD_RUNTIME_FORM_BASE;
    bridge.allocate_runtime_form("other", "now", RuntimeFormKind::Misc).unwrap();
    let forms = fnv_save::RuntimeFormsSection::new(vec![fnv_save::RuntimeFormBinding {
        mod_id: "maker".into(), content_key: "coil".into(), kind: "misc".into(), form_id: base,
        fallback_name: None, fallback_base: None,
    }]);
    let (_, gone) = bridge.plan_runtime_forms_restore(&forms, &Default::default());
    let mut cars = guests_objects("carts");
    cars.vehicles[0].trunk_items[0].item = base;
    let mut parked = ParkedContainers::capture(&game, &forms, &gone, Some(&cars));
    parked.prepare(&mut game, Some(&bridge), Some(&mut cars));
    let cargo = cars.vehicles[0].trunk_items[0].item;
    assert_eq!(cargo, base + 1, "the save's number is another mod's now");
    // Its other forms, in any order, never take that number.
    let gun = bridge.allocate_runtime_form("maker", "gun", RuntimeFormKind::Weapon).unwrap();
    assert_ne!(gun, cargo);
    for _ in 0..2 {
        assert_eq!(bridge.allocate_runtime_form("maker", "coil", RuntimeFormKind::Misc).unwrap(), cargo);
    }
    // What the running mod exports and what is parked stay one form under one number.
    let mut body = SaveBody::new(game, EngineSnapshot::new());
    body.runtime_forms_v1 = Some(fnv_save::RuntimeFormsSection::new(vec![
        fnv_save::RuntimeFormBinding { form_id: cargo, ..forms.bindings[0].clone() },
    ]));
    body.codemod_vehicles_v1 = Some(cars);
    parked.merge(&mut body);
    let ids: Vec<_> = body.runtime_forms_v1.unwrap().bindings.into_iter().map(|b| b.form_id).collect();
    assert_eq!(ids, [body.codemod_vehicles_v1.unwrap().vehicles[0].trunk_items[0].item]);
    // The next load keeps none of this one's.
    let empty = fnv_save::RuntimeFormsSection::new(Vec::new());
    let fresh = crate::codemod_p2c::Phase2cBridge::default();
    fresh.reserve_parked(&forms.bindings);
    fresh.plan_runtime_forms_restore(&empty, &Default::default());
    assert_eq!(fresh.allocate_runtime_form("other", "now", RuntimeFormKind::Misc).unwrap(), base);
    assert_eq!(fresh.allocate_runtime_form("maker", "coil", RuntimeFormKind::Misc).unwrap(), base + 1);
}

#[test]
fn parked_world_ref_and_rescued_pack_survive_another_disabled_load() {
    use fnv_codemod::phase2c::{Phase2cHost, RuntimeFormKind};
    use fnv_sim::FormId;
    let dir = tempfile::tempdir().unwrap();
    let world = play_world(dir.path());
    let mut game = world.resource::<ScriptState>().rt.as_ref().unwrap().game.snapshot();
    let base = fnv_save::CODEMOD_RUNTIME_FORM_BASE;
    let mut pack = fnv_sim::Inventory::new();
    let extra = fnv_sim::inventory::Extra { mods: 3, magazine: Some(2), ..Default::default() };
    pack.add_extra(FormId(base + 1), 7, extra);
    pack.add_extra(FormId(base + 1), 1, fnv_sim::inventory::Extra { equipped: true, magazine: None, ..extra });
    let player: fnv_sim::world::RefState = serde_json::from_value(serde_json::json!({
        "base": FormId::PLAYER_BASE, "cell": null, "pos": [0,0,0], "rot": [0,0,0],
        "enabled": true, "deleted": false, "count": 1, "open": false, "inventory": pack
    })).unwrap();
    game.sim.refs.insert(FormId::PLAYER_REF, player);
    let forms = fnv_save::RuntimeFormsSection::new(["object", "item", "owner"].into_iter().enumerate()
        .map(|(i, key)| fnv_save::RuntimeFormBinding {
            mod_id: "off".into(), content_key: key.into(), kind: ["misc", "weapon", "faction"][i].into(),
            form_id: base + i as u32, fallback_name: None, fallback_base: None,
        }).collect());
    let mut cars = guests_objects("off");
    let v = &mut cars.vehicles[0];
    v.trunk_items.clear();
    v.object.as_mut().unwrap().kind = fnv_save::SavedObjectKind::WorldRef {
        base, cell: None, rotation: [0.; 3], scale: 1.,
    };
    v.owner_kind = Some("faction".into());
    v.owner_id = Some(base + 2);
    let bridge = crate::codemod_p2c::Phase2cBridge::default();
    bridge.allocate_runtime_form("other", "first", RuntimeFormKind::Misc).unwrap();
    let (_, gone) = bridge.plan_runtime_forms_restore(&forms, &Default::default());
    let mut engine = EngineSnapshot::new();
    engine.magazine = Some((base + 1, 5));
    engine.magazine_ammo = Some(123);
    engine.chosen_ammo.insert(base + 1, 123);
    let mut parked = ParkedContainers::capture(&game, &forms, &gone, Some(&cars));
    parked.prepare(&mut game, Some(&bridge), Some(&mut cars));
    parked.rebind_loaded_ammo(&mut engine, &BTreeMap::new(), &gone);
    assert_eq!((engine.magazine, engine.magazine_ammo), (None, None));
    assert!(engine.chosen_ammo.is_empty());
    assert!(game.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap().is_empty());
    assert!(matches!(&cars.vehicles[0].object.as_ref().unwrap().kind,
        fnv_save::SavedObjectKind::WorldRef { base: id, .. } if *id == base + 1));
    assert_eq!(cars.vehicles[0].owner_id, Some(base + 3));
    let mut body = SaveBody::new(game, EngineSnapshot::new());
    body.codemod_vehicles_v1 = Some(cars);
    parked.merge(&mut body);
    parked.merge(&mut body);
    let saved: SaveBody = serde_json::from_slice(&serde_json::to_vec(&body).unwrap()).unwrap();
    let pack = saved.game.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap();
    let weapon = FormId(base + 2);
    assert_eq!(pack.count(weapon), 8);
    assert!(pack.groups().any(|g| g == (weapon, extra, 7)));
    let worn = fnv_sim::inventory::Extra { magazine: Some(5), ..extra };
    assert!(pack.groups().any(|g| g == (weapon, worn, 1)));
    assert_eq!(saved.runtime_forms_v1.unwrap().bindings.len(), 3);
}

#[test]
fn loaded_rounds_follow_a_mod_weapon_when_its_number_is_reused() {
    let mut parked = ParkedContainers::default();
    let mut engine = EngineSnapshot::new();
    let b = fnv_save::CODEMOD_RUNTIME_FORM_BASE;
    engine.magazine = Some((b, 3));
    engine.magazine_ammo = Some(b + 1);
    engine.chosen_ammo.insert(b, b + 1);
    let swap = BTreeMap::from([(b, b + 1), (b + 1, b)]);
    engine.coop.push(CoopEngine { slot: 1, magazine: Some((b, 7)), ..default() });
    engine.coop.push(CoopEngine { slot: 2, magazine: Some((b + 2, 1)), ..default() });
    engine.chosen_ammo.insert(123, b + 2);
    engine.chosen_ammo.insert(b + 2, 456);
    parked.rebind_loaded_ammo(&mut engine, &swap, &std::collections::BTreeSet::from([b + 2]));
    assert_eq!(engine.coop[0].magazine, Some((b + 1, 7)));
    assert_eq!(engine.coop[1].magazine, None);
    assert_eq!(engine.magazine, Some((b + 1, 3)));
    assert_eq!(engine.magazine_ammo, Some(b));
    assert_eq!(engine.chosen_ammo, BTreeMap::from([(b + 1, b)]));
}

#[test]
fn disabled_companion_gear_waits_with_each_actor_and_returns_unequipped() {
    use fnv_codemod::phase2c::{Phase2cHost, RuntimeFormKind};
    use fnv_sim::{inventory::Extra, FormId, Inventory};
    let dir = tempfile::tempdir().unwrap();
    let world = play_world(dir.path());
    let game = world.resource::<ScriptState>().rt.as_ref().unwrap().game.snapshot();
    let mut body = SaveBody::new(game, EngineSnapshot::new());
    let base = fnv_save::CODEMOD_RUNTIME_FORM_BASE;
    let binding = |key: &str, kind: &str, form_id| fnv_save::RuntimeFormBinding {
        mod_id: "gear".into(), content_key: key.into(), kind: kind.into(), form_id,
        fallback_name: None, fallback_base: None,
    };
    body.runtime_forms_v1 = Some(fnv_save::RuntimeFormsSection::new(vec![
        binding("rifle", "weapon", base), binding("owner", "faction", base + 1),
    ]));
    let [first, second, removed] = [101, 102, 103].map(FormId);
    let other = FormId(42);
    let worn = Extra { equipped: true, condition: Some(0.25), mods: 3, magazine: Some(2),
        owner: Some(FormId(base + 1)), ..Default::default() };
    for (holder, n) in [(first, 3), (second, 5), (removed, 1)] {
        let mut inv = Inventory::new();
        inv.add_extra(FormId(base), 1, worn);
        inv.add(FormId(base), n);
        inv.add(other, 1);
        // A session-only companion override leaves no teammate flag in the save.
        if holder == first {
            body.game.extra.entry(holder).or_default().teammate = true;
        }
        body.game.sim.refs.insert(holder, serde_json::from_value(serde_json::json!({
            "base": FormId(123), "cell": null, "pos": [0,0,0], "rot": [0,0,0],
            "enabled": true, "deleted": false, "count": 1, "open": false, "inventory": inv
        })).unwrap());
    }
    for pass in 0..2 {
        let forms = body.runtime_forms_v1.take().unwrap();
        let bridge = crate::codemod_p2c::Phase2cBridge::default();
        bridge.allocate_runtime_form("other", "taken", RuntimeFormKind::Misc).unwrap();
        let (_, gone) = bridge.plan_runtime_forms_restore(&forms, &Default::default());
        let mut parked = ParkedContainers::capture(&body.game, &forms, &gone, None);
        parked.prepare(&mut body.game, (pass == 0).then_some(&bridge), None);
        for holder in [first, second] {
            let pack = body.game.sim.refs.get_mut(&holder).unwrap().inventory.as_mut().unwrap();
            assert_eq!(pack.iter().collect::<Vec<_>>(), [(other, 1)]);
            if pass == 0 { assert!(pack.set_equipped(other)); }
        }
        body.game.sim.refs.remove(&removed);
        let mut value = serde_json::to_value(&body.game).unwrap();
        fnv_save::rebind_runtime_forms_json(&mut value, &BTreeMap::new(), &gone);
        body.game = serde_json::from_value(value).unwrap();
        parked.merge(&mut body);
        parked.merge(&mut body);
        body = serde_json::from_slice(&serde_json::to_vec(&body).unwrap()).unwrap();
        assert!(!body.game.sim.refs.contains_key(&removed));
    }

    let bridge = crate::codemod_p2c::Phase2cBridge::default();
    let forms = body.runtime_forms_v1.as_ref().unwrap();
    let (_, gone) = bridge.plan_runtime_forms_restore(forms, &std::collections::BTreeSet::from(["gear".to_owned()]));
    assert!(gone.is_empty());
    let rifle = FormId(bridge.resolve_runtime_form("gear", "rifle").unwrap());
    let owner = FormId(bridge.resolve_runtime_form("gear", "owner").unwrap());
    assert_eq!((rifle, owner), (FormId(base + 1), FormId(base + 2)));
    for (holder, n) in [(first, 3), (second, 5)] {
        let pack = body.game.sim.refs[&holder].inventory.as_ref().unwrap();
        assert_eq!(pack.equipped(), [other]);
        assert_eq!(pack.count(rifle), n + 1);
        let returned = Extra { equipped: false, owner: Some(owner), ..worn };
        assert!(pack.groups().any(|g| g == (rifle, returned, 1)));
        assert!(pack.groups().any(|g| g == (rifle, Extra::default(), n)));
    }
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
#[ignore = "run with NVF_HELLO_COMPONENT pointing to the compiled Rust hello example"]
fn hello_console_reload_and_save_load_keep_storage_and_reset_instance_state() {
    let bytes =
        std::fs::read(std::env::var_os("NVF_HELLO_COMPONENT").expect("compiled hello example"))
            .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let (folder, launch) = open_dev(&EngineHome::new(dir.path()), &bytes);
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    let _guard = subscriber.set_default();
    let mut world = play_world(dir.path());
    {
        let mut script = world.resource_mut::<ScriptState>();
        let rt = script.rt.as_mut().unwrap();
        let saved = Saved {
            records: BTreeMap::from([("unloaded".into(), inactive_record())]),
            versions: vec![
                ("unloaded".into(), "2.1.0".into()),
                ("hello".into(), "2.0.0".into()),
            ],
            runtime_forms_v1: None,
            codemod_world_v1: None,
            codemod_vehicles_v1: None,
            surfaces_v1: None,
        };
        rt.codemods = Session::start(Some(&launch), saved, &mut rt.game);
        assert_eq!(
            console(rt, "Hello_Add 2 3"),
            "codemod[hello]: Hello_Add >> 5"
        );
        std::fs::write(folder.join("mod.wasm"), b"invalid component").unwrap();
        assert!(console(rt, "codemod reload hello").contains("reload failed"));
        assert_eq!(
            console(rt, "hello_add 3 4"),
            "codemod[hello]: hello_add >> 7"
        );
        std::fs::write(folder.join("mod.wasm"), fixture("unreachable", "", "")).unwrap();
        assert!(console(rt, "codemod reload hello").contains("init failed"));
        assert!(console(rt, "codemods").contains("faulted"));
        assert!(console(rt, "Hello_Add 2 3")
            .to_ascii_lowercase()
            .contains("unknown function"));
        std::fs::write(folder.join("mod.wasm"), &bytes).unwrap();
        assert_eq!(
            console(rt, "codemod reload hello"),
            "codemod[hello]: reloaded 0.1.0"
        );
        assert_eq!(
            console(rt, "Hello_Add 2 3"),
            "codemod[hello]: Hello_Add >> 5"
        );
    }

    let path = write_now(&mut world, "hello-round-trip", &[]);
    let (header, body, _) = read_for_load(&path, &[]).unwrap();
    assert_eq!(
        header.codemods,
        [
            ("hello".into(), "0.1.0".into()),
            ("unloaded".into(), "2.1.0".into())
        ]
    );
    assert_eq!(body.codemods["hello"].storage["calls"], 3_u64.to_le_bytes());
    assert_eq!(body.codemods["unloaded"], inactive_record());
    let expected_rng = body.codemods["hello"].rng.clone();
    let mut next = play_world(dir.path());
    restore_codemods(&mut next, Some(&launch), header, body);
    let mut script = next.resource_mut::<ScriptState>();
    let rt = script.rt.as_mut().unwrap();
    assert_eq!(
        console(rt, "Hello_Add 2 3"),
        "codemod[hello]: Hello_Add >> 5"
    );
    let saved = rt.codemods.as_ref().unwrap().snapshot();
    assert_eq!(saved["hello"].storage["calls"], 4_u64.to_le_bytes());
    assert_eq!(saved["hello"].rng.seed, expected_rng.seed);
    assert_eq!(saved["hello"].rng.stream, expected_rng.stream);
    assert_eq!(saved["hello"].rng.word_pos, expected_rng.word_pos + 1);
    assert_eq!(saved["unloaded"], inactive_record());

    let output = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for line in [
        "codemod[unloaded]: save used 2.1.0, but the mod is missing or inactive",
        "codemod[hello]: save used 2.0.0, but loaded version 0.1.0 is older",
        "codemod[hello]: Hello_Add: saved calls 2, instance calls 2",
        "codemod[hello]: Hello_Add: saved calls 3, instance calls 1",
        "codemod[hello]: game-loaded: saved calls 3",
        "codemod[hello]: Hello_Add: saved calls 4, instance calls 1",
    ] {
        assert!(output.contains(line), "{line} missing from {output}");
    }
}

#[test]
fn reordered_trunk_stacks_follow_their_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let world = play_world(dir.path());
    let mut header = SaveHeader::new(SaveKind::Manual);
    header.plugins = ["base.esm", "one.esp", "two.esp"]
        .map(|name| PluginEntry { name: name.into(), size: 5 }).into();
    let game = &world.resource::<ScriptState>().rt.as_ref().unwrap().game;
    let mut body = SaveBody::new(game.snapshot(), EngineSnapshot::new());
    let mut objects = guests_objects("carts");
    let stack = &mut objects.vehicles[0].trunk_items[0];
    stack.item = 0x0100_1234;
    stack.owner = Some(0x0200_0007);
    let car = &mut objects.vehicles[0];
    car.owner_kind = Some("faction".into());
    car.owner_id = Some(0x0100_0023);
    let object = car.object.as_mut().unwrap();
    object.kind = fnv_save::SavedObjectKind::WorldRef {
        base: 0x0100_0042, cell: Some(0x0200_0009), rotation: [0.; 3], scale: 1.,
    };
    object.space = Some(fnv_save::SavedObjectSpace::Interior(0x0200_0009));
    body.codemod_vehicles_v1 = Some(objects);
    let file = dir.path().join("reordered.nvfsave");
    fnv_save::write(&file, &header, &[], &serde_json::to_vec(&body).unwrap(), false).unwrap();
    let mut plugins = header.plugins.clone();
    plugins.swap(1, 2);
    let (_, loaded, _) = read_for_load(&file, &plugins).unwrap();
    let rows = loaded.codemod_vehicles_v1.unwrap().vehicles;
    let stack = &rows[0].trunk_items[0];
    assert_eq!((stack.item, stack.owner, stack.count), (0x0200_1234, Some(0x0100_0007), 7));
    assert_eq!(rows[0].owner_id, Some(0x0200_0023));
    let object = rows[0].object.as_ref().unwrap();
    assert!(matches!(&object.kind, fnv_save::SavedObjectKind::WorldRef {
        base: 0x0200_0042, cell: Some(0x0100_0009), ..
    }));
    assert_eq!(object.space, Some(fnv_save::SavedObjectSpace::Interior(0x0100_0009)));
    assert_eq!(rows[1].trunk_items[0].item, 0x1234);
}

#[test]
fn engine_save_writer_omits_non_finite_vehicle_pose_and_reader_recovers_corrupt_optional_sections() {
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase2c::{MiscDef, Phase2cAction, Phase2cCommand, Phase2cHost, RuntimeFormSpec};
    use fnv_codemod::phase2d::{
        DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, SeatRole, SeatSpec, VehicleSpec,
    };
    use fnv_save::{CodemodWorldSection, SavedCodemodMarker};
    use std::collections::BTreeSet;

    let dir = tempfile::tempdir().unwrap();
    let mut world = play_world(dir.path());
    let owner = OwnerScope::new(
        SessionEpoch(1),
        "save-test-mod",
        InstanceGeneration(1),
        TierKind::Gameplay,
    );

    // Populate all three optional mod save sections on actual engine resources:
    // - runtime_forms_v1 via Phase2cBridge
    // - codemod_world_v1 via Phase2c1Bridge
    // - codemod_vehicles_v1 via Phase2dBridge (one valid vehicle + one NaN-pose vehicle)
    let p2c = crate::codemod_p2c::Phase2cBridge::default();
    let rf_id = p2c
        .allocate_runtime_form("save-test-mod", "tin_can", fnv_codemod::phase2c::RuntimeFormKind::Misc)
        .expect("allocate runtime form");
    p2c.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
        owner: owner.clone(),
        token: HandleToken::new(10).unwrap(),
        form_id: rf_id,
        spec: RuntimeFormSpec::Misc(MiscDef {
            key: "tin_can".into(),
            clone_from: None,
            name: "Tin Can".into(),
            model: None,
            value: Some(1),
            weight: Some(0.1),
        }),
    })]);
    world.insert_resource(p2c);

    let p2c1 = crate::codemod_p2c1::Phase2c1Bridge::new();
    p2c1.import_world_section(
        Some(CodemodWorldSection {
            version: CodemodWorldSection::CURRENT_VERSION,
            quests: vec![],
            markers: vec![SavedCodemodMarker {
                mod_id: "save-test-mod".into(),
                marker_key: "camp".into(),
                discovered: true,
            }],
            active_effects: vec![],
        }),
        &BTreeSet::new(),
    );
    world.insert_resource(p2c1);

    let p2d = crate::codemod_p2d::Phase2dBridge::new();
    let veh_spec = |key: &str| VehicleSpec {
        vehicle_key: key.into(),
        name: key.into(),
        asset: "assets/buggy.glb".into(),
        drive_kind: DriveKind::Wheeled,
        mass: 900.0,
        half_extents: [42.0, 84.0, 14.0],
        com_offset: [0.0, 0.0, -8.0],
        wheels: vec![],
        seats: vec![SeatSpec {
            role: SeatRole::Driver,
            local_pos: [-16.0, -6.0, 16.0],
            exit_offset: [-98.0, 0.0, 28.0],
        }],
        trunk_capacity: None,
        tuning: None,
    };
    let good_tok = HandleToken::new(1).unwrap();
    let bad_tok = HandleToken::new(2).unwrap();
    p2d.apply_actions(&[
        Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::DefineVehicle {
                spec: veh_spec("good_buggy"),
            },
        },
        Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::SpawnVehicle {
                token: good_tok,
                vehicle_key: "good_buggy".into(),
                pos: [12.0, 34.0, 56.0],
                rot: [0.0, 0.0, 0.0, 1.0],
            },
        },
        Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::DefineVehicle {
                spec: veh_spec("nan_buggy"),
            },
        },
        Phase2dAction::Command {
            owner,
            command: Phase2dCommand::SpawnVehicle {
                token: bad_tok,
                vehicle_key: "nan_buggy".into(),
                pos: [0.0, 0.0, 0.0],
                rot: [0.0, 0.0, 0.0, 1.0],
            },
        },
    ]);
    p2d.test_set_vehicle_pose(bad_tok, [f32::NAN, 1.0, 2.0], [0.0, 0.0, f32::INFINITY, 1.0]);
    world.insert_resource(p2d);

    // 1. Engine writer (`save_now` -> `build_save_section` + `fnv_save::write`) omits the
    //    non-finite vehicle, preserves valid sibling sections + valid vehicle, and round-trips
    //    through `read_for_load` and `fnv_save::read_body`.
    let plugins = [
        PluginEntry {
            name: "A.esm".into(),
            size: 5,
        },
        PluginEntry {
            name: "B.esm".into(),
            size: 5,
        },
    ];
    let written_path = write_now(&mut world, "engine-writer-valid-and-omitted-nan", &plugins);
    let (_, body_id, order_id) = read_for_load(&written_path, &plugins).unwrap();
    assert!(order_id.is_none());
    assert_eq!(body_id.runtime_forms_v1.as_ref().unwrap().bindings.len(), 1);
    assert_eq!(body_id.codemod_world_v1.as_ref().unwrap().markers.len(), 1);
    let vehicles = &body_id.codemod_vehicles_v1.as_ref().unwrap().vehicles;
    assert_eq!(vehicles.len(), 1);
    assert_eq!(vehicles[0].vehicle_key, "good_buggy");
    assert_eq!(vehicles[0].pos, [12.0, 34.0, 56.0]);

    // 2. Actual save reader (`read_for_load` on both identity and reordered plugin lists, plus
    //    `fnv_save::read_body`) recovers when optional sections contain bad versions or invalid
    //    numbers (`null` pose float from NaN serialization), while preserving base + siblings.
    let saved_file = fnv_save::read(&written_path).unwrap();
    let mut raw_body: serde_json::Value = serde_json::from_slice(&saved_file.body).unwrap();
    raw_body["codemod_vehicles_v1"] = serde_json::json!({
        "version": 1,
        "vehicles": [{
            "mod_id": "save-test-mod",
            "vehicle_key": "nan_buggy",
            "pos": [null, 0.0, 0.0],
            "rot": [0.0, 0.0, 0.0, 1.0]
        }]
    });
    raw_body["codemod_world_v1"] = serde_json::json!({
        "version": 99,
        "markers": []
    });
    let corrupt_opt_path = dir.path().join("corrupt-optional-sections.nvfsave");
    fnv_save::write(
        &corrupt_opt_path,
        &saved_file.header,
        &[],
        &serde_json::to_vec(&raw_body).unwrap(),
        false,
    )
    .unwrap();

    let (_, recovered_id, _) = read_for_load(&corrupt_opt_path, &plugins).unwrap();
    assert!(recovered_id.codemod_vehicles_v1.is_none());
    assert!(recovered_id.codemod_world_v1.is_none());
    assert_eq!(recovered_id.runtime_forms_v1.as_ref().unwrap().bindings.len(), 1);

    let mut reordered = plugins.to_vec();
    reordered.reverse();
    let (_, recovered_reordered, order_reordered) = read_for_load(&corrupt_opt_path, &reordered).unwrap();
    assert!(order_reordered.is_some());
    assert!(recovered_reordered.codemod_vehicles_v1.is_none());
    assert!(recovered_reordered.codemod_world_v1.is_none());
    assert_eq!(recovered_reordered.runtime_forms_v1.as_ref().unwrap().bindings.len(), 1);

    // A syntactically valid optional value can still fail Value decoding.
    for bad in [
        "[1e400]".to_owned(),
        format!("{}0{}", "[".repeat(150), "]".repeat(150)),
        r#"[],"shared_trunks_v1":[1e400]"#.to_owned(),
        format!("[{}]", "0,".repeat(1024) + "0"),
        format!(r#"["{}"]"#, "x".repeat(2 * 1024 * 1024)),
        r#"{"version":2}"#.to_owned(),
    ] {
        let mut damaged = raw_body.clone();
        damaged["shared_trunks_v1"] = serde_json::json!("journal-placeholder");
        let bytes = serde_json::to_string(&damaged).unwrap().replace("\"journal-placeholder\"", &bad);
        fnv_save::write(&corrupt_opt_path, &saved_file.header, &[], bytes.as_bytes(), false).unwrap();
        for order in [&plugins[..], &reordered[..]] {
            let (_, recovered, _) = read_for_load(&corrupt_opt_path, order).unwrap();
            assert!(recovered.shared_trunks_v1.is_none());
            assert_eq!(recovered.runtime_forms_v1.unwrap().bindings.len(), 1);
        }
    }

    let bad = serde_json::to_string(&raw_body).unwrap().replacen(
        '{', r#"{"shared_trunks_v1":[],"shared_trunks_v1":[],"format":"bad","#, 1,
    );
    fnv_save::write(&corrupt_opt_path, &saved_file.header, &[], bad.as_bytes(), false).unwrap();
    for order in [&plugins[..], &reordered[..]] {
        assert!(read_for_load(&corrupt_opt_path, order).is_err());
    }

    // 3. Mandatory/base corruption remains an error in `read_for_load`.
    let mut bad_base_body = raw_body;
    bad_base_body["engine"]["format"] = serde_json::json!("nvf.engine.state/999");
    let bad_base_path = dir.path().join("corrupt-base.nvfsave");
    fnv_save::write(
        &bad_base_path,
        &saved_file.header,
        &[],
        &serde_json::to_vec(&bad_base_body).unwrap(),
        false,
    )
    .unwrap();
    assert!(read_for_load(&bad_base_path, &plugins).is_err());
    assert!(read_for_load(&bad_base_path, &reordered).is_err());
}

#[test]
fn failed_model_saves_unanswered_legacy_takes_once_before_and_after_cleanup() {
    use crate::codemod_p2d::{ensure_vehicle_trunk, post_physics_vehicles, Phase2dBridge};
    use crate::coop_tables::{game, Tables};
    use crate::coop_vehicles::{sync, Msg};
    use bevy::ecs::{message::Messages, system::RunSystemOnce};
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase2d::{DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleSpec};
    use fnv_sim::FormId;

    let dir = tempfile::tempdir().unwrap();
    let mut world = play_world(dir.path());
    let bridge = Phase2dBridge::new();
    world.insert_resource(bridge.clone());
    world.init_resource::<Time>();
    world.init_resource::<CoopVehicles>();
    world.init_resource::<Messages<crate::OpenContainer>>();
    world.init_resource::<crate::furniture::PlayerSeat>();
    world.insert_resource(crate::player::Player {
        heading: 0., pitch: 0., eye_height: 0., feet: [0.; 3], body_eye: None, body_view: None, placed: None,
    });
    world.insert_resource(State::new(PlayState::Playing));
    world.init_resource::<NextState<PlayState>>();
    let mut tables = Tables { on: true, host: true, me: Some(0), ..default() };
    tables.names.insert(1, "guest".into());
    world.insert_resource(tables);
    let owner = OwnerScope::new(SessionEpoch(1), "carts", InstanceGeneration(1), TierKind::Gameplay);
    let command = |command| bridge.apply_actions(&[Phase2dAction::Command { owner: owner.clone(), command }]);
    command(Phase2dCommand::DefineVehicle { spec: VehicleSpec {
        vehicle_key: "cart".into(), name: "Cart".into(), asset: "assets/cart.glb".into(),
        drive_kind: DriveKind::Wheeled, mass: 900., half_extents: [42., 84., 14.],
        com_offset: [0., 0., -8.], wheels: vec![], seats: vec![], trunk_capacity: Some(250.), tuning: None,
    } });
    let item = FormId(0x1234);
    let player = FormId::PLAYER_REF;
    let failed = HandleToken::new(1).unwrap();
    {
        let mut sim = world.resource_mut::<SimState>();
        sim.world.get(player).unwrap().inventory = Some(fnv_sim::Inventory::new());
        for (token, count) in [(failed, 7), (HandleToken::new(2).unwrap(), 9)] {
            command(Phase2dCommand::SpawnVehicle {
                token, vehicle_key: "cart".into(), pos: [token.get() as f32, 0., 0.], rot: [0., 0., 0., 1.],
            });
            let trunk = ensure_vehicle_trunk(&bridge, &mut sim, token, None).unwrap();
            sim.world.inventory_mut(trunk).unwrap().add(item, count);
        }
    }
    let send = |world: &mut World, messages: &[Msg]| {
        world.resource_mut::<Tables>().actions_in = messages.iter()
            .map(|m| (1, 0, game::VEHICLES, m.encode())).collect();
        world.run_system_once(sync).unwrap();
    };
    let net = failed.get();
    send(&mut world, &[
        Msg::Open { net },
        Msg::Take { net, req: 1, base: item.0, count: 2 },
        Msg::Take { net, req: 2, base: item.0, count: 1 },
    ]);
    assert_eq!(world.resource::<CoopVehicles>().unanswered_takes(), [(net, item.0, 2), (net, item.0, 1)]);
    bridge.report_load_failed(failed);
    // Enter the writer directly, as after the wait. Neither save changes the live pack.
    let saved = |world: &mut World, name: &str| {
        let path = write_now(world, name, &[]);
        let (_, body, _) = read_for_load(&path, &[]).unwrap();
        assert_eq!(world.resource::<SimState>().world.inspect_inventory(player).unwrap().count(item), 0);
        let pack = body.game.sim.refs[&player].inventory.as_ref().unwrap().count(item);
        let mut cars = body.codemod_vehicles_v1.unwrap().vehicles;
        cars.sort_by(|a, b| a.pos[0].total_cmp(&b.pos[0]));
        assert_eq!(cars.len(), 2);
        assert!(cars.iter().all(|v| v.trunk_items.len() == 1 && v.trunk_items[0].item == item.0));
        (pack, cars[0].trunk_items[0].count, cars[1].trunk_items[0].count)
    };
    assert_eq!(saved(&mut world, "returning"), (0, 7, 9));
    world.run_system_once(post_physics_vehicles).unwrap();
    assert_eq!(saved(&mut world, "retired"), (3, 4, 9));
    assert_eq!(saved(&mut world, "again"), (3, 4, 9));
    send(&mut world, &[Msg::Ack { req: 1 }]);
    assert_eq!(saved(&mut world, "partial"), (1, 4, 9));
    send(&mut world, &[Msg::Ack { req: 2 }]);
    assert_eq!(saved(&mut world, "answered"), (0, 4, 9));
}

/// Two objects of `mod_id`, each with a trunk item; the second has no id.
fn guests_objects(mod_id: &str) -> fnv_save::CodemodVehiclesSection {
    let object = fnv_save::SavedObject {
        kind: fnv_save::SavedObjectKind::Vehicle,
        actor_values: Default::default(),
        persist_id: "own".into(),
        data: Some("its name".into()),
        headlight_mode: 0,
        held: false,
        space: None,
    };
    let record = |object, x, count| fnv_save::SavedCodemodVehicle {
        object,
        mod_id: mod_id.into(),
        vehicle_key: "cart".into(),
        pos: [x, 2.0, 3.0],
        rot: [0.0, 0.0, 0.0, 1.0],
        trunk_items: vec![fnv_save::SavedVehicleTrunkItem { item: 0x1234, count, ..Default::default() }],
        ..Default::default()
    };
    fnv_save::CodemodVehiclesSection {
        version: fnv_save::CodemodVehiclesSection::CURRENT_VERSION,
        vehicles: vec![record(Some(object), 10.0, 7), record(None, 20.0, 2)],
        ..Default::default()
    }
}

/// A look with one layer at `strength`.
fn a_look(strength: f32) -> fnv_codemod::surface::SurfaceState {
    use fnv_codemod::surface::{Layer, Material, SurfaceState};
    let layers = vec![Layer { name: "coat".into(), strength, ..Layer::default() }];
    let mut look = SurfaceState::default();
    look.materials.insert("skin".into(), Material { layers, ..Material::default() });
    look
}

/// A co-op guest's saves hold its own code mod objects with their trunks and looks, as its
/// own game had them when it joined, and nothing of the host's: every save of the visit, one
/// made after it left, and whether the link to the host or its own save was there first.
#[test]
fn a_guests_saves_keep_its_own_code_mod_objects_and_looks() {
    use crate::codemod_p2d::{CoopBind, CoopVehicle, Phase2dBridge};
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase2d::{DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleSpec};
    use fnv_codemod::surface::{Dirty, SurfaceKey};
    use fnv_save::{SavedSurface, SavedSurfaceTarget, SurfacesSection};
    const MOD: &str = "carts";
    let owner = OwnerScope::new(SessionEpoch(1), MOD, InstanceGeneration(1), TierKind::Gameplay);
    let define = Phase2dCommand::DefineVehicle { spec: VehicleSpec {
        vehicle_key: "cart".into(),
        name: "Cart".into(),
        asset: "assets/cart.glb".into(),
        drive_kind: DriveKind::Wheeled,
        mass: 900.0,
        half_extents: [42.0, 84.0, 14.0],
        com_offset: [0.0, 0.0, -8.0],
        wheels: vec![],
        seats: vec![],
        trunk_capacity: Some(250.0),
        tuning: None,
    } };
    let claim = Phase2dCommand::SpawnPersistentVehicle {
        token: HandleToken::new(1).unwrap(),
        vehicle_key: "cart".into(),
        pos: [0.0; 3],
        rot: [0.0, 0.0, 0.0, 1.0],
        persist_id: "own".into(),
        data: None,
    };
    let objects = guests_objects(MOD);
    let looks = SurfacesSection {
        version: SurfacesSection::CURRENT_VERSION,
        surfaces: vec![SavedSurface {
            target: SavedSurfaceTarget::Object { mod_id: MOD.into(), persist_id: "own".into() },
            state: a_look(0.5).pack(),
        }],
    };
    for link_first in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut world = play_world(dir.path());
        world.init_resource::<crate::loading::Loading>();
        let bridge = Phase2dBridge::new();
        world.insert_resource(bridge.clone());
        if link_first {
            bridge.set_coop_guest_mode(true);
        }
        bridge.restore_from_save(Some(objects.clone()));
        bridge.restore_surfaces(Some(looks.clone()));
        // Its mod starts and claims the object; as a guest it is refused.
        for command in [&define, &claim] {
            bridge.apply_actions(&[Phase2dAction::Command { owner: owner.clone(), command: command.clone() }]);
        }
        bridge.set_coop_guest_mode(true);
        // A save before the host has let it in.
        let mut bodies = Vec::new();
        let mut save = |world: &mut World| {
            save_now(world, &SaveRequest { name: String::new(), kind: SaveKind::Auto }).unwrap();
            let queued = world.resource_mut::<SaveWrites>().waiting.pop().unwrap();
            bodies.push(serde_json::from_slice::<SaveBody>(&queued.body.into_bytes().unwrap()).unwrap());
        };
        save(&mut world);
        world.insert_resource(KeepSolo);
        keep_solo(&mut world);
        assert!(world.resource::<SoloBase>().0.is_some());
        // The host's objects, one of them with the same id, and their looks.
        for (net, id) in [(1, "own"), (2, "theirs")] {
            let bound = bridge.coop_apply_host_vehicle(&CoopVehicle {
                space: None,
                parked: false,
                pivots: Vec::new(),
                power_limit: 0.5,
                object: Some((id.into(), Some("the host's".into()))),
                net,
                mod_id: MOD.into(),
                vehicle_key: "cart".into(),
                pos: [900.0; 3],
                rot: [0.0, 0.0, 0.0, 1.0],
                owner: crate::vehicle_custom::VehicleOwner::Npc(5),
                engine_stage: 1,
                armor_tier: 1,
                storage_tier: 0,
                bobble_asset: None,
                bobble_marker: None,
                paint: None,
            });
            match bound {
                CoopBind::Proxy(_) => {}
                _ => panic!("the guest shows the host's {id} beside its own"),
            }
            let key = SurfaceKey::Object(MOD.into(), id.into());
            bridge.receive_surface(key, Some(Arc::new(a_look(1.0))), Dirty::ALL);
        }
        save(&mut world);
        save(&mut world);
        // Left, and still in this run.
        bridge.set_coop_guest_mode(false);
        save(&mut world);
        assert_eq!(bodies.len(), 4);
        for body in bodies {
            assert_eq!(body.codemod_vehicles_v1.as_ref(), Some(&objects));
            assert_eq!(body.surfaces_v1.as_ref(), Some(&looks));
            // Loaded alone.
            let home = Phase2dBridge::new();
            home.restore_from_save(body.codemod_vehicles_v1);
            home.restore_surfaces(body.surfaces_v1);
            let sim = world.resource::<SimState>();
            assert_eq!(home.build_save_section(sim).as_ref(), Some(&objects));
            assert_eq!(home.build_surfaces_section().as_ref(), Some(&looks));
        }
    }
}
