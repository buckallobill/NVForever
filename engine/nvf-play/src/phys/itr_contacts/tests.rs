use fnv_collide::{CollisionObject, Iso, Motion, Shape};
use fnv_phys::{layers, HitVolume, RefPose};

use crate::script::{with_world, ScriptState};
use crate::sim::test_world::{item_base, placed, sim};
use crate::sim::SimState;

use super::*;

const FLOOR: FormId = FormId(0x810);
const CRATE: FormId = FormId(0x811);
const OTHER: FormId = FormId(0x812);
const CORPSE: FormId = FormId(0x813);
const TRIGGER: FormId = FormId(0x814);
const PLAYER: FormId = FormId::PLAYER_REF;

fn add_box(phys: &mut PhysState, r: FormId, position: [f32; 3], half: [f32; 3], fixed: bool) {
    let pose = RefPose { form_id: r.0, position, rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], scale: 1.0 };
    phys.world.add_ref(&pose, &[CollisionObject {
        node: None, node_block: 0, node_transform: Iso::IDENTITY, body_transform: Iso::IDENTITY,
        motion: if fixed { Motion::Static } else { Motion::Dynamic },
        layer: if fixed { layers::STATIC } else { layers::CLUTTER },
        mass: 10.0, friction: 0.5, restitution: 0.0,
        shape: Shape::Box { half_extents: half }.into(), shell: 0.0, material: None, wind: false,
    }]);
}

fn tick(script: &mut ScriptState, sim: &mut SimState, phys: &mut PhysState, triggers: &BTreeSet<(FormId, FormId)>) -> Option<BTreeSet<Contact>> {
    with_world(script.rt.as_mut().unwrap(), sim, |rt| {
        let now = collect(&rt.game, phys, triggers);
        rt.game.update_itr_contacts(now.clone().unwrap_or_default());
        now
    })
}

#[test]
fn itr_contact_events_collect_physics_and_only_send_transitions() {
    let mut sim = sim(vec![item_base(0x800)], vec![
        placed(CRATE.0, 0x800), placed(OTHER.0, 0x800), placed(FLOOR.0, 0x800),
        placed(CORPSE.0, 0x800), placed(TRIGGER.0, 0x800),
    ]);
    sim.world.get(PLAYER).unwrap();
    let mut script = ScriptState::over_no_plugins();
    let mut phys = PhysState::default();
    let triggers = BTreeSet::from([(TRIGGER, PLAYER)]);
    assert!(tick(&mut script, &mut sim, &mut phys, &triggers).is_none());

    add_box(&mut phys, FLOOR, [0.0, 0.0, -10.0], [500.0, 200.0, 10.0], true);
    add_box(&mut phys, CRATE, [200.0, 0.0, 9.5], [10.0; 3], false);
    add_box(&mut phys, OTHER, [219.0, 0.0, 9.5], [10.0; 3], false);
    phys.player = Some(phys.world.add_character(0, Default::default(), [0.0, 0.0, 0.0]));
    phys.world.set_actor_volume(CORPSE.0, HitVolume { feet: [20.0, 0.0, 1.0], radius: 8.0, height: 32.0, dead: true });
    phys.world.step();

    with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
        rt.game.run_source("SetOnContactWatch 1", fnv_game::game::RunCtx { self_ref: Some(CRATE), ..Default::default() }).unwrap();
        rt.game.run_source(r#"Player.SetOnContactWatch 1
SetEventHandler "ITR:OnContactBegin" (begin function {ref rOther, int iChannel}
PrintC "+%i|%g" rOther iChannel
end)
SetEventHandler "ITR:OnContactEnd" (begin function {ref rOther, int iChannel}
PrintC "-%i|%g" rOther iChannel
end)"#, Default::default()).unwrap();
    });
    let now = tick(&mut script, &mut sim, &mut phys, &triggers).unwrap();
    for contact in [
        Contact { watched: CRATE, other: Counterpart::Reference(OTHER), channel: Channel::RigidBody },
        Contact { watched: PLAYER, other: Counterpart::Reference(TRIGGER), channel: Channel::Phantom },
        Contact { watched: PLAYER, other: Counterpart::Reference(CORPSE), channel: Channel::DeadActorProximity },
    ] {
        assert!(now.contains(&contact), "{contact:?} missing from {now:?}");
    }
    for (watched, channel) in [(CRATE, Channel::RigidBody), (PLAYER, Channel::CharacterProxy)] {
        assert!(now.iter().any(|c| c.watched == watched && c.channel == channel
            && matches!(c.other, Counterpart::Static { reference: Some(FLOOR), .. })));
    }
    let count = script.rt.as_ref().unwrap().game.console_out.len();
    assert_eq!(count, now.len());
    tick(&mut script, &mut sim, &mut phys, &triggers);
    assert_eq!(script.rt.as_ref().unwrap().game.console_out.len(), count);
    phys.world.remove_ref(OTHER.0);
    tick(&mut script, &mut sim, &mut phys, &triggers);
    assert!(script.rt.as_ref().unwrap().game.console_out.contains(&"-00000812|0".to_owned()));

    with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
        rt.game.run_source("Player.SetOnContactWatch 0", Default::default()).unwrap();
    });
    let count = script.rt.as_ref().unwrap().game.console_out.len();
    sim.world.set_enabled(CRATE, false).unwrap();
    tick(&mut script, &mut sim, &mut phys, &BTreeSet::new());
    assert_eq!(script.rt.as_ref().unwrap().game.console_out.len(), count);
}

const WATCH_STATIC: &str = r#"Player.SetOnContactWatch 1
SetEventHandler "ITR:OnContactBegin" (begin function {ref rOther, int iChannel}
PrintC "+%i|%g" rOther iChannel
end)
SetEventHandler "ITR:OnContactEnd" (begin function {ref rOther, int iChannel}
PrintC "-%i|%g" rOther iChannel
end)"#;

fn floor_contact(wall: FormId) -> (SimState, ScriptState, PhysState) {
    let mut sim = sim(vec![item_base(0x800)], vec![placed(FLOOR.0, 0x800), placed(wall.0, 0x800)]);
    sim.world.get(PLAYER).unwrap();
    let mut script = ScriptState::over_no_plugins();
    script.rt.as_mut().unwrap().game.run_source(WATCH_STATIC, Default::default()).unwrap();
    let mut phys = PhysState::default();
    add_box(&mut phys, FLOOR, [0.0, 0.0, -10.0], [500.0, 200.0, 10.0], true);
    phys.player = Some(phys.world.add_character(0, Default::default(), [0.0; 3]));
    (sim, script, phys)
}

#[test]
fn itr_static_floor_and_wall_have_independent_edges() {
    let wall = FormId(0x815);
    let (mut sim, mut script, mut phys) = floor_contact(wall);
    let none = BTreeSet::new();
    let floor = tick(&mut script, &mut sim, &mut phys, &none).unwrap();
    assert_eq!(floor.len(), 1);
    add_box(&mut phys, wall, [26.0, 0.0, 60.0], [5.0, 100.0, 60.0], true);
    let both = tick(&mut script, &mut sim, &mut phys, &none).unwrap();
    assert_eq!(both.len(), 2);
    assert!(floor.is_subset(&both));
    tick(&mut script, &mut sim, &mut phys, &none);
    let player = phys.player.as_mut().unwrap();
    phys.world.place_character(player, [-50.0, 0.0, 0.0]);
    assert_eq!(tick(&mut script, &mut sim, &mut phys, &none), Some(floor));
    assert_eq!(script.rt.as_ref().unwrap().game.console_out, [
        "+00000000|1", "+00000000|1", "-00000000|1",
    ]);
}

#[test]
fn itr_contact_watch_rearmed_after_restore_starts_a_fresh_contact() {
    let (mut sim, mut script, mut phys) = floor_contact(FormId(0x815));
    let none = BTreeSet::new();
    let before = tick(&mut script, &mut sim, &mut phys, &none).unwrap();
    assert_eq!(before.len(), 1);
    let rt = script.rt.as_mut().unwrap();
    assert_eq!(rt.game.console_out, ["+00000000|1"]);
    let save = with_world(rt, &mut sim, |rt| rt.game.snapshot());
    rt.restore_save(&mut sim, save).unwrap();
    assert!(rt.game.other.itr.contact_watch.is_empty());
    // The test's lambda handlers were reset as well.
    rt.game.run_source(WATCH_STATIC, Default::default()).unwrap();
    assert_eq!(tick(&mut script, &mut sim, &mut phys, &none), Some(before));
    tick(&mut script, &mut sim, &mut phys, &none);
    assert_eq!(script.rt.as_ref().unwrap().game.console_out, ["+00000000|1"]);
}
