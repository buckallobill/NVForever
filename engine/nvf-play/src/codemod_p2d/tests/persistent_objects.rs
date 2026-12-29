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
fn trunk_round_trip_keeps_separate_item_groups() {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let item = FormId(0x1234);
    sim.forms.upsert_runtime_base(misc_item(item));
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "cart");
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    let worn = fnv_sim::inventory::Extra {
        condition: Some(0.25), owner: Some(FormId(42)), mods: 3, magazine: Some(2),
        ..Default::default()
    };
    sim.world.add_item_extra(id, item, 1, worn).unwrap();
    sim.world.add_item(id, item, 2).unwrap();
    let bytes = serde_json::to_vec(&b.build_save_section(&sim).unwrap()).unwrap();
    b.restore_from_save(Some(serde_json::from_slice(&bytes).unwrap()));
    define(&b, &own, true);
    let t = persistent(&b, &own, 2, "cart");
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    let inv = sim.world.inspect_inventory(id).unwrap();
    assert_eq!(inv.count(item), 3);
    assert!(inv.groups().any(|g| g == (item, worn, 1)));
    // What a guest took and never said it had: in the saved trunk, not in the one here.
    let rows = |owed: &[_]| b.save_section_with(&sim, owed).unwrap().vehicles.remove(0).trunk_items;
    let kept = rows(&[]);
    assert_eq!(kept.iter().map(|r| r.count).sum::<u32>(), 3);
    assert_eq!(rows(&[(t.get() + 1, item.0, 4)]), kept);
    let owed = rows(&[(t.get(), item.0, 4), (t.get(), 0x4321, 1)]);
    assert_eq!(owed.len(), kept.len() + 1);
    assert_eq!(owed.iter().filter(|r| r.item == item.0 && r.condition.is_none()).map(|r| r.count).collect::<Vec<_>>(), [6]);
    assert!(owed.contains(&SavedVehicleTrunkItem { item: 0x4321, count: 1, ..Default::default() }));
    assert_eq!(rows(&[]), kept);
    b.test_set_vehicle_pose(t, [f32::NAN; 3], [0.0, 0.0, 0.0, 1.0]);
    // A new deposit is not required after restoring and opening the trunk.
    let mut skipped = Vec::new();
    let _ = b.save_with_omissions(&sim, &[], |net, inv| skipped.push((net, inv.count(item))));
    assert_eq!(skipped, [(t.get(), 3)]);
    assert_eq!(sim.world.inspect_inventory(id).unwrap().count(item), 3);
}

/// A car out of a save from before cars had ids of their own lost its trunk when its mod was
/// switched off and on.
#[test]
fn a_car_without_an_id_keeps_its_trunk_when_its_mod_starts_again() {
    let item = FormId(0x1234);
    let own = owner("objects");
    let (empty, full) = ([10.0; 3], [90.0; 3]);
    for reason in [fnv_codemod::RetireReason::Unload, fnv_codemod::RetireReason::Reload] {
        let play = crate::script_draw::tests::play_over(&[]);
        let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        sim.forms.upsert_runtime_base(misc_item(item));
        let b = Phase2dBridge::new();
        define(&b, &own, true);
        for (raw, pos) in [(1, empty), (2, full)] {
            let t = spawn(&b, &own, raw);
            b.test_set_vehicle_pose(t, pos, [0.0, 0.0, 0.0, 1.0]);
        }
        let old = b.build_save_section(&sim).unwrap();
        b.restore_from_save(Some(old));
        let at = |pos: [f32; 3]| b.lock().vehicles.iter().find(|(_, v)| v.last_state.pos == pos).map(|(&t, _)| t).unwrap();
        define(&b, &own, true);
        spawn(&b, &own, 3);
        spawn(&b, &own, 4);
        let id = ensure_vehicle_trunk(&b, &mut sim, at(full), Some(&own)).unwrap();
        sim.world.add_item(id, item, 3).unwrap();
        b.before_object_reload("objects", &sim.world);
        b.lock().apply_scope(ScopeEvent::OwnerRetired {
            owner: own.clone(),
            reason,
            targets: vec![],
            released: vec![],
        });
        assert!(b.lock().vehicles.is_empty());
        // A save made while the mod is off has it too.
        let off = b.build_save_section(&sim).unwrap().vehicles;
        assert_eq!(off.iter().map(|v| v.trunk_items.iter().map(|i| i.count).sum::<u32>()).sum::<u32>(), 3);
        define(&b, &own, true);
        spawn(&b, &own, 5);
        spawn(&b, &own, 6);
        for (pos, count) in [(empty, 0), (full, 3)] {
            let id = ensure_vehicle_trunk(&b, &mut sim, at(pos), Some(&own)).unwrap();
            assert_eq!(sim.world.inspect_inventory(id).unwrap().count(item), count);
        }
        assert!(b.lock().saved_vehicles.is_empty());
    }
}

/// The first of two new cars is empty: started again it took the other's cargo and place.
#[test]
fn a_new_empty_car_does_not_take_the_other_ones_trunk_when_its_mod_starts_again() {
    let item = FormId(0x1234);
    let own = owner("objects");
    let (empty, full) = ([10.0; 3], [90.0; 3]);
    for reason in [fnv_codemod::RetireReason::Unload, fnv_codemod::RetireReason::Reload] {
        let play = crate::script_draw::tests::play_over(&[]);
        let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        sim.forms.upsert_runtime_base(misc_item(item));
        let b = Phase2dBridge::new();
        define(&b, &own, true);
        let first = spawn(&b, &own, 1);
        let second = spawn(&b, &own, 2);
        b.test_set_vehicle_pose(first, empty, [0.0, 0.0, 0.0, 1.0]);
        b.test_set_vehicle_pose(second, full, [0.0, 0.0, 0.0, 1.0]);
        let id = ensure_vehicle_trunk(&b, &mut sim, second, Some(&own)).unwrap();
        sim.world.add_item(id, item, 3).unwrap();
        b.before_object_reload("objects", &sim.world);
        b.lock().apply_scope(ScopeEvent::OwnerRetired {
            owner: own.clone(),
            reason,
            targets: vec![],
            released: vec![],
        });
        define(&b, &own, true);
        for (raw, pos, count) in [(3, empty, 0), (4, full, 3)] {
            let t = spawn(&b, &own, raw);
            assert_eq!(b.lock().vehicles[&t].last_state.pos, pos);
            let id = ensure_vehicle_trunk(&b, &mut sim, t, Some(&own)).unwrap();
            assert_eq!(sim.world.inspect_inventory(id).unwrap().count(item), count);
        }
        assert!(b.lock().saved_vehicles.is_empty());
    }
}

#[test]
fn failed_model_returns_an_empty_anonymous_record() {
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = spawn(&b, &own, 1);
    b.test_set_vehicle_pose(t, [42.; 3], [0., 0., 0., 1.]);
    b.lock().vehicles.get_mut(&t).unwrap().engine_stage = 1;
    let before = b.build_save_section(&sim).unwrap();
    b.restore_from_save(Some(before.clone()));
    define(&b, &own, true);
    let retry = spawn(&b, &own, 2);
    b.report_load_failed(retry);
    assert_eq!(b.build_save_section(&sim), Some(before));
}

#[test]
fn failed_model_keeps_claimed_cargo() {
    for opened in [false, true] {
        let play = crate::script_draw::tests::play_over(&[]);
        let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let item = FormId(0x1234);
        sim.forms.upsert_runtime_base(misc_item(item));
        let b = Phase2dBridge::new();
        let own = owner("objects");
        define(&b, &own, true);
        let t = persistent(&b, &own, 1, "cart");
        let cargo = SavedVehicleTrunkItem { item: item.0, count: 2, mods: 3, condition: Some(0.25), magazine: Some(4), ..Default::default() };
        b.lock().vehicles.get_mut(&t).unwrap().restored_trunk_items.push(cargo.clone());
        if opened { ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap(); }
        b.report_load_failed(t);
        b.keep_own_trunks(&sim);
        let records = b.build_save_section(&sim).unwrap().vehicles;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].trunk_items, vec![cargo]);
        assert_eq!(records[0].object.as_ref().unwrap().persist_id, "cart");
    }
}

#[test]
fn an_item_of_a_missing_mod_waits_while_the_rest_of_the_trunk_opens() {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let (first, missing, last) = (FormId(0x1234), FormId(fnv_save::CODEMOD_RUNTIME_FORM_BASE), FormId(0x1235));
    for id in [first, last] { sim.forms.upsert_runtime_base(misc_item(id)); }
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "cart");
    let hidden = SavedVehicleTrunkItem { item: missing.0, count: 2, mods: 3, condition: Some(0.25), magazine: Some(4), ..Default::default() };
    let plain = |item: FormId, count| SavedVehicleTrunkItem { item: item.0, count, ..Default::default() };
    b.lock().vehicles.get_mut(&t).unwrap().restored_trunk_items = vec![plain(first, 3), hidden.clone(), plain(last, 5)];
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    let counts = |sim: &crate::sim::SimState, id| {
        let inv = sim.world.inspect_inventory(id).unwrap();
        [first, missing, last].map(|item| inv.count(item))
    };
    assert_eq!(counts(&sim, id), [3, 0, 5]);
    sim.world.remove_item(id, first, 1).unwrap();
    // Opened again without the mod: the same trunk, the item still waits.
    assert_eq!(ensure_vehicle_trunk(&b, &mut sim, t, None), Some(id));
    let section = b.build_save_section(&sim).unwrap();
    let rows = &section.vehicles[0].trunk_items;
    assert_eq!(rows.len(), 3);
    for row in [plain(first, 2), hidden.clone(), plain(last, 5)] { assert!(rows.contains(&row), "{row:?}"); }
    // Its mod reloads twice: nothing is counted double.
    b.before_object_reload("objects", &sim.world);
    b.before_object_reload("objects", &sim.world);
    assert_eq!(b.lock().vehicles[&t].restored_trunk_items.len(), 3);
    assert_eq!(b.build_save_section(&sim).unwrap().vehicles[0].trunk_items.len(), 3);

    // Loaded with the mod back.
    let section = serde_json::from_slice(&serde_json::to_vec(&section).unwrap()).unwrap();
    sim.forms.upsert_runtime_base(misc_item(missing));
    b.restore_from_save(Some(section));
    define(&b, &own, true);
    let t = persistent(&b, &own, 2, "cart");
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    assert_eq!(counts(&sim, id), [2, 2, 5]);
    assert!(b.lock().vehicles[&t].trunk_aside.is_empty());
    assert!(b.build_save_section(&sim).unwrap().vehicles[0].trunk_items.contains(&hidden));
}

#[test]
fn a_waiting_item_comes_back_once_when_its_mod_is_on_again() {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let missing = FormId(fnv_save::CODEMOD_RUNTIME_FORM_BASE);
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "cart");
    let row = |item: FormId| SavedVehicleTrunkItem { item: item.0, count: 2, ..Default::default() };
    b.lock().vehicles.get_mut(&t).unwrap().restored_trunk_items = vec![row(missing)];
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    sim.forms.upsert_runtime_base(misc_item(missing));
    for _ in 0..2 {
        assert_eq!(ensure_vehicle_trunk(&b, &mut sim, t, None), Some(id));
        assert_eq!(sim.world.inspect_inventory(id).unwrap().count(missing), 2);
    }
    assert_eq!(b.build_save_section(&sim).unwrap().vehicles[0].trunk_items, [row(missing)]);

    // A base that is there but is no item still closes the trunk, and all of it is saved.
    let crate_base = FormId(0x1236);
    sim.forms.upsert_runtime_base(BaseForm {
        data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
        sig: *b"CONT", ..misc_item(crate_base)
    });
    let t = persistent(&b, &own, 2, "other");
    let rows = vec![row(missing), row(crate_base)];
    b.lock().vehicles.get_mut(&t).unwrap().restored_trunk_items = rows.clone();
    assert_eq!(ensure_vehicle_trunk(&b, &mut sim, t, None), None);
    let saved = b.build_save_section(&sim).unwrap();
    assert!(saved.vehicles.iter().any(|v| v.trunk_items == rows));
}

#[test]
fn an_omitted_trunk_rescues_unopened_cargo_and_an_unanswered_legacy_take() {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let item = FormId(0x1234);
    sim.forms.upsert_runtime_base(misc_item(item));
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "cart");
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    let worn = fnv_sim::inventory::Extra { condition: Some(0.5), ..default() };
    sim.world.add_item_extra(id, item, 1, worn).unwrap();
    b.restore_from_save(b.build_save_section(&sim));
    define(&b, &own, true);
    let t = persistent(&b, &own, 2, "cart");
    let omitted = |sim: &crate::sim::SimState, owed: &[(u64, u32, i32)]| {
        b.test_set_vehicle_pose(t, [f32::NAN; 3], [0., 0., 0., 1.]);
        let mut rescued = Vec::new();
        let _ = b.save_with_omissions(sim, owed, |net, inv| {
            assert_eq!(net, t.get());
            rescued.extend(inv.groups());
        });
        rescued
    };
    assert_eq!(omitted(&sim, &[]), [(item, worn, 1)]);
    b.test_set_vehicle_pose(t, [0.; 3], [0., 0., 0., 1.]);
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    sim.world.remove_item(id, item, 1).unwrap();
    assert_eq!(omitted(&sim, &[(t.get(), item.0, 1)]), [(item, default(), 1)]);
    assert_eq!(sim.world.inspect_inventory(id).unwrap().count(item), 0);
}

#[test]
fn only_the_host_rescues_unmatched_legacy_takes_even_without_a_vehicle_section() {
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let owed = [(1, 7, 2), (1, 8, 3), (2, 7, 1), (2, 0, 5), (2, 9, -1), (0, 7, 1)];
    for guest in [false, true] {
        b.set_coop_guest_mode(guest);
        let mut rescued = Vec::new();
        let mut lost = None;
        let section = b.collect_save_section(&sim, &owed, |net, inv| {
            assert_eq!(net, None);
            rescued.extend(inv.iter());
        }, &mut lost);
        assert!(section.is_none());
        assert_eq!(lost.is_some(), !guest);
        if guest {
            assert!(rescued.is_empty());
        } else {
            assert_eq!(rescued, [(FormId(7), 2), (FormId(8), 3), (FormId(7), 1)]);
        }
    }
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
            ..Default::default()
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
    assert!(heard_from(&b).iter().all(|v| v.net != a.get()), "the mod withdrew this one");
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
fn a_save_gives_the_player_what_a_trunk_has_over_its_limit() {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "cart");
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    // The player starts from a base form, which this empty load order does not have.
    sim.forms.upsert_runtime_base(BaseForm {
        id: FormId::PLAYER_BASE, sig: *b"CONT", edid: None, name: None, script: None, prompt: None, voice_filter: false,
        data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: Vec::new() }),
    });
    let most = fnv_save::MAX_CODEMOD_TRUNK_ITEMS;
    let item = |i: usize| FormId(0x1000 + i as u32);
    for i in 0..most + 3 {
        sim.forms.upsert_runtime_base(misc_item(item(i)));
        sim.world.add_item(id, item(i), 2).unwrap();
        if i < most {
            assert!(b.spill_trunks(&mut sim, &[]).is_empty());
        }
    }
    let stacks = |sim: &crate::sim::SimState| sim.world.inspect_inventory(id).unwrap().groups().count();
    let carried = |sim: &mut crate::sim::SimState, i| sim.world.item_count(FormId(PLAYER_REF), item(i)).unwrap();
    let lines = b.spill_trunks(&mut sim, &[]);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains(" 6 "), "{lines:?}");
    assert_eq!(stacks(&sim), most);
    assert_eq!((carried(&mut sim, most - 1), carried(&mut sim, most), carried(&mut sim, most + 2)), (0, 2, 2));
    // More of a stack a guest may still give back needs no room; a stack of its own does.
    assert!(b.spill_trunks(&mut sim, &[(t.get(), item(1).0, 1), (t.get() + 1, item(most).0, 1)]).is_empty());
    assert_eq!(b.spill_trunks(&mut sim, &[(t.get(), item(most).0, 1)]).len(), 1);
    assert_eq!((stacks(&sim), carried(&mut sim, most - 1)), (most - 1, 2));
    assert_eq!(b.build_save_section(&sim).unwrap().vehicles[0].trunk_items.len(), most - 1);
    // The last stacks may still get more of the same back: others go, whole and as they are,
    // and the saved trunk has every unit there and on its way.
    let last = item(most - 2);
    let worn = fnv_sim::inventory::Extra { condition: Some(0.5), magazine: Some(4), ..Default::default() };
    for (n, extra) in [(3, worn), (2, fnv_sim::inventory::Extra { magazine: Some(5), ..worn })] {
        sim.world.add_item_extra(id, item(0), n, extra).unwrap();
    }
    assert_eq!(stacks(&sim), most + 1);
    let owed = [(t.get(), last.0, 4), (t.get(), item(most).0, 1)];
    assert_eq!(b.spill_trunks(&mut sim, &owed).len(), 1);
    assert_eq!(sim.world.item_count(id, last).unwrap(), 2);
    assert_eq!((carried(&mut sim, most - 3), carried(&mut sim, most - 4)), (2, 2));
    let saved = b.save_section_with(&sim, &owed).unwrap().vehicles.remove(0).trunk_items;
    assert_eq!(saved.len(), most);
    let units = |i: FormId| saved.iter().filter(|s| s.item == i.0).map(|s| s.count).sum::<u32>();
    assert_eq!((units(last), units(item(most)), units(item(0))), (6, 1, 7));
}

#[test]
fn a_car_that_lost_its_trunk_keeps_what_was_saved_in_it() {
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let own = owner("legacy-trunks");
    define(&b, &own, true);
    let t = spawn(&b, &own, 1);
    {
        let mut st = b.lock();
        let v = st.vehicles.get_mut(&t).unwrap();
        v.trunk_base = None;
        v.restored_trunk_items = vec![SavedVehicleTrunkItem { item: 123, count: 7, ..Default::default() }];
    }
    let mut lost = None;
    let section = b.collect_save_section(&sim, &[], |_, _| {}, &mut lost).unwrap();
    assert_eq!((section.vehicles[0].trunk_items[0].count, lost), (7, None));
    b.test_set_vehicle_pose(t, [f32::NAN; 3], [0., 0., 0., 1.]);
    let mut rescued = Vec::new();
    let _ = b.collect_save_section(&sim, &[], |net, inv| rescued.push((net, inv.count(FormId(123)))), &mut lost);
    assert_eq!(rescued, [(None, 7)]);
    assert!(lost.is_some());
}

#[test]
fn a_trunk_left_out_at_the_object_cap_is_told() {
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let own = owner("legacy-trunks");
    define(&b, &own, true);
    let t = spawn(&b, &own, 1);
    b.lock().vehicles.get_mut(&t).unwrap().restored_trunk_items =
        vec![SavedVehicleTrunkItem { item: 123, count: 7, ..Default::default() }];
    let mut section = b.build_save_section(&sim).unwrap();
    let old = section.vehicles[0].clone();
    section.vehicles.resize(fnv_save::MAX_CODEMOD_SAVED_VEHICLES, old);
    b.restore_from_save(Some(section));
    let mut lost = None;
    let full = b.collect_save_section(&sim, &[], |_, _| {}, &mut lost).unwrap();
    assert!(lost.is_none());
    assert_eq!(full.vehicles.last().unwrap().trunk_items[0].count, 7);
    let other = owner("another-mod");
    define(&b, &other, true);
    persistent(&b, &other, 2, "new");
    for guest in [false, true] {
        b.set_coop_guest_mode(guest);
        let mut rescued = Vec::new();
        let mut lost = None;
        let _ = b.collect_save_section(&sim, &[], |net, inv| rescued.push((net, inv.count(FormId(123)))), &mut lost);
        assert_eq!(rescued, [(None, 7)]);
        assert!(lost.is_some());
    }
    assert_eq!(b.lock().saved_vehicles.len(), fnv_save::MAX_CODEMOD_SAVED_VEHICLES);
}

#[test]
fn guest_freeze_does_not_turn_an_unreadable_trunk_into_an_empty_one() {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "cart");
    let id = ensure_vehicle_trunk(&b, &mut sim, t, None).unwrap();
    b.set_coop_guest_mode(true);
    sim.world.set_deleted(id, true).unwrap();
    b.keep_own_trunks(&sim);
    let mut lost = None;
    let _ = b.collect_save_section(&sim, &[], |_, _| {}, &mut lost);
    assert!(lost.is_some());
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
            vec![SavedVehicleTrunkItem { item, count: 1, ..Default::default() }];
    }
    bridge.restore_from_save(bridge.build_save_section(&sim));
    // Write with the provider disabled, then load that very section before enabling it.
    let inactive = bridge.build_save_section(&sim).unwrap();
    assert_eq!(inactive.vehicles.len(), 2);
    bridge.restore_from_save(Some(inactive));
    define(&bridge, &own, true);
    let saved_again = bridge.build_save_section(&sim).unwrap();
    let items: Vec<_> = saved_again.vehicles.iter().map(|v| v.trunk_items[0].item).collect();
    assert_eq!(items, vec![123, 456]);
    spawn(&bridge, &own, 789);
    let partial = bridge.build_save_section(&sim).unwrap();
    assert_eq!(partial.vehicles.len(), 2);
    assert_eq!(partial.vehicles[1].trunk_items[0].item, 456);
}

fn vehicle_world(b: &Phase2dBridge) -> World {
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
    world
}

#[test]
fn ride_menu_releases_the_local_driver_before_physics_and_rejects_late_writes() {
    use crate::{PlayState, coop_hold::CoopHold, phys::PhysState};
    let b = Phase2dBridge::new();
    let own = owner("driver");
    define(&b, &own, false);
    let t = spawn(&b, &own, 1);
    b.engine_mount_actor(t, 0, PLAYER_REF).unwrap();
    let mut world = vehicle_world(&b);
    world.init_resource::<PhysState>();
    let held = VehicleControls {
        throttle: 1.0, steer: -0.5, brake: 0.2, handbrake: true,
        pitch: 0.4, roll: -0.3, lift: 0.8,
    };
    let drive = || b.lock().apply_command(own.clone(), Phase2dCommand::SetControls { token: t, controls: held });
    for (state, others, released) in [
        (PlayState::Menu, vec![], false),
        (PlayState::Menu, vec![true], false),
        (PlayState::Loading, vec![false], false),
        (PlayState::Menu, vec![false], true),
        (PlayState::Dialogue, vec![true, false], true),
    ] {
        world.insert_resource(CoopHold::of(&others, true));
        world.insert_resource(State::new(PlayState::Playing));
        world.run_system_once(pre_physics_vehicles).unwrap();
        drive();
        assert_eq!(b.lock().vehicles[&t].controls, held);
        world.insert_resource(State::new(state));
        world.run_system_once(pre_physics_vehicles).unwrap();
        let expected = if released { VehicleControls::default() } else { held };
        assert_eq!(b.lock().vehicles[&t].controls, expected);
        drive();
        assert_eq!(b.lock().vehicles[&t].controls, expected);
    }
}

#[test]
fn ride_menu_guest_refreshes_neutral_and_passengers_leave_the_driver_alone() {
    let t = HandleToken::new(1).unwrap();
    let held = VehicleControls { throttle: 1.0, steer: 0.5, ..default() };
    let b = Phase2dBridge::car_for_test(PLAYER_REF);
    b.engine_mount_actor(t, 0, 42).unwrap();
    b.set_remote_driver_controls(t, held);
    b.lock().set_driver_menu(true);
    assert_eq!(b.lock().vehicles[&t].driving_controls(), held);

    let guest = Phase2dBridge::car_for_test(42);
    guest.set_coop_guest_mode(true);
    let drive = || guest.lock().apply_command(owner("cars"), Phase2dCommand::SetControls { token: t, controls: held });
    guest.sync_remote_seats(t, &[Some(PLAYER_REF), Some(42)]);
    drive();
    assert_eq!(guest.take_guest_driver_controls(), Some((t, held)));
    drive();
    for late_write in [false, true] {
        guest.lock().set_driver_menu(true);
        if late_write {
            drive();
        }
        assert_eq!(guest.take_guest_driver_controls(), Some((t, VehicleControls::default())));
    }
    guest.sync_remote_seats(t, &[Some(42), Some(PLAYER_REF)]);
    guest.lock().set_driver_menu(true);
    drive();
    assert_eq!(guest.take_guest_driver_controls(), None);
}

#[test]
fn ride_menu_loading_drops_the_old_seat_sample_and_menu_latch() {
    let b = Phase2dBridge::car_for_test(42);
    let t = HandleToken::new(1).unwrap();
    b.set_coop_guest_mode(true);
    b.sync_remote_seats(t, &[Some(PLAYER_REF), Some(42)]);
    b.lock().set_driver_menu(true);
    assert!(b.lock().guest_driver_controls.is_some());
    b.restore_from_save(None);
    assert_eq!(b.take_guest_driver_controls(), None);
    assert!(!b.lock().driver_menu);
}

#[test]
fn ride_menu_boarding_on_the_opening_frame_also_releases_the_pedals() {
    let b = Phase2dBridge::new();
    let own = owner("driver");
    define(&b, &own, false);
    let t = spawn(&b, &own, 1);
    b.lock().apply_command(own.clone(), Phase2dCommand::SetControls {
        token: t, controls: VehicleControls { throttle: 1.0, ..default() },
    });
    b.lock().apply_command(own, Phase2dCommand::MountActor {
        token: t, seat_index: 0, actor: PLAYER_REF,
    });
    let mut world = vehicle_world(&b);
    world.init_resource::<crate::phys::PhysState>();
    world.insert_resource(State::new(crate::PlayState::Menu));
    world.insert_resource(crate::coop_hold::CoopHold::of(&[false], true));
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.player_is_driver());
    assert_eq!(b.lock().vehicles[&t].controls, VehicleControls::default());
}

#[test]
fn collision_cell_removal_and_return_streams_the_same_handle_once() {
    use crate::phys::{cells::Space, PhysState};
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, false);
    let t = persistent(&b, &own, 1, "slot");
    let mut world = vehicle_world(&b);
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
    let parked = heard_from(&b);
    assert_eq!(parked.len(), 1);
    assert!(parked[0].parked);
    assert_eq!(parked[0].net, t.get());
    assert_eq!(parked[0].space, Some(SavedObjectSpace::Exterior(world.resource::<PhysState>().worldspace)));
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
fn an_occupied_car_keeps_its_boarding_space_away_from_the_host() {
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "slot");
    b.lock().reconcile_objects(SavedObjectSpace::Exterior(5), |_| true);
    b.engine_mount_actor(t, 0, 99).unwrap();
    b.lock().reconcile_objects(SavedObjectSpace::Interior(9), |_| false);
    let host = crate::Location { world: 5, interior: Some(9) };
    assert_eq!(b.vehicles_snapshot().len(), 1);
    assert_eq!(b.boarding_location(t, host), crate::Location { world: 5, interior: None });
    b.lock().doors.worlds.insert(t, 7);
    assert_eq!(b.boarding_location(t, host), crate::Location { world: 7, interior: None });
}

#[test]
fn a_streamed_trunk_still_checks_reach_after_the_host_returns() {
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, true);
    let t = persistent(&b, &own, 1, "slot");
    let outside = SavedObjectSpace::Exterior(5);
    let spot = Some((5, [1., 100., 50.]));
    b.lock().reconcile_objects(outside, |_| false);
    assert!(b.can_view_trunk(t.get(), spot));
    b.lock().reconcile_objects(outside, |_| true);
    assert!(b.can_view_trunk(t.get(), spot));
    assert!(!b.can_view_trunk(t.get(), Some((9, [1., 100., 50.]))));
    b.test_set_vehicle_pose(t, [1000., 200., 50.], [0., 0., 0., 1.]);
    assert!(!b.can_view_trunk(t.get(), spot));
}

#[test]
fn parked_guest_keeps_one_copy_at_rest_only_in_its_own_space() {
    use crate::phys::{cells::Space, PhysState};
    let own = owner("objects");
    let (host, guest) = (Phase2dBridge::new(), Phase2dBridge::new());
    define(&host, &own, true);
    define(&guest, &own, true);
    let t = persistent(&host, &own, 1, "slot");
    let outside = SavedObjectSpace::Exterior(5);
    host.lock().reconcile_objects(outside, |_| true);
    guest.set_coop_guest_mode(true);
    let mut world = vehicle_world(&guest);
    world.init_resource::<PhysState>();
    world.resource_mut::<PhysState>().worldspace = 5;
    let live = heard_from(&host).remove(0);
    guest.coop_apply_host_vehicle(&live);
    let copy = persistent(&guest, &own, 2, "slot");
    world.run_system_once(pre_physics_vehicles).unwrap();
    guest.set_remote_vehicle_pose(copy, [90.; 3], live.rot, 10.);
    guest.sync_remote_seats(copy, &[Some(42)]);

    host.lock().reconcile_objects(SavedObjectSpace::Interior(5), |_| true);
    let parked = heard_from(&host).remove(0);
    assert!(!live.same_look(&parked));
    assert!(parked.parked);
    assert_eq!(parked.space, Some(outside));
    assert_eq!(guest.coop_apply_host_vehicle(&parked), CoopBind::Updated);
    guest.set_remote_vehicle_pose(copy, [80.; 3], live.rot, 10.);
    let state = guest.get_vehicle_state(&own, copy).unwrap();
    assert_eq!((state.pos, state.speed_kmh), (live.pos, 0.));
    assert!(guest.vehicles_snapshot().is_empty(), "drop the old motion stream");
    assert!(!guest.is_actor_seated(42));
    assert!(guest.validate_mount(&own, copy, 0, PLAYER_REF).is_err());
    assert!(guest.validate_open_trunk(&own, copy).is_ok());
    assert_eq!(guest.render_snapshot()[0].token, copy);

    let pid = guest.lock().vehicles[&copy].phys_id;
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(world.resource::<PhysState>().world.vehicle_state(pid).is_some());
    for (space, id) in [(Space::Interior(5), 5), (Space::Exterior, 6)] {
        world.resource_mut::<PhysState>().space = space;
        world.resource_mut::<PhysState>().worldspace = id;
        world.run_system_once(pre_physics_vehicles).unwrap();
        assert!(world.resource::<PhysState>().world.vehicle_state(pid).is_none());
        assert!(guest.render_snapshot().is_empty());
        assert!(guest.validate_open_trunk(&own, copy).is_err());
        assert!(guest.get_vehicle_state(&own, copy).is_err());
        assert_eq!(guest.coop_token(t.get()), Some(copy));
    }
    world.resource_mut::<PhysState>().worldspace = 5;
    world.run_system_once(pre_physics_vehicles).unwrap();
    assert!(world.resource::<PhysState>().world.vehicle_state(pid).is_some());
    host.test_set_vehicle_pose(t, [55.; 3], live.rot);
    let moved = heard_from(&host).remove(0);
    assert!(!parked.same_look(&moved));
    guest.coop_apply_host_vehicle(&moved);
    assert_eq!(guest.render_snapshot()[0].pos, moved.pos);
    host.lock().reconcile_objects(outside, |_| true);
    let back = heard_from(&host).remove(0);
    assert!(!moved.same_look(&back));
    assert_eq!(guest.coop_apply_host_vehicle(&back), CoopBind::Updated);
    assert_eq!(guest.render_snapshot().len(), 1);
    assert_eq!(guest.vehicles_snapshot()[0].token, copy);
    assert_eq!(guest.vehicles_snapshot()[0].pos, moved.pos);
    guest.set_remote_vehicle_pose(copy, [56.; 3], live.rot, 1.);
    guest.coop_apply_host_vehicle(&back);
    assert_eq!(guest.render_snapshot()[0].pos, [56.; 3], "no rewind on resend");
}

#[test]
fn a_guest_away_for_the_last_motion_sample_returns_to_the_stop() {
    let own = owner("objects");
    let (host, guest) = (Phase2dBridge::new(), Phase2dBridge::new());
    define(&host, &own, true);
    define(&guest, &own, true);
    persistent(&host, &own, 1, "slot");
    let outside = SavedObjectSpace::Exterior(5);
    host.lock().reconcile_objects(outside, |_| true);
    let rec = heard_from(&host).remove(0);
    guest.set_coop_guest_mode(true);
    guest.lock().doors.here = Some(SavedObjectSpace::Interior(9));
    guest.coop_apply_host_vehicle(&rec);
    assert!(guest.vehicles_snapshot().is_empty());
    let token = guest.hidden_moving_car(|net| net == rec.net).unwrap();
    let stop = [800., 200., 50.];
    guest.set_remote_vehicle_pose(token, stop, rec.rot, 0.);
    guest.coop_apply_host_vehicle(&rec);
    guest.lock().doors.here = Some(outside);
    assert_eq!(guest.render_snapshot()[0].pos, stop);
    assert!(guest.hidden_moving_car(|_| true).is_none());
    guest.lock().doors.here = Some(SavedObjectSpace::Interior(9));
    guest.coop_apply_host_vehicle(&CoopVehicle { parked: true, ..rec });
    assert!(guest.hidden_moving_car(|_| true).is_none());
}

#[test]
fn a_reset_after_a_trunk_grant_repeats_the_receipt_without_moving_units_twice() {
    use crate::coop_tables::{Tables, game};
    use crate::coop_vehicles::{CoopVehicles, GuestInventory, GuestTrunks, Msg, sync};
    use bevy::ecs::message::Messages;

    struct Pack(i32);
    impl GuestInventory for Pack {
        fn add(&mut self, _: u32, count: i32) -> i32 {
            self.0 += count;
            count
        }
    }
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let item = FormId(0x1234);
    sim.forms.upsert_runtime_base(misc_item(item));
    let bridge = Phase2dBridge::new();
    let own = owner("test");
    define(&bridge, &own, true);
    let token = persistent(&bridge, &own, 1, "slot");
    let net = token.get();
    bridge.lock().reconcile_objects(SavedObjectSpace::Exterior(5), |_| true);
    let mut world = vehicle_world(&bridge);
    world.insert_resource(sim);
    world.insert_resource(State::new(crate::PlayState::Playing));
    world.init_resource::<NextState<crate::PlayState>>();
    world.init_resource::<Messages<crate::OpenContainer>>();
    world.init_resource::<CoopVehicles>();
    world.init_resource::<Time>();
    let mut tables = Tables { on: true, host: true, me: Some(0), ..default() };
    tables.names.insert(1, String::new());
    tables.spots.insert(1, (5, [1., 200., 50.]));
    world.insert_resource(tables);
    let mut guest = GuestTrunks::default();
    let mut pack = Pack(2);
    for put in [true, false] {
        let request = if put {
            guest.put(net, item.0, std::mem::take(&mut pack.0))
        } else {
            guest.take(net, item.0, 2)
        }.unwrap();
        for msg in [Msg::Open { net }, request, Msg::Close { net }] {
            world.resource_mut::<Tables>().actions_in.push((1, 0, game::VEHICLES, msg.encode()));
        }
        world.run_system_once(sync).unwrap();
        let reply = std::mem::take(&mut world.resource_mut::<Tables>().actions_out)
            .into_iter().find_map(|(to, _, bytes)| match Msg::decode(&bytes)? {
                Msg::Granted { req, count } if to == 1 => Some((req, count)),
                _ => None,
            }).unwrap();
        let lost = guest.granted(&mut pack, reply.0, reply.1).unwrap();
        let host = world.resource::<CoopVehicles>();
        assert!(host.transfer_pending());
        assert_eq!(host.unanswered_takes().len(), usize::from(!put));
        let mut reset = Tables { on: true, ..default() };
        host.replay_grants(2, &mut reset);
        assert!(reset.actions_out.is_empty());
        host.replay_grants(1, &mut reset);
        let (to, g, bytes) = reset.actions_out.pop().unwrap();
        assert_eq!((to, g), (1, game::VEHICLES));
        let Some(Msg::Granted { req, count }) = Msg::decode(&bytes) else { panic!() };
        let ack = guest.granted(&mut pack, req, count).unwrap();
        assert_eq!(ack, lost);
        for _ in 0..2 {
            world.resource_mut::<Tables>().actions_in.push((1, 0, game::VEHICLES, ack.encode()));
        }
        world.run_system_once(sync).unwrap();
        assert!(!world.resource::<CoopVehicles>().transfer_pending());
        let trunk = FormId(bridge.test_trunk_id(token).unwrap());
        let stored = world.resource_mut::<crate::sim::SimState>().world.item_count(trunk, item).unwrap();
        assert_eq!((stored, pack.0), if put { (2, 0) } else { (0, 2) });
    }
    world.resource_mut::<Tables>().names.clear();
    world.run_system_once(sync).unwrap();
    assert_eq!(guest.link_lost(&mut pack), 0);
    assert_eq!(pack.0, 2);
}

#[test]
fn parking_keeps_the_host_record_and_trunk_until_actual_despawn() {
    use crate::coop_tables::{game, Tables};
    use crate::coop_vehicles::{sync, CoopVehicles, Msg};
    use bevy::ecs::message::Messages;

    fn send(world: &mut World, requests: &[Msg]) -> Vec<(u32, Msg)> {
        world.resource_mut::<Tables>().actions_in = requests.iter()
            .map(|m| (1, 0, game::VEHICLES, m.encode())).collect();
        world.run_system_once(sync).unwrap();
        std::mem::take(&mut world.resource_mut::<Tables>().actions_out).into_iter()
            .map(|(to, _, blob)| (to, Msg::decode(&blob).unwrap())).collect()
    }

    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let item = FormId(0x1234);
    sim.forms.upsert_runtime_base(misc_item(item));
    let host = Phase2dBridge::new();
    let own = owner("objects");
    define(&host, &own, true);
    let t = persistent(&host, &own, 1, "slot");
    let net = t.get();
    let outside = SavedObjectSpace::Exterior(5);
    host.lock().reconcile_objects(outside, |_| true);
    host.set_vehicle_paint(t, Some(crate::vehicle_custom::VehiclePaintSpec::new([10, 200, 10], 1, None, None)));
    assert!(host.lock().record_impact_dent(t, 900. * 30. / 3.6, [1., 284., 50.], [0., 1., 0.], None));
    host.lock().vehicles.get_mut(&t).unwrap().restored_trunk_items.push(SavedVehicleTrunkItem { item: item.0, count: 3, ..Default::default() });

    let mut world = World::new();
    world.insert_resource(sim);
    world.insert_resource(host.clone());
    world.insert_resource(State::new(crate::PlayState::Playing));
    world.init_resource::<NextState<crate::PlayState>>();
    world.init_resource::<Messages<crate::OpenContainer>>();
    world.init_resource::<CoopVehicles>();
    world.init_resource::<Time>();
    world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(250));
    let mut tables = Tables { on: true, host: true, me: Some(0), ..default() };
    tables.names.insert(1, "guest".into());
    world.insert_resource(tables);
    assert!(send(&mut world, &[]).iter().any(|(_, m)| matches!(m, Msg::Vehicle(v) if v.net == net && !v.parked)));

    host.lock().reconcile_objects(SavedObjectSpace::Interior(9), |_| true);
    let changes = send(&mut world, &[]);
    assert!(changes.iter().all(|(_, m)| !matches!(m, Msg::Gone { .. })));
    assert!(changes.iter().any(|(_, m)| matches!(m, Msg::Vehicle(v) if v.net == net && v.parked)));
    world.resource_mut::<Tables>().names.insert(2, "joining".into());
    let joined = send(&mut world, &[]);
    assert!(joined.iter().any(|(to, m)| *to == 2 && matches!(m, Msg::Vehicle(v)
        if v.net == net && v.parked && v.space == Some(outside) && v.paint.is_some())));
    assert!(joined.iter().any(|(to, m)| *to == 2 && matches!(m, Msg::Dents { net: n, dents } if *n == net && dents.len() == 1)));

    for spot in [(9, [1., 200., 50.]), (5, [5000.; 3])] {
        world.resource_mut::<Tables>().spots.insert(1, spot);
        send(&mut world, &[Msg::Open { net }]);
        assert_eq!(host.test_trunk_id(t), None);
    }
    world.resource_mut::<Tables>().spots.insert(1, (5, [1., 100., 50.]));
    let opened = send(&mut world, &[Msg::Open { net }]);
    assert!(opened.contains(&(1, Msg::Trunk { net, items: vec![(item.0, 3)] })));
    let trunk = host.test_trunk_id(t).unwrap();
    let taken = send(&mut world, &[Msg::Take { net, req: 1, base: item.0, count: 1 }]);
    assert!(taken.contains(&(1, Msg::Granted { req: 1, count: 1 })));
    host.lock().reconcile_objects(outside, |_| true);
    send(&mut world, &[Msg::Ack { req: 1 }]);
    assert_eq!(host.test_trunk_id(t), Some(trunk));
    assert_eq!(world.resource_mut::<crate::sim::SimState>().world.item_count(FormId(trunk), item).unwrap(), 2);

    host.lock().reconcile_objects(SavedObjectSpace::Interior(9), |_| true);
    send(&mut world, &[]);
    let put = send(&mut world, &[Msg::Put { net, req: 2, base: item.0, count: 1 }]);
    assert!(put.contains(&(1, Msg::Granted { req: 2, count: 1 })));
    host.lock().apply_command(own.clone(), Phase2dCommand::HoldObject { token: t, held: true });
    assert!(host.coop_token(net).is_none());
    let withdrawn = send(&mut world, &[Msg::Ack { req: 2 }]);
    assert!(withdrawn.contains(&(game::EVERYONE, Msg::Gone { net })));
    host.lock().apply_command(own.clone(), Phase2dCommand::HoldObject { token: t, held: false });
    let reopened = send(&mut world, &[Msg::Open { net }]);
    assert!(reopened.contains(&(1, Msg::Trunk { net, items: vec![(item.0, 3)] })));
    assert_eq!(host.test_trunk_id(t), Some(trunk));
    // A journal offer made while the trunk exists is still reversible.
    // Despawn after the menu closes but before the acceptance arrives.
    use crate::coop_vehicles::TrunkPacket;
    world.resource_mut::<Tables>().trunk_peers.push(1);
    let extra = fnv_sim::inventory::Extra { mods: 3, condition: Some(0.4), magazine: Some(5), ..default() };
    // A guest with the journal hears which of them are worn or modded, before their count.
    world.resource_mut::<crate::sim::SimState>().world.add_item_extra(FormId(trunk), item, 1, extra).unwrap();
    let told: Vec<_> = send(&mut world, &[]).into_iter().filter(|(to, m)| *to == 1 && matches!(m, Msg::Trunk { .. } | Msg::TrunkGroups { .. })).map(|m| m.1).collect();
    let worn = nvf_coop::loot::Worn::new(extra.condition, extra.mods);
    assert_eq!(told, [Msg::TrunkGroups { net, items: vec![(item.0, worn, 1)] }, Msg::Trunk { net, items: vec![(item.0, 4)] }]);
    let ask = CoopVehicles::test_store(net, host.trunk_identity(net).unwrap(), item, extra);
    let offer = send(&mut world, &[ask, Msg::Close { net }]);
    let accept = offer.into_iter().find_map(|(to, m)| match m {
        Msg::Journal(TrunkPacket::Ready(id, ticket)) if to == 1 && ticket != 0 =>
            Some(Msg::Journal(TrunkPacket::Accept(id, ticket))),
        _ => None,
    }).unwrap();
    host.lock().retire_vehicle(t);
    let retired = send(&mut world, std::slice::from_ref(&accept));
    assert!(retired.contains(&(game::EVERYONE, Msg::Gone { net })));
    for replies in [retired, send(&mut world, &[accept])] {
        assert!(replies.iter().any(|(to, m)| *to == 1
            && matches!(m, Msg::Journal(TrunkPacket::Decision(_, _, groups, _)) if groups.is_empty())));
    }
    assert!(!send(&mut world, &[]).contains(&(game::EVERYONE, Msg::Gone { net })));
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
    persistent(&guest, &own, 3, "right");
    let own_left = persistent(&guest, &own, 4, "left");
    guest.set_coop_guest_mode(true);
    for rec in &heard_from(&host) {
        assert!(matches!(guest.coop_apply_host_vehicle(rec), CoopBind::Proxy(_)));
    }
    let left = persistent(&guest, &own, 5, "left");
    persistent(&guest, &own, 6, "right");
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
    let kept: Vec<_> = guest.build_save_section(&sim).unwrap().vehicles.into_iter()
        .map(|v| (v.pos[0], v.object.unwrap().data.unwrap())).collect();
    assert_eq!(kept, [(3.0, "initial-3".into()), (4.0, "initial-4".into())], "its own, not the host's");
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
    assert_eq!(guest.lock().vehicles[&own_left].last_state.pos[0], 4.0);
}

/// A host's and a guest's game that each had a vehicle "both" before they met, the guest's
/// with a trunk that was opened, and the guest in the host's game. The guest's own handle.
fn both_have_one() -> (Phase2dBridge, Phase2dBridge, crate::sim::SimState, HandleToken) {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let item = FormId(0x1234);
    sim.forms.upsert_runtime_base(misc_item(item));
    let own = owner("objects");
    let (host, guest) = (Phase2dBridge::new(), Phase2dBridge::new());
    define(&host, &own, true);
    define(&guest, &own, true);
    persistent(&host, &own, 1, "both");
    let mine = persistent(&guest, &own, 2, "both");
    let trunk = ensure_vehicle_trunk(&guest, &mut sim, mine, None).unwrap();
    sim.world.add_item(trunk, item, 3).unwrap();
    guest.lock().vehicles.get_mut(&mine).unwrap().seats[0] = Some(PLAYER_REF);
    guest.set_coop_guest_mode(true);
    guest.coop_apply_host_vehicle(&heard_from(&host)[0]);
    (host, guest, sim, mine)
}

fn release(b: &Phase2dBridge, own: &OwnerScope, token: HandleToken, kind: fnv_codemod::owned_handles::HandleKind) {
    let resource = fnv_codemod::owned_handles::OwnedResource::new(kind, 0);
    b.lock().apply_scope(ScopeEvent::HandlesReleased { owner: own.clone(), released: vec![(token, resource)] });
}

#[test]
fn a_guests_mod_finds_and_takes_the_hosts_object_beside_its_own_of_the_same_id() {
    let own = owner("objects");
    let (host, guest, _, mine) = both_have_one();
    let net = heard_from(&host)[0].net;
    let proxy = guest.coop_token(net).unwrap();
    assert_ne!(proxy, mine);
    assert_eq!(guest.object_data(&own, "both").as_deref(), Some("initial-1"), "the host's");
    assert_eq!(guest.object_kind(&own, "both"), Some("vehicle"));
    assert!(guest.parked_objects(&own).is_empty());
    assert_eq!(guest.local_seat(&own, mine), None, "nobody rides in what is not there");

    assert_eq!(guest.validate_object_spawn(&own, "both"), Ok(()));
    let copy = persistent(&guest, &own, 3, "both");
    assert_eq!(guest.coop_token(net), Some(copy));
    assert!(guest.validate_object_spawn(&own, "both").is_err(), "once");
    let shown = guest.vehicles_snapshot();
    assert_eq!(shown.iter().map(|v| (v.token, v.pos[0])).collect::<Vec<_>>(), [(copy, 1.0)]);
    assert!(guest.get_vehicle_state(&own, mine).is_err());
    assert_eq!(guest.lock().vehicles[&mine].last_state.pos[0], 2.0, "its own is untouched");

    // The host's goes and one of that ID comes again: the mod's copy stands for it, not its own.
    assert!(guest.coop_remove_host_vehicle(net));
    assert_eq!(guest.object_kind(&own, "both"), None);
    let again = CoopVehicle { net: net + 50, ..heard_from(&host).remove(0) };
    assert_eq!(guest.coop_apply_host_vehicle(&again), CoopBind::Bound(copy));

    // The same on a guest whose own is only in its save, of another kind.
    let saved = SavedCodemodVehicle {
        mod_id: "objects".into(),
        vehicle_key: "mesh".into(),
        rot: [0.0, 0.0, 0.0, 1.0],
        object: Some(SavedObject {
            kind: fnv_save::SavedObjectKind::Mesh { asset: "assets/mesh.glb".into(), scale: 1.0 },
            ..guest.lock().vehicles[&mine].object.clone().unwrap()
        }),
        ..Default::default()
    };
    guest.restore_from_save(Some(CodemodVehiclesSection {
        version: CodemodVehiclesSection::CURRENT_VERSION,
        vehicles: vec![saved.clone()],
        ..Default::default()
    }));
    define(&guest, &own, true);
    assert_eq!(guest.object_kind(&own, "both"), None);
    guest.coop_apply_host_vehicle(&again);
    assert_eq!(guest.object_kind(&own, "both"), Some("vehicle"));
    let copy = persistent(&guest, &own, 4, "both");
    assert_eq!(guest.coop_token(again.net), Some(copy));
    guest.set_coop_guest_mode(false);
    assert_eq!(guest.lock().saved_vehicles, [saved]);
}

#[test]
fn a_guest_who_leaves_has_its_own_object_back_once() {
    let own = owner("objects");
    let (host, guest, sim, mine) = both_have_one();
    let home = guest.build_save_section(&sim).unwrap();
    let copy = persistent(&guest, &own, 3, "both");
    guest.set_remote_vehicle_pose(copy, [540.0, 600.0, 70.0], [0.0, 0.0, 0.0, 1.0], 20.0);
    guest.coop_set_dents(heard_from(&host)[0].net, &[Dent { local_pos: [0.0, 84.0, 0.0], normal_local: [0.0, 1.0, 0.0], radius: 20.0, depth: 4.0 }]);
    guest.set_vehicle_paint(mine, Some(crate::vehicle_custom::VehiclePaintSpec::new([9, 9, 9], 1, None, None)));
    guest.set_coop_guest_mode(false);
    let back = guest.vehicles_snapshot();
    assert_eq!(back.iter().map(|v| (v.token, v.pos[0])).collect::<Vec<_>>(), [(mine, 2.0)]);
    assert!(back[0].seats.iter().all(|s| s.occupant.is_none()));
    assert_eq!(guest.drain_finished_handles(), [(own.clone(), copy)], "the mod hears that its copy is gone");
    assert_eq!(guest.object_data(&own, "both").as_deref(), Some("initial-2"));
    assert!(guest.validate_object_spawn(&own, "both").is_err());
    assert_eq!(guest.build_save_section(&sim).unwrap(), home);
}

#[test]
fn a_guests_saves_hold_its_own_object_though_its_mod_lets_go_of_it() {
    use fnv_codemod::owned_handles::HandleKind;
    let own = owner("objects");
    // With the trunk read before the mod lets go, and in the same frame.
    for read_first in [true, false] {
        let (_host, guest, mut sim, mine) = both_have_one();
        let home = guest.build_save_section(&sim).unwrap();
        assert_eq!(home.vehicles.len(), 1);
        assert_eq!(home.vehicles[0].trunk_items, [SavedVehicleTrunkItem { item: 0x1234, count: 3, ..Default::default() }]);
        let copy = persistent(&guest, &own, 3, "both");
        assert_eq!(guest.build_save_section(&sim).unwrap(), home);
        if read_first {
            guest.keep_own_trunks(&sim);
        }
        let trunk = guest.test_trunk_id(mine).unwrap();
        release(&guest, &own, mine, HandleKind::Vehicle);
        assert_eq!(guest.build_save_section(&sim).unwrap(), home);
        guest.keep_own_trunks(&sim);
        // Its trunk is cleaned up with the vehicle.
        sim.world.remove_item(FormId(trunk), FormId(0x1234), 3).unwrap();
        assert_eq!(guest.build_save_section(&sim).unwrap(), home);
        release(&guest, &own, copy, HandleKind::Vehicle);
        assert_eq!(guest.build_save_section(&sim).unwrap(), home);

        guest.set_coop_guest_mode(false);
        assert_eq!(guest.build_save_section(&sim).unwrap(), home, "read {read_first}");
        assert!(guest.vehicles_snapshot().is_empty());
        assert_eq!(guest.parked_objects(&own).len(), 1);
        let mine = persistent(&guest, &own, 4, "both");
        assert_eq!(guest.lock().vehicles[&mine].last_state.pos[0], 2.0);
        assert!(guest.parked_objects(&own).is_empty());
        assert_eq!(guest.build_save_section(&sim).unwrap(), home);
    }
}

/// The link is lost while the player sits in the host's vehicle, and once more with the mod
/// started again meanwhile.
#[test]
fn a_guest_who_loses_the_link_loses_nothing_of_its_own() {
    let own = owner("objects");
    for reload in [false, true] {
        let (_host, guest, sim, mine) = both_have_one();
        let nameless = [70.0; 3];
        guest.set_coop_guest_mode(false);
        let plain = spawn(&guest, &own, 9);
        guest.test_set_vehicle_pose(plain, nameless, [0.0, 0.0, 0.0, 1.0]);
        let home = guest.build_save_section(&sim).unwrap();
        assert_eq!(home.vehicles.len(), 2);

        guest.set_coop_guest_mode(true);
        let host = Phase2dBridge::new();
        define(&host, &own, true);
        persistent(&host, &own, 1, "both");
        spawn(&host, &own, 2);
        for rec in heard_from(&host) {
            guest.coop_apply_host_vehicle(&rec);
        }
        assert_ne!(guest.lock().vehicles[&plain].last_state.pos, nameless, "it stands for the host's");
        let copy = persistent(&guest, &own, 3, "both");
        guest.sync_remote_seats(copy, &[Some(PLAYER_REF)]);
        if reload {
            guest.lock().apply_scope(ScopeEvent::OwnerRetired {
                owner: own.clone(),
                reason: fnv_codemod::RetireReason::Reload,
                targets: vec![],
                released: vec![],
            });
            guest.keep_own_trunks(&sim);
            define(&guest, &own, true);
            // It takes its nameless record again, and is shown as the host's.
            spawn(&guest, &own, 10);
            for rec in heard_from(&host) {
                guest.coop_apply_host_vehicle(&rec);
            }
        }
        assert_eq!(guest.build_save_section(&sim).unwrap(), home);

        guest.set_coop_guest_mode(false);
        let mut kept = guest.build_save_section(&sim).unwrap();
        kept.vehicles.sort_by_key(|v| v.object.is_none());
        assert_eq!(kept, home, "reload {reload}");
        assert!(guest.player_seat_info().is_none());
        assert_eq!(guest.lock().vehicles.contains_key(&mine), !reload);
    }
}

#[test]
fn a_guests_own_mesh_stays_out_while_its_mod_shows_the_hosts() {
    use fnv_codemod::owned_handles::HandleKind;
    use fnv_codemod::phase2a::{MeshInstanceSpec, MeshTransform};
    let own = owner("objects");
    let play = crate::script_draw::tests::play_over(&[]);
    let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let b = Phase2dBridge::new();
    let bind = |raw: u64, x: f32| {
        let token = HandleToken::new(raw).unwrap();
        let spec = MeshInstanceSpec {
            asset: "assets/ride.glb".into(),
            transform: MeshTransform { translation: [x, 0.0, 0.0], rotation: [0.0, 0.0, 0.0, 1.0], scale: 1.0 },
            tint: None,
            visible: true,
        };
        b.lock().apply_command(own.clone(), Phase2dCommand::BindObject {
            token, persist_id: "ride".into(), data: Some(format!("at {x}")), spec: ObjectSpec::Mesh(spec),
        });
        b.lock().doors.configure(own.clone(), token, true, 4.0);
        token
    };
    let mine = bind(1, 5.0);
    let home = b.build_save_section(&sim).unwrap();
    b.set_coop_guest_mode(true);
    assert!(b.validate_object_spawn(&own, "ride").is_err(), "the host has none yet");
    b.receive_object_data("objects".into(), "ride".into(), Some("the host's".into()));
    assert_eq!(b.validate_object_spawn(&own, "ride"), Ok(()));
    let copy = bind(2, 90.0);
    assert_eq!(b.object_data(&own, "ride").as_deref(), Some("the host's"));
    b.receive_mount_position(|key| key == "object:objects/ride", [80.0, 0.0, 0.0]);
    assert_eq!(b.lock().guest_positions.keys().copied().collect::<Vec<_>>(), [copy]);
    assert_eq!(b.build_save_section(&sim).unwrap(), home);
    b.set_coop_guest_mode(false);
    assert_eq!(b.lock().bindings.keys().copied().collect::<Vec<_>>(), [mine]);
    assert_eq!(b.object_data(&own, "ride").as_deref(), Some("at 5"));
    assert_eq!(b.build_save_section(&sim).unwrap(), home);

    // Let go of during a visit: saved as it was, and taken again after it.
    b.set_coop_guest_mode(true);
    release(&b, &own, mine, HandleKind::MeshInstance);
    assert_eq!(b.build_save_section(&sim).unwrap(), home);
    b.set_coop_guest_mode(false);
    assert_eq!(b.build_save_section(&sim).unwrap(), home);
    let again = bind(3, 700.0);
    assert!(b.lock().bindings.contains_key(&again));
    assert_eq!(b.build_save_section(&sim).unwrap(), home);
}

fn misc_item(id: FormId) -> BaseForm {
    use fnv_sim::forms::{Item, ItemKind};
    BaseForm {
        id, sig: *b"MISC", edid: None, name: Some("Scrap Metal".into()), script: None, prompt: None, voice_filter: false,
        data: BaseData::Item(Item { kind: ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5),
            slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
            armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None,
            weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false,
            thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None,
            cant_be_taken: false, modulates_voice: false, weapon_traits: None }),
    }
}

/// Named and nameless vehicles, one with a trunk that was opened, joined before and after
/// the save was read back.
#[test]
fn a_guest_saves_its_own_vehicles_and_trunks_whatever_the_host_does_to_them() {
    let play = crate::script_draw::tests::play_over(&[]);
    let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
    let item = FormId(0x1234);
    sim.forms.upsert_runtime_base(misc_item(item));
    let own = owner("objects");
    let (host, guest) = (Phase2dBridge::new(), Phase2dBridge::new());
    define(&host, &own, true);
    define(&guest, &own, true);
    persistent(&host, &own, 1, "both");
    persistent(&host, &own, 2, "theirs");
    spawn(&host, &own, 3);
    let both = persistent(&guest, &own, 4, "both");
    let nameless = spawn(&guest, &own, 5);
    guest.test_set_vehicle_pose(nameless, [7.0; 3], [0.0, 0.0, 0.0, 1.0]);
    let trunk = ensure_vehicle_trunk(&guest, &mut sim, both, None).unwrap();
    sim.world.add_item(trunk, item, 3).unwrap();
    let home = guest.build_save_section(&sim).unwrap();
    assert_eq!(home.vehicles.len(), 2);
    assert_eq!(home.vehicles[0].trunk_items, [SavedVehicleTrunkItem { item: item.0, count: 3, ..Default::default() }]);

    guest.set_coop_guest_mode(true);
    for rec in heard_from(&host) {
        guest.coop_apply_host_vehicle(&rec);
    }
    assert_eq!(guest.lock().vehicles[&nameless].last_state.pos[0], 100.0, "it shows the host's");
    for _ in 0..2 {
        assert_eq!(guest.build_save_section(&sim).as_ref(), Some(&home));
    }

    // A save read back once the link to a host is there is the guest's own too.
    guest.restore_from_save(Some(home.clone()));
    define(&guest, &own, true);
    persistent(&guest, &own, 6, "both");
    spawn(&guest, &own, 7);
    for rec in heard_from(&host) {
        guest.coop_apply_host_vehicle(&rec);
    }
    assert_eq!(guest.build_save_section(&sim).as_ref(), Some(&home));
    // So they are when the mod that made them starts again meanwhile.
    guest.lock().apply_scope(ScopeEvent::OwnerRetired {
        owner: own,
        reason: fnv_codemod::RetireReason::Reload,
        targets: vec![],
        released: vec![],
    });
    assert_eq!(guest.build_save_section(&sim).as_ref(), Some(&home));
}

/// A truck through the Freeside North gate was sent back: after the travel the step's end
/// put the driver back in the seat at the place left, so the arrival's cells unloaded and
/// no landing spot had collision.
#[test]
fn a_driver_waits_at_the_arrival_while_a_gate_trip_is_under_way() {
    use crate::phys::PhysState;
    use bevy::ecs::message::Messages;
    const TRUCK: [f32; 3] = [-9400.0, 111875.0, 4337.0];
    const ARRIVAL: [f32; 3] = [8288.0, 6896.0, 1019.41];
    let b = Phase2dBridge::new();
    let own = owner("objects");
    define(&b, &own, false);
    let t = persistent(&b, &own, 1, "truck");
    b.test_set_vehicle_pose(t, TRUCK, [0.0, 0.0, 0.0, 1.0]);
    b.engine_mount_actor(t, 0, PLAYER_REF).unwrap();
    let mut world = World::new();
    world.insert_resource(b.clone());
    world.init_resource::<crate::furniture::PlayerSeat>();
    world.insert_resource(crate::player::Player {
        heading: 0.0,
        pitch: 0.0,
        eye_height: 0.0,
        feet: TRUCK,
        body_eye: None,
        body_view: None,
        placed: None,
    });
    let mut phys = PhysState::default();
    let cell = phys.cell_at(TRUCK);
    phys.cells.insert(cell, Default::default());
    phys.place_player(TRUCK, 60.0, 1000.0);
    world.insert_resource(phys);
    world.insert_resource(Time::<()>::default());
    world.insert_resource(State::new(crate::PlayState::Playing));
    world.init_resource::<NextState<crate::PlayState>>();
    world.init_resource::<Messages<crate::OpenContainer>>();
    world.run_system_once(pre_physics_vehicles).unwrap();
    world.run_system_once(post_physics_vehicles).unwrap();
    let seated = world.resource::<crate::player::Player>().feet;
    assert!((seated[0] - TRUCK[0]).abs() < 200.0, "in the truck: {seated:?}");

    // The gate's travel: the player is put at the arrival, the truck not yet.
    b.lock().doors.depart_for_test(
        t,
        crate::Travel {
            world: Some(0x0012_D94D),
            interior: None,
            feet: ARRIVAL,
            heading_deg: -139.3,
            pitch_deg: None,
        },
    );
    world.resource_mut::<PhysState>().place_player(ARRIVAL, 60.0, 1000.0);
    world.resource_mut::<crate::furniture::PlayerSeat>().travelled();
    for _ in 0..3 {
        world.run_system_once(post_physics_vehicles).unwrap();
        assert_eq!(world.resource::<crate::player::Player>().feet, ARRIVAL);
        let body = world.resource::<PhysState>().player.as_ref().unwrap().feet;
        assert!((body[0] - ARRIVAL[0]).abs() < 1.0 && (body[1] - ARRIVAL[1]).abs() < 1.0, "{body:?}");
        world.run_system_once(pre_physics_vehicles).unwrap();
        assert_eq!(world.resource::<crate::furniture::PlayerSeat>().hold, Some(ARRIVAL));
    }
}

fn away_fixture() -> (World, Phase2dBridge, OwnerScope, HandleToken, u32) {
    let b = Phase2dBridge::new();
    let own = owner("islands");
    define(&b, &own, false);
    let t = persistent(&b, &own, 1, "one");
    let mut world = vehicle_world(&b);
    let play = crate::script_draw::tests::play_over(&[]);
    world.insert_resource(crate::sim::SimState::new(play.lo, play.schema, play.index));
    world.insert_resource(play);
    world.insert_resource(crate::coop_tables::Tables { on: true, host: true, ..default() });
    world.init_resource::<crate::phys::PhysState>();
    world.init_resource::<crate::phys::StagedPhys>();
    world.init_resource::<Time>();
    world.init_resource::<Messages<crate::OpenContainer>>();
    world.init_resource::<NextState<crate::PlayState>>();
    world.insert_resource(State::new(crate::PlayState::Playing));
    away_road(&mut world.resource_mut::<crate::phys::PhysState>());
    b.engine_mount_actor(t, 0, 42).unwrap();
    b.bind_remote_rider(t, 1, 42);
    world.run_system_once(pre_physics_vehicles).unwrap();
    let pid = b.lock().vehicles[&t].phys_id;
    (world, b, own, t, pid)
}

fn away_road(p: &mut crate::phys::PhysState) {
    for (x, y) in crate::phys::cells::wanted((0, 0)) {
        p.cells.insert(crate::phys::cells::PhysCell::Exterior(x, y), default());
    }
}

fn away_travel(world: &mut World, to: crate::Location) {
    let d = world.resource::<crate::PlayWorld>().0;
    assert!(world.resource_mut::<crate::phys::PhysState>().travel_cars(&d, to, [5.; 3]));
}

#[test]
fn away_walk_indoors_and_back_keeps_momentum_telemetry_and_seat() {
    use crate::phys::PhysState;
    let (mut w, b, own, t, pid) = away_fixture();
    let id = w.resource::<PhysState>().instance;
    assert_eq!(b.body_owner(pid), Some((t, id)));
    {
        let mut p = w.resource_mut::<PhysState>();
        assert_eq!(p.other_worlds(None).count(), 0);
        assert!(p.world.apply_vehicle_hit_response(pid, [2., 0., 0.], [0., 0., 0.2]));
    }
    away_travel(&mut w, crate::Location { world: 0, interior: Some(9) });
    b.lock().apply_command(own.clone(), Phase2dCommand::ApplyForce {
        token: t, force: [9000., 0., 0.], local_point: [0.; 3],
    });
    b.lock().apply_command(own, Phase2dCommand::ApplyTorque { token: t, torque: [0., 0., 200.] });
    w.run_system_once(pre_physics_vehicles).unwrap();
    let drawn;
    let before = {
        let mut main = w.resource_mut::<PhysState>();
        assert!(main.world.vehicle_state(pid).is_none());
        let p = main.owner_mut(None, id).unwrap();
        assert!(p.player.is_none());
        assert_eq!(p.world.driven_vehicle_anchors().len(), 2);
        p.world.step();
        // The driver is shown the pose between the last two steps, as in the host's place.
        drawn = p.world.drawn_vehicle_pose(pid, p.draw_alpha()).unwrap();
        p.world.vehicle_state(pid).unwrap()
    };
    assert!(before.linear_vel[0] > 0.);
    w.run_system_once(post_physics_vehicles).unwrap();
    {
        let st = b.lock();
        let state = &st.vehicles[&t].last_state;
        assert_eq!((state.pos, state.rot), drawn);
        assert_eq!(state.linear_vel, before.linear_vel);
    }
    assert_eq!(b.lock().vehicles[&t].seats[0], Some(42));
    assert!(b.render_snapshot().is_empty());
    assert!(w.resource::<crate::furniture::PlayerSeat>().hold.is_none());
    away_travel(&mut w, crate::Location { world: 0, interior: None });
    w.run_system_once(pre_physics_vehicles).unwrap();
    let mut main = w.resource_mut::<PhysState>();
    assert_eq!(main.instance, id);
    assert_eq!(main.other_worlds(None).count(), 0);
    let after = main.world.vehicle_state(pid).unwrap();
    assert_eq!((before.pos, before.linear_vel, before.angular_vel), (after.pos, after.linear_vel, after.angular_vel));
    assert_eq!(b.body_owner(pid), Some((t, id)));
}

#[test]
fn away_move_waits_for_road_then_commits_once_and_ignores_stale_work() {
    use crate::phys::PhysState;
    let (mut w, b, own, t, pid) = away_fixture();
    let old = w.resource::<PhysState>().instance;
    let pos = [250., 250., 100.];
    b.lock().apply_command(own.clone(), Phase2dCommand::SetPose {
        token: t, pos, rot: None, world: Some(8),
    });
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert_eq!(b.body_owner(pid), Some((t, old)));
    assert_eq!(b.lock().vehicles[&t].object.as_ref().unwrap().space, Some(SavedObjectSpace::Exterior(0)));
    let new = {
        let mut main = w.resource_mut::<PhysState>();
        let p = main.other_worlds(None).next().unwrap();
        assert!(p.world.vehicle_state(pid).is_none());
        away_road(p);
        p.instance
    };
    b.set_remote_driver_controls(t, VehicleControls { throttle: 1., ..default() });
    b.lock().apply_command(own, Phase2dCommand::ApplyForce { token: t, force: [99.; 3], local_point: [0.; 3] });
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert_eq!(b.body_owner(pid), Some((t, new)));
    {
        let st = b.lock();
        let v = &st.vehicles[&t];
        assert!(v.teleport.is_none() && v.pending_forces.is_empty() && v.remote_controls.is_none());
        assert_eq!(v.seats[0], Some(42));
        assert_eq!(v.object.as_ref().unwrap().space, Some(SavedObjectSpace::Exterior(8)));
    }
    let save = b.build_save_section(w.resource::<crate::sim::SimState>()).unwrap();
    assert_eq!(save.vehicles.len(), 1);
    assert_eq!(save.vehicles[0].pos, pos);
    b.lock().pending_despawn_phys.extend([(old, t, pid), (new, HandleToken::new(99).unwrap(), pid)]);
    w.run_system_once(pre_physics_vehicles).unwrap();
    {
        let mut main = w.resource_mut::<PhysState>();
        assert!(main.world.vehicle_state(pid).is_none());
        let p = main.owner_mut(None, new).unwrap();
        assert!(p.world.vehicle_state(pid).is_some());
        assert_eq!(p.world.driven_vehicle_anchors().len(), 2);
    }
    b.lock().retire_vehicle(t);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(w.resource_mut::<PhysState>().owner_mut(None, new).unwrap().world.vehicle_state(pid).is_none());
}

#[test]
fn away_rejected_insertion_preserves_source_and_its_record() {
    use crate::phys::PhysState;
    let (mut w, b, _, t, pid) = away_fixture();
    let d = w.resource::<crate::PlayWorld>().0;
    let mut main = w.resource_mut::<PhysState>();
    let from = main.instance;
    let before = main.world.vehicle_state(pid).unwrap();
    let to = main.pin_car(None, &d, 8, before.pos).unwrap();
    away_road(main.owner_mut(None, to).unwrap());
    let request = worlds::Move { from, to: 8, pos: before.pos, rot: [f32::NAN; 4] };
    assert!(!b.lock().commit_car_move(&mut main, None, t, request, to));
    assert_eq!(b.body_owner(pid), Some((t, from)));
    assert_eq!(main.world.vehicle_state(pid).unwrap().pos, before.pos);
    assert!(main.owner_mut(None, to).unwrap().world.vehicle_state(pid).is_none());
    assert_eq!(b.lock().vehicles[&t].object.as_ref().unwrap().space, Some(SavedObjectSpace::Exterior(0)));
}

#[test]
fn away_coupled_anonymous_trailer_stays_in_solver_and_refuses_split() {
    use crate::phys::PhysState;
    let (mut w, b, own, tractor, pid) = away_fixture();
    let trailer = spawn(&b, &own, 2);
    let hitch = HandleToken::new(3).unwrap();
    b.lock().apply_command(own.clone(), Phase2dCommand::AttachVehicleJoint {
        token: hitch, spec: VehicleJointSpec {
            kind: VehicleJointKind::Hitch, vehicle_a: tractor,
            target: VehicleJointTarget::Vehicle(trailer),
            anchor_a: [0., -90., 0.], anchor_b: [0., 90., 0.],
            rest_length: 0., break_force: 0., winch_speed: 0.,
        },
    });
    w.run_system_once(pre_physics_vehicles).unwrap();
    let id = w.resource::<PhysState>().instance;
    assert_eq!(b.lock().joints[&hitch].body, Some(id));
    away_travel(&mut w, crate::Location { world: 2, interior: None });
    b.lock().apply_command(own, Phase2dCommand::SetPose {
        token: tractor, pos: [100.; 3], world: Some(2), rot: None,
    });
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert_eq!(b.body_owner(pid), Some((tractor, id)));
    assert_eq!(b.lock().vehicles[&trailer].body, Some(id));
    assert_eq!(b.lock().vehicles[&trailer].origin, Some(0));
    assert_eq!(b.lock().joints[&hitch].body, Some(id));
    b.lock().retire_vehicle(trailer);
    w.run_system_once(pre_physics_vehicles).unwrap();
    let mut main = w.resource_mut::<PhysState>();
    let p = main.owner_mut(None, id).unwrap();
    assert!(!p.world.remove_vehicle_joint(hitch.get()));
    assert!(p.world.vehicle_state(pid).is_some());
}

#[test]
fn away_a_move_with_the_host_aboard_is_the_hosts_own_trip() {
    let (_w, b, own, t, _) = away_fixture();
    let to = |world| Phase2dCommand::SetPose { token: t, pos: [9.; 3], rot: None, world: Some(world) };
    b.lock().apply_command(own.clone(), to(2));
    assert!(b.lock().vehicles[&t].crossing.is_some(), "a friend alone waits for the ground there");
    b.engine_dismount_actor(t, 42).unwrap();
    b.engine_mount_actor(t, 0, PLAYER_REF).unwrap();
    b.lock().apply_command(own, to(2));
    let st = b.lock();
    assert!(st.vehicles[&t].crossing.is_none());
    assert_eq!(st.vehicles[&t].last_state.pos, [9.; 3]);
}

#[test]
fn away_guest_transition_removes_authority_and_cancels_transfer() {
    use crate::phys::PhysState;
    let (mut w, b, own, t, pid) = away_fixture();
    let id = w.resource::<PhysState>().instance;
    away_travel(&mut w, crate::Location { world: 2, interior: None });
    w.run_system_once(pre_physics_vehicles).unwrap();
    b.lock().apply_command(own, Phase2dCommand::SetPose {
        token: t, pos: [10.; 3], world: Some(7), rot: None,
    });
    b.set_coop_guest_mode(true);
    w.run_system_once(pre_physics_vehicles).unwrap();
    let mut p = w.resource_mut::<PhysState>();
    assert!(p.owner_mut(None, id).unwrap().world.vehicle_state(pid).is_none());
    assert!(p.world.vehicle_state(pid).is_none());
    assert_eq!(p.other_worlds(None).count(), 1);
    assert!(b.lock().vehicles[&t].crossing.is_none());
}

#[test]
fn away_same_place_teleport_then_park_and_restore_never_targets_the_host() {
    use crate::phys::PhysState;
    let (mut w, b, own, t, pid) = away_fixture();
    let id = w.resource::<PhysState>().instance;
    let world = w.resource::<PhysState>().worldspace;
    away_travel(&mut w, crate::Location { world: 3, interior: None });
    let at = [111., 222., 333.];
    b.lock().apply_command(own, Phase2dCommand::SetPose { token: t, pos: at, rot: None, world: None });
    assert!(b.road_target(t.get(), world, at).is_none());
    w.run_system_once(pre_physics_vehicles).unwrap();
    {
        let mut main = w.resource_mut::<PhysState>();
        assert!(main.world.vehicle_state(pid).is_none());
        let p = main.owner_mut(None, id).unwrap();
        let actual = p.world.vehicle_state(pid).unwrap().pos;
        assert_eq!(b.road_target(t.get(), world, at), Some(actual));
        assert!(Vec3::from_array(actual).distance(Vec3::from_array(at)) < 0.01);
    }
    b.engine_dismount_actor(t, 42).unwrap();
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.lock().vehicles[&t].parked);
    assert!(w.resource_mut::<PhysState>().owner_mut(None, id).unwrap().world.vehicle_state(pid).is_none());
    b.restore_from_save(None);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(w.resource_mut::<PhysState>().owner_mut(None, id).is_none());
}

#[test]
fn a_guest_can_drive_a_local_car_with_the_stock_prompt_hidden() {
    let (_world, host, own, car, _) = away_fixture();
    host.release_guest_rider(1, [42, 43]);
    host.lock().apply_command(
        own.clone(),
        Phase2dCommand::SetOwner {
            token: car,
            kind: "player".into(),
            id: 0,
            reference: None,
        },
    );
    host.lock().apply_command(
        own.clone(),
        Phase2dCommand::SetUsePrompt {
            token: car,
            prompt: VehicleUsePrompt::None,
        },
    );
    assert_eq!(
        host.lock().vehicles[&car].use_prompt,
        VehicleUsePrompt::None
    );

    let guest = Phase2dBridge::new();
    define(&guest, &own, false);
    guest.set_coop_guest_mode(true);
    let rec = heard_from(&host).remove(0);
    assert_eq!(rec.owner, crate::vehicle_custom::VehicleOwner::Player);
    guest.lock().doors.here = Some(rec.space.expect("host car has a home"));
    assert!(matches!(
        guest.coop_apply_host_vehicle(&rec),
        CoopBind::Proxy(_)
    ));
    let copy = persistent(&guest, &own, 2, "one");
    assert_eq!(guest.seat_net(copy), host.seat_net(car));
    guest.validate_mount(&own, copy, 0, PLAYER_REF).unwrap();
    guest.lock().apply_command(
        own.clone(),
        Phase2dCommand::MountActor {
            token: copy,
            seat_index: 0,
            actor: PLAYER_REF,
        },
    );
    assert_eq!(
        guest.take_guest_seat_requests(),
        [GuestSeatRequest::Enter {
            token: copy,
            preferred_seat: 0,
        }]
    );
    assert_eq!(guest.local_seat(&own, copy), None);

    host.mount_guest(car, 0, 1, 42).unwrap();
    assert_eq!(host.remote_seat(&own, car, 1), Some(0));
    assert!(host.mount_guest(car, 0, 2, 43).is_err());
    assert_eq!(host.remote_seat(&own, car, 2), None);
    guest.sync_remote_seats(copy, &[Some(PLAYER_REF)]);
    assert_eq!(guest.local_seat(&own, copy), Some(0));
}

#[test]
fn a_missing_car_reports_its_own_park_or_hold_without_becoming_a_candidate() {
    let host = Phase2dBridge::new();
    let own = owner("objects");
    define(&host, &own, false);
    let token = persistent(&host, &own, 1, "one");
    let net = host.seat_net(token);
    let reason = || host.inactive_car_reason(|id| id == net);
    assert_eq!(reason(), None);
    host.lock()
        .reconcile_objects(SavedObjectSpace::Exterior(5), |_| true);
    host.lock()
        .reconcile_objects(SavedObjectSpace::Interior(9), |_| true);
    assert_eq!(reason(), Some("vehicle is parked outside the simulation"));
    assert_eq!(host.inactive_car_reason(|id| id != net), None);
    host.lock()
        .apply_command(own, Phase2dCommand::HoldObject { token, held: true });
    assert_eq!(reason(), Some("vehicle is held"));
    assert!(host.vehicles_snapshot().is_empty());
}

#[test]
fn away_walk_back_to_parked_car_wakes_before_boarding() {
    use crate::phys::PhysState;
    let (mut w, b, _, t, pid) = away_fixture();
    let id = w.resource::<PhysState>().instance;
    away_travel(&mut w, crate::Location { world: 3, interior: None });
    b.release_guest_rider(1, [42, 43]);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.lock().vehicles[&t].parked);
    assert!(!b.car_ready_to_board(t));
    let at = b.lock().vehicles[&t].last_state.pos;
    b.road_actors([], vec![(3, at)], 0.1);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(!b.car_ready_to_board(t));
    b.road_actors([], vec![(0, at)], 0.1);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.car_ready_to_board(t));
    assert!(w.resource_mut::<PhysState>().owner_mut(None, id).unwrap().world.vehicle_state(pid).is_some());
    b.engine_mount_actor(t, 0, 42).unwrap();
    assert!(b.engine_mount_actor(t, 0, 44).is_err());
}

#[test]
fn hosting_end_discards_fire_damage_and_flashes_before_solo_or_rehost() {
    let (mut w, b, own, t, _) = away_fixture();
    away_travel(
        &mut w,
        crate::Location {
            world: 0,
            interior: Some(9),
        },
    );
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.vehicle_area(&own, t, "BeginVehicleFire", 31).is_some());
    assert!(b.vehicle_area(&own, t, "DetonateVehicle", 55).is_some());
    assert!(b.vehicle_area(&own, t, "BeginVehicleFire", 32).is_some());
    w.resource_mut::<crate::coop_tables::Tables>().on = false;
    w.run_system_once(pre_physics_vehicles).unwrap();
    for action in [
        "GetVehicleArea",
        "BeginVehicleFire",
        "EndVehicleFire",
        "DetonateVehicle",
    ] {
        assert!(b.vehicle_area(&own, t, action, 55).is_none());
    }
    assert!(b.lock().traffic.fires.is_empty());
    w.resource_mut::<crate::coop_tables::Tables>().on = true;
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.take_detonations().is_empty());
    assert!(b.take_road_flashes().is_empty());
    b.end_road_session();
    assert!(b.vehicle_area(&own, t, "BeginVehicleFire", 0).is_none());
}

#[test]
fn away_anonymous_car_with_a_custom_prompt_wakes_in_its_own_world() {
    let (mut w, b, _, t, _) = away_fixture();
    let at = {
        let mut st = b.lock();
        let v = st.vehicles.get_mut(&t).unwrap();
        v.use_prompt = VehicleUsePrompt::None;
        v.object = None;
        v.origin = Some(0);
        v.last_state.pos
    };
    away_travel(
        &mut w,
        crate::Location {
            world: 3,
            interior: None,
        },
    );
    b.release_guest_rider(1, [42, 43]);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(!b.car_ready_to_board(t));
    b.road_actors([], vec![(0, at)], 0.1);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(b.car_ready_to_board(t));
    assert!(b.lock().vehicles[&t].controls.handbrake);
}

#[test]
fn approach_brakes_a_parked_car_in_the_main_solver() {
    use crate::phys::PhysState;
    let (mut w, b, _, t, _) = away_fixture();
    b.release_guest_rider(1, [42, 43]);
    w.resource_mut::<PhysState>().cells.clear();
    w.run_system_once(pre_physics_vehicles).unwrap();
    let at = {
        let mut st = b.lock();
        let v = st.vehicles.get_mut(&t).unwrap();
        assert!(v.parked);
        v.ai_drive = Some(AiDriveSpec {
            waypoints: vec![[800., 0., 50.]],
            max_speed: 10.,
            loop_route: false,
            arrival_radius: 5.,
            cruise_altitude: None,
        });
        v.remote_controls = Some(VehicleControls {
            throttle: 1.,
            ..default()
        });
        v.last_state.pos
    };
    away_road(&mut w.resource_mut::<PhysState>());
    b.road_actors([], vec![(0, at)], 0.1);
    w.run_system_once(pre_physics_vehicles).unwrap();
    let st = b.lock();
    let v = &st.vehicles[&t];
    assert!(!v.parked && v.controls.handbrake && v.controls.brake == 1.);
    assert!(v.remote_controls.is_none() && v.ai_drive.is_none());
}

#[test]
fn away_one_actor_volume_one_fire_and_one_saved_car() {
    use crate::phys::PhysState;
    let (mut w, b, own, t, _) = away_fixture();
    let id = w.resource::<PhysState>().instance;
    let world = w.resource::<PhysState>().worldspace;
    away_travel(&mut w, crate::Location { world, interior: Some(9) });
    let a = RoadActor { id: 33, world, feet: [5.; 3], dead: false };
    b.road_actors([a, RoadActor { id: 42, ..a }, RoadActor { id: 44, world: world + 1, ..a }], vec![], 0.1);
    w.run_system_once(pre_physics_vehicles).unwrap();
    {
        let mut main = w.resource_mut::<PhysState>();
        assert!(main.world.actor_volume(33).is_none());
        let p = main.owner_mut(None, id).unwrap();
        assert!(p.world.actor_volume(33).is_some());
        assert!(p.world.actor_volume(42).is_none());
        assert!(p.world.actor_volume(44).is_none());
    }
    let center = b.lock().vehicles[&t].solved_pose().unwrap().pos;
    assert_eq!(b.road_target(t.get(), world, center), Some(center));
    assert_eq!(b.road_target(t.get(), world + 1, center), None);
    assert_eq!(b.road_target(t.get(), world, [f32::NAN; 3]), None);
    assert_eq!(b.road_target(t.get(), world, [100_000.; 3]), None);
    let roof = [0., 0., 800.];
    let point = transform_point(
        center,
        b.lock().vehicles[&t].solved_pose().unwrap().rot,
        roof,
    );
    assert_eq!(b.road_target(t.get(), world, point), None);
    b.lock().apply_command(
        own.clone(),
        Phase2dCommand::SetShotBoxes {
            vehicle_key: sample_spec(true).vehicle_key,
            boxes: vec![fnv_codemod::phase2d::ShotBox {
                center: roof,
                half_extents: [25.; 3],
            }],
        },
    );
    assert_eq!(b.road_target(t.get(), world, point), Some(center));
    assert!(b.vehicle_area(&own, t, "BeginVehicleFire", 77).is_some());
    assert!(b.vehicle_area(&own, t, "BeginVehicleFire", 0).is_some());
    b.release_guest_rider(1, [42, 43]);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(!b.car_ready_to_board(t));
    assert_eq!(
        b.mount_guest(t, 0, 1, 42).unwrap_err(),
        "vehicle is on fire"
    );
    assert!(b
        .vehicle_area(&own, t, "DetonateVehicle", 0x25c20)
        .is_some());
    assert!(b
        .vehicle_area(&own, t, "DetonateVehicle", 0x25c20)
        .is_none());
    let blasts = b.take_detonations();
    assert_eq!(blasts.len(), 1);
    assert_eq!(blasts[0].attacker, Some(77));
    assert_eq!(blasts[0].owner, id);
    assert_eq!(blasts[0].victims.keys().copied().collect::<Vec<_>>(), [33]);
    b.road_actors([], Vec::new(), 0.1);
    w.run_system_once(pre_physics_vehicles).unwrap();
    assert!(w.resource_mut::<PhysState>().owner_mut(None, id).is_none_or(|p| p.world.actor_volume(33).is_none()));
    let saved = b.build_save_section(w.resource::<crate::sim::SimState>()).unwrap();
    assert_eq!(saved.vehicles.len(), 1);
    assert_eq!(saved.vehicles[0].object.as_ref().unwrap().space, Some(SavedObjectSpace::Exterior(world)));
    b.restore_from_save(Some(saved));
    assert!(b.take_detonations().is_empty());
    assert!(b.vehicles_snapshot().iter().all(|v| v.seats.iter().all(|s| s.occupant.is_none())));
}

#[test]
fn away_solo_and_host_local_seat_leave_no_car_world() {
    use crate::phys::PhysState;
    let (mut w, b, _, t, pid) = away_fixture();
    b.engine_dismount_actor(t, 42).unwrap();
    b.engine_mount_actor(t, 0, PLAYER_REF).unwrap();
    let d = w.resource::<crate::PlayWorld>().0;
    for on in [true, false] {
        w.resource_mut::<crate::coop_tables::Tables>().on = on;
        w.run_system_once(pre_physics_vehicles).unwrap();
        let mut p = w.resource_mut::<PhysState>();
        assert!(!p.travel_cars(&d, crate::Location { world: 2, interior: None }, [0.; 3]));
        assert!(p.world.vehicle_state(pid).is_some());
        assert_eq!(p.other_worlds(None).count(), 0);
    }
}
