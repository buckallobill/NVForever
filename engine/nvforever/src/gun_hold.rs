//! The left hand on the gun while one first-person aim clip crosses over to another (#8389).
//!
//! Going down the sights crosses the hold (`2hraim.kf`) over to the sights clip (`2hraimis.kf`), each bone's
//! rotation blended by itself (`nvf_assets::anim_blend`). The clips hold the arms far apart (the right upper arm
//! 62°, the left forearm 37°) [observed: `kf_pose_compare` on 2hraim.kf and 2hraimis.kf, #8389], and the gun
//! follows the right arm, so half way the left hand was not where the gun was: it left the barrel and came back
//! [observed: a player's clip, #8389].
//!
//! [design] While they cross over, the left hand's place in the `Weapon` node's frame (where it is and how it is
//! turned) runs straight from one clip's to the other's by their shares, and the left arm is solved to it: the
//! elbow keeps to the side it bends to, the bones their lengths. At both ends the correction is nothing, so the
//! clips' own poses are as they were. Whether the original's hand leaves the gun too is not known: observer check
//! 8389-left-hand-raising-the-sights.
//!
//! [design] Only for a hand that holds the gun in both clips, which shows as the two places lying near each other
//! ([`HELD_WITHIN`]): a hand hanging at the side, or one the Pip-Boy or a reload has, would be swung round with
//! the gun.

use crate::codemod_anim_ik::solve_two_bone_ik;
use bevy::math::Affine3A;
use bevy::prelude::*;
use nvf_assets::anim_blend::{Animator, Layer};

/// How far apart the hand's places on the gun in the two clips may lie, units: up to the first the hand is kept
/// on the gun, past the second it is left to the blend, between them a part of the way [design: a hand moves less
/// along a gun it keeps hold of; one at the side goes some 25 units in the gun's frame as the gun comes up].
const HELD_WITHIN: [f32; 2] = [6.0, 12.0];

/// The left arm, the shoulder down.
const ARM: [&str; 3] = ["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"];

/// What the blended left hand is off its straight way on the gun, in the gun's frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hold {
    pub shift: Vec3,
    pub turn: Quat,
}

/// The gun's frame in the posed rig: the `Weapon` node `gun.1` under the bone `gun.0` it hangs from.
fn gun_frame(a: &Animator, gun: (usize, usize)) -> Affine3A {
    let l = a.locals[gun.1];
    a.model_space(gun.0) * Affine3A::from_scale_rotation_translation(l.scale, l.rotation, l.translation)
}

/// The left hand's place and turn in the gun's frame.
fn on_gun(a: &Animator, gun: (usize, usize), hand: usize) -> (Vec3, Quat) {
    let (_, turn, at) = (gun_frame(a, gun).inverse() * a.model_space(hand)).to_scale_rotation_translation();
    (at, turn)
}

/// Before the pose is blended: how far the blend will put the left hand off its straight way on the gun, while two
/// of the layers `aims` accepts show; `None` with nothing to put right.
pub fn crossing(a: &mut Animator, gun: (usize, usize), aims: impl Fn(&Layer) -> bool) -> Option<Hold> {
    let hand = *a.skel.by_name.get(ARM[2])?;
    let ((at, turn), clips) = a.crossing(aims, |a| on_gun(a, gun, hand))?;
    let apart = clips.iter().flat_map(|(_, p)| clips.iter().map(|(_, q)| p.0.distance(q.0))).fold(0.0, f32::max);
    let [near, far] = HELD_WITHIN;
    let keep = 1.0 - ((apart - near) / (far - near)).clamp(0.0, 1.0);
    let keep = keep * keep * (3.0 - 2.0 * keep);
    let straight: Vec3 = clips.iter().map(|(share, p)| *share * p.0).sum();
    // Each turn on the blend's side of the sphere.
    let turned: Vec4 = clips.iter().map(|(share, p)| *share * if p.1.dot(turn) < 0.0 { -Vec4::from(p.1) } else { Vec4::from(p.1) }).sum();
    // An idle that scales the gun to nothing while the aims cross leaves no frame to hold on to (#9284).
    if keep <= 0.0 || !at.is_finite() || !turn.is_finite() || !turned.is_finite() || !straight.is_finite() || turned.length_squared() < 1e-6 {
        return None;
    }
    let off = (Quat::from_vec4(turned).normalize() * turn.inverse()).normalize();
    Some(Hold { shift: keep * (straight - at), turn: Quat::IDENTITY.slerp(off, keep) })
}

impl Hold {
    /// Put the left hand of the posed rig right by this, the arm solved to it. A place out of the arm's reach is
    /// reached for.
    pub fn apply(&self, a: &mut Animator, gun: (usize, usize)) {
        let Some([upper, fore, hand]) = arm(a) else { return };
        let frame = gun_frame(a, gun);
        let (at, turn) = on_gun(a, gun, hand);
        if !at.is_finite() || !turn.is_finite() {
            return;
        }
        let place = |a: &Animator, n: usize| Vec3::from(a.model_space(n).translation);
        let (s, e, h) = (place(a, upper), place(a, fore), place(a, hand));
        let (elbow, wrist) = solve_two_bone_ik(s, e, h, frame.transform_point3(at + self.shift), None);
        let aim = |from: Vec3, to: Vec3| Quat::from_rotation_arc(from.normalize_or(Vec3::X), to.normalize_or(Vec3::X));
        turn_bone(a, upper, aim(e - s, elbow - s));
        let (e, h) = (place(a, fore), place(a, hand));
        turn_bone(a, fore, aim(h - e, wrist - e));
        let want = rotation(frame) * (self.turn * turn);
        let now = rotation(a.model_space(hand));
        turn_bone(a, hand, want * now.inverse());
    }
}

fn arm(a: &Animator) -> Option<[usize; 3]> {
    let bone = |n: &str| a.skel.by_name.get(n).copied();
    Some([bone(ARM[0])?, bone(ARM[1])?, bone(ARM[2])?])
}

fn rotation(m: Affine3A) -> Quat {
    m.to_scale_rotation_translation().1
}

/// Turn node `n` about its own place by `by`, given in the rig's model space.
fn turn_bone(a: &mut Animator, n: usize, by: Quat) {
    let above = a.skel.parents[n].map_or(Quat::IDENTITY, |p| rotation(a.model_space(p)));
    let turned = (above.inverse() * by * above * a.locals[n].rotation).normalize();
    if turned.is_finite() {
        a.locals[n].rotation = turned;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_nif::anim::{Channel, TransformTrack};
    use nvf_assets::actor::PreparedSkeleton;
    use nvf_assets::anim_blend::Mode;
    use nvf_assets::anim_play::Clip;
    use std::sync::Arc;

    const NAMES: [&str; 9] = ["Scene Root", "Bip01 Spine2", "Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand", "Weapon", "Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"];
    const R_UPPER: usize = 2;
    const R_FORE: usize = 3;
    const R_HAND: usize = 4;
    const WEAPON: usize = 5;
    const L_UPPER: usize = 6;
    const L_FORE: usize = 7;
    const L_HAND: usize = 8;
    const GUN: (usize, usize) = (R_HAND, WEAPON);
    const AIM: u32 = 40;

    /// A made-up pair of arms about as long as a person's, the bones along +x, the gun in the right hand.
    fn rig() -> Animator {
        let locals = [[0.0; 3], [0.0, 0.0, 100.0], [0.0, -7.0, 0.0], [12.0, 0.0, 0.0], [11.0, 0.0, 0.0], [4.0, 1.0, 0.5], [0.0, 7.0, 0.0], [12.0, 0.0, 0.0], [11.0, 0.0, 0.0]];
        let skel = PreparedSkeleton {
            names: NAMES.iter().map(|n| Some(n.to_string())).collect(),
            parents: vec![None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(1), Some(6), Some(7)],
            locals: locals.into_iter().map(|t| Transform::from_translation(Vec3::from(t))).collect(),
            by_name: NAMES.iter().enumerate().map(|(i, n)| (n.to_string(), i)).collect(),
            ..default()
        };
        let nodes = (1..=9).map(|i| Entity::from_raw_u32(i).unwrap()).collect();
        Animator::new(Arc::new(skel), nodes, None)
    }

    /// A clip holding the arms' bones as `a` has them.
    fn clip_of(a: &Animator, priority: i32) -> Arc<Clip> {
        let bones = [R_UPPER, R_FORE, R_HAND, L_UPPER, L_FORE, L_HAND];
        Arc::new(Clip {
            name: "aim".into(), start: 0.0, stop: 1.0, frequency: 1.0, cycle_type: 0,
            tracks: bones.iter().map(|&b| {
                let q = a.locals[b].rotation;
                (NAMES[b].to_string(), Arc::new(TransformTrack { translation: Channel::Static(None), rotation: Channel::Static(Some([q.w, q.x, q.y, q.z])), euler: None, scale: Channel::Static(None), per_cycle: None }))
            }).collect(),
            priorities: vec![priority; bones.len()],
            skipped: 0, accum_root: None, text_keys: Vec::new(), visibility: Vec::new(), emitters: Vec::new(), materials: Vec::new(), free: Vec::new(), head_track: None, free_visibility: Vec::new(), lights: Vec::new(),
        })
    }

    /// An aim pose: the right arm turned so, the left hand put at `hold` on the gun with its turn there.
    fn aim_pose(right: [Quat; 3], hold: (Vec3, Quat)) -> Animator {
        let mut a = rig();
        for (b, q) in [R_UPPER, R_FORE, R_HAND].into_iter().zip(right) {
            a.locals[b].rotation = q;
        }
        a.locals[L_UPPER].rotation = Quat::from_rotation_z(-0.4) * Quat::from_rotation_y(0.5);
        a.locals[L_FORE].rotation = Quat::from_rotation_z(-0.8);
        let (at, turn) = on_gun(&a, GUN, L_HAND);
        Hold { shift: hold.0 - at, turn: hold.1 * turn.inverse() }.apply(&mut a, GUN);
        let (at, turn) = on_gun(&a, GUN, L_HAND);
        assert!(at.distance(hold.0) < 1e-3 && turn.angle_between(hold.1) < 2e-3, "the left hand reaches the gun: {at}, not {}", hold.0);
        a
    }

    /// The gun scaled to nothing by an idle (#9284): no hold, and applying one leaves the arm as it is.
    #[test]
    fn a_gun_of_no_size_leaves_the_left_arm_alone() {
        let [mut a, _] = hip_and_sights();
        a.locals[WEAPON].scale = Vec3::ZERO;
        let before = a.locals.clone();
        Hold { shift: Vec3::new(1.0, 2.0, 0.0), turn: Quat::from_rotation_x(0.2) }.apply(&mut a, GUN);
        assert_eq!(a.locals, before);
    }

    /// The hold and the sights: the right upper arm 62° apart and the hand 63°, the left hand near one place on the gun.
    fn hip_and_sights() -> [Animator; 2] {
        let turn = Quat::from_rotation_x(0.6);
        [
            aim_pose([Quat::from_rotation_y(0.9), Quat::from_rotation_z(1.0), Quat::from_rotation_z(-0.2)], (Vec3::new(5.0, 9.0, -1.0), turn)),
            aim_pose([Quat::from_rotation_y(0.9) * Quat::from_axis_angle(Vec3::new(0.3, -0.8, 0.5).normalize(), 62f32.to_radians()), Quat::from_rotation_z(1.2), Quat::from_rotation_z(-0.2) * Quat::from_axis_angle(Vec3::new(0.1, 0.9, 0.3).normalize(), 63f32.to_radians())], (Vec3::new(5.6, 9.4, -0.2), Quat::from_rotation_z(0.2) * turn)),
        ]
    }

    /// `rig` playing the first clip and, `share` of the way over to it, the second; posed, put right when `held`.
    fn crossed(clips: &[Arc<Clip>; 2], share: f32, held: bool) -> Animator {
        let mut a = rig();
        a.want(&clips[0], AIM, 1.0, Mode::Loop, 0.0);
        a.pose();
        a.want(&clips[1], AIM, 1.0, Mode::Loop, 0.0);
        (a.layers[0].ease, a.layers[1].ease) = (1.0 - share, share);
        let hold = crossing(&mut a, GUN, |l| l.tag == AIM);
        a.pose();
        if let Some(h) = hold.filter(|_| held) {
            h.apply(&mut a, GUN);
        }
        a
    }

    #[test]
    fn the_left_hand_runs_straight_along_the_gun_while_the_aim_crosses_over() {
        let ends = hip_and_sights();
        let places = [0, 1].map(|i| on_gun(&ends[i], GUN, L_HAND));
        // The clips' tracks at one priority, and the sights' above the hold's as some of the game's are.
        for priorities in [[50, 50], [30, 50]] {
            let clips = [clip_of(&ends[0], priorities[0]), clip_of(&ends[1], priorities[1])];
            let (mut worst, mut last) = (0.0f32, None::<Vec3>);
            for k in 0..=50 {
                let share = k as f32 / 50.0;
                let a = crossed(&clips, share, true);
                let (at, turn) = on_gun(&a, GUN, L_HAND);
                let want = places[0].0.lerp(places[1].0, share);
                assert!(at.distance(want) < 0.01, "{share}: the hand is at {at} on the gun, not {want}");
                assert!(turn.angle_between(places[0].1.slerp(places[1].1, share)) < 0.01, "{share}: the hand's turn on the gun");
                worst = worst.max(on_gun(&crossed(&clips, share, false), GUN, L_HAND).0.distance(want));
                // The bones keep their lengths, the right arm and the gun their pose, and the elbow does not jump.
                let plain = crossed(&clips, share, false);
                assert_eq!(a.locals[..=WEAPON], plain.locals[..=WEAPON]);
                assert!((0..a.locals.len()).all(|n| a.locals[n].translation == plain.locals[n].translation));
                let elbow = Vec3::from(a.model_space(L_FORE).translation);
                assert!(last.is_none_or(|l| l.distance(elbow) < 1.0), "{share}: the elbow jumped");
                last = Some(elbow);
            }
            assert!(worst > 0.5, "blended bone by bone the hand leaves its way by {worst}: the test poses show the fault");
        }
    }

    #[test]
    fn the_poses_at_both_ends_are_the_clips_own() {
        let ends = hip_and_sights();
        let clips = [clip_of(&ends[0], 50), clip_of(&ends[1], 50)];
        for i in [0, 1] {
            let mut a = rig();
            a.want(&clips[i], AIM, 1.0, Mode::Loop, 0.0);
            assert_eq!(crossing(&mut a, GUN, |l| l.tag == AIM), None, "one clip playing: nothing to put right");
            a.pose();
            // The other come in or gone to a last thousandth: next to nothing changes either.
            let near = crossed(&clips, if i == 0 { 1e-3 } else { 1.0 - 1e-3 }, true);
            for (n, name) in NAMES.iter().enumerate() {
                assert!(a.locals[n].rotation.angle_between(ends[i].locals[n].rotation) < 2e-3, "{name}");
                let (p, q) = (a.model_space(n).translation, near.model_space(n).translation);
                assert!(p.distance(q) < 0.05, "{name}: {p} and {q}");
            }
        }
    }

    #[test]
    fn a_hand_not_on_the_gun_is_left_to_the_blend() {
        // One-handed: the left arm hangs still while the right brings the gun up.
        let [mut hip, mut sights] = hip_and_sights();
        for a in [&mut hip, &mut sights] {
            for b in [L_UPPER, L_FORE, L_HAND] {
                a.locals[b].rotation = Quat::from_rotation_y(1.4);
            }
        }
        let clips = [clip_of(&hip, 50), clip_of(&sights, 50)];
        for share in [0.25, 0.5, 0.75] {
            assert_eq!(crossed(&clips, share, true).locals, crossed(&clips, share, false).locals);
        }
        // A clip over both that has the arms (an attack, a reload, the Pip-Boy) keeps them.
        let ends = hip_and_sights();
        let clips = [clip_of(&ends[0], 50), clip_of(&ends[1], 50)];
        let mut a = crossed(&clips, 0.5, false);
        a.want(&clip_of(&hip, 60), 70, 1.0, Mode::Once, 0.0);
        let hold = crossing(&mut a, GUN, |l| l.tag == AIM).unwrap();
        assert!(hold.shift.length() < 1e-4 && hold.turn.angle_between(Quat::IDENTITY) < 1e-3, "{hold:?}");
    }
}
