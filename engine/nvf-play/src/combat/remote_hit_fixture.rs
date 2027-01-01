//! Shared by the combat tests and the co-op receipt test in nvforever.
use super::*;
use super::remote_hit_records::*;
use fnv_game::game::RunCtx;
use fnv_script::vm::XVal;
use fnv_sim::{SimConfig, World};

pub(super) fn query(a: &mut App, body: &str) -> XVal {
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.run_query(&format!("Begin Function {{}}\n{body}\nEnd"), RunCtx::default()).unwrap_or_else(|e| panic!("source {body}: {e}"))
        })
    })
}

pub(super) fn app() -> App {
    let plugins = Box::leak(vec![plugin()].into_boxed_slice());
    let script = ScriptState::over_plugins(plugins);
    let game = &script.rt.as_ref().unwrap().game;
    let (forms, refs) = (game.world.forms, game.world.placed);
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/fnv")).unwrap()));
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
        .init_resource::<Time>()
        .init_resource::<PhysState>()
        .init_resource::<CombatStats>()
        .init_resource::<HitFeedback>()
        .add_message::<ActorHit>()
        .add_message::<ActorPush>()
        .add_message::<RemoteHit>()
        .add_message::<WeaponBroken>()
        .add_systems(Startup, init_combat)
        .add_systems(Update, remote_hits);
    a.update();
    a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
        let mut sim = world.resource_mut::<SimState>();
        with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
            rt.game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(CELL);
            rt.game.player_entered(Some(CELL));
        });
    });
    query(&mut a, "ref target\nlet target := StringToRef \"00000B46\"\ntarget.SetAV Health 1000");
    a
}

pub(super) fn fire_shot(a: &mut App, actor: FormId, part: Option<u8>) {
    a.init_resource::<ActorParts>()
        .init_resource::<ShotVisuals>()
        .init_resource::<WeaponAnim>()
        .init_resource::<crate::dismember::Dismemberment>()
        .add_message::<PlaySound>()
        .add_message::<ImpactFx>()
        .add_message::<ExplosionFx>()
        .add_message::<WeaponBroken>()
        .add_message::<crate::world_sounds::ImpactPicked>()
        .add_message::<crate::RefChanged>()
        .add_systems(Update, fly);
    {
        let mut c = a.world_mut().resource_mut::<Combat>();
        let by = By {
            actor, weapon: GUN, ammo: None, harmless: false, sure: None, vats: false,
            sneaking: false, vats_crit_roll: None, vats_dismember_roll: None, vats_weakpoint: None, sound: None,
        };
        c.pending.push(Pending {
            due: 0.0, actor: Some(TARGET.0 as ActorId), part, object: None,
            point: [0.0, 80.0, 94.0], dir: [0.0, 1.0, 0.0], normal: [0.0, -1.0, 0.0],
            material: None, projectiles: 1, force: 0.0, by, rref: None, since: 0.0, speed_mult: 1.0, flown: false,
            vehicle: None, local_vehicle: false,
        });
    }
    a.update();
}

/// Compare a local shot with the same shot sent through the host's receipt checks.
#[cfg(feature = "test-support")]
pub fn check_guest_arm_shot(receive: impl FnOnce(&SimState, &Combat, RelayedHit) -> RelayedHit) {
    use fnv_combat::data::BodyPartData;

    let arm_app = || {
        let mut a = app();
        let body = FormId(0xb63);
        let arm = BodyPart {
            part_type: Some("Left Arm 1".into()), actor_value: Some("LeftAttackCondition".into()),
            damage_mult: 0.5, health_percent: 20, ..Default::default()
        };
        let mut parts = ActorParts::default();
        parts.by_ref.insert(TARGET.0, crate::hitvol::PosedParts { data: body, segments: Vec::new(), weapon: None });
        a.insert_resource(parts);
        {
            let mut c = a.world_mut().resource_mut::<Combat>();
            c.forms.body_parts.insert(body, BodyPartData { edid: None, model: None, ragdoll: None, parts: vec![arm] });
            c.forms.weapons.get_mut(&GUN).unwrap().limb_dmg_mult = 0.5;
        }
        a
    };
    let condition = |a: &mut App| {
        a.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| rt.game.limb_conditions(TARGET)[2])
        })
    };
    let mut local = arm_app();
    fire_shot(&mut local, FormId::PLAYER_REF, Some(0));
    let expected = condition(&mut local);
    assert!(expected < 100.0 && expected > 0.0);

    let mut guest = arm_app();
    guest.world_mut().resource_mut::<CombatStats>().relay = Some(Vec::new());
    fire_shot(&mut guest, FormId::PLAYER_REF, Some(0));
    let sent = guest.world_mut().resource_mut::<CombatStats>().relay.as_mut().unwrap().pop().unwrap();
    let limb = sent.limb.unwrap();
    assert_eq!(limb.condition, fnv_game::combat::LEFT_ARM);
    assert_eq!(limb.damage, f64::from(sent.dealt));

    let mut host = arm_app();
    let hit = receive(host.world().resource(), host.world().resource(), sent);
    host.world_mut().write_message(RemoteHit { from_guest: true, by: SHOOTER, hit });
    host.update();
    assert_eq!(condition(&mut host), expected);
}
