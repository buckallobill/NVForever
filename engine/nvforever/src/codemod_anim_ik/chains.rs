//! Hair, tails and straps on a mod's rig (`rig-chains@0.4.0`, `set-rig-chain`).
//!
//! A mod names a row of joints once. Every drawn frame the row swings after the movement of its
//! first joint, which stays as the mod and its clips pose it: each joint is a point pulled down,
//! slowed by the air and drawn back to its posed direction, held at its length and within a cone
//! (position-based dynamics, in metres, with the first joint as the origin of the frame). The
//! turns are added to the pose the mod wrote, which is written anew each frame.

use super::AnimIkRuntime;
use crate::codemod_gltf::{read_node_tree, CodeModAssetBudget, NodeTree};
use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase3e::{ChainChange, ChainDrive, ChainSpec};
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p3e::{fnv_codemod, Phase3eBridge};
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

/// Game units per metre.
const UNITS: f32 = 70.0;
const GRAVITY: f32 = 9.81;
/// The most a joint turns away from its pose, radians [design].
const CONE: f32 = 0.30;
/// Acceleration per metre away from the pose at stiffness 1, 1/s², at the first joint. The
/// last one has 35 % of it [tuned by eye].
const STIFFNESS: f32 = 400.0;
/// The most a joint is drawn toward its pose in one step, as a share of the way [design].
const MAX_SPRING_SHARE: f32 = 0.5;
/// How far past its length a joint may be left at the end of a step.
const UNSTRETCHED: f32 = 1.02;
/// A joint farther than this from the one before, metres, has gone wrong: start over [design].
const BLOWN: f32 = 6.0;
/// Seconds a step may take, how many a frame has at most, and passes over the joints in each.
const STEP: f32 = 1.0 / 120.0;
const MAX_STEPS: u32 = 6;
const PASSES: usize = 5;
/// Rigs with chains that swing at a time [design].
const MAX_RIGS: usize = 16;
/// A first joint faster than this, m/s, was put somewhere else.
const TELEPORT: f32 = 40.0;

/// The nodes a chain's bones are, each the direct child of the one before.
fn resolve(bones: &[String], (names, parents): (&BTreeMap<String, usize>, &BTreeMap<usize, Option<usize>>)) -> Result<Vec<usize>, String> {
    let mut nodes: Vec<usize> = Vec::with_capacity(bones.len());
    for name in bones {
        let &node = names.get(name).ok_or_else(|| format!("unknown rig node {name:?}"))?;
        if nodes.last().is_some_and(|&prev| parents.get(&node) != Some(&Some(prev))) {
            return Err(format!("{name:?} is not a direct child of the previous node"));
        }
        nodes.push(node);
    }
    Ok(nodes)
}

/// Mods hear of a wrong bone when they declare a chain, before the rig is there. The last model
/// asked for is kept: a horse declares half a dozen chains on a file of 16 MB.
pub(super) fn check_new_chains(world: &World) {
    let Some(bridge) = world.get_resource::<Phase3eBridge>() else { return };
    let Some(assets) = world.get_resource::<Phase2aBridge>().cloned() else { return };
    let last: Mutex<Option<(String, String, NodeTree)>> = Mutex::new(None);
    bridge.set_chain_validator(move |owner, path, bones| {
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        let known = last.as_ref().filter(|(o, p, _)| o == owner && p == path);
        if known.is_some_and(|(_, _, tree)| resolve(bones, (&tree.0, &tree.1)).is_ok()) {
            return Ok(());
        }
        // Another model, or the mod was loaded again with this one changed.
        // The rig's own load holds it to the player's limits.
        let tree = read_node_tree(&assets, &CodeModAssetBudget::total_conversion(), owner, path)?;
        let found = resolve(bones, (&tree.0, &tree.1)).map(|_| ());
        *last = Some((owner.to_owned(), path.to_owned(), tree));
        found
    });
}

pub(super) struct Chain {
    /// Empty: its bones are not on the rig.
    nodes: Option<Vec<usize>>,
    spec: ChainSpec,
    drive: ChainDrive,
    motion: Motion,
    offsets: Vec<Quat>,
}

pub(super) fn change(runtime: &mut AnimIkRuntime, key: (OwnerScope, HandleToken), id: String, change: ChainChange) {
    match change {
        ChainChange::Set(spec) => {
            let chain = Chain { nodes: None, spec, drive: default(), motion: default(), offsets: Vec::new() };
            runtime.chains.entry(key).or_default().insert(id, chain);
        }
        ChainChange::Clear => {
            if let Some(chains) = runtime.chains.get_mut(&key) {
                chains.remove(&id);
                if chains.is_empty() {
                    runtime.chains.remove(&key);
                }
            }
        }
        ChainChange::Drive(drive) => {
            if let Some(chain) = runtime.chains.get_mut(&key).and_then(|chains| chains.get_mut(&id)) {
                chain.drive = drive;
            }
        }
    }
}

/// One joint after the first, as posed.
struct Joint {
    /// Its place on the joint before, metres.
    off: Vec3,
    /// Its turn on the joint before.
    turn: Quat,
    /// Its pull back to that place, 1/s².
    pull: f32,
}

struct Forces {
    /// On every joint, m/s².
    push: Vec3,
    /// 1/s.
    damping: f32,
}

/// The joints' places and turns, the first joint included.
struct Points {
    pos: Vec<Vec3>,
    vel: Vec<Vec3>,
    /// Where each was when the step began.
    start: Vec<Vec3>,
    rot: Vec<Quat>,
    /// Where the first joint was last.
    pin: (Vec3, Quat),
}

impl Points {
    /// Every joint at rest on its pose.
    fn rest(joints: &[Joint], pin: (Vec3, Quat)) -> Self {
        let (mut pos, mut rot) = (vec![pin.0], vec![pin.1]);
        for (i, joint) in joints.iter().enumerate() {
            pos.push(pos[i] + rot[i] * joint.off);
            rot.push((rot[i] * joint.turn).normalize());
        }
        Self { vel: vec![Vec3::ZERO; pos.len()], start: pos.clone(), pos, rot, pin }
    }

    /// The turn joint `i` has while it does not swing: the frame the next one hangs in.
    fn unswung(&self, joints: &[Joint], i: usize) -> Quat {
        match i.checked_sub(1) {
            Some(before) => self.rot[before] * joints[before].turn,
            None => self.rot[0],
        }
    }

    /// Turn each joint to where the next one is.
    fn turn(&mut self, joints: &[Joint]) {
        for i in 1..self.pos.len() {
            let unswung = self.unswung(joints, i);
            self.rot[i] = match joints.get(i) {
                Some(next) => {
                    let rest = (unswung * next.off).normalize_or_zero();
                    let now = (self.pos[i + 1] - self.pos[i]).normalize_or_zero();
                    if rest == Vec3::ZERO || now == Vec3::ZERO {
                        unswung
                    } else {
                        (Quat::from_rotation_arc(rest, now) * unswung).normalize()
                    }
                }
                None => unswung,
            };
        }
    }

    /// Put joint `i + 1` at its length from joint `i`, within the cone. The first joint stays;
    /// two others share the way.
    fn hold(&mut self, joints: &[Joint], i: usize) {
        let d = self.pos[i + 1] - self.pos[i];
        let len = d.length();
        if len < 1e-6 {
            return;
        }
        let mut dir = d / len;
        let want = (self.unswung(joints, i) * joints[i].off).normalize_or_zero();
        if want != Vec3::ZERO {
            let angle = dir.dot(want).clamp(-1.0, 1.0).acos();
            if angle > CONE {
                let axis = dir.cross(want);
                let axis = if axis.length_squared() > 1e-10 { axis.normalize() } else { want.any_orthonormal_vector() };
                dir = Quat::from_axis_angle(axis, angle - CONE) * dir;
            }
        }
        let gap = d - dir * joints[i].off.length();
        if i == 0 {
            self.pos[1] -= gap;
        } else {
            self.pos[i + 1] -= gap * 0.5;
            self.pos[i] += gap * 0.5;
        }
    }

    /// On by `dt` seconds, with the first joint at `pin` by the end. True when it went wrong
    /// and was put to rest.
    fn step(&mut self, joints: &[Joint], pin: (Vec3, Quat), forces: &Forces, dt: f32) -> bool {
        let wanted = (dt / STEP).ceil().max(1.0) as u32;
        // The rest of a long frame is dropped, not caught up.
        let (steps, h) = if wanted > MAX_STEPS { (MAX_STEPS, STEP) } else { (wanted, dt / wanted as f32) };
        let keep = (-forces.damping * h).exp();
        let from = self.pin;
        for s in 1..=steps {
            let t = s as f32 / steps as f32;
            self.pos[0] = from.0.lerp(pin.0, t);
            self.rot[0] = from.1.slerp(pin.1, t);
            self.turn(joints);
            for i in 1..self.pos.len() {
                self.vel[i] = self.vel[i] * keep + forces.push * h;
                self.start[i] = self.pos[i];
                self.pos[i] += self.vel[i] * h;
            }
            for (i, joint) in joints.iter().enumerate() {
                let target = self.pos[i] + self.unswung(joints, i) * joint.off;
                let share = (joint.pull * h * h).clamp(0.0, MAX_SPRING_SHARE);
                self.pos[i + 1] = self.pos[i + 1].lerp(target, share);
            }
            for _ in 0..PASSES {
                for i in 0..joints.len() {
                    self.hold(joints, i);
                }
                self.turn(joints);
            }
            // A hard jerk leaves a long chain stretched: take that out from the first joint on.
            for (i, joint) in joints.iter().enumerate() {
                let d = self.pos[i + 1] - self.pos[i];
                let most = joint.off.length() * UNSTRETCHED;
                if d.length() > most {
                    self.pos[i + 1] = self.pos[i] + d.normalize() * most;
                }
            }
            self.turn(joints);
            for i in 1..self.pos.len() {
                self.vel[i] = (self.pos[i] - self.start[i]) / h;
            }
        }
        self.pin = pin;
        let wrong = (0..joints.len()).any(|i| {
            let far = joints[i].off.length().max(1.0) * BLOWN;
            !self.pos[i + 1].is_finite() || self.pos[i + 1].distance(self.pos[i]) > far
        });
        if wrong {
            *self = Self::rest(joints, pin);
        }
        wrong
    }
}

#[derive(Default)]
struct Motion {
    points: Option<Points>,
    /// The first joint's place and speed in the frame before, metres.
    previous: Option<(Vec3, Vec3)>,
}

impl Motion {
    /// The turn each joint after the first gets on top of its pose. `pose`: the first joint in
    /// the world, then each on the one before. `time` is what the agitation shakes by.
    fn step(&mut self, spec: &ChainSpec, drive: ChainDrive, pose: &[Transform], dt: f32, time: f32) -> Vec<Quat> {
        let dt = dt.clamp(1.0 / 240.0, 1.0 / 20.0);
        let anchor = pose[0].translation / UNITS;
        let (last, speed) = self.previous.unwrap_or((anchor, Vec3::ZERO));
        let mut velocity = (anchor - last) / dt;
        let mut acceleration = (velocity - speed) / dt;
        let jumped = velocity.length() > TELEPORT;
        if jumped {
            self.points = None;
            velocity = Vec3::ZERO;
            acceleration = Vec3::ZERO;
        }
        self.previous = Some((anchor, velocity));

        // The first joint carries the pivot of the second. Every point after that is the end of
        // one joint; the last one's is made up, as long as the joint before it.
        let parent = Transform { translation: Vec3::ZERO, ..pose[0] };
        let pivot = parent * pose[1];
        let pin = (pivot.translation / UNITS, pivot.rotation);
        let n = pose.len() - 1;
        let mut scale = parent.scale;
        let mut joints = Vec::with_capacity(n);
        for i in 1..=n {
            let incoming = scale * pose[i].translation / UNITS;
            scale *= pose[i].scale;
            let (off, turn) = match pose.get(i + 1) {
                Some(next) => (scale * next.translation / UNITS, next.rotation),
                None => (pose[i].rotation.inverse() * incoming, Quat::IDENTITY),
            };
            let taper = 1.0 - 0.65 * (i - 1) as f32 / (n - 1).max(1) as f32;
            joints.push(Joint {
                off: if off.length_squared() < 1e-10 { Vec3::Y * 0.15 } else { off },
                turn,
                pull: STIFFNESS * spec.stiffness * taper,
            });
        }
        let shake = Vec3::X * (time * 11.0).sin() * drive.agitation * 3.0;
        let forces = Forces {
            // The frame moves with the first joint, so its acceleration and the air it runs
            // into act on every other one. The air itself stands still.
            push: Vec3::NEG_Y * GRAVITY * spec.gravity - acceleration.clamp_length_max(50.0)
                + nvf_play::space::to_bevy(drive.accel) + shake - velocity * spec.drag,
            damping: spec.damping,
        };
        match self.points.as_mut().filter(|p| p.pos.len() == joints.len() + 1) {
            Some(points) => {
                if points.step(&joints, pin, &forces, dt) {
                    warn!("codemod[anim-ik]: a rig chain blew up and starts over from its pose");
                }
            }
            None => {
                let mut points = Points::rest(&joints, pin);
                if !jumped {
                    points.step(&joints, pin, &forces, dt);
                }
                self.points = Some(points);
            }
        }

        let Some(points) = &self.points else { return Vec::new() };
        let mut world = parent.rotation;
        let mut offsets = Vec::with_capacity(n);
        for (i, joint) in joints.iter().enumerate() {
            world *= pose[i + 1].rotation;
            let rest = joint.off.normalize_or_zero();
            let now = (world.inverse() * (points.pos[i + 1] - points.pos[i])).normalize_or_zero();
            let turn = if now == Vec3::ZERO || rest == Vec3::ZERO { Quat::IDENTITY } else { Quat::from_rotation_arc(rest, now) };
            let turn = Quat::from_scaled_axis(turn.to_scaled_axis().clamp_length_max(CONE));
            world *= turn;
            offsets.push(turn);
        }
        offsets
    }
}

/// Swing every chain and add its turns to the pose just written.
pub(super) fn simulate(
    time: Res<Time>,
    photo: Option<Res<nvf_play::photo_mode::PhotoMode>>,
    paused: Option<Res<nvf_play::pause::Paused>>,
    play: Option<Res<State<nvf_play::PlayState>>>,
    mut runtime: ResMut<AnimIkRuntime>,
    mut transforms: Query<&mut Transform>,
) {
    use nvf_play::PlayState;
    let runtime = &mut *runtime;
    let dt = time.delta_secs();
    let held = dt <= 0.0
        || photo.is_some_and(|p| p.on)
        || paused.is_some_and(|p| p.0)
        || play.is_some_and(|s| matches!(s.get(), PlayState::Menu | PlayState::Loading));
    for (rank, (key, chains)) in runtime.chains.iter_mut().enumerate() {
        let Some(rig) = runtime.rigs.get(key) else { continue };
        for (id, chain) in chains {
            if rank >= MAX_RIGS {
                (chain.motion, chain.drive) = default();
                chain.offsets.clear();
                continue;
            }
            let nodes = chain.nodes.get_or_insert_with(|| {
                resolve(&chain.spec.bones, (&rig.named_nodes, &rig.node_parents)).unwrap_or_else(|reason| {
                    warn!("codemod[anim-ik]: {}: chain {id:?} does not swing: {reason}", key.0.mod_id);
                    Vec::new()
                })
            });
            let Some(&first) = nodes.first() else { continue };

            // The world transforms are still last frame's here: put this frame's together.
            let local = |node: usize| transforms.get(*rig.node_entities.get(&node)?).ok().copied();
            let Some(mut world) = local(first) else { continue };
            let mut at = first;
            while let Some(&Some(parent)) = rig.node_parents.get(&at) {
                let Some(tf) = local(parent) else { break };
                world = tf * world;
                at = parent;
            }
            let Ok(root) = transforms.get(rig.root) else { continue };
            let mut pose = vec![*root * world];
            pose.extend(nodes[1..].iter().filter_map(|&node| local(node)));
            let sound = |p: &Transform| {
                p.translation.is_finite() && p.rotation.is_finite() && p.scale.is_finite() && p.scale.abs().min_element() > 0.0
            };
            if pose.len() != nodes.len() || !pose.iter().all(sound) {
                chain.motion = default();
                continue;
            }
            if held {
                chain.motion.previous = Some((pose[0].translation / UNITS, Vec3::ZERO));
            } else {
                chain.offsets = chain.motion.step(&chain.spec, std::mem::take(&mut chain.drive), &pose, dt, time.elapsed_secs());
            }
            for (node, &offset) in nodes[1..].iter().zip(&chain.offsets) {
                if let Some(mut tf) = rig.node_entities.get(node).and_then(|&e| transforms.get_mut(e).ok()) {
                    tf.rotation = (tf.rotation * offset).normalize();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase3e::ChainRegistry;

    const DT: f32 = 1.0 / 60.0;

    fn spec() -> ChainSpec {
        ChainSpec { bones: vec!["Pin".into(), "Tip".into()], stiffness: 0.6, damping: 9.0, drag: 3.0, gravity: 0.5, wind_scale: 1.0 }
    }

    /// Four joints of 0.2 m that hang down from the first.
    fn pose() -> [Transform; 5] {
        let mut p = [Transform::from_xyz(0.0, -14.0, 0.0); 5];
        p[0] = Transform::IDENTITY;
        p
    }

    fn run(m: &mut Motion, p: &[Transform]) -> Vec<Quat> {
        m.step(&spec(), default(), p, DT, 0.0)
    }

    fn at(m: &Motion, i: usize) -> Vec3 {
        m.points.as_ref().unwrap().pos[i]
    }

    #[test]
    fn a_chain_trails_while_running_and_hangs_straight_after() {
        let mut m = Motion::default();
        let mut p = pose();
        for _ in 0..120 {
            p[0].translation.x += 4.0 * UNITS * DT;
            run(&mut m, &p);
        }
        assert!(at(&m, 4).x < -0.02);
        for _ in 0..360 {
            run(&mut m, &p);
        }
        assert!(at(&m, 4).distance(Vec3::NEG_Y) < 0.01);
    }

    #[test]
    fn gravity_bends_a_level_chain_down_and_it_comes_to_rest() {
        let mut p = pose();
        p[0].rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let mut m = Motion::default();
        for _ in 0..240 {
            run(&mut m, &p);
        }
        let tip = at(&m, 4);
        assert!(tip.y < -0.01);
        run(&mut m, &p);
        assert!(tip.distance(at(&m, 4)) < 0.002);
    }

    #[test]
    fn joints_keep_their_length_and_cone_through_a_hard_jerk() {
        let mut m = Motion::default();
        let mut p = pose();
        for i in 0..240 {
            p[0].translation.x += if (i / 10) % 2 == 0 { 30.0 } else { -30.0 };
            for turn in run(&mut m, &p) {
                assert!(turn.is_finite() && turn.to_scaled_axis().length() <= CONE + 1e-3);
            }
            for i in 0..4 {
                assert!(at(&m, i).distance(at(&m, i + 1)) < 0.2 * UNSTRETCHED + 1e-3);
            }
        }
    }

    #[test]
    fn a_jump_to_another_place_starts_from_the_pose() {
        let mut p = pose();
        let mut m = Motion::default();
        for _ in 0..30 {
            p[0].translation.x += 4.0 * UNITS * DT;
            run(&mut m, &p);
        }
        p[0].translation.x = 1e6;
        for turn in run(&mut m, &p) {
            assert!(turn.is_finite() && turn.to_scaled_axis().length() < 0.001);
        }
        assert_eq!(m.previous.unwrap().1, Vec3::ZERO);
    }

    #[test]
    fn bad_paths_numbers_and_too_many_are_refused() {
        let names = BTreeMap::from([("Pin".into(), 0), ("Tip".into(), 1)]);
        let parents = BTreeMap::from([(0, None), (1, Some(0))]);
        let found = |bones: &[&str]| resolve(&bones.iter().map(|b| b.to_string()).collect::<Vec<_>>(), (&names, &parents));
        assert_eq!(found(&["Pin", "Tip"]), Ok(vec![0, 1]));
        assert!(found(&["Tip", "Pin"]).is_err());
        assert!(found(&["Pin", "tip"]).is_err());

        let mut registry = ChainRegistry::default();
        for len in [1, 9] {
            let set = ChainChange::Set(ChainSpec { bones: vec!["Pin".into(); len], ..spec() });
            assert!(registry.validate("a", &set).is_err());
        }
        assert!(registry.validate("a", &ChainChange::Set(ChainSpec { drag: f32::NAN, ..spec() })).is_err());
        for i in 0..8 {
            registry.apply(&i.to_string(), &ChainChange::Set(spec()));
        }
        assert!(registry.validate("a", &ChainChange::Set(spec())).is_err());
        assert!(registry.validate("0", &ChainChange::Set(spec())).is_ok());
        assert!(registry.validate("0", &ChainChange::Drive(ChainDrive { agitation: 1.1, ..default() })).is_err());
    }

    #[test]
    fn turns_go_on_top_of_the_pose_and_a_drive_lasts_one_step() {
        use bevy::ecs::system::RunSystemOnce;
        let mut w = World::new();
        let mut time = Time::<()>::default();
        time.advance_by(std::time::Duration::from_secs_f32(DT));
        w.insert_resource(time);
        let root = w.spawn(Transform::IDENTITY).id();
        let pin = w.spawn(Transform::IDENTITY).id();
        let base = Transform::from_xyz(0.0, -14.0, 0.0).with_rotation(Quat::from_rotation_y(0.7));
        let tip = w.spawn(base).id();
        let owner = OwnerScope::new(SessionEpoch(1), "test", InstanceGeneration(1), TierKind::Gameplay);
        let rig = super::super::LiveSkinnedRig {
            owner: owner.clone(),
            root,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::from([(0, pin), (1, tip)]),
            node_base_transforms: default(),
            node_parents: BTreeMap::from([(0, None), (1, Some(0))]),
            named_nodes: BTreeMap::from([("Pin".into(), 0), ("Tip".into(), 1)]),
            animations: vec![],
            active_clips: vec![],
            joint_overrides: default(),
            tracks: default(),
            morphs: vec![],
            vats_ref_id: None,
            bounds: None,
            hit_material: None,
        };
        let key = (owner, HandleToken::new(1).unwrap());
        let mut runtime = AnimIkRuntime::default();
        runtime.rigs.insert(key.clone(), rig);
        change(&mut runtime, key.clone(), "a".into(), ChainChange::Set(spec()));
        w.insert_resource(runtime);
        w.run_system_once(simulate).unwrap();
        assert!(w.get::<Transform>(tip).unwrap().rotation.angle_between(base.rotation) < 1e-3, "at rest");

        let drive = ChainDrive { accel: [100.0, 0.0, 0.0], ..default() };
        change(&mut w.resource_mut::<AnimIkRuntime>(), key.clone(), "a".into(), ChainChange::Drive(drive));
        *w.get_mut::<Transform>(tip).unwrap() = base;
        w.run_system_once(simulate).unwrap();
        assert!(w.get::<Transform>(tip).unwrap().rotation.angle_between(base.rotation) > 1e-3, "pushed");
        assert_eq!(w.resource::<AnimIkRuntime>().chains[&key]["a"].drive, ChainDrive::default());

        change(&mut w.resource_mut::<AnimIkRuntime>(), key, "a".into(), ChainChange::Clear);
        assert!(w.resource::<AnimIkRuntime>().chains.is_empty());
    }
}
