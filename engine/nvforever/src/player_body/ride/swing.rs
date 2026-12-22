//! Stepping on and off a ride (API 0.4 `set-ride-swing`): the near foot stays down while the
//! far leg goes over behind the saddle, between the standing body and the riding pose.
use super::*;
use nvf_play::codemod_ride::RideSwing;

/// The body as it last stood on foot, its root from the feet and heading it stood at.
#[derive(Clone)]
pub(crate) struct Stood {
    locals: Vec<Transform>,
    root: Transform,
    id: u32,
}

// [design] Shares of the swing, from the ground (0) to the saddle (1).
const FROM_STANDING: [f32; 2] = [0.0, 0.3];
const TURN: [f32; 2] = [0.05, 0.5];
const HIPS_OVER: [f32; 2] = [0.2, 0.85];
const FAR_LEG: [f32; 2] = [0.15, 0.75];
const NEAR_FOOT: [f32; 2] = [0.62, 0.95];
const INTO_SEAT: [f32; 2] = [0.72, 1.0];
/// How far the far foot clears the saddle, and how far behind the rider it crosses (units).
const CLEARS: f32 = 14.0;
const BEHIND: f32 = 48.0;

fn span(on: f32, [from, to]: [f32; 2]) -> f32 {
    ease(((on - from) / (to - from)).clamp(0.0, 1.0))
}

fn standing(stand: Vec3, heading: f32) -> Transform {
    Transform { translation: stand, rotation: Quat::from_rotation_z(-heading), ..default() }
}

/// The far foot `k` of the way over behind the saddle, in the ride's own axes: a cubic whose
/// middle clears `seat`. `near` is the side stood on, 0 left and 1 right.
fn over_saddle(from: Vec3, to: Vec3, stand_x: f32, seat: Vec3, near: usize, k: f32) -> Vec3 {
    let up = (8.0 * (seat.z + CLEARS) - from.z - to.z) / 6.0;
    let away = if near == 0 { 32.0 } else { -32.0 };
    let a = Vec3::new(stand_x, seat.y - BEHIND, up);
    let b = Vec3::new(away, seat.y - BEHIND, up);
    let j = 1.0 - k;
    from * j.powi(3) + a * (3.0 * j * j * k) + b * (3.0 * j * k * k) + to * k.powi(3)
}

/// The riding pose `on` of the way from the ground to the saddle, for hips `hip` units above
/// the feet when standing.
pub(crate) fn swing_pose(seated: RidePose, swing: &RideSwing, hip: f32) -> RidePose {
    let on = swing.on();
    let frame = seated.bike_frame;
    let world = |p: Vec3| seated.bike_origin + frame * p;
    let local = |p: Vec3| frame.inverse() * (p - seated.bike_origin);
    let (stand, seat) = (local(swing.stand), local(seated.rider));
    // The side stood on: -1 the ride's left, foot 0; +1 its right, foot 1.
    let near = if stand.x < 0.0 { -1.0 } else { 1.0 };
    let facing = Quat::from_rotation_z(-swing.heading);
    let mut p = seated;
    p.bike_frame = facing.slerp(frame, span(on, TURN));
    let over = span(on, HIPS_OVER);
    let hips = (swing.stand + Vec3::Z * hip).lerp(seated_pelvis(seated.rider, frame), over);
    p.rider = hips - p.bike_frame * Vec3::Z * PELVIS_HEIGHT;
    let turn = (seated.heading - swing.heading + std::f32::consts::PI)
        .rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
    p.heading = swing.heading + turn * span(on, TURN);
    p.left_ground = None;
    for (i, side) in [-1.0, 1.0].into_iter().enumerate() {
        let peg = seated.pegs[i]
            .unwrap_or_else(|| seated.rider + frame * Vec3::new(side * 0.18, 0.30, -0.35) * 70.0);
        let goal = match seated.left_ground.filter(|_| side < 0.0) {
            Some((ground, weight)) => peg.lerp(ground, weight),
            None => peg,
        };
        let ground = swing.stand + facing * Vec3::new(side * 7.0, 8.0, 0.0);
        p.pegs[i] = Some(if side == near {
            let k = span(on, NEAR_FOOT);
            ground.lerp(goal, k) + Vec3::Z * 8.0 * (std::f32::consts::PI * k).sin()
        } else {
            let (from, to) = (local(ground), local(goal));
            world(over_saddle(from, to, stand.x, seat, usize::from(near > 0.0), span(on, FAR_LEG)))
        });
        if let Some(grip) = seated.grips[i] {
            let hangs = hips + p.bike_frame * Vec3::new(side * 20.0, 8.0, 4.0);
            let k = span(on, if side == near { [0.05, 0.35] } else { [0.3, 0.6] });
            p.grips[i] = Some(hangs.lerp(grip, k));
        }
    }
    p
}

fn mix(into: &mut [Transform], other: &[Transform], weight: f32) {
    for (a, b) in into.iter_mut().zip(other) {
        *a = blend(*a, *b, weight);
    }
}

fn blend(a: Transform, b: Transform, weight: f32) -> Transform {
    Transform {
        translation: a.translation.lerp(b.translation, weight),
        rotation: a.rotation.slerp(b.rotation, weight),
        scale: a.scale.lerp(b.scale, weight),
    }
}

/// Hip height above the soles of a straight-legged body, a little short of locked knees.
fn hip_height(a: &Animator, scale: f32) -> Option<f32> {
    let [thigh, calf, foot] =
        chain(a, ["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"])?.map(|i| point(a, i));
    Some((thigh.distance(calf) + calf.distance(foot)) * 0.98 * scale + 6.0)
}

fn fresh(a: &mut Animator) {
    let count = a.skel.locals.len();
    let skel = a.skel.clone();
    a.locals[..count].copy_from_slice(&skel.locals);
    if let Some(&i) = skel.by_name.get("Bip01") {
        a.locals[i] = Transform::IDENTITY;
    }
}

/// Poses `a` for `swing` and returns its root. `stood` is the body on foot to blend from (or
/// to, getting off).
#[allow(clippy::too_many_arguments)]
fn solve(
    a: &mut Animator,
    seated: RidePose,
    swing: &RideSwing,
    clip: Option<&BasePose>,
    hold: Option<&ClipInfo>,
    surface: Option<&BikeSurface>,
    stood: Option<&Stood>,
    scale: f32,
) -> Option<Transform> {
    let on = swing.on();
    let start = Transform { scale: Vec3::splat(scale), ..default() };
    let look = |p: RidePose| RiderView {
        facing: Quat::from_rotation_z(-p.heading) * Quat::from_rotation_x(p.pitch),
        scale,
    };
    fresh(a);
    let p = swing_pose(seated, swing, hip_height(a, scale)?);
    let mut root = start;
    if !pose_third_body(a, &mut root, p, clip, hold, look(p), None).0 {
        return None;
    }
    let into_seat = span(on, INTO_SEAT);
    if into_seat > 0.0 {
        let swung = a.locals.clone();
        fresh(a);
        let mut seat_root = start;
        if !pose_third_body(a, &mut seat_root, seated, clip, hold, look(seated), surface).0 {
            return None;
        }
        mix(&mut a.locals, &swung, 1.0 - into_seat);
        root = blend(root, seat_root, into_seat);
    }
    let from_standing = 1.0 - span(on, FROM_STANDING);
    if let Some(stood) = stood.filter(|s| from_standing > 0.0 && s.locals.len() == a.locals.len()) {
        mix(&mut a.locals, &stood.locals, from_standing);
        let on_foot = standing(swing.stand, swing.heading) * stood.root;
        root = blend(root, on_foot, from_standing);
    }
    Some(root)
}

pub(in crate::player_body) fn pose_swing(
    rig: &mut Rig,
    swing: RideSwing,
    clip: Option<&BasePose>,
    surface: Option<&BikeSurface>,
    scale: f32,
    ctx: &mut ActorCtx,
    transforms: &mut Query<&mut Transform>,
) -> bool {
    // The first frame of stepping on still finds the body as it stood.
    if !swing.off && rig.stood.as_ref().is_none_or(|s| s.id != swing.id) {
        rig.stood = rig.posed_root.filter(|_| rig.seen.is_some_and(|s| s.body)).map(|root| {
            let at = standing(swing.stand, swing.heading);
            Stood {
                locals: rig.animator.locals.clone(),
                root: Transform::from_matrix(at.to_matrix().inverse() * root.to_matrix()),
                id: swing.id,
            }
        });
    }
    let hold = rig.clip(ctx, ClipKey::Aim(Stance::Stand, "2hr", Aim::Level, false));
    let root = solve(
        &mut rig.animator, swing.pose, &swing, clip, hold.as_deref(), surface, rig.stood.as_ref(), scale,
    );
    let Some(root) = root else { return false };
    rig.animator.apply(transforms);
    if let Ok(mut t) = transforms.get_mut(rig.root) {
        *t = root;
    }
    rig.posed_root = Some(root);
    true
}

/// A drawn body: its root and joints.
#[derive(Clone)]
pub(crate) struct Drawn {
    pub root: Transform,
    pub locals: Vec<Transform>,
}

/// Another player's body `on` of the way from `ground`, on foot, to `seat`, in the saddle:
/// the same step as [`swing_pose`], between two bodies as they are drawn.
pub(crate) fn between(a: &mut Animator, ground: &Drawn, seat: &Drawn, on: f32) -> Option<Transform> {
    if [&ground.locals, &seat.locals].iter().any(|l| l.len() != a.locals.len()) {
        return None;
    }
    let pelvis = a.skel.by_name.get("Bip01 Pelvis").copied()?;
    let legs = [
        chain(a, ["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"])?,
        chain(a, ["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"])?,
    ];
    let mut read = |body: &Drawn| {
        a.locals.clone_from_slice(&body.locals);
        let hips = body.root.transform_point(point(a, pelvis));
        let feet = legs.map(|leg| {
            (body.root.transform_point(point(a, leg[2])), body.root.rotation * model_rot(a, leg[2]))
        });
        (hips, feet)
    };
    let (hips_down, feet_down) = read(ground);
    let (hips_up, feet_up) = read(seat);
    a.locals.clone_from_slice(&ground.locals);
    mix(&mut a.locals, &seat.locals, ease(on));
    let mut root = Transform {
        rotation: ground.root.rotation.slerp(seat.root.rotation, span(on, TURN)),
        ..seat.root
    };
    let hips = hips_down.lerp(hips_up, span(on, HIPS_OVER));
    root.translation = hips - root.rotation * (root.scale * point(a, pelvis));
    let frame = seat.root.rotation;
    let local = |p: Vec3| frame.inverse() * (p - hips_up);
    let near = if local(hips_down).x < 0.0 { 0 } else { 1 };
    let into = |p: Vec3| root.rotation.inverse() * (p - root.translation) / root.scale;
    for (i, leg) in legs.into_iter().enumerate() {
        let ((down, flat), (up, resting)) = (feet_down[i], feet_up[i]);
        let k = span(on, if i == near { NEAR_FOOT } else { FAR_LEG });
        let foot = if i == near {
            down.lerp(up, k) + Vec3::Z * 8.0 * (std::f32::consts::PI * k).sin()
        } else {
            hips_up + frame * over_saddle(local(down), local(up), local(hips_down).x, Vec3::ZERO, near, k)
        };
        let out = if i == 0 { -0.3 } else { 0.3 };
        reach(a, leg, into(foot), Vec3::new(out, 1.0, 0.0));
        let parent = a.skel.parents[leg[2]].map_or(Quat::IDENTITY, |p| model_rot(a, p));
        a.locals[leg[2]].rotation =
            (parent.inverse() * root.rotation.inverse() * flat.slerp(resting, k)).normalize();
    }
    Some(root)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parked() -> RidePose {
        RidePose {
            bike_origin: Vec3::new(100.0, 50.0, 10.0),
            rider: Vec3::new(100.0, 25.0, 65.0),
            bike_frame: Quat::IDENTITY,
            left_ground: Some((Vec3::new(82.0, 35.0, 12.0), 1.0)),
            pegs: [-1.0, 1.0].map(|s| Some(Vec3::new(100.0 + s * 14.0, 40.0, 38.0))),
            grips: [-1.0, 1.0].map(|s| Some(Vec3::new(100.0 + s * 24.0, 80.0, 82.0))),
            ..default()
        }
    }

    fn at(side: f32, off: bool, on: f32) -> RideSwing {
        let t = if off { 1.0 - on } else { on };
        RideSwing {
            stand: Vec3::new(100.0 + side * 44.0, 25.0, 10.0),
            heading: if off { 0.0 } else { -side * std::f32::consts::FRAC_PI_2 },
            seconds: 1.0, t, off, pose: parked(), ..default()
        }
    }

    #[test]
    fn a_swing_starts_standing_and_ends_in_the_seat() {
        for side in [-1.0, 1.0] {
            let start = swing_pose(parked(), &at(side, false, 0.0), 66.0);
            let hips = seat_target(start);
            assert!(hips.distance(at(side, false, 0.0).stand + Vec3::Z * 66.0) < 0.01);
            assert!(start.pegs.iter().all(|p| (p.unwrap().z - 10.0).abs() < 0.01), "both feet down");
            let end = swing_pose(parked(), &at(side, false, 1.0), 66.0);
            assert!(seat_target(end).distance(seat_target(parked())) < 0.01);
            assert!(end.pegs[0].unwrap().distance(parked().left_ground.unwrap().0) < 0.01);
            assert!(end.pegs[1].unwrap().distance(parked().pegs[1].unwrap()) < 0.01);
            assert!(end.grips[1].unwrap().distance(parked().grips[1].unwrap()) < 0.01);
        }
    }

    #[test]
    fn the_far_leg_goes_over_and_nothing_jumps() {
        for (side, off) in [(-1.0, false), (1.0, false), (-1.0, true), (1.0, true)] {
            let far = usize::from(side < 0.0);
            let mut last = swing_pose(parked(), &at(side, off, 0.0), 66.0);
            let mut crossed = false;
            for i in 1..=60 {
                let p = swing_pose(parked(), &at(side, off, i as f32 / 60.0), 66.0);
                for (a, b) in p.pegs.iter().chain(&p.grips).zip(last.pegs.iter().chain(&last.grips)) {
                    assert!(a.unwrap().distance(b.unwrap()) < 11.0, "step {i}");
                }
                assert!(seat_target(p).distance(seat_target(last)) < 4.0);
                // Over the middle of the ride only above the saddle.
                let foot = p.pegs[far].unwrap();
                if (foot.x - 100.0).abs() < 8.0 {
                    crossed = true;
                    assert!(foot.z > 65.0 + 6.0, "foot {foot} at step {i}");
                }
                last = p;
            }
            assert!(crossed);
        }
    }

    #[test]
    fn a_solved_swing_keeps_bone_lengths_and_meets_both_ends() {
        let (mut a, seat_root) = posed_test_rider(parked());
        let seat_hip = seat_root.transform_point(point(&a, a.skel.by_name["Bip01 Pelvis"]));
        let lengths = |a: &Animator| {
            [["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"], ["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"]]
                .map(|names| {
                    let [x, y, z] = chain(a, names).unwrap().map(|i| point(a, i));
                    [x.distance(y), y.distance(z)]
                })
        };
        let rest = lengths(&a);
        for i in 0..=30 {
            let on = i as f32 / 30.0;
            let root = solve(&mut a, parked(), &at(-1.0, false, on), None, None, None, None, 1.0).unwrap();
            for (now, was) in lengths(&a).as_flattened().iter().zip(rest.as_flattened()) {
                assert!((now - was).abs() < 0.05, "a leg stretched at {on}");
            }
            assert!(root.is_finite());
            if i == 30 {
                let hip = root.transform_point(point(&a, a.skel.by_name["Bip01 Pelvis"]));
                assert!(hip.distance(seat_hip) < 12.0, "{hip} {seat_hip}");
            }
        }
    }

    #[test]
    fn another_players_step_meets_both_drawn_bodies() {
        let (mut a, seat_root) = posed_test_rider(parked());
        let seat = Drawn { root: seat_root, locals: a.locals.clone() };
        fresh(&mut a);
        let ground = Drawn {
            root: Transform::from_xyz(56.0, 25.0, 76.0).with_rotation(Quat::from_rotation_z(-1.57)),
            locals: a.locals.clone(),
        };
        let feet = |a: &Animator, root: &Transform| ["Bip01 L Foot", "Bip01 R Foot", "Bip01 Pelvis"]
            .map(|n| root.transform_point(point(a, a.skel.by_name[n])));
        let mut last: Option<[Vec3; 3]> = None;
        for i in 0..=60 {
            let on = i as f32 / 60.0;
            let root = between(&mut a, &ground, &seat, on).unwrap();
            let now = feet(&a, &root);
            for end in [(0, &ground), (60, &seat)].into_iter().filter(|e| e.0 == i) {
                a.locals.clone_from_slice(&end.1.locals);
                for (x, y) in now.iter().zip(feet(&a, &end.1.root)) {
                    assert!(x.distance(y) < 1.0, "step {i}: {x} {y}");
                }
            }
            if let Some(last) = last {
                assert!(now.iter().zip(last).all(|(x, y)| x.distance(y) < 11.0), "step {i}");
            }
            last = Some(now);
        }
        a.locals.pop();
        assert!(between(&mut a, &ground, &seat, 0.5).is_none());
    }
}
