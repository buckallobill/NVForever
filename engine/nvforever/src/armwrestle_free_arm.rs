//! The wrestlers' free (left) arms at the arm-wrestling table: while the
//! right hands are clasped (`armwrestle_arm`), the left hand lies flat on the table on the
//! wrestler's own side, a little to the left of the right elbow, fingers towards the
//! opponent, the elbow out to the left [design: the free hand braced on the table, as
//! arm wrestlers brace; the chair's sitting pose leaves it on the lap]. Posed over the
//! seated pose by the same weight as the right arm, after the upper body has leaned in.

use crate::limbs::ActorRig;
use bevy::prelude::*;

/// Two-bone reach: the elbow and the hand for a shoulder `s`, elbow `e0` and hand `h0`
/// (their lengths kept), the hand going to `target` (as near as the arm reaches) and the
/// elbow bent towards `pole`.
pub(crate) fn solve(s: Vec3, e0: Vec3, h0: Vec3, target: Vec3, pole: Vec3) -> (Vec3, Vec3) {
    let (a, b) = (e0.distance(s), h0.distance(e0));
    let d = target - s;
    let dir = d.normalize_or(Vec3::Y);
    let dist = d.length().clamp((a - b).abs() + 1e-3, a + b - 1e-3);
    let cos = ((a * a + dist * dist - b * b) / (2.0 * a * dist)).clamp(-1.0, 1.0);
    let side = (pole - dir * pole.dot(dir)).normalize_or(dir.any_orthonormal_vector());
    let e = s + (dir * cos + side * (1.0 - cos * cos).sqrt()) * a;
    (e, s + dir * dist)
}

/// The world transform of node `e` from the rig's root down, or `None` when `e` is not
/// under `root`.
pub(crate) fn world_of(e: Entity, root: Entity, parents: &Query<&ChildOf>, transforms: &Query<&mut Transform>, globals: &Query<&GlobalTransform>) -> Option<GlobalTransform> {
    let mut chain = Vec::new();
    let mut at = e;
    while at != root {
        chain.push(at);
        at = parents.get(at).ok()?.parent();
        if chain.len() > 64 {
            return None;
        }
    }
    // The player root can move this Update, before transform propagation.
    let mut g = if let Ok(parent) = parents.get(root) {
        globals.get(parent.parent()).ok()?.mul_transform(*transforms.get(root).ok()?)
    } else {
        GlobalTransform::from(*transforms.get(root).ok()?)
    };
    for c in chain.iter().rev() {
        g = g.mul_transform(*transforms.get(*c).ok()?);
    }
    Some(g)
}

pub(crate) fn rot(g: &GlobalTransform) -> Quat {
    g.to_scale_rotation_translation().1
}


/// An arm's bones: upper arm, forearm, hand, the fingers (index to little, knuckle to tip;
/// the first bones measure the hand's length and frame) and the thumb (base to tip)
/// [observed: the human skeleton's node names].
struct ArmNames {
    upper: &'static str,
    fore: &'static str,
    hand: &'static str,
    fingers: [[&'static str; 3]; 4],
    thumb: [&'static str; 3],
}
const LEFT: ArmNames = ArmNames {
    upper: "Bip01 L UpperArm",
    fore: "Bip01 L Forearm",
    hand: "Bip01 L Hand",
    fingers: [
        ["Bip01 L Finger1", "Bip01 L Finger11", "Bip01 L Finger12"],
        ["Bip01 L Finger2", "Bip01 L Finger21", "Bip01 L Finger22"],
        ["Bip01 L Finger3", "Bip01 L Finger31", "Bip01 L Finger32"],
        ["Bip01 L Finger4", "Bip01 L Finger41", "Bip01 L Finger42"],
    ],
    thumb: ["Bip01 L Thumb1", "Bip01 L Thumb11", "Bip01 L Thumb12"],
};
const RIGHT: ArmNames = ArmNames {
    upper: "Bip01 R UpperArm",
    fore: "Bip01 R Forearm",
    hand: "Bip01 R Hand",
    fingers: [
        ["Bip01 R Finger1", "Bip01 R Finger11", "Bip01 R Finger12"],
        ["Bip01 R Finger2", "Bip01 R Finger21", "Bip01 R Finger22"],
        ["Bip01 R Finger3", "Bip01 R Finger31", "Bip01 R Finger32"],
        ["Bip01 R Finger4", "Bip01 R Finger41", "Bip01 R Finger42"],
    ],
    thumb: ["Bip01 R Thumb1", "Bip01 R Thumb11", "Bip01 R Thumb12"],
};
/// Each finger joint's bend towards the palm, radians [design: a hand at rest on a table,
/// the fingers nearly straight, the tips just touching].
const REST_CURL: [f32; 3] = [0.12, 0.18, 0.12];
/// Where each thumb segment points flat on the table, in the hand's frame (along, thumb
/// side, palm) [design: out to the side and forward, lying down].
const THUMB_DIRS: [[f32; 3]; 3] = [[0.5, 0.75, 0.45], [0.75, 0.6, 0.25], [0.9, 0.4, 0.15]];
/// Where the palm's middle lies on the table, from the table's middle: back towards the
/// wrestler and out to the left, game units [design: beside the right elbow, which is
/// about 8 back from the middle, `armwrestle_arm::ELBOW_IN`].
const BACK: f32 = 9.0;
const OUT: f32 = 14.0;
/// The palm's skin under the hand bone's line (wrist to knuckles), game units: the hand
/// bone lies this far over the table top for the palm to lie on it [observed: the male
/// left hand's skin (meshes\characters\_male\lefthand.nif, the vertices weighted to
/// Bip01 L Hand, in its bind space): the palm side reaches 2.8 to 3.2 from the line
/// between the wrist and the knuckles; 3.0 lets the palm's middle just touch].
const PALM_DEPTH: f32 = 3.0;
/// The left hand's palm height above the wood in the fillet view, a little lower than the
/// right's (the hand read as hovering) [design].
const LEFT_PALM_DEPTH: f32 = 2.2;
/// The fingers' turn inwards from straight towards the opponent, radians [design: about
/// 25 degrees, the hand angled in as it lies].
const TURN_IN: f32 = 0.45;
/// The palm's middle from the wrist, as a share of the knuckles' distance [design].
const PALM_MID: f32 = 0.6;

/// Lays wrestler `root`'s left hand flat on the table: `top` over the middle of the table's
/// top (Bevy; its height is not used, the palm goes onto `TABLE_TOP_Z`), `toward` the level
/// direction to the opponent, by `w`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn brace(root: Entity, rig: &ActorRig, top: Vec3, toward: Vec3, w: f32, parents: &Query<&ChildOf>, transforms: &mut Query<&mut Transform>, globals: &Query<&GlobalTransform>) -> Result<(), &'static str> {
    if w <= 0.0 {
        return Ok(());
    }
    let left = Vec3::Y.cross(toward).normalize_or(Vec3::X);
    let along_w = (toward * TURN_IN.cos() - left * TURN_IN.sin()).normalize();
    let palm_mid = Vec3::new(top.x, fnv_game::armwrestle_table::TABLE_TOP_Z + PALM_DEPTH, top.z) - toward * BACK + left * OUT;
    // The elbow out to the left and a little back and down, as a braced arm bends.
    let pole = left - toward * 0.4 - Vec3::Y * 0.3;
    let r = lay_hand(root, rig, &LEFT, HandPose::Rest, palm_mid, along_w, pole, |_| w, parents, transforms, globals)?;
    // Now and then: how near the wrist comes to its spot (an arm too short leaves the hand
    // over the table).
    if LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed).is_multiple_of(240) {
        info!("arm wrestle free hand: {root:?} weight {w:.2} shoulder {:.0?} wrist to {:.1?} reached {:.1?} (short {:.1}), palm side {}", r.shoulder, r.wrist, r.reached, r.reached.distance(r.wrist), if r.measured { "measured" } else { "not found" });
    }
    Ok(())
}

/// How [`lay_hand`] came out.
struct Laid {
    shoulder: Vec3,
    wrist: Vec3,
    reached: Vec3,
    measured: bool,
    /// The weight it was laid by.
    w: f32,
    /// The shoulder's distance to the wrist's spot, and the arm's length.
    span: (f32, f32),
}

fn palm_axes(knuckles: &[Vec3], thumb: Vec3, rest: bool) -> Option<(Vec3, Vec3, f32)> {
    let k = knuckles.iter().sum::<Vec3>() / knuckles.len() as f32;
    let a = k.try_normalize()?;
    // The thumb base sits below the palm. For fillet measure the plane
    // across the knuckles and use the thumb only to choose the radial side.
    let across = if rest { thumb } else { *knuckles.first()? - *knuckles.last()? };
    let mut side = (across - a * across.dot(a)).try_normalize()?;
    if side.dot(thumb) < 0.0 {
        side = -side;
    }
    Some((a, side, k.length() * PALM_MID))
}

fn hand_rotation(a: Vec3, p: Vec3, along: Vec3, palm: Vec3) -> Quat {
    let basis = |x: Vec3, normal: Vec3| {
        let y = normal.cross(x).normalize();
        let m = Mat3::from_cols(x, y, x.cross(y));
        debug_assert!((m.determinant() - 1.0).abs() < 1e-4);
        m
    };
    Quat::from_mat3(&(basis(along, palm) * basis(a, p).transpose())).normalize()
}

/// The spread hand's angle between neighbouring fingers [design: wide, about 20 degrees;
/// the five gaps of `minigames::GAP_AT` lie on that fan].
pub(crate) const SPLAY: f32 = 20.0 * std::f32::consts::PI / 180.0;
/// The spread thumb's first segment, radians from the fingers' direction towards the thumb's
/// side [design: the owner's drawing: leaving the palm's side diagonally, about 45 degrees up
/// and out on the screen, towards the fingers rather than straight sideways; seen from the
/// low camera that takes about 38 here (30 was a little closed, 45 rendered 60 on the screen)].
pub(crate) const THUMB_BASE: f32 = 38.0 * std::f32::consts::PI / 180.0;
/// The thumb's middle and tip joints bend it by these, radians [design: the owner: "lain
/// straight, not curled": none, all three segments run along the one 45 degree line].
const THUMB_BEND: [f32; 2] = [0.0, 0.0];
/// How far the thumb's segments slope towards the table (the share of each direction along the
/// palm side) [design: small; [`keep_above_table`] holds the joints out of the wood anyway].
const THUMB_SLOPE: f32 = 0.12;
/// How high every thumb joint stays above the table top, game units [design: the thumb's
/// half thickness and a little skin].
const THUMB_CLEAR: f32 = 0.8;
/// A gripping finger's bend at each joint (knuckle, middle, tip), radians [design: a closed
/// fist, 70 to 90 degrees a joint].
pub(crate) const GRIP_CURL: [f32; 3] = [1.35, 1.5, 1.3];

/// How far the spread hand's straight fingers slope towards the table, radians [design: the
/// palm is `PALM_DEPTH` above the wood, the finger tips rest on it].
const FINGER_PRESS: f32 = 0.1;

/// The direction of finger `i` (0 index to 3 little) of the spread hand, in the hand's
/// (along, thumb side) plane: the fan centred on the middle.
pub(crate) fn finger_angle(i: usize) -> f32 {
    // The index stands only half a splay out from the middle finger (the owner: it went too far
    // towards the thumb); the other three keep the fan.
    if i == 0 {
        return finger_angle(1) + SPLAY / 2.0;
    }
    (1.5 - i as f32) * SPLAY
}

fn digit_dirs(a: Vec3, side: Vec3, p: Vec3, i: usize, grip: bool) -> [Vec3; 3] {
    if i == 4 {
        let thumb = if grip {
            // Wrapped over the curled fingers: out, then across the palm, the tip across.
            [[0.5, 0.55, 0.65], [0.35, 0.2, 0.95], [-0.1, -0.7, 0.7]]
        } else {
            // Diagonally out by `THUMB_BASE`, then bending back towards the index at each joint
            // (`THUMB_BEND`), lying on the table: sloping down a little more at each joint
            // (towards the palm side, which faces the wood), so the pad rests on it.
            let mut angle = THUMB_BASE;
            [(0.0_f32, THUMB_SLOPE), (THUMB_BEND[0], THUMB_SLOPE), (THUMB_BEND[1], THUMB_SLOPE)].map(|(bend, down)| {
                angle -= bend;
                [angle.cos(), angle.sin(), down]
            })
        };
        return thumb.map(|[x, y, z]| (a * x + side * y + p * z).normalize());
    }
    let angle = if grip { 0.0 } else { finger_angle(i) };
    // Spread, the fingers are straight and press a little towards the table (the palm side).
    let press = if grip { 0.0 } else { FINGER_PRESS };
    let ray = (a * angle.cos() + side * angle.sin()) * press.cos() + p * press.sin();
    let mut flex = 0.0_f32;
    let curl = if grip { GRIP_CURL } else { [0.0; 3] };
    curl.map(|bend| {
        flex += bend;
        ray * flex.cos() + p * flex.sin()
    })
}

// Swing the measured shaft, retaining bind roll. Limit the correction in
// the joint's parent frame, never the accumulated hand-space rotation.
fn joint_rotation(rest: Quat, shaft: Vec3, target: Vec3, limit: f32) -> Quat {
    let swing = Quat::from_rotation_arc(rest * shaft, target);
    let angle = swing.angle_between(Quat::IDENTITY);
    let bounded = if angle > limit { Quat::IDENTITY.slerp(swing, limit / angle) } else { swing };
    (bounded * rest).normalize()
}

/// Turn the segment directions `dirs` of a digit (`lens`: their lengths; `p`: the unit direction
/// towards the table, in the same frame; `start`: the height of the digit's base above the
/// table) up where they would put a joint or the tip lower than `min` above it: the segment's
/// direction keeps its heading and gets the slope that ends it at `min` (at most 17 degrees up,
/// never steeper down than asked).
fn keep_above_table(mut dirs: [Vec3; 3], lens: [f32; 3], p: Vec3, start: f32, min: f32) -> [Vec3; 3] {
    let mut h = start;
    for (d, len) in dirs.iter_mut().zip(lens) {
        let down = d.dot(p);
        if len > 1e-4 {
            let allowed = ((h - min) / len).clamp(-0.3, 1.0);
            if down > allowed {
                let flat = (*d - p * down).try_normalize().unwrap_or(*d);
                *d = flat * (1.0 - allowed * allowed).sqrt() + p * allowed;
            }
        }
        h -= len * d.dot(p);
    }
    dirs
}

/// Where the hand's origin is above the table, and the palm's direction towards it with the
/// hand's scale, for keeping a digit out of the table ([`keep_above_table`]).
type Ground = (f32, Vec3, f32);

fn pose_digit(rig: &ActorRig, chain: &[&str; 3], dirs: [Vec3; 3], thumb: bool, ground: Option<Ground>, transforms: &mut Query<&mut Transform>) {
    let [Some(base), Some(mid), Some(end)] = chain.map(|name| rig.skel.by_name.get(name).copied()) else { return };
    let skel = &rig.skel;
    let limits = if thumb { [2.4, 1.6, 1.5] } else { [std::f32::consts::FRAC_PI_2, 1.92, 1.4] };
    // A leaf without an end marker continues the incoming bind ray.
    let axes: [Vec3; 3] = std::array::from_fn(|j| {
        let rest = skel.locals[[base, mid, end][j]];
        let child = match j {
            0 => Some(mid),
            1 => Some(end),
            _ => skel.parents.iter().position(|&b| b == Some(end)),
        };
        child.map_or_else(|| rest.rotation.inverse() * rest.translation, |c| skel.locals[c].translation)
    });
    let dirs = match ground {
        Some((height, p, scale)) => {
            let start = height - skel.locals[base].translation.dot(p) * scale;
            keep_above_table(dirs, axes.map(|a| a.length() * scale), p, start, THUMB_CLEAR)
        }
        None => dirs,
    };
    let mut parent = Quat::IDENTITY;
    for (j, bone) in [base, mid, end].into_iter().enumerate() {
        let rest = skel.locals[bone];
        let Some(shaft) = axes[j].try_normalize() else { return };
        let q = joint_rotation(rest.rotation, shaft, parent.inverse() * dirs[j], limits[j]);
        let Ok(mut tr) = transforms.get_mut(rig.nodes[bone]) else { return };
        tr.rotation = q;
        parent = (parent * q).normalize();
    }
}

enum HandPose {
    Rest,
    /// Flat on the table, the hand's origin this high above it.
    Spread(f32),
    Grip(Vec3),
}

/// How much longer the knife arm is made while the fillet table's camera is up. The arm
/// itself is not drawn (only the fist is), and the fist stands high above the table, far
/// from the shoulder: a body-length arm fell short of the handle and dragged the knife off
/// its gap with it.
const KNIFE_ARM_STRETCH: f32 = 1.5;

/// Lengthens the arm `names` by `k` times its bind pose: the forearm and the hand sit `k`
/// times as far from their parents.
fn stretch_arm(rig: &ActorRig, names: &ArmNames, k: f32, transforms: &mut Query<&mut Transform>) {
    for name in [names.fore, names.hand] {
        let Some(&i) = rig.skel.by_name.get(name) else { continue };
        let (Some(&node), Some(bind)) = (rig.nodes.get(i), rig.skel.locals.get(i)) else { continue };
        if let Ok(mut t) = transforms.get_mut(node) {
            t.translation = bind.translation * k;
        }
    }
}

/// Reuse the measured palm frame and two-bone reach for both fillet hands.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fillet_hands(
    root: Entity, rig: &ActorRig, palm: Vec3, grip: Vec3, forward: Vec3, handle: Vec3,
    parents: &Query<&ChildOf>, transforms: &mut Query<&mut Transform>, globals: &Query<&GlobalTransform>,
) -> Option<(Entity, GlobalTransform, Vec3)> {
    let left = Vec3::Y.cross(forward);
    lay_hand(root, rig, &LEFT, HandPose::Spread(LEFT_PALM_DEPTH), palm + Vec3::Y * LEFT_PALM_DEPTH, forward,
        left * 0.12 - forward - Vec3::Y * 0.35, |_| 1.0, parents, transforms, globals).ok()?;
    // The fist closed round the handle (`handle`: its axis, from the blade up to the
    // pommel; `grip`: the middle of the fist). The fingers wrap about that axis: they run
    // across it, the palm normal across both. Keep the elbow low and outside the gap row.
    let across = (left + forward * 0.45).normalize();
    let along = (across - handle * across.dot(handle)).try_normalize()?;
    let normal = handle.cross(along);
    stretch_arm(rig, &RIGHT, KNIFE_ARM_STRETCH, transforms);
    let right = lay_hand(root, rig, &RIGHT, HandPose::Grip(normal), grip - normal * PALM_DEPTH, along,
        -left * 2.0 - Vec3::Y * 0.9 - forward * 0.2, |_| 1.0, parents, transforms, globals).ok()?;
    let hand = *rig.nodes.get(*rig.skel.by_name.get(RIGHT.hand)?)?;
    Some((hand, world_of(hand, root, parents, transforms, globals)?, right.reached - right.wrist))
}

/// Lays the hand of arm `names` with its palm's middle at `palm_mid` (Bevy) and
/// its fingers along `along_w` (level), the elbow bent towards `pole`; by the weight
/// `w(reach)` gives for how far the arm reaches past the wrist's spot (the arm's length
/// less the shoulder's distance to it; below zero it cannot).
#[allow(clippy::too_many_arguments)]
fn lay_hand(
    root: Entity,
    rig: &ActorRig,
    names: &ArmNames,
    pose: HandPose,
    palm_mid: Vec3,
    along_w: Vec3,
    pole: Vec3,
    w: impl Fn(f32) -> f32,
    parents: &Query<&ChildOf>,
    transforms: &mut Query<&mut Transform>,
    globals: &Query<&GlobalTransform>,
) -> Result<Laid, &'static str> {
    let node = |name: &str| rig.skel.names.iter().position(|n| n.as_deref() == Some(name)).and_then(|i| rig.nodes.get(i).copied());
    let (Some(upper), Some(fore), Some(hand)) = (node(names.upper), node(names.fore), node(names.hand)) else { return Err("no arm") };
    let above = parents.get(upper).map_err(|_| "the arm hangs from nothing")?.parent();
    let gp = world_of(above, root, parents, transforms, globals).ok_or("the arm is not under the body")?;
    let local = |e: Entity| transforms.get(e).copied().map_err(|_| "a bone has no transform");
    let (lu, lf, lh) = (local(upper)?, local(fore)?, local(hand)?);
    let gu = gp.mul_transform(lu);
    let gf = gu.mul_transform(lf);
    let gh = gf.mul_transform(lh);
    let (s, e0, h0) = (gu.translation(), gf.translation(), gh.translation());
    if s.distance(e0) < 1e-3 || e0.distance(h0) < 1e-3 {
        return Err("the arm has no length");
    }
    // The hand's own frame, in its local space: along (wrist to the knuckles' middle), and
    // the palm's normal: of the two normals to along and the thumb, the side the fingers
    // curl to [observed: the bind pose's middle finger tip lies 1.1 to the palm side of the
    // knuckles' line, lefthand.nif]; with straight fingers, the side the seated pose turns
    // down (the hand rests palm down on the lap [observed: the chair's sitting idle]).
    let at = |e: Entity| -> Option<Vec3> {
        (parents.get(e).ok()?.parent() == hand).then_some(())?;
        if matches!(pose, HandPose::Rest) {
            Some(transforms.get(e).ok()?.translation)
        } else {
            let i = rig.nodes.iter().position(|&b| b == e)?;
            Some(rig.skel.locals.get(i)?.translation)
        }
    };
    let knuckles: Vec<Vec3> = names.fingers.iter().filter_map(|f| node(f[0]).and_then(at)).collect();
    let frame = if knuckles.len() >= 2 {
        node(names.thumb[0]).and_then(at).and_then(|t| {
            let (a, t, reach) = palm_axes(&knuckles, t, matches!(pose, HandPose::Rest))?;
            let n = t.cross(a).try_normalize()?;

            // The idle's curl can change sign. Use handedness for fillet
            // so straightening the fingers never flips a palm over.
            let p = match pose {
                HandPose::Spread(_) => -n,
                HandPose::Grip(_) => n,
                HandPose::Rest => match curl_tip(&names.fingers[1].map(node), transforms).map(|v| v.dot(n)) {
                    Some(c) if c.abs() > 0.2 => n * c.signum(),
                    _ if (rot(&gh) * n).y < 0.0 => n,
                    _ => -n,
                },
            };
            Some((a, p, reach, t))
        })
    } else {
        None
    };
    let scale = if matches!(pose, HandPose::Rest) { 1.0 } else { gh.to_scale_rotation_translation().0.x.abs() };
    let reach = frame.map_or(0.0, |f| f.2 * scale);
    let wrist = palm_mid - along_w * reach;
    let length = s.distance(e0) + e0.distance(h0);
    let span = s.distance(wrist);
    let w = w(length - span).clamp(0.0, 1.0);
    let laid = |reached: Vec3| Laid { shoulder: s, wrist, reached, measured: frame.is_some(), w, span: (span, length) };
    if w <= 0.0 {
        return Ok(laid(h0));
    }
    let (e, h) = solve(s, e0, h0, wrist, pole);
    // The upper arm and the forearm turned to reach there (as `armwrestle_arm::Arm::apply`).
    let rp = rot(&gp);
    let ru = rp * lu.rotation;
    let du = Quat::from_rotation_arc((e0 - s).normalize(), (e - s).normalize_or(Vec3::NEG_Y));
    let ru2 = du * ru;
    let lu2 = (rp.inverse() * ru2).normalize();
    let cf = du * (h0 - e0);
    let df = Quat::from_rotation_arc(cf.normalize(), (h - e).normalize_or(Vec3::Y));
    let mut lf2 = (ru2.inverse() * df * ru2 * lf.rotation).normalize();
    let palm_w = if let HandPose::Grip(normal) = pose { normal } else { Vec3::NEG_Y };
    if let Some((_, p, _, _)) = frame.filter(|_| !matches!(pose, HandPose::Rest)) {
        // Pronation belongs on the forearm. Rotate about the solved shaft,
        // leaving the elbow and wrist fixed, before solving residual wrist bend.
        let hand_index = *rig.skel.by_name.get(names.hand).ok_or("missing hand bind frame")?;
        let bind = rig.skel.locals[hand_index].rotation;
        let fore = ru2 * lf2;
        let axis = (h - e).normalize();
        let roll = forearm_roll(axis, fore * bind * p, palm_w);
        lf2 = (ru2.inverse() * roll * fore).normalize();
    }
    let (u2, f2) = (lu.rotation.slerp(lu2, w), lf.rotation.slerp(lf2, w));
    if let Ok(mut t) = transforms.get_mut(upper) {
        t.rotation = u2;
    }
    if let Ok(mut t) = transforms.get_mut(fore) {
        t.rotation = f2;
    }
    // The hand flat, palm down, fingers along `along_w`.
    if let Some((a, p, _, thumb_side)) = frame {
        let world = hand_rotation(a, p, along_w, palm_w);
        let fore_w = rp * u2 * f2;
        let to = (fore_w.inverse() * world).normalize();
        if let Ok(mut tr) = transforms.get_mut(hand) {
            tr.rotation = lh.rotation.slerp(to, w);
        }
        // The fingers laid out nearly straight along the hand, keeping their own spread,
        // and the thumb out to its own side: turning about along x palm bends towards the
        // palm.
        let bend = a.cross(p).normalize();
        if matches!(pose, HandPose::Rest) {
            for f in names.fingers {
                let bones = f.map(node);
                let Some(first) = bones[0] else { continue };
                let Ok(l0) = transforms.get(first).copied() else { continue };
                let spread = l0.rotation * Vec3::X;
                let straight = (spread - p * spread.dot(p)).normalize_or(a);
                let dirs = REST_CURL.iter().scan(0.0, |sum, c| {
                    *sum += c;
                    Some(Quat::from_axis_angle(bend, *sum) * straight)
                });
                lay(&bones, dirs, w, transforms);
            }
            let dirs = THUMB_DIRS.iter().map(|d| (a * d[0] + thumb_side * d[1] + p * d[2]).normalize());
            lay(&names.thumb.map(node), dirs, w, transforms);
        } else {
            let grip = matches!(pose, HandPose::Grip(_));
            for (i, chain) in names.fingers.iter().chain([&names.thumb]).enumerate() {
                let dirs = digit_dirs(a, thumb_side, p, i, grip);
                // The left hand's thumb lies on the table: keep its joints out of the wood.
                let ground = match pose {
                    HandPose::Spread(height) if i == 4 => Some((height, p, scale)),
                    _ => None,
                };
                pose_digit(rig, chain, dirs, i == 4, ground, transforms);
            }
        }
    }
    Ok(laid(h))
}

fn forearm_roll(axis: Vec3, from: Vec3, to: Vec3) -> Quat {
    let project = |v: Vec3| (v - axis * axis.dot(v)).try_normalize();
    let (Some(a), Some(b)) = (project(from), project(to)) else { return Quat::IDENTITY };
    let angle = axis.dot(a.cross(b)).atan2(a.dot(b));
    Quat::from_axis_angle(axis, angle)
}

/// Where a resting hand's palm lies, from the table's middle: back towards its wrestler,
/// and out to its own side, game units [design: forearms laid on the top, the hands in
/// front of the chest and turned in towards each other, about 8 inside the near edge (the
/// edge 20.9 from the middle, `armwrestle_table`); the elbows off the edge either side].
const REST_BACK: f32 = 13.0;
const REST_OUT: f32 = 5.0;
/// A resting hand's fingers turned in from pointing at the opponent, radians [design:
/// about 50 degrees, the forearms angled in].
const REST_TURN: f32 = 0.9;
/// How long the resting pose takes to come on once a body sits (after its sitting-down
/// clip), and to go if it is not getting up, seconds [design].
const REST_EASE: f32 = 0.5;
/// How much the arm may lack of reaching its spot before the resting hand lets go, and
/// over how much more it goes, game units [design: getting up, the hands stay on the top,
/// pushing off, until the shoulder has risen away from them, then lift with the body].
const REST_SLACK: f32 = 1.0;
const REST_FADE: f32 = 5.0;

/// Where a body on one of the table's seats is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    /// Sitting down (its getting-on clip playing).
    Entering,
    Seated,
    /// Getting up (its getting-off clip playing).
    Leaving,
}

/// What [`rest`] keeps from frame to frame, per seat.
#[derive(Default)]
pub struct Rest {
    w: [f32; 2],
    /// The player was seated on that seat (so "on, not seated" is getting up).
    player_seated: [bool; 2],
    phase: [Option<Phase>; 2],
}

/// The table, its seats and the player's place (the resources [`rest`] reads).
type Seats<'w> = (Option<Res<'w, nvf_play::armwrestle::ArmTable>>, Option<Res<'w, nvf_play::sim::SimState>>, Option<Res<'w, nvf_play::furniture::PlayerSeat>>, Option<Res<'w, crate::player_body::PlayerBody>>);

/// The bodies that may sit on a seat: the rig, its furniture, its place, and whether it is
/// another player's puppet.
type SeatBodies = (Entity, &'static ActorRig, Option<&'static crate::furniture::OnFurniture>, &'static GlobalTransform, Has<crate::coop::Puppet>);

/// Each frame, before the match poses the arms (`armwrestle_arm::arms`, which blends from
/// this): a body on one of the arm-wrestling table's seats rests both forearms on the top.
/// The chairs stand 35 from the table's middle for the wrestlers' arms to meet, where the
/// game stands them 57 to 60 from such a table [observed, `armwrestle_table::SEAT_OFFSET`];
/// that close the chair's own sitting and getting-up clips, made for a table that far, put
/// the forearms through the top (hands on the lap under it) [observed: in a run, the player's
/// Pip-Boy through the top waiting on the card and getting up]. Getting up, the hands stay on the top while the arms reach it and let go as the
/// body rises away.
#[allow(clippy::too_many_arguments)]
pub fn rest(
    time: Res<Time>,
    (table, sim, seat, body): Seats,
    rigs: Query<SeatBodies>,
    parents: Query<&ChildOf>,
    globals: Query<&GlobalTransform>,
    mut transforms: Query<&mut Transform>,
    mut st: Local<Rest>,
) {
    let dt = time.delta_secs();
    let (Some(table), Some(sim)) = (table, sim) else { return };
    let at = |r: Option<fnv_sim::FormId>| r.and_then(|r| sim.world.peek(r)).map(|s| nvf_play::space::to_bevy(s.pos));
    let (Some(mid), Some(p0), Some(p1)) = (at(table.table), at(table.stools[0]), at(table.stools[1])) else {
        *st = Rest::default();
        return;
    };
    let player = seat.as_deref().filter(|s| s.hold.is_some()).and_then(|s| s.on.map(|on| (on, s.seated)));
    let top = fnv_game::armwrestle_table::TABLE_TOP_Z;
    for k in 0..2 {
        let Some(stool) = table.stools[k] else { continue };
        let (seat_at, other) = if k == 0 { (p0, p1) } else { (p1, p0) };
        let mut toward = other - seat_at;
        toward.y = 0.0;
        let Some(toward) = toward.try_normalize() else { continue };
        // Who is on it, and where in sitting.
        let found: Option<((Entity, ActorRig), Phase)> = if let Some((_, seated)) = player.filter(|(on, _)| *on == stool.0) {
            let was = std::mem::replace(&mut st.player_seated[k], seated);
            let phase = if seated {
                Phase::Seated
            } else if was || st.phase[k] == Some(Phase::Leaving) {
                Phase::Leaving
            } else {
                Phase::Entering
            };
            body.as_deref().and_then(|b| b.third_rig()).map(|r| (r, phase))
        } else {
            st.player_seated[k] = false;
            rigs.iter()
                .find_map(|(e, r, on, _, _)| {
                    let on = on.filter(|o| o.furniture() == stool.0 && o.seated())?;
                    let phase = if on.getting_off() {
                        Phase::Leaving
                    } else if on.on() {
                        Phase::Seated
                    } else {
                        Phase::Entering
                    };
                    Some(((e, r.clone()), phase))
                })
                // Another player's puppet on it (co-op): seated while near enough, the
                // reach letting go as it gets up.
                .or_else(|| {
                    rigs.iter()
                        .filter(|(_, _, _, _, puppet)| *puppet)
                        .map(|(e, r, _, g, _)| (e, r, Vec2::new(g.translation().x - seat_at.x, g.translation().z - seat_at.z).length()))
                        .filter(|(_, _, d)| *d < 40.0)
                        .min_by(|a, b| a.2.total_cmp(&b.2))
                        .map(|(e, r, _)| ((e, r.clone()), Phase::Seated))
                })
        };
        let Some(((root, rig), phase)) = found else {
            st.w[k] = 0.0;
            st.phase[k] = None;
            continue;
        };
        if st.phase[k] != Some(phase) {
            info!("arm wrestle rest: seat {k} {phase:?}, weight {:.2}", st.w[k]);
            st.phase[k] = Some(phase);
        }
        // Coming on once seated; held while getting up (the reach lets go); going while
        // sitting down.
        st.w[k] = match phase {
            Phase::Seated => (st.w[k] + dt / REST_EASE).min(1.0),
            Phase::Leaving => st.w[k],
            Phase::Entering => (st.w[k] - dt / REST_EASE).max(0.0),
        };
        let x = st.w[k];
        let w = x * x * (3.0 - 2.0 * x);
        if w <= 0.0 {
            continue;
        }
        let left = Vec3::Y.cross(toward).normalize_or(Vec3::X);
        for (names, side) in [(&LEFT, 1.0), (&RIGHT, -1.0)] {
            let out = left * side;
            let palm_mid = Vec3::new(mid.x, top + PALM_DEPTH, mid.z) - toward * REST_BACK + out * REST_OUT;
            let along_w = (toward * REST_TURN.cos() - out * REST_TURN.sin()).normalize();
            let pole = out - toward * 0.2 - Vec3::Y * 0.6;
            let by_reach = |r: f32| {
                let f = ((r + REST_SLACK) / REST_FADE).clamp(0.0, 1.0);
                w * f * f * (3.0 - 2.0 * f)
            };
            match lay_hand(root, &rig, names, HandPose::Rest, palm_mid, along_w, pole, by_reach, &parents, &mut transforms, &globals) {
                Ok(r) => {
                    if REST_LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed).is_multiple_of(120) {
                        info!("arm wrestle rest: seat {k} {} {phase:?} weight {:.2} span {:.1} of {:.1}, wrist off {:.1}", names.hand, r.w, r.span.0, r.span.1, r.reached.distance(r.wrist));
                    }
                }
                Err(why) => {
                    if REST_LOGGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed).is_multiple_of(120) {
                        warn!("arm wrestle rest: seat {k} {}: {why}", names.hand);
                    }
                }
            }
        }
    }
}

/// Calls of [`rest`]'s hands, for its occasional log line.
static REST_LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Calls to [`brace`], for its occasional log line.
static LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A finger's tip in the hand's space: the chain's three bones and the last one's length
/// taken as the middle one's (each bone's child is offset along its +X).
fn curl_tip(bones: &[Option<Entity>; 3], transforms: &Query<&mut Transform>) -> Option<Vec3> {
    let l: Vec<Transform> = bones.iter().map(|b| b.and_then(|b| transforms.get(b).ok().copied())).collect::<Option<_>>()?;
    let last = l[2].translation.length();
    Some(l[0].transform_point(l[1].transform_point(l[2].transform_point(Vec3::X * last))))
}

/// Point each bone of a chain hung from the hand (each running along its own +X [observed:
/// the finger bones' children are offset only in X, as in the other arm poses]) along its
/// direction in the hand's space, by `w`.
fn lay(bones: &[Option<Entity>; 3], dirs: impl Iterator<Item = Vec3>, w: f32, transforms: &mut Query<&mut Transform>) {
    let mut parent = Quat::IDENTITY;
    for (bone, dir) in bones.iter().zip(dirs) {
        let Some(bone) = *bone else { return };
        let Ok(mut tr) = transforms.get_mut(bone) else { return };
        let now = parent * tr.rotation;
        let to = Quat::from_rotation_arc((now * Vec3::X).normalize_or(Vec3::X), dir) * now;
        let local = (parent.inverse() * to).normalize();
        tr.rotation = tr.rotation.slerp(local, w);
        parent *= tr.rotation;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotated_bind_axes_keep_the_palm_down_and_digits_straight() {
        let bind = Quat::from_euler(EulerRot::XYZ, 1.1, -0.8, 0.6);
        let knuckles = [3.0, 1.0, -1.0, -3.0].map(|x| bind * Vec3::new(x, 8.0, 0.0));
        let (a, side, reach) = palm_axes(&knuckles, bind * Vec3::new(4.0, 2.0, -2.0), false).unwrap();
        let palm = a.cross(side).normalize();
        for yaw in [0.0, 1.3, -2.6] {
            let forward = Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
            let left = Vec3::Y.cross(forward);
            let shoulder = left * 9.0 - forward * 32.0 + Vec3::Y * 20.0;
            let elbow = shoulder - Vec3::Y * 26.0;
            let wrist = Vec3::Y * PALM_DEPTH - forward * (7.0 + reach);
            let pole = left * 0.12 - forward - Vec3::Y * 0.35;
            let (e, h) = solve(shoulder, elbow, elbow + forward * 24.0, wrist, pole);
            assert!(h.distance(wrist) < 1e-4);
            assert!((h - e).normalize().dot(forward) > 0.9);
            let rotation = hand_rotation(a, palm, forward, Vec3::NEG_Y);
            assert!((rotation * palm).distance(Vec3::NEG_Y) < 1e-5);
            assert!((rotation * side).distance(forward.cross(Vec3::Y)) < 1e-5);
            let mut previous: Option<Vec3> = None;
            for i in 0..4 {
                let dirs = digit_dirs(a, side, palm, i, false);
                if let Some(last) = previous {
                    // The index stands 10 degrees from the middle finger, the others a splay apart.
                    let want = if i == 1 { 10.0 } else { 20.0 };
                    assert!((last.angle_between(dirs[0]).to_degrees() - want).abs() < 0.01);
                }
                previous = Some(dirs[0]);
                for ray in dirs {
                    let q = joint_rotation(bind, Vec3::Y, ray, 0.5);
                    assert!(q.angle_between(bind) <= 0.5);
                    assert!((rotation * q * Vec3::Y).dot(forward) > 0.85);
                    let y = (rotation * q * Vec3::Y).y;
                    assert!((-0.11..=0.0).contains(&y), "{y}");
                }
            }
        }
    }

    #[test]
    fn spread_thumb_lies_straight_along_one_line_out_from_the_fingers() {
        let (a, side, p) = (Vec3::Y, Vec3::X, Vec3::Z);
        let thumb = digit_dirs(a, side, p, 4, false);
        // The angle of each segment from the fingers' direction, towards the thumb's side.
        let at = |d: Vec3| d.dot(side).atan2(d.dot(a)).to_degrees();
        for d in thumb {
            assert!((at(d) - THUMB_BASE.to_degrees()).abs() < 0.01, "{}", at(d));
            assert!((33.0..=43.0).contains(&at(d)));
        }
        // No bend at the middle and the tip joint (the slope to the wood alone, a few degrees).
        for pair in thumb.windows(2) {
            assert!(pair[0].angle_between(pair[1]).to_degrees() < 4.0);
        }
        // On or just above the table (the palm side faces the wood), never under the palm.
        for t in thumb {
            assert!((0.05..0.35).contains(&t.dot(p)), "{}", t.dot(p));
        }
        assert!((SPLAY.to_degrees() - 20.0).abs() < 1e-3);
        assert_eq!(THUMB_BEND, [0.0, 0.0]);
    }

    #[test]
    fn thumb_joints_and_tip_stay_above_the_table() {
        let (a, side, p) = (Vec3::Y, Vec3::X, Vec3::Z);
        let dirs = digit_dirs(a, side, p, 4, false);
        for lens in [[3.0, 2.5, 2.0], [4.0, 3.5, 3.0]] {
            // The hand's origin height above the table less how far the thumb's base hangs from
            // the palm plane: from just clear of the table to well above it.
            for start in [0.9, 1.2, 1.6, 2.2, 3.0] {
                let out = keep_above_table(dirs, lens, p, start, THUMB_CLEAR);
                let mut h = start;
                for (d, len) in out.iter().zip(lens) {
                    assert!((d.length() - 1.0).abs() < 1e-4);
                    h -= len * d.dot(p);
                    assert!(h >= THUMB_CLEAR - 1e-3, "start {start} lens {lens:?}: {h}");
                }
                // Out from the palm all the same, and only lifted, never pushed down further.
                for (o, d) in out.iter().zip(dirs) {
                    assert!(o.dot(p) <= d.dot(p) + 1e-5);
                    assert!(o.dot(side) > 0.3);
                }
            }
        }
        // High enough above the table, the asked slope stays as it is.
        assert_eq!(keep_above_table(dirs, [3.0, 2.5, 2.0], p, 20.0, THUMB_CLEAR), dirs);
    }

    #[test]
    fn index_stands_half_a_splay_from_the_middle_finger() {
        let gap = (finger_angle(0) - finger_angle(1)).to_degrees();
        assert!((gap - 10.0).abs() < 1e-3, "{gap}");
        for i in 1..3 {
            assert!(((finger_angle(i) - finger_angle(i + 1)).to_degrees() - 20.0).abs() < 1e-3);
        }
    }

    #[test]
    fn spread_fingers_are_straight_and_the_thumb_lies_to_the_side_down_on_the_table() {
        let (a, side, p) = (Vec3::Y, Vec3::X, Vec3::Z);
        for i in 0..4 {
            let dirs = digit_dirs(a, side, p, i, false);
            // No bend at any joint, and no curl under the palm.
            for pair in dirs.windows(2) {
                assert!(pair[0].angle_between(pair[1]) < 1e-4);
            }
            for d in dirs {
                assert!((0.0..0.12).contains(&d.dot(p)), "{}", d.dot(p));
            }
        }
        let index = digit_dirs(a, side, p, 0, false);
        let thumb = digit_dirs(a, side, p, 4, false);
        for (t, i) in thumb.iter().zip(&index) {
            // Level with or below the palm plane (p faces the table).
            assert!(t.dot(p) >= i.dot(p));
        }
        // Its first segment lies further out to the side than the index finger's.
        assert!(thumb[0].dot(side) > index[0].dot(side));
        // The tip is no higher than the base (the slope towards the wood is the same all along).
        assert!(thumb[2].dot(p) >= thumb[0].dot(p) - 1e-5);
    }

    #[test]
    fn right_fist_closes_each_finger_joint_70_to_90_degrees() {
        for c in GRIP_CURL {
            assert!((70.0..=90.0).contains(&c.to_degrees()), "{c}");
        }
        for i in 0..4 {
            let dirs = digit_dirs(Vec3::Y, Vec3::X, Vec3::Z, i, true);
            let mut before = Vec3::Y;
            for (d, c) in dirs.iter().zip(GRIP_CURL) {
                assert!((before.angle_between(*d) - c).abs() < 1e-4);
                before = *d;
            }
            // Each curls into the palm side.
            assert!(dirs[0].z > 0.9);
        }
        // The thumb wraps over the fingers: palm side, then across.
        let thumb = digit_dirs(Vec3::Y, Vec3::X, Vec3::Z, 4, true);
        assert!(thumb[1].z > 0.8 && thumb[2].x < 0.0);
    }

    #[test]
    fn grip_bends_toward_palm_and_joint_limits_reject_reversal() {
        let dirs = digit_dirs(Vec3::Y, Vec3::X, Vec3::Z, 1, true);
        let mut parent = Quat::IDENTITY;
        for (ray, limit) in dirs.into_iter().zip([1.6, 1.92, 1.4]) {
            let q = joint_rotation(Quat::IDENTITY, Vec3::Y, parent.inverse() * ray, limit);
            assert!(q.angle_between(Quat::IDENTITY) <= limit);
            parent *= q;
            assert!((parent * Vec3::Y).distance(ray) < 1e-5);
            let reversed = joint_rotation(Quat::IDENTITY, Vec3::Y, Vec3::NEG_Y, limit);
            assert!((reversed.angle_between(Quat::IDENTITY) - limit).abs() < 1e-4);
        }
        let roll = forearm_roll(Vec3::NEG_Z, Vec3::X, Vec3::NEG_Y);
        assert!((roll * Vec3::NEG_Z).distance(Vec3::NEG_Z) < 1e-5);
        assert!((roll * Vec3::X).distance(Vec3::NEG_Y) < 1e-5);
    }

    #[test]
    fn the_free_hand_lies_on_the_wrestlers_own_left() {
        // Facing -Z (Bevy forward), the left is -X.
        let toward = Vec3::NEG_Z;
        let left = Vec3::Y.cross(toward);
        assert!((left - Vec3::NEG_X).length() < 1e-6);
        // The fingers point mostly at the opponent, turned in (to the right).
        let along = (toward * TURN_IN.cos() - left * TURN_IN.sin()).normalize();
        assert!(along.dot(toward) > 0.85 && along.x > 0.0);
    }
}
