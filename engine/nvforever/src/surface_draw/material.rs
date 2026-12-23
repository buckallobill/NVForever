//! The material a code-mod part is drawn with while it has a `surface` look, and how a look is
//! packed for `codemod_surface.wesl`.
//!
//! It is a type of its own, not more fields on [`CodemodPbrMaterial`]: a part without a look
//! keeps the material, the shader and the bindings it always had, on every graphics card.

use bevy::asset::{load_internal_asset, uuid_handle};
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use nvf_play::codemod_p2a::fnv_codemod::surface::{Blend, Bounds, Mask, Material as Look, WipeGrid, MAX_LAYERS_PER_MATERIAL};

use crate::codemod_gltf_pbr::{CodemodPbrExt, CodemodPbrUniform};

const LIBRARY: Handle<Shader> = uuid_handle!("d0a6d7de-0c0b-4c0e-9d3a-6f1f0e8a5b72");

/// Picture slots of one material: a picture used on both texture layouts takes two.
pub(super) const SLOTS: usize = 4;

pub(crate) type SurfaceMaterial = ExtendedMaterial<StandardMaterial, SurfaceExt>;

#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
pub(crate) struct LayerUniform {
    pub color: Vec4,
    pub shape: Vec4,
    pub finish: Vec4,
    pub source: UVec4,
}

/// `SurfaceUniform` of codemod_surface.wesl, field for field.
#[derive(Clone, Copy, Debug, Default, PartialEq, ShaderType, Reflect)]
pub(crate) struct SurfaceUniform {
    pub rest_x: Vec4,
    pub rest_y: Vec4,
    pub rest_z: Vec4,
    pub grid_min: Vec4,
    pub grid_scale: Vec4,
    pub tint: Vec4,
    pub finish: Vec4,
    pub tile_size: Vec4,
    pub counts: UVec4,
    pub layers: [LayerUniform; MAX_LAYERS_PER_MATERIAL],
}

/// The part's own extension, and the look on top of it.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
#[bind_group_data(SurfaceKey)]
pub(crate) struct SurfaceExt {
    /// As in [`CodemodPbrExt`]: vehicle paint and texture transforms stay under the look.
    #[uniform(100)]
    pub params: CodemodPbrUniform,
    #[texture(101)]
    #[sampler(102)]
    pub paint_kw: Option<Handle<Image>>,
    #[uniform(103)]
    pub look: SurfaceUniform,
    /// The mask pictures, a slice each. Its sampler reads every picture of the look, so it is
    /// always set ([`super::pictures::blank`] with no masks).
    #[texture(104, dimension = "2d_array")]
    #[sampler(105)]
    pub masks: Option<Handle<Image>>,
    #[texture(106)]
    pub color_map: Option<Handle<Image>>,
    #[texture(107, dimension = "3d")]
    pub wipe: Option<Handle<Image>>,
    #[texture(108, dimension = "2d_array")]
    pub tiles: Option<Handle<Image>>,
    #[texture(109, dimension = "2d_array")]
    pub tile_normals: Option<Handle<Image>>,
}

/// What a look needs of the shader; the rest is left out of the pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct SurfaceKey {
    /// The vertex's place at rest: rule masks, the wipe grid and tiles.
    pub rest: bool,
    pub wipe: bool,
    pub tiles: bool,
    /// It draws a painted mark, whose picture is in the colour map's place.
    pub ink: bool,
}

/// Of `counts.w`: a painted mark.
pub(super) const INK: u32 = 2;
/// Of `counts.w`: the alpha of the part's own picture says where a painted mark is left.
const INK_WORN: u32 = 4;

impl From<&SurfaceExt> for SurfaceKey {
    fn from(ext: &SurfaceExt) -> Self {
        let layers = &ext.look.layers[..(ext.look.counts.x as usize).min(MAX_LAYERS_PER_MATERIAL)];
        let (wipe, tiles) = (ext.wipe.is_some(), ext.tiles.is_some());
        Self { rest: wipe || tiles || layers.iter().any(|l| l.source.x >= RULE_HEIGHT), wipe, tiles, ink: ext.look.counts.w & INK != 0 }
    }
}

impl SurfaceKey {
    fn defs(self) -> impl Iterator<Item = &'static str> {
        [(true, "NVF_SURFACE"), (self.rest, "NVF_REST_POSE"), (self.wipe, "NVF_SURFACE_WIPE"), (self.tiles, "NVF_SURFACE_TILES"), (self.ink, "NVF_SURFACE_INK")]
            .into_iter()
            .filter_map(|(on, def)| on.then_some(def))
    }
}

impl MaterialExtension for SurfaceExt {
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Depth and shadows need no colour.
        if descriptor.vertex.shader_defs.contains(&"PREPASS_PIPELINE".into()) {
            return Ok(());
        }
        if key.bind_group_data.rest {
            descriptor.vertex.shader_defs.push("NVF_REST_POSE".into());
        }
        if let Some(fragment) = &mut descriptor.fragment {
            fragment.shader_defs.extend(key.bind_group_data.defs().map(Into::into));
        }
        if let Some(depth) = descriptor.depth_stencil.as_mut().filter(|_| key.bind_group_data.ink) {
            // The material's own only orders it among what is blended.
            depth.bias.constant = 1;
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        CodemodPbrExt::fragment_shader()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        CodemodPbrExt::deferred_fragment_shader()
    }
}

pub(super) fn plugin(app: &mut App) {
    load_internal_asset!(app, LIBRARY, "../codemod_surface.wesl", |s, _| Shader::from_wesl(s, "embedded://nvforever/codemod_surface.wesl"));
    app.add_plugins(MaterialPlugin::<SurfaceMaterial>::default());
}

const RULE_FULL: u32 = 0;
const RULE_MAP: u32 = 1;
const RULE_HEIGHT: u32 = 2;
const RULE_UP: u32 = 3;
/// `finish`: below 0 the shader leaves the value as it is.
const KEEP: f32 = -1.0;

/// The sampler of every picture of a look: repeats, as the file's own pictures do.
pub(super) fn sampler() -> ImageSampler {
    ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::ClampToEdge,
        ..ImageSamplerDescriptor::linear()
    })
}

/// The distinct pictures behind a look's masks, each with its texture layout. `None` when they
/// need more slots than there are.
pub(super) fn mask_slots(look: &Look) -> Option<Vec<(&str, u8)>> {
    let mut slots = Vec::new();
    for layer in &look.layers {
        if let Mask::Map { map, uv, .. } = &layer.mask {
            let slot = (map.as_str(), *uv);
            if !slots.contains(&slot) {
                slots.push(slot);
            }
        }
    }
    (slots.len() <= SLOTS).then_some(slots)
}

/// The look as the shader reads it. `from_mesh` takes the part's vertices to rest space. A wipe
/// that is the same all over needs no grid: it weakens the layers here. `slices` names the mask
/// array's pictures.
pub(super) fn pack(look: &Look, from_mesh: Mat4, wipe: Option<&WipeGrid>, slices: &[String]) -> SurfaceUniform {
    let slots = mask_slots(look).unwrap_or_default();
    let mut out = SurfaceUniform {
        rest_x: from_mesh.row(0),
        rest_y: from_mesh.row(1),
        rest_z: from_mesh.row(2),
        finish: Vec4::new(look.roughness.unwrap_or(KEEP), look.metallic.unwrap_or(KEEP), 0.0, 0.0),
        tile_size: Vec4::ONE,
        ..default()
    };
    let local = wipe.and_then(|w| w.local.as_ref());
    let left = |group: u8| wipe.filter(|_| local.is_none()).map_or(1.0, |w| f32::from(w.fill[usize::from(group)]) / 255.0);
    if let Some(Bounds { min, max }) = local.map(|l| l.bounds) {
        let (min, max) = (Vec3::from(min), Vec3::from(max));
        out.grid_min = min.extend(0.0);
        out.grid_scale = (max - min).max(Vec3::splat(1e-6)).recip().extend(0.0);
    }
    if look.base_color.is_some() || look.color_map.is_some() {
        out.tint = Vec3::from(look.base_color.unwrap_or([1.0; 3])).extend(1.0);
    }
    let on_second = slots.iter().enumerate().fold(u32::from(look.uv == 1) << SLOTS, |bits, (i, (_, uv))| bits | u32::from(*uv == 1) << i);
    let slice = |path: &str| slices.iter().position(|s| s == path).unwrap_or(0) as u32;
    let read = slots.iter().enumerate().fold(slots.len() as u32, |bits, (i, (path, _))| bits | slice(path) << (4 + 4 * i));
    out.counts = UVec4::new(look.layers.len().min(MAX_LAYERS_PER_MATERIAL) as u32, read, on_second, u32::from(look.color_map.is_some()));
    let mut tile = 0;
    for (to, layer) in out.layers.iter_mut().zip(&look.layers) {
        let (mut rule, mut channel, mut span) = (RULE_FULL, 0, [0.0; 2]);
        match &layer.mask {
            Mask::Full => {}
            Mask::Up => rule = RULE_UP,
            Mask::Height { low, high } => (rule, span) = (RULE_HEIGHT, [*low, *high]),
            Mask::Map { map, channel: c, uv } => {
                let slot = slots.iter().position(|s| *s == (map.as_str(), *uv)).unwrap_or(0) as u32;
                (rule, channel) = (RULE_MAP, slot * 4 + u32::from(*c));
            }
        }
        let mut more = layer.wipe.map_or(0, |group| u32::from(group) + 1);
        if let Some(t) = &layer.tile {
            if tile < SLOTS {
                out.tile_size[tile] = t.size;
                out.counts.w |= u32::from(t.normal.is_some()) << (8 + tile);
                tile += 1;
                more |= (tile as u32) << 3;
            }
        }
        *to = LayerUniform {
            color: Vec3::from(layer.color).extend(layer.strength * layer.wipe.map_or(1.0, left)),
            shape: Vec4::new(layer.cutoff, layer.softness, layer.edge_detail, layer.cover),
            finish: Vec4::new(layer.roughness.unwrap_or(KEEP), layer.metallic.unwrap_or(KEEP), span[0], span[1]),
            source: UVec4::new(rule, channel, u32::from(layer.blend == Blend::Multiply), more),
        };
    }
    out
}

/// Before the marks that are not painted: blended things are drawn by the distance of their
/// middle, and those of one part differ by up to this. What is behind a mark's own surface is
/// hidden by it, so being early costs nothing.
const INK_BIAS: f32 = -64.0;

/// The material of a painted mark on a part drawn with `under`: all of it, with `picture` for
/// paint. `worn`: the mod gave the part's picture, so its alpha means something; that of a file
/// whose material is opaque need not. `later`: how many painted pictures of the part go over it.
pub(super) fn ink(under: SurfaceMaterial, picture: Handle<Image>, worn: bool, later: usize) -> SurfaceMaterial {
    let SurfaceMaterial { mut base, mut extension } = under;
    let worn = worn || base.alpha_mode != AlphaMode::Opaque;
    base.alpha_mode = AlphaMode::Blend;
    base.depth_bias = INK_BIAS * (later + 1) as f32;
    extension.look.tint = Vec4::ZERO;
    extension.look.counts.w = (extension.look.counts.w & !1) | INK | if worn { INK_WORN } else { 0 };
    extension.color_map = Some(picture);
    SurfaceMaterial { base, extension }
}

/// Part of the way from one look's numbers to another's of the same layers, `t` from 0 to 1.
pub(super) fn between(from: &SurfaceUniform, to: &SurfaceUniform, t: f32) -> SurfaceUniform {
    let mut out = *to;
    for (now, was) in out.layers.iter_mut().zip(&from.layers) {
        now.color = was.color.lerp(now.color, t);
        now.shape = was.shape.lerp(now.shape, t);
        // No way leads to or from the part's own roughness.
        if was.finish.x != KEEP && now.finish.x != KEEP {
            now.finish.x = was.finish.x.lerp(now.finish.x, t);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_play::codemod_p2a::fnv_codemod::surface::{Layer, SurfaceState, Tile};

    fn map(path: &str, channel: u8, uv: u8) -> Mask {
        Mask::Map { map: path.into(), channel, uv }
    }

    fn look(layers: Vec<Layer>) -> Look {
        Look { layers, ..default() }
    }

    #[test]
    fn a_picture_is_one_slot_a_layout_and_too_many_are_refused() {
        let layers = [map("a", 0, 0), map("b", 2, 1), map("a", 3, 0), map("a", 1, 1)].map(|mask| Layer { mask, ..default() });
        let l = look(layers.to_vec());
        assert_eq!(mask_slots(&l), Some(vec![("a", 0), ("b", 1), ("a", 1)]));
        let u = pack(&l, Mat4::IDENTITY, None, &["b".into(), "a".into()]);
        // Three reads of two pictures: a is the second slice, b the first.
        assert_eq!(u.counts, UVec4::new(4, 0x1013, 0b110, 0));
        let channels: Vec<u32> = u.layers[..4].iter().map(|l| l.source.y).collect();
        assert_eq!(channels, [0, 6, 3, 9]);
        let five = (0..5).map(|i| Layer { mask: map(&i.to_string(), 0, 0), ..default() }).collect();
        assert_eq!(mask_slots(&look(five)), None);
    }

    #[test]
    fn what_a_look_does_not_name_stays_the_files() {
        let u = pack(&Look::default(), Mat4::IDENTITY, None, &[]);
        assert_eq!((u.tint.w, u.finish.x, u.finish.y, u.counts), (0.0, KEEP, KEEP, UVec4::ZERO));
        let u = pack(&Look { color_map: Some("c".into()), uv: 1, roughness: Some(0.0), ..default() }, Mat4::IDENTITY, None, &[]);
        assert_eq!((u.tint, u.finish.x, u.counts), (Vec4::ONE, 0.0, UVec4::new(0, 0, 16, 1)));
    }

    #[test]
    fn only_the_defs_a_look_needs_are_asked_for() {
        let key = |mask: Mask, wipe: bool| {
            let ext = SurfaceExt { look: pack(&look(vec![Layer { mask, ..default() }]), Mat4::IDENTITY, None, &[]), wipe: wipe.then(Handle::default), ..default() };
            SurfaceKey::from(&ext).defs().collect::<Vec<_>>()
        };
        assert_eq!(key(map("a", 0, 0), false), ["NVF_SURFACE"]);
        assert_eq!(key(Mask::Up, false), ["NVF_SURFACE", "NVF_REST_POSE"]);
        assert_eq!(key(Mask::Full, true), ["NVF_SURFACE", "NVF_REST_POSE", "NVF_SURFACE_WIPE"]);
    }

    #[test]
    fn a_painted_mark_has_its_parts_look_and_no_colour_map_of_it() {
        let look = Look { color_map: Some("c".into()), layers: vec![Layer { mask: Mask::Up, ..default() }], ..default() };
        let part = SurfaceMaterial { base: default(), extension: SurfaceExt { look: pack(&look, Mat4::IDENTITY, None, &[]), ..default() } };
        assert_eq!(ink(part.clone(), Handle::default(), true, 0).extension.look.counts.w, INK | INK_WORN);
        let made = ink(part.clone(), Handle::default(), false, 0).extension;
        let bias = |later| ink(part.clone(), Handle::default(), false, later).base.depth_bias;
        assert!(bias(1) < bias(0) && bias(0) < 0.0, "the older one is drawn first");
        assert_eq!((made.look.tint.w, made.look.counts.w), (0.0, INK));
        assert_eq!(made.look.layers, part.extension.look.layers);
        assert_eq!(SurfaceKey::from(&made).defs().collect::<Vec<_>>(), ["NVF_SURFACE", "NVF_REST_POSE", "NVF_SURFACE_INK"]);
        assert!(!SurfaceKey::from(&part.extension).ink);
    }

    #[test]
    fn an_even_wipe_weakens_its_layers_and_a_spot_takes_the_grid() {
        let bounds = Bounds { min: [0.0; 3], max: [2.0, 4.0, 8.0] };
        let mut state = SurfaceState::default();
        let dust = Layer { name: "dust".into(), wipe: Some(1), strength: 0.5, ..default() };
        state.materials.insert("m".into(), look(vec![dust, Layer { name: "sock".into(), ..default() }]));
        state.wipe_all(&["dust".into()], 1.0).expect("wipe");
        let packed = |state: &SurfaceState| pack(&state.materials["m"], Mat4::IDENTITY, state.wipe.as_ref(), &[]);
        assert_eq!(packed(&state).layers[0].color.w, 0.0);
        assert_eq!(packed(&state).layers[1].color.w, 1.0);
        state.wipe = None;
        state.wipe_spot(2, [1.0; 3], 0.5, 1.0, bounds).expect("spot");
        let u = packed(&state);
        assert_eq!((u.layers[0].color.w, u.layers[0].source.w), (0.5, 2));
        assert_eq!(u.grid_scale.truncate(), Vec3::new(0.5, 0.25, 0.125));
    }

    #[test]
    fn values_move_evenly_and_ask_for_no_other_shader() {
        let with = |strength, cutoff, roughness| {
            let layer = Layer { mask: map("a", 1, 0), strength, cutoff, roughness, ..default() };
            pack(&look(vec![layer, Layer { mask: Mask::Up, ..default() }]), Mat4::IDENTITY, None, &[])
        };
        let (from, to) = (with(1.0, 0.2, None), with(0.0, 0.6, Some(0.5)));
        let half = between(&from, &to, 0.5);
        assert!((half.layers[0].color.w - 0.5).abs() < 1e-6 && (half.layers[0].shape.x - 0.4).abs() < 1e-6);
        assert_eq!(half.layers[0].finish.x, 0.5);
        assert_eq!(between(&from, &to, 1.0), to);
        let key = |look| SurfaceKey::from(&SurfaceExt { look, ..default() });
        assert_eq!((key(from), key(half)), (key(to), key(to)));
    }

    #[test]
    fn tiles_take_their_slots_in_layer_order() {
        let tile = |size, normal: Option<&str>| Some(Tile { color: "t".into(), normal: normal.map(Into::into), roughness: None, size });
        let u = pack(&look(vec![Layer::default(), Layer { tile: tile(2.0, None), ..default() }, Layer { tile: tile(3.0, Some("n")), ..default() }]), Mat4::IDENTITY, None, &[]);
        assert_eq!(u.layers[..3].iter().map(|l| l.source.w >> 3).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!((u.tile_size.x, u.tile_size.y, u.counts.w), (2.0, 3.0, 1 << 9));
    }
}
