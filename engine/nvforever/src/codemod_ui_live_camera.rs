//! Frame a spawned vehicle after the normal camera has been placed.
use bevy::camera::primitives::Aabb;
use bevy::prelude::*;
use bevy::ui::{CalculatedClip, ComputedUiRenderTargetInfo, UiGlobalTransform};
use fnv_codemod::phase3f::PreviewFraming;
use nvf_play::PlayerCamera;
use nvf_codemods::codemod_p2a::fnv_codemod;
use nvf_codemods::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_codemods::codemod_p2b::{BodyVisibility, CameraLayerSpec, CameraLayerState};

use bevy::ecs::system::SystemParam;

use crate::codemod_ui_menus::{
    CodemodUiMenusState, LivePreviewArea, OrbitView, PREVIEW_FOCUS_SWAY_DEG, VEHICLE_UNITS_PER_METRE,
    preview_projection_params,
};
use crate::codemod_vehicles::CodemodVehiclesRenderState;

pub const LIVE_CAMERA_EASE_SECS: f32 = 0.4;
const LIVE_SWAY_RATE: f32 = 0.8;
const LAYER_OWNER: &str = "engine:vehicle-preview";
const LAYER_NAME: &str = "live-camera";
/// [design] Share of the preview area a fitted vehicle may fill.
const FIT_MARGIN: f32 = 0.9;
/// [design] Nearest a fitted shot lets a corner of the vehicle come to the camera (game units).
const FIT_NEAR: f32 = 35.0;

/// The part of the screen the vehicle shows in: centre and half size in NDC (-1 left and
/// bottom .. 1 right and top).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenArea {
    pub center: Vec2,
    pub half: Vec2,
}

impl ScreenArea {
    pub const FULL: Self = Self { center: Vec2::ZERO, half: Vec2::ONE };

    /// From a rectangle in pixels, cut to the screen. `None` when nothing of it shows.
    pub fn from_pixels(area: Rect, screen: Vec2) -> Option<Self> {
        let r = area.intersect(Rect::from_corners(Vec2::ZERO, screen));
        if !(r.width() >= 1.0 && r.height() >= 1.0) || !screen.is_finite() {
            return None;
        }
        let mid = r.center() / screen;
        Some(Self {
            center: Vec2::new(mid.x * 2.0 - 1.0, 1.0 - mid.y * 2.0),
            half: r.size() / screen,
        })
    }

    /// The part of a laid-out node its panel lets show. `None` before the first layout.
    fn of_node(
        node: &ComputedNode,
        at: &UiGlobalTransform,
        target: &ComputedUiRenderTargetInfo,
        clip: Option<&CalculatedClip>,
    ) -> Option<Self> {
        let mut area = Rect::from_center_size(at.translation, node.size());
        if let Some(clip) = clip {
            for c in clip.rects()? {
                let back = c.world_to_clip_local.inverse();
                area = area.intersect(Rect::from_corners(
                    back.transform_point2(c.rect.min),
                    back.transform_point2(c.rect.max),
                ));
            }
        }
        Self::from_pixels(area, target.physical_size().as_vec2())
    }
}

/// A vehicle's bounding box in its own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalBounds {
    pub center: Vec3,
    pub half: Vec3,
}

impl LocalBounds {
    fn corners(self) -> [Vec3; 8] {
        box_corners(self.center, self.half)
    }
}

fn box_corners(center: Vec3, half: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| {
        let s = Vec3::new(
            if i & 1 == 0 { -1.0 } else { 1.0 },
            if i & 2 == 0 { -1.0 } else { 1.0 },
            if i & 4 == 0 { -1.0 } else { 1.0 },
        );
        center + half * s
    })
}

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
        metres * VEHICLE_UNITS_PER_METRE / self.scale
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

/// How far the slow sway may turn a shot either way (degrees).
pub fn live_sway_max(framing: &PreviewFraming, auto_spin: f32) -> f32 {
    if framing.first_person || auto_spin.abs() <= 1e-4 {
        0.0
    } else {
        PREVIEW_FOCUS_SWAY_DEG
    }
}

/// Unit vector from the focus to an orbiting camera, in the vehicle's own space.
fn orbit_dir(yaw_deg: f32, pitch_deg: f32) -> Vec3 {
    let yaw = yaw_deg.to_radians();
    let pitch = pitch_deg.clamp(-85.0, 85.0).to_radians();
    Vec3::new(
        pitch.cos() * yaw.sin(),
        pitch.sin(),
        pitch.cos() * yaw.cos(),
    )
}

/// The least distance along `dir` (unit, focus to camera) at which every corner shows inside
/// `area` with the focus at its centre. `tan` is the tangent of half the horizontal and
/// vertical fields of view.
fn fit_distance(
    corners: [Vec3; 8],
    focus: Vec3,
    dir: Vec3,
    forward: Vec3,
    tan: Vec2,
    area: ScreenArea,
) -> f32 {
    // The camera's turn depends on the direction to the focus only, not on the distance.
    let tf = offset_toward_screen(look_from(focus + dir, focus, forward), focus, area.center * tan);
    let back = tf.rotation.inverse();
    let ray = back * -dir;
    let depth = (-ray.z).max(1e-3);
    let low = (area.center - area.half * FIT_MARGIN) * tan;
    let high = (area.center + area.half * FIT_MARGIN) * tan;
    // How much room each side gains per unit of distance. A steep view cannot always put the
    // focus at the centre, so keep a share of the usual room.
    let least = (area.half * FIT_MARGIN * tan * depth * 0.25).max(Vec2::splat(1e-4));
    let room_low = (ray.truncate() - low * depth).max(least);
    let room_high = (high * depth - ray.truncate()).max(least);
    let mut distance = 0.0f32;
    for corner in corners {
        let q = back * (corner - focus);
        distance = distance
            .max(((q.truncate() + high * q.z) / room_high).max_element())
            .max(((-q.truncate() - low * q.z) / room_low).max_element())
            .max((q.z + FIT_NEAR) / depth);
    }
    distance
}

/// What one shot is made from. `view` has the widget's own angles, `sway_deg` is how far the
/// sway has turned it now and `sway_max_deg` how far it can, so a fitted distance is steady.
#[derive(Clone, Copy, Debug)]
pub struct ShotInput<'a> {
    pub framing: &'a PreviewFraming,
    pub view: OrbitView,
    pub sway_deg: f32,
    pub sway_max_deg: f32,
    pub frame: VehicleFrame,
    pub focus_node_local: Option<Vec3>,
    pub eye_node_local: Option<Vec3>,
    pub bounds: LocalBounds,
    pub area: ScreenArea,
    pub aspect: f32,
}

pub fn live_camera_target(input: &ShotInput) -> LiveCameraTarget {
    let ShotInput { framing, view, frame, bounds, area, .. } = *input;
    let per_m = frame.metres_to_local(1.0);
    let (fov, _) = preview_projection_params(framing);
    let focus_local = match input.focus_node_local {
        Some(p) => p + Vec3::from_array(framing.focus_offset) * per_m,
        None => bounds.center,
    };
    let focus = frame.to_world(focus_local);
    let forward = frame.rotation * Vec3::NEG_Z;
    let tan_v = (fov * 0.5).tan();
    let tan = Vec2::new(tan_v * input.aspect.max(0.1), tan_v);
    let aim = area.center * tan;
    if framing.first_person {
        if let Some(eye) = input.eye_node_local {
            let eye_world = frame.to_world(eye + Vec3::from_array(framing.eye_offset) * per_m);
            let tf = look_from(eye_world, focus, forward);
            return LiveCameraTarget {
                // A seated view keeps its own height of gaze.
                transform: offset_toward_screen(tf, focus, Vec2::new(aim.x, 0.0)),
                focus,
                fov,
                first_person: true,
            };
        }
    }
    let world_dir = |sway: f32| frame.rotation * orbit_dir(view.yaw_deg + sway, view.pitch_deg);
    let zoom = view.zoom.clamp(0.2, 10.0);
    let distance = if let Some(d) = framing.distance {
        d.max(0.02) * per_m * frame.scale
    } else if input.focus_node_local.is_some() {
        // A close-up of one part: the vehicle around it may run off the area.
        (2.6 / zoom).max(0.3) * bounds.half.length() * frame.scale
    } else {
        let corners = bounds.corners().map(|c| frame.to_world(c));
        let fit = [-input.sway_max_deg, 0.0, input.sway_max_deg]
            .map(|sway| fit_distance(corners, focus, world_dir(sway), forward, tan, area))
            .into_iter()
            .fold(0.0, f32::max);
        fit / zoom
    };
    let cam = focus + world_dir(input.sway_deg) * distance;
    LiveCameraTarget {
        transform: offset_toward_screen(look_from(cam, focus, forward), focus, aim),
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

/// `tf` (at the eye, looking at `focus`) turned so `focus` shows at `aim`, the tangents of
/// its angles right of and above the screen's middle, with the horizon kept level: the
/// camera stays upright (world Y up), so a pitched shot does not roll. Turning about the
/// camera's own axes would roll it whenever it looks up or down.
pub fn offset_toward_screen(tf: Transform, focus: Vec3, aim: Vec2) -> Transform {
    let d = (focus - tf.translation).normalize_or_zero();
    let flat = Vec2::new(d.x, d.z);
    if !aim.is_finite() || aim.length_squared() <= 1e-10 || flat.length_squared() < 1e-8 {
        return tf;
    }
    let v = aim.extend(-1.0).normalize();
    // Pitch first, so the ray through `aim` has the focus's height: v.y cos(p) + v.z sin(p) = d.y.
    let reach = v.y.hypot(v.z);
    let pitch = (d.y / reach).clamp(-0.999, 0.999).asin() - v.y.atan2(-v.z);
    let pitched = Quat::from_rotation_x(pitch) * v;
    // Then the heading that brings that ray onto the focus, seen from above.
    let yaw = d.x.atan2(d.z) - pitched.x.atan2(pitched.z);
    Transform {
        translation: tf.translation,
        rotation: Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch),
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
    bounds: Option<(Entity, LocalBounds)>,
    /// The last laid-out area, kept over the frame in which a panel is rebuilt.
    area: Option<ScreenArea>,
    layer_set: bool,
    /// The game's own camera under the shot, as it was placed in the last frame the shot
    /// was drawn over it.
    placed: Option<Transform>,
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

    /// The game's own camera of the last frame while a shot is drawn over it.
    pub fn placed_camera(&self) -> Option<Transform> {
        self.placed
    }

    /// A shot at `pose`, as the last frame left it.
    #[cfg(test)]
    pub(crate) fn show_for_test(&mut self, pose: Transform) {
        self.key = Some("shot".into());
        self.last_out = Some((pose, 1.0));
        self.from = self.last_out;
    }
}
fn local_bounds(
    frame: VehicleFrame,
    root: Entity,
    children: &Query<&Children>,
    aabbs: &Query<(&GlobalTransform, &Aabb)>,
) -> Option<LocalBounds> {
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for e in std::iter::once(root).chain(children.iter_descendants(root)) {
        let Ok((gt, aabb)) = aabbs.get(e) else {
            continue;
        };
        for corner in box_corners(aabb.center.into(), aabb.half_extents.into()) {
            let l = frame.to_local(gt.transform_point(corner));
            if l.is_finite() {
                min = min.min(l);
                max = max.max(l);
            }
        }
    }
    if !min.is_finite() || !max.is_finite() {
        return None;
    }
    Some(LocalBounds { center: (min + max) * 0.5, half: ((max - min) * 0.5).max(Vec3::splat(1e-3)) })
}

type AreaNode = (
    &'static LivePreviewArea,
    &'static ComputedNode,
    &'static UiGlobalTransform,
    &'static ComputedUiRenderTargetInfo,
    Option<&'static CalculatedClip>,
);

/// The scene queries the live camera reads a vehicle's nodes and bounds through, and the
/// menu nodes it shows in.
#[derive(SystemParam)]
pub struct VehicleNodes<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    transforms: Query<'w, 's, (&'static Transform, Option<&'static ChildOf>), Without<PlayerCamera>>,
    globals: Query<'w, 's, &'static GlobalTransform>,
    aabbs: Query<'w, 's, (&'static GlobalTransform, &'static Aabb)>,
    areas: Query<'w, 's, AreaNode>,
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
    // Releasing a vehicle leaves its widget in place. Keep looking until a root is ready.
    let shot = menus.as_deref().and_then(|menus| {
        let vehicles = vehicles2d.as_deref()?;
        menus.live_vehicle_previews().find_map(|shot| {
            let token = HandleToken::new(shot.framing.vehicle?)?;
            let root = vehicles.preview_target(token, None)?;
            let (tf, _) = nodes.transforms.get(root).ok()?;
            Some((shot, token, root, *tf))
        })
    });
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
    if let Some((shot, token, root, root_tf)) = shot {
        let frame = VehicleFrame::from_global(&GlobalTransform::from(root_tf));
        let node_local = |name: &Option<String>| -> Option<Vec3> {
            let name = name.as_deref()?;
            let entity = vehicles2d.as_deref()?.preview_target(token, Some(name))?;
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
            Some((r, b)) if r == root => b,
            // Bounds come from one propagated snapshot, including its root.
            _ => match nodes.globals.get(root).ok().and_then(|gt| {
                local_bounds(VehicleFrame::from_global(gt), root, &nodes.children, &nodes.aabbs)
            }) {
                Some(b) => {
                    cam_state.bounds = Some((root, b));
                    b
                }
                None => LocalBounds {
                    center: Vec3::ZERO,
                    half: Vec3::splat(frame.metres_to_local(1.5)),
                },
            },
        };
        let laid_out = nodes.areas.iter().find(|(a, ..)| a.shows(&shot))
            .and_then(|(_, node, at, target, clip)| ScreenArea::of_node(node, at, target, clip));
        cam_state.area = laid_out.or(cam_state.area);
        if !shot.framing.first_person && shot.auto_spin_deg_per_sec.abs() > 1e-4 {
            cam_state.sway_phase =
                (cam_state.sway_phase + LIVE_SWAY_RATE * dt) % std::f32::consts::TAU;
        }
        let sway_max_deg = live_sway_max(&shot.framing, shot.auto_spin_deg_per_sec);
        let target = live_camera_target(&ShotInput {
            framing: &shot.framing,
            view: OrbitView { yaw_deg: shot.yaw_deg, pitch_deg: shot.pitch_deg, zoom: shot.zoom },
            sway_deg: sway_max_deg * cam_state.sway_phase.sin(),
            sway_max_deg,
            frame,
            focus_node_local: focus_local,
            eye_node_local: eye_local,
            bounds,
            area: cam_state.area.unwrap_or(ScreenArea::FULL),
            aspect,
        });
        let tf = target.transform;
        if tf.translation.is_finite() && tf.rotation.is_finite() && target.focus.is_finite() {
            desired = Some((shot.key, tf, target.fov));
        }
    }
    if desired.is_none() {
        cam_state.bounds = None;
        cam_state.area = None;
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
            cam_state.placed = Some(normal.0);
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
            cam_state.placed = None;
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
/// so a pause menu, a dialogue or a loading screen gets the normal camera back. The same
/// while the player is dead or knocked down ([`fall_has_camera`]).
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

/// The death camera or the player's knockdown has the camera. The game runs on behind a
/// modal panel, so either can start with a live view open: it wins, and needs the body shown.
fn fall_has_camera(
    death: Option<Res<crate::death_cam::DeathCam>>,
    knockdown: Option<Res<crate::player_knockdown::PlayerKnockdown>>,
) -> bool {
    death.is_some_and(|d| d.down()) || knockdown.is_some_and(|k| k.active())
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

/// The live vehicle camera: after the normal camera is placed, while playing only, and not
/// while the player is dead or knocked down. A fall is noticed first (`watch`), then the shot
/// is dropped, before the body and the camera are placed. The falls' cameras (`follow`) are
/// placed before the live view's turn, which it then does not take.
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
                .after(crate::death_cam::follow)
                .after(crate::player_knockdown::follow)
                .run_if(in_state(nvf_play::PlayState::Playing))
                .run_if(not(fall_has_camera)),
        )
        .add_systems(
            Update,
            reset_live_vehicle_camera
                .after(crate::death_cam::watch)
                .after(crate::player_knockdown::watch)
                .before(nvf_play::player::BodySet)
                .run_if(fall_has_camera),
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

    fn car_bounds() -> LocalBounds {
        LocalBounds { center: Vec3::new(0.1, 0.8, 0.0), half: Vec3::new(1.1, 0.9, 2.5) }
    }

    fn input(framing: &PreviewFraming, view: OrbitView, area: ScreenArea, aspect: f32) -> ShotInput<'_> {
        ShotInput {
            framing,
            view,
            sway_deg: 0.0,
            sway_max_deg: 0.0,
            frame: car_frame(),
            focus_node_local: None,
            eye_node_local: None,
            bounds: car_bounds(),
            area,
            aspect,
        }
    }

    fn whole_vehicle() -> PreviewFraming {
        PreviewFraming { vehicle: Some(9), ..Default::default() }
    }

    fn far(t: &LiveCameraTarget) -> f32 {
        (t.transform.translation - t.focus).length()
    }

    /// Every corner of the box shows inside the area, at a useful size and with a level horizon.
    fn assert_fits(i: &ShotInput) {
        let t = live_camera_target(i);
        let tan_v = (t.fov * 0.5).tan();
        let tan = Vec2::new(tan_v * i.aspect, tan_v);
        let (mut min, mut max) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        for c in i.bounds.corners() {
            let p = t.transform.rotation.inverse() * (i.frame.to_world(c) - t.transform.translation);
            assert!(p.z < 0.0, "a corner behind the camera: {p}");
            let ndc = p.truncate() / -p.z / tan;
            min = min.min(ndc);
            max = max.max(ndc);
        }
        let (low, high) = (i.area.center - i.area.half, i.area.center + i.area.half);
        assert!(min.cmpge(low).all() && max.cmple(high).all(), "{min} {max} outside {low} {high}: {i:?}");
        let share = (max - min) / (i.area.half * 2.0);
        assert!(share.max_element() > 0.5, "too far off: {share}: {i:?}");
        assert!((t.transform.rotation * Vec3::X).y.abs() < 1e-4, "the horizon stays level");
    }

    const WINDOWS: [Vec2; 3] = [Vec2::new(1920.0, 1080.0), Vec2::new(1024.0, 768.0), Vec2::new(2560.0, 1080.0)];

    /// A full-width and a right-hand split column, a carousel's box and the whole screen.
    fn areas(w: Vec2) -> [ScreenArea; 4] {
        let area = |x0: f32, y0: f32, x1: f32, y1: f32| {
            ScreenArea::from_pixels(Rect::new(x0 * w.x, y0 * w.y, x1 * w.x, y1 * w.y), w).unwrap()
        };
        [area(0.45, 0.07, 1.0, 0.72), area(0.835, 0.1, 1.0, 1.0), area(0.27, 0.26, 0.73, 0.65), ScreenArea::FULL]
    }

    #[test]
    fn whole_vehicle_fits_split_and_carousel_areas_on_every_window() {
        let framing = whole_vehicle();
        for window in WINDOWS {
            for area in areas(window) {
                for (yaw_deg, pitch_deg) in [(32.0, 12.0), (0.0, 0.0), (90.0, 0.0), (200.0, -30.0), (140.0, 55.0)] {
                    let view = OrbitView { yaw_deg, pitch_deg, zoom: 1.0 };
                    let mut shot = input(&framing, view, area, window.x / window.y);
                    assert_fits(&shot);
                    // A long thin one, and one built in game units.
                    shot.bounds = LocalBounds { center: Vec3::ZERO, half: Vec3::new(0.2, 0.2, 6.0) };
                    assert_fits(&shot);
                    shot.frame.scale = 1.0;
                    shot.bounds = LocalBounds { center: Vec3::new(0.0, 24.0, 0.0), half: Vec3::new(60.0, 24.0, 44.0) };
                    assert_fits(&shot);
                }
            }
        }
    }

    #[test]
    fn fitted_distance_is_steady_and_holds_over_the_sway() {
        let framing = whole_vehicle();
        let view = OrbitView { yaw_deg: 60.0, pitch_deg: 12.0, zoom: 1.0 };
        let mut shot = input(&framing, view, areas(WINDOWS[0])[0], 16.0 / 9.0);
        shot.sway_max_deg = live_sway_max(&framing, 5.0);
        let still = far(&live_camera_target(&shot));
        for i in -4..=4 {
            shot.sway_deg = shot.sway_max_deg * i as f32 / 4.0;
            assert_fits(&shot);
            assert!((far(&live_camera_target(&shot)) - still).abs() < 1e-2);
        }
    }

    #[test]
    fn zoom_divides_the_fitted_distance_and_other_framings_keep_theirs() {
        let view = |zoom| OrbitView { yaw_deg: 32.0, pitch_deg: 12.0, zoom };
        for area in areas(WINDOWS[0]) {
            let framing = whole_vehicle();
            let fitted = far(&live_camera_target(&input(&framing, view(1.0), area, 1.6)));
            let zoomed = far(&live_camera_target(&input(&framing, view(2.0), area, 1.6)));
            assert!((zoomed - fitted / 2.0).abs() < 1e-1, "{zoomed} against {fitted}");
            let given = PreviewFraming { distance: Some(3.0), fov_deg: Some(50.0), ..whole_vehicle() };
            for zoom in [0.5, 2.0] {
                let t = live_camera_target(&input(&given, view(zoom), area, 1.6));
                assert!((far(&t) - 210.0).abs() < 1e-1, "{}", far(&t));
                assert!((t.fov - 50f32.to_radians()).abs() < 1e-6);
            }
            // A close-up of one part stays 2.6 bounding radii off.
            let mut part = input(&framing, view(2.0), area, 1.6);
            part.focus_node_local = Some(Vec3::new(0.0, 1.0, -2.0));
            let want = 1.3 * car_bounds().half.length() * 70.0;
            assert!((far(&live_camera_target(&part)) - want).abs() < 1e-1);
        }
    }

    #[test]
    fn area_from_pixels_is_cut_to_the_screen() {
        let screen = Vec2::new(1000.0, 500.0);
        let area = |x0, y0, x1, y1| ScreenArea::from_pixels(Rect::new(x0, y0, x1, y1), screen);
        assert_eq!(area(0.0, 0.0, 1000.0, 500.0), Some(ScreenArea::FULL));
        let b = area(700.0, 50.0, 1100.0, 150.0).unwrap();
        assert!((b.center - Vec2::new(0.7, 0.6)).length() < 1e-5, "{:?}", b.center);
        assert!((b.half - Vec2::new(0.3, 0.2)).length() < 1e-5, "{:?}", b.half);
        assert_eq!(area(500.0, 250.0, 500.0, 250.0), None);
        assert_eq!(area(2000.0, 250.0, 2010.0, 260.0), None);
        assert_eq!(ScreenArea::from_pixels(Rect::new(0.0, 0.0, 9.0, 9.0), Vec2::ZERO), None);
    }

    #[test]
    fn aim_puts_the_focus_at_the_requested_place() {
        let tan_v = (38f32.to_radians() * 0.5).tan();
        let tan = Vec2::new(tan_v * 16.0 / 9.0, tan_v);
        // Level and pitched shots (jojokengly's review of #8895: turning about the camera's
        // own Y rolls a pitched one).
        for ndc in [Vec2::new(0.45, 0.0), Vec2::new(0.0, 0.3), Vec2::new(-0.4, -0.25)] {
            for eye in [Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 6.0, 8.0), Vec3::new(3.0, -4.0, 9.0)] {
                let cam = Transform::from_translation(eye).looking_at(Vec3::ZERO, Vec3::Y);
                let turned = offset_toward_screen(cam, Vec3::ZERO, ndc * tan);
                let local = turned.rotation.inverse() * (Vec3::ZERO - turned.translation);
                let got = local.truncate() / -local.z / tan;
                assert!((got - ndc).length() < 1e-4, "{eye} {ndc}: {got}");
                let right = turned.rotation * Vec3::X;
                assert!(right.y.abs() < 1e-4, "{eye}: the horizon stays level (right {right})");
            }
        }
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

    /// Dead with a live view open: the shot and its layer go, and the camera is left as the
    /// game placed it for the death camera.
    #[test]
    fn the_death_camera_drops_the_live_shot() {
        use bevy::state::app::StatesPlugin;
        let (eye, shot) = (Transform::from_xyz(1.0, 2.0, 3.0), Transform::from_xyz(5.0, 1.0, 0.0));
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<nvf_play::PlayState>()
            .init_resource::<CameraLayerState>()
            .init_resource::<crate::death_cam::DeathCam>();
        install(&mut app);
        let place = move |mut cams: Query<&mut Transform, With<PlayerCamera>>| *cams.single_mut().unwrap() = eye;
        app.add_systems(Update, place.in_set(nvf_play::player::BodySet).before(live_vehicle_camera_system));
        let camera = app
            .world_mut()
            .spawn((PlayerCamera, eye, Projection::Perspective(PerspectiveProjection::default())))
            .id();
        app.update();
        app.world_mut().resource_mut::<LiveVehicleCamera>().show_for_test(shot);
        app.update();
        assert_ne!(*app.world().get::<Transform>(camera).unwrap(), eye, "the shot is drawn");
        assert!(!app.world().resource::<CameraLayerState>().is_empty());

        // The panel still asks for its shot.
        app.world_mut().resource_mut::<LiveVehicleCamera>().show_for_test(shot);
        app.insert_resource(crate::death_cam::DeathCam::down_for_test());
        for _ in 0..2 {
            app.update();
            assert_eq!(*app.world().get::<Transform>(camera).unwrap(), eye);
            let layers = app.world().resource::<CameraLayerState>();
            assert!(layers.is_empty() && !layers.locks_player_movement());
            assert_eq!(layers.resolved_body_visibility(), BodyVisibility::Inherit);
            assert!(!app.world().resource::<LiveVehicleCamera>().has_shot());
        }
    }
}
