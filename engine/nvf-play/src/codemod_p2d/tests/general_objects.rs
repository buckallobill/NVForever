use super::*;
use fnv_codemod::phase2a::{MeshInstanceSpec, MeshTransform};
use fnv_codemod::phase2c::SpawnRefSpec;
use fnv_codemod::phase3e::SkinnedRigSpec;

struct TestBackend;
impl ObjectBackend for TestBackend {
    fn stream(
        &self,
        _: &OwnerScope,
        token: HandleToken,
        spec: &ObjectSpec,
        action: StreamAction,
    ) -> Option<HandleToken> {
        if action == StreamAction::Restore && matches!(spec, ObjectSpec::Rig(_)) {
            HandleToken::new(token.get() + 1)
        } else {
            Some(token)
        }
    }
}

fn lifecycle(spec: ObjectSpec, kind: &str, definition: &str) {
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    b.set_object_backend(Arc::new(TestBackend));
    let own = owner("sample");
    let bind = |scope: &OwnerScope, raw, data: &str| {
        let token = HandleToken::new(raw).unwrap();
        b.lock().apply_command(
            scope.clone(),
            Phase2dCommand::BindObject {
                token,
                persist_id: "one".into(),
                data: Some(data.into()),
                spec: spec.clone(),
            },
        );
        token
    };
    let step = |resident| {
        b.lock()
            .reconcile_objects(SavedObjectSpace::Exterior(5), |_| resident);
    };
    let first = bind(&own, 1, "state");
    let prop = HandleToken::new(41).unwrap();
    if matches!(spec, ObjectSpec::Rig(_) | ObjectSpec::Mesh(_)) {
        b.lock().apply_command(own.clone(), Phase2dCommand::AttachBodyProp {
            parent: first, token: prop,
            prop: VehicleProp {
                asset: "assets/plate.glb".into(), visible: true, tint: None, part: None,
                local: fnv_codemod::phase2d::PropTransform {
                    translation: [0.; 3], rotation: [0., 0., 0., 1.], scale: [1.; 3],
                },
            },
        });
    }
    let power_key = b.bound_ride_key(first.get());
    if kind == "mesh" {
        assert_eq!(power_key.as_deref(), Some("object:sample/one"));
    }
    b.lock().apply_command(own.clone(), Phase2dCommand::SetOwner {
        token: first, kind: "faction".into(), id: 42, reference: None,
    });
    assert_eq!(b.object_owner(&own, first), ("faction", 42));
    assert_eq!(b.object_owner(&owner("other"), first), ("none", 0));
    assert!(b.validate_object_spawn(&own, "one").is_err());
    step(true);
    assert_eq!(b.take_object_events(&own)[0].token, first);
    if kind == "skinned_rig" {
        b.capture_rig(first, [9.; 3], [0., 0., 0., 1.], 2.);
    }
    b.lock().apply_command(
        own.clone(),
        Phase2dCommand::HoldObject {
            token: first,
            held: true,
        },
    );
    step(true);
    assert!(!b.take_object_events(&own)[0].loaded);
    let rows = b.parked_objects(&own);
    assert_eq!(
        (rows[0].kind, rows[0].definition.as_str()),
        (kind, definition)
    );
    assert_eq!(rows[0].scale, 2.);
    b.lock().apply_command(
        own.clone(),
        Phase2dCommand::HoldObject {
            token: first,
            held: false,
        },
    );
    step(false);
    assert!(b.take_object_events(&own).is_empty());
    step(true);
    let event = b.take_object_events(&own).pop().unwrap();
    assert!(event.loaded);
    assert_eq!(event.persist_id, "one");
    assert_eq!(event.kind, spec.handle_kind());
    if matches!(spec, ObjectSpec::Rig(_) | ObjectSpec::Mesh(_)) {
        let props = b.body_props();
        assert_eq!(props[&prop].parent, event.token);
        let mut local = props[&prop].prop.local;
        local.translation[0] = 7.;
        b.lock().apply_command(own.clone(), Phase2dCommand::UpdateProp {
            vehicle: event.token, token: prop, local, visible: false,
        });
        let changed = b.body_props();
        assert_eq!(changed[&prop].prop.local, local);
        assert!(!changed[&prop].prop.visible);
    }
    if kind == "skinned_rig" {
        assert_ne!(event.token, first);
        assert!(b
            .validate_object_write(&own, ObjectTarget::Handle(first))
            .is_err());
        b.lock().apply_command(
            own.clone(),
            Phase2dCommand::SetObjectDefinition {
                persist_id: "one".into(),
                asset_path: "assets/variant.glb".into(),
            },
        );
        step(true);
        step(true);
        let events = b.take_object_events(&own);
        assert!(!events[0].loaded && events[1].loaded);
        assert_ne!(events[1].token, event.token);
        assert_eq!(b.body_props()[&prop].parent, events[1].token);
    }
    step(false);
    let bytes = serde_json::to_vec(&b.build_save_section(&sim).unwrap()).unwrap();
    b.restore_from_save(Some(serde_json::from_slice(&bytes).unwrap()));
    let row = b.parked_objects(&own).pop().unwrap();
    assert_eq!(row.kind, kind);
    if kind == "skinned_rig" {
        assert_eq!(row.definition, "assets/variant.glb");
        assert_eq!(row.pos, [9.; 3]);
    }
    bind(&own, 10, "ignored");
    step(true);
    assert_eq!(b.object_data(&own, "one").as_deref(), Some("state"));
    b.lock().apply_scope(ScopeEvent::OwnerRetired {
        owner: own.clone(),
        reason: fnv_codemod::RetireReason::Reload,
        targets: vec![],
        released: vec![],
    });
    let next = OwnerScope::new(
        SessionEpoch(1),
        "sample",
        InstanceGeneration(2),
        TierKind::Gameplay,
    );
    assert_eq!(b.parked_objects(&next).len(), 1);
    let token = bind(&next, 20, "ignored");
    if kind == "mesh" {
        assert_eq!(b.bound_ride_key(token.get()), power_key);
    }
    assert_eq!(b.object_owner(&next, token), ("faction", 42));
    step(true);
    assert_eq!(b.take_object_events(&next)[0].token, token);
    assert_eq!(b.object_data(&next, "one").as_deref(), Some("state"));
    let data = b.coop_object_data();
    assert_eq!(data[&("sample".into(), "one".into())], "state");
    b.set_coop_guest_mode(true);
    b.receive_object_owner("sample".into(), "one".into(), crate::vehicle_custom::VehicleOwner::Npc(23));
    assert_eq!(b.object_owner(&next, token), ("faction", 42), "its own, not the host's of the same ID");
    assert!(b.validate_object_spawn(&next, "two").is_err());
    assert!(b
        .validate_object_write(&next, ObjectTarget::Id("one"))
        .is_err());
    assert!(b
        .validate_object_write(&next, ObjectTarget::Handle(token))
        .is_err());
    let kept = b.build_save_section(&sim).unwrap().vehicles;
    assert_eq!(kept.len(), 1, "a guest saves its own");
    assert_eq!(kept[0].object.as_ref().unwrap().data.as_deref(), Some("state"));
    assert_eq!(kept[0].owner_id, Some(42), "not the host's owner");
    use crate::coop_vehicles::Msg;
    let msg = Msg::ObjectData {
        mod_id: "sample".into(),
        id: "one".into(),
        data: Some("host".into()),
    };
    assert_eq!(Msg::decode(&msg.encode()), Some(msg));
    b.receive_object_data("sample".into(), "one".into(), Some("host".into()));
    assert_eq!(b.object_data(&next, "one").as_deref(), Some("host"));
    assert_eq!(b.object_data(&owner("other"), "one"), None);
}

#[test]
fn persistent_skinned_rig() {
    lifecycle(
        ObjectSpec::Rig(SkinnedRigSpec {
            asset_path: "assets/rig.glb".into(),
            pos: [1.; 3],
            rot: [0., 0., 0., 1.],
            scale: 1.,
            initial_clip: None,
            looping: true,
            speed: 1.,
        }),
        "skinned_rig",
        "assets/rig.glb",
    );
}
#[test]
fn persistent_mesh() {
    lifecycle(
        ObjectSpec::Mesh(MeshInstanceSpec {
            asset: "assets/mesh.glb".into(),
            transform: MeshTransform {
                translation: [1.; 3],
                rotation: [0., 0., 0., 1.],
                scale: 2.,
            },
            tint: None,
            visible: true,
        }),
        "mesh",
        "assets/mesh.glb",
    );
}
#[test]
fn persistent_world_ref() {
    lifecycle(
        ObjectSpec::WorldRef {
            alias: 0xff800001,
            spec: SpawnRefSpec {
                base: 42,
                cell: Some(44),
                position: [2.; 3],
                rotation: [0.1, 0.2, 0.3],
                scale: 2.,
            },
        },
        "world_ref",
        "42",
    );
}

#[test]
fn a_ridden_mount_of_the_hosts_stays_on_a_guest_with_no_physics_under_it() {
    let b = Phase2dBridge::new();
    b.set_object_backend(Arc::new(TestBackend));
    let own = owner("sample");
    b.set_coop_guest_mode(true);
    b.receive_object_data("sample".into(), "ride".into(), Some("host".into()));
    let token = HandleToken::new(1).unwrap();
    let spec = ObjectSpec::Mesh(MeshInstanceSpec {
        asset: "assets/ride.glb".into(),
        transform: MeshTransform { translation: [0.; 3], rotation: [0., 0., 0., 1.], scale: 1.0 },
        tint: None,
        visible: true,
    });
    b.lock().apply_command(
        own.clone(),
        Phase2dCommand::BindObject { token, persist_id: "ride".into(), data: None, spec },
    );
    b.lock().doors.configure(own, token, true, 4.0);
    b.receive_mount_position(|key| key == "object:sample/ride", [30_000.0, 0.0, 0.0]);
    let outside = SavedObjectSpace::Exterior(5);
    b.lock().reconcile_objects(outside, |_| false);
    assert!(!b.lock().bindings[&token].loaded, "nobody on it, no physics there");
    b.set_ridden_mounts(|key| key == "object:sample/ride");
    b.lock().reconcile_objects(outside, |_| false);
    assert!(b.lock().bindings[&token].loaded, "no physics there, still drawn under its rider");
    b.receive_mount_position(|key| key == "object:sample/ride", [30_100.0, 0.0, 0.0]);
    b.lock().reconcile_objects(outside, |_| false);
    assert!(b.lock().bindings[&token].loaded, "a new pose keeps the rider");
    b.lock().reconcile_objects(SavedObjectSpace::Interior(9), |_| false);
    assert!(!b.lock().bindings[&token].loaded, "not in another space");
    b.lock().reconcile_objects(outside, |_| false);
    assert!(b.lock().bindings[&token].loaded);
    b.set_ridden_mounts(|_| false);
    b.lock().reconcile_objects(outside, |_| false);
    assert!(!b.lock().bindings[&token].loaded, "its rider got off");
    b.lock().reconcile_objects(outside, |_| true);
    assert!(b.lock().bindings[&token].loaded, "with physics it is drawn as any object");
}
