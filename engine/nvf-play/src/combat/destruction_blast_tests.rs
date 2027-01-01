//! Destruction-stage blast self-damage exclusion and burning countdown tests.
//!
//! Models vanilla `Car01` (`DEST` health 325, stages 93/89/83/75/65/0 %, stage 2
//! `MediumExplosion` with `self_dps = 10`, stage 4 `CAP_DAMAGE | DESTROY` with
//! `self_dps = 1` and `SmallNukeExplosion`) in `nvf-play`'s live `fly` system: a car's
//! own intermediate stage explosion must not self-damage it straight into its final
//! explosion, while still damaging nearby destructibles.

use super::*;
use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::RefPose;
use fnv_sim::{SimConfig, World};

const CELL: FormId = FormId(0x0000_0E10);
const CAR_BASE: FormId = FormId(0x0000_0E20);
const CAR_A: FormId = FormId(0x0000_0E21);
const CAR_B: FormId = FormId(0x0000_0E22);
/// A gas cloud: its OnHit block damages it, it burns, and its last stage blows up.
const CLOUD_BASE: FormId = FormId(0x0000_0E23);
const CLOUD: FormId = FormId(0x0000_0E24);
const CLOUD_SCRIPT: FormId = FormId(0x0000_0E25);
/// A gas cloud whose only hit block takes the engine's own hit (`GAS_TRAP_DUMMY`).
const DUMMY_CLOUD_BASE: FormId = FormId(0x0000_0E26);
const DUMMY_CLOUD: FormId = FormId(0x0000_0E27);
const DUMMY_CLOUD_SCRIPT: FormId = FormId(0x0000_0E28);
const EXPL_MED: FormId = FormId(0x0000_0E30);
const EXPL_NUKE: FormId = FormId(0x0000_0E31);

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + data.len());
    out.extend_from_slice(sig);
    out.extend_from_slice(&(data.len() as u16).to_le_bytes());
    out.extend_from_slice(data);
    out
}

fn rec(sig: &[u8; 4], id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = subs.concat();
    let mut out = Vec::with_capacity(24 + body.len());
    out.extend_from_slice(sig);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&id.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(&body);
    out
}

fn group(label: [u8; 4], gtype: i32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + body.len());
    out.extend_from_slice(b"GRUP");
    out.extend_from_slice(&((24 + body.len()) as u32).to_le_bytes());
    out.extend_from_slice(&label);
    out.extend_from_slice(&gtype.to_le_bytes());
    out.extend_from_slice(&[0u8; 8]);
    out.extend_from_slice(body);
    out
}

fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
    group(*sig, 0, body)
}

fn z(s: &str) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.push(0);
    out
}

fn dstd(health_pct: u8, index: u8, stage: u8, flags: u8, self_dps: i32, explosion: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(20);
    out.extend_from_slice(&[health_pct, index, stage, flags]);
    out.extend_from_slice(&self_dps.to_le_bytes());
    out.extend_from_slice(&explosion.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out
}

fn refr(id: FormId, base: FormId, pos: [f32; 3]) -> Vec<u8> {
    let mut data = Vec::with_capacity(24);
    for v in pos {
        data.extend_from_slice(&v.to_le_bytes());
    }
    data.extend_from_slice(&[0u8; 12]);
    rec(b"REFR", id.0, &[sub(b"NAME", &base.0.to_le_bytes()), sub(b"DATA", &data)])
}

fn build_plugin() -> fnv_esm::Plugin {
    let tes4 = rec(b"TES4", 0, &[sub(b"HEDR", &[0, 0, 0x80, 0x3F, 0, 0, 0, 0, 0, 0, 0, 0])]);
    let mut dest = Vec::with_capacity(8);
    dest.extend_from_slice(&325i32.to_le_bytes());
    dest.extend_from_slice(&[6, 0, 0, 0]);
    let acti = rec(
        b"ACTI",
        CAR_BASE.0,
        &[
            sub(b"EDID", &z("TestCar01")),
            sub(b"DEST", &dest),
            sub(b"DSTD", &dstd(93, 0, 1, 0, 0, 0)),
            sub(b"DSTF", &[]),
            sub(b"DSTD", &dstd(89, 1, 2, 0, 2, 0)),
            sub(b"DSTF", &[]),
            sub(b"DSTD", &dstd(83, 2, 3, 0, 10, EXPL_MED.0)),
            sub(b"DSTF", &[]),
            sub(b"DSTD", &dstd(75, 3, 4, 0, 10, 0)),
            sub(b"DSTF", &[]),
            sub(b"DSTD", &dstd(65, 4, 5, 5, 1, EXPL_NUKE.0)),
            sub(b"DSTF", &[]),
            sub(b"DSTD", &dstd(0, 5, 6, 0, 0, 0)),
            sub(b"DSTF", &[]),
        ],
    );
    // An enabled object script, compiled from its source (the string_var asks for that,
    // `fnv_game::source_compile`).
    let header = [vec![0u8; 16], vec![0, 0, 1, 0]].concat();
    let script = |id: FormId, name: &str, block: &str| {
        let source = format!("scn {name}\nstring_var sNote\nBegin {block}\nDamageObject 5\nEnd\n");
        rec(b"SCPT", id.0, &[sub(b"EDID", &z(name)), sub(b"SCHR", &header), sub(b"SCDA", &[]), sub(b"SCTX", source.as_bytes())])
    };
    let scpt = [script(CLOUD_SCRIPT, "TestCloudScript", "OnHit"), script(DUMMY_CLOUD_SCRIPT, "TestDummyCloudScript", "OnHitWith TestGasDummy")].concat();
    let cloud = |id: FormId, name: &str, script: FormId| {
        rec(
            b"ACTI",
            id.0,
            &[
                sub(b"EDID", &z(name)),
                sub(b"SCRI", &script.0.to_le_bytes()),
                sub(b"DEST", &[10i32.to_le_bytes(), [2, 0, 0, 0]].concat()),
                sub(b"DSTD", &dstd(99, 0, 1, 5, 40, 0)),
                sub(b"DSTF", &[]),
                sub(b"DSTD", &dstd(0, 1, 2, 2, 0, EXPL_MED.0)),
                sub(b"DSTF", &[]),
            ],
        )
    };
    let acti = [acti, cloud(CLOUD_BASE, "TestCloud", CLOUD_SCRIPT), cloud(DUMMY_CLOUD_BASE, "TestDummyCloud", DUMMY_CLOUD_SCRIPT)].concat();
    let weap = rec(b"WEAP", crate::gas_traps::GAS_TRAP_DUMMY.0, &[sub(b"EDID", &z("TestGasDummy"))]);
    let cell = rec(b"CELL", CELL.0, &[sub(b"EDID", &z("TestCarCell"))]);
    // The clouds stand far from the cars.
    let cars = [refr(CAR_A, CAR_BASE, [0.0, 0.0, 0.0]), refr(CAR_B, CAR_BASE, [150.0, 0.0, 0.0]), refr(CLOUD, CLOUD_BASE, [0.0, 9000.0, 0.0]), refr(DUMMY_CLOUD, DUMMY_CLOUD_BASE, [0.0, -9000.0, 0.0])].concat();
    let children = group(CELL.0.to_le_bytes(), 6, &group(CELL.0.to_le_bytes(), 9, &cars));
    let bytes = [
        tes4,
        top(b"SCPT", &scpt),
        top(b"WEAP", &weap),
        top(b"ACTI", &acti),
        top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat()))),
    ]
    .concat();
    fnv_esm::Plugin::parse(&bytes, "CarTest.esm".into()).unwrap()
}

fn car_box(form_id: u32, position: [f32; 3]) -> (RefPose, CollisionObject) {
    let pose = RefPose { form_id, position, rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 };
    let obj = CollisionObject {
        node: None,
        node_block: 0,
        node_transform: Iso::IDENTITY,
        body_transform: Iso::IDENTITY,
        motion: Motion::Static,
        layer: fnv_phys::layers::STATIC,
        mass: 0.0,
        friction: 0.5,
        restitution: 0.0,
        shape: Shape::Box { half_extents: [60.0, 40.0, 40.0] }.into(),
        shell: 0.0,
        material: None,
        wind: false,
    };
    (pose, obj)
}

fn make_app() -> App {
    let plugins = Box::leak(vec![build_plugin()].into_boxed_slice());
    let script = ScriptState::over_plugins(plugins);
    let game = &script.rt.as_ref().unwrap().game;
    let (forms, refs) = (game.world.forms, game.world.placed);
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(
        fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap(),
    ));
    let mut a = App::new();
    a.insert_resource(script)
        .insert_resource(SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) })
        .insert_resource(PlayWorld(crate::PlayData {
            lo,
            schema,
            index: Box::leak(Box::default()),
            world: 0,
            interior: None,
            eye: [0.0; 3],
            heading_deg: 0.0,
            pitch_deg: 0.0,
            auto_walk: 0.0,
            start_at_cell_spot: false,
            packages: false,
        }))
        .insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [500.0, 500.0, 0.0], body_eye: None, body_view: None, placed: None })
        .init_resource::<PlayerControl>()
        .init_resource::<MoveIntent>()
        .init_resource::<PlayerLimbs>()
        .init_resource::<Time>()
        .init_resource::<PhysState>()
        .init_resource::<CombatStats>()
        .init_resource::<HitFeedback>()
        .init_resource::<ActorParts>()
        .init_resource::<WeaponAnim>()
        .init_resource::<ShotVisuals>()
        .init_resource::<crate::dismember::Dismemberment>()
        .init_resource::<held_grenade_probe::Probe>()
        .add_message::<ActorFire>()
        .add_message::<ActorStrike>()
        .add_message::<ShotFired>()
        .add_message::<PlaySound>()
        .add_message::<ScaledSound>()
        .add_message::<ActorHit>()
        .add_message::<ActorPush>()
        .add_message::<ImpactFx>()
        .add_message::<WeaponBroken>()
        .add_message::<Knockback>()
        .add_message::<ExplosionFx>()
        .add_message::<crate::world_sounds::ImpactPicked>()
        .add_message::<crate::RefChanged>()
        .add_message::<CasingFx>()
        .add_message::<LoopSound>()
        .add_message::<ForcedHitReaction>()
        .add_systems(Startup, init_combat)
        .add_systems(Update, fly);
    a.update();
    {
        let mut combat = a.world_mut().resource_mut::<Combat>();
        combat.forms.explosions.insert(
            EXPL_MED,
            fnv_combat::data::ExplosionStats { edid: Some("MediumExplosion".into()), damage: 75.0, radius: 220.0, ..Default::default() },
        );
        combat.forms.explosions.insert(
            EXPL_NUKE,
            fnv_combat::data::ExplosionStats { edid: Some("SmallNukeExplosion".into()), damage: 150.0, radius: 1200.0, ..Default::default() },
        );
    }
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
            rt.game.player_entered(Some(CELL));
        });
    });
    {
        let mut phys = a.world_mut().resource_mut::<PhysState>();
        let (pose_a, obj_a) = car_box(CAR_A.0, [0.0, 0.0, 0.0]);
        let (pose_b, obj_b) = car_box(CAR_B.0, [150.0, 0.0, 0.0]);
        phys.world.add_ref(&pose_a, &[obj_a]);
        phys.world.add_ref(&pose_b, &[obj_b]);
        phys.world.update_queries();
    }
    a
}

#[test]
fn only_the_projectile_blast_relays_its_round() {
    let mut a = make_app();
    let (target, weapon, ammo) = (FormId(0xe45), FormId(0xe46), FormId(0xe47));
    a.world_mut().resource_mut::<PhysState>().world.set_actor_volume(target.0, fnv_phys::HitVolume { feet: [0.0, 55.0, 0.0], radius: 8.0, height: 40.0, dead: false });
    a.world_mut().resource_mut::<CombatStats>().relay = Some(Vec::new());
    {
        let mut c = a.world_mut().resource_mut::<Combat>();
        // The projectile and the car's stage use the very same EXPL.
        let x = c.forms.explosions.get_mut(&EXPL_MED).unwrap();
        x.radius = 80.0; // Reach the target from both centres, but miss the second car.
        x.flags.push("Ignore LOS Check".into());
        c.insert_test_flying(1, [0.0; 3], [0.0; 3]);
        let f = c.flying.last_mut().unwrap();
        f.by.weapon = weapon;
        f.by.ammo = Some(ammo);
        f.p.detonates = true;
        f.p.explosion = Some(EXPL_MED);
    }
    a.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.combat_requests.push(CombatRequest::Detonate(FormId::PLAYER_REF));
    step(&mut a, 0.05);
    let hits = a.world().resource::<CombatStats>().relay.as_ref().unwrap();
    let rounds: Vec<_> = hits.iter().filter(|h| h.target == target && h.more.blast == Some(EXPL_MED)).map(|h| (h.weapon, h.more.ammo)).collect();
    assert_eq!(rounds, [(Some(weapon), Some(ammo)), (Some(weapon), None)]);
}

#[test]
fn a_guests_blast_leaves_a_protected_ragdoll_at_rest() {
    let mut a = make_app();
    let id = crate::coop_downed::PUPPET_BASE;
    a.insert_resource(super::tests::corpse_world(id, false));
    a.world_mut().resource_mut::<CombatStats>().relay = Some(Vec::new());
    for off in [true, false] {
        {
            let mut script = a.world_mut().resource_mut::<ScriptState>();
            let g = &mut script.rt.as_mut().unwrap().game;
            g.coop_guest = true;
            g.coop_no_friendly_fire = off;
        }
        {
            let mut c = a.world_mut().resource_mut::<Combat>();
            c.forms.explosions.get_mut(&EXPL_MED).unwrap().force = 100.0;
            c.mine_explodes(EXPL_MED, [90.0, 0.0, 10.0], Some((FormId::PLAYER_REF, FormId(0xb99))));
        }
        step(&mut a, 0.05);
        assert_eq!(a.world().resource::<PhysState>().world.is_ragdoll_at_rest(id), off);
        assert_eq!(a.world().resource::<CombatStats>().local_blast_shoves.contains(&id), !off);
    }
}

fn step(a: &mut App, dt_secs: f64) -> Vec<ExplosionFx> {
    a.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f64(dt_secs));
    a.update();
    a.world_mut().resource_mut::<Messages<ExplosionFx>>().drain().collect()
}

/// Drive the private flight and delay state with real hooks supplied by nvf-codemods.
#[cfg(feature = "test-support")]
pub mod vehicle_hits {
    use super::*;
    use crate::codemod_hooks::{CodemodCombatHooks, Phase2bEvent, Phase2bEventQueue, Phase2bHook};
    use fnv_combat::projectile::Motion;

    pub const REFERENCE: u32 = CAR_A.0;
    pub const REPLACEMENT: u32 = CAR_B.0;
    pub const BODY: u32 = fnv_phys::vehicles::VEHICLE_PHYS_ID_BASE + 1;

    fn vehicle_app(hooks: CodemodCombatHooks, with_boxes: bool) -> App {
        use fnv_phys::vehicles::{DriveKind, ShotBox, VehicleSpawnSpec};

        let mut a = make_app();
        // CAR_A is the ordinary reference at y = -40. The extra box wins at y = -100.
        {
            let mut phys = a.world_mut().resource_mut::<PhysState>();
            phys.world.add_vehicle(BODY, VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: if with_boxes { [30.0; 3] } else { [30.0, 60.0, 30.0] },
                com_offset: [0.0; 3],
                wheels: vec![],
                tuning: Default::default(),
                position: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
            }).unwrap();
            assert!(phys.world.set_vehicle_own_refs(BODY, [REFERENCE]));
            if with_boxes {
                assert!(phys.world.set_vehicle_shot_boxes(BODY, &[ShotBox {
                    center: [0.0, -90.0, 0.0],
                    half_extents: [10.0; 3],
                }]));
            }
            phys.world.update_queries();
        }
        if with_boxes {
            let mut queue = Phase2bEventQueue::default();
            queue.subscribe("owner", Phase2bHook::VehicleHit);
            a.insert_resource(queue);
        }
        {
            let mut c = a.world_mut().resource_mut::<Combat>();
            c.phase4b = Some(hooks);
            c.forms.weapons.insert(FormId(0x600), WeaponStats {
                base_damage: 10, projectile_count: 1, ..Default::default()
            });
        }
        a
    }

    fn vehicle_round(a: &mut App, id: u64, setup: impl FnOnce(&mut Flying)) {
        let mut c = a.world_mut().resource_mut::<Combat>();
        c.insert_test_flying(id, [0.0, -200.0, 0.0], [0.0, 600.0, 0.0]);
        let f = c.flying.last_mut().unwrap();
        f.registered = true;
        f.by.vats_crit_roll = Some(1.0);
        setup(f);
    }

    pub fn check_chassis(hooks: CodemodCombatHooks, part: u64) {
        // No extra boxes or subscription. The chassis extends past the query at y = -40.
        let mut a = vehicle_app(hooks, false);
        vehicle_round(&mut a, 1, |f| {
            f.p.hitscan = true;
            f.by.vats_weakpoint = Some((REFERENCE, part));
        });
        let _ = step(&mut a, 0.05);
        let pending = &a.world().resource::<Combat>().pending;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].object, Some(u64::from(BODY)));
        a.world_mut().resource_mut::<Combat>().time += 1.0;
        let _ = step(&mut a, 0.05);
        assert_eq!(a.world().resource::<CombatStats>().world_hits, 1);
    }

    pub fn check_part(hooks: CodemodCombatHooks, part: u64) -> f32 {
        let mut a = vehicle_app(hooks, true);
        vehicle_round(&mut a, 1, |f| f.p.motion = Motion::Beam);
        vehicle_round(&mut a, 2, |f| {
            f.p.motion = Motion::Beam;
            f.by.vats_weakpoint = Some((CAR_A.0, part));
        });
        let _ = step(&mut a, 0.05);
        let hits = a.world_mut().resource_mut::<Phase2bEventQueue>().drain();
        let [Phase2bEvent::VehicleHit(11, base), Phase2bEvent::VehicleHit(11, scaled)] = hits.as_slice() else {
            panic!("expected both shots on the same vehicle");
        };
        assert!((scaled.point[1] + 100.0).abs() < 0.01);
        assert!(base.damage > 0.0 && (scaled.damage - 2.5 * base.damage).abs() < 0.001);
        scaled.damage
    }

    pub fn check_authority(hooks: CodemodCombatHooks) {
        let mut a = vehicle_app(hooks, true);
        for guest in [false, true] {
            let before = a.world().resource::<CombatStats>().world_hits;
            a.world_mut().resource_mut::<CombatStats>().relay = guest.then(Vec::new);
            for id in 1..=2 {
                vehicle_round(&mut a, id, |f| {
                    f.p.motion = Motion::Beam;
                    f.p.range = 120.0; // Reaches only the extra box.
                    f.by.harmless = id == 1;
                });
            }
            let _ = step(&mut a, 0.05);
            let hits = a.world_mut().resource_mut::<Phase2bEventQueue>().drain();
            assert_eq!(a.world().resource::<CombatStats>().world_hits, before + 1);
            if guest {
                assert!(hits.is_empty());
                assert!(a.world().resource::<CombatStats>().relay.as_ref().unwrap().is_empty());

                // Past the extra box, the vehicle's ordinary query is local too.
                vehicle_round(&mut a, 3, |f| {
                    f.p.motion = Motion::Beam;
                    f.p.pos[0] = 20.0;
                    f.origin = f.p.pos;
                });
                let _ = step(&mut a, 0.05);
                let stats = a.world().resource::<CombatStats>();
                assert_eq!(stats.world_hits, before + 2);
                assert!(stats.relay.as_ref().unwrap().is_empty());

                // A shot at the other, placed car must still reach the host.
                vehicle_round(&mut a, 4, |f| {
                    f.p.motion = Motion::Beam;
                    f.p.pos[0] = 150.0;
                    f.origin = f.p.pos;
                });
                let _ = step(&mut a, 0.05);
                let relay = a.world().resource::<CombatStats>().relay.as_ref().unwrap();
                assert_eq!(relay.len(), 1);
                assert_eq!(relay[0].target, CAR_B);
                assert!(relay[0].dealt > 0.0);
            } else {
                let [Phase2bEvent::VehicleHit(11, harmless), Phase2bEvent::VehicleHit(11, damaging)] = hits.as_slice() else {
                    panic!("expected both beam contacts");
                };
                assert!(!harmless.hitscan && !damaging.hitscan);
                assert_eq!(harmless.damage, 0.0);
                assert_eq!(harmless.projectile, 0x601);
                assert!(damaging.damage > 0.0);
            }
        }
    }

    pub fn check_replacement(hooks: CodemodCombatHooks, replace: impl FnOnce()) {
        let mut a = vehicle_app(hooks, true);
        vehicle_round(&mut a, 1, |f| f.p.hitscan = true);
        let _ = step(&mut a, 0.05);
        let pending = &a.world().resource::<Combat>().pending;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].object, Some(u64::from(BODY)));
        replace();
        a.world_mut().resource_mut::<Combat>().time += 1.0;
        let _ = step(&mut a, 0.05);
        assert!(a.world().resource::<Combat>().pending.is_empty());
        assert!(a.world().resource::<Phase2bEventQueue>().is_empty(), "the replacement was never hit");

        // A new round actually traced against the replacement must still arrive.
        vehicle_round(&mut a, 2, |f| f.p.hitscan = true);
        let _ = step(&mut a, 0.05);
        assert!(a.world().resource::<Phase2bEventQueue>().is_empty());
        a.world_mut().resource_mut::<Combat>().time += 1.0;
        let _ = step(&mut a, 0.05);
        let hits = a.world_mut().resource_mut::<Phase2bEventQueue>().drain();
        assert!(matches!(hits.as_slice(), [Phase2bEvent::VehicleHit(12, h)] if h.hitscan));
    }
}

#[cfg(test)]
fn stage_of(a: &mut App, r: FormId) -> (u8, bool, Option<f64>) {
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            let stage = rt.game.model_damage_stage(r);
            let e = rt.game.extra.get(&r);
            (stage, e.is_some_and(|e| e.destroyed), e.and_then(|e| e.burning))
        })
    })
}

#[test]
fn stage_explosion_does_not_self_nuke_emitting_car_but_damages_neighbor_and_burns_down() {
    let mut a = make_app();
    // Single 60-damage shot hits stage 2 (83% of 325 = 55.25 damage, damage_stage = 3),
    // queuing MediumExplosion.
    a.world_mut().resource_scope(|world, mut combat: Mut<Combat>| {
        world.resource_scope(|world, mut sim: Mut<SimState>| {
            let mut script = world.resource_mut::<ScriptState>();
            damage_destructible(&mut combat, &mut sim, Some(&mut script), CAR_A, 60.0, None);
        });
    });
    assert_eq!(stage_of(&mut a, CAR_A), (3, false, Some(10.0)));

    // One frame detonates MediumExplosion: CAR_A must NOT self-damage into stage 4 (damage_stage = 5),
    // while adjacent CAR_B (150u away, inside 220u radius) takes attenuated blast damage:
    // 75 × (1 − (distance / 220)²) is past the 11% of 325 (35.75) of damage_stage 2 (combat-rules.md §11.1).
    let blasts = step(&mut a, 0.05);
    assert_eq!(blasts.iter().map(|b| b.explosion).collect::<Vec<_>>(), vec![EXPL_MED]);
    assert_eq!(stage_of(&mut a, CAR_A), (3, false, Some(10.0)), "CAR_A must not self-damage into stage 4 from its own stage-2 explosion");
    let (stage_b, destroyed_b, _) = stage_of(&mut a, CAR_B);
    assert_eq!((stage_b, destroyed_b), (2, false), "adjacent CAR_B must still take damage from CAR_A's stage-2 explosion");

    // Burning at 10 dps: after 3s (90 dmg total) CAR_A reaches stage 3 (75% = 81.25 dmg, damage_stage = 4), still not destroyed.
    let mid_blasts = step(&mut a, 3.0);
    assert!(mid_blasts.is_empty());
    assert_eq!(stage_of(&mut a, CAR_A), (4, false, Some(10.0)));

    // After 3s more (120 dmg, capped at stage 4 = 113.75, damage_stage = 5), CAR_A reaches stage 4 (destroyed) and emits SmallNukeExplosion.
    let nuke_blasts = step(&mut a, 3.0);
    assert!(nuke_blasts.iter().any(|b| b.explosion == EXPL_NUKE), "CAR_A must detonate SmallNukeExplosion after burning down: {nuke_blasts:?}");
    assert_eq!(stage_of(&mut a, CAR_A), (5, true, Some(1.0)), "CAR_A must remain at stage 4 (not self-pushed to stage 5)");
}

#[cfg(test)]
const LAUNCHER: FormId = FormId(0x0000_0E40);
#[cfg(test)]
const GUEST: FormId = FormId(0x0000_0E41);

#[cfg(test)]
/// The game of a co-op host.
fn host_app() -> App {
    let mut a = make_app();
    a.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.coop_game = true;
    a
}

#[cfg(test)]
/// A co-op guest's game, which follows the host's destruction stages.
fn guest_app() -> App {
    let mut a = host_app();
    a.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.coop_host_destruction = true;
    a.world_mut().resource_mut::<CombatStats>().relay = Some(Vec::new());
    a
}

#[cfg(test)]
/// EXPL_MED goes off between the two cars; the hits that go to the host.
fn blast_between(a: &mut App, cause: Option<Cause>) -> Vec<RelayedHit> {
    a.world_mut().resource_mut::<Combat>().boom.push(QueuedBlast { id: EXPL_MED, at: [75.0, 0.0, 20.0], cause, normal: None, source: None, emitter: None, placed: None, turn: None });
    step(a, 0.05);
    std::mem::take(a.world_mut().resource_mut::<CombatStats>().relay.as_mut().unwrap())
}

/// #5574: a guest's blast damages the host's cars, not its own copies of them.
#[test]
fn a_guests_blast_goes_to_the_host_and_leaves_its_own_copies_alone() {
    let own = Some(Cause { actor: FormId::PLAYER_REF, weapon: LAUNCHER, vats: false });
    let mut a = guest_app();
    let mut out = blast_between(&mut a, own);
    out.sort_by_key(|h| h.target);
    assert_eq!(out.iter().map(|h| h.target).collect::<Vec<_>>(), [CAR_A, CAR_B]);
    for h in &out {
        assert_eq!((h.location, h.weapon, h.more.blast, h.more.gas), (OBJECT_LOCATION, Some(LAUNCHER), Some(EXPL_MED), None));
        assert_eq!(h.more.hit_pos, Some([75.0, 0.0, 20.0]), "where it went off, for the host's check of its reach");
        assert!(h.more.hit_dir.is_some(), "a hit without a way loses its point on the wire");
        assert!(h.dealt > 0.0 && h.dealt <= 75.0, "{}", h.dealt);
        assert_eq!(stage_of(&mut a, h.target), (0, false, None), "whole until the host says otherwise");
    }
    // What nobody here caused, or somebody else did, the host's world has had already.
    assert!(blast_between(&mut a, None).is_empty());
    assert!(blast_between(&mut a, Some(Cause { actor: GUEST, weapon: LAUNCHER, vats: false })).is_empty());
    assert_eq!(stage_of(&mut a, CAR_A).0, 0);
}

/// #5574: the host's car takes a guest's blast, and the stage's own explosion is that
/// guest's and names the car, so the guests that follow the stages are sent it.
#[test]
fn a_guests_blast_breaks_the_hosts_car_and_the_stage_blast_is_the_guests() {
    let mut a = host_app();
    a.add_message::<RemoteHit>().add_systems(Update, remote_hits.before(fly));
    let cause = Cause { actor: FormId::PLAYER_REF, weapon: LAUNCHER, vats: false };
    let hit = RelayedHit::on_object(CAR_A, 60.0, cause, HitMore { blast: Some(EXPL_NUKE), ..HitMore::default() });
    a.world_mut().write_message(RemoteHit { from_guest: true, by: GUEST, hit });
    let blasts = step(&mut a, 0.05);
    assert_eq!(stage_of(&mut a, CAR_A), (3, false, Some(10.0)));
    assert_eq!(blasts.iter().map(|b| (b.explosion, b.cause, b.emitter, b.shared)).collect::<Vec<_>>(), [(EXPL_MED, Some(GUEST), Some(CAR_A), false)]);
}

/// #5574: in co-op a car shot until it burns blows up seconds later as the doing of the hit
/// that set it burning, not of nobody, nor of who scratched it meanwhile. In single player
/// it is nobody's, as before.
#[test]
fn a_burning_car_blows_up_as_the_doing_of_who_set_it_burning() {
    let mut a = host_app();
    let shoot = |a: &mut App, amount: f32, cause: Option<Cause>| {
        a.world_mut().resource_scope(|world, mut combat: Mut<Combat>| {
            world.resource_scope(|world, mut sim: Mut<SimState>| {
                let mut script = world.resource_mut::<ScriptState>();
                damage_destructible(&mut combat, &mut sim, Some(&mut script), CAR_A, amount, cause);
            });
        });
    };
    let by = |actor: FormId| Some(Cause { actor, weapon: LAUNCHER, vats: false });
    shoot(&mut a, 60.0, by(GUEST));
    step(&mut a, 0.05);
    shoot(&mut a, 1.0, by(FormId::PLAYER_REF));
    assert_eq!(stage_of(&mut a, CAR_A), (3, false, Some(10.0)), "the scratch changes no stage");
    step(&mut a, 3.0);
    let blasts = step(&mut a, 3.0);
    let nuke = blasts.iter().find(|b| b.explosion == EXPL_NUKE && b.emitter == Some(CAR_A)).expect("it burned down");
    assert_eq!(nuke.cause, Some(GUEST));

    // One a script set burning is nobody's, whoever hit it before; so is any outside co-op.
    for (mut b, set_burning_by) in [(host_app(), None), (make_app(), by(FormId::PLAYER_REF))] {
        shoot(&mut b, 1.0, by(GUEST));
        shoot(&mut b, 60.0, set_burning_by);
        step(&mut b, 0.05);
        step(&mut b, 3.0);
        let blasts = step(&mut b, 3.0);
        assert_eq!(blasts.iter().find(|x| x.explosion == EXPL_NUKE && x.emitter == Some(CAR_A)).expect("it burned down").cause, None);
    }
}

/// #5574: a guest's shot or blast on a gas cloud runs the cloud's own hit blocks in the
/// host's world; its script's damage burns it, and its explosion is that guest's.
#[test]
fn a_guests_gas_hit_burns_the_hosts_cloud_and_its_explosion_is_the_guests() {
    let mut a = host_app();
    a.add_message::<RemoteHit>().add_systems(Update, remote_hits.before(fly));
    let send = |a: &mut App, by: FormId| {
        let cause = Cause { actor: FormId::PLAYER_REF, weapon: LAUNCHER, vats: false };
        let more = HitMore { gas: Some(GasHit { spark: true }), ..HitMore::default() };
        a.world_mut().write_message(RemoteHit { from_guest: true, by, hit: RelayedHit::on_object(CLOUD, 0.0, cause, more) });
    };
    assert_eq!(stage_of(&mut a, CLOUD), (0, false, None));
    send(&mut a, GUEST);
    assert!(step(&mut a, 0.05).is_empty(), "it burns first");
    assert_eq!(stage_of(&mut a, CLOUD), (1, true, Some(40.0)));
    // Alight already: another's hit takes nothing from it.
    send(&mut a, FormId::PLAYER_REF);
    let blasts = step(&mut a, 0.5);
    assert_eq!(blasts.iter().map(|b| (b.explosion, b.cause, b.emitter)).collect::<Vec<_>>(), [(EXPL_MED, Some(GUEST), Some(CLOUD))]);
}

/// #5574: a gas cloud this guest's player sets alight is set alight in the host's world.
#[test]
fn a_gas_cloud_reached_by_a_guest_is_the_hosts_to_set_off() {
    let reach = |a: &mut App, actor: FormId, blast: Option<FormId>, spark: bool| {
        a.world_mut().resource_scope(|world, mut combat: Mut<Combat>| {
            world.resource_scope(|world, mut sim: Mut<SimState>| {
                world.resource_scope(|world, mut script: Mut<ScriptState>| {
                    let blast = blast.map(|id| (id, [0.0, 0.0, 50.0]));
                    let mut stats = world.resource_mut::<CombatStats>();
                    let cause = Some(Cause { actor, weapon: LAUNCHER, vats: false });
                    gas_reached(&mut combat, &mut sim, Some(&mut script), &mut stats, CAR_A, cause, blast, spark, "a test");
                    std::mem::take(stats.relay.as_mut().unwrap())
                })
            })
        })
    };
    let mut a = guest_app();
    let out = reach(&mut a, FormId::PLAYER_REF, Some(EXPL_MED), true);
    assert_eq!(out.len(), 1);
    assert_eq!((out[0].target, out[0].location, out[0].dealt), (CAR_A, OBJECT_LOCATION, 0.0));
    assert_eq!((out[0].more.blast, out[0].more.gas), (Some(EXPL_MED), Some(GasHit { spark: true })));
    assert_eq!(out[0].more.hit_pos, Some([0.0, 0.0, 50.0]));
    assert_eq!(reach(&mut a, FormId::PLAYER_REF, None, false)[0].more.gas, Some(GasHit { spark: false }), "a shot through it");
    assert!(reach(&mut a, GUEST, None, true).is_empty(), "not this player's doing");
}

/// #10828: a spark in a gas cloud whose blocks take only the engine's own hit lights it
/// whatever handlers a mod sets on every hit (a hit marker) or on other objects. One set on
/// the cloud itself took the hit, and the engine's own is not sent.
#[test]
fn only_an_event_handler_set_on_the_cloud_takes_the_spark_from_it() {
    let lit = |handlers: &str| {
        let mut a = make_app();
        a.world_mut().resource_scope(|world, mut combat: Mut<Combat>| {
            world.resource_scope(|world, mut sim: Mut<SimState>| {
                let mut script = world.resource_mut::<ScriptState>();
                with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                    let set = format!("Begin Function {{}}\n{handlers}\nEnd\n");
                    rt.game.run_query(&set, fnv_game::game::RunCtx::default()).unwrap();
                    assert_eq!(rt.game.handlers.len(), handlers.lines().count() / 2, "{handlers}");
                });
                let cause = Some(Cause { actor: FormId::PLAYER_REF, weapon: LAUNCHER, vats: false });
                gas_hit(&mut combat, &mut sim, Some(&mut script), DUMMY_CLOUD, cause, true, "a test");
            });
        });
        stage_of(&mut a, DUMMY_CLOUD) == (1, true, Some(40.0))
    };
    let on = |event: &str, filter: &str| format!("SetEventHandler \"{event}\" (begin function {{ref rTarget, ref rOther}}\nend) {filter}");
    assert!(lit(""), "no mod");
    assert!(lit(&format!("{}\n{}", on("OnHit", ""), on("OnHitWith", ""))), "a mod that hears every hit");
    assert!(lit(&on("OnHit", "\"first\"::TestCar01")), "one set on another object");
    assert!(lit(&on("OnHit", "\"second\"::PlayerRef")), "one set on every hit of the player's");
    assert!(!lit(&on("OnHit", "\"first\"::TestDummyCloud")), "one set on the cloud");
}
