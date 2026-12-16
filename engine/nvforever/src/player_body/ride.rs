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

pub(super) fn pose(
    rig: &mut Rig,
    pose: RidePose,
    scale: f32,
    ctx: &mut ActorCtx,
    transforms: &mut Query<&mut Transform>,
) -> bool {
    let fist = rig.clip(ctx, ClipKey::Aim(Stance::Stand, "h2h", Aim::Level, false));
    let a = &mut rig.animator;
    // Start fresh each frame without advancing or replacing the on-foot layers.
    a.locals[..a.skel.locals.len()].copy_from_slice(&a.skel.locals);
    if let Some(&i) = a.skel.by_name.get("Bip01") {
        a.locals[i] = Transform::IDENTITY;
    }
    let arms = [
        chain(a, ["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"]),
        chain(a, ["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"]),
    ];
    let facing = Quat::from_rotation_z(-pose.heading);
    let mut root = Transform {
        rotation: facing,
        scale: Vec3::splat(scale),
        ..default()
    };
    if rig.view == View::Third {
        let Some(&pelvis) = a.skel.by_name.get("Bip01 Pelvis") else {
            return false;
        };
        // [design] Lean over the tank and tuck the feet below the knees.
        let hip = point(a, pelvis);
        root.rotation *= Quat::from_rotation_x(-0.65);
        root.translation = pose.eye - Vec3::Z * 42.0 - root.rotation * (hip * scale);
        for (side, names) in [
            (-1.0, ["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"]),
            (1.0, ["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"]),
        ] {
            if let Some(leg) = chain(a, names) {
                let upright = root.rotation.inverse() * facing;
                reach(
                    a,
                    leg,
                    hip + upright * Vec3::new(side * 16.0, 8.0, -43.0),
                    upright * Vec3::new(side * 0.5, 1.0, 0.0),
                );
            }
        }
    } else {
        let [Some(left), Some(right)] = arms else {
            return false;
        };
        let shoulders = (point(a, left[0]) + point(a, right[0])) * 0.5;
        // The arms are a separate rig. Anchor the shoulders forward of the
        // camera, then lean just far enough to reach the outside grip at lock.
        root.translation = pose.eye + facing * (Vec3::new(0.0, 23.0, -15.0) - shoulders * scale);
        let mut lean = 0.0_f32;
        for (arm, target) in [left, right].into_iter().zip(pose.grips) {
            let Some(target) = target else { continue };
            let [s, e, h] = arm.map(|i| point(a, i));
            let to = facing.inverse() * (target - root.transform_point(s));
            let length = (s.distance(e) + e.distance(h)) * scale * 0.98;
            let forward = (length * length - to.x * to.x - to.z * to.z)
                .max(0.0)
                .sqrt();
            lean = lean.max(to.y - forward);
        }
        root.translation += facing * Vec3::Y * lean;
    }
    let inverse = affine(root).inverse();
    for ((arm, target), side) in arms.into_iter().zip(pose.grips).zip([-1.0, 1.0]) {
        let Some(arm) = arm else { continue };
        let outward = Vec3::X * side;
        let target =
            target.unwrap_or_else(|| root.transform_point(point(a, arm[0])) - Vec3::Z * 50.0);
        reach(
            a,
            arm,
            inverse.transform_point3(target),
            root.rotation.inverse() * facing * (outward * 0.65 - Vec3::Z),
        );
    }
    if let Some(hold) = fist {
        // The glance's left fist, reflected in the skeleton's bind frames
        // as in mirror_legs. Finger axes need not match across the hands.
        let skel = &a.skel;
        let bind = |i: usize| Mat3::from_quat(skel.bind_world[i].to_scale_rotation_translation().1);
        let reflect =
            |l, r| bind(l).transpose() * Mat3::from_diagonal(Vec3::new(-1.0, 1.0, 1.0)) * bind(r);
        for (name, track) in &hold.clip.tracks {
            if !name.starts_with("Bip01 L Finger") && !name.starts_with("Bip01 L Thumb") {
                continue;
            }
            let Some([w, x, y, z]) = track.rotation_at(hold.clip.start) else {
                continue;
            };
            let Some(&l) = skel.by_name.get(name) else {
                continue;
            };
            let rotation = Quat::from_xyzw(x, y, z, w);
            a.locals[l].rotation = rotation;
            let right = name.replacen("Bip01 L ", "Bip01 R ", 1);
            let Some(&r) = skel.by_name.get(&right) else {
                continue;
            };
            if let (Some(lp), Some(rp)) = (skel.parents[l], skel.parents[r]) {
                let mirrored =
                    reflect(lp, rp).transpose() * Mat3::from_quat(rotation) * reflect(l, r);
                a.locals[r].rotation = Quat::from_mat3(&mirrored).normalize();
            }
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
