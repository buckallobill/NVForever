//! Live-vehicle close-ups for code-mod `preview-3d` widgets (`engine/nvforever`).
//!
//! A `preview-3d` asset path whose framing query names a live vehicle (`vehicle=<token>`,
//! `fnv_codemod::phase3f::PreviewFraming::vehicle`) draws no separate model in a box: the
//! player's own game camera eases (~0.4 s) to frame that vehicle where it stands, so the shot
//! shows its real paint, dents and fitted parts behind the menu. The framing fields keep their
//! boxed-preview meaning, in the vehicle's local (glTF) space and metres: an orbit of
//! `focus_node` + `focus_offset` at `distance` (gentle yaw sway when the widget auto-spins), or
//! first person from `eye_node` + `eye_offset` looking at `focus_node`. When the widget goes
//! (panel closed, page without `vehicle=`, vehicle gone) the camera eases back to the player's.
//!
//! It rides the existing camera pipeline: the pose is written after `control::place_camera`
//! (like photo mode and the free camera), and a `CameraLayerState` layer holds the player
//! still, hides the player's body and folds in the shot's field of view as a cosmetic FOV
//! multiplier (so aim/dialogue zoom never mistake it for a user FOV change). Exterior shots
//! back the camera off along the view ray when a static collider lies between the focus and
//! the camera (dynamic bodies and the framed vehicle's own collider are ignored: a bike's
//! chassis is a keyframed static-layer body, which `no_dynamic` alone does not leave out, so
//! the ray from a focus inside it hit at once and pulled the camera into the bike).

use bevy::camera::primitives::Aabb;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod;
use fnv_codemod::phase3f::PreviewFraming;
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2b::{BodyVisibility, CameraLayerSpec, CameraLayerState};
use nvf_play::codemod_ride::{RideMesh, RideToggle};
use nvf_play::phys::PhysState;
use nvf_play::vehicle_custom::VehicleHandleToken;
use nvf_play::PlayerCamera;

use crate::codemod_ui_menus::{preview_projection_params, CodemodUiMenusState, PREVIEW_FOCUS_SWAY_DEG};
use crate::codemod_vehicles::CodemodVehiclesRenderState;

/// Seconds an eased camera move (in, between shots, back out) takes.
pub const LIVE_CAMERA_EASE_SECS: f32 = 0.4;
/// Sway phase speed (radians per second), as the boxed preview's focused sway.
const LIVE_SWAY_RATE: f32 = 0.8;
/// Game units per metre (framing offsets and distances are in metres).
const UNITS_PER_M: f32 = 70.0;
/// Clearance (game units) kept in front of a collider the exterior camera backs off from.
pub const LIVE_CAMERA_WALL_MARGIN: f32 = 8.0;
const LAYER_OWNER: &str = "engine:vehicle-preview";
const LAYER_NAME: &str = "live-camera";

/// A live vehicle's root frame in Bevy space: world = translation + rotation * (local * scale).
/// Local space is the vehicle model's own (glTF) space; `scale` is world units per local unit
/// (70 for metre exports, 1 for game-unit models).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleFrame {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

impl VehicleFrame {
    pub fn from_global(gt: &GlobalTransform) -> Self {
        let (scale, rotation, translation) = gt.to_scale_rotation_translation();
        let s = scale.x.abs();
        Self {
            translation,
            rotation: rotation.normalize(),
            scale: if s.is_finite() && s > 1e-4 { s } else { 1.0 },
        }
    }

    pub fn to_world(self, local: Vec3) -> Vec3 {
        self.translation + self.rotation * (local * self.scale)
    }

    pub fn to_local(self, world: Vec3) -> Vec3 {
        (self.rotation.conjugate() * (world - self.translation)) / self.scale
    }

    /// Metres expressed in this model's local units.
    pub fn metres_to_local(&self, metres: f32) -> f32 {
        metres * UNITS_PER_M / self.scale
    }
}

/// Where the game camera should be for one live-vehicle shot (Bevy space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveCameraTarget {
    pub transform: Transform,
    /// The framed point (the camera looks at it before any screen offset).
    pub focus: Vec3,
    /// Vertical field of view, radians.
    pub fov: f32,
    /// Sitting at the eye node (no wall back-off: the eye is inside the vehicle).
    pub first_person: bool,
}

fn look_from(eye: Vec3, target: Vec3, fallback_forward: Vec3) -> Transform {
    if (target - eye).length_squared() < 1e-8 {
        return Transform::from_translation(eye).looking_to(fallback_forward, Vec3::Y);
    }
    Transform::from_translation(eye).looking_at(target, Vec3::Y)
}

/// Yaw for a live exterior shot: a gentle sway around the shot's yaw while the widget
/// auto-spins (a full turntable would swing the real camera through the world); fixed in
/// first person or without spin.
pub fn live_sway_yaw(base_yaw: f32, framing: &PreviewFraming, auto_spin: f32, sway_phase: f32) -> f32 {
    if framing.first_person || auto_spin.abs() <= 1e-4 {
        base_yaw
    } else {
        base_yaw + PREVIEW_FOCUS_SWAY_DEG * sway_phase.sin()
    }
}

/// Where the named nodes and the bounding sphere sit in a live vehicle's local space, as
/// `live_camera_target` needs them (offsets not applied).
#[derive(Debug, Clone, Copy)]
pub struct LiveShotNodes {
    /// The focus node's local position; `None` when the node is missing.
    pub focus_node_local: Option<Vec3>,
    /// The first-person eye node's local position; `None` when missing.
    pub eye_node_local: Option<Vec3>,
    /// The vehicle's local bounding sphere `(centre, radius)`.
    pub bounds_local: (Vec3, f32),
}

/// The camera for a live-vehicle shot. `focus_node_local` / `eye_node_local` are the named
/// nodes' positions in the vehicle's local space (offsets not applied; `None` when the node is
/// missing), `bounds_local` the vehicle's local bounding sphere `(centre, radius)`.
///
/// * First person (`first_person` and the eye node found): at the eye (+ `eye_offset`) looking
///   at the focus (or the bounds centre).
/// * Otherwise orbit the focus (+ `focus_offset`, or the bounds centre without a focus node)
///   at `distance` metres, or the boxed preview's zoom-derived distance scaled by the radius,
///   from `(yaw_deg, pitch_deg)` measured in the vehicle's local axes.
pub fn live_camera_target(
    framing: &PreviewFraming,
    yaw_deg: f32,
    pitch_deg: f32,
    zoom: f32,
    frame: VehicleFrame,
    nodes: LiveShotNodes,
) -> LiveCameraTarget {
    let LiveShotNodes { focus_node_local, eye_node_local, bounds_local } = nodes;
    let per_m = frame.metres_to_local(1.0);
    let (fov, _) = preview_projection_params(framing);
    let focus_local = match focus_node_local {
        Some(p) => p + Vec3::from_array(framing.focus_offset) * per_m,
        None => bounds_local.0,
    };
    let focus = frame.to_world(focus_local);
    let forward = frame.rotation * Vec3::NEG_Z;
    if framing.first_person {
        if let Some(eye) = eye_node_local {
            let eye_world = frame.to_world(eye + Vec3::from_array(framing.eye_offset) * per_m);
            return LiveCameraTarget {
                transform: look_from(eye_world, focus, forward),
                focus,
                fov,
                first_person: true,
            };
        }
    }
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.clamp(-85.0, 85.0).to_radians();
    let dist_local = match framing.distance {
        Some(d) => (d * per_m).max(0.02 * per_m),
        None => (2.6 / zoom.clamp(0.2, 10.0)).max(0.3) * bounds_local.1.max(1e-3),
    };
    let dir = Vec3::new(pitch.cos() * yaw.sin(), pitch.sin(), pitch.cos() * yaw.cos());
    let cam = frame.to_world(focus_local + dir * dist_local);
    LiveCameraTarget {
        transform: look_from(cam, focus, forward),
        focus,
        fov,
        first_person: false,
    }
}

/// Bring an exterior camera in front of the first collider on the ray from the focus:
/// `hit` is that collider's distance from the focus along the ray (same units).
pub fn pull_in_for_hit(focus: Vec3, cam: Vec3, hit: Option<f32>, margin: f32) -> Vec3 {
    let d = cam - focus;
    let len = d.length();
    match hit {
        Some(h) if len > 1e-4 && h.is_finite() && h < len => {
            let reach = (h - margin).clamp(0.0, len);
            focus + d / len * reach
        }
        _ => cam,
    }
}

/// Smoothstep ease of a 0..1 progress.
pub fn ease_progress(t: f32) -> f32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    t * t * (3.0 - 2.0 * t)
}

/// Pose between `from` and `to` at eased weight `e` (position lerp, rotation slerp).
pub fn blend_pose(from: Transform, to: Transform, e: f32) -> Transform {
    Transform {
        translation: from.translation.lerp(to.translation, e),
        rotation: from.rotation.slerp(to.rotation, e).normalize(),
        scale: to.scale,
    }
}

/// Yaw (radians, left positive) that turns a camera so what it looked straight at sits at
/// horizontal screen position `ndc_x` (-1 left .. 1 right).
pub fn screen_offset_yaw(vfov: f32, aspect: f32, ndc_x: f32) -> f32 {
    let half_h = (aspect.max(0.1) * (vfov * 0.5).tan()).max(0.0);
    (ndc_x * half_h).atan()
}

/// Eased hand-over between the player's camera and live-vehicle shots.
#[derive(Resource, Default)]
pub struct LiveVehicleCamera {
    /// Current wanted shot (`None` = the player's own camera).
    key: Option<String>,
    /// Pose and FOV when the current move started.
    from: Option<(Transform, f32)>,
    /// Progress of the current move, 0..1.
    progress: f32,
    /// Last pose and FOV written (`None` = disengaged, the player's camera untouched).
    last_out: Option<(Transform, f32)>,
    sway_phase: f32,
    /// Cached local bounds of the framed vehicle `(root, centre, radius)`.
    bounds: Option<(Entity, Vec3, f32)>,
    layer_set: bool,
    /// Shot key last written to the log (one line per shot change).
    logged_key: Option<String>,
}

impl LiveVehicleCamera {
    /// Advance one frame. `normal` is the player's camera pose and FOV this frame,
    /// `desired` the wanted shot `(key, pose, fov)`. Returns the pose and FOV to show, or
    /// `None` once the camera is fully back with the player (leave it alone).
    pub fn step(
        &mut self,
        dt: f32,
        normal: (Transform, f32),
        desired: Option<(&str, Transform, f32)>,
    ) -> Option<(Transform, f32)> {
        let want = desired.map(|d| d.0);
        if want != self.key.as_deref() {
            self.from = Some(self.last_out.unwrap_or(normal));
            self.progress = 0.0;
            self.key = want.map(str::to_owned);
        }
        if self.key.is_none() && self.last_out.is_none() {
            return None;
        }
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.progress = (self.progress + dt / LIVE_CAMERA_EASE_SECS).min(1.0);
        if self.key.is_none() && self.progress >= 1.0 {
            self.last_out = None;
            self.from = None;
            return None;
        }
        let e = ease_progress(self.progress);
        let (to_tf, to_fov) = desired.map_or(normal, |d| (d.1, d.2));
        let (from_tf, from_fov) = self.from.unwrap_or(normal);
        let out = (blend_pose(from_tf, to_tf, e), from_fov + (to_fov - from_fov) * e);
        self.last_out = Some(out);
        Some(out)
    }

    /// Whether a shot is wanted (not just easing back out).
    pub fn has_shot(&self) -> bool {
        self.key.is_some()
    }
}

/// The wall-ray filter for an exterior shot: statics only (no dynamic bodies, actors, object
/// ignore layers or actor volumes), and never the framed vehicle's own keyframed collider
/// (`own_chassis`, a bike's `RideToggle::chassis_ref`).
pub fn wall_ray_filter(own_chassis: Option<u32>) -> fnv_phys::Filter {
    fnv_phys::Filter {
        exclude: own_chassis.map(fnv_phys::Key::Ref).into_iter().collect(),
        no_dynamic: true,
        no_actors: true,
        exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()),
        ..Default::default()
    }
}

/// Bounding sphere of every mesh under `root`, in the vehicle's local space.
fn local_bounds(
    frame: VehicleFrame,
    root: Entity,
    children: &Query<&Children>,
    aabbs: &Query<(&GlobalTransform, &Aabb)>,
) -> Option<(Vec3, f32)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for e in std::iter::once(root).chain(children.iter_descendants(root)) {
        let Ok((gt, aabb)) = aabbs.get(e) else { continue };
        let c = Vec3::from(aabb.center);
        let h = Vec3::from(aabb.half_extents);
        for i in 0..8u8 {
            let s = Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            );
            let l = frame.to_local(gt.transform_point(c + h * s));
            if l.is_finite() {
                min = min.min(l);
                max = max.max(l);
            }
        }
    }
    if !min.is_finite() || !max.is_finite() {
        return None;
    }
    Some(((min + max) * 0.5, ((max - min).length() * 0.5).max(1e-3)))
}

/// The read-only resources `live_vehicle_camera_system` looks at.
#[derive(SystemParam)]
pub struct LiveCameraInputs<'w> {
    /// Real time: a modal menu may pause the game clock, the camera still has to move.
    time: Option<Res<'w, Time<Real>>>,
    menus: Option<Res<'w, CodemodUiMenusState>>,
    vehicles2d: Option<Res<'w, CodemodVehiclesRenderState>>,
    ride: Option<Res<'w, RideToggle>>,
}

/// The scene queries `live_vehicle_camera_system` uses to find the framed vehicle and measure it.
#[derive(SystemParam)]
pub struct LiveCameraQueries<'w, 's> {
    bikes: Query<'w, 's, (Entity, &'static VehicleHandleToken), With<RideMesh>>,
    children: Query<'w, 's, &'static Children>,
    names: Query<'w, 's, &'static Name>,
    globals: Query<'w, 's, &'static GlobalTransform>,
    aabbs: Query<'w, 's, (&'static GlobalTransform, &'static Aabb)>,
}

/// Frame the live vehicle a visible `preview-3d` widget names, easing the game camera in and
/// back out. Runs after `control::place_camera` so its pose wins.
pub fn live_vehicle_camera_system(
    inputs: LiveCameraInputs,
    mut cam_state: ResMut<LiveVehicleCamera>,
    mut layers: Option<ResMut<CameraLayerState>>,
    mut phys: Option<ResMut<PhysState>>,
    queries: LiveCameraQueries,
    mut cams: Query<(&mut Transform, &Projection), With<PlayerCamera>>,
) {
    let LiveCameraInputs { time, menus, vehicles2d, ride } = inputs;
    let LiveCameraQueries { bikes, children, names, globals, aabbs } = queries;
    let shot = menus.as_deref().and_then(CodemodUiMenusState::live_vehicle_preview);
    if shot.is_none() {
        // Panel closed or no live shot on this page: the next shot logs again.
        cam_state.logged_key = None;
    }
    if shot.is_none() && !cam_state.has_shot() && cam_state.last_out.is_none() {
        if cam_state.layer_set {
            if let Some(l) = layers.as_deref_mut() {
                l.clear_layer(LAYER_OWNER, LAYER_NAME);
            }
            cam_state.layer_set = false;
        }
        return;
    }
    let Ok((mut cam_tf, projection)) = cams.single_mut() else { return };
    let dt = time.as_deref().map_or(0.0, |t| t.delta_secs().min(0.1));
    let (base_fov, aspect) = match projection {
        Projection::Perspective(p) => (p.fov, p.aspect_ratio),
        _ => (70f32.to_radians(), 16.0 / 9.0),
    };
    let base_fov = if base_fov.is_finite() && base_fov > 1e-3 { base_fov } else { 70f32.to_radians() };

    // The wanted shot: the named live vehicle's root (Phase 2D car or mesh-instance bike).
    let mut desired: Option<(String, Transform, f32)> = None;
    if let Some(shot) = shot {
        let token = shot.framing.vehicle.and_then(HandleToken::new);
        let rendered = token.and_then(|t| vehicles2d.as_deref().and_then(|v| v.get_rendered(t)));
        let root = rendered.as_ref().map(|r| r.root).or_else(|| {
            let raw = shot.framing.vehicle?;
            bikes.iter().find(|(_, t)| t.0 == raw).map(|(e, _)| e)
        });
        if let Some((root, frame)) = root.and_then(|r| globals.get(r).ok().map(|gt| (r, VehicleFrame::from_global(gt)))) {
            let node_local = |name: &Option<String>| -> Option<Vec3> {
                let name = name.as_deref()?;
                let entity = rendered
                    .as_ref()
                    .and_then(|r| r.parts.get(name).map(|p| p.0))
                    .or_else(|| {
                        children
                            .iter_descendants(root)
                            .find(|e| names.get(*e).is_ok_and(|n| n.as_str() == name))
                    })?;
                globals.get(entity).ok().map(|gt| frame.to_local(gt.translation()))
            };
            let focus_local = node_local(&shot.framing.focus_node);
            let eye_local = if shot.framing.first_person { node_local(&shot.framing.eye_node) } else { None };
            let mut missing: Vec<&str> = Vec::new();
            if focus_local.is_none() {
                if let Some(n) = shot.framing.focus_node.as_deref() {
                    missing.push(n);
                }
            }
            if shot.framing.first_person && eye_local.is_none() {
                if let Some(n) = shot.framing.eye_node.as_deref() {
                    missing.push(n);
                }
            }
            let own_chassis = if rendered.is_none() { ride.as_deref().and_then(|r| r.chassis_ref(root)) } else { None };
            let mut wall_hit: Option<f32> = None;
            let cached = cam_state.bounds;
            let bounds = match cached {
                Some((r, c, rad)) if r == root => (c, rad),
                _ => match local_bounds(frame, root, &children, &aabbs) {
                    Some((c, rad)) => {
                        cam_state.bounds = Some((root, c, rad));
                        (c, rad)
                    }
                    // Meshes not bounded yet: the model origin and a 2.5 m radius.
                    None => (Vec3::ZERO, frame.metres_to_local(2.5)),
                },
            };
            if !shot.framing.first_person && shot.auto_spin_deg_per_sec.abs() > 1e-4 {
                cam_state.sway_phase = (cam_state.sway_phase + LIVE_SWAY_RATE * dt) % std::f32::consts::TAU;
            }
            let yaw = live_sway_yaw(shot.yaw_deg, &shot.framing, shot.auto_spin_deg_per_sec, cam_state.sway_phase);
            let target = live_camera_target(
                &shot.framing,
                yaw,
                shot.pitch_deg,
                shot.zoom,
                frame,
                LiveShotNodes { focus_node_local: focus_local, eye_node_local: eye_local, bounds_local: bounds },
            );
            let mut tf = target.transform;
            if !target.first_person {
                // Back off along the view ray in front of any static collider (walls, rocks,
                // terrain) between the focus and the camera; dynamic bodies and the framed
                // vehicle's own collider do not count (a bike's keyframed chassis sits on the
                // static layer around the focus: hitting it put the camera inside the bike).
                if let Some(phys) = phys.as_deref_mut() {
                    let origin = nvf_play::space::to_game(target.focus);
                    let to = nvf_play::space::to_game(tf.translation);
                    let d = [to[0] - origin[0], to[1] - origin[1], to[2] - origin[2]];
                    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    if len > 1e-3 {
                        let hit = phys
                            .ray(origin, d, len + LIVE_CAMERA_WALL_MARGIN, wall_ray_filter(own_chassis))
                            .map(|h| h.distance);
                        wall_hit = hit;
                        let pos = pull_in_for_hit(target.focus, tf.translation, hit, LIVE_CAMERA_WALL_MARGIN);
                        if pos != tf.translation {
                            tf = look_from(pos, target.focus, frame.rotation * Vec3::NEG_Z);
                        }
                    }
                }
            }
            // Put the subject beside the menu rather than behind it.
            let turn = screen_offset_yaw(target.fov, aspect, shot.screen_x_ndc);
            if turn.abs() > 1e-5 {
                tf.rotation = (Quat::from_rotation_y(turn) * tf.rotation).normalize();
            }
            if cam_state.logged_key.as_deref() != Some(shot.key.as_str()) {
                info!(
                    "live vehicle camera: shot {:?} vehicle {:?} ({}, root {root:?}, scale {:.1}) focus {:?} camera {:?}{}{}{}",
                    shot.key,
                    shot.framing.vehicle,
                    if rendered.is_some() { "car" } else { "bike" },
                    frame.scale,
                    target.focus.to_array(),
                    tf.translation.to_array(),
                    if target.first_person { " first person" } else { "" },
                    wall_hit.map_or(String::new(), |h| format!(", wall hit at {h:.1} u")),
                    if missing.is_empty() { String::new() } else { format!(", node lookup failed: {missing:?}") },
                );
                cam_state.logged_key = Some(shot.key.clone());
            }
            desired = Some((shot.key, tf, target.fov));
        } else if cam_state.logged_key.as_deref() != Some(shot.key.as_str()) {
            warn!("live vehicle camera: shot {:?} names vehicle {:?}, which is not rendered", shot.key, shot.framing.vehicle);
            cam_state.logged_key = Some(shot.key.clone());
        }
    }
    if desired.is_none() {
        cam_state.bounds = None;
    }

    let normal = (*cam_tf, base_fov);
    let out = cam_state.step(dt, normal, desired.as_ref().map(|(k, t, f)| (k.as_str(), *t, *f)));
    match out {
        Some((pose, fov)) => {
            *cam_tf = pose;
            let holding = cam_state.has_shot();
            if let Some(l) = layers.as_deref_mut() {
                // While a shot is wanted: hold the player still and hide their body; easing
                // back out only the field of view still blends.
                l.set_layer(
                    LAYER_OWNER,
                    LAYER_NAME,
                    CameraLayerSpec {
                        priority: i32::MAX,
                        lock_player_movement: holding,
                        body_visibility: if holding { BodyVisibility::HideAll } else { BodyVisibility::Inherit },
                        fov_multiplier: Some((fov / base_fov).clamp(0.25, 2.5)),
                        ..Default::default()
                    },
                );
                cam_state.layer_set = true;
            }
        }
        None => {
            if cam_state.layer_set {
                if let Some(l) = layers.as_deref_mut() {
                    l.clear_layer(LAYER_OWNER, LAYER_NAME);
                }
                cam_state.layer_set = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
        (a - b).length() < eps
    }

    fn car_frame() -> VehicleFrame {
        VehicleFrame {
            translation: Vec3::new(1000.0, 50.0, -2000.0),
            rotation: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            scale: 70.0,
        }
    }

    #[test]
    fn frame_round_trips_and_converts_metres() {
        let f = car_frame();
        let p = Vec3::new(1.2, 0.4, -0.7);
        assert!(close(f.to_local(f.to_world(p)), p, 1e-4));
        assert!((f.metres_to_local(2.0) - 2.0).abs() < 1e-6);
        let game_units = VehicleFrame { scale: 1.0, ..f };
        assert!((game_units.metres_to_local(2.0) - 140.0).abs() < 1e-4);
    }

    #[test]
    fn exterior_shot_orbits_focus_node_at_distance_in_vehicle_space() {
        let f = car_frame();
        let framing = PreviewFraming {
            focus_node: Some("trunk".into()),
            focus_offset: [0.0, 0.75, 0.0],
            distance: Some(2.6),
            vehicle: Some(9),
            ..Default::default()
        };
        let trunk = Vec3::new(-2.0, 0.5, 0.0);
        let t = live_camera_target(&framing, 0.0, 0.0, 1.0, f, LiveShotNodes { focus_node_local: Some(trunk), eye_node_local: None, bounds_local: (Vec3::ZERO, 2.0) });
        assert!(!t.first_person);
        let focus = f.to_world(trunk + Vec3::new(0.0, 0.75, 0.0));
        assert!(close(t.focus, focus, 1e-3));
        // 2.6 m from the focus in world (game) units.
        assert!(((t.transform.translation - focus).length() - 2.6 * 70.0).abs() < 1e-2);
        // Yaw 0 / pitch 0 sits on the model's local +Z, turned with the vehicle.
        let expect = f.to_world(trunk + Vec3::new(0.0, 0.75, 2.6));
        assert!(close(t.transform.translation, expect, 1e-2));
        let fwd = t.transform.forward().as_vec3();
        assert!(close(fwd, (focus - t.transform.translation).normalize(), 1e-4));
        assert!((t.fov - 38f32.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn whole_vehicle_shot_uses_bounds_and_zoom() {
        let f = car_frame();
        let framing = PreviewFraming { vehicle: Some(9), ..Default::default() };
        let centre = Vec3::new(0.1, 0.8, 0.0);
        let t = live_camera_target(&framing, 32.0, 12.0, 0.92, f, LiveShotNodes { focus_node_local: None, eye_node_local: None, bounds_local: (centre, 2.5) });
        let focus = f.to_world(centre);
        assert!(close(t.focus, focus, 1e-3));
        let want = (2.6 / 0.92) * 2.5 * 70.0;
        assert!(((t.transform.translation - focus).length() - want).abs() < 1e-1);
        assert!(t.transform.translation.y > focus.y, "pitch 12 looks down from above");
    }

    #[test]
    fn first_person_sits_at_eye_looking_at_focus() {
        let f = car_frame();
        let framing = PreviewFraming {
            focus_node: Some("dash_bobble".into()),
            first_person: true,
            eye_node: Some("seat_driver".into()),
            eye_offset: [0.0, 0.65, 0.0],
            fov_deg: Some(70.0),
            vehicle: Some(9),
            ..Default::default()
        };
        let seat = Vec3::new(0.1, 0.3, -0.4);
        let dash = Vec3::new(0.8, 0.9, -0.4);
        let t = live_camera_target(&framing, 77.0, 30.0, 3.0, f, LiveShotNodes { focus_node_local: Some(dash), eye_node_local: Some(seat), bounds_local: (Vec3::ZERO, 2.0) });
        assert!(t.first_person);
        let eye = f.to_world(seat + Vec3::new(0.0, 0.65, 0.0));
        assert!(close(t.transform.translation, eye, 1e-3));
        let fwd = t.transform.forward().as_vec3();
        assert!(close(fwd, (f.to_world(dash) - eye).normalize(), 1e-4));
        assert!((t.fov - 70f32.to_radians()).abs() < 1e-6);
        // Missing eye node: falls back to the exterior orbit.
        let t2 = live_camera_target(&framing, 0.0, 0.0, 1.0, f, LiveShotNodes { focus_node_local: Some(dash), eye_node_local: None, bounds_local: (Vec3::ZERO, 2.0) });
        assert!(!t2.first_person);
    }

    #[test]
    fn sway_only_for_spinning_exterior_shots() {
        let ext = PreviewFraming { focus_node: Some("moto".into()), vehicle: Some(3), ..Default::default() };
        let fp = PreviewFraming { first_person: true, ..ext.clone() };
        assert_eq!(live_sway_yaw(40.0, &fp, 18.0, 1.2), 40.0);
        assert_eq!(live_sway_yaw(40.0, &ext, 0.0, 1.2), 40.0);
        let y = live_sway_yaw(40.0, &ext, 18.0, std::f32::consts::FRAC_PI_2);
        assert!((y - (40.0 + PREVIEW_FOCUS_SWAY_DEG)).abs() < 1e-4);
        for i in 0..64 {
            let y = live_sway_yaw(40.0, &ext, 18.0, i as f32 * 0.1);
            assert!((y - 40.0).abs() <= PREVIEW_FOCUS_SWAY_DEG + 1e-4);
        }
    }

    #[test]
    fn wall_ray_leaves_out_the_framed_bikes_own_chassis() {
        let f = wall_ray_filter(Some(0x7E00_0001));
        assert_eq!(f.exclude, vec![fnv_phys::Key::Ref(0x7E00_0001)]);
        assert!(f.no_dynamic && f.no_actors && !f.no_terrain);
        assert!(f.exclude_layers.contains(fnv_phys::layers::BIPED));
        let car = wall_ray_filter(None);
        assert!(car.exclude.is_empty());
        assert!(car.no_dynamic && car.no_actors);
    }

    /// The moto-test bike: a mesh-instance root at 70 game units per glTF metre, +X forward,
    /// nodes straight under the root (`moto` at the origin, `rider`, `steer`), parked turned.
    fn bike_frame() -> VehicleFrame {
        VehicleFrame {
            translation: Vec3::new(-3000.0, 120.0, 800.0),
            rotation: Quat::from_rotation_y(0.7) * Quat::from_rotation_x(-0.12),
            scale: 70.0,
        }
    }

    /// The bike body's bounds in glTF metres (moto.glb mesh 0 accessor min/max).
    fn outside_bike_body(local_m: Vec3) -> bool {
        let (min, max) = (Vec3::new(-0.87, 0.19, -0.30), Vec3::new(0.56, 1.17, 0.29));
        local_m.cmplt(min).any() || local_m.cmpgt(max).any()
    }

    #[test]
    fn bike_shots_sit_outside_the_bike_in_its_own_space() {
        let f = bike_frame();
        // Engine page: `focus_node=moto&focus_offset=0.3,0.35,0&distance=1.5`, yaw 40, pitch 10.
        let engine = PreviewFraming {
            focus_node: Some("moto".into()),
            focus_offset: [0.3, 0.35, 0.0],
            distance: Some(1.5),
            vehicle: Some(5),
            ..Default::default()
        };
        let t = live_camera_target(&engine, 40.0, 10.0, 1.0, f, LiveShotNodes { focus_node_local: Some(Vec3::ZERO), eye_node_local: None, bounds_local: (Vec3::ZERO, 1.0) });
        let focus_m = f.to_local(t.focus);
        assert!(close(focus_m, Vec3::new(0.3, 0.35, 0.0), 1e-3), "{focus_m}");
        let cam_m = f.to_local(t.transform.translation);
        assert!(((cam_m - focus_m).length() - 1.5).abs() < 1e-3);
        assert!(outside_bike_body(cam_m), "engine camera inside the bike: {cam_m}");
        assert!(cam_m.z > 0.9, "on the bike's side (+Z), not under or in it: {cam_m}");
        assert!(cam_m.y > focus_m.y, "pitch 10 looks down");
        // Storage page: rear seat from behind, yaw 245, pitch 14.
        let rider = Vec3::new(-0.43, 0.858, 0.0);
        let storage = PreviewFraming {
            focus_node: Some("rider".into()),
            focus_offset: [-0.3, -0.05, 0.0],
            distance: Some(1.6),
            vehicle: Some(5),
            ..Default::default()
        };
        let t = live_camera_target(&storage, 245.0, 14.0, 1.0, f, LiveShotNodes { focus_node_local: Some(rider), eye_node_local: None, bounds_local: (Vec3::ZERO, 1.0) });
        let cam_m = f.to_local(t.transform.translation);
        assert!(outside_bike_body(cam_m), "storage camera inside the bike: {cam_m}");
        assert!(cam_m.x < -0.9, "behind the bike: {cam_m}");
        // Bobble page: first person 0.5 m above the rider marker, looking at the steer pivot.
        let steer = Vec3::new(0.466, 1.06, 0.0);
        let bobble = PreviewFraming {
            first_person: true,
            eye_node: Some("rider".into()),
            eye_offset: [0.0, 0.5, 0.0],
            focus_node: Some("steer".into()),
            fov_deg: Some(70.0),
            vehicle: Some(5),
            ..Default::default()
        };
        let t = live_camera_target(&bobble, 0.0, 0.0, 1.0, f, LiveShotNodes { focus_node_local: Some(steer), eye_node_local: Some(rider), bounds_local: (Vec3::ZERO, 1.0) });
        assert!(t.first_person);
        let eye_m = f.to_local(t.transform.translation);
        assert!(close(eye_m, rider + Vec3::new(0.0, 0.5, 0.0), 1e-3));
        let fwd_m = f.rotation.conjugate() * t.transform.forward().as_vec3();
        assert!(fwd_m.x > 0.9 && fwd_m.y < 0.0, "forward and down over the bars: {fwd_m}");
    }

    #[test]
    fn wall_pull_in_only_when_hit_is_closer() {
        let focus = Vec3::ZERO;
        let cam = Vec3::new(0.0, 0.0, 200.0);
        assert_eq!(pull_in_for_hit(focus, cam, None, 8.0), cam);
        assert_eq!(pull_in_for_hit(focus, cam, Some(250.0), 8.0), cam);
        assert!(close(pull_in_for_hit(focus, cam, Some(120.0), 8.0), Vec3::new(0.0, 0.0, 112.0), 1e-4));
        assert!(close(pull_in_for_hit(focus, cam, Some(3.0), 8.0), focus, 1e-4));
        assert_eq!(pull_in_for_hit(focus, cam, Some(f32::NAN), 8.0), cam);
    }

    #[test]
    fn screen_offset_puts_subject_at_requested_x() {
        assert_eq!(screen_offset_yaw(0.7, 1.77, 0.0), 0.0);
        let vfov = 38f32.to_radians();
        let aspect = 16.0 / 9.0;
        let turn = screen_offset_yaw(vfov, aspect, 0.45);
        assert!(turn > 0.0);
        let cam = Transform::from_translation(Vec3::new(0.0, 0.0, 10.0)).looking_at(Vec3::ZERO, Vec3::Y);
        let rotated = Quat::from_rotation_y(turn) * cam.rotation;
        let local = rotated.inverse() * (Vec3::ZERO - cam.translation);
        let ndc_x = (local.x / -local.z) / (aspect * (vfov * 0.5).tan());
        assert!((ndc_x - 0.45).abs() < 1e-4, "{ndc_x}");
    }

    #[test]
    fn eased_move_in_between_shots_and_release() {
        let normal = (Transform::from_xyz(0.0, 0.0, 0.0), 1.2);
        let shot_a = (Transform::from_xyz(100.0, 0.0, 0.0), 0.66);
        let shot_b = (Transform::from_xyz(0.0, 100.0, 0.0), 1.0);
        let mut c = LiveVehicleCamera::default();
        // Idle: the player's camera is untouched.
        assert!(c.step(0.016, normal, None).is_none());

        // Ease in: half time = half way (smoothstep), full time = there.
        let half = c.step(LIVE_CAMERA_EASE_SECS * 0.5, normal, Some(("a", shot_a.0, shot_a.1))).unwrap();
        assert!(close(half.0.translation, Vec3::new(50.0, 0.0, 0.0), 1e-3));
        assert!((half.1 - (1.2 + (0.66 - 1.2) * 0.5)).abs() < 1e-5);
        let there = c.step(LIVE_CAMERA_EASE_SECS * 0.5, normal, Some(("a", shot_a.0, shot_a.1))).unwrap();
        assert!(close(there.0.translation, shot_a.0.translation, 1e-3));
        assert!((there.1 - 0.66).abs() < 1e-6);

        // A new shot starts from where the camera is now.
        let mid = c.step(0.0, normal, Some(("b", shot_b.0, shot_b.1))).unwrap();
        assert!(close(mid.0.translation, shot_a.0.translation, 1e-3));
        let mut last = mid;
        for _ in 0..30 {
            last = c.step(0.02, normal, Some(("b", shot_b.0, shot_b.1))).unwrap();
        }
        assert!(close(last.0.translation, shot_b.0.translation, 1e-3));

        // Release: eases back to the player's camera, then lets go.
        let back = c.step(LIVE_CAMERA_EASE_SECS * 0.5, normal, None).unwrap();
        assert!(close(back.0.translation, Vec3::new(0.0, 50.0, 0.0), 1e-3));
        assert!(!c.has_shot());
        assert!(c.step(LIVE_CAMERA_EASE_SECS, normal, None).is_none());
        assert!(c.step(0.016, normal, None).is_none());
    }

    #[test]
    fn ease_and_blend_are_bounded() {
        assert_eq!(ease_progress(-1.0), 0.0);
        assert_eq!(ease_progress(2.0), 1.0);
        assert_eq!(ease_progress(f32::NAN), 1.0);
        assert!((ease_progress(0.5) - 0.5).abs() < 1e-6);
        let a = Transform::from_xyz(0.0, 0.0, 0.0);
        let b = Transform::from_xyz(10.0, 0.0, 0.0).looking_at(Vec3::ZERO, Vec3::Y);
        assert_eq!(blend_pose(a, b, 0.0).translation, a.translation);
        assert!(close(blend_pose(a, b, 1.0).translation, b.translation, 1e-5));
        assert!(blend_pose(a, b, 1.0).rotation.angle_between(b.rotation) < 1e-3);
    }
}
