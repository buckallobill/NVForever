//! Modern Minimap's map picture, as its plugin (ModernMinimap.dll) draws it for the HUD's
//! `ModernMinimap` window (docs/spec-notes/menu-xml.md §11; the tiles' side is
//! `nvf_play::tiles::modern_minimap`). Without it the window's `MapRender` image stayed the
//! file's placeholder (`Interface\Shared\solid.dds`), a plain square under the icons.
//!
//! A camera of its own renders into a texture [design: as `crate::reflection`], active
//! only in the frames the window asks for a render: orthographic, straight down over the
//! player, in the requested basis, `_FrustumSize` game units each way, the world layer (not the
//! player's body or arms, not the water's own layer) and the layer an interior's rooms out
//! of the player's view are moved to ([`layers`]), no fog, black where nothing is. The
//! file's classic tint (`systemcolor`, `brightness`) is applied by the tiles themselves.
//! The picture defaults to 1024 texels square [documented: Modern Minimap - ESPless
//! v4.2.1 (by Stentorious & xConfused, `https://www.nexusmods.com/newvegas/mods/90574`),
//! shipped `Data\NVSE\Plugins\ModernMinimap.ini`, comment `"; Controls the texture size
//! of the minimap render"`, default `[General] textureSize=1024`; no DLL or plugin source
//! consulted]. When that INI is present in the VFS, `[General] textureSize` is read
//! dynamically and clamped/snapped to a power of two in `256..=2048` [design], driving
//! both the render-target texture and the size published to `RuntimeImages`.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::{RenderLayers, VisibilitySystems};
use bevy::camera::{RenderTarget, ScalingMode};
use bevy::light::{SimulationLightSystems, cascade::NoDirectionalLightCascades};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::transform::TransformSystems;
use bevy::window::PrimaryWindow;
use nvf_play::tiles::modern_minimap::{placement, rendered, request, Request};

/// The runtime picture's name (`nvf_play::tiles::runtime_images`).
const IMAGE: &str = "modern_minimap";
/// Relative VFS path of Modern Minimap's INI (case-insensitive lookup via `Vfs`)
/// [documented: Modern Minimap - ESPless v4.2.1 (`https://www.nexusmods.com/newvegas/mods/90574`),
/// shipped `Data\NVSE\Plugins\ModernMinimap.ini`].
const INI_PATH: &str = r"NVSE\Plugins\ModernMinimap.ini";
/// Default picture size, texels [documented: Modern Minimap - ESPless v4.2.1
/// (`https://www.nexusmods.com/newvegas/mods/90574`), shipped
/// `Data\NVSE\Plugins\ModernMinimap.ini`, comment `"; Controls the texture size of the
/// minimap render"`, default `[General] textureSize=1024`].
const DEFAULT_SIZE: u32 = 1024;
/// Minimum clamped render-target size, texels [design: NVForever render-target bound].
const MIN_SIZE: u32 = 256;
/// Maximum clamped render-target size, texels [design: NVForever render-target bound].
const MAX_SIZE: u32 = 2048;
/// How far below the camera it draws beyond its height over the player, game units
/// [design: the file's camera stands 10,000 over the player].
const DEPTH: f32 = 20000.0;
/// Maximum overhead camera height above the player's feet in interior cells, game units
/// [design: just above standing eye height (~110 units) and strictly below low interior
/// shack/tunnel ceilings (~160–256 units) so high classic-mode offsets (10,000) do not
/// view unlit roof/ceiling slabs from outside the room; smaller explicit offsets and
/// exterior offsets are kept].
const INTERIOR_MAX_OFFSET: f32 = 120.0;
/// Minimum active render frames before latching `_MapOriginX`/`_MapOriginY`, giving
/// Bevy's render world time to extract the newly active orthographic camera, queue any
/// missing `Msaa::Off` pipelines, and publish `PipelineGate` counts (which lag by 1–2
/// frames, `pipeline_gate.rs`) [design].
const MIN_SETTLE_FRAMES: u8 = 3;
/// Consecutive fresh quiet render frames (`busy == 0 && pending_uploads == 0` with a
/// distinct `PipelineGate::frames()` count after activation) required before swapping the
/// staging render target into `RuntimeImages` and latching `_MapOriginX`/`_MapOriginY`
/// [design].
const QUIET_SETTLE_FRAMES: u8 = 2;
/// Maximum active frames before keeping the prior picture or showing the first attempt
/// [design].
const MAX_WAIT_FRAMES: u8 = 90;
/// Main-world frames to keep `MinimapCamera` inactive after a timeout before retrying
/// [design].
const RETRY_COOLDOWN_FRAMES: u8 = 30;

#[derive(Component)]
struct MinimapCamera;

/// What the minimap's camera draws: the world, and what the rooms, portals and occlusion
/// planes hide from the player's eye (`crate::rooms::CULL_LAYER`). Those are worked out from
/// where the player looks, and this camera looks down from above: without them the picture
/// lost the walls and floors of every room not in the player's view (#8923) [design].
fn layers() -> RenderLayers {
    RenderLayers::from_layers(&[0, crate::rooms::CULL_LAYER])
}

#[derive(Resource)]
struct MinimapImage {
    /// Last completed texture published to `RuntimeImages` (never overwritten in place
    /// while a new render is settling) [design].
    front: Handle<Image>,
    /// The allocated front starts empty. Only a published picture can survive a timeout.
    has_published: bool,
    /// Staging texture that `MinimapCamera` renders into until settlement completes, then
    /// swapped atomically with `front` alongside `_MapOriginX`/`_MapOriginY` [design].
    back: Handle<Image>,
    size: u32,
}

/// Outcome of parsing `[General] textureSize` from `ModernMinimap.ini` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IniTextureSize {
    /// Key was not present under `[General]`.
    Absent,
    /// Key was present under `[General]`, but its value was invalid (non-UTF-8, non-numeric,
    /// non-finite, or `< 1`).
    Invalid,
    /// Key parsed and sanitized to a power-of-two texel size in `MIN_SIZE..=MAX_SIZE`.
    Value(u32),
}

fn trim_ascii_bytes(mut bytes: &[u8]) -> &[u8] {
    while let Some((&b, rest)) = bytes.split_first() {
        if matches!(b, b' ' | b'\t' | b'\r') {
            bytes = rest;
        } else {
            break;
        }
    }
    while let Some((&b, rest)) = bytes.split_last() {
        if matches!(b, b' ' | b'\t' | b'\r') {
            bytes = rest;
        } else {
            break;
        }
    }
    bytes
}

/// Sanitize a parsed `textureSize` number into a power-of-two texel size in
/// `MIN_SIZE..=MAX_SIZE` (nearest power of two, rounding up on ties) [design].
/// Rejects non-finite and `< 1.0` values so callers fall back to [`DEFAULT_SIZE`].
fn sanitize_texture_size(raw: f64) -> Option<u32> {
    if !raw.is_finite() || raw < 1.0 {
        return None;
    }
    if raw <= f64::from(MIN_SIZE) {
        return Some(MIN_SIZE);
    }
    if raw >= f64::from(MAX_SIZE) {
        return Some(MAX_SIZE);
    }
    let rounded = raw.round() as u32;
    let hi = rounded.next_power_of_two().min(MAX_SIZE);
    let lo = (hi / 2).max(MIN_SIZE);
    Some(if rounded - lo < hi - rounded { lo } else { hi })
}

/// Parse `[General] textureSize` from raw INI bytes without raw `&str` byte-index slicing
/// (UTF-8 BOM, CRLF, `;`/`#` comments, and invalid-UTF-8 safe) [design].
fn parse_texture_size(bytes: &[u8]) -> IniTextureSize {
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut in_general = false;
    let mut result = IniTextureSize::Absent;
    for raw_line in bytes.split(|&b| b == b'\n') {
        let line = raw_line.split(|&b| b == b';' || b == b'#').next().unwrap_or(b"");
        let line = trim_ascii_bytes(line);
        if line.is_empty() {
            continue;
        }
        if let Some(after_open) = line.strip_prefix(b"[") {
            if let Some(close_pos) = after_open.iter().position(|&b| b == b']') {
                let section = trim_ascii_bytes(&after_open[..close_pos]);
                in_general = section.eq_ignore_ascii_case(b"general");
            }
            continue;
        }
        if !in_general {
            continue;
        }
        let Some(eq_pos) = line.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key = trim_ascii_bytes(&line[..eq_pos]);
        if !key.eq_ignore_ascii_case(b"texturesize") {
            continue;
        }
        let val = trim_ascii_bytes(&line[eq_pos + 1..]);
        result = match std::str::from_utf8(val).ok().and_then(|s| s.parse::<f64>().ok()).and_then(sanitize_texture_size) {
            Some(size) => IniTextureSize::Value(size),
            None => IniTextureSize::Invalid,
        };
    }
    result
}

/// Resolve the minimap render-target size from `NVSE\Plugins\ModernMinimap.ini` via the VFS,
/// defaulting to [`DEFAULT_SIZE`] when absent or invalid (vanilla unchanged) [design].
fn resolve_texture_size(data: Option<&nvf_assets::GameData>) -> u32 {
    let Some(bytes) = data.and_then(|d| d.vfs.exists(INI_PATH).then(|| d.read(INI_PATH)).flatten()) else {
        return DEFAULT_SIZE;
    };
    match parse_texture_size(&bytes) {
        IniTextureSize::Value(size) => {
            info!("modern minimap: textureSize={size} from {INI_PATH}");
            size
        }
        IniTextureSize::Absent => DEFAULT_SIZE,
        IniTextureSize::Invalid => {
            warn!("modern minimap: {INI_PATH} has invalid [General] textureSize; using {DEFAULT_SIZE}");
            DEFAULT_SIZE
        }
    }
}

/// The camera's place and view for a request: over the player, looking straight down,
/// cell north up (game +y at zero rotation), the frustum's width each way. In interior cells, offsets
/// above [`INTERIOR_MAX_OFFSET`] are clamped so the camera stays beneath interior ceilings
/// while preserving smaller explicit offsets and full exterior offsets [design].
fn camera_for(r: &Request, interior: bool) -> (Transform, OrthographicProjection) {
    let [x, y, z] = r.centre;
    let offset = if interior { r.offset.min(INTERIOR_MAX_OFFSET) } else { r.offset };
    let (sin, cos) = r.basis.sin_cos();
    let t = Transform::from_xyz(x, z + offset, -y).looking_to(Vec3::NEG_Y, Vec3::new(sin, 0.0, -cos));
    let p = OrthographicProjection {
        scaling_mode: ScalingMode::Fixed { width: 2.0 * r.half, height: 2.0 * r.half },
        near: 0.0,
        far: offset.abs() + DEPTH,
        ..OrthographicProjection::default_3d()
    };
    (t, p)
}

pub struct MinimapRenderPlugin;

impl Plugin for MinimapRenderPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, setup).add_systems(
            PostUpdate,
            update
                .after(TransformSystems::Propagate)
                .before(VisibilitySystems::UpdateFrusta)
                .before(SimulationLightSystems::UpdateDirectionalLightCascades),
        );
    }
}

fn alloc_target(images: &mut Assets<Image>, size: u32) -> Handle<Image> {
    let mut image = Image::new_uninit(
        Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        TextureDimension::D2,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage |= TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    images.add(image)
}

fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>, data: Option<Res<nvf_assets::GameData>>) {
    let size = resolve_texture_size(data.as_deref());
    let front = alloc_target(&mut images, size);
    let back = alloc_target(&mut images, size);
    commands.spawn((
        Name::new("Modern Minimap camera"),
        MinimapCamera,
        Camera3d::default(),
        NoDirectionalLightCascades,
        Camera { order: -2, is_active: false, clear_color: ClearColorConfig::Custom(Color::BLACK), ..default() },
        RenderTarget::Image(back.clone().into()),
        Msaa::Off,
        Projection::Orthographic(OrthographicProjection::default_3d()),
        layers(),
        // The current seamless doors place's world layer (place_layers.rs).
        crate::place_layers::SlotAware,
    ));
    commands.insert_resource(MinimapImage { has_published: false, front, back, size });
}

fn publish_image(runtime: &mut nvf_play::tiles::runtime_images::RuntimeImages, image: &MinimapImage) -> String {
    runtime.set(IMAGE, image.front.clone(), Vec2::splat(image.size as f32))
}

/// Whether a local-map render request still holds the XML's uninitialized `(0, 0, 0)`
/// defaults while the live player stands elsewhere (`> 1` unit away from the origin)
/// [design: waiting until the first pose write avoids a stale `(0, 0, 0)` render while still
/// honoring a genuine player standing at `(0, 0, 0)`].
fn waiting_for_initial_pose(centre: [f32; 3], player_pos: Option<[f32; 3]>) -> bool {
    if centre != [0.0, 0.0, 0.0] {
        return false;
    }
    let Some(p) = player_pos else {
        return false;
    };
    let dist_sq = p[0] * p[0] + p[1] * p[1] + p[2] * p[2];
    dist_sq.is_finite() && dist_sq > 1.0
}

/// Whether the destination scene is still behind a loading screen or has not finished
/// spawning its initial cells yet [design: deferring the minimap render avoids latching
/// `_MapOriginX`/`_MapOriginY` onto a blank pre-load frame when entering a cell].
fn waiting_for_scene(
    loading: Option<&nvf_play::loading::Loading>,
    streamer: Option<&crate::world::Streamer>,
) -> bool {
    loading.is_some_and(|l| l.active() || l.world_held())
        || streamer.is_some_and(|s| !s.settled)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettleOutcome {
    Waiting,
    Ready,
    TimedOut,
}

#[derive(Default)]
struct RenderSettle {
    active_frames: u8,
    quiet_frames: u8,
    cooldown_frames: u8,
    start_render_frame: Option<u32>,
    last_render_frame: Option<u32>,
    /// Captured `(request, interior)` bound when staging activates so `MinimapCamera`
    /// renders one fixed pose through settlement and publishes the exact matching origin
    /// alongside the completed texture [design].
    pending: Option<(Request, bool)>,
}

impl RenderSettle {
    fn reset_active(&mut self) {
        self.active_frames = 0;
        self.quiet_frames = 0;
        self.start_render_frame = None;
        self.last_render_frame = None;
        self.pending = None;
    }

    fn reset(&mut self) {
        self.reset_active();
        self.cooldown_frames = 0;
    }

    /// Capture `(r, interior)` on activation and keep it fixed until settlement finishes,
    /// times out, or is cancelled [design].
    fn capture(&mut self, r: Request, interior: bool) -> (Request, bool) {
        *self.pending.get_or_insert((r, interior))
    }

    /// Consume one cooldown tick after a timeout, returning `true` while `MinimapCamera`
    /// should stay inactive before retrying [design].
    fn tick_cooldown(&mut self) -> bool {
        if self.cooldown_frames > 0 {
            self.cooldown_frames -= 1;
            true
        } else {
            false
        }
    }

    /// Record one active `MinimapCamera` frame against an optional `(render_frame, busy)`
    /// sample from `PipelineGate`. Only fresh render-frame generations strictly after
    /// activation advance `quiet_frames`. Returns `Ready` once settled, `TimedOut` (with
    /// bounded cooldown) if still busy at `MAX_WAIT_FRAMES`, or
    /// `Waiting` otherwise [design].
    fn step(&mut self, gate_sample: Option<(u32, bool)>) -> SettleOutcome {
        self.active_frames = self.active_frames.saturating_add(1);
        match gate_sample {
            Some((render_frame, pipelines_busy)) => {
                let start = *self.start_render_frame.get_or_insert(render_frame);
                let fresh = self.last_render_frame.is_none_or(|prev| render_frame != prev);
                if fresh {
                    self.last_render_frame = Some(render_frame);
                    if render_frame != start {
                        if pipelines_busy {
                            self.quiet_frames = 0;
                        } else {
                            self.quiet_frames = self.quiet_frames.saturating_add(1);
                        }
                    }
                }
            }
            None => {
                self.quiet_frames = self.quiet_frames.saturating_add(1);
            }
        }
        if self.active_frames >= MIN_SETTLE_FRAMES && self.quiet_frames >= QUIET_SETTLE_FRAMES {
            self.reset_active();
            SettleOutcome::Ready
        } else if self.active_frames >= MAX_WAIT_FRAMES {
            self.reset_active();
            self.cooldown_frames = RETRY_COOLDOWN_FRAMES;
            SettleOutcome::TimedOut
        } else {
            SettleOutcome::Waiting
        }
    }
}

/// Swap the completed staging `back` texture into `front`, rebind `MinimapCamera` to the
/// new staging `back`, and publish `front` to `RuntimeImages` [design].
fn swap_and_publish(
    image: &mut MinimapImage,
    target: &mut RenderTarget,
    runtime: &mut nvf_play::tiles::runtime_images::RuntimeImages,
) -> String {
    std::mem::swap(&mut image.front, &mut image.back);
    image.has_published = true;
    *target = RenderTarget::Image(image.back.clone().into());
    publish_image(runtime, image)
}

/// Render when the window asks (`request`), then write the render's centre and the
/// picture's name to the window (`rendered`); otherwise the camera stays off. Logs where
/// the window is drawn and at what size whenever that changes (#5767).
#[allow(clippy::too_many_arguments)]
fn update(
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut image: Option<ResMut<MinimapImage>>,
    runtime: Option<ResMut<nvf_play::tiles::runtime_images::RuntimeImages>>,
    streamer: Option<Res<crate::world::Streamer>>,
    location: Option<Res<nvf_play::Location>>,
    loading: Option<Res<nvf_play::loading::Loading>>,
    gate: Option<Res<crate::pipeline_gate::PipelineGate>>,
    mut camera: Query<(&mut Camera, &mut Transform, &mut GlobalTransform, &mut Projection, &mut RenderTarget), With<MinimapCamera>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut told: Local<Option<String>>,
    mut settle: Local<RenderSettle>,
) {
    let Ok((mut cam, mut t, mut gt, mut proj, mut target)) = camera.single_mut() else { return };
    let rt = script.as_deref_mut().and_then(|s| s.rt.as_mut());
    let (Some(rt), Some(image), Some(mut runtime)) = (rt, image.as_deref_mut(), runtime) else {
        cam.is_active = false;
        settle.reset();
        return;
    };
    if let Ok(window) = windows.single() {
        // Once per change of place, size or visibility, in whole units and pixels.
        let line = placement(&rt.game.ui_tree, window.height(), nvf_play::interface::ui_scale()).map(|p| format!("{p} in a {:.0} x {:.0} window", window.width(), window.height()));
        if line.is_some() && *told != line {
            info!("{}", line.as_deref().unwrap_or_default());
            *told = line;
        }
    }
    if waiting_for_scene(loading.as_deref(), streamer.as_deref()) {
        cam.is_active = false;
        settle.reset();
        return;
    }
    let Some(r) = request(&rt.game.ui_tree) else {
        cam.is_active = false;
        settle.reset();
        return;
    };
    let player_pos = rt.game.ref_pos_rot(fnv_sim::FormId::PLAYER_REF).map(|(p, _)| p);
    if waiting_for_initial_pose(r.centre, player_pos) {
        cam.is_active = false;
        settle.reset();
        return;
    }
    if settle.tick_cooldown() {
        cam.is_active = false;
        return;
    }
    let interior = streamer.as_deref().map_or_else(
        || location.as_deref().is_some_and(|l| l.interior.is_some()),
        |s| s.interior.is_some(),
    );
    let (captured_r, captured_interior) = settle.capture(r, interior);
    let (place, view) = camera_for(&captured_r, captured_interior);
    *t = place;
    *gt = GlobalTransform::from(place);
    *proj = Projection::Orthographic(view);
    cam.is_active = true;
    let gate_sample = gate.as_deref().map(|g| (g.frames(), g.busy() > 0 || g.pending_uploads() > 0));
    match settle.step(gate_sample) {
        SettleOutcome::Waiting => {}
        SettleOutcome::TimedOut if image.has_published => {
            // Keep both the earlier picture and its matching origin during cooldown.
            cam.is_active = false;
        }
        outcome @ (SettleOutcome::Ready | SettleOutcome::TimedOut) => {
            let first = !image.has_published;
            let name = swap_and_publish(image, &mut target, &mut runtime);
            rendered(&mut rt.game.ui_tree, &captured_r, &name);
            if first {
                let reason = if outcome == SettleOutcome::Ready { "settled" } else { "first render timed out" };
                info!("modern minimap: map picture published to front ({reason})");
            }
            info!(
                "modern minimap: map picture rendered round ({:.0}, {:.0}), {:.0} units each way (interior={}, offset={:.0})",
                captured_r.centre[0],
                captured_r.centre[1],
                captured_r.half,
                captured_interior,
                if captured_interior { captured_r.offset.min(INTERIOR_MAX_OFFSET) } else { captured_r.offset },
            );
            cam.is_active = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::light::{CascadeShadowConfig, Cascades, DirectionalLightShadowMap};
    use std::sync::Arc;

    mod render_prepare;

    fn shadow_scene() -> (App, Entity, [Entity; 3], [Entity; 3]) {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<DirectionalLightShadowMap>()
            .add_systems(Startup, setup)
            .add_systems(PostUpdate, bevy::light::cascade::build_directional_light_cascades);
        let world = app.world_mut();
        let main = world.spawn(Camera3d::default()).id();
        let reflection = world.spawn((Camera3d::default(), crate::reflection::ReflectionCamera, RenderLayers::layer(0))).id();
        let scope = world.spawn((Camera3d::default(), RenderLayers::layer(0))).id();
        let disjoint = world.spawn((Camera3d::default(), RenderLayers::layer(7))).id();
        let overlay = world.spawn(Camera2d).id();
        let sun = world.spawn((DirectionalLight {
            color: Color::linear_rgb(0.25, 0.5, 1.0),
            illuminance: 8.0,
            shadow_maps_enabled: true,
            ..default()
        }, RenderLayers::layer(0))).id();
        app.update();

        let world = app.world_mut();
        let minimap = world.query_filtered::<Entity, With<MinimapCamera>>().single(world).unwrap();
        assert!(world.get::<RenderLayers>(minimap).unwrap().intersects(world.get::<RenderLayers>(sun).unwrap()));
        world.get_mut::<Camera>(minimap).unwrap().is_active = true;
        app.update();
        (app, sun, [main, reflection, scope], [minimap, overlay, disjoint])
    }

    #[test]
    fn active_minimap_shares_world_layer_and_builds_no_sun_cascades() {
        let (app, sun, shadowed, unshadowed) = shadow_scene();
        let world = app.world();
        let cascades = &world.get::<Cascades>(sun).unwrap().cascades;
        let expected = world.get::<CascadeShadowConfig>(sun).unwrap().bounds.len();
        assert!(expected > 0);
        for view in shadowed {
            assert_eq!(cascades[&view].len(), expected);
        }
        for view in unshadowed {
            assert!(!cascades.contains_key(&view));
        }
    }

    /// #8923: a mesh the rooms hide from the player's eye is in the minimap's picture, in
    /// every seamless doors slot, and still in no other camera's.
    #[test]
    fn the_minimap_sees_what_the_rooms_hide_from_the_players_eye() {
        use crate::place_layers::{follow, PlaceSlots, Slot, SlotAware};
        let (mut app, _, [main, ..], [minimap, ..]) = shadow_scene();
        app.world_mut().entity_mut(main).insert(SlotAware);
        app.add_systems(Update, follow);
        let hidden = RenderLayers::layer(crate::rooms::CULL_LAYER);
        for slot in Slot::ALL {
            app.insert_resource(PlaceSlots { current: slot, staged: None });
            app.update();
            let seen = |camera: Entity, layers: &RenderLayers| app.world().get::<RenderLayers>(camera).cloned().unwrap_or_default().intersects(layers);
            let shown = RenderLayers::layer(slot.place());
            assert!(seen(minimap, &shown) && seen(minimap, &hidden), "{slot:?}");
            assert!(seen(main, &shown) && !seen(main, &hidden), "{slot:?}");
            for other in Slot::ALL.into_iter().filter(|o| *o != slot) {
                assert!(!seen(minimap, &RenderLayers::layer(other.place())), "{slot:?}: not the place in {other:?}");
            }
        }
    }

    #[test]
    fn the_camera_looks_down_with_north_up_over_the_whole_frustum() {
        let r = Request { centre: [1000.0, -500.0, 300.0], half: 2048.0, offset: 10000.0, basis: 0.0 };
        let (t, p) = camera_for(&r, false);
        assert_eq!(t.translation, Vec3::new(1000.0, 10300.0, 500.0));
        assert!(t.forward().as_vec3().abs_diff_eq(Vec3::NEG_Y, 1e-5));
        assert!(t.up().as_vec3().abs_diff_eq(Vec3::NEG_Z, 1e-5), "north (game +y) is Bevy -z");
        assert!(matches!(p.scaling_mode, ScalingMode::Fixed { width, height } if width == 4096.0 && height == 4096.0));
        assert!(p.far >= 10300.0);
    }

    #[test]
    fn orthographic_texels_match_marker_offsets_in_the_cropped_window() {
        use bevy::camera::CameraProjection;
        // Independent synthetic icon. Its displacement must not depend on height
        // or texture resolution. The image extends half a window past each edge.
        for (half, edge, interior) in [(800., 1024., true), (2400., 512., false)] {
            let r = Request { centre: [33., -72., 20.], half, offset: 1600., basis: 0.0 };
            let (pose, mut view) = camera_for(&r, interior);
            view.update(edge, edge);
            let clip = view.get_clip_from_view() * pose.to_matrix().inverse();
            let window = 200.;
            for z in [0., 100.] {
                let point = Vec3::new(33. + 160., z, 72. - 80.);
                let ndc = clip.project_point3(point);
                let texel = (Vec2::ONE + Vec2::new(ndc.x, -ndc.y)) * (edge * 0.5);
                let displayed = texel * (2. * window / edge) - Vec2::splat(window * 0.5);
                let icon = Vec2::splat(window * 0.5) + Vec2::new(160., -80.) * window / half;
                assert!(displayed.abs_diff_eq(icon, 1e-3), "{displayed:?} vs {icon:?}");
            }
        }
    }

    #[test]
    fn picture_basis_and_tile_turn_compose_to_the_marker_heading() {
        let heading = 0.43_f32;
        let delta = Vec2::new(63., -32.);
        for basis in [-1.2, 0., std::f32::consts::FRAC_PI_2] {
            let r = Request { centre: [5., 6., 7.], half: 400., offset: 70., basis };
            let (pose, _) = camera_for(&r, true);
            let world = Vec3::new(delta.x, 0., -delta.y);
            let picture = Vec2::new(pose.right().dot(world), pose.up().dot(world));
            let turned = Rot2::radians(heading - basis) * picture;
            assert!(turned.abs_diff_eq(Rot2::radians(heading) * delta, 1e-4));
        }
    }

    #[test]
    fn interior_camera_caps_high_offset_below_ceilings_while_keeping_small_and_exterior_offsets() {
        let classic = Request { centre: [120.0, -80.0, 64.0], half: 1024.0, offset: 10000.0, basis: 0.0 };
        let (t_int, p_int) = camera_for(&classic, true);
        assert_eq!(t_int.translation, Vec3::new(120.0, 64.0 + INTERIOR_MAX_OFFSET, 80.0));
        assert!(t_int.forward().as_vec3().abs_diff_eq(Vec3::NEG_Y, 1e-5));
        assert_eq!(p_int.far, INTERIOR_MAX_OFFSET + DEPTH);

        // Smaller explicit interior offset (e.g. custom low height) is preserved unchanged.
        let small = Request { centre: [120.0, -80.0, 64.0], half: 1024.0, offset: 96.0, basis: 0.0 };
        let (t_small, p_small) = camera_for(&small, true);
        assert_eq!(t_small.translation, Vec3::new(120.0, 160.0, 80.0));
        assert_eq!(p_small.far, 96.0 + DEPTH);

        // Exterior offset stays uncapped at the requested height.
        let (t_ext, p_ext) = camera_for(&classic, false);
        assert_eq!(t_ext.translation, Vec3::new(120.0, 10064.0, 80.0));
        assert_eq!(p_ext.far, 10000.0 + DEPTH);
    }

    #[test]
    fn scene_ready_guard_defers_while_loading_screen_is_active() {
        let active = nvf_play::loading::Loading::starting_for_test(false);
        let settling = nvf_play::loading::Loading::starting_for_test(true);
        let idle = nvf_play::loading::Loading::default();
        assert!(waiting_for_scene(Some(&active), None));
        assert!(waiting_for_scene(Some(&settling), None));
        assert!(!waiting_for_scene(Some(&idle), None));
        assert!(!waiting_for_scene(None, None));
    }

    #[test]
    fn render_settle_requires_fresh_render_frames_and_cools_down_on_timeout() {
        // 1. Stale quiet samples (unchanged render_frame) must NOT satisfy quiet_frames.
        let mut stale = RenderSettle::default();
        assert_eq!(stale.step(Some((10, false))), SettleOutcome::Waiting);
        assert_eq!(stale.step(Some((10, false))), SettleOutcome::Waiting);
        assert_eq!(stale.step(Some((10, false))), SettleOutcome::Waiting);
        assert_eq!(stale.step(Some((10, false))), SettleOutcome::Waiting);
        // Fresh busy render frame resets quiet count; then two distinct quiet frames settle.
        assert_eq!(stale.step(Some((11, true))), SettleOutcome::Waiting);
        assert_eq!(stale.step(Some((12, false))), SettleOutcome::Waiting);
        assert_eq!(stale.step(Some((13, false))), SettleOutcome::Ready);

        // 2. Persistent busy state hits TimedOut (never Ready), enters cooldown, then recovers.
        let mut busy = RenderSettle::default();
        for f in 1..MAX_WAIT_FRAMES {
            assert_eq!(busy.step(Some((u32::from(f), true))), SettleOutcome::Waiting);
        }
        assert_eq!(busy.step(Some((u32::from(MAX_WAIT_FRAMES), true))), SettleOutcome::TimedOut);
        for _ in 0..RETRY_COOLDOWN_FRAMES {
            assert!(busy.tick_cooldown(), "camera stays inactive during cooldown");
        }
        assert!(!busy.tick_cooldown());
        // Recovery after pipelines finish: activation frame 200, then two fresh quiet frames.
        assert_eq!(busy.step(Some((200, false))), SettleOutcome::Waiting);
        assert_eq!(busy.step(Some((201, false))), SettleOutcome::Waiting);
        assert_eq!(busy.step(Some((202, false))), SettleOutcome::Ready);
    }

    #[test]
    fn double_buffered_swap_preserves_front_until_ready_on_subsequent_refresh() {
        let mut images = Assets::<Image>::default();
        let front = alloc_target(&mut images, 512);
        let back = alloc_target(&mut images, 512);
        assert_ne!(front, back);
        let mut res = MinimapImage { has_published: false, front: front.clone(), back: back.clone(), size: 512 };
        let mut target = RenderTarget::Image(back.clone().into());
        let mut runtime = nvf_play::tiles::runtime_images::RuntimeImages::default();

        // First publication swaps back -> front; camera retargets to old front.
        let name1 = swap_and_publish(&mut res, &mut target, &mut runtime);
        let published1 = runtime.get(&name1).expect("first published").image.clone();
        assert!(res.has_published);
        assert_eq!(published1, back);
        assert_eq!(res.front, back);
        assert_eq!(res.back, front);
        assert!(matches!(&target, RenderTarget::Image(h) if h.handle == front));

        // During a second refresh while Waiting, RuntimeImages still serves `published1` (`back`)
        // while `MinimapCamera` renders strictly into `res.back` (`front`).
        assert_eq!(runtime.get(&name1).unwrap().image, published1);

        // Second Ready swaps again atomically.
        let name2 = swap_and_publish(&mut res, &mut target, &mut runtime);
        let published2 = runtime.get(&name2).expect("second published").image.clone();
        assert_eq!(published2, front);
        assert_ne!(published2, published1);
        assert!(matches!(&target, RenderTarget::Image(h) if h.handle == back));
    }

    #[test]
    fn render_settle_captures_request_and_keeps_origin_matched_through_mid_flight_moves() {
        let first = Request { centre: [100.0, 200.0, 50.0], half: 1024.0, offset: 10000.0, basis: 0.0 };
        let moved = Request { centre: [999.0, -888.0, 50.0], half: 1024.0, offset: 10000.0, basis: 0.0 };
        let mut settle = RenderSettle::default();

        // Activation captures `first` (interior=true); mid-settlement moves to `moved` do NOT
        // shift the staging camera or desync the origin written when Ready fires.
        assert_eq!(settle.capture(first, true), (first, true));
        assert_eq!(settle.step(Some((1, false))), SettleOutcome::Waiting);
        assert_eq!(settle.capture(moved, false), (first, true));
        assert_eq!(settle.step(Some((2, false))), SettleOutcome::Waiting);
        let (final_r, final_int) = settle.capture(moved, false);
        assert_eq!((final_r, final_int), (first, true));
        assert_eq!(settle.step(Some((3, false))), SettleOutcome::Ready);

        // Next refresh captures the new `moved` request cleanly.
        assert_eq!(settle.capture(moved, false), (moved, false));
    }

    fn requesting_map() -> App {
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<nvf_play::tiles::runtime_images::RuntimeImages>()
            .init_resource::<crate::pipeline_gate::PipelineGate>()
            .insert_resource(nvf_play::script::ScriptState::over_plugins(&[]))
            .add_systems(Startup, setup)
            .add_systems(PostUpdate, update);

        // Load synthetic ModernMinimap XML with _Render=1 and initial player pos (100, 200, 50).
        {
            let mut script = app.world_mut().resource_mut::<nvf_play::script::ScriptState>();
            let ui = &mut script.rt.as_mut().unwrap().game.ui_tree;
            let path = r"menus\main\hud_main_menu.xml";
            let xml = r#"<menu name="HUDMainMenu"><rect name="ModernMinimap">
                <_MapOriginX> -999999 </_MapOriginX><_MapOriginY> 0 </_MapOriginY>
                <_PlrX> 100 </_PlrX><_PlrY> 200 </_PlrY><_PlrZ> 50 </_PlrZ>
                <_FrustumSize> 1024 </_FrustumSize><_CameraOffset> 10000 </_CameraOffset>
                <_Render> 1 </_Render>
                <image name="MapRender"><filename> Interface\Shared\solid.dds </filename></image>
            </rect></menu>"#;
            let src = fnv_ui::MemSource::default().with(path, xml);
            ui.load_menu(&src, path).unwrap();
            ui.update();
        }

        app
    }

    #[test]
    fn cold_mesh_pipelines_delay_publication_until_two_quiet_frames() {
        let mut app = requesting_map();
        let gate = |app: &App, busy| app.world().resource::<crate::pipeline_gate::PipelineGate>().set_busy_for_test(busy);
        gate(&app, 0);
        app.update();
        let staging = app.world().resource::<MinimapImage>().back.clone();
        // The camera's first draws request new pipelines after the initial quiet sample.
        for busy in [4, 3, 2, 1, 0] {
            gate(&app, busy);
            app.update();
            assert!(!app.world().resource::<MinimapImage>().has_published);
        }
        gate(&app, 0);
        app.update();
        let runtime = app.world().resource::<nvf_play::tiles::runtime_images::RuntimeImages>();
        assert_eq!(runtime.get("nvf:modern_minimap").unwrap().image, staging);
    }

    #[test]
    fn first_busy_capture_replaces_the_placeholder_at_the_wait_limit() {
        let mut app = requesting_map();
        for _ in 1..MAX_WAIT_FRAMES {
            app.world().resource::<crate::pipeline_gate::PipelineGate>().set_busy_for_test(1);
            app.update();
        }
        let staging = app.world().resource::<MinimapImage>().back.clone();
        let tile = "HUDMainMenu/ModernMinimap/MapRender/filename";
        let ui = &app.world().resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.ui_tree;
        assert!(ui.get_string(tile).unwrap().ends_with("solid.dds"));
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_busy_for_test(1);
        app.update();
        let runtime = app.world().resource::<nvf_play::tiles::runtime_images::RuntimeImages>();
        assert_eq!(runtime.get("nvf:modern_minimap").expect("first front").image, staging);
        let ui = &app.world().resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.ui_tree;
        assert!(app.world().resource::<MinimapImage>().has_published);
        assert_eq!(ui.get_string(tile).as_deref(), Some("nvf:modern_minimap"));
        assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/_MapOriginX"), Some(100.0));
        assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/_MapOriginY"), Some(200.0));
    }

    #[test]
    fn update_publishes_captured_origin_with_swapped_front_and_retains_on_timeout() {
        let mut app = requesting_map();
        // Frame 1 (startup + first PostUpdate at render frame 1): captures (100, 200), Waiting.
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(1, 0);
        app.update();
        let initial_back = app.world().resource::<MinimapImage>().back.clone();
        assert!(app.world().resource::<nvf_play::tiles::runtime_images::RuntimeImages>().get("nvf:modern_minimap").is_none());

        // Move live player traits mid-settlement to (900, -800) before Ready!
        {
            let mut script = app.world_mut().resource_mut::<nvf_play::script::ScriptState>();
            let ui = &mut script.rt.as_mut().unwrap().game.ui_tree;
            ui.set_float("HUDMainMenu/ModernMinimap/_PlrX", 900.0);
            ui.set_float("HUDMainMenu/ModernMinimap/_PlrY", -800.0);
            ui.update();
        }
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(2, 0);
        app.update();
        // Still Waiting; camera must remain locked to captured (100, 200), not moved (900, -800).
        {
            let world = app.world_mut();
            let cam_t = *world.query_filtered::<&Transform, With<MinimapCamera>>().single(world).unwrap();
            assert_eq!(cam_t.translation.x, 100.0);
            assert_eq!(cam_t.translation.z, -200.0);
        }
        assert!(app.world().resource::<nvf_play::tiles::runtime_images::RuntimeImages>().get("nvf:modern_minimap").is_none());

        // Frame 3 (render frame 3, 2nd fresh quiet sample): Ready!
        // Publishes swapped front == initial_back AND writes captured origin (100, 200), NOT (900, -800).
        app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(3, 0);
        app.update();
        let published_first = app
            .world()
            .resource::<nvf_play::tiles::runtime_images::RuntimeImages>()
            .get("nvf:modern_minimap")
            .expect("published on Ready")
            .image
            .clone();
        assert_eq!(published_first, initial_back);
        {
            let script = app.world().resource::<nvf_play::script::ScriptState>();
            let ui = &script.rt.as_ref().unwrap().game.ui_tree;
            assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/_MapOriginX"), Some(100.0));
            assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/_MapOriginY"), Some(200.0));
        }

        // Second refresh with persistent busy uploads (pending_uploads = 1) hits TimedOut
        // without overwriting published_first or _MapOriginX/_MapOriginY.
        for f in 4..(4 + u32::from(MAX_WAIT_FRAMES)) {
            app.world().resource::<crate::pipeline_gate::PipelineGate>().set_upload_state_for_test(f, 1);
            app.update();
        }
        let after_timeout = app
            .world()
            .resource::<nvf_play::tiles::runtime_images::RuntimeImages>()
            .get("nvf:modern_minimap")
            .expect("prior front retained on timeout")
            .image
            .clone();
        assert_eq!(after_timeout, published_first, "timeout must retain prior front handle");
        {
            let script = app.world().resource::<nvf_play::script::ScriptState>();
            let ui = &script.rt.as_ref().unwrap().game.ui_tree;
            assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/_MapOriginX"), Some(100.0));
            assert_eq!(ui.get_float("HUDMainMenu/ModernMinimap/_MapOriginY"), Some(200.0));
        }
    }

    #[test]
    fn initial_pose_guard_skips_uninitialized_origin_but_allows_real_origin_and_nonzero_poses() {
        assert!(waiting_for_initial_pose([0.0, 0.0, 0.0], Some([66480.0, -38896.0, 12365.0])));
        assert!(waiting_for_initial_pose([0.0, 0.0, 0.0], Some([0.0, 0.0, 64.0])), "interior nonzero Z");
        assert!(!waiting_for_initial_pose([0.0, 0.0, 0.0], Some([0.0, 0.0, 0.0])), "real player at origin");
        assert!(!waiting_for_initial_pose([0.0, 0.0, 0.0], None), "no live player pose");
        assert!(!waiting_for_initial_pose([1000.0, -500.0, 300.0], Some([66480.0, -38896.0, 12365.0])), "script-written nonzero pose");
    }

    #[test]
    fn parse_texture_size_handles_bom_crlf_comments_sections_and_case() {
        let mut bom_crlf = b"\xEF\xBB\xBF[gEnErAl] ; section comment\r\n; full line comment\r\n# hash comment\r\n  TEXTURESIZE = 512 ; inline comment\r\n[Other]\r\ntextureSize=2048\r\n".to_vec();
        assert_eq!(parse_texture_size(&bom_crlf), IniTextureSize::Value(512));

        // Re-entering [General] overrides earlier value.
        bom_crlf.extend_from_slice(b"[General]\r\ntextureSize=2048 # trailing\r\n");
        assert_eq!(parse_texture_size(&bom_crlf), IniTextureSize::Value(2048));

        // Key outside [General] is ignored -> Absent.
        assert_eq!(parse_texture_size(b"textureSize=512\n[Other]\ntextureSize=256\n"), IniTextureSize::Absent);
        assert_eq!(parse_texture_size(b"[General]\notherKey=1\n"), IniTextureSize::Absent);
    }

    #[test]
    fn parse_texture_size_sanitizes_and_clamps_power_of_two() {
        let parse_val = |v: &str| parse_texture_size(format!("[General]\ntextureSize={v}\n").as_bytes());
        assert_eq!(parse_val("256"), IniTextureSize::Value(256));
        assert_eq!(parse_val("512"), IniTextureSize::Value(512));
        assert_eq!(parse_val("512.0"), IniTextureSize::Value(512));
        assert_eq!(parse_val("1024"), IniTextureSize::Value(1024));
        assert_eq!(parse_val("2048"), IniTextureSize::Value(2048));
        // Clamp below MIN_SIZE and above MAX_SIZE.
        assert_eq!(parse_val("1"), IniTextureSize::Value(256));
        assert_eq!(parse_val("64"), IniTextureSize::Value(256));
        assert_eq!(parse_val("4096"), IniTextureSize::Value(2048));
        assert_eq!(parse_val("1e30"), IniTextureSize::Value(2048));
        // Non-power-of-two snaps to nearest power of two (ties round up).
        assert_eq!(parse_val("300"), IniTextureSize::Value(256));
        assert_eq!(parse_val("384"), IniTextureSize::Value(512));
        assert_eq!(parse_val("400"), IniTextureSize::Value(512));
        assert_eq!(parse_val("700"), IniTextureSize::Value(512));
        assert_eq!(parse_val("800"), IniTextureSize::Value(1024));
        assert_eq!(parse_val("1500"), IniTextureSize::Value(1024));
        assert_eq!(parse_val("1600"), IniTextureSize::Value(2048));
    }

    #[test]
    fn parse_texture_size_rejects_invalid_non_ascii_and_non_finite() {
        for bad in ["NaN", "inf", "-inf", "0", "-512", "0.5", "", "abc", "512px", "日本語", "512🔥"] {
            let ini = format!("[General]\ntextureSize={bad}\n");
            assert_eq!(parse_texture_size(ini.as_bytes()), IniTextureSize::Invalid, "expected Invalid for {bad:?}");
        }
        // Invalid UTF-8 bytes in value must not panic and must return Invalid.
        let bad_utf8_val = b"[General]\ntextureSize=\xFF\xFE\n";
        assert_eq!(parse_texture_size(bad_utf8_val), IniTextureSize::Invalid);
        // Invalid UTF-8 / non-ASCII bytes in comments or unrelated lines must not break valid key.
        let bad_utf8_comment = b"[General]\n; \xFF\xFE \xE2\x9C\x93\nother=\x80\x81\ntextureSize=512\n";
        assert_eq!(parse_texture_size(bad_utf8_comment), IniTextureSize::Value(512));
    }

    #[test]
    fn setup_and_publish_wire_ini_texture_size_end_to_end_via_vfs() {
        let base = std::env::temp_dir().join(format!("nvf-minimap-ini-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let modded = base.join("modded");
        let vanilla = base.join("vanilla");
        std::fs::create_dir_all(modded.join("nvse/plugins")).unwrap();
        std::fs::create_dir_all(&vanilla).unwrap();
        // Deliberately lowercase path to verify case-insensitive VFS lookup.
        std::fs::write(modded.join("nvse/plugins/modernminimap.ini"), b"[General]\r\n; comment\r\ntextureSize=512\r\n").unwrap();

        // Modded VFS with textureSize=512 drives both Image extent and RuntimeImages size.
        let modded_data = nvf_assets::GameData::new(Arc::new(fnv_vfs::Vfs::open(&modded, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
        let mut app = App::new();
        app.init_resource::<Assets<Image>>()
            .init_resource::<nvf_play::tiles::runtime_images::RuntimeImages>()
            .insert_resource(modded_data)
            .add_systems(Startup, setup);
        app.update();
        let (front, back, size) = {
            let img_res = app.world().resource::<MinimapImage>();
            (img_res.front.clone(), img_res.back.clone(), img_res.size)
        };
        assert_eq!(size, 512);
        assert_ne!(front, back);
        for handle in [&front, &back] {
            let extent = app.world().resource::<Assets<Image>>().get(handle).expect("allocated image").texture_descriptor.size;
            assert_eq!((extent.width, extent.height), (512, 512));
        }
        let published = {
            let mut runtime = app.world_mut().resource_mut::<nvf_play::tiles::runtime_images::RuntimeImages>();
            publish_image(&mut runtime, &MinimapImage { has_published: false, front: front.clone(), back: back.clone(), size })
        };
        let entry = app.world().resource::<nvf_play::tiles::runtime_images::RuntimeImages>().get(&published).expect("runtime entry");
        assert_eq!(entry.size, Vec2::splat(512.0));
        assert_eq!(entry.image, front);

        // Vanilla VFS (absent INI) keeps default 1024x1024 unchanged.
        let vanilla_data = nvf_assets::GameData::new(Arc::new(fnv_vfs::Vfs::open(&vanilla, &[]).unwrap()), Arc::new(fnv_nif::Schema::default()));
        let mut vanilla_app = App::new();
        vanilla_app
            .init_resource::<Assets<Image>>()
            .insert_resource(vanilla_data)
            .add_systems(Startup, setup);
        vanilla_app.update();
        let vanilla_res = vanilla_app.world().resource::<MinimapImage>();
        assert_eq!(vanilla_res.size, DEFAULT_SIZE);
        let vanilla_extent = vanilla_app.world().resource::<Assets<Image>>().get(&vanilla_res.front).expect("vanilla image").texture_descriptor.size;
        assert_eq!((vanilla_extent.width, vanilla_extent.height), (1024, 1024));

        let _ = std::fs::remove_dir_all(&base);
    }
}
