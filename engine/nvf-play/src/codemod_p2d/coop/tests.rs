//! Two tables, a host's and a guest's, with the messages carried by hand.

use super::*;
use bevy::ecs::system::RunSystemOnce;
use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
use fnv_codemod::phase2d::{SeatRole, SeatSpec};

/// The guest's actor in the host's world, and the host's puppet in the guest's.
const GUEST: u32 = 0xFF00_0010;
const HOST: u32 = 0x00FF_FF00;
const HERE: u32 = 0xDA726;

fn owner() -> OwnerScope {
    OwnerScope::new(SessionEpoch(1), "a-mod", InstanceGeneration(1), TierKind::Gameplay)
}

fn spec() -> VehicleSpec {
    let seat = |role, x: f32| SeatSpec { role, local_pos: [x, 0.0, 16.0], exit_offset: [x * 6.0, 0.0, 28.0] };
    VehicleSpec {
        vehicle_key: "a-car".into(),
        name: "Car".into(),
        asset: "assets/car.glb".into(),
        drive_kind: DriveKind::Wheeled,
        mass: 900.0,
        half_extents: [42.0, 84.0, 14.0],
        com_offset: [0.0, 0.0, -8.0],
        wheels: vec![],
        seats: vec![seat(SeatRole::Driver, -16.0), seat(SeatRole::Passenger, 16.0)],
        trunk_capacity: Some(250.0),
        tuning: None,
    }
}

fn token(n: u64) -> HandleToken {
    HandleToken::new(n).unwrap()
}

fn command(b: &Phase2dBridge, command: Phase2dCommand) {
    b.apply_actions(&[Phase2dAction::Command { owner: owner(), command }]);
}

fn define(b: &Phase2dBridge, spec: VehicleSpec) {
    command(b, Phase2dCommand::DefineVehicle { spec });
}

fn spawn(b: &Phase2dBridge, n: u64, pos: [f32; 3]) {
    command(b, Phase2dCommand::SpawnVehicle { token: token(n), vehicle_key: "a-car".into(), pos, rot: [0.0, 0.0, 0.0, 1.0] });
}

/// A host with a car at `pos` and a guest whose mod has only defined it.
fn session(pos: [f32; 3]) -> (Phase2dBridge, Phase2dBridge) {
    let (host, guest) = (Phase2dBridge::new(), Phase2dBridge::new());
    define(&host, spec());
    define(&guest, spec());
    host.coop_role(CoopRole::Host, HERE);
    guest.coop_role(CoopRole::Guest, HERE);
    spawn(&host, 1, pos);
    host.lock().vehicles.get_mut(&token(1)).unwrap().spawned_in_phys = true;
    host_frame(&host, 0.0);
    carry(&host, &guest, 0.0);
    (host, guest)
}

fn host_frame(host: &Phase2dBridge, now: f32) {
    host.coop_host_frame(&BTreeMap::from([(1, GUEST)]), now);
}

/// Everything the host tells, as the guest names the players.
fn carry(host: &Phase2dBridge, guest: &Phase2dBridge, now: f32) {
    let records = host.coop_records();
    guest.coop_hear_list(&records.iter().map(|r| r.net).collect::<Vec<_>>());
    for mut r in records {
        for s in r.seats.iter_mut().flatten() {
            *s = match *s {
                GUEST => PLAYER_REF,
                PLAYER_REF => HOST,
                other => other,
            };
        }
        guest.coop_hear_record(r);
    }
    for m in host.coop_motions((now * 1000.0) as u32 + 1) {
        guest.coop_hear_motion(m, now);
    }
    guest.lock().follow_host(now, 1.0 / 60.0);
}

fn net(host: &Phase2dBridge) -> u32 {
    host.coop_records()[0].net
}

fn mine(b: &Phase2dBridge) -> LiveVehicle {
    let st = b.lock();
    assert_eq!(st.vehicles.len(), 1, "one car, however many mods made one");
    st.vehicles.values().next().unwrap().clone()
}

#[test]
fn a_guest_sees_the_hosts_car_and_its_own_spawn_is_that_one() {
    let (_host, guest) = session([100.0, 0.0, 0.0]);
    let seen = guest.render_snapshot();
    assert_eq!((seen.len(), seen[0].pos), (1, [100.0, 0.0, 0.0]));
    assert!(guest.vehicles_snapshot().is_empty(), "no prompt for a car no mod has a handle on");
    spawn(&guest, 5, [9.0, 9.0, 9.0]);
    guest.lock().follow_host(0.0, 1.0 / 60.0);
    let car = mine(&guest);
    assert_eq!((car.token, car.last_state.pos), (token(5), [100.0, 0.0, 0.0]));
    assert_eq!(guest.vehicles_snapshot().len(), 1);
    // The handle let go: the host's car is still there.
    guest.lock().retire_vehicle(token(5));
    guest.lock().follow_host(0.1, 1.0 / 60.0);
    assert!(mine(&guest).coop.unclaimed);
}

#[test]
fn a_guests_car_waits_for_the_hosts_and_is_not_drawn_till_then() {
    let guest = Phase2dBridge::new();
    define(&guest, spec());
    guest.coop_role(CoopRole::Guest, HERE);
    spawn(&guest, 5, [9.0; 3]);
    guest.lock().follow_host(0.0, 0.016);
    assert!(guest.render_snapshot().is_empty() && guest.vehicles_snapshot().is_empty());
    assert!(guest.coop_records().is_empty());
}

#[test]
fn a_car_the_two_mods_define_otherwise_is_left_alone() {
    let (host, _) = session([0.0; 3]);
    let guest = Phase2dBridge::new();
    define(&guest, VehicleSpec { asset: "assets/other.glb".into(), ..spec() });
    guest.coop_role(CoopRole::Guest, HERE);
    carry(&host, &guest, 0.0);
    assert!(guest.lock().vehicles.is_empty());
    // How it drives is the host's: that may differ.
    define(&guest, VehicleSpec { mass: 1_000.0, ..spec() });
    carry(&host, &guest, 0.1);
    assert_eq!(guest.render_snapshot().len(), 1);
}

#[test]
fn a_car_in_another_space_is_not_drawn() {
    let (host, guest) = session([0.0; 3]);
    guest.coop_role(CoopRole::Guest, 0x1234);
    carry(&host, &guest, 0.1);
    assert!(guest.render_snapshot().is_empty());
}

#[test]
fn one_guest_drives_and_only_while_it_sits_there() {
    let (host, guest) = session([0.0; 3]);
    let n = net(&host);
    let gas = Controls { throttle: 1.0, ..Controls::default() };
    let throttle = || mine(&host).controls.throttle;
    host.coop_drive(n, GUEST, 1, &gas, 0.0);
    assert_eq!(throttle(), 0.0, "it is not in the car");
    assert!(host.coop_seat(n, 0, GUEST, 0.0));
    assert!(!host.coop_seat(n, 0, 0xFF00_0011, 0.0), "taken");
    assert!(!host.coop_seat(n, 7, GUEST, 0.0), "no such seat");
    host.coop_drive(n, GUEST, 2, &gas, 0.1);
    assert_eq!(throttle(), 1.0);
    // An older message, and the host's own mod, change nothing.
    host.coop_drive(n, GUEST, 1, &Controls::default(), 0.1);
    command(&host, Phase2dCommand::SetControls { token: token(1), controls: VehicleControls::default() });
    host_frame(&host, 0.2);
    assert_eq!(throttle(), 1.0);
    carry(&host, &guest, 0.2);
    assert_eq!(mine(&guest).seats, [Some(PLAYER_REF), None]);
    assert!(guest.coop_driving().is_some());
    // A passenger does not steer.
    assert!(host.coop_seat(n, 1, GUEST, 0.3));
    host_frame(&host, 0.3);
    host.coop_drive(n, GUEST, 3, &gas, 0.3);
    assert_eq!((throttle(), mine(&host).controls.handbrake), (0.0, true));
}

#[test]
fn a_driver_that_goes_silent_or_leaves_lets_go_of_the_wheel() {
    let (host, _) = session([0.0; 3]);
    let n = net(&host);
    let gas = Controls { throttle: 1.0, ..Controls::default() };
    host.coop_seat(n, 0, GUEST, 0.0);
    host.coop_drive(n, GUEST, 1, &gas, 0.0);
    host_frame(&host, DRIVER_SILENT + 0.1);
    assert_eq!((mine(&host).controls.throttle, mine(&host).controls.brake), (0.0, 1.0));
    host.coop_drive(n, GUEST, 2, &gas, 0.7);
    assert_eq!(mine(&host).controls.throttle, 1.0, "back again");
    // It left the game: the seat is free, for anybody.
    host.coop_host_frame(&BTreeMap::new(), 0.8);
    let car = mine(&host);
    assert_eq!((car.seats, car.controls.throttle, car.controls.handbrake), (vec![None, None], 0.0, true));
    // It is back, as another actor, and sits down again; its count starts anew.
    host.coop_host_frame(&BTreeMap::from([(1, 0xFF00_0020)]), 0.9);
    assert!(host.coop_seat(n, 0, 0xFF00_0020, 0.9));
    host.coop_drive(n, 0xFF00_0020, 1, &gas, 0.9);
    assert_eq!(mine(&host).controls.throttle, 1.0);
}

#[test]
fn getting_off_is_at_once_and_a_late_word_does_not_seat_again() {
    let (host, guest) = session([0.0; 3]);
    let n = net(&host);
    spawn(&guest, 5, [0.0; 3]);
    guest.lock().follow_host(0.0, 0.016);
    guest.lock().ask_seat(&owner(), token(5), 0);
    assert_eq!(guest.coop_requests(), [VehicleMsg::Seat { net: n, seat: 0 }]);
    host.coop_seat(n, 0, GUEST, 0.0);
    // Off again before the answer came.
    guest.lock().tell_leave(token(5));
    assert_eq!(guest.coop_requests(), [VehicleMsg::Leave { net: n }]);
    carry(&host, &guest, 0.1);
    assert_eq!(mine(&guest).seats, [None, None]);
    host.coop_leave(n, GUEST);
    carry(&host, &guest, 0.2);
    // The next ride counts.
    host.coop_seat(n, 1, GUEST, 0.3);
    carry(&host, &guest, 0.3);
    assert_eq!(mine(&guest).seats, [None, Some(PLAYER_REF)]);
}

#[test]
fn a_guest_put_off_by_the_host_stands_beside_the_car() {
    let (host, guest) = session([0.0; 3]);
    let n = net(&host);
    host.coop_seat(n, 0, GUEST, 0.0);
    carry(&host, &guest, 0.1);
    host.coop_leave(n, GUEST);
    carry(&host, &guest, 0.2);
    let st = guest.lock();
    assert_eq!(st.pending_dismount_actors.iter().map(|d| d.actor).collect::<Vec<_>>(), [PLAYER_REF]);
}

#[test]
fn the_others_ride_where_this_game_has_the_car() {
    let (host, guest) = session([100.0, 0.0, 0.0]);
    host.lock().vehicles.get_mut(&token(1)).unwrap().seats[0] = Some(PLAYER_REF);
    carry(&host, &guest, 0.1);
    assert_eq!(guest.coop_riders(), [(HOST, [84.0, 0.0, 16.0])]);
    assert!(host.coop_riders().is_empty(), "the host's own player is no other");
}

#[test]
fn reach_is_measured_from_the_car_and_a_rider_is_always_there() {
    let (host, _) = session([0.0; 3]);
    let n = net(&host);
    assert!(host.coop_at(n, GUEST, HERE, [42.0 + COOP_USE_REACH - 1.0, 0.0, 0.0]));
    assert!(!host.coop_at(n, GUEST, HERE, [42.0 + COOP_USE_REACH + 1.0, 0.0, 0.0]));
    assert!(!host.coop_at(n, GUEST, HERE + 1, [0.0; 3]), "another space");
    assert!(!host.coop_at(n + 1, GUEST, HERE, [0.0; 3]), "no such car");
    host.coop_seat(n, 1, GUEST, 0.0);
    assert!(host.coop_at(n, GUEST, HERE, [9_000.0, 0.0, 0.0]), "its place is told late");
}

#[test]
fn a_guests_own_car_is_put_aside_saved_and_given_back() {
    let guest = Phase2dBridge::new();
    define(&guest, spec());
    guest.restore_from_save(Some(CodemodVehiclesSection {
        version: 1,
        vehicles: vec![SavedCodemodVehicle { mod_id: "a-mod".into(), vehicle_key: "a-car".into(), pos: [7.0; 3], rot: [0.0, 0.0, 0.0, 1.0], trunk_items: vec![SavedVehicleTrunkItem { item: 0x1234, count: 3 }] }],
    }));
    define(&guest, spec());
    spawn(&guest, 5, [0.0; 3]);
    let sim = crate::codemods::m3b_tests::sim();
    let before = guest.build_save_section(&sim).unwrap().vehicles;
    let (host, _) = session([100.0, 0.0, 0.0]);
    guest.coop_role(CoopRole::Guest, HERE);
    carry(&host, &guest, 0.0);
    assert_eq!(mine(&guest).last_state.pos, [100.0, 0.0, 0.0]);
    let during = guest.build_save_section(&sim).unwrap().vehicles;
    assert_eq!((during.len(), during[0].pos, during[0].trunk_items.len()), (1, before[0].pos, 1));
    guest.coop_role(CoopRole::Off, HERE);
    let car = mine(&guest);
    assert_eq!((car.last_state.pos, car.restored_trunk_items.len(), car.is_local()), ([7.0; 3], 1, true));
}

#[test]
fn a_stand_in_no_mod_has_is_not_saved_and_goes_with_the_session() {
    let (_, guest) = session([100.0, 0.0, 0.0]);
    assert!(guest.build_save_section(&crate::codemods::m3b_tests::sim()).is_none());
    guest.coop_role(CoopRole::Off, HERE);
    assert!(guest.lock().vehicles.is_empty());
}

#[test]
fn a_car_the_host_takes_away_is_gone_here() {
    let (host, guest) = session([0.0; 3]);
    host.coop_seat(net(&host), 0, GUEST, 0.0);
    carry(&host, &guest, 0.0);
    guest.coop_hear_list(&[]);
    let st = guest.lock();
    assert!(st.vehicles.is_empty());
    assert_eq!(st.pending_dismount_actors.len(), 1, "its rider stands where it was");
}

#[test]
fn a_moving_car_is_followed_smoothly_and_not_carried_on_for_ever() {
    let (_, guest) = session([0.0; 3]);
    let speed = 1_200.0;
    let n = guest.lock().vehicles.values().next().unwrap().coop.net.unwrap();
    let mut last = 0.0;
    for f in 0..240 {
        let now = f as f32 / 60.0;
        // Told 20 times a second, and every fourth message is lost; none after 3 s.
        if f % 3 == 0 && f % 12 != 0 && now < 3.0 {
            let motion = Motion { net: n, at: 10 + f * 16, space: HERE, pos: [0.0, speed * now, 0.0], rot: [0.0, 0.0, 0.0, 1.0], linear_vel: [0.0, speed, 0.0], ..Motion::default() };
            guest.coop_hear_motion(motion, now);
        }
        guest.lock().follow_host(now, 1.0 / 60.0);
        let y = mine(&guest).last_state.pos[1];
        if (60..175).contains(&f) {
            assert!((y - speed * now).abs() < 25.0, "at {now}: {y}, the host has {}", speed * now);
            assert!((y - last - speed / 60.0).abs() < 8.0, "a step of {} at {now}", y - last);
        }
        last = y;
    }
    assert!(last < speed * (3.0 + CARRY_MAX) + 50.0, "it stops when nothing more is heard: {last}");
}

#[test]
fn an_older_place_does_not_move_a_car_back() {
    let (_, guest) = session([0.0; 3]);
    let n = guest.lock().vehicles.values().next().unwrap().coop.net.unwrap();
    let at = |at: u32, x: f32| Motion { net: n, at, space: HERE, pos: [x, 0.0, 0.0], rot: [0.0, 0.0, 0.0, 1.0], ..Motion::default() };
    guest.coop_hear_motion(at(100, 5_000.0), 0.1);
    guest.coop_hear_motion(at(90, 0.0), 0.2);
    guest.lock().follow_host(0.2, 0.016);
    assert_eq!(mine(&guest).last_state.pos[0], 5_000.0);
}

/// Through the systems: the host's car as a body of the guest's world, and its player seated.
#[test]
fn a_guest_sits_in_the_hosts_car_and_gets_off_beside_it() {
    use crate::codemods::m3b_tests::{discover, script_app};
    let tmp = tempfile::tempdir().unwrap();
    let mut app = script_app(discover(&fnv_install::EngineHome::new(tmp.path())), crate::script::ScriptState::over_no_plugins());
    let (host, guest) = session([100.0, 0.0, 50.0]);
    spawn(&guest, 5, [0.0; 3]);
    app.init_resource::<crate::furniture::PlayerSeat>()
        .init_resource::<Time>()
        .init_resource::<crate::phys::PhysState>()
        .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
        .insert_resource(guest.clone());
    let world = app.world_mut();
    let step = |world: &mut World| world.run_system_once(pre_physics_vehicles).unwrap();
    step(world);
    let phys_id = mine(&guest).phys_id;
    let body = world.resource::<crate::phys::PhysState>().world.vehicle_state(phys_id).unwrap();
    assert!((body.pos[0] - 100.0).abs() < 0.1, "{:?}", body.pos);
    command(&guest, Phase2dCommand::MountActor { token: token(5), seat_index: 1, actor: PLAYER_REF });
    step(world);
    assert_eq!(guest.coop_requests(), [VehicleMsg::Seat { net: net(&host), seat: 1 }]);
    assert!(!world.resource::<crate::furniture::PlayerSeat>().seated, "the host has not said so yet");
    host.coop_seat(net(&host), 1, GUEST, 0.0);
    carry(&host, &guest, 0.0);
    step(world);
    assert_eq!(world.resource::<crate::furniture::PlayerSeat>().hold, Some([116.0, 0.0, 66.0]));
    command(&guest, Phase2dCommand::DismountActor { token: token(5), actor: PLAYER_REF });
    step(world);
    assert_eq!(guest.coop_requests(), [VehicleMsg::Leave { net: net(&host) }]);
    assert_eq!(world.resource::<crate::furniture::PlayerSeat>().hold, None);
    assert!((world.resource::<crate::player::Player>().feet[0] - 196.0).abs() < 1.0);
}
