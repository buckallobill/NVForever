//! Strictly sandboxed glTF 2.0 (`.glb` / `.gltf`) mesh loader for Code Mods 0.2
//! `vfx-render` (`spawn-mesh-instance`).
//!
//! Confines every external buffer and texture URI strictly inside the calling
//! mod's `assets/` directory via [`Phase2aBridge::read_mod_asset`] (`AnchoredDir`
//! symlink-safe), rejects `..` / drive letters / `http:` / `file:` URIs, and
//! enforces hard memory, node, primitive, vertex, index, texture, and pixel
//! dimension budgets before creating any Bevy assets.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::DynamicSkinnedMeshBounds;
use bevy::math::Affine2;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{Indices, PrimitiveTopology, UvChannel, VertexAttributeValues};
use bevy::prelude::*;
use crate::codemod_gltf_pbr::{
    build_mipmapped_gltf_image, AssetCacheKey, CachedGltfEntry, CachedGltfNode,
    CachedGltfPrimitive, CodemodAssetCache, CodemodPbrExt, CodemodPbrMaterial, CodemodPbrUniform,
    DecodedRawRgba, GltfSamplerKey, ImageRoleKey, MipKind,
};
use crate::surface_draw::rest::triangles;
use nvf_play::codemod_p2a::fnv_codemod::phase2a::Rgb;
use nvf_play::codemod_p2a::{Phase2aBridge, MAX_MOD_ASSET_BYTES};
use nvf_play::codemod_p2d::rig_box::RigBounds;
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::BTreeMap;
pub(crate) mod budget;
pub(crate) mod far;
mod prepared_images;
use prepared_images::{prepare_images, ParsedImage};

/// Maximum bytes for a single `.glb`, `.gltf`, `.bin`, or texture file.
pub const MAX_GLTF_FILE_BYTES: usize = MAX_MOD_ASSET_BYTES;
/// Maximum buffers in a single glTF asset.
pub const MAX_GLTF_BUFFERS: usize = 64;
/// Maximum cumulative buffer bytes across all buffers in one glTF asset.
pub const MAX_GLTF_TOTAL_BUFFER_BYTES: usize = 16 * 1024 * 1024;
/// Maximum nodes in a single glTF asset.
pub const MAX_GLTF_NODES: usize = 256;
/// Maximum primitives spawned across all nodes in one glTF asset.
pub const MAX_GLTF_PRIMITIVES: usize = 256;
/// Maximum cumulative vertices across all primitives in one glTF asset.
pub const MAX_GLTF_VERTICES: usize = 200_000;
/// Maximum cumulative indices across all primitives in one glTF asset.
pub const MAX_GLTF_INDICES: usize = 600_000;
/// Maximum textures decoded per glTF asset.
pub const MAX_GLTF_TEXTURES: usize = 32;
/// Maximum cumulative decoded RGBA8 texture bytes across all unique images in one glTF asset.
pub const MAX_GLTF_TOTAL_TEXTURE_BYTES: usize = 64 * 1024 * 1024;
/// Maximum width or height (in pixels) for any glTF texture.
pub const MAX_GLTF_TEXTURE_DIM: u32 = 2048;
/// Maximum node hierarchy nesting depth (guards against cycles / stack overflow).
pub const MAX_GLTF_HIERARCHY_DEPTH: usize = 32;
/// Maximum skins in a single glTF asset (Code Mods 0.3 Pillar 5).
pub const MAX_GLTF_SKINS: usize = 16;
/// Maximum joints per skin in a single glTF asset.
pub const MAX_GLTF_JOINTS: usize = 128;
/// Maximum animation clips in a single glTF asset.
pub const MAX_GLTF_ANIMATIONS: usize = 32;
/// Maximum cumulative animation channels across all clips in one glTF asset.
pub const MAX_GLTF_ANIM_CHANNELS: usize = 256;
/// Maximum cumulative keyframes across all animation channels in one glTF asset.
pub const MAX_GLTF_KEYFRAMES: usize = 16_384;

/// Preset choices for the configurable Code Mod glTF asset budget.
pub const CODEMOD_ASSET_BUDGET_CHOICES: [&str; 4] = [
    "Standard",
    "High",
    "Total Conversion",
    "Custom",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CodeModAssetBudgetPreset {
    #[default]
    Standard,
    High,
    TotalConversion,
    Custom,
}

impl CodeModAssetBudgetPreset {
    pub fn index(self) -> usize {
        match self {
            Self::Standard => 0,
            Self::High => 1,
            Self::TotalConversion => 2,
            Self::Custom => 3,
        }
    }

    pub fn from_index(i: usize) -> Self {
        match i {
            1 => Self::High,
            2 => Self::TotalConversion,
            3 => Self::Custom,
            _ => Self::Standard,
        }
    }

    pub fn name(self) -> &'static str {
        CODEMOD_ASSET_BUDGET_CHOICES[self.index()]
    }
}

/// Effective player limits for one import.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeModAssetBudget {
    pub preset: CodeModAssetBudgetPreset,
    pub max_file_bytes: usize,
    pub max_buffers: usize,
    pub max_total_buffer_bytes: usize,
    pub max_nodes: usize,
    pub max_primitives: usize,
    pub max_vertices: usize,
    pub max_indices: usize,
    pub max_textures: usize,
    pub max_total_texture_bytes: usize,
    pub max_texture_dim: u32,
    pub max_skins: usize,
    pub max_joints: usize,
    pub max_animations: usize,
    pub max_anim_channels: usize,
    pub max_keyframes: usize,
    pub max_cpu_staging_bytes: usize,
    pub max_mod_gpu_resident_bytes: usize,
    pub max_global_gpu_resident_bytes: usize,
    pub max_upload_bytes_per_frame: usize,
    pub max_mod_prep_workers: usize,
    pub max_global_prep_workers: usize,
    pub legacy_gltf_import: bool,
}

impl Default for CodeModAssetBudget {
    fn default() -> Self {
        Self::standard()
    }
}

impl CodeModAssetBudget {
    pub const fn standard() -> Self {
        Self {
            preset: CodeModAssetBudgetPreset::Standard,
            max_file_bytes: MAX_GLTF_FILE_BYTES,
            max_buffers: MAX_GLTF_BUFFERS,
            max_total_buffer_bytes: MAX_GLTF_TOTAL_BUFFER_BYTES,
            max_nodes: MAX_GLTF_NODES,
            max_primitives: MAX_GLTF_PRIMITIVES,
            max_vertices: MAX_GLTF_VERTICES,
            max_indices: MAX_GLTF_INDICES,
            max_textures: MAX_GLTF_TEXTURES,
            max_total_texture_bytes: MAX_GLTF_TOTAL_TEXTURE_BYTES,
            max_texture_dim: MAX_GLTF_TEXTURE_DIM,
            max_skins: MAX_GLTF_SKINS,
            max_joints: MAX_GLTF_JOINTS,
            max_animations: MAX_GLTF_ANIMATIONS,
            max_anim_channels: MAX_GLTF_ANIM_CHANNELS,
            max_keyframes: MAX_GLTF_KEYFRAMES,
            max_cpu_staging_bytes: 128 * 1024 * 1024,
            max_mod_gpu_resident_bytes: 256 * 1024 * 1024,
            max_global_gpu_resident_bytes: 512 * 1024 * 1024,
            max_upload_bytes_per_frame: 8 * 1024 * 1024,
            max_mod_prep_workers: 1,
            max_global_prep_workers: 2,
            legacy_gltf_import: false,
        }
    }

    pub const fn high() -> Self {
        Self {
            preset: CodeModAssetBudgetPreset::High,
            max_file_bytes: 64 * 1024 * 1024,
            max_buffers: 256,
            max_total_buffer_bytes: 64 * 1024 * 1024,
            max_nodes: 1024,
            max_primitives: 1024,
            max_vertices: 1_000_000,
            max_indices: 3_000_000,
            max_textures: 128,
            max_total_texture_bytes: 256 * 1024 * 1024,
            max_texture_dim: 4096,
            max_skins: 32,
            max_joints: 256,
            max_animations: 64,
            max_anim_channels: 1024,
            max_keyframes: 65_536,
            max_cpu_staging_bytes: 384 * 1024 * 1024,
            max_mod_gpu_resident_bytes: 768 * 1024 * 1024,
            max_global_gpu_resident_bytes: 1536 * 1024 * 1024,
            max_upload_bytes_per_frame: 16 * 1024 * 1024,
            max_mod_prep_workers: 2,
            max_global_prep_workers: 4,
            legacy_gltf_import: false,
        }
    }

    pub const fn total_conversion() -> Self {
        Self {
            preset: CodeModAssetBudgetPreset::TotalConversion,
            max_file_bytes: 256 * 1024 * 1024,
            max_buffers: 512,
            max_total_buffer_bytes: 256 * 1024 * 1024,
            max_nodes: 4096,
            max_primitives: 4096,
            max_vertices: 4_000_000,
            max_indices: 12_000_000,
            max_textures: 512,
            max_total_texture_bytes: 1024 * 1024 * 1024,
            max_texture_dim: 4096,
            max_skins: 64,
            max_joints: 256,
            max_animations: 128,
            max_anim_channels: 4096,
            max_keyframes: 262_144,
            max_cpu_staging_bytes: 768 * 1024 * 1024,
            max_mod_gpu_resident_bytes: 1536 * 1024 * 1024,
            max_global_gpu_resident_bytes: 3072 * 1024 * 1024,
            max_upload_bytes_per_frame: 32 * 1024 * 1024,
            max_mod_prep_workers: 2,
            max_global_prep_workers: 4,
            legacy_gltf_import: false,
        }
    }

}

const GLB_MAGIC: u32 = 0x4654_6C67; // "glTF"
const GLB_VERSION_2: u32 = 2;
const GLB_CHUNK_JSON: u32 = 0x4E4F_534A; // "JSON"
const GLB_CHUNK_BIN: u32 = 0x004E_4942; // "BIN\0"

const COMP_I8: u32 = 5120;
const COMP_U8: u32 = 5121;
const COMP_I16: u32 = 5122;
const COMP_U16: u32 = 5123;
const COMP_U32: u32 = 5125;
const COMP_F32: u32 = 5126;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfRoot {
    #[serde(default)]
    scene: Option<usize>,
    #[serde(default)]
    scenes: Vec<GltfScene>,
    #[serde(default)]
    nodes: Vec<GltfNode>,
    #[serde(default)]
    meshes: Vec<GltfMesh>,
    #[serde(default)]
    materials: Vec<GltfMaterial>,
    #[serde(default)]
    textures: Vec<GltfTexture>,
    #[serde(default)]
    images: Vec<GltfImage>,
    #[serde(default)]
    samplers: Vec<GltfSampler>,
    #[serde(default)]
    accessors: Vec<GltfAccessor>,
    #[serde(default)]
    buffer_views: Vec<GltfBufferView>,
    #[serde(default)]
    buffers: Vec<GltfBuffer>,
    #[serde(default)]
    skins: Vec<GltfSkin>,
    #[serde(default)]
    animations: Vec<GltfAnimation>,
    #[allow(dead_code)]
    #[serde(default)]
    extensions_used: Vec<String>,
    #[serde(default)]
    extensions_required: Vec<String>,
}

#[derive(Deserialize)]
struct GltfScene {
    #[serde(default)]
    nodes: Vec<usize>,
}

#[derive(Deserialize)]
struct GltfNode {
    #[serde(default)]
    weights: Option<Vec<f32>>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    mesh: Option<usize>,
    #[serde(default)]
    skin: Option<usize>,
    #[serde(default)]
    children: Vec<usize>,
    #[serde(default)]
    matrix: Option<[f32; 16]>,
    #[serde(default)]
    translation: Option<[f32; 3]>,
    #[serde(default)]
    rotation: Option<[f32; 4]>,
    #[serde(default)]
    scale: Option<[f32; 3]>,
}

#[derive(Deserialize)]
struct GltfMesh {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    extras: Option<serde_json::Value>,
    #[serde(default)]
    weights: Option<Vec<f32>>,
    #[serde(default)]
    primitives: Vec<GltfPrimitive>,
}

#[derive(Deserialize)]
struct GltfPrimitive {
    #[serde(default)]
    targets: Vec<BTreeMap<String, usize>>,
    attributes: std::collections::HashMap<String, usize>,
    #[serde(default)]
    indices: Option<usize>,
    #[serde(default)]
    material: Option<usize>,
    #[serde(default)]
    mode: Option<u32>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GltfMaterial {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    pbr_metallic_roughness: Option<GltfPbr>,
    #[serde(default)]
    normal_texture: Option<GltfNormalTextureInfo>,
    #[serde(default)]
    occlusion_texture: Option<GltfOcclusionTextureInfo>,
    #[serde(default)]
    emissive_texture: Option<GltfTextureInfo>,
    #[serde(default)]
    emissive_factor: Option<[f32; 3]>,
    #[serde(default)]
    alpha_mode: Option<String>,
    #[serde(default)]
    alpha_cutoff: Option<f32>,
    #[serde(default)]
    double_sided: Option<bool>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GltfPbr {
    #[serde(default)]
    base_color_factor: Option<[f32; 4]>,
    #[serde(default)]
    base_color_texture: Option<GltfTextureInfo>,
    #[serde(default)]
    metallic_factor: Option<f32>,
    #[serde(default)]
    roughness_factor: Option<f32>,
    #[serde(default)]
    metallic_roughness_texture: Option<GltfTextureInfo>,
}

#[derive(Deserialize, Default)]
struct GltfTextureExtensions {
    #[serde(default, rename = "KHR_texture_transform")]
    khr_texture_transform: Option<GltfTextureTransform>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GltfTextureTransform {
    #[serde(default)]
    offset: Option<[f32; 2]>,
    #[serde(default)]
    rotation: Option<f32>,
    #[serde(default)]
    scale: Option<[f32; 2]>,
    #[serde(default)]
    tex_coord: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfTextureInfo {
    index: usize,
    #[serde(default)]
    tex_coord: Option<usize>,
    #[serde(default)]
    extensions: Option<GltfTextureExtensions>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfNormalTextureInfo {
    index: usize,
    #[serde(default)]
    tex_coord: Option<usize>,
    #[serde(default)]
    scale: Option<f32>,
    #[serde(default)]
    extensions: Option<GltfTextureExtensions>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfOcclusionTextureInfo {
    index: usize,
    #[serde(default)]
    tex_coord: Option<usize>,
    #[serde(default)]
    strength: Option<f32>,
    #[serde(default)]
    extensions: Option<GltfTextureExtensions>,
}

#[derive(Deserialize, Default)]
struct GltfTextureBasisu {
    #[serde(default)]
    source: Option<usize>,
}

#[derive(Deserialize, Default)]
struct GltfTextureNodeExtensions {
    #[serde(default, rename = "KHR_texture_basisu")]
    khr_texture_basisu: Option<GltfTextureBasisu>,
}

#[derive(Deserialize)]
struct GltfTexture {
    #[serde(default)]
    source: Option<usize>,
    #[serde(default)]
    sampler: Option<usize>,
    #[serde(default)]
    extensions: Option<GltfTextureNodeExtensions>,
}

impl GltfTexture {
    fn basisu_source(&self) -> Option<usize> {
        self.extensions
            .as_ref()
            .and_then(|e| e.khr_texture_basisu.as_ref())
            .and_then(|b| b.source)
    }
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct GltfSampler {
    #[serde(default)]
    mag_filter: Option<u32>,
    #[serde(default)]
    min_filter: Option<u32>,
    #[serde(default)]
    wrap_s: Option<u32>,
    #[serde(default)]
    wrap_t: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfImage {
    #[serde(default)]
    uri: Option<String>,
    #[serde(default)]
    buffer_view: Option<usize>,
    #[serde(default)]
    mime_type: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfAccessor {
    #[serde(default)]
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    count: usize,
    #[serde(rename = "type")]
    accessor_type: String,
    #[serde(default)]
    normalized: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfBufferView {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    #[serde(default)]
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfBuffer {
    #[serde(default)]
    uri: Option<String>,
    byte_length: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfSkin {
    #[serde(default)]
    inverse_bind_matrices: Option<usize>,
    #[serde(default)]
    skeleton: Option<usize>,
    #[serde(default)]
    joints: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfAnimation {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    channels: Vec<GltfAnimChannel>,
    #[serde(default)]
    samplers: Vec<GltfAnimSampler>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfAnimChannel {
    sampler: usize,
    target: GltfAnimTarget,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfAnimTarget {
    #[serde(default)]
    node: Option<usize>,
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfAnimSampler {
    input: usize,
    #[serde(default)]
    interpolation: Option<String>,
    output: usize,
}

/// Original glTF material name attached to a spawned primitive entity (e.g.
/// `headlight_glass`, `taillight_glass`, `brakelight_glass`) so runtime vehicle
/// lights can locate and update lens emissive materials per instance.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct GltfMaterialName(pub String);

pub(crate) fn is_dynamic_lens_material(name: Option<&str>) -> bool {
    let Some(name) = name else { return false };
    name.eq_ignore_ascii_case("headlight_glass")
        || name.eq_ignore_ascii_case("taillight_glass")
        || name.eq_ignore_ascii_case("brakelight_glass")
        || name.eq_ignore_ascii_case("reverselight_glass")
}

/// Ready-to-spawn parsed glTF primitive with its local transform relative to its
/// parent node and decoded Bevy `Mesh` + `StandardMaterial` (plus optional
/// `CodemodPbrExt` for per-slot `KHR_texture_transform`, `normalTexture.scale`,
/// and `occlusionTexture.strength`).
pub struct ParsedGltfPrimitive {
    pub mesh: Mesh,
    pub far_mesh: Option<Box<Mesh>>,
    far_accessor: Option<usize>,
    pub morphs: Option<std::sync::Arc<MorphSpec>>,
    pub material_name: Option<String>,
    pub material: StandardMaterial,
    pub pbr_ext: Option<CodemodPbrExt>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub base_color_image_idx: Option<usize>,
    pub base_color_image: Option<ImageRoleKey>,
    pub normal_image: Option<ImageRoleKey>,
    pub metallic_roughness_image: Option<ImageRoleKey>,
    pub occlusion_image: Option<ImageRoleKey>,
    pub emissive_image: Option<ImageRoleKey>,
}

/// Flattened, validated glTF node tree ready to spawn under a root entity.
pub struct ParsedGltfNode {
    pub node_index: usize,
    pub name: Option<String>,
    pub transform: Transform,
    pub skin: Option<usize>,
    pub primitives: Vec<ParsedGltfPrimitive>,
    pub children: Vec<ParsedGltfNode>,
}

/// Validated glTF skin definition.
#[derive(Clone, Debug)]
pub struct ParsedGltfSkin {
    pub joints: Vec<usize>,
    pub inverse_bind_matrices: Vec<Mat4>,
    #[allow(dead_code)]
    pub skeleton: Option<usize>,
}

/// glTF animation sampler interpolation mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParsedGltfInterpolation {
    Step,
    Linear,
    CubicSpline,
}

/// Decoded animation channel track values.
/// For `CubicSpline`, values are triples `[in_tangent, value, out_tangent]` per keyframe (`len == 3 * timestamps.len()`).
#[derive(Clone, Debug)]
pub enum ParsedGltfAnimTrack {
    Weights { width: usize, values: Vec<f32> },
    Translation(Vec<[f32; 3]>),
    Rotation(Vec<[f32; 4]>),
    Scale(Vec<[f32; 3]>),
}

/// Validated animation channel targeting one glTF node index.
#[derive(Clone, Debug)]
pub struct ParsedGltfAnimChannel {
    pub target_node: usize,
    pub interpolation: ParsedGltfInterpolation,
    pub timestamps: Vec<f32>,
    pub track: ParsedGltfAnimTrack,
}

/// Validated glTF animation clip.
#[derive(Clone, Debug)]
pub struct ParsedGltfAnimation {
    pub name: String,
    pub duration: f32,
    pub channels: Vec<ParsedGltfAnimChannel>,
}

pub struct ParsedGltfAsset {
    pub roots: Vec<ParsedGltfNode>,
    pub images: BTreeMap<ImageRoleKey, ParsedImage>,
    pub skins: Vec<ParsedGltfSkin>,
    pub animations: Vec<ParsedGltfAnimation>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub total_vertices: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub total_indices: usize,
    #[cfg_attr(not(test), allow(dead_code))]
    pub total_primitives: usize,
}

#[derive(Debug, Clone)]
pub struct MorphSpec {
    pub names: Vec<String>,
    pub defaults: Vec<f32>,
    // Explicit mesh opt-in for a single removable part morph.
    pub hide_at_one: bool,
}
#[derive(Debug, Clone)]
pub struct RigMorph {
    pub entity: Entity,
    pub node: usize,
    pub spec: std::sync::Arc<MorphSpec>,
    pub(crate) visibility_parent: Option<Entity>,
}
pub(crate) fn morph_visibility(weights: &[f32]) -> Visibility {
    if weights == [1.0] { Visibility::Hidden } else { Visibility::Inherited }
}

fn attach_morph(
    commands: &mut Commands,
    parent: Entity,
    entity: Entity,
    node: usize,
    spec: std::sync::Arc<MorphSpec>,
    morphs: &mut Vec<RigMorph>,
) {
    commands
        .entity(entity)
        .insert(bevy::mesh::morph::MeshMorphWeights::Value {
            weights: spec.defaults.clone(),
        });
    // Surface loading may independently hide the primitive. Only change the
    // visibility of our own identity transform, never the part or its siblings.
    let visibility_parent = spec.hide_at_one.then(|| {
        let gate = commands.spawn((
            Transform::IDENTITY, morph_visibility(&spec.defaults), ChildOf(parent),
        )).id();
        commands.entity(entity).insert(ChildOf(gate));
        gate
    });
    morphs.push(RigMorph { entity, node, spec, visibility_parent });
}

/// Spawned skinned/animated glTF rig metadata returned by [`spawn_parsed_gltf_skinned`].
pub struct SpawnedGltfRig {
    pub morphs: Vec<RigMorph>,
    pub root: Entity,
    pub node_entities: BTreeMap<usize, Entity>,
    pub node_base_transforms: BTreeMap<usize, Transform>,
    pub node_parents: BTreeMap<usize, Option<usize>>,
    pub named_nodes: BTreeMap<String, usize>,
    pub animations: Vec<ParsedGltfAnimation>,
    pub bounds: Option<RigBounds>,
}

/// The extent of a model at rest (its bind pose for skinned parts) at scale one, in game
/// axes: the model's up (glTF +Y) is +Z. `None` for a model with no vertices.
///
/// Only what covers an area at rest counts: a model may have points far out that nothing draws,
/// to stay in view while its joints reach there, and no shot should stop at those. The box that
/// decides whether a part is in view is another one and keeps them. A model with no area at all
/// has the extent of its points.
pub fn rest_bounds(asset: &ParsedGltfAsset) -> Option<RigBounds> {
    fn walk<'a>(
        node: &'a ParsedGltfNode,
        parent: Mat4,
        world: &mut BTreeMap<usize, Mat4>,
        parts: &mut Vec<(Mat4, Option<usize>, &'a Mesh)>,
    ) {
        let here = parent * Mat4::from(node.transform.compute_affine());
        world.insert(node.node_index, here);
        parts.extend(node.primitives.iter().map(|p| (here, node.skin, &p.mesh)));
        for child in &node.children {
            walk(child, here, world, parts);
        }
    }
    let (mut world, mut parts) = (BTreeMap::new(), Vec::new());
    for root in &asset.roots {
        walk(root, Mat4::IDENTITY, &mut world, &mut parts);
    }
    let none = (Vec3::MAX, Vec3::MIN);
    let with = |(low, high): (Vec3, Vec3), at: Vec3| if at.is_finite() { (low.min(at), high.max(at)) } else { (low, high) };
    let (mut drawn, mut all) = (none, none);
    for (place, skin, mesh) in parts {
        let Some(positions) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|a| a.as_float3()) else {
            continue;
        };
        // A skinned part stands where its joints put it, not where its own node is.
        let bones: Vec<Mat4> = skin.and_then(|s| asset.skins.get(s)).map_or_else(Vec::new, |s| {
            s.joints
                .iter()
                .enumerate()
                .map(|(i, j)| {
                    let bind = s.inverse_bind_matrices.get(i).copied().unwrap_or(Mat4::IDENTITY);
                    world.get(j).copied().unwrap_or(Mat4::IDENTITY) * bind
                })
                .collect()
        });
        let skinned = match (mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX), mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)) {
            (Some(VertexAttributeValues::Uint16x4(j)), Some(VertexAttributeValues::Float32x4(w))) if !bones.is_empty() => {
                Some((j, w))
            }
            _ => None,
        };
        let mut placed = Vec::with_capacity(positions.len());
        for (v, &p) in positions.iter().enumerate() {
            let p = Vec3::from_array(p);
            let mut at = place.transform_point3(p);
            if let Some((joint, weight)) = skinned.and_then(|(j, w)| j.get(v).zip(w.get(v))) {
                let (mut sum, mut total) = (Vec3::ZERO, 0.);
                for (&joint, &weight) in joint.iter().zip(weight) {
                    let Some(bone) = bones.get(joint as usize).filter(|_| weight > 0.) else {
                        continue;
                    };
                    sum += bone.transform_point3(p) * weight;
                    total += weight;
                }
                if total > 1e-6 {
                    at = sum / total;
                }
            }
            all = with(all, at);
            placed.push(at);
        }
        for corners in triangles(mesh, placed.len()) {
            let [a, b, c] = corners.map(|i| placed[i]);
            if (b - a).cross(c - a).length_squared() > 1e-20 {
                drawn = [a, b, c].into_iter().fold(drawn, with);
            }
        }
    }
    [drawn, all]
        .into_iter()
        .find(|(low, high)| low.cmple(*high).all())
        .map(|(low, high)| (Vec3::new(low.x, -high.z, low.y), Vec3::new(high.x, -low.z, high.y)))
}

/// Parse and validate a package-local `.glb` or `.gltf` asset using `bridge`
/// for confined reads of the primary file and any sibling `.bin`/`.png` URIs.
pub fn load_mod_gltf(
    limits: CodeModAssetBudget,
    bridge: &Phase2aBridge,
    mod_id: &str,
    asset_path: &str,
    tint: Option<Rgb>,
) -> Result<ParsedGltfAsset, String> {
    let bytes = bridge.read_mod_asset(mod_id, asset_path, &[".glb", ".gltf"], limits.max_file_bytes)?;
    let parent_dir = asset_path.rsplit_once('/').map_or("assets", |(dir, _)| dir);
    let is_glb = asset_path.to_ascii_lowercase().ends_with(".glb");
    parse_gltf_bytes_with_budget(
        &bytes,
        is_glb,
        parent_dir,
        tint,
        &limits,
        &|rel_path, exts| bridge.read_mod_asset(mod_id, rel_path, exts, limits.max_file_bytes),
    )
}

pub fn attach_prim_textures(prim: &mut ParsedGltfPrimitive, uploaded: &BTreeMap<ImageRoleKey, Handle<Image>>) {
    if let Some(key) = prim.base_color_image {
        prim.material.base_color_texture = uploaded.get(&key).cloned();
    }
    if let Some(key) = prim.normal_image {
        prim.material.normal_map_texture = uploaded.get(&key).cloned();
    }
    if let Some(key) = prim.metallic_roughness_image {
        prim.material.metallic_roughness_texture = uploaded.get(&key).cloned();
    }
    if let Some(key) = prim.occlusion_image {
        prim.material.occlusion_texture = uploaded.get(&key).cloned();
    }
    if let Some(key) = prim.emissive_image {
        prim.material.emissive_texture = uploaded.get(&key).cloned();
    }
}

fn spawn_prim_entity(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
    uploaded: &BTreeMap<ImageRoleKey, Handle<Image>>,
    parent_entity: Entity,
    mut prim: ParsedGltfPrimitive,
) -> (Entity, bool) {
    attach_prim_textures(&mut prim, uploaded);
    let is_skinned = prim.mesh.contains_attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
        && prim.mesh.contains_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
    let mesh_h = meshes.add(prim.mesh);
    let mat_name = prim.material_name.take();
    let mat_component_inserted = if let (Some(ext), Some(pbr_mats)) = (prim.pbr_ext, pbr_materials) {
        let mat_h = pbr_mats.add(CodemodPbrMaterial {
            base: prim.material,
            extension: ext,
        });
        commands
            .spawn((
                Mesh3d(mesh_h),
                MeshMaterial3d(mat_h),
                Transform::IDENTITY,
                Visibility::Inherited,
                ChildOf(parent_entity),
            ))
            .id()
    } else {
        let mat_h = materials.add(prim.material);
        commands
            .spawn((
                Mesh3d(mesh_h),
                MeshMaterial3d(mat_h),
                Transform::IDENTITY,
                Visibility::Inherited,
                ChildOf(parent_entity),
            ))
            .id()
    };
    if let Some(name) = mat_name {
        commands
            .entity(mat_component_inserted)
            .insert(GltfMaterialName(name));
    }
    (mat_component_inserted, is_skinned)
}

/// Spawn a parsed glTF asset hierarchy as children of a single root entity so
/// despawning the root (`commands.entity(root).try_despawn()`) retires every
/// child entity cleanly.
#[allow(dead_code)]
pub fn spawn_parsed_gltf(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    asset: ParsedGltfAsset,
    root_transform: Transform,
    visibility: Visibility,
) -> Entity {
    spawn_parsed_gltf_named_pbr(
        commands,
        meshes,
        materials,
        None,
        images,
        asset,
        root_transform,
        visibility,
    )
    .0
}

/// Spawn a parsed glTF asset with full `CodemodPbrMaterial` extension support.
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub fn spawn_parsed_gltf_pbr(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: &mut Assets<CodemodPbrMaterial>,
    images: &mut Assets<Image>,
    asset: ParsedGltfAsset,
    root_transform: Transform,
    visibility: Visibility,
) -> Entity {
    spawn_parsed_gltf_named_pbr(
        commands,
        meshes,
        materials,
        Some(pbr_materials),
        images,
        asset,
        root_transform,
        visibility,
    )
    .0
}

/// Spawn a parsed glTF asset hierarchy and return `(root_entity, named_parts)` where
/// each named glTF node maps to `(entity, base_local_transform)` for live articulation.
#[allow(dead_code)]
pub fn spawn_parsed_gltf_named(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    asset: ParsedGltfAsset,
    root_transform: Transform,
    visibility: Visibility,
) -> (Entity, BTreeMap<String, (Entity, Transform)>) {
    spawn_parsed_gltf_named_pbr(
        commands,
        meshes,
        materials,
        None,
        images,
        asset,
        root_transform,
        visibility,
    )
}

/// Spawn a parsed glTF asset hierarchy with optional `CodemodPbrMaterial` support.
#[allow(clippy::too_many_arguments)]
pub fn spawn_parsed_gltf_named_pbr(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    mut pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
    images: &mut Assets<Image>,
    asset: ParsedGltfAsset,
    root_transform: Transform,
    visibility: Visibility,
) -> (Entity, BTreeMap<String, (Entity, Transform)>) {
    let uploaded: BTreeMap<ImageRoleKey, Handle<Image>> = asset
        .images
        .into_iter()
        .map(|(key, img)| (key, images.add(img.into_image())))
        .collect();
    let root = commands.spawn((root_transform, visibility)).id();
    let mut named = BTreeMap::new();
    for node in asset.roots {
        spawn_node_recursive(
            commands,
            meshes,
            materials,
            pbr_materials.as_deref_mut(),
            &uploaded,
            root,
            node,
            &mut named,
        );
    }
    (root, named)
}

#[allow(clippy::too_many_arguments)]
fn spawn_node_recursive(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    mut pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
    uploaded: &BTreeMap<ImageRoleKey, Handle<Image>>,
    parent: Entity,
    node: ParsedGltfNode,
    named: &mut BTreeMap<String, (Entity, Transform)>,
) {
    let base_tf = node.transform;
    let entity = commands
        .spawn((base_tf, Visibility::Inherited, ChildOf(parent)))
        .id();
    if let Some(name) = node.name {
        if !name.is_empty() {
            commands.entity(entity).insert(Name::new(name.clone()));
            named.entry(name).or_insert((entity, base_tf));
        }
    }
    for prim in node.primitives {
        let _ = spawn_prim_entity(
            commands,
            meshes,
            materials,
            pbr_materials.as_deref_mut(),
            uploaded,
            entity,
            prim,
        );
    }
    for child in node.children {
        spawn_node_recursive(
            commands,
            meshes,
            materials,
            pbr_materials.as_deref_mut(),
            uploaded,
            entity,
            child,
            named,
        );
    }
}

/// Spawn a parsed skinned/animated glTF rig under a single root entity, wiring
/// Bevy [`SkinnedMesh`] + [`SkinnedMeshInverseBindposes`] + [`DynamicSkinnedMeshBounds`]
/// on every skinned primitive and returning the complete node/joint entity map
/// and parsed animation clips for live playback and IK.
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub fn spawn_parsed_gltf_skinned(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    asset: ParsedGltfAsset,
    root_transform: Transform,
    visibility: Visibility,
) -> SpawnedGltfRig {
    spawn_parsed_gltf_skinned_pbr(
        commands,
        meshes,
        materials,
        None,
        images,
        inverse_bindposes,
        asset,
        root_transform,
        visibility,
    )
}

/// Spawn a parsed skinned/animated glTF rig with optional `CodemodPbrMaterial` support.
#[allow(clippy::too_many_arguments)]
pub fn spawn_parsed_gltf_skinned_pbr(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    mut pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
    images: &mut Assets<Image>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
    asset: ParsedGltfAsset,
    root_transform: Transform,
    visibility: Visibility,
) -> SpawnedGltfRig {
    let bounds = rest_bounds(&asset);
    let uploaded: BTreeMap<ImageRoleKey, Handle<Image>> = asset
        .images
        .into_iter()
        .map(|(key, img)| (key, images.add(img.into_image())))
        .collect();
    let root = commands.spawn((root_transform, visibility)).id();

    let mut node_entities: BTreeMap<usize, Entity> = BTreeMap::new();
    let mut node_base_transforms: BTreeMap<usize, Transform> = BTreeMap::new();
    let mut node_parents: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    let mut named_nodes: BTreeMap<String, usize> = BTreeMap::new();
    let mut skinned_prims: Vec<(Entity, usize)> = Vec::new();
    let mut morphs = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn spawn_rec(
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        mut pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
        uploaded: &BTreeMap<ImageRoleKey, Handle<Image>>,
        parent_entity: Entity,
        parent_idx: Option<usize>,
        node: ParsedGltfNode,
        node_entities: &mut BTreeMap<usize, Entity>,
        node_base_transforms: &mut BTreeMap<usize, Transform>,
        node_parents: &mut BTreeMap<usize, Option<usize>>,
        named_nodes: &mut BTreeMap<String, usize>,
        skinned_prims: &mut Vec<(Entity, usize)>,
        morphs: &mut Vec<RigMorph>,
    ) {
        let base_tf = node.transform;
        let entity = commands
            .spawn((base_tf, Visibility::Inherited, ChildOf(parent_entity)))
            .id();
        node_entities.insert(node.node_index, entity);
        node_base_transforms.insert(node.node_index, base_tf);
        node_parents.insert(node.node_index, parent_idx);
        if let Some(name) = node.name {
            if !name.is_empty() {
                commands.entity(entity).insert(Name::new(name.clone()));
                named_nodes.entry(name).or_insert(node.node_index);
            }
        }
        for prim in node.primitives {
            let spec = prim.morphs.clone();
            let (prim_entity, is_skinned) = spawn_prim_entity(
                commands,
                meshes,
                materials,
                pbr_materials.as_deref_mut(),
                uploaded,
                entity,
                prim,
            );
            if let Some(spec) = spec {
                attach_morph(commands, entity, prim_entity, node.node_index, spec, morphs);
            }
            if is_skinned {
                if let Some(skin_idx) = node.skin {
                    skinned_prims.push((prim_entity, skin_idx));
                }
            }
        }
        for child in node.children {
            spawn_rec(
                commands,
                meshes,
                materials,
                pbr_materials.as_deref_mut(),
                uploaded,
                entity,
                Some(node.node_index),
                child,
                node_entities,
                node_base_transforms,
                node_parents,
                named_nodes,
                skinned_prims,
                morphs,
            );
        }
    }

    for node in asset.roots {
        spawn_rec(
            commands,
            meshes,
            materials,
            pbr_materials.as_deref_mut(),
            &uploaded,
            root,
            None,
            node,
            &mut node_entities,
            &mut node_base_transforms,
            &mut node_parents,
            &mut named_nodes,
            &mut skinned_prims,
            &mut morphs,
        );
    }

    // Attach SkinnedMesh components now that every joint node entity has been spawned.
    let skin_handles: Vec<Option<(Handle<SkinnedMeshInverseBindposes>, Vec<Entity>)>> = asset
        .skins
        .iter()
        .map(|skin| {
            let mut joint_entities = Vec::with_capacity(skin.joints.len());
            for &joint_node in &skin.joints {
                let ent = *node_entities.get(&joint_node)?;
                joint_entities.push(ent);
            }
            let ibp = inverse_bindposes.add(SkinnedMeshInverseBindposes::from(
                skin.inverse_bind_matrices.clone(),
            ));
            Some((ibp, joint_entities))
        })
        .collect();

    for (prim_entity, skin_idx) in skinned_prims {
        if let Some(Some((ibp, joints))) = skin_handles.get(skin_idx) {
            commands.entity(prim_entity).insert((
                SkinnedMesh {
                    inverse_bindposes: ibp.clone(),
                    joints: joints.clone(),
                },
                DynamicSkinnedMeshBounds,
            ));
        }
    }

    SpawnedGltfRig {
        morphs,
        root,
        node_entities,
        node_base_transforms,
        node_parents,
        named_nodes,
        animations: asset.animations,
        bounds,
    }
}

fn estimate_mesh_gpu_bytes(mesh: &Mesh) -> usize {
    let vert_bytes: usize = mesh
        .attributes()
        .map(|(_, vals)| vals.get_bytes().len())
        .sum();
    let idx_bytes: usize = mesh.indices().map_or(0, |idx| idx.len() * 4);
    vert_bytes.saturating_add(idx_bytes).saturating_add(
        mesh.morph_targets()
            .map_or(0, |m| std::mem::size_of_val(m.as_slice())),
    )
}

// Render-only images lose their CPU bytes after extraction. Keep the digest
// with the cache entry. The lookup below lives for just one upload.
type GltfUploads = (BTreeMap<ImageRoleKey, Handle<Image>>, BTreeMap<ImageRoleKey, [u8; 32]>);

// The parser's role is local to one model. It collapses Opaque and Blend,
// quantizes mask thresholds and discards the mip policy for non-mip samplers.
// Keep that parser behavior and its budget. Never export a mixed base role.
fn collect_base_alpha(nodes: &[ParsedGltfNode], rules: &mut BTreeMap<ImageRoleKey, Option<AlphaMode>>) {
    for node in nodes {
        for prim in &node.primitives {
            if let Some(role) = prim.base_color_image {
                let rule = Some(prim.material.alpha_mode);
                rules.entry(role).and_modify(|old| {
                    if *old != rule {
                        *old = None;
                    }
                }).or_insert(rule);
            }
        }
        collect_base_alpha(&node.children, rules);
    }
}

#[derive(Default)]
pub(crate) struct GltfImageReuse {
    handles: BTreeMap<(ImageRoleKey, [u8; 32]), Handle<Image>>,
}

impl GltfImageReuse {
    pub(crate) fn from_cache(cache: &CodemodAssetCache, owner: &str, legacy: bool) -> Self {
        let mut reuse = Self::default();
        for (key, entry) in &cache.entries {
            if key.mod_id != owner || key.legacy_profile != legacy {
                continue;
            }
            for (&role, &digest) in &entry.image_digests {
                if let Some(handle) = entry.images.get(&role) {
                    reuse.handles.entry((ImageRoleKey { image_idx: 0, ..role }, digest))
                        .or_insert_with(|| handle.clone());
                }
            }
        }
        reuse
    }

    pub(crate) fn upload(
        mut self,
        input: BTreeMap<ImageRoleKey, ParsedImage>,
        roots: &[ParsedGltfNode],
        images: &mut Assets<Image>,
    ) -> GltfUploads {
        let mut uploaded = BTreeMap::new();
        let mut digests = BTreeMap::new();
        let mut rules = BTreeMap::new();
        if !input.is_empty() {
            collect_base_alpha(roots, &mut rules);
        }
        for (role, prepared) in input {
            let (image, digest) = prepared.into_parts(role, rules.get(&role));
            let Some(digest) = digest else {
                uploaded.insert(role, images.add(image));
                continue;
            };
            let key = (ImageRoleKey { image_idx: 0, ..role }, digest);
            let handle = self.handles.entry(key).or_insert_with(|| images.add(image));
            uploaded.insert(role, handle.clone());
            digests.insert(role, digest);
        }
        (uploaded, digests)
    }
}

impl ParsedGltfAsset {
    pub(crate) fn upload_bytes(&self) -> usize {
        fn bytes(node: &ParsedGltfNode) -> usize {
            node.primitives
                .iter()
                .map(|p| estimate_mesh_gpu_bytes(&p.mesh) + p.far_mesh.as_deref().map_or(0, estimate_mesh_gpu_bytes))
                .chain(node.children.iter().map(bytes))
                .sum()
        }
        self.roots.iter().map(bytes).sum::<usize>()
            + self
                .images
                .values()
                .map(|i| i.data.as_ref().map_or(0, Vec::len))
                .sum::<usize>()
            + self
                .skins
                .iter()
                .map(|s| s.inverse_bind_matrices.len() * std::mem::size_of::<Mat4>())
                .sum::<usize>()
    }
}

#[allow(clippy::too_many_arguments)]
fn upload_parsed_to_cache_entry(
    gpu_bytes: usize,
    key: AssetCacheKey,
    asset: ParsedGltfAsset,
    reuse: GltfImageReuse,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: &mut Assets<CodemodPbrMaterial>,
    images: &mut Assets<Image>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
) -> CachedGltfEntry {
    // Read before the images and meshes move out of the asset.
    let bounds = rest_bounds(&asset);
    let rest = crate::surface_draw::rest::matrices(&asset, &key.asset_path);
    let (uploaded, image_digests) = reuse.upload(asset.images, &asset.roots, images);

    fn convert_node(
        node: ParsedGltfNode,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        pbr_materials: &mut Assets<CodemodPbrMaterial>,
        uploaded: &BTreeMap<ImageRoleKey, Handle<Image>>,
        rest: &BTreeMap<usize, Vec<Mat4>>,
    ) -> CachedGltfNode {
        let mut prims = Vec::with_capacity(node.primitives.len());
        for (i, mut prim) in node.primitives.into_iter().enumerate() {
            attach_prim_textures(&mut prim, uploaded);
            let mesh_h = meshes.add(prim.mesh);
            let base_material = prim.material.clone();
            let pbr_ext = prim.pbr_ext.clone();
            let (standard_handle, pbr_ext_handle) = if let Some(ext) = pbr_ext.clone() {
                let h = pbr_materials.add(CodemodPbrMaterial {
                    base: base_material.clone(),
                    extension: ext,
                });
                (None, Some(h))
            } else {
                (Some(materials.add(base_material.clone())), None)
            };
            prims.push(CachedGltfPrimitive {
                morphs: prim.morphs,
                far_mesh: prim.far_mesh.map(|mesh| meshes.add(*mesh)),
                mesh: mesh_h,
                rest: rest.get(&node.node_index).and_then(|parts| parts.get(i)).copied().unwrap_or(Mat4::IDENTITY),
                material_name: prim.material_name,
                base_material,
                standard_handle,
                pbr_ext,
                pbr_ext_handle,
            });
        }
        let children = node
            .children
            .into_iter()
            .map(|c| convert_node(c, meshes, materials, pbr_materials, uploaded, rest))
            .collect();
        CachedGltfNode {
            node_index: node.node_index,
            name: node.name,
            transform: node.transform,
            skin: node.skin,
            primitives: prims,
            children,
        }
    }

    let roots = asset
        .roots
        .into_iter()
        .map(|n| convert_node(n, meshes, materials, pbr_materials, &uploaded, &rest))
        .collect();
    let inverse_bindposes_vec = asset
        .skins
        .iter()
        .map(|skin| {
            let h = inverse_bindposes.add(SkinnedMeshInverseBindposes::from(
                skin.inverse_bind_matrices.clone(),
            ));
            Some((h, skin.joints.clone()))
        })
        .collect();

    CachedGltfEntry {
        key,
        roots,
        images: uploaded,
        image_digests,
        skins: asset.skins,
        animations: asset.animations,
        inverse_bindposes: inverse_bindposes_vec,
        gpu_bytes,
        last_used_seq: 0,
        bounds,
    }
}

fn apply_rgb_tint(mat: &mut StandardMaterial, tint: Rgb) {
    let base = mat.base_color.to_linear();
    mat.base_color = Color::LinearRgba(LinearRgba::new(
        (base.red * tint.r).max(0.0),
        (base.green * tint.g).max(0.0),
        (base.blue * tint.b).max(0.0),
        base.alpha,
    ));
    mat.emissive = LinearRgba::rgb(
        (mat.emissive.red * tint.r).max(0.0),
        (mat.emissive.green * tint.g).max(0.0),
        (mat.emissive.blue * tint.b).max(0.0),
    );
}

/// Load (or reuse from `CodemodAssetCache`) a glTF asset entry in GPU storage (`B1` v0.3.1).
#[allow(clippy::too_many_arguments)]
pub fn ensure_cached_gltf_entry<'a>(
    cache: &'a mut CodemodAssetCache,
    bridge: &Phase2aBridge,
    mod_id: &str,
    asset_path: &str,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: &mut Assets<CodemodPbrMaterial>,
    images: &mut Assets<Image>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Result<&'a CachedGltfEntry, String> {
    let limits = cache.limits;
    let key = AssetCacheKey {
        mod_id: mod_id.to_owned(),
        asset_path: asset_path.to_owned(),
        legacy_profile: limits.legacy_gltf_import,
    };
    if cache.entries.contains_key(&key) {
        return Ok(cache.get_hit(&key).expect("checked"));
    }
    let parsed = load_mod_gltf(limits, bridge, mod_id, asset_path, None)?;
    insert_parsed_into_cache(cache, key, parsed.upload_bytes(), parsed, meshes, materials, pbr_materials, images, inverse_bindposes)
}

/// Reclaim space before allocating GPU assets, including for staged interior shells.
#[allow(clippy::too_many_arguments)]
pub fn insert_parsed_into_cache<'a>(
    cache: &'a mut CodemodAssetCache,
    key: AssetCacheKey,
    bytes: usize,
    parsed: ParsedGltfAsset,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: &mut Assets<CodemodPbrMaterial>,
    images: &mut Assets<Image>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Result<&'a CachedGltfEntry, String> {
    // Preserve the existing conservative per-asset admission charges and LRU.
    let reuse = if parsed.images.is_empty() {
        GltfImageReuse::default()
    } else {
        GltfImageReuse::from_cache(cache, &key.mod_id, key.legacy_profile)
    };
    cache.admit(key, bytes, |key| {
        upload_parsed_to_cache_entry(bytes, key.clone(), parsed, reuse, meshes, materials, pbr_materials, images, inverse_bindposes)
    })
}

/// Spawn a cached glTF asset sharing GPU mesh/texture/material handles (`CoW` tint when needed).
#[allow(clippy::too_many_arguments)]
pub fn spawn_cached_gltf_named(
    commands: &mut Commands,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: &mut Assets<CodemodPbrMaterial>,
    entry: &CachedGltfEntry,
    tint: Option<Rgb>,
    root_transform: Transform,
    visibility: Visibility,
) -> (Entity, BTreeMap<String, (Entity, Transform)>) {
    let root = commands.spawn((root_transform, visibility, crate::surface_draw::rest::ModelRoot)).id();
    let mut named = BTreeMap::new();
    #[allow(clippy::too_many_arguments)]
    fn spawn_rec(
        commands: &mut Commands,
        materials: &mut Assets<StandardMaterial>,
        pbr_materials: &mut Assets<CodemodPbrMaterial>,
        tint: Option<Rgb>,
        root: Entity,
        parent: Entity,
        node: &CachedGltfNode,
        named: &mut BTreeMap<String, (Entity, Transform)>,
    ) {
        let base_tf = node.transform;
        let entity = commands
            .spawn((base_tf, Visibility::Inherited, ChildOf(parent)))
            .id();
        if let Some(ref name) = node.name {
            if !name.is_empty() {
                commands.entity(entity).insert(Name::new(name.clone()));
                named.entry(name.clone()).or_insert((entity, base_tf));
            }
        }
        for prim in &node.primitives {
            let unique_instance = is_dynamic_lens_material(prim.material_name.as_deref());
            let prim_entity = if let Some(ext) = &prim.pbr_ext {
                let mat_h = if let Some(rgb) = tint {
                    let mut mat = prim.base_material.clone();
                    apply_rgb_tint(&mut mat, rgb);
                    pbr_materials.add(CodemodPbrMaterial {
                        base: mat,
                        extension: ext.clone(),
                    })
                } else if unique_instance {
                    pbr_materials.add(CodemodPbrMaterial {
                        base: prim.base_material.clone(),
                        extension: ext.clone(),
                    })
                } else {
                    prim.pbr_ext_handle.clone().unwrap_or_else(|| {
                        pbr_materials.add(CodemodPbrMaterial {
                            base: prim.base_material.clone(),
                            extension: ext.clone(),
                        })
                    })
                };
                commands
                    .spawn((
                        Mesh3d(prim.mesh.clone()),
                        MeshMaterial3d(mat_h),
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        ChildOf(entity),
                    ))
                    .id()
            } else {
                let mat_h = if let Some(rgb) = tint {
                    let mut mat = prim.base_material.clone();
                    apply_rgb_tint(&mut mat, rgb);
                    materials.add(mat)
                } else if unique_instance {
                    materials.add(prim.base_material.clone())
                } else {
                    prim.standard_handle
                        .clone()
                        .unwrap_or_else(|| materials.add(prim.base_material.clone()))
                };
                commands
                    .spawn((
                        Mesh3d(prim.mesh.clone()),
                        MeshMaterial3d(mat_h),
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        ChildOf(entity),
                    ))
                    .id()
            };
            commands.entity(prim_entity).insert(crate::surface_draw::rest::RestFromMesh(prim.rest));
            far::bind(commands, root, prim_entity, prim);
            if let Some(name) = &prim.material_name {
                commands
                    .entity(prim_entity)
                    .insert(GltfMaterialName(name.clone()));
            }
        }
        for child in &node.children {
            spawn_rec(commands, materials, pbr_materials, tint, root, entity, child, named);
        }
    }
    for node in &entry.roots {
        spawn_rec(commands, materials, pbr_materials, tint, root, root, node, &mut named);
    }
    (root, named)
}

/// Convenience wrapper spawning a cached glTF hierarchy and returning just the root entity.
#[allow(clippy::too_many_arguments)]
#[allow(dead_code)]
pub fn spawn_cached_gltf_pbr(
    commands: &mut Commands,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: &mut Assets<CodemodPbrMaterial>,
    entry: &CachedGltfEntry,
    tint: Option<Rgb>,
    root_transform: Transform,
    visibility: Visibility,
) -> Entity {
    spawn_cached_gltf_named(
        commands,
        materials,
        pbr_materials,
        entry,
        tint,
        root_transform,
        visibility,
    )
    .0
}

/// Spawn a cached skinned/animated glTF rig sharing meshes/textures/inverse-bindposes.
#[allow(clippy::too_many_arguments)]
pub fn spawn_cached_gltf_skinned(
    commands: &mut Commands,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: &mut Assets<CodemodPbrMaterial>,
    entry: &CachedGltfEntry,
    tint: Option<Rgb>,
    root_transform: Transform,
    visibility: Visibility,
) -> SpawnedGltfRig {
    let root = commands.spawn((root_transform, visibility, crate::surface_draw::rest::ModelRoot)).id();
    let mut node_entities: BTreeMap<usize, Entity> = BTreeMap::new();
    let mut node_base_transforms: BTreeMap<usize, Transform> = BTreeMap::new();
    let mut node_parents: BTreeMap<usize, Option<usize>> = BTreeMap::new();
    let mut named_nodes: BTreeMap<String, usize> = BTreeMap::new();
    let mut skinned_prims: Vec<(Entity, usize)> = Vec::new();
    let mut morphs = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn spawn_rec(
        commands: &mut Commands,
        materials: &mut Assets<StandardMaterial>,
        pbr_materials: &mut Assets<CodemodPbrMaterial>,
        tint: Option<Rgb>,
        root: Entity,
        parent_entity: Entity,
        parent_idx: Option<usize>,
        node: &CachedGltfNode,
        node_entities: &mut BTreeMap<usize, Entity>,
        node_base_transforms: &mut BTreeMap<usize, Transform>,
        node_parents: &mut BTreeMap<usize, Option<usize>>,
        named_nodes: &mut BTreeMap<String, usize>,
        skinned_prims: &mut Vec<(Entity, usize)>,
        morphs: &mut Vec<RigMorph>,
    ) {
        let base_tf = node.transform;
        let entity = commands
            .spawn((base_tf, Visibility::Inherited, ChildOf(parent_entity)))
            .id();
        node_entities.insert(node.node_index, entity);
        node_base_transforms.insert(node.node_index, base_tf);
        node_parents.insert(node.node_index, parent_idx);
        if let Some(ref name) = node.name {
            if !name.is_empty() {
                commands.entity(entity).insert(Name::new(name.clone()));
                named_nodes.entry(name.clone()).or_insert(node.node_index);
            }
        }
        for prim in &node.primitives {
            let unique_instance = is_dynamic_lens_material(prim.material_name.as_deref());
            let prim_entity = if let Some(ext) = &prim.pbr_ext {
                let mat_h = if let Some(rgb) = tint {
                    let mut mat = prim.base_material.clone();
                    apply_rgb_tint(&mut mat, rgb);
                    pbr_materials.add(CodemodPbrMaterial {
                        base: mat,
                        extension: ext.clone(),
                    })
                } else if unique_instance {
                    pbr_materials.add(CodemodPbrMaterial {
                        base: prim.base_material.clone(),
                        extension: ext.clone(),
                    })
                } else {
                    prim.pbr_ext_handle.clone().unwrap_or_else(|| {
                        pbr_materials.add(CodemodPbrMaterial {
                            base: prim.base_material.clone(),
                            extension: ext.clone(),
                        })
                    })
                };
                commands
                    .spawn((
                        Mesh3d(prim.mesh.clone()),
                        MeshMaterial3d(mat_h),
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        ChildOf(entity),
                    ))
                    .id()
            } else {
                let mat_h = if let Some(rgb) = tint {
                    let mut mat = prim.base_material.clone();
                    apply_rgb_tint(&mut mat, rgb);
                    materials.add(mat)
                } else if unique_instance {
                    materials.add(prim.base_material.clone())
                } else {
                    prim.standard_handle
                        .clone()
                        .unwrap_or_else(|| materials.add(prim.base_material.clone()))
                };
                commands
                    .spawn((
                        Mesh3d(prim.mesh.clone()),
                        MeshMaterial3d(mat_h),
                        Transform::IDENTITY,
                        Visibility::Inherited,
                        ChildOf(entity),
                    ))
                    .id()
            };
            commands.entity(prim_entity).insert(crate::surface_draw::rest::RestFromMesh(prim.rest));
            far::bind(commands, root, prim_entity, prim);
            if let Some(name) = &prim.material_name {
                commands
                    .entity(prim_entity)
                    .insert(GltfMaterialName(name.clone()));
            }
            if let Some(spec) = &prim.morphs {
                attach_morph(commands, entity, prim_entity, node.node_index, spec.clone(), morphs);
            }
            if let Some(skin_idx) = node.skin {
                skinned_prims.push((prim_entity, skin_idx));
            }
        }
        for child in &node.children {
            spawn_rec(
                commands,
                materials,
                pbr_materials,
                tint,
                root,
                entity,
                Some(node.node_index),
                child,
                node_entities,
                node_base_transforms,
                node_parents,
                named_nodes,
                skinned_prims,
                morphs,
            );
        }
    }

    for node in &entry.roots {
        spawn_rec(
            commands,
            materials,
            pbr_materials,
            tint,
            root,
            root,
            None,
            node,
            &mut node_entities,
            &mut node_base_transforms,
            &mut node_parents,
            &mut named_nodes,
            &mut skinned_prims,
            &mut morphs,
        );
    }

    for (prim_entity, skin_idx) in skinned_prims {
        if let Some(Some((ibp, joint_nodes))) = entry.inverse_bindposes.get(skin_idx) {
            let mut joints = Vec::with_capacity(joint_nodes.len());
            let mut complete = true;
            for jn in joint_nodes {
                if let Some(&ent) = node_entities.get(jn) {
                    joints.push(ent);
                } else {
                    complete = false;
                    break;
                }
            }
            if complete && !joints.is_empty() {
                commands.entity(prim_entity).insert((
                    SkinnedMesh {
                        inverse_bindposes: ibp.clone(),
                        joints,
                    },
                    DynamicSkinnedMeshBounds,
                ));
            }
        }
    }

    SpawnedGltfRig {
        morphs,
        root,
        node_entities,
        node_base_transforms,
        node_parents,
        named_nodes,
        animations: entry.animations.clone(),
        bounds: entry.bounds,
    }
}

pub type SpawnedGltfNamed = (Entity, BTreeMap<String, (Entity, Transform)>);

/// Load (from cache when available) and spawn a glTF hierarchy with full PBR + cache reuse.
#[allow(clippy::too_many_arguments)]
pub fn load_and_spawn_gltf(
    commands: &mut Commands,
    bridge: &Phase2aBridge,
    mod_id: &str,
    asset_path: &str,
    tint: Option<Rgb>,
    root_transform: Transform,
    visibility: Visibility,
    cache: Option<&mut CodemodAssetCache>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    mut pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
    images: &mut Assets<Image>,
    inverse_bindposes: Option<&mut Assets<SkinnedMeshInverseBindposes>>,
) -> Result<SpawnedGltfNamed, String> {
    let fallback = cache.as_deref().map(|c| c.limits).unwrap_or_default();
    if let (Some(cache), Some(pbr_mats), Some(ibps)) =
        (cache, pbr_materials.as_deref_mut(), inverse_bindposes)
    {
        let entry = ensure_cached_gltf_entry(
            cache, bridge, mod_id, asset_path, meshes, materials, pbr_mats, images, ibps,
        )?;
        return Ok(spawn_cached_gltf_named(
            commands, materials, pbr_mats, entry, tint, root_transform, visibility,
        ));
    }
    let parsed = load_mod_gltf(fallback, bridge, mod_id, asset_path, tint)?;
    Ok(spawn_parsed_gltf_named_pbr(
        commands,
        meshes,
        materials,
        pbr_materials,
        images,
        parsed,
        root_transform,
        visibility,
    ))
}

/// Load (from cache when available) and spawn a skinned/animated glTF rig with full PBR + cache reuse.
#[allow(clippy::too_many_arguments)]
pub fn load_and_spawn_gltf_skinned(
    commands: &mut Commands,
    bridge: &Phase2aBridge,
    mod_id: &str,
    asset_path: &str,
    tint: Option<Rgb>,
    root_transform: Transform,
    visibility: Visibility,
    cache: Option<&mut CodemodAssetCache>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    mut pbr_materials: Option<&mut Assets<CodemodPbrMaterial>>,
    images: &mut Assets<Image>,
    inverse_bindposes: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Result<SpawnedGltfRig, String> {
    let fallback = cache.as_deref().map(|c| c.limits).unwrap_or_default();
    if let (Some(cache), Some(pbr_mats)) = (cache, pbr_materials.as_deref_mut()) {
        let entry = ensure_cached_gltf_entry(
            cache,
            bridge,
            mod_id,
            asset_path,
            meshes,
            materials,
            pbr_mats,
            images,
            inverse_bindposes,
        )?;
        return Ok(spawn_cached_gltf_skinned(
            commands,
            materials,
            pbr_mats,
            entry,
            tint,
            root_transform,
            visibility,
        ));
    }
    let parsed = load_mod_gltf(fallback, bridge, mod_id, asset_path, tint)?;
    Ok(spawn_parsed_gltf_skinned_pbr(
        commands,
        meshes,
        materials,
        pbr_materials,
        images,
        inverse_bindposes,
        parsed,
        root_transform,
        visibility,
    ))
}

/// Pure, testable glTF 2.0 / GLB parser with pluggable confined URI reader (Standard budget).
#[cfg_attr(not(test), allow(dead_code))]
pub fn parse_gltf_bytes<F>(
    bytes: &[u8],
    is_glb: bool,
    parent_dir: &str,
    tint: Option<Rgb>,
    read_sibling: &F,
) -> Result<ParsedGltfAsset, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    parse_gltf_bytes_with_budget(
        bytes,
        is_glb,
        parent_dir,
        tint,
        &CodeModAssetBudget::standard(),
        read_sibling,
    )
}

/// Pure, testable glTF 2.0 / GLB parser with explicit configurable [`CodeModAssetBudget`].
pub fn parse_gltf_bytes_with_budget<F>(
    bytes: &[u8],
    is_glb: bool,
    parent_dir: &str,
    tint: Option<Rgb>,
    limits: &CodeModAssetBudget,
    read_sibling: &F,
) -> Result<ParsedGltfAsset, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    if bytes.is_empty() || bytes.len() > limits.max_file_bytes {
        return Err(format!(
            "glTF asset size {} exceeds budget {}",
            bytes.len(),
            limits.max_file_bytes
        ));
    }

    let (json_bytes, glb_bin) = if is_glb {
        split_glb_chunks(bytes)?
    } else {
        (bytes, None)
    };

    let root: GltfRoot =
        serde_json::from_slice(json_bytes).map_err(|e| format!("invalid glTF JSON: {e}"))?;

    for ext in &root.extensions_required {
        if ext != "KHR_texture_transform" {
            return Err(format!("unsupported required glTF extension {ext:?}"));
        }
    }

    if root.buffers.len() > limits.max_buffers {
        return Err(format!(
            "glTF buffer count {} exceeds budget {}",
            root.buffers.len(),
            limits.max_buffers
        ));
    }
    if root.nodes.len() > limits.max_nodes {
        return Err(format!(
            "glTF node count {} exceeds budget {}",
            root.nodes.len(),
            limits.max_nodes
        ));
    }
    if root.textures.len() > limits.max_textures || root.images.len() > limits.max_textures {
        return Err(format!(
            "glTF texture/image count exceeds budget {}",
            limits.max_textures
        ));
    }

    // Resolve buffers within cumulative budget.
    // BIN already lives in the caller's file. Only URI buffers need their own storage.
    let mut buffers: Vec<Cow<'_, [u8]>> = Vec::with_capacity(root.buffers.len());
    let mut total_buf_bytes: usize = 0;
    for (idx, buf) in root.buffers.iter().enumerate() {
        let data = match &buf.uri {
            None => {
                if idx == 0 {
                    Cow::Borrowed(glb_bin.ok_or("glTF buffer 0 missing URI and no GLB BIN chunk")?)
                } else {
                    return Err(format!("glTF buffer {idx} missing URI"));
                }
            }
            Some(uri) => Cow::Owned(load_uri_bytes(uri, parent_dir, &[".bin"], limits.max_file_bytes, read_sibling)?),
        };
        if data.len() < buf.byte_length {
            return Err(format!(
                "glTF buffer {idx} truncated ({} < {})",
                data.len(),
                buf.byte_length
            ));
        }
        total_buf_bytes = total_buf_bytes
            .checked_add(data.len())
            .ok_or_else(|| "glTF buffer size overflow".to_owned())?;
        if total_buf_bytes > limits.max_total_buffer_bytes {
            return Err(format!(
                "glTF cumulative buffer size {total_buf_bytes} exceeds budget {}",
                limits.max_total_buffer_bytes
            ));
        }
        buffers.push(data);
    }

    // Determine root node indices.
    let scene_roots: Vec<usize> = if !root.scenes.is_empty() {
        let scene_idx = root.scene.unwrap_or(0);
        root.scenes
            .get(scene_idx)
            .ok_or_else(|| format!("glTF scene index {scene_idx} out of bounds"))?
            .nodes
            .clone()
    } else if !root.nodes.is_empty() {
        // Fallback when scenes array is omitted: collect nodes not referenced as children.
        let mut is_child = vec![false; root.nodes.len()];
        for n in &root.nodes {
            for &c in &n.children {
                if let Some(slot) = is_child.get_mut(c) {
                    *slot = true;
                }
            }
        }
        is_child
            .iter()
            .enumerate()
            .filter_map(|(i, &c)| (!c).then_some(i))
            .collect()
    } else if !root.meshes.is_empty() {
        // Minimal mesh-only glTF without nodes/scenes: synthesize one root per mesh.
        if root.meshes.len() > limits.max_nodes {
            return Err(format!(
                "glTF mesh count {} exceeds budget {}",
                root.meshes.len(),
                limits.max_nodes
            ));
        }
        let mut budget = BuildBudget::with_limits(*limits);
        let mut decoded_images: BTreeMap<ImageRoleKey, Image> = BTreeMap::new();
        let mut roots = Vec::new();
        for mesh_idx in 0..root.meshes.len() {
            let prims = build_mesh_primitives(
                &root,
                &buffers,
                mesh_idx,
                None,
                &[],
                parent_dir,
                tint,
                read_sibling,
                &mut decoded_images,
                &mut budget,
            )?;
            roots.push(ParsedGltfNode {
                node_index: mesh_idx,
                name: None,
                transform: Transform::IDENTITY,
                skin: None,
                primitives: prims,
                children: Vec::new(),
            });
        }
        if budget.primitives == 0 {
            return Err("glTF asset contains no renderable triangle primitives".into());
        }
        return Ok(far::finish(&root, &buffers, ParsedGltfAsset {
            images: prepare_images(decoded_images, &roots),
            roots,
            skins: Vec::new(),
            animations: Vec::new(),
            total_vertices: budget.vertices,
            total_indices: budget.indices,
            total_primitives: budget.primitives,
        }, budget));
    } else {
        return Err("glTF asset contains no scenes, nodes, or meshes".into());
    };

    let skins = parse_gltf_skins(&root, &buffers, limits)?;
    let animations = parse_gltf_animations(&root, &buffers, limits)?;

    let mut budget = BuildBudget::with_limits(*limits);
    let mut decoded_images: BTreeMap<ImageRoleKey, Image> = BTreeMap::new();
    let mut visited = vec![false; root.nodes.len()];
    let mut roots = Vec::with_capacity(scene_roots.len());
    for &node_idx in &scene_roots {
        roots.push(build_node_recursive(
            &root,
            &buffers,
            &skins,
            node_idx,
            0,
            parent_dir,
            tint,
            read_sibling,
            &mut visited,
            &mut decoded_images,
            &mut budget,
        )?);
    }

    if budget.primitives == 0 {
        return Err("glTF asset contains no renderable triangle primitives".into());
    }

    Ok(far::finish(&root, &buffers, ParsedGltfAsset {
        images: prepare_images(decoded_images, &roots),
        roots,
        skins,
        animations,
        total_vertices: budget.vertices,
        total_indices: budget.indices,
        total_primitives: budget.primitives,
    }, budget))
}

fn validate_morph_weights(w: &[f32], expected: usize) -> Result<(), String> {
    if w.len() != expected || w.iter().any(|x| !x.is_finite() || x.abs() > 16.) {
        return Err("invalid morph weights".into());
    }
    Ok(())
}

struct BuildBudget {
    limits: CodeModAssetBudget,
    primitives: usize,
    vertices: usize,
    indices: usize,
    texture_bytes: usize,
    morph_bytes: usize,
}

impl BuildBudget {
    fn with_limits(limits: CodeModAssetBudget) -> Self {
        Self {
            limits,
            primitives: 0,
            vertices: 0,
            indices: 0,
            texture_bytes: 0,
            morph_bytes: 0,
        }
    }
}

/// The nodes of a mod's model without its meshes: each name's first node, each node's parent.
pub(crate) type NodeTree = (BTreeMap<String, usize>, BTreeMap<usize, Option<usize>>);

pub(crate) fn read_node_tree(
    bridge: &Phase2aBridge,
    limits: &CodeModAssetBudget,
    owner: &str,
    path: &str,
) -> Result<NodeTree, String> {
    let bytes = bridge.read_mod_asset(owner, path, &[".glb", ".gltf"], limits.max_file_bytes)?;
    let json = if path.to_ascii_lowercase().ends_with(".glb") {
        split_glb_chunks(&bytes)?.0
    } else {
        bytes.as_slice()
    };
    let root: GltfRoot = serde_json::from_slice(json).map_err(|e| e.to_string())?;
    if root.nodes.len() > limits.max_nodes {
        return Err("rig exceeds node budget".into());
    }
    let roots = if root.scenes.is_empty() {
        let mut child = vec![false; root.nodes.len()];
        for node in &root.nodes {
            for &i in &node.children {
                *child.get_mut(i).ok_or("invalid node index")? = true;
            }
        }
        (0..child.len()).filter(|&i| !child[i]).collect()
    } else {
        root.scenes.get(root.scene.unwrap_or(0)).ok_or("invalid scene")?.nodes.clone()
    };
    let mut stack: Vec<_> = roots.into_iter().rev().map(|i| (i, None)).collect();
    let mut names = BTreeMap::new();
    let mut parents = BTreeMap::new();
    while let Some((i, parent)) = stack.pop() {
        let node = root.nodes.get(i).ok_or("invalid node index")?;
        if parents.insert(i, parent).is_some() { return Err("repeated rig node".into()); }
        if let Some(name) = &node.name { names.entry(name.clone()).or_insert(i); }
        stack.extend(node.children.iter().rev().map(|&j| (j, Some(i))));
    }
    Ok((names, parents))
}

fn split_glb_chunks(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), String> {
    if bytes.len() < 12 {
        return Err("GLB header truncated".into());
    }
    let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let total_len = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    if magic != GLB_MAGIC {
        return Err("invalid GLB magic header".into());
    }
    if version != GLB_VERSION_2 {
        return Err(format!("unsupported GLB version {version} (expected 2)"));
    }
    if total_len > bytes.len() || total_len < 12 {
        return Err("GLB declared length exceeds file size".into());
    }

    let mut cursor = 12;
    let mut json_chunk: Option<&[u8]> = None;
    let mut bin_chunk: Option<&[u8]> = None;
    while cursor < total_len {
        if cursor + 8 > total_len {
            return Err("GLB chunk header truncated".into());
        }
        let chunk_len = u32::from_le_bytes(bytes[cursor..cursor + 4].try_into().unwrap()) as usize;
        let chunk_type = u32::from_le_bytes(bytes[cursor + 4..cursor + 8].try_into().unwrap());
        cursor += 8;
        let end = cursor
            .checked_add(chunk_len)
            .ok_or_else(|| "GLB chunk length overflow".to_owned())?;
        if end > total_len {
            return Err("GLB chunk body truncated".into());
        }
        let slice = &bytes[cursor..end];
        if chunk_type == GLB_CHUNK_JSON && json_chunk.is_none() {
            json_chunk = Some(slice);
        } else if chunk_type == GLB_CHUNK_BIN && bin_chunk.is_none() {
            bin_chunk = Some(slice);
        }
        cursor = end;
    }

    let json = json_chunk.ok_or_else(|| "GLB missing JSON chunk".to_owned())?;
    Ok((json, bin_chunk))
}

fn load_uri_bytes<F>(
    uri: &str,
    parent_dir: &str,
    allowed_exts: &[&str],
    max_file_bytes: usize,
    read_sibling: &F,
) -> Result<Vec<u8>, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    if let Some(rest) = uri.strip_prefix("data:") {
        let Some((meta, payload)) = rest.split_once(',') else {
            return Err("malformed glTF data URI".into());
        };
        if !meta.ends_with(";base64") {
            return Err("only base64 glTF data URIs are supported".into());
        }
        // Guard decoded size before allocating.
        let est_bytes = (payload.len() / 4).saturating_mul(3);
        if est_bytes > max_file_bytes {
            return Err("glTF data URI exceeds size budget".into());
        }
        return decode_base64(payload, max_file_bytes);
    }

    // Reject absolute paths, schemes (http:, https:, file:), backslashes, or traversal.
    if uri.is_empty()
        || uri.starts_with('/')
        || uri.contains(':')
        || uri.contains('\\')
        || uri.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err(format!("glTF URI {uri:?} rejected by sandbox"));
    }

    let resolved = format!("{parent_dir}/{uri}");
    read_sibling(&resolved, allowed_exts)
}

fn decode_base64(input: &str, max_file_bytes: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    let mut saw_pad = false;
    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            saw_pad = true;
            continue;
        }
        if saw_pad {
            return Err("invalid base64 padding".into());
        }
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("invalid base64 character".into()),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
            if out.len() > max_file_bytes {
                return Err("base64 payload exceeds size budget".into());
            }
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn build_node_recursive<F>(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    skins: &[ParsedGltfSkin],
    node_idx: usize,
    depth: usize,
    parent_dir: &str,
    tint: Option<Rgb>,
    read_sibling: &F,
    visited: &mut [bool],
    decoded_images: &mut BTreeMap<ImageRoleKey, Image>,
    budget: &mut BuildBudget,
) -> Result<ParsedGltfNode, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    if depth >= MAX_GLTF_HIERARCHY_DEPTH {
        return Err(format!(
            "glTF node hierarchy exceeds max depth {MAX_GLTF_HIERARCHY_DEPTH}"
        ));
    }
    let node = root
        .nodes
        .get(node_idx)
        .ok_or_else(|| format!("glTF node index {node_idx} out of bounds"))?;
    if visited[node_idx] {
        return Err(format!("glTF node graph contains a cycle or duplicate ref at {node_idx}"));
    }
    visited[node_idx] = true;

    if let Some(skin_idx) = node.skin {
        if skin_idx >= skins.len() {
            return Err(format!("glTF node {node_idx} skin index {skin_idx} out of bounds"));
        }
    }

    let transform = parse_node_transform(node)?;
    let mut primitives = match node.mesh {
        Some(mesh_idx) => build_mesh_primitives(
            root,
            buffers,
            mesh_idx,
            node.skin,
            skins,
            parent_dir,
            tint,
            read_sibling,
            decoded_images,
            budget,
        )?,
        None => Vec::new(),
    };
    if let Some(weights) = &node.weights {
        for p in &mut primitives {
            let spec = p.morphs.as_mut().ok_or("node weights without targets")?;
            validate_morph_weights(weights, spec.names.len())?;
            std::sync::Arc::make_mut(spec).defaults.clone_from(weights);
        }
    }
    let mut children = Vec::with_capacity(node.children.len());
    for &child_idx in &node.children {
        children.push(build_node_recursive(
            root,
            buffers,
            skins,
            child_idx,
            depth + 1,
            parent_dir,
            tint,
            read_sibling,
            visited,
            decoded_images,
            budget,
        )?);
    }
    Ok(ParsedGltfNode {
        node_index: node_idx,
        name: node.name.clone(),
        transform,
        skin: node.skin,
        primitives,
        children,
    })
}

fn parse_node_transform(node: &GltfNode) -> Result<Transform, String> {
    if let Some(m) = node.matrix {
        if !m.iter().all(|v| v.is_finite()) {
            return Err("glTF node matrix has non-finite entry".into());
        }
        if m[3].abs() > 1e-4
            || m[7].abs() > 1e-4
            || m[11].abs() > 1e-4
            || (m[15] - 1.0).abs() > 1e-4
        {
            return Err("glTF node matrix is not affine".into());
        }
        let mat = Mat4::from_cols_array(&m);
        let det = mat.determinant();
        if !det.is_finite() || det.abs() <= 1e-12 {
            return Err("glTF node matrix is singular".into());
        }
        let (scale, rotation, translation) = mat.to_scale_rotation_translation();
        if !scale.is_finite()
            || !rotation.is_finite()
            || !translation.is_finite()
            || scale.x.abs() <= 1e-12
            || scale.y.abs() <= 1e-12
            || scale.z.abs() <= 1e-12
        {
            return Err("glTF node matrix decomposition is invalid".into());
        }
        return Ok(Transform {
            translation,
            rotation,
            scale,
        });
    }
    let translation = node.translation.map_or(Vec3::ZERO, Vec3::from_array);
    let rotation = node
        .rotation
        .map_or(Quat::IDENTITY, |q| Quat::from_xyzw(q[0], q[1], q[2], q[3]));
    let scale = node.scale.map_or(Vec3::ONE, Vec3::from_array);
    if !translation.is_finite() || !rotation.is_finite() || !scale.is_finite() {
        return Err("glTF node TRS has non-finite component".into());
    }
    if rotation.length_squared() <= 1e-12 {
        return Err("glTF node rotation quaternion is zero".into());
    }
    Ok(Transform {
        translation,
        rotation: rotation.normalize(),
        scale,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_mesh_primitives<F>(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    mesh_idx: usize,
    node_skin: Option<usize>,
    skins: &[ParsedGltfSkin],
    parent_dir: &str,
    tint: Option<Rgb>,
    read_sibling: &F,
    decoded_images: &mut BTreeMap<ImageRoleKey, Image>,
    budget: &mut BuildBudget,
) -> Result<Vec<ParsedGltfPrimitive>, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    let gltf_mesh = root
        .meshes
        .get(mesh_idx)
        .ok_or_else(|| format!("glTF mesh index {mesh_idx} out of bounds"))?;
    let mut out = Vec::with_capacity(gltf_mesh.primitives.len());
    for (slot, prim) in gltf_mesh.primitives.iter().enumerate() {
        // Default primitive mode in glTF 2.0 is 4 (TRIANGLES).
        let mode = prim.mode.unwrap_or(4);
        if mode != 4 {
            return Err(format!("unsupported glTF primitive mode {mode} (only TRIANGLES=4 supported)"));
        }

        let pos_acc_idx = *prim
            .attributes
            .get("POSITION")
            .ok_or_else(|| "glTF primitive missing POSITION attribute".to_owned())?;
        let remaining_verts = budget.limits.max_vertices.saturating_sub(budget.vertices);
        let positions = read_vec3_f32(root, buffers, pos_acc_idx, remaining_verts)?;
        let vert_count = positions.len();
        if vert_count == 0 {
            continue;
        }
        budget.primitives += 1;
        if budget.primitives > budget.limits.max_primitives {
            return Err(format!(
                "glTF primitive count exceeds budget {}",
                budget.limits.max_primitives
            ));
        }
        budget.vertices = budget
            .vertices
            .checked_add(vert_count)
            .ok_or_else(|| "glTF vertex count overflow".to_owned())?;

        let remaining_indices = budget.limits.max_indices.saturating_sub(budget.indices);
        let indices: Vec<u32> = match prim.indices {
            Some(idx_acc) => {
                let raw = read_indices(root, buffers, idx_acc, remaining_indices)?;
                for &i in &raw {
                    if (i as usize) >= vert_count {
                        return Err(format!(
                            "glTF index {i} out of bounds for {vert_count} vertices"
                        ));
                    }
                }
                raw
            }
            None => {
                if vert_count > remaining_indices {
                    return Err(format!(
                        "glTF index count exceeds budget {}",
                        budget.limits.max_indices
                    ));
                }
                (0..vert_count as u32).collect()
            }
        };
        if !indices.len().is_multiple_of(3) {
            return Err("glTF triangle index count is not a multiple of 3".into());
        }
        budget.indices = budget
            .indices
            .checked_add(indices.len())
            .ok_or_else(|| "glTF index count overflow".to_owned())?;

        let normals = match prim.attributes.get("NORMAL") {
            Some(&norm_idx) => {
                let n = read_vec3_f32(root, buffers, norm_idx, vert_count)?;
                if n.len() != vert_count {
                    return Err("glTF NORMAL count does not match POSITION count".into());
                }
                n
            }
            None => compute_smooth_normals(&positions, &indices),
        };

        let uvs = match prim.attributes.get("TEXCOORD_0") {
            Some(&uv_idx) => {
                let u = read_vec2_f32(root, buffers, uv_idx, vert_count)?;
                if u.len() != vert_count {
                    return Err("glTF TEXCOORD_0 count does not match POSITION count".into());
                }
                Some(u)
            }
            None => None,
        };

        let uvs1 = if !budget.limits.legacy_gltf_import {
            match prim.attributes.get("TEXCOORD_1") {
                Some(&uv_idx) => {
                    let u = read_vec2_f32(root, buffers, uv_idx, vert_count)?;
                    if u.len() != vert_count {
                        return Err("glTF TEXCOORD_1 count does not match POSITION count".into());
                    }
                    Some(u)
                }
                None => None,
            }
        } else {
            None
        };

        let tangents = if !budget.limits.legacy_gltf_import {
            match prim.attributes.get("TANGENT") {
                Some(&tan_idx) => {
                    let t = read_vec4_f32(root, buffers, tan_idx, vert_count)?;
                    if t.len() != vert_count {
                        return Err("glTF TANGENT count does not match POSITION count".into());
                    }
                    Some(t)
                }
                None => None,
            }
        } else {
            None
        };

        let colors = match prim.attributes.get("COLOR_0") {
            Some(&col_idx) => {
                let c = read_color_rgba_f32(root, buffers, col_idx, vert_count)?;
                if c.len() != vert_count {
                    return Err("glTF COLOR_0 count does not match POSITION count".into());
                }
                Some(c)
            }
            None => None,
        };

        let joint_indices = match prim.attributes.get("JOINTS_0") {
            Some(&j_idx) => {
                let max_joint = node_skin
                    .and_then(|s| skins.get(s))
                    .map(|s| s.joints.len())
                    .unwrap_or(budget.limits.max_joints);
                let joints = read_joints_u16x4(root, buffers, j_idx, vert_count, max_joint)?;
                if joints.len() != vert_count {
                    return Err("glTF JOINTS_0 count does not match POSITION count".into());
                }
                Some(joints)
            }
            None => None,
        };

        let joint_weights = match prim.attributes.get("WEIGHTS_0") {
            Some(&w_idx) => {
                let weights = read_weights_f32x4(root, buffers, w_idx, vert_count)?;
                if weights.len() != vert_count {
                    return Err("glTF WEIGHTS_0 count does not match POSITION count".into());
                }
                Some(weights)
            }
            None => None,
        };

        let built = build_material(
            root,
            buffers,
            prim.material,
            parent_dir,
            tint,
            read_sibling,
            decoded_images,
            budget,
        )?;

        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions.clone());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals.clone());
        if let Some(ref u) = uvs {
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, u.clone());
        }
        if let Some(ref u1) = uvs1 {
            mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, u1.clone());
        }
        if let Some(c) = colors {
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, c);
        }
        match (joint_indices, joint_weights) {
            (Some(j), Some(w)) => {
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_JOINT_INDEX,
                    VertexAttributeValues::Uint16x4(j),
                );
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_JOINT_WEIGHT,
                    VertexAttributeValues::Float32x4(w),
                );
                // What `DynamicSkinnedMeshBounds` places by the joints. Without it the part is
                // culled by where it lies at rest.
                if let Err(e) = mesh.generate_skinned_mesh_bounds() {
                    warn!("codemod[gltf]: mesh {mesh_idx} is culled by its rest pose: {e}");
                }
            }
            (None, None) => {}
            _ => {
                return Err(
                    "glTF primitive must define both JOINTS_0 and WEIGHTS_0 or neither".into(),
                );
            }
        }
        mesh.insert_indices(Indices::U32(indices.clone()));

        if let Some(t) = tangents {
            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, t);
        } else if !budget.limits.legacy_gltf_import && built.normal_image.is_some() {
            let src_uvs = if built.normal_uv_channel == 1 {
                uvs1.as_ref()
            } else {
                uvs.as_ref()
            };
            if let Some(raw_uvs) = src_uvs {
                if built.normal_uv_channel == 0 && built.normal_uv_transform == Affine2::IDENTITY {
                    let _ = mesh.generate_tangents();
                } else {
                    let transformed_uvs: Vec<[f32; 2]> = raw_uvs
                        .iter()
                        .map(|uv| {
                            built
                                .normal_uv_transform
                                .transform_point2(Vec2::new(uv[0], uv[1]))
                                .to_array()
                        })
                        .collect();
                    let mut scratch = Mesh::new(
                        PrimitiveTopology::TriangleList,
                        RenderAssetUsages::MAIN_WORLD,
                    );
                    scratch.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
                    scratch.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
                    scratch.insert_attribute(Mesh::ATTRIBUTE_UV_0, transformed_uvs);
                    scratch.insert_indices(Indices::U32(indices));
                    if scratch.generate_tangents().is_ok() {
                        if let Some(vals) = scratch.attribute(Mesh::ATTRIBUTE_TANGENT).cloned() {
                            mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vals);
                        }
                    }
                }
            }
        }

        let morphs = if prim.targets.is_empty() {
            None
        } else {
            use bevy::mesh::morph::MorphAttributes;
            let width = prim.targets.len();
            if width > 64 || gltf_mesh.primitives[0].targets.len() != width {
                return Err("invalid morph count (maximum 64)".into());
            }
            let bytes = width
                .saturating_mul(vert_count)
                .saturating_mul(std::mem::size_of::<MorphAttributes>());
            budget.morph_bytes = budget.morph_bytes.saturating_add(bytes);
            if budget.morph_bytes > budget.limits.max_cpu_staging_bytes.min(64 << 20) {
                return Err("glTF morph staging budget exceeded".into());
            }
            let mut attrs = Vec::with_capacity(width * vert_count);
            for target in &prim.targets {
                if target.is_empty()
                    || target
                        .keys()
                        .any(|k| !matches!(k.as_str(), "POSITION" | "NORMAL" | "TANGENT"))
                {
                    return Err("invalid morph attribute".into());
                }
                let read = |key: &str| -> Result<Vec<[f32; 3]>, String> {
                    let Some(&i) = target.get(key) else {
                        return Ok(Vec::new());
                    };
                    let data = read_vec3_f32(root, buffers, i, vert_count)?;
                    if data.len() != vert_count || data.iter().flatten().any(|v| v.abs() > 1e6) {
                        return Err("invalid morph deltas".into());
                    }
                    Ok(data)
                };
                let p = read("POSITION")?;
                let n = read("NORMAL")?;
                let t = read("TANGENT")?;
                for i in 0..vert_count {
                    let at = |a: &[[f32; 3]]| {
                        a.get(i).copied().map(Vec3::from_array).unwrap_or_default()
                    };
                    attrs.push(MorphAttributes::new(at(&p), at(&n), at(&t)));
                }
            }
            mesh.set_morph_targets(attrs);
            let defaults = gltf_mesh.weights.clone().unwrap_or_else(|| vec![0.; width]);
            validate_morph_weights(&defaults, width)?;
            let prefix = gltf_mesh
                .name
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| mesh_idx.to_string());
            let labels = gltf_mesh
                .extras
                .as_ref()
                .and_then(|v| v.get("targetNames"))
                .and_then(|v| v.as_array());
            let mut names = Vec::with_capacity(width);
            for i in 0..width {
                let label = labels
                    .and_then(|v| v.get(i))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| i.to_string());
                if prefix.len() > 96
                    || label.len() > 96
                    || prefix.contains('/')
                    || label.contains('/')
                {
                    return Err("invalid morph name".into());
                }
                let qualified = format!("{prefix}/{label}");
                if names.contains(&qualified) {
                    return Err("duplicate morph target".into());
                }
                names.push(qualified);
            }
            let hide_at_one = width == 1
                && gltf_mesh.extras.as_ref()
                    .and_then(|v| v.get("nvfHideAtOne"))
                    .and_then(serde_json::Value::as_bool) == Some(true);
            Some(std::sync::Arc::new(MorphSpec { names, defaults, hide_at_one }))
        };
        let far_accessor = gltf_mesh.extras.as_ref()
            .and_then(|v| v.get("nvfFar20"))
            .and_then(|v| v.as_array())
            .filter(|slots| slots.len() == gltf_mesh.primitives.len())
            .and_then(|slots| slots[slot].as_u64())
            .and_then(|i| usize::try_from(i).ok());
        out.push(ParsedGltfPrimitive {
            morphs,
            far_mesh: None,
            far_accessor,
            mesh,
            material_name: built.material_name,
            material: built.material,
            pbr_ext: built.pbr_ext,
            base_color_image_idx: built.base_color_image.map(|k| k.image_idx),
            base_color_image: built.base_color_image,
            normal_image: built.normal_image,
            metallic_roughness_image: built.metallic_roughness_image,
            occlusion_image: built.occlusion_image,
            emissive_image: built.emissive_image,
        });
    }
    Ok(out)
}

struct ResolvedTexSlot {
    key: ImageRoleKey,
    uv_idx: usize,
    uv_channel: UvChannel,
    uv_transform: Affine2,
}

struct BuiltGltfMaterial {
    material_name: Option<String>,
    material: StandardMaterial,
    pbr_ext: Option<CodemodPbrExt>,
    base_color_image: Option<ImageRoleKey>,
    normal_image: Option<ImageRoleKey>,
    metallic_roughness_image: Option<ImageRoleKey>,
    occlusion_image: Option<ImageRoleKey>,
    emissive_image: Option<ImageRoleKey>,
    normal_uv_channel: usize,
    normal_uv_transform: Affine2,
}

fn gltf_sampler_to_key(root: &GltfRoot, sampler_idx: Option<usize>) -> Result<GltfSamplerKey, String> {
    let Some(idx) = sampler_idx else {
        return Ok(GltfSamplerKey::default());
    };
    let s = root
        .samplers
        .get(idx)
        .ok_or_else(|| format!("glTF sampler index {idx} out of bounds"))?;
    let mag_linear = !matches!(s.mag_filter, Some(9728));
    let (min_linear, mip_linear, generate_mips) = match s.min_filter {
        Some(9728) => (false, false, false), // NEAREST
        Some(9729) => (true, false, false),  // LINEAR (no mips)
        Some(9984) => (false, false, true),  // NEAREST_MIPMAP_NEAREST
        Some(9985) => (true, false, true),   // LINEAR_MIPMAP_NEAREST
        Some(9986) => (false, true, true),   // NEAREST_MIPMAP_LINEAR
        Some(9987) | None => (true, true, true), // LINEAR_MIPMAP_LINEAR
        Some(other) => return Err(format!("unsupported glTF sampler minFilter {other}")),
    };
    let wrap_u = match s.wrap_s {
        None => 10497,
        Some(w @ (33071 | 33648 | 10497)) => w,
        Some(other) => return Err(format!("unsupported glTF sampler wrapS {other}")),
    };
    let wrap_v = match s.wrap_t {
        None => 10497,
        Some(w @ (33071 | 33648 | 10497)) => w,
        Some(other) => return Err(format!("unsupported glTF sampler wrapT {other}")),
    };
    Ok(GltfSamplerKey {
        mag_linear,
        min_linear,
        mip_linear,
        generate_mips,
        wrap_u,
        wrap_v,
    })
}

fn parse_uv_transform(ext: Option<&GltfTextureExtensions>) -> Result<(Affine2, Option<usize>), String> {
    let Some(tr) = ext.and_then(|e| e.khr_texture_transform.as_ref()) else {
        return Ok((Affine2::IDENTITY, None));
    };
    let offset = tr.offset.unwrap_or([0.0, 0.0]);
    let rotation = tr.rotation.unwrap_or(0.0);
    let scale = tr.scale.unwrap_or([1.0, 1.0]);
    if !offset.iter().all(|v| v.is_finite())
        || !rotation.is_finite()
        || !scale.iter().all(|v| v.is_finite())
    {
        return Err("glTF KHR_texture_transform has non-finite component".into());
    }
    Ok((
        Affine2::from_scale_angle_translation(
            Vec2::from_array(scale),
            -rotation,
            Vec2::from_array(offset),
        ),
        tr.tex_coord,
    ))
}

#[allow(clippy::too_many_arguments)]
fn resolve_texture_slot<F>(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    tex_idx: usize,
    slot_tex_coord: Option<usize>,
    extensions: Option<&GltfTextureExtensions>,
    is_srgb: bool,
    requested_mip_kind: MipKind,
    parent_dir: &str,
    read_sibling: &F,
    decoded_images: &mut BTreeMap<ImageRoleKey, Image>,
    budget: &mut BuildBudget,
) -> Result<Option<ResolvedTexSlot>, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    let tex = root
        .textures
        .get(tex_idx)
        .ok_or_else(|| format!("glTF texture index {tex_idx} out of bounds"))?;
    let (img_idx, pre_decoded) = if let Some(basisu_idx) = tex.basisu_source() {
        if decoded_images.keys().any(|key| key.image_idx == basisu_idx) {
            (basisu_idx, None)
        } else {
            match decode_gltf_image_raw(
                root,
                buffers,
                basisu_idx,
                parent_dir,
                &budget.limits,
                read_sibling,
            ) {
                Ok(decoded) => (basisu_idx, Some(decoded)),
                Err(basisu_err) => {
                    if let Some(fallback_idx) = tex.source.filter(|&s| s != basisu_idx) {
                        (fallback_idx, None)
                    } else {
                        return Err(basisu_err);
                    }
                }
            }
        }
    } else if let Some(src_idx) = tex.source {
        (src_idx, None)
    } else {
        return Ok(None);
    };

    let legacy = budget.limits.legacy_gltf_import;
    let sampler = if legacy {
        GltfSamplerKey::legacy()
    } else {
        gltf_sampler_to_key(root, tex.sampler)?
    };
    let mip_kind = if legacy || !sampler.generate_mips {
        MipKind::NoMips
    } else {
        requested_mip_kind
    };

    let (uv_transform, ext_tc) = if legacy {
        (Affine2::IDENTITY, None)
    } else {
        parse_uv_transform(extensions)?
    };
    let uv_idx = ext_tc.or(slot_tex_coord).unwrap_or(0);
    if uv_idx > 1 {
        return Err(format!("unsupported glTF TEXCOORD_{uv_idx} (only 0 and 1 supported)"));
    }
    let uv_channel = if uv_idx == 1 {
        UvChannel::Uv1
    } else {
        UvChannel::Uv0
    };

    let key = ImageRoleKey {
        image_idx: img_idx,
        is_srgb,
        mip_kind,
        sampler,
    };

    if !decoded_images.contains_key(&key) {
        if decoded_images.len() >= budget.limits.max_textures {
            return Err(format!(
                "glTF unique texture-role count exceeds budget {}",
                budget.limits.max_textures
            ));
        }
        // Every role keeps level zero verbatim. Reuse it even when the next role
        // needs a different sampler, transfer function or mip filter.
        let img = if let Some((_, first)) = decoded_images.iter().find(|(k, _)| k.image_idx == img_idx) {
            let size = first.texture_descriptor.size;
            let len = size.width as usize * size.height as usize * 4;
            let base = first.data.as_deref().and_then(|data| data.get(..len)).ok_or("missing glTF base level")?;
            crate::codemod_gltf_pbr::mips_from_base(size.width, size.height, base, is_srgb, mip_kind, sampler)?
        } else {
            let raw = match pre_decoded {
                Some(raw) => raw,
                None => decode_gltf_image_raw(root, buffers, img_idx, parent_dir, &budget.limits, read_sibling)?,
            };
            build_mipmapped_gltf_image(&raw, is_srgb, mip_kind, sampler)?
        };
        let size = img.texture_descriptor.size;
        let base_bytes = size.width as usize * size.height as usize * 4;
        budget.texture_bytes = budget
            .texture_bytes
            .checked_add(base_bytes)
            .ok_or_else(|| "glTF decoded texture size overflow".to_owned())?;
        if budget.texture_bytes > budget.limits.max_total_texture_bytes {
            return Err(format!(
                "glTF cumulative decoded texture size {} exceeds budget {}",
                budget.texture_bytes, budget.limits.max_total_texture_bytes
            ));
        }
        decoded_images.insert(key, img);
    }

    Ok(Some(ResolvedTexSlot {
        key,
        uv_idx,
        uv_channel,
        uv_transform,
    }))
}

#[allow(clippy::too_many_arguments)]
fn build_material<F>(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    mat_idx: Option<usize>,
    parent_dir: &str,
    tint: Option<Rgb>,
    read_sibling: &F,
    decoded_images: &mut BTreeMap<ImageRoleKey, Image>,
    budget: &mut BuildBudget,
) -> Result<BuiltGltfMaterial, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    let tint_rgb = tint.unwrap_or(Rgb::new(1.0, 1.0, 1.0));
    let gltf_mat = match mat_idx {
        Some(idx) => Some(
            root.materials
                .get(idx)
                .ok_or_else(|| format!("glTF material index {idx} out of bounds"))?,
        ),
        None => None,
    };

    let pbr = gltf_mat.and_then(|m| m.pbr_metallic_roughness.as_ref());
    let base_factor = pbr.and_then(|p| p.base_color_factor).unwrap_or([1.0; 4]);
    if !base_factor.iter().all(|c| c.is_finite()) {
        return Err("glTF baseColorFactor has non-finite component".into());
    }
    let metallic = pbr
        .and_then(|p| p.metallic_factor)
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    let roughness = pbr
        .and_then(|p| p.roughness_factor)
        .unwrap_or(1.0)
        .clamp(0.04, 1.0);
    let emissive = gltf_mat
        .and_then(|m| m.emissive_factor)
        .unwrap_or([0.0; 3]);
    if !emissive.iter().all(|c| c.is_finite()) {
        return Err("glTF emissiveFactor has non-finite component".into());
    }
    let double_sided = gltf_mat.and_then(|m| m.double_sided).unwrap_or(false);
    let (alpha_mode, base_mip_kind) = match gltf_mat.and_then(|m| m.alpha_mode.as_deref()) {
        Some("MASK") => {
            let cutoff = gltf_mat
                .and_then(|m| m.alpha_cutoff)
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            let cutoff_u8 = (cutoff * 255.0).round().clamp(0.0, 255.0) as u8;
            (AlphaMode::Mask(cutoff), MipKind::AlphaMask { cutoff_u8 })
        }
        Some("BLEND") => (AlphaMode::Blend, MipKind::ColorSrgb),
        _ => (AlphaMode::Opaque, MipKind::ColorSrgb),
    };

    let base_slot = if let Some(tex_info) = pbr.and_then(|p| p.base_color_texture.as_ref()) {
        resolve_texture_slot(
            root,
            buffers,
            tex_info.index,
            tex_info.tex_coord,
            tex_info.extensions.as_ref(),
            true,
            base_mip_kind,
            parent_dir,
            read_sibling,
            decoded_images,
            budget,
        )?
    } else {
        None
    };

    let legacy = budget.limits.legacy_gltf_import;
    let normal_info = if legacy {
        None
    } else {
        gltf_mat.and_then(|m| m.normal_texture.as_ref())
    };
    let normal_scale = normal_info
        .and_then(|n| n.scale)
        .unwrap_or(1.0);
    if !normal_scale.is_finite() {
        return Err("glTF normalTexture.scale is non-finite".into());
    }
    let normal_slot = if let Some(tex_info) = normal_info {
        resolve_texture_slot(
            root,
            buffers,
            tex_info.index,
            tex_info.tex_coord,
            tex_info.extensions.as_ref(),
            false,
            MipKind::NormalMap,
            parent_dir,
            read_sibling,
            decoded_images,
            budget,
        )?
    } else {
        None
    };

    let mr_slot = if !legacy {
        if let Some(tex_info) = pbr.and_then(|p| p.metallic_roughness_texture.as_ref()) {
            resolve_texture_slot(
                root,
                buffers,
                tex_info.index,
                tex_info.tex_coord,
                tex_info.extensions.as_ref(),
                false,
                MipKind::LinearData,
                parent_dir,
                read_sibling,
                decoded_images,
                budget,
            )?
        } else {
            None
        }
    } else {
        None
    };

    let occ_info = if legacy {
        None
    } else {
        gltf_mat.and_then(|m| m.occlusion_texture.as_ref())
    };
    let raw_occlusion_strength = occ_info.and_then(|o| o.strength).unwrap_or(1.0);
    if !raw_occlusion_strength.is_finite() {
        return Err("glTF occlusionTexture.strength is non-finite".into());
    }
    let occlusion_strength = raw_occlusion_strength.clamp(0.0, 1.0);
    let occlusion_slot = if let Some(tex_info) = occ_info {
        resolve_texture_slot(
            root,
            buffers,
            tex_info.index,
            tex_info.tex_coord,
            tex_info.extensions.as_ref(),
            false,
            MipKind::LinearData,
            parent_dir,
            read_sibling,
            decoded_images,
            budget,
        )?
    } else {
        None
    };

    let emissive_slot = if !legacy {
        if let Some(tex_info) = gltf_mat.and_then(|m| m.emissive_texture.as_ref()) {
            resolve_texture_slot(
                root,
                buffers,
                tex_info.index,
                tex_info.tex_coord,
                tex_info.extensions.as_ref(),
                true,
                MipKind::ColorSrgb,
                parent_dir,
                read_sibling,
                decoded_images,
                budget,
            )?
        } else {
            None
        }
    } else {
        None
    };

    let base_uv_transform = base_slot
        .as_ref()
        .map_or(Affine2::IDENTITY, |s| s.uv_transform);

    let mut extra_flags: u32 = 0;
    let mut uniform = CodemodPbrUniform::default();
    if let Some(ref s) = normal_slot {
        if s.uv_transform != base_uv_transform || (normal_scale - 1.0).abs() > 1e-5 {
            extra_flags |= 1;
        }
        let (u0, u1) = CodemodPbrUniform::pack_slot(s.uv_transform, s.uv_idx as u32);
        uniform.normal_uv0 = u0;
        uniform.normal_uv1 = u1;
    }
    if let Some(ref s) = mr_slot {
        if s.uv_transform != base_uv_transform {
            extra_flags |= 2;
        }
        let (u0, u1) = CodemodPbrUniform::pack_slot(s.uv_transform, s.uv_idx as u32);
        uniform.mr_uv0 = u0;
        uniform.mr_uv1 = u1;
    }
    if let Some(ref s) = occlusion_slot {
        if s.uv_transform != base_uv_transform || (occlusion_strength - 1.0).abs() > 1e-5 {
            extra_flags |= 4;
        }
        let (u0, u1) = CodemodPbrUniform::pack_slot(s.uv_transform, s.uv_idx as u32);
        uniform.occlusion_uv0 = u0;
        uniform.occlusion_uv1 = u1;
    }
    if let Some(ref s) = emissive_slot {
        if s.uv_transform != base_uv_transform {
            extra_flags |= 8;
        }
        let (u0, u1) = CodemodPbrUniform::pack_slot(s.uv_transform, s.uv_idx as u32);
        uniform.emissive_uv0 = u0;
        uniform.emissive_uv1 = u1;
    }
    uniform.scalars = Vec4::new(normal_scale, occlusion_strength, extra_flags as f32, 0.0);
    let pbr_ext = (extra_flags != 0).then_some(CodemodPbrExt {
        params: uniform,
        paint_kw: None,
        facing_light: false,
    });

    let mat = StandardMaterial {
        base_color: Color::LinearRgba(LinearRgba::new(
            (base_factor[0] * tint_rgb.r).max(0.0),
            (base_factor[1] * tint_rgb.g).max(0.0),
            (base_factor[2] * tint_rgb.b).max(0.0),
            base_factor[3].clamp(0.0, 1.0),
        )),
        base_color_channel: base_slot.as_ref().map_or(UvChannel::Uv0, |s| s.uv_channel.clone()),
        metallic,
        perceptual_roughness: roughness,
        metallic_roughness_channel: mr_slot.as_ref().map_or(UvChannel::Uv0, |s| s.uv_channel.clone()),
        normal_map_channel: normal_slot.as_ref().map_or(UvChannel::Uv0, |s| s.uv_channel.clone()),
        occlusion_channel: occlusion_slot.as_ref().map_or(UvChannel::Uv0, |s| s.uv_channel.clone()),
        emissive: LinearRgba::rgb(
            (emissive[0] * tint_rgb.r).max(0.0),
            (emissive[1] * tint_rgb.g).max(0.0),
            (emissive[2] * tint_rgb.b).max(0.0),
        ),
        emissive_channel: emissive_slot.as_ref().map_or(UvChannel::Uv0, |s| s.uv_channel.clone()),
        uv_transform: base_uv_transform,
        alpha_mode,
        double_sided,
        cull_mode: if double_sided {
            None
        } else {
            Some(bevy::render::render_resource::Face::Back)
        },
        ..default()
    };

    Ok(BuiltGltfMaterial {
        material_name: gltf_mat.and_then(|m| m.name.clone()),
        material: mat,
        pbr_ext,
        base_color_image: base_slot.as_ref().map(|s| s.key),
        normal_image: normal_slot.as_ref().map(|s| s.key),
        metallic_roughness_image: mr_slot.as_ref().map(|s| s.key),
        occlusion_image: occlusion_slot.as_ref().map(|s| s.key),
        emissive_image: emissive_slot.as_ref().map(|s| s.key),
        normal_uv_channel: normal_slot.as_ref().map_or(0, |s| s.uv_idx),
        normal_uv_transform: normal_slot
            .as_ref()
            .map_or(Affine2::IDENTITY, |s| s.uv_transform),
    })
}

fn decode_gltf_image_raw<F>(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    img_idx: usize,
    parent_dir: &str,
    limits: &CodeModAssetBudget,
    read_sibling: &F,
) -> Result<DecodedRawRgba, String>
where
    F: Fn(&str, &[&str]) -> Result<Vec<u8>, String>,
{
    let img = root
        .images
        .get(img_idx)
        .ok_or_else(|| format!("glTF image index {img_idx} out of bounds"))?;
    let bytes: Cow<'_, [u8]> = if let Some(bv_idx) = img.buffer_view {
        let slice = buffer_view_slice(root, buffers, bv_idx)?;
        if slice.len() > limits.max_file_bytes {
            return Err("glTF embedded image exceeds size budget".into());
        }
        Cow::Borrowed(slice)
    } else if let Some(uri) = &img.uri {
        Cow::Owned(load_uri_bytes(
            uri,
            parent_dir,
            &[".png", ".dds", ".ktx2"],
            limits.max_file_bytes,
            read_sibling,
        )?)
    } else {
        return Err(format!("glTF image {img_idx} has neither bufferView nor uri"));
    };

    if let Some(mime) = img.mime_type.as_deref() {
        if !matches!(mime, "image/png" | "image/ktx2" | "image/vnd-ms.dds" | "image/dds") {
            return Err(format!(
                "unsupported glTF image mimeType {mime:?} (supported: PNG, KTX2, DDS)"
            ));
        }
    }

    if bytes.starts_with(b"DDS ") {
        let (width, height, rgba) =
            nvf_assets::texture::decode_dds_rgba8(&bytes, limits.max_texture_dim)?;
        return Ok(DecodedRawRgba {
            width,
            height,
            rgba,
        });
    }
    if bytes.starts_with(KTX2_MAGIC) {
        return decode_bounded_ktx2_rgba(&bytes, limits.max_texture_dim);
    }

    decode_bounded_png_rgba(&bytes, limits.max_texture_dim)
}

/// 12-byte KTX2 file identifier (`\xABKTX 20\xBB\r\n\x1A\n`).
const KTX2_MAGIC: &[u8; 12] = b"\xABKTX 20\xBB\r\n\x1A\n";
const VK_FORMAT_R8G8B8A8_UNORM: u32 = 37;
const VK_FORMAT_R8G8B8A8_SRGB: u32 = 43;

/// Validate a KTX2 header and decode uncompressed RGBA8 level-0 data cleanly within
/// `max_texture_dim`. Rejects truncated headers, zero/oversized dimensions, or
/// unsupported supercompressed formats without panicking.
pub(crate) fn decode_bounded_ktx2_rgba(
    bytes: &[u8],
    max_texture_dim: u32,
) -> Result<DecodedRawRgba, String> {
    // 80-byte KTX2 header + at least one 24-byte level index entry = 104 bytes.
    if bytes.len() < 104 || !bytes.starts_with(KTX2_MAGIC) {
        return Err("glTF KTX2 header is truncated or invalid".into());
    }
    let read_u32 = |off: usize| -> u32 {
        u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };
    let read_u64 = |off: usize| -> u64 {
        u64::from_le_bytes([
            bytes[off],
            bytes[off + 1],
            bytes[off + 2],
            bytes[off + 3],
            bytes[off + 4],
            bytes[off + 5],
            bytes[off + 6],
            bytes[off + 7],
        ])
    };
    let vk_format = read_u32(12);
    let width = read_u32(20);
    let height = read_u32(24);
    let supercompression = read_u32(44);
    if width == 0 || height == 0 || width > max_texture_dim || height > max_texture_dim {
        return Err(format!(
            "glTF KTX2 texture {width}x{height} exceeds {max_texture_dim}x{max_texture_dim} budget"
        ));
    }
    if supercompression != 0 {
        return Err(format!(
            "glTF KTX2 supercompression scheme {supercompression} requires offline transcode or DDS/RGBA8 KTX2"
        ));
    }
    if vk_format != VK_FORMAT_R8G8B8A8_UNORM && vk_format != VK_FORMAT_R8G8B8A8_SRGB {
        return Err(format!(
            "glTF KTX2 vkFormat {vk_format} is unsupported (expected R8G8B8A8_UNORM=37 or R8G8B8A8_SRGB=43)"
        ));
    }
    let byte_offset = read_u64(80) as usize;
    let byte_length = read_u64(88) as usize;
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "glTF KTX2 pixel byte size overflow".to_owned())?;
    if byte_length < expected {
        return Err(format!(
            "glTF KTX2 level-0 byteLength {byte_length} < expected {expected}"
        ));
    }
    let end = byte_offset
        .checked_add(expected)
        .ok_or_else(|| "glTF KTX2 level-0 offset overflow".to_owned())?;
    if end > bytes.len() {
        return Err("glTF KTX2 level-0 payload exceeds file length".into());
    }
    Ok(DecodedRawRgba {
        width,
        height,
        rgba: bytes[byte_offset..end].to_vec(),
    })
}

fn decode_bounded_png_rgba(bytes: &[u8], max_texture_dim: u32) -> Result<DecodedRawRgba, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("glTF PNG header decode failed: {e}"))?;
    let hdr = reader.info();
    if hdr.width == 0
        || hdr.height == 0
        || hdr.width > max_texture_dim
        || hdr.height > max_texture_dim
    {
        return Err(format!(
            "glTF texture {}x{} exceeds {}x{} budget",
            hdr.width, hdr.height, max_texture_dim, max_texture_dim
        ));
    }
    let out_size = reader
        .output_buffer_size()
        .ok_or_else(|| "glTF PNG output size overflow".to_owned())?;
    let mut buf = vec![0_u8; out_size];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("glTF PNG decode failed: {e}"))?;
    if info.width == 0
        || info.height == 0
        || info.width > max_texture_dim
        || info.height > max_texture_dim
    {
        return Err(format!(
            "glTF decoded PNG frame {}x{} exceeds {}x{} budget",
            info.width, info.height, max_texture_dim, max_texture_dim
        ));
    }
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        png::ColorType::Grayscale => buf[..info.buffer_size()]
            .iter()
            .flat_map(|&g| [g, g, g, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => buf[..info.buffer_size()]
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|c| [c[0], c[0], c[0], c[1]])
            .collect(),
        other => return Err(format!("unsupported glTF PNG color type {other:?}")),
    };
    let expected = (info.width as usize)
        .checked_mul(info.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "glTF PNG pixel count overflow".to_owned())?;
    if rgba.len() != expected {
        return Err(format!(
            "glTF decoded PNG length {} does not match {}x{} RGBA8",
            rgba.len(),
            info.width,
            info.height
        ));
    }
    Ok(DecodedRawRgba {
        width: info.width,
        height: info.height,
        rgba,
    })
}

fn buffer_view_slice<'a>(
    root: &GltfRoot,
    buffers: &'a [Cow<'_, [u8]>],
    bv_idx: usize,
) -> Result<&'a [u8], String> {
    let bv = root
        .buffer_views
        .get(bv_idx)
        .ok_or_else(|| format!("glTF bufferView {bv_idx} out of bounds"))?;
    let buf = buffers
        .get(bv.buffer)
        .ok_or_else(|| format!("glTF buffer {} out of bounds", bv.buffer))?;
    let end = bv
        .byte_offset
        .checked_add(bv.byte_length)
        .ok_or_else(|| "glTF bufferView offset overflow".to_owned())?;
    if end > buf.len() {
        return Err(format!("glTF bufferView {bv_idx} exceeds buffer length"));
    }
    Ok(&buf[bv.byte_offset..end])
}

fn accessor_layout<'a>(
    root: &'a GltfRoot,
    buffers: &'a [Cow<'_, [u8]>],
    acc_idx: usize,
    elem_size: usize,
    max_count: usize,
) -> Result<(&'a GltfAccessor, &'a [u8], usize), String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF accessor {acc_idx} out of bounds"))?;
    if acc.count > max_count {
        return Err(format!(
            "glTF accessor {acc_idx} count {} exceeds remaining budget {max_count}",
            acc.count
        ));
    }
    let bv_idx = acc
        .buffer_view
        .ok_or_else(|| format!("glTF accessor {acc_idx} has no bufferView"))?;
    let bv = root
        .buffer_views
        .get(bv_idx)
        .ok_or_else(|| format!("glTF bufferView {bv_idx} out of bounds"))?;
    let slice = buffer_view_slice(root, buffers, bv_idx)?;
    let stride = bv.byte_stride.unwrap_or(elem_size);
    if stride < elem_size {
        return Err(format!("glTF bufferView {bv_idx} stride < element size"));
    }
    if acc.count > 0 {
        let last_end = acc
            .byte_offset
            .checked_add((acc.count - 1).checked_mul(stride).ok_or("stride overflow")?)
            .and_then(|v| v.checked_add(elem_size))
            .ok_or("accessor bounds overflow")?;
        if last_end > slice.len() {
            return Err(format!("glTF accessor {acc_idx} exceeds bufferView bounds"));
        }
    }
    Ok((acc, slice, stride))
}

fn read_vec3_f32(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<[f32; 3]>, String> {
    let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 12, max_count)?;
    if acc.accessor_type != "VEC3" || acc.component_type != COMP_F32 {
        return Err(format!(
            "glTF accessor {acc_idx}: expected VEC3 f32, got {} ({})",
            acc.accessor_type, acc.component_type
        ));
    }
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let off = acc.byte_offset + i * stride;
        let v = [
            f32::from_le_bytes(slice[off..off + 4].try_into().unwrap()),
            f32::from_le_bytes(slice[off + 4..off + 8].try_into().unwrap()),
            f32::from_le_bytes(slice[off + 8..off + 12].try_into().unwrap()),
        ];
        if !v.iter().all(|c| c.is_finite()) {
            return Err(format!("glTF accessor {acc_idx} contains non-finite vertex data"));
        }
        out.push(v);
    }
    Ok(out)
}

fn read_vec2_f32(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<[f32; 2]>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF accessor {acc_idx} out of bounds"))?;
    if acc.accessor_type != "VEC2" {
        return Err(format!("glTF UV accessor {acc_idx}: expected VEC2"));
    }
    match acc.component_type {
        COMP_F32 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 8, max_count)?;
            let mut out = Vec::with_capacity(acc.count);
            for i in 0..acc.count {
                let off = acc.byte_offset + i * stride;
                let u = f32::from_le_bytes(slice[off..off + 4].try_into().unwrap());
                let v = f32::from_le_bytes(slice[off + 4..off + 8].try_into().unwrap());
                if !u.is_finite() || !v.is_finite() {
                    return Err("glTF UV contains non-finite float".into());
                }
                out.push([u, v]);
            }
            Ok(out)
        }
        COMP_U8 if acc.normalized => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 2, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    [slice[off] as f32 / 255.0, slice[off + 1] as f32 / 255.0]
                })
                .collect())
        }
        COMP_U16 if acc.normalized => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 4, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    let u = u16::from_le_bytes(slice[off..off + 2].try_into().unwrap());
                    let v = u16::from_le_bytes(slice[off + 2..off + 4].try_into().unwrap());
                    [u as f32 / 65535.0, v as f32 / 65535.0]
                })
                .collect())
        }
        other => Err(format!("unsupported glTF UV componentType {other}")),
    }
}

fn read_color_rgba_f32(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<[f32; 4]>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF accessor {acc_idx} out of bounds"))?;
    let comps = match acc.accessor_type.as_str() {
        "VEC3" => 3,
        "VEC4" => 4,
        _ => return Err(format!("glTF COLOR_0 accessor {acc_idx}: expected VEC3/VEC4")),
    };
    let comp_bytes = match acc.component_type {
        COMP_F32 => 4,
        COMP_U16 => 2,
        COMP_U8 => 1,
        other => return Err(format!("unsupported glTF COLOR_0 componentType {other}")),
    };
    let (acc, slice, stride) =
        accessor_layout(root, buffers, acc_idx, comps * comp_bytes, max_count)?;
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let off = acc.byte_offset + i * stride;
        let mut rgba = [1.0_f32; 4];
        for (c, slot) in rgba.iter_mut().take(comps).enumerate() {
            let co = off + c * comp_bytes;
            let val = match acc.component_type {
                COMP_F32 => f32::from_le_bytes(slice[co..co + 4].try_into().unwrap()),
                COMP_U16 => {
                    u16::from_le_bytes(slice[co..co + 2].try_into().unwrap()) as f32 / 65535.0
                }
                COMP_U8 => slice[co] as f32 / 255.0,
                _ => 1.0,
            };
            if !val.is_finite() {
                return Err("glTF COLOR_0 contains non-finite value".into());
            }
            *slot = val;
        }
        out.push(rgba);
    }
    Ok(out)
}

fn read_indices(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<u32>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF index accessor {acc_idx} out of bounds"))?;
    if acc.accessor_type != "SCALAR" {
        return Err("glTF index accessor must be SCALAR".into());
    }
    match acc.component_type {
        COMP_U8 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 1, max_count)?;
            Ok((0..acc.count)
                .map(|i| u32::from(slice[acc.byte_offset + i * stride]))
                .collect())
        }
        COMP_U16 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 2, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    u32::from(u16::from_le_bytes(slice[off..off + 2].try_into().unwrap()))
                })
                .collect())
        }
        COMP_U32 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 4, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    u32::from_le_bytes(slice[off..off + 4].try_into().unwrap())
                })
                .collect())
        }
        COMP_I8 | COMP_I16 | COMP_F32 => {
            Err("glTF index accessor must use unsigned integer componentType".into())
        }
        other => Err(format!("unsupported glTF index componentType {other}")),
    }
}

fn compute_smooth_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut accum = vec![Vec3::ZERO; positions.len()];
    for tri in indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let p0 = Vec3::from_array(positions[i0]);
        let p1 = Vec3::from_array(positions[i1]);
        let p2 = Vec3::from_array(positions[i2]);
        let n = (p1 - p0).cross(p2 - p0);
        accum[i0] += n;
        accum[i1] += n;
        accum[i2] += n;
    }
    accum
        .into_iter()
        .map(|n| n.normalize_or(Vec3::Y).to_array())
        .collect()
}

fn parse_gltf_skins(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    limits: &CodeModAssetBudget,
) -> Result<Vec<ParsedGltfSkin>, String> {
    if root.skins.len() > limits.max_skins {
        return Err(format!(
            "glTF skin count {} exceeds budget {}",
            root.skins.len(),
            limits.max_skins
        ));
    }
    let mut out = Vec::with_capacity(root.skins.len());
    for (skin_idx, skin) in root.skins.iter().enumerate() {
        if skin.joints.is_empty() || skin.joints.len() > limits.max_joints {
            return Err(format!(
                "glTF skin {skin_idx} joint count {} outside 1..={}",
                skin.joints.len(),
                limits.max_joints
            ));
        }
        for &joint_node in &skin.joints {
            if joint_node >= root.nodes.len() {
                return Err(format!(
                    "glTF skin {skin_idx} joint node index {joint_node} out of bounds"
                ));
            }
        }
        if let Some(skel) = skin.skeleton {
            if skel >= root.nodes.len() {
                return Err(format!(
                    "glTF skin {skin_idx} skeleton node index {skel} out of bounds"
                ));
            }
        }
        let inverse_bind_matrices = match skin.inverse_bind_matrices {
            Some(acc_idx) => {
                let mats = read_mat4_f32(root, buffers, acc_idx, skin.joints.len())?;
                if mats.len() != skin.joints.len() {
                    return Err(format!(
                        "glTF skin {skin_idx} inverseBindMatrices count {} != joints count {}",
                        mats.len(),
                        skin.joints.len()
                    ));
                }
                mats
            }
            None => vec![Mat4::IDENTITY; skin.joints.len()],
        };
        out.push(ParsedGltfSkin {
            joints: skin.joints.clone(),
            inverse_bind_matrices,
            skeleton: skin.skeleton,
        });
    }
    Ok(out)
}

fn parse_gltf_animations(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    limits: &CodeModAssetBudget,
) -> Result<Vec<ParsedGltfAnimation>, String> {
    if root.animations.len() > limits.max_animations {
        return Err(format!(
            "glTF animation count {} exceeds budget {}",
            root.animations.len(),
            limits.max_animations
        ));
    }
    let mut total_channels: usize = 0;
    let mut total_keyframes: usize = 0;
    let mut out = Vec::with_capacity(root.animations.len());

    for (anim_idx, anim) in root.animations.iter().enumerate() {
        let name = anim
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("clip_{anim_idx}"));
        let mut channels = Vec::new();
        let mut duration: f32 = 0.0;

        for ch in &anim.channels {
            let Some(target_node) = ch.target.node else {
                continue;
            };
            if target_node >= root.nodes.len() {
                return Err(format!(
                    "glTF animation {name:?} target node {target_node} out of bounds"
                ));
            }
            if !matches!(
                ch.target.path.as_str(),
                "translation" | "rotation" | "scale" | "weights"
            ) {
                continue;
            }
            total_channels += 1;
            if total_channels > limits.max_anim_channels {
                return Err(format!(
                    "glTF animation channel count exceeds budget {}",
                    limits.max_anim_channels
                ));
            }
            let sampler = anim.samplers.get(ch.sampler).ok_or_else(|| {
                format!(
                    "glTF animation {name:?} sampler index {} out of bounds",
                    ch.sampler
                )
            })?;
            let interpolation = match sampler.interpolation.as_deref().unwrap_or("LINEAR") {
                "STEP" => ParsedGltfInterpolation::Step,
                "LINEAR" => ParsedGltfInterpolation::Linear,
                "CUBICSPLINE" => ParsedGltfInterpolation::CubicSpline,
                other => {
                    return Err(format!(
                        "unsupported glTF animation interpolation {other:?}"
                    ))
                }
            };
            let remaining_kf = limits.max_keyframes.saturating_sub(total_keyframes);
            let timestamps = read_scalar_f32(root, buffers, sampler.input, remaining_kf)?;
            if timestamps.is_empty() {
                return Err(format!("glTF animation {name:?} channel has 0 keyframes"));
            }
            for i in 0..timestamps.len() {
                if timestamps[i] < 0.0 {
                    return Err(format!(
                        "glTF animation {name:?} has negative keyframe timestamp"
                    ));
                }
                if i > 0 && timestamps[i] < timestamps[i - 1] {
                    return Err(format!(
                        "glTF animation {name:?} timestamps must be non-decreasing"
                    ));
                }
            }
            total_keyframes += timestamps.len();
            if let Some(&last_t) = timestamps.last() {
                duration = duration.max(last_t);
            }
            let expected_out = match interpolation {
                ParsedGltfInterpolation::CubicSpline => timestamps
                    .len()
                    .checked_mul(3)
                    .ok_or_else(|| "glTF animation keyframe count overflow".to_owned())?,
                ParsedGltfInterpolation::Step | ParsedGltfInterpolation::Linear => timestamps.len(),
            };
            let track = match ch.target.path.as_str() {
                "weights" => {
                    if interpolation == ParsedGltfInterpolation::CubicSpline {
                        return Err("cubic morph tracks unsupported".into());
                    }
                    let width = root.nodes[target_node]
                        .mesh
                        .and_then(|i| root.meshes.get(i))
                        .and_then(|m| m.primitives.first())
                        .map_or(0, |p| p.targets.len());
                    if !(1..=64).contains(&width) {
                        return Err("weights track without valid morph targets".into());
                    }
                    let count = expected_out
                        .checked_mul(width)
                        .ok_or("weight count overflow")?;
                    total_keyframes = total_keyframes.saturating_add(count - expected_out);
                    if total_keyframes > limits.max_keyframes {
                        return Err("morph keyframe budget exceeded".into());
                    }
                    let values = read_scalar_f32(root, buffers, sampler.output, count)?;
                    validate_morph_weights(&values, count)?;
                    ParsedGltfAnimTrack::Weights { width, values }
                }
                "translation" => {
                    let vals = read_vec3_f32(root, buffers, sampler.output, expected_out)?;
                    if vals.len() != expected_out {
                        return Err(format!(
                            "glTF animation {name:?} translation output count {} != expected {expected_out}",
                            vals.len()
                        ));
                    }
                    ParsedGltfAnimTrack::Translation(vals)
                }
                "scale" => {
                    let vals = read_vec3_f32(root, buffers, sampler.output, expected_out)?;
                    if vals.len() != expected_out {
                        return Err(format!(
                            "glTF animation {name:?} scale output count {} != expected {expected_out}",
                            vals.len()
                        ));
                    }
                    ParsedGltfAnimTrack::Scale(vals)
                }
                "rotation" => {
                    let vals = read_vec4_f32(root, buffers, sampler.output, expected_out)?;
                    if vals.len() != expected_out {
                        return Err(format!(
                            "glTF animation {name:?} rotation output count {} != expected {expected_out}",
                            vals.len()
                        ));
                    }
                    ParsedGltfAnimTrack::Rotation(vals)
                }
                _ => unreachable!(),
            };
            channels.push(ParsedGltfAnimChannel {
                target_node,
                interpolation,
                timestamps,
                track,
            });
        }
        out.push(ParsedGltfAnimation {
            name,
            duration,
            channels,
        });
    }
    Ok(out)
}

fn read_joints_u16x4(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
    max_joint_exclusive: usize,
) -> Result<Vec<[u16; 4]>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF JOINTS_0 accessor {acc_idx} out of bounds"))?;
    if acc.accessor_type != "VEC4" {
        return Err(format!(
            "glTF JOINTS_0 accessor {acc_idx}: expected VEC4, got {}",
            acc.accessor_type
        ));
    }
    let out = match acc.component_type {
        COMP_U8 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 4, max_count)?;
            let mut v = Vec::with_capacity(acc.count);
            for i in 0..acc.count {
                let off = acc.byte_offset + i * stride;
                let j = [
                    u16::from(slice[off]),
                    u16::from(slice[off + 1]),
                    u16::from(slice[off + 2]),
                    u16::from(slice[off + 3]),
                ];
                v.push(j);
            }
            v
        }
        COMP_U16 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 8, max_count)?;
            let mut v = Vec::with_capacity(acc.count);
            for i in 0..acc.count {
                let off = acc.byte_offset + i * stride;
                let j = [
                    u16::from_le_bytes(slice[off..off + 2].try_into().unwrap()),
                    u16::from_le_bytes(slice[off + 2..off + 4].try_into().unwrap()),
                    u16::from_le_bytes(slice[off + 4..off + 6].try_into().unwrap()),
                    u16::from_le_bytes(slice[off + 6..off + 8].try_into().unwrap()),
                ];
                v.push(j);
            }
            v
        }
        other => {
            return Err(format!(
                "unsupported glTF JOINTS_0 componentType {other} (expected u8 or u16)"
            ))
        }
    };
    for joints in &out {
        for &j in joints {
            if usize::from(j) >= max_joint_exclusive {
                return Err(format!(
                    "glTF JOINTS_0 index {j} out of bounds for skin with {max_joint_exclusive} joints"
                ));
            }
        }
    }
    Ok(out)
}

fn read_weights_f32x4(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<[f32; 4]>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF WEIGHTS_0 accessor {acc_idx} out of bounds"))?;
    if acc.accessor_type != "VEC4" {
        return Err(format!(
            "glTF WEIGHTS_0 accessor {acc_idx}: expected VEC4, got {}",
            acc.accessor_type
        ));
    }
    let raw = match acc.component_type {
        COMP_F32 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 16, max_count)?;
            let mut v = Vec::with_capacity(acc.count);
            for i in 0..acc.count {
                let off = acc.byte_offset + i * stride;
                let w = [
                    f32::from_le_bytes(slice[off..off + 4].try_into().unwrap()),
                    f32::from_le_bytes(slice[off + 4..off + 8].try_into().unwrap()),
                    f32::from_le_bytes(slice[off + 8..off + 12].try_into().unwrap()),
                    f32::from_le_bytes(slice[off + 12..off + 16].try_into().unwrap()),
                ];
                if !w.iter().all(|c| c.is_finite()) {
                    return Err("glTF WEIGHTS_0 contains non-finite float".into());
                }
                v.push(w);
            }
            v
        }
        COMP_U8 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 4, max_count)?;
            (0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    [
                        slice[off] as f32 / 255.0,
                        slice[off + 1] as f32 / 255.0,
                        slice[off + 2] as f32 / 255.0,
                        slice[off + 3] as f32 / 255.0,
                    ]
                })
                .collect()
        }
        COMP_U16 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 8, max_count)?;
            (0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    [
                        u16::from_le_bytes(slice[off..off + 2].try_into().unwrap()) as f32 / 65535.0,
                        u16::from_le_bytes(slice[off + 2..off + 4].try_into().unwrap()) as f32 / 65535.0,
                        u16::from_le_bytes(slice[off + 4..off + 6].try_into().unwrap()) as f32 / 65535.0,
                        u16::from_le_bytes(slice[off + 6..off + 8].try_into().unwrap()) as f32 / 65535.0,
                    ]
                })
                .collect()
        }
        other => {
            return Err(format!(
                "unsupported glTF WEIGHTS_0 componentType {other} (expected f32, u8, or u16)"
            ))
        }
    };
    Ok(raw
        .into_iter()
        .map(|w| {
            let clamped = [w[0].max(0.0), w[1].max(0.0), w[2].max(0.0), w[3].max(0.0)];
            let sum = clamped[0] + clamped[1] + clamped[2] + clamped[3];
            if sum > 1e-6 {
                let inv = sum.recip();
                [
                    clamped[0] * inv,
                    clamped[1] * inv,
                    clamped[2] * inv,
                    clamped[3] * inv,
                ]
            } else {
                [1.0, 0.0, 0.0, 0.0]
            }
        })
        .collect())
}

fn read_mat4_f32(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<Mat4>, String> {
    let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 64, max_count)?;
    if acc.accessor_type != "MAT4" || acc.component_type != COMP_F32 {
        return Err(format!(
            "glTF accessor {acc_idx}: expected MAT4 f32, got {} ({})",
            acc.accessor_type, acc.component_type
        ));
    }
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let off = acc.byte_offset + i * stride;
        let mut cols = [0.0_f32; 16];
        for (k, slot) in cols.iter_mut().enumerate() {
            let fo = off + k * 4;
            let v = f32::from_le_bytes(slice[fo..fo + 4].try_into().unwrap());
            if !v.is_finite() {
                return Err(format!("glTF MAT4 accessor {acc_idx} contains non-finite float"));
            }
            *slot = v;
        }
        out.push(Mat4::from_cols_array(&cols));
    }
    Ok(out)
}

fn read_scalar_f32(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<f32>, String> {
    let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 4, max_count)?;
    if acc.accessor_type != "SCALAR" || acc.component_type != COMP_F32 {
        return Err(format!(
            "glTF accessor {acc_idx}: expected SCALAR f32, got {} ({})",
            acc.accessor_type, acc.component_type
        ));
    }
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let off = acc.byte_offset + i * stride;
        let v = f32::from_le_bytes(slice[off..off + 4].try_into().unwrap());
        if !v.is_finite() {
            return Err(format!("glTF SCALAR accessor {acc_idx} contains non-finite float"));
        }
        out.push(v);
    }
    Ok(out)
}

fn read_vec4_f32(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    acc_idx: usize,
    max_count: usize,
) -> Result<Vec<[f32; 4]>, String> {
    let acc = root
        .accessors
        .get(acc_idx)
        .ok_or_else(|| format!("glTF VEC4 accessor {acc_idx} out of bounds"))?;
    if acc.accessor_type != "VEC4" {
        return Err(format!(
            "glTF accessor {acc_idx}: expected VEC4, got {}",
            acc.accessor_type
        ));
    }
    match acc.component_type {
        COMP_F32 => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 16, max_count)?;
            let mut out = Vec::with_capacity(acc.count);
            for i in 0..acc.count {
                let off = acc.byte_offset + i * stride;
                let v = [
                    f32::from_le_bytes(slice[off..off + 4].try_into().unwrap()),
                    f32::from_le_bytes(slice[off + 4..off + 8].try_into().unwrap()),
                    f32::from_le_bytes(slice[off + 8..off + 12].try_into().unwrap()),
                    f32::from_le_bytes(slice[off + 12..off + 16].try_into().unwrap()),
                ];
                if !v.iter().all(|c| c.is_finite()) {
                    return Err(format!("glTF VEC4 accessor {acc_idx} contains non-finite float"));
                }
                out.push(v);
            }
            Ok(out)
        }
        COMP_I8 if acc.normalized => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 4, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    [
                        ((slice[off] as i8) as f32 / 127.0).max(-1.0),
                        ((slice[off + 1] as i8) as f32 / 127.0).max(-1.0),
                        ((slice[off + 2] as i8) as f32 / 127.0).max(-1.0),
                        ((slice[off + 3] as i8) as f32 / 127.0).max(-1.0),
                    ]
                })
                .collect())
        }
        COMP_U8 if acc.normalized => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 4, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    [
                        slice[off] as f32 / 255.0,
                        slice[off + 1] as f32 / 255.0,
                        slice[off + 2] as f32 / 255.0,
                        slice[off + 3] as f32 / 255.0,
                    ]
                })
                .collect())
        }
        COMP_I16 if acc.normalized => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 8, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    let r = |o: usize| {
                        (i16::from_le_bytes(slice[o..o + 2].try_into().unwrap()) as f32 / 32767.0)
                            .max(-1.0)
                    };
                    [r(off), r(off + 2), r(off + 4), r(off + 6)]
                })
                .collect())
        }
        COMP_U16 if acc.normalized => {
            let (acc, slice, stride) = accessor_layout(root, buffers, acc_idx, 8, max_count)?;
            Ok((0..acc.count)
                .map(|i| {
                    let off = acc.byte_offset + i * stride;
                    let r = |o: usize| {
                        u16::from_le_bytes(slice[o..o + 2].try_into().unwrap()) as f32 / 65535.0
                    };
                    [r(off), r(off + 2), r(off + 4), r(off + 6)]
                })
                .collect())
        }
        other => Err(format!("unsupported glTF VEC4 componentType {other}")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn rest_bounds_follow_nodes_and_joints_and_put_model_up_on_z() {
        fn asset(skin: Option<usize>) -> ParsedGltfAsset {
            // Three corners: 2 across, 4 up, 6 towards the viewer.
            let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32, 0., 0.], [2., 4., 0.], [0., 0., 6.]]);
            mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 3]));
            mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, VertexAttributeValues::Float32x4(vec![[1., 0., 0., 0.]; 3]));
            let part = ParsedGltfPrimitive {
                far_mesh: None,
                far_accessor: None,
                mesh,
                morphs: None,
                material_name: None,
                material: StandardMaterial::default(),
                pbr_ext: None,
                base_color_image_idx: None,
                base_color_image: None,
                normal_image: None,
                metallic_roughness_image: None,
                occlusion_image: None,
                emissive_image: None,
            };
            let node = |node_index, at, skin, primitives| ParsedGltfNode {
                node_index,
                name: None,
                transform: Transform::from_translation(at),
                skin,
                primitives,
                children: Vec::new(),
            };
            ParsedGltfAsset {
                roots: vec![
                    node(0, Vec3::new(10., 0., 0.), skin, vec![part]),
                    node(1, Vec3::new(0., 100., 0.), None, Vec::new()),
                ],
                images: BTreeMap::new(),
                skins: vec![ParsedGltfSkin { joints: vec![1], inverse_bind_matrices: vec![Mat4::IDENTITY], skeleton: None }],
                animations: Vec::new(),
                total_vertices: 3,
                total_indices: 0,
                total_primitives: 1,
            }
        }
        // Unskinned: the mesh's own node places it.
        assert_eq!(rest_bounds(&asset(None)), Some((Vec3::new(10., -6., 0.), Vec3::new(12., 0., 4.))));
        // Skinned: the joint places it, not the mesh's node.
        assert_eq!(rest_bounds(&asset(Some(0))), Some((Vec3::new(0., -6., 100.), Vec3::new(2., 0., 104.))));
        // Points far out count neither in a triangle without area nor in none.
        let mut far = asset(Some(0));
        let mesh = &mut far.roots[0].primitives[0].mesh;
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32, 0., 0.], [2., 4., 0.], [0., 0., 6.], [-300., -20., 450.], [300., 260., -250.]]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 5]));
        mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, VertexAttributeValues::Float32x4(vec![[1., 0., 0., 0.]; 5]));
        mesh.insert_indices(Indices::U32(vec![0, 1, 2, 3, 3, 3]));
        assert_eq!(rest_bounds(&far), rest_bounds(&asset(Some(0))));
        // With nothing but points, they are the extent.
        far.roots[0].primitives[0].mesh.insert_indices(Indices::U32(vec![3, 3, 3, 4, 4, 4]));
        assert_eq!(rest_bounds(&far), Some((Vec3::new(-300., -450., 80.), Vec3::new(300., 250., 360.))));
        let mut empty = asset(None);
        empty.roots[0].primitives.clear();
        assert_eq!(rest_bounds(&empty), None);
    }

    #[test]
    fn generated_example_meshes_parse_and_keep_vehicle_part_names() {
        let assets: &[(&str, &[u8])] = &[
            ("kiosk", include_bytes!("../../../examples/codemods/bounty-camp/assets/bounty_kiosk.glb")),
            ("beacon", include_bytes!("../../../examples/codemods/wasteland-companion/assets/camp_beacon.glb")),
            ("buggy", include_bytes!("../../../examples/codemods/wasteland-buggy/assets/mojave_buggy.glb")),
        ];
        for (name, bytes) in assets {
            let parsed = parse_gltf_bytes(bytes, true, "assets", None, &|_, _| Err("external file forbidden".into()))
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(parsed.images.len(), 1);
            assert!(parsed.total_primitives > 0);
            let nodes = &parsed.roots[0].children;
            let node = |wanted: &str| nodes.iter().find(|n| n.name.as_deref() == Some(wanted)).unwrap();
            match *name {
                "kiosk" => assert!(node("screen").transform.translation.y > node("pedestal").transform.translation.y),
                "beacon" => assert!(node("beacon").transform.translation.y > node("base").transform.translation.y),
                "buggy" => {
                    for part in ["wheel_fl", "wheel_fr", "wheel_rl", "wheel_rr", "steering_wheel"] {
                        assert!(nodes.iter().any(|n| n.name.as_deref() == Some(part)), "missing {part}");
                    }
                    assert!(node("wheel_fl").transform.translation.x < node("wheel_fr").transform.translation.x);
                    assert!(node("wheel_fl").transform.translation.z < node("wheel_rl").transform.translation.z);
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn the_example_rope_has_the_joints_its_mod_writes() {
        let glb = include_bytes!("../../../examples/codemods/held-rope/assets/rope.glb");
        let parsed = parse_gltf_bytes(glb, true, "assets", None, &|_, _| Err("external file forbidden".into())).unwrap();
        assert_eq!(parsed.skins.len(), 1);
        let rings: Vec<_> = parsed.roots[0].children.iter().map(|n| (n.name.clone().unwrap(), n.transform)).collect();
        let expected: Vec<_> = (0..12).map(|i| (format!("Ring{i}"), Transform::IDENTITY)).collect();
        assert_eq!(rings, expected);
    }

    pub(crate) fn build_minimal_glb(emissive: [f32; 3]) -> Vec<u8> {
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let indices: [u16; 3] = [0, 1, 2];
        let mut bin = Vec::new();
        for p in &positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let idx_offset = bin.len();
        for i in &indices {
            bin.extend_from_slice(&i.to_le_bytes());
        }
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0, "translation": [1.0, 2.0, 3.0] }],
            "meshes": [{
                "primitives": [{
                    "attributes": { "POSITION": 0 },
                    "indices": 1,
                    "material": 0
                }]
            }],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorFactor": [0.2, 0.8, 1.0, 1.0],
                    "metallicFactor": 0.25,
                    "roughnessFactor": 0.35
                },
                "emissiveFactor": emissive,
                "doubleSided": true
            }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": idx_offset, "byteLength": 6 }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let mut json_bytes = serde_json::to_vec(&json).unwrap();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }
        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        out.extend_from_slice(&GLB_VERSION_2.to_le_bytes());
        out.extend_from_slice(&(total_len as u32).to_le_bytes());
        out.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
        out.extend_from_slice(&json_bytes);
        out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        out.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
        out.extend_from_slice(&bin);
        out
    }

    #[test]
    fn embedded_and_external_buffers_keep_their_own_ranges_and_budget() {
        let glb = build_minimal_glb([0.; 3]);
        let (json, bin) = split_glb_chunks(&glb).unwrap();
        let bin = bin.unwrap();
        let mut doc: serde_json::Value = serde_json::from_slice(json).unwrap();
        // The same accessor layout must work with a separately owned index buffer.
        doc["buffers"][0]["uri"] = "positions.bin".into();
        doc["buffers"][0]["byteLength"] = 36.into();
        doc["buffers"].as_array_mut().unwrap().push(serde_json::json!({"uri":"indices.bin", "byteLength":6}));
        doc["bufferViews"][1]["buffer"] = 1.into();
        doc["bufferViews"][1]["byteOffset"] = 0.into();
        let bytes = serde_json::to_vec(&doc).unwrap();
        let read = |path: &str, _: &[&str]| match path {
            "assets/positions.bin" => Ok(bin[..36].to_vec()),
            "assets/indices.bin" => Ok(bin[36..42].to_vec()),
            _ => Err(path.to_owned()),
        };
        let mut limits = CodeModAssetBudget::standard();
        limits.max_total_buffer_bytes = 42;
        let asset = parse_gltf_bytes_with_budget(&bytes, false, "assets", None, &limits, &read).unwrap();
        assert_eq!(asset.total_indices, 3);
        limits.max_total_buffer_bytes = 41;
        assert!(parse_gltf_bytes_with_budget(&bytes, false, "assets", None, &limits, &read).is_err());
        limits.max_total_buffer_bytes = bin.len() - 1;
        assert!(parse_gltf_bytes_with_budget(&glb, true, "assets", None, &limits, &read).is_err());
    }

    #[test]
    fn gear_visibility_keeps_a_surface_hold_and_ignores_partial_morphs() {
        use Visibility::{Hidden, Inherited};
        let mut world = World::new();
        let node = world.spawn(Inherited).id();
        let part = world.spawn((Hidden, ChildOf(node))).id();
        let plain = world.spawn((Inherited, ChildOf(node))).id();
        let mut bindings = Vec::new();
        for (entity, hide_at_one) in [(part, true), (plain, false)] {
            let spec = MorphSpec { names: vec!["gear/off".into()], defaults: vec![1.0], hide_at_one };
            attach_morph(&mut world.commands(), node, entity, 0, spec.into(), &mut bindings);
        }
        world.flush();
        let gate = bindings[0].visibility_parent.unwrap();
        assert_eq!(world.get::<ChildOf>(part).unwrap().parent(), gate);
        assert_eq!(world.get::<ChildOf>(gate).unwrap().parent(), node);
        assert_eq!(world.get::<Visibility>(gate), Some(&Hidden));
        assert!(bindings[1].visibility_parent.is_none());
        assert_eq!(world.get::<ChildOf>(plain).unwrap().parent(), node);
        for (weight, want) in [(0.999, Inherited), (1.0, Hidden), (0.0, Inherited)] {
            world.get_mut::<Visibility>(gate).unwrap().set_if_neq(morph_visibility(&[weight]));
            assert_eq!(world.get::<Visibility>(gate), Some(&want));
            assert_eq!(world.get::<Visibility>(part), Some(&Hidden));
        }
        assert_eq!(morph_visibility(&[1.0, 0.0]), Inherited);
    }

    #[test]
    fn morph_deltas_are_shared_but_node_weights_override_mesh_defaults() {
        let glb = build_minimal_glb([0.; 3]);
        let (json, bin) = split_glb_chunks(&glb).unwrap();
        let mut v: serde_json::Value = serde_json::from_slice(json).unwrap();
        v["buffers"][0]["uri"] = "face.bin".into();
        v["meshes"][0]["name"] = "face".into();
        v["meshes"][0]["extras"] = serde_json::json!({"targetNames":["jaw"]});
        v["meshes"][0]["weights"] = serde_json::json!([0.25]);
        v["meshes"][0]["primitives"][0]["targets"] = serde_json::json!([{"POSITION":0}]);
        v["nodes"][0]["weights"] = serde_json::json!([0.75]);
        let parse = |v: &serde_json::Value| {
            parse_gltf_bytes(
                &serde_json::to_vec(v).unwrap(),
                false,
                "assets",
                None,
                &|_, _| Ok(bin.unwrap().to_vec()),
            )
        };
        let asset = parse(&v).unwrap();
        let p = &asset.roots[0].primitives[0];
        let m = p.morphs.as_ref().unwrap();
        assert_eq!(m.names, ["face/jaw"]);
        assert_eq!(m.defaults, [0.75]);
        assert_eq!(p.mesh.morph_targets().unwrap().len(), 3);
        assert!(!m.hide_at_one);
        v["meshes"][0]["extras"]["nvfHideAtOne"] = true.into();
        let opted = parse(&v).unwrap();
        assert!(opted.roots[0].primitives[0].morphs.as_ref().unwrap().hide_at_one);
        v["nodes"][0]["weights"] = serde_json::json!([0.75, 0.1]);
        assert!(parse(&v).is_err());
    }

    #[test]
    fn parses_valid_glb_with_normal_fallback_and_pbr_tint() {
        let glb = build_minimal_glb([0.1, 0.5, 0.8]);
        let parsed = parse_gltf_bytes(
            &glb,
            true,
            "assets/meshes",
            Some(Rgb::new(0.5, 1.0, 1.0)),
            &|_, _| Err("unexpected sibling read".into()),
        )
        .expect("valid GLB should parse");
        assert_eq!(parsed.roots.len(), 1);
        assert_eq!(parsed.total_vertices, 3);
        assert_eq!(parsed.total_indices, 3);
        assert_eq!(parsed.total_primitives, 1);
        assert_eq!(parsed.roots[0].transform.translation, Vec3::new(1.0, 2.0, 3.0));
        let prim = &parsed.roots[0].primitives[0];
        assert!(prim.mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
        assert!(prim.material.double_sided);
        assert!((prim.material.metallic - 0.25).abs() < 1e-5);
    }

    #[test]
    fn rejects_external_and_traversal_uris_in_gltf() {
        for bad_uri in [
            "http://example.com/evil.bin",
            "file:///etc/passwd",
            "../secret.bin",
            "drive:\\system\\win.ini",
            "/absolute/path.bin",
        ] {
            let gltf = serde_json::json!({
                "asset": { "version": "2.0" },
                "buffers": [{ "uri": bad_uri, "byteLength": 4 }]
            });
            let bytes = serde_json::to_vec(&gltf).unwrap();
            let err = parse_gltf_bytes(&bytes, false, "assets/meshes", None, &|_, _| {
                panic!("sandbox must reject {bad_uri:?} before reading")
            })
            .err()
            .expect("expected sandbox rejection");
            assert!(
                err.contains("sandbox"),
                "expected sandbox error for {bad_uri:?}, got {err}"
            );
        }
    }

    #[test]
    fn rejects_node_cycles_and_out_of_bounds_indices() {
        let cyclic = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "children": [0] }]
        });
        let err = parse_gltf_bytes(
            &serde_json::to_vec(&cyclic).unwrap(),
            false,
            "assets/meshes",
            None,
            &|_, _| Err("none".into()),
        )
        .err()
        .expect("expected cycle rejection");
        assert!(err.contains("cycle"), "got: {err}");

        // Out-of-bounds vertex index (index 99 on 3-vertex mesh).
        let mut glb = build_minimal_glb([0.0; 3]);
        // Corrupt the last u16 index inside the BIN chunk.
        let len = glb.len();
        glb[len - 4] = 99;
        glb[len - 3] = 0;
        assert!(parse_gltf_bytes(&glb, true, "assets/meshes", None, &|_, _| Err("none".into())).is_err());
    }

    #[test]
    fn rejects_oob_buffer_view_singular_matrix_buffer_cap_and_oversized_accessor() {
        // Finding #1: OOB accessor.bufferView returns Err instead of panicking.
        let oob_bv = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
            "accessors": [{ "bufferView": 99, "componentType": 5126, "count": 3, "type": "VEC3" }],
            "bufferViews": [],
            "buffers": []
        });
        let err = parse_gltf_bytes(&serde_json::to_vec(&oob_bv).unwrap(), false, "assets", None, &|_, _| Err("none".into()))
            .err()
            .expect("OOB bufferView must return Err");
        assert!(err.contains("bufferView"), "got: {err}");

        // Finding #2: singular zero matrix returns Err without glam_assert panic.
        let singular = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "matrix": [0.0,0.0,0.0,0.0, 0.0,0.0,0.0,0.0, 0.0,0.0,0.0,0.0, 0.0,0.0,0.0,1.0] }]
        });
        let err = parse_gltf_bytes(&serde_json::to_vec(&singular).unwrap(), false, "assets", None, &|_, _| Err("none".into()))
            .err()
            .expect("singular matrix must return Err");
        assert!(err.contains("singular"), "got: {err}");

        // Finding #3a: > MAX_GLTF_BUFFERS rejected before reading.
        let many_bufs = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": vec![serde_json::json!({"byteLength": 0}); MAX_GLTF_BUFFERS + 1]
        });
        assert!(parse_gltf_bytes(&serde_json::to_vec(&many_bufs).unwrap(), false, "assets", None, &|_, _| Err("none".into())).is_err());

        // Finding #3b: oversized accessor.count rejected before Vec::with_capacity.
        let huge_acc = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": MAX_GLTF_VERTICES + 1, "type": "VEC3" }],
            "bufferViews": [{ "buffer": 0, "byteOffset": 0, "byteLength": 4 }],
            "buffers": [{ "uri": "data:application/octet-stream;base64,AAAAAA==", "byteLength": 4 }]
        });
        let err = parse_gltf_bytes(&serde_json::to_vec(&huge_acc).unwrap(), false, "assets", None, &|_, _| Err("none".into()))
            .err()
            .expect("oversized accessor must fail before allocation");
        assert!(err.contains("exceeds remaining budget"), "got: {err}");
    }

    pub(crate) fn textured_glb(mesh_only: bool) -> Vec<u8> {
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().unwrap();
            w.write_image_data(&[255_u8; 16]).unwrap();
        }
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let mut bin = Vec::new();
        for p in &positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let img_off = bin.len();
        bin.extend_from_slice(&png_bytes);
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let mut json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "meshes": [{
                "primitives": [
                    { "attributes": { "POSITION": 0 }, "material": 0 },
                    { "attributes": { "POSITION": 0 }, "material": 0 }
                ]
            }],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorTexture": { "index": 0 }
                }
            }],
            "textures": [{ "source": 0 }],
            "images": [{ "bufferView": 1, "mimeType": "image/png" }],
            "accessors": [{ "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": img_off, "byteLength": png_bytes.len() }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        if mesh_only {
            let root = json.as_object_mut().unwrap();
            root.remove("scene");
            root.remove("scenes");
            root.remove("nodes");
        }
        let mut jb = serde_json::to_vec(&json).unwrap();
        while !jb.len().is_multiple_of(4) {
            jb.push(b' ');
        }
        let total = 12 + 8 + jb.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        glb.extend_from_slice(&GLB_VERSION_2.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(jb.len() as u32).to_le_bytes());
        glb.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
        glb.extend_from_slice(&jb);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb
    }

    #[test]
    fn deduplicates_shared_images_across_multiple_primitives() {
        let glb = textured_glb(false);
        let parsed = parse_gltf_bytes(&glb, true, "assets/meshes", None, &|_, _| Err("none".into()))
            .expect("shared texture GLB should parse");
        assert_eq!(parsed.roots[0].primitives.len(), 2);
        assert_eq!(parsed.images.len(), 1, "shared image must be decoded once");
        assert_eq!(parsed.roots[0].primitives[0].base_color_image_idx, Some(0));
        assert_eq!(parsed.roots[0].primitives[1].base_color_image_idx, Some(0));
    }

    #[test]
    fn worker_and_synchronous_mesh_only_parse_carry_the_same_image_key() {
        let read = |mesh_only| {
            parse_gltf_bytes(&textured_glb(mesh_only), true, "assets", None, &|_, _| Err("none".into())).unwrap()
        };
        let worker = std::thread::spawn(move || read(false)).join().unwrap();
        let sync = read(true);
        let role = worker.roots[0].primitives[0].base_color_image.unwrap();
        let (image, digest) = worker.images.into_iter().next().unwrap().1.into_parts(role, Some(&Some(AlphaMode::Opaque)));
        // The original opaque base-color key, including the 1x1 mip.
        let mut expected = blake3::Hasher::new();
        expected.update(&[1]);
        for value in [2_u32, 2, 2] {
            expected.update(&value.to_le_bytes());
        }
        expected.update(image.data.as_deref().unwrap());
        assert_eq!(digest, Some(*expected.finalize().as_bytes()));
        let mut images = Assets::<Image>::default();
        let (_, keys) = GltfImageReuse::default().upload(sync.images, &sync.roots, &mut images);
        assert_eq!(keys.get(&role), digest.as_ref());
    }

    #[test]
    fn editing_a_prepared_mip_neither_reuses_nor_exports_the_old_key() {
        let glb = textured_glb(false);
        let read = || parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into())).unwrap();
        let original = read();
        let role = original.roots[0].primitives[0].base_color_image.unwrap();
        let mut images = Assets::<Image>::default();
        let (handles, keys) = GltfImageReuse::default().upload(original.images, &original.roots, &mut images);
        let mut reuse = GltfImageReuse::default();
        reuse.handles.insert((ImageRoleKey { image_idx: 0, ..role }, keys[&role]), handles[&role].clone());

        let mut edited = read();
        let charge = edited.upload_bytes();
        let pixels = edited.images.get_mut(&role).unwrap().data.as_mut().unwrap();
        assert_eq!(pixels.len(), 20);
        pixels[19] = 17;
        assert_eq!(edited.upload_bytes(), charge);
        let (changed, exported) = reuse.upload(edited.images, &edited.roots, &mut images);
        assert_ne!(changed[&role], handles[&role]);
        assert!(exported.is_empty());
        assert_eq!(images.get(&changed[&role]).unwrap().data.as_ref().unwrap()[19], 17);
        assert_eq!(images.get(&handles[&role]).unwrap().data.as_ref().unwrap()[19], 255);
    }

    #[test]
    fn moving_a_prepared_image_or_changing_alpha_disables_reuse() {
        let glb = textured_glb(false);
        let read = || parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into())).unwrap();
        let mut images = Assets::<Image>::default();
        let mut asset = read();
        let role = asset.roots[0].primitives[0].base_color_image.unwrap();
        asset.roots[0].primitives[0].material.alpha_mode = AlphaMode::Blend;
        let (_, mixed) = GltfImageReuse::default().upload(asset.images, &asset.roots, &mut images);
        assert!(mixed.is_empty());

        let mut asset = read();
        let moved = asset.images.remove(&role).unwrap();
        let other = ImageRoleKey { sampler: GltfSamplerKey { wrap_u: 33071, ..role.sampler }, ..role };
        for prim in &mut asset.roots[0].primitives {
            prim.base_color_image = Some(other);
        }
        asset.images.insert(other, moved);
        let (_, keys) = GltfImageReuse::default().upload(asset.images, &asset.roots, &mut images);
        assert!(keys.is_empty());
    }

    #[test]
    fn one_read_for_distinct_roles_with_separate_mips_and_budget_charges() {
        let root: GltfRoot = serde_json::from_value(serde_json::json!({
            "images": [{"uri": "both.png"}],
            "textures": [{"source": 0}],
            "materials": [{
                "pbrMetallicRoughness": {"baseColorTexture": {"index": 0}},
                "normalTexture": {"index": 0}
            }]
        })).unwrap();
        let reads = std::cell::Cell::new(0);
        let pixels = [128, 128, 255, 37].repeat(4);
        let mut images = BTreeMap::new();
        let mut budget = BuildBudget::with_limits(CodeModAssetBudget::standard());
        let material = build_material(
            &root, &[], Some(0), "assets", None,
            &|_, _| {
                reads.set(reads.get() + 1);
                Ok(encode_rgba_png(2, 2, &pixels))
            },
            &mut images, &mut budget,
        ).unwrap();
        assert_eq!(reads.get(), 1);
        assert_eq!(budget.texture_bytes, 32);
        assert_eq!(images.len(), 2);
        let base = images[&material.base_color_image.unwrap()].data.as_deref().unwrap();
        let normal = images[&material.normal_image.unwrap()].data.as_deref().unwrap();
        assert_eq!(&base[..16], pixels.as_slice());
        assert_eq!(&normal[..16], pixels.as_slice());
        assert_eq!((base[19], normal[19]), (37, 255));
        // A third role still costs a full base, even though there is no new read.
        budget.limits.max_total_texture_bytes = 47;
        let result = resolve_texture_slot(
            &root, &[], 0, None, None, false, MipKind::LinearData, "assets",
            &|_, _| panic!("read a cached source"), &mut images, &mut budget,
        );
        assert!(matches!(result, Err(e) if e.contains("cumulative decoded texture size 48 exceeds budget 47")));
        assert_eq!(images.len(), 2);
    }

    pub(crate) fn build_skinned_animated_glb(oob_joint: bool, interp: &str) -> Vec<u8> {
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let joints: [[u8; 4]; 3] = if oob_joint {
            [[0, 0, 0, 0], [5, 0, 0, 0], [0, 0, 0, 0]]
        } else {
            [[0, 0, 0, 0], [1, 0, 0, 0], [0, 1, 0, 0]]
        };
        let weights: [[f32; 4]; 3] = [
            [2.0, 0.0, 0.0, 0.0],
            [0.5, 0.5, 0.0, 0.0],
            [0.0, 0.0, 0.0, 0.0],
        ];
        let ibms: [Mat4; 2] = [
            Mat4::IDENTITY,
            Mat4::from_translation(Vec3::new(0.0, -1.0, 0.0)),
        ];
        let times: [f32; 2] = [0.0, 1.0];
        let rots: Vec<[f32; 4]> = if interp == "CUBICSPLINE" {
            vec![
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 0.0, 0.0],
                [0.0, 0.70710677, 0.0, 0.70710677],
                [0.0, 0.0, 0.0, 0.0],
            ]
        } else {
            vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.70710677, 0.0, 0.70710677]]
        };

        let mut bin = Vec::new();
        let pos_off = bin.len();
        for p in &positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_off;

        let j_off = bin.len();
        for j in &joints {
            bin.extend_from_slice(j);
        }
        let j_len = bin.len() - j_off;

        let w_off = bin.len();
        for w in &weights {
            for c in w {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let w_len = bin.len() - w_off;

        let ibm_off = bin.len();
        for m in &ibms {
            for c in m.to_cols_array() {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let ibm_len = bin.len() - ibm_off;

        let t_off = bin.len();
        for t in &times {
            bin.extend_from_slice(&t.to_le_bytes());
        }
        let t_len = bin.len() - t_off;

        let r_off = bin.len();
        for r in &rots {
            for c in r {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let r_len = bin.len() - r_off;
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }

        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1] }],
            "nodes": [
                { "name": "MeshNode", "mesh": 0, "skin": 0 },
                { "name": "RootJoint", "children": [2] },
                { "name": "TipJoint", "translation": [0.0, 1.0, 0.0] }
            ],
            "skins": [{
                "inverseBindMatrices": 3,
                "skeleton": 1,
                "joints": [1, 2]
            }],
            "meshes": [{
                "primitives": [{
                    "attributes": { "POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2 }
                }]
            }],
            "animations": [{
                "name": "wave",
                "samplers": [{ "input": 4, "interpolation": interp, "output": 5 }],
                "channels": [{ "sampler": 0, "target": { "node": 2, "path": "rotation" } }]
            }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5121, "count": 3, "type": "VEC4" },
                { "bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC4" },
                { "bufferView": 3, "componentType": 5126, "count": 2, "type": "MAT4" },
                { "bufferView": 4, "componentType": 5126, "count": 2, "type": "SCALAR" },
                { "bufferView": 5, "componentType": 5126, "count": rots.len(), "type": "VEC4" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len },
                { "buffer": 0, "byteOffset": j_off, "byteLength": j_len },
                { "buffer": 0, "byteOffset": w_off, "byteLength": w_len },
                { "buffer": 0, "byteOffset": ibm_off, "byteLength": ibm_len },
                { "buffer": 0, "byteOffset": t_off, "byteLength": t_len },
                { "buffer": 0, "byteOffset": r_off, "byteLength": r_len }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let mut jb = serde_json::to_vec(&json).unwrap();
        while !jb.len().is_multiple_of(4) {
            jb.push(b' ');
        }
        let total = 12 + 8 + jb.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total);
        glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        glb.extend_from_slice(&GLB_VERSION_2.to_le_bytes());
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&(jb.len() as u32).to_le_bytes());
        glb.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
        glb.extend_from_slice(&jb);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb
    }

    #[test]
    fn parses_skinned_and_animated_glb_linear_step_and_cubicspline() {
        for (interp, expected_mode) in [
            ("LINEAR", ParsedGltfInterpolation::Linear),
            ("STEP", ParsedGltfInterpolation::Step),
            ("CUBICSPLINE", ParsedGltfInterpolation::CubicSpline),
        ] {
            let glb = build_skinned_animated_glb(false, interp);
            let parsed = parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into()))
                .expect("skinned animated GLB should parse");
            assert_eq!(parsed.skins.len(), 1);
            assert_eq!(parsed.skins[0].joints, vec![1, 2]);
            assert_eq!(parsed.skins[0].inverse_bind_matrices.len(), 2);
            assert_eq!(parsed.animations.len(), 1);
            assert_eq!(parsed.animations[0].name, "wave");
            assert!((parsed.animations[0].duration - 1.0).abs() < 1e-5);
            assert_eq!(parsed.animations[0].channels[0].interpolation, expected_mode);
            let mesh = &parsed.roots[0].primitives[0].mesh;
            assert!(mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
            let Some(VertexAttributeValues::Float32x4(weights)) =
                mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)
            else {
                panic!("expected Float32x4 joint weights");
            };
            // Vertex 0 had [2,0,0,0] -> re-normalized to [1,0,0,0]; vertex 2 had [0,0,0,0] -> [1,0,0,0]
            assert!((weights[0][0] - 1.0).abs() < 1e-5);
            assert!((weights[2][0] - 1.0).abs() < 1e-5);
        }
    }

    #[test]
    fn rejects_oob_joint_index_in_skinned_glb() {
        let glb = build_skinned_animated_glb(true, "LINEAR");
        let err = parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into()))
            .err()
            .expect("OOB JOINTS_0 must fail");
        assert!(err.contains("JOINTS_0 index 5 out of bounds"), "err={err}");
    }

    #[test]
    fn rejects_partial_skin_attributes_and_skips_unskinned_primitive_in_skinned_node() {
        // 1. Primitive with JOINTS_0 but missing WEIGHTS_0 must be rejected.
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let joints: [[u8; 4]; 3] = [[0, 0, 0, 0]; 3];
        let mut bin = Vec::new();
        for p in &positions {
            for c in p {
                bin.extend_from_slice(&c.to_le_bytes());
            }
        }
        let j_off = bin.len();
        for j in &joints {
            bin.extend_from_slice(j);
        }
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        let json_partial = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1] }],
            "nodes": [
                { "name": "MeshNode", "mesh": 0, "skin": 0 },
                { "name": "RootJoint" }
            ],
            "skins": [{ "joints": [1] }],
            "meshes": [{
                "primitives": [{ "attributes": { "POSITION": 0, "JOINTS_0": 1 } }]
            }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5121, "count": 3, "type": "VEC4" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": j_off, "byteLength": 12 }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let make_glb = |val: serde_json::Value| {
            let mut jb = serde_json::to_vec(&val).unwrap();
            while !jb.len().is_multiple_of(4) {
                jb.push(b' ');
            }
            let total = 12 + 8 + jb.len() + 8 + bin.len();
            let mut glb = Vec::with_capacity(total);
            glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
            glb.extend_from_slice(&GLB_VERSION_2.to_le_bytes());
            glb.extend_from_slice(&(total as u32).to_le_bytes());
            glb.extend_from_slice(&(jb.len() as u32).to_le_bytes());
            glb.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
            glb.extend_from_slice(&jb);
            glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
            glb.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
            glb.extend_from_slice(&bin);
            glb
        };
        let err = parse_gltf_bytes(&make_glb(json_partial), true, "assets", None, &|_, _| {
            Err("none".into())
        })
        .err()
        .expect("partial JOINTS_0 without WEIGHTS_0 must fail");
        assert!(err.contains("JOINTS_0 and WEIGHTS_0"), "err={err}");

        // 2. Primitive with neither JOINTS_0 nor WEIGHTS_0 inside a node with skin: Some(0)
        // must spawn WITHOUT SkinnedMesh attached.
        let json_unskinned = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0, 1] }],
            "nodes": [
                { "name": "MeshNode", "mesh": 0, "skin": 0 },
                { "name": "RootJoint" }
            ],
            "skins": [{ "joints": [1] }],
            "meshes": [{
                "primitives": [{ "attributes": { "POSITION": 0 } }]
            }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let parsed =
            parse_gltf_bytes(&make_glb(json_unskinned), true, "assets", None, &|_, _| {
                Err("none".into())
            })
            .expect("unskinned primitive in skinned node should parse");

        let mut world = World::new();
        world.insert_resource(Assets::<Mesh>::default());
        world.insert_resource(Assets::<StandardMaterial>::default());
        world.insert_resource(Assets::<Image>::default());
        world.insert_resource(Assets::<SkinnedMeshInverseBindposes>::default());
        world.resource_scope(|world, mut meshes: Mut<Assets<Mesh>>| {
            world.resource_scope(|world, mut materials: Mut<Assets<StandardMaterial>>| {
                world.resource_scope(|world, mut images: Mut<Assets<Image>>| {
                    world.resource_scope(
                        |world, mut ibps: Mut<Assets<SkinnedMeshInverseBindposes>>| {
                            let mut commands = world.commands();
                            let _ = spawn_parsed_gltf_skinned(
                                &mut commands,
                                &mut meshes,
                                &mut materials,
                                &mut images,
                                &mut ibps,
                                parsed,
                                Transform::IDENTITY,
                                Visibility::Visible,
                            );
                        },
                    );
                });
            });
        });
        world.flush();
        let mesh_count = world.query::<&Mesh3d>().iter(&world).count();
        let skinned_count = world.query::<&SkinnedMesh>().iter(&world).count();
        assert_eq!(mesh_count, 1);
        assert_eq!(
            skinned_count, 0,
            "unskinned primitive must not receive SkinnedMesh"
        );
    }

    fn encode_rgba_png(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(rgba).unwrap();
        }
        out
    }

    #[test]
    fn full_pbr_gltf_binds_all_slots_mips_tangents_uv1_and_transform() {
        let positions: [[f32; 3]; 3] = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
        let normals: [[f32; 3]; 3] = [[0.0, 0.0, 1.0]; 3];
        let uv0: [[f32; 2]; 3] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]];
        let uv1: [[f32; 2]; 3] = [[0.25, 0.25], [0.75, 0.25], [0.25, 0.75]];

        let mut bin = Vec::new();
        for p in &positions {
            for f in p {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        for n in &normals {
            for f in n {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        for u in &uv0 {
            for f in u {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        for u in &uv1 {
            for f in u {
                bin.extend_from_slice(&f.to_le_bytes());
            }
        }
        // Embed 4x4 PNGs for base, normal, mr, occ, emissive
        let base_png = encode_rgba_png(4, 4, &[200, 100, 50, 255].repeat(16));
        let norm_png = encode_rgba_png(4, 4, &[128, 128, 255, 255].repeat(16));
        let mr_png = encode_rgba_png(4, 4, &[0, 180, 60, 255].repeat(16));
        let occ_png = encode_rgba_png(4, 4, &[220, 220, 220, 255].repeat(16));
        let em_png = encode_rgba_png(4, 4, &[255, 128, 0, 255].repeat(16));

        let mut img_views = Vec::new();
        for png in [&base_png, &norm_png, &mr_png, &occ_png, &em_png] {
            let off = bin.len();
            bin.extend_from_slice(png);
            img_views.push((off, png.len()));
        }

        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "extensionsUsed": ["KHR_texture_transform"],
            "extensionsRequired": ["KHR_texture_transform"],
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "mesh": 0 }],
            "samplers": [
                { "magFilter": 9729, "minFilter": 9987, "wrapS": 33071, "wrapT": 33648 },
                { "magFilter": 9728, "minFilter": 9729, "wrapS": 10497, "wrapT": 10497 }
            ],
            "images": [
                { "bufferView": 4, "mimeType": "image/png" },
                { "bufferView": 5, "mimeType": "image/png" },
                { "bufferView": 6, "mimeType": "image/png" },
                { "bufferView": 7, "mimeType": "image/png" },
                { "bufferView": 8, "mimeType": "image/png" }
            ],
            "textures": [
                { "source": 0, "sampler": 0 },
                { "source": 1, "sampler": 0 },
                { "source": 2, "sampler": 0 },
                { "source": 3, "sampler": 0 },
                { "source": 4, "sampler": 1 }
            ],
            "materials": [{
                "pbrMetallicRoughness": {
                    "baseColorTexture": { "index": 0, "texCoord": 0 },
                    "metallicRoughnessTexture": { "index": 2, "texCoord": 1 }
                },
                "normalTexture": {
                    "index": 1,
                    "texCoord": 0,
                    "scale": 1.75,
                    "extensions": {
                        "KHR_texture_transform": { "offset": [0.1, 0.2], "rotation": 0.5, "scale": [2.0, 1.5], "texCoord": 1 }
                    }
                },
                "occlusionTexture": { "index": 3, "strength": 0.6 },
                "emissiveTexture": { "index": 4, "texCoord": 0 },
                "emissiveFactor": [1.0, 1.0, 1.0]
            }],
            "meshes": [{
                "primitives": [{
                    "attributes": { "POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2, "TEXCOORD_1": 3 },
                    "material": 0
                }]
            }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC2" },
                { "bufferView": 3, "componentType": 5126, "count": 3, "type": "VEC2" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 72, "byteLength": 24 },
                { "buffer": 0, "byteOffset": 96, "byteLength": 24 },
                { "buffer": 0, "byteOffset": img_views[0].0, "byteLength": img_views[0].1 },
                { "buffer": 0, "byteOffset": img_views[1].0, "byteLength": img_views[1].1 },
                { "buffer": 0, "byteOffset": img_views[2].0, "byteLength": img_views[2].1 },
                { "buffer": 0, "byteOffset": img_views[3].0, "byteLength": img_views[3].1 },
                { "buffer": 0, "byteOffset": img_views[4].0, "byteLength": img_views[4].1 }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let json_bytes = serde_json::to_vec(&json).unwrap();
        let mut glb = Vec::new();
        glb.extend_from_slice(&GLB_MAGIC.to_le_bytes());
        glb.extend_from_slice(&GLB_VERSION_2.to_le_bytes());
        let json_pad = (4 - (json_bytes.len() % 4)) % 4;
        let bin_pad = (4 - (bin.len() % 4)) % 4;
        let total = 12 + 8 + json_bytes.len() + json_pad + 8 + bin.len() + bin_pad;
        glb.extend_from_slice(&(total as u32).to_le_bytes());
        glb.extend_from_slice(&((json_bytes.len() + json_pad) as u32).to_le_bytes());
        glb.extend_from_slice(&GLB_CHUNK_JSON.to_le_bytes());
        glb.extend_from_slice(&json_bytes);
        glb.resize(glb.len() + json_pad, b' ');
        glb.extend_from_slice(&((bin.len() + bin_pad) as u32).to_le_bytes());
        glb.extend_from_slice(&GLB_CHUNK_BIN.to_le_bytes());
        glb.extend_from_slice(&bin);
        glb.resize(glb.len() + bin_pad, 0);

        let parsed = parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into()))
            .expect("full PBR glTF should parse");
        let prim = &parsed.roots[0].primitives[0];
        assert!(prim.mesh.contains_attribute(Mesh::ATTRIBUTE_UV_1));
        assert!(prim.mesh.contains_attribute(Mesh::ATTRIBUTE_TANGENT));
        assert!(prim.base_color_image.is_some());
        assert!(prim.normal_image.is_some());
        assert!(prim.metallic_roughness_image.is_some());
        assert!(prim.occlusion_image.is_some());
        assert!(prim.emissive_image.is_some());
        assert_eq!(prim.material.metallic_roughness_channel, UvChannel::Uv1);
        assert_eq!(prim.material.normal_map_channel, UvChannel::Uv1);
        let ext = prim.pbr_ext.as_ref().expect("PBR extension uniform expected");
        assert!((ext.params.scalars.x - 1.75).abs() < 1e-4);
        assert!((ext.params.scalars.y - 0.6).abs() < 1e-4);
        assert_ne!(ext.params.scalars.z, 0.0);

        // Verify texture formats & mip chains
        let base_img = &parsed.images[&prim.base_color_image.unwrap()];
        assert_eq!(
            base_img.texture_descriptor.format,
            bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb
        );
        assert_eq!(base_img.texture_descriptor.mip_level_count, 3); // 4 -> 2 -> 1
        let norm_img = &parsed.images[&prim.normal_image.unwrap()];
        assert_eq!(
            norm_img.texture_descriptor.format,
            bevy::render::render_resource::TextureFormat::Rgba8Unorm
        );
        assert_eq!(norm_img.texture_descriptor.mip_level_count, 3);
        let em_img = &parsed.images[&prim.emissive_image.unwrap()];
        assert_eq!(em_img.texture_descriptor.mip_level_count, 1); // sampler 1 minFilter 9729 = NoMips
    }

    #[test]
    fn odd_mips_read_the_previous_level_including_its_last_column() {
        // 5 -> 2 -> 1. The right tap covers three pixels, then both outputs contribute.
        let raw = DecodedRawRgba {
            width: 5,
            height: 1,
            rgba: [0u8, 10, 20, 30, 100].into_iter().flat_map(|v| [v; 4]).collect(),
        };
        let image = build_mipmapped_gltf_image(&raw, false, MipKind::LinearData, GltfSamplerKey::default()).unwrap();
        let data = image.data.unwrap();
        assert_eq!(&data[..20], raw.rgba.as_slice());
        assert_eq!(&data[20..], &[[5u8; 4], [50; 4], [28; 4]].concat());
    }

    #[test]
    fn gltf_rejects_unknown_required_extension_and_supports_legacy_mode() {
        let req_unknown = serde_json::json!({
            "asset": { "version": "2.0" },
            "extensionsRequired": ["KHR_lights_punctual"]
        });
        let err = parse_gltf_bytes(
            &serde_json::to_vec(&req_unknown).unwrap(),
            false,
            "assets",
            None,
            &|_, _| Err("none".into()),
        )
        .err()
        .expect("unknown required extension must be rejected");
        assert!(err.contains("KHR_lights_punctual"), "err={err}");

        let raw = DecodedRawRgba {
            width: 5,
            height: 3,
            rgba: [128, 200, 255, 255].repeat(15),
        };
        let norm_img =
            build_mipmapped_gltf_image(&raw, false, MipKind::NormalMap, GltfSamplerKey::default())
                .expect("5x3 odd normal mip chain should succeed");
        assert_eq!(norm_img.texture_descriptor.mip_level_count, 3); // 5x3 -> 2x1 -> 1x1
        let legacy_img =
            build_mipmapped_gltf_image(&raw, true, MipKind::ColorSrgb, GltfSamplerKey::legacy())
                .expect("legacy image without mips should succeed");
        assert_eq!(legacy_img.texture_descriptor.mip_level_count, 1);
    }

    fn cache_asset(cache: &mut CodemodAssetCache, owner: &str, path: &str, bytes: usize) -> Result<(), String> {
        let key = AssetCacheKey { mod_id: owner.into(), asset_path: path.into(), legacy_profile: false };
        cache.admit(key, bytes, |k| CachedGltfEntry {
            key: k.clone(), roots: Vec::new(), images: BTreeMap::new(), skins: Vec::new(),
            image_digests: BTreeMap::new(),
            animations: Vec::new(), inverse_bindposes: Vec::new(), gpu_bytes: bytes, last_used_seq: 0, bounds: None,
        }).map(|_| ())
    }

    #[test]
    fn dev_reload_evicts_only_the_reloaded_packages_assets() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::codemod_devtools::evict_reloaded_assets;
        use nvf_play::codemod_p3g::Phase3gBridge;

        let bridge = Phase3gBridge::default();
        let mut cache = CodemodAssetCache::default();
        cache_asset(&mut cache, "a", "shared.glb", 10).unwrap();
        cache_asset(&mut cache, "a", "second.glb", 20).unwrap();
        cache_asset(&mut cache, "ab", "shared.glb", 40).unwrap();
        let mut world = bevy::prelude::World::new();
        world.insert_resource(bridge.clone());
        world.insert_resource(cache);
        bridge.note_reload("ab");
        world.run_system_once(evict_reloaded_assets).unwrap();
        assert_eq!(world.resource::<CodemodAssetCache>().entries.len(), 3);

        bridge.set_dev_mode(true);
        bridge.note_reload("a");
        bridge.note_reload("a");
        world.run_system_once(evict_reloaded_assets).unwrap();
        let cache = world.resource::<CodemodAssetCache>();
        assert_eq!(cache.entries.len(), 1);
        assert_eq!(cache.entries.keys().next().unwrap().mod_id, "ab");
        assert_eq!(cache.evictions, 2);
        assert_eq!(cache.total_resident_bytes, 40);
        assert_eq!(cache.mod_resident_bytes.get("ab"), Some(&40));
        assert!(!cache.mod_resident_bytes.contains_key("a"));
        assert!(bridge.take_reloaded().is_empty());
    }

    #[test]
    fn identical_gltf_uploads_share_only_compatible_live_images() {
        let mut cache = CodemodAssetCache::default();
        let mut images = Assets::<Image>::default();
        let sampler = GltfSamplerKey::default();
        let role = ImageRoleKey { image_idx: 0, is_srgb: false, mip_kind: MipKind::LinearData, sampler };
        let pixels = |value, sampler| build_mipmapped_gltf_image(
            &DecodedRawRgba { width: 2, height: 2, rgba: vec![value; 16] },
            false, role.mip_kind, sampler,
        ).unwrap();
        let input = prepare_images(BTreeMap::from([(role, pixels(3, sampler))]), &[]);
        let (handles, digests) = GltfImageReuse::default().upload(input, &[], &mut images);
        let original = handles[&role].clone();
        cache_asset(&mut cache, "owner", "part.glb", 20).unwrap();
        let entry = cache.entries.values_mut().next().unwrap();
        entry.images = handles;
        entry.image_digests = digests;
        let other = ImageRoleKey { image_idx: 9, ..role };
        let changed = ImageRoleKey { image_idx: 10, ..role };
        let wrapped = ImageRoleKey { sampler: GltfSamplerKey { wrap_u: 33071, ..sampler }, ..role };
        let input = BTreeMap::from([(other, pixels(3, sampler)), (changed, pixels(4, sampler)), (wrapped, pixels(3, wrapped.sampler))]);
        let (next, _) = GltfImageReuse::from_cache(&cache, "owner", false).upload(prepare_images(input, &[]), &[], &mut images);
        assert_eq!(next[&other], original);
        assert_ne!(next[&changed], original);
        assert_ne!(next[&wrapped], original);
        assert!(GltfImageReuse::from_cache(&cache, "other", false).handles.is_empty());
        assert!(GltfImageReuse::from_cache(&cache, "owner", true).handles.is_empty());
        cache.evict_mod("owner");
        assert!(GltfImageReuse::from_cache(&cache, "owner", false).handles.is_empty());
    }

    #[test]
    fn shared_images_keep_color_space_dimensions_and_every_mip_distinct() {
        let sampler = GltfSamplerKey::default();
        let role = ImageRoleKey { image_idx: 0, is_srgb: false, mip_kind: MipKind::LinearData, sampler };
        let color = ImageRoleKey { is_srgb: true, ..role };
        let normal = ImageRoleKey { mip_kind: MipKind::NormalMap, ..role };
        let other_mip = ImageRoleKey { image_idx: 1, ..role };
        let wide = ImageRoleKey { image_idx: 2, ..role };
        let tall = ImageRoleKey { image_idx: 3, ..role };
        let pixels = |k: ImageRoleKey, width, height| build_mipmapped_gltf_image(
            &DecodedRawRgba { width, height, rgba: vec![255; 16] }, k.is_srgb, k.mip_kind, k.sampler,
        ).unwrap();
        let mut changed = pixels(role, 2, 2);
        changed.data.as_mut().unwrap()[19] = 254; // only the last mip changed
        let mut images = Assets::<Image>::default();
        let input = BTreeMap::from([
            (role, pixels(role, 2, 2)), (color, pixels(color, 2, 2)),
            (normal, pixels(normal, 2, 2)), (other_mip, changed),
            (wide, pixels(wide, 4, 1)), (tall, pixels(tall, 1, 4)),
        ]);
        let (out, _) = GltfImageReuse::default().upload(prepare_images(input, &[]), &[], &mut images);
        assert_ne!(out[&role], out[&color]);
        assert_ne!(out[&role], out[&normal]);
        assert_ne!(out[&role], out[&other_mip]);
        assert_ne!(out[&wide], out[&tall]);
    }

    #[test]
    fn shared_images_preserve_exact_alpha_even_without_mips() {
        let role = ImageRoleKey {
            image_idx: 0, is_srgb: true, mip_kind: MipKind::NoMips, sampler: GltfSamplerKey::legacy(),
        };
        let glb = build_minimal_glb([0.; 3]);
        let mut images = Assets::<Image>::default();
        let mut cache = CodemodAssetCache::default();
        let mut add = |name: &str, modes: &[AlphaMode]| {
            let roots: Vec<_> = modes.iter().map(|&mode| {
                let mut parsed = parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into())).unwrap();
                let mut node = parsed.roots.remove(0);
                node.primitives[0].base_color_image = Some(role);
                node.primitives[0].material.alpha_mode = mode;
                node
            }).collect();
            let image = build_mipmapped_gltf_image(
                &DecodedRawRgba { width: 1, height: 1, rgba: vec![128; 4] }, true, role.mip_kind, role.sampler,
            ).unwrap();
            let reuse = GltfImageReuse::from_cache(&cache, "a", false);
            let input = prepare_images(BTreeMap::from([(role, image)]), &roots);
            let (handles, digests) = reuse.upload(input, &roots, &mut images);
            let handle = handles[&role].clone();
            cache_asset(&mut cache, "a", name, 4).unwrap();
            let key = AssetCacheKey { mod_id: "a".into(), asset_path: name.into(), legacy_profile: false };
            let entry = cache.entries.get_mut(&key).unwrap();
            entry.images = handles;
            entry.image_digests = digests;
            handle
        };
        let opaque = add("one", &[AlphaMode::Opaque]);
        let blend = add("two", &[AlphaMode::Blend]);
        let mask = add("three", &[AlphaMode::Mask(0.5)]);
        assert_ne!(opaque, blend);
        assert_ne!(opaque, mask);
        assert_ne!(mask, add("four", &[AlphaMode::Mask(0.5001)]));
        assert_eq!(mask, add("five", &[AlphaMode::Mask(0.5)]));
        let mixed = add("six", &[AlphaMode::Opaque, AlphaMode::Blend]);
        assert_ne!(mixed, opaque);
        assert_ne!(mixed, blend);
        assert_ne!(mixed, add("seven", &[AlphaMode::Opaque, AlphaMode::Blend]));
    }

    #[test]
    fn shared_images_follow_model_charges_drawn_handles_and_owner_reload() {
        let glb = build_minimal_glb([0.; 3]);
        let role = ImageRoleKey {
            image_idx: 0, is_srgb: true, mip_kind: MipKind::ColorSrgb, sampler: GltfSamplerKey::default(),
        };
        let model = |value| {
            let mut parsed = parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into())).unwrap();
            parsed.roots[0].primitives[0].base_color_image = Some(role);
            let image = build_mipmapped_gltf_image(
                &DecodedRawRgba { width: 2, height: 2, rgba: vec![value; 16] }, true, role.mip_kind, role.sampler,
            ).unwrap();
            parsed.images = prepare_images(BTreeMap::from([(role, image)]), &parsed.roots);
            parsed
        };
        let mut cache = CodemodAssetCache::default();
        let cost = model(1).upload_bytes();
        cache.limits.max_mod_gpu_resident_bytes = 2 * cost;
        cache.limits.max_global_gpu_resident_bytes = 3 * cost;
        let mut images = Assets::<Image>::default();
        let mut meshes = Assets::<Mesh>::default();
        let mut materials = Assets::<StandardMaterial>::default();
        let mut pbr = Assets::<CodemodPbrMaterial>::default();
        let mut poses = Assets::<SkinnedMeshInverseBindposes>::default();
        let key = |owner: &str, path: &str| AssetCacheKey {
            mod_id: owner.into(), asset_path: path.into(), legacy_profile: false,
        };
        let mut put = |cache: &mut CodemodAssetCache, k, value| {
            let asset = model(value);
            insert_parsed_into_cache(cache, k, asset.upload_bytes(), asset,
                &mut meshes, &mut materials, &mut pbr, &mut images, &mut poses)
                .map(|entry| entry.roots[0].primitives[0].standard_handle.clone().unwrap())
        };
        let first = put(&mut cache, key("a", "body"), 1).unwrap();
        let plate = put(&mut cache, key("a", "plate"), 1).unwrap();
        let other = put(&mut cache, key("b", "body"), 1).unwrap();
        assert_eq!(cache.mod_resident_bytes["a"], 2 * cost);
        assert_eq!(cache.mod_resident_bytes["b"], cost);
        assert_eq!(cache.total_resident_bytes, 3 * cost);
        cache.hold_drawn("cars", [key("a", "plate")].into_iter().collect());
        let changed = put(&mut cache, key("a", "new"), 2).unwrap();
        assert!(!cache.entries.contains_key(&key("a", "body")));
        assert!(cache.entries.contains_key(&key("a", "plate")));
        cache.limits.max_mod_gpu_resident_bytes = cost - 1;
        let err = put(&mut cache, key("a", "large"), 1).unwrap_err();
        assert!(err.contains(&format!("model charge {cost} bytes exceeds owner limit {}", cost - 1)));
        assert_eq!(cache.total_resident_bytes, 3 * cost);
        cache.limits.max_mod_gpu_resident_bytes = 2 * cost;
        cache.limits.max_global_gpu_resident_bytes = cost - 1;
        let err = put(&mut cache, key("b", "large"), 1).unwrap_err();
        assert!(err.contains(&format!("model charge {cost} bytes exceeds global limit {}", cost - 1)));
        assert!(err.contains("shared images charged in full"));
        cache.limits.max_global_gpu_resident_bytes = 3 * cost;
        assert_eq!(cache.evict_mod("a"), 2);
        assert_eq!(cache.total_resident_bytes, cost);
        let fresh = put(&mut cache, key("a", "body"), 1).unwrap();
        let edited = put(&mut cache, key("a", "body"), 2).unwrap();
        let texture = |handle: &Handle<StandardMaterial>| {
            materials.get(handle).unwrap().base_color_texture.clone().unwrap()
        };
        assert_ne!(first, plate);
        let original = texture(&plate);
        assert_eq!(texture(&first), original);
        assert_ne!(texture(&other), original);
        assert_ne!(texture(&changed), original);
        assert_ne!(texture(&fresh), original);
        assert_ne!(texture(&edited), texture(&fresh));
        assert_eq!(images.get(&texture(&edited)).unwrap().data.as_ref().unwrap()[0], 2);
        assert_eq!(images.get(&original).unwrap().data.as_ref().unwrap()[0], 1);
        // Rebinding a wear layer on one material must leave its neighbor alone.
        let replacement = texture(&changed);
        materials.get_mut(&plate).unwrap().base_color_texture = Some(replacement);
        assert_eq!(materials.get(&first).unwrap().base_color_texture.as_ref(), Some(&original));
    }

    #[test]
    fn codemod_asset_cache_reuses_handles_and_evicts_lru() {
        let mut cache = CodemodAssetCache::default();
        cache.limits.max_global_gpu_resident_bytes = 100;
        cache_asset(&mut cache, "a", "first", 60).unwrap();
        cache_asset(&mut cache, "b", "second", 40).unwrap();
        let key = AssetCacheKey { mod_id: "a".into(), asset_path: "first".into(), legacy_profile: false };
        assert!(cache.get_hit(&key).is_some());
        cache_asset(&mut cache, "a", "third", 30).unwrap();
        assert_eq!(cache.cache_hits, 1);
        assert_eq!(cache.evictions, 1);
        assert_eq!(cache.total_resident_bytes, 90);
        assert!(cache.entries.contains_key(&key));
        assert!(!cache.mod_resident_bytes.contains_key("b"));
        assert!(cache_asset(&mut cache, "b", "oversized", 101).is_err());
        assert_eq!(cache.total_resident_bytes, 90);
    }

    #[test]
    fn owner_eviction_precedes_global_and_preserves_other_mods() {
        let mut cache = CodemodAssetCache::default();
        cache.limits.max_mod_gpu_resident_bytes = 60;
        cache.limits.max_global_gpu_resident_bytes = 100;
        cache_asset(&mut cache, "b", "oldest", 40).unwrap();
        cache_asset(&mut cache, "a", "old", 30).unwrap();
        cache_asset(&mut cache, "a", "keep", 30).unwrap();
        cache_asset(&mut cache, "a", "new", 30).unwrap();
        assert_eq!(cache.mod_resident_bytes["b"], 40);
        assert_eq!(cache.mod_resident_bytes["a"], 60);
        assert!(!cache.entries.keys().any(|k| k.asset_path == "old"));
        assert!(cache_asset(&mut cache, "a", "new", 61).is_err());
        assert_eq!(cache.evictions, 1);
        assert_eq!(cache.total_resident_bytes, 100);
    }


    #[test]
    fn rejects_nan_occlusion_strength_before_clamping() {
        let mut gltf = serde_json::json!({
            "asset": { "version": "2.0" },
            "buffers": [{ "byteLength": 48 }],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 12 }
            ],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1, 1, 0] },
                { "bufferView": 1, "componentType": 5125, "count": 3, "type": "SCALAR" }
            ],
            "materials": [{
                "occlusionTexture": { "index": 0, "strength": 1.0 }
            }],
            "meshes": [{
                "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1, "material": 0 }]
            }],
            "nodes": [{ "mesh": 0 }],
            "scenes": [{ "nodes": [0] }]
        });
        let mut raw_bytes = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            raw_bytes.extend_from_slice(&f.to_le_bytes());
        }
        for idx in [0u32, 1, 2] {
            raw_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        // `serde_json` forbids NaN directly; test `build_material` via a NaN strength struct.
        let mut root: GltfRoot = serde_json::from_value(gltf.take()).unwrap();
        root.materials[0]
            .occlusion_texture
            .as_mut()
            .unwrap()
            .strength = Some(f32::NAN);
        let mut decoded = BTreeMap::new();
        let mut budget = BuildBudget::with_limits(CodeModAssetBudget::standard());
        let err = build_material(
            &root,
            &[Cow::Owned(raw_bytes)],
            Some(0),
            "assets",
            None,
            &|_, _| Err("none".into()),
            &mut decoded,
            &mut budget,
        )
        .err()
        .expect("NaN occlusion strength should fail");
        assert!(err.contains("non-finite"), "unexpected error: {err}");
    }

    fn build_synthetic_ktx2(vk_format: u32, width: u32, height: u32, supercompression: u32, pixels: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 104];
        out[0..12].copy_from_slice(KTX2_MAGIC);
        out[12..16].copy_from_slice(&vk_format.to_le_bytes());
        out[16..20].copy_from_slice(&1u32.to_le_bytes()); // typeSize
        out[20..24].copy_from_slice(&width.to_le_bytes());
        out[24..28].copy_from_slice(&height.to_le_bytes());
        out[40..44].copy_from_slice(&1u32.to_le_bytes()); // levelCount
        out[44..48].copy_from_slice(&supercompression.to_le_bytes());
        let byte_offset = 104u64;
        let byte_len = pixels.len() as u64;
        out[80..88].copy_from_slice(&byte_offset.to_le_bytes());
        out[88..96].copy_from_slice(&byte_len.to_le_bytes());
        out[96..104].copy_from_slice(&byte_len.to_le_bytes());
        out.extend_from_slice(pixels);
        out
    }

    #[test]
    fn ktx2_uncompressed_rgba8_decodes_exact_pixels() {
        let pixels = [255u8, 128, 64, 255, 10, 20, 30, 255, 0, 0, 0, 255, 255, 255, 255, 255];
        let ktx2 = build_synthetic_ktx2(VK_FORMAT_R8G8B8A8_UNORM, 2, 2, 0, &pixels);
        let decoded = decode_bounded_ktx2_rgba(&ktx2, 2048).expect("uncompressed RGBA8 KTX2 should decode");
        assert_eq!(decoded.width, 2);
        assert_eq!(decoded.height, 2);
        assert_eq!(decoded.rgba, pixels);
    }

    #[test]
    fn khr_texture_basisu_supercompressed_falls_back_to_ordinary_png_source() {
        // Build a 1x1 PNG fallback image.
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&[12, 34, 56, 255]).unwrap();
        }
        // Build a supercompressed BasisU KTX2 payload (supercompressionScheme = 1 -> unsupported).
        let basisu_ktx2 = build_synthetic_ktx2(0, 1, 1, 1, &[0xDE, 0xAD, 0xBE, 0xEF]);

        let mut raw_buf = Vec::new();
        let ktx_offset = 0;
        let ktx_len = basisu_ktx2.len();
        raw_buf.extend_from_slice(&basisu_ktx2);
        let png_offset = raw_buf.len();
        let png_len = png_bytes.len();
        raw_buf.extend_from_slice(&png_bytes);

        let gltf_json = format!(
            r#"{{
                "asset": {{ "version": "2.0" }},
                "buffers": [{{ "byteLength": {} }}],
                "bufferViews": [
                    {{ "buffer": 0, "byteOffset": {}, "byteLength": {} }},
                    {{ "buffer": 0, "byteOffset": {}, "byteLength": {} }}
                ],
                "images": [
                    {{ "bufferView": 0, "mimeType": "image/ktx2" }},
                    {{ "bufferView": 1, "mimeType": "image/png" }}
                ],
                "textures": [
                    {{
                        "source": 1,
                        "extensions": {{ "KHR_texture_basisu": {{ "source": 0 }} }}
                    }}
                ]
            }}"#,
            raw_buf.len(),
            ktx_offset,
            ktx_len,
            png_offset,
            png_len
        );
        let root: GltfRoot = serde_json::from_str(&gltf_json).unwrap();
        let mut decoded_images = BTreeMap::new();
        let mut budget = BuildBudget::with_limits(CodeModAssetBudget::standard());
        let slot = resolve_texture_slot(
            &root,
            &[Cow::Borrowed(raw_buf.as_slice())],
            0,
            None,
            None,
            true,
            MipKind::NoMips,
            "assets",
            &|_, _| Err("no sibling".into()),
            &mut decoded_images,
            &mut budget,
        )
        .expect("KHR_texture_basisu should fall back cleanly to ordinary PNG source")
        .expect("resolved texture slot expected");
        drop(raw_buf);
        let image = &decoded_images[&slot.key];
        assert_eq!(image.data.as_deref().unwrap(), &[12, 34, 56, 255]);
        assert_eq!(slot.key.image_idx, 1, "should have fallen back to PNG image index 1");
        assert_eq!(decoded_images.len(), 1);
        assert_eq!(budget.texture_bytes, 4);
    }
}
