//! Real repair-services keys/draw consumer, with the alternate maintenance presentation.
use super::*;
use crate::maintenance_touch::{Action, tests::{fixture, raw_tap, tap, count, GEAR}};
use bevy::ecs::system::RunSystemOnce;

const VENDOR: FormId = FormId(0xFA104);

fn vendor_app(native_configuration: bool) -> App {
    let mut app = fixture(false, native_configuration);
    app.add_plugins(bevy::state::app::StatesPlugin).insert_state(PlayState::Menu)
        .init_resource::<crate::pause::PlayClock>().init_resource::<crate::pad::PadGlyphs>()
        .init_resource::<Assets<Image>>().insert_resource(RepairAid(Vec::new()))
        .add_message::<RepairServicesInput>().add_message::<bevy::window::CursorMoved>()
        .insert_resource(RepairServices(Some(Open::new(VENDOR, false))))
        .insert_resource(crate::pipboy::PipBoy::default()).insert_resource(crate::menu::ActiveMenu(None))
        .insert_resource(crate::pipboy::repair::PipRepair::default())
        .insert_resource(crate::tiles::vanilla::TileMenus { repair_services: native_configuration, ..default() })
        .add_systems(Update, (keys, draw).chain());
    app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, CAPS, 1000).unwrap();
    app.world_mut().run_system_once(|mut sim: ResMut<SimState>, mut script: ResMut<ScriptState>| {
        crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| fnv_game::functions::set_actor_value_current(&mut rt.game, VENDOR, fnv_game::actor_values::REPAIR, 80.0).unwrap());
    }).unwrap();
    app.update(); app.update(); app.update();
    let open = app.world().resource::<RepairServices>().0.as_ref().unwrap();
    assert!(open.drawn.as_ref().is_some_and(|v| v.rows.len() == 2 && v.rows[0].ready));
    app
}

#[test]
fn actual_vendor_consumer_charges_the_painted_quote_once_and_cancel_is_free() {
    for native_configuration in [false, true] {
        let mut app = vendor_app(native_configuration);
        tap(&mut app, 90, Action::Select(0));
        assert_eq!(count(&app, CAPS), 1000, "selecting never repairs or charges");
        let before = app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().clone();
        let row = &before.rows[before.selected];
        let Quote::Repair { to, cost } = row.quote else { panic!("fixture must have a genuine affordable quote") };
        raw_tap(&mut app, 91, Action::Confirm); raw_tap(&mut app, 92, Action::Confirm); app.update();
        assert_eq!(count(&app, CAPS), 1000 - cost as i32, "duplicate same-paint confirms charge once");
        let world = &app.world().resource::<SimState>().world;
        assert_eq!(world.peek(VENDOR).unwrap().inventory.as_ref().unwrap().count(CAPS), cost as i32);
        assert!(world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().groups().any(|(item, extra, n)| item == GEAR && n == 1 && extra.condition == Some(to)));
        let charged = count(&app, CAPS);
        tap(&mut app, 93, Action::Cancel);
        assert_eq!(count(&app, CAPS), charged);
        let expected = after_close(&app.world().resource::<ScriptState>().rt.as_ref().unwrap().game);
        assert!(matches!(app.world().resource::<NextState<PlayState>>(), NextState::Pending(next) if *next == expected));
    }
}

#[test]
fn actual_vendor_confirmation_requotes_after_caps_or_unit_changes() {
    for change_unit in [false, true] {
        let mut app = vendor_app(false);
        let painted = app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().clone();
        raw_tap(&mut app, 95, Action::Confirm);
        let before_caps = if change_unit {
            let row = &painted.rows[painted.selected];
            assert!(app.world_mut().resource_mut::<SimState>().world.inventory_mut(FormId::PLAYER_REF).unwrap().set_condition_one(row.item, row.extra, 0.95));
            1000
        } else {
            assert_eq!(app.world_mut().resource_mut::<SimState>().world.inventory_mut(FormId::PLAYER_REF).unwrap().remove(CAPS, 999), 999);
            1
        };
        app.update();
        assert_eq!(count(&app, CAPS), before_caps);
        assert_eq!(app.world().resource::<SimState>().world.peek(VENDOR).and_then(|s| s.inventory.as_ref()).map_or(0, |i| i.count(CAPS)), 0);
        assert_ne!(app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref(), Some(&painted), "real quote model refreshes instead of predicting a charge");
    }
}

#[test]
fn actual_script_message_opened_after_vendor_raw_confirmation_keeps_caps_until_fresh_owner_confirmation() {
    let mut app = vendor_app(true);
    let quote = app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().rows[0].quote;
    let cost = quote.cost().unwrap();
    raw_tap(&mut app, 115, Action::Confirm);
    app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.open_menu(fnv_game::game::menus::MESSAGE);
    app.update(); assert_eq!(count(&app, CAPS), 1000);
    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.close_menu(); game.open_menu(REPAIR_SERVICES_MENU);
    }
    tap(&mut app, 116, Action::Confirm);
    assert_eq!(count(&app, CAPS), 1000 - cost as i32);
}

#[test]
fn shared_vendor_repair_all_splits_a_large_stack_without_losing_units() {
    let app = vendor_app(false);
    let mut row = app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().rows[0].clone();
    row.count = nvf_coop::loot::PUT_MAX + 1;
    let mut player = fnv_sim::Inventory::new();
    player.add_extra(row.item, row.count, row.extra);
    player.add(CAPS, row.quote.cost().unwrap() as i32 * row.count);
    let first = repair_request(&mut player, VENDOR, 0.0, vec![row]).unwrap();
    assert_eq!(first.rows[0].count, nvf_coop::loot::PUT_MAX);
    assert_eq!(player.count(GEAR), 1);
    let last = repair_request(&mut player, VENDOR, 0.0, first.rest).unwrap();
    assert!(player.is_empty());
    assert_ne!(first.request.id, last.request.id);
    assert_eq!(last.rows[0].count, 1);
    assert!(last.rest.is_empty());
}

#[test]
fn shared_vendor_repair_rejects_a_delivery_of_goods() {
    let mut app = vendor_app(false);
    app.world_mut().run_system_once(|mut menu: ResMut<RepairServices>, mut sim: ResMut<SimState>, mut script: ResMut<ScriptState>| {
        let open = menu.0.as_mut().unwrap();
        let row = open.drawn.as_ref().unwrap().rows[0].clone();
        let player = sim.world.inventory_mut(FormId::PLAYER_REF).unwrap();
        let order = repair_request(player, VENDOR, 0.0, vec![row]).unwrap();
        let goods = vec![Line { base: GEAR.0, count: 1, data: Default::default() }];
        let wrong = Vendor { body: Body::Granted(goods), ..order.request.clone() };
        open.pending = Some(order);
        menu.vendor_answer(&mut script, &mut sim, &wrong);
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, CAPS).unwrap(), 1000);
        assert!(menu.vendor_request().is_none());
    }).unwrap();
}

fn guest_app() -> App {
    let mut app = vendor_app(false);
    {
        let mut script = app.world_mut().resource_mut::<ScriptState>();
        let game = &mut script.rt.as_mut().unwrap().game;
        game.coop_guest = true;
        game.world_logic_off = true;
    }
    app.world_mut().resource_mut::<RepairServices>().0 = Some(Open::new(VENDOR, true));
    app.update();
    app
}

fn request(app: &App) -> Vendor {
    app.world().resource::<RepairServices>().vendor_request().unwrap().clone()
}

fn answer(app: &mut App, v: Vendor) {
    let v = vendor::unpack(&vendor::pack(&v)).unwrap();
    app.world_mut().run_system_once(move |mut menu: ResMut<RepairServices>, mut script: ResMut<ScriptState>, mut sim: ResMut<SimState>| {
        menu.vendor_answer(&mut script, &mut sim, &v);
    }).unwrap();
}

fn quote(app: &mut App, skill: f32) {
    let query = request(app);
    assert!(matches!(query.body, Body::Open { repair: true }));
    let offer = RepairTerms { skill, cost_mult: RepairSettings::default().cost_mult, discount: 0.0, any_armor: false };
    let body = Body::Stock { repair: Some(offer), barter: None, caps: 0, last: true, lines: vec![] };
    answer(app, Vendor { body, ..query });
    app.update();
    app.update();
}

fn confirm(app: &mut App) {
    app.world_mut().write_message(RepairServicesInput::Repair);
    app.update();
}

#[test]
fn shared_vendor_repair_holds_caps_and_exact_gear_until_one_grant() {
    let mut app = guest_app();
    quote(&mut app, 80.0);
    let row = app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().rows[0].clone();
    confirm(&mut app);
    let order = request(&app);
    let Body::Repair { cost, to, .. } = order.body else { panic!() };
    {
        let mut sim = app.world_mut().resource_mut::<SimState>();
        let player = sim.world.inventory_mut(FormId::PLAYER_REF).unwrap();
        assert_eq!(player.remove(CAPS, 1000), 1000 - cost);
        assert!(!player.set_condition_one(row.item, row.extra, 0.9));
        player.add_extra(row.item, 1, row.extra);
    }
    let grant = Vendor { body: Body::Granted(vec![]), ..order };
    answer(&mut app, grant.clone());
    answer(&mut app, grant);
    assert_eq!((count(&app, CAPS), count(&app, GEAR)), (0, 3));
    let inv = app.world().resource::<SimState>().world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap();
    assert!(inv.groups().any(|g| g == (GEAR, row.extra, 1)));
    assert!(inv.groups().any(|g| g == (GEAR, Extra { condition: Some(to), ..row.extra }, 1)));
}

#[test]
fn shared_vendor_repair_revalidates_each_batch_and_releases_on_restart() {
    let mut app = guest_app();
    quote(&mut app, 80.0);
    let rows = app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().rows.clone();
    let mut player = fnv_sim::Inventory::new();
    player.add(CAPS, 1000);
    player.add_extra(GEAR, 1, rows[0].extra);
    let before = player.clone();
    assert!(repair_request(&mut player, VENDOR, 0.0, rows).is_none());
    assert_eq!(player, before);
    confirm(&mut app);
    let old = request(&app);
    assert_eq!(count(&app, GEAR), 1);
    app.world_mut().run_system_once(|mut menu: ResMut<RepairServices>, mut sim: ResMut<SimState>| {
        menu.restart_vendor(&mut sim, false);
        menu.restart_vendor(&mut sim, false);
    }).unwrap();
    answer(&mut app, Vendor { body: Body::Granted(vec![]), ..old });
    assert_eq!((count(&app, CAPS), count(&app, GEAR)), (1000, 2));
    assert!(matches!(request(&app).body, Body::Open { repair: true }));
}

#[test]
fn shared_vendor_changed_price_cannot_use_input_from_the_old_view() {
    let mut app = guest_app();
    quote(&mut app, 80.0);
    confirm(&mut app);
    let old = request(&app);
    let Body::Repair { cost, to, .. } = old.body else { panic!() };
    answer(&mut app, Vendor { body: Body::Refused, ..old });
    let query = request(&app);
    let terms = RepairTerms { skill: 80.0, cost_mult: 1.25, discount: 0.0, any_armor: false };
    let body = Body::Stock { repair: Some(terms), barter: None, caps: 0, last: true, lines: vec![] };
    answer(&mut app, Vendor { body, ..query });
    confirm(&mut app); // the reply arrived before this frame's input and draw
    let menu = app.world().resource::<RepairServices>();
    assert!(menu.vendor_request().is_none());
    assert_eq!(count(&app, CAPS), 1000);
    let view = menu.0.as_ref().unwrap().drawn.as_ref().unwrap();
    let revised = view.rows[view.selected].quote.cost().unwrap() as i32;
    assert_ne!(revised, cost);
    confirm(&mut app);
    assert!(matches!(request(&app).body, Body::Repair { cost, to: target, .. } if cost == revised && target == to));
}

#[test]
fn shared_vendor_host_quote_replaces_local_skill_and_requires_fresh_confirmation() {
    let mut app = guest_app();
    confirm(&mut app);
    assert_eq!(count(&app, CAPS), 1000);
    quote(&mut app, 60.0);
    let shown = |app: &App| app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().clone();
    assert_eq!(shown(&app).skill, 60);
    confirm(&mut app);
    let first = request(&app);
    let Body::Repair { cost, to, .. } = first.body else { panic!() };
    assert_eq!(to, 0.6);
    let mut host = vendor_app(false);
    let stale = first.clone();
    host.world_mut().run_system_once(move |mut sim: ResMut<SimState>, mut script: ResMut<ScriptState>| {
        assert!(credit_repair(script.rt.as_mut().unwrap(), &mut sim, &stale).is_none());
        assert_eq!(sim.world.item_count(VENDOR, CAPS).unwrap(), 0);
    }).unwrap();
    let refused = Vendor { body: Body::Refused, ..first };
    answer(&mut app, refused.clone());
    answer(&mut app, refused);
    assert_eq!((count(&app, CAPS), count(&app, GEAR)), (1000, 2));
    quote(&mut app, 80.0);
    let revised = shown(&app);
    assert_eq!(revised.skill, 80);
    assert!(revised.notice.is_some());
    let Quote::Repair { to, cost: new_cost } = revised.rows[revised.selected].quote else { panic!() };
    assert_ne!(new_cost as i32, cost);
    assert!(app.world().resource::<RepairServices>().vendor_request().is_none());
    assert_eq!(count(&app, CAPS), 1000);
    confirm(&mut app);
    let accepted = request(&app);
    assert!(matches!(accepted.body, Body::Repair { cost, to: target, .. } if cost == new_cost as i32 && target == to));
    let order = accepted.clone();
    host.world_mut().run_system_once(move |mut sim: ResMut<SimState>, mut script: ResMut<ScriptState>| {
        credit_repair(script.rt.as_mut().unwrap(), &mut sim, &order).unwrap();
        assert_eq!(sim.world.item_count(VENDOR, CAPS).unwrap(), new_cost as i32);
    }).unwrap();
    answer(&mut app, Vendor { body: Body::Granted(vec![]), ..accepted });
    assert_eq!(count(&app, CAPS), 1000 - new_cost as i32);
}

/// A co-op guest's repair (docs/spec-notes/coop-guest-services.md): the menu a guest's line
/// opens runs in the guest's own game, so the repair mends the guest's own item and the
/// caps come from the guest's own purse.
#[test]
fn a_co_op_guests_repair_mends_the_guests_item_and_charges_the_guest() {
    let mut app = guest_app();
    quote(&mut app, 80.0);
    tap(&mut app, 90, Action::Select(0));
    let before = app.world().resource::<RepairServices>().0.as_ref().unwrap().drawn.as_ref().unwrap().clone();
    let row = &before.rows[before.selected];
    let Quote::Repair { to, cost } = row.quote else { panic!("fixture must have a genuine affordable quote") };
    raw_tap(&mut app, 91, Action::Confirm);
    app.update();
    assert_eq!(count(&app, CAPS), 1000 - cost as i32, "reserved caps cannot be spent twice");
    let request = app.world().resource::<RepairServices>().vendor_request().unwrap().clone();
    assert!(matches!(request.body, Body::Repair { cost: asked, .. } if asked == cost as i32));
    let mut host = vendor_app(false);
    let order = request.clone();
    host.world_mut().run_system_once(move |mut sim: ResMut<SimState>, mut script: ResMut<ScriptState>| {
        let rt = script.rt.as_mut().unwrap();
        let mut wrong = order.clone();
        if let Body::Repair { cost, .. } = &mut wrong.body { *cost += 1; }
        assert!(credit_repair(rt, &mut sim, &wrong).is_none());
        let mut oversized = order.clone();
        if let Body::Repair { lines, cost, .. } = &mut oversized.body {
            let limit = nvf_coop::loot::PUT_MAX;
            lines.push(Line { count: limit, ..lines[0] });
            *cost *= limit + 1;
        }
        assert!(credit_repair(rt, &mut sim, &oversized).is_none());
        assert_eq!(sim.world.item_count(VENDOR, CAPS).unwrap(), 0);
        credit_repair(rt, &mut sim, &order).unwrap();
        assert_eq!(sim.world.item_count(VENDOR, CAPS).unwrap(), cost as i32);
    }).unwrap();
    assert_eq!(count(&host, CAPS), 1000, "the host's player does not pay");
    app.world_mut().run_system_once(move |mut menu: ResMut<RepairServices>, mut script: ResMut<ScriptState>, mut sim: ResMut<SimState>| {
        let answer = Vendor { body: Body::Granted(Vec::new()), ..request };
        menu.vendor_answer(&mut script, &mut sim, &answer);
        menu.vendor_answer(&mut script, &mut sim, &answer);
        assert_eq!(sim.world.item_count(VENDOR, CAPS).unwrap(), 0, "the guest never credits a local repairman");
    }).unwrap();
    assert_eq!(count(&app, CAPS), 1000 - cost as i32, "the guest paid from its own caps");
    let world = &app.world().resource::<SimState>().world;
    assert!(world.peek(FormId::PLAYER_REF).unwrap().inventory.as_ref().unwrap().groups().any(|(item, extra, n)| item == GEAR && n == 1 && extra.condition == Some(to)), "the guest's own item is mended");
}
