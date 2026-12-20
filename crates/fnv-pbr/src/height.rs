//! Whether a material may draw a height map: the gate the engine asks (nvf-assets
//! `authored::height_gate`, for a set's `_p` and for a NIF's own slot-3 height map, and the
//! early test of `nif_spawn::shape_material_inner` that decides whether the file is loaded
//! at all) and `fnvtool pbr survey` reports, as one function of plain inputs; and the rule
//! the game's own height map adds to it, never on skin, eyes or hair ([`game_height_part`]).
//!
//! [design] Every rule here is NVForever's own (docs/spec-notes/pbr-materials.md "Height
//! maps"); none describes the original game.

/// Why a height map is not drawn on a material ([`height_gate`]). The engine counts skips by
/// these reasons for its exit summary (nvf-assets `authored::Stats`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HeightSkip {
    /// Alpha-tested (cut-outs), without the alpha-tested switch (`mask` of [`height_alpha`]).
    AlphaTested,
    /// Any other alpha mode but opaque (blends, fades, blended cut-outs, hair).
    Blended,
    DoubleSided,
    Decal,
    /// The drawn mesh has no tangents (a copy of a drawn mesh, a swap onto one, a shape
    /// whose tangents could not be made).
    NoTangents,
    /// Unlit, refracting, or eaten by an effect shader's holes.
    Other,
}

impl HeightSkip {
    pub const ALL: [HeightSkip; 6] = [HeightSkip::AlphaTested, HeightSkip::Blended, HeightSkip::DoubleSided, HeightSkip::Decal, HeightSkip::NoTangents, HeightSkip::Other];

    /// A short, stable, kebab-case name for listings (`fnvtool pbr survey`).
    pub fn name(self) -> &'static str {
        match self {
            HeightSkip::AlphaTested => "alpha-tested",
            HeightSkip::Blended => "blended",
            HeightSkip::DoubleSided => "double-sided",
            HeightSkip::Decal => "decal",
            HeightSkip::NoTangents => "no-tangents",
            HeightSkip::Other => "other",
        }
    }
}

/// How a shape's alpha is drawn, as far as the gate cares: the engine's `AlphaMode` folded
/// to three classes (nvf-assets `authored::alpha_class`: `Opaque`; `Mask` is tested; every
/// other mode, `Blend`, `Premultiplied`, `AlphaToCoverage`, `Add` and `Multiply`, blends).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaClass {
    Opaque,
    Tested,
    Blended,
}

/// What [`height_gate`] reads of a material and its mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeightInputs {
    /// Drawn without lighting.
    pub unlit: bool,
    /// Bends what lies behind it (the refraction flag, or a refracting copy).
    pub refract: bool,
    /// Any holes set-up of an effect shader: a holes value at or above 0 (255 included) or
    /// a holes texture. Never set on a material as a NIF builds it.
    pub holes: bool,
    pub alpha: AlphaClass,
    /// The run's alpha-tested switch (nvf-assets `authored::parallax_mask`, off by default).
    pub mask_switch: bool,
    pub double_sided: bool,
    pub decal: bool,
    /// The drawn mesh has tangents.
    pub tangents: bool,
}

/// Whether a shape drawn with `alpha` may take a height map, `mask` being the run's
/// alpha-tested switch: opaque always, alpha-tested only with the switch, anything else
/// never.
pub fn height_alpha(alpha: AlphaClass, mask: bool) -> Result<(), HeightSkip> {
    match alpha {
        AlphaClass::Opaque => Ok(()),
        AlphaClass::Tested if mask => Ok(()),
        AlphaClass::Tested => Err(HeightSkip::AlphaTested),
        AlphaClass::Blended => Err(HeightSkip::Blended),
    }
}

/// Whether a material may draw a height map: opaque (or alpha-tested under the alpha-tested
/// switch: [`height_alpha`]), single-sided, not a decal, lit, not refracting, without holes,
/// its drawn mesh having tangents [design, the stage 4 review A3]. The first failing test
/// names the reason, in this order: unlit, refracting or holes ([`HeightSkip::Other`]), the
/// alpha, double-sided, decal, tangents. Why: the depth prepass, the shadow passes and the
/// holes test read alpha at the unshifted texture coordinates, so a cut-out's or a blend's
/// coverage would not follow the shifted texels; the march takes the incoming tangent frame
/// without turning it for back faces; decals already lean on a depth bias (the engine's
/// `authored::height_gate` says more).
pub fn height_gate(i: &HeightInputs) -> Result<(), HeightSkip> {
    if i.unlit || i.refract || i.holes {
        Err(HeightSkip::Other)
    } else if let Err(why) = height_alpha(i.alpha, i.mask_switch) {
        Err(why)
    } else if i.double_sided {
        Err(HeightSkip::DoubleSided)
    } else if i.decal {
        Err(HeightSkip::Decal)
    } else if !i.tangents {
        Err(HeightSkip::NoTangents)
    } else {
        Ok(())
    }
}

/// An actor's part that never draws the game's own height map ([`game_height_part`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ActorPart {
    /// The skin shader (nvf-assets `Props::skin`; [`crate::shape::skin_shader`]).
    Skin,
    /// An eye (nvf-assets `Props::eye`; [`crate::shape::is_eye_shape`]).
    Eye,
    /// The hair flag (nvf-assets `Props::hair`; [`crate::shape::hair_flag`]).
    Hair,
}

impl ActorPart {
    pub const ALL: [ActorPart; 3] = [ActorPart::Skin, ActorPart::Eye, ActorPart::Hair];

    /// A short, stable name for listings (`fnvtool pbr survey`), distinct from every
    /// [`HeightSkip::name`].
    pub fn name(self) -> &'static str {
        match self {
            ActorPart::Skin => "skin",
            ActorPart::Eye => "eye",
            ActorPart::Hair => "hair",
        }
    }
}

/// Whether a shape may draw the game's own height map (texture-set slot 3 with the parallax
/// flag) as far as what it is goes: never on skin, eyes or hair, whose shading reads its maps
/// at the unshifted texture coordinates (the skin's curvature and tint, the eye's own iris
/// shift) [design, #5134]. The engine asks it beside [`height_gate`] before it loads the file
/// (nvf-assets `nif_spawn::shape_material_inner`); a set's height map is not asked it (a set
/// never reaches skin or hair: nvf-assets `authored::shape_eligible`). The first that holds
/// names the reason, in the order skin, eye, hair.
pub fn game_height_part(skin: bool, eye: bool, hair: bool) -> Result<(), ActorPart> {
    if skin {
        Err(ActorPart::Skin)
    } else if eye {
        Err(ActorPart::Eye)
    } else if hair {
        Err(ActorPart::Hair)
    } else {
        Ok(())
    }
}
