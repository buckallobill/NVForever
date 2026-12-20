//! Heights from a landscape diffuse's alpha (#3486 part B, #3829): what the engine reads as a
//! terrain layer's height map when no authored set covers the layer (nvf-assets
//! `texture::alpha_height_image`), decided here from the file's bytes so `fnvtool pbr survey`
//! reports the same verdict for a ground pack. docs/spec-notes/pbr-materials.md "Heights from
//! a ground pack's diffuse alpha".
//!
//! [design] The ground packs made for the original's terrain parallax shaders keep a height
//! in the diffuse's alpha (DXT5) [documented: the public pages of those packs, quoted in
//! #3486]; reading it is NVForever's own choice, and its thresholds are its own.

use fnv_dds::{block_alpha, Dds, Format};

/// The least an alpha must vary by, in levels of 255, to be a height: an opaque or constant
/// one is none [design].
pub const ALPHA_HEIGHT_RANGE: u8 = 16;

/// The largest side of the level the alpha's range is judged on ([`ground_alpha`]) [design].
pub const JUDGED_SIDE: u32 = 256;

/// What a landscape diffuse's alpha gives the terrain ([`ground_alpha`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroundAlpha {
    /// A DXT5 file whose alpha varies by [`ALPHA_HEIGHT_RANGE`] or more: its alpha is the
    /// layer's height map. `level` is the level judged, `least` and `most` its alpha range.
    Height { level: usize, least: u8, most: u8 },
    /// Not a DDS file the parse takes (`fnv_dds::Dds::parse`): no height (the texture does
    /// not load either).
    Unreadable,
    /// A format whose alpha is never read as a height and has none to lose (DXT1, BC4, BC5,
    /// the layouts without alpha): the layer stays flat, quietly.
    NoAlpha,
    /// Every alpha is opaque (by a DX10 header's statement or every texel): none.
    Opaque,
    /// A DXT5 file whose alpha varies by less than [`ALPHA_HEIGHT_RANGE`] (`least` to `most`
    /// on the level judged): none.
    Flat { least: u8, most: u8 },
    /// A file with a real alpha the rule does not read: a DXT5 cube map or one whose sides are
    /// not multiples of 4, or another format with alpha (DXT3, BC7, the uncompressed ones)
    /// whose alpha is not all opaque. The layer stays flat and the engine says so once in
    /// its log; the text is the end of that line.
    Refused(String),
}

impl GroundAlpha {
    /// A short, stable name for listings.
    pub fn name(&self) -> &'static str {
        match self {
            GroundAlpha::Height { .. } => "height",
            GroundAlpha::Unreadable => "unreadable",
            GroundAlpha::NoAlpha => "no-alpha",
            GroundAlpha::Opaque => "opaque",
            GroundAlpha::Flat { .. } => "flat",
            GroundAlpha::Refused(_) => "format-not-read",
        }
    }
}

/// The verdict on a landscape diffuse's alpha, from the whole file's `bytes`: DXT5 only (its
/// blocks' alpha halves are BC4 blocks, copied without decoding [documented: Microsoft,
/// "Block Compression (Direct3D 10)", BC3 and BC4]), a flat 2D texture with sides in
/// multiples of 4, not stated opaque, whose alpha varies by at least [`ALPHA_HEIGHT_RANGE`]
/// on the largest level of at most [`JUDGED_SIDE`] texels a side (the smallest one if none
/// is). Other formats with alpha: [`GroundAlpha::Opaque`] when all opaque, else
/// [`GroundAlpha::Refused`].
pub fn ground_alpha(bytes: &[u8]) -> GroundAlpha {
    let Ok(dds) = Dds::parse(bytes) else { return GroundAlpha::Unreadable };
    let (w, h) = (dds.header.width, dds.header.height);
    match dds.format {
        Format::Dxt5 if dds.header.is_cubemap() || !w.is_multiple_of(4) || !h.is_multiple_of(4) => {
            return GroundAlpha::Refused(format!("is a DXT5 of {w}x{h} whose alpha is not read as a height (no cube, sides in multiples of 4)"));
        }
        Format::Dxt5 => {}
        Format::Dxt3 | Format::Bc7 | Format::A8R8G8B8 | Format::A8B8G8R8 | Format::A4R4G4B4 | Format::A8L8 => {
            if dds.alpha_opaque() || fnv_dds::alpha_all_opaque(bytes) == Some(true) {
                return GroundAlpha::Opaque;
            }
            return GroundAlpha::Refused(format!("is {:?}, whose alpha is not read as a height (DXT5 is)", dds.format));
        }
        _ => return GroundAlpha::NoAlpha,
    }
    if dds.alpha_opaque() {
        return GroundAlpha::Opaque;
    }
    let levels = &dds.levels[0];
    let level = (0..levels.len())
        .find(|&i| {
            let (lw, lh) = dds.header.level_dims(i as u32);
            lw.max(lh) <= JUDGED_SIDE
        })
        .unwrap_or(levels.len() - 1);
    let (mut least, mut most) = (255u8, 0u8);
    for b in levels[level].as_chunks::<16>().0 {
        for a in block_alpha(Format::Dxt5, b) {
            least = least.min(a);
            most = most.max(a);
        }
    }
    if most.saturating_sub(least) < ALPHA_HEIGHT_RANGE {
        return GroundAlpha::Flat { least, most };
    }
    GroundAlpha::Height { level, least, most }
}
