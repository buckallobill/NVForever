//! Code Mods 0.3.1 PBR material extension, mipmap chain generator, and shared
//! glTF asset cache (`A1` + `B1` v0.3.1 + `C5` diagnostics).

use bevy::asset::{embedded_asset, RenderAssetUsages};
use bevy::image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor};
use bevy::math::Affine2;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline};
use bevy::render::render_resource::{RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat};
use bevy::shader::ShaderRef;
use std::collections::BTreeMap;
use std::sync::LazyLock;

const CODEMOD_PBR_SHADER: &str = "embedded://nvforever/codemod_pbr.wesl";

pub type CodemodPbrMaterial = ExtendedMaterial<StandardMaterial, CodemodPbrExt>;

pub type CodemodGltfCacheParams<'w> = (
    Option<ResMut<'w, Assets<CodemodPbrMaterial>>>,
    Option<ResMut<'w, CodemodAssetCache>>,
    Option<ResMut<'w, Assets<SkinnedMeshInverseBindposes>>>,
);

/// Uniform data for per-slot `KHR_texture_transform`, `normalTexture.scale`,
/// `occlusionTexture.strength`, and optional vehicle paint color when a glTF
/// material diverges from Bevy's single shared `StandardMaterial::uv_transform`,
/// unit normal/occlusion factors, or uses baked vehicle paint maps.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
pub struct CodemodPbrUniform {
    pub normal_uv0: Vec4,
    pub normal_uv1: Vec4,
    pub mr_uv0: Vec4,
    pub mr_uv1: Vec4,
    pub occlusion_uv0: Vec4,
    pub occlusion_uv1: Vec4,
    pub emissive_uv0: Vec4,
    pub emissive_uv1: Vec4,
    pub scalars: Vec4,
    /// Vehicle paint parameters: `xyz` = paint color in sRGB `0..=255`, `w = 1.0` when painted,
    /// `0.0` when unpainted (bit-for-bit passthrough).
    pub paint: Vec4,
}

impl CodemodPbrUniform {
    pub fn pack_slot(affine: Affine2, uv_channel: u32) -> (Vec4, Vec4) {
        let c0 = affine.matrix2.x_axis;
        let c1 = affine.matrix2.y_axis;
        let t = affine.translation;
        (
            Vec4::new(c0.x, c0.y, c1.x, c1.y),
            Vec4::new(t.x, t.y, uv_channel as f32, 0.0),
        )
    }

    /// Pack an optional sRGB `[0..=255]` vehicle paint color into the shader uniform.
    /// `None` yields `Vec4::ZERO` (`w == 0.0`), leaving unpainted materials untouched.
    pub fn pack_paint(rgb: Option<[u8; 3]>) -> Vec4 {
        match rgb {
            Some([r, g, b]) => Vec4::new(r as f32, g as f32, b as f32, 1.0),
            None => Vec4::ZERO,
        }
    }
}

/// Exact IEC 61966-2-1 sRGB-to-linear transfer function matching `codemod_pbr.wesl`.
#[cfg(test)]
#[inline]
pub fn srgb_to_linear_channel(u: f32) -> f32 {
    let c = u.clamp(0.0, 1.0);
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Pure-Rust CPU mirror of the `codemod_pbr.wesl` vehicle paint sRGB math (`bake.py` formula):
/// `col = K + W * clamp(shade * rgb, 0, 255)` with `shade = (mrs_alpha / 255) * 1.45`.
#[cfg(test)]
pub fn eval_vehicle_paint_srgb(kw_rgba: [u8; 4], mrs_alpha: u8, paint_rgb: [u8; 3]) -> [f32; 3] {
    let w = kw_rgba[3] as f32 / 255.0;
    let shade = (mrs_alpha as f32 / 255.0) * 1.45;
    let mut out = [0.0_f32; 3];
    for c in 0..3 {
        let tinted = (shade * paint_rgb[c] as f32).clamp(0.0, 255.0);
        out[c] = (kw_rgba[c] as f32 + w * tinted).clamp(0.0, 255.0);
    }
    out
}

/// Pure-Rust CPU mirror of `codemod_pbr.wesl`'s final painted linear RGB base color
/// (`srgb_to_linear(srgb / 255) * base_factor`).
#[cfg(test)]
pub fn eval_vehicle_paint_linear(
    kw_rgba: [u8; 4],
    mrs_alpha: u8,
    paint_rgb: [u8; 3],
    base_factor: [f32; 3],
) -> [f32; 3] {
    let srgb = eval_vehicle_paint_srgb(kw_rgba, mrs_alpha, paint_rgb);
    [
        srgb_to_linear_channel(srgb[0] / 255.0) * base_factor[0],
        srgb_to_linear_channel(srgb[1] / 255.0) * base_factor[1],
        srgb_to_linear_channel(srgb[2] / 255.0) * base_factor[2],
    ]
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default, PartialEq)]
#[bind_group_data(CodemodPbrKey)]
pub struct CodemodPbrExt {
    #[uniform(100)]
    pub params: CodemodPbrUniform,
    /// Linear RGBA8 paint atlas (`RGB = K` in sRGB 0..255, `A = W` paint weight 0..1).
    /// Bound only when `params.paint.w > 0.5`; `None` for unpainted materials.
    #[texture(101)]
    #[sampler(102)]
    pub paint_kw: Option<Handle<Image>>,
    /// A dust puff lit by its card's own facing, not like open ground.
    pub facing_light: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodemodPbrKey {
    dust: bool,
    facing_light: bool,
}

impl From<&CodemodPbrExt> for CodemodPbrKey {
    fn from(ext: &CodemodPbrExt) -> Self {
        Self { dust: ext.params.scalars.w > 0.0, facing_light: ext.facing_light }
    }
}

impl MaterialExtension for CodemodPbrExt {
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if key.bind_group_data.dust {
            if let Some(fragment) = &mut descriptor.fragment {
                fragment.shader_defs.push("NVF_CODEMOD_DUST".into());
                if key.bind_group_data.facing_light {
                    fragment.shader_defs.push("NVF_CODEMOD_DUST_FACING".into());
                }
            }
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        CODEMOD_PBR_SHADER.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        CODEMOD_PBR_SHADER.into()
    }
}

fn sync_import_limits(settings: Option<Res<crate::codemod_gltf::budget::AssetBudget>>, mut cache: ResMut<CodemodAssetCache>) {
    if let Some(settings) = settings.filter(|s| s.is_changed()) {
        cache.limits = settings.effective();
    }
}

pub struct CodemodPbrPlugin;

impl Plugin for CodemodPbrPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "codemod_pbr.wesl");
        app.add_plugins(MaterialPlugin::<CodemodPbrMaterial>::default())
            .init_resource::<CodemodAssetCache>()
            .add_systems(PreUpdate, sync_import_limits)
            .add_systems(PostUpdate, crate::codemod_gltf::far::select
                .after(bevy::transform::TransformSystems::Propagate)
                .after(bevy::camera::CameraUpdateSystems)
                .before(bevy::camera::visibility::VisibilitySystems::CheckVisibility));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MipKind {
    NoMips,
    ColorSrgb,
    AlphaMask { cutoff_u8: u8 },
    NormalMap,
    LinearData,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GltfSamplerKey {
    pub mag_linear: bool,
    pub min_linear: bool,
    pub mip_linear: bool,
    pub generate_mips: bool,
    pub wrap_u: u32,
    pub wrap_v: u32,
}

impl Default for GltfSamplerKey {
    fn default() -> Self {
        Self {
            mag_linear: true,
            min_linear: true,
            mip_linear: true,
            generate_mips: true,
            wrap_u: 10497, // REPEAT
            wrap_v: 10497, // REPEAT
        }
    }
}

impl GltfSamplerKey {
    pub fn legacy() -> Self {
        Self {
            generate_mips: false,
            ..Self::default()
        }
    }

    pub fn to_image_sampler(self) -> ImageSampler {
        let addr = |wrap: u32| match wrap {
            33071 => ImageAddressMode::ClampToEdge,
            33648 => ImageAddressMode::MirrorRepeat,
            _ => ImageAddressMode::Repeat,
        };
        let mag_filter = if self.mag_linear {
            ImageFilterMode::Linear
        } else {
            ImageFilterMode::Nearest
        };
        let min_filter = if self.min_linear {
            ImageFilterMode::Linear
        } else {
            ImageFilterMode::Nearest
        };
        let mipmap_filter = if self.mip_linear {
            ImageFilterMode::Linear
        } else {
            ImageFilterMode::Nearest
        };
        ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: addr(self.wrap_u),
            address_mode_v: addr(self.wrap_v),
            mag_filter,
            min_filter,
            mipmap_filter,
            ..ImageSamplerDescriptor::linear()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ImageRoleKey {
    pub image_idx: usize,
    pub is_srgb: bool,
    pub mip_kind: MipKind,
    pub sampler: GltfSamplerKey,
}

#[derive(Clone)]
pub struct DecodedRawRgba {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

static SRGB_TO_LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut lut = [0.0_f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let u = i as f32 / 255.0;
        *slot = if u <= 0.04045 {
            u / 12.92
        } else {
            ((u + 0.055) / 1.055).powf(2.4)
        };
    }
    lut
});

#[inline]
fn linear_to_srgb_u8(l: f32) -> u8 {
    let c = l.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// Build a Bevy [`Image`] from decoded base RGBA8 bytes, generating a full mipmap
/// chain down to 1×1 when `mip_kind != MipKind::NoMips && sampler.generate_mips`.
pub fn build_mipmapped_gltf_image(
    raw: &DecodedRawRgba,
    is_srgb: bool,
    mip_kind: MipKind,
    sampler: GltfSamplerKey,
) -> Result<Image, String> {
    mips_from_base(raw.width, raw.height, &raw.rgba, is_srgb, mip_kind, sampler)
}

pub(super) fn mips_from_base(
    w: u32,
    h: u32,
    rgba: &[u8],
    is_srgb: bool,
    mip_kind: MipKind,
    sampler: GltfSamplerKey,
) -> Result<Image, String> {
    let expected_base = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "glTF image pixel count overflow".to_owned())?;
    if rgba.len() != expected_base {
        return Err("glTF raw RGBA buffer length mismatch".into());
    }

    let format = if is_srgb {
        TextureFormat::Rgba8UnormSrgb
    } else {
        TextureFormat::Rgba8Unorm
    };
    let wants_mips = mip_kind != MipKind::NoMips && sampler.generate_mips;
    let mip_count: u32 = if wants_mips {
        32 - w.max(h).leading_zeros()
    } else {
        1
    };

    let mut total_bytes: usize = 0;
    for level in 0..mip_count {
        let lw = (w >> level).max(1) as usize;
        let lh = (h >> level).max(1) as usize;
        total_bytes = total_bytes
            .checked_add(lw * lh * 4)
            .ok_or_else(|| "glTF mip chain size overflow".to_owned())?;
    }

    let mut data = Vec::with_capacity(total_bytes);
    data.extend_from_slice(rgba);

    if mip_count > 1 {
        let srgb_lut = &*SRGB_TO_LINEAR;
        let target_alpha_cov: f32 = match mip_kind {
            MipKind::AlphaMask { cutoff_u8 } => {
                let passing = rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|px| px[3] >= cutoff_u8)
                    .count();
                passing as f32 / (w as usize * h as usize).max(1) as f32
            }
            _ => 0.0,
        };

        let mut prev_w = w;
        let mut prev_h = h;
        let mut prev_start = 0;

        for _level in 1..mip_count {
            let next_w = (prev_w / 2).max(1);
            let next_h = (prev_h / 2).max(1);
            // Read the preceding level and write the next in the final, pre-sized allocation.
            let next_start = data.len();
            data.resize(next_start + next_w as usize * next_h as usize * 4, 0);
            let (written, next_buf) = data.split_at_mut(next_start);
            let prev_buf = &written[prev_start..];
            let mut alpha_floats: Vec<f32> = if matches!(mip_kind, MipKind::AlphaMask { .. }) {
                Vec::with_capacity(next_w as usize * next_h as usize)
            } else {
                Vec::new()
            };

            let odd_w = prev_w > 1 && !prev_w.is_multiple_of(2);
            let odd_h = prev_h > 1 && !prev_h.is_multiple_of(2);

            for dy in 0..next_h {
                let sy0 = dy * 2;
                let tap_y = if prev_h == 1 {
                    1
                } else if odd_h && dy + 1 == next_h {
                    3
                } else {
                    2
                };
                for dx in 0..next_w {
                    let sx0 = dx * 2;
                    let tap_x = if prev_w == 1 {
                        1
                    } else if odd_w && dx + 1 == next_w {
                        3
                    } else {
                        2
                    };
                    let dst_idx = (dy as usize * next_w as usize + dx as usize) * 4;
                    let count = (tap_x * tap_y) as f32;

                    match mip_kind {
                        MipKind::NormalMap => {
                            let mut nx = 0.0_f32;
                            let mut ny = 0.0_f32;
                            let mut nz = 0.0_f32;
                            for oy in 0..tap_y {
                                let py = (sy0 + oy).min(prev_h - 1) as usize;
                                for ox in 0..tap_x {
                                    let px = (sx0 + ox).min(prev_w - 1) as usize;
                                    let si = (py * prev_w as usize + px) * 4;
                                    nx += prev_buf[si] as f32 / 255.0 * 2.0 - 1.0;
                                    ny += prev_buf[si + 1] as f32 / 255.0 * 2.0 - 1.0;
                                    nz += prev_buf[si + 2] as f32 / 255.0 * 2.0 - 1.0;
                                }
                            }
                            let v = Vec3::new(nx, ny, nz).normalize_or(Vec3::Z);
                            next_buf[dst_idx] =
                                ((v.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                            next_buf[dst_idx + 1] =
                                ((v.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                            next_buf[dst_idx + 2] =
                                ((v.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0).round() as u8;
                            next_buf[dst_idx + 3] = 255;
                        }
                        MipKind::ColorSrgb | MipKind::AlphaMask { .. } => {
                            let mut r = 0.0_f32;
                            let mut g = 0.0_f32;
                            let mut b = 0.0_f32;
                            let mut a = 0.0_f32;
                            for oy in 0..tap_y {
                                let py = (sy0 + oy).min(prev_h - 1) as usize;
                                for ox in 0..tap_x {
                                    let px = (sx0 + ox).min(prev_w - 1) as usize;
                                    let si = (py * prev_w as usize + px) * 4;
                                    r += srgb_lut[prev_buf[si] as usize];
                                    g += srgb_lut[prev_buf[si + 1] as usize];
                                    b += srgb_lut[prev_buf[si + 2] as usize];
                                    a += prev_buf[si + 3] as f32;
                                }
                            }
                            next_buf[dst_idx] = linear_to_srgb_u8(r / count);
                            next_buf[dst_idx + 1] = linear_to_srgb_u8(g / count);
                            next_buf[dst_idx + 2] = linear_to_srgb_u8(b / count);
                            let avg_a = a / count;
                            next_buf[dst_idx + 3] = avg_a.round().clamp(0.0, 255.0) as u8;
                            if matches!(mip_kind, MipKind::AlphaMask { .. }) {
                                alpha_floats.push(avg_a);
                            }
                        }
                        MipKind::LinearData | MipKind::NoMips => {
                            let mut r = 0.0_f32;
                            let mut g = 0.0_f32;
                            let mut b = 0.0_f32;
                            let mut a = 0.0_f32;
                            for oy in 0..tap_y {
                                let py = (sy0 + oy).min(prev_h - 1) as usize;
                                for ox in 0..tap_x {
                                    let px = (sx0 + ox).min(prev_w - 1) as usize;
                                    let si = (py * prev_w as usize + px) * 4;
                                    r += prev_buf[si] as f32;
                                    g += prev_buf[si + 1] as f32;
                                    b += prev_buf[si + 2] as f32;
                                    a += prev_buf[si + 3] as f32;
                                }
                            }
                            next_buf[dst_idx] = (r / count).round().clamp(0.0, 255.0) as u8;
                            next_buf[dst_idx + 1] = (g / count).round().clamp(0.0, 255.0) as u8;
                            next_buf[dst_idx + 2] = (b / count).round().clamp(0.0, 255.0) as u8;
                            next_buf[dst_idx + 3] = (a / count).round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }

            if let MipKind::AlphaMask { cutoff_u8 } = mip_kind {
                if target_alpha_cov > 0.0 && target_alpha_cov < 1.0 && !alpha_floats.is_empty() {
                    let total_px = alpha_floats.len() as f32;
                    let mut lo = 0.25_f32;
                    let mut hi = 4.0_f32;
                    for _ in 0..12 {
                        let mid = 0.5 * (lo + hi);
                        let pass = alpha_floats
                            .iter()
                            .filter(|&&a| (a * mid).round().clamp(0.0, 255.0) as u8 >= cutoff_u8)
                            .count() as f32
                            / total_px;
                        if pass < target_alpha_cov {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    let scale = 0.5 * (lo + hi);
                    for (i, &a) in alpha_floats.iter().enumerate() {
                        next_buf[i * 4 + 3] = (a * scale).round().clamp(0.0, 255.0) as u8;
                    }
                }
            }

            prev_start = next_start;
            prev_w = next_w;
            prev_h = next_h;
        }
    }

    let mut image = Image::new_uninit(
        Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        format,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.mip_level_count = mip_count;
    image.sampler = sampler.to_image_sampler();
    image.data = Some(data);
    Ok(image)
}

/// Canonical cache key for shared Code Mod glTF asset handles (`B1` v0.3.1).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AssetCacheKey {
    pub mod_id: String,
    pub asset_path: String,
    pub legacy_profile: bool,
}

#[derive(Clone)]
pub struct CachedGltfPrimitive {
    pub mesh: Handle<Mesh>,
    pub far_mesh: Option<Handle<Mesh>>,
    /// Its vertices to the model's rest space ([`crate::surface_draw::rest`]).
    pub rest: Mat4,
    pub morphs: Option<std::sync::Arc<crate::codemod_gltf::MorphSpec>>,
    pub material_name: Option<String>,
    pub base_material: StandardMaterial,
    pub standard_handle: Option<Handle<StandardMaterial>>,
    pub pbr_ext: Option<CodemodPbrExt>,
    pub pbr_ext_handle: Option<Handle<CodemodPbrMaterial>>,
}

#[derive(Clone)]
pub struct CachedGltfNode {
    pub node_index: usize,
    pub name: Option<String>,
    pub transform: Transform,
    pub skin: Option<usize>,
    pub primitives: Vec<CachedGltfPrimitive>,
    pub children: Vec<CachedGltfNode>,
}

#[derive(Clone)]
pub struct CachedGltfEntry {
    pub key: AssetCacheKey,
    pub roots: Vec<CachedGltfNode>,
    #[allow(dead_code)]
    pub images: BTreeMap<ImageRoleKey, Handle<Image>>,
    pub(crate) image_digests: BTreeMap<ImageRoleKey, [u8; 32]>,
    #[allow(dead_code)]
    pub skins: Vec<crate::codemod_gltf::ParsedGltfSkin>,
    pub animations: Vec<crate::codemod_gltf::ParsedGltfAnimation>,
    pub inverse_bindposes: Vec<Option<(Handle<SkinnedMeshInverseBindposes>, Vec<usize>)>>,
    pub gpu_bytes: usize,
    pub last_used_seq: u64,
    /// [`crate::codemod_gltf::rest_bounds`] of the model.
    pub bounds: Option<nvf_play::codemod_p2d::rig_box::RigBounds>,
}

/// Shared per-package glTF handle cache with bounded LRU eviction (`B1` v0.3.1 / `C5`).
#[derive(Resource, Default)]
pub struct CodemodAssetCache {
    pub limits: crate::codemod_gltf::CodeModAssetBudget,
    pub entries: BTreeMap<AssetCacheKey, CachedGltfEntry>,
    pub mod_resident_bytes: BTreeMap<String, usize>,
    pub total_resident_bytes: usize,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub evictions: u64,
    pub(crate) prewarm: Option<crate::pipeline_prewarm::model::Requests>,
    access_seq: u64,
    /// How often each mod's entries were thrown out (a hot reload), for reads that were under way at the time.
    reloads: BTreeMap<String, u64>,
    /// What each user of the cache has in the world now: not thrown out to make room.
    drawn: BTreeMap<&'static str, std::collections::BTreeSet<AssetCacheKey>>,
}

impl CodemodAssetCache {

    pub fn get_hit(&mut self, key: &AssetCacheKey) -> Option<&CachedGltfEntry> {
        if self.entries.contains_key(key) {
            self.access_seq = self.access_seq.wrapping_add(1);
            let seq = self.access_seq;
            self.cache_hits = self.cache_hits.wrapping_add(1);
            let entry = self.entries.get_mut(key).expect("checked");
            entry.last_used_seq = seq;
            Some(entry)
        } else {
            None
        }
    }

    pub fn admit(
        &mut self,
        key: AssetCacheKey,
        bytes: usize,
        upload: impl FnOnce(&AssetCacheKey) -> CachedGltfEntry,
    ) -> Result<&CachedGltfEntry, String> {
        let owner_cap = self.limits.max_mod_gpu_resident_bytes;
        let global_cap = self.limits.max_global_gpu_resident_bytes;
        if bytes > owner_cap || bytes > global_cap {
            let (scope, limit) = if bytes > owner_cap { ("owner", owner_cap) } else { ("global", global_cap) };
            return Err(format!(
                "GPU budget: model charge {bytes} bytes exceeds {scope} limit {limit} bytes (shared images charged in full)"
            ));
        }
        if let Some(old) = self.entries.remove(&key) {
            self.subtract_bytes(&old.key.mod_id, old.gpu_bytes);
        }
        // Reclaim the owner's share first, even when another mod is older globally.
        self.evict_to_budget(owner_cap - bytes, Some(&key.mod_id));
        self.evict_to_budget(global_cap - bytes, None);
        let mut entry = upload(&key);
        if let Some(requests) = &mut self.prewarm {
            requests.add(&entry.roots);
        }
        self.access_seq = self.access_seq.wrapping_add(1);
        entry.last_used_seq = self.access_seq;
        self.cache_misses = self.cache_misses.wrapping_add(1);
        self.add_bytes(&key.mod_id, bytes);
        Ok(self.entries.entry(key).or_insert(entry))
    }

    pub(crate) fn reloads_of(&self, mod_id: &str) -> u64 {
        self.reloads.get(mod_id).copied().unwrap_or(0)
    }

    pub fn evict_mod(&mut self, mod_id: &str) -> usize {
        *self.reloads.entry(mod_id.to_owned()).or_default() += 1;
        let keys: Vec<AssetCacheKey> = self
            .entries
            .keys()
            .filter(|k| k.mod_id == mod_id)
            .cloned()
            .collect();
        let count = keys.len();
        for key in keys {
            if let Some(removed) = self.entries.remove(&key) {
                self.subtract_bytes(&removed.key.mod_id, removed.gpu_bytes);
                self.evictions = self.evictions.wrapping_add(1);
            }
        }
        count
    }

    /// `who` has these models in the world: a model in use frees nothing when dropped, and is read again for
    /// the next of its kind.
    pub(crate) fn hold_drawn(&mut self, who: &'static str, keys: std::collections::BTreeSet<AssetCacheKey>) {
        self.drawn.insert(who, keys);
    }

    fn evict_to_budget(&mut self, cap: usize, owner: Option<&str>) {
        while owner.map_or(self.total_resident_bytes, |id| self.mod_resident_bytes.get(id).copied().unwrap_or(0)) > cap {
            let candidate = self
                .entries
                .iter()
                .filter(|(k, _)| owner.is_none_or(|id| k.mod_id == id))
                .filter(|(k, _)| !self.drawn.values().any(|held| held.contains(k)))
                .min_by_key(|(_, e)| e.last_used_seq)
                .map(|(k, _)| k.clone());
            let Some(victim_key) = candidate else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim_key) {
                self.subtract_bytes(&removed.key.mod_id, removed.gpu_bytes);
                self.evictions = self.evictions.wrapping_add(1);
            }
        }
    }

    fn add_bytes(&mut self, mod_id: &str, bytes: usize) {
        self.total_resident_bytes = self.total_resident_bytes.saturating_add(bytes);
        let slot = self.mod_resident_bytes.entry(mod_id.to_owned()).or_insert(0);
        *slot = slot.saturating_add(bytes);
    }

    fn subtract_bytes(&mut self, mod_id: &str, bytes: usize) {
        self.total_resident_bytes = self.total_resident_bytes.saturating_sub(bytes);
        if let Some(slot) = self.mod_resident_bytes.get_mut(mod_id) {
            *slot = slot.saturating_sub(bytes);
            if *slot == 0 {
                self.mod_resident_bytes.remove(mod_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn codemod_pbr_shader_guards_forward_and_deferred_prepass_pipelines() {
        // A Windows checkout may have CRLF line endings.
        let wesl = include_str!("codemod_pbr.wesl").replace("\r\n", "\n");
        assert!(wesl.contains("@if(PREPASS_PIPELINE) import bevy_pbr::{"));
        assert!(wesl.contains("prepass::io::{VertexOutput, FragmentOutput}"));
        assert!(wesl.contains("pbr_deferred_functions::deferred_output"));
        assert!(wesl.contains("@if(PREPASS_PIPELINE)\n    let out = deferred_output(in, pbr_input);"));
        assert!(wesl.contains("@if(!PREPASS_PIPELINE)\n    var out: FragmentOutput;"));
        assert!(wesl.contains("@if(!PREPASS_PIPELINE)\n    out.color = main_pass_post_lighting_processing(pbr_input, out.color);"));
        assert!(wesl.contains("SCREEN_SPACE_AMBIENT_OCCLUSION && !PREPASS_PIPELINE"));
        assert!(wesl.contains("alpha_discard(\n        pbr_input.material.flags,\n        pbr_input.material.alpha_cutoff,\n        pbr_input.material.base_color,"));
        // Vehicle paint shader bindings, uniform field, and exact sRGB EOTF present.
        assert!(wesl.contains("paint: vec4<f32>,"));
        assert!(wesl.contains("paint_kw_texture: texture_2d<f32>;"));
        assert!(wesl.contains("fn srgb_to_linear_channel("));
    }

    #[test]
    fn paint_uniform_packing_and_paint_off_identity() {
        use super::{CodemodPbrExt, CodemodPbrUniform};
        use bevy::prelude::Vec4;

        assert_eq!(CodemodPbrUniform::pack_paint(None), Vec4::ZERO);
        assert_eq!(
            CodemodPbrUniform::pack_paint(Some([164, 53, 47])),
            Vec4::new(164.0, 53.0, 47.0, 1.0)
        );
        let default_ext = CodemodPbrExt::default();
        assert_eq!(default_ext.params.paint, Vec4::ZERO);
        assert!(default_ext.paint_kw.is_none());
    }

    #[test]
    fn cpu_paint_formula_matches_bake_py_known_pixels() {
        use super::{eval_vehicle_paint_linear, eval_vehicle_paint_srgb, srgb_to_linear_channel};

        // Pixel 1: Painted tank pixel with partial wear chip/grain offset K and weight W.
        // K = [18, 12, 10], W = 204/255 = 0.8, mrs.a = 176 -> shade = (176/255)*1.45 = 1.0007843,
        // paint_rgb = [164, 53, 47] (#A4352F red).
        let kw_painted = [18u8, 12, 10, 204];
        let mrs_alpha = 176u8;
        let paint_red = [164u8, 53, 47];
        let srgb1 = eval_vehicle_paint_srgb(kw_painted, mrs_alpha, paint_red);
        let shade = (176.0_f32 / 255.0) * 1.45;
        let w = 204.0_f32 / 255.0;
        let exp_r = 18.0 + w * (shade * 164.0).clamp(0.0, 255.0);
        let exp_g = 12.0 + w * (shade * 53.0).clamp(0.0, 255.0);
        let exp_b = 10.0 + w * (shade * 47.0).clamp(0.0, 255.0);
        assert!((srgb1[0] - exp_r).abs() < 1e-4, "srgb R mismatch: {} vs {}", srgb1[0], exp_r);
        assert!((srgb1[1] - exp_g).abs() < 1e-4, "srgb G mismatch: {} vs {}", srgb1[1], exp_g);
        assert!((srgb1[2] - exp_b).abs() < 1e-4, "srgb B mismatch: {} vs {}", srgb1[2], exp_b);

        // Verify exact IEC 61966-2-1 sRGB EOTF (not pow 2.2) and base_factor multiplication.
        let lin1 = eval_vehicle_paint_linear(kw_painted, mrs_alpha, paint_red, [1.0, 0.5, 1.0]);
        assert!((lin1[0] - srgb_to_linear_channel(exp_r / 255.0)).abs() < 1e-6);
        assert!((lin1[1] - srgb_to_linear_channel(exp_g / 255.0) * 0.5).abs() < 1e-6);
        assert!((lin1[2] - srgb_to_linear_channel(exp_b / 255.0)).abs() < 1e-6);

        // Pixel 2: Pure rust / tire / exposed-steel pixel (W = 0) must NEVER be recolored by any paint RGB.
        let kw_rust = [112u8, 58, 34, 0];
        let srgb_rust_red = eval_vehicle_paint_srgb(kw_rust, 255, [255, 0, 0]);
        let srgb_rust_blue = eval_vehicle_paint_srgb(kw_rust, 255, [0, 0, 255]);
        assert_eq!(srgb_rust_red, [112.0, 58.0, 34.0]);
        assert_eq!(srgb_rust_blue, [112.0, 58.0, 34.0]);

        // Low-intensity linear segment check (u <= 0.04045 uses u / 12.92, distinct from u.powf(2.2)).
        let low = srgb_to_linear_channel(0.03);
        assert!((low - 0.03 / 12.92).abs() < 1e-7);
        assert!((low - 0.03_f32.powf(2.2)).abs() > 1e-3);
    }
}
