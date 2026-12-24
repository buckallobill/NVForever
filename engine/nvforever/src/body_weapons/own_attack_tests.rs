//! #9836: a creature's own attack beside its flame, through the systems that share it:
//! `switch` chooses the arm, `npc_combat::fight` attacks with it. Made-up records, no
//! assets; the draw clips are taken as played.

use super::*;
use crate::attack_anims::{AttackTimes, Move, PlayAttack};
use crate::authored_test_records::*;
use crate::combat_tactics::Battle;
use crate::npc_combat::fight;
use bevy::ecs::system::RunSystemOnce;
use fnv_actor::weapon::WeaponAnim;
use fnv_combat::data::{ProjectileStats, WeaponStats};
use fnv_game::detection::{Band, Detection};
use nvf_play::combat::{ActorFire, ActorStrike, Combat};
use nvf_play::player::Player;
use std::collections::HashMap;

const BEAST: FormId = FormId(0x801);
const BASE: u32 = 0x802;
const FLAME: FormId = FormId(0x803);
const BREATH: FormId = FormId(0x808);
const LIST: u32 = 0x804;
const CELL: u32 = 0x805;
const NODE: &str = "ProjectileNode_Breath";
const FRAME: f32 = 0.1;

fn stance() -> Arc<Stance> {
    Arc::new(Stance {
        prefix: "2hl".into(),
        clips: BTreeMap::new(),
        weapon_only: BTreeMap::new(),
        facts: Default::default(),
        holster: String::new(),
        drawn: String::new(),
        weapon_node: 0,
        no_weapon_node: true,
        bones: HashMap::new(),
        weapon_rest: None,
        sneak_weapon_rest: None,
        grip: None,
        sneak_grip: None,
        holstered_off: Vec::new(),
        moves: Arc::default(),
        folder: String::new(),
        sneak: BTreeMap::new(),
        sneak_weapon_only: BTreeMap::new(),
        sneak_facts: Default::default(),
    })
}

/// The beast at the origin with its flame drawn, fighting the player.
fn fixture() -> World {
    // CREA DATA: type, three skills, health, two unused bytes, damage, attributes.
    let data = [vec![0, 50, 50, 50], le16(500), le16(0), le16(20), vec![5; 7]].concat();
    let beast = record(b"CREA", 0, BASE, &[
        sub(b"EDID", z("TestBeast")),
        sub(b"LNAM", u32s(&[LIST])),
        // Aggression, confidence (Foolhardy: without it a coward, which only flees), the rest nought.
        sub(b"AIDT", [vec![2, 4], vec![0; 18]].concat()),
        sub(b"DATA", data),
        sub(b"RNAM", vec![200]),
    ]);
    let placed = record(b"ACRE", 0, BEAST.0, &[sub(b"NAME", u32s(&[BASE])), sub(b"DATA", vec![0; 24])]);
    let cell = [record(b"CELL", 0, CELL, &[]), group(CELL.to_le_bytes(), 6, &group(CELL.to_le_bytes(), 9, &placed))].concat();
    let raw = [
        tes4(),
        top(b"WEAP", &record(b"WEAP", 0, FLAME.0, &[sub(b"EDID", z("TestFlame"))])),
        top(b"CREA", &beast),
        top(b"FLST", &record(b"FLST", 0, LIST, &[sub(b"EDID", z("TestBreaths")), sub(b"LNAM", u32s(&[FLAME.0]))])),
        top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &cell))),
    ]
    .concat();
    let plugins = Box::leak(Box::new(vec![fnv_esm::Plugin::parse(&raw, "Authored.esm".into()).unwrap()]));
    let mut script = ScriptState::over_plugins(plugins);
    let g = &mut script.rt.as_mut().unwrap().game;
    let mut sim = SimState { forms: g.world.forms, refs: g.world.placed, world: fnv_sim::World::new(g.world.forms, g.world.placed, Default::default()) };
    // The rules run on the simulation's world, swapped in for the frame.
    sim.world.add_item(BEAST, FLAME, 1).unwrap();
    assert!(g.start_combat(BEAST, FormId::PLAYER_REF));
    let seen = Detection { value: 100.0, band: Band::Detected, seen: true, ..Default::default() };
    g.detection.pairs.insert((BEAST, FormId::PLAYER_REF), (seen, 0.0));
    let lo = Box::leak(Box::new(fnv_esm::LoadOrder::new(plugins).unwrap()));
    let schema = Box::leak(Box::new(fnv_esm::Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap()));
    let play = nvf_play::PlayData {
        lo, schema, index: Box::leak(Box::default()), world: 0, interior: Some(CELL), eye: [0.0; 3],
        heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0, start_at_cell_spot: false, packages: false,
    };
    let mut combat = Combat::over_plugins(play);
    combat.forms.weapons.insert(FLAME, WeaponStats {
        edid: Some("TestFlame".into()), embedded: true, embedded_node: Some(NODE.into()), projectile: Some(BREATH),
        automatic: true, fire_rate: 5.0, clip_size: 20, attack_mult: 1.0, anim_mult: 1.0, max_range: 900.0, ..Default::default()
    });
    combat.forms.projectiles.insert(BREATH, ProjectileStats { kind: Some("Flame".into()), ..Default::default() });
    let mut world = World::new();
    world.insert_resource(Time::<()>::default());
    world.insert_resource(script);
    world.insert_resource(sim);
    world.insert_resource(combat);
    world.init_resource::<Fighters>();
    world.init_resource::<Battle>();
    world.init_resource::<BodyStats>();
    world.init_resource::<AttackTimes>();
    world.init_resource::<nvf_play::combat::held_grenade_probe::Probe>();
    world.init_resource::<Messages<ActorFire>>();
    world.init_resource::<Messages<ActorStrike>>();
    world.init_resource::<Messages<PlayAttack>>();
    world.insert_resource(Player { heading: 0.0, pitch: 0.0, eye_height: 64.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None });
    let skel = PreparedSkeleton {
        names: vec![Some("Bip01".into()), Some(NODE.into())],
        parents: vec![None, Some(0)],
        ..Default::default()
    };
    let rig = ActorRig { reference: BEAST.0, base: BASE, body: BASE, skeleton: String::new(), skel: Arc::new(skel), nodes: vec![], base_scale: 1.0 };
    let arm = |weapon, name: &str, stance, melee, max_range, dps| BodyArm {
        weapon, name: name.into(), stance, limb: None, blast: 0.0,
        rule: Arm { melee, min_range: 0.0, max_range, strike: 0.0, blast: 0.0, dps, usable: true },
    };
    let mut body = BodyArms {
        arms: vec![arm(Some(FLAME), "TestFlame", Some(stance()), false, 900.0, 30.0), arm(None, "its own attack", None, true, 0.0, 0.0)],
        current: None,
        since: None,
        own: Some(Arc::new(CreatureClips { clips: BTreeMap::new(), facts: Default::default() })),
    };
    let mut player = BlendPlayer::new(Vec::new(), Arc::new(Vec::new()));
    let e = world.spawn_empty().id();
    take_up(&mut world.commands(), e, &rig, &mut player, &mut body, Some(0), true);
    world.entity_mut(e).insert((rig, body, player, BodyMelee, GlobalTransform::from(crate::world::game_to_bevy()), InheritedVisibility::VISIBLE));
    world.flush();
    world
}

/// `seconds` of the fight with the player `d` units away: (shots, own blows begun).
fn fought(world: &mut World, d: f32, seconds: f32) -> (usize, usize) {
    world.resource_mut::<Player>().feet = [0.0, d, 0.0];
    let (mut shots, mut blows) = (0, 0);
    for _ in 0..(seconds / FRAME) as usize {
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(FRAME));
        world.run_system_once(fight).unwrap();
        world.run_system_once(switch).unwrap();
        for mut hold in world.query::<&mut WeaponHold>().iter_mut(world) {
            hold.anim = WeaponAnim::new(true);
        }
        shots += world.resource_mut::<Messages<ActorFire>>().drain().count();
        world.resource_mut::<Messages<ActorStrike>>().clear();
        blows += world.resource_mut::<Messages<PlayAttack>>().drain().filter(|a| a.melee && a.weapon.is_none() && a.kind == Move::Attack).count();
    }
    (shots, blows)
}

fn current(world: &mut World) -> Option<usize> {
    world.query::<&BodyArms>().single(world).unwrap().current
}

#[test]
fn a_creature_that_takes_up_its_own_attack_strikes_and_fires_no_more() {
    let mut world = fixture();
    let (shots, blows) = fought(&mut world, 700.0, 4.0);
    assert!(shots > 0, "its flame at a distance");
    assert_eq!((blows, current(&mut world)), (0, Some(0)));
    // It is to come as near as its own attack needs, not to stand off at its flame's distance.
    let strike = world.resource::<Fighters>().own_strike(BEAST.0).unwrap();
    assert!(strike > body_weapon::CLOSE, "the case of #9836: {strike}");
    let engage = world.resource::<ScriptState>().rt.as_ref().unwrap().game.awareness.engage[&BEAST];
    assert!(engage.0 < strike, "it stops at {} and strikes within {strike}", engage.0);

    // There: `switch` puts the flame away, and `fight` must not hand it back.
    let d = strike - 10.0;
    fought(&mut world, d, 2.0);
    assert_eq!(current(&mut world), Some(1), "its own attack");
    let (shots, blows) = fought(&mut world, d, 10.0);
    assert_eq!(shots, 0, "no breath while it uses its own attack");
    assert!(blows >= 2, "it strikes: {blows}");
    assert_eq!(current(&mut world), Some(1));

    // The player gone from its reach: the flame again.
    fought(&mut world, 700.0, 2.0);
    let (shots, blows) = fought(&mut world, 700.0, 4.0);
    assert_eq!((current(&mut world), blows), (Some(0), 0));
    assert!(shots > 0);
}
