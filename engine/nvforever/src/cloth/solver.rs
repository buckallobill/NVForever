//! Every simulated bone is a point
//! moved by gravity, wind and its springs, held to its neighbours by the system's
//! constraints, solved by position a set number of times per step (position-based
//! dynamics), then pushed out of the body's capsules and the ground. A bone's turn comes
//! from where its first child is: the rest direction to that child turned onto the
//! current one. The bones not simulated follow the animation: the skeleton's own nodes
//! as given, the item's anchor bones at their rest place on their parent.

use bevy::math::{Affine3A, Quat, Vec3};

/// A spring's pull: acceleration per unit of offset per unit of stiffness, 1/s². The
/// stiffness given to a link is divided by the moving bone's mass (as a
/// rigid body's spring accelerates a light body more) [tuned by eye: a coat row of
/// stiffness 2 and mass 0.02 (400/s²) holds its drape and swings back in about a
/// quarter of a second; gravity bends a level link of it by under 2 units].
pub const SPRING_SCALE: f32 = 4.0;
/// The most a spring moves a bone toward its target in one step, as a share of the way
/// (keeps a stiff spring at a low frame rate from overshooting) [design].
const MAX_SPRING_SHARE: f32 = 0.5;
/// A bone farther than this many rest lengths from its parent has gone wrong: the
/// system starts over at rest [design].
const BLOWN: f32 = 6.0;
/// How far past its rest length a joint may be left at the end of a substep.
const MAX_STRETCH: f32 = 1.02;
/// Anchor travel in rig units per frame before the chain starts following its skin.
const REANCHOR_TRAVEL: f32 = 2.0;
const MAX_REANCHOR_SHARE: f32 = 0.75;
const CONTACT_RETRIES: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bone {
    /// Index of its parent in the rig (parents come first); `None` for a driven bone.
    pub parent: Option<usize>,
    /// Its rest transform on its parent (the rig's own space: the actor's skeleton root).
    pub rest_local: Affine3A,
    /// Its world transform is given every frame (a skeleton node).
    pub driven: bool,
    /// Simulated (mass above 0); else it follows its parent at rest (an anchor).
    pub dynamic: bool,
    pub inv_mass: f32,
    /// Linear damping: the speed keeps (1 - damping) of itself each second.
    pub damping: f32,
    /// How much of the wind it takes.
    pub wind: f32,
    /// Its collision radius, rig units.
    pub radius: f32,
    pub collide_body: bool,
    pub collide_ground: bool,
}

impl Bone {
    pub fn driven() -> Bone {
        Bone { parent: None, rest_local: Affine3A::IDENTITY, driven: true, dynamic: false, inv_mass: 0.0, damping: 0.0, wind: 0.0, radius: 0.0, collide_body: false, collide_ground: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinkKind {
    /// `a` held at its rest distance from `b`, its direction within `swing` (radians)
    /// of its rest direction in `b`'s frame (`off`: `a`'s rest place there), pulled back
    /// toward it with stiffness `k`.
    Joint { off: Vec3, swing: f32, k: f32 },
    /// `a` and `b` kept within `slack` of their rest distance `rest`, pulled toward it
    /// with stiffness `k`.
    Spring { rest: f32, slack: f32, k: f32 },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    pub kind: LinkKind,
}

/// A body or weapon capsule in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capsule {
    pub a: Vec3,
    pub b: Vec3,
    pub r: f32,
    /// Fraction of the bind-pose radius reduction still applicable.
    pub fit: f32,
    /// The two hip-to-knee segments are adjacent in the body list.
    pub thigh: bool,
}

impl Capsule {
    /// The closest point of its axis to `p`.
    pub fn closest(&self, p: Vec3) -> Vec3 {
        let ab = self.b - self.a;
        let l2 = ab.length_squared();
        if l2 < 1e-8 {
            return self.a;
        }
        self.a + ab * ((p - self.a).dot(ab) / l2).clamp(0.0, 1.0)
    }
}

/// Close the valley between touching thighs before either radial projection
/// can drive a point through the opposite leg. Preserve its side of the
/// posed thigh plane, with a deterministic direction on the midline.
fn between_thighs(p: Vec3, left: &Capsule, right: &Capsule, lr: f32, rr: f32) -> Vec3 {
    let l = left.closest(p);
    let r = right.closest(p);
    let span = r - l;
    let width2 = span.length_squared();
    let across = (p - l).dot(span);
    if width2 <= 0.0 || width2 > (lr + rr).powi(2) || !(0.0..=width2).contains(&across) {
        return p;
    }
    if p.distance_squared(l + span * (across / width2)) >= lr.max(rr).powi(2) {
        return p;
    }
    let along = (left.b - left.a) + (right.b - right.a);
    let Some(mut normal) = span.cross(along).try_normalize() else { return p };
    if (p - l).dot(normal) < 0.0 {
        normal = -normal;
    }
    // For skew thighs the closest axis points may move as we project.
    // Clear a support plane of each cylinder perpendicular to its own axis.
    let clearance = |c: &Capsule, radius: f32| {
        let axis = (c.b - c.a).normalize_or_zero();
        let radial = normal - axis * normal.dot(axis);
        let end = (c.a - p).dot(normal).max((c.b - p).dot(normal)) + radius;
        let Some(n) = radial.try_normalize() else { return end };
        end.min((radius - (p - c.a).dot(n)) / n.dot(normal))
    };
    p + normal * clearance(left, lr).max(clearance(right, rr)).max(0.0)
}

#[derive(Debug, Clone)]
pub(super) struct HemLift {
    pub anchor: usize,
    pub rest_height: f32,
    pub points: Vec<(usize, f32)>,
}

impl HemLift {
    /// Pull only from below the raised hang. Bound the correction by the
    /// lift itself so a tiny drop can't snap a swinging point back to skin.
    fn apply(&self, pos: &mut [Vec3], pose: &[Affine3A], travel: f32) {
        if !travel.is_finite() || travel <= 0.0 {
            return;
        }
        let waist = pose[self.anchor].translation.y;
        for &(i, share) in &self.points {
            let rest = pose[i].translation.y;
            let rise = (travel * share).min((waist - rest).max(0.0));
            let target = rest + rise;
            let y = &mut pos[i].y;
            if target.is_finite() && target > *y {
                *y += (target - *y).min(rise) * MAX_SPRING_SHARE;
            }
        }
    }
}

/// A rig: its bones (parents first) and links.
#[derive(Debug, Clone, Default)]
pub struct Rig {
    pub bones: Vec<Bone>,
    pub links: Vec<Link>,
    pub(super) hem_lift: Option<HemLift>,
    /// Per bone, its first child among the bones (what its turn follows).
    child: Vec<Option<usize>>,
    /// Per link, the rest distance between its bones (rig units).
    rest_len: Vec<f32>,
    /// Child, parent and rest distance for every free bone, parents first.
    unstretch: Vec<(usize, usize, f32)>,
}

impl Rig {
    /// A rig of `bones` and `links`, with `rest` the bones' rest world transforms (rig
    /// space) for the links' rest lengths. Links naming a bone out of range, or between
    /// two bones that are not simulated, are left out.
    pub fn new(bones: Vec<Bone>, links: Vec<Link>, rest: &[Affine3A]) -> Rig {
        let n = bones.len();
        let mut child = vec![None; n];
        let mut unstretch = Vec::new();
        for (i, b) in bones.iter().enumerate() {
            if let Some(p) = b.parent.filter(|&p| p < i) {
                child[p].get_or_insert(i);
                if b.dynamic {
                    unstretch.push((i, p, (rest[i].translation - rest[p].translation).length()));
                }
            }
        }
        let links: Vec<Link> = links.into_iter().filter(|l| l.a < n && l.b < n && l.a != l.b && (bones[l.a].dynamic || bones[l.b].dynamic)).collect();
        let rest_len = links.iter().map(|l| (rest[l.a].translation - rest[l.b].translation).length()).collect();
        Rig { bones, links, child, rest_len, unstretch, hem_lift: None }
    }

    /// Measure in the actor's Z-up bind space, independent of terrain and actor scale.
    pub(super) fn waist_drop(&self, root: Affine3A, driven: &[Affine3A]) -> f32 {
        let Some(lift) = &self.hem_lift else { return 0.0 };
        let Some(anchor) = driven.get(lift.anchor) else { return 0.0 };
        let up = root.matrix3.z_axis;
        let scale_sq = up.length_squared();
        if !scale_sq.is_normal() {
            return 0.0;
        }
        let height = (anchor.translation - root.translation).dot(up) / scale_sq;
        let drop = lift.rest_height - height;
        if drop.is_finite() { drop.max(0.0) } else { 0.0 }
    }

    pub fn dynamic_count(&self) -> usize {
        self.bones.iter().filter(|b| b.dynamic).count()
    }
}

/// The world a step runs in.
#[derive(Debug, Clone, Copy)]
pub struct Env<'a> {
    /// World-space acceleration of gravity.
    pub gravity: Vec3,
    /// World-space acceleration of the wind on a bone of wind factor 1.
    pub wind: Vec3,
    pub capsules: &'a [Capsule],
    /// Width of each body row. Any appended contacts always use their own radius.
    pub body_count: usize,
    /// Per bone and body capsule (`bone * body_count + capsule`), the capsule's radius for
    /// that bone in rig units, when it is less than the capsule's own: a bone resting
    /// close to the body is held no closer than it rests. Empty: every bone gets `r`.
    pub bone_r: &'a [f32],
    /// The ground's height (world y), if the bones rest on it.
    pub ground: Option<f32>,
    /// World units per rig unit (the actor's scale).
    pub scale: f32,
    pub iterations: u32,
    /// Most steps per second, and most steps per frame.
    pub min_fps: f32,
    pub max_substeps: u32,
}

/// A rig's simulated state.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub pos: Vec<Vec3>,
    vel: Vec<Vec3>,
    rot: Vec<Quat>,
    /// Every bone's world transform after the last step (what is drawn).
    pub world: Vec<Affine3A>,
    prev_driven: Vec<Affine3A>,
    prev_drop: f32,
    pub live: bool,
}

fn lerp_affine(a: &Affine3A, b: &Affine3A, t: f32) -> Affine3A {
    let (sa, ra, ta) = a.to_scale_rotation_translation();
    let (sb, rb, tb) = b.to_scale_rotation_translation();
    Affine3A::from_scale_rotation_translation(sa.lerp(sb, t), ra.slerp(rb, t), ta.lerp(tb, t))
}

fn rotation(a: &Affine3A) -> Quat {
    a.to_scale_rotation_translation().1
}

/// How many steps a frame of `dt` seconds takes, and each one's length: at least one,
/// as many as `min_fps` asks for, at most `max_substeps` (the rest of a long frame is
/// dropped, not caught up) [documented: the INI's iMinFps and iMaxSubSteps comments].
pub fn substeps(dt: f32, min_fps: f32, max_substeps: u32) -> (u32, f32) {
    if dt <= 0.0 || !dt.is_finite() {
        return (0, 0.0);
    }
    let h = 1.0 / min_fps.max(1.0);
    let n = (dt / h).ceil().max(1.0) as u32;
    if n > max_substeps.max(1) {
        (max_substeps.max(1), h)
    } else {
        (n, dt / n as f32)
    }
}

impl State {
    /// Start over: every bone at its rest place on the pose `driven` gives.
    pub fn reset(&mut self, rig: &Rig, driven: &[Affine3A]) {
        let n = rig.bones.len();
        self.world = vec![Affine3A::IDENTITY; n];
        for (i, b) in rig.bones.iter().enumerate() {
            self.world[i] = match b.parent {
                _ if b.driven => driven.get(i).copied().unwrap_or(Affine3A::IDENTITY),
                Some(p) => self.world[p] * b.rest_local,
                None => b.rest_local,
            };
        }
        self.pos = self.world.iter().map(|w| Vec3::from(w.translation)).collect();
        self.vel = vec![Vec3::ZERO; n];
        self.rot = self.world.iter().map(rotation).collect();
        self.prev_driven = driven.to_vec();
        self.prev_drop = 0.0;
        self.live = true;
    }

    /// Carry the bones rigidly by `delta` (where the actor went while the simulation stood
    /// still) and take `driven` as the last pose, so the next step starts from the held
    /// cloth with no jump and no reset.
    pub fn carry(&mut self, delta: Affine3A, driven: &[Affine3A]) {
        if !self.live {
            return;
        }
        let turn = Quat::from_mat3a(&delta.matrix3).normalize();
        for p in &mut self.pos {
            *p = delta.transform_point3(*p);
        }
        for v in &mut self.vel {
            *v = turn * *v;
        }
        for r in &mut self.rot {
            *r = (turn * *r).normalize();
        }
        for w in &mut self.world {
            *w = delta * *w;
        }
        self.prev_driven = driven.to_vec();
    }

    /// Where a link's `b` frame says its `a` belongs: `b`'s own turn when it is not
    /// simulated, else the turn it would have unswung (its parent's turn and its rest).
    fn reference(&self, rig: &Rig, b: usize) -> Quat {
        let bone = &rig.bones[b];
        match bone.parent {
            Some(p) if bone.dynamic => self.rot[p] * rotation(&bone.rest_local),
            _ => self.rot[b],
        }
    }

    fn update_turns(&mut self, rig: &Rig) {
        for (i, b) in rig.bones.iter().enumerate() {
            if !b.dynamic {
                self.rot[i] = rotation(&self.world[i]);
                continue;
            }
            let Some(p) = b.parent else { continue };
            let unswung = self.rot[p] * rotation(&b.rest_local);
            self.rot[i] = match rig.child[i] {
                Some(c) => {
                    let rest_dir = (unswung * Vec3::from(rig.bones[c].rest_local.translation)).normalize_or_zero();
                    let now = (self.pos[c] - self.pos[i]).normalize_or_zero();
                    if rest_dir == Vec3::ZERO || now == Vec3::ZERO {
                        unswung
                    } else {
                        (Quat::from_rotation_arc(rest_dir, now) * unswung).normalize()
                    }
                }
                None => unswung,
            };
        }
    }

    /// Place the bones that are not simulated on `driven` (this step's pose).
    fn place_kinematic(&mut self, rig: &Rig, driven: &[Affine3A]) {
        for (i, b) in rig.bones.iter().enumerate() {
            if b.dynamic {
                continue;
            }
            self.world[i] = match b.parent {
                _ if b.driven => driven[i],
                Some(p) => {
                    // An anchor on a simulated bone follows its turn and place.
                    let parent = if rig.bones[p].dynamic { Affine3A::from_rotation_translation(self.rot[p], self.pos[p]) * Affine3A::from_scale(Vec3::splat(self.scale_of(p))) } else { self.world[p] };
                    parent * b.rest_local
                }
                None => b.rest_local,
            };
            self.pos[i] = self.world[i].translation.into();
        }
    }

    fn scale_of(&self, i: usize) -> f32 {
        self.world[i].matrix3.x_axis.length()
    }

    /// Advance the rig by a frame of `dt` seconds to the pose `driven` (world transforms
    /// of the driven bones, by bone index; others ignored). True when the system blew up
    /// and was started over at rest.
    pub fn step(&mut self, rig: &Rig, driven: &[Affine3A], env: &Env, dt: f32) -> bool {
        self.step_with_drop(rig, driven, env, dt, 0.0)
    }

    pub(super) fn step_with_drop(&mut self, rig: &Rig, driven: &[Affine3A], env: &Env, dt: f32, drop: f32) -> bool {
        let drop = if drop.is_finite() { drop.max(0.0) } else { 0.0 };
        if !self.live || self.pos.len() != rig.bones.len() || self.prev_driven.len() != driven.len() {
            self.reset(rig, driven);
            self.prev_drop = drop;
            return false;
        }
        let (n, h) = substeps(dt, env.min_fps, env.max_substeps);
        if n == 0 {
            return false;
        }
        let spring = |k: f32| (k * SPRING_SCALE * h * h).clamp(0.0, MAX_SPRING_SHARE);
        let prev = std::mem::take(&mut self.prev_driven);
        let mut pose = driven.to_vec();
        // A caller may supply only the driven prefix. Compose the full unsimulated
        // pose in parent order and inherit the nearest anchor's frame travel.
        pose.resize(rig.bones.len(), Affine3A::IDENTITY);
        let mut follow = vec![0.0; rig.bones.len()];
        let threshold = REANCHOR_TRAVEL * env.scale;
        for (i, b) in rig.bones.iter().enumerate() {
            if !b.driven {
                pose[i] = b.parent.map_or(b.rest_local, |p| pose[p] * b.rest_local);
            }
            if b.dynamic {
                if let Some(p) = b.parent {
                    follow[i] = follow[p];
                }
            } else if rig.child[i].is_some() {
                let travel = self.pos[i].distance(pose[i].translation.into());
                if travel > threshold {
                    let t = 1.0 - threshold / travel;
                    let share = MAX_REANCHOR_SHARE * t * t * (3.0 - 2.0 * t);
                    follow[i] = 1.0 - (1.0 - share).powf(1.0 / n as f32);
                }
            }
        }
        let mut start = vec![Vec3::ZERO; rig.bones.len()];
        for s in 0..n {
            let t = (s + 1) as f32 / n as f32;
            for (i, b) in rig.bones.iter().enumerate() {
                if b.driven {
                    pose[i] = lerp_affine(&prev[i], &driven[i], t);
                } else if let Some(p) = b.parent {
                    pose[i] = pose[p] * b.rest_local;
                }
            }
            self.place_kinematic(rig, &pose);
            self.update_turns(rig);
            // Gravity, wind and damping.
            for (i, b) in rig.bones.iter().enumerate() {
                if !b.dynamic {
                    continue;
                }
                // Move the velocity baseline too, so following the anchor cannot
                // launch the hem when the pose stops changing.
                if follow[i] > 0.0 {
                    self.pos[i] = self.pos[i].lerp(pose[i].translation.into(), follow[i]);
                    self.vel[i] *= 1.0 - follow[i];
                }
                let keep = (1.0 - b.damping).clamp(0.0, 1.0).powf(h);
                self.vel[i] = self.vel[i] * keep + (env.gravity + env.wind * b.wind) * h;
                start[i] = self.pos[i];
                self.pos[i] += self.vel[i] * h;
            }
            // Springs toward the rest shape.
            for (li, l) in rig.links.iter().enumerate() {
                match l.kind {
                    LinkKind::Joint { off, k, .. } if k > 0.0 && rig.bones[l.a].dynamic => {
                        let target = self.pos[l.b] + self.reference(rig, l.b) * off * env.scale;
                        let p = self.pos[l.a];
                        self.pos[l.a] = p + (target - p) * spring(k);
                    }
                    LinkKind::Spring { k, .. } if k > 0.0 => {
                        let d = self.pos[l.a] - self.pos[l.b];
                        let len = d.length();
                        if len > 1e-6 {
                            let err = (len - rig.rest_len[li] * env.scale) * spring(k);
                            self.share(rig, l.a, l.b, d / len * err);
                        }
                    }
                    _ => {}
                }
            }
            let travel = (self.prev_drop + (drop - self.prev_drop) * t) * env.scale;
            for _ in 0..env.iterations.max(1) {
                for (li, l) in rig.links.iter().enumerate() {
                    self.solve(rig, li, l, env.scale);
                }
                if let Some(lift) = &rig.hem_lift {
                    lift.apply(&mut self.pos, &pose, travel);
                }
                self.collide(rig, env);
                self.update_turns(rig);
            }
            // A few iterations leave a long chain stretched after a hard jerk of its root:
            // take what is left out of the joints from the root outward.
            for &(i, p, rest) in &rig.unstretch {
                let parent = self.pos[p];
                let limit = rest * env.scale * MAX_STRETCH;
                // Clamping toward the parent can undo contact. Alternate the two
                // projections on this child only, keeping the hard length bound
                // even if the parent is buried too deep for both to be feasible.
                for retry in 0..=CONTACT_RETRIES {
                    let d = self.pos[i] - parent;
                    if d.length_squared() <= limit * limit {
                        break;
                    }
                    self.pos[i] = parent + d.clamp_length_max(limit);
                    if retry == CONTACT_RETRIES || !self.collide_one(i, &rig.bones[i], env) {
                        break;
                    }
                }
            }
            self.update_turns(rig);
            for (i, b) in rig.bones.iter().enumerate() {
                if b.dynamic {
                    self.vel[i] = (self.pos[i] - start[i]) / h;
                }
            }
        }
        self.prev_driven = driven.to_vec();
        self.prev_drop = drop;
        // A blown-up system starts over at rest.
        let blown = rig.bones.iter().enumerate().any(|(i, b)| {
            b.dynamic
                && (!self.pos[i].is_finite()
                    || b.parent.is_some_and(|p| {
                        let rest = Vec3::from(b.rest_local.translation).length().max(1.0) * env.scale;
                        (self.pos[i] - self.pos[p]).length() > rest * BLOWN
                    }))
        });
        if blown {
            self.reset(rig, driven);
            return true;
        }
        for (i, b) in rig.bones.iter().enumerate() {
            if b.dynamic {
                let s = Vec3::splat(self.world.get(b.parent.unwrap_or(i)).map_or(1.0, |w| w.matrix3.x_axis.length()) * b.rest_local.matrix3.x_axis.length());
                self.world[i] = Affine3A::from_scale_rotation_translation(s, self.rot[i], self.pos[i]);
            }
        }
        false
    }

    /// Close a gap `d` (to take off `a - b`): `a` moves by `-d` and `b` by `+d`, each by
    /// its share of the two inverse masses (a bone not simulated does not move).
    fn share(&mut self, rig: &Rig, a: usize, b: usize, d: Vec3) {
        let wa = if rig.bones[a].dynamic { rig.bones[a].inv_mass } else { 0.0 };
        let wb = if rig.bones[b].dynamic { rig.bones[b].inv_mass } else { 0.0 };
        let w = wa + wb;
        if w <= 0.0 {
            return;
        }
        self.pos[a] -= d * (wa / w);
        self.pos[b] += d * (wb / w);
    }

    fn solve(&mut self, rig: &Rig, li: usize, l: &Link, scale: f32) {
        let d = self.pos[l.a] - self.pos[l.b];
        let len = d.length();
        if len < 1e-6 {
            return;
        }
        match l.kind {
            LinkKind::Joint { off, swing, .. } => {
                let rest = rig.rest_len[li] * scale;
                let mut dir = d / len;
                let want = (self.reference(rig, l.b) * off).normalize_or_zero();
                if want != Vec3::ZERO {
                    let angle = dir.dot(want).clamp(-1.0, 1.0).acos();
                    if angle > swing {
                        let axis = dir.cross(want);
                        let axis = if axis.length_squared() > 1e-10 { axis.normalize() } else { want.any_orthonormal_vector() };
                        dir = Quat::from_axis_angle(axis, angle - swing) * dir;
                    }
                }
                let target = dir * rest;
                self.share(rig, l.a, l.b, d - target);
            }
            LinkKind::Spring { slack, .. } => {
                let rest = rig.rest_len[li] * scale;
                let (lo, hi) = ((rest - slack * scale).max(0.0), rest + slack * scale);
                let want = len.clamp(lo, hi);
                if want != len {
                    self.share(rig, l.a, l.b, d / len * (len - want));
                }
            }
        }
    }

    fn collide(&mut self, rig: &Rig, env: &Env) {
        for (i, b) in rig.bones.iter().enumerate() {
            if b.dynamic {
                self.collide_one(i, b, env);
            }
        }
    }

    fn collide_one(&mut self, i: usize, b: &Bone, env: &Env) -> bool {
        let before = self.pos[i];
        let r = b.radius * env.scale;
        if b.collide_body {
            let n = env.body_count;
            let radius = |ci: usize, c: &Capsule| {
                if ci >= n {
                    return c.r;
                }
                env.bone_r.get(i * n + ci).map_or(c.r, |&br| {
                    c.r - c.fit * (c.r - br * env.scale).max(0.0)
                })
            };
            for (ci, c) in env.capsules.iter().enumerate() {
                let cr = radius(ci, c);
                if cr <= 0.0 {
                    continue;
                }
                if let Some(other) = env.capsules.get(ci + 1).filter(|next| c.thigh && next.thigh) {
                    let other_r = radius(ci + 1, other);
                    if other_r > 0.0 {
                        self.pos[i] = between_thighs(self.pos[i], c, other, cr + r, other_r + r);
                    }
                }
                let at = c.closest(self.pos[i]);
                let d = self.pos[i] - at;
                let len = d.length();
                let min = cr + r;
                if len < min {
                    let out = if len > 1e-6 {
                        d / len
                    } else {
                        (c.b - c.a).try_normalize().map_or(Vec3::Y, |axis| axis.any_orthonormal_vector())
                    };
                    self.pos[i] = at + out * min;
                }
            }
        }
        if let Some(g) = env.ground.filter(|_| b.collide_ground) {
            if self.pos[i].y < g + r {
                self.pos[i].y = g + r;
            }
        }
        self.pos[i] != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chain of `n` simulated links hanging from a driven root along +x, `len` apart.
    fn chain(n: usize, len: f32, k: f32) -> (Rig, Vec<Affine3A>) {
        let mut bones = vec![Bone::driven()];
        let mut links = Vec::new();
        let mut rest = vec![Affine3A::IDENTITY];
        for i in 1..=n {
            let local = Affine3A::from_translation(Vec3::X * len);
            bones.push(Bone { parent: Some(i - 1), rest_local: local, driven: false, dynamic: true, inv_mass: 10.0, damping: 0.5, wind: 1.0, radius: 0.5, collide_body: true, collide_ground: true });
            rest.push(rest[i - 1] * local);
            links.push(Link { a: i, b: i - 1, kind: LinkKind::Joint { off: Vec3::X * len, swing: 3.0, k } });
        }
        (Rig::new(bones, links, &rest), rest)
    }

    fn env(capsules: &[Capsule]) -> Env<'_> {
        Env { gravity: Vec3::new(0.0, -686.7, 0.0), wind: Vec3::ZERO, capsules, body_count: capsules.len(), bone_r: &[], ground: None, scale: 1.0, iterations: 10, min_fps: 100.0, max_substeps: 4 }
    }

    #[test]
    fn weapon_pushout_preserves_body_rows_and_uses_full_radius() {
        let (rig, _) = chain(2, 10.0, 0.0);
        let body = Capsule { a: -Vec3::Y, b: Vec3::Y, r: 5.0, fit: 1.0, thigh: false };
        let weapon = Capsule { a: Vec3::X * 8.0, b: Vec3::X * 12.0, r: 2.0, fit: 0.0, thigh: false };
        let caps = [body, weapon];
        let mut e = env(&caps);
        e.body_count = 1;
        e.bone_r = &[5.0, 1.0, 0.0];
        let mut state = State { pos: vec![Vec3::ZERO, Vec3::X, Vec3::X * 10.0], ..State::default() };
        state.collide(&rig, &e);
        assert_eq!(state.pos[1], Vec3::X * 1.5);
        let p = state.pos[2];
        assert!(p.is_finite() && (p.distance(weapon.closest(p)) - 2.5).abs() < 1e-5);
    }

    #[test]
    fn crouched_thighs_eject_the_midline_and_preserve_either_side() {
        let (rig, _) = chain(1, 10.0, 0.0);
        let thigh = |x| Capsule {
            a: Vec3::new(x, 10.0, 0.0), b: Vec3::new(x, 10.0, -20.0),
            r: 5.0, fit: 0.0, thigh: true,
        };
        let caps = [thigh(-4.0), thigh(4.0)];
        let mut e = env(&caps);
        e.bone_r = &[5.0, 5.0, 2.0, 2.0];
        let center = Vec3::new(0.0, 10.0, -10.0);
        for dy in [0.0, -0.25, 0.25] {
            let mut state = State { pos: vec![Vec3::ZERO, center + Vec3::Y * dy], ..State::default() };
            assert!(state.collide_one(1, &rig.bones[1], &e));
            let p = state.pos[1];
            assert!(p.is_finite() && p.x.abs() < 1e-5);
            assert!((p.y - center.y) * dy >= 0.0);
            for c in caps {
                assert!(p.distance(c.closest(p)) >= c.r + rig.bones[1].radius - 1e-5);
            }
        }
        assert_eq!(between_thighs(center, &thigh(-8.0), &thigh(8.0), 5.5, 5.5), center);
        // With full bind clearance reduction the same pair has an open gap.
        let straight = caps.map(|c| Capsule { fit: 1.0, ..c });
        let mut reduced = env(&straight);
        reduced.bone_r = e.bone_r;
        let mut state = State { pos: vec![Vec3::ZERO, center], ..State::default() };
        assert!(!state.collide_one(1, &rig.bones[1], &reduced));
    }

    #[test]
    fn skew_thighs_clear_both_axes_after_the_closest_points_move() {
        let left = Capsule { a: Vec3::new(-3.0, 0.0, 8.0), b: Vec3::new(-3.0, 0.0, -8.0), r: 5.0, fit: 0.0, thigh: true };
        let right = Capsule { a: Vec3::new(3.0, 4.0, 8.0), b: Vec3::new(3.0, -4.0, -8.0), r: 6.0, ..left };
        let p = between_thighs(Vec3::ZERO, &left, &right, left.r, right.r);
        assert!(p.is_finite());
        for c in [left, right] {
            assert!(p.distance(c.closest(p)) >= c.r - 1e-5);
        }
    }

    fn hanging_hem(lift: Option<f32>, drop: f32) -> State {
        let (mut rig, mut driven) = chain(4, 10.0, 1.0);
        rig.hem_lift = lift.map(|amount| HemLift {
            anchor: 0,
            rest_height: 60.0,
            points: (1..=4).map(|i| (i, amount * (i as f32 / 4.0))).collect(),
        });
        driven[0] = Affine3A::from_rotation_translation(
            Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2),
            Vec3::Y * (60.0 - drop),
        );
        let mut e = env(&[]);
        e.ground = Some(0.0);
        let mut state = State::default();
        for _ in 0..60 {
            assert!(!state.step_with_drop(&rig, &driven, &e, 1.0 / 60.0, drop));
            for i in 1..=4 {
                assert!(state.pos[i].is_finite() && state.vel[i].is_finite());
                assert!(state.world[i].to_cols_array().iter().all(|x| x.is_finite()));
            }
        }
        assert!(state.pos[1..].iter().all(|p| p.y >= 0.5));
        state
    }

    #[test]
    fn zero_lift_and_standing_preserve_the_original_hang() {
        assert_eq!(hanging_hem(Some(0.0), 20.0).pos, hanging_hem(None, 20.0).pos);
        assert_eq!(hanging_hem(Some(1.0), 0.0).pos, hanging_hem(None, 0.0).pos);
    }

    #[test]
    fn lowering_the_waist_raises_the_free_hem_before_contact() {
        let plain = hanging_hem(None, 20.0);
        let lifted = hanging_hem(Some(0.5), 20.0);
        assert_eq!(lifted.pos[0], plain.pos[0]);
        assert!(lifted.pos[4].y > plain.pos[4].y);
        assert!(lifted.pos[3].y > plain.pos[3].y);
    }

    #[test]
    fn extreme_lift_stays_finite_and_never_pulls_above_the_waist() {
        let lift = HemLift { anchor: 0, rest_height: 10.0, points: vec![(1, 1.0)] };
        let pose = [Affine3A::from_translation(Vec3::Y * 10.0), Affine3A::IDENTITY];
        let mut pos = [Vec3::Y * 10.0, Vec3::ZERO];
        for travel in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, f32::MAX] {
            lift.apply(&mut pos, &pose, travel);
            assert!(pos[1].is_finite() && (0.0..=10.0).contains(&pos[1].y));
        }
        assert!(pos[1].y > 0.0);
    }

    #[test]
    fn waist_drop_uses_rig_units_and_ignores_invalid_heights() {
        let (mut rig, mut driven) = chain(1, 10.0, 1.0);
        rig.hem_lift = Some(HemLift {
            anchor: 0, rest_height: 60.0, points: vec![(1, 1.0)],
        });
        let root = Affine3A::from_scale_rotation_translation(
            Vec3::splat(2.0),
            Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            Vec3::new(10.0, 100.0, -30.0),
        );
        driven[0] = root * Affine3A::from_translation(Vec3::Z * 40.0);
        assert!((rig.waist_drop(root, &driven) - 20.0).abs() < 1e-4);
        driven[0] = root * Affine3A::from_translation(Vec3::Z * 70.0);
        assert_eq!(rig.waist_drop(root, &driven), 0.0);
        for height in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
            driven[0].translation.y = height;
            assert!(rig.waist_drop(root, &driven).is_finite());
        }
    }

    #[test]
    fn substeps_follow_min_fps_and_drop_the_rest_of_a_long_frame() {
        assert_eq!(substeps(1.0 / 60.0, 100.0, 4), (2, 1.0 / 120.0));
        assert_eq!(substeps(1.0 / 200.0, 100.0, 4), (1, 1.0 / 200.0));
        assert_eq!(substeps(0.5, 100.0, 4), (4, 0.01));
        assert_eq!(substeps(0.0, 100.0, 4).0, 0);
    }

    #[test]
    fn a_loose_chain_falls_to_hang_below_its_root_without_stretching() {
        let (rig, _) = chain(4, 5.0, 0.0);
        let driven = vec![Affine3A::IDENTITY; 5];
        let mut s = State::default();
        let e = env(&[]);
        for _ in 0..600 {
            s.step(&rig, &driven, &e, 1.0 / 60.0);
        }
        for i in 1..5 {
            let d = (s.pos[i] - s.pos[i - 1]).length();
            assert!((d - 5.0).abs() < 0.05, "link {i} is {d} long");
        }
        assert!(s.pos[4].y < -19.0, "the end hangs down: {:?}", s.pos[4]);
        assert!(s.pos[4].x.abs() < 1.0);
    }

    #[test]
    fn a_stiff_chain_holds_its_rest_shape_against_gravity_better_than_a_loose_one() {
        let driven = vec![Affine3A::IDENTITY; 5];
        let e = env(&[]);
        let sag = |k: f32| {
            let (rig, _) = chain(4, 5.0, k);
            let mut s = State::default();
            for _ in 0..600 {
                s.step(&rig, &driven, &e, 1.0 / 60.0);
            }
            -s.pos[4].y
        };
        assert!(sag(200.0) < sag(0.0) - 5.0);
    }

    #[test]
    fn a_cone_limit_holds_the_swing() {
        let (mut rig, rest) = chain(1, 5.0, 0.0);
        rig.links[0].kind = LinkKind::Joint { off: Vec3::X * 5.0, swing: 0.3, k: 0.0 };
        let rig = Rig::new(rig.bones, rig.links, &rest);
        let driven = vec![Affine3A::IDENTITY; 2];
        let mut s = State::default();
        for _ in 0..300 {
            s.step(&rig, &driven, &env(&[]), 1.0 / 60.0);
        }
        let angle = s.pos[1].normalize().angle_between(Vec3::X);
        assert!(angle <= 0.31, "swung {angle}");
    }

    #[test]
    fn bones_stay_out_of_capsules_and_off_the_ground() {
        let (rig, _) = chain(4, 5.0, 0.0);
        let driven = vec![Affine3A::IDENTITY; 5];
        let caps = [Capsule { a: Vec3::new(10.0, -30.0, 0.0), b: Vec3::new(10.0, 0.0, 0.0), r: 3.0, fit: 1.0, thigh: false }];
        let mut e = env(&caps);
        e.ground = Some(-12.0);
        let mut s = State::default();
        for _ in 0..600 {
            s.step(&rig, &driven, &e, 1.0 / 60.0);
        }
        for (i, &p) in s.pos.iter().enumerate().take(5).skip(1) {
            assert!(p.y >= -12.0 + 0.5 - 1e-3);
            assert!((p - caps[0].closest(p)).length() >= 3.5 - 0.05, "bone {i} in the capsule: {p:?}");
        }
    }

    /// A bone resting close to a capsule is held at its rest distance; the others get the
    /// whole capsule (the thigh through a coat's front panel came from one
    /// close bone shrinking the capsule for all).
    #[test]
    fn a_close_resting_bone_shrinks_the_capsule_for_itself_only() {
        let (rig, _) = chain(4, 5.0, 0.0);
        let driven = vec![Affine3A::IDENTITY; 5];
        // A thigh across the chain's hanging line, 3 below the root; bone 1 rests 1 from it.
        let caps = [Capsule { a: Vec3::new(0.0, -8.0, -20.0), b: Vec3::new(0.0, -8.0, 20.0), r: 6.0, fit: 1.0, thigh: false }];
        let bone_r = [6.0, 0.5, 6.0, 6.0, 6.0];
        let mut e = env(&caps);
        e.bone_r = &bone_r;
        let mut s = State::default();
        for _ in 0..600 {
            s.step(&rig, &driven, &e, 1.0 / 60.0);
        }
        for (i, &p) in s.pos.iter().enumerate().take(5).skip(2) {
            assert!((p - caps[0].closest(p)).length() >= 6.5 - 0.05, "bone {i} in the capsule: {p:?}");
        }
        assert!((s.pos[1] - caps[0].closest(s.pos[1])).length() >= 1.0 - 0.05);
    }

    /// Held still, then carried where the root went: the chain keeps its shape and the
    /// next step goes on from there (no reset, no jump).
    #[test]
    fn a_carried_chain_goes_on_where_it_was_held() {
        let (rig, _) = chain(4, 5.0, 2.0);
        let mut s = State::default();
        let still = vec![Affine3A::IDENTITY; 5];
        for _ in 0..30 {
            s.step(&rig, &still, &env(&[]), 1.0 / 60.0);
        }
        let held: Vec<Vec3> = s.pos.clone();
        let delta = Affine3A::from_translation(Vec3::new(300.0, 0.0, 0.0));
        let moved = vec![delta; 5];
        s.carry(delta, &moved);
        assert!(s.live);
        for (p, h) in s.pos.iter().zip(&held) {
            assert!((*p - (*h + Vec3::X * 300.0)).length() < 1e-3);
        }
        s.step(&rig, &moved, &env(&[]), 1.0 / 60.0);
        for (p, h) in s.pos.iter().zip(&held).skip(1) {
            assert!((*p - (*h + Vec3::X * 300.0)).length() < 2.0, "jumped: {p} from {h}");
        }
    }

    #[test]
    fn fast_anchor_travel_blends_a_swung_bone_toward_skin_without_snapping() {
        let (rig, rest) = chain(1, 5.0, 0.0);
        let mut e = env(&[]);
        e.gravity = Vec3::ZERO;
        let swing = |travel| {
            let mut s = State::default();
            s.reset(&rig, &rest);
            s.pos[1] = Vec3::Y * 5.0;
            let root = Affine3A::from_translation(Vec3::Z * travel);
            assert!(!s.step(&rig, &[root, Affine3A::IDENTITY], &e, 0.01));
            s.pos[1].x
        };
        assert_eq!(swing(REANCHOR_TRAVEL), 0.0);
        let x = swing(2.0 * REANCHOR_TRAVEL);
        assert!(x > 0.0 && x < 5.0);
    }

    #[test]
    fn a_crouch_keeps_the_chain_clear_and_returns_to_hang() {
        let (rig, mut driven) = chain(4, 5.0, 0.0);
        let mut s = State::default();
        let mut contacted = false;
        for frame in 0..=606 {
            let t = frame.min(6) as f32 / 6.0;
            let hip = Vec3::NEG_Y * (20.0 * t);
            let quarter = std::f32::consts::FRAC_PI_2;
            driven[0] = Affine3A::from_rotation_translation(Quat::from_rotation_z(-quarter), hip);
            // Sweep across the hanging line, offset in Z so contact pushes sideways.
            let a = hip + Vec3::new(-4.0, 0.0, 1.8);
            let b = a + Quat::from_rotation_z(quarter * t) * Vec3::NEG_Y * 20.0;
            let cap = Capsule { a, b, r: 2.0, fit: 1.0, thigh: false };
            assert!(!s.step(&rig, &driven, &env(&[cap]), 1.0 / 60.0));
            for (i, &p) in s.pos.iter().enumerate().skip(1) {
                assert!(p.is_finite() && s.vel[i].is_finite());
                assert!(s.world[i].to_cols_array().iter().all(|v| v.is_finite()));
                assert!(p.distance(s.pos[i - 1]) <= 5.0 * MAX_STRETCH + 1e-4);
                let clearance = p.distance(cap.closest(p)) - cap.r - rig.bones[i].radius;
                assert!(clearance >= -1e-3, "frame {frame}, bone {i}: {clearance}");
                // Only the capsule can impart motion out of the XY plane.
                contacted |= frame <= 6 && p.z < -1e-3;
            }
        }
        assert!(contacted);
        for (i, &p) in s.pos.iter().enumerate().skip(1) {
            let hang = s.pos[0] + Vec3::NEG_Y * (5.0 * i as f32);
            assert!(p.distance(hang) < 1.0, "bone {i}: {p:?}");
        }
    }

    #[test]
    fn final_stretch_clamp_preserves_capsule_contact() {
        let (rig, driven) = chain(1, 5.0, 0.0);
        let center = Vec3::new(4.5, -1.5, 0.0);
        let caps = [Capsule { a: center, b: center, r: 1.5, fit: 1.0, thigh: false }];
        let mut e = env(&caps);
        e.gravity = Vec3::ZERO;
        e.iterations = 1;
        let mut s = State::default();
        s.reset(&rig, &driven);
        assert!(!s.step(&rig, &driven, &e, 0.01));
        assert!(s.pos[1].length() <= 5.0 * MAX_STRETCH + 1e-5);
        assert!(s.pos[1].distance(center) >= caps[0].r + rig.bones[1].radius - 1e-5);
    }

    #[test]
    fn a_running_turning_root_never_stretches_or_explodes_the_chain() {
        let (rig, _) = chain(5, 4.0, 4.0);
        let mut s = State::default();
        let e = env(&[]);
        for f in 0..2000 {
            let t = f as f32 / 60.0;
            let root = Affine3A::from_rotation_translation(Quat::from_rotation_y(t * 6.0), Vec3::new(t * 400.0, (t * 9.0).sin() * 8.0, 0.0));
            let driven = vec![root; 6];
            s.step(&rig, &driven, &e, if f % 7 == 0 { 1.0 / 20.0 } else { 1.0 / 144.0 });
            for i in 1..6 {
                assert!(s.pos[i].is_finite());
                let d = (s.pos[i] - s.pos[i - 1]).length();
                assert!(d < 4.0 * 1.1, "frame {f}: link {i} is {d} long");
            }
        }
    }

    #[test]
    fn anchors_follow_their_parent_at_rest() {
        let local = Affine3A::from_translation(Vec3::Y * 2.0);
        let anchor = Bone { parent: Some(0), rest_local: local, driven: false, dynamic: false, ..Bone::driven() };
        let rig = Rig::new(vec![Bone::driven(), anchor], Vec::new(), &[Affine3A::IDENTITY, local]);
        let mut s = State::default();
        let root = Affine3A::from_translation(Vec3::new(5.0, 0.0, 0.0));
        s.step(&rig, &[root, Affine3A::IDENTITY], &env(&[]), 1.0 / 60.0);
        s.step(&rig, &[root, Affine3A::IDENTITY], &env(&[]), 1.0 / 60.0);
        assert!((s.pos[1] - Vec3::new(5.0, 2.0, 0.0)).length() < 1e-4);
    }
}
