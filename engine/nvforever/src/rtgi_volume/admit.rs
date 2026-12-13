//! Whether a view may have a volume, asked before anything is made [design] (rtgi-volume.md
//! "Admission").

use crate::sun_visibility::{fullest_view_key, view_counts, world_material_counts, StageCounts};
use bevy::pbr::{MeshPipelineViewLayoutKey, MeshPipelineViewLayouts};
use bevy::render::render_resource::{TextureFormat, TextureFormatFeatureFlags, TextureUsages};
use bevy::render::renderer::{RenderAdapter, RenderDevice};

pub(super) const FORMAT: TextureFormat = TextureFormat::Rgba16Float;
pub(super) const USAGE: TextureUsages = TextureUsages::TEXTURE_BINDING.union(TextureUsages::COPY_DST);
/// Of a texture that live updates write (entry/live.rs): the kernel stores to it, and the check aid
/// copies it out.
pub(super) const LIVE_USAGE: TextureUsages = USAGE.union(TextureUsages::STORAGE_BINDING).union(TextureUsages::COPY_SRC);

/// The most bytes of a texture. Of one replacement the old one, the new one, its staging copy and the
/// main world's are four times that at the most; that counts the payload, and replacements still in
/// the queue add to it.
pub(super) const MOST_BYTES: u64 = 32 << 20;

/// The mesh bind group's, at the most: a lightmap, the morph targets, the mesh's and the skin's
/// uniforms where they are no storage buffers.
pub(super) const MESH: StageCounts = StageCounts { textures: 2, samplers: 2, uniforms: 4 };

/// The device's, as far as they concern this.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limits {
    pub(super) stage: StageCounts,
    pub(super) side: u32,
    /// [`FORMAT`] can be filtered and has [`USAGE`].
    pub(super) format: bool,
}

impl Limits {
    fn of(device: &RenderDevice, adapter: &RenderAdapter) -> Limits {
        let l = device.limits();
        let features = adapter.get_texture_format_features(FORMAT);
        Limits {
            stage: StageCounts { textures: l.max_sampled_textures_per_shader_stage, samplers: l.max_samplers_per_shader_stage, uniforms: l.max_uniform_buffers_per_shader_stage },
            side: l.max_texture_dimension_3d,
            format: features.flags.contains(TextureFormatFeatureFlags::FILTERABLE) && features.allowed_usages.contains(USAGE),
        }
    }
}

/// The key of the fullest view with a volume: the cloud shadows' ([`fullest_view_key`]), without
/// the light volume's arrays where they are not bound, and with what that one leaves out, the
/// tonemapping's table and the contact shadows' uniform (light_shadow_detail.rs). Without the RT
/// effects' bindings, which the cloud shadows' key holds: their own admission adds them
/// (rt_shadows/admit.rs `view_key`), and a device short of room for them keeps the volume.
pub(super) fn view_key(clouds: bool) -> MeshPipelineViewLayoutKey {
    let key = (fullest_view_key() | MeshPipelineViewLayoutKey::TONEMAP_IN_SHADER | MeshPipelineViewLayoutKey::CONTACT_SHADOWS | MeshPipelineViewLayoutKey::NVF_RTGI_VOLUME)
        .difference(MeshPipelineViewLayoutKey::NVF_RT_EFFECTS);
    if clouds {
        key
    } else {
        key.difference(MeshPipelineViewLayoutKey::NVF_CLOUD_VOLUME)
    }
}

/// The fullest pipeline's: the view's ([`view_key`]), the mesh's and the material's with the most, of
/// all that draw in the view, whether they read or not (the layout is theirs too).
pub(super) fn counts(device: &RenderDevice, layouts: &MeshPipelineViewLayouts, clouds: bool) -> StageCounts {
    view_counts(layouts, view_key(clouds)).plus(MESH).plus(world_material_counts(device).0)
}

/// Whether the device has room for a pipeline of `counts` and for a texture of these sides.
pub(super) fn admit(limits: &Limits, counts: StageCounts, atlas: [u32; 3]) -> Result<(), String> {
    for (what, has, limit) in [
        ("sampled textures", counts.textures, limits.stage.textures),
        ("samplers", counts.samplers, limits.stage.samplers),
        ("uniform buffers", counts.uniforms, limits.stage.uniforms),
    ] {
        if has > limit {
            return Err(format!("the fullest pipeline has {has} {what} in its fragment stage, the device allows {limit}"));
        }
    }
    if !limits.format {
        return Err(format!("{FORMAT:?} cannot be filtered or written here"));
    }
    texture(limits.side, atlas)
}

/// Whether the device can have a texture of these sides: none past `side` (its
/// `max_texture_dimension_3d`), at most [`MOST_BYTES`]. Asked by [`admit`] at the bind and by the
/// entry's worker before it makes its texture (gpu.rs `premake`), so that a side the device would
/// refuse is a refusal of the visit, never a validation error at the texture's creation.
pub(super) fn texture(side: u32, atlas: [u32; 3]) -> Result<(), String> {
    if let Some(over) = atlas.into_iter().find(|s| *s > side) {
        return Err(format!("a texture of {atlas:?} has a side of {over}, the device allows {side}"));
    }
    let bytes = atlas.iter().fold(8u64, |b, s| b.saturating_mul(u64::from(*s)));
    if bytes > MOST_BYTES {
        return Err(format!("a texture of {atlas:?} has {bytes} bytes, {MOST_BYTES} are allowed"));
    }
    Ok(())
}

/// Stage one of the entry's admission (docs/design/rtgi-entry.md "Admission"), asked once a device
/// before anything of a room is read: the ray queries the device was made with and the kernels'
/// limits (`nvf_rtgi_live::supported`), and the fullest view's layout, with the light volume's arrays,
/// and the format for the smallest texture. Stage two (the room's tables, the budget, the points)
/// is the entry's own; a bind still asks [`Asked`] of its texture.
pub(super) fn stage_one(device: &RenderDevice, adapter: &RenderAdapter, layouts: &MeshPipelineViewLayouts) -> Result<(), String> {
    nvf_rtgi_live::supported(device.wgpu_device())?;
    admit(&Limits::of(device, adapter), counts(device, layouts, true), super::EMPTY)
}

/// What was asked last, and the answer.
pub(super) struct Asked {
    pub(super) clouds: bool,
    pub(super) atlas: [u32; 3],
    pub(super) granted: Result<(), String>,
}

impl Asked {
    pub(super) fn of(device: &RenderDevice, adapter: &RenderAdapter, layouts: &MeshPipelineViewLayouts, clouds: bool, atlas: [u32; 3]) -> Asked {
        Asked { clouds, atlas, granted: admit(&Limits::of(device, adapter), counts(device, layouts, clouds), atlas) }
    }

    /// Whether the answer still is.
    pub(super) fn is_of(&self, clouds: bool, atlas: [u32; 3]) -> bool {
        (self.clouds, self.atlas) == (clouds, atlas)
    }
}
