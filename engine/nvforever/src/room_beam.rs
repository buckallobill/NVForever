//! Window-ray card replacements [design, #4698; docs/design/room-beams.md].

use crate::emittance::EmittanceState;
#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
use crate::emittance::RoomRayEmittance;
use crate::fly::FlyCam;
use crate::graphics::Graphics;
use crate::rooms::RoomHidden;
use crate::sky::SkyState;
use crate::world::Streamer;
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::VisibilitySystems;
use bevy::math::Affine3A;
use bevy::prelude::*;
use bevy::render::extract_component::{ExtractComponent, ExtractComponentPlugin};
use bevy::render::render_resource::ShaderType;
use bevy::tasks::{futures::check_ready, AsyncComputeTaskPool, Task, TaskPool};
use nvf_assets::room_rays::{ray_shapes, RayBeam, RayShape};
use nvf_assets::GameData;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Weak};

/// The fitted prototype look: separate shafts with no brightness boost.
const PEAK: f32 = 0.20;
const PHASE_CAP: f32 = 1.6;
const PHASE_G: f32 = 0.4;
const NEAR_FADE: f32 = 96.0;
/// The share of a shaft's length over which its density rises smoothly (a smoothstep) from zero
/// at the bright end to full [design, docs/design/room-beams.md "Start fade"]: the game places
/// some ray models with their bright end against a wall or ceiling beside the window, and the
/// part pressed there would otherwise be the shaft's brightest. 0 gives no fade.
const START_FADE: f32 = 0.25;
/// Dev aids (debug and `dev-aids` builds) overriding [`START_FADE`] (0 to 0.9), [`PEAK`] (0 to
/// 4) and [`NEAR_FADE`] (0 to 4096 units; 0 turns the near fade off).
#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
const START_FADE_AID: &str = "NVF_PLAY_DEBUG_ROOM_BEAM_START_FADE";
#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
const PEAK_AID: &str = "NVF_PLAY_DEBUG_ROOM_BEAM_PEAK";
#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
const NEAR_FADE_AID: &str = "NVF_PLAY_DEBUG_ROOM_BEAM_NEAR_FADE";
const MIN_ASPECT: f32 = 0.35;
const AMBIENT_SHARE: f32 = 0.30;
/// Keep upload and overdraw bounded [design, #4698].
const MAX_SHAFTS: usize = 48;
/// The Interior light beams row's choices, in its order: Off (the original's ray cards), then
/// High (`Graphics::interior_beams`; settings.rs).
pub const INTERIOR_BEAMS_CHOICES: [&str; 2] = ["Off", "High"];

/// Static ray-card metadata. The fit and the render buffers are prepared on demand.
#[derive(Component)]
pub(crate) struct RaySource {
    #[cfg(any(test, debug_assertions, feature = "dev-aids"))]
    pub reference: u32,
    pub cell: u32,
    pub xemi: Option<u32>,
    pub path: Arc<str>,
    pub block: u32,
}

#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
pub(crate) fn eligible(beam: Result<RayBeam, &'static str>, source: Option<RoomRayEmittance>) -> Result<RayBeam, &'static str> {
    match source {
        Some(RoomRayEmittance::Daylight) => (),
        Some(RoomRayEmittance::OtherRegion) => return Err("not a daylight region"),
        Some(RoomRayEmittance::Light) => return Err("light-backed XEMI"),
        None => return Err("unresolved XEMI"),
    }
    let beam = beam?;
    if !beam.is_long() {
        return Err("too short");
    }
    Ok(beam)
}

/// One beam on the GPU (room_beam.wesl `Beam`), in Bevy world space.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct GpuBeam {
    /// xyz: the middle of the bright end; w: the length.
    pub a: Vec4,
    /// xyz: the section's first axis (unit); w: its half width.
    pub u: Vec4,
    /// xyz: the second axis (unit, u x v = axis); w: its half width.
    pub v: Vec4,
    /// xyz: the axis (unit, from the window into the room); w: 1 / the geometric mean of the
    /// section's full widths.
    pub axis: Vec4,
    /// xy: how the end planes lean (distance along the axis per unit of u and v); z: the start
    /// fade, a share of the length ([`START_FADE`]); w unused.
    pub lean: Vec4,
    /// rgb: the colour (display values) with the ambient hue mixed in; w unused.
    pub colour: Vec4,
}

/// The frame's beams on the main camera (extracted to its view; empty: both passes skip).
#[derive(Component, ExtractComponent, Clone, Debug, Default)]
#[extract_app(bevy::render::RenderApp)]
pub struct RoomBeamCamera {
    pub beams: Vec<GpuBeam>,
    /// Peak display addition, phase asymmetry, phase cap, and near fade in world units.
    pub tune: Vec4,
    pub physical: bool,
    /// Each card owns a contiguous range of shafts in `beams`.
    pub cards: Vec<(Entity, Range<usize>)>,
}

/// A section's half widths with its narrow side raised to `min_aspect` of its wide one.
fn section(h: [f32; 2], min_aspect: f32) -> [f32; 2] {
    let floor = min_aspect.clamp(0.0, 1.0) * h[0].max(h[1]);
    [h[0].max(floor), h[1].max(floor)]
}

/// A beam in world space from its shape's world transform: a prism of the mean of its two ends'
/// sections (widening is a later slice), the narrow side raised by `min_aspect`.
///
/// The second axis is rebuilt as axis x u (the shader's frame is right-handed). Under a
/// transform that mirrors (a negative determinant) that is the opposite of the fit's own `v`
/// carried through the transform, so what is measured along `v` (the lean across it) changes
/// sign with it: the drawn planes are the fitted ones mapped by the transform.
fn gpu_beam(b: &RayBeam, world: &Affine3A, min_aspect: f32, start_fade: f32, colour: Vec3) -> Option<GpuBeam> {
    let along = world.transform_vector3(b.axis);
    let k = along.length();
    if !(k.is_finite() && k > 1e-6) {
        return None;
    }
    let axis = along / k;
    let u = world.transform_vector3(b.u).normalize_or_zero();
    let v = axis.cross(u).normalize_or_zero();
    if u == Vec3::ZERO || v == Vec3::ZERO {
        return None;
    }
    // +1 when the rebuilt v is the fit's v carried through the transform, -1 when it mirrors.
    let v_sign = if world.transform_vector3(b.v).dot(v) < 0.0 { -1.0 } else { 1.0 };
    let mean = [0, 1].map(|i| 0.5 * (b.half_a[i] + b.half_b[i]) * k);
    let h = section(mean, min_aspect);
    if h[0] <= 1e-3 || h[1] <= 1e-3 {
        return None;
    }
    let length = b.length * k;
    Some(GpuBeam {
        a: world.transform_point3(b.a).extend(length),
        u: u.extend(h[0]),
        v: v.extend(h[1]),
        axis: axis.extend(1.0 / (2.0 * (h[0] * h[1]).sqrt())),
        lean: Vec4::new(b.lean[0], v_sign * b.lean[1], start_fade.clamp(0.0, 0.9), 0.0),
        colour: colour.extend(0.0),
    })
}

/// The prism's 8 corners in world space: the bright end's four, then the far one's, each ring
/// counter-clockwise seen from the far end (room_beam.wesl's vertex shader makes the same).
fn gpu_corners(b: &GpuBeam) -> [Vec3; 8] {
    let ring = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    std::array::from_fn(|i| {
        let (x, y) = (ring[i % 4].0 * b.u.w, ring[i % 4].1 * b.v.w);
        let z = if i < 4 { 0.0 } else { b.a.w } + b.lean.x * x + b.lean.y * y;
        b.a.truncate() + b.u.truncate() * x + b.v.truncate() * y + b.axis.truncate() * z
    })
}

/// The colour moved `cool` toward the hue of the cell's ambient at the colour's own luma (so
/// the strength stays the one PEAK defines) [design: plan §2.5 "Colour"].
fn cooled(colour: Vec3, ambient: Vec3, cool: f32) -> Vec3 {
    let luma = |c: Vec3| c.dot(Vec3::new(0.2126, 0.7152, 0.0722));
    let a = luma(ambient);
    if a <= 1e-4 {
        return colour;
    }
    colour.lerp(ambient / a * luma(colour), cool.clamp(0.0, 1.0))
}

/// One model's ray-card fit (`nvf_assets::room_rays::ray_shapes`): read and fitted on a
/// worker, then kept.
enum Fit {
    /// The worker is reading and fitting the model; its cards stay the original cards.
    Pending(Task<Vec<RayShape>>),
    /// The model's ray shapes. Empty when it has none or could not be read (`ray_shapes`
    /// answers both with no shapes): remembered like any other answer, so it is not read
    /// again.
    Ready(Vec<RayShape>),
}

/// The fits of the models whose cards were seen, kept across room changes so a model is read
/// and fitted once a session [design, #4698 review]. They belong to one mount of the game's
/// files: a new VFS drops them (and cancels the fits in flight with their tasks).
#[derive(Default)]
struct Fits {
    models: HashMap<Arc<str>, Fit>,
    mount: Weak<fnv_vfs::Vfs>,
}

impl Fits {
    /// Forget the fits made from another mount than `vfs`.
    fn follow_mount(&mut self, vfs: &Arc<fnv_vfs::Vfs>) {
        if !std::ptr::eq(self.mount.as_ptr(), Arc::as_ptr(vfs)) {
            self.models.clear();
            self.mount = Arc::downgrade(vfs);
        }
    }

    /// The shapes of the model at `path`, or `None` while its fit is being made: `spawn` starts
    /// that fit the first time the model is asked for, never again (a pending, finished or
    /// failed fit is kept).
    fn get(&mut self, path: &Arc<str>, spawn: impl FnOnce() -> Task<Vec<RayShape>>) -> Option<&[RayShape]> {
        let fit = self.models.entry(path.clone()).or_insert_with(|| Fit::Pending(spawn()));
        if let Fit::Pending(task) = fit {
            let shapes = check_ready(task)?;
            *fit = Fit::Ready(shapes);
        }
        match fit {
            Fit::Ready(shapes) => Some(shapes),
            Fit::Pending(_) => None,
        }
    }
}

/// The fit of the model at `path` on a worker (off the main thread).
fn spawn_fit(data: &GameData, path: &Arc<str>) -> Task<Vec<RayShape>> {
    let (data, path) = (data.clone(), path.clone());
    AsyncComputeTaskPool::get_or_init(TaskPool::default).spawn(async move { ray_shapes(&data, &path) })
}

/// The look's tunable values: the constants, or in a debug or `dev-aids` build the aids'
/// overrides.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Look {
    peak: f32,
    start_fade: f32,
    near_fade: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { peak: PEAK, start_fade: START_FADE, near_fade: NEAR_FADE }
    }
}

/// An aid's value: a finite number, held to `lo..=hi`.
#[cfg(any(test, debug_assertions, feature = "dev-aids"))]
fn aid_value(text: Option<&str>, lo: f32, hi: f32) -> Option<f32> {
    text?.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi))
}

impl Look {
    #[cfg(any(test, debug_assertions, feature = "dev-aids"))]
    fn read() -> Self {
        let start_fade = aid_value(crate::dev_aids::var(START_FADE_AID).as_deref(), 0.0, 0.9);
        let peak = aid_value(crate::dev_aids::var(PEAK_AID).as_deref(), 0.0, 4.0);
        let near_fade = aid_value(crate::dev_aids::var(NEAR_FADE_AID).as_deref(), 0.0, 4096.0);
        let look = Self { peak: peak.unwrap_or(PEAK), start_fade: start_fade.unwrap_or(START_FADE), near_fade: near_fade.unwrap_or(NEAR_FADE) };
        if start_fade.is_some() || peak.is_some() || near_fade.is_some() {
            info!("room beam: dev aids: peak {} start fade {} near fade {}", look.peak, look.start_fade, look.near_fade);
        }
        look
    }

    #[cfg(not(any(test, debug_assertions, feature = "dev-aids")))]
    fn read() -> Self {
        Self::default()
    }

    fn tuning(&self) -> Vec4 {
        Vec4::new(self.peak, PHASE_G, PHASE_CAP, self.near_fade)
    }
}

#[derive(Resource, Default)]
struct Beams {
    look: Look,
    fits: Fits,
    view: Option<(Entity, u32)>,
    counts: Option<(usize, usize)>,
}

pub(crate) struct RoomBeamPlugin;

impl Plugin for RoomBeamPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Beams { look: Look::read(), ..default() })
            .add_plugins(ExtractComponentPlugin::<RoomBeamCamera>::default())
            .add_systems(PostUpdate, sync
                .after(bevy::transform::TransformSystems::Propagate)
                .after(VisibilitySystems::UpdateFrusta)
                .after(VisibilitySystems::VisibilityPropagate));
        crate::room_beam_pass::build(app);
    }
}

type Cards<'w, 's> = Query<'w, 's, (
    Entity, &'static RaySource, &'static GlobalTransform, &'static InheritedVisibility, Has<RoomHidden>,
)>;

impl Beams {
    fn clear(&mut self, commands: &mut Commands) {
        if let Some((camera, _)) = self.view.take() {
            commands.entity(camera).try_remove::<RoomBeamCamera>();
            if self.counts.is_some_and(|(cards, _)| cards > 0) {
                info!("room beam: replacement cleared");
            }
        }
        self.counts = None;
    }
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn sync(
    mut commands: Commands,
    graphics: Res<Graphics>,
    streamer: Option<Res<Streamer>>,
    sky: Option<Res<SkyState>>,
    data: Option<Res<GameData>>,
    emittance: Res<EmittanceState>,
    mut state: ResMut<Beams>,
    cards: Cards,
    cameras: Query<(Entity, &Camera, &GlobalTransform, &Frustum), With<FlyCam>>,
) {
    if !graphics.interior_beams {
        if state.view.is_some() {
            state.clear(&mut commands);
        }
        return;
    }
    let interior = streamer.and_then(|s| s.interior);
    let (Some(cell), Some(sky), Some(data), Ok((camera, view, transform, frustum))) =
        (interior, sky, data, cameras.single()) else {
            state.clear(&mut commands);
            return;
        };
    if !view.is_active {
        state.clear(&mut commands);
        return;
    }
    let key = (camera, cell);
    if state.view != Some(key) {
        state.clear(&mut commands);
        state.view = Some(key);
    }

    let eye = transform.translation();
    let ambient = sky.interior.map(|l| Vec3::from_array(l.ambient.map(|b| b as f32 / 255.0)));
    let physical = nvf_assets::authored::physical_pbr();
    state.fits.follow_mount(&data.vfs);
    let look = state.look;
    let mut colours = HashMap::new();
    let mut found = Vec::new();
    for (entity, source, transform, shown, room_hidden) in &cards {
        if source.cell != cell || room_hidden || !shown.get() {
            continue;
        }
        let Some(xemi) = source.xemi else { continue };
        let Some(colour) = *colours.entry(xemi).or_insert_with(|| emittance.room_ray_colour(&sky, xemi)) else { continue };
        let colour = ambient.map_or(colour, |a| cooled(colour, a, AMBIENT_SHARE));
        if colour.max_element() * look.peak * PHASE_CAP < 1.0 / 255.0 {
            continue;
        }
        // The physical-lighting camera composites in linear light.
        let colour = if physical { colour.max(Vec3::ZERO).powf(2.2) } else { colour };
        // A card whose model is still being fitted stays the original card this frame (it is
        // not requested, so the renderer neither removes it nor draws a shaft for it).
        let Some(fits) = state.fits.get(&source.path, || spawn_fit(&data, &source.path)) else { continue };
        let Some(fit) = fits.iter().find(|s| s.block == source.block) else { continue };
        let Ok(whole) = fit.beam else { continue };
        if !whole.is_long() {
            continue;
        }
        let mut nearest = f32::MAX;
        let parts = if fit.shafts.is_empty() { std::slice::from_ref(&whole) } else { &fit.shafts };
        let shafts: Vec<_> = parts.iter().filter_map(|part| {
            let box_beam = gpu_beam(part, &transform.affine(), MIN_ASPECT, look.start_fade, colour)?;
            let (lo, hi) = gpu_corners(&box_beam).into_iter().fold((Vec3::MAX, Vec3::MIN), |(l, h), c| (l.min(c), h.max(c)));
            if !frustum.intersects_obb(&Aabb::from_min_max(lo, hi), &Affine3A::IDENTITY, true, true) {
                return None;
            }
            nearest = nearest.min((lo - eye).max(eye - hi).max(Vec3::ZERO).length_squared());
            Some(box_beam)
        }).collect();
        if !shafts.is_empty() {
            found.push((nearest, entity, shafts));
        }
    }
    found.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut requested = Vec::new();
    let mut beams = Vec::new();
    for (_, entity, shafts) in found {
        if beams.len() + shafts.len() <= MAX_SHAFTS {
            requested.push((entity, beams.len()..beams.len() + shafts.len()));
            beams.extend(shafts);
        }
    }
    let counts = (requested.len(), beams.len());
    if state.counts != Some(counts) {
        info!("room beam: cell 0x{cell:08X}: requested {} ray cards and {} shafts", counts.0, counts.1);
        state.counts = Some(counts);
    }
    if beams.is_empty() {
        commands.entity(camera).try_remove::<RoomBeamCamera>();
    } else {
        commands.entity(camera).insert(RoomBeamCamera { beams, tune: look.tuning(), physical, cards: requested });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn beam() -> RayBeam {
        RayBeam {
            a: Vec3::ZERO, axis: Vec3::Z, length: 300.0,
            u: Vec3::X, v: Vec3::Y, half_a: [45.0, 28.0], half_b: [45.0, 28.0],
            lean: [0.5, 0.0], share: 1.0,
        }
    }

    /// A fit task that answers `shapes` (as a worker's `ray_shapes` would).
    fn answering(shapes: Vec<RayShape>) -> Task<Vec<RayShape>> {
        AsyncComputeTaskPool::get_or_init(TaskPool::default).spawn(async move { shapes })
    }

    /// A fit task that never finishes (a model still being read).
    fn stuck() -> Task<Vec<RayShape>> {
        AsyncComputeTaskPool::get_or_init(TaskPool::default).spawn(std::future::pending::<Vec<RayShape>>())
    }

    fn shape(block: u32) -> RayShape {
        RayShape { block, name: None, beam: Ok(beam()), shafts: Vec::new() }
    }

    /// Ask for `path` until its fit lands (a few seconds at most, by the clock, so a loaded
    /// machine's slow worker still lands); `spawned` counts the tasks started from here.
    fn settle(fits: &mut Fits, path: &Arc<str>, spawned: &mut usize) -> Vec<RayShape> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Some(shapes) = fits.get(path, || {
                *spawned += 1;
                answering(Vec::new())
            }) {
                return shapes.to_vec();
            }
            std::thread::yield_now();
        }
        panic!("the fit never landed");
    }

    /// While the worker fits a model its cards have no fit (they stay the original cards), and
    /// asking again starts no second fit.
    #[test]
    fn a_pending_fit_gives_nothing_and_is_started_once() {
        let mut fits = Fits::default();
        let path: Arc<str> = "meshes\\test\\rays.nif".into();
        let mut spawned = 0;
        for _ in 0..3 {
            assert!(fits.get(&path, || {
                spawned += 1;
                stuck()
            }).is_none());
        }
        assert_eq!(spawned, 1);
        assert!(matches!(fits.models.get(&path), Some(Fit::Pending(_))));
    }

    /// A finished fit is answered from then on without a new task.
    #[test]
    fn a_finished_fit_is_kept() {
        let mut fits = Fits::default();
        let path: Arc<str> = "meshes\\test\\rays.nif".into();
        let _ = fits.get(&path, || answering(vec![shape(4), shape(9)]));
        let mut spawned = 0;
        let shapes = settle(&mut fits, &path, &mut spawned);
        assert_eq!(shapes.iter().map(|s| s.block).collect::<Vec<_>>(), [4, 9]);
        assert_eq!(spawned, 0, "the first fit's answer, not a new one");
        assert!(matches!(fits.models.get(&path), Some(Fit::Ready(_))));
        assert_eq!(fits.get(&path, || panic!("a kept fit is not made again")).map(<[RayShape]>::len), Some(2));
    }

    /// A model that has no ray shapes or cannot be read (no shapes either way) is remembered:
    /// it is not read again every frame.
    #[test]
    fn a_failed_fit_is_remembered() {
        let mut fits = Fits::default();
        let path: Arc<str> = "meshes\\test\\missing.nif".into();
        let mut spawned = 0;
        assert!(settle(&mut fits, &path, &mut spawned).is_empty());
        assert_eq!(spawned, 1);
        for _ in 0..3 {
            assert_eq!(fits.get(&path, || panic!("a remembered failure is not fitted again")).map(<[RayShape]>::len), Some(0));
        }
    }

    /// The fits outlive the room (`Beams::clear` keeps them) and are dropped only with the mount
    /// they were read from; a pending fit dropped that way is cancelled with its task.
    #[test]
    fn fits_survive_room_changes_and_follow_the_mount() {
        // Two mounts of an empty folder made for the test.
        let dir = std::env::temp_dir().join(format!("nvf-room-beam-fits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mount = || Arc::new(fnv_vfs::Vfs::open(&dir, &[]).unwrap());
        let vfs = mount();
        let mut beams = Beams::default();
        beams.fits.follow_mount(&vfs);
        let (ready, pending): (Arc<str>, Arc<str>) = ("meshes\\a.nif".into(), "meshes\\b.nif".into());
        let mut spawned = 0;
        settle(&mut beams.fits, &ready, &mut spawned);
        assert!(beams.fits.get(&pending, stuck).is_none());
        beams.view = Some((Entity::PLACEHOLDER, 1));
        let mut queue = bevy::ecs::world::CommandQueue::default();
        let world = World::new();
        beams.clear(&mut Commands::new(&mut queue, &world));
        assert_eq!(beams.view, None);
        assert_eq!(beams.fits.models.len(), 2, "a room change keeps the fits, the pending one too");
        beams.fits.follow_mount(&vfs);
        assert_eq!(beams.fits.models.len(), 2, "the same mount keeps them");
        beams.fits.follow_mount(&mount());
        assert!(beams.fits.models.is_empty(), "a new mount drops them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The drawn prism is the fitted one carried through the shape's transform: points of the
    /// fit's leaning start plane land on the drawn start plane, points of its far plane on the
    /// drawn far plane, and the drawn corners are the fit's corners carried over. Under a proper
    /// rotation and under a mirror (a negative determinant), both made up and uniform in size,
    /// so the prism maps exactly.
    #[test]
    fn the_drawn_prism_is_the_fit_carried_through_the_transform() {
        let fit = RayBeam {
            a: Vec3::new(12.0, -7.0, 30.0), axis: Vec3::Z, length: 300.0,
            u: Vec3::X, v: Vec3::Y, half_a: [45.0, 28.0], half_b: [45.0, 28.0],
            lean: [0.5, -0.3], share: 1.0,
        };
        let turn = Quat::from_euler(bevy::math::EulerRot::XYZ, 0.4, -1.1, 2.3);
        for (label, scale) in [("rotation", Vec3::splat(1.5)), ("mirror", Vec3::new(1.5, -1.5, 1.5))] {
            let world = Affine3A::from_scale_rotation_translation(scale, turn, Vec3::new(100.0, -40.0, 250.0));
            assert_eq!(world.matrix3.determinant() < 0.0, label == "mirror");
            let g = gpu_beam(&fit, &world, 0.0, 0.0, Vec3::ONE).expect("a beam");
            // The fit's own-space point at (x, y) across and `z` along from its start plane.
            let own = |x: f32, y: f32, z: f32| fit.a + fit.u * x + fit.v * y + fit.axis * (z + fit.lean[0] * x + fit.lean[1] * y);
            // A world point's distance along the drawn axis from the drawn (leaning) start plane.
            let past_start = |p: Vec3| {
                let rel = p - g.a.truncate();
                let (x, y, z) = (rel.dot(g.u.truncate()), rel.dot(g.v.truncate()), rel.dot(g.axis.truncate()));
                z - g.lean.x * x - g.lean.y * y
            };
            for (x, y) in [(0.0, 0.0), (45.0, 0.0), (0.0, 28.0), (-45.0, 28.0), (30.0, -20.0), (-12.0, -28.0)] {
                for z in [0.0, fit.length] {
                    let s = past_start(world.transform_point3(own(x, y, z)));
                    assert!((s - 1.5 * z).abs() < 1e-2, "{label}: ({x}, {y}, {z}) lies {s} past the drawn start plane");
                }
            }
            let ring = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            let fitted: Vec<Vec3> = [0.0, fit.length].into_iter()
                .flat_map(|z| ring.map(|(x, y)| world.transform_point3(own(x * 45.0, y * 28.0, z))))
                .collect();
            let drawn = gpu_corners(&g);
            // The same eight points (a mirror turns each ring's order over).
            for c in drawn {
                assert!(fitted.iter().any(|f| f.distance(c) < 1e-2), "{label}: drawn corner {c} is no fitted corner");
            }
            for f in &fitted {
                assert!(drawn.iter().any(|c| c.distance(*f) < 1e-2), "{label}: fitted corner {f} is not drawn");
            }
        }
    }

    /// The numbers of the constant `name` in a shader's text: a `const NAME = array<f32, N>(..)`
    /// gives its N numbers, a `const NAME: f32 = x` its one. The text is split on whitespace and
    /// punctuation, so line endings do not matter.
    fn shader_numbers(source: &str, name: &str) -> Vec<f32> {
        let start = source.find(&format!("const {name} ")).or_else(|| source.find(&format!("const {name}:")))
            .unwrap_or_else(|| panic!("no const {name} in the shader"));
        let text = &source[start..];
        let text = &text[..text.find(';').expect("the declaration's end")];
        let tokens: Vec<&str> = text.split(|c: char| c.is_whitespace() || "=<>(),:".contains(c)).filter(|t| !t.is_empty()).skip(2).collect();
        let number = |t: &&str| t.parse::<f32>().unwrap_or_else(|_| panic!("{name}: {t} is no number"));
        match tokens.as_slice() {
            ["array", "f32", n, rest @ ..] => {
                assert_eq!(n.parse::<usize>().ok(), Some(rest.len()), "{name}: its length");
                rest.iter().map(number).collect()
            }
            ["f32", rest @ ..] => rest.iter().map(number).collect(),
            _ => panic!("{name}: not an f32 constant: {tokens:?}"),
        }
    }

    /// The compose pass's union bound: its norm is 1 - e^-1 (room_beam_compose.wesl
    /// `BEAM_UNION_NORM`, read from the shader), so one unit of optical depth adds the peak,
    /// none adds nothing, and any number of overlapping shafts stays below 1 / (1 - e^-1) of it.
    #[test]
    fn the_union_bound_is_one_at_one_optical_depth() {
        let norm = shader_numbers(include_str!("room_beam_compose.wesl"), "BEAM_UNION_NORM");
        assert_eq!(norm.len(), 1);
        let norm = norm[0];
        assert!((norm - (1.0 - (-1.0f32).exp())).abs() < 1e-7, "{norm}");
        // room_beam_compose.wesl `beam_union`.
        let bound = |tau: f32| (1.0 - (-tau.max(0.0)).exp()) / norm;
        assert_eq!(bound(0.0), 0.0);
        assert!((bound(1.0) - 1.0).abs() < 1e-6);
        assert!(bound(2.0) < bound(10.0) && bound(10.0) < 1.583);
    }

    // ---- The CPU mirror of room_beam.wesl's clip and quadrature (plan §5 slice 2's checks).

    /// A ray in a beam's own space: origin and direction (X, Y, Z), and `s = Z - lean . XY`.
    struct Ray {
        o: Vec3,
        d: Vec3,
        s0: f32,
        sd: f32,
    }

    fn beam_ray(b: &GpuBeam, eye: Vec3, dir: Vec3) -> Ray {
        let rel = eye - b.a.truncate();
        let o = Vec3::new(rel.dot(b.u.truncate()), rel.dot(b.v.truncate()), rel.dot(b.axis.truncate()));
        let d = Vec3::new(dir.dot(b.u.truncate()), dir.dot(b.v.truncate()), dir.dot(b.axis.truncate()));
        Ray { o, d, s0: o.z - b.lean.x * o.x - b.lean.y * o.y, sd: d.z - b.lean.x * d.x - b.lean.y * d.y }
    }

    fn slab(o: f32, d: f32, lo: f32, hi: f32, r: (f32, f32)) -> (f32, f32) {
        if d.abs() < 1e-8 {
            return if o < lo || o > hi { (1.0, 0.0) } else { r };
        }
        let (ta, tb) = ((lo - o) / d, (hi - o) / d);
        (r.0.max(ta.min(tb)), r.1.min(ta.max(tb)))
    }

    fn clip(b: &GpuBeam, r: &Ray, far: f32) -> (f32, f32) {
        let mut range = (0.0, far);
        range = slab(r.o.x, r.d.x, -b.u.w, b.u.w, range);
        range = slab(r.o.y, r.d.y, -b.v.w, b.v.w, range);
        slab(r.s0, r.sd, 0.0, b.a.w, range)
    }

    /// WGSL's smoothstep (edges `lo < hi`).
    fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
        let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Today's density without the start fade (the picture `START_FADE = 0` keeps).
    fn plain_density(b: &GpuBeam, r: &Ray, t: f32) -> f32 {
        let x = (r.o.x + r.d.x * t) / b.u.w;
        let y = (r.o.y + r.d.y * t) / b.v.w;
        let w = (r.s0 + r.sd * t) / b.a.w;
        let (px, py, pw) = ((1.0 - x * x).max(0.0), (1.0 - y * y).max(0.0), (1.0 - w).clamp(0.0, 1.0));
        px * px * py * py * pw
    }

    /// room_beam.wesl `beam_density`: the start fade, then the near fade (`near` > 0: the part
    /// of the ray within the camera's near fade; 0: past it, or no near fade).
    fn density(b: &GpuBeam, r: &Ray, t: f32, near: f32) -> f32 {
        let mut density = plain_density(b, r, t);
        if b.lean.z > 0.0 {
            density *= smoothstep(0.0, b.lean.z, (r.s0 + r.sd * t) / b.a.w);
        }
        if near > 0.0 {
            density * smoothstep(0.0, near, t)
        } else {
            density
        }
    }

    const G5: [(f32, f32); 5] = [(0.0, 0.568_888_9), (-0.538_469_3, 0.478_628_67), (0.538_469_3, 0.478_628_67), (-0.906_179_8, 0.236_926_88), (0.906_179_8, 0.236_926_88)];
    const G8: [(f32, f32); 8] = [
        (-0.183_434_64, 0.362_683_77), (0.183_434_64, 0.362_683_77), (-0.525_532_4, 0.313_706_64), (0.525_532_4, 0.313_706_64),
        (-0.796_666_5, 0.222_381_04), (0.796_666_5, 0.222_381_04), (-0.960_289_84, 0.101_228_535), (0.960_289_84, 0.101_228_535),
    ];

    /// The mirror's rules are the shader's: room_beam.wesl's `BEAM_G5_*` and `BEAM_G8_*` nodes
    /// and weights, read from its text, number for number.
    #[test]
    fn the_mirror_uses_the_shader_rules() {
        let source = include_str!("room_beam.wesl");
        for (rule, x, w) in [(&G5[..], "BEAM_G5_X", "BEAM_G5_W"), (&G8[..], "BEAM_G8_X", "BEAM_G8_W")] {
            let nodes: Vec<f32> = rule.iter().map(|p| p.0).collect();
            let weights: Vec<f32> = rule.iter().map(|p| p.1).collect();
            assert_eq!(shader_numbers(source, x), nodes, "{x}");
            assert_eq!(shader_numbers(source, w), weights, "{w}");
            // A rule on [-1, 1] whose weights sum to its length.
            assert!((weights.iter().sum::<f32>() - 2.0).abs() < 1e-6, "{w}");
        }
    }

    fn rule(nodes: &[(f32, f32)], f: impl Fn(f32) -> f32, t0: f32, t1: f32) -> f32 {
        let (mid, half) = (0.5 * (t0 + t1), 0.5 * (t1 - t0));
        nodes.iter().map(|(x, w)| w * f(mid + half * x)).sum::<f32>() * half
    }

    /// room_beam.wesl `beam_piece`: the eight-point rule for a piece inside either fade (the
    /// near fade: `near` > 0; the start fade: its middle short of the fade's end plane), the
    /// five-point rule only outside both.
    fn piece(b: &GpuBeam, r: &Ray, t0: f32, t1: f32, near: f32) -> f32 {
        let f = |t| density(b, r, t, near);
        let in_start = r.s0 + r.sd * (0.5 * (t0 + t1)) < b.lean.z * b.a.w;
        rule(if near > 0.0 || in_start { &G8[..] } else { &G5[..] }, f, t0, t1)
    }

    /// room_beam.wesl `beam_part`: with no start fade one rule (the five-point one outside the
    /// near fade); with one, split at the fade's end plane.
    fn part(b: &GpuBeam, r: &Ray, t0: f32, t1: f32, near: f32) -> f32 {
        if b.lean.z <= 0.0 {
            let f = |t| density(b, r, t, near);
            return rule(if near > 0.0 { &G8[..] } else { &G5[..] }, f, t0, t1);
        }
        let end = b.lean.z * b.a.w;
        let cut = if r.sd.abs() > 1e-8 { ((end - r.s0) / r.sd).clamp(t0, t1) } else { t0 };
        let mut sum = 0.0;
        if cut > t0 {
            sum += piece(b, r, t0, cut, near);
        }
        if t1 > cut {
            sum += piece(b, r, cut, t1, near);
        }
        sum
    }

    /// room_beam.wesl `beam_integral`: split where the near fade ends (`near` from the eye).
    fn integral(b: &GpuBeam, r: &Ray, t0: f32, t1: f32, near: f32) -> f32 {
        if t1 <= t0 {
            return 0.0;
        }
        let split = near.clamp(t0, t1);
        let mut sum = 0.0;
        if split > t0 {
            sum += part(b, r, t0, split, near);
        }
        if t1 > split {
            sum += part(b, r, split, t1, 0.0);
        }
        sum
    }

    /// A fine midpoint sum of the density with the near fade `near` from the eye (its smoothstep
    /// is 1 from `near` on).
    fn steps(b: &GpuBeam, r: &Ray, t0: f32, t1: f32, near: f32, n: usize) -> f64 {
        let dt = (t1 - t0) as f64 / n as f64;
        (0..n).map(|i| density(b, r, (t0 as f64 + (i as f64 + 0.5) * dt) as f32, near) as f64).sum::<f64>() * dt
    }

    /// The rules integrate the density exactly: outside both fades it is a polynomial of degree
    /// nine along the ray (five points: exact to degree nine); inside the start fade or the near
    /// fade a smoothstep (cubic in the ray's distance) makes it degree twelve, fifteen inside
    /// both, which the eight-point rule (exact to degree fifteen) integrates. Checked against a
    /// fine sum with no start fade, the default one and long ones, each with and without the
    /// near fade, on rays from far off, from inside the beam and from just outside it (those
    /// cross the near fade), through the start fade's part of the beam and past it.
    #[test]
    fn the_quadrature_is_the_integral() {
        for near in [0.0, NEAR_FADE] {
            for start_fade in [0.0, START_FADE, 0.6, 0.9] {
                let g = gpu_beam(&beam(), &Affine3A::IDENTITY, 0.35, start_fade, Vec3::ONE).expect("a beam");
                assert_eq!(g.lean.z, start_fade);
                for along in [0.1, 0.3] {
                    let centre = g.a.truncate() + g.axis.truncate() * (along * g.a.w);
                    // Rays from all around through points of the beam, from inside it and from
                    // just outside it.
                    let (mut checked, mut crossed) = (0, 0);
                    for i in 0..64 {
                        let k = i as f32;
                        let dir = Vec3::new((k * 1.37).sin(), (k * 0.71).cos(), (k * 2.13).sin() * 0.8).normalize();
                        let target = centre + g.u.truncate() * (g.u.w * 0.6 * (k * 0.9).sin()) + g.v.truncate() * (g.v.w * 0.5 * (k * 1.7).cos());
                        let back = match i % 8 {
                            0 => 0.0,
                            1 => 40.0,
                            2 => 80.0,
                            _ => 1500.0,
                        };
                        let r = beam_ray(&g, target - dir * back, dir);
                        let (t0, t1) = clip(&g, &r, 1e6);
                        if t1 <= t0 {
                            continue;
                        }
                        let exact = steps(&g, &r, t0, t1, near, 4096);
                        let quad = integral(&g, &r, t0, t1, near) as f64;
                        if exact > 1e-3 {
                            assert!(((quad - exact) / exact).abs() < 1e-4, "near {near}, fade {start_fade}, {along}, {i}: {quad} against {exact}");
                            checked += 1;
                            crossed += usize::from(t0 < near);
                        }
                    }
                    assert!(checked >= 60, "near {near}, fade {start_fade}, {along}: {checked}");
                    if near > 0.0 {
                        assert!(crossed >= 20, "near {near}, fade {start_fade}, {along}: {crossed} rays cross the near fade");
                    }
                }
            }
        }
    }

    /// A start fade of 0 is today's density and today's single five-point rule, to the bit; with
    /// one the density is 0 at the bright end, rises, and is untouched from the fade's end on.
    #[test]
    fn the_start_fade_shapes_only_the_bright_end() {
        let plain = gpu_beam(&beam(), &Affine3A::IDENTITY, 0.35, 0.0, Vec3::ONE).expect("a beam");
        let faded = gpu_beam(&beam(), &Affine3A::IDENTITY, 0.35, START_FADE, Vec3::ONE).expect("a beam");
        assert_eq!(GpuBeam { lean: plain.lean.with_z(START_FADE), ..plain }, faded, "the fade changes nothing else");
        // A ray along the axis's middle, from behind the bright end out past the far one.
        let (eye, dir) = (Vec3::new(0.0, 0.0, -50.0), Vec3::Z);
        let r = beam_ray(&plain, eye, dir);
        let (t0, t1) = clip(&plain, &r, 1e6);
        assert!(t1 > t0);
        assert_eq!(integral(&plain, &r, t0, t1, 0.0).to_bits(), rule(&G5, |t| plain_density(&plain, &r, t), t0, t1).to_bits());
        for t in [t0, t0 + 10.0, t0 + 40.0, t0 + 120.0, t1 - 1.0] {
            assert_eq!(density(&plain, &r, t, 0.0).to_bits(), plain_density(&plain, &r, t).to_bits());
        }
        let rf = beam_ray(&faded, eye, dir);
        let at = |share: f32| t0 + share * faded.a.w;
        assert_eq!(density(&faded, &rf, at(0.0), 0.0), 0.0);
        assert!(density(&faded, &rf, at(0.05), 0.0) < density(&faded, &rf, at(0.1), 0.0));
        assert!(density(&faded, &rf, at(0.1), 0.0) < 0.5 * plain_density(&faded, &rf, at(0.1)));
        for share in [0.26, 0.4, 0.7, 0.95] {
            assert_eq!(density(&faded, &rf, at(share), 0.0), plain_density(&faded, &rf, at(share)), "{share}");
        }
        assert!(integral(&faded, &rf, t0, t1, 0.0) < integral(&plain, &r, t0, t1, 0.0));
    }

    /// The aids' values: numbers held to their range; anything else leaves the constant.
    #[test]
    fn the_aids_read_numbers_in_range() {
        assert_eq!(aid_value(Some(" 0.4 "), 0.0, 0.9), Some(0.4));
        assert_eq!(aid_value(Some("2"), 0.0, 0.9), Some(0.9));
        assert_eq!(aid_value(Some("-1"), 0.0, 0.9), Some(0.0));
        assert_eq!(aid_value(Some("NaN"), 0.0, 0.9), None);
        assert_eq!(aid_value(Some("high"), 0.0, 0.9), None);
        assert_eq!(aid_value(None, 0.0, 0.9), None);
        assert_eq!(Look::default(), Look { peak: PEAK, start_fade: START_FADE, near_fade: NEAR_FADE });
        assert_eq!(Look::default().tuning(), Vec4::new(0.20, 0.4, 1.6, 96.0));
    }

}
