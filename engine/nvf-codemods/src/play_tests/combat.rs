use crate::hooks_impl::combat_hooks_from_p4b;
use fnv_sim::FormId;
use nvf_play::combat::codemod_test_support::{check_delayed, check_impacts, vehicle_hits};

fn vehicle_bridge() -> crate::codemod_p4b::Phase4bBridge {
    let bridge = crate::codemod_p4b::Phase4bBridge::new();
    bridge.bind_vehicle_ref(fnv_codemod::owned_handles::HandleToken::new(11).unwrap(), vehicle_hits::REFERENCE);
    bridge.bind_vehicle_body(vehicle_hits::BODY, vehicle_hits::REFERENCE);
    bridge
}

fn vehicle_with_part() -> (crate::codemod_p4b::Phase4bBridge, fnv_codemod::owned_handles::HandleToken) {
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase4b::{Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget};

    let bridge = vehicle_bridge();
    let part = HandleToken::new(21).unwrap();
    bridge.execute(Phase4bCommand::RegisterVatsPart {
        owner: OwnerScope::new(SessionEpoch(1), "owner", InstanceGeneration(1), TierKind::Gameplay),
        token: part,
        target: VatsTarget::Vehicle(HandleToken::new(11).unwrap()),
        spec: VatsPartSpec {
            part_id: "tire".into(),
            display_name: "Tire".into(),
            bone_or_node: "Wheel".into(),
            local_offset: [0.0; 3],
            hit_radius: 20.0,
            hit_chance_mod: 0.0,
            damage_mult: 2.5,
            max_hp: 100.0,
            destructible: true,
        },
    }).unwrap();
    (bridge, part)
}

#[test]
fn ordinary_chassis_hit_does_not_damage_the_query_weakpoint() {
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase4b::VatsTarget;

    let (bridge, part) = vehicle_with_part();
    vehicle_hits::check_chassis(combat_hooks_from_p4b(bridge.clone()), part.get());
    assert!(bridge.drain_events().is_empty());
    let parts = bridge.vats_parts_for_target(VatsTarget::Vehicle(HandleToken::new(11).unwrap()));
    assert_eq!(parts[0].0, part);
    assert_eq!(parts[0].1.hp, 100.0);
}

#[test]
fn shot_box_applies_the_selected_vehicle_part_before_reporting_damage() {
    use fnv_codemod::phase4b::EventV04;

    let (bridge, part) = vehicle_with_part();
    let reported = vehicle_hits::check_part(combat_hooks_from_p4b(bridge.clone()), part.get());
    let events = bridge.drain_events();
    let [EventV04::VatsPartHit { damage, remaining_hp, .. }] = events.as_slice() else {
        panic!("the shot on the box must hit its selected part");
    };
    assert_eq!(reported, *damage);
    assert!((*remaining_hp - (100.0 - *damage)).abs() < 0.001);
}

#[test]
fn harmless_and_damaging_contacts_report_only_on_the_authoritative_side() {
    vehicle_hits::check_authority(combat_hooks_from_p4b(vehicle_bridge()));
}

#[test]
fn delayed_hit_cannot_follow_a_recycled_vehicle_body() {
    use fnv_codemod::owned_handles::HandleToken;

    let bridge = vehicle_bridge();
    vehicle_hits::check_replacement(combat_hooks_from_p4b(bridge.clone()), || {
        bridge.unbind_vehicle_ref(HandleToken::new(11).unwrap());
        bridge.bind_vehicle_ref(HandleToken::new(12).unwrap(), vehicle_hits::REPLACEMENT);
        bridge.bind_vehicle_body(vehicle_hits::BODY, vehicle_hits::REPLACEMENT);
    });
}

#[test]
fn delayed_projectile_impact_resolves_its_own_vats_weakpoint_not_transient_combat_state() {
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase4b::{EventV04, Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget};

    const TARGET: FormId = FormId(0x0010_8888);
    let bridge = crate::codemod_p4b::Phase4bBridge::new();
    let owner = OwnerScope::new(
        SessionEpoch(1),
        "vats-proj-mod",
        InstanceGeneration(1),
        TierKind::Gameplay,
    );
    let tok = HandleToken::new(901).unwrap();
    bridge
        .execute(Phase4bCommand::RegisterVatsPart {
            owner,
            token: tok,
            target: VatsTarget::ActorRef(TARGET.0),
            spec: VatsPartSpec {
                part_id: "fuel_cell".into(),
                display_name: "Fuel Cell".into(),
                bone_or_node: "Spine".into(),
                local_offset: [0.0; 3],
                hit_radius: 15.0,
                hit_chance_mod: 0.0,
                damage_mult: 3.0,
                max_hp: 100.0,
                destructible: true,
            },
        })
        .unwrap();

    check_delayed(
        combat_hooks_from_p4b(bridge.clone()),
        TARGET,
        tok.get(),
        || {
            let evs1 = bridge.drain_events();
            assert!(
                evs1.iter()
                    .any(|e| matches!(e, EventV04::VatsPartHit { .. }))
            );
        },
    );
    assert!(
        bridge.drain_events().is_empty(),
        "vanilla Shot 2 must not fire custom weakpoint events"
    );
}

#[test]
fn vehicle_and_rig_object_impacts_resolve_custom_vats_weakpoints() {
    use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase4b::{EventV04, Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget};

    const VEHICLE_OBJ: u32 = 0x0000_0500;
    const RIG_OBJ: u32 = 0x0000_0501;
    let bridge = crate::codemod_p4b::Phase4bBridge::new();
    let owner = OwnerScope::new(
        SessionEpoch(1),
        "obj-vats-mod",
        InstanceGeneration(1),
        TierKind::Gameplay,
    );
    let veh_wp = HandleToken::new(910).unwrap();
    let rig_wp = HandleToken::new(911).unwrap();
    bridge
        .execute(Phase4bCommand::RegisterVatsPart {
            owner: owner.clone(),
            token: veh_wp,
            target: VatsTarget::Vehicle(HandleToken::new(u64::from(VEHICLE_OBJ)).unwrap()),
            spec: VatsPartSpec {
                part_id: "tire".into(),
                display_name: "Front Tire".into(),
                bone_or_node: "Wheel_FL".into(),
                local_offset: [0.0; 3],
                hit_radius: 20.0,
                hit_chance_mod: 0.0,
                damage_mult: 2.5,
                max_hp: 40.0,
                destructible: true,
            },
        })
        .unwrap();
    bridge
        .execute(Phase4bCommand::RegisterVatsPart {
            owner,
            token: rig_wp,
            target: VatsTarget::Rig(HandleToken::new(u64::from(RIG_OBJ)).unwrap()),
            spec: VatsPartSpec {
                part_id: "sensor".into(),
                display_name: "Optic Sensor".into(),
                bone_or_node: "Head".into(),
                local_offset: [0.0; 3],
                hit_radius: 15.0,
                hit_chance_mod: 0.0,
                damage_mult: 4.0,
                max_hp: 30.0,
                destructible: true,
            },
        })
        .unwrap();

    check_impacts(
        combat_hooks_from_p4b(bridge.clone()),
        VEHICLE_OBJ,
        RIG_OBJ,
        veh_wp.get(),
        rig_wp.get(),
        || {
            let evs_proj = bridge.drain_events();
            assert!(
                evs_proj
                    .iter()
                    .any(|e| matches!(e, EventV04::VatsPartHit { .. }))
            );
            assert!(
                evs_proj
                    .iter()
                    .any(|e| matches!(e, EventV04::VatsPartDestroyed { .. }))
            );
        },
    );
    let evs_melee = bridge.drain_events();
    assert!(
        evs_melee
            .iter()
            .any(|e| matches!(e, EventV04::VatsPartHit { .. }))
    );
    assert!(
        evs_melee
            .iter()
            .any(|e| matches!(e, EventV04::VatsPartDestroyed { .. }))
    );
}
