//! Runtime vehicle paint system for code-mod glTF vehicles (`moto.glb`, etc.).
//!
//! - Loads per-stage linear RGBA8 textures (`<stage>_paint.png` and `<stage>_mrs.png`) once,
//!   validates them against [`CodeModAssetBudget`] (`AssetBudget`), generates full mipmaps via
//!   [`build_mipmapped_gltf_image`] (`MipKind::LinearData`, `is_srgb = false`), and caches the
//!   shared `Handle<Image>` pair across every vehicle and 3D showroom preview using that stage.
//! - Updating only the paint RGB mutates only `CodemodPbrUniform::paint` (no texture reload or
//!   handle swap). Changing the wear stage swaps the two cached stage textures.
//! - Clearing paint restores the primitive's original factory material bit-for-bit.
//! - Host-authoritative co-op sync carries active vehicle paints over
//!   `nvf_coop::net::PlayerState::vehicle_paints` (`VehiclePaintSync`) so guests and late joiners
//!   see the exact same color and wear stage.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use nvf_coop::net::{VehiclePaintSync, MAX_VEHICLE_PAINTS};
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2d::Phase2dBridge;
use nvf_play::codemod_ride::RideMesh;
use nvf_play::vehicle_custom::{
    paint_stage_name, VehicleCustomState, VehicleHandleToken, VehiclePaintSpec, DEFAULT_PAINT_DIR,
    DEFAULT_PAINT_MATERIAL, PAINT_STAGE_MAX, PAINT_STAGE_MIN,
};
use std::collections::{BTreeMap, BTreeSet};

use crate::codemod_gltf::{CodeModAssetBudget, GltfMaterialName};
use crate::codemod_gltf_pbr::{
    build_mipmapped_gltf_image, CodemodPbrExt, CodemodPbrMaterial, CodemodPbrUniform,
    DecodedRawRgba, GltfSamplerKey, MipKind,
};
use crate::codemod_ui_menus::CodemodUiMenusState;
use crate::codemod_vehicles::CodemodVehiclesRenderState;
use crate::vehicle_lights::{vehicle_id_for, vehicle_label_from_asset, VehicleAssetName};

/// Owning code-mod ID attached to a spawned `RideMesh` motorcycle root so runtime
/// paint systems can read `<dir>/<stage>_paint.png` from that mod's confined `assets/`.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct VehicleOwnerMod(pub String);

/// Per-primitive paint bookkeeping attached only to primitives that have been painted,
/// enabling uniform-only color updates, stage swaps, and bit-for-bit factory restoration.
#[derive(Component, Clone)]
pub(crate) struct PaintedPrimState {
    orig_standard: Option<Handle<StandardMaterial>>,
    orig_pbr: Option<Handle<CodemodPbrMaterial>>,
    instance_handle: Handle<CodemodPbrMaterial>,
    applied_mod: String,
    applied_dir: String,
    applied_stage: u8,
    applied_rgb: [u8; 3],
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct PaintStageKey {
    mod_id: String,
    dir: String,
    stage: u8,
}

#[derive(Clone)]
pub struct CachedPaintStage {
    pub paint_kw: Handle<Image>,
    pub mrs: Handle<Image>,
    pub decoded_bytes: usize,
    last_used_seq: u64,
}

/// Decode a paint PNG (`<stage>_paint.png` or `<stage>_mrs.png`) into raw RGBA8 bytes,
/// enforcing `AssetBudget` file-size and pixel-dimension limits.
pub fn decode_paint_png(bytes: &[u8], limits: &CodeModAssetBudget) -> Result<DecodedRawRgba, String> {
    if bytes.len() > limits.max_file_bytes {
        return Err(format!(
            "paint texture file size {} exceeds budget {}",
            bytes.len(),
            limits.max_file_bytes
        ));
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("paint png header decode failed: {e}"))?;
    let info_hdr = reader.info();
    if info_hdr.width == 0
        || info_hdr.height == 0
        || info_hdr.width > limits.max_texture_dim
        || info_hdr.height > limits.max_texture_dim
    {
        return Err(format!(
            "paint texture dimensions {}x{} exceed budget {}",
            info_hdr.width, info_hdr.height, limits.max_texture_dim
        ));
    }
    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| "paint png output buffer size overflow".to_owned())?;
    let mut buf = vec![0_u8; buf_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("paint png frame decode failed: {e}"))?;
    if info.width == 0
        || info.height == 0
        || info.width > limits.max_texture_dim
        || info.height > limits.max_texture_dim
    {
        return Err(format!(
            "paint texture frame dimensions {}x{} exceed budget {}",
            info.width, info.height, limits.max_texture_dim
        ));
    }
    let raw_slice = &buf[..info.buffer_size()];
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => raw_slice.to_vec(),
        png::ColorType::Rgb => raw_slice
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::Grayscale => raw_slice.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => raw_slice
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        other => return Err(format!("unsupported paint png color type {other:?}")),
    };
    let expected = (info.width as usize)
        .checked_mul(info.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "paint texture byte count overflow".to_owned())?;
    if rgba.len() != expected {
        return Err("paint texture decoded RGBA buffer length mismatch".into());
    }
    Ok(DecodedRawRgba {
        width: info.width,
        height: info.height,
        rgba,
    })
}

/// Build a validated, mipmapped linear `(paint_kw, mrs)` Bevy [`Image`] pair from raw PNG bytes,
/// counting both textures against [`CodeModAssetBudget`] (`max_textures`, `max_total_texture_bytes`,
/// `max_texture_dim`, and `max_file_bytes`).
pub fn build_paint_stage_images(
    paint_png: &[u8],
    mrs_png: &[u8],
    limits: &CodeModAssetBudget,
    existing_mod_textures: usize,
) -> Result<(Image, Image, usize), String> {
    if existing_mod_textures.saturating_add(2) > limits.max_textures {
        return Err(format!(
            "paint texture count {} exceeds AssetBudget max_textures {}",
            existing_mod_textures.saturating_add(2),
            limits.max_textures
        ));
    }
    let paint_raw = decode_paint_png(paint_png, limits)?;
    let mrs_raw = decode_paint_png(mrs_png, limits)?;
    let decoded_bytes = paint_raw
        .rgba
        .len()
        .checked_add(mrs_raw.rgba.len())
        .ok_or_else(|| "paint decoded texture bytes overflow".to_owned())?;
    if decoded_bytes > limits.max_total_texture_bytes {
        return Err(format!(
            "paint stage decoded bytes {} exceed AssetBudget max_total_texture_bytes {}",
            decoded_bytes, limits.max_total_texture_bytes
        ));
    }
    let sampler = GltfSamplerKey::default();
    let paint_img = build_mipmapped_gltf_image(&paint_raw, false, MipKind::LinearData, sampler)?;
    let mrs_img = build_mipmapped_gltf_image(&mrs_raw, false, MipKind::LinearData, sampler)?;
    Ok((paint_img, mrs_img, decoded_bytes))
}

type BuiltStage = Result<(Image, Image, usize), String>;

/// A stage on its way into the cache. Reading, decoding and mipmapping it in the frame stopped the game for a fifth of
/// a second, so a thread does that, and the two textures are then handed over a frame apart to spread the upload.
enum Loading {
    Reading(std::thread::JoinHandle<BuiltStage>),
    /// The paint texture is in; the other follows next frame.
    Half { paint_kw: Handle<Image>, mrs: Box<Image>, decoded_bytes: usize },
}

/// Runtime resource caching shared per-stage paint textures and managing host-authoritative
/// co-op paint replication.
#[derive(Resource, Default)]
pub struct VehiclePaintState {
    stage_cache: BTreeMap<PaintStageKey, CachedPaintStage>,
    loading: BTreeMap<PaintStageKey, Loading>,
    /// Bikes already logged once (diagnostics).
    logged_bikes: BTreeSet<(Entity, Option<u64>)>,
    failed_stages: BTreeSet<PaintStageKey>,
    access_seq: u64,
    coop_connected: bool,
    coop_is_host: bool,
    /// Host-authoritative paint table keyed by stable `vehicle_id`.
    host_authoritative: BTreeMap<u32, VehiclePaintSync>,
}

impl VehiclePaintState {
    pub fn set_coop_role(&mut self, connected: bool, is_host: bool) {
        if !connected && self.coop_connected {
            self.host_authoritative.clear();
        }
        self.coop_connected = connected;
        self.coop_is_host = is_host;
    }

    /// Host-side outbound wire entries carried on `PlayerState::set_vehicle_paints`.
    pub fn wire_paint_entries(&self) -> Vec<VehiclePaintSync> {
        let mut out = Vec::with_capacity(self.host_authoritative.len().min(MAX_VEHICLE_PAINTS));
        for &entry in self.host_authoritative.values() {
            if out.len() >= MAX_VEHICLE_PAINTS {
                break;
            }
            if entry.is_valid() {
                out.push(entry);
            }
        }
        out
    }

    /// Guest-side application of the host's authoritative `PlayerState::vehicle_paints`.
    pub fn guest_apply_host_paints(&mut self, entries: &[VehiclePaintSync]) {
        if !self.coop_connected || self.coop_is_host {
            return;
        }
        let mut next = BTreeMap::new();
        for &e in entries {
            if e.is_valid() {
                next.insert(e.vehicle_id, e);
            }
        }
        self.host_authoritative = next;
    }

    pub fn host_paint_for(&self, vehicle_id: u32) -> Option<VehiclePaintSync> {
        self.host_authoritative.get(&vehicle_id).copied()
    }

    fn mod_cached_texture_count(&self, mod_id: &str) -> usize {
        self.stage_cache
            .keys()
            .filter(|k| k.mod_id == mod_id)
            .count()
            * 2
    }

    fn mod_cached_bytes(&self, mod_id: &str) -> usize {
        self.stage_cache
            .iter()
            .filter(|(k, _)| k.mod_id == mod_id)
            .map(|(_, v)| v.decoded_bytes)
            .sum()
    }

    /// The cached textures of a stage. `None` while they are being made (the first call starts that) or when they
    /// cannot be: what is drawn stays as it is until then.
    fn get_or_load_stage(
        &mut self,
        mod_id: &str,
        dir: &str,
        stage: u8,
        bridge2a: &Phase2aBridge,
        limits: &CodeModAssetBudget,
    ) -> Option<CachedPaintStage> {
        if !(PAINT_STAGE_MIN..=PAINT_STAGE_MAX).contains(&stage) {
            return None;
        }
        let key = PaintStageKey {
            mod_id: mod_id.to_owned(),
            dir: dir.to_owned(),
            stage,
        };
        if let Some(existing) = self.stage_cache.get_mut(&key) {
            self.access_seq = self.access_seq.wrapping_add(1);
            existing.last_used_seq = self.access_seq;
            return Some(existing.clone());
        }
        if self.failed_stages.contains(&key) || self.loading.contains_key(&key) {
            return None;
        }
        let stage_name = paint_stage_name(stage)?;
        let paint_path = format!("{dir}/{stage_name}_paint.png");
        let mrs_path = format!("{dir}/{stage_name}_mrs.png");
        let pending = self.loading.keys().filter(|k| k.mod_id == mod_id).count() * 2;
        let existing_mod_tex = self.mod_cached_texture_count(mod_id) + pending;
        let (bridge, limits, owner) = (bridge2a.clone(), *limits, mod_id.to_owned());
        let job = std::thread::Builder::new().spawn(move || {
            let read = |path: &str| bridge.read_mod_asset(&owner, path, &[".png"], limits.max_file_bytes).map_err(|e| format!("failed to read {path}: {e}"));
            build_paint_stage_images(&read(&paint_path)?, &read(&mrs_path)?, &limits, existing_mod_tex)
        });
        match job {
            Ok(job) => {
                self.loading.insert(key, Loading::Reading(job));
            }
            Err(e) => {
                warn!("vehicle_paint[{mod_id}]: cannot start reader for stage {stage}: {e}");
                self.failed_stages.insert(key);
            }
        }
        None
    }

    /// Takes one step for the stages on their way: at most one texture goes to the GPU a frame.
    fn advance_loading(&mut self, limits: &CodeModAssetBudget, images: &mut Assets<Image>) {
        let half = self.loading.iter().find(|(_, l)| matches!(l, Loading::Half { .. })).map(|(k, _)| k.clone());
        let ready = || self.loading.iter().find(|(_, l)| matches!(l, Loading::Reading(job) if job.is_finished())).map(|(k, _)| k.clone());
        let Some(key) = half.or_else(ready) else { return };
        match self.loading.remove(&key) {
            Some(Loading::Reading(job)) => match job.join().unwrap_or_else(|_| Err("the reading thread panicked".to_owned())) {
                Ok((paint, mrs, decoded_bytes)) => {
                    let paint_kw = images.add(paint);
                    self.loading.insert(key, Loading::Half { paint_kw, mrs: Box::new(mrs), decoded_bytes });
                }
                Err(e) => {
                    warn!("vehicle_paint[{}]: stage {} rejected: {e}", key.mod_id, key.stage);
                    self.failed_stages.insert(key);
                }
            },
            Some(Loading::Half { paint_kw, mrs, decoded_bytes }) => {
                // Enforce per-mod GPU resident budget with LRU eviction before admitting.
                while self.mod_cached_bytes(&key.mod_id).saturating_add(decoded_bytes) > limits.max_mod_gpu_resident_bytes {
                    let victim = self.stage_cache.iter().filter(|(k, _)| k.mod_id == key.mod_id).min_by_key(|(_, v)| v.last_used_seq).map(|(k, _)| k.clone());
                    let Some(vk) = victim else {
                        break;
                    };
                    self.stage_cache.remove(&vk);
                }
                self.access_seq = self.access_seq.wrapping_add(1);
                self.stage_cache.insert(key, CachedPaintStage { paint_kw, mrs: images.add(*mrs), decoded_bytes, last_used_seq: self.access_seq });
            }
            None => {}
        }
    }
}

/// A ridden vehicle mesh root with its asset name, handle and owning mod.
pub type RideMeshData = (
    Entity,
    Option<&'static VehicleAssetName>,
    Option<&'static VehicleHandleToken>,
    Option<&'static VehicleOwnerMod>,
);

/// A vehicle model primitive's material name, material handles and paint state.
pub type PaintPrimData = (
    &'static GltfMaterialName,
    Option<&'static MeshMaterial3d<StandardMaterial>>,
    Option<&'static MeshMaterial3d<CodemodPbrMaterial>>,
    Option<&'static mut PaintedPrimState>,
);

#[derive(SystemParam)]
pub struct VehiclePaintInputs<'w, 's> {
    budget: Option<Res<'w, crate::codemod_gltf::budget::AssetBudget>>,
    bridge2a: Option<Res<'w, Phase2aBridge>>,
    bridge2d: Option<Res<'w, Phase2dBridge>>,
    vehicles2d: Option<Res<'w, CodemodVehiclesRenderState>>,
    custom: Option<Res<'w, VehicleCustomState>>,
    ui_menus: Option<Res<'w, CodemodUiMenusState>>,
    ride_meshes: Query<'w, 's, RideMeshData, With<RideMesh>>,
}

#[derive(SystemParam)]
pub struct VehiclePaintQueries<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    prims: Query<'w, 's, PaintPrimData>,
    waiting: Query<'w, 's, &'static mut AwaitingPaint>,
}

/// Which vehicle (or preview model) to paint: its render root, the owning mod, and the paint
/// to show (`None` restores the factory look).
struct PaintTarget<'a> {
    root: Entity,
    mod_id: &'a str,
    desired: Option<&'a VehiclePaintSpec>,
}

/// A vehicle model just spawned, not drawn until its paint is on it: it stood plain white for a second.
#[derive(Component, Default)]
pub(crate) struct AwaitingPaint {
    age: f32,
    painted: bool,
    /// The visibility the root had before it was held back.
    shows_as: Visibility,
}

/// The longest a model is held back for its paint [design].
const PAINT_WAIT: f32 = 2.0;
/// A model with no paint asked for is held this long, for a mod that paints just after spawning [design].
const PAINT_ASKED: f32 = 0.15;
/// A held model shows at once this close to the player (game units): never both unseen and solid [design].
const PAINT_NEAR: f32 = 250.0;

/// Whether a held model is to show: painted, waited for long enough, or the player at it.
fn shows(painted: bool, age: f32, near: bool) -> bool {
    painted || near || age >= PAINT_WAIT
}

/// Keep models hidden while their paint is on its way (after everything that sets their visibility).
pub(crate) fn hold_unpainted(
    time: Res<Time<Real>>,
    mut commands: Commands,
    player: Option<Res<nvf_play::player::Player>>,
    mut held: Query<(Entity, &mut AwaitingPaint, &Transform, &mut Visibility)>,
) {
    for (entity, mut wait, at, mut visibility) in &mut held {
        if *visibility != Visibility::Hidden {
            wait.shows_as = *visibility;
        }
        wait.age += time.delta_secs();
        let near = player.as_deref().is_some_and(|p| {
            let at = nvf_play::space::to_game(at.translation);
            (p.feet[0] - at[0]).hypot(p.feet[1] - at[1]) < PAINT_NEAR && (p.feet[2] - at[2]).abs() < PAINT_NEAR
        });
        if shows(wait.painted, wait.age, near) {
            if !wait.painted && !near {
                info!("vehicle_paint: {entity:?} shown after {:.1} s without its paint", wait.age);
            }
            *visibility = wait.shows_as;
            commands.entity(entity).try_remove::<AwaitingPaint>();
        } else {
            *visibility = Visibility::Hidden;
        }
    }
}

/// The asset stores `apply_paint_to_hierarchy` reads and adds painted materials to.
struct PaintAssets<'a> {
    std_materials: &'a Assets<StandardMaterial>,
    pbr_materials: &'a mut Assets<CodemodPbrMaterial>,
}

fn apply_paint_to_hierarchy(
    target: PaintTarget,
    paint_state: &mut VehiclePaintState,
    bridge2a: &Phase2aBridge,
    limits: &CodeModAssetBudget,
    commands: &mut Commands,
    queries: &mut VehiclePaintQueries,
    assets: PaintAssets,
) -> bool {
    // Whether the model is there and every surface that takes this paint has it.
    let (mut any, mut pending) = (false, false);
    let PaintTarget { root, mod_id, desired } = target;
    let PaintAssets { std_materials, pbr_materials } = assets;
    let mut entities = Vec::new();
    entities.push(root);
    for desc in queries.children.iter_descendants(root) {
        entities.push(desc);
    }

    for entity in entities {
        let Ok((mat_name, std_h, pbr_h, painted_opt)) = queries.prims.get_mut(entity) else {
            continue;
        };
        any = true;

        match desired {
            None => {
                // Restore original factory material if this primitive was previously painted.
                if let Some(painted) = painted_opt {
                    if let Some(orig_std) = painted.orig_standard.clone() {
                        commands
                            .entity(entity)
                            .remove::<MeshMaterial3d<CodemodPbrMaterial>>()
                            .remove::<PaintedPrimState>()
                            .insert(MeshMaterial3d(orig_std));
                    } else if let Some(orig_pbr) = painted.orig_pbr.clone() {
                        commands
                            .entity(entity)
                            .remove::<PaintedPrimState>()
                            .insert(MeshMaterial3d(orig_pbr));
                    }
                }
            }
            Some(spec) => {
                if !mat_name.0.eq_ignore_ascii_case(&spec.material) {
                    continue;
                }
                if let Some(mut painted) = painted_opt {
                    let same_stage = painted.applied_mod == mod_id
                        && painted.applied_dir == spec.dir
                        && painted.applied_stage == spec.stage;
                    if same_stage && painted.applied_rgb == spec.rgb {
                        continue;
                    }
                    if same_stage {
                        // Color-only change: update uniform ONLY (no texture reload or swap).
                        if let Some(mut mat) = pbr_materials.get_mut(&painted.instance_handle) {
                            mat.extension.params.paint = CodemodPbrUniform::pack_paint(Some(spec.rgb));
                            painted.applied_rgb = spec.rgb;
                        }
                        continue;
                    }
                    // Stage (or paint dir) changed: swap the two cached stage textures + update uniform.
                    let Some(stage_tex) = paint_state.get_or_load_stage(
                        mod_id,
                        &spec.dir,
                        spec.stage,
                        bridge2a,
                        limits,
                    ) else {
                        pending = true;
                        continue;
                    };
                    if let Some(mut mat) = pbr_materials.get_mut(&painted.instance_handle) {
                        mat.base.base_color_texture = None;
                        mat.base.metallic_roughness_texture = Some(stage_tex.mrs.clone());
                        mat.base.occlusion_texture = Some(stage_tex.mrs);
                        mat.extension.paint_kw = Some(stage_tex.paint_kw);
                        mat.extension.params.paint = CodemodPbrUniform::pack_paint(Some(spec.rgb));
                        painted.applied_mod = mod_id.to_owned();
                        painted.applied_dir = spec.dir.clone();
                        painted.applied_stage = spec.stage;
                        painted.applied_rgb = spec.rgb;
                    }
                } else {
                    // First paint on this primitive: create a unique per-instance CodemodPbrMaterial
                    // so shared cached materials on other vehicles stay completely untouched.
                    let Some(stage_tex) = paint_state.get_or_load_stage(
                        mod_id,
                        &spec.dir,
                        spec.stage,
                        bridge2a,
                        limits,
                    ) else {
                        pending = true;
                        continue;
                    };
                    let (mut base, mut ext, orig_standard, orig_pbr) =
                        if let Some(MeshMaterial3d(h)) = pbr_h {
                            let Some(src) = pbr_materials.get(h) else {
                                pending = true;
                                continue;
                            };
                            (src.base.clone(), src.extension.clone(), None, Some(h.clone()))
                        } else if let Some(MeshMaterial3d(h)) = std_h {
                            let Some(src) = std_materials.get(h) else {
                                pending = true;
                                continue;
                            };
                            (src.clone(), CodemodPbrExt::default(), Some(h.clone()), None)
                        } else {
                            continue;
                        };

                    base.base_color_texture = None;
                    base.metallic_roughness_texture = Some(stage_tex.mrs.clone());
                    base.occlusion_texture = Some(stage_tex.mrs);
                    ext.paint_kw = Some(stage_tex.paint_kw);
                    ext.params.paint = CodemodPbrUniform::pack_paint(Some(spec.rgb));

                    let instance_handle = pbr_materials.add(CodemodPbrMaterial {
                        base,
                        extension: ext,
                    });
                    let mut ec = commands.entity(entity);
                    if orig_standard.is_some() {
                        ec.remove::<MeshMaterial3d<StandardMaterial>>();
                    }
                    ec.insert((
                        MeshMaterial3d(instance_handle.clone()),
                        PaintedPrimState {
                            orig_standard,
                            orig_pbr,
                            instance_handle,
                            applied_mod: mod_id.to_owned(),
                            applied_dir: spec.dir.clone(),
                            applied_stage: spec.stage,
                            applied_rgb: spec.rgb,
                        },
                    ));
                }
            }
        }
    }
    any && !pending
}

/// Tell a held model how its paint stands.
fn note_painted(waiting: &mut Query<&mut AwaitingPaint>, root: Entity, on: bool, asked: bool) {
    if let Ok(mut wait) = waiting.get_mut(root) {
        wait.painted = on && (asked || wait.age >= PAINT_ASKED);
    }
}

/// Synchronize paint color + wear stage onto all spawned mod vehicles (Phase 2D cars and
/// `RideMesh` motorcycles), live 3D mechanic showroom previews, and co-op host state.
pub fn sync_vehicle_paint(
    mut commands: Commands,
    mut state: ResMut<VehiclePaintState>,
    inputs: VehiclePaintInputs,
    mut queries: VehiclePaintQueries,
    std_materials: Option<Res<Assets<StandardMaterial>>>,
    mut pbr_materials: Option<ResMut<Assets<CodemodPbrMaterial>>>,
    mut images: Option<ResMut<Assets<Image>>>,
) {
    let (Some(bridge2a), Some(std_mats), Some(pbr_mats), Some(images)) = (
        inputs.bridge2a.as_deref(),
        std_materials.as_deref(),
        pbr_materials.as_deref_mut(),
        images.as_deref_mut(),
    ) else {
        return;
    };
    let limits = inputs
        .budget
        .as_deref()
        .map(|b| b.effective())
        .unwrap_or_default();
    state.advance_loading(&limits, images);
    let is_guest = state.coop_connected && !state.coop_is_host;
    let mut host_next: BTreeMap<u32, VehiclePaintSync> = BTreeMap::new();
    let mut label_counts: BTreeMap<String, usize> = BTreeMap::new();
    // A visible `preview-3d` that frames a live vehicle with the game camera (`vehicle=`)
    // shows its preview paint on that vehicle itself (only drawn, never synced or saved).
    let live_preview_paint: BTreeMap<u64, VehiclePaintSpec> =
        match (inputs.custom.as_deref(), inputs.ui_menus.as_deref()) {
            (Some(custom), Some(ui_menus)) => custom
                .preview_paints()
                .iter()
                .filter_map(|((panel_key, widget_id), paint)| {
                    let token = ui_menus.preview_live_vehicle(panel_key, widget_id)?;
                    Some((token, paint.clone()?))
                })
                .collect(),
            _ => BTreeMap::new(),
        };

    // 1. Phase 2D vehicles (sorted identically to `vehicle_lights` for matching `vehicle_id`).
    if let (Some(bridge2d), Some(vehicles2d)) =
        (inputs.bridge2d.as_deref(), inputs.vehicles2d.as_deref())
    {
        let mut snapshot = bridge2d.render_snapshot();
        snapshot.sort_by_key(|v| v.token);
        for item in snapshot {
            let Some(rv) = vehicles2d.get_rendered(item.token) else {
                continue;
            };
            let label = vehicle_label_from_asset(&item.asset, &item.vehicle_key);
            let ord = {
                let c = label_counts.entry(label.to_ascii_lowercase()).or_insert(0);
                let cur = *c;
                *c += 1;
                cur
            };
            let vehicle_id = vehicle_id_for(&label, ord);

            // A guest has the host's paint for this very car (`CoopVehicle::paint`). The host's
            // table goes by the order cars are drawn in, which is not the same in both games.
            let desired = item.paint.clone();

            if !is_guest {
                if let Some(ref p) = desired {
                    host_next.insert(
                        vehicle_id,
                        VehiclePaintSync {
                            vehicle_id,
                            rgb: p.rgb,
                            stage: p.stage,
                        },
                    );
                }
            }

            let shown = live_preview_paint.get(&item.token.get()).cloned().or(desired);
            let on = apply_paint_to_hierarchy(
                PaintTarget { root: rv.root, mod_id: &item.mod_id, desired: shown.as_ref() },
                &mut state,
                bridge2a,
                &limits,
                &mut commands,
                &mut queries,
                PaintAssets { std_materials: std_mats, pbr_materials: &mut *pbr_mats },
            );
            note_painted(&mut queries.waiting, rv.root, on, shown.is_some());
        }
    }

    // 2. Motorcycles (`RideMesh`), sorted identically to `vehicle_lights`.
    let mut bikes: Vec<_> = inputs.ride_meshes.iter().collect();
    bikes.sort_by_key(|(e, _, _, _)| *e);
    for (root, asset_name, handle_tok, owner_mod) in bikes {
        let label = vehicle_label_from_asset(
            asset_name.map_or("moto.glb", |a| a.0.as_str()),
            "moto",
        );
        let ord = {
            let c = label_counts.entry(label.to_ascii_lowercase()).or_insert(0);
            let cur = *c;
            *c += 1;
            cur
        };
        // A bound bike has the same persistent identity as its seats and lights.
        // Only legacy, unbound meshes need the asset and draw ordinal.
        let vehicle_id = inputs.bridge2d.as_deref()
            .and_then(|bridge| bridge.bound_ride_key(handle_tok?.0))
            .map_or_else(
                || vehicle_id_for(&label, ord),
                |key| crate::vehicle_passengers::mount_seat_id(&key),
            );
        let mod_id = owner_mod.map_or("moto-test", |m| m.0.as_str());

        let local_paint = inputs.custom.as_deref().and_then(|cs| {
            handle_tok
                .and_then(|t| cs.get_by_token(t.0))
                .or_else(|| cs.get_by_key("moto-bike"))
                .and_then(|r| r.paint.clone())
        });

        if local_paint.is_some() && state.logged_bikes.insert((root, handle_tok.map(|t| t.0))) {
            info!(
                "vehicle_paint: bike root={root:?} token={:?} id={vehicle_id:08X} paint={:?}",
                handle_tok.map(|t| t.0),
                local_paint.as_ref().map(|p| (p.rgb, p.stage, p.material.clone()))
            );
        }
        if local_paint.is_none() && handle_tok.is_some() && state.logged_bikes.insert((root, None)) {
            info!(
                "vehicle_paint: bike root={root:?} token={:?} has no paint entry",
                handle_tok.map(|t| t.0)
            );
        }
        let desired = if is_guest {
            state.host_paint_for(vehicle_id).map(|sync| {
                let mat = local_paint
                    .as_ref()
                    .map(|p| p.material.as_str())
                    .unwrap_or(DEFAULT_PAINT_MATERIAL);
                let dir = local_paint
                    .as_ref()
                    .map(|p| p.dir.as_str())
                    .unwrap_or(DEFAULT_PAINT_DIR);
                VehiclePaintSpec::new(sync.rgb, sync.stage, Some(mat), Some(dir))
            })
        } else {
            local_paint
        };

        if !is_guest {
            if let Some(ref p) = desired {
                host_next.insert(
                    vehicle_id,
                    VehiclePaintSync {
                        vehicle_id,
                        rgb: p.rgb,
                        stage: p.stage,
                    },
                );
            }
        }

        let shown = handle_tok
            .and_then(|t| live_preview_paint.get(&t.0).cloned())
            .or(desired);
        let on = apply_paint_to_hierarchy(
            PaintTarget { root, mod_id, desired: shown.as_ref() },
            &mut state,
            bridge2a,
            &limits,
            &mut commands,
            &mut queries,
            PaintAssets { std_materials: std_mats, pbr_materials: &mut *pbr_mats },
        );
        note_painted(&mut queries.waiting, root, on, shown.is_some());
    }

    if !is_guest {
        state.host_authoritative = host_next;
    }

    // 3. Live Preview3d showroom/work models targeted via `preview:<panel_key>:<widget_id>`.
    if let (Some(custom), Some(ui_menus)) = (inputs.custom.as_deref(), inputs.ui_menus.as_deref()) {
        for ((panel_key, widget_id), paint_opt) in custom.preview_paints() {
            if let Some((mod_id, model_root)) = ui_menus.preview_model_root(panel_key, widget_id) {
                let _ = apply_paint_to_hierarchy(
                    PaintTarget { root: model_root, mod_id: &mod_id, desired: paint_opt.as_ref() },
                    &mut state,
                    bridge2a,
                    &limits,
                    &mut commands,
                    &mut queries,
                    PaintAssets { std_materials: std_mats, pbr_materials: &mut *pbr_mats },
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemod_gltf_pbr::{eval_vehicle_paint_linear, eval_vehicle_paint_srgb, srgb_to_linear_channel};

    fn make_solid_png(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, width, height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("png header");
            let mut data = Vec::with_capacity((width * height * 4) as usize);
            for _ in 0..(width * height) {
                data.extend_from_slice(&rgba);
            }
            writer.write_image_data(&data).expect("png data");
        }
        out
    }

    #[test]
    fn a_model_is_held_until_painted_but_not_for_ever_nor_under_the_players_feet() {
        assert!(!shows(false, 0.5, false));
        assert!(shows(true, 0.0, false));
        assert!(shows(false, PAINT_WAIT, false));
        assert!(shows(false, 0.0, true));
    }

    #[test]
    fn uniform_pack_paint_and_paint_off_leaves_material_unchanged() {
        let default_ext = CodemodPbrExt::default();
        assert_eq!(default_ext.params.paint, Vec4::ZERO);
        assert!(default_ext.params.paint.w <= 0.5);
        assert!(default_ext.paint_kw.is_none());

        assert_eq!(CodemodPbrUniform::pack_paint(None), Vec4::ZERO);
        assert_eq!(
            CodemodPbrUniform::pack_paint(Some([164, 53, 47])),
            Vec4::new(164.0, 53.0, 47.0, 1.0)
        );
    }

    #[test]
    fn cpu_shader_formula_matches_bake_py_math_on_known_pixels() {
        // Pixel 1: pure surviving paint (K = [0, 0, 0], W = 255 -> 1.0), shade byte 176
        // (shade = 176/255 * 1.45 = 1.0007843), paint color = red (#A4352F = [164, 53, 47]).
        let srgb_p1 = eval_vehicle_paint_srgb([0, 0, 0, 255], 176, [164, 53, 47]);
        let shade1 = (176.0_f32 / 255.0) * 1.45;
        assert!((srgb_p1[0] - (shade1 * 164.0).clamp(0.0, 255.0)).abs() < 1e-4);
        assert!((srgb_p1[1] - (shade1 * 53.0).clamp(0.0, 255.0)).abs() < 1e-4);
        assert!((srgb_p1[2] - (shade1 * 47.0).clamp(0.0, 255.0)).abs() < 1e-4);

        // Pixel 2: partially chipped/rusted paint (K = [62, 34, 21], W = 128 -> ~0.50196),
        // shade byte 210 (shade = 210/255 * 1.45 = 1.1941176), paint color = cyan/teal [69, 113, 119].
        let srgb_p2 = eval_vehicle_paint_srgb([62, 34, 21, 128], 210, [69, 113, 119]);
        let w2 = 128.0_f32 / 255.0;
        let shade2 = (210.0_f32 / 255.0) * 1.45;
        let want_p2 = [
            (62.0 + w2 * (shade2 * 69.0).clamp(0.0, 255.0)).clamp(0.0, 255.0),
            (34.0 + w2 * (shade2 * 113.0).clamp(0.0, 255.0)).clamp(0.0, 255.0),
            (21.0 + w2 * (shade2 * 119.0).clamp(0.0, 255.0)).clamp(0.0, 255.0),
        ];
        for c in 0..3 {
            assert!((srgb_p2[c] - want_p2[c]).abs() < 1e-4, "channel {c} mismatch");
        }

        // Pixel 3: unpainted rust/steel/tire/leather (W = 0) MUST never be recolored regardless of paint RGB.
        let srgb_rust_red = eval_vehicle_paint_srgb([110, 58, 35, 0], 200, [255, 0, 255]);
        let srgb_rust_blue = eval_vehicle_paint_srgb([110, 58, 35, 0], 200, [0, 255, 0]);
        assert_eq!(srgb_rust_red, [110.0, 58.0, 35.0]);
        assert_eq!(srgb_rust_blue, [110.0, 58.0, 35.0]);

        // Verify exact sRGB EOTF (not pow 2.2) and base_factor multiplication.
        let lin = eval_vehicle_paint_linear([62, 34, 21, 128], 210, [69, 113, 119], [0.8, 0.9, 1.0]);
        assert!((lin[0] - srgb_to_linear_channel(want_p2[0] / 255.0) * 0.8).abs() < 1e-5);
        assert!((lin[1] - srgb_to_linear_channel(want_p2[1] / 255.0) * 0.9).abs() < 1e-5);
        assert!((lin[2] - srgb_to_linear_channel(want_p2[2] / 255.0) * 1.0).abs() < 1e-5);
        // Linear segment of exact sRGB EOTF near zero (u = 0.02 <= 0.04045 -> u / 12.92).
        assert!((srgb_to_linear_channel(0.02) - (0.02 / 12.92)).abs() < 1e-6);
    }

    #[test]
    fn build_paint_stage_images_enforces_linear_format_mipmaps_and_asset_budget() {
        let p_png = make_solid_png(16, 16, [10, 20, 30, 255]);
        let m_png = make_solid_png(16, 16, [255, 128, 0, 176]);
        let limits = CodeModAssetBudget::standard();

        let (p_img, m_img, bytes) =
            build_paint_stage_images(&p_png, &m_png, &limits, 0).expect("valid paint stage");
        assert_eq!(bytes, 16 * 16 * 4 * 2);
        assert_eq!(
            p_img.texture_descriptor.format,
            bevy::render::render_resource::TextureFormat::Rgba8Unorm
        );
        assert_eq!(
            m_img.texture_descriptor.format,
            bevy::render::render_resource::TextureFormat::Rgba8Unorm
        );
        assert_eq!(p_img.texture_descriptor.mip_level_count, 5); // 16 -> 8 -> 4 -> 2 -> 1
        assert_eq!(m_img.texture_descriptor.mip_level_count, 5);

        // Reject when texture count budget would be exceeded.
        let err_count = build_paint_stage_images(&p_png, &m_png, &limits, limits.max_textures - 1);
        assert!(err_count.is_err());

        // Reject when decoded texture byte budget would be exceeded.
        let mut tight = limits;
        tight.max_total_texture_bytes = 1024;
        assert!(build_paint_stage_images(&p_png, &m_png, &tight, 0).is_err());

        // Reject when dimension exceeds max_texture_dim.
        let mut small_dim = limits;
        small_dim.max_texture_dim = 8;
        assert!(build_paint_stage_images(&p_png, &m_png, &small_dim, 0).is_err());
    }

    #[test]
    fn a_stage_is_made_once_off_the_frame_and_lands_a_texture_at_a_time() {
        let mut state = VehiclePaintState::default();
        let mut images = Assets::<Image>::default();
        let limits = CodeModAssetBudget::standard();
        let key = |stage| PaintStageKey { mod_id: "m".into(), dir: "d".into(), stage };
        let png = make_solid_png(16, 16, [10, 20, 30, 255]);
        // Two stages asked for quickly, and nothing drawn wants either any more.
        for stage in [1, 2] {
            let png = png.clone();
            let job = std::thread::spawn(move || build_paint_stage_images(&png, &png, &limits, 0));
            state.loading.insert(key(stage), Loading::Reading(job));
        }
        let mut most_a_frame = 0;
        while !state.loading.is_empty() {
            let before = images.len();
            state.advance_loading(&limits, &mut images);
            most_a_frame = most_a_frame.max(images.len() - before);
            std::thread::yield_now();
        }
        assert_eq!(most_a_frame, 1);
        assert_eq!(images.len(), 4);
        assert!(state.stage_cache.contains_key(&key(1)) && state.stage_cache.contains_key(&key(2)));

        // A stage that cannot be read is asked for once, then given up.
        let bridge = Phase2aBridge::default();
        assert!(state.get_or_load_stage("m", "d", 3, &bridge, &limits).is_none());
        assert!(state.get_or_load_stage("m", "d", 3, &bridge, &limits).is_none());
        assert_eq!(state.loading.len(), 1);
        while !state.loading.is_empty() {
            state.advance_loading(&limits, &mut images);
            std::thread::yield_now();
        }
        assert!(state.failed_stages.contains(&key(3)));
        assert!(state.get_or_load_stage("m", "d", 3, &bridge, &limits).is_none() && state.loading.is_empty());
    }

    #[test]
    fn bound_bike_paint_follows_the_host_object_across_reorder_and_removal() {
        use nvf_play::codemod_p2a::fnv_codemod::{
            modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind},
            owned_handles::HandleToken,
            phase2a::{MeshInstanceSpec, MeshTransform},
            phase2d::{ObjectSpec, Phase2dAction, Phase2dCommand, Phase2dHost},
        };

        const MOD: &str = "moto-armor";
        const ASSET: &str = "assets/meshes/moto.glb";

        fn scene(host: bool) -> App {
            let mut app = App::new();
            let mut state = VehiclePaintState::default();
            state.set_coop_role(true, host);
            // No file reads or GPU needed to exercise material selection.
            for stage in [1, 4] {
                state.stage_cache.insert(
                    PaintStageKey { mod_id: MOD.into(), dir: DEFAULT_PAINT_DIR.into(), stage },
                    CachedPaintStage {
                        paint_kw: default(), mrs: default(), decoded_bytes: 0, last_used_seq: 0,
                    },
                );
            }
            app.insert_resource(state)
                .insert_resource(Phase2dBridge::new())
                .init_resource::<Phase2aBridge>()
                .init_resource::<VehicleCustomState>()
                .init_resource::<Assets<StandardMaterial>>()
                .init_resource::<Assets<CodemodPbrMaterial>>()
                .init_resource::<Assets<Image>>()
                .add_systems(Update, sync_vehicle_paint);
            app
        }

        fn bike(app: &mut App, raw: u64, slot: &str, local: &VehiclePaintSpec) -> Entity {
            let world = app.world_mut();
            world.resource::<Phase2dBridge>().apply_actions(&[Phase2dAction::Command {
                owner: OwnerScope::new(SessionEpoch(1), MOD, InstanceGeneration(1), TierKind::Gameplay),
                command: Phase2dCommand::BindObject {
                    token: HandleToken::new(raw).unwrap(),
                    persist_id: slot.into(),
                    data: None,
                    spec: ObjectSpec::Mesh(MeshInstanceSpec {
                        asset: ASSET.into(),
                        transform: MeshTransform {
                            translation: [0.; 3], rotation: [0., 0., 0., 1.], scale: 1.,
                        },
                        tint: None,
                        visible: true,
                    }),
                },
            }]);
            world.resource_mut::<VehicleCustomState>().set_paint_by_token(raw, Some(local.clone()));
            let mat = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
            world.spawn((
                RideMesh {
                    rider: Entity::PLACEHOLDER, seat_rear: None, steer: None,
                    grip_l: None, grip_r: None, peg_l: None, peg_r: None,
                    wheel_f: None, wheel_r: None, display_name: None, stand: None,
                },
                VehicleAssetName(ASSET.into()), VehicleOwnerMod(MOD.into()), VehicleHandleToken(raw),
                GltfMaterialName(DEFAULT_PAINT_MATERIAL.into()), MeshMaterial3d(mat),
            )).id()
        }

        fn sync(host: &mut App, guest: &mut App) {
            host.update();
            let wire = host.world().resource::<VehiclePaintState>().wire_paint_entries();
            guest.world_mut().resource_mut::<VehiclePaintState>().guest_apply_host_paints(&wire);
            guest.update();
        }

        fn shown(app: &App, root: Entity) -> Option<([u8; 3], u8)> {
            app.world().get::<PaintedPrimState>(root).map(|p| (p.applied_rgb, p.applied_stage))
        }

        let red = VehiclePaintSpec::new([230, 10, 10], 1, None, None);
        let blue = VehiclePaintSpec::new([10, 10, 230], 4, None, None);
        let mut host = scene(true);
        let a = bike(&mut host, 1, "Bike", &red);
        bike(&mut host, 2, "bike", &blue);
        // Opposite draw order, unrelated handles, stale local colours and case-sensitive IDs.
        let mut guest = scene(false);
        let b_copy = bike(&mut guest, 71, "bike", &red);
        sync(&mut host, &mut guest);
        assert_eq!(shown(&guest, b_copy), Some((blue.rgb, blue.stage)));
        let a_copy = bike(&mut guest, 92, "Bike", &blue);
        sync(&mut host, &mut guest);
        let id = crate::vehicle_passengers::mount_seat_id("object:moto-armor/bike");
        assert_eq!(host.world().resource::<VehiclePaintState>().host_paint_for(id),
            Some(VehiclePaintSync { vehicle_id: id, rgb: blue.rgb, stage: blue.stage }));
        assert_eq!(shown(&guest, b_copy), Some((blue.rgb, blue.stage)));
        assert_eq!(shown(&guest, a_copy), Some((red.rgb, red.stage)));

        // The new snapshot can beat removal of the old mesh on the guest.
        host.world_mut().despawn(a);
        sync(&mut host, &mut guest);
        assert_eq!(shown(&guest, a_copy), None);
        assert_eq!(shown(&guest, b_copy), Some((blue.rgb, blue.stage)));
        guest.world_mut().despawn(a_copy);
        guest.update();
        assert_eq!(shown(&guest, b_copy), Some((blue.rgb, blue.stage)));
    }

    #[test]
    fn coop_host_authoritative_paint_wire_roundtrip() {
        let mut host = VehiclePaintState::default();
        host.set_coop_role(true, true);
        let vid = vehicle_id_for("moto", 0);
        host.host_authoritative.insert(
            vid,
            VehiclePaintSync {
                vehicle_id: vid,
                rgb: [164, 53, 47],
                stage: 3,
            },
        );
        let wire = host.wire_paint_entries();
        assert_eq!(wire.len(), 1);

        let mut ps = nvf_coop::net::PlayerState::at(
            nvf_coop::net::Place::Exterior(0xDA726),
            [0.0; 3],
            0.0,
        );
        ps.set_vehicle_paints(&wire);
        assert_eq!(ps.vehicle_paints(), wire.as_slice());

        let mut guest = VehiclePaintState::default();
        guest.set_coop_role(true, false);
        guest.guest_apply_host_paints(ps.vehicle_paints());
        assert_eq!(
            guest.host_paint_for(vid),
            Some(VehiclePaintSync {
                vehicle_id: vid,
                rgb: [164, 53, 47],
                stage: 3,
            })
        );
    }
}
