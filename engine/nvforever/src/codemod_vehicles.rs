//! Articulated multi-node `.glb` / `.gltf` & procedural vehicle renderer for
//! Code Mods 0.2 Phase 2D (`engine/nvforever`).
//!
//! Spawns each active vehicle from `Phase2dBridge::render_snapshot()`, tracks
//! named glTF child nodes (`part_name -> (Entity, base_transform)`), syncs the
//! chassis pose via similarity conjugation (`Rx(-90°) * q * Rx(+90°)`) so Y-up
//! `.glb` vehicles sit cleanly upright in Bevy space, and applies real-time
//! `set-part-transform` offsets for spinning wheels, steering wheels, rotors,
//! and aiming turrets.

use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2a::fnv_codemod::phase2d::{GripHold as AskedHold, ModelForward, ModelTransform};
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2d::{PartTransform, Phase2dBridge};
use nvf_play::codemod_ride::GripHold;
use nvf_play::player::Player;
use nvf_play::vehicle_custom::BobbleSpring;
use std::collections::{BTreeMap, BTreeSet};

use crate::codemod_gltf::{insert_parsed_into_cache, load_mod_gltf, ParsedGltfAsset};
use crate::codemod_gltf_pbr::{AssetCacheKey, CodemodAssetCache, CodemodPbrMaterial};
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;

pub(crate) mod body_props;

const UNITS_PER_M: f32 = 70.0;

struct LiveBobblehead {
    root: Entity,
    asset: String,
    marker: String,
    head: Option<(Entity, Transform)>,
    spring: BobbleSpring,
    prev_vel_mps: Vec3,
    has_prev_vel: bool,
}

/// Synthetic world-reference FormID base for spawned Code Mods vehicles so VATS
/// object targeting maps `FormId -> HandleToken` without aliasing raw tokens.
const VEHICLE_VATS_REF_BASE: u32 = 0x7E90_0000;

struct RenderedProp {
    root: Entity,
    local: Transform,
    visibility: Visibility,
}

struct RenderedVehicle {
    // Remember failed loads until detach so a bad asset cannot trigger disk I/O every frame.
    props: BTreeMap<HandleToken, Option<RenderedProp>>,
    root: Entity,
    asset: String,
    parts: BTreeMap<String, (Entity, Transform)>,
    /// Extra local rotation mapping the `.glb`'s forward axis to engine `+Y` (Bevy `-Z`).
    /// For `+X`-forward Blender exports (`truck.glb`, `highwayman.glb`) this is `Ry(+90°)`;
    /// for legacy `-Z`-forward game-unit exports (`mojave_buggy.glb`) this is `Quat::IDENTITY`.
    model_rot: Quat,
    /// Uniform scale from `.glb` units to game units (`70.0` for metre exports, `1.0` for game units).
    model_scale: f32,
    bobble: Option<LiveBobblehead>,
    ref_id: u32,
    phys_id: u32,
    /// How fast the car was drawn moving last frame, in Bevy units a second.
    velocity: Vec3,
    last_collider_pos: [f32; 3],
    last_collider_rot: Quat,
    track_speeds: Option<[f32; 2]>,
    /// What its mod says of the driver's hands, and how they hold the grips now ([`turn_grips`]).
    hold: Option<AskedHold>,
    hands: [GripHold; 2],
}

/// A vehicle's rotation (game axes, xyzw), none where it is no rotation.
fn game_rotation(q: [f32; 4]) -> Quat {
    let raw = Quat::from_array(q);
    if raw.is_finite() && raw.length_squared() > 1e-8 { raw.normalize() } else { Quat::IDENTITY }
}

/// The target box round a vehicle, turned and tilted with it: one that kept to the world's
/// axes would stop shots in the air beside a car that stands across them.
fn vehicle_collider_box(center: [f32; 3], rot: Quat) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let (hx, hy, hz) = (48.0, 90.0, 28.0);
    let verts = [
        [-hx, -hy, -hz],
        [hx, -hy, -hz],
        [hx, hy, -hz],
        [-hx, hy, -hz],
        [-hx, -hy, hz],
        [hx, -hy, hz],
        [hx, hy, hz],
        [-hx, hy, hz],
    ]
    .map(|corner| (Vec3::from_array(center) + rot * Vec3::from_array(corner)).to_array())
    .to_vec();
    let indices = vec![
        [0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6],
        [0, 5, 1], [0, 4, 5], [2, 7, 3], [2, 6, 7],
        [0, 3, 7], [0, 7, 4], [1, 5, 6], [1, 6, 2],
    ];
    (verts, indices)
}

#[derive(Resource, Default)]
pub struct CodemodVehiclesRenderState {
    vehicles: BTreeMap<HandleToken, RenderedVehicle>,
    next_ref_seq: u32,
    models: ModelReads,
}

/// Whether a vehicle may be drawn, or dressed, a little after its body is there: any the player is not in, once
/// the world is on screen. Reading a model there stopped the game for up to half a second a car; behind the
/// loading screen nobody sees that.
fn may_come_late(on_screen: bool, seated: bool) -> bool {
    on_screen && !seated
}

struct Reading {
    key: AssetCacheKey,
    /// The mod's reload count when the read began: a later one makes the read stale.
    reloads: u64,
    job: std::thread::JoinHandle<Result<ParsedGltfAsset, String>>,
}

/// Vehicle models read off the frame, one at a time: reading one there stopped the game for a quarter of a second.
#[derive(Default)]
pub(crate) struct ModelReads {
    reading: Option<Reading>,
    /// What could not be read this way; the ordinary load then says why.
    failed: BTreeMap<AssetCacheKey, u64>,
}

impl ModelReads {
    /// Whether `asset` has to wait: where it may come late, a model not yet in the cache is read first.
    pub(crate) fn waits(&mut self, cache: Option<&CodemodAssetCache>, bridge: Option<&Phase2aBridge>, mod_id: &str, asset: &str, late: bool) -> bool {
        let (Some(cache), Some(bridge)) = (cache, bridge) else { return false };
        let lower = asset.to_ascii_lowercase();
        if !late || !(lower.ends_with(".glb") || lower.ends_with(".gltf")) {
            return false;
        }
        let key = AssetCacheKey { mod_id: mod_id.to_owned(), asset_path: asset.to_owned(), legacy_profile: cache.limits.legacy_gltf_import };
        let reloads = cache.reloads_of(mod_id);
        if cache.entries.contains_key(&key) || self.failed.get(&key) == Some(&reloads) {
            return false;
        }
        if self.reading.is_none() {
            let (limits, bridge, read) = (cache.limits, bridge.clone(), key.clone());
            let Ok(job) = std::thread::Builder::new().spawn(move || {
                load_mod_gltf(limits, &bridge, &read.mod_id, &read.asset_path, None)
            }) else {
                // Fall back to the ordinary load just as for a failed read.
                self.failed.insert(key, reloads);
                return false;
            };
            self.reading = Some(Reading { reloads, key, job });
        }
        true
    }

    pub(crate) fn ready(&self) -> bool {
        self.reading.as_ref().is_some_and(|r| r.job.is_finished())
    }

    /// Puts the model just read into the shared cache.
    pub(crate) fn keep(
        &mut self,
        cache: &mut CodemodAssetCache,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        pbr_materials: &mut Assets<CodemodPbrMaterial>,
        images: &mut Assets<Image>,
        inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    ) {
        let Some(read) = self.reading.take_if(|r| r.job.is_finished()) else { return };
        if cache.entries.contains_key(&read.key) || cache.reloads_of(&read.key.mod_id) != read.reloads {
            return;
        }
        let kept = match read.job.join() {
            Ok(Ok(parsed)) => {
                let bytes = parsed.upload_bytes();
                insert_parsed_into_cache(cache, read.key.clone(), bytes, parsed, meshes, materials, pbr_materials, images, inverse_bindposes)
                    .map(|_| ())
            }
            Ok(Err(e)) => Err(e),
            Err(_) => Err("the reading thread panicked".to_owned()),
        };
        if let Err(e) = kept {
            warn!("codemod[vehicles]: reading {} off the frame failed: {e}", read.key.asset_path);
            self.failed.insert(read.key, read.reloads);
        }
    }
}

impl CodemodVehiclesRenderState {
    /// Each drawn car as a box round its meshes, for a camera to stay out of: the physics
    /// body stops well under the roof.
    pub(crate) fn camera_blocks(
        &self,
        children: &Query<&Children>,
        meshes: &Query<(&GlobalTransform, &Aabb)>,
        globals: &Query<&GlobalTransform>,
    ) -> Vec<nvf_play::codemod_ride::CameraBlock> {
        self.vehicles.values().filter_map(|rv| camera_block(rv.root, children, meshes, globals)).collect()
    }

    /// `(root, model rotation, model scale, belt node, ground speed)` of every live track.
    pub(crate) fn track_nodes(&self) -> impl Iterator<Item = (Entity, Quat, f32, Entity, f32)> + '_ {
        self.vehicles.values().filter_map(|rv| Some((rv, rv.track_speeds?))).flat_map(|(rv, speeds)| {
            crate::vehicle_tracks::TRACK_NODES.into_iter().zip(speeds).filter_map(move |(name, speed)| {
                Some((rv.root, rv.model_rot, rv.model_scale, rv.parts.get(name)?.0, speed))
            })
        })
    }
}

/// Detect `.glb` axis orientation and metre-vs-game-unit scale ONCE from wheel hub markers.
fn detect_model_convention(parts: &BTreeMap<String, (Entity, Transform)>) -> (Quat, f32) {
    if let (Some((_, fl)), Some((_, rl))) = (parts.get("wheel_fl"), parts.get("wheel_rl")) {
        let dx = fl.translation.x - rl.translation.x;
        let dz = fl.translation.z - rl.translation.z;
        let span = dx.abs().max(dz.abs());
        let rot = if dx.abs() > dz.abs() && dx > 0.0 {
            // +X forward in glTF -> rotate +90 deg around Bevy +Y to align with Bevy -Z (engine +Y).
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)
        } else {
            Quat::IDENTITY
        };
        let scale = if span > 0.2 && span < 15.0 { 70.0 } else { 1.0 };
        return (rot, scale);
    }
    (Quat::IDENTITY, 1.0)
}

/// The model's scale and facing: what its mod set (`vehicles.set-model-transform`), and the
/// guess from its wheel nodes for whatever it left out.
fn model_convention(
    parts: &BTreeMap<String, (Entity, Transform)>,
    set: &ModelTransform,
) -> (Quat, f32) {
    let (detected_rot, detected_scale) = detect_model_convention(parts);
    // Each rotation turns the model's forward axis onto Bevy -Z (engine +Y).
    let rot = match set.forward {
        None => detected_rot,
        Some(ModelForward::NegZ) => Quat::IDENTITY,
        Some(ModelForward::PosX) => Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        Some(ModelForward::NegX) => Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        Some(ModelForward::PosZ) => Quat::from_rotation_y(std::f32::consts::PI),
    };
    (rot, set.scale.unwrap_or(detected_scale))
}

fn view_rotation(q: [f32; 4]) -> Quat {
    let game_q = game_rotation(q);
    let z_to_y = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    (z_to_y * game_q * z_to_y.conjugate()).normalize()
}

pub(crate) fn seat_marker_name(index: usize) -> Option<&'static str> {
    ["seat_driver", "seat_passenger", "seat_rear_l", "seat_rear_r"].get(index).copied()
}

/// A node whose turn is the way the body in a seat faces: a bench along the hull, or a gunner
/// under a turret's own node. A model without one seats everybody facing forward.
pub(crate) fn seat_facing_name(index: usize) -> Option<&'static str> {
    ["seat_driver_facing", "seat_passenger_facing", "seat_rear_l_facing", "seat_rear_r_facing"].get(index).copied()
}

/// The places a seat's feet rest, by the model's own nodes: `foot_l_N` and `foot_r_N` for the seat numbered `N`
/// (the driver is 0, whose `pedal_l` and `pedal_r` come first). A foot with no node keeps the seated pose's place,
/// which under a low seat can be below the floor.
fn seat_feet(seat: usize, marker: impl Fn(&str) -> Option<Vec3>) -> [Option<Vec3>; 2] {
    ["l", "r"].map(|side| {
        let pedal = (seat == 0).then(|| marker(&format!("pedal_{side}"))).flatten();
        pedal.or_else(|| marker(&format!("foot_{side}_{seat}")))
    })
}

/// The most a palm turns with its grip, wrist and forearm together: past that an arm would break.
const PALM_TURN: f32 = 112.0_f32.to_radians();
/// Where it starts to come back, so that a grip going on round has the palm straight again at
/// half a turn and never thrown from one side to the other.
const PALM_BACK: f32 = 135.0_f32.to_radians();
/// Seconds a hand takes to open or close.
const HAND_OPENS: f32 = 0.08;

/// `turn` as far as a wrist follows it.
fn wrist_turn(turn: Quat) -> Quat {
    let turn = if turn.w < 0.0 { -turn } else { turn };
    let (axis, angle) = turn.to_axis_angle();
    let back = ((std::f32::consts::PI - angle) / (std::f32::consts::PI - PALM_BACK)).clamp(0.0, 1.0);
    Quat::from_axis_angle(axis, angle.min(PALM_TURN) * back)
}

/// `hands` as a body facing along `seat` has them, from the vehicle's own axes.
pub(crate) fn hands_from_seat(hands: [GripHold; 2], vehicle: Quat, seat: Quat) -> [GripHold; 2] {
    let to_seat = seat.inverse() * vehicle;
    hands.map(|h| if h.turn == Quat::IDENTITY {
        h
    } else {
        GripHold { turn: to_seat * h.turn * to_seat.inverse(), ..h }
    })
}

/// How far `marker` has turned in the vehicle from where its model has it, in the vehicle's axes.
fn grip_turn(
    rv: &RenderedVehicle, marker: Entity,
    transforms: &Query<&Transform>, parents: &Query<&ChildOf>,
) -> Option<Quat> {
    let (mut now, mut at_rest) = (Quat::IDENTITY, Quat::IDENTITY);
    let mut node = marker;
    for _ in 0..=32 {
        if node == rv.root {
            let frame = chassis_frame(Quat::IDENTITY, rv.model_rot);
            return Some(frame.inverse() * chassis_frame(now * at_rest.inverse(), rv.model_rot));
        }
        let drawn = transforms.get(node).ok()?.rotation;
        let rest = rv.parts.values().find(|(e, _)| *e == node).map_or(drawn, |(_, t)| t.rotation);
        (now, at_rest) = (drawn * now, rest * at_rest);
        node = parents.get(node).ok()?.parent();
    }
    None
}

/// Where a mod has said how a driver's hands hold a vehicle, how they do so now. Kept with the
/// vehicle: every body at its wheel, in either view, has the same hands.
pub fn turn_grips(
    time: Res<Time>,
    mut state: ResMut<CodemodVehiclesRenderState>,
    transforms: Query<&Transform>,
    parents: Query<&ChildOf>,
) {
    let step = time.delta_secs() / HAND_OPENS;
    for rv in state.vehicles.values_mut() {
        if rv.hold.is_none() && rv.hands == <[GripHold; 2]>::default() {
            continue;
        }
        let asked = rv.hold.unwrap_or(AskedHold { turn: false, open: [0.0; 2] });
        for (side, node) in ["grip_l", "grip_r"].into_iter().enumerate() {
            let turn = rv.parts.get(node).filter(|_| asked.turn)
                .and_then(|&(marker, _)| grip_turn(rv, marker, &transforms, &parents))
                .map_or(Quat::IDENTITY, wrist_turn);
            let was = rv.hands[side].open;
            rv.hands[side] = GripHold { turn, open: was + (asked.open[side] - was).clamp(-step, step) };
        }
    }
}

/// Tells the view moves where the cars are, so that a move into or out of one uses its side window.
pub fn view_move_cars(
    ease: Option<ResMut<nvf_play::view_ease::ViewEase>>,
    state: Res<CodemodVehiclesRenderState>,
    children: Query<&Children>,
    meshes: Query<(&GlobalTransform, &Aabb)>,
    globals: Query<&GlobalTransform>,
) {
    if let Some(mut ease) = ease.filter(|ease| ease.wants_cars()) {
        ease.cars(state.camera_blocks(&children, &meshes, &globals));
    }
}

/// `NVF_INTERP_TRACE=1`: log every code-mod car as it is drawn, with the camera, once a frame,
/// so a view can be measured against the car it sits in (a co-op guest's screen included).
pub fn trace_drawn_cars(
    frame: Res<bevy::diagnostic::FrameCount>,
    state: Res<CodemodVehiclesRenderState>,
    roots: Query<&Transform>,
    cameras: Query<(&Transform, Option<&Projection>), With<nvf_play::PlayerCamera>>,
    (body, bridge): (Option<Res<crate::player_body::PlayerBody>>, Option<Res<Phase2dBridge>>),
    ride: Option<Res<nvf_play::codemod_ride::RideToggle>>,
    globals: Query<&GlobalTransform>,
) {
    let Ok((view, lens)) = cameras.single() else { return };
    let camera = nvf_play::space::to_game(view.translation);
    // Every frame, with or without a car: where the view is, which way it faces and its
    // vertical field of view, so a change of view can be measured frame by frame.
    let fov = match lens {
        Some(Projection::Perspective(p)) => p.fov.to_degrees(),
        _ => 0.0,
    };
    info!("cam-trace frame={} cam={camera:.3?} rot={:.6?} fov={fov:.3}", frame.0, view.rotation.to_array());
    for (token, rendered) in &state.vehicles {
        let Ok(root) = roots.get(rendered.root) else { continue };
        info!("car-trace frame={} token={} pos={:.3?} rot={:.6?} cam={:.3?}", frame.0, token.get(),
            nvf_play::space::to_game(root.translation),
            chassis_frame(root.rotation, rendered.model_rot).to_array(), camera);
    }
    // The bike under the player, as token 0: a view locked to its seat can read steady
    // while bike and view jump together through the world.
    if let Some(root) = ride.and_then(|r| r.mounted_root()).and_then(|e| roots.get(e).ok()) {
        info!("car-trace frame={} token=0 pos={:.3?} rot={:.6?} cam={:.3?}", frame.0,
            nvf_play::space::to_game(root.translation),
            chassis_frame(root.rotation, Quat::IDENTITY).to_array(), camera);
    }
    // The driver's first-person hands against the wheel's grips, as drawn: the same at
    // every speed when the arms move with the car.
    let Some(hands) = body.as_deref().and_then(|b| b.wheel_hands()) else { return };
    let Some((token, _)) = bridge.as_deref().and_then(Phase2dBridge::player_seat_info) else { return };
    let Some(car) = state.vehicles.get(&token) else { return };
    let at = |e: Entity| globals.get(e).ok().map(GlobalTransform::translation);
    let apart = |hand, grip: &str| Some(at(hand)?.distance(at(car.parts.get(grip)?.0)?) / 0.7);
    if let (Some(left), Some(right)) = (apart(hands[0], "grip_l"), apart(hands[1], "grip_r")) {
        info!("car-hands frame={} token={} l_cm={left:.2} r_cm={right:.2}", frame.0, token.get());
    }
}

/// The box round every mesh under `of`, in game space: what a camera takes a vehicle or a wreck to fill.
pub(crate) fn camera_block(
    of: Entity,
    children: &Query<&Children>,
    meshes: &Query<(&GlobalTransform, &Aabb)>,
    globals: &Query<&GlobalTransform>,
) -> Option<nvf_play::codemod_ride::CameraBlock> {
    let game = |v: Vec3| Vec3::from_array(nvf_play::space::to_game(v));
    let root = globals.get(of).ok()?.affine();
    let inverse = root.inverse();
    let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
    for (at, bounds) in children.iter_descendants(of).filter_map(|e| meshes.get(e).ok()) {
        let into_root = inverse * at.affine();
        let (center, half) = (Vec3::from(bounds.center), Vec3::from(bounds.half_extents));
        for corner in 0..8 {
            let side = |bit: i32| if corner & bit == 0 { -1.0 } else { 1.0 };
            let p = into_root.transform_point3(center + half * Vec3::new(side(1), side(2), side(4)));
            (low, high) = (low.min(p), high.max(p));
        }
    }
    if !(low.cmple(high).all() && low.is_finite() && high.is_finite()) {
        return None;
    }
    let half = (high - low) * 0.5;
    let axes = [Vec3::X * half.x, Vec3::Y * half.y, Vec3::Z * half.z].map(|a| game(root.transform_vector3(a)));
    let frame = Mat3::from_cols(axes[0].try_normalize()?, axes[1].try_normalize()?, axes[2].try_normalize()?);
    Some(nvf_play::codemod_ride::CameraBlock {
        center: game(root.transform_point3((low + high) * 0.5)),
        rot: Quat::from_mat3(&frame),
        half: Vec3::new(axes[0].length(), axes[1].length(), axes[2].length()),
    })
}

// [design] Only a car or a truck has a cabin to go over. A tank or an armoured carrier is far heavier, and the box
// round its meshes takes in its gun: a body under the barrel would be lifted over it.
const CABIN_MASS_MOST: f32 = 8000.0;

/// The cabin of a car standing on its wheels, from the box round its drawn meshes: its upper half, over the middle of
/// its length. None for a car on its side or its back.
fn cabin(car: &nvf_play::codemod_ride::CameraBlock) -> Option<fnv_phys::RoofBox> {
    let axes = [Vec3::X, Vec3::Y, Vec3::Z].map(|a| car.rot * a);
    // The car's own up is its model's y (glTF), which a model's facing only turns about. Taking whichever axis stood
    // most upright, a car on its side or its nose still had a roof.
    let up = 1;
    if axes[up].z < 0.7 {
        return None;
    }
    let (mut width, mut length) = (0, 2);
    if car.half[width] > car.half[length] {
        std::mem::swap(&mut width, &mut length);
    }
    let half_up = car.half[up] * 0.5;
    Some(fnv_phys::RoofBox {
        center: (car.center + axes[up] * half_up).to_array(),
        yaw: axes[width].y.atan2(axes[width].x),
        half: [car.half[width], car.half[length] * 0.45, half_up],
    })
}

/// While the player lies knocked down outside a car, tells the physics where the cars' cabins are, so that a rider
/// thrown at one goes over its roof. The car they are thrown out of is not one until they are well away from it: with
/// their legs still in its cabin, it lifted a diving driver to its roof.
pub fn ragdoll_over_cars(
    knock: Option<Res<crate::player_knockdown::PlayerKnockdown>>,
    bridge: Option<Res<Phase2dBridge>>,
    state: Res<CodemodVehiclesRenderState>,
    (children, meshes, globals): (Query<&Children>, Query<(&GlobalTransform, &Aabb)>, Query<&GlobalTransform>),
    phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut told: Local<bool>,
) {
    let leaving = knock.as_ref().and_then(|k| k.leaving_car());
    let thrown = knock.is_some_and(|k| k.ragdolled()) && bridge.is_none_or(|b| b.player_seat_info().is_none());
    let Some(mut phys) = phys.filter(|_| thrown || *told) else { return };
    let roofs = if thrown {
        state
            .vehicles
            .values()
            .filter(|rv| Some(rv.root) != leaving)
            .filter(|rv| phys.world.vehicle_mass(rv.phys_id).is_none_or(|kg| kg < CABIN_MASS_MOST))
            .filter_map(|rv| camera_block(rv.root, &children, &meshes, &globals))
            .filter_map(|block| cabin(&block))
            .collect()
    } else {
        Vec::new()
    };
    *told = thrown;
    phys.world.set_ragdoll_roofs(fnv_sim::FormId::PLAYER_REF.0, roofs);
}

/// Undo the asset's forward-axis correction, then convert Bevy axes back to game axes.
pub(crate) fn chassis_frame(root: Quat, model: Quat) -> Quat {
    let y_to_z = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    (y_to_z * root * model.conjugate() * y_to_z.conjugate()).normalize()
}

fn chassis_transform(pos: [f32; 3], rot: [f32; 4], model_rot: Quat, model_scale: f32) -> Transform {
    Transform {
        translation: nvf_play::space::to_bevy(pos),
        rotation: (view_rotation(rot) * model_rot).normalize(),
        scale: Vec3::splat(model_scale),
    }
}

fn apply_part_override(
    base: Transform,
    ov: PartTransform,
    model_rot: Quat,
    model_scale: f32,
) -> Transform {
    let inv_rot = model_rot.conjugate();
    let inv_scale = if model_scale > 1e-4 { 1.0 / model_scale } else { 1.0 };
    let delta_pos = (inv_rot * nvf_play::space::to_bevy(ov.local_pos)) * inv_scale;
    let delta_rot = (inv_rot * view_rotation(ov.local_rot) * model_rot).normalize();
    let scale = Vec3::new(
        base.scale.x * ov.local_scale[0],
        base.scale.y * ov.local_scale[1],
        base.scale.z * ov.local_scale[2],
    );
    Transform {
        translation: base.translation + delta_pos,
        rotation: (base.rotation * delta_rot).normalize(),
        scale,
    }
}

pub(crate) struct RenderedVehicleRef<'a> {
    pub root: Entity,
    pub parts: &'a BTreeMap<String, (Entity, Transform)>,
    pub model_rot: Quat,
    pub model_scale: f32,
    /// How the driver's hands hold it, in the vehicle's own axes.
    pub hands: [GripHold; 2],
}

impl CodemodVehiclesRenderState {
    pub(crate) fn get_rendered(&self, token: HandleToken) -> Option<RenderedVehicleRef<'_>> {
        let rv = self.vehicles.get(&token)?;
        Some(RenderedVehicleRef {
            root: rv.root,
            parts: &rv.parts,
            model_rot: rv.model_rot,
            model_scale: rv.model_scale,
            hands: rv.hands,
        })
    }

    /// Build a seated `RidePose` when the player occupies a Phase 2D vehicle that provides
    /// seat/grip/foot markers (`seat_driver`, `grip_l`/`grip_r`, [`seat_feet`]), reusing
    /// the bike's seated IK pose pipeline cleanly.
    pub fn player_ride_pose(
        &self,
        bridge: &Phase2dBridge,
        place: &dyn Fn(Entity) -> Option<(Quat, Vec3)>,
    ) -> Option<nvf_play::codemod_ride::RidePose> {
        let (token, seat_idx) = bridge.player_seat_info()?;
        let rv = self.vehicles.get(&token)?;
        let (root_rot, root_pos) = place(rv.root)?;
        let origin = Vec3::from_array(nvf_play::space::to_game(root_pos));
        let bike_frame = chassis_frame(root_rot, rv.model_rot);
        let seat = seat_marker_name(seat_idx)
            .and_then(|name| rv.parts.get(name))
            .and_then(|&(entity, _)| place(entity));
        let rider = if let Some((_, marker)) = seat {
            Vec3::from_array(nvf_play::space::to_game(marker))
        } else {
            let snap = bridge.vehicles_snapshot().into_iter().find(|s| s.token == token)?;
            origin + bike_frame * Vec3::from_array(snap.seats.get(seat_idx)?.local_pos)
        };
        let up = bike_frame * Vec3::Z;
        // The place above is the car's; the body itself may face another way.
        let car_frame = bike_frame;
        let bike_frame = seat_facing_name(seat_idx)
            .and_then(|name| rv.parts.get(name))
            .and_then(|&(entity, _)| place(entity))
            .map_or(bike_frame, |(turned, _)| chassis_frame(turned, rv.model_rot));
        let fwd = bike_frame * Vec3::Y;
        let heading = fwd.x.atan2(fwd.y).rem_euclid(std::f32::consts::TAU);
        let marker_game = |name: &str| -> Option<Vec3> {
            let &(e, _) = rv.parts.get(name)?;
            Some(Vec3::from_array(nvf_play::space::to_game(place(e)?.1)))
        };
        let grips = if seat_idx == 0 {
            [marker_game("grip_l"), marker_game("grip_r")]
        } else {
            [None, None]
        };
        let pegs = seat_feet(seat_idx, marker_game);
        Some(nvf_play::codemod_ride::RidePose {
            car: true,
            bike_origin: origin,
            rider,
            heading,
            lean: 0.0,
            bike_frame,
            eye: rider + up * 49.0,
            grips,
            hands: hands_from_seat(rv.hands, car_frame, bike_frame),
            pegs,
            ..Default::default()
        })
    }
}

impl CodemodVehiclesRenderState {
    /// How fast the car the player sits in is drawn moving, in Bevy units a second.
    pub(crate) fn seat_velocity(&self, bridge: &Phase2dBridge) -> Option<Vec3> {
        let (token, _) = bridge.player_seat_info()?;
        Some(self.vehicles.get(&token)?.velocity)
    }
}

// Only refine contacts that already stopped on the body. Never fill an open window.
fn vehicle_glass(cache: &CodemodAssetCache, meshes: &Assets<Mesh>, owner: &str, asset: &str,
                 rotation: Quat, scale: f32) -> Vec<[Vec3; 3]> {
    let key = AssetCacheKey {
        mod_id: owner.to_owned(), asset_path: asset.to_owned(), legacy_profile: cache.limits.legacy_gltf_import,
    };
    let Some(entry) = cache.entries.get(&key) else { return Vec::new() };
    let mut stack: Vec<_> = entry.roots.iter().collect();
    let mut glass = Vec::new();
    while let Some(node) = stack.pop() {
        stack.extend(&node.children);
        for prim in &node.primitives {
            let Some(name) = &prim.material_name else { continue };
            if !name.eq_ignore_ascii_case("window_glass") && !crate::codemod_gltf::is_dynamic_lens_material(Some(name)) {
                continue;
            }
            let Some(mesh) = meshes.get(&prim.mesh) else { continue };
            let Some(at) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|a| a.as_float3()) else { continue };
            for tri in crate::surface_draw::rest::triangles(mesh, at.len()) {
                if glass.len() == 4096 { return glass; }
                glass.push(tri.map(|i| {
                    let p = rotation * prim.rest.transform_point3(Vec3::from_array(at[i])) * scale;
                    Vec3::from_array(nvf_play::space::to_game(p))
                }));
            }
        }
    }
    glass
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn drive_vehicles(
    time: Res<Time>,
    (bridge2d, bridge2a, p4b): (
        Option<Res<Phase2dBridge>>,
        Option<Res<Phase2aBridge>>,
        Option<Res<nvf_play::codemod_p4b::Phase4bBridge>>,
    ),
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut state: ResMut<CodemodVehiclesRenderState>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (mut pbr_materials, mut asset_cache, mut inverse_bindposes): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    mut transforms: Query<&mut Transform>,
    (hooks, frame, ride, player, loading): (Option<Res<nvf_play::codemod_p2b::Phase2bEventQueue>>, Option<Res<bevy::diagnostic::FrameCount>>, Option<Res<nvf_play::codemod_ride::RideToggle>>, Option<Res<Player>>, Option<Res<nvf_play::loading::Loading>>),
) {
    let Some(bridge2d) = bridge2d else { return };
    let dt = time.delta_secs();
    let mut snapshot = bridge2d.render_snapshot();
    // What a mod writes to a part once a movement tick is drawn between the ticks, at the
    // time the chassis under it is drawn at.
    if let Some(phys) = phys.as_deref() {
        let now = phys.world.steps();
        let tick = hooks.as_deref().map_or(now, |h| h.write_tick(now));
        let (clock, (smooth, traced)) = (phys.draw_clock(), nvf_play::tick_interp::part_flags());
        let frame = frame.as_deref().map_or(0, |f| f.0);
        bridge2d.draw_parts(&mut snapshot, tick, clock, smooth, &mut |token, part, written, drawn| {
            if traced {
                info!("part-trace frame={frame} time={:.4} token={} part={part} w_pos={:.3?} w_rot={:.5?} d_pos={:.3?} d_rot={:.5?}",
                    clock.render_time(), token.get(), written.local_pos, written.local_rot, drawn.local_pos, drawn.local_rot);
            }
        });
    }
    let active_tokens: BTreeSet<HandleToken> = snapshot.iter().map(|v| v.token).collect();

    // 1. Despawn retired or unloaded vehicles cleanly.
    let stale: Vec<HandleToken> = state
        .vehicles
        .keys()
        .copied()
        .filter(|t| !active_tokens.contains(t))
        .collect();
    for tok in stale {
        if let Some(rv) = state.vehicles.remove(&tok) {
            commands.entity(rv.root).try_despawn();
            if let Some(phys) = phys.as_deref_mut() {
                phys.world.remove_ref(rv.ref_id);
            }
        }
        if let Some(p4b) = p4b.as_deref() {
            p4b.unbind_vehicle_ref(tok);
        }
    }

    // The models the world's cars are made of stay in the cache: thrown out while in use, the next of its
    // kind read the file again.
    if let Some(cache) = asset_cache.as_deref_mut() {
        let legacy_profile = cache.limits.legacy_gltf_import;
        cache.hold_drawn("cars", snapshot.iter().map(|v| AssetCacheKey { mod_id: v.mod_id.clone(), asset_path: v.asset.clone(), legacy_profile }).collect());
    }

    if state.models.ready() {
        if let (Some(cache), Some(pbr), Some(bindposes)) =
            (asset_cache.as_deref_mut(), pbr_materials.as_deref_mut(), inverse_bindposes.as_deref_mut())
        {
            state.models.keep(cache, &mut meshes, &mut materials, pbr, &mut images, bindposes);
        }
    }
    let state = &mut *state;
    let seat = bridge2d.player_seat_info().map(|(token, _)| token);
    let feet = player.as_deref().map(|p| p.feet);
    let on_screen = feet.is_some() && !loading.as_deref().is_some_and(nvf_play::loading::Loading::active);
    let mut placed_late = false;
    // The nearest first: models are read one at a time.
    if let Some(p) = feet {
        let off = |pos: [f32; 3]| (p[0] - pos[0]).hypot(p[1] - pos[1]);
        snapshot.sort_by(|a, b| off(a.pos).total_cmp(&off(b.pos)));
    }

    // 2. Spawn new vehicles and sync chassis + articulated part transforms.
    for item in snapshot {
        let initial_tf = chassis_transform(item.pos, item.rot, Quat::IDENTITY, 1.0);
        let mut needs_spawn = match state.vehicles.get(&item.token) {
            Some(existing) => existing.asset != item.asset,
            None => true,
        };
        // A new model waits until it has been read (an old one stays), and one vehicle a frame is placed.
        let late = may_come_late(on_screen, seat == Some(item.token));
        // A queued model can only be consumed when keep has both asset stores.
        let can_prepare = late && pbr_materials.is_some() && inverse_bindposes.is_some();
        if needs_spawn && late {
            needs_spawn = !placed_late && !state.models.waits(asset_cache.as_deref(), bridge2a.as_deref(), &item.mod_id, &item.asset, can_prepare);
            placed_late |= needs_spawn;
        }
        if needs_spawn {
            if let Some(old) = state.vehicles.remove(&item.token) {
                commands.entity(old.root).try_despawn();
                if let Some(phys) = phys.as_deref_mut() {
                    phys.world.remove_ref(old.ref_id);
                }
                if let Some(p4b) = p4b.as_deref() {
                    p4b.unbind_vehicle_ref(item.token);
                }
            }
            let lower = item.asset.to_ascii_lowercase();
            let (root, parts) = if (lower.ends_with(".glb") || lower.ends_with(".gltf"))
                && bridge2a.is_some()
            {
                let b2a = bridge2a.as_deref().unwrap();
                match crate::codemod_gltf::load_and_spawn_gltf(
                    &mut commands,
                    b2a,
                    &item.mod_id,
                    &item.asset,
                    None,
                    initial_tf,
                    Visibility::Visible,
                    asset_cache.as_deref_mut(),
                    &mut meshes,
                    &mut materials,
                    pbr_materials.as_deref_mut(),
                    &mut images,
                    inverse_bindposes.as_deref_mut(),
                ) {
                    Ok(spawned) => spawned,
                    Err(e) => {
                        warn!(
                            "codemod[vehicles]: failed to load glTF {} for mod {}: {e}",
                            item.asset, item.mod_id
                        );
                        info!(
                            "mod car: spawned {} pos=({:.0},{:.0},{:.0}) mesh=missing err={e}",
                            item.vehicle_key,
                            item.pos[0],
                            item.pos[1],
                            item.pos[2],
                        );
                        bridge2d.report_load_failed(item.token);
                        continue;
                    }
                }
            } else {
                let mesh_h = meshes.add(
                    crate::codemod_vfx::procedural_mesh(&item.asset)
                        .unwrap_or_else(|| Mesh::from(Cuboid::new(96.0, 48.0, 180.0))),
                );
                let mat_h = materials.add(StandardMaterial {
                    base_color: Color::srgb(0.65, 0.35, 0.18),
                    perceptual_roughness: 0.7,
                    ..default()
                });
                let e = commands
                    .spawn((Mesh3d(mesh_h), MeshMaterial3d(mat_h), initial_tf, Visibility::Visible))
                    .id();
                (e, BTreeMap::new())
            };
            commands.entity(root).insert(crate::shadow_rate::ShadowMotion::default());
            let (model_rot, model_scale) = model_convention(&parts, &item.model);
            bridge2d.set_vehicle_glass(item.token, asset_cache.as_deref().map_or_else(Vec::new, |cache| {
                vehicle_glass(cache, &meshes, &item.mod_id, &item.asset, model_rot, model_scale)
            }));
            crate::vehicle_passengers::motion::install(&mut commands, root, &parts);
            commands.entity(root).insert((crate::vehicle_paint::AwaitingPaint::default(), crate::vehicle_paint::VehicleOwnerMod(item.mod_id.clone())));
            if model_rot != Quat::IDENTITY || (model_scale - 1.0).abs() > 1e-3 {
                let adjusted_tf = chassis_transform(item.pos, item.rot, model_rot, model_scale);
                commands.entity(root).insert(adjusted_tf);
            }
            info!(
                "mod car: spawned {} pos=({:.0},{:.0},{:.0}) mesh=ok scale={:.1} parts={}",
                item.vehicle_key,
                item.pos[0],
                item.pos[1],
                item.pos[2],
                model_scale,
                parts.len(),
            );
            let ref_id = VEHICLE_VATS_REF_BASE.wrapping_add(state.next_ref_seq);
            state.next_ref_seq = state.next_ref_seq.wrapping_add(1);
            if let Some(phys) = phys.as_deref_mut() {
                let (verts, indices) = vehicle_collider_box(item.pos, game_rotation(item.rot));
                // Query-only and skipped by the car's own rays: otherwise the box lifts the car
                // (its wheels stand on it, and it is re-placed under the car as it rises).
                phys.world.add_query_trimesh(ref_id, &verts, &indices);
                phys.world.set_vehicle_own_refs(item.phys_id, [ref_id]);
                phys.world.update_queries();
            }
            if let Some(p4b) = p4b.as_deref() {
                p4b.bind_vehicle_ref(item.token, ref_id);
                p4b.bind_vehicle_body(item.phys_id, ref_id);
                p4b.update_bound_object_pose(ref_id, item.pos);
            }
            state.vehicles.insert(
                item.token,
                RenderedVehicle {
                    props: BTreeMap::new(),
                    root,
                    asset: item.asset,
                    parts,
                    model_rot,
                    model_scale,
                    bobble: None,
                    ref_id,
                    phys_id: item.phys_id,
                    velocity: Vec3::ZERO,
                    last_collider_pos: item.pos,
                    last_collider_rot: game_rotation(item.rot),
                    track_speeds: None,
                    hold: None,
                    hands: Default::default(),
                },
            );
        }

        if let Some(rv) = state.vehicles.get_mut(&item.token) {
            let tf = chassis_transform(item.pos, item.rot, rv.model_rot, rv.model_scale);
            rv.track_speeds = item.track_speeds;
            rv.hold = item.grips;
            if let Some(p4b) = p4b.as_deref() {
                p4b.bind_vehicle_net(rv.ref_id, item.net);
                p4b.update_bound_object_pose(rv.ref_id, item.pos);
            }
            let dx = item.pos[0] - rv.last_collider_pos[0];
            let dy = item.pos[1] - rv.last_collider_pos[1];
            let dz = item.pos[2] - rv.last_collider_pos[2];
            // Two degrees move the box's far corners by about as much as the four units.
            let rot = game_rotation(item.rot);
            if dx * dx + dy * dy + dz * dz > 16.0 || rot.angle_between(rv.last_collider_rot) > 0.035 {
                if let Some(phys) = phys.as_deref_mut() {
                    phys.world.remove_ref(rv.ref_id);
                    let (verts, indices) = vehicle_collider_box(item.pos, rot);
                    phys.world.add_query_trimesh(rv.ref_id, &verts, &indices);
                    phys.world.set_vehicle_own_refs(item.phys_id, [rv.ref_id]);
                    phys.world.update_queries();
                }
                rv.last_collider_pos = item.pos;
                rv.last_collider_rot = rot;
            }
            if let Ok(mut root_tf) = transforms.get_mut(rv.root) {
                // A car put somewhere else is not driving there.
                let moved = tf.translation - root_tf.translation;
                rv.velocity = if dt > 0.0 && moved.length() < 500.0 { moved / dt } else { Vec3::ZERO };
                *root_tf = tf;
            }
            for (part_name, (entity, base_tf)) in &rv.parts {
                if let Some(ov) = item.part_transforms.get(part_name) {
                    if let Ok(mut part_tf) = transforms.get_mut(*entity) {
                        *part_tf = apply_part_override(*base_tf, *ov, rv.model_rot, rv.model_scale);
                    }
                }
            }

            rv.props.retain(|token, rendered| {
                if item.props.contains_key(token) {
                    return true;
                }
                if let Some(prop) = rendered {
                    commands.entity(prop.root).try_despawn();
                }
                false
            });
            if let Some(bridge) = bridge2a.as_deref() {
                for (&token, prop) in item.props.iter() {
                    if !rv.props.contains_key(&token)
                        && state.models.waits(asset_cache.as_deref(), Some(bridge), &item.mod_id, &prop.asset, can_prepare)
                    {
                        continue;
                    }
                    // Both assets use glTF coordinates. ChildOf inherits model correction,
                    // animated node transforms and despawn through Bevy's hierarchy.
                    let local = Transform {
                        translation: Vec3::from_array(prop.local.translation),
                        rotation: Quat::from_array(prop.local.rotation),
                        scale: Vec3::from_array(prop.local.scale),
                    };
                    let visibility = if prop.visible { Visibility::Inherited } else { Visibility::Hidden };
                    let rendered = rv.props.entry(token).or_insert_with(|| {
                        let parent = match &prop.part {
                            None => rv.root,
                            Some(name) => match rv.parts.get(name) {
                                Some(&(entity, _)) => entity,
                                None => {
                                    warn!("vehicle prop {}: missing node {name}", prop.asset);
                                    return None;
                                }
                            },
                        };
                        let (root, _) = crate::codemod_gltf::load_and_spawn_gltf(
                            &mut commands, bridge, &item.mod_id, &prop.asset, prop.tint,
                            local, visibility, asset_cache.as_deref_mut(), &mut meshes,
                            &mut materials, pbr_materials.as_deref_mut(), &mut images,
                            inverse_bindposes.as_deref_mut(),
                        ).map_err(|err| warn!("vehicle prop {}: {err}", prop.asset)).ok()?;
                        commands.entity(root).insert(ChildOf(parent));
                        Some(RenderedProp { root, local, visibility })
                    });
                    if let Some(rendered) = rendered {
                        if rendered.local != local || rendered.visibility != visibility {
                            commands.entity(rendered.root).insert((local, visibility));
                            rendered.local = local;
                            rendered.visibility = visibility;
                        }
                    }
                }
            }

            // Sync optional dashboard bobblehead attachment and damped spring head physics.
            match (item.bobble_asset.as_deref(), item.bobble_marker.as_deref()) {
                (Some(b_asset), Some(b_marker)) => {
                    let needs_bobble = match rv.bobble.as_ref() {
                        Some(existing) => existing.asset != b_asset || existing.marker != b_marker,
                        None => true,
                    };
                    if needs_bobble && !state.models.waits(asset_cache.as_deref(), bridge2a.as_deref(), &item.mod_id, b_asset, can_prepare) {
                        if let Some(old) = rv.bobble.take() {
                            commands.entity(old.root).try_despawn();
                        }
                        if let (Some(&(marker_entity, _)), Some(b2a)) =
                            (rv.parts.get(b_marker), bridge2a.as_deref())
                        {
                            // Rotate 180 deg around Y so the bobblehead faces back toward the driver.
                            let mount_tf = Transform::from_rotation(Quat::from_rotation_y(
                                std::f32::consts::PI,
                            ));
                            match crate::codemod_gltf::load_and_spawn_gltf(
                                &mut commands,
                                b2a,
                                &item.mod_id,
                                b_asset,
                                None,
                                mount_tf,
                                Visibility::Visible,
                                asset_cache.as_deref_mut(),
                                &mut meshes,
                                &mut materials,
                                pbr_materials.as_deref_mut(),
                                &mut images,
                                inverse_bindposes.as_deref_mut(),
                            ) {
                                Ok((b_root, b_parts)) => {
                                    commands.entity(b_root).insert(ChildOf(marker_entity));
                                    let head = b_parts.get("bobble_head").copied();
                                    rv.bobble = Some(LiveBobblehead {
                                        root: b_root,
                                        asset: b_asset.to_owned(),
                                        marker: b_marker.to_owned(),
                                        head,
                                        spring: BobbleSpring::default(),
                                        prev_vel_mps: Vec3::from_array(item.linear_vel) / UNITS_PER_M,
                                        has_prev_vel: true,
                                    });
                                }
                                Err(e) => {
                                    warn!(
                                        "codemod[vehicles]: failed to load bobblehead {} for {}: {e}",
                                        b_asset, item.vehicle_key
                                    );
                                }
                            }
                        }
                    }
                    if let Some(bobble) = rv.bobble.as_mut() {
                        let vel_mps = Vec3::from_array(item.linear_vel) / UNITS_PER_M;
                        let local_accel = if bobble.has_prev_vel && dt > 1e-4 {
                            let world_accel = (vel_mps - bobble.prev_vel_mps) / dt;
                            let raw_q = Quat::from_xyzw(
                                item.rot[0],
                                item.rot[1],
                                item.rot[2],
                                item.rot[3],
                            );
                            let game_q = if raw_q.length_squared() > 1e-8 {
                                raw_q.normalize()
                            } else {
                                Quat::IDENTITY
                            };
                            let la = game_q.conjugate() * world_accel;
                            [la.x, la.y, la.z]
                        } else {
                            [0.0, 0.0, 0.0]
                        };
                        bobble.prev_vel_mps = vel_mps;
                        bobble.has_prev_vel = true;
                        let pose = bobble.spring.step(local_accel, dt);
                        if let Some((head_entity, base_tf)) = bobble.head {
                            if let Ok(mut htf) = transforms.get_mut(head_entity) {
                                htf.translation =
                                    base_tf.translation + Vec3::new(0.0, pose.bounce_m, 0.0);
                                let q_tilt = Quat::from_rotation_z(pose.pitch_rad)
                                    * Quat::from_rotation_x(pose.roll_rad);
                                htf.rotation = (base_tf.rotation * q_tilt).normalize();
                                htf.scale = base_tf.scale;
                            }
                        }
                    }
                }
                _ => {
                    if let Some(old) = rv.bobble.take() {
                        commands.entity(old.root).try_despawn();
                    }
                }
            }
        }
    }
    if let Some(phys) = phys.as_deref_mut() {
        let seat = bridge2d.player_seat_info().and_then(|(token, _)| state.vehicles.get(&token));
        // Behind another's bike the player's shots pass the bike and its driver.
        let bike = ride.as_deref().and_then(|r| r.pillion_company()).filter(|_| seat.is_none());
        phys.seat_car = seat.map(|v| [v.phys_id, v.ref_id]).or_else(|| bike.and_then(|(chassis, _)| chassis.map(|id| [id, id])));
        phys.seat_mates = match bike {
            Some((_, driver)) => driver.into_iter().collect(),
            None => bridge2d.player_seat_company().map(|(_, others)| others).unwrap_or_default(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
        InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
    };
    use nvf_play::codemod_p2a::fnv_codemod::owned_handles::{HandleKind, OwnedResource};
    use nvf_play::codemod_p2a::fnv_codemod::phase2d::{
        DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleSpec,
    };
    use nvf_play::codemod_p2a::fnv_codemod::phase4b::{
        Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget,
    };
    use nvf_play::codemod_p2a::fnv_codemod::ScopeEvent;

    #[test]
    fn a_model_read_finishing_after_eviction_cannot_seed_image_reuse() {
        let mut cache = CodemodAssetCache::default();
        let key = AssetCacheKey {
            mod_id: "owner".into(), asset_path: "assets/car.glb".into(), legacy_profile: false,
        };
        let mut reads = ModelReads::default();
        let mut images = Assets::<Image>::default();
        for stale in [true, false] {
            let (release, wait) = std::sync::mpsc::channel();
            let job = std::thread::spawn(move || {
                let glb = crate::codemod_gltf::tests::textured_glb(false);
                let parsed = crate::codemod_gltf::parse_gltf_bytes(
                    &glb, true, "assets", None, &|_, _| Err("none".into()),
                );
                wait.recv().unwrap();
                parsed
            });
            reads.reading = Some(Reading {
                reloads: cache.reloads_of(&key.mod_id), key: key.clone(), job,
            });
            if stale {
                cache.evict_mod(&key.mod_id);
            }
            release.send(()).unwrap();
            let start = std::time::Instant::now();
            while !reads.ready() {
                assert!(start.elapsed() < std::time::Duration::from_secs(10), "reader stalled");
                std::thread::yield_now();
            }
            reads.keep(
                &mut cache, &mut Assets::default(), &mut Assets::default(),
                &mut Assets::default(), &mut images, &mut Assets::default(),
            );
            assert!(reads.failed.is_empty());
            if stale {
                assert!(cache.entries.is_empty());
                assert_eq!(cache.total_resident_bytes, 0);
                assert!(images.is_empty());
            } else {
                assert_eq!(cache.entries[&key].image_digests.len(), 1);
                assert_eq!(images.len(), 1);
            }
        }
    }

    #[test]
    fn detect_model_convention_scales_metre_blender_exports_and_preserves_legacy_units() {
        // Metre-scale +X-forward Blender export (matching truck.glb wheel hubs).
        let mut blender_parts = BTreeMap::new();
        blender_parts.insert(
            "wheel_fl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(1.78, 0.41, -0.94)),
        );
        blender_parts.insert(
            "wheel_rl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(-1.29, 0.41, -0.94)),
        );
        let (rot, scale) = detect_model_convention(&blender_parts);
        assert!((scale - 70.0).abs() < 1e-4, "expected 70.0 scale, got {scale}");
        let fwd = rot * Vec3::X;
        assert!(
            (fwd - Vec3::NEG_Z).length() < 1e-4,
            "expected +X glTF forward to map to Bevy -Z (engine +Y), got {fwd:?}"
        );

        // Legacy game-unit -Z-forward export (wheelbase ~180 units).
        let mut legacy_parts = BTreeMap::new();
        legacy_parts.insert(
            "wheel_fl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(-50.0, 20.0, -90.0)),
        );
        legacy_parts.insert(
            "wheel_rl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(-50.0, 20.0, 90.0)),
        );
        let (rot_legacy, scale_legacy) = detect_model_convention(&legacy_parts);
        assert_eq!(rot_legacy, Quat::IDENTITY);
        assert!((scale_legacy - 1.0).abs() < 1e-4);
    }

    #[test]
    fn mod_model_transform_needs_no_wheel_nodes_and_unset_fields_keep_the_guess() {
        let none = BTreeMap::new();
        assert_eq!(model_convention(&none, &ModelTransform::default()), (Quat::IDENTITY, 1.0));
        for (forward, axis) in [
            (ModelForward::PosX, Vec3::X),
            (ModelForward::NegX, Vec3::NEG_X),
            (ModelForward::PosZ, Vec3::Z),
            (ModelForward::NegZ, Vec3::NEG_Z),
        ] {
            let set = ModelTransform { scale: Some(70.0), forward: Some(forward) };
            let (rot, scale) = model_convention(&none, &set);
            assert_eq!(scale, 70.0);
            assert!((rot * axis - Vec3::NEG_Z).length() < 1e-5, "{forward:?}");
        }
        // Metre +X wheel nodes: a scale alone keeps the detected facing, and vice versa.
        let mut wheels = BTreeMap::new();
        wheels.insert("wheel_fl".to_owned(), (Entity::PLACEHOLDER, Transform::from_xyz(1.78, 0.41, -0.94)));
        wheels.insert("wheel_rl".to_owned(), (Entity::PLACEHOLDER, Transform::from_xyz(-1.29, 0.41, -0.94)));
        let detected = detect_model_convention(&wheels);
        assert_eq!(model_convention(&wheels, &ModelTransform::default()), detected);
        let scaled = model_convention(&wheels, &ModelTransform { scale: Some(35.0), forward: None });
        assert_eq!(scaled, (detected.0, 35.0));
        let facing = ModelTransform { scale: None, forward: Some(ModelForward::NegZ) };
        assert_eq!(model_convention(&wheels, &facing), (Quat::IDENTITY, 70.0));
    }

    #[test]
    fn seat_frame_follows_drawn_chassis_for_every_model_forward_axis() {
        let frame = Quat::from_rotation_z(1.2) * Quat::from_rotation_x(-0.3);
        for turns in [0.0, 1.0, -1.0, 2.0] {
            let model = Quat::from_rotation_y(turns * std::f32::consts::FRAC_PI_2);
            let drawn = chassis_transform([0.0; 3], frame.to_array(), model, 70.0);
            let seat = chassis_frame(drawn.rotation, model);
            assert!((seat * Vec3::Y).distance(frame * Vec3::Y) < 1e-5);
            assert!((seat * Vec3::Z).distance(frame * Vec3::Z) < 1e-5);
        }
    }

    #[test]
    fn a_palm_turns_with_its_grip_as_far_as_a_wrist_goes_and_never_jumps() {
        let turned = |deg: f32| wrist_turn(Quat::from_rotation_y(deg.to_radians()));
        let seen = |deg: f32| {
            let (axis, angle) = turned(deg).to_axis_angle();
            angle.to_degrees() * axis.y
        };
        assert!((seen(40.0) - 40.0).abs() < 0.01 && (seen(-40.0) + 40.0).abs() < 0.01);
        assert!((seen(112.0) - 112.0).abs() < 0.01 && (seen(130.0) - 112.0).abs() < 0.01);
        // Once round and on, a degree at a time.
        for deg in 0..720 {
            let step = turned(deg as f32).angle_between(turned(deg as f32 + 1.0)).to_degrees();
            assert!(step < 2.6, "{step} at {deg}");
        }
    }

    #[test]
    fn a_grip_under_the_wheel_turns_the_palm_only_where_its_mod_asks() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        world.init_resource::<Time>();
        let model_rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        // The car faces some way of its own; the wheel leans back in it and has turned.
        let yaw = Quat::from_rotation_y(0.8);
        let column = Transform::from_xyz(0.5, 1.0, -0.4).with_rotation(Quat::from_rotation_z(0.4));
        let grip = Transform::from_xyz(0.0, 0.0, 0.18).with_rotation(Quat::from_rotation_y(1.1));
        let angle = 40.0_f32.to_radians();
        let root = world.spawn(Transform::from_rotation(yaw * model_rot)).id();
        let wheel = world.spawn((column.with_rotation(column.rotation * Quat::from_rotation_x(angle)), ChildOf(root))).id();
        let marker = world.spawn((grip, ChildOf(wheel))).id();
        let token = HandleToken::new(1).unwrap();
        let mut state = CodemodVehiclesRenderState::default();
        state.vehicles.insert(token, RenderedVehicle {
            props: BTreeMap::new(), root, asset: String::new(),
            parts: BTreeMap::from([("wheel".to_owned(), (wheel, column)), ("grip_l".to_owned(), (marker, grip))]),
            model_rot, model_scale: 1.0, bobble: None, ref_id: 0, phys_id: 0, velocity: Vec3::ZERO,
            last_collider_pos: [0.0; 3], last_collider_rot: Quat::IDENTITY, track_speeds: None, hold: None, hands: Default::default(),
        });
        world.insert_resource(state);
        let hands = |world: &World| world.resource::<CodemodVehiclesRenderState>().vehicles[&token].hands;
        world.run_system_once(turn_grips).unwrap();
        assert_eq!(hands(&world), <[GripHold; 2]>::default(), "nobody asked");

        let ask = |world: &mut World, hold| {
            world.resource_mut::<CodemodVehiclesRenderState>().vehicles.get_mut(&token).unwrap().hold = hold;
        };
        ask(&mut world, Some(AskedHold { turn: true, open: [0.0, 1.0] }));
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(HAND_OPENS * 0.5));
        world.run_system_once(turn_grips).unwrap();
        let [left, right] = hands(&world);
        let axis = Vec3::from_array(nvf_play::space::to_game(model_rot * (column.rotation * Vec3::X)));
        assert!(left.turn.angle_between(Quat::from_axis_angle(axis, angle)) < 1e-3, "{:?}", left.turn);
        assert!(left.open == 0.0 && (right.open - 0.5).abs() < 1e-3, "{left:?} {right:?}");
        assert_eq!(right.turn, Quat::IDENTITY, "no such node");
        world.run_system_once(turn_grips).unwrap();
        assert_eq!(hands(&world)[1].open, 1.0);
        // The mod lets go of them.
        ask(&mut world, None);
        for _ in 0..3 {
            world.run_system_once(turn_grips).unwrap();
        }
        assert_eq!(hands(&world), <[GripHold; 2]>::default());
    }

    #[test]
    fn every_seat_takes_its_own_foot_nodes() {
        let model = |name: &str| ["pedal_l", "foot_l_0", "foot_r_0", "foot_l_1"].iter().position(|&n| n == name).map(|i| Vec3::splat(i as f32));
        // The driver's pedal comes first, the seat's own node where there is none.
        assert_eq!(seat_feet(0, model), [Some(Vec3::splat(0.0)), Some(Vec3::splat(2.0))]);
        // A passenger never takes the driver's pedals; a foot without a node is left to the pose.
        assert_eq!(seat_feet(1, model), [Some(Vec3::splat(3.0)), None]);
        assert_eq!(seat_feet(2, model), [None, None]);
    }

    #[test]
    fn a_facing_node_turns_the_seat_frame_about_the_cars_own_up() {
        let frame = Quat::from_rotation_z(1.2) * Quat::from_rotation_x(-0.3);
        for turns in [0.0, 1.0, -1.0, 2.0] {
            let model = Quat::from_rotation_y(turns * std::f32::consts::FRAC_PI_2);
            let drawn = chassis_transform([0.0; 3], frame.to_array(), model, 70.0).rotation;
            // An unturned node changes nothing.
            assert!(chassis_frame(drawn * Quat::IDENTITY, model).angle_between(frame) < 1e-3);
            // A quarter turn to the left faces the car's own left, whichever way its model points.
            let left = chassis_frame(drawn * Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), model);
            assert!((left * Vec3::Y).distance(frame * Vec3::NEG_X) < 1e-4);
            assert!((left * Vec3::Z).distance(frame * Vec3::Z) < 1e-4);
        }
    }

    #[test]
    fn the_target_box_turns_and_tilts_with_its_vehicle() {
        use std::f32::consts::FRAC_PI_2;
        // How far a turned box reaches from its centre along each game axis.
        let reach = |rot: Quat| {
            let (verts, _) = vehicle_collider_box([1000.0, 2000.0, 300.0], rot);
            verts.iter().fold(Vec3::ZERO, |far, v| far.max((Vec3::from_array(*v) - Vec3::new(1000.0, 2000.0, 300.0)).abs()))
        };
        assert!(reach(Quat::IDENTITY).abs_diff_eq(Vec3::new(48.0, 90.0, 28.0), 1e-2));
        assert!(reach(Quat::from_rotation_z(FRAC_PI_2)).abs_diff_eq(Vec3::new(90.0, 48.0, 28.0), 1e-2));
        assert!(reach(Quat::from_rotation_y(FRAC_PI_2)).abs_diff_eq(Vec3::new(28.0, 90.0, 48.0), 1e-2));
        // Nose up on a slope: the front end is higher than the rear one.
        let (verts, _) = vehicle_collider_box([0.0; 3], Quat::from_rotation_x(0.3));
        assert!(verts[2][2] > verts[1][2] + 40.0);
        assert_eq!(game_rotation([0.0; 4]), Quat::IDENTITY);
        assert_eq!(game_rotation([f32::NAN, 0.0, 0.0, 1.0]), Quat::IDENTITY);
    }

    #[test]
    fn chassis_transform_and_part_override_map_yaw_and_suspension_cleanly() {
        let model_rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let model_scale = 70.0;
        let pos = [-73480.0, 3300.0, 8800.0];
        // yaw = +90 deg around game +Z maps engine +Y (forward) to engine -X (West).
        let yaw90 = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let tf = chassis_transform(pos, yaw90.to_array(), model_rot, model_scale);
        assert_eq!(tf.translation, Vec3::new(-73480.0, 8800.0, -3300.0));
        assert_eq!(tf.scale, Vec3::splat(70.0));
        let front_bumper_bevy = tf.transform_point(Vec3::new(2.0, 0.0, 0.0));
        let front_bumper_game = nvf_play::space::to_game(front_bumper_bevy);
        assert!(
            (front_bumper_game[0] - (-73480.0 - 140.0)).abs() < 1e-2
                && (front_bumper_game[1] - 3300.0).abs() < 1e-2,
            "expected +2m front bumper at (-73620, 3300), got {front_bumper_game:?}"
        );

        let base = Transform::from_xyz(1.78, 0.41, -0.94);
        let ov = PartTransform {
            local_pos: [0.0, 0.0, 14.0], // +0.2 m suspension compression in game +Z
            local_rot: [0.0, 0.0, 0.0, 1.0],
            local_scale: [1.0, 1.0, 1.0],
        };
        let out = apply_part_override(base, ov, model_rot, model_scale);
        assert!(
            (out.translation - Vec3::new(1.78, 0.61, -0.94)).length() < 1e-4,
            "expected +0.2m Bevy Y wheel travel, got {:?}",
            out.translation
        );
    }

    fn prop_assets() -> (tempfile::TempDir, Phase2aBridge) {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        std::fs::create_dir(&assets).unwrap();
        let triangle = r#"{
            "asset":{"version":"2.0"}, "scene":0, "scenes":[{"nodes":[0]}],
            "nodes":[{"name":"door","mesh":0,"translation":[1,0,0]}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"},
                         {"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}],
            "bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":6}],
            "buffers":[{"uri":"tri.bin","byteLength":42}]
        }"#;
        let mut data: Vec<_> = [0_f32, 0., 0., 1., 0., 0., 0., 1., 0.]
            .into_iter().flat_map(f32::to_le_bytes).collect();
        data.extend([0, 0, 1, 0, 2, 0]);
        std::fs::write(assets.join("tri.bin"), data).unwrap();
        std::fs::write(assets.join("car.gltf"), triangle).unwrap();
        std::fs::write(assets.join("plate.gltf"), triangle).unwrap();
        let loader = Phase2aBridge::default();
        loader.register_package_root("prop-test", dir.path().canonicalize().unwrap());
        (dir, loader)
    }

    #[test]
    fn mesh_and_rig_props_follow_drawn_root_and_bone_and_despawn() {
        use crate::codemod_anim_ik::{AnimIkRuntime, LiveSkinnedRig};
        use crate::codemod_vfx::CodemodVfxState;
        use nvf_play::codemod_p2a::fnv_codemod::phase2d::{PropTransform, VehicleProp};
        let (_dir, loader) = prop_assets();
        let owner = OwnerScope::new(SessionEpoch(1), "prop-test", InstanceGeneration(1), TierKind::Gameplay);
        let bridge = Phase2dBridge::new();
        let mut app = App::new();
        app.add_plugins(TransformPlugin)
            .insert_resource(bridge.clone()).insert_resource(loader)
            .init_resource::<Time>().init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<Image>>().init_resource::<Assets<StandardMaterial>>()
            .add_systems(Update, body_props::drive);
        let mesh = app.world_mut().spawn(Transform::IDENTITY).id();
        let rig = app.world_mut().spawn(Transform::from_xyz(10., 0., 0.)).id();
        let bone = app.world_mut().spawn((Transform::from_xyz(2., 0., 0.), ChildOf(rig))).id();
        let id = |n| HandleToken::new(n).unwrap();
        let mut vfx = CodemodVfxState::default();
        vfx.insert_test_mesh_root(owner.clone(), id(1), mesh);
        let mut rigs = AnimIkRuntime::default();
        rigs.rigs.insert((owner.clone(), id(2)), LiveSkinnedRig {
            owner: owner.clone(), root: rig, root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::from([(0, bone)]), named_nodes: BTreeMap::from([("Hand".into(), 0)]),
            node_base_transforms: default(), node_parents: default(), animations: vec![],
            active_clips: vec![], joint_overrides: default(), morphs: vec![], vats_ref_id: None, bounds: None,
            hit_material: None, tracks: default(),
        });
        app.insert_resource(vfx).insert_resource(rigs);
        let attach = |parent, token, part| Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::AttachBodyProp {
                parent: id(parent), token: id(token), prop: VehicleProp {
                    asset: "assets/plate.gltf".into(), part, tint: None, visible: true,
                    local: PropTransform { translation: [0., 1., 0.], rotation: [0., 0., 0., 1.], scale: [1.; 3] },
                },
            },
        };
        bridge.apply_actions(&[attach(1, 3, None), attach(2, 4, None), attach(2, 5, Some("hand".into()))]);
        app.update();
        let child = |app: &App, parent| app.world().get::<Children>(parent).unwrap().into_iter().copied()
            .find(|&e| e != bone).unwrap();
        let (a, b, c) = (child(&app, mesh), child(&app, rig), child(&app, bone));
        let pos = |app: &App, e| app.world().get::<GlobalTransform>(e).unwrap().translation();
        assert_eq!(pos(&app, b), Vec3::new(10., 1., 0.));
        assert_eq!(pos(&app, c), Vec3::new(12., 1., 0.));
        app.world_mut().entity_mut(mesh).insert(Transform::from_xyz(7., 0., 0.).with_scale(Vec3::splat(2.)));
        app.world_mut().entity_mut(bone).insert(Transform::from_xyz(5., 0., 0.));
        app.update();
        assert_eq!(pos(&app, a), Vec3::new(7., 2., 0.));
        assert_eq!(pos(&app, c), Vec3::new(15., 1., 0.));
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: owner.clone(),
            command: Phase2dCommand::UpdateProp {
                vehicle: id(1), token: id(3), visible: false,
                local: PropTransform {
                    translation: [1., 0., 0.], rotation: [0., 0., 0., 1.], scale: [1.; 3],
                },
            },
        }, Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner.clone(),
            released: vec![(id(4), OwnedResource::new(HandleKind::MeshInstance, 2))],
        })]);
        app.update();
        assert_eq!(pos(&app, a), Vec3::new(9., 0., 0.));
        assert_eq!(app.world().get::<Visibility>(a), Some(&Visibility::Hidden));
        assert!(app.world().get_entity(b).is_err());
        assert_eq!(pos(&app, c), Vec3::new(15., 1., 0.));
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner, released: vec![(id(1), OwnedResource::new(HandleKind::MeshInstance, 0)),
                (id(2), OwnedResource::new(HandleKind::SkinnedRig, 0))],
        })]);
        app.update();
        assert!(bridge.body_props().is_empty());
        for e in [a, b, c] { assert!(app.world().get_entity(e).is_err()); }
    }

    #[test]
    fn props_follow_remote_chassis_and_moving_node_and_release_with_parent() {
        use crate::codemod_gltf_pbr::{CodemodAssetCache, CodemodPbrMaterial};
        use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
        use nvf_play::codemod_p2a::fnv_codemod::phase2d::{PropTransform, VehicleProp};

        let (_dir, loader) = prop_assets();
        let bridge = Phase2dBridge::new();
        let owner = OwnerScope::new(SessionEpoch(1), "prop-test", InstanceGeneration(1), TierKind::Gameplay);
        let command = |command| Phase2dAction::Command { owner: owner.clone(), command };
        let vehicle = HandleToken::new(1).unwrap();
        let fixed = HandleToken::new(2).unwrap();
        let moving = HandleToken::new(3).unwrap();
        let local = PropTransform {
            translation: [0., 2., 0.], rotation: [0., 0., 0., 1.], scale: [1.; 3],
        };
        let attach = |token, part| command(Phase2dCommand::AttachProp {
            vehicle, token, prop: VehicleProp {
                asset: "assets/plate.gltf".into(), part, local, visible: true, tint: None,
            },
        });
        bridge.apply_actions(&[
            command(Phase2dCommand::DefineVehicle { spec: VehicleSpec {
                vehicle_key: "car".into(), name: "Car".into(), asset: "assets/car.gltf".into(),
                drive_kind: DriveKind::Wheeled, mass: 900., half_extents: [20.; 3],
                com_offset: [0.; 3], wheels: vec![], seats: vec![], trunk_capacity: None, tuning: None,
            }}),
            command(Phase2dCommand::SpawnVehicle {
                token: vehicle, vehicle_key: "car".into(), pos: [0.; 3], rot: local.rotation,
            }),
            attach(fixed, None), attach(moving, Some("door".into())),
        ]);
        let mut app = App::new();
        app.add_plugins(TransformPlugin)
            .insert_resource(bridge.clone()).insert_resource(loader)
            .init_resource::<CodemodVehiclesRenderState>().init_resource::<Time>()
            .init_resource::<Assets<Mesh>>().init_resource::<Assets<Image>>()
            .init_resource::<Assets<StandardMaterial>>().init_resource::<Assets<CodemodPbrMaterial>>()
            .init_resource::<Assets<SkinnedMeshInverseBindposes>>().init_resource::<CodemodAssetCache>()
            .add_systems(Update, drive_vehicles);
        app.update();
        let rv = &app.world().resource::<CodemodVehiclesRenderState>().vehicles[&vehicle];
        let a = rv.props[&fixed].as_ref().unwrap().root;
        let b = rv.props[&moving].as_ref().unwrap().root;
        let pos = |app: &App, e| app.world().get::<GlobalTransform>(e).unwrap().translation();
        assert_eq!(pos(&app, a), Vec3::new(0., 2., 0.));
        assert_eq!(pos(&app, b), Vec3::new(1., 2., 0.));
        assert_eq!(app.world().resource::<CodemodAssetCache>().cache_hits, 1);
        assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 2);

        bridge.set_remote_vehicle_pose(vehicle, [10., 0., 0.], local.rotation, 0.);
        bridge.apply_actions(&[command(Phase2dCommand::SetPartTransform {
            token: vehicle, part_name: "door".into(), local_pos: [3., 0., 0.],
            local_rot: local.rotation, local_scale: [1.; 3],
        })]);
        app.update();
        assert!(pos(&app, a).abs_diff_eq(Vec3::new(10., 2., 0.), 1e-4));
        assert!(pos(&app, b).abs_diff_eq(Vec3::new(14., 2., 0.), 1e-4));
        bridge.apply_actions(&[command(Phase2dCommand::UpdateProp {
            vehicle, token: moving, visible: false,
            local: PropTransform { translation: [0., 3., 0.], ..local },
        })]);
        app.update();
        assert!(pos(&app, b).abs_diff_eq(Vec3::new(14., 3., 0.), 1e-4));
        assert_eq!(app.world().get::<Visibility>(b), Some(&Visibility::Hidden));
        let release = |token, kind, backend| Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner.clone(), released: vec![(token, OwnedResource::new(kind, backend))],
        });
        bridge.apply_actions(&[release(fixed, HandleKind::MeshInstance, vehicle.get())]);
        app.update();
        assert!(app.world().get_entity(a).is_err());
        assert!(app.world().get_entity(b).is_ok());
        bridge.apply_actions(&[release(vehicle, HandleKind::Vehicle, 0)]);
        app.update();
        assert!(app.world().get_entity(b).is_err());
        assert!(bridge.render_snapshot().is_empty());
    }

    #[test]
    fn spawned_vehicle_is_discovered_by_vats_and_cleaned_up_on_despawn() {
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "veh-vats-e2e",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let veh_tok = HandleToken::new(88).unwrap();
        let wp_tok = HandleToken::new(89).unwrap();

        let p2d = Phase2dBridge::new();
        p2d.apply_actions(&[
            Phase2dAction::Command {
                owner: owner.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: VehicleSpec {
                        vehicle_key: "buggy".into(),
                        name: "Test Buggy".into(),
                        asset: "procedural:box".into(),
                        drive_kind: DriveKind::Wheeled,
                        mass: 900.0,
                        half_extents: [42.0, 84.0, 14.0],
                        com_offset: [0.0, 0.0, -8.0],
                        wheels: vec![],
                        seats: vec![],
                        trunk_capacity: None,
                        tuning: None,
                    },
                },
            },
            Phase2dAction::Command {
                owner: owner.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: veh_tok,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 180.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);

        let p4b = nvf_play::codemod_p4b::Phase4bBridge::new();
        p4b.execute(Phase4bCommand::RegisterVatsPart {
            owner: owner.clone(),
            token: wp_tok,
            target: VatsTarget::Vehicle(veh_tok),
            spec: VatsPartSpec {
                part_id: "engine".into(),
                display_name: "Engine Block".into(),
                bone_or_node: "Hood".into(),
                local_offset: [0.0, 0.0, 10.0],
                hit_radius: 20.0,
                hit_chance_mod: 0.0,
                damage_mult: 2.0,
                max_hp: 50.0,
                destructible: true,
            },
        })
        .unwrap();

        let mut app = App::new();
        app.insert_resource(p2d.clone());
        app.insert_resource(p4b.clone());
        app.init_resource::<nvf_play::phys::PhysState>();
        app.init_resource::<CodemodVehiclesRenderState>();
        app.init_resource::<Time>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.add_systems(Update, drive_vehicles);

        // 1. Run production `drive_vehicles` (NO manual bind_vehicle_ref or collider setup!).
        app.update();

        // 2. Run production VATS candidate discovery (`classic_targets_for` via `classic_vats_discover_objects`).
        let discovered = {
            let mut phys = app.world_mut().resource_mut::<nvf_play::phys::PhysState>();
            nvf_play::vats_mode::classic_vats_discover_objects(
                1000.0,
                [0.0, 1.0, 0.0],
                Some(&p4b),
                &mut phys,
                [0.0, 0.0, 112.0],
            )
        };
        assert_eq!(discovered.len(), 1, "spawned vehicle with custom weakpoint must be discovered by VATS");
        let ref_id = discovered[0];
        assert_ne!(ref_id, veh_tok.get() as u32, "synthetic FormId must be distinct from raw HandleToken");
        assert_eq!(p4b.vehicle_token_for_ref(ref_id), Some(veh_tok));
        assert!(p4b.bound_object_pose(ref_id).is_some());

        // 3. Despawn vehicle via Phase2dBridge + production `drive_vehicles` -> binding AND PhysWorld collider removed!
        p2d.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner,
            released: vec![(veh_tok, OwnedResource::new(HandleKind::Vehicle, 0))],
        })]);
        app.update();

        assert_eq!(p4b.vehicle_token_for_ref(ref_id), None, "despawned vehicle binding must be removed");
        assert_eq!(p4b.bound_object_pose(ref_id), None, "despawned vehicle pose must be removed");
        let removed_again = app
            .world_mut()
            .resource_mut::<nvf_play::phys::PhysState>()
            .world
            .remove_ref(ref_id);
        assert!(!removed_again, "despawned vehicle PhysWorld collider must already be removed");
    }
}

#[cfg(test)]
mod cabin_tests {
    use super::*;

    #[test]
    fn a_cars_cabin_is_the_top_of_its_box_and_a_rolled_car_has_none() {
        // Model axes: x width, y up, z length, the car turned to lie along game x.
        let upright = Quat::from_mat3(&Mat3::from_cols(Vec3::Y, Vec3::Z, Vec3::X));
        let car = |rot| nvf_play::codemod_ride::CameraBlock {
            center: Vec3::new(100.0, 0.0, 50.0),
            rot,
            half: Vec3::new(70.0, 50.0, 190.0),
        };
        let roof = cabin(&car(upright)).unwrap();
        assert!((Vec3::from_array(roof.center) - Vec3::new(100.0, 0.0, 75.0)).length() < 0.01);
        assert!((roof.yaw - std::f32::consts::FRAC_PI_2).abs() < 0.01, "{}", roof.yaw);
        assert!((Vec3::from_array(roof.half) - Vec3::new(70.0, 85.5, 25.0)).length() < 0.01);
        // Stood on its nose, rolled onto its side (about its length, game x) and onto its back.
        for turned in [Quat::from_rotation_y(1.5), Quat::from_rotation_x(1.5), Quat::from_rotation_x(std::f32::consts::PI)] {
            assert!(cabin(&car(turned * upright)).is_none(), "{turned:?}");
        }
        assert!(cabin(&car(Quat::from_rotation_z(1.0) * upright)).is_some(), "turned on the spot");
    }
}

#[cfg(test)]
mod late_vehicle_tests {
    use super::*;

    #[test]
    fn only_an_empty_vehicle_in_a_shown_world_may_appear_late() {
        assert!(may_come_late(true, false));
        assert!(!may_come_late(true, true), "the player is in it");
        assert!(!may_come_late(false, false), "behind the loading screen");
    }
}
