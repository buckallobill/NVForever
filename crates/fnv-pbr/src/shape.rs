//! What a NIF shape's properties say for its material, where the engine (nvf-assets
//! `nif_spawn.rs`) and `fnvtool pbr survey` must read them alike: the shader flags the
//! height-map rules ask, a shape's own height map (texture-set slot 3), whether it is an
//! actor's skin, eye or hair, the blend mode of an NiAlphaProperty and the double-sided draw
//! mode of an NiStencilProperty. Pure functions of the decoded field values; the walk over a
//! model's blocks stays with each caller.
//!
//! Flag meanings are nif.xml's [documented: nif.xml BSShaderFlags, BSShaderType, AlphaFlags,
//! StencilDrawMode]; the counts quoted are from the base game's archives (docs/spec-notes/nif.md
//! §6).

use crate::height::AlphaClass;

/// Whether a BSShaderPPLightingProperty's flags ask for parallax: BSShaderFlags bit 11
/// "Parallax_Shader_Index_15" [documented: nif.xml BSShaderFlags]. Bit 28
/// "Parallax_Occlusion" is not asked: no shape of the base game or its DLC sets it, and all
/// 510 shapes with a slot-3 texture set bit 11 [observed: the per-shape survey of upstream
/// issue #2979, counts only; docs/spec-notes/nif.md §6 "Parallax height maps"].
pub fn parallax_flag(shader_flags: i64) -> bool {
    shader_flags & (1 << 11) != 0
}

/// The shape is a decal: BSShaderFlags bit 26 "Decal_Single_Pass" or bit 27
/// "Dynamic_Decal_Single_Pass" [documented: nif.xml BSShaderFlags; docs/spec-notes/nif.md §6
/// "Decal flags"].
pub fn is_decal(shader_flags: i64) -> bool {
    shader_flags & (1 << 26 | 1 << 27) != 0
}

/// The shape bends what lies behind it instead of being drawn: BSShaderFlags bit 15
/// "Refraction" [documented: nif.xml BSShaderFlags; docs/spec-notes/explosion-effects.md §7].
pub fn refracts(shader_flags: i64) -> bool {
    shader_flags & (1 << 15) != 0
}

/// The game's own height map of a shape (#2979): texture-set slot 3 ("height"
/// [documented: nif.xml BSShaderTextureSet]) when the lit shader property has the parallax
/// flag ([`parallax_flag`]: `parallax`); `None` without the flag, on an unlit shape or with
/// an empty slot. `textures` are the slots as they stand (a record's texture set replaces
/// slot 3 as it replaces the others).
pub fn game_height_slot(textures: &[String], parallax: bool, unlit: bool) -> Option<&str> {
    textures.get(3).filter(|t| parallax && !unlit && !t.is_empty()).map(String::as_str)
}

/// BSShaderType 14 "SHADER_SKIN" [documented: nif.xml BSShaderType]. In
/// `Fallout - Meshes.bsa` the 255 visible shapes of this type are exactly those with the
/// "FaceGen" shader flag (bit 10), and all but 2 (which name no texture) name a head,
/// upper body or hand texture under `textures\characters\` [observed:
/// `crates/fnv-nif/examples/skin_survey.rs`, docs/spec-notes/actors.md §3.1].
pub const SHADER_SKIN: i64 = 14;

/// Whether a shader property draws an actor's skin: its `shader_type` field is
/// [`SHADER_SKIN`] (nvf-assets `nif_spawn::apply_property`, `Props::skin`).
pub fn skin_shader(shader_type: Option<i64>) -> bool {
    shader_type == Some(SHADER_SKIN)
}

/// BSShaderFlags bit 18 "Hair" [documented: nif.xml BSShaderFlags] (nvf-assets
/// `nif_spawn::apply_property`, `Props::hair`).
pub fn hair_flag(shader_flags: i64) -> bool {
    shader_flags & (1 << 18) != 0
}

/// Whether shader flags or texture paths identify an eye shape: BSShaderFlags bit 17
/// "Eye_Environment_Mapping" [documented: nif.xml BSShaderFlags], or texture slot 0 or 4
/// naming a path under `characters/eyes/` or containing `eyecubemap`, in either separator
/// and any case [design: the engine's rule, nvf-assets `nif_spawn::is_eye_shape`]. The engine
/// asks the slots again after an NiTexturingProperty's base texture or a record's texture set
/// replaces them; `0` stands for the flags then.
pub fn is_eye_shape(shader_flags: i64, textures: &[String]) -> bool {
    if shader_flags & (1 << 17) != 0 {
        return true;
    }
    let has_eye_path = |slot: usize| {
        textures.get(slot).is_some_and(|t| {
            let norm = t.replace('\\', "/").to_ascii_lowercase();
            norm.contains("characters/eyes/") || norm.contains("eyecubemap")
        })
    };
    has_eye_path(0) || has_eye_path(4)
}

/// When both test and blend are set, a threshold of this or more draws alpha-tested (the test
/// cuts the shape: weapon parts), a lower one blended (the test only trims nearly
/// transparent texels: dirty glass) [hypothesis, from `crates/fnv-nif/examples/alpha_survey.rs`,
/// docs/spec-notes/nif.md §6 "Alpha"].
pub const BLEND_TEST_CUT: i64 = 64;

/// How an NiAlphaProperty draws a shape ([`nif_alpha`]); the engine maps it one to one to
/// Bevy's `AlphaMode` (nvf-assets `nif_spawn::alpha_mode`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NifAlpha {
    Opaque,
    /// Alpha-tested: alpha at or above the cutoff (0 to 1) is drawn.
    Mask(f32),
    Blend,
    Add,
    Multiply,
}

impl NifAlpha {
    /// The class the height gate asks ([`AlphaClass`]).
    pub fn class(self) -> AlphaClass {
        match self {
            NifAlpha::Opaque => AlphaClass::Opaque,
            NifAlpha::Mask(_) => AlphaClass::Tested,
            NifAlpha::Blend | NifAlpha::Add | NifAlpha::Multiply => AlphaClass::Blended,
        }
    }
}

/// Blend mode for NiAlphaProperty `flags` and `threshold` [documented: nif.xml AlphaFlags:
/// bit 0 blend, bits 1-4 source and 5-8 destination factor (AlphaFunction: 0 ONE, 1 ZERO,
/// 2 SRC_COLOR, 4 DEST_COLOR, 6 SRC_ALPHA, 7 INV_SRC_ALPHA, ...), bit 9 alpha test, bits
/// 10-12 the test function (4 GREATER, 6 GREATER_EQUAL, ...)]. Fixed modes stand for the
/// factors, the nearest: destination ONE is additive, a source of ZERO or DEST_COLOR
/// multiplies. Blend and test together draw tested from a threshold of [`BLEND_TEST_CUT`]
/// up, blended below; additive stays additive. The mask keeps alpha at or above its cutoff,
/// so GREATER moves the cutoff half a step above the threshold.
pub fn nif_alpha(flags: i64, threshold: i64) -> NifAlpha {
    let (src, dst) = ((flags >> 1) & 0xF, (flags >> 5) & 0xF);
    let (blend, test) = (flags & 1 != 0, flags & 0x200 != 0);
    let strict = (flags >> 10) & 7 == 4;
    let cutoff = (threshold as f32 + if strict { 0.5 } else { 0.0 }) / 255.0;
    match (blend, test, src, dst) {
        (true, _, _, 0) => NifAlpha::Add,
        (false, true, _, _) => NifAlpha::Mask(cutoff),
        (true, true, _, _) if threshold >= BLEND_TEST_CUT => NifAlpha::Mask(cutoff),
        (true, _, 1 | 4, _) => NifAlpha::Multiply,
        (true, ..) => NifAlpha::Blend,
        _ => NifAlpha::Opaque,
    }
}

/// Whether an NiStencilProperty draw mode draws both faces: `3` `DRAW_BOTH` [documented:
/// nif.xml StencilDrawMode: 0 `DRAW_CCW_OR_BOTH`, 1 `DRAW_CCW`, 2 `DRAW_CW`, 3 `DRAW_BOTH`];
/// only the low two bits count.
pub fn stencil_double_sided(draw_mode: i64) -> bool {
    draw_mode & 3 == 3
}

/// Alpha cutoff for object LOD geometry without an NiAlphaProperty: alpha above 128 is drawn
/// [hypothesis: the game's value is not known; 128 with TEST_GREATER is the most common
/// setting of the alpha-tested `*_lod.nif` meshes, observed in
/// `crates/fnv-nif/examples/lod_alpha_survey.rs`; docs/spec-notes/world.md §7 "Objects"].
pub const LOD_BUILDING_CUT: f32 = 128.5 / 255.0;

/// How a shape's alpha is drawn before the vertex-alpha cut and the opaque-blend rule: its
/// NiAlphaProperty's mode (`alpha`: flags and threshold, [`nif_alpha`]); without one, object
/// LOD geometry (`lod_building`, BSShaderFlags2 bit 2) is tested at [`LOD_BUILDING_CUT`];
/// otherwise `unlit_branch` (the engine's rules for unlit shapes without the property, which
/// read a model's clips: nvf-assets `nif_spawn::shape_alpha_mode`), or opaque.
pub fn base_alpha(alpha: Option<(i64, i64)>, lod_building: bool, unlit_branch: Option<NifAlpha>) -> NifAlpha {
    match alpha {
        Some((flags, threshold)) => nif_alpha(flags, threshold),
        None if lod_building => NifAlpha::Mask(LOD_BUILDING_CUT),
        None => unlit_branch.unwrap_or(NifAlpha::Opaque),
    }
}

/// The cut of a shape drawn blended although its NiAlphaProperty would make it alpha-tested:
/// blend and test both set with a threshold from [`BLEND_TEST_CUT`] up, a shader that uses
/// vertex alpha (`vertex_alpha`), and some vertex alpha below 1 (`alpha_below_one`, asked
/// last). Its cutoff, or `None` for every other shape (docs/spec-notes/nif.md §6 "Vertex alpha
/// and the test"; nvf-assets `nif_spawn::blend_cut`).
pub fn blend_cut(alpha: Option<(i64, i64)>, vertex_alpha: bool, alpha_below_one: impl FnOnce() -> bool) -> Option<f32> {
    let (flags, threshold) = alpha?;
    if flags & 1 == 0 || !vertex_alpha {
        return None;
    }
    let NifAlpha::Mask(cutoff) = nif_alpha(flags, threshold) else { return None };
    alpha_below_one().then_some(cutoff)
}

/// What could give a blended shape an alpha below 1 besides its texture ([`blend_is_opaque`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Thinning {
    /// A vertex-alpha cut ([`blend_cut`]) applies.
    pub cut: bool,
    /// The shader takes the vertex alpha.
    pub vertex_alpha: bool,
    /// The NiMaterialProperty's alpha (1 without one).
    pub material_alpha: f32,
    /// A clip of the model drives the material's alpha.
    pub animated_alpha: bool,
    /// A view-angle falloff (unlit shapes).
    pub falloff: bool,
    pub unlit: bool,
    pub decal: bool,
    pub refract: bool,
    pub hair: bool,
    /// A window environment map (lit shader with bits 7 and 21).
    pub window_env: bool,
}

/// Whether nothing but its texture can give a shape an alpha below 1.
pub fn nothing_thins_it(t: &Thinning) -> bool {
    !t.cut && !t.vertex_alpha && t.material_alpha >= 1.0 && !t.animated_alpha && !t.falloff && !t.unlit && !t.decal && !t.refract && !t.hair && !t.window_env
}

/// Whether a shape that asks to be blended draws as an opaque one (#3230): it is drawn
/// blended (`blended`), its NiAlphaProperty (`alpha`) blends SRC_ALPHA / INV_SRC_ALPHA,
/// nothing thins it ([`nothing_thins_it`]) and every texel of its base texture is opaque
/// (`opaque_texture`, asked last) (nvf-assets `nif_spawn::blend_is_opaque`).
pub fn blend_is_opaque(alpha: Option<(i64, i64)>, blended: bool, thinning: &Thinning, opaque_texture: impl FnOnce() -> bool) -> bool {
    let Some((flags, _)) = alpha else { return false };
    let source_over = (flags >> 1) & 0xF == 6 && (flags >> 5) & 0xF == 7;
    blended && source_over && nothing_thins_it(thinning) && opaque_texture()
}

/// The glow map of a BSShaderPPLightingProperty: texture-set slot 2, unless the face-gen
/// (bit 10) or hair (bit 18) shader flag is set [documented: nif.xml BSShaderFlags,
/// BSShaderTextureSet], in which case slot 2 holds skin or hair maps.
pub fn glow_map(shader_flags: i64, textures: &[String]) -> Option<String> {
    if shader_flags & (1 << 10 | 1 << 18) != 0 {
        return None;
    }
    textures.get(2).filter(|t| !t.is_empty()).cloned()
}

/// BSShaderFlags bit 7 "Environment_Mapping" [documented: nif.xml].
pub fn env_flags(shader_flags: i64) -> bool {
    shader_flags & (1 << 7) != 0
}

/// Bits 7 and 21 "Environment_Mapping" and "Window_Environment_Mapping" [documented: nif.xml].
pub fn window_env_flags(shader_flags: i64) -> bool {
    shader_flags & (1 << 7) != 0 && shader_flags & (1 << 21) != 0
}
