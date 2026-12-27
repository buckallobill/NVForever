//! Ragdolls (docs/spec-notes/ragdoll.md §4): the jointed bodies of a skeleton
//! (`fnv_collide::ragdoll`) as dynamic rapier bodies held together by impulse joints, so a
//! dead actor falls and comes to rest under gravity and contacts.
//!
//! - **Bodies.** One dynamic body per ragdoll body, started at its bone's pose, with the
//!   stored mass, inertia tensor (an actor's) and damping, and continuous collision
//!   detection (a thin limb must not pass through a floor). Their colliders carry
//!   [`Owner::Actor`] on the DEAD_BIP layer, so rays find the corpse as they found its
//!   hit volume.
//! - **Joints.** The stored constraints with their limits ([`joint`]): a ragdoll
//!   constraint is a ball joint limited about its twist axis, with two more joints for its
//!   cone and its plane cones ([`cone_joints`]); a hinge is a revolute joint; a prismatic
//!   constraint is a prismatic joint along its sliding axis (or a fixed joint when its
//!   range is zero-width or inverted) [design]. An actor's joints hold their stored
//!   friction ([`joint_friction`]), an object's are damped.
//! - **Contacts** [design]: with the world (terrain, references, other ragdolls); not
//!   between two small ragdolls ([`SMALL_RAGDOLL_SPAN`]: a heap of small corpses would
//!   cost the solver for nothing the eye sees; hypothesis that the original allows it); not
//!   with characters (they walk through corpses as they do through hit volumes); between
//!   two bodies of one ragdoll only when they are not joined and do not touch in the bind
//!   pose (so an arm rests on the chest instead of inside it, and overlapping neighbours
//!   do not fight their joints).
//!
//! - **Rest** [design]: a ragdoll that has come to rest is held with fixed bodies until a
//!   hit or a blast ([`PhysWorld::set_ragdoll_at_rest`]). Before that the game settles it
//!   ([`PhysWorld::settle_ragdoll`]: damping raised over a fraction of a second or two), so
//!   that a ragdoll still moving is not stopped dead.
//!
//! Poses in and out are those of the bodies' **bones** (nodes), game units.

use crate::convert::{self, arr3, vec3, ConvertError};
use crate::world::{body_state, BodyState, Owner, PhysWorld, SweepHit};
use crate::layers;
use fnv_collide::ragdoll::{cross, dot, unit, JointKind, Ragdoll, RagdollJoint};
use fnv_collide::Iso;
use rapier3d::math::{Matrix, Pose, Rotation};
use rapier3d::parry::query;
use rapier3d::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

pub mod calm;
mod motors;
mod soft;
pub use motors::{axis_angles, BodyMode, MotorTarget, RigTouch};
pub(crate) use soft::Limp;
pub use soft::{LimpFeel, RelaxedJoint, MAX_PULL, MAX_SOFT};

/// Largest friction given to a ragdoll collider [design: some stored values (10 on the
/// human pelvis) would glue a body to a slope].
pub const MAX_FRICTION: f32 = 1.0;

/// The bend of a knee (radians) from which [`PhysWorld::open_knees`] pushes it open, and from which in full [design].
const KNEE_OPEN_FROM: f32 = 1.2;
const KNEE_OPEN_FULL: f32 = 1.5;

/// How fast a joint's relative turning dies out, per second, on a joint that has no
/// stored friction ([`joint_friction`] is 0: an object's joints, a constraint without
/// `max_friction`) [design: without it limbs swing like chains].
pub const JOINT_DAMPING: f32 = 6.0;

/// The stiffness of the motor that holds a joint's friction ([`joint_friction`]): high
/// enough that the joint does not turn at all while the torque on it stays under its
/// friction (acceleration-based damping per second; at 60 steps a second the motor lets
/// through under 1 % of a turn it can hold) [design].
pub const JOINT_FRICTION_STIFFNESS: f32 = 1.0e4;

/// The friction torque (N·m, rapier's units: kg and metres) of a stored constraint whose
/// `max_friction` is `max_friction`, on a ragdoll whose Havok unit is `havok_metres`
/// metres (0.1 m times the actor's scale): the stored value read as a torque in kg·(Havok
/// unit)²/s² [hypothesis: nif.xml gives no unit; with this reading the human skeleton's
/// 100 is 1 N·m, about a third of the torque gravity puts on the head (3 kg) held out level
/// on its neck (0.1 m), so limbs still
/// flop under gravity and a blow while the creep a contact or the ground drives is held:
/// ragdoll.md §4, #2083]. 0 for a missing, negative or non-finite value.
pub fn joint_friction(max_friction: f32, havok_metres: f32) -> f32 {
    let t = max_friction * havok_metres * havok_metres;
    if t.is_finite() && t > 0.0 {
        t
    } else {
        0.0
    }
}

/// The damping (per second, on each body's linear and angular velocity, on top of its
/// own) a settling ragdoll has at the end of its settle ([`PhysWorld::settle_ragdoll`])
/// [design, 2026-11-11: raised along a settle of `T` seconds from 0 to this, free motion
/// left at its end is about `exp(-15·T/2)` of what it was (2 % after half a second, under
/// a thousandth after one), so holding the ragdoll at rest then shows no stop. rapier
/// damps each body once a step, after the constraint solve, so a turn the joints and
/// contacts drive anew every step (a light limb shivering against a limit) keeps most of
/// its speed [observed: smoke `mantis-egg-spawn`, antennae and legs at 0.3-3 rad/s when
/// held; raising the joints' damping motors as well did not lower it]].
pub const SETTLE_DAMPING: f32 = 15.0;

/// The most a push turns the body it strikes, radians per second, and the shortest arm
/// (game units) its turning is worked out with [design].
pub const MAX_PUSH_SPIN: f32 = 5.0;
pub const PUSH_ARM: f32 = 6.0;

/// A twist or hinge range is kept inside ±this many radians: rapier measures the angle
/// within (−π, π], so a limit at π could never be reached. No stored twist or hinge limit
/// of the human skeleton comes near it (the widest, an elbow's, is −2.27) [observed].
const MAX_LIMIT: f32 = 3.0;

/// Bodies of one ragdoll closer than this in the bind pose never collide with each
/// other, game units [design].
pub const SELF_COLLISION_GAP: f32 = 1.0;

/// A ragdoll whose bodies' shapes fit inside a box this long on every side in the bind
/// pose (game units, actor scale included) is small: two small ragdolls of different
/// actors pass through each other, while each still meets the world, loose objects and
/// every bigger ragdoll [design: 64 units holds rats, geckos, radroaches, bloatflies and
/// mantis nymphs and leaves people, dogs and anything bigger colliding; hypothesis: the
/// original's rule for corpse against corpse is not known].
pub const SMALL_RAGDOLL_SPAN: f32 = 64.0;

/// How far past its limits (radians) a placed object's joint may start and still keep
/// them ([`PhysWorld::add_object_ragdoll`]) [design].
pub const START_SLACK: f32 = 0.05;

/// How to start a ragdoll.
#[derive(Debug, Clone, Copy)]
pub struct RagdollStart<'a> {
    /// The actor reference it belongs to.
    pub form_id: u32,
    pub ragdoll: &'a Arc<Ragdoll>,
    /// The actor's uniform scale (shapes and pivots are multiplied by it).
    pub scale: f32,
    /// The pose of each body's bone, in `ragdoll.bodies` order.
    pub nodes: &'a [Iso],
    /// Starting velocity of every body, game units per second.
    pub velocity: [f32; 3],
    /// The body part each body's colliders report (`Owner::Actor::part`); missing
    /// entries are [`crate::actors::WHOLE`].
    pub parts: &'a [u8],
    /// Start at rest (a corpse put back where it lay): see
    /// [`PhysWorld::set_ragdoll_at_rest`].
    pub asleep: bool,
}

/// What [`PhysWorld::add_ragdoll`] built.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RagdollReport {
    pub bodies: usize,
    pub joints: usize,
    /// Pairs of bodies of the ragdoll that collide with each other.
    pub self_pairs: usize,
    pub errors: Vec<ConvertError>,
    /// A placed object's joints built without their limits, by stored index: they
    /// started outside them.
    pub freed: Vec<usize>,
}

/// What a ragdoll touches ([`PhysWorld::ragdoll_contacts`]): contact pairs by what the
/// other collider belongs to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RagdollContacts {
    /// The terrain's heightfields.
    pub terrain: ContactTally,
    /// References whose body is not dynamic (buildings, rocks, furniture).
    pub fixed: ContactTally,
    /// References whose body is dynamic (loose objects).
    pub loose: ContactTally,
    /// Other actors' ragdolls that move, and those held at rest.
    pub moving_ragdolls: ContactTally,
    pub resting_ragdolls: ContactTally,
    /// Two of its own bodies.
    pub own: ContactTally,
    /// Anything else (gore pieces).
    pub other: ContactTally,
    /// The other actors' ragdolls it touches, by FormID, ascending.
    pub ragdolls: Vec<u32>,
    /// The references (fixed and loose) it touches, by FormID, ascending.
    pub refs: Vec<u32>,
}

/// Contact pairs of one kind, and the deepest overlap among them (game units, 0 when
/// none overlaps).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ContactTally {
    pub pairs: usize,
    pub deepest: f32,
}

impl RagdollContacts {
    /// For a log line: `terrain 3 (0.4 deep), fixed 0, loose 0, moving ragdolls 2 (1.2 deep), resting ragdolls 0, own 1 (0.0 deep), other 0, touching [00012345], refs [0001ABCD]`.
    pub fn summary(&self) -> String {
        let t = |name: &str, c: &ContactTally| if c.pairs == 0 { format!("{name} 0") } else { format!("{name} {} ({:.1} deep)", c.pairs, c.deepest) };
        let ids: Vec<String> = self.ragdolls.iter().map(|f| format!("{f:08X}")).collect();
        format!(
            "{}, {}, {}, {}, {}, {}, {}, touching [{}], refs [{}]",
            t("terrain", &self.terrain),
            t("fixed", &self.fixed),
            t("loose", &self.loose),
            t("moving ragdolls", &self.moving_ragdolls),
            t("resting ragdolls", &self.resting_ragdolls),
            t("own", &self.own),
            t("other", &self.other),
            ids.join(" "),
            self.refs.iter().map(|f| format!("{f:08X}")).collect::<Vec<_>>().join(" ")
        )
    }
}

/// A ragdoll in the world.
#[derive(Debug, Clone)]
pub(crate) struct RagdollBodies {
    /// Per ragdoll body; `None` when its shape could not be converted.
    pub(crate) bodies: Vec<Option<RigidBodyHandle>>,
    /// Per body, its frame in its bone's (the body transform, scaled).
    local: Vec<Iso>,
    /// Per body, the other bodies it collides with (bit per body index).
    collide: Vec<u64>,
    /// Held at rest: its bodies are fixed until a push or a blast
    /// ([`PhysWorld::set_ragdoll_at_rest`]).
    at_rest: bool,
    /// What it was built from, to build it again at rest or roused.
    pub(crate) data: Arc<Ragdoll>,
    scale: f32,
    parts: Vec<u8>,
    /// Per stored joint, its joints in the world (the joint and a ragdoll constraint's
    /// [`cone_joints`]; none at rest, or when cut).
    joints: Vec<Vec<ImpulseJointHandle>>,
    /// Joints cut by dismemberment ([`PhysWorld::cut_ragdoll`]), by stored index: never
    /// built again.
    cut: Vec<usize>,
    /// Smaller than [`SMALL_RAGDOLL_SPAN`]: no contacts with other small ragdolls.
    small: bool,
    /// Settling ([`PhysWorld::settle_ragdoll`]): the share of [`SETTLE_DAMPING`] its
    /// bodies have on top of their own; `None` when it is not settling.
    settle: Option<f32>,
    /// A placed object's jointed bodies (a swinging trap, [`PhysWorld::add_object_ragdoll`]),
    /// not an actor's: its colliders report the reference ([`Owner::Ref`]) and its
    /// keyframed and static bodies are fixed.
    object: bool,
    /// A living actor's rig for a code mod ([`PhysWorld::add_living_ragdoll`]), not a
    /// corpse's: the actor keeps its hit volume.
    pub(crate) living: bool,
    /// Bodies (by index) that pass through a fixed reference
    /// ([`PhysWorld::free_parted_limbs`]).
    through: Vec<(u16, u32)>,
    /// The joints it last found parted (by stored index).
    parted: Vec<usize>,
    /// Thrown from a ride ([`PhysWorld::brace_limbs`]); kept when done, so it happens once.
    brace: Option<Brace>,
    /// Bodies whose joint's motors a code mod's rig drives towards a target
    /// ([`PhysWorld::set_ragdoll_motors`]), until they are limp or kinematic again.
    powered: std::collections::BTreeSet<usize>,
}

/// A joint whose two pivots are farther apart than this, game units, is held open by what
/// its bodies touch ([`PhysWorld::free_parted_limbs`]) [design, #8921].
const PARTED: f32 = 4.0;

/// How squarely a fixed reference pushes a body up to be what it lies on, or back along the
/// gap of its parted joint to be what holds that open: the cosine between the push and that
/// way [design, #8921: within 60 degrees].
const SQUARELY: f32 = 0.5;

/// How many joints each body is from the first, the trunk (`usize::MAX`: not joined to it).
fn steps_from_trunk(data: &Ragdoll) -> Vec<usize> {
    let mut steps = vec![usize::MAX; data.bodies.len()];
    let mut next = vec![0];
    if let Some(s) = steps.first_mut() {
        *s = 0;
    }
    while let Some(i) = next.pop() {
        for j in &data.joints {
            let other = if j.a == i { j.b } else if j.b == i { j.a } else { continue };
            if steps.get(other).is_some_and(|&s| s > steps[i] + 1) {
                steps[other] = steps[i] + 1;
                next.push(other);
            }
        }
    }
    steps
}

/// A thrown rider's muscles while in the air [design]: how long since the throw, how long nothing has touched them,
/// whether they got clear, and when they came down.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Brace {
    age: f32,
    free: f32,
    flew: bool,
    landed: Option<f32>,
    done: bool,
}

/// Nothing touching for this long: they are flying, and the next touch is the landing. Never that in [`BRACE_GIVE_UP`]:
/// they did not fly.
const BRACE_FLIGHT: f32 = 0.2;
const BRACE_GIVE_UP: f32 = 0.6;
/// The muscles come in and go out over these, seconds.
const BRACE_IN: f32 = 0.1;
const BRACE_OUT: f32 = 0.25;
/// How fast a limb follows its pose, rad/s of a critically damped pull.
const BRACE_RATE: f32 = 10.0;
/// The fastest turning of the whole body the muscles hold against, rad/s.
const BRACE_SPIN_MAX: f32 = 10.0;
/// How short of a joint's stops the muscles stay, rad.
const BRACE_STOP_SHORT: f32 = 0.12;

/// The slowest push that tumbles a body, game units a second, and the fastest it then turns over, rad/s [design].
const TUMBLE_FROM: f32 = 200.0;
const TUMBLE_SPIN: f32 = 2.5;

/// The pose a thrown rider pulls toward, by the limb's bone: the knee's or elbow's bend, or how far the thigh or upper
/// arm swings forward of hanging and how far out to its side, radians. Left and right differ.
const BRACE_POSE: [(&str, f32, f32); 8] = [
    ("L Calf", 1.15, 0.0),
    ("R Calf", 0.85, 0.0),
    ("L Forearm", 1.0, 0.0),
    ("R Forearm", 1.5, 0.0),
    ("L Thigh", 0.8, 0.2),
    ("R Thigh", 0.4, 0.15),
    ("L UpperArm", 1.15, 0.5),
    ("R UpperArm", 0.9, 0.7),
];

/// A hinge's bend from straight and the way its body `a` turns to bend it further. Straight is the bind pose's angle,
/// not zero (a man's knee: 1.22 in -0.87..1.52, ragdoll.md §3), and it bends to the side with the more room.
fn hinge_bend(j: &RagdollJoint, bind: (&Iso, &Iso), a: Rotation, b: Rotation) -> Option<(f32, Vector)> {
    let JointKind::Hinge { axis_b, perp_a, perp_b, limits: Some([lo, hi]), .. } = j.kind else { return None };
    let straight = j.angles(bind.0, bind.1).twist;
    let (a1, axis, b1) = (a * vec3(perp_a), b * vec3(axis_b), b * vec3(perp_b));
    let side = if straight - lo > hi - straight { -1.0 } else { 1.0 };
    let bend = (a1.dot(axis.cross(b1)).atan2(a1.dot(b1)) - straight) * side;
    Some((bend, axis.normalize_or_zero() * side))
}

/// `way`, where a limb is asked to point, brought within its joint's stops: its lean toward `side`
/// within `lean`, and no further than `cone` from `axis` (unit vectors, `side` square to `axis`), never
/// past square to it.
fn within_stops(way: Vector, axis: Vector, side: Vector, lean: [f32; 2], cone: f32) -> Vector {
    // The cone first: coming back to it turns a limb asked up and over further toward `side`, past
    // `lean`. Held to `lean` after it, a limb on the axis's side of square only comes nearer the axis.
    let cone = (cone - BRACE_STOP_SHORT).clamp(0.0, std::f32::consts::FRAC_PI_2);
    let way = if way.dot(axis).clamp(-1.0, 1.0).acos() <= cone {
        way
    } else {
        axis * cone.cos() + (way - axis * way.dot(axis)).normalize_or_zero() * cone.sin()
    };
    let short = BRACE_STOP_SHORT.min((lean[1] - lean[0]) / 4.0).max(0.0);
    let (low, high) = (lean[0] + short, lean[1] - short);
    // A broken file's limits the wrong way round must not stop the game.
    let held = way.dot(side).clamp(-1.0, 1.0).asin().clamp(low.min(high), high.max(low));
    let flat = (way - side * way.dot(side)).try_normalize().unwrap_or(axis);
    flat * held.cos() + side * held.sin()
}

/// A person's own sideways and up in the bind pose (`s` metres a game unit, actor scale included): sideways is the way a
/// knee's axis lies, so that forward is the way a shin does not fold. `None` for a skeleton without a person's legs and trunk.
fn person_axes(data: &Ragdoll, s: f32) -> Option<(Vector, Vector)> {
    let bone = |i: usize| data.bodies.get(i).and_then(|b| b.object.node.as_deref()).unwrap_or_default();
    let rest = |i: usize| data.bodies.get(i).and_then(|b| loose_pose(&b.rest(), s));
    let index = |part: &str| (0..data.bodies.len()).find(|&i| bone(i).ends_with(part));
    let lateral = data.joints.iter().filter(|j| bone(j.a).ends_with("L Calf")).find_map(|j| {
        let (a, b) = (data.bodies.get(j.a)?, data.bodies.get(j.b)?);
        hinge_bend(j, (&a.rest(), &b.rest()), rest(j.a)?.rotation, rest(j.b)?.rotation).map(|h| h.1)
    })?;
    // A person's pelvis body is named "Bip01 NonAccum".
    let pelvis = index("Pelvis").or_else(|| index("NonAccum"))?;
    let up = (rest(index("Spine2")?)?.translation - rest(pelvis)?.translation).normalize_or_zero();
    Some((lateral, up))
}

/// How the limb on joint `j` must turn (an axis times radians, world) to point `angle` forward of hanging and `out` to
/// its side, within its joint's stops. `limb`: the way it points now; `turned`: the rotations of the joint's bodies.
fn swing_turn(data: &Ragdoll, j: &RagdollJoint, s: f32, (lateral, up): (Vector, Vector), limb: Vector, turned: (Rotation, Rotation), (angle, out): (f32, f32)) -> Option<Vector> {
    let rest = |i: usize| data.bodies.get(i).and_then(|b| loose_pose(&b.rest(), s));
    let (parent, child) = (rest(j.b)?, rest(j.a)?);
    let lateral = lateral.normalize_or_zero();
    let joint = child.rotation * (vec3(j.pivot_a) * s) + child.translation;
    let side = if (joint - parent.translation).dot(lateral) < 0.0 { -lateral } else { lateral };
    let forward = (-up).cross(lateral);
    let target = (forward * angle.sin() - up * angle.cos()) * out.cos() + side * out.sin();
    let target = turned.1 * (parent.rotation.inverse() * target);
    // Never asked past a stop: a shoulder swings 75° forward and no further.
    let target = match j.kind {
        JointKind::Ragdoll { twist_a, twist_b, plane_b, cone_max, plane_min, plane_max, .. } => {
            let asked = Rotation::from_rotation_arc(limb, target) * (turned.0 * vec3(twist_a));
            let (axis, side) = (turned.1 * vec3(twist_b), turned.1 * vec3(plane_b));
            let held = within_stops(asked, axis.normalize_or_zero(), side.normalize_or_zero(), [plane_min, plane_max], cone_max);
            Rotation::from_rotation_arc(asked.normalize_or_zero(), held.normalize_or_zero()) * target
        }
        _ => target,
    };
    let way = limb.cross(target);
    Some(way.normalize_or_zero() * way.length().atan2(limb.dot(target)))
}

/// A car's cabin over its physics body, which a thrown ragdoll goes over: a box turned by `yaw` about game z, in game
/// units. The car's own body ends under its roof, and a rider thrown at it went into the cabin.
#[derive(Clone, Copy, Debug)]
pub struct RoofBox {
    pub center: [f32; 3],
    pub yaw: f32,
    /// Half sizes along the turned x and y, and up.
    pub half: [f32; 3],
}

/// How far a ragdoll's body reaches from its middle.
const ROOF_BODY: f32 = 8.0;
/// The fastest a ragdoll is lifted onto a roof, and how fast it flies to count as thrown, in game units a second.
const ROOF_LIFT_SPEED: f32 = 700.0;
const ROOF_THROWN_SPEED: f32 = 300.0;

impl RoofBox {
    /// `p` along the box's own x and y, from its middle.
    fn across(&self, p: [f32; 3]) -> [f32; 2] {
        let (sin, cos) = self.yaw.sin_cos();
        let (dx, dy) = (p[0] - self.center[0], p[1] - self.center[1]);
        [dx * cos + dy * sin, dy * cos - dx * sin]
    }

    fn over(&self, p: [f32; 3], reach: f32) -> bool {
        let [x, y] = self.across(p);
        x.abs() < self.half[0] + reach && y.abs() < self.half[1] + reach
    }

    /// How far a body at `p` must rise to clear this cabin; nothing outside it.
    fn lift(&self, p: [f32; 3]) -> f32 {
        let up = p[2] - self.center[2];
        let inside = self.over(p, ROOF_BODY) && up.abs() < self.half[2] + ROOF_BODY;
        if inside {
            self.half[2] + ROOF_BODY - up
        } else {
            0.0
        }
    }
}

/// Contact filtering for ragdoll colliders (see the module notes).
pub(crate) struct RagdollHooks<'a> {
    pub ragdolls: &'a BTreeMap<u32, RagdollBodies>,
    pub of_body: &'a HashMap<RigidBodyHandle, (u32, u16)>,
    /// References that pass through one actor's ragdoll ([`PhysWorld::set_ref_passes_ragdoll`]).
    pub passes: &'a HashMap<u32, u32>,
    /// References a vehicle body drives through ([`PhysWorld::set_vehicle_pass_through`]).
    pub through: &'a HashMap<RigidBodyHandle, BTreeSet<u32>>,
    /// Two cars that meet push each other away, not up ([`crate::vehicles::Meeting`]).
    pub meeting: crate::vehicles::Meeting<'a>,
}

impl PhysicsHooks for RagdollHooks<'_> {
    fn modify_solver_contacts(&self, c: &mut ContactModificationContext) {
        self.meeting.keep_level(c);
    }

    fn filter_contact_pair(&self, c: &PairFilterContext) -> Option<SolverFlags> {
        let rag = |b: Option<RigidBodyHandle>| b.and_then(|h| self.of_body.get(&h)).copied();
        let owner = |h: ColliderHandle| c.colliders.get(h).and_then(|co| Owner::decode(co.user_data));
        // Gore pieces (`crate::gore`) meet the world and each other only.
        let (o1, o2) = (owner(c.collider1), owner(c.collider2));
        if PhysWorld::is_gore(o1) || PhysWorld::is_gore(o2) {
            let other = if PhysWorld::is_gore(o1) { o2 } else { o1 };
            let alive_or_corpse = matches!(other, Some(Owner::Character { .. } | Owner::Actor { .. })) && !PhysWorld::is_gore(other);
            return (!alive_or_corpse).then_some(SolverFlags::COMPUTE_RIGID_IMPULSES);
        }
        match (rag(c.rigid_body1), rag(c.rigid_body2)) {
            (Some((fa, ia)), Some((fb, ib))) if fa == fb => {
                let row = self.ragdolls.get(&fa).and_then(|r| r.collide.get(ia as usize)).copied().unwrap_or(0);
                (ib < 64 && row & (1 << ib) != 0).then_some(SolverFlags::COMPUTE_RIGID_IMPULSES)
            }
            (Some((fa, _)), Some((fb, _))) => {
                let small = |f: u32| self.ragdolls.get(&f).is_some_and(|r| r.small);
                (!(small(fa) && small(fb))).then_some(SolverFlags::COMPUTE_RIGID_IMPULSES)
            }
            (Some(a), None) => self.meets(a, owner(c.collider2)).then_some(SolverFlags::COMPUTE_RIGID_IMPULSES),
            (None, Some(b)) => self.meets(b, owner(c.collider1)).then_some(SolverFlags::COMPUTE_RIGID_IMPULSES),
            (None, None) => {
                let through = |body: Option<RigidBodyHandle>, other: Option<Owner>| matches!(other,
                    Some(Owner::Ref { form_id, .. }) if body.and_then(|b| self.through.get(&b)).is_some_and(|s| s.contains(&form_id)));
                let missed = through(c.rigid_body1, o2) || through(c.rigid_body2, o1);
                (!missed).then_some(SolverFlags::COMPUTE_RIGID_IMPULSES)
            }
        }
    }
}

impl RagdollHooks<'_> {
    /// Whether body `i` of actor `rag`'s ragdoll has contacts with a collider of `other`:
    /// not with characters or actor hit volumes, nor with a reference set to pass through
    /// it, nor with one that holds the body off its joint.
    fn meets(&self, (rag, i): (u32, u16), other: Option<Owner>) -> bool {
        let held = matches!(other, Some(Owner::Ref { form_id, .. })
            if self.ragdolls.get(&rag).is_some_and(|r| r.through.contains(&(i, form_id))));
        !held && meets(self.passes, rag, other)
    }
}

/// Whether actor `rag`'s ragdoll as a whole has contacts with a collider of `other`.
fn meets(passes: &HashMap<u32, u32>, rag: u32, other: Option<Owner>) -> bool {
    match other {
        Some(Owner::Character { .. } | Owner::Actor { .. }) => false,
        Some(Owner::Ref { form_id, .. }) => passes.get(&form_id) != Some(&rag),
        _ => true,
    }
}

/// A bone or body pose whose rotation may have drifted from orthonormal (it comes from
/// an animated skeleton): the nearest rotation is used.
/// An actor's joints as its own skeleton holds them [design]: where the pose it is built in puts a child's anchor apart
/// from its parent's (a man's elbows: 2.4 units along the upper arm), the parent's anchor moves to the child's, so that
/// no bone is drawn longer or shorter than the skeleton's. Far apart is a pose gone wrong and is left to the joint. A
/// slider's and a spring's anchors are apart by design: that is their travel and their length.
fn fit_anchors(data: &Arc<Ragdoll>, nodes: &[Option<Iso>], cut: &[usize], f: f32, k: f32) -> Arc<Ragdoll> {
    let pose = |i: usize| {
        let mut local = data.bodies.get(i)?.object.body_transform;
        local.translation = local.translation.map(|v| v * f);
        loose_pose(&nodes.get(i).copied().flatten()?.compose(&local), k)
    };
    let mut fitted: Option<Ragdoll> = None;
    for (ji, j) in data.joints.iter().enumerate() {
        let Some((a, b)) = pose(j.a).zip(pose(j.b)) else { continue };
        let child = a.rotation * (vec3(j.pivot_a) * (f * k)) + a.translation;
        let apart = (child - (b.rotation * (vec3(j.pivot_b) * (f * k)) + b.translation)).length() / k;
        let by_design = matches!(j.kind, JointKind::Prismatic { .. } | JointKind::Spring { .. });
        if by_design || cut.contains(&ji) || !(apart > 0.25 && apart < 8.0) {
            continue;
        }
        let seat = b.rotation.inverse() * (child - b.translation) / (f * k);
        if let Some(joint) = fitted.get_or_insert_with(|| (**data).clone()).joints.get_mut(ji) {
            joint.pivot_b = [seat.x, seat.y, seat.z];
        }
    }
    fitted.map_or_else(|| data.clone(), Arc::new)
}

fn loose_pose(iso: &Iso, k: f32) -> Option<Pose> {
    let m = Matrix::from_cols_array(&iso.rotation).transpose();
    let q = Rotation::from_mat3(&m).normalize();
    let t = vec3(iso.translation) * k;
    (q.is_finite() && t.is_finite() && m.determinant() > 0.0).then(|| Pose::from_parts(t, q))
}

fn iso_of(p: &Pose, k: f32) -> Iso {
    Iso { translation: arr3(p.translation / k), rotation: Matrix::from_quat(p.rotation).transpose().to_cols_array() }
}

/// The rotation whose x axis is `x` and whose y axis is `y` made square to it.
fn frame(x: [f32; 3], y: [f32; 3]) -> Option<Rotation> {
    let x = unit(x)?;
    let d = dot(x, y);
    let y = unit([y[0] - d * x[0], y[1] - d * x[1], y[2] - d * x[2]])?;
    let z = cross(x, y);
    Some(Rotation::from_mat3(&Matrix::from_cols(vec3(x), vec3(y), vec3(z))).normalize())
}

/// Limit an angular axis to `[lo, hi]`, or lock it when the range is empty.
fn limit(j: &mut GenericJoint, axis: JointAxis, mask: JointAxesMask, lo: f32, hi: f32) {
    let (lo, hi) = (lo.clamp(-MAX_LIMIT, MAX_LIMIT), hi.clamp(-MAX_LIMIT, MAX_LIMIT));
    if !(lo.is_finite() && hi.is_finite()) {
        return;
    }
    if hi - lo < 1e-3 {
        j.lock_axes(mask);
    } else {
        j.set_limits(axis, [lo, hi]);
    }
}

/// Exact signed surface gap in metres between two convex shapes at world poses
/// `pos1`, `pos2` (negative = overlapping, positive = separation gap).
fn signed_gap_m(
    pos1: &Pose,
    s1: &dyn rapier3d::parry::shape::Shape,
    pos2: &Pose,
    s2: &dyn rapier3d::parry::shape::Shape,
) -> Option<f32> {
    if let Ok(Some(ct)) = query::contact(pos1, s1, pos2, s2, 0.0) {
        if ct.dist.is_finite() {
            return Some(ct.dist);
        }
    }
    query::distance(pos1, s1, pos2, s2)
        .ok()
        .map(|d| d.distance)
        .filter(|d| d.is_finite())
}

/// Minimum distance `t >= 0` (metres) along unit `dir` to move `(pose_m, shape_m)`
/// clear of `(pose_s, shape_s)` with at least `margin_m` surface clearance. Returns
/// `0.0` when already separated by at least `margin_m`.
fn exit_distance_along_dir_m(
    pose_s: &Pose,
    shape_s: &dyn rapier3d::parry::shape::Shape,
    pose_m: &Pose,
    shape_m: &dyn rapier3d::parry::shape::Shape,
    dir: Vector,
    margin_m: f32,
) -> f32 {
    let margin = margin_m.max(0.0);
    let Some(gap) = signed_gap_m(pose_s, shape_s, pose_m, shape_m) else {
        return 0.0;
    };
    if gap >= margin {
        return 0.0;
    }
    let a_s = shape_s.compute_aabb(pose_s);
    let a_m = shape_m.compute_aabb(pose_m);
    let span = ((a_s.maxs - a_s.mins).length()
        + (a_m.maxs - a_m.mins).length()
        + (a_s.center() - a_m.center()).length()
        + margin
        + 1.0)
        .max(2.0);
    let far_pose = Pose::from_parts(pose_m.translation + dir * span, pose_m.rotation);
    let vel = -dir * span;
    let opts = query::ShapeCastOptions {
        max_time_of_impact: 1.0,
        target_distance: margin,
        stop_at_penetration: true,
        compute_impact_geometry_on_penetration: false,
    };
    let dispatcher = query::DefaultQueryDispatcher;
    let rel_pose = pose_s.inv_mul(&far_pose);
    let rel_vel = pose_s.rotation.inverse() * vel;
    let mut dist = match query::QueryDispatcher::cast_shapes(
        &dispatcher,
        &rel_pose,
        rel_vel,
        shape_s,
        shape_m,
        opts,
    ) {
        Ok(Some(hit)) if hit.time_of_impact.is_finite() => {
            ((1.0 - hit.time_of_impact.clamp(0.0, 1.0)) * span).max(0.0)
        }
        _ => (margin - gap).max(0.0),
    };
    for _ in 0..4 {
        let candidate = Pose::from_parts(pose_m.translation + dir * dist, pose_m.rotation);
        let Some(g) = signed_gap_m(pose_s, shape_s, &candidate, shape_m) else {
            break;
        };
        if g >= margin - 1e-4 {
            break;
        }
        dist += (margin - g).max(1e-3);
    }
    dist
}

/// A ragdoll body faster than this is thrown: one step may not send it on much faster. Slower
/// ones are left to be flung by whatever hits them (game units a second).
const KICK_FROM: f32 = 600.0;
/// What one step may add to a thrown ragdoll's speed: gravity's share and a limb's swing.
const KICK_SLACK: f32 = 60.0;
/// The most of its speed a thrown body gets back upward off what it lands on.
const KICK_BOUNCE: f32 = 0.35;
/// A thrown body moving less than this in a step is left to the solver's contacts (game units).
const CROSS_FROM: f32 = 3.0;
/// How far short of what it was going through a body is put (game units).
const CROSS_SHORT: f32 = 2.0;

/// A damping coefficient kept to `[0, 10]`; a non-finite one (a broken file) is 0.
fn damping(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 10.0)
    } else {
        0.0
    }
}

/// The widest gap between the two pivots of a joint not in `cut`, game units, with the
/// ragdoll's bones in the poses `nodes` (game space, in body order; a missing one skips its
/// joints) at actor scale `scale`, and the joint's index: a whole pose holds every joint's
/// pivots within a few units, a torn one (#6140) has them hundreds or thousands apart.
/// `None` without a joint to measure.
pub fn widest_joint_gap(data: &Ragdoll, scale: f32, cut: &[usize], nodes: &[Option<Iso>]) -> Option<(usize, f32)> {
    let f = scale.max(1e-3);
    let body = |i: usize| {
        let node = nodes.get(i).copied().flatten()?;
        let mut local = data.bodies.get(i)?.object.body_transform;
        local.translation = local.translation.map(|v| v * f);
        Some(node.compose(&local))
    };
    data.joints
        .iter()
        .enumerate()
        .filter(|(ji, _)| !cut.contains(ji))
        .filter_map(|(ji, j)| {
            let (a, b) = (body(j.a)?, body(j.b)?);
            let (p, q) = (a.apply(j.pivot_a.map(|v| v * f)), b.apply(j.pivot_b.map(|v| v * f)));
            let gap = (0..3).map(|i| (p[i] - q[i]).powi(2)).sum::<f32>().sqrt();
            gap.is_finite().then_some((ji, gap))
        })
        .max_by(|x, y| x.1.total_cmp(&y.1))
}

/// Whether a stored constraint's pivots (and a spring's length or prismatic limits) are
/// finite once scaled by `s`: a NaN pivot or limit in a joint would poison every body of
/// the ragdoll.
pub fn joint_is_finite(j: &RagdollJoint, s: f32) -> bool {
    let extra = match j.kind {
        JointKind::Spring { length } => (length * s).is_finite(),
        JointKind::Prismatic { min_distance, max_distance, .. } => (min_distance * s).is_finite() && (max_distance * s).is_finite(),
        _ => true,
    };
    extra && (vec3(j.pivot_a) * s).is_finite() && (vec3(j.pivot_b) * s).is_finite()
}

/// The rapier joint for a stored constraint: body 1 is the constraint's `b` (the body
/// attached to), body 2 its `a`. `s` scales the pivots (actor scale × metres per unit).
/// `friction`: hold each free angular axis with the constraint's friction
/// ([`joint_friction`], an actor's ragdoll) instead of damping it ([`JOINT_DAMPING`], a
/// placed object's: a swinging trap keeps swinging).
pub fn joint(j: &RagdollJoint, s: f32, friction: bool) -> GenericJoint {
    let (pa, pb) = (vec3(j.pivot_a) * s, vec3(j.pivot_b) * s);
    let ball = || GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES).local_anchor1(pb).local_anchor2(pa).build();
    let mut out = match j.kind {
        JointKind::Ragdoll { twist_a, plane_a, twist_b, plane_b, twist_min, twist_max, .. } => {
            match (frame(twist_a, plane_a), frame(twist_b, plane_b)) {
                (Some(fa), Some(fb)) => {
                    let mut g = GenericJointBuilder::new(JointAxesMask::LOCKED_SPHERICAL_AXES)
                        .local_frame1(Pose::from_parts(pb, fb))
                        .local_frame2(Pose::from_parts(pa, fa))
                        .build();
                    // x: the twist. The cone and the plane cones are joints of their own
                    // ([`cone_joints`]).
                    limit(&mut g, JointAxis::AngX, JointAxesMask::ANG_X, twist_min, twist_max);
                    g
                }
                _ => ball(),
            }
        }
        JointKind::Hinge { axis_a, perp_a, axis_b, perp_b, limits } => match (frame(axis_a, perp_a), frame(axis_b, perp_b)) {
            (Some(fa), Some(fb)) => {
                let mut g = GenericJointBuilder::new(JointAxesMask::LOCKED_REVOLUTE_AXES)
                    .local_frame1(Pose::from_parts(pb, fb))
                    .local_frame2(Pose::from_parts(pa, fa))
                    .build();
                if let Some([lo, hi]) = limits {
                    limit(&mut g, JointAxis::AngX, JointAxesMask::ANG_X, lo, hi);
                }
                g
            }
            _ => ball(),
        },
        JointKind::Prismatic { sliding_a, rotation_a, sliding_b, rotation_b, min_distance, max_distance } => {
            match (frame(sliding_a, rotation_a), frame(sliding_b, rotation_b)) {
                (Some(fa), Some(fb)) => {
                    let (lo, hi) = (min_distance * s, max_distance * s);
                    if !(lo.is_finite() && hi.is_finite()) {
                        GenericJointBuilder::new(JointAxesMask::LOCKED_FIXED_AXES)
                            .local_frame1(Pose::from_parts(pb, fb))
                            .local_frame2(Pose::from_parts(pa, fa))
                            .build()
                    } else if hi - lo < 1e-4 {
                        // Zero-width or inverted limits: lock rigidly at the midpoint along body b's sliding axis.
                        let mid = 0.5 * (lo + hi);
                        let pb = pb + (fb * Vector::X) * mid;
                        GenericJointBuilder::new(JointAxesMask::LOCKED_FIXED_AXES)
                            .local_frame1(Pose::from_parts(pb, fb))
                            .local_frame2(Pose::from_parts(pa, fa))
                            .build()
                    } else {
                        let mut g = GenericJointBuilder::new(JointAxesMask::LOCKED_PRISMATIC_AXES)
                            .local_frame1(Pose::from_parts(pb, fb))
                            .local_frame2(Pose::from_parts(pa, fa))
                            .build();
                        g.set_limits(JointAxis::LinX, [lo, hi]);
                        g
                    }
                }
                _ => ball(),
            }
        }
        JointKind::Spring { length } => RopeJointBuilder::new((length * s).max(1e-4)).local_anchor1(pb).local_anchor2(pa).build().into(),
        JointKind::Ball | JointKind::Other { .. } => ball(),
    };
    // Joined bodies overlap by construction.
    out.set_contacts_enabled(false);
    // A Havok unit is 7 game units (ragdoll.md §2); `s` is metres per game unit here.
    let torque = if friction { joint_friction(j.max_friction, 7.0 * s) } else { 0.0 };
    for (axis, mask) in [(JointAxis::AngX, JointAxesMask::ANG_X), (JointAxis::AngY, JointAxesMask::ANG_Y), (JointAxis::AngZ, JointAxesMask::ANG_Z)] {
        if !out.locked_axes.contains(mask) && !matches!(j.kind, JointKind::Spring { .. }) {
            if torque > 0.0 {
                // Friction: a stiff motor towards no relative turn whose force is capped at
                // the friction torque, so it holds a joint pushed less than that and slows
                // one pushed harder by just that much (#2083). Viscous damping alone let a
                // light end body (the head, a hand) creep on for seconds under a small
                // steady push: a near-round head rolling on the ground about its own axis.
                out.set_motor_velocity(axis, 0.0, JOINT_FRICTION_STIFFNESS);
                out.set_motor_max_force(axis, torque);
            } else {
                out.set_motor_velocity(axis, 0.0, JOINT_DAMPING);
            }
        }
    }
    if matches!(j.kind, JointKind::Prismatic { .. }) && !out.locked_axes.contains(JointAxesMask::LIN_X) {
        // Damped, not held by the constraint's stored friction: its unit is not known, and
        // read as a force the way the angular friction is read as a torque it holds a light
        // slider still (`prismatic_slides_along_axis_within_limits_without_rotating` at
        // twice the scale) [design: jojokengly's review of #8906; the decoded value stays in
        // `RagdollJoint::max_friction` for a later reading].
        out.set_motor_velocity(JointAxis::LinX, 0.0, JOINT_DAMPING);
    }
    out
}

/// The cone limits of a ragdoll constraint (ragdoll.md §3), each held by a joint of its own
/// between the same two bodies as [`joint`]'s: the **cone** (the angle between the two
/// twist axes at most `cone_max`) and the **plane cones** (the angle between a's twist axis
/// and b's plane axis, π/2 − plane, inside π/2 − `plane_max` … π/2 − `plane_min`). Each is a
/// rapier joint with no locked axes whose two coupled angular axes limit the angle between
/// its frames' x axes: one row along the axis that turns one onto the other, the exact
/// gradient of that angle in every direction [design, 2026-11-13: limited about the twist
/// frame's y and z axes apart, as before, the cone was a box that let a limb through on
/// the diagonal (observed: `a_ragdoll_joint_holds_its_cone_in_every_direction` fails that
/// way); with the stored inertia these joints brought the human skeleton's worst joint at
/// rest from 5.4° to 2.3° outside its limits at 60 steps a second and from 4.6° to 0.1° at
/// 160 (ragdoll.md §4)].
pub fn cone_joints(j: &RagdollJoint, s: f32) -> Vec<GenericJoint> {
    let JointKind::Ragdoll { twist_a, plane_a, twist_b, plane_b, cone_max, plane_min, plane_max, .. } = j.kind else { return Vec::new() };
    let (pa, pb) = (vec3(j.pivot_a) * s, vec3(j.pivot_b) * s);
    let coupled = JointAxesMask::ANG_Y | JointAxesMask::ANG_Z;
    let cone_joint = |fa: Rotation, fb: Rotation, lo: f32, hi: f32| {
        let mut g = GenericJointBuilder::new(JointAxesMask::empty()).local_frame1(Pose::from_parts(pb, fb)).local_frame2(Pose::from_parts(pa, fa)).coupled_axes(coupled).build();
        g.set_limits(JointAxis::AngY, [lo, hi]);
        g.set_contacts_enabled(false);
        g
    };
    let mut out = Vec::new();
    let (pi, half_pi) = (std::f32::consts::PI, std::f32::consts::FRAC_PI_2);
    if let (Some(fa), Some(fb)) = (frame(twist_a, plane_a), frame(twist_b, plane_b)) {
        let cone = cone_max.abs();
        if cone.is_finite() && cone < pi {
            out.push(cone_joint(fa, fb, -1.0, cone));
        }
    }
    // The plane cones: the angle between a's twist axis and b's plane axis is π/2 − plane.
    if let (Some(fa), Some(fb)) = (frame(twist_a, plane_a), frame(plane_b, twist_b)) {
        let lo = if plane_max.is_finite() && plane_max < half_pi { half_pi - plane_max } else { -1.0 };
        let hi = if plane_min.is_finite() && plane_min > -half_pi { half_pi - plane_min } else { 4.0 };
        if lo > 0.0 || hi < pi {
            out.push(cone_joint(fa, fb, lo, hi));
        }
    }
    out
}

/// The longest lever arm [`PhysWorld::set_ragdoll_rigid_velocity`] gives a body about its
/// pivot (game units): all of a person's bones are within this of their seat.
pub const RIGID_ARM_MAX: f32 = 150.0;

/// The most a thrown ragdoll's loose part starts swinging, rad/s.
pub const FLAIL_MAX: f32 = 7.0;

/// The swing loose part `i` of a thrown ragdoll starts with, rad/s: a different way for
/// each, more the faster the throw (`speed` in metres a second).
fn flail(i: usize, speed: f32) -> [f32; 3] {
    let n = i as f32 + 1.0;
    let way = [(n * 2.4).sin(), (n * 1.7).cos(), (n * 3.1).sin()];
    let length = way[0].hypot(way[1]).hypot(way[2]).max(1e-3);
    way.map(|x| x / length * (0.5 * speed).min(FLAIL_MAX))
}

/// [design] A copy of a body that falls in another game ([`PhysWorld::follow_ragdoll`]) is left to itself this near it,
/// game units: the two never lie quite alike.
const FOLLOW_NEAR: f32 = 8.0;
/// [design] The gap is closed in about this long, seconds, at no more than this speed, game units a second.
const FOLLOW_SECONDS: f32 = 0.2;
const FOLLOW_PULL: f32 = 1500.0;
/// [design] It takes on the speed for that in about this long, seconds.
const FOLLOW_EASE: f32 = 0.1;
/// [design] One put at its place comes down on the ground there rather than in it, game units.
const PLACE_OVER: f32 = 12.0;

impl PhysWorld {
    /// Add (or replace) the ragdoll of actor `s.form_id`: a dynamic body per ragdoll body
    /// at its bone's pose, joined by the ragdoll's constraints. The joints dismemberment
    /// cut stay cut: those of the ragdoll it replaces, or of one set aside
    /// ([`PhysWorld::set_ragdoll_aside`]).
    pub fn add_ragdoll(&mut self, s: &RagdollStart) -> RagdollReport {
        self.add_ragdoll_for_launch(s, false, false)
    }

    /// [`PhysWorld::add_ragdoll`] for a body that is given its motion next: thrown as a whole (`rigid`,
    /// [`PhysWorld::set_ragdoll_rigid_velocity`]) or turned over if it goes fast enough (`tumble`,
    /// [`PhysWorld::tumble_ragdoll`]). Those swing the limbs themselves, so it is not scattered here.
    pub fn add_ragdoll_for_launch(&mut self, s: &RagdollStart, rigid: bool, tumble: bool) -> RagdollReport {
        let nodes: Vec<Option<Iso>> = (0..s.ragdoll.bodies.len()).map(|i| s.nodes.get(i).copied()).collect();
        let cut = self.kept_cuts.remove(&s.form_id).or_else(|| self.ragdolls.get(&s.form_id).map(|r| r.cut.clone())).unwrap_or_default();
        let cut: Vec<usize> = cut.into_iter().filter(|&j| j < s.ragdoll.joints.len()).collect();
        // Once, from the skeleton: fitted again on every rouse, a corpse's joints would drift by what the solver left open.
        let data = if s.asleep || !self.careful_falls() { s.ragdoll.clone() } else { fit_anchors(s.ragdoll, &nodes, &cut, s.scale.max(1e-3), self.k) };
        let report = self.build_ragdoll(s.form_id, data, s.scale, s.parts.to_vec(), cut, &nodes, s.velocity, s.asleep, false);
        self.limp_falls(s.form_id);
        if !rigid && !(tumble && vec3(s.velocity).length() > TUMBLE_FROM) {
            self.scatter_limbs(s.form_id);
        }
        report
    }

    /// Take actor `form_id`'s ragdoll out of the world to build it again later (its ground
    /// unloaded, or it is lifted out of the terrain): as [`PhysWorld::remove_ragdoll`], but
    /// the joints dismemberment cut stay cut in the next [`PhysWorld::add_ragdoll`] (#6140:
    /// built again whole, a radscorpion whose limbs lay apart from it was yanked together
    /// and flung before dismemberment cut them again). Returns false without a ragdoll.
    pub fn set_ragdoll_aside(&mut self, form_id: u32) -> bool {
        let cut = self.ragdolls.get(&form_id).map(|r| r.cut.clone()).unwrap_or_default();
        let removed = self.remove_ragdoll(form_id);
        if removed && !cut.is_empty() {
            self.kept_cuts.insert(form_id, cut);
        }
        removed
    }

    /// Add the jointed bodies of placed object `s.form_id` (a swinging trap,
    /// docs/spec-notes/traps.md §4): as [`PhysWorld::add_ragdoll`], `nodes` the poses of
    /// the bodies' nodes, but its keyframed and static bodies (the anchors) are fixed
    /// where they are, its dynamic ones hang on them by the model's constraints, and its
    /// colliders are the reference's ([`Owner::Ref`], each body's own layer). `parts` is
    /// not used.
    pub fn add_object_ragdoll(&mut self, s: &RagdollStart) -> RagdollReport {
        let nodes: Vec<Option<Iso>> = (0..s.ragdoll.bodies.len()).map(|i| s.nodes.get(i).copied()).collect();
        self.build_ragdoll(s.form_id, s.ragdoll.clone(), s.scale, Vec::new(), Vec::new(), &nodes, s.velocity, s.asleep, true)
    }

    /// Build a ragdoll: dynamic bodies and joints, or fixed bodies alone when `at_rest`.
    /// The joints in `cut` are left out.
    #[allow(clippy::too_many_arguments)]
    fn build_ragdoll(&mut self, form_id: u32, data: Arc<Ragdoll>, scale: f32, parts: Vec<u8>, cut: Vec<usize>, nodes: &[Option<Iso>], velocity: [f32; 3], at_rest: bool, object: bool) -> RagdollReport {
        self.remove_ragdoll(form_id);
        let k = self.k;
        let f = scale.max(1e-3);
        let mut report = RagdollReport::default();
        let start_velocity = Some(vec3(velocity) * k).filter(|v| v.is_finite()).unwrap_or_default();
        let n = data.bodies.len();
        let joints = vec![Vec::new(); data.joints.len()];
        let mut rag = RagdollBodies { bodies: vec![None; n], local: Vec::with_capacity(n), collide: vec![0; n], at_rest, data: data.clone(), scale, parts, joints, cut, small: false, object, settle: None, living: false, through: Vec::new(), parted: Vec::new(), brace: None, powered: Default::default() };
        // The bodies' shapes in the bind pose, for the self-collision pairs.
        let mut rest: Vec<Vec<(Pose, SharedShape)>> = Vec::with_capacity(n);
        for (i, b) in data.bodies.iter().enumerate() {
            let o = &b.object;
            let mut local = o.body_transform;
            local.translation = local.translation.map(|v| v * f);
            rag.local.push(local);
            let mut leaves = Vec::new();
            convert::leaves(&o.shape, &Iso::IDENTITY, f * k, &mut leaves, &mut report.errors);
            let pose = nodes.get(i).copied().flatten().and_then(|node| loose_pose(&node.compose(&local), k));
            let rest_pose = loose_pose(&b.rest(), f * k).unwrap_or_default();
            rest.push(leaves.iter().map(|l| (rest_pose * l.pose, l.shape.clone())).collect());
            let (Some(pose), false) = (pose, leaves.is_empty()) else { continue };
            let part = rag.parts.get(i).copied().unwrap_or(crate::actors::WHOLE);
            let owner = if object { Owner::Ref { form_id, object: i as u16, layer: o.layer } } else { Owner::Actor { form_id, layer: layers::DEAD_BIP, part } }.encode();
            // An object's anchors (keyframed or static bodies) do not move.
            let held = object && o.motion != fnv_collide::Motion::Dynamic;
            let builder = if at_rest || held {
                RigidBodyBuilder::fixed().pose(pose).user_data(owner)
            } else {
                RigidBodyBuilder::dynamic()
                    .pose(pose)
                    .linvel(start_velocity)
                    .linear_damping(damping(b.linear_damping))
                    .angular_damping(damping(b.angular_damping))
                    .ccd_enabled(true)
                    .user_data(owner)
            };
            let body = self.insert_body(builder);
            // Known at once, so `remove_ragdoll` finds it even when the build stops part way.
            self.ragdoll_of.insert(body, (form_id, i as u16));
            let friction = if o.friction.is_finite() { o.friction.clamp(0.0, MAX_FRICTION) } else { 0.5 };
            for leaf in leaves {
                let c = ColliderBuilder::new(leaf.shape)
                    .position(leaf.pose)
                    .friction(friction)
                    .restitution(0.0)
                    .active_hooks(ActiveHooks::FILTER_CONTACT_PAIRS)
                    .user_data(owner);
                self.w.insert_collider(c, Some(body));
            }
            if !at_rest && !held {
                self.set_mass(body, o.mass);
                // An actor's bodies turn with their stored inertia (ragdoll.md §2, §4).
                if let (Some(t), false) = (b.inertia, object) {
                    self.set_inertia(body, t.map(|v| v * (f * k) * (f * k)));
                }
            }
            rag.bodies[i] = Some(body);
            report.bodies += 1;
        }
        let mut joined = vec![0u64; n];
        for (ji, j) in data.joints.iter().enumerate() {
            if j.a < 64 && j.b < 64 {
                joined[j.a] |= 1 << j.b;
                joined[j.b] |= 1 << j.a;
            }
            if at_rest || rag.cut.contains(&ji) {
                continue;
            }
            let (Some(Some(a)), Some(Some(b))) = (rag.bodies.get(j.a), rag.bodies.get(j.b)) else { continue };
            if !joint_is_finite(j, f * k) {
                // Left out and reported: the two bodies fall apart instead.
                report.errors.push(ConvertError::BadDimension);
                continue;
            }
            // A placed object's joint that starts outside its own limits (the swinging log's
            // rear chain meets the ram turned 90 degrees past a twist limit of 5) is built
            // without them, a ball joint: held to its limits it wrenches the whole object
            // from the first step [observed: traps.md §4; design: the original's handling
            // is not known].
            let starts_outside = object && matches!((nodes.get(j.a), nodes.get(j.b)), (Some(Some(na)), Some(Some(nb))) if !j.within(&j.angles(na, nb), START_SLACK));
            let built = if starts_outside {
                report.freed.push(ji);
                joint(&RagdollJoint { kind: JointKind::Ball, ..j.clone() }, f * k, !object)
            } else {
                joint(j, f * k, !object)
            };
            rag.joints[ji].push(self.w.insert_impulse_joint(*b, *a, built));
            if !starts_outside {
                for cone in cone_joints(j, f * k) {
                    rag.joints[ji].push(self.w.insert_impulse_joint(*b, *a, cone));
                }
            }
            report.joints += 1;
        }
        // Its size from the bind-pose shapes (scaled as built).
        let mut extent: Option<(Vector, Vector)> = None;
        for (pose, shape) in rest.iter().flatten() {
            let a = shape.compute_aabb(pose);
            let e = extent.get_or_insert((a.mins, a.maxs));
            *e = (e.0.min(a.mins), e.1.max(a.maxs));
        }
        rag.small = !object && extent.is_some_and(|(lo, hi)| (hi - lo).max_element() < SMALL_RAGDOLL_SPAN * k);
        let gap = SELF_COLLISION_GAP * f * k;
        // A placed object's parts do not meet each other: its bodies share one Havok
        // collision group (a swinging trap's chains and weight, UPB `ColGroupInfo`), and
        // Havok does not collide bodies of one group [observed: traps.md §4; hypothesis:
        // the group's rule]. Left to collide, one chain's links knocked the other's about.
        let pairs = if object { 0 } else { n.min(64) };
        for i in 0..pairs {
            for j in i + 1..n.min(64) {
                if joined[i] & (1 << j) != 0 {
                    continue;
                }
                let apart = rest[i].iter().all(|(pa, sa)| {
                    rest[j].iter().all(|(pb, sb)| query::distance(pa, sa.as_ref(), pb, sb.as_ref()).is_ok_and(|d| d.distance > gap))
                });
                if apart {
                    rag.collide[i] |= 1 << j;
                    rag.collide[j] |= 1 << i;
                    report.self_pairs += 1;
                }
            }
        }
        self.ragdolls.insert(form_id, rag);
        self.mark_dirty(crate::world::DirtyBy::Bodies);
        report
    }

    /// Give a dynamic body the inertia tensor `inertia` (kg·m², rows of a 3×3 matrix in the
    /// body's frame) about its mass centre, in place of the one rapier works out from its
    /// shapes; its mass and mass centre stay. Its colliders then carry no mass of their own
    /// (density 0) and the body's mass properties are all its additional ones. Returns
    /// false, changing nothing, when the tensor's principal moments are not all positive.
    ///
    /// For actors' ragdolls [observed, `_male\skeleton.nif`, ragdoll.md §2]: rapier's
    /// moments from the shapes equal the stored ones for the head, hands and feet and about
    /// the thighs' and calves' short sides, but are a seventeenth to a sixty-seventh of them
    /// for the neck, a thirty-sixth for the pelvis, a sixth for the lowest spine body and a
    /// fifteenth for the upper arms about their length. Turning that easily, those bodies
    /// spun through their joints' limits under a fall or a shove and corpses lay with heads
    /// turned round, necks bent back and hips and shoulders twisted (ragdoll.md §4).
    fn set_inertia(&mut self, body: RigidBodyHandle, inertia: [f32; 9]) -> bool {
        let Some(b) = self.w.bodies.get(body) else { return false };
        let mp = b.mass_properties().local_mprops;
        let props = MassProperties::with_inertia_matrix(mp.local_com, mp.mass(), Matrix::from_cols_array(&inertia).transpose());
        let moments = props.principal_inertia();
        if !(mp.mass() > 0.0 && moments.is_finite() && moments.min_element() > 0.0) {
            return false;
        }
        let colliders: Vec<ColliderHandle> = b.colliders().to_vec();
        for c in colliders {
            self.w.colliders[c].set_density(0.0);
        }
        let b = &mut self.w.bodies[body];
        b.set_additional_mass_properties(props, true);
        b.recompute_mass_properties_from_colliders(&self.w.colliders);
        true
    }

    /// Build a ragdoll again where it is now, at rest or moving.
    fn rebuild_ragdoll(&mut self, form_id: u32, at_rest: bool) -> bool {
        let Some(nodes) = self.ragdoll_nodes(form_id) else { return false };
        let nodes: Vec<Option<Iso>> = nodes.iter().map(|b| b.as_ref().map(|b| Iso { translation: b.translation, rotation: b.rotation })).collect();
        let Some(r) = self.ragdolls.get(&form_id) else { return false };
        let (data, scale, parts, cut, object) = (r.data.clone(), r.scale, r.parts.clone(), r.cut.clone(), r.object);
        let through = r.through.clone();
        self.build_ragdoll(form_id, data, scale, parts, cut, &nodes, [0.0; 3], at_rest, object);
        if let Some(r) = self.ragdolls.get_mut(&form_id) {
            r.through = through;
        }
        true
    }

    /// Cut a ragdoll apart (dismemberment, docs/spec-notes/dismemberment.md §5): every
    /// joint between a body in `bodies` and one outside them goes, now and in later
    /// rebuilds. Returns the joints newly cut; none without a ragdoll.
    pub fn cut_ragdoll(&mut self, form_id: u32, bodies: &[usize]) -> usize {
        let Some(r) = self.ragdolls.get_mut(&form_id) else { return 0 };
        let mut handles = Vec::new();
        let mut woken = Vec::new();
        let mut newly = 0;
        for (ji, j) in r.data.joints.iter().enumerate() {
            if bodies.contains(&j.a) != bodies.contains(&j.b) && !r.cut.contains(&ji) {
                r.cut.push(ji);
                newly += 1;
                handles.extend(r.joints.get_mut(ji).map(std::mem::take).unwrap_or_default());
                woken.extend([j.a, j.b].iter().filter_map(|&i| r.bodies.get(i).copied().flatten()));
            }
        }
        for h in handles {
            self.w.impulse_joints.remove(h, true);
        }
        // Like a struck body, the parts must not sleep through the change.
        self.struck.extend(woken);
        if newly > 0 {
            self.mark_dirty(crate::world::DirtyBy::Other);
        }
        newly
    }

    /// The stored joints of the actor's ragdoll that dismemberment cut: of its ragdoll in
    /// the world, or of one set aside ([`PhysWorld::set_ragdoll_aside`]).
    pub fn ragdoll_cut(&self, form_id: u32) -> Vec<usize> {
        self.ragdolls.get(&form_id).map(|r| r.cut.clone()).or_else(|| self.kept_cuts.get(&form_id).cloned()).unwrap_or_default()
    }

    /// Hold a ragdoll where it lies: fixed bodies take the place of its jointed ones, so
    /// it neither creeps nor costs anything, and still stops rays and loose objects. A
    /// push ([`PhysWorld::push_ragdoll`]) or a blast ([`PhysWorld::push_dynamic`]) makes
    /// it a ragdoll again [design: the engine's own sleep is not used for this; a body
    /// just added wakes up, and joints resting on their limits can keep one from
    /// sleeping]. A ragdoll the player holds ([`PhysWorld::ragdoll_held`]) is not: its
    /// held body would stop following the grip. Returns whether it is at rest.
    pub fn set_ragdoll_at_rest(&mut self, form_id: u32) -> bool {
        if self.ragdoll_held(form_id) {
            return false;
        }
        match self.ragdolls.get(&form_id).map(|r| r.at_rest) {
            Some(true) => true,
            Some(false) => self.rebuild_ragdoll(form_id, true),
            None => false,
        }
    }

    /// Make a ragdoll held at rest move again.
    pub(crate) fn rouse_ragdoll(&mut self, form_id: u32) {
        if self.ragdolls.get(&form_id).is_some_and(|r| r.at_rest) {
            self.rebuild_ragdoll(form_id, false);
        }
    }

    /// Settle a moving ragdoll before it is held at rest: `share` (0 to 1) of
    /// [`SETTLE_DAMPING`] is added to each body's own damping, so that its motion dies out
    /// as friction would stop it, instead of stopping dead when its bodies are fixed
    /// ([`PhysWorld::set_ragdoll_at_rest`]). The caller raises the share over the settle.
    /// A push or a blast that strikes it ends the settle ([`PhysWorld::push_ragdoll`],
    /// [`PhysWorld::push_dynamic`]), as does [`PhysWorld::unsettle_ragdoll`]. Returns false
    /// without a moving actor's ragdoll.
    pub fn settle_ragdoll(&mut self, form_id: u32, share: f32) -> bool {
        let share = if share.is_finite() { share.clamp(0.0, 1.0) } else { 0.0 };
        self.set_settle(form_id, Some(share))
    }

    /// End a ragdoll's settle ([`PhysWorld::settle_ragdoll`]): its bodies have their own
    /// damping again. Returns whether it was settling.
    pub fn unsettle_ragdoll(&mut self, form_id: u32) -> bool {
        self.ragdoll_settling(form_id) && self.set_settle(form_id, None)
    }

    /// Whether the ragdoll is settling ([`PhysWorld::settle_ragdoll`]).
    pub fn ragdoll_settling(&self, form_id: u32) -> bool {
        self.ragdolls.get(&form_id).is_some_and(|r| r.settle.is_some())
    }

    fn set_settle(&mut self, form_id: u32, settle: Option<f32>) -> bool {
        let Some(r) = self.ragdolls.get_mut(&form_id).filter(|r| !r.at_rest && !r.object) else { return false };
        r.settle = settle;
        let extra = settle.unwrap_or(0.0) * SETTLE_DAMPING;
        for (b, d) in r.bodies.iter().zip(&r.data.bodies) {
            let Some(body) = b.and_then(|h| self.w.bodies.get_mut(h)) else { continue };
            body.set_linear_damping(damping(d.linear_damping) + extra);
            body.set_angular_damping(damping(d.angular_damping) + extra);
        }
        true
    }

    /// The ragdolls held at rest that have a body within `radius` of `center` (game units).
    pub(crate) fn ragdolls_at_rest_near(&self, center: [f32; 3], radius: f32) -> Vec<u32> {
        let (c, r2) = (vec3(center) * self.k, (radius * self.k).powi(2));
        let near = |r: &RagdollBodies| r.bodies.iter().flatten().filter_map(|&b| self.w.bodies.get(b)).any(|b| (b.position().translation - c).length_squared() <= r2);
        self.ragdolls.iter().filter(|(_, r)| r.at_rest && near(r)).map(|(&id, _)| id).collect()
    }

    /// Remove an actor's ragdoll.
    pub fn remove_ragdoll(&mut self, form_id: u32) -> bool {
        self.kept_cuts.remove(&form_id);
        let Some(r) = self.ragdolls.remove(&form_id) else {
            // Bodies of a build that stopped part way (a panic its caller caught) are
            // known only by `ragdoll_of`.
            let orphans: Vec<RigidBodyHandle> = self.ragdoll_of.iter().filter(|(_, o)| o.0 == form_id).map(|(&b, _)| b).collect();
            for b in orphans {
                self.ragdoll_of.remove(&b);
                self.remove_body(b);
            }
            return false;
        };
        for b in r.bodies.into_iter().flatten() {
            self.ragdoll_of.remove(&b);
            self.remove_body(b);
        }
        true
    }

    /// Whether the actor's ragdoll counts as small ([`SMALL_RAGDOLL_SPAN`]).
    pub fn ragdoll_is_small(&self, form_id: u32) -> bool {
        self.ragdolls.get(&form_id).is_some_and(|r| r.small)
    }

    /// Contact pairs touching now (as of the last step) between bodies of two different
    /// ragdolls. Diagnostics: what a heap of corpses costs the solver.
    pub fn ragdoll_contacts_between(&self) -> usize {
        let of = |c: ColliderHandle| self.w.colliders.get(c).and_then(|c| c.parent()).and_then(|b| self.ragdoll_of.get(&b)).map(|o| o.0);
        self.w
            .narrow_phase
            .contact_pairs()
            .filter(|p| p.has_any_active_contact())
            .filter(|p| matches!((of(p.collider1), of(p.collider2)), (Some(a), Some(b)) if a != b))
            .count()
    }

    /// What the bodies of an actor's ragdoll touch now (as of the last step): every pair
    /// with an active contact, by what the other collider is, or only those of body
    /// `body` (index in the ragdoll's bodies). Diagnostics for a ragdoll that does not come
    /// to rest (#2083); reads the world, changes nothing. Empty without a ragdoll.
    pub fn ragdoll_contacts(&self, form_id: u32, body: Option<usize>) -> RagdollContacts {
        let mut out = RagdollContacts::default();
        let Some(r) = self.ragdolls.get(&form_id) else { return out };
        let mut seen = std::collections::HashSet::new();
        let mut others = std::collections::BTreeSet::new();
        let mut refs = std::collections::BTreeSet::new();
        for (i, h) in r.bodies.iter().enumerate() {
            if body.is_some_and(|b| b != i) {
                continue;
            }
            let Some(b) = h.and_then(|h| self.w.bodies.get(h)) else { continue };
            for &c in b.colliders() {
                for pair in self.w.contact_pairs_with(c).filter(|p| p.has_any_active_contact()) {
                    // A pair of two of its own bodies is met from both sides: counted once.
                    let (c1, c2) = (pair.collider1.into_raw_parts(), pair.collider2.into_raw_parts());
                    let key = if c1 < c2 { (c1, c2) } else { (c2, c1) };
                    if !seen.insert(key) {
                        continue;
                    }
                    let other = if pair.collider1 == c { pair.collider2 } else { pair.collider1 };
                    let depth = pair.find_deepest_contact().map_or(0.0, |(_, k)| (-k.dist / self.k).max(0.0));
                    let co = self.w.colliders.get(other);
                    let parent = co.and_then(|co| co.parent());
                    let owner = co.and_then(|co| Owner::decode(co.user_data));
                    let touch = match (parent.and_then(|p| self.ragdoll_of.get(&p)), owner) {
                        (Some(&(f, _)), _) if f == form_id => &mut out.own,
                        (Some(&(f, _)), _) => {
                            others.insert(f);
                            if self.ragdolls.get(&f).is_some_and(|o| o.at_rest) {
                                &mut out.resting_ragdolls
                            } else {
                                &mut out.moving_ragdolls
                            }
                        }
                        (None, Some(Owner::Terrain { .. })) => &mut out.terrain,
                        (None, Some(Owner::Ref { form_id: f, .. })) => {
                            refs.insert(f);
                            match parent.and_then(|p| self.w.bodies.get(p)) {
                                Some(p) if p.is_dynamic() => &mut out.loose,
                                _ => &mut out.fixed,
                            }
                        }
                        _ => &mut out.other,
                    };
                    touch.pairs += 1;
                    touch.deepest = touch.deepest.max(depth);
                }
            }
        }
        out.ragdolls = others.into_iter().collect();
        out.refs = refs.into_iter().collect();
        out
    }

    /// The bodies (by index) of an actor's ragdoll that pass through a fixed reference, and
    /// which ([`PhysWorld::free_parted_limbs`]). Empty without a ragdoll.
    pub fn ragdoll_passes(&self, form_id: u32) -> &[(u16, u32)] {
        self.ragdolls.get(&form_id).map_or(&[], |r| &r.through)
    }

    /// Free the limbs of an actor's moving ragdoll that fixed references hold off their
    /// joints: killed against a shelf, a body can start or be driven to the other side of a
    /// board from the one it is jointed to; the joint draws them together, the board pushes
    /// them apart, and the corpse shakes for as long as it moves (#8921). For each joint
    /// parted by more than [`PARTED`] now and at the last call, the body farther from the
    /// trunk (the first body) passes from now on through the fixed references that touch
    /// either of the two. What only holds one of them up stays solid, the floor they lie on,
    /// unless it pushes the body away from the other or lies between the joint's two pivots.
    /// The trunk itself never passes through anything. Returns how many
    /// bodies were newly freed of a reference. To be called every so often
    /// ([`calm::CALM_WINDOW`]), not every step: a blow parts a joint for a moment too.
    pub fn free_parted_limbs(&mut self, form_id: u32) -> usize {
        let Some(r) = self.ragdolls.get(&form_id).filter(|r| !r.at_rest && !r.object && !r.living) else { return 0 };
        let pose = |i: usize| r.bodies.get(i).copied().flatten().and_then(|h| self.w.bodies.get(h)).map(|b| *b.position());
        let far = PARTED * self.k;
        let at = |i: usize, pivot: [f32; 3]| Some(pose(i)? * r.local.get(i).and_then(|l| loose_pose(l, self.k))?.inverse() * (vec3(pivot) * r.scale * self.k));
        // The parted joints, and the line from one pivot to the other.
        let gaps: Vec<(usize, Ray)> = (r.data.joints.iter().enumerate())
            .filter(|(ji, _)| !r.cut.contains(ji))
            .filter_map(|(ji, j)| {
                let (p, q) = (at(j.a, j.pivot_a)?, at(j.b, j.pivot_b)?);
                (p.distance(q) > far).then(|| (ji, Ray::new(p, q - p)))
            })
            .collect();
        let held: Vec<(usize, usize, Ray)> = gaps.iter().filter(|(ji, _)| r.parted.contains(ji)).map(|&(ji, gap)| (r.data.joints[ji].a, r.data.joints[ji].b, gap)).collect();
        let steps = if held.is_empty() { Vec::new() } else { steps_from_trunk(&r.data) };
        let mut freed = Vec::new();
        for (a, b, gap) in held {
            let outer = if steps[a] >= steps[b] { a } else { b };
            if outer == 0 {
                continue;
            }
            // Each body is drawn along the gap to the other's pivot.
            for (i, pull) in [(a, gap.dir.normalize_or_zero()), (b, -gap.dir.normalize_or_zero())] {
                let Some(body) = r.bodies[i].and_then(|h| self.w.bodies.get(h)) else { continue };
                for &c in body.colliders() {
                    for pair in self.w.contact_pairs_with(c).filter(|p| p.has_any_active_contact()) {
                        let (first, other) = (pair.collider1 == c, if pair.collider1 == c { pair.collider2 } else { pair.collider1 });
                        let Some(other) = self.w.colliders.get(other) else { continue };
                        if !other.parent().and_then(|h| self.w.bodies.get(h)).is_none_or(|b| b.is_fixed()) {
                            continue;
                        }
                        let Some(Owner::Ref { form_id: f, .. }) = Owner::decode(other.user_data) else { continue };
                        // A manifold's normal points from the first collider to the second.
                        let mut pushes = pair.manifolds().iter().filter(|m| !m.data.solver_contacts.is_empty()).map(|m| if first { -m.data.normal } else { m.data.normal });
                        let against = pushes.clone().any(|p| p.dot(pull) < -SQUARELY);
                        let holds_up = pushes.any(|p| p.z > SQUARELY);
                        if against || !holds_up || other.shape().intersects_ray(other.position(), &gap, 1.0) {
                            for one in [outer, i].into_iter().filter(|&i| i != 0).map(|i| (i as u16, f)) {
                                if !r.through.contains(&one) && !freed.contains(&one) {
                                    freed.push(one);
                                }
                            }
                        }
                    }
                }
            }
        }
        let n = freed.len();
        if let Some(r) = self.ragdolls.get_mut(&form_id) {
            r.through.extend(freed);
            r.parted = gaps.into_iter().map(|(ji, _)| ji).collect();
        }
        n
    }

    /// Whether the ragdoll is held at rest ([`PhysWorld::set_ragdoll_at_rest`]), not merely
    /// asleep in the engine ([`PhysWorld::ragdoll_asleep`] is either).
    pub fn is_ragdoll_at_rest(&self, form_id: u32) -> bool {
        self.ragdolls.get(&form_id).is_some_and(|r| r.at_rest)
    }

    /// Whether the player's grab holds a body of this actor's ragdoll.
    pub fn ragdoll_held(&self, form_id: u32) -> bool {
        self.grip.as_ref().is_some_and(|g| g.on == crate::GripOn::Ragdoll(form_id))
    }

    pub fn has_ragdoll(&self, form_id: u32) -> bool {
        self.ragdolls.contains_key(&form_id)
    }

    /// Whether the actor's ragdoll is a living actor's rig for a code mod
    /// ([`PhysWorld::add_living_ragdoll`]) rather than a corpse's.
    pub fn has_living_ragdoll(&self, form_id: u32) -> bool {
        self.ragdolls.get(&form_id).is_some_and(|r| r.living)
    }

    /// The actors that have a ragdoll, by FormID.
    pub fn ragdolls(&self) -> impl Iterator<Item = u32> + '_ {
        self.ragdolls.keys().copied()
    }

    /// The pose of each ragdoll body's bone now, in the ragdoll's body order (`None` for
    /// a body that was not built), and its velocity and sleep state.
    pub fn ragdoll_nodes(&self, form_id: u32) -> Option<Vec<Option<BodyState>>> {
        self.nodes_drawn(form_id, None)
    }

    /// How far each ragdoll body's shapes reach from its bone at most, game units, in body
    /// order (0 for a body that was not built): the farthest point of the spheres round its
    /// colliders. Empty without a ragdoll.
    pub fn ragdoll_reach(&self, form_id: u32) -> Vec<f32> {
        let Some(r) = self.ragdolls.get(&form_id) else { return Vec::new() };
        let of = |b: &Option<RigidBodyHandle>, local: &Iso| {
            // The bone, in the body's frame.
            let bone = vec3(local.inverse().translation) * self.k;
            let body = b.and_then(|h| self.w.bodies.get(h))?;
            let colliders = body.colliders().iter().filter_map(|&h| self.w.colliders.get(h));
            colliders
                .map(|co| {
                    let s = co.shape().compute_local_bounding_sphere();
                    let place = co.position_wrt_parent().copied().unwrap_or_default();
                    ((place * s.center - bone).length() + s.radius) / self.k
                })
                .reduce(f32::max)
        };
        r.bodies.iter().zip(&r.local).map(|(b, local)| of(b, local).unwrap_or(0.0)).collect()
    }

    /// The first built bone, without collecting velocities or the rest of the pose.
    pub fn first_ragdoll_node(&self, form_id: u32) -> Option<[f32; 3]> {
        let r = self.ragdolls.get(&form_id)?;
        r.bodies.iter().zip(&r.local).find_map(|(b, local)| {
            let body = self.w.bodies.get((*b)?)?;
            Some(iso_of(body.position(), self.k).compose(&local.inverse()).translation)
        })
    }

    /// [`PhysWorld::ragdoll_nodes`] as drawn this frame, `alpha` of a step after the last
    /// one: each body's pose blended between before and after the last step
    /// (`crate::drawn`). For drawing only.
    pub fn drawn_ragdoll_nodes(&self, form_id: u32, alpha: f32) -> Option<Vec<Option<BodyState>>> {
        self.nodes_drawn(form_id, Some(alpha))
    }

    /// The bones' poses from the bodies' poses now (`alpha` `None`) or as drawn.
    fn nodes_drawn(&self, form_id: u32, alpha: Option<f32>) -> Option<Vec<Option<BodyState>>> {
        let r = self.ragdolls.get(&form_id)?;
        let k = self.k;
        Some(
            r.bodies
                .iter()
                .zip(&r.local)
                .map(|(b, local)| {
                    let h = (*b)?;
                    let body = self.w.bodies.get(h)?;
                    let pose = alpha.map_or(*body.position(), |a| self.drawn_pose(h, body, a));
                    let node = iso_of(&pose, k).compose(&local.inverse());
                    Some(BodyState { translation: node.translation, rotation: node.rotation, ..body_state(body, k) })
                })
                .collect(),
        )
    }

    /// Whether `form_id`'s ragdoll is a placed object's ([`PhysWorld::add_object_ragdoll`]),
    /// not an actor's.
    pub fn is_object_ragdoll(&self, form_id: u32) -> bool {
        self.ragdolls.get(&form_id).is_some_and(|r| r.object)
    }

    /// Whether the ragdoll is at rest: held ([`PhysWorld::set_ragdoll_at_rest`]) or every
    /// body asleep.
    pub fn ragdoll_asleep(&self, form_id: u32) -> bool {
        self.ragdolls.get(&form_id).is_some_and(|r| r.at_rest || r.bodies.iter().flatten().all(|&b| self.w.bodies.get(b).is_none_or(|b| b.is_sleeping())))
    }

    /// The fastest linear (game units per second) and angular (radians per second) speed
    /// among the ragdoll's bodies.
    pub fn ragdoll_speed(&self, form_id: u32) -> Option<(f32, f32)> {
        let r = self.ragdolls.get(&form_id)?;
        let bodies = r.bodies.iter().flatten().filter_map(|&b| self.w.bodies.get(b));
        Some(bodies.fold((0.0f32, 0.0f32), |m, b| (m.0.max(b.linvel().length() / self.k), m.1.max(b.angvel().length()))))
    }

    /// The mass centre of the ragdoll's heaviest body (the trunk of a person), game units.
    pub fn ragdoll_center(&self, form_id: u32) -> Option<[f32; 3]> {
        self.center_drawn(form_id, None)
    }

    /// [`PhysWorld::ragdoll_center`] of an actor whose trunk physics has: a corpse, somebody
    /// knocked down, a code mod's rig gone limp or powered. `None` for a rig that follows
    /// the animation (its trunk is kinematic: the actor is where it stands), for a placed
    /// object's ragdoll and without one.
    pub fn limp_center(&self, form_id: u32) -> Option<[f32; 3]> {
        self.ragdolls.get(&form_id).filter(|r| !r.object)?;
        let b = self.w.bodies.get(self.heaviest(form_id)?)?;
        // From the pose: the world's own mass centre is worked out only at the next step.
        let pose = b.position();
        (!b.is_kinematic()).then(|| arr3((pose.rotation * b.local_center_of_mass() + pose.translation) / self.k))
    }

    /// [`PhysWorld::ragdoll_center`] as drawn this frame, `alpha` of a step after the last
    /// one (`crate::drawn`): for what follows a corpse on screen (the kill camera).
    pub fn drawn_ragdoll_center(&self, form_id: u32, alpha: f32) -> Option<[f32; 3]> {
        self.center_drawn(form_id, Some(alpha))
    }

    /// The speed of [`PhysWorld::ragdoll_center`]'s body (its heaviest), game units a
    /// second: for telling a corpse that should move from one that rests.
    pub fn ragdoll_center_speed(&self, form_id: u32) -> Option<f32> {
        let b = self.w.bodies.get(self.heaviest(form_id)?)?;
        Some(b.linvel().length() / self.k)
    }

    /// A ragdoll's heaviest body: by the stored masses, the first of equals, the same body
    /// however it is built.
    fn heaviest(&self, form_id: u32) -> Option<RigidBodyHandle> {
        let r = self.ragdolls.get(&form_id)?;
        let mut best: Option<(f32, RigidBodyHandle)> = None;
        for (b, d) in r.bodies.iter().zip(&r.data.bodies) {
            if let Some(h) = b.filter(|_| best.is_none_or(|(m, _)| d.object.mass > m)) {
                best = Some((d.object.mass, h));
            }
        }
        best.map(|b| b.1)
    }

    /// The heaviest body's mass centre now (`alpha` `None`) or as drawn.
    fn center_drawn(&self, form_id: u32, alpha: Option<f32>) -> Option<[f32; 3]> {
        let h = self.heaviest(form_id)?;
        let b = self.w.bodies.get(h)?;
        let Some(a) = alpha else { return Some(arr3(b.center_of_mass() / self.k)) };
        let pose = self.drawn_pose(h, b, a);
        Some(arr3((pose.rotation * b.local_center_of_mass() + pose.translation) / self.k))
    }

    /// Whether limp bodies are watched over as they fall: knees opened, thrown bodies kept out of thin walls, joints
    /// fitted to the skeleton. With code mods, or with the setting for everyone ([`PhysWorld::set_limp_feel_of_all`]).
    pub fn careful_falls(&self) -> bool {
        self.mod_physics || self.limp_feel_of_all().is_some()
    }

    /// Where the ragdolls that need ground are, and will be a second on, game units: the
    /// player's, and any thrown or sliding fast. Physics keeps the cells there loaded, so a
    /// body thrown far from the player flies on and lands instead of stopping in the air at
    /// the edge of what is loaded.
    pub fn thrown_ragdoll_anchors(&self, player: u32) -> Vec<[f32; 3]> {
        const THROWN_SPEED: f32 = 500.0;
        // One cell: a body kicked absurdly fast does not load ground far away.
        const AHEAD_MOST: f32 = 4096.0;
        let mut out = Vec::new();
        for &id in self.ragdolls.keys() {
            let fast = || self.ragdoll_speed(id).is_some_and(|(speed, _)| speed > THROWN_SPEED);
            if id != player && (self.ragdoll_asleep(id) || !fast()) {
                continue;
            }
            let Some(body) = self.ragdoll_nodes(id).and_then(|n| n.into_iter().flatten().next()) else {
                continue;
            };
            let (at, speed) = (body.translation, body.linvel);
            let ahead = AHEAD_MOST / speed[0].hypot(speed[1]).max(AHEAD_MOST);
            out.push(at);
            out.push([at[0] + speed[0] * ahead, at[1] + speed[1] * ahead, at[2]]);
        }
        out
    }

    /// A sphere holding an actor's ragdoll, game units: its centre its heaviest body's (the
    /// trunk of a person), its radius out to the far side of every one of its colliders'
    /// bounds. What a blast reaches a corpse by, as it reaches a living actor by its hit
    /// volume (#2346) [design]. None for a placed object's ragdoll, or none at all.
    pub fn ragdoll_bounds(&self, form_id: u32) -> Option<([f32; 3], f32)> {
        let r = self.ragdolls.get(&form_id).filter(|r| !r.object)?;
        let center = *self.ragdoll_body_centers(form_id).first()?;
        let c = vec3(center) * self.k;
        let mut reach = 0.0f32;
        for (lo, hi) in r.bodies.iter().flatten().filter_map(|&b| self.body_extent(b)) {
            reach = reach.max(((lo + hi) * 0.5 - c).length() + ((hi - lo) * 0.5).length());
        }
        Some((center, reach / self.k))
    }

    /// The centres of an actor's ragdoll bodies (each the middle of its colliders' bounds),
    /// heaviest first by their stored masses (the trunk of a person first), game units: the
    /// points of a corpse a blast sees and measures to (#2346) [design]. The colliders'
    /// bounds, not the bodies' mass centres, which the engine works out only at its next step.
    /// Empty for a placed object's ragdoll, or none at all.
    pub fn ragdoll_body_centers(&self, form_id: u32) -> Vec<[f32; 3]> {
        let Some(r) = self.ragdolls.get(&form_id).filter(|r| !r.object) else { return Vec::new() };
        let mut out: Vec<(f32, [f32; 3])> = r
            .bodies
            .iter()
            .zip(&r.data.bodies)
            .filter_map(|(b, d)| self.body_extent((*b)?).map(|(lo, hi)| (d.object.mass, arr3((lo + hi) * 0.5 / self.k))))
            .collect();
        // Stable: equal masses keep the stored order.
        out.sort_by(|x, y| y.0.total_cmp(&x.0));
        out.into_iter().map(|(_, p)| p).collect()
    }

    /// The bounds of a body's colliders (engine units), if it has any.
    fn body_extent(&self, b: RigidBodyHandle) -> Option<(Vector, Vector)> {
        let body = self.w.bodies.get(b)?;
        body.colliders().iter().filter_map(|&h| self.w.colliders.get(h)).map(|co| co.compute_aabb()).map(|a| (a.mins, a.maxs)).reduce(|x, y| (x.0.min(y.0), x.1.max(y.1)))
    }

    /// Pull a limp body along: the momentum [`PhysWorld::push_ragdoll`] gives its body nearest to `point` for `dv`
    /// (game units per second), shared by all of them. One velocity for the whole turns nothing, however often it is
    /// repeated. Returns false without a ragdoll.
    pub fn tow_ragdoll(&mut self, id: u32, point: [f32; 3], dv: [f32; 3]) -> bool {
        let (at, delta) = (vec3(point) * self.k, vec3(dv) * self.k);
        if !at.is_finite() || !delta.is_finite() {
            return false;
        }
        self.rouse_ragdoll(id);
        self.unsettle_ragdoll(id);
        let Some(r) = self.ragdolls.get(&id) else { return false };
        let parts = r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)).filter(|b| b.is_dynamic());
        let total: f32 = parts.clone().map(|b| b.mass()).sum();
        let distance = |b: &RigidBody| (b.center_of_mass() - at).length_squared();
        let Some(nearest) = parts.min_by(|a, b| distance(a).total_cmp(&distance(b))) else { return false };
        if total <= 0.0 {
            return false;
        }
        let change = delta * (nearest.mass() / total);
        for &h in r.bodies.iter().flatten() {
            if let Some(b) = self.w.bodies.get_mut(h).filter(|b| b.is_dynamic()) {
                b.set_linvel(b.linvel() + change, true);
            }
        }
        true
    }

    /// Keep a limp body with the same body in another game, whose [`PhysWorld::limp_center`] is told to be `place`,
    /// going at `velocity` (game units, units a second): over `dt` seconds the whole of it takes on that velocity and
    /// one that closes the gap. Within [`FOLLOW_NEAR`] it is left to itself, one that lies still within twice that.
    /// Returns how far apart they were, `None` without a limp body.
    pub fn follow_ragdoll(&mut self, form_id: u32, place: [f32; 3], velocity: [f32; 3], dt: f32) -> Option<f32> {
        let gap = vec3(place) - vec3(self.limp_center(form_id)?);
        let (far, velocity) = (gap.length(), vec3(velocity));
        if !(far.is_finite() && velocity.is_finite() && dt.is_finite()) {
            return None;
        }
        let still = self.ragdoll_settling(form_id) || self.ragdolls.get(&form_id).is_some_and(|r| r.at_rest);
        if dt <= 0.0 || far <= if still { 2.0 * FOLLOW_NEAR } else { FOLLOW_NEAR } {
            return Some(far);
        }
        self.rouse_ragdoll(form_id);
        self.unsettle_ragdoll(form_id);
        let goes = self.w.bodies.get(self.heaviest(form_id)?)?.linvel();
        let wanted = velocity + (gap / FOLLOW_SECONDS).clamp_length_max(FOLLOW_PULL);
        let change = (wanted * self.k - goes) * (1.0 - (-dt / FOLLOW_EASE).exp());
        for &h in self.ragdolls.get(&form_id)?.bodies.iter().flatten() {
            if let Some(b) = self.w.bodies.get_mut(h).filter(|b| b.is_dynamic()) {
                b.set_linvel(b.linvel() + change, true);
            }
        }
        Some(far)
    }

    /// Put a limp body where [`PhysWorld::follow_ragdoll`] cannot bring it: its trunk just over `place`, in the pose
    /// it has, all of it going at `velocity`. False without one.
    pub fn place_ragdoll(&mut self, form_id: u32, place: [f32; 3], velocity: [f32; 3]) -> bool {
        let (place, velocity) = (vec3(place) + Vector::Z * PLACE_OVER, vec3(velocity));
        let Some(at) = self.limp_center(form_id).filter(|_| place.is_finite() && velocity.is_finite()) else { return false };
        self.rouse_ragdoll(form_id);
        self.unsettle_ragdoll(form_id);
        self.shift_ragdoll(form_id, (place - vec3(at)) * self.k);
        let Some(r) = self.ragdolls.get(&form_id) else { return false };
        for &h in r.bodies.iter().flatten() {
            if let Some(b) = self.w.bodies.get_mut(h).filter(|b| b.is_dynamic()) {
                b.set_linvel(velocity * self.k, true);
            }
        }
        true
    }

    /// Change the velocity of the ragdoll body nearest to `at` by `dv` (game units per
    /// second), as a hit there does: the body's own velocity changes by `dv` whatever its
    /// mass, and it is turned as a blow at `at` turns it, by at most [`MAX_PUSH_SPIN`] (a
    /// small body struck off centre would otherwise spin fast enough to pass through the
    /// ground). A settling ragdoll stops settling. Returns false without a ragdoll.
    pub fn push_ragdoll(&mut self, form_id: u32, at: [f32; 3], dv: [f32; 3]) -> bool {
        self.rouse_ragdoll(form_id);
        self.unsettle_ragdoll(form_id);
        let Some(r) = self.ragdolls.get(&form_id) else { return false };
        let k = self.k;
        let p = vec3(at) * k;
        let nearest = r
            .bodies
            .iter()
            .flatten()
            .filter_map(|&b| Some((b, (self.w.bodies.get(b)?.center_of_mass() - p).length_squared())))
            .min_by(|x, y| x.1.total_cmp(&y.1));
        let Some((b, _)) = nearest else { return false };
        let body = &mut self.w.bodies[b];
        let dv = vec3(dv) * k;
        // The arm of the blow, kept away from zero so that the spin stays bounded.
        let r = p - body.center_of_mass();
        let spin = r.cross(dv) / r.length_squared().max((PUSH_ARM * k).powi(2));
        let spin = spin.clamp_length_max(MAX_PUSH_SPIN);
        body.set_linvel(body.linvel() + dv, true);
        body.set_angvel(body.angvel() + spin, true);
        self.scatter_limbs(form_id);
        true
    }

    /// Throw actor `form_id`'s ragdoll as it falls: `velocity` (game units a second) goes on top of what every body
    /// has, as if it had started with it ([`RagdollStart::velocity`]). False without one that moves.
    pub fn throw_ragdoll(&mut self, form_id: u32, velocity: [f32; 3]) -> bool {
        let v = vec3(velocity) * self.k;
        let Some(r) = self.ragdolls.get(&form_id).filter(|r| !r.at_rest && v.is_finite()) else { return false };
        let mut any = false;
        for &h in r.bodies.iter().flatten() {
            let Some(body) = self.w.bodies.get_mut(h).filter(|b| b.is_dynamic()) else { continue };
            body.set_linvel(body.linvel() + v, true);
            any = true;
        }
        if any {
            self.scatter_limbs(form_id);
        }
        any
    }

    /// Give every dynamic body of actor `form_id`'s ragdoll the rigid-body velocity field
    /// `linvel + angvel × (body_com - pivot)` (game units per second, radians per second,
    /// pivot in game units) and angular velocity `angvel`. Used when launching a ragdoll
    /// from a moving, turning frame so linear and angular momentum carry without clamping.
    pub fn set_ragdoll_rigid_velocity(&mut self, form_id: u32, pivot: [f32; 3], linvel: [f32; 3], angvel: [f32; 3]) -> bool {
        let Some(r) = self.ragdolls.get(&form_id).filter(|r| !r.at_rest) else { return false };
        let k = self.k;
        let v0 = vec3(linvel) * k;
        let w = vec3(angvel);
        let p0 = vec3(pivot) * k;
        if !(v0.is_finite() && w.is_finite() && p0.is_finite()) {
            return false;
        }
        let heaviest = r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h).map(|b| b.mass())).fold(0.0, f32::max);
        let speed = v0.length();
        let mut any = false;
        // A shin swings with its thigh and a forearm with its upper arm, foot and hand too: swung apart, the spin drove
        // knees and elbows straight against their stops.
        let swings_with = |mut i: usize| {
            for _ in 0..r.data.bodies.len() {
                let below = r.data.bodies.get(i).and_then(|b| b.object.node.as_deref()).is_some_and(|n| ["Calf", "Foot", "Forearm", "Hand"].iter().any(|p| n.ends_with(p)));
                let Some(above) = r.data.joints.iter().find(|j| below && j.a == i).map(|j| j.b) else { break };
                i = above;
            }
            i
        };
        let held: Vec<Option<(f32, Vector)>> = r.bodies.iter().map(|h| h.and_then(|h| self.w.bodies.get(h)).map(|b| (b.mass(), b.center_of_mass()))).collect();
        for (i, h) in r.bodies.iter().enumerate() {
            let Some(body) = h.and_then(|h| self.w.bodies.get_mut(h)) else { continue };
            if !body.is_dynamic() {
                continue;
            }
            // A bone far from the pivot is a pose left behind, not a long lever.
            let r_arm = (body.center_of_mass() - p0).clamp_length_max(RIGID_ARM_MAX * k);
            // Head and limbs swing on their joints: launched exactly alike, a thrown
            // rider holds the riding pose all the way down. The trunk goes as thrown.
            let root = swings_with(i);
            let (mass, about) = held.get(root).copied().flatten().unwrap_or((body.mass(), body.center_of_mass()));
            let swing = if mass < 0.5 * heaviest { vec3(flail(root, speed)) } else { Vector::ZERO };
            body.set_linvel(v0 + w.cross(r_arm) + swing.cross(body.center_of_mass() - about), true);
            body.set_angvel(w + swing, true);
            any = true;
        }
        if let Some(r) = self.ragdolls.get_mut(&form_id).filter(|_| any) {
            r.brace.get_or_insert_with(Brace::default);
        }
        any
    }

    /// A pushed or blown off player [design]: given only a speed, the body flew upright as a statue until its feet caught.
    /// It turns over the way it is pushed, and braces ([`PhysWorld::brace_limbs`]).
    pub fn tumble_ragdoll(&mut self, form_id: u32, velocity: [f32; 3]) -> bool {
        let Some(r) = self.ragdolls.get(&form_id) else { return false };
        let (mut at, mut mass) = (Vector::ZERO, 0.0);
        for b in r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)) {
            at += b.center_of_mass() * b.mass();
            mass += b.mass();
        }
        let v = vec3(velocity);
        if !(mass > 0.0 && v.length() > TUMBLE_FROM) {
            return false;
        }
        let over = Vector::Z.cross(v).normalize_or_zero() * ((v.x.hypot(v.y) / TUMBLE_FROM - 1.0).clamp(0.0, 1.0) * TUMBLE_SPIN);
        let pivot = at / (mass * self.k);
        self.set_ragdoll_rigid_velocity(form_id, [pivot.x, pivot.y, pivot.z], velocity, [over.x, over.y, over.z])
    }

    /// World pose of collider `c`, computed from its parent rigid body so newly posed
    /// bodies are seen immediately even before a broad-phase refresh.
    fn collider_world_pose(&self, c: ColliderHandle) -> Option<Pose> {
        let co = self.w.colliders.get(c)?;
        if let (Some(parent), Some(rel)) = (co.parent(), co.position_wrt_parent()) {
            if let Some(body) = self.w.bodies.get(parent) {
                return Some(*body.position() * *rel);
            }
        }
        Some(*co.position())
    }

    /// Minimum signed surface separation in metres between any collider of actor
    /// `ragdoll_id`'s ragdoll and any collider of reference `ref_id` (negative =
    /// overlapping). Returns `None` if either is absent or has no colliders.
    pub fn ragdoll_ref_min_gap(&self, ragdoll_id: u32, ref_id: u32) -> Option<f32> {
        let rag = self.ragdolls.get(&ragdoll_id)?;
        let ref_bodies = self.refs.get(&ref_id)?;
        let mut min_gap = f32::INFINITY;
        for &rb in rag.bodies.iter().flatten() {
            let Some(rbody) = self.w.bodies.get(rb) else { continue };
            for &rc in rbody.colliders() {
                let Some(rco) = self.w.colliders.get(rc) else { continue };
                let Some(rpose) = self.collider_world_pose(rc) else { continue };
                for &fb in ref_bodies {
                    let Some(fbody) = self.w.bodies.get(fb) else { continue };
                    for &fc in fbody.colliders() {
                        let Some(fco) = self.w.colliders.get(fc) else { continue };
                        let Some(fpose) = self.collider_world_pose(fc) else { continue };
                        if let Some(gap) = signed_gap_m(&fpose, fco.shape(), &rpose, rco.shape()) {
                            min_gap = min_gap.min(gap);
                        }
                    }
                }
            }
        }
        min_gap.is_finite().then_some(min_gap)
    }

    /// Push actor `ragdoll_id`'s ragdoll clear of reference or vehicle `ref_id`'s collision shapes
    /// along `dir` (game space; defaults to `+Z` if zero/non-finite) until every body has
    /// at least `margin_m` metres of surface clearance. Shifts all bodies rigidly so
    /// joints remain intact. Returns the game-space displacement applied, or `None` if
    /// already clear or either entity is absent.
    pub fn push_ragdoll_out_of_ref(
        &mut self,
        ragdoll_id: u32,
        ref_id: u32,
        dir: [f32; 3],
        margin_m: f32,
    ) -> Option<[f32; 3]> {
        let unit_dir = vec3(dir).try_normalize().unwrap_or(Vector::Z);
        let margin = if margin_m.is_finite() { margin_m.max(0.0) } else { 0.0 };
        let total_shift_m = {
            let rag = self.ragdolls.get(&ragdoll_id)?;
            let vehicle = self.vehicles.get(&ref_id).map(|v| v.body);
            let ref_bodies = match &vehicle {
                Some(body) => std::slice::from_ref(body),
                None => self.refs.get(&ref_id)?.as_slice(),
            };
            let mut total = 0.0_f32;
            for _ in 0..8 {
                let mut step = 0.0_f32;
                for &rb in rag.bodies.iter().flatten() {
                    let Some(rbody) = self.w.bodies.get(rb) else { continue };
                    for &rc in rbody.colliders() {
                        let Some(rco) = self.w.colliders.get(rc) else { continue };
                        let Some(base_pose) = self.collider_world_pose(rc) else { continue };
                        let rpose = Pose::from_parts(
                            base_pose.translation + unit_dir * total,
                            base_pose.rotation,
                        );
                        for &fb in ref_bodies {
                            let Some(fbody) = self.w.bodies.get(fb) else { continue };
                            for &fc in fbody.colliders() {
                                let Some(fco) = self.w.colliders.get(fc) else { continue };
                                let Some(fpose) = self.collider_world_pose(fc) else { continue };
                                let need = exit_distance_along_dir_m(
                                    &fpose,
                                    fco.shape(),
                                    &rpose,
                                    rco.shape(),
                                    unit_dir,
                                    margin,
                                );
                                step = step.max(need);
                            }
                        }
                    }
                }
                if step <= 1e-5 {
                    break;
                }
                total += step;
            }
            total
        };
        if total_shift_m <= 0.0 {
            return None;
        }
        let shift_m = unit_dir * total_shift_m;
        self.shift_ragdoll(ragdoll_id, shift_m);
        Some(arr3(shift_m / self.k))
    }

    /// Put a whole ragdoll `shift` metres from where it is, in the pose it has.
    fn shift_ragdoll(&mut self, form_id: u32, shift: Vector) {
        let Some(r) = self.ragdolls.get(&form_id) else { return };
        let bodies: Vec<RigidBodyHandle> = r.bodies.iter().flatten().copied().collect();
        for rb in bodies {
            let Some(body) = self.w.bodies.get_mut(rb) else { continue };
            let mut p = *body.position();
            p.translation += shift;
            body.set_position(p, true);
            for &c in body.colliders() {
                if let Some(co) = self.w.colliders.get_mut(c) {
                    if let Some(rel) = co.position_wrt_parent().copied() {
                        co.set_position(p * rel);
                    }
                }
            }
            self.body_placed(rb);
        }
    }

    /// Sweep a compound of oriented boxes `(world_iso, half_extents)` (game units) along
    /// `motion` (game units) against every actor ragdoll in the world. Allows motion away
    /// from an initial contact; returns the earliest blocking `(actor_form_id, SweepHit)`.
    pub fn sweep_boxes_against_ragdolls(
        &self,
        boxes: &[(Iso, [f32; 3])],
        motion: [f32; 3],
    ) -> Option<(u32, SweepHit)> {
        if boxes.is_empty() || self.ragdolls.is_empty() {
            return None;
        }
        let k = self.k;
        let vel = vec3(motion) * k;
        if !vel.is_finite() || vel.length_squared() <= 1e-12 {
            return None;
        }
        let opts = query::ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: 0.0,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        let dispatcher = query::DefaultQueryDispatcher;
        let mut best: Option<(u32, SweepHit)> = None;
        for (iso, half) in boxes {
            if !half.iter().all(|v| v.is_finite() && *v > 0.0) {
                continue;
            }
            let Ok(bpose) = convert::pose(iso, k) else { continue };
            let cuboid = SharedShape::cuboid(half[0] * k, half[1] * k, half[2] * k);
            for (&actor_id, rag) in &self.ragdolls {
                if rag.object {
                    continue;
                }
                for &rb in rag.bodies.iter().flatten() {
                    let Some(rbody) = self.w.bodies.get(rb) else { continue };
                    for &rc in rbody.colliders() {
                        let Some(rco) = self.w.colliders.get(rc) else { continue };
                        let Some(rpose) = self.collider_world_pose(rc) else { continue };
                        let Some(owner) = Owner::decode(rco.user_data) else { continue };
                        let rel_pose = rpose.inv_mul(&bpose);
                        let rel_vel = rpose.rotation.inverse() * vel;
                        let Ok(Some(hit)) = query::QueryDispatcher::cast_shapes(
                            &dispatcher,
                            &rel_pose,
                            rel_vel,
                            rco.shape(),
                            cuboid.as_ref(),
                            opts,
                        ) else {
                            continue;
                        };
                        let hit = hit.transform1_by(&rpose);
                        if hit.time_of_impact <= 1e-4 && hit.normal1.dot(vel) >= 0.0 {
                            continue;
                        }
                        if best.is_none_or(|(_, b)| hit.time_of_impact < b.fraction) {
                            best = Some((
                                actor_id,
                                SweepHit {
                                    owner,
                                    fraction: hit.time_of_impact,
                                    point: arr3(hit.witness1 / k),
                                    normal: arr3(hit.normal1),
                                },
                            ));
                        }
                    }
                }
            }
        }
        best
    }

    /// Whether moving/rotating a compound of boxes from `before` to `after` (game units)
    /// enters or penetrates deeper into any actor ragdoll collider. Returns the deepest
    /// `(actor_form_id, normal_out_of_ragdoll, extra_depth_game_units)`.
    pub fn boxes_deeper_into_ragdolls(
        &self,
        before: &[(Iso, [f32; 3])],
        after: &[(Iso, [f32; 3])],
    ) -> Option<(u32, [f32; 3], f32)> {
        if before.len() != after.len() || before.is_empty() || self.ragdolls.is_empty() {
            return None;
        }
        let k = self.k;
        let mut worst: Option<(u32, [f32; 3], f32)> = None;
        for ((b_iso, half), (a_iso, _)) in before.iter().zip(after) {
            if !half.iter().all(|v| v.is_finite() && *v > 0.0) {
                continue;
            }
            let (Ok(bpose), Ok(apose)) = (convert::pose(b_iso, k), convert::pose(a_iso, k)) else {
                continue;
            };
            let cuboid = SharedShape::cuboid(half[0] * k, half[1] * k, half[2] * k);
            for (&actor_id, rag) in &self.ragdolls {
                if rag.object {
                    continue;
                }
                for &rb in rag.bodies.iter().flatten() {
                    let Some(rbody) = self.w.bodies.get(rb) else { continue };
                    for &rc in rbody.colliders() {
                        let Some(rco) = self.w.colliders.get(rc) else { continue };
                        let Some(rpose) = self.collider_world_pose(rc) else { continue };
                        let Some(ct_after) =
                            query::contact(&rpose, rco.shape(), &apose, cuboid.as_ref(), 0.0)
                                .ok()
                                .flatten()
                        else {
                            continue;
                        };
                        let before_depth =
                            query::contact(&rpose, rco.shape(), &bpose, cuboid.as_ref(), 0.0)
                                .ok()
                                .flatten()
                                .map_or(0.0, |c| c.dist.min(0.0));
                        let extra_m = before_depth - ct_after.dist;
                        if extra_m > 1e-4 {
                            let extra_u = extra_m / k;
                            if worst.is_none_or(|(_, _, d)| extra_u > d) {
                                worst = Some((actor_id, arr3(ct_after.normal1), extra_u));
                            }
                        }
                    }
                }
            }
        }
        worst
    }

    /// Slow every body of actor `form_id`'s ragdoll moving faster than `max` game units a
    /// second down to `max`, and its spin to `max_spin` radians a second. Returns how many
    /// bodies were slowed (0 without a ragdoll, or one held at rest).
    pub fn cap_ragdoll_speed(&mut self, form_id: u32, max: f32, max_spin: f32) -> usize {
        let Some(r) = self.ragdolls.get(&form_id).filter(|r| !r.at_rest) else { return 0 };
        let max = max * self.k;
        let mut slowed = 0;
        for &h in r.bodies.iter().flatten() {
            let Some(body) = self.w.bodies.get_mut(h) else { continue };
            let (v, w) = (body.linvel(), body.angvel());
            // A body slowed before is at the limit, give or take a rounding.
            if v.length() > max * 1.0001 || w.length() > max_spin * 1.0001 {
                body.set_linvel(v.clamp_length_max(max), true);
                body.set_angvel(w.clamp_length_max(max_spin), true);
                slowed += 1;
            }
        }
        slowed
    }

    /// The thrown ragdolls and how fast their fastest bodies go, along and upward, before a
    /// step (solver units).
    pub(crate) fn thrown_speeds(&self) -> Vec<(u32, f32, f32)> {
        let from = KICK_FROM * self.k;
        self.ragdolls
            .iter()
            .filter(|(_, r)| !r.object && !r.living && !r.at_rest)
            .filter_map(|(&id, r)| {
                let bodies = r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h));
                let (speed, up) = bodies.fold((0.0f32, 0.0f32), |most, b| {
                    (most.0.max(b.linvel().length()), most.1.max(b.linvel().z))
                });
                (speed > from).then_some((id, speed, up))
            })
            .collect()
    }

    /// Take back what a step added to the ragdolls of `before`: digging a body out of the
    /// ground it met, the solver can send it on many times faster than it came down.
    pub(crate) fn calm_kicks(&mut self, before: &[(u32, f32, f32)]) {
        let slack = KICK_SLACK * self.k;
        for &(id, speed, up) in before {
            let Some(r) = self.ragdolls.get(&id) else { continue };
            let (most, most_up) = (speed + slack, up.max(KICK_BOUNCE * speed) + slack);
            for &h in r.bodies.iter().flatten() {
                let Some(body) = self.w.bodies.get_mut(h) else { continue };
                let v = body.linvel();
                let mut held = v.clamp_length_max(most);
                held.z = held.z.min(most_up);
                if held != v {
                    body.set_linvel(held, false);
                }
            }
        }
    }

    /// Where the bodies of the thrown ragdolls in `thrown` are before a step (solver units).
    pub(crate) fn thrown_places(&self, thrown: &[(u32, f32, f32)]) -> Vec<(u32, RigidBodyHandle, Vector)> {
        let mut places = Vec::new();
        for &(id, ..) in thrown {
            let Some(r) = self.ragdolls.get(&id) else { continue };
            for &h in r.bodies.iter().flatten() {
                if let Some(body) = self.w.bodies.get(h) {
                    places.push((id, h, body.center_of_mass()));
                }
            }
        }
        places
    }

    /// Put back any body a step took through ground or a thin wall. Rapier stops a fast body
    /// short of what it would hit, but not one already touching it as the step starts: a foot
    /// on the ground or a hand on a fence goes on through. One ray a moving body.
    pub(crate) fn stop_crossings(&mut self, places: &[(u32, RigidBodyHandle, Vector)]) {
        let (least, short) = (CROSS_FROM * self.k, CROSS_SHORT * self.k);
        for &(id, h, from) in places {
            let Some(to) = self.w.bodies.get(h).map(|b| b.center_of_mass()) else { continue };
            let length = (to - from).length();
            if length.is_nan() || length <= least {
                continue;
            }
            let dir = (to - from) / length;
            let passes = &self.passes_ragdoll;
            let solid = |_: ColliderHandle, c: &Collider| {
                let owner = Owner::decode(c.user_data);
                // The ground stops what goes down into it, not what comes back up out of it.
                meets(passes, id, owner) && !(dir.z > 0.0 && matches!(owner, Some(Owner::Terrain { .. })))
            };
            let filter = QueryFilter::only_fixed().exclude_sensors().groups(InteractionGroups::all()).predicate(&solid);
            let hit = self.w.query_pipeline_with_filter(filter).cast_ray_and_get_normal(&Ray::new(from, dir), length, true);
            // At no distance the body started inside the thing: nothing was crossed.
            let Some((_, hit)) = hit.filter(|(_, hit)| hit.time_of_impact > 0.0) else { continue };
            let normal = if hit.normal.dot(dir) > 0.0 { -hit.normal } else { hit.normal };
            let stop = from + dir * (hit.time_of_impact - short).max(0.0);
            let Some(body) = self.w.bodies.get_mut(h) else { continue };
            body.set_translation(body.translation() + (stop - to), true);
            let v = body.linvel();
            body.set_linvel(v - normal * v.dot(normal).min(0.0), true);
        }
    }

    /// Car cabins the ragdoll of `actor` goes over (see [`RoofBox`]); an empty list clears them.
    pub fn set_ragdoll_roofs(&mut self, actor: u32, roofs: Vec<RoofBox>) {
        self.roofs = (actor, roofs);
    }

    /// Lift a ragdoll that is thrown into a cabin, or lies on top of one, to its roof: all its bodies together, so
    /// that no joint is strained. One beside a car with a limb reaching in is left alone.
    pub(crate) fn lift_over_roofs(&mut self) {
        let (actor, roofs) = &self.roofs;
        let (k, dt) = (self.k, self.w.integration_parameters.dt);
        let Some(r) = self.ragdolls.get(actor).filter(|r| !r.at_rest && !roofs.is_empty() && dt > 0.0) else { return };
        let bodies: Vec<([f32; 3], [f32; 3])> = r
            .bodies
            .iter()
            .flatten()
            .filter_map(|&h| self.w.bodies.get(h))
            .map(|b| (arr3(b.center_of_mass() / k), arr3(b.linvel() / k)))
            .collect();
        let count = bodies.len().max(1) as f32;
        let middle = [0, 1, 2].map(|i| bodies.iter().map(|b| b.0[i]).sum::<f32>() / count);
        let thrown = bodies.iter().any(|(_, v)| v[0].hypot(v[1]) > ROOF_THROWN_SPEED);
        let mut lift = 0.0f32;
        for roof in roofs.iter().filter(|roof| thrown || roof.over(middle, 0.0)) {
            for (p, v) in &bodies {
                let next = [0, 1, 2].map(|i| p[i] + v[i] * dt);
                lift = lift.max(roof.lift(*p)).max(roof.lift(next));
            }
        }
        if lift <= 0.0 {
            return;
        }
        let up = Vector::new(0.0, 0.0, lift.min(ROOF_LIFT_SPEED * dt) * k);
        for &h in r.bodies.iter().flatten() {
            let Some(b) = self.w.bodies.get_mut(h) else { continue };
            b.set_translation(b.translation() + up, true);
            let v = b.linvel();
            if v.z < 0.0 {
                b.set_linvel(Vector::new(v.x, v.y, 0.0), true);
            }
        }
    }

    /// The pull a ragdoll's knee lacks [design]. A rider landed face down with the shins folded past upright, where
    /// gravity holds them against the knee's stop, and there they stayed: a shin folded over a thigh that rests on
    /// something is pushed open until it falls back. The skeleton's limits are kept, and a knee in the air is left alone.
    pub(crate) fn open_knees(&mut self) {
        let (k, dt, gravity) = (self.k, self.w.integration_parameters.dt, self.w.gravity);
        if dt <= 0.0 {
            return;
        }
        let mut pushes = Vec::new();
        for (&id, r) in self.ragdolls.iter().filter(|(_, r)| !r.object && !r.living && !r.at_rest) {
            let named = |i: usize, part: &str| r.data.bodies.get(i).and_then(|b| b.object.node.as_deref()).is_some_and(|n| n.ends_with(part));
            let body = |i: usize| r.bodies.get(i).copied().flatten().and_then(|h| self.w.bodies.get(h).map(|b| (h, b)));
            for (ji, j) in r.data.joints.iter().enumerate() {
                let calf_is_a = named(j.a, "Calf") && named(j.b, "Thigh");
                if r.cut.contains(&ji) || !(calf_is_a || (named(j.b, "Calf") && named(j.a, "Thigh"))) {
                    continue;
                }
                let (Some((ha, a)), Some((hb, b))) = (body(j.a), body(j.b)) else { continue };
                let Some((bind_a, bind_b)) = r.data.bodies.get(j.a).zip(r.data.bodies.get(j.b)) else { continue };
                let Some((bend, bends)) = hinge_bend(j, (&bind_a.rest(), &bind_b.rest()), a.position().rotation, b.position().rotation) else { continue };
                let (calf_h, calf, pivot, calf_i) = if calf_is_a { (ha, a, j.pivot_a, j.a) } else { (hb, b, j.pivot_b, j.b) };
                let (thigh_h, thigh) = if calf_is_a { (hb, b) } else { (ha, a) };
                if bend <= KNEE_OPEN_FROM || (calf.is_sleeping() && thigh.is_sleeping()) {
                    continue;
                }
                let own = |c: ColliderHandle| self.w.colliders.get(c).and_then(|c| c.parent()).and_then(|p| self.ragdoll_of.get(&p)).is_some_and(|o| o.0 == id);
                let rests = |body: &RigidBody| body.colliders().iter().any(|&c| self.w.contact_pairs_with(c).any(|p| p.has_any_active_contact() && !own(if p.collider1 == c { p.collider2 } else { p.collider1 })));
                // The shin and what hangs from it: its weight's turn about the knee.
                let mut mass = calf.mass();
                let mut moment = calf.center_of_mass() * calf.mass();
                for below in r.data.joints.iter().enumerate().filter(|&(other, _)| other != ji && !r.cut.contains(&other)).map(|(_, o)| o) {
                    let next = if below.a == calf_i { below.b } else if below.b == calf_i { below.a } else { continue };
                    let Some((_, foot)) = body(next) else { continue };
                    mass += foot.mass();
                    moment += foot.center_of_mass() * foot.mass();
                }
                if !(mass > 0.0 && mass.is_finite()) {
                    continue;
                }
                let knee = calf.position().rotation * (vec3(pivot) * (r.scale.max(1e-3) * k)) + calf.position().translation;
                let lever = moment / mass - knee;
                // The way the calf turns to fold further.
                let folding = if calf_is_a { bends } else { -bends };
                // On its side a leg's knee turns about the upright, where its weight neither folds nor opens it.
                if folding.dot(gravity.normalize_or_zero()).abs() > 0.7 {
                    continue;
                }
                let pull = lever.cross(gravity * mass).dot(folding);
                let full = mass * gravity.length() * lever.length();
                // It lies: on the thigh, or on the calf by the knee with gravity still folding it. And gravity does not
                // open it well enough by itself.
                if !(rests(thigh) || (pull > 0.0 && rests(calf))) || pull <= -0.25 * full {
                    continue;
                }
                let ramp = ((bend - KNEE_OPEN_FROM) / (KNEE_OPEN_FULL - KNEE_OPEN_FROM)).clamp(0.0, 1.0);
                let rate = (calf.angvel() - thigh.angvel()).dot(folding);
                let open = (ramp * (1.5 * pull.max(0.0) + 0.3 * full) + 0.1 * full * rate).max(0.0);
                pushes.push((calf_h, thigh_h, folding * (open * dt)));
            }
        }
        for (calf, thigh, turn) in pushes {
            if let Some(b) = self.w.bodies.get_mut(calf) {
                b.apply_torque_impulse(-turn, false);
            }
            if let Some(b) = self.w.bodies.get_mut(thigh) {
                b.apply_torque_impulse(turn, false);
            }
        }
    }

    /// A rider thrown through the air is not a rag [design]: while nothing touches them their muscles pull softly
    /// toward a bent, uneven pose ([`BRACE_POSE`]), slowly working, and let go as they come down. Every pull is a pair,
    /// on a limb and on what it hangs from, so their flight is not changed and tucking speeds their turning.
    pub(crate) fn brace_limbs(&mut self) {
        let (k, dt) = (self.k, self.w.integration_parameters.dt);
        if dt <= 0.0 {
            return;
        }
        let mut pushes = Vec::new();
        for (&id, r) in self.ragdolls.iter_mut() {
            let Some(mut brace) = r.brace.filter(|b| !b.done) else { continue };
            if r.object || r.living || r.at_rest {
                continue;
            }
            let own = |c: ColliderHandle| self.w.colliders.get(c).and_then(|c| c.parent()).and_then(|p| self.ragdoll_of.get(&p)).is_some_and(|o| o.0 == id);
            let touching = r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)).any(|body| {
                body.colliders().iter().any(|&c| self.w.contact_pairs_with(c).any(|p| p.has_any_active_contact() && !own(if p.collider1 == c { p.collider2 } else { p.collider1 })))
            });
            brace.age += dt;
            if brace.landed.is_none() {
                if touching {
                    brace.landed = brace.flew.then_some(brace.age);
                    brace.free = 0.0;
                } else {
                    brace.free += dt;
                    brace.flew |= brace.free >= BRACE_FLIGHT;
                }
            }
            let fade = brace.landed.map_or(1.0, |at| 1.0 - (brace.age - at) / BRACE_OUT);
            brace.done = fade <= 0.0 || (!brace.flew && brace.age > BRACE_GIVE_UP);
            r.brace = Some(brace);
            if brace.done {
                continue;
            }
            let share = fade * (brace.age / BRACE_IN).min(1.0);
            let s = r.scale.max(1e-3) * k;
            let bone = |i: usize| r.data.bodies.get(i).and_then(|b| b.object.node.as_deref()).unwrap_or_default();
            let body = |i: usize| r.bodies.get(i).copied().flatten().and_then(|h| self.w.bodies.get(h).map(|b| (h, b)));
            // The whole body's turning (its heaviest part's) and middle: what flings limbs straight in a fast flip.
            let parts: Vec<(f32, Vector, Vector)> = r.bodies.iter().flatten().filter_map(|&h| self.w.bodies.get(h)).map(|b| (b.mass(), b.center_of_mass(), b.angvel())).collect();
            // Not once they come down: the blow's own spin would kick the limbs out.
            let whole = parts.iter().max_by(|a, b| a.0.total_cmp(&b.0)).filter(|_| brace.landed.is_none()).map_or(Vector::ZERO, |p| p.2).clamp_length_max(BRACE_SPIN_MAX);
            let total: f32 = parts.iter().map(|p| p.0).sum();
            let middle = parts.iter().fold(Vector::ZERO, |sum, p| sum + p.1 * p.0) / total.max(1e-6);
            let axes = person_axes(&r.data, s);
            for (ji, j) in r.data.joints.iter().enumerate() {
                if r.cut.contains(&ji) {
                    continue;
                }
                let Some((n, &(_, angle, out))) = BRACE_POSE.iter().enumerate().find(|(_, p)| bone(j.a).ends_with(p.0)) else { continue };
                let (Some((ha, a)), Some((hb, b))) = (body(j.a), body(j.b)) else { continue };
                let anchor = a.position().rotation * (vec3(j.pivot_a) * s) + a.position().translation;
                // Never quite still.
                let angle = angle + 0.15 * (brace.age * 3.5 + n as f32 * 2.1).sin();
                // How far to turn, and the turning already going on about those ways (a limb's twist is left alone).
                let spin = a.angvel() - b.angvel();
                let (turn, spin, along) = if let Some(bind) = r.data.bodies.get(j.a).zip(r.data.bodies.get(j.b)).and_then(|(x, y)| hinge_bend(j, (&x.rest(), &y.rest()), a.position().rotation, b.position().rotation)) {
                    (bind.1 * (angle - bind.0), bind.1 * spin.dot(bind.1), Some(bind.1))
                } else {
                    let limb = (a.center_of_mass() - anchor).normalize_or_zero();
                    let Some(turn) = axes.and_then(|axes| swing_turn(&r.data, j, s, axes, limb, (a.position().rotation, b.position().rotation), (angle, out))) else { continue };
                    (turn, spin - limb * spin.dot(limb), None)
                };
                // The limb and all that hangs from it, about the joint, against what it hangs from.
                let mut limb = vec![j.a];
                let mut at = 0;
                while let Some(&from) = limb.get(at) {
                    for (other, o) in r.data.joints.iter().enumerate() {
                        if other != ji && !r.cut.contains(&other) && o.b == from && !limb.contains(&o.a) {
                            limb.push(o.a);
                        }
                    }
                    at += 1;
                }
                let moving: f32 = limb.iter().filter_map(|&i| body(i)).map(|(_, x)| x.mass() * (x.center_of_mass() - anchor).length_squared()).sum();
                let held = b.mass() * 0.03;
                if !(moving > 0.0 && held > 0.0 && (moving + held).is_finite()) {
                    continue;
                }
                let inertia = moving * held / (moving + held);
                // What the body's turning flings the limb with, about the joint; the muscles hold against it.
                let flung = limb.iter().filter_map(|&i| body(i)).fold(Vector::ZERO, |sum, (_, x)| {
                    let out = -whole.cross(whole.cross(x.center_of_mass() - middle)) * x.mass();
                    sum + (x.center_of_mass() - anchor).cross(out)
                });
                let flung = match along {
                    Some(axis) => axis * flung.dot(axis),
                    None => {
                        let line = (a.center_of_mass() - anchor).normalize_or_zero();
                        flung - line * flung.dot(line)
                    }
                };
                let pull = ((turn * (BRACE_RATE * BRACE_RATE) - spin * (2.0 * BRACE_RATE)) * inertia - flung) * share;
                if pull.is_finite() {
                    pushes.push((ha, hb, pull * dt));
                }
            }
        }
        for (limb, from, turn) in pushes {
            if let Some(b) = self.w.bodies.get_mut(limb) {
                b.apply_torque_impulse(turn, true);
            }
            if let Some(b) = self.w.bodies.get_mut(from) {
                b.apply_torque_impulse(-turn, true);
            }
        }
    }

    /// Step with the ragdolls' contact filter.
    pub(crate) fn step_world(&mut self) {
        let cars_meet = self.mark_cars_that_may_meet();
        if !cars_meet && self.ragdolls.is_empty() && self.gore.is_empty() && self.pass_through.is_empty() {
            self.w.step();
        } else {
            let hooks = RagdollHooks {
                ragdolls: &self.ragdolls,
                of_body: &self.ragdoll_of,
                passes: &self.passes_ragdoll,
                through: &self.pass_through,
                meeting: crate::vehicles::Meeting { vehicles: &self.vehicles, k: self.k },
            };
            self.w.step_with_events(&hooks, &());
        }
    }

    /// Update user changes, islands, broad phase and narrow phase without advancing time,
    /// using the ragdolls' contact filter.
    ///
    /// A zero-length `PhysicsPipeline::step` registers newly inserted bodies and user
    /// changes with `islands` before narrow-phase contact transitions run — unlike
    /// `CollisionPipeline::step`, which omits island registration and both trips rapier
    /// 0.36.1's `active_island_id != u32::MAX` assertion (`island_manager/manager.rs:141`)
    /// when new bodies overlap after prior stepping and leaves touching pairs unlinked in
    /// the persistent islands.
    ///
    /// Because rapier 0.36.1's `dt <= 0.0` early return skips joining a deferred BVH
    /// optimization pass (`BroadPhaseBvh::take_deferred_optimize` temporarily replaces the
    /// tree with an empty `Bvh`), run one no-op zero-dt pass whenever that happened so
    /// queries see the completed tree immediately.
    pub(crate) fn detect(&mut self) {
        let saved_dt = self.w.integration_parameters.dt;
        self.w.integration_parameters.dt = 0.0;
        self.step_world();
        if self.w.query_pipeline_with_filter(QueryFilter::default()).bvh.is_empty() && !self.w.colliders.is_empty() {
            // `step_world()` clears `self.w.quarantine()` at the start of `step_inner`,
            // so flush any quarantine produced by the first zero-dt pass before running
            // the second pass that joins the deferred BVH optimization tree.
            if !self.w.quarantine().is_empty() {
                self.handle_quarantine();
            }
            self.step_world();
        }
        self.w.integration_parameters.dt = saved_dt;
    }
}

#[cfg(test)]
mod query_refresh_lifecycle_tests {
    use super::*;
    use fnv_collide::{CollisionObject, Motion, Shape};

    fn one_body() -> (PhysWorld, RigidBodyHandle) {
        let mut world=PhysWorld::new(crate::PhysParams {gravity:0.,..Default::default()});
        let pose=crate::RefPose {form_id:99,position:[0.,0.,100.],rotation:[1.,0.,0.,0.,1.,0.,0.,0.,1.],scale:1.};
        let shape=CollisionObject {node:None,node_block:0,node_transform:Iso::IDENTITY,body_transform:Iso::IDENTITY,motion:Motion::Dynamic,
            layer:1,mass:10.,friction:0.5,restitution:0.,shape:Shape::Box {half_extents:[10.;3]}.into(),shell:0.,material:None,wind:false};
        world.add_ref(&pose,&[shape]);world.step();
        let handle=world.refs[&99][0];(world,handle)
    }

    #[test]
    fn a_thrown_riders_limbs_swing_each_their_own_way() {
        let size = |v: [f32; 3]| v[0].hypot(v[1]).hypot(v[2]);
        assert_eq!(size(flail(3, 0.0)), 0.0);
        assert!((size(flail(3, 4.0)) - 2.0).abs() < 1e-3);
        assert!((size(flail(3, 40.0)) - FLAIL_MAX).abs() < 1e-3);
        for i in 0..18 {
            let (a, b) = (flail(i, 20.0), flail(i + 1, 20.0));
            assert!(size([a[0] - b[0], a[1] - b[1], a[2] - b[2]]) > 1.0, "parts {i} and the next swing alike");
        }
    }

    #[test]
    fn zero_dt_refresh_keeps_persistent_dt_pose_velocity_and_pending_user_force() {
        let (mut world,handle)=one_body();
        world.w.bodies[handle].add_force(rapier3d::math::Vector::new(3.,4.,5.),true);
        let force=world.w.bodies[handle].user_force();let torque=world.w.bodies[handle].user_torque();
        let body=world.ref_bodies(99)[0];let steps=world.steps();
        let dt=world.w.integration_parameters.dt.to_bits();let configured=world.params.dt.to_bits();
        for _ in 0..3 {
            world.mark_dirty_bodies();world.update_queries();
            assert_eq!(world.w.integration_parameters.dt.to_bits(),dt);assert_eq!(world.params.dt.to_bits(),configured);
            assert_eq!(world.steps(),steps);assert_eq!(world.ref_bodies(99)[0],body);
            assert_eq!(world.w.bodies[handle].user_force(),force);assert_eq!(world.w.bodies[handle].user_torque(),torque);
        }
        world.step();assert!(world.ref_bodies(99)[0].linvel[0]>body.linvel[0]);
    }

    #[test]
    fn actual_disabled_then_reenabled_body_is_registered_without_time_advancement() {
        let (mut world,handle)=one_body();let body=world.ref_bodies(99)[0];let steps=world.steps();
        world.w.bodies[handle].set_enabled(false);world.mark_dirty_bodies();world.update_queries();
        assert!(!world.w.bodies[handle].is_enabled());assert_eq!(world.steps(),steps);
        world.w.bodies[handle].set_enabled(true);world.mark_dirty_bodies();world.update_queries();
        assert!(world.w.bodies[handle].is_enabled());assert_eq!(world.steps(),steps);
        assert_eq!(world.ref_bodies(99)[0],body);assert_eq!(world.stats().bodies_awake,1);
    }

    #[test]
    fn rigid_velocity_carries_linear_and_angular_momentum_per_body() {
        use fnv_collide::ragdoll::{Ragdoll, RagdollBody};
        let mut world = PhysWorld::new(crate::PhysParams::default());
        let make = |name: &str| RagdollBody {
            object: CollisionObject {
                node: Some(name.into()),
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: layers::BIPED,
                mass: 10.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Sphere { radius: 8.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            },
            linear_damping: 0.0,
            angular_damping: 0.0,
            stored: Iso::IDENTITY,
            unit: 7.0,
            inertia: None,
        };
        let rag = Arc::new(Ragdoll { bodies: vec![make("pelvis"), make("head")], joints: vec![], problems: vec![] });
        let pelvis = Iso { translation: [0.0, 0.0, 50.0], rotation: Iso::IDENTITY.rotation };
        let head = Iso { translation: [0.0, 0.0, 85.0], rotation: Iso::IDENTITY.rotation };
        let report = world.add_ragdoll(&RagdollStart { form_id: 0x14, ragdoll: &rag, scale: 1.0, nodes: &[pelvis, head], velocity: [0.0; 3], parts: &[], asleep: false });
        assert_eq!(report.bodies, 2);
        for _ in 0..12 {
            assert!(world.tow_ragdoll(0x14, [6.0, 0.0, 50.0], [0.0, 60.0, 0.0]));
        }
        for b in world.ragdolls[&0x14].bodies.iter().flatten() {
            let body = &world.w.bodies[*b];
            assert_eq!(body.angvel(), Vector::ZERO);
            assert!((body.linvel().y / world.k - 360.0).abs() < 0.01);
        }
        // High speed (2000 u/s) + forward pitch-over spin (6 rad/s about +Y): no clamp under 3000 u/s.
        assert!(world.set_ragdoll_rigid_velocity(0x14, [0.0, 0.0, 50.0], [2000.0, 0.0, 200.0], [0.0, 6.0, 0.0]));
        let nodes = world.ragdoll_nodes(0x14).unwrap();
        let vp = nodes[0].unwrap().linvel;
        let vh = nodes[1].unwrap().linvel;
        let head_body = world.ragdolls[&0x14].bodies[1].unwrap();
        let wh = world.w.bodies[head_body].angvel();
        assert!((vp[0] - 2000.0).abs() < 0.1 && (vp[2] - 200.0).abs() < 0.1, "{vp:?}");
        // Head is 35 units above pivot: +6 * 35 = +210 u/s forward.
        assert!((vh[0] - 2210.0).abs() < 0.5 && (vh[2] - 200.0).abs() < 0.1, "{vh:?}");
        assert!((wh.y - 6.0).abs() < 1e-4, "{wh:?}");
        world.set_limp_feel_of_all(Some(crate::LimpFeel::natural()));
        let fast = RagdollStart { form_id: 0x14, ragdoll: &rag, scale: 1.0, nodes: &[pelvis, head],
            velocity: [500.0, 0.0, 200.0], parts: &[], asleep: false };
        world.add_ragdoll_for_launch(&fast, false, true);
        assert!(world.tumble_ragdoll(0x14, fast.velocity));
        assert!(!world.limp_flies(0x14));
        world.add_ragdoll_for_launch(&fast, true, false);
        assert!(!world.limp_flies(0x14));
        world.add_ragdoll(&fast);
        assert!(world.limp_flies(0x14), "the first actual scatter has no cooldown");
    }

    #[test]
    fn ragdoll_capsule_inside_bike_box_separates_after_one_push_out() {
        use fnv_collide::ragdoll::{Ragdoll, RagdollBody};
        let mut world = PhysWorld::new(crate::PhysParams::default());
        let bike_id = 0xFE7F_F000;
        // Bike box: 2.3 x 0.8 x 1.1 m (top at z = 77.0 game units = 1.10 m).
        assert!(world.add_kinematic_box(bike_id, [0.0, 0.0, 38.5], [80.5, 28.0, 38.5]));
        // Vertical capsule: half-segment 7.0 u (0.10 m), radius 7.0 u (0.10 m) -> bottom is 14.0 u (0.20 m) below center.
        let body = RagdollBody {
            object: CollisionObject {
                node: Some("Bip01 Pelvis".into()),
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: layers::BIPED,
                mass: 15.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Capsule { a: [0.0, 0.0, -7.0], b: [0.0, 0.0, 7.0], radius: 7.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            },
            linear_damping: 0.0,
            angular_damping: 0.0,
            stored: Iso::IDENTITY,
            unit: 7.0,
            inertia: None,
        };
        let rag = Arc::new(Ragdoll { bodies: vec![body], joints: vec![], problems: vec![] });
        // Center at z = 84.0 u (1.20 m) puts capsule bottom at z = 70.0 u (1.00 m): 0.10 m inside the bike box.
        let pelvis = Iso { translation: [0.0, 0.0, 84.0], rotation: Iso::IDENTITY.rotation };
        let report = world.add_ragdoll(&RagdollStart {
            form_id: 0x14,
            ragdoll: &rag,
            scale: 1.0,
            nodes: &[pelvis],
            velocity: [0.0; 3],
            parts: &[],
            asleep: false,
        });
        assert_eq!(report.bodies, 1);
        let first = world.ragdoll_nodes(0x14).unwrap().into_iter().flatten().next().unwrap();
        assert_eq!(world.first_ragdoll_node(0x14), Some(first.translation));
        assert_eq!(world.first_ragdoll_node(0x15), None);
        let gap_before = world.ragdoll_ref_min_gap(0x14, bike_id).expect("gap before");
        assert!((gap_before + 0.1).abs() < 1e-3, "expected -0.1 m overlap, got {gap_before}");
        // Single push-out along forward/up throw direction clears the overlap.
        let shift = world
            .push_ragdoll_out_of_ref(0x14, bike_id, [0.5, 0.0, 1.0], 0.02)
            .expect("push-out displacement");
        assert!(shift[0] > 0.0 && shift[2] > 0.0, "{shift:?}");
        let gap_after = world.ragdoll_ref_min_gap(0x14, bike_id).expect("gap after");
        assert!(gap_after >= 0.02 - 1e-3, "expected separated after one push-out, got {gap_after}");
        // Clearing pass-through restores rider<->bike collision so the capsule rests on the box.
        world.set_ref_passes_ragdoll(bike_id, 0x14);
        assert_eq!(world.ref_passes_ragdoll(bike_id), Some(0x14));
        assert!(world.clear_ref_passes_ragdoll(bike_id));
        assert_eq!(world.ref_passes_ragdoll(bike_id), None);
        for _ in 0..30 {
            world.step();
        }
        let gap_settled = world.ragdoll_ref_min_gap(0x14, bike_id).expect("gap settled");
        assert!(gap_settled >= -0.02, "capsule must rest on bike box, not pass through: {gap_settled}");
    }

    #[test]
    fn box_sweep_and_tip_detect_ragdoll_bodies() {
        use fnv_collide::ragdoll::{Ragdoll, RagdollBody};
        let mut world = PhysWorld::new(crate::PhysParams::default());
        let body = RagdollBody {
            object: CollisionObject {
                node: Some("Bip01 Pelvis".into()),
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: layers::BIPED,
                mass: 15.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Sphere { radius: 10.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            },
            linear_damping: 0.0,
            angular_damping: 0.0,
            stored: Iso::IDENTITY,
            unit: 7.0,
            inertia: None,
        };
        let rag = Arc::new(Ragdoll { bodies: vec![body], joints: vec![], problems: vec![] });
        let node = Iso { translation: [120.0, 0.0, 20.0], rotation: Iso::IDENTITY.rotation };
        world.add_ragdoll(&RagdollStart {
            form_id: 0x14,
            ragdoll: &rag,
            scale: 1.0,
            nodes: &[node],
            velocity: [0.0; 3],
            parts: &[],
            asleep: false,
        });
        let bike_box = [(Iso { translation: [0.0, 0.0, 20.0], rotation: Iso::IDENTITY.rotation }, [50.0, 15.0, 20.0])];
        // Motion toward the ragdoll (at x=120, r=10 -> front at x=110; box front at x=50 -> 60 u gap).
        let (actor, hit) = world
            .sweep_boxes_against_ragdolls(&bike_box, [100.0, 0.0, 0.0])
            .expect("ragdoll hit");
        assert_eq!(actor, 0x14);
        assert!((hit.fraction - 0.6).abs() < 1e-2, "{hit:?}");
        // Motion away from the ragdoll does not block.
        assert!(world.sweep_boxes_against_ragdolls(&bike_box, [-100.0, 0.0, 0.0]).is_none());
        // Entering the ragdoll is flagged by boxes_deeper_into_ragdolls.
        let entered = [(Iso { translation: [70.0, 0.0, 20.0], rotation: Iso::IDENTITY.rotation }, [50.0, 15.0, 20.0])];
        let (actor, _, extra) = world
            .boxes_deeper_into_ragdolls(&bike_box, &entered)
            .expect("overlap detected");
        assert_eq!(actor, 0x14);
        assert!((extra - 10.0).abs() < 0.2, "{extra}");
    }
}

#[cfg(test)]
mod brace_tests {
    use super::*;

    #[test]
    fn a_shoulder_is_not_asked_past_its_stop() {
        // A hanging upper arm: its stops let it 1.31 forward (−y here) and 0.09 back.
        let (down, back) = (-Vector::Z, Vector::Y);
        let asked = down * 1.9_f32.cos() - back * 1.9_f32.sin();
        let held = within_stops(asked, down, back, [-1.31, 0.09], 1.5);
        let lean = held.dot(back).asin();
        assert!((-1.31..-1.1).contains(&lean), "{lean}");
        assert!(held.dot(down) > 0.0, "{held:?}");
        // Well inside the stops: left as asked.
        let easy = down * 0.6_f32.cos() - back * 0.6_f32.sin();
        assert!(within_stops(easy, down, back, [-1.31, 0.09], 1.5).distance(easy) < 1e-3);
    }
}

#[cfg(test)]
mod roof_tests {
    use super::*;

    #[test]
    fn a_body_in_a_cabin_rises_to_its_roof() {
        // A car lying along x: the box turned a quarter, its y axis along the car.
        let roof = RoofBox { center: [100.0, 0.0, 80.0], yaw: std::f32::consts::FRAC_PI_2, half: [40.0, 90.0, 20.0] };
        assert!((roof.lift([100.0, 0.0, 80.0]) - 28.0).abs() < 0.01);
        assert!(roof.lift([180.0, 0.0, 95.0]) > 0.0, "along the car");
        assert_eq!(roof.lift([100.0, 80.0, 95.0]), 0.0, "beside the car");
        assert_eq!(roof.lift([100.0, 0.0, 110.0]), 0.0, "over the roof");
        assert_eq!(roof.lift([100.0, 0.0, 40.0]), 0.0, "under the cabin");
    }
}
