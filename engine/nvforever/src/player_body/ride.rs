//! Bike pose in the player skeleton's native Z-up game coordinates.
use super::*;
use nvf_play::codemod_ride::RidePose;

// Owned by the mesh entity, so switching bikes or unloading the mod cannot
// leave the previous package's pose active.
#[derive(Component)]
pub(crate) struct BasePose {
    frames: usize,
    tracks: Vec<(String, Vec<Quat>)>,
}

impl BasePose {
    pub(crate) fn load(bridge: &nvf_play::codemod_p2a::Phase2aBridge, id: &str) -> Option<Self> {
        let clip = bridge
            .read_mod_asset(id, "assets/anims/ride_pose.json", &[".json"], 1024 * 1024)
            .ok()
            .and_then(|bytes| Self::decode(&bytes));
        if let Some(c) = &clip {
            info!(
                "mod ride: base pose clip loaded ({} bones, {} frames)",
                c.tracks.len(),
                c.frames
            );
        } else {
            info!("mod ride: base pose clip missing, using built-in pose");
        }
        clip
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        #[derive(serde::Deserialize)]
        struct FilePose {
            fps: u32,
            bones: std::collections::BTreeMap<String, Vec<[f32; 4]>>,
        }
        let file: FilePose = serde_json::from_slice(bytes).ok()?;
        let frames = file.bones.get("Bip01 Pelvis")?.len();
        if frames == 0 || file.fps != 30 || !file.bones.contains_key("Bip01 Spine") {
            return None;
        }
        let mut tracks = Vec::new();
        for (name, keys) in file.bones {
            if !name.starts_with("Bip01 ") || keys.len() != frames {
                return None;
            }
            let mut rotations = Vec::with_capacity(frames);
            for key in keys {
                let q = Quat::from_array(key);
                if !(0.99..=1.01).contains(&q.length_squared()) {
                    return None;
                }
                rotations.push(q.normalize());
            }
            tracks.push((name, rotations));
        }
        Some(Self { frames, tracks })
    }

    fn apply(&self, a: &mut Animator, bind: Quat, pose: RidePose) {
        let time = pose.seconds * 30.0 * 0.4;
        let i = time.floor() as usize % self.frames;
        let freeze = ease(pose.speed_fraction / 0.6);
        // Resolve every target frame before mutating any parent, including
        // the ride-specific identity override on Bip01.
        let mut updates = Vec::with_capacity(self.tracks.len());
        for (name, keys) in &self.tracks {
            let Some(&bone) = a.skel.by_name.get(name.as_str()) else {
                continue;
            };
            let model = a.model_space(bone).to_scale_rotation_translation().1;
            let delta = keys[i]
                .slerp(keys[(i + 1) % self.frames], time.fract())
                .slerp(keys[0], freeze);
            updates.push((
                bone,
                retarget(a.locals[bone].rotation, bind.inverse() * model, delta),
            ));
        }
        for (bone, rotation) in updates {
            a.locals[bone].rotation = rotation;
        }
    }
}

// The bake already conjugated each local delta by its source T-pose
// orientation. Undo the target bone's rest orientation in that same frame.
fn retarget(rest: Quat, bone_to_body: Quat, delta: Quat) -> Quat {
    (rest * (bone_to_body.inverse() * delta * bone_to_body)).normalize()
}

#[test]
fn identity_delta_preserves_local_rest() {
    let rest = Quat::from_rotation_y(0.7);
    let result = retarget(rest, Quat::from_rotation_x(-1.2), Quat::IDENTITY);
    assert!(result.dot(rest).abs() > 0.99999);
}

#[test]
fn right_elbow_flexes_from_outward_to_forward() {
    use std::f32::consts::FRAC_PI_2;
    // Local +Y runs down the forearm, local +X is body up.
    let frame = Quat::from_mat3(&Mat3::from_cols(Vec3::Z, Vec3::X, Vec3::Y));
    let parent = Quat::from_rotation_y(0.4);
    let rest = parent.inverse() * frame;
    let bent = retarget(rest, frame, Quat::from_rotation_z(FRAC_PI_2));
    assert!((parent * bent * Vec3::Y).distance(Vec3::Y) < 1e-5);
    assert!((parent * bent * Vec3::X).distance(Vec3::Z) < 1e-5);
}

// [design] Distances use 70 game units per metre. Angles below are degrees.
const BREATH_HZ: f32 = 0.25;
const FAST_BREATH_HZ: f32 = 0.45;
const BREATH_PITCH: f32 = 0.6;
const SHOULDER_RISE: f32 = 0.004 * 70.0;
const TUCK_START: f32 = 0.6;
const TUCK_PITCH: f32 = 8.0;
const SACCADE: f32 = 3.0;
const GLANCE: f32 = 35.0;
const WRIST_ROLL: f32 = 25.0;
const BRAKE_CURL: f32 = 6.0;
const WIND: f32 = 0.3;

fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn noise(slot: i32, seed: u32) -> f32 {
    let x = (slot as u32).wrapping_mul(0x9e37_79b9) ^ seed;
    let x = (x ^ (x >> 16)).wrapping_mul(0x85eb_ca6b);
    (x ^ (x >> 13)) as f32 / u32::MAX as f32
}

// Offset each event by up to a third of its period. Adjacent events
// stay 2–4 s apart for saccades and 3–6 s apart for stopped glances.
fn glance(t: f32, period: f32, seed: u32) -> f32 {
    let start = |i: i32| period * (i as f32 + noise(i, seed) / 3.0);
    let mut i = (t / period).floor() as i32;
    if t < start(i) {
        i -= 1;
    }
    let yaw = |j| {
        let sign = if j & 1 == 0 { 1.0 } else { -1.0 };
        sign * (0.25 + 0.75 * noise(j, !seed))
    };
    yaw(i - 1) + (yaw(i) - yaw(i - 1)) * ease((t - start(i)) / (0.18 * period))
}

#[derive(Clone, Copy, Default)]
struct Life {
    breath: f32,
    tuck: f32,
    gaze: f32,
    wind: f32,
    roll: f32,
    brake: f32,
}

fn life(p: RidePose) -> Life {
    let t = p.seconds;
    let speed = p.speed_fraction;
    let phase = std::f32::consts::TAU * t;
    // Crossfade fixed clocks so acceleration never jumps the breathing phase.
    let breath =
        (1.0 - speed) * (phase * BREATH_HZ).sin() + 0.45 * speed * (phase * FAST_BREATH_HZ).sin();
    let stopped = p.left_ground.map_or(0.0, |(_, weight)| ease(weight));
    let scan = GLANCE * glance(t, 4.5, 79);
    let focus = SACCADE * glance(t, 3.0, 31);
    Life {
        breath,
        tuck: ease((speed - TUCK_START) / (1.0 - TUCK_START)),
        gaze: (focus + (scan - focus) * stopped).to_radians(),
        wind: WIND.to_radians() * speed * (0.6 * (phase * 11.0).sin() + 0.4 * (phase * 17.0).sin()),
        roll: WRIST_ROLL.to_radians() * p.throttle,
        brake: BRAKE_CURL.to_radians() * p.brake,
    }
}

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
    clip: Option<&BasePose>,
    scale: f32,
    ctx: &mut ActorCtx,
    transforms: &mut Query<&mut Transform>,
) -> bool {
    static ON: std::sync::Once = std::sync::Once::new();
    ON.call_once(|| info!("mod ride: rider life on"));
    let motion = life(pose);
    let hold = rig.clip(ctx, ClipKey::Aim(Stance::Stand, "2hr", Aim::Level, false));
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
    let facing = Quat::from_rotation_z(-pose.heading) * Quat::from_rotation_x(pose.pitch);
    let banked = pose.bike_frame;
    let mut root = Transform {
        rotation: banked,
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
        root.translation = seat_target(pose) - root.rotation * (hip * scale);
        let inverse = affine(root).inverse();
        let bike = root.rotation.inverse() * banked;
        // The peg solver needs the standing sole, even when the source
        // animation has its toes pointed down at a pedal.
        let soles = ["Bip01 L Foot", "Bip01 R Foot"].map(|name| {
            let i = *a.skel.by_name.get(name)?;
            Some(a.model_space(i).to_scale_rotation_translation().1)
        });
        if let Some(clip) = clip {
            clip.apply(a, bind, pose);
        }
        if let Some(&spine) = a.skel.by_name.get("Bip01 Spine") {
            let origin = point(a, spine);
            let mut pitch = if clip.is_some() {
                0.0
            } else {
                10_f32.to_radians()
            };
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
            const HANG: f32 = 6_f32.to_radians();
            const LOOK: f32 = 10_f32.to_radians();
            pitch += (TUCK_PITCH * motion.tuck - BREATH_PITCH * motion.breath).to_radians();
            let torso = Quat::from_axis_angle(bike * Vec3::Y, HANG * pose.hang_off)
                * Quat::from_axis_angle(bike * Vec3::X, -pitch);
            turn(a, spine, torso);
            // Lift only the upper body, in the spine parent's coordinates.
            let lift = bike * Vec3::Z * (SHOULDER_RISE * motion.breath / scale);
            let local = a.skel.parents[spine].map_or(lift, |parent| {
                a.model_space(parent).inverse().transform_vector3(lift)
            });
            a.locals[spine].translation += local;
            if let Some(&neck) = a
                .skel
                .by_name
                .get("Bip01 Neck")
                .or_else(|| a.skel.by_name.get("Bip01 Head"))
            {
                // Some rigs skin both eyes directly to the head. Preserve the
                // same total gaze angle when separate eye nodes are available.
                let eyes = [
                    ["Bip01 L Eye", "Bip01 R Eye"],
                    ["EyeLeft", "EyeRight"],
                    ["LeftEye", "RightEye"],
                ]
                .into_iter()
                .find_map(|[l, r]| Some([*a.skel.by_name.get(l)?, *a.skel.by_name.get(r)?]));
                let eye_yaw = if eyes.is_some() {
                    (motion.gaze * 0.65).clamp(-SACCADE.to_radians(), SACCADE.to_radians())
                } else {
                    0.0
                };
                let gaze = -LOOK * pose.hang_off + motion.gaze - eye_yaw;
                let level = root.rotation.inverse()
                    * facing
                    * Quat::from_rotation_z(gaze)
                    * Quat::from_rotation_x(motion.wind)
                    * bike.inverse();
                turn(a, neck, level * torso.inverse());
                if let Some(eyes) = eyes {
                    let axis = root.rotation.inverse() * facing * Vec3::Z;
                    for eye in eyes {
                        turn(a, eye, Quat::from_axis_angle(axis, eye_yaw));
                    }
                }
            }
        }
        for ((side, names, toe), (peg, sole)) in [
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
        .zip(pose.pegs.into_iter().zip(soles))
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
                if let (Some(_), Some(sole)) = (clip, sole) {
                    let current = a.model_space(leg[2]).to_scale_rotation_translation().1;
                    turn(a, leg[2], sole * current.inverse());
                }
                plant_foot(
                    a,
                    leg,
                    toe,
                    inverse.transform_point3(peg),
                    bike,
                    side,
                    pose.hang_off,
                );
            }
        }
    } else {
        let [Some(left), Some(right)] = arms else {
            return false;
        };
        // Keep the shirt behind the eye. Align the bind shoulder line with
        // bike right even when the first-person skeleton has a rotated bind.
        let across = point(a, right[0]) - point(a, left[0]);
        root.rotation *= Quat::from_rotation_z(-across.y.atan2(across.x));
        if let Some(clip) = clip {
            clip.apply(a, root.rotation.inverse() * banked, pose);
        }
        let shoulders = (point(a, left[0]) + point(a, right[0])) * 0.5;
        root.translation =
            pose.eye + banked * Vec3::new(0.0, -5.0, -16.0) - root.rotation * (shoulders * scale);
    }
    let inverse = affine(root).inverse();
    let bike = root.rotation.inverse() * banked;
    let bar = match pose.grips {
        [Some(l), Some(r)] => inverse
            .transform_vector3(r - l)
            .normalize_or(bike * Vec3::X),
        _ => bike * Vec3::X,
    };
    for ((arm, target), side) in arms.into_iter().zip(pose.grips).zip([-1.0, 1.0]) {
        let Some(arm) = arm else { continue };
        if let Some(grip) = target {
            // Rotate both the palm and its offset about the steered bar.
            let hand_frame = wrist_frame(bike, bar, side, motion.roll);
            grip_arm(
                a,
                arm,
                inverse.transform_point3(grip),
                bike,
                hand_frame,
                side,
                rig.view == View::First,
                clip.is_some(),
                motion,
            );
            curl(a, hold.as_deref(), clip, hand_frame, side, motion.brake);
        } else {
            let target = point(a, arm[0]) - inverse.transform_vector3(Vec3::Z * 50.0);
            reach(a, arm, target, elbow_pole(bike, side));
        }
    }
    if rig.view == View::Third {
        let pelvis = a.skel.by_name["Bip01 Pelvis"];
        clamp_seat(&mut root, point(a, pelvis), pose);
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

// The rider marker is the seat surface. Distances are in game units.
const PELVIS_HEIGHT: f32 = 0.12 * 70.0;
const SEAT_HALF_WIDTH: f32 = 0.10 * 70.0;
const MAX_SLIDE: f32 = 0.08 * 70.0;

fn seat_target(pose: RidePose) -> Vec3 {
    pose.rider + pose.bike_frame * Vec3::new(MAX_SLIDE * pose.hang_off, 0.0, PELVIS_HEIGHT)
}

fn clamp_seat(root: &mut Transform, hip: Vec3, pose: RidePose) {
    let local = pose.bike_frame.inverse() * (root.transform_point(hip) - pose.rider);
    let correction = Vec3::new(
        local.x.clamp(-SEAT_HALF_WIDTH, SEAT_HALF_WIDTH) - local.x,
        0.0,
        (PELVIS_HEIGHT - local.z).max(0.0),
    );
    root.translation += pose.bike_frame * correction;
}

fn plant_foot(
    a: &mut Animator,
    leg: [usize; 3],
    toe: &str,
    peg: Vec3,
    bike: Quat,
    side: f32,
    hang_off: f32,
) {
    let opening = (15.0 + 10.0 * (side * hang_off).max(0.0)).to_radians();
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
        bike * Vec3::new(side * opening.tan(), 1.0, 0.0),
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

fn wrist_frame(bike: Quat, bar: Vec3, side: f32, roll: f32) -> Quat {
    if side > 0.0 {
        Quat::from_axis_angle(bar, roll) * bike
    } else {
        bike
    }
}

fn grip_arm(
    a: &mut Animator,
    arm: [usize; 3],
    grip: Vec3,
    bike: Quat,
    hand_frame: Quat,
    side: f32,
    first: bool,
    authored: bool,
    motion: Life,
) {
    let [s, e, h] = arm.map(|i| point(a, i));
    let hand = arm[2];
    let (wrist, desired) = palm_target(a, hand, grip, hand_frame, side);
    let forward = bike * Vec3::Y;
    // The torso brings the shoulders closer as it tucks. At steering lock
    // move only the shoulder by any remaining reach deficit.
    let span = if first {
        arm_span(s, e, h, 35.0 + motion.tuck * 12.0)
    } else {
        arm_span(s, e, h, 16.0 + motion.tuck * 12.0)
    };
    if first || wrist.distance(s) > span {
        let shift = wrist - s - (wrist - s).normalize_or(forward) * span;
        if let Some(parent) = a.skel.parents[arm[0]] {
            let local = a.model_space(parent).inverse().transform_vector3(shift);
            a.locals[arm[0]].translation += local;
        }
    }
    // Move the elbow around the shoulder-wrist line without shaking the grip.
    let axis = (wrist - point(a, arm[0])).normalize_or(forward);
    let mut pole = elbow_pole(bike, side);
    if authored {
        // Project the animated elbow off its shoulder-wrist line. Keep an
        // outward bias when the handlebars turn across the rider.
        let line = (h - s).normalize_or(forward);
        let bend = (e - s).reject_from_normalized(line);
        if let Some(dir) = bend.try_normalize() {
            pole = pole.normalize().lerp(dir, 0.45);
        }
    }
    let pole = Quat::from_axis_angle(axis, side * motion.wind) * pole;
    reach(a, arm, wrist, pole);
    if let Some(desired) = desired {
        let current = a.model_space(hand).to_scale_rotation_translation().1;
        turn(a, hand, desired * current.inverse());
    }
}

fn curl(
    a: &mut Animator,
    hold: Option<&ClipInfo>,
    clip: Option<&BasePose>,
    bike: Quat,
    side: f32,
    brake: f32,
) {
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
        // Keep authored finger curls. Only fill missing tracks from the
        // built-in grip, then apply the live brake on either base.
        if !clip.is_some_and(|c| {
            c.tracks
                .binary_search_by(|(n, _)| n.as_str().cmp(name))
                .is_ok()
        }) {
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
        if side > 0.0 && matches!(digit, "Finger1" | "Finger2") && brake > 0.0 {
            turn(a, i, Quat::from_axis_angle(bike * Vec3::X, -brake));
        }
    }
}

#[test]
fn breathing_and_tuck_follow_speed() {
    let sample = |seconds, speed_fraction| {
        life(RidePose {
            seconds,
            speed_fraction,
            ..default()
        })
    };
    let rest = sample(1.0, 0.0);
    assert!((rest.breath - 1.0).abs() < 1e-5);
    assert_eq!(rest.wind, 0.0);
    assert_eq!(sample(0.0, TUCK_START).tuck, 0.0);
    assert!((sample(0.0, 0.8).tuck - 0.5).abs() < 1e-5);
    let fast = sample(0.25 / FAST_BREATH_HZ, 1.0);
    assert!((fast.breath - 0.45).abs() < 1e-5);
    assert_eq!(fast.tuck, 1.0);
    assert!(sample(0.02, 1.0).wind.abs() > 0.001);
}

#[test]
fn gaze_is_repeatable_bounded_and_eased() {
    for (foot, limit) in [(None, SACCADE), (Some((Vec3::ZERO, 1.0)), GLANCE)] {
        let mut previous = 0.0;
        let mut range = (0.0_f32, 0.0_f32);
        for i in 0..6000 {
            let pose = RidePose {
                seconds: i as f32 * 0.01,
                left_ground: foot,
                ..default()
            };
            let yaw = life(pose).gaze;
            assert_eq!(yaw, life(pose).gaze);
            assert!(yaw.abs() <= limit.to_radians());
            assert!(i == 0 || (yaw - previous).abs() < 2_f32.to_radians());
            previous = yaw;
            range = (range.0.min(yaw), range.1.max(yaw));
        }
        assert!(range.0 < -0.2 * limit.to_radians() && range.1 > 0.2 * limit.to_radians());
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
        grip_arm(
            &mut a,
            [1, 2, 3],
            grip,
            bike,
            bike,
            side,
            false,
            false,
            Life::default(),
        );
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

        let motion = life(RidePose {
            throttle: 1.0,
            speed_fraction: 1.0,
            seconds: 0.02,
            ..default()
        });
        let frame = wrist_frame(bike, bike * Vec3::X, side, motion.roll);
        let expected = if side > 0.0 { 25.0 } else { 0.0 };
        assert!((frame.angle_between(bike).to_degrees() - expected).abs() < 0.1);
        grip_arm(
            &mut a,
            [1, 2, 3],
            grip,
            bike,
            frame,
            side,
            false,
            false,
            motion,
        );
        let palm = a.model_space(3).transform_point3(Vec3::new(0.0, 4.8, -3.0));
        assert!(palm.distance(grip) < 1.0);
        curl(&mut a, None, None, frame, side, 0.0);
        let relaxed = a.locals[4].rotation;
        a.locals[4].rotation = Quat::IDENTITY;
        curl(&mut a, None, None, frame, side, BRAKE_CURL.to_radians());
        let delta = relaxed.angle_between(a.locals[4].rotation).to_degrees();
        assert!((delta - if side > 0.0 { BRAKE_CURL } else { 0.0 }).abs() < 0.1);
    }
}

#[test]
fn feet_follow_exported_pegs_with_knees_forward() {
    let bike = Quat::from_rotation_z(0.7) * Quat::from_rotation_y(-0.24);
    for (side, lateral) in [(-1.0, -0.213), (1.0, 0.222)] {
        // Centred on the new rider marker, in right/forward/up coordinates.
        let peg = Vec3::new(lateral - 0.005, 0.087, -0.542) * 70.0;
        for hang_off in [-1.0, 0.0, 1.0] {
            let hip = Vec3::new(side * 7.0 + MAX_SLIDE * hang_off, 0.0, PELVIS_HEIGHT);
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
            plant_foot(&mut a, [1, 2, 3], "toe", bike * peg, bike, side, hang_off);
            let [knee, ankle, ball] = [2, 3, 4].map(|i| bike.inverse() * point(&a, i));
            assert!((ball.x - ankle.x).abs() < 0.01 && ball.y > ankle.y);
            assert!(ball.distance(peg) < 1.0 && ball.z < hip.z);
            assert!(knee.y > hip.y && knee.y > ankle.y && knee.z > peg.z && knee.z < hip.z);
            let angle = (hip - knee).angle_between(ankle - knee).to_degrees();
            if hang_off == 0.0 {
                assert!((95.0..=120.0).contains(&angle), "{angle}");
            }
        }
    }
}

#[test]
fn pelvis_stays_on_seat_in_both_turns_and_upright() {
    for hang_off in [-1.0_f32, 0.0, 1.0] {
        let frame = Quat::from_rotation_z(0.7)
            * Quat::from_rotation_x(0.13)
            * Quat::from_rotation_y(hang_off * 40_f32.to_radians());
        let pose = RidePose {
            rider: Vec3::new(15.0, -30.0, 20.0),
            bike_frame: frame,
            hang_off,
            ..default()
        };
        let hip = Vec3::new(2.0, 3.0, 40.0);
        let mut root =
            Transform::from_translation(seat_target(pose) - frame * hip).with_rotation(frame);
        clamp_seat(&mut root, hip, pose);
        let local = frame.inverse() * (root.transform_point(hip) - pose.rider) / 70.0;
        assert!(local.z >= 0.12 - 1e-6 && local.x.abs() <= 0.10);
        assert!((local.x - hang_off * 0.08).abs() < 1e-6);

        // Simulate a later layer moving the hip below and beyond the seat.
        root.translation += frame * Vec3::new(20.0 * hang_off, 0.0, -10.0);
        clamp_seat(&mut root, hip, pose);
        let local = frame.inverse() * (root.transform_point(hip) - pose.rider) / 70.0;
        assert!(local.z >= 0.12 - 1e-6 && local.x.abs() <= 0.10 + 1e-6);
    }
}
