use super::*;
use crate::{furniture::PlayerSeat, phys::PhysState, player::Player};
use fnv_codemod::phase2d::{ActorAnchor, AttachmentPatch, AttachmentSpec};

fn token(raw: u64) -> HandleToken {
    HandleToken::new(raw).unwrap()
}

fn setup() -> (World, Phase2dBridge, OwnerScope) {
    setup_with(ActorAnchor::Rig(token(1), Some("joint".into())))
}

fn setup_with(anchor: ActorAnchor) -> (World, Phase2dBridge, OwnerScope) {
    let mut world = World::new();
    let bridge = Phase2dBridge::new();
    let own = owner("anchor-test");
    world.insert_resource(bridge.clone());
    if let ActorAnchor::Vehicle(id, _) = anchor {
        define(&bridge, &own, false);
        spawn(&bridge, &own, id.get());
    }
    world.init_resource::<Time>();
    world.init_resource::<PlayerSeat>();
    world.insert_resource(Player {
        feet: [0., 0., 2.],
        heading: 0.,
        pitch: 0.,
        eye_height: 50.,
        body_eye: None,
        body_view: None,
        placed: None,
    });
    let mut phys = PhysState::default();
    phys.player = Some(
        phys.world
            .add_character(0, Default::default(), [0., 0., 2.]),
    );
    world.insert_resource(phys);
    let spec = AttachmentSpec {
        actor: PLAYER_REF,
        anchor,
        options: AttachmentPatch {
            local_offset: Some([10., 0., 20.]),
            ..Default::default()
        },
        carry_velocity: true,
        gunner: false,
        yaw_limit: 0.,
        pitch_limit: 1.,
        pose: None,
        fall_speed: None,
    };
    bridge.apply_actions(&[Phase2dAction::Command {
        owner: own.clone(),
        command: Phase2dCommand::AttachActor {
            token: token(2),
            spec,
        },
    }]);
    (world, bridge, own)
}

fn sample(world: &mut World, b: &Phase2dBridge, own: &OwnerScope, pos: [f32; 3], rot: Quat) {
    b.sample_attachment_rig(own, token(1), (rot * Vec3::Z).z < 0., |bone| {
        assert_eq!(bone, Some("joint"));
        Some((pos, rot.to_array()))
    });
    world.run_system_once(attachments::follow).unwrap();
}

#[test]
fn ride_menu_attached_rider_gets_only_live_world_steps() {
    use crate::codemod_p2b::{
        DynamicInputRegistry, Phase2bBridge, Phase2bEvent, Phase2bEventQueue,
        Phase2bHook, sync_phase2b_inputs_and_events,
    };
    use crate::{PlayState, coop_hold::CoopHold};
    let (mut world, b, own) = setup();
    world.init_resource::<NextState<PlayState>>();
    world.init_resource::<Messages<crate::OpenContainer>>();
    world.init_resource::<Phase2bBridge>();
    world.init_resource::<DynamicInputRegistry>();
    world.init_resource::<Phase2bEventQueue>();
    world.resource_mut::<Phase2bEventQueue>().subscribe("horse", Phase2bHook::MovementTick);
    world.insert_resource(State::new(PlayState::Playing));
    sample(&mut world, &b, &own, [0., 0., 2.], Quat::IDENTITY);
    for (state, other_in_menu, steps, expected) in [
        (PlayState::Menu, false, 2, 2),
        (PlayState::Dialogue, false, 1, 1),
        (PlayState::Menu, false, 0, 0),
        (PlayState::Menu, true, 1, 0),
        (PlayState::Loading, false, 1, 0),
        (PlayState::Playing, true, 1, 1),
    ] {
        world.insert_resource(State::new(state));
        world.insert_resource(CoopHold::of(&[other_in_menu], state != PlayState::Playing));
        world.run_system_once(sync_phase2b_inputs_and_events).unwrap();
        for _ in 0..steps {
            world.resource_mut::<PhysState>().world.step();
        }
        world.run_system_once(post_physics_vehicles).unwrap();
        let events = world.resource_mut::<Phase2bEventQueue>().drain();
        assert_eq!(events.len(), expected, "{state:?}");
        assert!(events.iter().all(|ev| matches!(ev,
            Phase2bEvent::MovementTick { actor, .. } if *actor == FormId::PLAYER_REF)));
    }
}

#[test]
fn car_attachment_keeps_its_vehicle_slot_and_has_no_rig_binding() {
    let (mut world, b, _) = setup_with(ActorAnchor::Vehicle(token(3), 0));
    world.run_system_once(attachments::follow).unwrap();
    assert!(b.rig_seat(PLAYER_REF).is_none());
    assert_eq!(b.player_seat_info(), Some((token(3), 0)));
    assert_eq!(world.resource::<Player>().feet, [110., 200., 70.]);
}

#[test]
fn horse_saddle_uses_joint_units_and_the_declared_local_copy_only() {
    let (mut world, b, own) = setup();
    let turn = Quat::from_rotation_z(std::f32::consts::PI).to_array();
    b.apply_actions(&[Phase2dAction::Command {
        owner: own.clone(),
        command: Phase2dCommand::UpdateAttachment {
            token: token(2),
            patch: AttachmentPatch {
                actor_offset: Some([1., 2., 3.]), local_rot: Some(turn), ..default()
            },
        },
    }]);
    assert!(b.rig_seat(PLAYER_REF).is_none());
    sample(&mut world, &b, &own, [4200., 0., 10.], Quat::from_rotation_x(0.2));
    let (_, _, socket, _) = b.rig_seat(PLAYER_REF).unwrap();
    assert_eq!(socket.bone.as_deref(), Some("joint"));
    assert_eq!(socket.offset, [1., 2., 3.]);
    assert_eq!(socket.turn, turn);
    let guest = Phase2dBridge::new();
    guest.set_coop_guest_mode(true);
    let declare = |id, offset| guest.apply_actions(&[Phase2dAction::Command {
        owner: own.clone(), command: Phase2dCommand::Rider { token: token(id), actor: 71, offset },
    }]);
    declare(9, Some([0.; 3]));
    assert_eq!(guest.replica_rig(71, &socket.owner), Some((own.clone(), token(9))));
    assert!(guest.replica_rig(71, "another").is_none());
    assert!(guest.replica_rig(72, &socket.owner).is_none());
    declare(10, Some([0.; 3]));
    assert!(guest.replica_rig(71, &socket.owner).is_none());
    declare(9, None);
    assert_eq!(guest.replica_rig(71, &socket.owner), Some((own.clone(), token(10))));
    declare(10, None);
    assert!(guest.replica_rig(71, &socket.owner).is_none());
    assert!(!guest.attachments_active());
}

#[test]
fn rotating_rig_locks_capsule_at_both_render_rates() {
    for hz in [30, 120] {
        let (mut world, b, own) = setup();
        for i in 0..=hz {
            let t = i as f32 / hz as f32;
            world
                .resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f32(1. / hz as f32));
            let angle = t * 60_f32.to_radians();
            let x = t * 8. * 70.;
            sample(
                &mut world,
                &b,
                &own,
                [x, 0., 0.],
                Quat::from_rotation_z(angle),
            );
            let expected = Vec3::new(x + 10. * angle.cos(), 10. * angle.sin(), 20.);
            let actual = world.resource::<PhysState>().player.as_ref().unwrap().feet;
            assert!(Vec3::from_array(actual).distance(expected) < 0.01);
            assert_eq!(world.resource::<PlayerSeat>().hold, Some(actual));
            assert_eq!(world.resource::<Player>().feet, actual);
        }
        assert_eq!(b.take_attachment_events(&own).len(), 1);
    }
}

#[test]
fn mirrored_dry_exit_after_handle_release_preserves_character_filter() {
    let (mut world, b, own) = setup();
    let mut p = world.resource_mut::<PhysState>();
    let filter = p.player.as_ref().unwrap().ignore_layers;
    let gravity = p
        .player
        .as_ref()
        .unwrap()
        .modifiers
        .effective_gravity_scale();
    assert!(p.world.add_static_trimesh(
        501,
        &[
            [-300., -300., 0.],
            [300., -300., 0.],
            [300., 300., 0.],
            [-300., 300., 0.]
        ],
        &[[0, 1, 2], [0, 2, 3]]
    ));
    p.world
        .set_water(fnv_phys::WaterArea::Exterior(-1, 0), Some(40.));
    p.world.update_queries();
    sample(&mut world, &b, &own, [0., 100., 10.], Quat::IDENTITY);
    b.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
        owner: own.clone(),
        released: vec![(
            token(2),
            fnv_codemod::owned_handles::OwnedResource::new(
                fnv_codemod::owned_handles::HandleKind::Attachment,
                0,
            ),
        )],
    })]);
    world.run_system_once(attachments::follow).unwrap();
    assert!(world.resource::<PlayerSeat>().hold.is_none());
    assert!(!world.resource::<PlayerSeat>().attached);
    let ch = world.resource::<PhysState>().player.as_ref().unwrap();
    assert_eq!(ch.ignore_layers, filter);
    assert_eq!(ch.modifiers.effective_gravity_scale(), gravity);
    assert!(ch.grounded && ch.feet[0] > 0. && ch.feet[2] < 10.);
    let events = b.take_attachment_events(&own);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].reason, "released");
    assert_eq!(events[1].position, ch.feet);
}

#[test]
fn missing_rig_flip_and_retirement_release_the_seat() {
    for reason in ["anchor-gone", "flip", "unload"] {
        let (mut world, b, own) = setup();
        sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
        if reason == "unload" {
            b.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
                owner: own.clone(),
                reason: fnv_codemod::RetireReason::Unload,
                targets: vec![],
                released: vec![],
            })]);
        }
        if reason == "flip" {
            sample(
                &mut world,
                &b,
                &own,
                [0.; 3],
                Quat::from_rotation_x(std::f32::consts::PI),
            );
        } else {
            world.run_system_once(attachments::follow).unwrap();
        }
        assert!(!b.attachments_active());
        assert!(!b.is_actor_seated(PLAYER_REF));
        assert!(world.resource::<PlayerSeat>().hold.is_none());
        assert!(!world.resource::<PlayerSeat>().attached);
        if reason != "unload" {
            assert_eq!(
                b.take_attachment_events(&own).last().unwrap().reason,
                reason
            );
        }
        assert_eq!(b.drain_finished_handles(), vec![(own, token(2))]);
    }
}

#[test]
fn foreign_patch_is_ignored_and_actor_override_wins() {
    let (mut world, b, own) = setup();
    let patch = |owner, offset| Phase2dAction::Command {
        owner,
        command: Phase2dCommand::UpdateAttachment {
            token: token(2),
            patch: AttachmentPatch {
                actor_offset: Some(offset),
                ..Default::default()
            },
        },
    };
    b.apply_actions(&[
        patch(own.clone(), [1., 2., 3.]),
        patch(owner("foreign"), [99.; 3]),
    ]);
    sample(&mut world, &b, &own, [1., 1., 1.], Quat::IDENTITY);
    assert_eq!(world.resource::<Player>().feet, [2., 3., 4.]);
    b.set_coop_guest_mode(true);
    assert!(!b.attachment_authority());
}

#[test]
fn obstructed_or_missing_support_uses_the_walkable_side() {
    for wall in [true, false] {
        let (mut world, b, own) = setup();
        let mut p = world.resource_mut::<PhysState>();
        let left = if wall { -300. } else { 20. };
        // A rising ramp, with either a wall through the requested exit or a cliff.
        assert!(p.world.add_static_trimesh(
            502,
            &[
                [left, -300., 0.],
                [300., -300., 0.],
                [300., 300., 40.],
                [left, 300., 40.]
            ],
            &[[0, 1, 2], [0, 2, 3]]
        ));
        if wall {
            assert!(p.world.add_static_trimesh(
                503,
                &[
                    [-90., -100., 0.],
                    [-90., 100., 0.],
                    [-90., 100., 250.],
                    [-90., -100., 250.]
                ],
                &[[0, 1, 2], [0, 2, 3]]
            ));
        }
        p.world.update_queries();
        sample(&mut world, &b, &own, [0., 0., 30.], Quat::IDENTITY);
        b.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::DetachActor {
                token: token(2),
                exit: AttachmentExit {
                    exit_offset: None,
                    safe_drop: true,
                    impulse: None,
                },
            },
        }]);
        world.run_system_once(attachments::follow).unwrap();
        let ch = world.resource::<PhysState>().player.as_ref().unwrap();
        assert!(ch.grounded && ch.feet[0] > 0. && (19.0..45.0).contains(&ch.feet[2]));
        assert_eq!(ch.get_velocity(), [0.; 3]);
    }
}

#[test]
fn vehicle_attachment_reserves_and_releases_the_legacy_slot() {
    let (mut world, b, own) = setup_with(ActorAnchor::Vehicle(token(3), 0));
    world.run_system_once(attachments::follow).unwrap();
    assert_eq!(b.player_seat_info(), Some((token(3), 0)));
    assert_eq!(world.resource::<Player>().feet, [110., 200., 70.]);
    assert!(b.validate_mount(&own, token(3), 0, 55).is_err());
    b.apply_actions(&[Phase2dAction::Command {
        owner: own.clone(),
        command: Phase2dCommand::DetachActor {
            token: token(2),
            exit: AttachmentExit {
                exit_offset: None,
                safe_drop: false,
                impulse: None,
            },
        },
    }]);
    world.run_system_once(attachments::follow).unwrap();
    assert!(b.player_seat_info().is_none());
    assert_eq!(world.resource::<Player>().feet, [2., 200., 78.]);
    assert!(b.validate_mount(&own, token(3), 0, 55).is_ok());
}

#[test]
fn moving_reference_detaches_on_deletion() {
    let mut sim = crate::codemods::m3b_tests::sim();
    sim.forms.upsert_runtime_base(BaseForm {
        id: FormId(0x1235),
        sig: *b"CONT",
        edid: None,
        name: None,
        script: None,
        prompt: None,
        voice_filter: false,
        data: BaseData::Container(fnv_sim::forms::Container {
            respawns: false,
            entries: vec![],
        }),
    });
    let id = sim
        .world
        .place(FormId(0x1235), None, [0.; 3], [0.; 3], 1)
        .unwrap();
    let (mut world, b, own) = setup_with(ActorAnchor::Reference(id.0));
    world.insert_resource(sim);
    world.run_system_once(attachments::follow).unwrap();
    world
        .resource_mut::<crate::sim::SimState>()
        .world
        .get(id)
        .unwrap()
        .pos = [40., 0., 0.];
    world.run_system_once(attachments::follow).unwrap();
    assert_eq!(world.resource::<Player>().feet, [50., 0., 20.]);
    world
        .resource_mut::<crate::sim::SimState>()
        .world
        .set_deleted(id, true)
        .unwrap();
    world.run_system_once(attachments::follow).unwrap();
    assert_eq!(
        b.take_attachment_events(&own).last().unwrap().reason,
        "anchor-gone"
    );
}

#[test]
fn a_dead_rider_is_released_without_a_dismount_teleport() {
    use crate::script::ScriptState;
    let (mut world, b, own) = setup();
    world.insert_resource(ScriptState::over_no_plugins());
    sample(&mut world, &b, &own, [50., 0., 0.], Quat::IDENTITY);
    let at = world.resource::<Player>().feet;
    assert!(world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.kill(FormId::PLAYER_REF, None));
    sample(&mut world, &b, &own, [90., 0., 0.], Quat::IDENTITY);
    assert_eq!(world.resource::<Player>().feet, at);
    assert!(!world.resource::<PlayerSeat>().attached);
    assert!(b.rig_seat(PLAYER_REF).is_none());
    assert_eq!(b.take_attachment_events(&own).last().unwrap().reason, "dead");
}

#[test]
fn ragdoll_exit_inherits_motion_once() {
    use crate::script::ScriptState;
    let (mut world, b, own) = setup();
    world.insert_resource(ScriptState::over_no_plugins());
    sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
    world
        .resource_mut::<Time>()
        .advance_by(std::time::Duration::from_millis(100));
    sample(&mut world, &b, &own, [50., 0., 0.], Quat::IDENTITY);
    b.apply_actions(&[Phase2dAction::Command {
        owner: own,
        command: Phase2dCommand::DetachActor {
            token: token(2),
            exit: AttachmentExit {
                exit_offset: None,
                safe_drop: true,
                impulse: Some([0., 0., 80.]),
            },
        },
    }]);
    world.run_system_once(attachments::follow).unwrap();
    assert!(!world.resource::<PlayerSeat>().attached);
    let mut script = world.resource_mut::<ScriptState>();
    let game = &mut script.rt.as_mut().unwrap().game;
    assert_eq!(game.take_shove(FormId::PLAYER_REF), Some([500., 0., 80.]));
    assert_eq!(game.take_shove(FormId::PLAYER_REF), None);
}

#[test]
fn camera_lag_never_moves_the_body() {
    let (mut world, b, own) = setup();
    b.apply_actions(&[Phase2dAction::Command {
        owner: own.clone(),
        command: Phase2dCommand::UpdateAttachment {
            token: token(2),
            patch: AttachmentPatch {
                camera_smoothing: Some(0.2),
                ..Default::default()
            },
        },
    }]);
    sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
    sample(&mut world, &b, &own, [100., 0., 0.], Quat::IDENTITY);
    let x = b.camera_pivot([110., 0., 70.], 1. / 60.)[0];
    assert!(x > 10. && x < 110.);
    assert_eq!(world.resource::<Player>().feet, [110., 0., 20.]);
}

#[test]
fn summoned_rig_rider_stops_publishing_before_the_next_follow() {
    let (mut world, b, own) = setup();
    sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
    b.summon_rider([70, 71], [200., 0., 0.]);
    assert_eq!(b.attachment_poses().len(), 1);
    b.summon_rider([70, PLAYER_REF], [200., 0., 0.]);
    assert!(b.attachment_poses().is_empty());
    assert!(!b.is_actor_seated(PLAYER_REF));
}

/// Fast travel, MoveTo and coc: the player stays where the travel put them, also when the
/// furniture code took the seat's mark first and the mount is unloaded with its cells.
#[test]
fn a_travel_ends_the_seat_and_leaves_the_player_where_it_put_them() {
    let to = |x: f32| crate::Travel { world: None, interior: None, feet: [x, 0., 2.], heading_deg: 0., pitch_deg: None };
    let vehicle = ActorAnchor::Vehicle(token(3), 0);
    for anchor in [ActorAnchor::Rig(token(1), Some("joint".into())), vehicle] {
        let on_rig = matches!(anchor, ActorAnchor::Rig(..));
        let (mut world, b, own) = setup_with(anchor);
        if on_rig {
            sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
        } else {
            world.run_system_once(attachments::follow).unwrap();
        }
        assert!(b.is_actor_seated(PLAYER_REF));
        assert!(!b.player_travels(&to(120.)), "put down at the seat: still in it");
        assert!(b.player_travels(&to(9000.)));
        let feet = to(9000.).feet;
        world.resource_scope(|world, mut phys: Mut<PhysState>| {
            place_dismounted_player(&mut phys, &mut world.resource_mut::<Player>(), feet);
        });
        let mut seat = world.resource_mut::<PlayerSeat>();
        seat.travelled();
        seat.moved_away = false;
        world.run_system_once(attachments::follow).unwrap();
        assert_eq!(world.resource::<Player>().feet, feet);
        assert_eq!(world.resource::<PhysState>().player.as_ref().unwrap().feet, feet);
        let seat = world.resource::<PlayerSeat>();
        assert!(seat.hold.is_none() && !seat.seated && !seat.attached);
        assert!(!b.is_actor_seated(PLAYER_REF));
        let events = b.take_attachment_events(&own);
        let last = events.last().unwrap();
        assert_eq!((last.attached, last.reason, last.position), (false, "travel", feet));
    }
}

#[test]
fn loaded_scene_ends_the_actual_car_slot_and_pose_for_either_occupant() {
    let b = Phase2dBridge::new();
    let own = owner("sample");
    define(&b, &own, false);
    let car = spawn(&b, &own, 1);
    b.lock().coop_guest_mode = true;
    b.lock().vehicles.get_mut(&car).unwrap().seats = vec![None; 2];
    // Inside the save restoration radius, but clearly off the car.
    let to = crate::Travel { world: Some(1), interior: None, feet: [300., 200., 50.], heading_deg: 0., pitch_deg: None };
    for taken in [[Some(PLAYER_REF), None], [None, Some(PLAYER_REF)]] {
        b.sync_remote_seats(car, &taken);
        let mut seat = PlayerSeat { hold: Some([100., 200., 50.]), seated: true, leave: true, ..Default::default() };
        crate::phys::release_travel_seat(&mut seat, Some(&b), &to);
        assert!(!b.is_actor_seated(PLAYER_REF));
        assert!(seat.hold.is_none() && seat.moved_away && !seat.seated && !seat.leave);
        assert_eq!(b.take_guest_placement(), Some((to.feet, true)));
        assert_eq!(b.take_guest_travel(), None);
    }
}

/// A guest's seat is the host's to end: the travel is kept for it, from any seat, but not a trip
/// with the vehicle or one that ends at it.
#[test]
fn a_guests_own_travel_is_kept_for_the_host() {
    let to = |x: f32| crate::Travel { world: None, interior: None, feet: [x, 200., 50.], heading_deg: 0., pitch_deg: None };
    let b = Phase2dBridge::new();
    let own = owner("sample");
    define(&b, &own, false);
    let car = spawn(&b, &own, 1);
    b.sync_remote_seats(car, &[Some(PLAYER_REF)]);
    assert!(b.player_travels(&to(9000.)));
    assert_eq!(b.take_guest_travel(), None, "not a guest");

    b.lock().coop_guest_mode = true;
    b.lock().vehicles.get_mut(&car).unwrap().seats = vec![None; 2];
    for (seat, taken) in [[Some(PLAYER_REF), None], [None, Some(PLAYER_REF)]].into_iter().enumerate() {
        b.sync_remote_seats(car, &taken);
        assert!(!b.player_travels(&to(120.)));
        assert_eq!(b.take_guest_travel(), None, "seat {seat}: put down at the car");
        b.lock().doors.follow_for_test(to(5000.));
        b.player_travels(&to(5000.));
        assert_eq!(b.take_guest_travel(), None, "seat {seat}: with the car through a door");
        b.player_travels(&to(5000.));
        assert_eq!(b.take_guest_travel(), Some(to(5000.).feet), "seat {seat}: the same trip again is their own");
        b.sync_remote_seats(car, &taken);
        assert!(b.player_travels(&to(9000.)));
        assert_eq!(b.take_guest_travel(), Some(to(9000.).feet), "seat {seat}");
        assert_eq!(b.take_guest_travel(), None, "told once");
    }
}

/// The mount's rig released before the travel, or the mod getting the player off after it:
/// neither puts them back.
#[test]
fn a_travel_outlasts_a_released_rig_and_a_mods_own_dismount() {
    for released_first in [true, false] {
        let (mut world, b, own) = setup();
        sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
        let to = crate::Travel { world: None, interior: None, feet: [9000., 0., 2.], heading_deg: 0., pitch_deg: None };
        if released_first {
            b.lock().attachments.release(token(1));
        }
        assert!(b.player_travels(&to));
        if !released_first {
            b.apply_actions(&[Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DetachActor {
                    token: token(2),
                    exit: AttachmentExit { exit_offset: None, safe_drop: false, impulse: None },
                },
            }]);
        }
        world.resource_scope(|world, mut phys: Mut<PhysState>| {
            place_dismounted_player(&mut phys, &mut world.resource_mut::<Player>(), to.feet);
        });
        world.run_system_once(attachments::follow).unwrap();
        assert_eq!(world.resource::<Player>().feet, to.feet, "released first: {released_first}");
        let seat = world.resource::<PlayerSeat>();
        assert!(seat.hold.is_none() && !seat.attached);
        assert_eq!(b.take_attachment_events(&own).last().unwrap().reason, "travel");
    }
}

/// The mod hears "travel" with the travel, once, and can seat the player again at once.
#[test]
fn a_travel_is_told_at_once_and_the_player_can_be_seated_again() {
    let (mut world, b, own) = setup();
    sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
    b.take_attachment_events(&own);
    let to = crate::Travel { world: None, interior: None, feet: [9000., 0., 2.], heading_deg: 0., pitch_deg: None };
    assert!(b.player_travels(&to));
    let events = b.take_attachment_events(&own);
    assert_eq!(events.len(), 1);
    assert_eq!((events[0].attached, events[0].reason, events[0].position), (false, "travel", to.feet));
    assert!(!b.is_actor_seated(PLAYER_REF));
    world.resource_mut::<PlayerSeat>().travelled();
    world.resource_mut::<PlayerSeat>().moved_away = false;
    b.apply_actions(&[Phase2dAction::Command {
        owner: own.clone(),
        command: Phase2dCommand::AttachActor {
            token: token(4),
            spec: AttachmentSpec {
                actor: PLAYER_REF,
                anchor: ActorAnchor::Rig(token(1), Some("joint".into())),
                options: AttachmentPatch::default(),
                carry_velocity: true,
                gunner: false,
                yaw_limit: 0.,
                pitch_limit: 1.,
                pose: None,
                fall_speed: None,
            },
        },
    }]);
    sample(&mut world, &b, &own, [9000., 0., 20.], Quat::IDENTITY);
    let events = b.take_attachment_events(&own);
    assert_eq!(events.iter().map(|e| (e.attached, e.reason)).collect::<Vec<_>>(), [(true, "attached")]);
    assert_eq!(world.resource::<PlayerSeat>().hold, Some([9000., 0., 20.]));
}

/// A crossing without a loading screen marks the seat only: that ends it too, over a rig
/// released before.
#[test]
fn a_seat_marked_as_left_ends_as_a_travel_over_a_released_rig() {
    let (mut world, b, own) = setup();
    sample(&mut world, &b, &own, [0.; 3], Quat::IDENTITY);
    b.lock().attachments.release(token(1));
    world.resource_mut::<PlayerSeat>().travelled();
    world.resource_mut::<Player>().feet = [9000., 0., 2.];
    world.run_system_once(attachments::follow).unwrap();
    assert_eq!(world.resource::<Player>().feet, [9000., 0., 2.]);
    let events = b.take_attachment_events(&own);
    assert_eq!((events[1].reason, events[1].position), ("travel", [9000., 0., 2.]));
}

/// A horse taken through the Freeside North gate was sent back. The mod
/// seats the rider on the rig, and the seat kept pulling them to the horse, still at the
/// place left.
#[test]
fn riders_on_a_rig_wait_at_the_arrival_while_a_gate_trip_is_under_way() {
    use bevy::ecs::message::Messages;
    const OLD: [f32; 3] = [-9750.0, 111792.0, 4346.0];
    const ARRIVAL: [f32; 3] = [8288.0, 6896.0, 1019.41];
    const LANDED: [f32; 3] = [8250.0, 6850.0, 1020.0];
    const NEW: [f32; 3] = [8240.0, 6840.0, 1000.0];
    const FRIEND: u32 = 0x30;
    let (mut world, b, own) = setup();
    let mut friend = crate::sim::placed_ref(FRIEND);
    friend.sig = *b"ACHR";
    world.insert_resource(crate::sim::SimState::over_placed([friend]));
    world.insert_resource(State::new(crate::PlayState::Playing));
    world.init_resource::<NextState<crate::PlayState>>();
    world.init_resource::<Messages<crate::OpenContainer>>();
    // The passenger behind.
    b.apply_actions(&[Phase2dAction::Command {
        owner: own.clone(),
        command: Phase2dCommand::AttachActor {
            token: token(3),
            spec: AttachmentSpec {
                actor: FRIEND,
                anchor: ActorAnchor::Rig(token(1), Some("joint".into())),
                options: AttachmentPatch {
                    local_offset: Some([0.0, -58.0, 20.0]),
                    ..Default::default()
                },
                carry_velocity: true,
                gunner: false,
                yaw_limit: 0.0,
                pitch_limit: 1.0,
                pose: None,
                fall_speed: None,
            },
        },
    }]);
    sample(&mut world, &b, &own, OLD, Quat::IDENTITY);
    let at = |base: [f32; 3], off: [f32; 3]| [base[0] + off[0], base[1] + off[1], base[2] + off[2]];
    let friend_pos = |world: &World| world.resource::<crate::sim::SimState>().world.peek(FormId(FRIEND)).unwrap().pos;
    assert_eq!(world.resource::<Player>().feet, at(OLD, [10.0, 0.0, 20.0]));
    assert_eq!(friend_pos(&world), at(OLD, [0.0, -58.0, 20.0]));

    // The gate's travel: the player is put at the arrival, the horse not yet.
    b.lock().doors.depart_for_test(
        token(1),
        crate::Travel {
            world: Some(0x0012_D94D),
            interior: None,
            feet: ARRIVAL,
            heading_deg: -139.3,
            pitch_deg: None,
        },
    );
    {
        let mut phys = world.resource_mut::<PhysState>();
        let phys = &mut *phys;
        phys.world.place_character(phys.player.as_mut().unwrap(), ARRIVAL);
    }
    world.resource_mut::<PlayerSeat>().travelled();
    world.resource_mut::<crate::sim::SimState>().world.get(FormId(FRIEND)).unwrap().pos = [1.0, 2.0, 3.0];
    // With the old pose read again, then with no pose at all.
    for read in [true, false, true] {
        if read {
            sample(&mut world, &b, &own, OLD, Quat::IDENTITY);
        } else {
            world.run_system_once(attachments::follow).unwrap();
        }
        world.run_system_once(post_physics_vehicles).unwrap();
        assert_eq!(world.resource::<Player>().feet, ARRIVAL);
        assert_eq!(world.resource::<PlayerSeat>().hold, Some(ARRIVAL));
        assert!(b.is_actor_seated(PLAYER_REF), "the trip takes the seat along");
        assert_eq!(friend_pos(&world), [1.0, 2.0, 3.0], "not written to the place left");
        assert_eq!(b.door_wait(PLAYER_REF), Some(ARRIVAL));
    }
    let shown = |b: &Phase2dBridge| b.attachment_poses().into_iter().find(|p| p.actor == PLAYER_REF).unwrap().pos;

    // Down at the arrival, with the pose read before that thrown away.
    b.sample_attachment_rig(&own, token(1), false, |_| Some((OLD, Quat::IDENTITY.to_array())));
    {
        let mut st = b.lock();
        st.doors.put_down_for_test();
        st.attachments.mount_moved(token(1), |_| LANDED);
    }
    assert_eq!(shown(&b), LANDED, "the other side is not told the place left");
    world.run_system_once(attachments::follow).unwrap();
    assert_eq!(shown(&b), LANDED);
    assert_eq!(world.resource::<Player>().feet, LANDED);
    world.run_system_once(post_physics_vehicles).unwrap();
    assert_eq!(world.resource::<Player>().feet, LANDED);
    assert_eq!(friend_pos(&world), [1.0, 2.0, 3.0]);
    sample(&mut world, &b, &own, NEW, Quat::IDENTITY);
    assert_eq!(world.resource::<Player>().feet, at(NEW, [10.0, 0.0, 20.0]));
    assert_eq!(friend_pos(&world), at(NEW, [0.0, -58.0, 20.0]));
    let events = b.take_attachment_events(&own);
    assert!(events.len() == 2 && events.iter().all(|e| e.attached), "nobody was let go");
}
