//! How a limp body falls when it is asked for, for everyone (the setting Experimental ragdolls,
//! [`PhysWorld::set_limp_feel_of_all`]) or by a code mod for one actor ([`PhysWorld::set_limp_feel`], which goes before
//! it); docs/spec-notes/ragdoll.md §9 [design]. Nobody else is ever touched: their ragdolls are the original's.
//!
//! - **Soft stops.** A joint slows as it nears a limit instead of meeting it at full speed. The brake is the motor that
//!   already holds the joint's friction (`super::joint`), turned up while the joint moves towards the stop by what the
//!   stretch it covers in the step takes off it, so every frame rate brakes alike. The motor's target is no turning at
//!   all, so the solver only ever takes speed away with it: no energy is added and the limits themselves stay where the
//!   skeleton has them.
//! - **A pull to a relaxed pose.** A pair of turns, on a limb and on what it hangs from, at most a share of what the
//!   limb's own weight turns it with: gravity wins, and the pull decides only what gravity leaves open. Never more in a
//!   step than brings the two to the speed it wants, and it fades out as the body comes to rest.
//! - **Scattered limbs.** A body thrown by a blast turns over with its feet behind, and each arm and leg swings its own
//!   way. The push as a whole is not changed, and no movement energy is added, so nobody flies further for it.

use super::{hinge_bend, joint_friction, person_axes, swing_turn, within_stops, RagdollBodies, JOINT_DAMPING};
use crate::convert::vec3;
use crate::world::PhysWorld;
use fnv_collide::ragdoll::{JointKind, RagdollJoint};
use fnv_collide::Iso;
use rapier3d::math::{Matrix, Rotation};
use rapier3d::prelude::*;
use std::collections::BTreeMap;

/// The most of a joint's range that may be soft at each stop, and the most of a limb's weight the pull may have: past
/// a third of it, limbs on the ground push the body about.
pub const MAX_SOFT: f32 = 0.5;
pub const MAX_PULL: f32 = 0.33;

/// The brake at the stop itself, per second, falling to nothing at the soft part's edge. Through a soft part of 0.3
/// radians it takes 6 radians a second off a joint, whatever the frame rate.
const BRAKE: f32 = 60.0;
/// A joint this slow is not braked, rad/s: a limb that sinks against its stop would creep there, and fall asleep on the way.
const BRAKE_FROM: f32 = 1.0;
/// No soft part is wider than this, radians.
const SOFT_WIDEST: f32 = 0.5;
/// The turn from which a limb is pulled in full, radians, and the turning speed at which the pull lets go, rad/s.
const PULL_FULL: f32 = 0.6;
const PULL_SPEED: f32 = 4.0;
/// The share of the way to that speed the pull takes two bodies in one step: a pelvis is pulled by three joints at once,
/// and in full they would throw it past where each wants it, a little further every step.
const PULL_STEP: f32 = 0.5;
/// A body whose middle is slower than this (game units a second) has come down: the pull fades within this time, seconds.
/// Not measured by its limbs, which the pull itself may keep moving. Kept up longer it worked an arm the body lies on out
/// of its shoulder's stops, where it stayed.
const QUIET_SPEED: f32 = 40.0;
const QUIET_FADE: f32 = 0.25;
/// A limp body's first fall lasts until its middle went up or down slower than this (game units a second) for this
/// long, seconds: longer than the top of a throw takes. In it the body is neither braked nor pulled: both made people
/// sink to the ground in 0.9 s where the original's drop in 0.65. Only that one fall: a body shoved or dragged later
/// also goes up and down, and without the brake its swinging limbs ran into their stops and stayed past them.
const FALL_SPEED: f32 = 25.0;
const LANDED_AFTER: f32 = 0.15;
/// A limp body that has not begun to fall within this time, seconds, lay there already.
const FALLS_WITHIN: f32 = 0.5;
/// Nothing is pulled at a joint this far past its stops, radians, or at one next to it: the pull would push it on.
const PULL_WITHIN: f32 = 0.03;
/// The stiffness of a damped joint's motor while it brakes: stiff, and told from a friction motor's
/// ([`super::JOINT_FRICTION_STIFFNESS`]), so that the joint is given its damping back.
const DAMPED_BRAKE: f32 = 5.0e3;
/// What hangs on a joint has at least the inertia of its mass this far from the axis, metres.
const LEAST_ARM: f32 = 0.04;

/// A body slower than this is only shoved over, not thrown, game units a second, and is not scattered again within this
/// time, seconds. Turned over by a shove (PushActorAway's force 5: 212), people came down hunched on their knees and face.
const SCATTER_FROM: f32 = 300.0;
const SCATTER_AGAIN: f64 = 0.4;
/// The turning over of a body blown off its feet, a share of its speed over its height, and the most of it, rad/s.
const LAG: f32 = 0.35;
const LAG_MOST: f32 = 2.5;
/// A limb's swing, rad/s for each metre a second it is thrown with, and the most of it.
const SWING: f32 = 0.7;
const SWING_MOST: f32 = 6.0;
/// How far up a skeleton's trunk points in the bind pose when it stands on two legs (the cosine).
const UPRIGHT: f32 = 0.7;
/// What hangs on a joint is a limb when it has between these shares of the body's mass.
const LIMB_MASS: [f32; 2] = [0.03, 0.3];

/// Where one joint rests, by the bone it moves (the end of its name, "L Calf").
#[derive(Debug, Clone, PartialEq)]
pub struct RelaxedJoint {
    pub bone: String,
    /// Radians: a hinge's bend from straight, or how far the limb is forward of hanging.
    pub bend: f32,
    /// Radians: how far the limb is out to its side. Not for a hinge.
    pub out: f32,
}

/// How a limp body falls. Each part is off at 0.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LimpFeel {
    /// The share of each joint's range, at each stop, over which it slows (up to [`MAX_SOFT`]).
    pub soft: f32,
    /// The pull to the relaxed pose, a share of the limb's own weight (up to [`MAX_PULL`]).
    pub pull: f32,
    /// How much a blast scatters the limbs, 0 to 1.
    pub scatter: f32,
    /// Joints not named here rest in the middle of their range.
    pub relaxed: Vec<RelaxedJoint>,
}

impl LimpFeel {
    /// The setting's own. The angles are a weightless person's relaxed pose, hips and shoulders less far as this body
    /// lies on the ground, the two sides a little apart.
    pub fn natural() -> Self {
        let joint = |bone: &str, bend, out| RelaxedJoint { bone: bone.into(), bend, out };
        LimpFeel {
            soft: 0.25,
            pull: 0.15,
            scatter: 1.0,
            relaxed: vec![
                joint("L Calf", 0.82, 0.0),
                joint("R Calf", 0.75, 0.0),
                joint("L Forearm", 1.01, 0.0),
                joint("R Forearm", 1.1, 0.0),
                joint("L Thigh", 0.5, 0.18),
                joint("R Thigh", 0.42, 0.2),
                joint("L UpperArm", 0.5, 0.7),
                joint("R UpperArm", 0.55, 0.65),
            ],
        }
    }

    /// Every value within its limits; `None` when that leaves every part off.
    fn held(self) -> Option<Self> {
        let held = |v: f32, most: f32| if v.is_finite() { v.clamp(0.0, most) } else { 0.0 };
        let feel = LimpFeel {
            soft: held(self.soft, MAX_SOFT),
            pull: held(self.pull, MAX_PULL),
            scatter: held(self.scatter, 1.0),
            relaxed: self.relaxed.into_iter().filter(|r| r.bend.is_finite() && r.out.is_finite()).collect(),
        };
        (feel.soft > 0.0 || feel.pull > 0.0 || feel.scatter > 0.0).then_some(feel)
    }
}

/// Who falls how, and where each body is with it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Limp {
    /// Everybody without one of their own.
    all: Option<LimpFeel>,
    asked: BTreeMap<u32, LimpFeel>,
    states: BTreeMap<u32, State>,
}

impl Limp {
    fn of(&self, form_id: u32) -> Option<&LimpFeel> {
        self.asked.get(&form_id).or(self.all.as_ref())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_none() && self.asked.is_empty()
    }
}

/// Where a limp body is with its first fall.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Fall {
    #[default]
    Before,
    Falling,
    Over,
}

/// What one body needs from step to step.
#[derive(Debug, Clone, Default)]
struct State {
    /// Its first fall, and for how long its middle has been level before or in it, seconds.
    fall: Fall,
    /// It was thrown into this fall and scattered: braked all the way ([`PhysWorld::limp_flies`]).
    thrown: bool,
    level: f32,
    /// How long the body has been quiet, seconds.
    quiet: f32,
    /// How often it was scattered, for the next throw's own directions, and when last.
    throws: u32,
    thrown_at: Option<f64>,
}

/// What hangs on one side of a joint: its mass, its middle, and its inertia about the joint's point.
#[derive(Debug, Clone, Copy, Default)]
struct Side {
    mass: f32,
    middle: Vector,
    /// Every part's mass and arm from the joint's point, summed as `m r²` and, for an axis, less `m (r·axis)²`.
    round: f32,
    along: [f32; 6],
    /// Every part's inertia about its own middle, summed (the columns, world).
    own: [Vector; 3],
}

/// A part's inertia about its own middle, by columns in world axes.
fn own_inertia(b: &RigidBody) -> [Vector; 3] {
    let (turned, own) = (b.position().rotation, b.mass_properties().local_mprops.reconstruct_inertia_matrix());
    [Vector::X, Vector::Y, Vector::Z].map(|axis| turned * (own * (turned.inverse() * axis)))
}

impl Side {
    fn add(&mut self, mass: f32, arm: Vector, own: &[Vector; 3]) {
        self.mass += mass;
        self.middle += arm * mass;
        self.round += mass * arm.length_squared();
        for (sum, column) in self.own.iter_mut().zip(own) {
            *sum += *column;
        }
        for (sum, v) in self.along.iter_mut().zip([arm.x * arm.x, arm.y * arm.y, arm.z * arm.z, arm.x * arm.y, arm.y * arm.z, arm.z * arm.x]) {
            *sum += mass * v;
        }
    }

    /// Its inertia about `axis` (a unit vector) through the joint's point.
    fn about(&self, axis: Vector) -> f32 {
        let [xx, yy, zz, xy, yz, zx] = self.along;
        let along = xx * axis.x * axis.x + yy * axis.y * axis.y + zz * axis.z * axis.z + 2.0 * (xy * axis.x * axis.y + yz * axis.y * axis.z + zx * axis.z * axis.x);
        let own = axis.dot(self.own[0] * axis.x + self.own[1] * axis.y + self.own[2] * axis.z);
        (self.round - along + own).max(self.mass * LEAST_ARM * LEAST_ARM)
    }
}

/// The inertia two sides of a joint turn against each other with.
fn between(a: f32, b: f32) -> f32 {
    if a > 0.0 && b > 0.0 {
        a * b / (a + b)
    } else {
        0.0
    }
}

/// What the soft part takes off a joint's speed from its edge to `room` short of the stop, rad/s, when it is `zone` wide.
fn taken(room: f32, zone: f32) -> f32 {
    BRAKE * zone / 3.0 * (1.0 - room / zone).clamp(0.0, 1.0).powi(3)
}

/// The speed a joint loses in a step of `dt` that starts `room` short of a stop, moving at it with `speed`: what the soft
/// part takes over the stretch it then covers. None outside the soft part, `zone` wide, and none past the stop.
fn brake(room: f32, speed: f32, zone: f32, dt: f32) -> f32 {
    if !(zone > 0.0 && room > 0.0 && speed > 0.0 && room - speed * dt < zone) {
        return 0.0;
    }
    // The faster it leaves the step the more it has lost on the way: the two meet at one speed.
    let (mut left, mut most) = (0.0, speed);
    for _ in 0..16 {
        let mid = (left + most) * 0.5;
        if mid + taken(room - mid * dt, zone) - taken(room, zone) > speed {
            most = mid;
        } else {
            left = mid;
        }
    }
    (speed - most).min((speed - BRAKE_FROM).max(0.0))
}

/// The [`brake`] for an angle `at` moving at `rate` between the stops `lo` and `hi`, `soft` of the range soft at each.
fn range_brake(at: f32, rate: f32, (lo, hi): (f32, f32), soft: f32, dt: f32) -> f32 {
    // A broken file's limits (the wrong way round, not numbers) brake nothing.
    if lo >= hi || lo.is_nan() || hi.is_nan() {
        return 0.0;
    }
    let room = if rate > 0.0 { hi - at } else { at - lo };
    brake(room, rate.abs(), ((hi - lo) * soft).min(SOFT_WIDEST), dt)
}

/// A number from 0 to 1, always the same for the same three.
fn chance(actor: u32, throw: u32, n: u32) -> f32 {
    let mut x = (u64::from(actor) << 32 | u64::from(throw) << 8) ^ (u64::from(n) + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((x ^ (x >> 31)) >> 40) as f32 / (1u32 << 24) as f32
}

/// The bodies on body `from`'s side of joint `without`, `from` first.
fn side_of(r: &RagdollBodies, without: usize, from: usize) -> Vec<usize> {
    let mut out = vec![from];
    let mut at = 0;
    while let Some(&here) = out.get(at) {
        for (ji, j) in r.data.joints.iter().enumerate() {
            let next = if j.a == here { j.b } else if j.b == here { j.a } else { continue };
            if ji != without && !r.cut.contains(&ji) && !out.contains(&next) {
                out.push(next);
            }
        }
        at += 1;
    }
    out
}

/// A body's turn alone, for a joint's angles.
fn turned_only(q: Rotation) -> Iso {
    let m = Matrix::from_quat(q);
    Iso { translation: [0.0; 3], rotation: [m.x_axis.x, m.y_axis.x, m.z_axis.x, m.x_axis.y, m.y_axis.y, m.z_axis.y, m.x_axis.z, m.y_axis.z, m.z_axis.z] }
}

/// How far a hinge that is `straight` in the bind pose rests bent, between its stops `lo` and `hi`: as `told`, or midway.
/// `None` for a broken file's limits that are not numbers.
fn hinge_rest(straight: f32, lo: f32, hi: f32, told: Option<f32>) -> Option<f32> {
    // From straight to the far stop, and as far the other way as the near one.
    let (most, least) = if straight - lo > hi - straight { (straight - lo, straight - hi) } else { (hi - straight, lo - straight) };
    if !(most - least).is_finite() {
        return None;
    }
    Some(told.map_or((most + least) * 0.5, |bend| bend.clamp(least.min(most), most.max(least))))
}

/// The turn (world, an axis times radians, of body `a`) that takes joint `j` to its relaxed place.
fn relaxed_turn(r: &RagdollBodies, j: &RagdollJoint, s: f32, axes: Option<(Vector, Vector)>, relaxed: &[RelaxedJoint], limb: Vector, turned: (Rotation, Rotation)) -> Option<Vector> {
    let bone = r.data.bodies.get(j.a)?.object.node.as_deref().unwrap_or_default();
    let told = relaxed.iter().find(|x| !x.bone.is_empty() && bone.ends_with(&x.bone));
    match j.kind {
        JointKind::Hinge { limits: Some([lo, hi]), .. } => {
            let (a, b) = (r.data.bodies.get(j.a)?, r.data.bodies.get(j.b)?);
            let (bend, axis) = hinge_bend(j, (&a.rest(), &b.rest()), turned.0, turned.1)?;
            let to = hinge_rest(j.angles(&a.rest(), &b.rest()).twist, lo, hi, told.map(|t| t.bend))?;
            Some(axis * (to - bend))
        }
        JointKind::Ragdoll { twist_a, twist_b, plane_b, cone_max, plane_min, plane_max, .. } => {
            if cone_max.is_nan() || plane_min.is_nan() || plane_max.is_nan() {
                return None;
            }
            if let Some(turn) = told.zip(axes).and_then(|(t, axes)| swing_turn(&r.data, j, s, axes, limb, turned, (t.bend, t.out))) {
                return Some(turn);
            }
            // The middle of its cone, or of what its plane limits leave of it.
            let (now, axis, side) = ((turned.0 * vec3(twist_a)).normalize_or_zero(), (turned.1 * vec3(twist_b)).normalize_or_zero(), (turned.1 * vec3(plane_b)).normalize_or_zero());
            let (low, high) = (plane_min.max(-cone_max), plane_max.min(cone_max));
            let lean = (low + high) * 0.5;
            let side = (side - axis * side.dot(axis)).normalize_or_zero();
            let to = within_stops(axis * lean.cos() + side * lean.sin(), axis, side, [plane_min, plane_max], cone_max);
            let way = now.cross(to);
            Some(way.normalize_or_zero() * way.length().atan2(now.dot(to)))
        }
        _ => None,
    }
}

/// One axis of a joint as this step wants it: the speed the brake takes off it (rad/s), the inertia it holds (what hangs on
/// the joint), how fast that turns, and the inertia of the joint's two bodies alone, which the solver measures a damped
/// motor by.
#[derive(Debug, Clone, Copy)]
struct Brake {
    axis: JointAxis,
    lost: f32,
    inertia: f32,
    speed: f32,
    pair: f32,
}

impl Brake {
    const fn off(axis: JointAxis) -> Self {
        Brake { axis, lost: 0.0, inertia: 0.0, speed: 0.0, pair: 0.0 }
    }

    const NONE: [Brake; 3] = [Brake::off(JointAxis::AngX), Brake::off(JointAxis::AngY), Brake::off(JointAxis::AngZ)];
}

/// A joint's motors as this step wants them, and its own friction.
struct Braked {
    joint: ImpulseJointHandle,
    friction: f32,
    axes: [Brake; 3],
}

impl PhysWorld {
    /// Have actor `form_id`'s body fall as `feel` says whenever it is limp, as a corpse, knocked out or in a code mod's
    /// rig, until this is called again; `None` gives it back the original's fall. Kept while it has no ragdoll and through
    /// every new one. A body already flying is scattered as it starts. Values are kept within their limits; one that is not a number is 0.
    pub fn set_limp_feel(&mut self, form_id: u32, feel: Option<LimpFeel>) {
        let part = |w: &PhysWorld, of: fn(&LimpFeel) -> f32| w.limp.of(form_id).map_or(0.0, of);
        let (soft, scatter) = (part(self, |f| f.soft), part(self, |f| f.scatter));
        match feel.and_then(LimpFeel::held) {
            Some(feel) => self.limp.asked.insert(form_id, feel),
            None => self.limp.asked.remove(&form_id),
        };
        if soft > 0.0 && part(self, |f| f.soft) <= 0.0 {
            self.release_brakes(form_id);
        }
        // A mod hears of a blast a frame after it threw them.
        if scatter <= 0.0 && part(self, |f| f.scatter) > 0.0 {
            self.scatter_limbs(form_id);
        }
    }

    /// How a code mod has the actor's limp body fall ([`PhysWorld::set_limp_feel`]).
    pub fn limp_feel(&self, form_id: u32) -> Option<&LimpFeel> {
        self.limp.asked.get(&form_id)
    }

    /// Have every actor's limp body fall as `feel` says, but for those a code mod asked for
    /// ([`PhysWorld::set_limp_feel`]); `None`, as at first: the original's fall.
    pub fn set_limp_feel_of_all(&mut self, feel: Option<LimpFeel>) {
        let soft = |f: &Option<LimpFeel>| f.as_ref().is_some_and(|f| f.soft > 0.0);
        let was = soft(&self.limp.all);
        self.limp.all = feel.and_then(LimpFeel::held);
        if was && !soft(&self.limp.all) {
            let ids: Vec<u32> = self.ragdolls.keys().copied().filter(|id| !self.limp.asked.contains_key(id)).collect();
            for id in ids {
                self.release_brakes(id);
            }
        }
    }

    /// How every actor's limp body falls ([`PhysWorld::set_limp_feel_of_all`]).
    pub fn limp_feel_of_all(&self) -> Option<&LimpFeel> {
        self.limp.all.as_ref()
    }

    /// Put the joints' motors back to their own friction or damping.
    fn release_brakes(&mut self, form_id: u32) {
        let Some(r) = self.ragdolls.get(&form_id) else { return };
        let mut all = Vec::new();
        for (ji, j) in r.data.joints.iter().enumerate() {
            if let Some(&joint) = r.joints.get(ji).and_then(|h| h.first()).filter(|_| !r.powered.contains(&j.a)) {
                all.push(Braked { joint, friction: self.friction_of(r, j), axes: Brake::NONE });
            }
        }
        for b in all {
            self.set_brakes(&b);
        }
    }

    /// The friction torque joint `j` was built with.
    fn friction_of(&self, r: &RagdollBodies, j: &RagdollJoint) -> f32 {
        if r.object {
            0.0
        } else {
            joint_friction(j.max_friction, 7.0 * r.scale.max(1e-3) * self.k)
        }
    }

    /// Set a joint's motors: its friction, and what the brake adds to it. The joint is touched only where that changes.
    fn set_brakes(&mut self, b: &Braked) {
        let dt = self.w.integration_parameters.dt;
        let Some(joint) = self.w.impulse_joints.get(b.joint) else { return };
        // A living rig's limp joint has damping in place of friction, whatever the skeleton stores.
        let mut set = [None; 3];
        for (set, &Brake { axis, lost, inertia, speed, pair }) in set.iter_mut().zip(&b.axes) {
            let Some(m) = joint.data.motor(axis) else { continue };
            let damped = m.damping < super::JOINT_FRICTION_STIFFNESS || b.friction <= 0.0;
            let brake = if lost > 0.0 && dt > 0.0 { inertia * lost / dt } else { 0.0 };
            let (damping, most) = if damped && brake <= 0.0 {
                (JOINT_DAMPING, f32::MAX)
            } else if damped {
                (DAMPED_BRAKE, brake + JOINT_DAMPING * pair * speed)
            } else {
                (super::JOINT_FRICTION_STIFFNESS, b.friction + brake)
            };
            if m.damping != damping || m.max_force != most {
                *set = Some((axis, damping, most));
            }
        }
        if set.iter().all(Option::is_none) {
            return;
        }
        let Some(joint) = self.w.impulse_joints.get_mut(b.joint, false) else { return };
        for (axis, damping, most) in set.into_iter().flatten() {
            joint.data.set_motor(axis, 0.0, 0.0, 0.0, damping);
            joint.data.set_motor_max_force(axis, most);
        }
    }

    /// Before a step: brake the joints that near their stops and pull the limbs of every body this is asked for.
    pub(crate) fn soften_limbs(&mut self) {
        let (k, dt) = (self.k, self.w.integration_parameters.dt);
        if self.limp.is_empty() || dt <= 0.0 {
            return;
        }
        let gravity = self.w.gravity.length();
        let mut brakes = Vec::new();
        let mut turns = Vec::new();
        let Limp { all, asked, states } = &mut self.limp;
        for (&id, r) in &self.ragdolls {
            let own = asked.get(&id);
            let Some(feel) = own.or(all.as_ref()).filter(|_| !r.object) else { continue };
            let limp = states.entry(id).or_default();
            if r.at_rest {
                (limp.quiet, limp.fall) = (0.0, Fall::Over);
                continue;
            }
            let body = |i: usize| r.bodies.get(i).copied().flatten().and_then(|h| self.w.bodies.get(h).map(|b| (h, b)));
            let loose = || r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)).filter(|b| b.is_dynamic());
            if loose().all(|b| b.is_sleeping()) {
                continue;
            }
            let (mass, push) = loose().fold((0.0, Vector::ZERO), |(m, p), b| (m + b.mass(), p + b.linvel() * b.mass()));
            // What hangs from a body its mod holds is not falling.
            let hangs = r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)).any(|b| !b.is_dynamic());
            if !hangs && limp.fall != Fall::Over {
                if push.z.abs() > FALL_SPEED * k * mass {
                    (limp.fall, limp.level) = (Fall::Falling, 0.0);
                } else {
                    limp.level += dt;
                    let most = if limp.fall == Fall::Falling { LANDED_AFTER } else { FALLS_WITHIN };
                    if limp.level >= most {
                        limp.fall = Fall::Over;
                    }
                }
            }
            let falling = !hangs && limp.fall == Fall::Falling && !limp.thrown;
            let quiet = !falling && push.length() < QUIET_SPEED * k * mass;
            limp.quiet = if quiet { (limp.quiet + dt).min(QUIET_FADE) } else { (limp.quiet - 2.0 * dt).max(0.0) };
            // It falls as the original's does.
            if falling {
                for (ji, j) in r.data.joints.iter().enumerate() {
                    if let Some(&joint) = r.joints.get(ji).and_then(|h| h.first()).filter(|_| !r.cut.contains(&ji) && !r.powered.contains(&j.a)) {
                        brakes.push(Braked { joint, friction: joint_friction(j.max_friction, 7.0 * r.scale.max(1e-3) * k), axes: Brake::NONE });
                    }
                }
                continue;
            }
            let braced = r.brace.is_some_and(|b| !b.done);
            let fade = (1.0 - limp.quiet / QUIET_FADE) * (1.0 - r.settle.unwrap_or(0.0));
            let pull = if braced { 0.0 } else { feel.pull * fade };
            let s = r.scale.max(1e-3) * k;
            // On four legs nothing hangs along the spine: only somebody upright has these angles.
            let axes = (pull > 0.0 && !feel.relaxed.is_empty()).then(|| person_axes(&r.data, s)).flatten().filter(|(_, up)| up.z > UPRIGHT);
            // The setting's own angles are a person's, a mod's are for whom it named.
            let relaxed: &[RelaxedJoint] = if own.is_some() || axes.is_some() { &feel.relaxed } else { &[] };
            let inertias: Vec<[Vector; 3]> = (0..r.bodies.len()).map(|i| body(i).map_or([Vector::ZERO; 3], |(_, b)| own_inertia(b))).collect();
            let mut strained = vec![false; r.bodies.len()];
            for j in r.data.joints.iter().enumerate().filter(|(ji, _)| pull > 0.0 && !r.cut.contains(ji)).map(|(_, j)| j) {
                let (Some((_, a)), Some((_, b))) = (body(j.a), body(j.b)) else { continue };
                if !j.within(&j.angles(&turned_only(a.position().rotation), &turned_only(b.position().rotation)), PULL_WITHIN) {
                    strained[j.a] = true;
                    strained[j.b] = true;
                }
            }
            for (ji, j) in r.data.joints.iter().enumerate() {
                if r.cut.contains(&ji) || r.powered.contains(&j.a) {
                    continue;
                }
                let (Some((ha, a)), Some((hb, b)), Some(&joint)) = (body(j.a), body(j.b), r.joints.get(ji).and_then(|h| h.first())) else { continue };
                if !(a.is_dynamic() || b.is_dynamic()) {
                    continue;
                }
                let turned = (a.position().rotation, b.position().rotation);
                let anchor = turned.0 * (vec3(j.pivot_a) * s) + a.position().translation;
                let side = |from: usize| {
                    let mut out = Side::default();
                    for i in side_of(r, ji, from) {
                        if let (Some((_, b)), Some(inertia)) = (body(i), inertias.get(i)) {
                            out.add(b.mass(), b.center_of_mass() - anchor, inertia);
                        }
                    }
                    out
                };
                let (own, rest) = (side(j.a), side(j.b));
                let spin = a.angvel() - b.angvel();
                let pair = |axis: Vector| {
                    let give = |b: &RigidBody| axis.dot(b.mass_properties().effective_world_inv_inertia * axis);
                    1.0 / (give(a) + give(b)).max(1e-9)
                };
                if feel.soft > 0.0 {
                    let axes = joint_brakes(j, turned, spin, (feel.soft, dt), (&own, &rest), &pair);
                    brakes.push(Braked { joint, friction: joint_friction(j.max_friction, 7.0 * s), axes });
                }
                let light = if own.mass <= rest.mass { &own } else { &rest };
                let weight = light.middle.length() * gravity;
                if pull <= 0.0 || weight <= 0.0 || strained[j.a] || strained[j.b] {
                    continue;
                }
                let limb = (a.center_of_mass() - anchor).normalize_or_zero();
                let Some(turn) = relaxed_turn(r, j, s, axes, relaxed, limb, turned) else { continue };
                let Some(way) = turn.try_normalize() else { continue };
                // Towards its place, less the faster it already goes there; against it when it turns away.
                let short = PULL_SPEED * (turn.length() / PULL_FULL).min(1.0) - spin.dot(way);
                let most = pull * weight * dt;
                let push = way * (short * pair(way) * PULL_STEP).clamp(-most, most);
                if push.is_finite() {
                    turns.push((ha, hb, push));
                }
            }
        }
        for b in &brakes {
            self.set_brakes(b);
        }
        for (limb, from, turn) in turns {
            for (h, turn) in [(limb, turn), (from, -turn)] {
                if let Some(b) = self.w.bodies.get_mut(h).filter(|b| !b.is_sleeping()) {
                    b.apply_torque_impulse(turn, false);
                }
            }
        }
    }

    /// Actor `form_id`'s body starts to fall, whatever an earlier one of theirs did.
    pub(super) fn limp_falls(&mut self, form_id: u32) {
        if let Some(limp) = self.limp.states.get_mut(&form_id) {
            (limp.fall, limp.thrown, limp.level, limp.quiet) = (Fall::Before, false, 0.0, 0.0);
        }
    }

    /// Whether actor `form_id`'s limp body was thrown and scattered and has not landed since. Never without a feel that
    /// scatters.
    pub fn limp_flies(&self, form_id: u32) -> bool {
        self.limp.of(form_id).is_some_and(|f| f.scatter > 0.0)
            && self.ragdolls.get(&form_id).is_some_and(|r| !r.at_rest)
            && self.limp.states.get(&form_id).is_some_and(|s| s.thrown && s.fall == Fall::Falling)
    }

    /// Scatter the limbs of a body that was just thrown (built moving, or struck by a blast), when that is asked for.
    pub(crate) fn scatter_limbs(&mut self, form_id: u32) {
        let (k, now) = (self.k, self.stepped_secs());
        let scatter = self.limp.of(form_id).map_or(0.0, |f| f.scatter);
        let (throw, thrown_at) = self.limp.states.get(&form_id).map_or((0, None), |s| (s.throws, s.thrown_at));
        if scatter <= 0.0 || thrown_at.is_some_and(|t| now >= t && now - t < SCATTER_AGAIN) {
            return;
        }
        let Some(r) = self.ragdolls.get(&form_id).filter(|r| !r.at_rest && !r.object && r.powered.is_empty()) else { return };
        // One thrown as a whole (from a ride, the player off their feet) has its limbs' swings already, and is braced.
        if r.brace.is_some_and(|b| !b.done) {
            return;
        }
        // Nor a code mod's rig that still holds some of its bodies.
        if r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)).any(|b| !b.is_dynamic()) {
            return;
        }
        let parts: Vec<(usize, RigidBodyHandle, f32, Vector, Vector, Vector)> = r
            .bodies
            .iter()
            .enumerate()
            .filter_map(|(i, h)| Some((i, (*h)?, self.w.bodies.get((*h)?)?)))
            .filter(|(_, _, b)| b.is_dynamic())
            .map(|(i, h, b)| (i, h, b.mass(), b.position().rotation * b.local_center_of_mass() + b.position().translation, b.linvel(), b.angvel()))
            .collect();
        let mass: f32 = parts.iter().map(|p| p.2).sum();
        if !(mass > 0.0 && mass.is_finite()) || parts.len() < 2 {
            return;
        }
        let mean = |of: &dyn Fn(usize) -> Vector| parts.iter().enumerate().fold(Vector::ZERO, |sum, (n, p)| sum + of(n) * p.2) / mass;
        let (middle, thrown) = (mean(&|n| parts[n].3), mean(&|n| parts[n].4));
        if thrown.length() < SCATTER_FROM * k {
            return;
        }
        // Standing, they are blown over with the feet behind; lying, there is nothing to fall over.
        let tall = parts.iter().map(|p| (p.3 - middle).z.abs()).fold(0.0, f32::max);
        let wide = parts.iter().map(|p| (p.3 - middle).truncate().length()).fold(0.0, f32::max);
        let flat = Vector::new(thrown.x, thrown.y, 0.0);
        let over = if tall > wide && tall > 0.0 { (Vector::Z.cross(flat) * (LAG * scatter / tall)).clamp_length_max(LAG_MOST) } else { Vector::ZERO };
        let mut spins = vec![over; parts.len()];
        let mut speeds: Vec<Vector> = parts.iter().map(|p| over.cross(p.3 - middle)).collect();
        for (n, (limb, joint)) in limbs_of(r, mass, &|i| parts.iter().find(|p| p.0 == i).map_or(0.0, |p| p.2)).into_iter().enumerate() {
            let Some(j) = r.data.joints.get(joint) else { continue };
            let (root, pivot) = if limb.first() == Some(&j.a) { (j.a, j.pivot_a) } else { (j.b, j.pivot_b) };
            let Some(b) = r.bodies.get(root).copied().flatten().and_then(|h| self.w.bodies.get(h)) else { continue };
            let anchor = b.position().rotation * (vec3(pivot) * (r.scale.max(1e-3) * k)) + b.position().translation;
            let of_limb: Vec<usize> = (0..parts.len()).filter(|&i| limb.contains(&parts[i].0)).collect();
            let along = of_limb.iter().fold(Vector::ZERO, |sum, &i| sum + (parts[i].3 - anchor) * parts[i].2).normalize_or_zero();
            if along == Vector::ZERO {
                continue;
            }
            let (across, up) = along.any_orthonormal_pair();
            let roll = |m: u32| chance(form_id, throw, n as u32 * 2 + m);
            let (sin, cos) = (roll(0) * std::f32::consts::TAU).sin_cos();
            let swing = (across * cos + up * sin) * (scatter * (SWING * thrown.length()).min(SWING_MOST) * (0.5 + 0.5 * roll(1)));
            for i in of_limb {
                spins[i] += swing;
                speeds[i] += swing.cross(parts[i].3 - anchor);
            }
        }
        // The throw as a whole stays what it was, and its movement energy too: the swings are paid for with speed.
        let stray = mean(&|n| speeds[n]);
        let energy = |w: &PhysWorld| parts.iter().filter_map(|p| w.w.bodies.get(p.1)).map(|b| b.kinetic_energy()).sum::<f32>();
        for p in &parts {
            if let Some(b) = self.w.bodies.get_mut(p.1) {
                b.recompute_mass_properties_from_colliders(&self.w.colliders);
            }
        }
        let before = energy(self);
        for ((p, spin), speed) in parts.iter().zip(&spins).zip(&speeds) {
            if let Some(b) = self.w.bodies.get_mut(p.1) {
                b.set_linvel(p.4 + *speed - stray, true);
                b.set_angvel(p.5 + *spin, true);
            }
        }
        let after = energy(self);
        let keep = if after > before && after.is_finite() { (before / after).sqrt() } else { 1.0 };
        for p in &parts {
            if let Some(b) = self.w.bodies.get_mut(p.1) {
                let (v, w) = (b.linvel() * keep, b.angvel() * keep);
                b.set_linvel(v, true);
                b.set_angvel(w, true);
            }
        }
        let state = self.limp.states.entry(form_id).or_default();
        // It flies as far whatever its joints do, and the swings must be braked before they reach the stops.
        (state.fall, state.thrown, state.level) = (Fall::Falling, true, 0.0);
        state.throws = state.throws.wrapping_add(1);
        state.thrown_at = Some(now);
        state.quiet = 0.0;
    }
}

/// The brakes of joint `j` this step, per angular axis. `sides`: what hangs on it either way; `pair`: the inertia of its
/// two bodies alone about an axis; `dt`: the step.
fn joint_brakes(j: &RagdollJoint, turned: (Rotation, Rotation), spin: Vector, (soft, dt): (f32, f32), (own, rest): (&Side, &Side), pair: &dyn Fn(Vector) -> f32) -> [Brake; 3] {
    let mut out = Brake::NONE;
    match j.kind {
        JointKind::Hinge { perp_a, axis_b, perp_b, limits: Some([lo, hi]), .. } => {
            let (a1, axis, b1) = (turned.0 * vec3(perp_a), (turned.1 * vec3(axis_b)).normalize_or_zero(), turned.1 * vec3(perp_b));
            let at = a1.dot(axis.cross(b1)).atan2(a1.dot(b1));
            let rate = spin.dot(axis);
            out[0] = Brake { axis: JointAxis::AngX, lost: range_brake(at, rate, (lo, hi), soft, dt), inertia: between(own.about(axis), rest.about(axis)), speed: rate.abs(), pair: pair(axis) };
        }
        JointKind::Ragdoll { twist_a, plane_a, twist_b, plane_b, cone_max, plane_min, plane_max, twist_min, twist_max } => {
            let (ta, pa) = ((turned.0 * vec3(twist_a)).normalize_or_zero(), turned.0 * vec3(plane_a));
            let (tb, pb) = ((turned.1 * vec3(twist_b)).normalize_or_zero(), (turned.1 * vec3(plane_b)).normalize_or_zero());
            // The twist once the swing is taken out, and how fast it goes.
            let back = Rotation::from_rotation_arc(ta, tb) * pa;
            let twist = back.dot(tb.cross(pb)).atan2(back.dot(pb));
            let rate = spin.dot(ta);
            out[0] = Brake { axis: JointAxis::AngX, lost: range_brake(twist, rate, (twist_min, twist_max), soft, dt), inertia: between(own.about(ta), rest.about(ta)), speed: rate.abs(), pair: pair(ta) };
            // How the limb's axis moves: its angle to the cone's middle, and its lean to the plane axis.
            let way = spin.cross(ta);
            let (c, p) = (ta.dot(tb).clamp(-1.0, 1.0), ta.dot(pb).clamp(-1.0, 1.0));
            let cone_rate = -way.dot(tb) / (1.0 - c * c).sqrt().max(1e-3);
            let cone = brake(cone_max - c.acos(), cone_rate, (cone_max * soft).min(SOFT_WIDEST), dt);
            let lean = range_brake(p.asin(), way.dot(pb) / (1.0 - p * p).sqrt().max(1e-3), (plane_min, plane_max), soft, dt);
            let lost = cone.max(lean);
            let swing = spin - ta * spin.dot(ta);
            if let Some(axis) = swing.try_normalize() {
                let swung = Brake { axis: JointAxis::AngY, lost, inertia: between(own.about(axis), rest.about(axis)), speed: swing.length(), pair: pair(axis) };
                out[1] = swung;
                out[2] = Brake { axis: JointAxis::AngZ, ..swung };
            }
        }
        _ => {}
    }
    if out.iter().all(|b| (b.lost * b.inertia * b.speed * b.pair).is_finite()) {
        out
    } else {
        Brake::NONE
    }
}

/// The arms and legs of a ragdoll: for each, its bodies with the one at the trunk first, and the joint it hangs on.
/// `mass`: the whole body's; `mass_of`: a part's. Not what has a head on it.
fn limbs_of(r: &RagdollBodies, mass: f32, mass_of: &dyn Fn(usize) -> f32) -> Vec<(Vec<usize>, usize)> {
    let mut found: Vec<(Vec<usize>, usize)> = Vec::new();
    for (ji, j) in r.data.joints.iter().enumerate().filter(|(ji, _)| !r.cut.contains(ji)) {
        for from in [j.a, j.b] {
            let side = side_of(r, ji, from);
            let share = side.iter().map(|&i| mass_of(i)).sum::<f32>() / mass;
            let head = side.iter().any(|&i| r.data.bodies.get(i).and_then(|b| b.object.node.as_deref()).is_some_and(|n| n.to_ascii_lowercase().ends_with("head")));
            if (LIMB_MASS[0]..=LIMB_MASS[1]).contains(&share) && !head {
                found.push((side, ji));
            }
        }
    }
    // A forearm hangs on its upper arm: the whole arm is the limb.
    let whole = |n: usize| !found.iter().enumerate().any(|(m, o)| m != n && o.0.len() > found[n].0.len() && found[n].0.iter().all(|i| o.0.contains(i)));
    (0..found.len()).filter(|&n| whole(n)).map(|n| found[n].clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_brake_is_nothing_away_from_a_stop_and_only_works_towards_it() {
        let at = |angle: f32, rate: f32| range_brake(angle, rate, (-1.0, 1.0), 0.25, 1.0 / 60.0);
        assert_eq!(at(0.0, 5.0), 0.0, "the middle");
        assert_eq!(at(0.9, -5.0), 0.0, "leaving the stop");
        assert!(at(0.9, 5.0) > at(0.6, 5.0) && at(0.6, 5.0) > 0.0);
        assert!(at(-0.9, -5.0) > 0.0, "the other stop");
        assert_eq!(at(1.2, 5.0), 0.0, "past it the limit alone holds");
        for speed in [0.1, 1.0, 5.0, 50.0, 5000.0] {
            assert!((0.0..=speed).contains(&at(0.9, speed)), "never more than it has: {speed}");
        }
        for limits in [(1.0, -1.0), (f32::NAN, 1.0), (0.0, f32::NAN)] {
            assert_eq!(range_brake(0.5, 5.0, limits, 0.25, 1.0 / 60.0), 0.0, "broken limits {limits:?}");
        }
        assert_eq!(range_brake(f32::NAN, 5.0, (-1.0, 1.0), 0.25, 1.0 / 60.0), 0.0);
        assert_eq!(range_brake(0.9, f32::NAN, (-1.0, 1.0), 0.25, 1.0 / 60.0), 0.0);
    }

    /// Reading the brake once a step let a joint through half the soft part before it was felt, at 60 steps a second.
    #[test]
    fn a_soft_part_takes_as_much_at_every_frame_rate() {
        let through = |hz: f32| {
            let (mut room, mut speed) = (0.6f32, 7.0f32);
            while room > 0.05 {
                speed -= brake(room, speed, 0.42, 1.0 / hz);
                room -= speed / hz;
            }
            speed
        };
        let fine = through(2000.0);
        assert!(fine < 3.5, "{fine}");
        for hz in [143.0, 60.0, 30.0] {
            assert!((through(hz) - fine).abs() < 1.0, "{hz} Hz: {} against {fine}", through(hz));
        }
    }

    #[test]
    fn a_hinge_rests_between_its_stops_or_nowhere() {
        assert_eq!(hinge_rest(0.0, 0.0, 2.0, None), Some(1.0), "midway");
        assert_eq!(hinge_rest(0.0, 0.0, 2.0, Some(0.5)), Some(0.5));
        assert_eq!(hinge_rest(0.0, 0.0, 2.0, Some(3.0)), Some(2.0), "never past the stop");
        assert_eq!(hinge_rest(0.0, -2.0, 0.0, Some(3.0)), Some(2.0), "one that folds the other way");
        for told in [None, Some(0.5)] {
            for (straight, lo, hi) in [(0.0, f32::NAN, 1.0), (0.0, 0.0, f32::NAN), (0.0, f32::NAN, f32::NAN), (f32::NAN, 0.0, 1.0)] {
                assert_eq!(hinge_rest(straight, lo, hi, told), None, "broken limits {straight} {lo} {hi}");
            }
            assert!(hinge_rest(0.0, 1.0, -1.0, told).is_some_and(f32::is_finite), "the wrong way round");
        }
    }

    #[test]
    fn a_throws_chances_differ_and_repeat() {
        let all: Vec<f32> = (0..8).map(|n| chance(0x14, 0, n)).collect();
        assert!(all.iter().all(|c| (0.0..=1.0).contains(c)));
        assert!(all.iter().enumerate().all(|(i, c)| all[..i].iter().all(|o| (o - c).abs() > 1e-4)), "{all:?}");
        assert_eq!(chance(0x14, 0, 3), chance(0x14, 0, 3));
        assert_ne!(chance(0x14, 0, 3), chance(0x14, 1, 3));
    }

    #[test]
    fn a_sides_inertia_is_measured_from_the_axis() {
        let mut s = Side::default();
        s.add(2.0, Vector::new(0.5, 0.0, 0.0), &[Vector::ZERO, Vector::ZERO, Vector::Z * 0.1]);
        assert!((s.about(Vector::Z) - 0.6).abs() < 1e-5, "its arm's and its own");
        assert!((s.about(Vector::Y) - 0.5).abs() < 1e-5);
        assert!((s.about(Vector::X) - 2.0 * LEAST_ARM * LEAST_ARM).abs() < 1e-5, "along the limb");
    }
}
