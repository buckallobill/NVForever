//! Bike pose in the player skeleton's native Z-up game coordinates.
use super::*;
use nvf_play::codemod_ride::RidePose;

fn point(a: &Animator, bone: usize) -> Vec3 {
    a.model_space(bone).translation.into()
}

fn turn(a: &mut Animator, bone: usize, delta: Quat) {
    let parent = a.skel.parents[bone].map_or(Quat::IDENTITY, |i| {
        a.model_space(i).to_scale_rotation_translation().1
    });
    let local = &mut a.locals[bone].rotation;
    *local = (parent.inverse() * delta * parent * *local).normalize();
}

fn reach(a: &mut Animator, [upper, lower, end]: [usize; 3], target: Vec3, bend: Vec3) {
    let [start, joint, tip] = [upper, lower, end].map(|i| point(a, i));
    let (elbow, hand) =
        crate::codemod_anim_ik::solve_two_bone_ik(start, joint, tip, target, Some(start + bend));
    // Re-read the lower link after rotating its parent, including twist bones.
    for (bone, child, goal) in [(upper, lower, elbow), (lower, end, hand)] {
        let at = point(a, bone);
        if let (Some(from), Some(to)) = (
            (point(a, child) - at).try_normalize(),
            (goal - at).try_normalize(),
        ) {
            turn(a, bone, Quat::from_rotation_arc(from, to));
        }
    }
}

fn chain(a: &Animator, names: [&str; 3]) -> Option<[usize; 3]> {
    let [start, middle, end] = names.map(|name| a.skel.by_name.get(name).copied());
    Some([start?, middle?, end?])
}

pub(super) fn hands(rig: &Rig) -> [Option<Vec3>; 2] {
    let a = &rig.animator;
    ["Bip01 L Hand", "Bip01 R Hand"].map(|name| {
        let bone = *a.skel.by_name.get(name)?;
        Some(rig.posed_root?.transform_point(point(a, bone)))
    })
}

pub(super) fn pose(
    rig: &mut Rig,
    pose: RidePose,
    scale: f32,
    ctx: &mut ActorCtx,
    transforms: &mut Query<&mut Transform>,
) -> bool {
    let hold = rig.clip(ctx, ClipKey::Aim(Stance::Stand, "2hr", Aim::Level, false));
    let a = &mut rig.animator;
    // Start fresh each frame without advancing or replacing the on-foot layers.
    a.locals[..a.skel.locals.len()].copy_from_slice(&a.skel.locals);
    if let Some(&i) = a.skel.by_name.get("Bip01") {
        a.locals[i] = Transform::IDENTITY;
    }
    // Roll about the rider's forward axis before solving legs and grips.
    let pivot = ["Bip01 Pelvis", "Bip01 Spine", "Bip01 Spine1", "Bip01"]
        .into_iter()
        .find_map(|name| a.skel.by_name.get(name).copied());
    let arms = [
        chain(a, ["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"]),
        chain(a, ["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"]),
    ];
    let facing = Quat::from_rotation_z(-pose.heading) * Quat::from_rotation_x(pose.pitch);
    let banked = facing * Quat::from_rotation_y(-pose.lean);
    let mut root = Transform {
        rotation: facing,
        scale: Vec3::splat(scale),
        ..default()
    };
    if rig.view == View::Third {
        let Some(&pelvis) = a.skel.by_name.get("Bip01 Pelvis") else {
            return false;
        };
        let hip = point(a, pelvis);
        // Resolve the full bind frame, including any yaw baked into Bip01.
        let [Some(left), Some(right)] = arms else {
            return false;
        };
        let l = point(a, left[0]);
        let r = point(a, right[0]);
        let across = (r - l).normalize_or(Vec3::X);
        let up = ((l + r) * 0.5 - hip)
            .reject_from_normalized(across)
            .normalize_or(Vec3::Z);
        let bind = Quat::from_mat3(&Mat3::from_cols(across, up.cross(across), up));
        // The markers already roll about the tyre contact line.
        root.rotation = banked * bind.inverse();
        root.translation = pose.rider + banked * Vec3::Z * 5.6 - root.rotation * (hip * scale);
        let inverse = affine(root).inverse();
        let bike = root.rotation.inverse() * banked;
        for ((side, names, toe), peg) in [
            (
                -1.0,
                ["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"],
                "Bip01 L Toe0",
            ),
            (
                1.0,
                ["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"],
                "Bip01 R Toe0",
            ),
        ]
        .into_iter()
        .zip(pose.pegs)
        {
            if let Some(leg) = chain(a, names) {
                let peg = peg.unwrap_or_else(|| {
                    pose.rider + banked * Vec3::new(side * 0.18, 0.30, -0.35) * 70.0
                });
                let peg = if side < 0.0 {
                    pose.left_ground
                        .map_or(peg, |(ground, weight)| peg.lerp(ground, weight))
                } else {
                    peg
                };
                plant_foot(a, leg, toe, inverse.transform_point3(peg), bike, side);
            }
        }
        if let Some(&spine) = a.skel.by_name.get("Bip01 Spine") {
            let origin = point(a, spine);
            let mut pitch = 10_f32.to_radians();
            for ((arm, grip), side) in [left, right].into_iter().zip(pose.grips).zip([-1.0, 1.0]) {
                let Some(grip) = grip else { continue };
                let (wrist, _) = palm_target(a, arm[2], inverse.transform_point3(grip), bike, side);
                let [s, e, h] = arm.map(|i| point(a, i));
                let span = arm_span(s, e, h, 25.0);
                while pitch < 20_f32.to_radians() {
                    let shoulder =
                        origin + Quat::from_axis_angle(bike * Vec3::X, -pitch) * (s - origin);
                    if shoulder.distance(wrist) <= span {
                        break;
                    }
                    pitch = (pitch + 0.5_f32.to_radians()).min(20_f32.to_radians());
                }
            }
            // [design] Hang off through the spine, then cancel the full roll at the neck.
            const HANG: f32 = 0.15;
            const LOOK: f32 = 10_f32.to_radians();
            let torso = Quat::from_axis_angle(bike * Vec3::Y, -HANG * pose.turn_lean)
                * Quat::from_axis_angle(bike * Vec3::X, -pitch);
            turn(a, spine, torso);
            if let Some(&neck) = a
                .skel
                .by_name
                .get("Bip01 Neck")
                .or_else(|| a.skel.by_name.get("Bip01 Head"))
            {
                let gaze = LOOK * (pose.turn_lean / 35_f32.to_radians()).clamp(-1.0, 1.0);
                let level =
                    root.rotation.inverse() * facing * Quat::from_rotation_z(gaze) * bike.inverse();
                turn(a, neck, level * torso.inverse());
            }
        }
    } else {
        let [Some(left), Some(right)] = arms else {
            return false;
        };
        let shoulders = (point(a, left[0]) + point(a, right[0])) * 0.5;
        // Keep the shirt behind the eye. Align the bind shoulder line with
        // bike right even when the first-person skeleton has a rotated bind.
        let across = point(a, right[0]) - point(a, left[0]);
        root.rotation *= Quat::from_rotation_z(-across.y.atan2(across.x));
        root.translation =
            pose.eye + facing * Vec3::new(0.0, -5.0, -16.0) - root.rotation * (shoulders * scale);
        if let Some(bone) = pivot {
            let axis = root.rotation.inverse() * facing * Vec3::Y;
            turn(a, bone, Quat::from_axis_angle(axis.normalize(), -pose.lean));
        }
    }
    let inverse = affine(root).inverse();
    let bike = root.rotation.inverse() * banked;
    for ((arm, target), side) in arms.into_iter().zip(pose.grips).zip([-1.0, 1.0]) {
        let Some(arm) = arm else { continue };
        if let Some(grip) = target {
            grip_arm(
                a,
                arm,
                inverse.transform_point3(grip),
                bike,
                side,
                rig.view == View::First,
            );
            curl(a, hold.as_deref(), bike, side);
        } else {
            let target = point(a, arm[0]) - inverse.transform_vector3(Vec3::Z * 50.0);
            reach(a, arm, target, elbow_pole(bike, side));
        }
    }
    a.apply(transforms);
    if let Ok(mut t) = transforms.get_mut(rig.root) {
        *t = root;
    }
    rig.posed_root = Some(root);
    if rig.view == View::First {
        place_lens(
            rig,
            pose.eye,
            facing * Vec3::Y,
            Vec3::ONE,
            Vec2::ZERO,
            0.0,
            Quat::IDENTITY,
            transforms,
        );
    }
    true
}

fn plant_foot(a: &mut Animator, leg: [usize; 3], toe: &str, peg: Vec3, bike: Quat, side: f32) {
    let foot = leg[2];
    // Preserve the standing sole orientation. Toe0 pivots at the ball of the foot.
    let rest = a.model_space(foot).to_scale_rotation_translation().1;
    let offset = a
        .skel
        .by_name
        .get(toe)
        .map_or(bike * Vec3::new(0.0, 9.0, -5.0), |&i| {
            point(a, i) - point(a, foot)
        });
    // Remove bind-pose toe-out without changing the sole's pitch.
    let local = bike.inverse() * offset;
    let straighten = Quat::from_axis_angle(bike * Vec3::Z, local.x.atan2(local.y));
    reach(
        a,
        leg,
        peg - straighten * offset,
        bike * Vec3::new(side * 15_f32.to_radians().tan(), 1.0, 0.0),
    );
    let current = a.model_space(foot).to_scale_rotation_translation().1;
    turn(a, foot, straighten * rest * current.inverse());
}

fn arm_span(s: Vec3, e: Vec3, h: Vec3, degrees: f32) -> f32 {
    let (u, v) = (s.distance(e), e.distance(h));
    (u * u + v * v + 2.0 * u * v * degrees.to_radians().cos()).sqrt()
}

fn elbow_pole(bike: Quat, side: f32) -> Vec3 {
    bike * Vec3::new(side, 0.0, -0.65)
}

fn palm_target(
    a: &Animator,
    hand: usize,
    grip: Vec3,
    bike: Quat,
    side: f32,
) -> (Vec3, Option<Quat>) {
    let h = point(a, hand);
    let forward = bike * Vec3::Y;
    let down = bike * Vec3::new(-0.12 * side, 0.0, -1.0).normalize();
    // Measure the wrist-to-knuckle line before IK. Index to little finger
    // points outwards on both hands, so undo handedness before taking the cross.
    let names = if side < 0.0 {
        ["Bip01 L Finger1", "Bip01 L Finger4"]
    } else {
        ["Bip01 R Finger1", "Bip01 R Finger4"]
    };
    let frame =
        |along: Vec3, palm: Vec3| Quat::from_mat3(&Mat3::from_cols(along, palm.cross(along), palm));
    let [index, little] = names.map(|n| a.skel.by_name.get(n).map(|&i| point(a, i)));
    let measured = index.zip(little).and_then(|(i, l)| {
        let line = (i + l) * 0.5 - h;
        let along = line.try_normalize()?;
        let palm = along.cross((l - i) * side).try_normalize()?;
        let current = a.model_space(hand).to_scale_rotation_translation().1;
        Some((
            line.length(),
            frame(forward, down) * frame(along, palm).inverse() * current,
        ))
    });
    // Same palm midpoint and skin depth as armwrestle_free_arm.
    let length = measured.map_or(7.0, |m| m.0);
    let wrist = grip - forward * (0.6 * length) - down * 3.0;
    (wrist, measured.map(|m| m.1))
}

fn grip_arm(a: &mut Animator, arm: [usize; 3], grip: Vec3, bike: Quat, side: f32, first: bool) {
    let [s, e, h] = arm.map(|i| point(a, i));
    let hand = arm[2];
    let (mut wrist, desired) = palm_target(a, hand, grip, bike, side);
    let forward = bike * Vec3::Y;
    if first {
        // Camera-relative arms retain the existing shoulder adjustment.
        let span = arm_span(s, e, h, 35.0);
        let shift = wrist - s - (wrist - s).normalize_or(forward) * span;
        if let Some(parent) = a.skel.parents[arm[0]] {
            let local = a.model_space(parent).inverse().transform_vector3(shift);
            a.locals[arm[0]].translation += local;
        }
    } else {
        // At steering lock a grip can still be unreachable at maximum lean.
        wrist = s + (wrist - s).clamp_length_max(arm_span(s, e, h, 16.0));
    }
    reach(a, arm, wrist, elbow_pole(bike, side));
    if let Some(desired) = desired {
        let current = a.model_space(hand).to_scale_rotation_translation().1;
        turn(a, hand, desired * current.inverse());
    }
}

fn curl(a: &mut Animator, hold: Option<&ClipInfo>, bike: Quat, side: f32) {
    // Each side has its own authored local axes. Read the matching track
    // directly, filling missing joints on sparse clips around the bar axis.
    let prefix = if side < 0.0 { "Bip01 L " } else { "Bip01 R " };
    let skel = a.skel.clone();
    for (i, name) in skel.names.iter().enumerate() {
        let Some(name) = name.as_deref() else {
            continue;
        };
        let Some(digit) = name.strip_prefix(prefix) else {
            continue;
        };
        let thumb = digit.starts_with("Thumb") || digit.starts_with("Finger0");
        if !thumb && !digit.starts_with("Finger") {
            continue;
        }
        let sample = hold.and_then(|c| {
            let (_, track) = c.clip.tracks.iter().find(|(n, _)| n == name)?;
            track.rotation_at(c.clip.start)
        });
        if let Some([w, x, y, z]) = sample {
            a.locals[i].rotation = Quat::from_xyzw(x, y, z, w).normalize();
        } else {
            let degrees = if thumb { 40_f32 } else { -70_f32 };
            turn(
                a,
                i,
                Quat::from_axis_angle(bike * Vec3::X, degrees.to_radians()),
            );
        }
    }
}

#[test]
fn palms_reach_both_grips_with_elbows_out() {
    let bike = Quat::from_rotation_z(0.7);
    for (side, index, little) in [
        (-1.0, "Bip01 L Finger1", "Bip01 L Finger4"),
        (1.0, "Bip01 R Finger1", "Bip01 R Finger4"),
    ] {
        let names = ["root", "shoulder", "elbow", "hand", index, little];
        let skel = PreparedSkeleton {
            names: names.iter().map(|n| Some(n.to_string())).collect(),
            by_name: names
                .iter()
                .enumerate()
                .map(|(i, n)| (n.to_string(), i))
                .collect(),
            parents: vec![None, Some(0), Some(1), Some(2), Some(3), Some(3)],
            locals: vec![
                Transform::IDENTITY,
                Transform::from_translation(bike * Vec3::new(side * 12.0, 0.0, 0.0)),
                Transform::from_xyz(0.0, 20.0, 0.0),
                Transform::from_xyz(0.0, 18.0, 0.0)
                    .with_rotation(Quat::from_rotation_x(side * 1.2)),
                Transform::from_xyz(-side * 2.0, 8.0, 0.0),
                Transform::from_xyz(side * 2.0, 8.0, 0.0),
            ],
            ..default()
        };
        let mut a = Animator::new(Arc::new(skel), vec![Entity::PLACEHOLDER; 6], None);
        let grip = bike * Vec3::new(side * 24.0, 38.0, -14.0);
        grip_arm(&mut a, [1, 2, 3], grip, bike, side, false);
        let palm = a.model_space(3).transform_point3(Vec3::new(0.0, 4.8, -3.0));
        assert!(palm.distance(grip) < 1.0, "{palm:?} missed {grip:?}");
        let outward = bike * Vec3::X * side;
        assert!(elbow_pole(bike, side).dot(outward) > 0.0);
        let [s, e, h] = [1, 2, 3].map(|i| point(&a, i));
        assert!(
            (e - s)
                .reject_from_normalized((h - s).normalize())
                .dot(outward)
                > 0.0
        );
        assert!((15.0..=35.0).contains(&(e - s).angle_between(h - e).to_degrees()));
    }
}

#[test]
fn feet_follow_exported_pegs_with_knees_forward() {
    let bike = Quat::from_rotation_z(0.7) * Quat::from_rotation_y(-0.24);
    for (side, lateral) in [(-1.0, -0.213), (1.0, 0.222)] {
        // Centred on the new rider marker, in right/forward/up coordinates.
        let peg = Vec3::new(lateral - 0.005, 0.087, -0.542) * 70.0;
        let hip = Vec3::new(side * 7.0, 0.0, 5.6);
        let skel = PreparedSkeleton {
            names: ["root", "hip", "knee", "ankle", "toe"]
                .iter()
                .map(|n| Some(n.to_string()))
                .collect(),
            by_name: [("toe".to_string(), 4)].into_iter().collect(),
            parents: vec![None, Some(0), Some(1), Some(2), Some(3)],
            locals: vec![
                Transform::IDENTITY,
                Transform::from_translation(bike * hip).with_rotation(bike),
                Transform::from_xyz(0.0, 0.0, -25.0),
                Transform::from_xyz(0.0, 0.0, -25.0),
                Transform::from_xyz(side * 2.0, 9.0, -5.0),
            ],
            ..default()
        };
        let mut a = Animator::new(Arc::new(skel), vec![Entity::PLACEHOLDER; 5], None);
        plant_foot(&mut a, [1, 2, 3], "toe", bike * peg, bike, side);
        let [knee, ankle, ball] = [2, 3, 4].map(|i| bike.inverse() * point(&a, i));
        assert!((ball.x - ankle.x).abs() < 0.01 && ball.y > ankle.y);
        assert!(ball.distance(peg) < 1.0 && ball.z < hip.z);
        assert!(knee.y > hip.y && knee.y > ankle.y && knee.z > peg.z && knee.z < hip.z);
        let angle = (hip - knee).angle_between(ankle - knee).to_degrees();
        assert!((95.0..=120.0).contains(&angle), "{angle}");
    }
}
