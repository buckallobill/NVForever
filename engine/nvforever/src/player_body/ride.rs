//! Bike pose in the player skeleton's native Z-up game coordinates.
use super::*;
use nvf_play::codemod_ride::{BikeSurface, RidePose};

/// Root, bones, pelvis and both thighs.
pub(crate) type ThirdSkeleton<'a> = (Entity, &'a [Entity], Entity, [Option<Entity>; 2]);

pub(crate) fn third_skeleton(body: &PlayerBody) -> Option<ThirdSkeleton<'_>> {
    let rig = &body.body.as_ref()?.third;
    let a = &rig.animator;
    let bone = |name: &str| a.nodes.get(*a.skel.by_name.get(name)?).copied();
    Some((rig.root, &a.nodes, bone("Bip01 Pelvis")?, [bone("Bip01 L Thigh"), bone("Bip01 R Thigh")]))
}

/// The node of a bone of the body drawn in third person.
pub(crate) fn third_bone(body: &PlayerBody, name: &str) -> Option<Entity> {
    let a = &body.body.as_ref()?.third.animator;
    a.nodes.get(*a.skel.by_name.get(name)?).copied()
}

/// Per-frame clearance readout (metres) of the posed rider against the bike mesh.
/// Negative values indicate the skinned body is inside the bike.
#[derive(Clone, Copy, Debug)]
pub(super) struct BodyCheck {
    pub pelvis_up: f32,
    pub belly_gap: f32,
    pub knee_gap_l: f32,
    pub knee_gap_r: f32,
    pub leg_penetration: f32,
}

/// Whether a camera at `at` looks from a seat whose eye is at one of `eyes`.
pub(super) fn from_the_seat(at: Vec3, eyes: &[Vec3]) -> bool {
    eyes.iter().any(|eye| at.distance_squared(*eye) <= 55.0 * 55.0)
}

/// A code-mod car's view is a camera layer its script writes after the body is posed, so
/// the camera [`drive_body`] read was last frame's: draw the arms or the body by the one
/// that draws this frame. The eye they were posed on counts too, for a layer placed a
/// frame behind.
///
/// A passenger's walking arms and weapon are moved whole onto that camera, so they ride
/// and look with it; from outside the seat the body is drawn in their place.
pub(crate) fn show_drawn_car_view(
    mut body: ResMut<PlayerBody>,
    mut commands: Commands,
    mut visibility: Query<&mut Visibility>,
    mut transforms: Query<&mut Transform>,
    parents: Query<&ChildOf>,
    cameras: Query<Entity, With<nvf_play::PlayerCamera>>,
    (phase2d, cars): (Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>, Option<Res<crate::codemod_vehicles::CodemodVehiclesRenderState>>),
) {
    let Some(view) = body.car_view.take() else { return };
    let (Some(bridge), Some(cars)) = (phase2d.as_deref(), cars.as_deref()) else { return };
    let Some(now) = cars.player_ride_pose(bridge, &|e| placed_now(e, &transforms, &parents)) else { return };
    let camera = cameras.iter().next().and_then(|e| placed_now(e, &transforms, &parents));
    let Some((rotation, at)) = camera else { return };
    let eye = Vec3::from_array(nvf_play::space::to_game(at));
    let seated = from_the_seat(eye, &[now.eye, view.pose.eye]);
    let Some(rigs) = body.body.as_mut() else { return };
    if let Some((seen, first)) = view.walking.filter(|_| seated) {
        show_rigs(rigs, &mut commands, &mut visibility, seen, first, view.hidden);
        let ahead = Vec3::from_array(nvf_play::space::to_game(rotation * Vec3::NEG_Z));
        let Some([outer, _]) = rigs.first.as_ref().and_then(|f| f.lens) else { return };
        if let Ok(mut t) = transforms.get_mut(outer) {
            t.translation = eye;
            t.rotation = look_frame(ahead);
        }
        return;
    }
    let third = view.third && (!seated || view.crossing);
    // A car's view moves no arms to a mod's eye: nothing for a mirror to keep.
    let seen = Seen { body: third, head: third, arms: third, weapon: false, mirrored: false };
    show_rigs(rigs, &mut commands, &mut visibility, seen, view.first && (seated || view.crossing), view.hidden);
}

/// `NVF_INTERP_TRACE=1`: once a frame while the player rides, what of them is drawn and
/// how far the camera is from the seat's eye.
pub(crate) fn trace_seated_view(
    frame: Res<bevy::diagnostic::FrameCount>,
    body: Option<Res<PlayerBody>>,
    ride: Option<Res<nvf_play::codemod_ride::RideToggle>>,
    (phase2d, cars): (Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>, Option<Res<crate::codemod_vehicles::CodemodVehiclesRenderState>>),
    cameras: Query<&GlobalTransform, With<nvf_play::PlayerCamera>>,
    globals: Query<&GlobalTransform>,
    shown: Query<&InheritedVisibility>,
) {
    let place = |e: Entity| -> Option<(Quat, Vec3)> {
        let (_, rotation, at) = globals.get(e).ok()?.to_scale_rotation_translation();
        Some((rotation, at))
    };
    let car = phase2d.as_deref().zip(cars.as_deref()).and_then(|(bridge, cars)| cars.player_ride_pose(bridge, &place));
    let bike = ride.as_deref().and_then(|r| r.pose());
    let Some((kind, pose)) = bike.map(|p| ("bike", p)).or(car.map(|p| ("car", p))) else { return };
    let (Ok(camera), Some(rigs)) = (cameras.single(), body.as_deref().and_then(|b| b.body.as_ref())) else { return };
    let at = Vec3::from_array(nvf_play::space::to_game(camera.translation()));
    let drawn = |e: Entity| shown.get(e).is_ok_and(|v| v.get());
    let arms = rigs.first.as_ref().is_some_and(|f| drawn(f.root));
    let third = rigs.third.seen.is_some_and(|seen| seen.body) && drawn(rigs.third.root);
    let driver = pose.grips.iter().any(Option::is_some);
    info!(
        "view-trace frame={} ride={kind} driver={driver} eye_cm={:.1} arms={arms} body={third}",
        frame.0,
        at.distance(pose.eye) / 0.7
    );
}

/// A shot is taken before the car is drawn for this frame: move where it starts, at the
/// eye and at the muzzle, by what the car will have moved by then.
pub(crate) fn carry_passenger_shot(
    body: Res<PlayerBody>,
    time: Res<Time>,
    (phase2d, cars): (Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>, Option<Res<crate::codemod_vehicles::CodemodVehiclesRenderState>>),
    mut player: ResMut<Player>,
    mut anim: ResMut<WeaponAnim>,
) {
    if !body.carry_shot {
        return;
    }
    let Some(velocity) = phase2d.as_deref().zip(cars.as_deref()).and_then(|(bridge, cars)| cars.seat_velocity(bridge)) else { return };
    let step = nvf_play::space::to_game(velocity * time.delta_secs());
    let carried = |p: [f32; 3]| [p[0] + step[0], p[1] + step[1], p[2] + step[2]];
    player.body_eye = player.body_eye.map(carried);
    anim.muzzle = anim.muzzle.map(carried);
}

// Check the actual entity chains after pose edits, before propagation.
// Animator::model_space alone cannot see edits made to ECS bones or the bike.
pub(crate) fn lock_rendered_seat(
    (ride, body): (Option<Res<nvf_play::codemod_ride::RideToggle>>, Res<PlayerBody>),
    passengers: Option<ResMut<crate::vehicle_passengers::VehiclePassengersState>>,
    (bikes, parents): (Query<&nvf_play::codemod_ride::RideMesh>, Query<&ChildOf>),
    mut transforms: Query<&mut Transform>,
    mut last_check: Local<Option<std::time::Instant>>,
    (phase2d, cars): (Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>, Option<Res<crate::codemod_vehicles::CodemodVehiclesRenderState>>),
    (death, knock): (Option<Res<crate::death_cam::DeathCam>>, Option<Res<crate::player_knockdown::PlayerKnockdown>>),
) {
    let car = passengers.and_then(|mut state| state.player_car_seat.take());
    // The arms at a car's wheel were solved on the car as last propagated, a frame behind the
    // car drawn now and the view that rides in it: move them by what the car has moved.
    if let (Some(from), Some(bridge), Some(cars)) = (body.car_arms, phase2d.as_deref(), cars.as_deref()) {
        let now = cars.player_ride_pose(bridge, &|e| placed_now(e, &transforms, &parents));
        if let (Some(to), Some(rig)) = (now, body.body.as_ref().and_then(|b| b.first.as_ref())) {
            let node = rig.lens.map_or(rig.root, |[outer, _]| outer);
            if let Ok(mut actual) = transforms.get_mut(node) {
                *actual = carried_root(*actual, from, to);
            }
        }
    }
    // A ragdoll has the body: a bike thrown off may still count as ridden for a moment, and the seat drew the
    // flying body back onto it, one picture here and the next there.
    if death.is_some_and(|d| d.down()) || knock.is_some_and(|k| k.ragdolled()) {
        return;
    }
    let ridden = body.ridden;
    let Some(body) = body.body.as_ref() else { return };
    let rig = &body.third;
    if !rig.seen.is_some_and(|seen| seen.body) {
        return;
    }
    let a = &rig.animator;
    let Some(&hip) = a.skel.by_name.get("Bip01 Pelvis") else { return };
    let relative = |node, parent| {
        crate::vehicle_passengers::point_in_root(parent, node, &transforms, &parents)
    };
    if let Some((marker, frame)) = car {
        // The body solver ran before this frame's vehicle draw. Keep its bind rotation
        // and move the animated hip to the same drawn marker as the other passengers.
        let Some(pelvis) = relative(a.nodes[hip], rig.root) else { return };
        if let Ok(mut actual) = transforms.get_mut(rig.root) {
            let correction = seated_pelvis(marker, frame) - actual.transform_point(pelvis);
            actual.translation += correction;
        }
        return;
    }
    let Some(toggle) = ride.as_deref() else { return };
    let Some(pose) = toggle.pose() else { return };
    let Some(bike) = toggle.mounted_root() else {
        // A co-op guest's seat was moved to the host's newest pose after the body was solved.
        if let (Some(from), Some(root)) = (ridden, rig.posed_root) {
            let drawn = carried_root(root, from, pose);
            if let Ok(mut actual) = transforms.get_mut(rig.root) {
                *actual = drawn;
            }
            lock_rendered_grips(a, (root, from), (drawn, pose.bike_frame, pose.grips), &parents, &mut transforms);
        }
        return;
    };
    let (Some(root), Ok(mesh), Ok(&tf)) = (rig.posed_root, bikes.get(bike), transforms.get(bike))
        else { return };
    let (Some(marker), Some(pelvis)) = (relative(mesh.rider, bike), relative(a.nodes[hip], rig.root))
        else { return };
    // Preserve the solved lift/back clearance in mesh coordinates. The bike is
    // in Bevy space, the rig under WorldRoot is in game coordinates.
    let gap = pose.bike_frame.inverse() * (root.transform_point(point(a, hip)) - pose.rider);
    // The drawn marker is on the bike's middle line: a mod's shift of the hips to the inside is kept.
    let target = rendered_pelvis_target(&tf, marker, gap)
        + Vec3::from_array(nvf_play::space::to_game(tf.rotation * Vec3::Z * hip_shift(pose)));
    if let Ok(mut actual) = transforms.get_mut(rig.root) {
        let before = actual.transform_point(pelvis);
        let error = target - before;
        if last_check.is_none_or(|t| t.elapsed().as_secs() >= 1) {
            *last_check = Some(std::time::Instant::now());
            let local = tf.rotation.inverse()
                * (nvf_play::space::to_bevy(before.to_array()) - tf.translation) / 70.0;
            info!(
                "mod ride: entity pelvis_m={local:.3?} seat_correction_m={:.3} lean_deg={:.1}",
                error.length() / 70.0, pose.lean.to_degrees()
            );
        }
        if error.length_squared() > 0.01_f32.powi(2) {
            actual.translation += error;
        }
    }
    let (Some(from), Ok(&drawn)) = (ridden, transforms.get(rig.root)) else { return };
    let grips = [mesh.grip_l, mesh.grip_r].map(|node| {
        let p = crate::vehicle_passengers::point_in_root(bike, node?, &transforms, &parents)?;
        Some(Vec3::from_array(nvf_play::space::to_game(tf.transform_point(p))))
    });
    let frame = nvf_play::codemod_ride::bike_frame_from_rotation(tf.rotation);
    lock_rendered_grips(a, (root, from), (drawn, frame, grips), &parents, &mut transforms);
}

/// The hands back on the bars after a mod's pose. The body was solved before it: a mod that
/// turns the back takes both arms along, and the hands left the grips. Each drawn grip is put
/// in the solver's frame through the shoulder's parent as it is drawn, and only the arm moves.
fn lock_rendered_grips(
    a: &Animator,
    (posed, from): (Transform, RidePose),
    (drawn, frame, grips): (Transform, Quat, [Option<Vec3>; 2]),
    parents: &Query<&ChildOf>,
    transforms: &mut Query<&mut Transform>,
) {
    let live_parent = |upper: Entity, transforms: &Query<&mut Transform>| {
        let mut node = parents.get(upper).ok()?.parent();
        let mut m = Affine3A::IDENTITY;
        for _ in 0..256 {
            if node == a.nodes[0] {
                return Some(m);
            }
            m = affine(*transforms.get(node).ok()?) * m;
            node = parents.get(node).ok()?.parent();
        }
        None
    };
    let arms = [
        chain(a, ["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"]),
        chain(a, ["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"]),
    ];
    let mut scratch = None;
    for ((arm, old), now) in arms.into_iter().zip(from.grips).zip(grips) {
        let (Some(arm), Some(old), Some(now)) = (arm, old, now) else { continue };
        let [upper, _, hand] = arm;
        // Respect an explicit pose of the arm itself. Only compensate its ancestors.
        if arm.iter().any(|&i| transforms.get(a.nodes[i]).ok() != Some(&a.locals[i])) {
            continue;
        }
        let Some(parent) = a.skel.parents[upper] else { continue };
        let Some(live) = live_parent(a.nodes[upper], transforms) else { continue };
        if live.matrix3.determinant().abs() < 1e-8 {
            continue;
        }
        let back = a.model_space(parent) * live.inverse();
        let grip = back.transform_point3(affine(drawn).inverse().transform_point3(now));
        let original = affine(posed).inverse().transform_point3(old);
        if !grip.is_finite() || grip.distance_squared(original) < 0.05_f32.powi(2) {
            continue;
        }

        // Preserve the solved wrist offset and orientation relative to the mount,
        // including throttle and palm roll. Do not apply the finger clip twice.
        let undo = (back.to_scale_rotation_translation().1 * drawn.rotation.inverse()
            * frame * from.bike_frame.inverse() * posed.rotation).normalize();
        let [s, e, h] = arm.map(|i| point(a, i));
        let target = grip + undo * (h - original);
        let wanted = undo * model_rot(a, hand);
        let work = scratch.get_or_insert_with(|| {
            let mut work = Animator::new(a.skel.clone(), Vec::new(), None);
            let n = work.locals.len();
            work.locals.copy_from_slice(&a.locals[..n]);
            work
        });
        // Use the original elbow plane. Let the shoulder give only for remaining
        // reach, starting from its unshifted joint rather than adding a second shove.
        work.locals[upper].translation = a.skel.locals[upper].translation;
        let d = target - point(work, upper);
        let span = arm_span(s, e, h, 25.0 + life(from).tuck * 12.0);
        let shift = d - d.clamp_length_max(span);
        work.locals[upper].translation += a.model_space(parent).inverse().transform_vector3(shift);
        let bend = (e - s).reject_from_normalized((h - s).normalize_or(Vec3::Y));
        reach(work, arm, target, bend);
        let current = model_rot(work, hand);
        turn(work, hand, wanted * current.inverse());
        for i in arm {
            if let Ok(mut t) = transforms.get_mut(a.nodes[i]) {
                *t = work.locals[i];
            }
        }
    }
}

/// Where `e` stands by the transforms as they are now, ahead of this frame's propagation.
fn placed_now(mut e: Entity, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> Option<(Quat, Vec3)> {
    let mut place = transforms.get(e).ok()?.compute_affine();
    while let Ok(child) = parents.get(e) {
        e = child.parent();
        if let Ok(t) = transforms.get(e) {
            place = t.compute_affine() * place;
        }
    }
    let (_, rotation, translation) = place.to_scale_rotation_translation();
    Some((rotation, translation))
}

/// `root`, solved on the seat of `from`, moved in one piece with the seat to `to`.
fn carried_root(root: Transform, from: RidePose, to: RidePose) -> Transform {
    let turn = to.bike_frame * from.bike_frame.inverse();
    Transform {
        translation: to.rider + turn * (root.translation - from.rider),
        rotation: turn * root.rotation,
        scale: root.scale,
    }
}

fn rendered_pelvis_target(tf: &Transform, marker: Vec3, gap: Vec3) -> Vec3 {
    let seat = tf.transform_point(marker) + tf.rotation * Vec3::new(gap.y, gap.z, 0.0);
    Vec3::from_array(nvf_play::space::to_game(seat))
}

// Owned by the mesh entity, so switching bikes or unloading the mod cannot
// leave the previous package's pose active.
#[derive(Component, Clone)]
pub(crate) struct BasePose {
    frames: usize,
    tracks: Vec<(String, Vec<Quat>)>,
}

// [design] Keep the driving clip for subtle motion only; the posture layer
// owns the motorcycle lean, curve, and head level.
const CLIP_WEIGHT: f32 = 0.35;

fn is_digit(name: &str) -> bool {
    name.strip_prefix("Bip01 L ")
        .or_else(|| name.strip_prefix("Bip01 R "))
        .is_some_and(|tail| tail.starts_with("Thumb") || tail.starts_with("Finger"))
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
            let model = model_rot(a, bone);
            let raw = keys[i]
                .slerp(keys[(i + 1) % self.frames], time.fract())
                .slerp(keys[0], freeze);
            // Keep full finger curl so authored grips stay closed on the bars;
            // blend body bones at CLIP_WEIGHT for subtle base motion only.
            let weight = if is_digit(name) { 1.0 } else { CLIP_WEIGHT };
            let delta = Quat::IDENTITY.slerp(raw, weight);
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
const SACCADE: f32 = 3.0;
const GLANCE: f32 = 35.0;
const WRIST_ROLL: f32 = 25.0;
const BRAKE_CURL: f32 = 6.0;
const WIND: f32 = 0.3;

// [design] Standard/naked motorcycle rider triangle posture (degrees, forward from vertical).
const PELVIS_PITCH_REST: f32 = 16.0;
const PELVIS_PITCH_TUCK: f32 = 24.0;
const TORSO_PITCH_REST: f32 = 22.5;
const TORSO_PITCH_TUCK: f32 = 32.5;
// [design] In a car, back against the seat (negative is behind upright).
const CAR_TORSO_PITCH: f32 = -8.0;
const CAR_PELVIS_PITCH: f32 = -6.0;
// [design] Rider weight shift bends torso forward/back up to 12 deg, with small extra tuck forward.
const WEIGHT_SHIFT_TORSO_DEG: f32 = 12.0;
const WEIGHT_SHIFT_PELVIS_DEG: f32 = 5.0;
const WEIGHT_SHIFT_EXTRA_TUCK: f32 = 0.25;
// Gentle thoracic curve across Spine -> Spine1 -> Spine2 so the back arcs naturally.
const SPINE_CURVE: [f32; 3] = [-2.0, 0.5, 1.5];
// Relaxed, slightly rounded shoulders (forward protraction and downward drop).
const CLAVICLE_FORWARD: f32 = 10.0;
const CLAVICLE_DROP: f32 = 6.0;
// Share of head pitch/roll/yaw compensation taken by the neck before the head finishes.
const NECK_SHARE: f32 = 0.55;
// [design] Knees tucked near the tank at rest; inside knee opens during hang-off.
const KNEE_OPENING: f32 = 5.0;
const KNEE_HANG_OPENING: f32 = 30.0;
// [design] In a turn held hard the body still works: a slow roll of the back, degrees.
const HELD_ROLL: f32 = 1.6;
// [design] Against a real bike's mesh the knees are drawn in until they meet it, the pole turned this far inward at
// most, and each knee staying this far out from the middle (metres).
const KNEE_IN: f32 = -35.0;
const KNEE_HALF: f32 = 0.13;
// [design] Hang off through the spine, then cancel the full roll at the neck/head.
const HANG_ROLL: f32 = 1.5;
const TURN_LOOK: f32 = 10.0;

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
    held: f32,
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
    let base_tuck = ease((speed - TUCK_START) / (1.0 - TUCK_START));
    let extra_tuck = WEIGHT_SHIFT_EXTRA_TUCK * p.weight_shift.clamp(0.0, 1.0);
    Life {
        breath,
        tuck: (base_tuck + extra_tuck).clamp(0.0, 1.0),
        gaze: (focus + (scan - focus) * stopped).to_radians(),
        wind: WIND.to_radians() * speed * (0.6 * (phase * 11.0).sin() + 0.4 * (phase * 17.0).sin()),
        roll: WRIST_ROLL.to_radians() * p.throttle,
        brake: BRAKE_CURL.to_radians() * p.brake,
        // A car's driver has the seat's own sway.
        held: if p.car { 0.0 } else { p.hang_off.clamp(-1.0, 1.0).powi(2) }
            * (0.65 * (phase * 0.4).sin() + 0.35 * (phase * 0.95).sin()),
    }
}

fn point(a: &Animator, bone: usize) -> Vec3 {
    a.model_space(bone).translation.into()
}

fn model_rot(a: &Animator, bone: usize) -> Quat {
    a.model_space(bone).to_scale_rotation_translation().1
}

fn is_ancestor(skel: &PreparedSkeleton, ancestor: usize, mut node: usize) -> bool {
    while let Some(parent) = skel.parents.get(node).copied().flatten() {
        if parent == ancestor {
            return true;
        }
        node = parent;
    }
    false
}

fn pitch_from_bind(a: &Animator, bone: usize, bind_rot: Quat, bike: Quat) -> f32 {
    let delta = model_rot(a, bone) * bind_rot.inverse();
    let up = bike.inverse() * delta * bike * Vec3::Z;
    up.y.atan2(up.z)
}

fn set_pitch(a: &mut Animator, bone: usize, bind_rot: Quat, bike: Quat, target_pitch: f32) {
    let current = pitch_from_bind(a, bone, bind_rot, bike);
    turn(
        a,
        bone,
        Quat::from_axis_angle(bike * Vec3::X, -(target_pitch - current)),
    );
}

fn turn(a: &mut Animator, bone: usize, delta: Quat) {
    let parent = a.skel.parents[bone].map_or(Quat::IDENTITY, |i| model_rot(a, i));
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

struct BindPosture {
    pelvis: Quat,
    spine: [Option<(usize, Quat)>; 3],
    neck: Option<(usize, Quat)>,
    neck1: Option<(usize, Quat)>,
    head: Option<(usize, Quat)>,
    soles: [Option<Quat>; 2],
}

impl BindPosture {
    fn capture(a: &Animator, pelvis: usize) -> Self {
        let get = |name| {
            let &i = a.skel.by_name.get(name)?;
            Some((i, model_rot(a, i)))
        };
        Self {
            pelvis: model_rot(a, pelvis),
            spine: [get("Bip01 Spine"), get("Bip01 Spine1"), get("Bip01 Spine2")],
            neck: get("Bip01 Neck"),
            neck1: get("Bip01 Neck1"),
            head: get("Bip01 Head"),
            soles: ["Bip01 L Foot", "Bip01 R Foot"]
                .map(|name| a.skel.by_name.get(name).map(|&i| model_rot(a, i))),
        }
    }
}

/// What every posing step needs to know about the bike and the moment: the ride
/// pose, the bike's orientation in the rider's skeleton space, and the idle motion.
#[derive(Clone, Copy)]
struct RideFrame {
    pose: RidePose,
    bike: Quat,
    motion: Life,
    /// Degrees a car's driver has come forward off the seat to reach the wheel.
    lean_in: f32,
    /// How far a shoulder may be drawn out of its place to reach a grip, game units.
    slack: f32,
}

/// How the rider is placed in the world: the direction they face and the model scale.
#[derive(Clone, Copy)]
struct RiderView {
    facing: Quat,
    scale: f32,
}

/// Per-hand settings for gripping the handlebar.
#[derive(Clone, Copy)]
struct GripStyle {
    /// -1 for the left hand, +1 for the right.
    side: f32,
    /// True in first person, where the shoulder follows the grip.
    first: bool,
    /// True when a clip drives the arm, so its elbow bias is kept.
    authored: bool,
    motion: Life,
    /// How far the palm has turned with the grip, in the skeleton's space.
    turn: Quat,
    slack: f32,
}

/// One foot to plant on a peg: the leg bones, the toe bone name, the peg position
/// in skeleton space, and which side the leg is on (-1 left, +1 right).
#[derive(Clone, Copy)]
struct FootTarget<'a> {
    leg: [usize; 3],
    toe: &'a str,
    peg: Vec3,
    side: f32,
}

/// How far to the bike's right the hips sit this frame.
fn hip_shift(pose: RidePose) -> f32 {
    pose.style.map_or(0.0, |s| s.hips * pose.hang_off)
}

/// The share of the bike's bank let through to the head, which is otherwise held level.
fn head_tilt(pose: RidePose, facing: Quat) -> Quat {
    pose.style.map_or(Quat::IDENTITY, |s| {
        let right = facing.inverse() * pose.bike_frame * Vec3::X;
        Quat::from_rotation_y((-right.z).atan2(right.x) * (1.0 - s.level))
    })
}

fn apply_posture(
    a: &mut Animator,
    pelvis: usize,
    arms: [[usize; 3]; 2],
    bind_posture: &BindPosture,
    frame: RideFrame,
    view: RiderView,
    root_rotation: Quat,
) {
    let RideFrame { pose, bike, motion, .. } = frame;
    let RiderView { facing, scale } = view;
    let shift = pose.weight_shift.clamp(-1.0, 1.0);
    let speed_tuck = ease((pose.speed_fraction - TUCK_START) / (1.0 - TUCK_START));
    let (pelvis_deg, torso_deg) = if pose.car {
        (CAR_PELVIS_PITCH, CAR_TORSO_PITCH + frame.lean_in)
    } else {
        (
            PELVIS_PITCH_REST + (PELVIS_PITCH_TUCK - PELVIS_PITCH_REST) * motion.tuck,
            TORSO_PITCH_REST + (TORSO_PITCH_TUCK - TORSO_PITCH_REST) * speed_tuck,
        )
    };
    let pelvis_pitch = (pelvis_deg + WEIGHT_SHIFT_PELVIS_DEG * shift).to_radians();
    let torso_deg = torso_deg + WEIGHT_SHIFT_TORSO_DEG * shift + pose.sway.y.to_degrees();
    set_pitch(a, pelvis, bind_posture.pelvis, bike, pelvis_pitch);

    let mut spine_bones = [(0usize, Quat::IDENTITY); 3];
    let mut count = 0usize;
    for entry in bind_posture.spine.into_iter().flatten() {
        spine_bones[count] = entry;
        count += 1;
    }
    let mut top_pitch = torso_deg.to_radians();
    if count > 0 {
        let base_spine = spine_bones[0].0;
        // Lift only the upper body in the spine parent's coordinates. On skeletons
        // where Pelvis and Spine are siblings under NonAccum, also swing the lumbar
        // base around the pelvis so forward pelvis tilt carries the torso.
        let mut shift = bike * Vec3::Z * (SHOULDER_RISE * motion.breath / scale);
        if !is_ancestor(&a.skel, pelvis, base_spine) {
            let offset = point(a, base_spine) - point(a, pelvis);
            shift += Quat::from_axis_angle(bike * Vec3::X, -pelvis_pitch) * offset - offset;
        }
        let local = a.skel.parents[base_spine].map_or(shift, |parent| {
            a.model_space(parent).inverse().transform_vector3(shift)
        });
        a.locals[base_spine].translation += local;

        let roll = pose.style.map_or(HANG_ROLL.to_radians(), |s| s.roll);
        let held = HELD_ROLL.to_radians() * motion.held;
        let roll_step = (roll * pose.hang_off + pose.sway.x + held) / count as f32;
        for (idx, &(bone, bind_rot)) in spine_bones[..count].iter().enumerate() {
            let (curve, breath_share) = match count {
                1 => (0.0, 1.0),
                2 => (
                    if idx == 0 { -1.5 } else { 1.5 },
                    if idx == 0 { 0.4 } else { 1.0 },
                ),
                _ => (SPINE_CURVE[idx], [0.0, 0.4, 1.0][idx]),
            };
            let target =
                (torso_deg + curve - breath_share * BREATH_PITCH * motion.breath).to_radians();
            set_pitch(a, bone, bind_rot, bike, target);
            if roll_step != 0.0 {
                turn(a, bone, Quat::from_axis_angle(bike * Vec3::Y, roll_step));
            }
            top_pitch = target;
        }
    }

    // On human FNV skeletons Bip01 Neck carries the clavicles; align it with the
    // upper chest so the clip's backward neck tilt never pulls the shoulders back.
    let neck_carries_arms = bind_posture.neck.is_some_and(|(n, _)| {
        is_ancestor(&a.skel, n, arms[0][0]) || is_ancestor(&a.skel, n, arms[1][0])
    });
    if let Some((neck, bind_rot)) = bind_posture.neck.filter(|_| neck_carries_arms) {
        set_pitch(a, neck, bind_rot, bike, top_pitch);
    }

    // Relaxed, slightly rounded shoulders.
    for (name, side) in [("Bip01 L Clavicle", -1.0), ("Bip01 R Clavicle", 1.0)] {
        if let Some(&clavicle) = a.skel.by_name.get(name) {
            let round =
                Quat::from_axis_angle(bike * Vec3::Z, side * CLAVICLE_FORWARD.to_radians())
                    * Quat::from_axis_angle(bike * Vec3::Y, side * CLAVICLE_DROP.to_radians());
            turn(a, clavicle, round);
        }
    }

    // Extend the neck back and keep the head level, cancelling torso pitch,
    // hang-off roll, and bike bank.
    let neck_bone = bind_posture
        .neck1
        .or_else(|| bind_posture.neck.filter(|_| !neck_carries_arms));
    let head_bone = bind_posture.head;
    if neck_bone.is_some() || head_bone.is_some() {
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
        let gaze = -TURN_LOOK.to_radians() * pose.hang_off + motion.gaze - eye_yaw;
        let desired = root_rotation.inverse()
            * facing
            * head_tilt(pose, facing)
            * Quat::from_rotation_z(gaze)
            * Quat::from_rotation_x(motion.wind)
            * bike.inverse();
        match (neck_bone, head_bone) {
            (Some((neck, _)), Some((head, bind_head))) => {
                let cur_delta = model_rot(a, head) * bind_head.inverse();
                let needed = desired * cur_delta.inverse();
                turn(a, neck, Quat::IDENTITY.slerp(needed, NECK_SHARE));
                let cur_delta = model_rot(a, head) * bind_head.inverse();
                turn(a, head, desired * cur_delta.inverse());
            }
            (None, Some((bone, bind_rot))) | (Some((bone, bind_rot)), None) => {
                let cur_delta = model_rot(a, bone) * bind_rot.inverse();
                turn(a, bone, desired * cur_delta.inverse());
            }
            (None, None) => {}
        }
        if let Some(eyes) = eyes {
            let axis = root_rotation.inverse() * facing * Vec3::Z;
            for eye in eyes {
                turn(a, eye, Quat::from_axis_angle(axis, eye_yaw));
            }
        }
    }
}

fn solve_arms(
    a: &mut Animator,
    arms: [Option<[usize; 3]>; 2],
    frame: RideFrame,
    clip: Option<&BasePose>,
    hold: Option<&ClipInfo>,
    inverse: Affine3A,
    first: bool,
) {
    let RideFrame { pose, bike, motion, .. } = frame;
    let bar = match pose.grips {
        [Some(l), Some(r)] => inverse
            .transform_vector3(r - l)
            .normalize_or(bike * Vec3::X),
        _ => bike * Vec3::X,
    };
    for (((arm, target), held), side) in arms.into_iter().zip(pose.grips).zip(pose.hands).zip([-1.0, 1.0]) {
        let Some(arm) = arm else { continue };
        if let Some(grip) = target {
            // Rotate both the palm and its offset about the steered bar.
            let hand_frame = wrist_frame(bike, bar, side, motion.roll);
            let style = GripStyle {
                side,
                first,
                authored: clip.is_some(),
                motion,
                turn: if held.turn == Quat::IDENTITY { held.turn } else { bike * held.turn * bike.inverse() },
                slack: frame.slack,
            };
            grip_arm(
                a,
                arm,
                inverse.transform_point3(grip),
                bike,
                hand_frame,
                style,
            );
            curl(a, hold, clip, hand_frame, side, motion.brake);
            straighten_fingers(a, side, held.open);
        } else {
            let target = point(a, arm[0]) - inverse.transform_vector3(Vec3::Z * 50.0);
            reach(a, arm, target, elbow_pole(bike, side));
        }
    }
}

fn solve_legs(
    a: &mut Animator,
    legs: [Option<[usize; 3]>; 2],
    frame: RideFrame,
    bind_posture: &BindPosture,
    inverse: Affine3A,
    root: &Transform,
    surface: Option<&BikeSurface>,
) {
    let RideFrame { pose, .. } = frame;
    let banked = pose.bike_frame;
    for (((side, toe), leg), (peg, sole)) in [(-1.0, "Bip01 L Toe0"), (1.0, "Bip01 R Toe0")]
        .into_iter()
        .zip(legs)
        .zip(pose.pegs.into_iter().zip(bind_posture.soles))
    {
        let Some(leg) = leg else { continue };
        let peg = peg.unwrap_or_else(|| {
            pose.rider + banked * Vec3::new(side * 0.18, 0.30, -0.35) * 70.0
        });
        let peg = if side < 0.0 {
            pose.left_ground
                .map_or(peg, |(ground, weight)| peg.lerp(ground, weight))
        } else {
            peg
        };
        // The peg solver needs the standing sole, even after forward pelvis tilt
        // or a clip whose toes point down at a pedal.
        if let Some(sole) = sole {
            let current = model_rot(a, leg[2]);
            turn(a, leg[2], sole * current.inverse());
        }
        let foot = FootTarget {
            leg,
            toe,
            peg: inverse.transform_point3(peg),
            side,
        };
        plant_foot_with_clearance(a, foot, frame, root, surface);
    }
}

/// How many degrees forward of the seat's back a driver must come for both arms to reach their grips (`grips` in the
/// skeleton's space), no further than a rider leans.
fn lean_to_reach(a: &Animator, pelvis: usize, arms: [[usize; 3]; 2], grips: [Option<Vec3>; 2], bike: Quat) -> f32 {
    arms.into_iter()
        .zip(grips)
        .zip([-1.0, 1.0])
        .filter_map(|((arm, grip), side)| {
            let [s, e, h] = arm.map(|i| point(a, i));
            let (length, _) = hand_geometry(a, arm[2], side);
            let wrist = grip? - bike * Vec3::Y * (0.6 * length);
            let short = wrist.distance(s) - arm_span(s, e, h, 25.0);
            Some((short / s.distance(point(a, pelvis)).max(1.0)).max(0.0).to_degrees())
        })
        .fold(0.0, f32::max)
        .min(TORSO_PITCH_REST - CAR_TORSO_PITCH)
}

fn pose_third_body(
    a: &mut Animator,
    root: &mut Transform,
    pose: RidePose,
    clip: Option<&BasePose>,
    hold: Option<&ClipInfo>,
    view: RiderView,
    surface: Option<&BikeSurface>,
) -> (bool, Option<BodyCheck>) {
    let scale = view.scale;
    let motion = life(pose);
    let Some(&pelvis) = a.skel.by_name.get("Bip01 Pelvis") else {
        return (false, None);
    };
    let arms = [
        chain(a, ["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"]),
        chain(a, ["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"]),
    ];
    let [Some(left), Some(right)] = arms else {
        return (false, None);
    };
    let hip = point(a, pelvis);
    // Resolve the full bind frame, including any yaw baked into Bip01.
    let l = point(a, left[0]);
    let r = point(a, right[0]);
    let across = (r - l).normalize_or(Vec3::X);
    let up = ((l + r) * 0.5 - hip)
        .reject_from_normalized(across)
        .normalize_or(Vec3::Z);
    let bind = Quat::from_mat3(&Mat3::from_cols(across, up.cross(across), up));
    let banked = pose.bike_frame;
    // The markers already roll about the tyre contact line.
    root.rotation = banked * bind.inverse();
    let bike = root.rotation.inverse() * banked;
    let bind_posture = BindPosture::capture(a, pelvis);
    let frame = RideFrame { pose, bike, motion, lean_in: 0.0, slack: f32::INFINITY };

    // 1. Subtle base motion from the clip (35% on body, full curl on fingers).
    if let Some(clip) = clip {
        clip.apply(a, bind, pose);
    }
    // 2. Posture layer before IK so the torso drives the shoulders.
    let unposed = pose.car.then(|| a.locals.clone());
    apply_posture(
        a,
        pelvis,
        [left, right],
        &bind_posture,
        frame,
        view,
        root.rotation,
    );
    // A car's driver who cannot reach the wheel from the back of the seat comes forward by what is short; the wheel
    // turning moves the grips, and the back follows. Else the arm solve drew the shoulders out of the body.
    if let Some(unposed) = unposed {
        let hips = seat_target(pose) - root.rotation * (point(a, pelvis) * scale);
        let to_body = affine(Transform { translation: hips, ..*root }).inverse();
        let grips = pose.grips.map(|g| g.map(|g| to_body.transform_point3(g)));
        let lean_in = lean_to_reach(a, pelvis, [left, right], grips, bike);
        if lean_in > 0.0 {
            a.locals.copy_from_slice(&unposed);
            apply_posture(a, pelvis, [left, right], &bind_posture, RideFrame { lean_in, ..frame }, view, root.rotation);
        }
    }
    // Anchor the animated pelvis after the clip has rotated its ancestors.
    root.translation = seat_target(pose) - root.rotation * (point(a, pelvis) * scale);
    root.translation += banked * Vec3::X * hip_shift(pose);
    let inverse = affine(*root).inverse();
    let pre_ik = a.locals.clone();
    let legs = [
        chain(a, ["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"]),
        chain(a, ["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"]),
    ];
    // 3. Leg / peg IK (after pelvis tilt, preserving standing sole and stopped foot-down).
    solve_legs(a, legs, frame, &bind_posture, inverse, root, None);
    // 4. Arm / grip IK (shoulders positioned by forward torso and rounded clavicles).
    solve_arms(a, [Some(left), Some(right)], frame, clip, hold, inverse, false);
    // 5. Push the rider's skinned body out of the real bike mesh (pelvis/spine up/back
    //    first, then re-solve leg IK with lateral clearance and arm IK to the grips).
    let check = if let Some(surface) = surface {
        let spine_info = bind_posture.spine[0].map(|(bone, bind_rot)| {
            let pitch = pitch_from_bind(a, bone, bind_rot, bike);
            (point(a, bone), Vec2::new(pitch.cos(), -pitch.sin()))
        });
        push_pelvis_and_spine(root, point(a, pelvis), spine_info, pose, surface);
        // Legs again with the mesh in hand, even where nothing clipped: the knees close onto it.
        a.locals.copy_from_slice(&pre_ik);
        let inverse = affine(*root).inverse();
        solve_legs(a, legs, frame, &bind_posture, inverse, root, Some(surface));
        solve_arms(a, [Some(left), Some(right)], frame, clip, hold, inverse, false);
        Some(measure_body_check(
            a,
            root,
            pelvis,
            bind_posture.spine[0],
            legs,
            frame,
            surface,
        ))
    } else {
        clamp_seat(root, point(a, pelvis), pose);
        None
    };
    (true, check)
}

/// Every bone at the skeleton's own place, the body's own turn and height out of it: what a rider is posed from.
fn unposed(a: &mut Animator) {
    let bones = a.skel.locals.len();
    a.locals[..bones].copy_from_slice(&a.skel.locals);
    if let Some(&i) = a.skel.by_name.get("Bip01") {
        a.locals[i] = Transform::IDENTITY;
    }
}

/// The way the rider looks.
fn looks(pose: RidePose) -> Quat {
    Quat::from_rotation_z(-pose.heading) * Quat::from_rotation_x(pose.pitch)
}

/// Pose the body of another player who drives a bike as their own game does ([`pose`]), and give where it stands.
/// `None` for a skeleton without a person's limbs.
pub(crate) fn sit_at_the_bars(a: &mut Animator, pose: RidePose, hold: Option<&ClipInfo>, scale: f32) -> Option<Transform> {
    unposed(a);
    let mut root = Transform::from_scale(Vec3::splat(scale));
    let view = RiderView { facing: looks(pose), scale };
    pose_third_body(a, &mut root, pose, None, hold, view, None).0.then_some(root)
}

/// The fingers close round a grip as round a rifle.
pub(super) const GRIP_CLIP: ClipKey = ClipKey::Aim(Stance::Stand, "2hr", Aim::Level, false);

pub(super) fn pose(
    rig: &mut Rig,
    pose: RidePose,
    clip: Option<&BasePose>,
    surface: Option<&BikeSurface>,
    scale: f32,
    ctx: &mut ActorCtx,
    transforms: &mut Query<&mut Transform>,
) -> (bool, Option<BodyCheck>) {
    static ON: std::sync::Once = std::sync::Once::new();
    ON.call_once(|| info!("mod ride: rider life on"));
    let motion = life(pose);
    let hold = rig.clip(ctx, GRIP_CLIP);
    let a = &mut rig.animator;
    // Start fresh each frame without advancing or replacing the on-foot layers.
    unposed(a);
    // A holstered gun hangs from its holster bone: at the node's bind place it stood upright beside the head.
    if let Some((node, place)) = rig.weapon_node.zip(rig.holstered_weapon) {
        a.locals[node] = place;
    }
    let facing = looks(pose);
    let banked = pose.bike_frame;
    let mut root = Transform {
        rotation: banked,
        scale: Vec3::splat(scale),
        ..default()
    };
    let body_check = if rig.view == View::Third {
        let (ok, check) = pose_third_body(
            a,
            &mut root,
            pose,
            clip,
            hold.as_deref(),
            RiderView { facing, scale },
            surface,
        );
        if !ok {
            return (false, None);
        }
        check
    } else {
        let arms = [
            chain(a, ["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"]),
            chain(a, ["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"]),
        ];
        let [Some(left), Some(right)] = arms else {
            return (false, None);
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
        let inverse = affine(root).inverse();
        let bike = root.rotation.inverse() * banked;
        let frame = RideFrame { pose, bike, motion, lean_in: 0.0, slack: f32::INFINITY };
        solve_arms(
            a,
            [Some(left), Some(right)],
            frame,
            clip,
            hold.as_deref(),
            inverse,
            true,
        );
        None
    };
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
    (true, body_check)
}

// The rider marker is the seat surface. Distances are in game units.
const PELVIS_HEIGHT: f32 = 0.12 * 70.0;

// [design] Skinned rider clearance margins against the real bike mesh (metres).
const BUTTOCK_THICKNESS: f32 = 0.11;
const ABDOMEN_THICKNESS: f32 = 0.13;
const LEG_CLEARANCE: f32 = 0.07;
const MAX_BACK_SHIFT: f32 = 0.25;
const BACK_SHIFT_STEP: f32 = 0.02;
const MAX_KNEE_OPENING_DEG: f32 = 88.0;

pub(crate) fn seat_target(pose: RidePose) -> Vec3 {
    seated_pelvis(pose.rider, pose.bike_frame)
}

/// Seat markers describe the cushion. Both rigs need the same clearance along chassis up.
pub(crate) fn seated_pelvis(marker: Vec3, frame: Quat) -> Vec3 {
    marker + frame * Vec3::Z * PELVIS_HEIGHT
}

fn clamp_seat(root: &mut Transform, hip: Vec3, pose: RidePose) {
    let local = pose.bike_frame.inverse() * (root.transform_point(hip) - pose.rider);
    let correction = Vec3::new(
        hip_shift(pose) - local.x,
        0.0,
        (PELVIS_HEIGHT - local.z).max(0.0),
    );
    root.translation += pose.bike_frame * correction;
}

/// Convert a game-space world point to bike-local metres (+X forward, +Y up, +Z right).
fn world_to_bike_m(pose: RidePose, world: Vec3) -> Vec3 {
    let rf_u = pose.bike_frame.inverse() * (world - pose.bike_origin) / 70.0;
    Vec3::new(rf_u.y, rf_u.z, rf_u.x)
}

/// Convert a shift in bike-local metres (+X forward, +Y up, +Z right) to a game-space delta.
fn bike_m_delta_to_world(pose: RidePose, delta_m: Vec3) -> Vec3 {
    pose.bike_frame * Vec3::new(delta_m.z, delta_m.x, delta_m.y) * 70.0
}

/// Signed vertical clearance (metres) of the lower spine + abdomen (`ABDOMEN_THICKNESS`
/// in front of the lower spine) above the bike's top surface. Negative = inside the bike.
fn measure_belly_gap(surface: &BikeSurface, spine_m: Vec3, belly_fwd: Vec2) -> Option<f32> {
    let mut min_gap: Option<f32> = None;
    // Cover the underside of the abdomen between the spine and its front edge.
    for i in 0..=16 {
        let d = ABDOMEN_THICKNESS * i as f32 / 16.0;
        let x = spine_m.x + d;
        let y = spine_m.y + belly_fwd.y.min(0.0) * (d / belly_fwd.x.max(0.1))
            .min(ABDOMEN_THICKNESS) - 0.025;
        if let Some(h) = surface.top_y(x) {
            let gap = y - h;
            min_gap = Some(min_gap.map_or(gap, |cur| cur.min(gap)));
        }
    }
    min_gap
}

/// Push the rider's root up and/or back so the pelvis clears the bike's top surface by
/// `BUTTOCK_THICKNESS` and the lower spine + abdomen (`ABDOMEN_THICKNESS` in front) clears
/// the seat/tank. Returns `true` if `root.translation` changed.
fn push_pelvis_and_spine(
    root: &mut Transform,
    pelvis_rig: Vec3,
    spine_rig: Option<(Vec3, Vec2)>,
    pose: RidePose,
    surface: &BikeSurface,
) -> bool {
    let before = root.translation;

    let pelvis_m = world_to_bike_m(pose, root.transform_point(pelvis_rig));
    let spine_m = spine_rig.map(|(p, fwd)| (world_to_bike_m(pose, root.transform_point(p)), fwd));

    let lift_for = |back: f32| -> f32 {
        let px = pelvis_m.x - back;
        let pelvis_need = surface
            .top_y(px)
            .map_or(0.0, |h| (h + BUTTOCK_THICKNESS - pelvis_m.y).max(0.0));
        let belly_need = spine_m.map_or(0.0, |(sm, fwd)| {
            let shifted = Vec3::new(sm.x - back, sm.y + pelvis_need, sm.z);
            measure_belly_gap(surface, shifted, fwd).map_or(0.0, |gap| (-gap).max(0.0))
        });
        pelvis_need + belly_need
    };

    let base_pelvis_need = surface
        .top_y(pelvis_m.x)
        .map_or(0.0, |h| (h + BUTTOCK_THICKNESS - pelvis_m.y).max(0.0));
    let base_total_lift = lift_for(0.0);
    let mut best_back = 0.0_f32;
    let mut best_lift = base_total_lift;

    // If the belly still clips a rising tank ahead after clearing the pelvis, prefer
    // sliding back along the seat rather than floating high above it.
    if base_total_lift > base_pelvis_need + 1e-4 {
        let steps = (MAX_BACK_SHIFT / BACK_SHIFT_STEP).round() as usize;
        for step in 1..=steps {
            let back = (step as f32 * BACK_SHIFT_STEP).min(MAX_BACK_SHIFT);
            if surface.top_y(pelvis_m.x - back).is_none() {
                break;
            }
            let total_lift = lift_for(back);
            if total_lift < best_lift - 1e-4 {
                best_lift = total_lift;
                best_back = back;
                let pelvis_only = surface
                    .top_y(pelvis_m.x - back)
                    .map_or(0.0, |h| (h + BUTTOCK_THICKNESS - pelvis_m.y).max(0.0));
                if total_lift <= pelvis_only + 1e-4 {
                    break;
                }
            }
        }
    }

    if best_back > 0.0 || best_lift > 0.0 {
        root.translation += bike_m_delta_to_world(pose, Vec3::new(-best_back, best_lift, 0.0));
    }
    root.translation.distance_squared(before) > 1e-8
}

/// Maximum lateral penetration (metres, >= 0) of a leg's thigh, knee, or calf into the
/// bike body (`half_width_at + LEG_CLEARANCE`) on side `side` (`-1.0` left, `+1.0` right).
fn leg_lateral_deficit(
    surface: &BikeSurface,
    hip_m: Vec3,
    knee_m: Vec3,
    ankle_m: Vec3,
    side: f32,
) -> f32 {
    // Sample both links at roughly 2 cm intervals. Taper the calf at
    // the boot so the ball of the foot can still rest on the peg.
    let mut max_def = 0.0_f32;
    // Not the upper half of the thigh: it lies on the seat, and no knee angle takes it off without splaying the legs.
    for i in 10..=40 {
        let t = i as f32 / 20.0;
        let q = if i <= 20 { hip_m.lerp(knee_m, t) } else { knee_m.lerp(ankle_m, t - 1.0) };
        let radius = LEG_CLEARANCE * ((2.0 - t) * 3.0).clamp(0.6, 1.0);
        let hw = surface.half_width_at(q.x, q.y, radius);
        if hw > 0.0 {
            // A thigh crossing the seat edge has a round cross section.
            let above = (q.y - surface.top_y(q.x).unwrap_or(q.y)).max(0.0);
            let lateral = (radius * radius - above * above).max(0.0).sqrt();
            max_def = max_def.max(hw + lateral - side * q.z);
        }
    }
    max_def
}

fn measure_body_check(
    a: &Animator,
    root: &Transform,
    pelvis: usize,
    spine: Option<(usize, Quat)>,
    legs: [Option<[usize; 3]>; 2],
    frame: RideFrame,
    surface: &BikeSurface,
) -> BodyCheck {
    let RideFrame { pose, bike, .. } = frame;
    let pelvis_m = world_to_bike_m(pose, root.transform_point(point(a, pelvis)));
    let pelvis_up = surface.top_y(pelvis_m.x).map_or(0.0, |h| pelvis_m.y - h);
    let belly_gap = spine
        .and_then(|(bone, bind_rot)| {
            let spine_m = world_to_bike_m(pose, root.transform_point(point(a, bone)));
            let pitch = pitch_from_bind(a, bone, bind_rot, bike);
            let fwd = Vec2::new(pitch.cos(), -pitch.sin());
            measure_belly_gap(surface, spine_m, fwd)
        })
        .unwrap_or(pelvis_up);
    let knee_gap = |leg: Option<[usize; 3]>, side: f32| -> f32 {
        let Some(leg) = leg else {
            return 0.0;
        };
        let knee_m = world_to_bike_m(pose, root.transform_point(point(a, leg[1])));
        let hw = surface.half_width_at(knee_m.x, knee_m.y, LEG_CLEARANCE);
        side * knee_m.z - (hw + LEG_CLEARANCE)
    };
    let leg_penetration = legs.into_iter().zip([-1.0, 1.0])
        .filter_map(|(leg, side)| {
            let [hip, knee, ankle] = leg?.map(|i| world_to_bike_m(pose, root.transform_point(point(a, i))));
            Some(leg_lateral_deficit(surface, hip, knee, ankle, side))
        })
        .fold(0.0_f32, f32::max);
    BodyCheck {
        leg_penetration,
        pelvis_up,
        belly_gap,
        knee_gap_l: knee_gap(legs[0], -1.0),
        knee_gap_r: knee_gap(legs[1], 1.0),
    }
}

fn knee_pole_dir(bike: Quat, side: f32, opening_rad: f32) -> Vec3 {
    let (s, c) = opening_rad.sin_cos();
    bike * Vec3::new(side * s, c, 0.0)
}

fn plant_foot_with_clearance(
    a: &mut Animator,
    target: FootTarget,
    frame: RideFrame,
    root: &Transform,
    surface: Option<&BikeSurface>,
) {
    let FootTarget { leg, toe, peg, side } = target;
    let RideFrame { pose, bike, .. } = frame;
    let foot = leg[2];
    // Preserve the standing sole orientation. Toe0 pivots at the ball of the foot.
    let rest = model_rot(a, foot);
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
    let mut ankle_target = peg - straighten * offset;
    let base_opening =
        (KNEE_OPENING + KNEE_HANG_OPENING * (side * pose.hang_off).max(0.0)).to_radians();
    let mut opening = base_opening;

    if let Some(surface) = surface {
        // The inside knee of a hang-off stays out, and so does the knee of a leg put down to the ground.
        let hang = (side * pose.hang_off).clamp(0.0, 1.0);
        let down = pose.left_ground.filter(|_| side < 0.0).map_or(0.0, |(_, weight)| weight.clamp(0.0, 1.0));
        let closed = KNEE_IN.to_radians() + (base_opening - KNEE_IN.to_radians()) * hang.max(down);
        opening = closed;
        let [start, joint, tip] = leg.map(|i| point(a, i));
        let hip_m = world_to_bike_m(pose, root.transform_point(start));
        let eval = |angle: f32, target: Vec3| {
            let pole = knee_pole_dir(bike, side, angle);
            let (k, foot) = crate::codemod_anim_ik::solve_two_bone_ik(
                start, joint, tip, target, Some(start + pole),
            );
            let local = |p| world_to_bike_m(pose, root.transform_point(p));
            let knee = local(k);
            leg_lateral_deficit(surface, hip_m, knee, local(foot), side).max(KNEE_HALF - side * knee.z)
        };
        // Width can change non-monotonically as the knee sweeps across
        // the tank. Prefer the peg, then try small outward boot offsets.
        let peg_target = ankle_target;
        let outward = bike * Vec3::X * (side * 70.0 / root.scale.x.max(1e-4));
        let mut best = f32::INFINITY;
        'search: for step in 0..=8 {
            let target = peg_target + outward * (step as f32 * 0.01);
            let mut lo = closed;
            for i in 0..=12 {
                let angle = closed + (MAX_KNEE_OPENING_DEG.to_radians() - closed) * i as f32 / 12.0;
                let deficit = eval(angle, target);
                if deficit < best {
                    best = deficit;
                    opening = angle;
                    ankle_target = target;
                }
                if deficit <= 1e-4 {
                    for _ in 0..6 {
                        let mid = (lo + opening) * 0.5;
                        if eval(mid, target) <= 1e-4 {
                            opening = mid;
                        } else {
                            lo = mid;
                        }
                    }
                    break 'search;
                }
                lo = angle;
            }
        }
    }

    // The foot put down stays on the ground where the leg cannot reach that far out.
    if side < 0.0 && pose.left_ground.is_some() {
        let [hip, knee, ankle] = leg.map(|i| point(a, i));
        let length = (knee - hip).length() + (ankle - knee).length();
        ankle_target = within_reach(hip, ankle_target, root.rotation.inverse() * Vec3::Z, 0.98 * length);
    }
    reach(a, leg, ankle_target, knee_pole_dir(bike, side, opening));
    let current = model_rot(a, foot);
    turn(a, foot, straighten * rest * current.inverse());
}

/// `target`, or if farther than `reach` from `hip`, brought in towards it at its own height.
fn within_reach(hip: Vec3, target: Vec3, up: Vec3, reach: f32) -> Vec3 {
    let to = target - hip;
    if to.length_squared() <= reach * reach {
        return target;
    }
    let rise = to.dot(up);
    let out = (reach * reach - rise * rise).max(0.0).sqrt();
    hip + up * rise + (to - up * rise).normalize_or_zero() * out
}

#[cfg(test)]
#[test]
fn a_foot_out_of_reach_comes_in_at_ground_height() {
    let hip = Vec3::new(0.0, 0.0, 60.0);
    let foot = within_reach(hip, Vec3::new(80.0, 0.0, 0.0), Vec3::Z, 70.0);
    assert!(foot.z.abs() < 1e-4 && (foot.distance(hip) - 70.0).abs() < 1e-3 && foot.x > 30.0, "{foot}");
    let near = Vec3::new(30.0, 0.0, 0.0);
    assert_eq!(within_reach(hip, near, Vec3::Z, 70.0), near);
}

#[cfg(test)]
fn plant_foot(
    a: &mut Animator,
    leg: [usize; 3],
    toe: &str,
    peg: Vec3,
    bike: Quat,
    side: f32,
    hang_off: f32,
) {
    let frame = RideFrame {
        pose: RidePose {
            hang_off,
            ..default()
        },
        bike,
        motion: Life::default(),
        lean_in: 0.0,
        slack: f32::INFINITY,
    };
    plant_foot_with_clearance(
        a,
        FootTarget { leg, toe, peg, side },
        frame,
        &Transform::IDENTITY,
        None,
    );
}

fn arm_span(s: Vec3, e: Vec3, h: Vec3, degrees: f32) -> f32 {
    let (u, v) = (s.distance(e), e.distance(h));
    (u * u + v * v + 2.0 * u * v * degrees.to_radians().cos()).sqrt()
}

fn elbow_pole(bike: Quat, side: f32) -> Vec3 {
    // [design] Elbows point down and moderately out, not flared horizontally.
    bike * Vec3::new(side * 0.7, -0.15, -1.0)
}

fn hand_basis(along: Vec3, palm: Vec3) -> Quat {
    Quat::from_mat3(&Mat3::from_cols(along, palm.cross(along), palm))
}

fn hand_geometry(a: &Animator, hand: usize, side: f32) -> (f32, Option<Quat>) {
    let h = point(a, hand);
    // Measure the wrist-to-knuckle line before IK. Index to little finger
    // points outwards on both hands, so undo handedness before taking the cross.
    let names = if side < 0.0 {
        ["Bip01 L Finger1", "Bip01 L Finger4"]
    } else {
        ["Bip01 R Finger1", "Bip01 R Finger4"]
    };
    let [index, little] = names.map(|n| a.skel.by_name.get(n).map(|&i| point(a, i)));
    let measured = index.zip(little).and_then(|(i, l)| {
        let line = (i + l) * 0.5 - h;
        let along = line.try_normalize()?;
        let palm = along.cross((l - i) * side).try_normalize()?;
        let current = model_rot(a, hand);
        Some((line.length(), hand_basis(along, palm).inverse() * current))
    });
    // Same palm midpoint and skin depth as armwrestle_free_arm.
    let length = measured.map_or(7.0, |m| m.0);
    (length, measured.map(|m| m.1))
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
    style: GripStyle,
) {
    let GripStyle { side, first, authored, motion, turn: palm_turn, slack } = style;
    let [s, e, h] = arm.map(|i| point(a, i));
    let hand = arm[2];
    let (length, local_basis_inv) = hand_geometry(a, hand, side);
    let forward = bike * Vec3::Y;
    let roll = hand_frame * bike.inverse();
    let unturned = hand_frame * Vec3::new(-0.12 * side, 0.0, -1.0).normalize();
    // The palm goes round with the grip; the hand stays in line with the forearm.
    let down = palm_turn * unturned;
    let wrist_for = |along: Vec3| {
        let palm = down
            .reject_from_normalized(along)
            .normalize_or(hand_frame * Vec3::Y);
        (grip - along * (0.6 * length) - palm * 3.0, palm)
    };
    let (mut wrist, _) = wrist_for((hand_frame * Vec3::Y).normalize_or(forward));
    // The forward torso drives where the shoulders are. Move only the
    // shoulder by any remaining reach deficit (e.g. at steering lock).
    let span = if first {
        arm_span(s, e, h, 35.0 + motion.tuck * 12.0)
    } else {
        arm_span(s, e, h, 25.0 + motion.tuck * 12.0)
    };
    let clamp_shoulder = |a: &mut Animator, target: Vec3| {
        let cur_s = point(a, arm[0]);
        if first || target.distance(cur_s) > span {
            let mut shift = target - cur_s - (target - cur_s).normalize_or(forward) * span;
            if slack.is_finite() {
                shift = (cur_s + shift - s).clamp_length_max(slack) + s - cur_s;
            }
            if let Some(parent) = a.skel.parents[arm[0]] {
                let local = a.model_space(parent).inverse().transform_vector3(shift);
                a.locals[arm[0]].translation += local;
            }
        }
    };
    clamp_shoulder(a, wrist);
    // Move the elbow around the shoulder-wrist line without shaking the grip.
    let axis = (wrist - point(a, arm[0])).normalize_or(forward);
    let mut pole = elbow_pole(bike, side);
    if authored {
        // Keep a subtle elbow bias from the 35% clip while letting the
        // down-out motorcycle pole dominate.
        let line = (h - s).normalize_or(forward);
        let bend = (e - s).reject_from_normalized(line);
        if let Some(dir) = bend.try_normalize() {
            pole = pole.normalize().lerp(dir, 0.2);
        }
    }
    let pole = Quat::from_axis_angle(axis, side * motion.wind) * pole;
    reach(a, arm, wrist, pole);

    // Align the wrist straight in line with the solved forearm (plus right-hand
    // throttle roll) and refine the wrist target so the palm stays pinned to the grip.
    let forearm = (point(a, hand) - point(a, arm[1])).normalize_or(forward);
    let along = (roll * forearm).normalize_or(forearm);
    let (refined, _) = wrist_for(along);
    wrist = refined;
    clamp_shoulder(a, wrist);
    reach(a, arm, wrist, pole);

    if let Some(local_basis_inv) = local_basis_inv {
        let forearm = (point(a, hand) - point(a, arm[1])).normalize_or(along);
        let along = (roll * forearm).normalize_or(forearm);
        let (_, palm) = wrist_for(along);
        // A forearm rolls along its length, not all of it at the wrist.
        let twist = ["Bip01 L ForeTwist", "Bip01 R ForeTwist"][usize::from(side > 0.0)];
        if let Some(&twist) = a.skel.by_name.get(twist).filter(|_| palm_turn != Quat::IDENTITY) {
            let was = unturned.reject_from_normalized(along).normalize_or(palm);
            let angle = was.cross(palm).dot(along).atan2(was.dot(palm));
            turn(a, twist, Quat::from_axis_angle(forearm, angle * 0.5));
        }
        let desired = hand_basis(along, palm) * local_basis_inv;
        let current = model_rot(a, hand);
        turn(a, hand, desired * current.inverse());
    }
}

/// Lay the fingers of one hand `open` of the way (0 to 1) from how they are to straight, as
/// the skeleton has them.
fn straighten_fingers(a: &mut Animator, side: f32, open: f32) {
    if open <= 0.0 {
        return;
    }
    let prefix = if side < 0.0 { "Bip01 L " } else { "Bip01 R " };
    let skel = a.skel.clone();
    for (i, name) in skel.names.iter().enumerate() {
        let digit = name.as_deref().and_then(|n| n.strip_prefix(prefix));
        if digit.is_some_and(|d| d.starts_with("Finger") || d.starts_with("Thumb")) {
            let local = &mut a.locals[i].rotation;
            *local = local.slerp(skel.locals[i].rotation, open.min(1.0));
        }
    }
}

/// How far another body's shoulder gives to reach a grip: what a collar bone can do.
const SHOULDER_GIVE: f32 = 0.06 * 70.0;

/// Put the hands of a body that sits by its own clip on `pose`'s grips, with the arms the
/// player's own body has there. `a` holds the body as it is posed now and `root` where it
/// stands. The back comes forward by what the arms are short, the head stays up, and a grip out
/// of reach is reached for, not stretched to. False for a skeleton without a person's arms.
pub(crate) fn hold_grips(a: &mut Animator, root: Transform, pose: RidePose, hold: Option<&ClipInfo>) -> bool {
    let arms = [
        chain(a, ["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"]),
        chain(a, ["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"]),
    ];
    let (Some(&pelvis), [Some(left), Some(right)]) = (a.skel.by_name.get("Bip01 Pelvis"), arms) else {
        return false;
    };
    let bike = root.rotation.inverse() * pose.bike_frame;
    let inverse = affine(root).inverse();
    let grips = pose.grips.map(|g| g.map(|g| inverse.transform_point3(g)));
    let find = |name: &str| a.skel.by_name.get(name).copied();
    let back: Vec<usize> = ["Bip01 Spine", "Bip01 Spine1", "Bip01 Spine2"].into_iter().filter_map(find).collect();
    let head = find("Bip01 Neck1").or_else(|| find("Bip01 Head"));
    let mut leant = 0.0;
    // The upper bones turn about points higher up than the hips, so the first time falls short.
    for _ in 0..2 {
        let more = lean_to_reach(a, pelvis, [left, right], grips, bike)
            .min(TORSO_PITCH_REST - CAR_TORSO_PITCH - leant);
        if more <= 0.0 || back.is_empty() {
            break;
        }
        let step = Quat::from_axis_angle(bike * Vec3::X, -(more / back.len() as f32).to_radians());
        for &bone in &back {
            turn(a, bone, step);
        }
        leant += more;
    }
    if let Some(head) = head.filter(|_| leant > 0.0) {
        turn(a, head, Quat::from_axis_angle(bike * Vec3::X, leant.to_radians()));
    }
    let held = [(left, grips[0], -1.0), (right, grips[1], 1.0)].map(|(arm, grip, side)| {
        grip?;
        // The curl is laid on straight fingers, whatever the clip does with them.
        straighten_fingers(a, side, 1.0);
        Some(arm)
    });
    let frame = RideFrame { pose, bike, motion: life(pose), lean_in: 0.0, slack: SHOULDER_GIVE };
    solve_arms(a, held, frame, None, hold, inverse, false);
    true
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
        let grip = bike * Vec3::new(side * 24.0, 32.0, -14.0);
        let style = GripStyle {
            side,
            first: false,
            authored: false,
            motion: Life::default(),
            turn: Quat::IDENTITY,
            slack: f32::INFINITY,
        };
        grip_arm(&mut a, [1, 2, 3], grip, bike, bike, style);
        let palm = a.model_space(3).transform_point3(Vec3::new(0.0, 4.8, -3.0));
        assert!(palm.distance(grip) < 1.0, "{palm:?} missed {grip:?}");
        let outward = bike * Vec3::X * side;
        let down = bike * Vec3::NEG_Z;
        assert!(elbow_pole(bike, side).dot(outward) > 0.0);
        assert!(elbow_pole(bike, side).dot(down) > 0.0);
        let [s, e, h] = [1, 2, 3].map(|i| point(&a, i));
        let bend = (e - s).reject_from_normalized((h - s).normalize());
        assert!(bend.dot(outward) > 0.0 && bend.dot(down) > 0.0);
        let elbow_angle = (s - e).angle_between(h - e).to_degrees();
        assert!((100.0..=120.0).contains(&elbow_angle), "{elbow_angle}");
        let hand_dir = ((point(&a, 4) + point(&a, 5)) * 0.5 - h).normalize();
        let forearm = (h - e).normalize();
        assert!(
            hand_dir.angle_between(forearm).to_degrees() < 1.0,
            "wrist not aligned with forearm"
        );

        let motion = life(RidePose {
            throttle: 1.0,
            speed_fraction: 1.0,
            seconds: 0.02,
            ..default()
        });
        let frame = wrist_frame(bike, bike * Vec3::X, side, motion.roll);
        let expected = if side > 0.0 { 25.0 } else { 0.0 };
        assert!((frame.angle_between(bike).to_degrees() - expected).abs() < 0.1);
        let style = GripStyle {
            side,
            first: false,
            authored: false,
            motion,
            turn: Quat::IDENTITY,
            slack: f32::INFINITY,
        };
        grip_arm(&mut a, [1, 2, 3], grip, bike, frame, style);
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

/// Where the palm of a hand is, and which way it faces.
#[cfg(test)]
fn test_palm(a: &Animator, side: f32) -> (Vec3, Vec3) {
    let s = if side < 0.0 { "L" } else { "R" };
    let at = |n: &str| point(a, a.skel.by_name[&format!("Bip01 {s} {n}")]);
    let (hand, index, little) = (at("Hand"), at("Finger1"), at("Finger4"));
    let line = (index + little) * 0.5 - hand;
    let along = line.normalize();
    let palm = along.cross((little - index) * side).normalize();
    (hand + along * (0.6 * line.length()) + palm * 3.0, palm)
}

#[cfg(test)]
fn turned_seat(degrees: f32) -> RidePose {
    let bike_frame = Quat::from_rotation_z(0.73) * Quat::from_rotation_y(0.105);
    let bike_origin = Vec3::new(321.0, -120.0, 73.0);
    let rider = bike_origin + bike_frame * Vec3::new(0.0, -30.0, 60.0);
    let steer = Quat::from_axis_angle(Vec3::new(0.0, -0.35, 0.94).normalize(), degrees.to_radians());
    let grips = [-25.0, 25.0].map(|x| {
        Some(rider + bike_frame * (Vec3::new(0.0, 59.0, 19.0) + steer * Vec3::new(x, -7.0, 0.0)))
    });
    RidePose { bike_origin, bike_frame, rider, grips, ..default() }
}

#[test]
fn a_late_chest_turn_keeps_both_palms_on_the_drawn_grips() {
    use bevy::ecs::system::RunSystemOnce;

    for degrees in [-24.0, 24.0] {
        let pose = turned_seat(degrees);
        let (mut a, root) = posed_test_rider(pose);
        let mut world = World::new();
        a.nodes[0] = world.spawn(root).id();
        for i in 1..a.locals.len() {
            let parent = a.nodes[a.skel.parents[i].unwrap()];
            a.nodes[i] = world.spawn((a.locals[i], ChildOf(parent))).id();
        }
        let mut live = Animator::new(a.skel.clone(), a.nodes.clone(), None);
        live.locals.copy_from_slice(&a.locals);
        // An edit to the actual chest after the animator logged the wrists.
        turn(&mut live, 5, Quat::from_rotation_z(0.22 * degrees.signum()));
        let chest = live.locals[5];
        *world.get_mut::<Transform>(live.nodes[5]).unwrap() = chest;
        let errors = |body: &Animator| [-1.0, 1.0].map(|side| {
            let palm = root.transform_point(test_palm(body, side).0);
            palm.distance(pose.grips[usize::from(side > 0.0)].unwrap())
        });
        assert!(errors(&a).into_iter().all(|off| off < 1.0));
        assert!(errors(&live).into_iter().all(|off| off > 5.0));
        world.run_system_once(move |parents: Query<&ChildOf>, mut transforms: Query<&mut Transform>| {
            lock_rendered_grips(&a, (root, pose), (root, pose.bike_frame, pose.grips), &parents, &mut transforms);
        }).unwrap();
        for i in 1..live.locals.len() {
            live.locals[i] = *world.get::<Transform>(live.nodes[i]).unwrap();
        }
        assert_eq!(live.locals[5], chest);
        for off in errors(&live) {
            assert!(off < 1.0, "{degrees} degrees: {off} units off the grip");
        }
    }
}

#[test]
fn a_body_on_its_own_clip_holds_the_grips_without_stretching() {
    let skel = rider_test_skeleton();
    let start = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; skel.locals.len()], None);
    let root = Transform::from_xyz(300.0, -40.0, 12.0).with_rotation(Quat::from_rotation_z(0.9));
    let at = |x: f32, y: f32, z: f32| Some(root.transform_point(Vec3::new(x, y, z)));
    let bones = |a: &Animator| ["L", "R"].map(|s| {
        ["UpperArm", "Forearm", "Hand"].map(|n| point(a, a.skel.by_name[&format!("Bip01 {s} {n}")]))
    });
    let seat = RidePose { bike_frame: root.rotation, ..default() };
    // Within reach, a little short, and far out of it.
    for (forward, reached) in [(36.0, true), (50.0, true), (110.0, false)] {
        let mut a = Animator::new(skel.clone(), start.nodes.clone(), None);
        let pose = RidePose { grips: [at(-14.0, forward, 92.0), at(14.0, forward, 92.0)], ..seat };
        assert!(hold_grips(&mut a, root, pose, None));
        for ([shoulder, elbow, hand], side) in bones(&a).into_iter().zip([-1.0, 1.0]) {
            assert!((shoulder.distance(elbow) - 24.0).abs() < 0.01 && (elbow.distance(hand) - 22.0).abs() < 0.01);
            let grip = pose.grips[usize::from(side > 0.0)].unwrap();
            let off = root.transform_point(test_palm(&a, side).0).distance(grip);
            assert!(!reached || off < 1.5, "{off} units off a grip {forward} ahead");
        }
        // Nothing but the shoulders is moved in its joint, and those by what a collar bone gives.
        for (i, (now, own)) in a.locals.iter().zip(&start.locals).enumerate() {
            let shift = now.translation.distance(own.translation);
            assert!(shift < 1e-3 || (matches!(i, 10 | 16) && shift <= SHOULDER_GIVE + 1e-3), "{:?} {shift}", a.skel.names[i]);
        }
        let head = a.model_space(8).transform_vector3(Vec3::Z);
        assert!(head.angle_between(Vec3::Z).to_degrees() < 1.0, "the head stays up: {head}");
    }
    // One grip: the other arm is the clip's.
    let mut a = Animator::new(skel.clone(), start.nodes.clone(), None);
    assert!(hold_grips(&mut a, root, RidePose { grips: [at(-14.0, 36.0, 92.0), None], ..seat }, None));
    assert_eq!(a.locals[16..21], start.locals[16..21]);
}

#[test]
fn a_palm_goes_round_with_its_grip_and_the_fingers_open() {
    use nvf_play::codemod_ride::GripHold;
    let skel = rider_test_skeleton();
    let root = Transform::IDENTITY;
    let grips = [Some(Vec3::new(-14.0, 36.0, 92.0)), Some(Vec3::new(14.0, 36.0, 92.0))];
    let held = |hands: [GripHold; 2]| {
        let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; skel.locals.len()], None);
        assert!(hold_grips(&mut a, root, RidePose { bike_frame: Quat::IDENTITY, grips, hands, ..default() }, None));
        a
    };
    let still = held(Default::default());
    let mut last = [-1.0, 1.0].map(|side| test_palm(&still, side).1);
    for deg in 1..=112 {
        let turn = Quat::from_rotation_y((deg as f32).to_radians());
        let a = held([GripHold { turn, open: 0.0 }; 2]);
        for (i, side) in [-1.0, 1.0].into_iter().enumerate() {
            let (at, palm) = test_palm(&a, side);
            assert!(at.distance(grips[i].unwrap()) < 1.5, "{deg}: off the grip at {at}");
            assert!(palm.angle_between(last[i]).to_degrees() < 4.0, "{deg}: jumped");
            last[i] = palm;
        }
    }
    for (i, side) in [-1.0, 1.0].into_iter().enumerate() {
        let went = last[i].angle_between(test_palm(&still, side).1).to_degrees();
        assert!((85.0..135.0).contains(&went), "{went}");
    }
    // The left hand's fingers (13, 14) straighten, the right's (19, 20) stay round the rim.
    let bent = |a: &Animator, i: usize| a.locals[i].rotation.angle_between(skel.locals[i].rotation).to_degrees();
    let a = held([GripHold { open: 1.0, ..default() }, GripHold::default()]);
    assert!(bent(&a, 13) < 0.1 && bent(&a, 14) < 0.1);
    assert!((bent(&a, 19) - 70.0).abs() < 0.1 && (bent(&still, 13) - 70.0).abs() < 0.1);
    let half = held([GripHold { open: 0.5, ..default() }, GripHold::default()]);
    assert!((bent(&half, 13) - 35.0).abs() < 0.5);
}

#[test]
fn feet_follow_exported_pegs_with_knees_forward() {
    let bike = Quat::from_rotation_z(0.7) * Quat::from_rotation_y(-0.24);
    for (side, lateral) in [(-1.0, -0.213), (1.0, 0.222)] {
        // Centred on the rider marker (moto.glb), in right/forward/up coordinates.
        let peg = Vec3::new(lateral - 0.005, 0.0725, -0.5423) * 70.0;
        let mut neutral_knee_x = 0.0;
        for hang_off in [0.0, -1.0, 1.0] {
            let hip = Vec3::new(side * 7.0, 0.0, PELVIS_HEIGHT);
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
                    Transform::from_xyz(0.0, 0.0, -29.0),
                    Transform::from_xyz(0.0, 0.0, -29.0),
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
                assert!((90.0..=100.0).contains(&angle), "{angle}");
                assert!(knee.x.abs() < peg.x.abs(), "knee flared past peg: {knee:?}");
                neutral_knee_x = knee.x * side;
            } else if hang_off * side > 0.0 {
                assert!(knee.x * side > neutral_knee_x);
            }
        }
    }
}

#[test]
fn a_held_turn_is_not_a_frozen_pose() {
    let held = |hang_off, seconds| life(RidePose { hang_off, seconds, ..default() }).held;
    assert_eq!(held(0.0, 0.7), 0.0);
    assert!((held(1.0, 0.6) - held(1.0, 1.6)).abs() > 0.3);
}

#[test]
fn posture_sets_rider_triangle_at_rest_and_tuck() {
    let nodes: [(&str, Option<usize>, Vec3); 29] = [
        ("Bip01", None, Vec3::ZERO),
        ("Bip01 NonAccum", Some(0), Vec3::ZERO),
        ("Bip01 Pelvis", Some(1), Vec3::new(0.0, 0.0, 70.0)),
        ("Bip01 Spine", Some(1), Vec3::new(0.0, 0.0, 78.0)),
        ("Bip01 Spine1", Some(3), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 Spine2", Some(4), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 Neck", Some(5), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 Neck1", Some(6), Vec3::new(0.0, 0.0, 3.0)),
        ("Bip01 Head", Some(7), Vec3::new(0.0, 0.0, 4.0)),
        ("Bip01 L Clavicle", Some(6), Vec3::new(-2.0, 0.0, -2.0)),
        ("Bip01 L UpperArm", Some(9), Vec3::new(-12.0, 0.0, -2.0)),
        ("Bip01 L Forearm", Some(10), Vec3::new(0.0, 0.0, -24.0)),
        ("Bip01 L Hand", Some(11), Vec3::new(0.0, 0.0, -22.0)),
        ("Bip01 L Finger1", Some(12), Vec3::new(0.0, 2.0, -8.0)),
        ("Bip01 L Finger4", Some(12), Vec3::new(0.0, -2.0, -8.0)),
        ("Bip01 R Clavicle", Some(6), Vec3::new(2.0, 0.0, -2.0)),
        ("Bip01 R UpperArm", Some(15), Vec3::new(12.0, 0.0, -2.0)),
        ("Bip01 R Forearm", Some(16), Vec3::new(0.0, 0.0, -24.0)),
        ("Bip01 R Hand", Some(17), Vec3::new(0.0, 0.0, -22.0)),
        ("Bip01 R Finger1", Some(18), Vec3::new(0.0, 2.0, -8.0)),
        ("Bip01 R Finger4", Some(18), Vec3::new(0.0, -2.0, -8.0)),
        ("Bip01 L Thigh", Some(2), Vec3::new(-7.0, 0.0, 0.0)),
        ("Bip01 L Calf", Some(21), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 L Foot", Some(22), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 L Toe0", Some(23), Vec3::new(-2.0, 9.0, -5.0)),
        ("Bip01 R Thigh", Some(2), Vec3::new(7.0, 0.0, 0.0)),
        ("Bip01 R Calf", Some(25), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 R Foot", Some(26), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 R Toe0", Some(27), Vec3::new(2.0, 9.0, -5.0)),
    ];
    let skel = Arc::new(PreparedSkeleton {
        names: nodes.iter().map(|(n, _, _)| Some((*n).to_string())).collect(),
        by_name: nodes
            .iter()
            .enumerate()
            .map(|(i, (n, _, _))| ((*n).to_string(), i))
            .collect(),
        parents: nodes.iter().map(|(_, p, _)| *p).collect(),
        locals: nodes
            .iter()
            .map(|(_, _, t)| Transform::from_translation(*t))
            .collect(),
        ..default()
    });
    // Upright car-driving clip (matching Quaternius Driving_Loop): reclined pelvis, upright torso.
    let car_clip = BasePose {
        frames: 1,
        tracks: vec![
            (
                "Bip01 Head".into(),
                vec![Quat::from_rotation_z(11.0_f32.to_radians())],
            ),
            (
                "Bip01 L Finger1".into(),
                vec![Quat::from_rotation_y(-78.0_f32.to_radians())],
            ),
            (
                "Bip01 Neck".into(),
                vec![Quat::from_rotation_x(12.86_f32.to_radians())],
            ),
            (
                "Bip01 Pelvis".into(),
                vec![Quat::from_rotation_x(17.72_f32.to_radians())],
            ),
            ("Bip01 Spine".into(), vec![Quat::IDENTITY]),
            (
                "Bip01 Spine1".into(),
                vec![Quat::from_rotation_x(-12.86_f32.to_radians())],
            ),
            (
                "Bip01 Spine2".into(),
                vec![Quat::from_rotation_x(-12.86_f32.to_radians())],
            ),
        ],
    };

    // Confirm body tracks blend at 35% while finger curl stays full strength.
    let mut blend_check = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; nodes.len()], None);
    car_clip.apply(&mut blend_check, Quat::IDENTITY, RidePose::default());
    let pelvis_blend = Quat::IDENTITY
        .angle_between(model_rot(&blend_check, 2))
        .to_degrees();
    assert!(
        (pelvis_blend - 17.72 * CLIP_WEIGHT).abs() < 0.05,
        "pelvis blend={pelvis_blend}"
    );
    let finger_blend = Quat::IDENTITY
        .angle_between(blend_check.locals[13].rotation)
        .to_degrees();
    assert!((finger_blend - 78.0).abs() < 0.05, "finger={finger_blend}");

    let rider = Vec3::new(10.0, -20.0, 62.0);
    let grip_l = rider + Vec3::new(-25.98, 49.13, 13.80);
    let grip_r = rider + Vec3::new(25.98, 49.13, 13.80);
    let peg_l = rider + Vec3::new(-15.225, 5.075, -37.961);
    let peg_r = rider + Vec3::new(15.225, 5.075, -37.961);

    for clip in [None, Some(&car_clip)] {
        let run = |speed_fraction, left_ground| {
            let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; nodes.len()], None);
            let mut root = Transform::IDENTITY;
            let pose = RidePose {
                seconds: 0.0,
                speed_fraction,
                rider,
                bike_frame: Quat::IDENTITY,
                grips: [Some(grip_l), Some(grip_r)],
                pegs: [Some(peg_l), Some(peg_r)],
                left_ground,
                ..default()
            };
            assert!(pose_third_body(
                &mut a,
                &mut root,
                pose,
                clip,
                None,
                RiderView { facing: Quat::IDENTITY, scale: 1.0 },
                None,
            )
            .0);
            (a, root)
        };

        // A car's driver sits back, and comes forward only as far as the wheel asks, hands on it.
        let car = |across: f32, ahead: f32, up: f32| {
            let grips = [-across, across].map(|x| Some(rider + Vec3::new(x, ahead, up)));
            let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; nodes.len()], None);
            let mut root = Transform::IDENTITY;
            let pose = RidePose { car: true, rider, bike_frame: Quat::IDENTITY, grips, ..default() };
            let view = RiderView { facing: Quat::IDENTITY, scale: 1.0 };
            assert!(pose_third_body(&mut a, &mut root, pose, clip, None, view, None).0);
            let back = pitch_from_bind(&a, 5, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
            let head = root.transform_point(point(&a, 8)) - root.transform_point(point(&a, 2));
            let off = [(12, grips[0]), (18, grips[1])]
                .map(|(hand, grip)| root.transform_point(point(&a, hand)).distance(grip.unwrap()));
            (back, head, off[0].max(off[1]))
        };
        let (back, head, off) = car(14.0, 28.0, 22.0);
        assert!((CAR_TORSO_PITCH - 0.5..CAR_TORSO_PITCH + 2.5).contains(&back), "{back}");
        assert!(head.y < 2.0 && off < 10.0, "head={head} off={off}");
        let (far, _, off) = car(26.0, 49.0, 14.0);
        assert!(far > back + 8.0 && far <= TORSO_PITCH_REST + 2.5, "{far}");
        assert!(off < 10.0, "off={off}");

        // Rest posture: torso 20-25 deg, curved spine, level head, elbows 100-120, knees 90-100.
        let (a_rest, root_rest) = run(0.0, None);
        let pelvis_pitch = pitch_from_bind(&a_rest, 2, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let spine_pitch = pitch_from_bind(&a_rest, 3, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let spine1_pitch = pitch_from_bind(&a_rest, 4, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let spine2_pitch = pitch_from_bind(&a_rest, 5, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let head_pitch = pitch_from_bind(&a_rest, 8, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let torso_chord = {
            let v = point(&a_rest, 6) - point(&a_rest, 2);
            v.y.atan2(v.z).to_degrees()
        };
        assert!(pelvis_pitch > 10.0, "pelvis_pitch={pelvis_pitch}");
        assert!((20.0..=25.0).contains(&spine_pitch), "{spine_pitch}");
        assert!((20.0..=25.0).contains(&spine1_pitch), "{spine1_pitch}");
        assert!((20.0..=25.0).contains(&spine2_pitch), "{spine2_pitch}");
        assert!((20.0..=25.0).contains(&torso_chord), "{torso_chord}");
        assert!(spine2_pitch > spine1_pitch && spine1_pitch > spine_pitch);
        assert!(head_pitch.abs() < 1.0, "head_pitch={head_pitch}");

        let mut rest_elbow = 0.0_f32;
        for ([s, e, h, f1, f4], grip, side) in [
            ([10, 11, 12, 13, 14], grip_l, -1.0_f32),
            ([16, 17, 18, 19, 20], grip_r, 1.0_f32),
        ] {
            let [ps, pe, ph] = [s, e, h].map(|i| root_rest.transform_point(point(&a_rest, i)));
            let elbow = (ps - pe).angle_between(ph - pe).to_degrees();
            assert!((100.0..=120.0).contains(&elbow), "rest elbow={elbow}");
            let bend = (pe - ps).reject_from_normalized((ph - ps).normalize());
            assert!(bend.x * side > 0.0 && bend.z < 0.0);
            let hand_dir = ((point(&a_rest, f1) + point(&a_rest, f4)) * 0.5 - point(&a_rest, h))
                .normalize();
            let forearm = (point(&a_rest, h) - point(&a_rest, e)).normalize();
            assert!(hand_dir.angle_between(forearm).to_degrees() < 1.0);
            let palm_world = root_rest.transform_point(
                point(&a_rest, h)
                    + hand_dir * 4.8
                    + hand_dir
                        .cross((point(&a_rest, f4) - point(&a_rest, f1)) * side)
                        .normalize()
                        * 3.0,
            );
            assert!(palm_world.distance(grip) < 1.0, "{palm_world:?} vs {grip:?}");
            rest_elbow = elbow;
        }
        for ([hip, knee, ankle, toe], peg) in [
            ([21, 22, 23, 24], peg_l),
            ([25, 26, 27, 28], peg_r),
        ] {
            let [ph, pk, pa, pt] =
                [hip, knee, ankle, toe].map(|i| root_rest.transform_point(point(&a_rest, i)));
            let knee_angle = (ph - pk).angle_between(pa - pk).to_degrees();
            assert!((90.0..=100.0).contains(&knee_angle), "knee={knee_angle}");
            assert!(pt.distance(peg) < 1.0, "{pt:?} vs {peg:?}");
            assert!((pk.x - rider.x).abs() < (peg.x - rider.x).abs());
        }
        let pelvis_rel = (root_rest.transform_point(point(&a_rest, 2)) - rider) / 70.0;
        assert!(pelvis_rel.z >= 0.12 - 1e-5 && pelvis_rel.x.abs() <= 0.10 + 1e-5);

        // Speed tuck: torso 30-35 deg, head still level, elbows bend deeper on grips.
        let (a_tuck, root_tuck) = run(1.0, None);
        let tuck_spine = pitch_from_bind(&a_tuck, 3, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let tuck_spine2 = pitch_from_bind(&a_tuck, 5, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let tuck_head = pitch_from_bind(&a_tuck, 8, Quat::IDENTITY, Quat::IDENTITY).to_degrees();
        let tuck_chord = {
            let v = point(&a_tuck, 6) - point(&a_tuck, 2);
            v.y.atan2(v.z).to_degrees()
        };
        assert!((30.0..=35.0).contains(&tuck_spine), "{tuck_spine}");
        assert!((30.0..=35.0).contains(&tuck_spine2), "{tuck_spine2}");
        assert!((30.0..=35.0).contains(&tuck_chord), "{tuck_chord}");
        assert!(tuck_head.abs() < 1.0, "tuck_head={tuck_head}");
        let [ps, pe, ph] = [16, 17, 18].map(|i| root_tuck.transform_point(point(&a_tuck, i)));
        let tuck_elbow = (ps - pe).angle_between(ph - pe).to_degrees();
        assert!(tuck_elbow < rest_elbow, "{tuck_elbow} vs {rest_elbow}");

        // Stopped foot down: left foot reaches ground while right stays on peg.
        let ground = rider + Vec3::new(-24.0, 5.0, -45.0);
        let (a_stop, root_stop) = run(0.0, Some((ground, 1.0)));
        assert!(root_stop.transform_point(point(&a_stop, 24)).distance(ground) < 1.0);
        assert!(root_stop.transform_point(point(&a_stop, 28)).distance(peg_r) < 1.0);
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
        assert!(local.x.abs() < 1e-6);

        // Simulate a later layer moving the hip below and beyond the seat.
        root.translation += frame * Vec3::new(20.0 * hang_off, 0.0, -10.0);
        clamp_seat(&mut root, hip, pose);
        let local = frame.inverse() * (root.transform_point(hip) - pose.rider) / 70.0;
        assert!(local.z >= 0.12 - 1e-6 && local.x.abs() <= 0.10 + 1e-6);
    }
}

#[cfg(test)]
pub(crate) fn rider_test_skeleton() -> Arc<PreparedSkeleton> {
    let nodes: [(&str, Option<usize>, Vec3); 29] = [
        ("Bip01", None, Vec3::ZERO),
        ("Bip01 NonAccum", Some(0), Vec3::ZERO),
        ("Bip01 Pelvis", Some(1), Vec3::new(0.0, 0.0, 70.0)),
        ("Bip01 Spine", Some(1), Vec3::new(0.0, 0.0, 78.0)),
        ("Bip01 Spine1", Some(3), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 Spine2", Some(4), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 Neck", Some(5), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 Neck1", Some(6), Vec3::new(0.0, 0.0, 3.0)),
        ("Bip01 Head", Some(7), Vec3::new(0.0, 0.0, 4.0)),
        ("Bip01 L Clavicle", Some(6), Vec3::new(-2.0, 0.0, -2.0)),
        ("Bip01 L UpperArm", Some(9), Vec3::new(-12.0, 0.0, -2.0)),
        ("Bip01 L Forearm", Some(10), Vec3::new(0.0, 0.0, -24.0)),
        ("Bip01 L Hand", Some(11), Vec3::new(0.0, 0.0, -22.0)),
        ("Bip01 L Finger1", Some(12), Vec3::new(0.0, 2.0, -8.0)),
        ("Bip01 L Finger4", Some(12), Vec3::new(0.0, -2.0, -8.0)),
        ("Bip01 R Clavicle", Some(6), Vec3::new(2.0, 0.0, -2.0)),
        ("Bip01 R UpperArm", Some(15), Vec3::new(12.0, 0.0, -2.0)),
        ("Bip01 R Forearm", Some(16), Vec3::new(0.0, 0.0, -24.0)),
        ("Bip01 R Hand", Some(17), Vec3::new(0.0, 0.0, -22.0)),
        ("Bip01 R Finger1", Some(18), Vec3::new(0.0, 2.0, -8.0)),
        ("Bip01 R Finger4", Some(18), Vec3::new(0.0, -2.0, -8.0)),
        ("Bip01 L Thigh", Some(2), Vec3::new(-7.0, 0.0, 0.0)),
        ("Bip01 L Calf", Some(21), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 L Foot", Some(22), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 L Toe0", Some(23), Vec3::new(-2.0, 9.0, -5.0)),
        ("Bip01 R Thigh", Some(2), Vec3::new(7.0, 0.0, 0.0)),
        ("Bip01 R Calf", Some(25), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 R Foot", Some(26), Vec3::new(0.0, 0.0, -29.0)),
        ("Bip01 R Toe0", Some(27), Vec3::new(2.0, 9.0, -5.0)),
    ];
    Arc::new(PreparedSkeleton {
        names: nodes.iter().map(|(n, _, _)| Some((*n).to_string())).collect(),
        by_name: nodes
            .iter()
            .enumerate()
            .map(|(i, (n, _, _))| ((*n).to_string(), i))
            .collect(),
        parents: nodes.iter().map(|(_, p, _)| *p).collect(),
        locals: nodes
            .iter()
            .map(|(_, _, t)| Transform::from_translation(*t))
            .collect(),
        ..default()
    })
}

#[cfg(test)]
pub(crate) fn posed_test_rider(pose: RidePose) -> (Animator, Transform) {
    let skel = rider_test_skeleton();
    let nodes = vec![Entity::PLACEHOLDER; skel.locals.len()];
    let mut a = Animator::new(skel, nodes, None);
    // The walking solver reads the bind heights of the hands, hips and ankles.
    let bind_world = (0..a.locals.len()).map(|i| a.model_space(i)).collect();
    Arc::get_mut(&mut a.skel).unwrap().bind_world = bind_world;
    let mut root = Transform::IDENTITY;
    let surface = BikeSurface::from_mesh(
        &Mesh::from(Cuboid::new(1.8, 0.858, 0.28)),
        Affine3A::from_translation(Vec3::Y * 0.429),
    ).unwrap();
    assert!(pose_third_body(&mut a, &mut root, pose, None, None,
        RiderView { facing: pose.bike_frame, scale: 1.0 }, Some(&surface)).0);
    (a, root)
}

#[test]
fn leg_probes_catch_a_narrow_obstruction_between_midpoint_and_ankle() {
    let surface = BikeSurface::from_mesh(
        &Mesh::from(Cuboid::new(0.04, 0.10, 0.44)),
        Affine3A::from_translation(Vec3::new(0.10, 0.40, 0.0)),
    ).unwrap();
    for side in [-1.0, 1.0] {
        let hip = Vec3::new(0.0, 1.0, side * 0.10);
        let knee = Vec3::new(0.40, 0.70, side * 0.24);
        let ankle = Vec3::new(0.0, 0.30, side * 0.24);
        assert!(leg_lateral_deficit(&surface, hip, knee, ankle, side) > 0.02);
        let outside = Vec3::Z * (side * 0.10);
        assert_eq!(leg_lateral_deficit(&surface, hip, knee + outside, ankle + outside, side), 0.0);
    }
}

#[test]
fn a_solved_body_is_carried_with_its_moved_seat() {
    let from = RidePose {
        rider: Vec3::new(-69_792.0, 56_180.0, 4_306.0),
        bike_frame: Quat::from_rotation_z(0.4),
        ..default()
    };
    let to = RidePose {
        rider: from.rider + Vec3::new(30.0, 110.0, -4.0),
        bike_frame: Quat::from_rotation_z(0.6) * Quat::from_rotation_y(0.2),
        ..default()
    };
    let root = Transform {
        translation: from.rider + Vec3::new(3.0, -8.0, -30.0),
        rotation: from.bike_frame * Quat::from_rotation_z(0.1),
        scale: Vec3::splat(1.05),
    };
    let on_seat = |root: Transform, pose: RidePose, p: Vec3| {
        pose.bike_frame.inverse() * (root.transform_point(p) - pose.rider)
    };
    let moved = carried_root(root, from, to);
    for p in [Vec3::ZERO, Vec3::new(2.0, 3.0, 40.0)] {
        assert!(on_seat(moved, to, p).distance(on_seat(root, from, p)) < 0.05);
    }
}

#[test]
fn pelvis_in_mesh_coordinates_is_invariant_at_38_degrees() {
    let skel = rider_test_skeleton();
    let surface = BikeSurface::from_mesh(
        &Mesh::from(Cuboid::new(1.8, 0.858, 0.28)),
        Affine3A::from_translation(Vec3::Y * 0.429),
    ).unwrap();
    let marker = Vec3::new(-0.43, 0.858, 0.0);
    let origin = Vec3::new(-73600.0, 8780.0, -3410.0);
    let solve = |degrees: f32| {
        let lean = degrees.to_radians();
        let facing = Quat::from_rotation_z(0.38) * Quat::from_rotation_x(0.12);
        let rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 + 0.38)
            * Quat::from_rotation_z(0.12) * Quat::from_rotation_x(-lean);
        let world = |p: Vec3| Vec3::from_array(nvf_play::space::to_game(p));
        let at = |p: Vec3| world(origin + rotation * (p * 70.0));
        let pose = RidePose {
            bike_origin: world(origin),
            rider: at(marker),
            bike_frame: nvf_play::codemod_ride::bike_frame_from_rotation(rotation),
            lean,
            hang_off: -degrees / 38.0,
            speed_fraction: 1.0,
            pegs: [-0.23, 0.23].map(|z| Some(at(Vec3::new(-0.2, 0.35, z)))),
            grips: [-0.225, 0.225].map(|z| Some(at(Vec3::new(0.36, 1.13, z)))),
            ..default()
        };
        let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; 29], None);
        let mut root = Transform::IDENTITY;
        assert!(pose_third_body(&mut a, &mut root, pose, None, None,
            RiderView { facing, scale: 1.0 }, Some(&surface)).0);
        // Undo the independently built glTF root, not RidePose's body-check frame.
        let hip_world = root.transform_point(point(&a, 2));
        let mesh = Transform { translation: origin, rotation, scale: Vec3::splat(70.0) };
        let gap = pose.bike_frame.inverse() * (hip_world - pose.rider);
        let target = rendered_pelvis_target(&mesh, marker, gap);
        assert!(target.distance(hip_world) < 0.005 * 70.0);
        let pelvis = nvf_play::space::to_bevy(hip_world.to_array());
        rotation.inverse() * (pelvis - origin) / 70.0
    };
    let upright = solve(0.0);
    assert!(upright.distance(marker + Vec3::Y * 0.12) < 0.005);
    for bank in [-38.0, 38.0] {
        let leaned = solve(bank);
        assert!(leaned.distance(upright) < 0.005, "{bank}: {leaned:?} vs {upright:?}");
    }
}

#[test]
fn box_bike_pushes_low_rider_out_with_pelvis_up_and_knees_outside() {
    let skel = rider_test_skeleton();
    // Box-shaped bike: x in [-0.9, 0.9], y in [0.0, 0.80], z in [-0.18, +0.18] metres.
    let box_mesh = Mesh::from(Cuboid::new(1.8, 0.80, 0.36));
    let surface = BikeSurface::from_mesh(
        &box_mesh,
        Affine3A::from_translation(Vec3::new(0.0, 0.40, 0.0)),
    )
    .expect("box surface");

    for (bike_frame, facing) in [
        (Quat::IDENTITY, Quat::IDENTITY),
        (
            Quat::from_rotation_z(0.6) * Quat::from_rotation_y(-0.2),
            Quat::from_rotation_z(0.6),
        ),
    ] {
        // Test both: rider marker 0.1 m too low for buttock clearance (0.69 m) and
        // pelvis bone placed 0.1 m below the top of the box (0.58 m).
        for rider_y in [0.69_f32, 0.58_f32] {
            let bike_origin = Vec3::new(15.0, -25.0, 5.0);
            let pt = |x, y, z| bike_origin + bike_frame * Vec3::new(z, x, y) * 70.0;
            let grip_l = pt(0.45, 0.99, -0.37);
            let grip_r = pt(0.45, 0.99, 0.37);
            let peg_l = pt(-0.18, 0.37, -0.22);
            let peg_r = pt(-0.18, 0.37, 0.22);
            let pose = RidePose {
                seconds: 0.0,
                speed_fraction: 0.0,
                bike_origin,
                rider: pt(-0.25, rider_y, 0.0),
                bike_frame,
                grips: [Some(grip_l), Some(grip_r)],
                pegs: [Some(peg_l), Some(peg_r)],
                ..default()
            };
            let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; 29], None);
            let mut root = Transform::IDENTITY;
            let (ok, check) = pose_third_body(
                &mut a,
                &mut root,
                pose,
                None,
                None,
                RiderView { facing, scale: 1.0 },
                Some(&surface),
            );
            assert!(ok);
            let check = check.expect("body check");
            assert!(
                check.pelvis_up >= BUTTOCK_THICKNESS - 1e-4,
                "rider_y={rider_y} pelvis_up={}",
                check.pelvis_up
            );
            assert!(
                check.belly_gap >= -1e-4,
                "rider_y={rider_y} belly_gap={}",
                check.belly_gap
            );
            assert!(
                check.knee_gap_l >= -1e-4,
                "rider_y={rider_y} knee_gap_l={}",
                check.knee_gap_l
            );
            assert!(
                check.knee_gap_r >= -1e-4,
                "rider_y={rider_y} knee_gap_r={}",
                check.knee_gap_r
            );

            // Confirm knees, mid-thighs, and mid-calves sit outside half_width + 0.07 m,
            // while feet stay on pegs and palms stay on grips after re-solving IK.
            for ([hip_i, knee_i, ankle_i, toe_i], peg, side) in [
                ([21, 22, 23, 24], peg_l, -1.0_f32),
                ([25, 26, 27, 28], peg_r, 1.0_f32),
            ] {
                let hip_m = world_to_bike_m(pose, root.transform_point(point(&a, hip_i)));
                let knee_m = world_to_bike_m(pose, root.transform_point(point(&a, knee_i)));
                let ankle_m = world_to_bike_m(pose, root.transform_point(point(&a, ankle_i)));
                assert!(
                    side * knee_m.z >= 0.18 + LEG_CLEARANCE - 1e-3,
                    "side={side} knee_m={knee_m:?}"
                );
                assert!(
                    leg_lateral_deficit(&surface, hip_m, knee_m, ankle_m, side) < 1e-3,
                    "side={side} leg still inside box"
                );
                let toe_world = root.transform_point(point(&a, toe_i));
                assert!(
                    toe_world.distance(peg) < 1.0,
                    "side={side} toe missed peg: {toe_world:?} vs {peg:?}"
                );
            }
            for ([h, f1, f4], grip, side) in [
                ([12, 13, 14], grip_l, -1.0_f32),
                ([18, 19, 20], grip_r, 1.0_f32),
            ] {
                let hand_dir =
                    ((point(&a, f1) + point(&a, f4)) * 0.5 - point(&a, h)).normalize();
                let palm_world = root.transform_point(
                    point(&a, h)
                        + hand_dir * 4.8
                        + hand_dir
                            .cross((point(&a, f4) - point(&a, f1)) * side)
                            .normalize()
                            * 3.0,
                );
                assert!(
                    palm_world.distance(grip) < 1.0,
                    "side={side} palm missed grip: {palm_world:?} vs {grip:?}"
                );
            }
        }
    }
}

#[test]
fn rising_tank_pushes_belly_clear_and_keeps_pelvis_on_seat() {
    let skel = rider_test_skeleton();
    let mut tris = Vec::new();
    let mut add_box = |cx: f32, cy: f32, sx: f32, sy: f32, sz: f32| {
        let mesh = Mesh::from(Cuboid::new(sx, sy, sz));
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("missing positions");
        };
        let off = Vec3::new(cx, cy, 0.0);
        match mesh.indices() {
            Some(bevy::mesh::Indices::U32(idx)) => {
                for tri in idx.as_chunks::<3>().0 {
                    tris.push([
                        Vec3::from_array(pos[tri[0] as usize]) + off,
                        Vec3::from_array(pos[tri[1] as usize]) + off,
                        Vec3::from_array(pos[tri[2] as usize]) + off,
                    ]);
                }
            }
            Some(bevy::mesh::Indices::U16(idx)) => {
                for tri in idx.as_chunks::<3>().0 {
                    tris.push([
                        Vec3::from_array(pos[tri[0] as usize]) + off,
                        Vec3::from_array(pos[tri[1] as usize]) + off,
                        Vec3::from_array(pos[tri[2] as usize]) + off,
                    ]);
                }
            }
            None => {
                for tri in pos.as_chunks::<3>().0 {
                    tris.push([
                        Vec3::from_array(tri[0]) + off,
                        Vec3::from_array(tri[1]) + off,
                        Vec3::from_array(tri[2]) + off,
                    ]);
                }
            }
        }
    };
    // Seat: x in [-0.70, -0.20], y in [0.0, 0.80], half-width 0.14 m.
    add_box(-0.45, 0.40, 0.50, 0.80, 0.28);
    // Tall fuel tank ahead of seat: x in [-0.20, 0.40], y in [0.0, 1.04], half-width 0.18 m.
    add_box(0.10, 0.52, 0.60, 1.04, 0.36);
    let surface = BikeSurface::from_triangles(&tris).expect("stepped surface");

    let pt = |x, y, z| Vec3::new(z, x, y) * 70.0;
    let pose = RidePose {
        bike_origin: Vec3::ZERO,
        rider: pt(-0.24, 0.80, 0.0),
        bike_frame: Quat::IDENTITY,
        grips: [Some(pt(0.45, 1.05, -0.37)), Some(pt(0.45, 1.05, 0.37))],
        pegs: [Some(pt(-0.18, 0.37, -0.22)), Some(pt(-0.18, 0.37, 0.22))],
        ..default()
    };
    let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; 29], None);
    let mut root = Transform::IDENTITY;
    // On a bike narrower than the hips the knees come in to it, and no nearer each other than that.
    let narrow = BikeSurface::from_mesh(
        &Mesh::from(Cuboid::new(1.8, 0.80, 0.10)),
        Affine3A::from_translation(Vec3::Y * 0.40),
    )
    .expect("narrow surface");
    let knees = |surface: Option<&BikeSurface>| {
        let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; 29], None);
        let mut root = Transform::IDENTITY;
        let view = RiderView { facing: Quat::IDENTITY, scale: 1.0 };
        assert!(pose_third_body(&mut a, &mut root, pose, None, None, view, surface).0);
        [(22, -1.0), (26, 1.0)].map(|(i, side)| side * world_to_bike_m(pose, root.transform_point(point(&a, i))).z)
    };
    let (free, hugged) = (knees(None), knees(Some(&narrow)));
    for (free, hugged) in free.into_iter().zip(hugged) {
        assert!(hugged < free - 0.01 && hugged >= KNEE_HALF - 1e-3, "{free} {hugged}");
    }
    let (ok, check) = pose_third_body(
        &mut a,
        &mut root,
        pose,
        None,
        None,
        RiderView { facing: Quat::IDENTITY, scale: 1.0 },
        Some(&surface),
    );
    assert!(ok);
    let check = check.expect("body check");
    assert!(check.pelvis_up >= BUTTOCK_THICKNESS - 1e-4, "{check:?}");
    assert!(check.belly_gap >= -1e-4, "{check:?}");
    assert!(check.knee_gap_l >= -1e-4 && check.knee_gap_r >= -1e-4, "{check:?}");
    let pelvis_m = world_to_bike_m(pose, root.transform_point(point(&a, 2)));
    assert!(
        pelvis_m.x < -0.25,
        "expected pelvis to slide back along seat away from tank, got {pelvis_m:?}"
    );
    assert!(
        check.pelvis_up < 0.14,
        "expected pelvis to stay near seat instead of floating: {check:?}"
    );
}

#[test]
fn weight_shift_bends_torso_forward_and_back_with_forward_tuck() {
    let neutral = life(RidePose::default());
    let forward = life(RidePose {
        weight_shift: 1.0,
        ..default()
    });
    let back = life(RidePose {
        weight_shift: -1.0,
        ..default()
    });
    assert!(forward.tuck > neutral.tuck, "forward shift adds extra tuck");
    assert_eq!(back.tuck, neutral.tuck, "back shift adds no extra tuck");

    let nodes: [(&str, Option<usize>, Vec3); 10] = [
        ("Bip01", None, Vec3::ZERO),
        ("Bip01 NonAccum", Some(0), Vec3::ZERO),
        ("Bip01 Pelvis", Some(1), Vec3::new(0.0, 0.0, 70.0)),
        ("Bip01 Spine", Some(1), Vec3::new(0.0, 0.0, 78.0)),
        ("Bip01 Spine1", Some(3), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 Spine2", Some(4), Vec3::new(0.0, 0.0, 10.0)),
        ("Bip01 L UpperArm", Some(5), Vec3::new(-12.0, 0.0, 6.0)),
        ("Bip01 L Forearm", Some(6), Vec3::new(0.0, 0.0, -24.0)),
        ("Bip01 L Hand", Some(7), Vec3::new(0.0, 0.0, -22.0)),
        ("Bip01 R UpperArm", Some(5), Vec3::new(12.0, 0.0, 6.0)),
    ];
    let skel = Arc::new(PreparedSkeleton {
        names: nodes.iter().map(|(n, _, _)| Some((*n).to_string())).collect(),
        by_name: nodes
            .iter()
            .enumerate()
            .map(|(i, (n, _, _))| ((*n).to_string(), i))
            .collect(),
        parents: nodes.iter().map(|(_, p, _)| *p).collect(),
        locals: nodes
            .iter()
            .map(|(_, _, t)| Transform::from_translation(*t))
            .collect(),
        ..default()
    });
    let sample_spine1 = |weight_shift: f32| {
        let mut a = Animator::new(skel.clone(), vec![Entity::PLACEHOLDER; nodes.len()], None);
        let bind = BindPosture::capture(&a, 2);
        let pose = RidePose {
            weight_shift,
            ..default()
        };
        apply_posture(
            &mut a,
            2,
            [[6, 7, 8], [9, 7, 8]],
            &bind,
            RideFrame {
                pose,
                bike: Quat::IDENTITY,
                motion: life(pose),
                lean_in: 0.0,
                slack: f32::INFINITY,
            },
            RiderView { facing: Quat::IDENTITY, scale: 1.0 },
            Quat::IDENTITY,
        );
        pitch_from_bind(&a, 4, Quat::IDENTITY, Quat::IDENTITY).to_degrees()
    };
    let mid = sample_spine1(0.0);
    let fwd = sample_spine1(1.0);
    let bwd = sample_spine1(-1.0);
    assert!(((fwd - mid) - WEIGHT_SHIFT_TORSO_DEG).abs() < 0.2, "fwd={fwd} mid={mid}");
    assert!(((mid - bwd) - WEIGHT_SHIFT_TORSO_DEG).abs() < 0.2, "bwd={bwd} mid={mid}");
}

#[cfg(test)]
#[test]
fn a_seat_under_the_thigh_does_not_force_the_knee_out() {
    let surface = BikeSurface::from_mesh(
        &Mesh::from(Cuboid::new(0.20, 0.16, 0.30)),
        Affine3A::from_translation(Vec3::new(-0.35, 0.78, 0.0)),
    ).unwrap();
    for side in [-1.0, 1.0] {
        let hip = Vec3::new(-0.43, 0.98, side * 0.10);
        let knee = Vec3::new(0.0, 0.75, side * 0.25);
        let ankle = Vec3::new(-0.30, 0.40, side * 0.25);
        assert_eq!(leg_lateral_deficit(&surface, hip, knee, ankle, side), 0.0);
    }
}
