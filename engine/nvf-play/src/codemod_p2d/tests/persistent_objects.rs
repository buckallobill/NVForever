use super::*;

fn persistent(b: &Phase2dBridge, own: &OwnerScope, raw: u64, id: &str) -> HandleToken {
    let token = HandleToken::new(raw).unwrap();
    b.lock().apply_command(
        own.clone(),
        Phase2dCommand::SpawnPersistentVehicle {
            token,
            vehicle_key: sample_spec(true).vehicle_key,
            pos: [raw as f32, 200.0, 50.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            persist_id: id.into(),
            data: Some(format!("initial-{raw}")),
        },
    );
    token
}

#[test]
fn reverse_claim_preserves_identity_parked_inventory_damage_and_legacy_matching() {
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let a = persistent(&b, &own, 1, "first");
    persistent(&b, &own, 2, "second");
    let legacy = spawn(&b, &own, 3);
    b.test_set_vehicle_pose(legacy, [42.0; 3], [0.0, 0.0, 0.0, 1.0]);
    assert!(b.validate_object_spawn(&own, "first").is_err());
    assert!(b.validate_object_spawn(&owner("other"), "first").is_ok());
    {
        let mut st = b.lock();
        let v = st.vehicles.get_mut(&a).unwrap();
        v.restored_trunk_items.push(SavedVehicleTrunkItem {
            item: 123,
            count: 7,
        });
        v.engine_stage = 1;
        assert!(st.record_impact_dent(
            a,
            900.0 * 30.0 / 3.6,
            [1.0, 284.0, 50.0],
            [0.0, 1.0, 0.0],
            None
        ));
        st.apply_command(
            own.clone(),
            Phase2dCommand::SetObjectData {
                persist_id: "first".into(),
                data: "saved".into(),
            },
        );
        st.apply_command(
            own.clone(),
            Phase2dCommand::HoldObject {
                token: a,
                held: true,
            },
        );
        let events = st.reconcile_objects(SavedObjectSpace::Exterior(5), |_| true);
        assert_eq!(events.len(), 1);
        assert!(!events[0].1.loaded);
        assert!(st.pending_cleanup_trunks.is_empty());
    }
    assert_eq!(b.parked_objects(&own)[0].persist_id, "first");
    b.set_object_headlight_mode(a, 2);
    b.set_object_headlight_mode(a, 3);
    b.set_coop_guest_mode(true);
    b.set_object_headlight_mode(a, 0);
    assert_eq!(b.object_headlight_mode(a), None);
    b.set_coop_guest_mode(false);
    assert_eq!(b.object_headlight_mode(a), Some(2));
    let bytes = serde_json::to_vec(&b.build_save_section(&sim).unwrap()).unwrap();
    b.restore_from_save(Some(serde_json::from_slice(&bytes).unwrap()));
    assert_eq!(b.parked_objects(&own).len(), 2);
    assert!(b.parked_objects(&owner("other")).is_empty());
    define(&b, &own, true);
    let anon = spawn(&b, &own, 4);
    let second = persistent(&b, &own, 5, "second");
    assert_eq!(b.build_save_section(&sim).unwrap().vehicles.len(), 3);
    let first = persistent(&b, &own, 6, "first");
    assert_eq!(b.object_headlight_mode(first), Some(2));
    assert_eq!(b.object_headlight_mode(second), Some(0));
    assert_eq!(b.object_headlight_mode(anon), None);
    assert_eq!(b.object_data(&own, "first").as_deref(), Some("saved"));
    assert_eq!(b.object_data(&own, "second").as_deref(), Some("initial-2"));
    assert_eq!(b.parked_objects(&own).len(), 1);
    let mut st = b.lock();
    st.apply_command(
        own,
        Phase2dCommand::HoldObject {
            token: first,
            held: false,
        },
    );
    let events = st.reconcile_objects(SavedObjectSpace::Exterior(5), |_| true);
    assert_eq!(events.len(), 1);
    assert!(events[0].1.loaded);
    assert_eq!(st.vehicles[&anon].last_state.pos, [42.0; 3]);
    assert_eq!(st.vehicles[&second].last_state.pos[0], 2.0);
    assert!(st.vehicles[&second].restored_trunk_items.is_empty());
    assert!(st.vehicles[&second].damage.dents.is_empty());
    let v = &st.vehicles[&first];
    assert!(!v.parked);
    assert_eq!(v.last_state.pos[0], 1.0);
    assert_eq!(v.engine_stage, 1);
    assert_eq!(v.restored_trunk_items[0].count, 7);
    assert_eq!(v.damage.dents.len(), 1);
}

#[test]
fn resaving_unclaimed_anonymous_vehicles_preserves_both_trunks() {
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let bridge = Phase2dBridge::new();
    let own = owner("legacy-trunks");
    define(&bridge, &own, true);
    for item in [123, 456] {
        let token = spawn(&bridge, &own, u64::from(item));
        bridge.lock().vehicles.get_mut(&token).unwrap().restored_trunk_items =
            vec![SavedVehicleTrunkItem { item, count: 1 }];
    }
    bridge.restore_from_save(bridge.build_save_section(&sim));
    // Without a registered definition, retain the legacy tombstone behavior.
    assert_eq!(bridge.build_save_section(&sim).unwrap().vehicles.len(), 1);
    define(&bridge, &own, true);
    let saved_again = bridge.build_save_section(&sim).unwrap();
    let items: Vec<_> = saved_again.vehicles.iter().map(|v| v.trunk_items[0].item).collect();
    assert_eq!(items, vec![123, 456]);
    spawn(&bridge, &own, 789);
    let partial = bridge.build_save_section(&sim).unwrap();
    assert_eq!(partial.vehicles.len(), 2);
    assert_eq!(partial.vehicles[1].trunk_items[0].item, 456);
}

#[test]
fn collision_cell_removal_and_return_streams_the_same_handle_once() {
    use crate::phys::{cells::Space, PhysState};
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, false);
    let t = persistent(&b, &own, 1, "slot");
    let mut world = World::new();
    world.insert_resource(b.clone());
    world.init_resource::<crate::furniture::PlayerSeat>();
    world.insert_resource(crate::player::Player {
        heading: 0.0,
        pitch: 0.0,
        eye_height: 0.0,
        feet: [0.0; 3],
        body_eye: None,
        body_view: None,
        placed: None,
    });
    let mut phys = PhysState::default();
    let cell = phys.cell_at([1.0, 200.0, 50.0]);
    phys.cells.insert(cell, Default::default());
    world.insert_resource(phys);
    world.run_system_once(pre_physics_vehicles).unwrap();
    let pid = b.lock().vehicles[&t].phys_id;
    assert!(world
        .resource::<PhysState>()
        .world
        .vehicle_state(pid)
        .is_some());
    world.resource_mut::<PhysState>().cells.remove(&cell);
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(world
        .resource::<PhysState>()
        .world
        .vehicle_state(pid)
        .is_none());
    assert!(b.render_snapshot().is_empty());
    assert!(b.vehicles_snapshot().is_empty());
    assert!(b.coop_host_vehicles().is_empty());
    assert!(b.engine_mount_actor(t, 0, PLAYER_REF).is_err());
    {
        let mut phys = world.resource_mut::<PhysState>();
        phys.space = Space::Interior(9);
        let inside = phys.cell_at([0.0; 3]);
        phys.cells.insert(inside, Default::default());
    }
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.render_snapshot().is_empty());
    {
        let mut phys = world.resource_mut::<PhysState>();
        phys.space = Space::Exterior;
        phys.cells.insert(cell, Default::default());
    }
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(world
        .resource::<PhysState>()
        .world
        .vehicle_state(pid)
        .is_some());
    assert_eq!(b.render_snapshot().len(), 1);
    assert!(b.take_object_events(&owner("other")).is_empty());
    let events = b.take_object_events(&own);
    assert_eq!(events.len(), 2);
    assert!(!events[0].loaded && events[1].loaded);
    assert!(events
        .iter()
        .all(|e| e.persist_id == "slot" && e.token == t));
    assert!(b.take_object_events(&own).is_empty());

    // The host leaves a remote occupant outdoors, then comes back far
    // from the vehicle. The seat must survive and restart streaming.
    b.engine_mount_actor(t, 0, 42).unwrap();
    world.resource_mut::<PhysState>().reset(Space::Interior(9));
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(world.resource::<PhysState>().world.vehicle_state(pid).is_none());
    assert_eq!(b.lock().vehicles[&t].seats[0], Some(42));
    world.resource_mut::<PhysState>().reset(Space::Exterior);
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert_eq!(world.resource::<PhysState>().world.driven_vehicle_anchors().len(), 2);
}

#[test]
fn host_identity_and_small_data_cross_the_wire_without_guest_writes() {
    let own = owner("objects");
    let host = Phase2dBridge::new();
    let guest = Phase2dBridge::new();
    define(&host, &own, true);
    define(&guest, &own, true);
    persistent(&host, &own, 1, "left");
    persistent(&host, &own, 2, "right");
    let right = persistent(&guest, &own, 3, "right");
    let left = persistent(&guest, &own, 4, "left");
    guest.set_coop_guest_mode(true);
    for (rec, token) in heard_from(&host).iter().zip([left, right]) {
        assert_eq!(guest.coop_apply_host_vehicle(rec), CoopBind::Bound(token));
    }
    assert!(guest.validate_object_spawn(&own, "new").is_err());
    assert!(guest
        .validate_object_write(&own, ObjectTarget::Handle(left))
        .is_err());
    guest.lock().apply_command(
        own.clone(),
        Phase2dCommand::SetObjectData {
            persist_id: "left".into(),
            data: "wrong".into(),
        },
    );
    assert_eq!(
        guest.object_data(&own, "left").as_deref(),
        Some("initial-1")
    );
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    assert!(guest.build_save_section(&sim).is_none());
    host.lock().apply_command(
        own.clone(),
        Phase2dCommand::SetObjectData {
            persist_id: "left".into(),
            data: "x".repeat(257),
        },
    );
    guest.coop_apply_host_vehicle(&heard_from(&host)[0]);
    assert!(guest.object_data(&own, "left").is_none());
    assert_eq!(host.object_data(&own, "left").unwrap().len(), 257);
    guest.set_coop_guest_mode(false);
    assert_eq!(
        guest.object_data(&own, "left").as_deref(),
        Some("initial-4")
    );
    assert_eq!(guest.lock().vehicles[&left].last_state.pos[0], 4.0);
}
