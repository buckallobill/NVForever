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

#[path = "../../../test-fixtures/critical_hit_records.rs"]
mod records;

#[test]
fn mod_projectile_reports_one_blast_and_supplies_the_splash_center() {
    use bevy::prelude::App;
    use nvf_play::codemod_hooks::{BlastContact, Phase2bEvent, Phase2bEventQueue, Phase2bHook};
    use nvf_play::combat::{ActorHit, CombatStats, HitFeedback, codemod_test_support::run_projectile_impacts};
    use nvf_play::phys::PhysState;
    use nvf_play::player::Player;
    use nvf_play::script::{ScriptState, with_world};
    use nvf_play::sim::SimState;
    use records::{CELL, SHOOTER, TARGET};
    use crate::codemod_p2b1::{CodemodProjectileImpact, Phase2b1Bridge};
    use std::{fs, sync::Arc};

    let mut script = ScriptState::over_plugins(&[records::plugin()]);
    let rt = script.rt.as_mut().unwrap();
    let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
    let mut sim = SimState {
        forms,
        refs,
        world: fnv_sim::World::new(forms, refs, Default::default()),
    };
    with_world(rt, &mut sim, |rt| {
        rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
        rt.game.player_entered(Some(CELL));
    });
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("probe");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("codemod.toml"), r#"id = "probe"
name = "Probe"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Damage origins"
function-prefix = "Probe_"
permissions = ["combat.write", "save"]
"#).unwrap();
    fs::write(folder.join("main.luau"), r#"
        function on_init()
            assert(combat.on_pre_damage(function(hit)
                if hit.damage_kind == "explosion" then
                    storage.set("splash", tostring(hit.blast_center.x))
                elseif not hit.blast_center then
                    storage.set("direct", tostring(hit.victim_pos.z))
                    storage.set("source", tostring(hit.source_pos.z))
                end
            end))
        end
    "#).unwrap();
    let vfs = fnv_vfs::Vfs::open(dir.path(), &[]).unwrap();
    let launch = crate::codemods::Launch::discover_for_development(None, Arc::new(vfs), &[], Some(&folder)).unwrap();
    rt.codemods = crate::codemods::Session::start(Some(&launch), Default::default(), &mut rt.game)
        .map(|s| s as Box<dyn nvf_play::codemod_hooks::CodemodSession>);
    let mut q = Phase2bEventQueue::default();
    q.subscribe("probe", Phase2bHook::Explosion);
    let bridge = Phase2b1Bridge::default();
    let mut a = App::new();
    a.insert_resource(script)
        .insert_resource(sim)
        .insert_resource(Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 64.0,
            feet: [0.0; 3],
            body_eye: None,
            body_view: None,
            placed: None,
        })
        .init_resource::<PhysState>()
        .init_resource::<CombatStats>()
        .init_resource::<HitFeedback>()
        .add_message::<ActorHit>()
        .insert_resource(q)
        .insert_resource(crate::hooks_impl::combat_hooks_from_p2b1(bridge.clone()));

    // TARGET has a hit volume centred at z = 50 and no walking controller.
    // The nearby player takes the splash, separately from the direct hit.
    {
        let mut phys = a.world_mut().resource_mut::<PhysState>();
        phys.world.set_actor_volume(
            TARGET.0, nvf_play::hitvol::volume_for([-15.0, 65.0, 0.0], [15.0, 95.0, 100.0], false),
        );
        phys.world.set_actor_volume(
            SHOOTER.0, nvf_play::hitvol::volume_for([-15.0, -95.0, 0.0], [15.0, -65.0, 120.0], false),
        );
        phys.world.update_queries();
    }
    let point = [12.0, 0.0, 0.0];
    bridge.push_projectile_impact(CodemodProjectileImpact {
        shooter: Some(SHOOTER.0), direct_target: Some(TARGET.0), game_pos: point, damage: 5.0, impact_radius: 100.0,
    });
    run_projectile_impacts(&mut a);
    let rt = a.world().resource::<ScriptState>().rt.as_ref().unwrap();
    let saved = rt.codemods.as_ref().unwrap().snapshot();
    assert_eq!(saved["probe"].storage["direct"], b"50");
    assert_eq!(saved["probe"].storage["source"], b"60");
    assert_eq!(saved["probe"].storage["splash"], b"12");
    assert_eq!(a.world_mut().resource_mut::<Phase2bEventQueue>().drain(), [Phase2bEvent::Explosion(BlastContact {
        point, radius: 100.0, damage: 5.0, force: 0.0, weapon: 0, explosion: 0, shooter: SHOOTER.0,
    })]);

    // A harmless radial impact still detonates. A direct-only shot and
    // a guest's visual copy produce no additional notifications.
    let miss = CodemodProjectileImpact {
        shooter: Some(TARGET.0), direct_target: None, game_pos: point, damage: 0.0, impact_radius: 10.0,
    };
    bridge.push_projectile_impact(miss.clone());
    bridge.push_projectile_impact(CodemodProjectileImpact { impact_radius: 0.0, ..miss.clone() });
    run_projectile_impacts(&mut a);
    let events = a.world_mut().resource_mut::<Phase2bEventQueue>().drain();
    assert!(matches!(events.as_slice(), [Phase2bEvent::Explosion(b)] if b.shooter == TARGET.0 && b.radius == 10.0));
    a.world_mut().resource_mut::<CombatStats>().relay = Some(Vec::new());
    bridge.push_projectile_impact(miss);
    run_projectile_impacts(&mut a);
    assert!(a.world().resource::<Phase2bEventQueue>().is_empty());
}
