use super::*;
use fnv_codemod::owned_handles::{HandleKind, OwnedResource};
use fnv_codemod::phase2d::{
    ActorAnchor, AttachmentSpec, RigColliders, RigGeometry, RigShape, MAX_RIG_SHAPES,
    MAX_SOLID_RIGS,
};

fn id(n: usize) -> HandleToken {
    HandleToken::new(n as u64).unwrap()
}

fn spec(n: usize) -> RigColliders {
    RigColliders {
        shapes: vec![
            RigShape {
                bone: Some("socket".into()),
                offset: [10., 0., 0.],
                rot: Quat::IDENTITY.to_array(),
                geometry: RigGeometry::Capsule(3., 5.)
            };
            n
        ],
        ignore: vec![88],
        actors: true,
        world: false,
    }
}

fn edit(b: &Phase2dBridge, o: &OwnerScope, n: usize, spec: Option<RigColliders>) {
    b.apply_actions(&[Phase2dAction::Command {
        owner: o.clone(),
        command: Phase2dCommand::RigColliders { token: id(n), spec, local: false },
    }]);
}

#[test]
fn rig_collision_budget_replacement_clear_and_retirement() {
    let b = Phase2dBridge::new();
    let o = owner("shapes");
    assert!(!b.colliders_active() && !b.attachments_active());
    edit(&b, &o, 1, Some(spec(MAX_RIG_SHAPES + 1)));
    assert!(b.solid_rigs(&o, false).is_empty());
    for i in 1..=MAX_SOLID_RIGS + 1 {
        edit(&b, &o, i, Some(spec(1)));
    }
    assert!(b.colliders_active());
    assert_eq!(b.solid_rigs(&o, false).len(), MAX_SOLID_RIGS);
    edit(&b, &o, 1, Some(spec(MAX_RIG_SHAPES)));
    b.sample_attachment_rig(&o, id(1), false, |_| {
        Some(([0.; 3], Quat::IDENTITY.to_array()))
    });
    assert_eq!(
        b.rig_snapshots().values().next().unwrap().len(),
        MAX_RIG_SHAPES
    );
    edit(&b, &owner("other"), 1, None);
    assert!(b.colliders_active());
    assert_eq!(b.solid_rigs(&o, false).len(), MAX_SOLID_RIGS);
    edit(&b, &o, 1, None);
    assert!(b.rig_snapshots().is_empty());
    assert_eq!(b.solid_rigs(&o, false).len(), MAX_SOLID_RIGS - 1);
    b.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
        owner: o.clone(),
        reason: fnv_codemod::RetireReason::Unload,
        targets: vec![],
        released: vec![],
    })]);
    assert!(b.solid_rigs(&o, false).is_empty());
    assert!(!b.colliders_active());
    b.set_coop_guest_mode(true);
    edit(&b, &o, 1, Some(spec(1)));
    assert!(b.solid_rigs(&o, false).is_empty());
}

#[test]
fn rig_collision_joint_rider_and_handle_drop() {
    let b = Phase2dBridge::new();
    let o = owner("shapes");
    assert!(!b.colliders_active() && !b.attachments_active());
    edit(&b, &o, 1, Some(spec(1)));
    b.apply_actions(&[Phase2dAction::Command {
        owner: o.clone(),
        command: Phase2dCommand::AttachActor {
            token: id(2),
            spec: AttachmentSpec {
                actor: PLAYER_REF,
                anchor: ActorAnchor::Rig(id(1), None),
                options: Default::default(),
                carry_velocity: false,
                gunner: false,
                yaw_limit: 0.,
                pitch_limit: 0.,
                pose: None,
                fall_speed: None,
            },
        },
    }]);
    for hz in [30, 120] {
        for i in 0..hz {
            let x = 8. * 70. * i as f32 / hz as f32;
            b.begin_rig_frame();
            b.sample_attachment_rig(&o, id(1), false, |bone| {
                let z = if bone == Some("socket") { 50. } else { 0. };
                Some((
                    [x, 0., z],
                    Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array(),
                ))
            });
            let frames = b.rig_snapshots();
            let part = &frames.values().next().unwrap()[0];
            assert!(Vec3::from_array(part.pos).distance(Vec3::new(x, 10., 50.)) < 0.7);
            assert_eq!(part.ignore.as_ref(), &[88, PLAYER_REF]);
        }
    }
    b.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
        owner: o.clone(),
        released: vec![(id(1), OwnedResource::new(HandleKind::SkinnedRig, 0))],
    })]);
    assert!(b.solid_rigs(&o, false).is_empty());
    assert!(b.rig_snapshots().is_empty());
}

#[test]
fn a_local_solid_rig_is_no_target_and_no_shared_body_on_either_side() {
    for guest in [false, true] {
        let b = Phase2dBridge::new();
        b.set_coop_guest_mode(guest);
        let o = owner("shapes");
        let local = |owner: &OwnerScope, spec| {
            b.apply_actions(&[Phase2dAction::Command {
                owner: owner.clone(),
                command: Phase2dCommand::RigColliders { token: id(1), spec, local: true },
            }]);
        };
        let pose = |_: Option<&str>| Some(([0.; 3], Quat::IDENTITY.to_array()));
        let mut world = fnv_phys::PhysWorld::new(Default::default());
        local(&o, Some(spec(1)));
        // Neither another mod nor the shared call takes it away.
        local(&owner("other"), None);
        edit(&b, &o, 1, None);
        assert!(b.local_colliders_active() && !b.colliders_active());
        assert_eq!(b.solid_rigs(&o, true), vec![id(1)]);
        assert!(b.solid_rigs(&o, false).is_empty());

        b.begin_rig_frame();
        assert!(!b.sample_attachment_rig(&o, id(1), false, pose), "no target");
        assert!(b.rig_snapshots().is_empty(), "nothing sent");
        b.sync_local_rig_colliders(&mut world);
        assert!(world.has_local_rig_colliders() && !world.has_rig_colliders());

        // A frame without a pose has no obstacle.
        b.begin_rig_frame();
        b.sync_local_rig_colliders(&mut world);
        assert!(!world.has_local_rig_colliders());

        local(&o, None);
        assert!(!b.local_colliders_active());
        // It goes with the rig.
        local(&o, Some(spec(1)));
        b.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner: o.clone(),
            released: vec![(id(1), OwnedResource::new(HandleKind::SkinnedRig, 0))],
        })]);
        assert!(!b.local_colliders_active());
    }
}
