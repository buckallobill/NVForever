//! Frame a spawned vehicle after the normal camera has been placed.
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use fnv_codemod::phase3f::PreviewFraming;
use nvf_play::PlayerCamera;
use nvf_codemods::codemod_p2a::fnv_codemod;
use nvf_codemods::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_codemods::codemod_p2b::{BodyVisibility, CameraLayerSpec, CameraLayerState};

use bevy::ecs::system::SystemParam;

use crate::codemod_ui_menus::{
    CodemodUiMenusState, OrbitView, PREVIEW_FOCUS_SWAY_DEG, preview_projection_params,
};
use crate::codemod_vehicles::CodemodVehiclesRenderState;

pub const LIVE_CAMERA_EASE_SECS: f32 = 0.4;
const LIVE_SWAY_RATE: f32 = 0.8;
const UNITS_PER_M: f32 = 70.0;
const LAYER_OWNER: &str = "engine:vehicle-preview";
const LAYER_NAME: &str = "live-camera";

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
            rotation: unit_or_identity(rotation),
            scale: if s.is_finite() && s > 1e-4 { s } else { 1.0 },
        }
    }

    pub fn to_world(self, local: Vec3) -> Vec3 {
        self.translation + self.rotation * (local * self.scale)
    }

    pub fn to_local(self, world: Vec3) -> Vec3 {
        (self.rotation.conjugate() * (world - self.translation)) / self.scale
    }

    pub fn metres_to_local(&self, metres: f32) -> f32 {
        metres * UNITS_PER_M / self.scale
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveCameraTarget {
    pub transform: Transform,
    pub focus: Vec3,
    pub fov: f32,
    pub first_person: bool,
}

/// `q` normalized; a zero-length or non-finite one (a degenerate, zero-scale transform)
/// counts as no rotation, so it never reaches the camera as NaN.
fn unit_or_identity(q: Quat) -> Quat {
    let len_sq = q.length_squared();
    if len_sq.is_finite() && len_sq > 1e-8 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

fn look_from(eye: Vec3, target: Vec3, fallback_forward: Vec3) -> Transform {
    if (target - eye).length_squared() < 1e-8 {
        return Transform::from_translation(eye).looking_to(fallback_forward, Vec3::Y);
    }
    Transform::from_translation(eye).looking_at(target, Vec3::Y)
}

pub fn live_sway_yaw(
    base_yaw: f32,
    framing: &PreviewFraming,
    auto_spin: f32,
    sway_phase: f32,
) -> f32 {
    if framing.first_person || auto_spin.abs() <= 1e-4 {
        base_yaw
    } else {
        base_yaw + PREVIEW_FOCUS_SWAY_DEG * sway_phase.sin()
    }
}

pub fn live_camera_target(
    framing: &PreviewFraming,
    view: OrbitView,
    frame: VehicleFrame,
    focus_node_local: Option<Vec3>,
    eye_node_local: Option<Vec3>,
    bounds_local: (Vec3, f32),
) -> LiveCameraTarget {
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
    let yaw = view.yaw_deg.to_radians();
    let pitch = view.pitch_deg.clamp(-85.0, 85.0).to_radians();
    let dist_local = match framing.distance {
        Some(d) => (d * per_m).max(0.02 * per_m),
        None => (2.6 / view.zoom.clamp(0.2, 10.0)).max(0.3) * bounds_local.1.max(1e-3),
    };
    let dir = Vec3::new(
        pitch.cos() * yaw.sin(),
        pitch.sin(),
        pitch.cos() * yaw.cos(),
    );
    let cam = frame.to_world(focus_local + dir * dist_local);
    LiveCameraTarget {
        transform: look_from(cam, focus, forward),
        focus,
        fov,
        first_person: false,
    }
}
pub fn ease_progress(t: f32) -> f32 {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        1.0
    };
    t * t * (3.0 - 2.0 * t)
}

pub fn blend_pose(from: Transform, to: Transform, e: f32) -> Transform {
    Transform {
        translation: from.translation.lerp(to.translation, e),
        rotation: match from.rotation.slerp(to.rotation, e) {
            q if q.is_finite() && q.length_squared() > 1e-8 => q.normalize(),
            _ => unit_or_identity(to.rotation),
        },
        scale: to.scale,
    }
}

pub fn screen_offset_yaw(vfov: f32, aspect: f32, ndc_x: f32) -> f32 {
    let half_h = (aspect.max(0.1) * (vfov * 0.5).tan()).max(0.0);
    (ndc_x * half_h).atan()
}

/// `tf` (at the eye, looking at `focus`) turned so `focus` shows `turn` radians right of
/// the screen's middle ([`screen_offset_yaw`]) at the middle's height, with the horizon
/// kept level: the camera stays upright (world Y up), so a pitched shot does not roll.
/// Turning about the camera's own Y would roll it whenever it looks up or down; turning
/// about world Y alone would drift the subject off the requested place when pitched.
pub fn offset_toward_screen_x(tf: Transform, focus: Vec3, turn: f32) -> Transform {
    let d = (focus - tf.translation).normalize_or_zero();
    let flat = Vec3::new(d.x, 0.0, d.z);
    if !turn.is_finite() || turn.abs() <= 1e-5 || flat.length_squared() < 1e-8 {
        return tf;
    }
    let (s, c) = turn.sin_cos();
    // The view's pitch puts the subject's height on the middle row: d.y = cos(turn) * sin(pitch).
    let sin_p = (d.y / c).clamp(-0.999, 0.999);
    let cos_p = (1.0 - sin_p * sin_p).sqrt();
    // Seen from above, the subject lies `alpha` from the view's heading toward its right.
    let alpha = s.atan2(c * cos_p);
    let heading = Quat::from_rotation_y(alpha) * flat.normalize();
    let forward = heading * cos_p + Vec3::Y * sin_p;
    Transform {
        translation: tf.translation,
        rotation: Transform::IDENTITY.looking_to(forward, Vec3::Y).rotation,
        scale: tf.scale,
    }
}

#[derive(Resource, Default)]
pub struct LiveVehicleCamera {
    key: Option<String>,
    from: Option<(Transform, f32)>,
    progress: f32,
    last_out: Option<(Transform, f32)>,
    sway_phase: f32,
    bounds: Option<(Entity, Vec3, f32)>,
    layer_set: bool,
}

impl LiveVehicleCamera {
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
        let out = (
            blend_pose(from_tf, to_tf, e),
            from_fov + (to_fov - from_fov) * e,
        );
        self.last_out = Some(out);
        Some(out)
    }

    pub fn has_shot(&self) -> bool {
        self.key.is_some()
    }
}
fn local_bounds(
    frame: VehicleFrame,
    root: Entity,
    children: &Query<&Children>,
    aabbs: &Query<(&GlobalTransform, &Aabb)>,
) -> Option<(Vec3, f32)> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for e in std::iter::once(root).chain(children.iter_descendants(root)) {
        let Ok((gt, aabb)) = aabbs.get(e) else {
            continue;
        };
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

/// The scene queries the live camera reads a vehicle's nodes and bounds through.
#[derive(SystemParam)]
pub struct VehicleNodes<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    transforms: Query<'w, 's, (&'static Transform, Option<&'static ChildOf>), Without<PlayerCamera>>,
    globals: Query<'w, 's, &'static GlobalTransform>,
    aabbs: Query<'w, 's, (&'static GlobalTransform, &'static Aabb)>,
}

impl VehicleNodes<'_, '_> {
    // drive_vehicles writes local transforms this Update. GlobalTransform still
    // describes the last rendered frame until PostUpdate propagates the tree.
    fn position_in_root(&self, root: Entity, mut node: Entity) -> Option<Vec3> {
        let mut point = Vec3::ZERO;
        while node != root {
            let (local, parent) = self.transforms.get(node).ok()?;
            point = local.transform_point(point);
            node = parent?.parent();
        }
        point.is_finite().then_some(point)
    }
}

pub fn live_vehicle_camera_system(
    time: Option<Res<Time<Real>>>,
    menus: Option<Res<CodemodUiMenusState>>,
    vehicles2d: Option<Res<CodemodVehiclesRenderState>>,
    mut cam_state: ResMut<LiveVehicleCamera>,
    mut layers: Option<ResMut<CameraLayerState>>,
    nodes: VehicleNodes,
    mut cams: Query<(&mut Transform, &Projection), With<PlayerCamera>>,
) {
    let shot = menus
        .as_deref()
        .and_then(CodemodUiMenusState::live_vehicle_preview);
    if shot.is_none() && !cam_state.has_shot() && cam_state.last_out.is_none() {
        if cam_state.layer_set {
            if let Some(l) = layers.as_deref_mut() {
                l.set_preview_fov(None);
                l.clear_layer(LAYER_OWNER, LAYER_NAME);
            }
            cam_state.layer_set = false;
        }
        return;
    }
    let Ok((mut cam_tf, projection)) = cams.single_mut() else {
        if let Some(l) = layers.as_deref_mut() {
            l.set_preview_fov(None);
            l.clear_layer(LAYER_OWNER, LAYER_NAME);
        }
        *cam_state = LiveVehicleCamera::default();
        return;
    };
    let dt = time.as_deref().map_or(0.0, |t| t.delta_secs().min(0.1));
    let (base_fov, aspect) = match projection {
        Projection::Perspective(p) => (p.fov, p.aspect_ratio),
        _ => (70f32.to_radians(), 16.0 / 9.0),
    };
    let base_fov = if base_fov.is_finite() && base_fov > 1e-3 {
        base_fov
    } else {
        70f32.to_radians()
    };

    let mut desired: Option<(String, Transform, f32)> = None;
    if let Some(shot) = shot {
        let token = shot.framing.vehicle.and_then(HandleToken::new);
        let vehicles = vehicles2d.as_deref();
        let root = token.and_then(|t| vehicles?.preview_target(t, None));
        if let Some((root, frame)) = root.and_then(|r| {
            nodes.transforms.get(r).ok()
                .map(|(tf, _)| (r, VehicleFrame::from_global(&GlobalTransform::from(*tf))))
        }) {
            let node_local = |name: &Option<String>| -> Option<Vec3> {
                let name = name.as_deref()?;
                let entity = vehicles?.preview_target(token?, Some(name))?;
                nodes.position_in_root(root, entity)
            };
            let focus_local = node_local(&shot.framing.focus_node);
            let eye_local = if shot.framing.first_person {
                node_local(&shot.framing.eye_node)
            } else {
                None
            };
            let cached = cam_state.bounds;
            let bounds = match cached {
                Some((r, c, rad)) if r == root => (c, rad),
                // Bounds come from one propagated snapshot, including its root.
                _ => match nodes.globals.get(root).ok().and_then(|gt| {
                    local_bounds(VehicleFrame::from_global(gt), root, &nodes.children, &nodes.aabbs)
                }) {
                    Some((c, rad)) => {
                        cam_state.bounds = Some((root, c, rad));
                        (c, rad)
                    }
                    None => (Vec3::ZERO, frame.metres_to_local(2.5)),
                },
            };
            if !shot.framing.first_person && shot.auto_spin_deg_per_sec.abs() > 1e-4 {
                cam_state.sway_phase =
                    (cam_state.sway_phase + LIVE_SWAY_RATE * dt) % std::f32::consts::TAU;
            }
            let yaw = live_sway_yaw(
                shot.yaw_deg,
                &shot.framing,
                shot.auto_spin_deg_per_sec,
                cam_state.sway_phase,
            );
            let target = live_camera_target(
                &shot.framing,
                OrbitView { yaw_deg: yaw, pitch_deg: shot.pitch_deg, zoom: shot.zoom },
                frame,
                focus_local,
                eye_local,
                bounds,
            );
            let turn = screen_offset_yaw(target.fov, aspect, shot.screen_x_ndc);
            let tf = offset_toward_screen_x(target.transform, target.focus, turn);
            if tf.translation.is_finite() && tf.rotation.is_finite() && target.focus.is_finite() {
                desired = Some((shot.key, tf, target.fov));
            }
        }
    }
    if desired.is_none() {
        cam_state.bounds = None;
    }

    let normal = (*cam_tf, base_fov);
    let out = cam_state.step(
        dt,
        normal,
        desired.as_ref().map(|(k, t, f)| (k.as_str(), *t, *f)),
    );
    match out {
        Some((pose, fov)) => {
            *cam_tf = pose;
            let holding = cam_state.has_shot();
            if let Some(l) = layers.as_deref_mut() {
                l.set_layer(
                    LAYER_OWNER,
                    LAYER_NAME,
                    CameraLayerSpec {
                        priority: i32::MAX,
                        lock_player_movement: holding,
                        body_visibility: if holding {
                            BodyVisibility::HideAll
                        } else {
                            BodyVisibility::Inherit
                        },
                        ..Default::default()
                    },
                );
                l.set_preview_fov(Some(fov));
                cam_state.layer_set = true;
            }
        }
        None => {
            if cam_state.layer_set {
                if let Some(l) = layers.as_deref_mut() {
                    l.set_preview_fov(None);
                    l.clear_layer(LAYER_OWNER, LAYER_NAME);
                }
                cam_state.layer_set = false;
            }
        }
    }
}

/// Drops the shot and its camera layer (movement lock, hidden body) when the game leaves
/// Playing: the live camera is a menu's view of the world and runs only while playing,
/// so a pause menu, a dialogue or a loading screen gets the normal camera back.
pub fn reset_live_vehicle_camera(
    mut cam_state: ResMut<LiveVehicleCamera>,
    mut layers: Option<ResMut<CameraLayerState>>,
) {
    if cam_state.layer_set {
        if let Some(l) = layers.as_deref_mut() {
            l.set_preview_fov(None);
            l.clear_layer(LAYER_OWNER, LAYER_NAME);
        }
    }
    *cam_state = LiveVehicleCamera::default();
}

// Observe the camera after the zoom and cosmetic systems have written its projection.
fn report_settled_preview(
    state: Res<LiveVehicleCamera>,
    cameras: Query<&Projection, With<PlayerCamera>>,
    mut settled: Local<bool>,
) {
    let was_settled = *settled;
    *settled = state.has_shot() && state.progress >= 1.0;
    if *settled && !was_settled {
        if let Ok(Projection::Perspective(p)) = cameras.single() {
            info!("vehicle preview settled at {:.1} degrees vertical FOV, near {:.2}", p.fov.to_degrees(), p.near);
        }
    }
}

/// The live vehicle camera: after the normal camera is placed, while playing only.
pub fn install(app: &mut App) {
    app.init_resource::<LiveVehicleCamera>()
        .add_systems(Last, report_settled_preview)
        .add_systems(
            Update,
            live_vehicle_camera_system
                .after(nvf_play::PlaySet::Ui)
                .after(crate::codemod_vehicles::drive_vehicles)
                .before(nvf_play::PlaySet::Sync)
                .after(nvf_play::control::place_camera)
                .run_if(in_state(nvf_play::PlayState::Playing)),
        )
        .add_systems(OnExit(nvf_play::PlayState::Playing), reset_live_vehicle_camera);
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
    fn whole_vehicle_shot_uses_bounds_and_zoom() {
        let f = car_frame();
        let framing = PreviewFraming {
            vehicle: Some(9),
            ..Default::default()
        };
        let centre = Vec3::new(0.1, 0.8, 0.0);
        let t = live_camera_target(
            &framing,
            OrbitView { yaw_deg: 32.0, pitch_deg: 12.0, zoom: 0.92 },
            f,
            None,
            None,
            (centre, 2.5),
        );
        let focus = f.to_world(centre);
        assert!(close(t.focus, focus, 1e-3));
        let want = (2.6 / 0.92) * 2.5 * 70.0;
        assert!(((t.transform.translation - focus).length() - want).abs() < 1e-1);
        assert!(
            t.transform.translation.y > focus.y,
            "pitch 12 looks down from above"
        );
    }

    #[test]
    fn screen_offset_puts_subject_at_requested_x() {
        assert_eq!(screen_offset_yaw(0.7, 1.77, 0.0), 0.0);
        let vfov = 38f32.to_radians();
        let aspect = 16.0 / 9.0;
        let turn = screen_offset_yaw(vfov, aspect, 0.45);
        assert!(turn > 0.0);
        // Level and pitched shots (jojokengly's review of #8895: the code turned about the
        // camera's own Y, the test about world Y; the two agreed only at 0 pitch).
        for eye in [Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 6.0, 8.0), Vec3::new(3.0, -4.0, 9.0)] {
            let cam = Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y);
            let turned = offset_toward_screen_x(cam, Vec3::ZERO, turn);
            let local = turned.rotation.inverse() * (Vec3::ZERO - turned.translation);
            let ndc_x = (local.x / -local.z) / (aspect * (vfov * 0.5).tan());
            assert!((ndc_x - 0.45).abs() < 1e-4, "{eye}: {ndc_x}");
            assert!(local.y.abs() / -local.z < 1e-4, "{eye}: the subject stays on the middle row");
            let right = turned.rotation * Vec3::X;
            assert!(right.y.abs() < 1e-4, "{eye}: the horizon stays level (right {right})");
        }
    }

    /// The old turn about the camera's own Y rolled a pitched shot; the new one keeps it level.
    #[test]
    fn camera_local_turn_rolls_a_pitched_shot() {
        let cam = Transform::from_translation(Vec3::new(0.0, 6.0, 8.0)).looking_at(Vec3::ZERO, Vec3::Y);
        let old = cam.rotation * Quat::from_rotation_y(0.4);
        assert!((old * Vec3::X).y.abs() > 0.1);
        let new = offset_toward_screen_x(cam, Vec3::ZERO, 0.4).rotation;
        assert!((new * Vec3::X).y.abs() < 1e-4);
    }

    #[test]
    fn degenerate_transforms_give_no_nan() {
        let zero = GlobalTransform::from(Transform::from_scale(Vec3::ZERO));
        let f = VehicleFrame::from_global(&zero);
        assert!(f.rotation.is_finite() && f.rotation.is_normalized());
        let bad = Transform { rotation: Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0), ..default() };
        let to = Transform::from_xyz(1.0, 2.0, 3.0);
        let b = blend_pose(bad, to, 0.5);
        assert!(b.rotation.is_finite() && b.rotation.is_normalized(), "{:?}", b.rotation);
    }

    /// Outside Playing the live camera neither runs nor keeps its layer: leaving Playing
    /// drops the movement lock and the hidden body, and nothing puts them back.
    #[test]
    fn leaving_playing_drops_the_live_camera_layer() {
        use bevy::state::app::StatesPlugin;
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<nvf_play::PlayState>()
            .init_resource::<CameraLayerState>();
        install(&mut app);
        app.world_mut().spawn((
            PlayerCamera,
            Transform::default(),
            Projection::Perspective(PerspectiveProjection::default()),
        ));
        app.update();
        // A shot easing out (its panel just closed) holds the layer.
        {
            let mut cam = app.world_mut().resource_mut::<LiveVehicleCamera>();
            cam.key = Some("shot".into());
            cam.last_out = Some((Transform::from_xyz(5.0, 1.0, 0.0), 1.0));
            cam.from = cam.last_out;
        }
        app.update();
        assert!(!app.world().resource::<CameraLayerState>().is_empty(), "the shot set its layer");
        app.world_mut()
            .resource_mut::<NextState<nvf_play::PlayState>>()
            .set(nvf_play::PlayState::Menu);
        app.update();
        app.update();
        let layers = app.world().resource::<CameraLayerState>();
        assert!(layers.is_empty(), "the live camera's layer is gone outside Playing");
        assert!(!layers.locks_player_movement());
        let cam = app.world().resource::<LiveVehicleCamera>();
        assert!(!cam.has_shot() && cam.last_out.is_none());
    }
}
