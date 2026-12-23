//! A body getting into or out of a seat by a mod's timed targets (`vehicles.set-seat-motion`).
//!
//! The body starts from its two real poses, standing and seated, so both ends are exactly what
//! the engine draws there. Between them the hips follow their keys, the back bends to bring the
//! head to its keys, and the arms and legs reach theirs at their own length. Everything is a
//! function of the time asked for: no state, no step rate.
use bevy::prelude::{Mat3, Quat, Transform, Vec3};
use nvf_play::codemod_p2a::fnv_codemod::phase2d::{BodyKey, SeatAnchor, SeatKey, SeatMotion, SeatPart};

/// Bone indices of a body whose bone 0 is its root. Parents come before their children.
#[derive(Clone, Debug, Default)]
pub(crate) struct Limbs {
    pub parent: Vec<Option<usize>>,
    pub pelvis: usize,
    /// From the lowest spine bone to the neck.
    pub back: Vec<usize>,
    pub head: Option<usize>,
    /// Upper arm, forearm and hand, then thigh, calf and foot; left before right.
    pub arms: [Option<[usize; 3]>; 2],
    pub legs: [Option<[usize; 3]>; 2],
}

/// The parts of a pose keys are measured from, all in one space.
#[derive(Clone, Debug)]
pub(crate) struct Body {
    pub world: Vec<Transform>,
}

fn after(parent: &Transform, local: &Transform) -> Transform {
    Transform {
        translation: parent.translation + parent.rotation * (parent.scale * local.translation),
        rotation: (parent.rotation * local.rotation).normalize(),
        scale: parent.scale * local.scale,
    }
}

pub(crate) fn body(limbs: &Limbs, locals: &[Transform]) -> Body {
    let mut world: Vec<Transform> = Vec::with_capacity(locals.len());
    for (i, local) in locals.iter().enumerate() {
        world.push(match limbs.parent[i] {
            Some(p) => after(&world[p], local),
            None => *local,
        });
    }
    Body { world }
}

impl Body {
    fn part(&self, limbs: &Limbs, part: SeatPart) -> Option<Transform> {
        let end = |l: Option<[usize; 3]>| l.map(|l| self.world[l[2]]);
        match part {
            SeatPart::Hips => Some(self.world[limbs.pelvis]),
            SeatPart::Head => limbs.head.map(|h| self.world[h]),
            SeatPart::LeftHand => end(limbs.arms[0]),
            SeatPart::RightHand => end(limbs.arms[1]),
            SeatPart::LeftFoot => end(limbs.legs[0]),
            SeatPart::RightFoot => end(limbs.legs[1]),
            SeatPart::Turn | SeatPart::Door => None,
        }
    }
}

/// Where the vehicle is, and its door: a point of the shut door to where the door has it.
pub(crate) struct Place<'a> {
    pub origin: Vec3,
    pub frame: Quat,
    pub door: &'a dyn Fn(Vec3, f32) -> Vec3,
}

/// A smooth curve through `points` (time, value) that never passes beyond two neighbours, so a
/// part held by two equal keys does not move between them.
fn curve(points: &[(f32, Vec3)], t: f32) -> Vec3 {
    let Some(&(first, value)) = points.first() else { return Vec3::ZERO };
    if t <= first || points.len() == 1 { return value; }
    let Some(i) = points.windows(2).position(|w| t < w[1].0) else { return points[points.len() - 1].1 };
    let slope = |i: usize| (points[i + 1].1 - points[i].1) / (points[i + 1].0 - points[i].0).max(1e-4);
    // The body rests at both ends of the motion.
    let tangent = |i: usize| {
        if i == 0 || i + 1 == points.len() { return Vec3::ZERO; }
        let (a, b) = (slope(i - 1), slope(i));
        let (ha, hb) = (points[i].0 - points[i - 1].0, points[i + 1].0 - points[i].0);
        let (wa, wb) = (2.0 * hb + ha, hb + 2.0 * ha);
        let one = |a: f32, b: f32| if a * b <= 0.0 { 0.0 } else { (wa + wb) / (wa / a + wb / b) };
        Vec3::new(one(a.x, b.x), one(a.y, b.y), one(a.z, b.z))
    };
    let h = points[i + 1].0 - points[i].0;
    let s = ((t - points[i].0) / h.max(1e-4)).clamp(0.0, 1.0);
    let (s2, s3) = (s * s, s * s * s);
    points[i].1 * (2.0 * s3 - 3.0 * s2 + 1.0) + tangent(i) * h * (s3 - 2.0 * s2 + s)
        + points[i + 1].1 * (3.0 * s2 - 2.0 * s3) + tangent(i + 1) * h * (s3 - s2)
}

fn keys(motion: &SeatMotion, part: SeatPart) -> impl Iterator<Item = &SeatKey> {
    motion.keys.iter().filter(move |k| k.part == part)
}

/// The same motion for someone on the vehicle's other side.
pub(crate) fn mirrored(motion: &SeatMotion) -> SeatMotion {
    let mut m = motion.clone();
    for k in &mut m.keys {
        k.part = match k.part {
            SeatPart::LeftHand => SeatPart::RightHand,
            SeatPart::RightHand => SeatPart::LeftHand,
            SeatPart::LeftFoot => SeatPart::RightFoot,
            SeatPart::RightFoot => SeatPart::LeftFoot,
            other => other,
        };
        match k.part {
            // How far, not where; only the turn on the way has a side.
            SeatPart::Turn => k.pos[1] = -k.pos[1],
            SeatPart::Door => {}
            _ => k.pos[0] = -k.pos[0],
        }
    }
    m
}

/// A fraction's track, from `from` at the start to `to` at the end unless its keys say other.
fn fraction(motion: &SeatMotion, part: SeatPart, from: f32, to: f32, t: f32) -> f32 {
    let mut points: Vec<(f32, Vec3)> = keys(motion, part).map(|k| (k.time, Vec3::X * k.pos[0])).collect();
    if points.first().is_none_or(|p| p.0 > 1e-4) { points.insert(0, (0.0, Vec3::X * from)); }
    if points.last().is_none_or(|p| p.0 < motion.duration - 1e-4) { points.push((motion.duration, Vec3::X * to)); }
    curve(&points, t).x.clamp(0.0, 1.0)
}

/// How far open getting in leaves the door while the seat is taken: its last `door` key, when that
/// is the very end of the motion. Without one the door is shut.
pub(crate) fn resting(motion: &SeatMotion) -> f32 {
    fraction(motion, SeatPart::Door, 0.0, 0.0, motion.duration)
}

/// How many degrees further left than its turn the body is: the `turn` keys' `y`, none at the ends.
fn heading(motion: &SeatMotion, t: f32) -> f32 {
    let mut points: Vec<(f32, Vec3)> = keys(motion, SeatPart::Turn).map(|k| (k.time, Vec3::X * k.pos[1])).collect();
    if points.first().is_none_or(|p| p.0 > 1e-4) { points.insert(0, (0.0, Vec3::ZERO)); }
    if points.last().is_none_or(|p| p.0 < motion.duration - 1e-4) { points.push((motion.duration, Vec3::ZERO)); }
    curve(&points, t).x
}

/// Which way a body faces and its back goes up, as a turn from facing forward upright.
fn facing(front: Vec3, up: Vec3) -> Quat {
    let up = up.normalize_or(Vec3::Z);
    let right = front.cross(up).normalize_or(up.any_orthonormal_vector());
    Quat::from_mat3(&Mat3::from_cols(right, up.cross(right), up))
}

/// The hips' own turn while a body stands facing forward: what [`facing`] leaves out.
fn hips_rest(limbs: &Limbs, standing: &Body) -> Quat {
    let hips = standing.world[limbs.pelvis].rotation;
    let [Some(l), Some(r)] = limbs.legs else { return hips };
    let across = standing.world[r[0]].translation - standing.world[l[0]].translation;
    facing(Vec3::Z.cross(across), Vec3::Z).inverse() * hips
}

/// The hips' turn `t` seconds in, from `from` to `to` through `body`.
fn lying(body: &[BodyKey], rest: Quat, frame: Quat, from: Quat, to: Quat, duration: f32, t: f32) -> Quat {
    let turns = std::iter::once((0.0, from))
        .chain(body.iter().map(|k| (k.time, frame * facing(Vec3::from_array(k.front), Vec3::from_array(k.up)) * rest)))
        .chain(std::iter::once((duration, to)));
    let (mut axes, mut reals) = (Vec::with_capacity(body.len() + 2), Vec::with_capacity(body.len() + 2));
    let mut last = from;
    for (time, q) in turns {
        // The short way from each to the next.
        last = if last.dot(q) < 0.0 { -q } else { q };
        axes.push((time, last.xyz()));
        reals.push((time, Vec3::X * last.w));
    }
    let v = curve(&axes, t);
    Quat::from_xyzw(v.x, v.y, v.z, curve(&reals, t).x).normalize()
}

struct Track {
    at: Vec3,
    /// How much of the seated pose's turn the part has: feet keep theirs while they are planted.
    seated: f32,
    /// How much of the body's further turn it has: none where it keeps to a real pose.
    turned: f32,
}

#[allow(clippy::too_many_arguments)]
fn track(motion: &SeatMotion, part: SeatPart, stand: Vec3, sit: Vec3, own: Vec3, entering: bool, place: &Place, open: f32, t: f32) -> Track {
    let end = |seated: bool| if seated { sit } else { stand };
    let mut points = Vec::new();
    let mut turned = Vec::new();
    let mut rise = 0.0;
    let mut before = 0.0;
    for k in keys(motion, part) {
        let offset = Vec3::from_array(k.pos);
        let free = f32::from(!matches!(k.anchor, SeatAnchor::Standing | SeatAnchor::Seated));
        let (at, seated) = match k.anchor {
            SeatAnchor::Standing => (stand + place.frame * offset, 0.0),
            SeatAnchor::Seated => (sit + place.frame * offset, 1.0),
            SeatAnchor::Body => (own + place.frame * offset, 1.0),
            SeatAnchor::Vehicle => (place.origin + place.frame * offset, 1.0),
            SeatAnchor::Door => ((place.door)(place.origin + place.frame * offset, open), 1.0),
        };
        if t > before && t < k.time {
            let s = (t - before) / (k.time - before);
            let arc = 4.0 * s * (1.0 - s);
            rise = k.lift * arc * arc;
        }
        before = k.time;
        points.push((k.time, at));
        turned.push((k.time, Vec3::new(seated, free, 0.0)));
    }
    if points.first().is_none_or(|p| p.0 > 1e-4) {
        points.insert(0, (0.0, end(!entering)));
        turned.insert(0, (0.0, Vec3::X * f32::from(!entering)));
    }
    if points.last().is_none_or(|p| p.0 < motion.duration - 1e-4) {
        points.push((motion.duration, end(entering)));
        turned.push((motion.duration, Vec3::X * f32::from(entering)));
    }
    let turned = curve(&turned, t).clamp(Vec3::ZERO, Vec3::ONE);
    Track { at: curve(&points, t) + place.frame * Vec3::Z * rise, seated: turned.x, turned: turned.y }
}

/// Turns bone `i` and everything it carries by `turn`, a rotation in the space of the pose.
fn turn(limbs: &Limbs, locals: &mut [Transform], posed: &mut Body, i: usize, turn: Quat) {
    let parent = limbs.parent[i].map_or(Quat::IDENTITY, |p| posed.world[p].rotation);
    locals[i].rotation = (parent.inverse() * turn * posed.world[i].rotation).normalize();
    refresh(limbs, locals, posed, i);
}

fn refresh(limbs: &Limbs, locals: &[Transform], posed: &mut Body, from: usize) {
    let mut moved = vec![false; locals.len()];
    for i in from..locals.len() {
        let carried = i == from || limbs.parent[i].is_some_and(|p| moved[p]);
        if !carried { continue; }
        moved[i] = true;
        posed.world[i] = match limbs.parent[i] {
            Some(p) => after(&posed.world[p], &locals[i]),
            None => locals[i],
        };
    }
}

fn arc(from: Vec3, to: Vec3) -> Quat {
    match (from.try_normalize(), to.try_normalize()) {
        (Some(a), Some(b)) => Quat::from_rotation_arc(a, b),
        _ => Quat::IDENTITY,
    }
}

/// Which way an elbow points for an arm along `axis`: down when it reaches ahead, back when it
/// hangs, always a little out. It swings with the arm from the way arms mostly reach, ahead and
/// out, so the one direction where it could flip is behind the other shoulder.
fn elbow(forward: Vec3, up: Vec3, out: Vec3, axis: Vec3) -> Vec3 {
    arc(forward - up * 0.6 + out * 0.3, axis) * (out * 0.45 - up - forward * 0.35)
}

/// The same for a knee: ahead when standing, up when the leg reaches ahead, and a little out.
fn knee(forward: Vec3, up: Vec3, out: Vec3, axis: Vec3) -> Vec3 {
    arc(forward * 0.5 - up, axis) * (out * 0.2 + forward + up * 0.5)
}

/// The last part of a limb's length, which it only nears: a limb pulled all the way straight
/// snaps its middle joint.
const SOFT: f32 = 0.045;

/// How far a limb `length` long goes toward something `distance` away: all the way until it is
/// nearly straight, then ever slower.
fn stretched(distance: f32, length: f32) -> f32 {
    let last = SOFT * length;
    let over = distance - (length - last);
    if over <= 0.0 { distance } else { length - last * (-over / last).exp() }
}

/// How far the hips move, for each of `legs` (from hip to where its foot goes, and its length)
/// to reach without being pulled straight.
fn give(legs: &[(Vec3, f32)]) -> Vec3 {
    let mut moved = Vec3::ZERO;
    for _ in 0..4 {
        for &(leg, length) in legs {
            let (short, last) = (leg - moved, SOFT * length);
            let over = short.length() - (length - 2.0 * last);
            if over > 0.0 {
                // Starts softly, so the hips never jerk.
                let by = if over < 2.0 * last { over * over / (4.0 * last) } else { over - last };
                moved += short.normalize_or_zero() * by * 0.7;
            }
        }
    }
    moved
}

/// Brings a limb's end to `target`, or as near as its length lets it. The middle joint points
/// the way it does already, swung round toward `bend` by `natural` (0 to 1). Returns how far the
/// end is off.
#[allow(clippy::too_many_arguments)]
fn reach(limbs: &Limbs, locals: &mut [Transform], posed: &mut Body, limb: [usize; 3], target: Vec3, bend: Vec3, natural: f32) -> f32 {
    let at = |posed: &Body, i: usize| posed.world[limb[i]].translation;
    let (root, mid, end) = (at(posed, 0), at(posed, 1), at(posed, 2));
    let along = (end - root).normalize_or_zero();
    let axis = (target - root).normalize_or(along);
    let across = |v: Vec3| (v - axis * v.dot(axis)).normalize_or_zero();
    let bend = across(bend);
    let own = across(arc(along, axis) * ((mid - root) - along * (mid - root).dot(along)));
    let pole = if own == Vec3::ZERO { bend } else {
        Quat::from_axis_angle(axis, own.cross(bend).dot(axis).atan2(own.dot(bend)) * natural) * own
    };
    let (far, length) = (target.distance(root), mid.distance(root) + end.distance(mid));
    let near = root + axis * (far + (stretched(far, length) - far) * natural);
    let (new_mid, new_end) = crate::codemod_anim_ik::solve_two_bone_ik(root, mid, end, near, Some(root + pole * 100.0));
    turn(limbs, locals, posed, limb[0], arc(mid - root, new_mid - root));
    let (mid, end) = (at(posed, 1), at(posed, 2));
    turn(limbs, locals, posed, limb[1], arc(end - mid, new_end - mid));
    at(posed, 2).distance(target)
}

pub(crate) struct Posed {
    /// Every bone's own transform; the root's is in the space of the poses.
    pub locals: Vec<Transform>,
    /// How far open the door is.
    pub open: f32,
    /// How far each part is from where its keys want it: head, hands, feet.
    pub off: [f32; 5],
}

/// How a move began.
#[derive(Clone, Copy)]
pub(crate) struct Start {
    /// Getting in, not out.
    pub entering: bool,
    /// How far open the door was.
    pub open: f32,
}

/// The keys a body follows, and how its hips lie on the way where it does not stay upright along
/// the vehicle.
#[derive(Clone, Copy)]
pub(crate) struct Way<'a> {
    pub motion: &'a SeatMotion,
    pub turns: &'a [BodyKey],
}

/// [`pose_by`] with the hips turned straight from the one pose to the other.
#[cfg(test)]
pub(crate) fn pose(limbs: &Limbs, stand: &[Transform], sit: &[Transform], motion: &SeatMotion,
    start: Start, place: &Place, t: f32) -> Posed
{
    pose_by(limbs, stand, sit, Way { motion, turns: &[] }, start, place, t)
}

/// The pose `t` seconds into `way`, between `stand` and `sit` (bone transforms, the root's in the
/// space of `place`).
pub(crate) fn pose_by(limbs: &Limbs, stand: &[Transform], sit: &[Transform], way: Way,
    start: Start, place: &Place, t: f32) -> Posed
{
    let Way { motion, turns } = way;
    let Start { entering, open } = start;
    let t = t.clamp(0.0, motion.duration);
    let (standing, seated) = (body(limbs, stand), body(limbs, sit));
    let open = fraction(motion, SeatPart::Door, open, 0.0, t);
    let toward = fraction(motion, SeatPart::Turn, f32::from(!entering), f32::from(entering), t);
    let mut locals: Vec<Transform> = stand.iter().zip(sit).map(|(a, b)| Transform {
        translation: a.translation.lerp(b.translation, toward),
        rotation: a.rotation.slerp(b.rotation, toward),
        scale: a.scale.lerp(b.scale, toward),
    }).collect();
    // The hips turn the short way from the one pose to the other. Bone by bone, a quarter turn the
    // poses hold in different bones would add up to the long way round.
    let hips = |b: &Body| b.world[limbs.pelvis].rotation;
    let above = locals[0].rotation.inverse() * hips(&body(limbs, &locals));
    let rest = hips_rest(limbs, &standing);
    let turned = if turns.is_empty() { hips(&standing).slerp(hips(&seated), toward) } else {
        let (from, to) = if entering { (&standing, &seated) } else { (&seated, &standing) };
        lying(turns, rest, place.frame, hips(from), hips(to), motion.duration, t)
    };
    locals[0].rotation = (turned * above.inverse()).normalize();
    let heading = if turns.is_empty() { heading(motion, t) } else { 0.0 };
    let further = |share: f32| Quat::from_axis_angle(place.frame * Vec3::Z, (heading * share).to_radians());
    locals[0].rotation = (further(1.0) * locals[0].rotation).normalize();
    let mut posed = body(limbs, &locals);
    // `own` is where the part is now, and for the hips the straight way to the other pose.
    let goal = |part, posed: &Body| {
        let (a, b) = (standing.part(limbs, part)?, seated.part(limbs, part)?);
        let own = match part {
            SeatPart::Hips => a.translation.lerp(b.translation, toward),
            _ => posed.part(limbs, part)?.translation,
        };
        Some((track(motion, part, a.translation, b.translation, own, entering, place, open, t), a.rotation, b.rotation))
    };
    if let Some((hips, ..)) = goal(SeatPart::Hips, &posed) {
        locals[0].translation += hips.at - posed.world[limbs.pelvis].translation;
        posed = body(limbs, &locals);
    }
    // Both ends of the motion are the real poses; what is worked out between them fades in and out.
    let ends = (t.min(motion.duration - t) / 0.3).clamp(0.0, 1.0);
    let natural = ends * ends * (3.0 - 2.0 * ends);
    // A foot that carries stays where it is: the hips come to it instead.
    let mut legs = Vec::with_capacity(2);
    for (leg, part) in limbs.legs.iter().zip([SeatPart::LeftFoot, SeatPart::RightFoot]) {
        let (Some(leg), Some((goal, ..))) = (leg, goal(part, &posed)) else { continue };
        let [hip, knee, foot] = leg.map(|i| posed.world[i].translation);
        legs.push((goal.at - hip, knee.distance(hip) + foot.distance(knee)));
    }
    let moved = give(&legs) * natural;
    if moved != Vec3::ZERO {
        locals[0].translation += moved;
        posed = body(limbs, &locals);
    }
    let mut off = [0.0; 5];
    if let (Some(head), Some((goal, ..))) = (limbs.head, goal(SeatPart::Head, &posed)) {
        // The whole back shares the bend, the upper bones most of what is left each time.
        for _ in 0..8 {
            for (n, &bone) in limbs.back.iter().enumerate() {
                let from = posed.world[bone].translation;
                let full = arc(posed.world[head].translation - from, goal.at - from);
                let share = 1.0 / (limbs.back.len() - n) as f32;
                turn(limbs, &mut locals, &mut posed, bone, Quat::IDENTITY.slerp(full, share));
            }
        }
        off[0] = posed.world[head].translation.distance(goal.at);
    }
    // The way the hips face. A body that lies down has its own up.
    let up = if turns.is_empty() { place.frame * Vec3::Z } else { turned * rest.inverse() * Vec3::Z };
    let forward = match limbs.legs {
        [Some(l), Some(r)] => up.cross(posed.world[r[0]].translation - posed.world[l[0]].translation).normalize_or(place.frame * Vec3::Y),
        _ => place.frame * Vec3::Y,
    };
    let out = |side: usize| forward.cross(up) * if side == 0 { -1.0 } else { 1.0 };
    for (n, part) in [SeatPart::LeftFoot, SeatPart::RightFoot].into_iter().enumerate() {
        let (Some(leg), Some((goal, stood, sat))) = (limbs.legs[n], goal(part, &posed)) else { continue };
        let bend = knee(forward, up, out(n), goal.at - posed.world[leg[0]].translation);
        off[3 + n] = reach(limbs, &mut locals, &mut posed, leg, goal.at, bend, natural);
        let now = posed.world[leg[2]].rotation;
        let want = if turns.is_empty() { further(goal.turned) * stood.slerp(sat, goal.seated) }
            // The seat's sole is no guide for a foot under a lying body: it stays as the shin has it.
            else { stood.slerp(now, goal.seated) };
        turn(limbs, &mut locals, &mut posed, leg[2], want * now.inverse());
    }
    for (n, part) in [SeatPart::LeftHand, SeatPart::RightHand].into_iter().enumerate() {
        let (Some(arm), Some((goal, ..))) = (limbs.arms[n], goal(part, &posed)) else { continue };
        let bend = elbow(forward, up, out(n), goal.at - posed.world[arm[0]].translation);
        off[1 + n] = reach(limbs, &mut locals, &mut posed, arm, goal.at, bend, natural);
    }
    Posed { locals, open, off }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A plain body: root, hips, three back bones, head, then arms and legs, 1.8 m tall.
    pub(crate) fn person() -> (Limbs, Vec<Transform>) {
        let mut parent = vec![None];
        let mut locals = vec![Transform::IDENTITY];
        let mut add = |p: usize, x: f32, y: f32, z: f32| {
            parent.push(Some(p));
            locals.push(Transform::from_xyz(x, y, z));
            parent.len() - 1
        };
        let pelvis = add(0, 0.0, 0.0, 67.0);
        let spine = add(pelvis, 0.0, 0.0, 8.0);
        let chest = add(spine, 0.0, 0.0, 16.0);
        let neck = add(chest, 0.0, 0.0, 17.0);
        let head = add(neck, 0.0, 0.0, 6.0);
        let mut limb = |from: usize, x: f32, z: f32, a: f32, b: f32| {
            let top = add(from, x, 0.0, z);
            let mid = add(top, 0.0, 0.5, -a);
            [top, mid, add(mid, 0.0, -0.5, -b)]
        };
        let arms = [Some(limb(chest, -13.0, 14.0, 17.0, 18.0)), Some(limb(chest, 13.0, 14.0, 17.0, 18.0))];
        let legs = [Some(limb(pelvis, -7.0, -2.0, 32.0, 29.0)), Some(limb(pelvis, 7.0, -2.0, 32.0, 29.0))];
        (Limbs { parent, pelvis, back: vec![spine, chest, neck], head: Some(head), arms, legs }, locals)
    }

    fn sitting(limbs: &Limbs, stand: &[Transform]) -> Vec<Transform> {
        let mut sit = stand.to_vec();
        for leg in limbs.legs.into_iter().flatten() {
            sit[leg[0]].rotation = Quat::from_rotation_x(1.5);
            sit[leg[1]].rotation = Quat::from_rotation_x(-1.2);
        }
        sit
    }

    fn key(part: SeatPart, time: f32, anchor: SeatAnchor, pos: [f32; 3]) -> SeatKey {
        SeatKey { part, time, anchor, pos, lift: 0.0 }
    }

    fn lengths(limbs: &Limbs, locals: &[Transform]) -> Vec<f32> {
        let world = body(limbs, locals).world;
        limbs.parent.iter().enumerate().filter_map(|(i, p)| Some(world[i].translation.distance(world[(*p)?].translation))).collect()
    }

    #[test]
    fn hips_turn_the_short_way_whichever_bone_holds_the_turn() {
        let (limbs, mut stand) = person();
        // Standing a quarter turn to the right; seated straight, but with the turn split between root and hips.
        let z = |deg: f32| Quat::from_rotation_z(deg.to_radians());
        stand[0].rotation = z(-84.0);
        for split in [0.0, 60.0, 110.0, 170.0, -110.0] {
            let mut sit = sitting(&limbs, &stand);
            sit[0].rotation = z(split);
            sit[limbs.pelvis].rotation = z(-split);
            for entering in [true, false] {
                let motion = SeatMotion { duration: 1.0, keys: Vec::new() };
                let door = |p: Vec3, _: f32| p;
                let place = Place { origin: Vec3::ZERO, frame: Quat::IDENTITY, door: &door };
                let (mut total, mut last) = (0.0_f32, None::<f32>);
                for i in 0..=60 {
                    let posed = pose(&limbs, &stand, &sit, &motion, Start { entering, open: 0.0 }, &place, i as f32 / 60.0);
                    let across = body(&limbs, &posed.locals).world[limbs.pelvis].rotation * Vec3::X;
                    let now = across.y.atan2(across.x).to_degrees();
                    if let Some(was) = last { total += ((now - was + 540.0).rem_euclid(360.0) - 180.0).abs(); }
                    last = Some(now);
                }
                assert!((total - 84.0).abs() < 1.0, "split {split}, entering {entering}: turned {total} degrees");
            }
        }
    }

    #[test]
    fn a_body_hanging_upside_down_crawls_out_and_stands_up() {
        let (limbs, stand) = person();
        // The car lies on its roof: its up is the ground's down.
        let frame = Quat::from_rotation_y(std::f32::consts::PI);
        let mut sit = sitting(&limbs, &stand);
        sit[0] = Transform { translation: Vec3::new(30.0, 0.0, 110.0), rotation: frame, scale: Vec3::ONE };
        let turn = |time: f32, front: [f32; 3], up: [f32; 3]| BodyKey { time, front, up };
        // On hands and knees, head out to the car's right (the ground's left).
        let turns = [turn(0.7, [0.7, 0.7, 0.0], [0.0, 0.7, 0.7]), turn(1.3, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), turn(2.0, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])];
        // Head, hands and feet go along with the body: without keys each would go its own straight way from the
        // seat to where it stands, and bend the back and the knees after it.
        let parts = [SeatPart::Head, SeatPart::LeftHand, SeatPart::RightHand, SeatPart::LeftFoot, SeatPart::RightFoot];
        let keys = parts.into_iter().flat_map(|part| [0.24, 2.7].map(|time| key(part, time, SeatAnchor::Body, [0.0; 3]))).collect();
        let motion = SeatMotion { duration: 3.0, keys };
        let door = |p: Vec3, _: f32| p;
        let place = Place { origin: Vec3::Z * 100.0, frame, door: &door };
        let at = |t: f32| pose_by(&limbs, &stand, &sit, Way { motion: &motion, turns: &turns }, Start { entering: false, open: 0.0 }, &place, t);
        let world = |t: f32| body(&limbs, &at(t).locals).world;
        let up = |w: &[Transform]| (w[limbs.back[2]].translation - w[limbs.pelvis].translation).normalize();
        assert!(up(&world(0.0)).z < -0.99, "starts as it hangs");
        assert!(up(&world(1.6)).dot(Vec3::NEG_X) > 0.95, "lies with its head outward: {}", up(&world(1.6)));
        assert!(up(&world(3.0)).z > 0.99, "ends on its feet");
        let real = body(&limbs, &sit).world;
        for (a, b) in world(0.0).iter().zip(&real) {
            assert!(a.translation.distance(b.translation) < 0.01 && a.rotation.angle_between(b.rotation) < 0.01);
        }
        let own = lengths(&limbs, &stand);
        let mut last: Option<(f32, Vec<Transform>)> = None;
        // Uneven frames: no jump, no stretch, and the same pose whatever came before.
        let mut t = 0.0_f32;
        for i in 0.. {
            let now = world(t);
            for (a, b) in lengths(&limbs, &at(t).locals).iter().zip(&own) { assert!((a - b).abs() < 0.05, "{t}: {a} for {b}"); }
            if let Some((was, before)) = &last {
                for (a, b) in now.iter().zip(before) {
                    let speed = a.translation.distance(b.translation) / (t - was);
                    assert!(speed < 700.0, "{t}: {speed} units a second");
                }
            }
            last = Some((t, now));
            if t >= 3.0 { break; }
            t = (t + [0.007, 0.016, 0.033][i % 3]).min(3.0);
        }
    }

    #[test]
    fn a_body_turns_further_between_two_real_poses() {
        let (limbs, stand) = person();
        let turn = |time: f32, y: f32| key(SeatPart::Turn, time, SeatAnchor::Vehicle, [0.0, y, 0.0]);
        let motion = SeatMotion { duration: 2.0, keys: vec![
            turn(0.6, 90.0), turn(1.4, 90.0),
            key(SeatPart::Hips, 1.0, SeatAnchor::Standing, [0.0; 3]),
            key(SeatPart::LeftFoot, 1.0, SeatAnchor::Standing, [0.0; 3]),
            key(SeatPart::RightFoot, 1.0, SeatAnchor::Body, [0.0; 3]),
        ] };
        let door = |p: Vec3, _: f32| p;
        let place = Place { origin: Vec3::ZERO, frame: Quat::IDENTITY, door: &door };
        let at = |t: f32| body(&limbs, &pose(&limbs, &stand, &stand, &motion, Start { entering: true, open: 0.0 }, &place, t).locals).world;
        let rest = body(&limbs, &stand).world;
        let yaw = |i: usize, t: f32| (at(t)[i].rotation * rest[i].rotation.inverse() * Vec3::X).angle_between(Vec3::X).to_degrees();
        for t in [0.0, 2.0] { assert!(yaw(limbs.pelvis, t) < 0.1); }
        assert!((yaw(limbs.pelvis, 1.0) - 90.0).abs() < 0.1);
        assert!((at(1.0)[limbs.pelvis].rotation * rest[limbs.pelvis].rotation.inverse() * Vec3::X).distance(Vec3::Y) < 1e-3, "left is counterclockwise from above");
        let [left, right] = limbs.legs.map(|l| l.unwrap()[2]);
        assert!(yaw(left, 1.0) < 0.1, "a foot still in its real pose stays as it is");
        assert!((yaw(right, 1.0) - 90.0).abs() < 0.1, "one the keys carry goes along");
    }

    #[test]
    fn from_the_other_side_everything_is_mirrored() {
        let (limbs, stand) = person();
        let sit = sitting(&limbs, &stand);
        let motion = SeatMotion { duration: 1.5, keys: vec![
            key(SeatPart::Turn, 0.7, SeatAnchor::Vehicle, [0.4, 30.0, 0.0]),
            key(SeatPart::Hips, 0.7, SeatAnchor::Standing, [-9.0, 6.0, -4.0]),
            key(SeatPart::RightFoot, 0.7, SeatAnchor::Standing, [5.0, -20.0, 30.0]),
            key(SeatPart::LeftHand, 0.7, SeatAnchor::Vehicle, [-14.0, 18.0, 70.0]),
        ] };
        let other = mirrored(&motion);
        assert_eq!(mirrored(&other).keys, motion.keys);
        let door = |p: Vec3, _: f32| p;
        let place = Place { origin: Vec3::ZERO, frame: Quat::IDENTITY, door: &door };
        for t in [0.2, 0.7, 1.1] {
            let a = body(&limbs, &pose(&limbs, &stand, &sit, &motion, Start { entering: true, open: 0.0 }, &place, t).locals).world;
            let b = body(&limbs, &pose(&limbs, &stand, &sit, &other, Start { entering: true, open: 0.0 }, &place, t).locals).world;
            let [left, right] = [0, 1].map(|s| [limbs.arms[s].unwrap()[2], limbs.legs[s].unwrap()[2]]);
            for (i, j) in left.into_iter().zip(right).chain([(limbs.pelvis, limbs.pelvis)]) {
                let (p, q) = (a[i].translation, b[j].translation);
                assert!((p * Vec3::new(-1.0, 1.0, 1.0)).distance(q) < 0.05, "{t}: {p:?} {q:?}");
            }
        }
    }

    #[test]
    fn a_limb_slows_down_before_it_is_straight() {
        let mut last = 0.0;
        for n in 0..=200 {
            let at = stretched(n as f32, 100.0);
            assert!(at >= last && at - last <= 1.001 && at <= 100.0, "{n}: {last} to {at}");
            last = at;
        }
        assert_eq!(stretched(90.0, 100.0), 90.0);
    }

    #[test]
    fn hips_come_along_when_a_foot_is_too_far_away() {
        let down = Vec3::new(0.0, 0.0, -1.0);
        assert_eq!(give(&[(down * 80.0, 100.0), (down * 85.0, 100.0)]), Vec3::ZERO);
        let moved = give(&[(down * 120.0, 100.0)]);
        assert!((down * 120.0 - moved).length() < 100.0 && moved.x == 0.0, "{moved}");
        let mut last = 0.0;
        for n in 0..300 {
            let now = give(&[(down * (80.0 + n as f32 * 0.1), 100.0)]).length();
            assert!(now >= last && now - last < 0.11, "{n}: {last} to {now}");
            last = now;
        }
    }

    #[test]
    fn a_planted_foot_stays_put_under_hips_that_go_too_far() {
        let (limbs, stand) = person();
        let motion = SeatMotion { duration: 2.0, keys: vec![
            key(SeatPart::Hips, 1.0, SeatAnchor::Standing, [40.0, 0.0, 10.0]),
            key(SeatPart::LeftFoot, 1.9, SeatAnchor::Standing, [0.0; 3]),
        ] };
        let place = Place { origin: Vec3::ZERO, frame: Quat::IDENTITY, door: &|p, _| p };
        let foot = limbs.legs[0].unwrap()[2];
        let start = body(&limbs, &stand).world[foot].translation;
        for n in 24..=96 {
            let at = body(&limbs, &pose(&limbs, &stand, &stand, &motion, Start { entering: true, open: 0.0 }, &place, n as f32 / 60.0).locals).world[foot].translation;
            assert!(at.distance(start) < 1.0, "{n}: {}", at.distance(start));
        }
    }

    #[test]
    fn a_door_stays_open_only_when_the_last_moment_says_so() {
        let door = |time: f32, x: f32| key(SeatPart::Door, time, SeatAnchor::Vehicle, [x, 0.0, 0.0]);
        let left = |keys: Vec<SeatKey>| resting(&SeatMotion { duration: 2.0, keys });
        assert_eq!(left(vec![]), 0.0);
        assert_eq!(left(vec![door(0.5, 1.0), door(1.5, 1.0)]), 0.0);
        assert_eq!(left(vec![door(0.5, 1.0), door(2.0, 0.0)]), 0.0);
        assert_eq!(left(vec![door(0.5, 1.0), door(2.0, 0.8)]), 0.8);
    }

    #[test]
    fn the_ends_are_the_real_poses_and_no_bone_changes_length() {
        let (limbs, mut stand) = person();
        stand[0].translation = Vec3::new(-120.0, 10.0, 0.0);
        stand[0].rotation = Quat::from_rotation_z(-1.5);
        let mut sit = sitting(&limbs, &stand);
        sit[0] = Transform::from_xyz(-30.0, 20.0, -35.0);
        let motion = SeatMotion { duration: 1.4, keys: vec![
            key(SeatPart::Hips, 0.7, SeatAnchor::Vehicle, [-60.0, 20.0, 50.0]),
            key(SeatPart::Head, 0.7, SeatAnchor::Vehicle, [-65.0, 40.0, 85.0]),
            key(SeatPart::RightFoot, 0.4, SeatAnchor::Vehicle, [-40.0, 50.0, 15.0]),
            key(SeatPart::LeftHand, 0.4, SeatAnchor::Vehicle, [-70.0, 60.0, 60.0]),
        ] };
        let place = Place { origin: Vec3::ZERO, frame: Quat::IDENTITY, door: &|p, _| p };
        let normal = lengths(&limbs, &stand);
        for (entering, first, last) in [(true, &stand, &sit), (false, &sit, &stand)] {
            for (t, want) in [(0.0, first), (1.4, last)] {
                let got = body(&limbs, &pose(&limbs, &stand, &sit, &motion, Start { entering, open: 0.0 }, &place, t).locals).world;
                for (i, (a, b)) in got.iter().zip(&body(&limbs, want).world).enumerate() {
                    assert!(a.translation.distance(b.translation) < 0.2, "bone {i} at {t}: {:?} {:?}", a.translation, b.translation);
                }
            }
            for n in 0..=84 {
                let p = pose(&limbs, &stand, &sit, &motion, Start { entering, open: 0.0 }, &place, n as f32 / 60.0);
                for (a, b) in lengths(&limbs, &p.locals).iter().zip(&normal) {
                    assert!((a - b).abs() < 0.01, "a bone went from {b} to {a}");
                }
            }
        }
    }

    #[test]
    fn a_planted_foot_and_a_hand_on_the_door_stay_put() {
        let (limbs, stand) = person();
        let mut sit = sitting(&limbs, &stand);
        sit[0] = Transform::from_xyz(40.0, 0.0, -30.0);
        let motion = SeatMotion { duration: 1.0, keys: vec![
            key(SeatPart::Hips, 0.6, SeatAnchor::Standing, [12.0, 0.0, -8.0]),
            key(SeatPart::LeftFoot, 0.6, SeatAnchor::Standing, [0.0; 3]),
            key(SeatPart::LeftHand, 0.2, SeatAnchor::Door, [-10.0, 22.0, 95.0]),
            key(SeatPart::LeftHand, 0.6, SeatAnchor::Door, [-10.0, 22.0, 95.0]),
            key(SeatPart::Door, 0.2, SeatAnchor::Vehicle, [0.0; 3]),
            key(SeatPart::Door, 0.6, SeatAnchor::Vehicle, [1.0, 0.0, 0.0]),
        ] };
        let door = |p: Vec3, open: f32| p + Vec3::X * 10.0 * open;
        let place = Place { origin: Vec3::ZERO, frame: Quat::IDENTITY, door: &door };
        let foot = body(&limbs, &stand).world[limbs.legs[0].unwrap()[2]].translation;
        for n in 12..=36 {
            let p = pose(&limbs, &stand, &sit, &motion, Start { entering: true, open: 0.0 }, &place, n as f32 / 60.0);
            let world = body(&limbs, &p.locals).world;
            assert!(world[limbs.legs[0].unwrap()[2]].translation.distance(foot) < 0.05, "the foot slid");
            let hand = world[limbs.arms[0].unwrap()[2]].translation;
            assert!(hand.distance(door(Vec3::new(-10.0, 22.0, 95.0), p.open)) < 0.05, "the hand left the door: {hand:?}");
        }
    }

    #[test]
    fn elbows_and_knees_point_naturally_and_never_jump() {
        let (f, u, out) = (Vec3::Y, Vec3::Z, Vec3::X);
        assert!(elbow(f, u, out, -u).normalize().y < -0.6);
        assert!(elbow(f, u, out, f).normalize().z < -0.6);
        assert!(knee(f, u, out, -u).normalize().y > 0.6);
        assert!(knee(f, u, out, f).normalize().z > 0.6);
        let mut last: Option<(Vec3, Vec3)> = None;
        for n in 0..=120 {
            let a = -0.6 + n as f32 * 0.025;
            let axis = Vec3::new(0.15, a.sin(), -a.cos());
            let now = elbow(f, u, out, axis).normalize();
            let now = (now, knee(f, u, out, axis).normalize());
            if let Some((elbow, knee)) = last {
                assert!(now.0.angle_between(elbow) < 0.12 && now.1.angle_between(knee) < 0.12, "jump at {n}");
            }
            last = Some(now);
        }
    }

    #[test]
    fn a_curve_holds_between_equal_keys_and_never_overshoots() {
        let points = [(0.0, Vec3::ZERO), (0.3, Vec3::X), (0.6, Vec3::X), (1.0, Vec3::X * 3.0)];
        for n in 0..=100 {
            let v = curve(&points, n as f32 / 100.0).x;
            assert!((0.0..=3.0).contains(&v));
            if (30..=60).contains(&n) { assert!((v - 1.0).abs() < 1e-5); }
        }
    }
}
