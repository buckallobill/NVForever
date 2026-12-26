//! Two tables, a host's and a guest's, with the messages carried by hand.

use super::*;
use crate::phys::cells::{PhysCell, Space};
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
    {
        let mut st = host.lock();
        let car = st.vehicles.get_mut(&token(1)).unwrap();
        car.spawned_in_phys = true;
        car.coop.space = Some(HERE);
    }
    host_frame(&host, 0.0);
    carry(&host, &guest, 0.0);
    (host, guest)
}

fn host_frame(host: &Phase2dBridge, now: f32) {
    host.coop_host_frame(&BTreeMap::from([(1, GUEST)]), now);
}

/// [`session`], with the guest's mod having a handle on the car.
fn session_with_mod(pos: [f32; 3]) -> (Phase2dBridge, Phase2dBridge) {
    let (host, guest) = session(pos);
    spawn(&guest, 5, [0.0; 3]);
    guest.lock().follow_host(0.0, 1.0 / 60.0);
    (host, guest)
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
    let (host, guest) = session_with_mod([0.0; 3]);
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
    let (host, guest) = session_with_mod([0.0; 3]);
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
        vehicles: vec![SavedCodemodVehicle { mod_id: "a-mod".into(), vehicle_key: "a-car".into(), pos: [7.0; 3], rot: [0.0, 0.0, 0.0, 1.0], trunk_items: vec![SavedVehicleTrunkItem { item: 0x1234, count: 3 }], space: Some(0x1234) }],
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
    assert_eq!((during[0].space, before[0].space), (Some(0x1234), Some(0x1234)));
    guest.coop_role(CoopRole::Off, HERE);
    let car = mine(&guest);
    assert_eq!((car.last_state.pos, car.restored_trunk_items.len(), car.is_local()), ([7.0; 3], 1, true));
    assert_eq!(car.coop.space, Some(0x1234));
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
    let (host, guest) = session_with_mod([0.0; 3]);
    host.coop_seat(net(&host), 0, GUEST, 0.0);
    carry(&host, &guest, 0.0);
    guest.coop_hear_list(&[]);
    assert!(guest.render_snapshot().is_empty(), "the mod's handle waits for another");
    assert_eq!(guest.lock().pending_dismount_actors.len(), 1, "its rider stands where it was");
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

#[test]
fn a_car_left_outside_is_not_where_its_owner_opened_the_lobby() {
    let host = Phase2dBridge::new();
    define(&host, spec());
    spawn(&host, 1, [0.0; 3]);
    let settle = |here, feet| host.lock().vehicles.get_mut(&token(1)).unwrap().settle_space(here, true, feet);
    settle(HERE, [0.0; 3]);
    // Indoors: a lobby is opened, and the car stays outside.
    settle(0x1234, [0.0; 3]);
    host.coop_role(CoopRole::Host, 0x1234);
    host_frame(&host, 0.0);
    assert_eq!(mine(&host).coop.space, Some(HERE));
    // Whatever it was thought to be in, the driver knows better.
    host.lock().vehicles.get_mut(&token(1)).unwrap().seats[0] = Some(PLAYER_REF);
    settle(0x5678, [0.0; 3]);
    assert_eq!(mine(&host).coop.space, Some(0x5678));
}

#[test]
fn a_car_is_held_where_its_ground_is_gone_and_a_flying_aircraft_is_not() {
    let (host, _) = session([0.0; 3]);
    let mut car = mine(&host);
    car.coop.space = Some(1);
    for role in [CoopRole::Off, CoopRole::Host] {
        assert!(!car.needs_hold(1, true, role));
        assert!(car.needs_hold(2, true, role), "the player went indoors");
        assert!(car.needs_hold(1, false, role), "its cell is not loaded");
    }
    assert!(!car.needs_hold(2, false, CoopRole::Guest), "a guest follows the host's");

    car.coop.space = None;
    assert!(!car.needs_hold(2, true, CoopRole::Off), "an older save, without co-op: as before");
    assert!(car.needs_hold(2, true, CoopRole::Host));

    car.coop.space = Some(1);
    car.spec.drive_kind = DriveKind::VtolAircraft;
    assert!(car.needs_hold(1, false, CoopRole::Off), "standing empty");
    car.seats[0] = Some(PLAYER_REF);
    assert!(!car.needs_hold(1, false, CoopRole::Off), "in flight");
    assert!(car.needs_hold(2, false, CoopRole::Off));
}

/// A single player's world, with the player at the origin.
fn alone(cars: &Phase2dBridge) -> World {
    let mut world = World::new();
    world.init_resource::<crate::furniture::PlayerSeat>();
    world.init_resource::<Time>();
    world.init_resource::<crate::phys::PhysState>();
    world.insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None });
    world.insert_resource(cars.clone());
    world
}

/// Half a second with these cells loaded: how far the car falls. There is no floor.
fn falls(world: &mut World, cars: &Phase2dBridge, space: Space, cells: &[PhysCell]) -> f32 {
    let mut phys = world.resource_mut::<crate::phys::PhysState>();
    (phys.space, phys.worldspace) = (space, HERE);
    phys.cells = cells.iter().map(|c| (*c, Default::default())).collect();
    world.run_system_once(pre_physics_vehicles).unwrap();
    let id = mine(cars).phys_id;
    let mut state = world.resource_mut::<crate::phys::PhysState>();
    let phys = &mut state.world;
    let from = phys.vehicle_state(id).unwrap().pos[2];
    for _ in 0..30 {
        phys.step();
    }
    from - phys.vehicle_state(id).unwrap().pos[2]
}

const ROOM: u32 = 0x1234;
const OUTSIDE: PhysCell = PhysCell::Exterior(0, 0);

#[test]
fn a_car_held_without_its_ground_goes_on_when_the_ground_is_back() {
    let cars = Phase2dBridge::new();
    define(&cars, spec());
    spawn(&cars, 1, [100.0, 100.0, 5_000.0]);
    let world = &mut alone(&cars);
    assert!(falls(world, &cars, Space::Exterior, &[OUTSIDE]) > 10.0, "free");
    assert_eq!(falls(world, &cars, Space::Interior(ROOM), &[PhysCell::Interior(ROOM)]), 0.0, "indoors");
    assert_eq!(falls(world, &cars, Space::Exterior, &[]), 0.0, "outside, the cell is still to come");
    assert!(falls(world, &cars, Space::Exterior, &[OUTSIDE]) > 10.0, "back");
    assert_eq!(falls(world, &cars, Space::Exterior, &[PhysCell::Exterior(3, 0)]), 0.0, "the player walked away");
    assert!(falls(world, &cars, Space::Exterior, &[OUTSIDE]) > 10.0, "and came back");
}

#[test]
fn a_car_left_outside_is_not_drawn_nor_entered_indoors() {
    let cars = Phase2dBridge::new();
    define(&cars, spec());
    spawn(&cars, 1, [100.0, 100.0, 50.0]);
    let world = &mut alone(&cars);
    falls(world, &cars, Space::Exterior, &[OUTSIDE]);
    // Asked for outside, and the player is indoors by the time it is done.
    command(&cars, Phase2dCommand::MountActor { token: token(1), seat_index: 0, actor: PLAYER_REF });
    falls(world, &cars, Space::Interior(ROOM), &[PhysCell::Interior(ROOM)]);
    assert!(!world.resource::<crate::furniture::PlayerSeat>().seated);
    assert!(cars.render_snapshot().is_empty() && cars.vehicles_snapshot().is_empty());
    assert!(cars.validate_mount(&owner(), token(1), 0, PLAYER_REF).is_err());
    assert!(cars.get_vehicle_state(&owner(), token(1)).is_ok(), "its mod still knows where it is");
    falls(world, &cars, Space::Exterior, &[OUTSIDE]);
    assert_eq!(cars.render_snapshot().len(), 1);
    assert!(cars.validate_mount(&owner(), token(1), 0, PLAYER_REF).is_ok());
}

#[test]
fn a_car_of_a_save_made_indoors_goes_on_once_the_player_is_outside() {
    let cars = Phase2dBridge::new();
    cars.lock().saved_vehicles.push(SavedCodemodVehicle {
        mod_id: owner().mod_id.to_string(),
        vehicle_key: "a-car".into(),
        pos: [100.0, 100.0, 5_000.0],
        rot: [0.0, 0.0, 0.0, 1.0],
        trunk_items: vec![],
        space: Some(HERE),
    });
    define(&cars, spec());
    spawn(&cars, 1, [0.0; 3]);
    let world = &mut alone(&cars);
    assert_eq!(falls(world, &cars, Space::Interior(ROOM), &[PhysCell::Interior(ROOM)]), 0.0, "loaded indoors");
    assert_eq!(mine(&cars).last_state.pos, [100.0, 100.0, 5_000.0]);
    assert!(falls(world, &cars, Space::Exterior, &[OUTSIDE]) > 10.0);
}

#[test]
fn a_car_of_an_older_save_is_found_where_the_player_comes_up_to_it() {
    let host = Phase2dBridge::new();
    host.restore_from_save(Some(CodemodVehiclesSection {
        version: 1,
        vehicles: vec![SavedCodemodVehicle { mod_id: "a-mod".into(), vehicle_key: "a-car".into(), pos: [5_000.0, 0.0, 0.0], rot: [0.0, 0.0, 0.0, 1.0], trunk_items: vec![], space: None }],
    }));
    define(&host, spec());
    spawn(&host, 1, [0.0; 3]);
    host.lock().vehicles.get_mut(&token(1)).unwrap().spawned_in_phys = true;
    host.coop_role(CoopRole::Host, 0x1234);
    host_frame(&host, 0.0);
    let settle = |here, feet| host.lock().vehicles.get_mut(&token(1)).unwrap().settle_space(here, true, feet);
    settle(0x1234, [0.0; 3]);
    assert!(host.coop_motions(1).is_empty(), "nobody is told a place in the wrong space");
    settle(HERE, [4_900.0, 0.0, 0.0]);
    assert_eq!(host.coop_motions(1)[0].space, HERE);
}

#[test]
fn ground_is_kept_only_under_what_guests_ride_in_the_hosts_space() {
    let (host, _) = session([0.0; 3]);
    host.lock().vehicles.get_mut(&token(1)).unwrap().seats[0] = Some(PLAYER_REF);
    assert!(host.lock().ridden_by_guests(HERE).is_empty(), "the player's own ground is loaded as ever");
    assert!(host.coop_seat(net(&host), 1, GUEST, 0.0));
    let car = mine(&host).phys_id;
    assert_eq!(host.lock().ridden_by_guests(HERE), [car]);
    assert!(host.lock().ridden_by_guests(0x1234).is_empty());
    host.coop_role(CoopRole::Off, HERE);
    assert!(host.lock().ridden_by_guests(HERE).is_empty());
}

#[test]
fn a_guest_sits_only_in_a_car_that_is_there_and_that_it_can_leave() {
    let (host, guest) = session([0.0; 3]);
    let n = net(&host);
    host.coop_seat(n, 0, GUEST, 0.0);
    carry(&host, &guest, 0.1);
    assert_eq!(mine(&guest).seats, [None, None], "no mod here could let it off");
    assert_eq!(guest.coop_requests(), [VehicleMsg::Leave { net: n }]);
    carry(&host, &guest, 0.2);
    assert!(guest.coop_requests().is_empty(), "said once");
    // With a mod's handle: from when the car's place is known.
    let (host, guest) = session_with_mod([0.0; 3]);
    guest.coop_role(CoopRole::Guest, 0x1234);
    guest.lock().follow_host(0.0, 0.016);
    host.coop_seat(net(&host), 0, GUEST, 0.0);
    carry(&host, &guest, 0.1);
    assert_eq!(mine(&guest).seats, [None, None]);
    guest.coop_role(CoopRole::Guest, HERE);
    guest.lock().follow_host(0.2, 0.016);
    assert_eq!(mine(&guest).seats, [Some(PLAYER_REF), None]);
}

#[test]
fn a_driver_in_another_space_is_released_without_using_the_old_exit() {
    let (host, guest) = session_with_mod([100.0, 0.0, 50.0]);
    let n = net(&host);
    assert!(host.coop_seat(n, 0, GUEST, 0.0));
    carry(&host, &guest, 0.1);
    let mut world = alone(&guest);
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(world.resource::<crate::furniture::PlayerSeat>().seated);
    guest.coop_role(CoopRole::Guest, ROOM);
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert_eq!(world.resource::<crate::furniture::PlayerSeat>().hold, None);
    assert_eq!(world.resource::<crate::player::Player>().feet, [0.0; 3]);
    assert!(guest.coop_driving().is_none());
    assert!(!host.coop_at(n, GUEST, ROOM, [0.0; 3]));
    assert_eq!(guest.coop_requests(), [VehicleMsg::Leave { net: n }]);
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(guest.coop_requests().is_empty());
}

#[test]
fn a_mod_that_asks_every_frame_asks_the_host_twice_a_second() {
    let (_, guest) = session_with_mod([0.0; 3]);
    for f in 0..60 {
        let mut st = guest.lock();
        st.follow_host(f as f32 / 60.0, 1.0 / 60.0);
        st.ask_seat(&owner(), token(5), 0);
    }
    assert_eq!(guest.coop_requests().len(), 2);
}

#[test]
fn a_guest_whose_stream_starts_again_steers_from_a_new_count() {
    let (host, _) = session([0.0; 3]);
    let n = net(&host);
    host.coop_seat(n, 0, GUEST, 0.0);
    host.coop_drive(n, GUEST, 500, &Controls::default(), 0.0);
    host.coop_guest_restarted(GUEST);
    host.coop_drive(n, GUEST, 1, &Controls { throttle: 1.0, ..Controls::default() }, 0.1);
    assert_eq!(mine(&host).controls.throttle, 1.0);
}

#[test]
fn a_host_cannot_tell_of_vehicles_without_end_nor_have_one_tried_for_ever() {
    let (host, guest) = session([0.0; 3]);
    let known = host.coop_records().remove(0);
    for net in 1_000..1_000 + 2 * VEHICLES_MAX as u32 {
        guest.coop_hear_record(CoopRecord { net, ..known.clone() });
    }
    assert_eq!(guest.lock().coop.remotes.len(), VEHICLES_MAX);
    guest.coop_hear_list(&[known.net]);
    // The physics refuses its body.
    let made = mine(&guest).token;
    guest.lock().coop.not_made(known.net);
    guest.lock().retire_vehicle(made);
    guest.coop_hear_record(known);
    assert!(guest.lock().vehicles.is_empty());
}

#[test]
fn a_failed_guest_model_stays_gone_and_the_private_vehicle_survives() {
    let (host, guest) = session([100.0; 3]);
    guest.report_load_failed(mine(&guest).token);
    carry(&host, &guest, 0.1);
    assert!(guest.render_snapshot().is_empty());
    assert!(guest.lock().finished_handles.is_empty());

    let (host, guest) = session_with_mod([100.0; 3]);
    guest.report_load_failed(token(5));
    carry(&host, &guest, 0.1);
    assert!(guest.render_snapshot().is_empty());
    let sim = crate::codemods::m3b_tests::sim();
    assert_eq!(guest.build_save_section(&sim).unwrap().vehicles[0].pos, [0.0; 3]);
    guest.coop_role(CoopRole::Off, HERE);
    assert_eq!(mine(&guest).token, token(5));
}

#[test]
fn a_trunk_put_aside_keeps_its_number() {
    let guest = Phase2dBridge::new();
    define(&guest, spec());
    spawn(&guest, 5, [0.0; 3]);
    let base = mine(&guest).trunk_base.unwrap();
    guest.coop_role(CoopRole::Guest, HERE);
    let mut st = guest.lock();
    st.next_trunk_offset = base - CODEMOD_VEHICLE_TRUNK_FORM_BASE;
    assert_ne!(st.alloc_trunk_id(), base);
}

/// Through the systems: the host's car as a body of the guest's world, and its player seated.
#[test]
fn a_guest_sits_in_the_hosts_car_and_gets_off_beside_it() {
    let (host, guest) = session([100.0, 0.0, 50.0]);
    spawn(&guest, 5, [0.0; 3]);
    let world = &mut World::new();
    world.init_resource::<crate::furniture::PlayerSeat>();
    world.init_resource::<Time>();
    world.init_resource::<crate::phys::PhysState>();
    world.insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None });
    world.insert_resource(guest.clone());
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
