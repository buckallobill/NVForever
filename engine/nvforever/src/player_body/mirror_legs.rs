//! A movement clip mirrored left for right, but for the arms, for the third-person body
//! motion (`third_motion.rs`; docs/design/player-body.md §1.4a.5) [design].
//!
//! The original's clips for going left are not all mirror images of those for going right:
//! the unarmed walk and run left (`locomotion\male\mtleft.kf`, `mtfastleft.kf`, and the
//! women's) turn `Bip01 NonAccum` a quarter turn and run ahead that way, where the right ones
//! step sideways with the body square [observed: `fnvtool actor locomotion --samples`,
//! animation.md §9.6]. With the motion on and no weapon drawn, the third-person body going to
//! the left plays the clips of the mirrored way ([`mirrored_clip`]) where its own clip to the
//! left is no mirror image of its clip to the right ([`hips_apart`] over [`NOT_MIRRORED`]); a
//! set whose left clip already is one (the limping, sneaking and child clips, every weapon's
//! own) plays its own:
//!
//! - **Mirrored, half a cycle on**: the accumulation root's travel, the hips (`Bip01
//!   NonAccum`, `Bip01 Pelvis`), the legs, and the middle of the upper body hanging from the
//!   hips (`Bip01 Spine` up to `Bip01 Head`), so the chest turns into the step and the head
//!   looks ahead as the clip's own do, the other way. A node's pose goes to its partner on
//!   the other side (`Bip01 L Thigh` to `Bip01 R Thigh`; a node on the middle, as `Bip01
//!   Pelvis`, to itself), reflected through the body's middle: the plane x = 0 of the bind
//!   pose, which stands facing +Y. In its parent's frame a turn `r` becomes `Fₚᵀ r F` and a
//!   place `t` becomes `Fₚᵀ t`, where a node's `F = Bᵀ S B'` takes its bind turn `B`
//!   through the reflection `S` to its partner's `B'`; the accumulation root, which the
//!   animator holds at the identity, is the model's own frame (its `F` is `S`). Mirrored
//!   legs put the other foot ahead, and half a cycle on the same foot is ahead again: a
//!   gait's mirror image half a cycle later is the clip itself where the gait is symmetric
//!   (the forward run), so a clip and its mirror cross-fade without a skipped step. The
//!   footfall keys go with the legs.
//! - **As they are**: the clavicles, the arms, the hands and the fingers keep the clip's own
//!   tracks, unmirrored and on their own side, at the clip's own times. With a weapon drawn
//!   the rig mirrors nothing (`player_body`): under the mirrored chest the arms' own tracks
//!   swung the weapon across the body toward the step [design: NVForever's test screenshots, 2026-12-08].
//!
//! Every clip of a blend going to the left is mirrored so (the forward clip too), so the
//! blend is the mirror image of the one going to the right; a set that plays its own left
//! clip plays its own forward clip too.

use bevy::math::{Mat3, Quat, Vec2, Vec3};
use fnv_nif::anim::{Channel, Key, KeyKind, Keys, TransformTrack};
use nvf_assets::actor::PreparedSkeleton;
use nvf_assets::anim_play::Clip;
use std::sync::Arc;

/// Samples a second at which the mirrored tracks are taken as linear keys.
const RESAMPLE_RATE: f32 = 60.0;

/// A node with no partner of its own counts as on the body's middle within this far of
/// it, units of the bind pose.
const MIDDLE: f32 = 0.5;

/// A left clip whose hips face on average more than this many degrees from those of the
/// right clip mirrored ([`hips_apart`]) is no mirror image of it: going left, the
/// third-person body plays the right one mirrored [design: half the quarter turn of the clips
/// that need it]. Measured on the original's clips [observed: `fnvtool actor locomotion
/// --samples`, `Bip01 NonAccum`'s yaw, the left clip's mean against 180° less the right
/// one's]: `mtleft.kf` 85°, `mtfastleft.kf` 91° (the men's and the women's); `2hmfastleft.kf`
/// 29° (its run right turns the hips 29° toward the step, its run left keeps them square);
/// the other weapons' runs 5°, every walk 5° (`h2hleft.kf` too); the child's, limping
/// (`locomotion\hurt\`), sneaking and swimming clips under 1°.
pub(super) const NOT_MIRRORED: f32 = 45.0;

/// Times over a clip at which [`hips_apart`] takes the hips' facing.
const FACING_SAMPLES: usize = 16;

/// How far apart, degrees, the hips of `left` face on average from those of `right`
/// mirrored left for right: the facing of `Bip01 NonAccum` (its turn since the bind pose
/// applied to +Y, the accumulation root it hangs from held at the identity as the animator
/// holds it) averaged over each clip, the right's reflected through the body's middle (the
/// module notes). `None` when the skeleton has no `Bip01 NonAccum` or a clip turns it not.
pub(super) fn hips_apart(left: &Clip, right: &Clip, skel: &PreparedSkeleton) -> Option<f32> {
    let hips = index(skel, "Bip01 NonAccum")?;
    let forward = Mat3::from_quat(skel.bind_world.get(hips)?.to_scale_rotation_translation().1).transpose() * Vec3::Y;
    let facing = |clip: &Clip| -> Option<Vec2> {
        let (_, track) = clip.tracks.iter().find(|(n, _)| index(skel, n) == Some(hips))?;
        let (start, len) = (clip.start, clip.length());
        let sum: Vec3 = (0..FACING_SAMPLES).filter_map(|k| track.rotation_at(start + len * k as f32 / FACING_SAMPLES as f32)).map(|q| quat(q) * forward).sum();
        Some(sum.truncate()).filter(|v| v.length() > 0.0)
    };
    let (l, r) = (facing(left)?, facing(right)?);
    Some(l.angle_to(Vec2::new(-r.x, r.y)).abs().to_degrees())
}

/// `clip` mirrored left for right, but for the arms (the module notes). `None` when the
/// skeleton has no pelvis, the sides' hierarchies differ or the clip has no length.
pub(super) fn mirrored_clip(clip: &Clip, skel: &PreparedSkeleton) -> Option<Clip> {
    let s = Mat3::from_diagonal(Vec3::new(-1.0, 1.0, 1.0));
    let n = skel.names.len();
    let pelvis = index(skel, "Bip01 Pelvis")?;
    let accum = clip.accum_root.as_deref().and_then(|r| index(skel, r));
    let (start, len) = (clip.start, clip.length());
    if len <= 0.0 {
        return None;
    }
    let bind = |i: usize| skel.bind_world.get(i).map_or(Mat3::IDENTITY, |m| Mat3::from_quat(m.to_scale_rotation_translation().1));
    // Each node's partner on the other side: by name, or itself on the middle.
    let partner = |i: usize| -> Option<usize> {
        let name = skel.names.get(i)?.as_deref()?;
        match other_side(name) {
            Some(other) => index(skel, &other),
            None => (i == 0 || skel.bind_world.get(i).is_none_or(|m| m.translation.x.abs() <= MIDDLE)).then_some(i),
        }
    };
    let parent = |i: usize| skel.parents.get(i).copied().flatten();
    // The mirrored nodes: below the waist (the pelvis, what hangs from it and what it hangs
    // from), and on the middle what hangs from a mirrored node (a skeleton lists a node's
    // parent before it).
    let mut mirrored = vec![false; n];
    for i in 1..n {
        let lower = i == pelvis || below(skel, i, pelvis) || below(skel, pelvis, i);
        mirrored[i] = if lower { partner(i).is_some() } else { partner(i) == Some(i) && parent(i).is_some_and(|p| mirrored[p]) };
    }
    let reflect = |i: usize, j: usize| if i == 0 || Some(i) == accum { s } else { bind(i).transpose() * s * bind(j) };
    let half = 0.5 * len;
    let later = |t: f32| start + (t - start + half).rem_euclid(len);
    let steps = ((len * RESAMPLE_RATE).ceil() as usize).max(2);
    let times: Vec<f32> = (0..=steps).map(|k| start + len * k as f32 / steps as f32).collect();

    let mut tracks = Vec::with_capacity(clip.tracks.len());
    for (name, track) in &clip.tracks {
        let Some(b) = index(skel, name).filter(|&b| mirrored[b]) else {
            tracks.push((name.clone(), track.clone()));
            continue;
        };
        let to = partner(b)?;
        let (from_parent, to_parent) = (parent(b).unwrap_or(0), parent(to).unwrap_or(0));
        if partner(from_parent) != Some(to_parent) {
            return None;
        }
        let (fp, fb) = (reflect(from_parent, to_parent), reflect(b, to));
        // −F is a turn: Fₚᵀ r F = (−Fₚ)ᵀ r (−F).
        let (a, c) = (Quat::from_mat3(&-fp).conjugate(), Quat::from_mat3(&-fb));
        let into_parent = fp.transpose();
        let track = TransformTrack {
            translation: resampled(&track.translation, &times, &later, |t| (into_parent * Vec3::from_array(t)).to_array()),
            rotation: turns(track, &times, &later, |q| a * q * c),
            euler: None,
            scale: resampled(&track.scale, &times, &later, |v| v),
            // A turn added each cycle after the keyed one: seen from the mirrored side.
            per_cycle: track.per_cycle.map(|d| wxyz(c.conjugate() * quat(d) * c)),
        };
        tracks.push((skel.names[to].clone().unwrap_or_default(), Arc::new(track)));
    }
    let mut text_keys: Vec<(f32, String)> = clip.text_keys.iter().map(|(t, k)| if footfall(k) { (start + (t - start - half).rem_euclid(len), other_foot(k)) } else { (*t, k.clone()) }).collect();
    text_keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(Clip {
        name: clip.name.clone(),
        start,
        stop: clip.stop,
        frequency: clip.frequency,
        cycle_type: clip.cycle_type,
        tracks,
        priorities: clip.priorities.clone(),
        skipped: clip.skipped,
        accum_root: clip.accum_root.clone(),
        text_keys,
        visibility: clip.visibility.clone(),
        emitters: clip.emitters.clone(),
        materials: clip.materials.clone(),
        free: clip.free.clone(),
        free_visibility: clip.free_visibility.clone(),
        head_track: clip.head_track.clone(),
        lights: clip.lights.clone(),
    })
}

fn quat([w, x, y, z]: [f32; 4]) -> Quat {
    Quat::from_xyzw(x, y, z, w)
}

fn wxyz(q: Quat) -> [f32; 4] {
    [q.w, q.x, q.y, q.z]
}

fn key<const N: usize>(time: f32, value: [f32; N]) -> Key<N> {
    Key { time, value, forward: [0.0; N], backward: [0.0; N], tbc: [0.0; 3] }
}

/// Linear quaternion keys from `(time, turn)`, each on the same side as the last.
fn continuous(turns: impl Iterator<Item = (f32, Quat)>) -> Vec<Key<4>> {
    let mut keys: Vec<Key<4>> = Vec::new();
    for (t, mut q) in turns {
        if keys.last().is_some_and(|k| quat(k.value).dot(q) < 0.0) {
            q = -q;
        }
        keys.push(key(t, wxyz(q)));
    }
    keys
}

/// `c` taken through `f` at `later` of each of `times`, as linear keys; through `f` alone
/// when it does not change.
fn resampled<const N: usize>(c: &Channel<N>, times: &[f32], later: &impl Fn(f32) -> f32, f: impl Fn([f32; N]) -> [f32; N]) -> Channel<N> {
    if !c.is_animated() {
        return Channel::Static(c.sample(0.0).map(f));
    }
    Channel::Keys(Keys { kind: KeyKind::Linear, keys: times.iter().filter_map(|&t| Some(key(t, f(c.sample(later(t))?)))).collect() })
}

/// The turns of `track` (its Euler keys, else its rotation) taken through `f` at `later` of
/// each of `times`, as linear keys; through `f` alone when they do not change.
fn turns(track: &TransformTrack, times: &[f32], later: &impl Fn(f32) -> f32, f: impl Fn(Quat) -> Quat) -> Channel<4> {
    if track.euler.is_none() && !track.rotation.is_animated() {
        return Channel::Static(track.rotation.sample(0.0).map(|q| wxyz(f(quat(q)))));
    }
    Channel::Keys(Keys { kind: KeyKind::Linear, keys: continuous(times.iter().filter_map(|&t| Some((t, f(quat(track.rotation_at(later(t))?)))))) })
}

/// The skeleton's node of that name: exactly, else without regard to case.
fn index(skel: &PreparedSkeleton, name: &str) -> Option<usize> {
    skel.by_name.get(name).copied().or_else(|| skel.names.iter().position(|n| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name))))
}

/// Whether node `i` hangs (at any depth) from node `of`.
fn below(skel: &PreparedSkeleton, i: usize, of: usize) -> bool {
    let mut cur = skel.parents.get(i).copied().flatten();
    for _ in 0..skel.names.len() {
        match cur {
            Some(p) if p == of => return true,
            Some(p) => cur = skel.parents.get(p).copied().flatten(),
            None => return false,
        }
    }
    false
}

/// The name of the node on the other side (`Bip01 L Thigh` → `Bip01 R Thigh`), `None` for
/// a name that says no side.
fn other_side(name: &str) -> Option<String> {
    let (at, to) = name.find(" L ").map(|i| (i, " R ")).or_else(|| name.find(" R ").map(|i| (i, " L ")))?;
    Some(format!("{}{to}{}", &name[..at], &name[at + 3..]))
}

/// A text key of the steps: a footfall or what sounds with one (`Enum: Left`,
/// `Enum: ArmorRun`, `m:L`), which goes with the legs.
fn footfall(text: &str) -> bool {
    text.contains("Enum:") || text.contains("m:L") || text.contains("m:R")
}

/// A text key with each foot named for the other (`Enum: Left` and `Enum: Right`, `m:L`
/// and `m:R`): the mirrored legs put the other foot down.
fn other_foot(text: &str) -> String {
    [("Enum: Left", "Enum: Right"), ("m:L", "m:R")].into_iter().fold(text.to_string(), |t, (a, b)| t.replace(a, "\u{1}").replace(b, a).replace('\u{1}', b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{Affine3A, EulerRot};
    use bevy::prelude::{Entity, Transform};
    use fnv_nif::anim::BSplineChannel;
    use nvf_assets::anim_blend::{Animator, Mode};

    const NAMES: [&str; 10] = ["Scene Root", "Bip01", "Bip01 NonAccum", "Bip01 Pelvis", "Bip01 L Thigh", "Bip01 R Thigh", "Bip01 L Calf", "Bip01 R Calf", "Bip01 Spine", "Bip01 L UpperArm"];
    const PARENTS: [Option<usize>; 10] = [None, Some(0), Some(1), Some(2), Some(3), Some(3), Some(4), Some(5), Some(2), Some(8)];
    const NON_ACCUM: usize = 2;
    const SPINE: usize = 8;
    const ARM: usize = 9;
    /// The test clips' length and half of it, seconds.
    const LEN: f32 = 0.8;
    const HALF: f32 = 0.4;

    /// A body standing symmetric about x = 0 facing +Y, its bones' axes each its own (as
    /// the game's skeleton has them): the right leg's turn the left's reflected with its own
    /// z axis flipped; the accumulation root turned a quarter turn, which the clips carry in
    /// `Bip01 NonAccum` (the animator holds the root at the identity).
    fn skeleton() -> Arc<PreparedSkeleton> {
        let s = Mat3::from_diagonal(Vec3::new(-1.0, 1.0, 1.0));
        let flip = Mat3::from_diagonal(Vec3::new(1.0, 1.0, -1.0));
        let turn = |x: f32, y: f32, z: f32| Mat3::from_quat(Quat::from_euler(EulerRot::XYZ, x, y, z));
        let (thigh, calf, quarter) = (turn(0.3, -1.1, 2.0), turn(-0.4, 0.9, 1.7), Mat3::from_rotation_z(std::f32::consts::FRAC_PI_2));
        let pelvis = quarter * Mat3::from_rotation_y(-std::f32::consts::FRAC_PI_2);
        let world = |r: Mat3, x: f32, y: f32, z: f32| Affine3A::from_mat3_translation(r, Vec3::new(x, y, z));
        let bind_world = vec![
            Affine3A::IDENTITY,
            world(quarter, 0.0, 0.66, 67.8),
            world(quarter, 0.0, 0.66, 67.8),
            world(pelvis, 0.0, 0.66, 67.8),
            world(thigh, -7.0, 0.66, 67.8),
            world(s * thigh * flip, 7.0, 0.66, 67.8),
            world(calf, -6.8, -1.0, 36.0),
            world(s * calf * flip, 6.8, -1.0, 36.0),
            world(quarter * turn(0.1, 0.0, 0.0), 0.0, 2.3, 74.0),
            world(turn(0.5, 0.2, -0.3), -20.0, 0.0, 100.0),
        ];
        let locals = (0..NAMES.len())
            .map(|i| {
                let parent = PARENTS[i].map_or(Affine3A::IDENTITY, |p| bind_world[p]);
                let (scale, rotation, translation) = (parent.inverse() * bind_world[i]).to_scale_rotation_translation();
                Transform { translation, rotation, scale }
            })
            .collect();
        Arc::new(PreparedSkeleton {
            names: NAMES.iter().map(|n| Some(n.to_string())).collect(),
            parents: PARENTS.to_vec(),
            locals,
            bind_world,
            by_name: NAMES.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect(),
            ..Default::default()
        })
    }

    /// A track turning linearly through `turns` over the clip, at `place`.
    fn track(place: Option<Vec3>, turns: &[Quat]) -> Arc<TransformTrack> {
        let rotation = match turns {
            [] => Channel::Static(None),
            [q] => Channel::Static(Some(wxyz(*q))),
            qs => Channel::Keys(Keys { kind: KeyKind::Linear, keys: qs.iter().enumerate().map(|(k, q)| key(LEN * k as f32 / (qs.len() - 1) as f32, wxyz(*q))).collect() }),
        };
        Arc::new(TransformTrack { translation: Channel::Static(place.map(|p| p.to_array())), rotation, euler: None, scale: Channel::Static(None), per_cycle: None })
    }

    fn clip(tracks: Vec<(&str, Arc<TransformTrack>)>, text_keys: &[(f32, &str)]) -> Clip {
        Clip {
            name: String::new(),
            start: 0.0,
            stop: LEN,
            frequency: 1.0,
            cycle_type: 0,
            priorities: vec![30; tracks.len()],
            tracks: tracks.into_iter().map(|(n, t)| (n.to_string(), t)).collect(),
            skipped: 0,
            accum_root: Some("Bip01".into()),
            text_keys: text_keys.iter().map(|(t, k)| (*t, k.to_string())).collect(),
            visibility: Vec::new(),
            emitters: Vec::new(),
            materials: Vec::new(),
            free: Vec::new(),
            free_visibility: Vec::new(),
            head_track: None,
            lights: Vec::new(),
        }
    }

    /// `clip` posed alone on `skel` `t` seconds in, as the player's rigs pose it (the
    /// accumulation root held at the identity).
    fn posed(skel: &Arc<PreparedSkeleton>, clip: &Clip, t: f32) -> Animator {
        let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; NAMES.len()], Some("Bip01"));
        a.begin();
        a.want(&Arc::new(clip.clone()), 10, 1.0, Mode::Loop, 0.0);
        a.end();
        a.advance(t, 1.0);
        a.pose();
        a
    }

    /// Where node `i` of the pose is and the way it faces (its turn since the bind pose
    /// applied to +Y), in the rig's model space.
    fn place_and_facing(a: &Animator, i: usize) -> (Vec3, Vec3) {
        let m = a.model_space(i);
        let bind = Mat3::from_quat(a.skel.bind_world[i].to_scale_rotation_translation().1);
        (m.translation.into(), Mat3::from(m.matrix3) * bind.transpose() * Vec3::Y)
    }

    #[test]
    fn the_body_is_its_mirror_image_half_a_cycle_on_and_the_arms_their_own() {
        let skel = skeleton();
        let local = |i: usize, x: f32, y: f32, z: f32| skel.locals[i].rotation * Quat::from_euler(EulerRot::XYZ, x, y, z);
        let hips = |deg: f32| Quat::from_rotation_z(deg.to_radians());
        // Stepping to the right: the root travels +x, the hips swing 11° right once a cycle
        // from the quarter turn the clips stand in, the legs bend their own ways, a thigh, the
        // spine (turning into the step) and the arm swing through the cycle.
        let right = clip(
            vec![
                ("Bip01", track(Some(Vec3::new(12.0, 0.0, 0.0)), &[])),
                ("Bip01 NonAccum", track(Some(Vec3::new(1.5, -5.8, 55.7)), &[hips(90.0), hips(79.0), hips(90.0)])),
                ("Bip01 Pelvis", track(None, &[local(3, 0.1, 0.2, -0.15)])),
                ("Bip01 L Thigh", track(None, &[local(4, 0.5, -0.2, 0.1), local(4, -0.4, 0.1, 0.0), local(4, 0.5, -0.2, 0.1)])),
                ("Bip01 R Thigh", track(None, &[local(5, -0.3, 0.4, 0.2)])),
                ("Bip01 L Calf", track(Some(Vec3::new(31.0, 0.5, -0.2)), &[local(6, 0.6, 0.0, 0.0)])),
                ("Bip01 R Calf", track(Some(Vec3::new(31.5, -0.4, 0.3)), &[local(7, 0.0, -0.5, 0.0)])),
                ("Bip01 Spine", track(None, &[local(8, 0.0, 0.05, 0.1), local(8, 0.1, -0.05, 0.3), local(8, 0.0, 0.05, 0.1)])),
                ("Bip01 L UpperArm", track(None, &[local(9, 0.8, 0.0, 0.0), local(9, -0.8, 0.0, 0.0), local(9, 0.8, 0.0, 0.0)])),
            ],
            &[(0.0, "start"), (0.033, "Blend:9"), (0.1, "Enum: FoleyRun"), (0.333, "Enum: Left\r\n"), (0.4, "m:R"), (0.733, "Enum: Right\r\n"), (0.8, "end")],
        );
        let left = mirrored_clip(&right, &skel).expect("the test skeleton mirrors");
        let mirror = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
        let yaw = |v: Vec3| (-v.x).atan2(v.y).to_degrees();
        for t in [0.1, 0.3, 0.55] {
            let (now, then, mirrored) = (posed(&skel, &right, t), posed(&skel, &right, t + HALF), posed(&skel, &left, t));
            // The hips, the legs and the spine: the mirror image half a cycle on, the up and
            // the facing alike.
            for (from, to) in [(2, 2), (3, 3), (4, 5), (5, 4), (6, 7), (7, 6), (SPINE, SPINE)] {
                let ((p, f), (q, g)) = (place_and_facing(&then, from), place_and_facing(&mirrored, to));
                assert!((q - mirror(p)).length() < 1e-2, "{t} s, {}: {q} against {}", NAMES[to], mirror(p));
                assert!((g - mirror(f)).length() < 1e-2, "{t} s, {}: faces {g} against {}", NAMES[to], mirror(f));
                let up = |a: &Animator, i: usize| Mat3::from(a.model_space(i).matrix3) * Mat3::from_quat(a.skel.bind_world[i].to_scale_rotation_translation().1).transpose() * Vec3::Z;
                assert!((up(&mirrored, to) - mirror(up(&then, from))).length() < 1e-2, "{t} s, {}: leans the other way", NAMES[to]);
            }
            assert!((yaw(place_and_facing(&mirrored, SPINE).1) + yaw(place_and_facing(&then, SPINE).1)).abs() < 0.05);
            // The arm: the clip's own at its own time, unmirrored, on its own side.
            assert!(mirrored.locals[ARM].rotation.abs_diff_eq(now.locals[ARM].rotation, 1e-5), "{t} s: {} against {}", mirrored.locals[ARM].rotation, now.locals[ARM].rotation);
        }
        // The hips' swing to the right, at its deepest half way, swings them left at the start.
        let (_, hips_faces) = place_and_facing(&posed(&skel, &left, 0.0), NON_ACCUM);
        assert!((yaw(hips_faces) - 11.0).abs() < 0.1, "{hips_faces}");
        // The footfalls named for the other foot half a cycle on (so as they were here, half a
        // cycle apart); the root's travel the other way; the arm's track the clip's own.
        let keys: Vec<(f32, &str)> = left.text_keys.iter().map(|(t, k)| ((t * 1000.0).round() / 1000.0, k.as_str())).collect();
        assert_eq!(keys, [(0.0, "start"), (0.0, "m:L"), (0.033, "Blend:9"), (0.333, "Enum: Left\r\n"), (0.5, "Enum: FoleyRun"), (0.733, "Enum: Right\r\n"), (0.8, "end")]);
        assert_eq!(left.accum_track().unwrap().translation.sample(0.0), Some([-12.0, 0.0, 0.0]));
        let arm = |c: &Clip| c.tracks.iter().find(|(n, _)| n == "Bip01 L UpperArm").map(|(_, t)| t.clone()).unwrap();
        assert!(Arc::ptr_eq(&arm(&left), &arm(&right)), "the arm keeps its side and its track");
    }

    #[test]
    fn keys_and_splines_mirror_as_the_still_pose_does() {
        let skel = skeleton();
        let turn = Quat::from_euler(EulerRot::XYZ, 0.5, -0.2, 0.1);
        let place = Vec3::new(31.0, 0.5, -0.2);
        let keyed = Arc::new(TransformTrack {
            translation: Channel::BSpline { start: 0.0, stop: LEN, spline: BSplineChannel { dim: 3, points: [place; 4].iter().flat_map(|p| p.to_array()).collect() } },
            rotation: Channel::Keys(Keys { kind: KeyKind::Linear, keys: vec![key(0.0, wxyz(turn)), key(LEN, wxyz(turn))] }),
            euler: None,
            scale: Channel::Static(None),
            per_cycle: None,
        });
        let both = |t: Arc<TransformTrack>| mirrored_clip(&clip(vec![("Bip01 L Calf", t)], &[]), &skel).unwrap();
        let (a, b) = (both(keyed), both(track(Some(place), &[turn])));
        assert_eq!((a.tracks.len(), a.tracks[0].0.as_str()), (1, "Bip01 R Calf"));
        let (a, b) = (&a.tracks[0].1, &b.tracks[0].1);
        for t in [0.0, 0.3, LEN] {
            let (x, y) = (a.translation.sample(t).unwrap(), b.translation.sample(t).unwrap());
            assert!(Vec3::from_array(x).abs_diff_eq(Vec3::from_array(y), 1e-4), "{x:?} {y:?}");
            let (x, y) = (quat(a.rotation_at(t).unwrap()), quat(b.rotation_at(t).unwrap()));
            assert!(x.abs_diff_eq(y, 1e-5) || x.abs_diff_eq(-y, 1e-5), "{x} {y}");
        }
    }

    #[test]
    fn a_left_clip_is_told_from_the_right_ones_mirror_image_by_where_its_hips_face() {
        let skel = skeleton();
        let hips = |deg: &[f32]| clip(vec![("Bip01 NonAccum", track(None, &deg.iter().map(|d| Quat::from_rotation_z(d.to_radians())).collect::<Vec<_>>()))], &[]);
        // Stepping to the right, the hips swing 11° right once a cycle from the quarter turn
        // the clips stand in (as the weapons' runs do): on average 5.5° right.
        let right = hips(&[90.0, 79.0, 90.0]);
        let apart = |left: &Clip| hips_apart(left, &right, &skel).unwrap();
        // Its own mirror image; a step to the left with the hips square (a weapon's own);
        // one turned a further quarter turn to face the way it goes (the unarmed
        // `mtleft.kf`, 177.5°), and one turned as far the other way.
        let mirrored = apart(&mirrored_clip(&right, &skel).unwrap());
        assert!(mirrored < 0.1, "{mirrored}");
        let square = apart(&hips(&[90.0]));
        assert!((square - 5.5).abs() < 0.1 && square < NOT_MIRRORED, "{square}");
        let turned = apart(&hips(&[177.5]));
        assert!((turned - 82.0).abs() < 0.1 && turned > NOT_MIRRORED, "{turned}");
        let back = apart(&hips(&[2.5]));
        assert!((back - 93.0).abs() < 0.1, "{back}");
        // A clip that turns no hips tells nothing.
        assert_eq!(hips_apart(&clip(vec![("Bip01 L Calf", track(None, &[Quat::IDENTITY]))], &[]), &right, &skel), None);
    }
}
