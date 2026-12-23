//! Surface state (API 0.4 `surface`): the look a mod gives one object on top of its file's own.
//! Materials with ordered layers, a grid that says where layers were wiped off, and marks.
//!
//! The types here are what the API takes, the engine keeps, the renderer reads, a save holds
//! and co-op sends. They know no object kind and no meaning of a layer or mark. Everything kept
//! is in rest space: the model file's own units and axes in its rest pose, before the object's
//! scale, so it stays put on a body that bends and is the same on every machine.
//!
//! [`SurfaceState::pack`] is the one byte form (saves and co-op), [`SurfaceState::unpack`] its
//! only reader; it takes nothing on trust. [`SurfaceDelta`] is the difference of two states.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::owned_handles::HandleToken;
use crate::phase2a::validate_asset_path;

mod grid;
pub mod share;
pub mod store;
pub use grid::{Bounds, CellBox, LocalWipe, WipeGrid, GRID, GROUPS};

pub const MAX_MATERIALS: usize = 8;
pub const MAX_LAYERS_PER_MATERIAL: usize = 16;
pub const MAX_LAYERS: usize = 64;
pub const MAX_TILES: usize = 4;
pub const MAX_MASK_MAPS: usize = 4;
pub const MAX_MARKS: usize = 40;
/// Names a mark keeps of the part it is on.
pub const MAX_MARK_PARTS: usize = 8;
pub const MAX_NAME_BYTES: usize = 64;
pub const MAX_SHEET_GRID: u8 = 32;
/// Rest-space positions and sizes stay inside this.
pub const MAX_COORD: f32 = 100_000.0;
pub const MAX_COLOR: f32 = 4.0;
/// Writes one mod may make in a frame.
pub const MAX_WRITES_PER_FRAME: usize = 128;
/// The longest [`SurfaceState::pack`]: a grid with no two equal neighbours, and the rest full.
pub const MAX_PACKED_BYTES: usize = 256 * 1024;

const MAX_GAME_PATH_BYTES: usize = 260;
const PICTURES: &[&str] = &[".png", ".jpg", ".jpeg", ".ktx2", ".dds"];
const PACK_VERSION: u8 = 1;

/// Linear colour.
pub type Color = [f32; 3];

/// Where a layer gathers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Mask {
    /// Everywhere.
    #[default]
    Full,
    /// One channel (0..=3) of a picture, on texture layout `uv` (0 or 1).
    Map { map: String, channel: u8, uv: u8 },
    /// Whole at and below `low`, none at and above `high`, along the rest pose's up axis.
    Height { low: f32, high: f32 },
    /// By how far the rest-pose surface faces up.
    Up,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend {
    #[default]
    Blend,
    Multiply,
}

/// A repeating surface laid on in rest space.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tile {
    pub color: String,
    pub normal: Option<String>,
    pub roughness: Option<String>,
    /// Rest length of one repeat.
    pub size: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub name: String,
    pub mask: Mask,
    pub color: Color,
    pub blend: Blend,
    /// 0 keeps the light and dark of what is below, 1 covers it.
    pub cover: f32,
    pub roughness: Option<f32>,
    pub metallic: Option<f32>,
    pub cutoff: f32,
    pub softness: f32,
    pub edge_detail: f32,
    /// How much of it there is now, 0..=1.
    pub strength: f32,
    /// Wipe group 0..=3: the channel of the wipe grid that takes it off.
    pub wipe: Option<u8>,
    pub tile: Option<Tile>,
}

impl Default for Layer {
    fn default() -> Self {
        Self {
            name: String::new(),
            mask: Mask::Full,
            color: [1.0; 3],
            blend: Blend::Blend,
            cover: 1.0,
            roughness: None,
            metallic: None,
            cutoff: 0.5,
            softness: 1.0,
            edge_detail: 0.0,
            strength: 1.0,
            wipe: None,
            tile: None,
        }
    }
}

/// The parts of a layer that change while an object is in use. A change of only these is
/// told and sent on its own, without the look.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Live {
    strength: f32,
    cutoff: f32,
    color: Color,
    roughness: Option<f32>,
}

impl Layer {
    fn live(&self) -> Live {
        Live { strength: self.strength, cutoff: self.cutoff, color: self.color, roughness: self.roughness }
    }

    fn set_live(&mut self, live: Live) {
        Live { strength: self.strength, cutoff: self.cutoff, color: self.color, roughness: self.roughness } = live;
    }
}

/// What replaces one named material's own look. `None` keeps the file's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Material {
    /// Takes the place of the file's own base colour picture, alpha too, on its texture layout.
    pub base_map: Option<String>,
    pub base_color: Option<Color>,
    pub color_map: Option<String>,
    /// Texture layout of `color_map`, 0 or 1.
    pub uv: u8,
    pub roughness: Option<f32>,
    pub metallic: Option<f32>,
    /// Bottom first.
    pub layers: Vec<Layer>,
}

/// What of a picture is background, by one value of each point: a point at `low` or below is
/// left out, one at `high` or above is whole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Background {
    pub of: Ground,
    pub low: f32,
    pub high: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Ground {
    /// The value is the picture's alpha.
    Alpha,
    /// How light the point is as stored, 0 to 1.
    Dark,
    /// How dark it is.
    Light,
    /// How far from this colour it is, both as stored: 1 is from black to white.
    Color(Color),
}

/// A small picture that stays where it was put on the surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// Counts up over the object's life, so the lowest is the oldest.
    pub id: u32,
    /// A picture of the mod, or `textures\....dds` out of the player's own game.
    pub sheet: String,
    /// Relief, in the same cells as `sheet`.
    pub normal_map: Option<String>,
    /// Shade, roughness and metal in red, green and blue, in the same cells.
    pub orm: Option<String>,
    /// Columns and rows of the sheet.
    pub grid: [u8; 2],
    /// This mark's column and row, from 0 at the top left.
    pub cell: [u8; 2],
    pub at: [f32; 3],
    /// Unit length, away from the surface.
    pub normal: [f32; 3],
    /// Radians about `normal`.
    pub angle: f32,
    /// Rest length of the picture's side.
    pub size: f32,
    pub strength: f32,
    /// The named nodes of the model it is on, outermost first, or the one name its mod gave.
    pub parts: Vec<String>,
    /// Left, top, right and bottom of the part of `sheet` that is shown, 0 to 1, for a grid of one
    /// cell. It keeps its shape: `size` is its longer side.
    pub area: Option<[f32; 4]>,
    pub background: Option<Background>,
    /// Its one colour, in place of the picture's; what is light and dark in it stays faintly.
    pub tint: Option<Color>,
    /// Times its colours as stored; 1 leaves them as they are.
    pub brightness: f32,
    /// Part of the surface's paint: wear, layers and wiping go over it as they do beside it.
    pub painted: bool,
}

/// Everything one object carries.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceState {
    /// By the material's name in the model file.
    pub materials: BTreeMap<String, Material>,
    /// By rising id.
    pub marks: Vec<Mark>,
    /// The id the next mark gets, less one.
    pub last_mark: u32,
    /// `None`: never wiped.
    pub wipe: Option<WipeGrid>,
}

/// What a call names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SurfaceTarget {
    /// A rig, mesh instance or vehicle of the mod.
    Handle(HandleToken),
    /// A persistent object of the mod, drawn or not.
    Persist(String),
    /// A placed game object. Reserved.
    Reference(u32),
    /// One item's surface id (`fnv_sim::inventory::Extra`). Reserved.
    Item(u32),
}

/// What a state belongs to, the same on every machine and in a save.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum SurfaceKey {
    /// A mod's persistent object: mod id, `persist_id`.
    Object(String, String),
    /// A placed game object, by reference id. Reserved.
    Reference(u32),
    /// An item's surface id. Reserved.
    Item(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Space {
    /// Game units, Z up. The renderer places it.
    #[default]
    World,
    Rest,
}

/// `surface.set`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfacePatch {
    /// `None` gives a material the file's own look back.
    pub materials: Vec<(String, Option<Material>)>,
    /// By layer name, in every material that has the layer. After `materials`.
    pub layers: Vec<(String, LayerPatch)>,
}

/// New values of a layer the object has; `None` leaves one as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayerPatch {
    pub strength: Option<f32>,
    pub cutoff: Option<f32>,
    pub color: Option<Color>,
    pub roughness: Option<f32>,
}

/// `surface.wipe`.
#[derive(Clone, Debug, PartialEq)]
pub struct WipeSpec {
    pub spot: Option<Spot>,
    pub layers: Vec<String>,
    /// -1..=1; positive takes off.
    pub amount: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: [f32; 3],
    pub radius: f32,
    pub space: Space,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MarkPatch {
    pub strength: Option<f32>,
    pub size: Option<f32>,
    pub angle: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MarkFilter {
    Id(u32),
    /// On this node or one under it.
    Part(String),
    /// Rest space.
    Near { at: [f32; 3], radius: f32 },
    All,
}

/// One write, as a call makes it.
#[derive(Clone, Debug, PartialEq)]
pub enum SurfaceOp {
    /// `None` drops the whole state.
    Set(Option<SurfacePatch>),
    Wipe(WipeSpec),
    Add { mark: Mark, space: Space },
    SetMark { id: u32, patch: MarkPatch },
    Remove(MarkFilter),
    /// The handle shows this persistent object's state; `None`: its own again.
    Mirror(Option<String>),
}

/// What changed on an object, for the renderer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dirty {
    pub look: bool,
    /// A layer's strength, cutoff, colour or roughness.
    pub strengths: bool,
    pub marks: bool,
    pub wipe: Option<CellBox>,
    /// There is no state any more: the file's own look.
    pub gone: bool,
}

impl Dirty {
    pub const ALL: Self = Self { look: true, strengths: true, marks: true, wipe: Some(CellBox::ALL), gone: false };
    pub const GONE: Self = Self { look: false, strengths: false, marks: false, wipe: None, gone: true };

    pub fn any(&self) -> bool {
        self.look || self.strengths || self.marks || self.wipe.is_some() || self.gone
    }

    /// This and then `next`.
    pub fn then(self, next: Self) -> Self {
        if next.gone {
            return Self::GONE;
        }
        if self.gone {
            return Self::ALL;
        }
        Self {
            look: self.look || next.look,
            strengths: self.strengths || next.strengths,
            marks: self.marks || next.marks,
            wipe: match (self.wipe, next.wipe) {
                (Some(a), Some(b)) => Some(a.union(b)),
                (a, b) => a.or(b),
            },
            gone: false,
        }
    }
}

/// A drawn object's state changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceChange {
    pub token: HandleToken,
    pub dirty: Dirty,
}

/// A world point waiting for its place in rest space; with no point, only the bounds are asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpaceRequest {
    pub id: u64,
    pub token: HandleToken,
    /// Game units, Z up.
    pub at: Option<[f32; 3]>,
    pub normal: Option<[f32; 3]>,
}

/// The renderer's answer, rest space. `at` and `normal` are unused when none was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceHit {
    pub at: [f32; 3],
    pub normal: [f32; 3],
    /// Rest length of one game unit.
    pub per_unit: f32,
    /// The model's box in its rest pose.
    pub bounds: Bounds,
    /// The named nodes from the model's root to the part that was hit, outermost first.
    pub parts: Vec<String>,
}

impl SpaceHit {
    /// The names a mark can keep, the innermost ones when there are too many.
    fn mark_parts(&self) -> Vec<String> {
        let good: Vec<_> = self.parts.iter().filter(|p| name(p, "part").is_ok()).cloned().collect();
        good[good.len().saturating_sub(MAX_MARK_PARTS)..].to_vec()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceErrorKind {
    Invalid,
    NotFound,
    Denied,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceError {
    pub kind: SurfaceErrorKind,
    pub message: String,
}

impl SurfaceError {
    pub fn new(kind: SurfaceErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into() }
    }

    fn not_found(message: impl Into<String>) -> Self {
        Self::new(SurfaceErrorKind::NotFound, message)
    }
}

impl From<String> for SurfaceError {
    fn from(message: String) -> Self {
        Self::new(SurfaceErrorKind::Invalid, message)
    }
}

impl std::fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn within(v: f32, low: f32, high: f32, what: &str) -> Result<(), String> {
    if (low..=high).contains(&v) {
        Ok(())
    } else {
        Err(format!("{what} must be {low}..={high}"))
    }
}

fn unit(v: Option<f32>, what: &str) -> Result<(), String> {
    v.map_or(Ok(()), |v| within(v, 0.0, 1.0, what))
}

fn point(p: [f32; 3], what: &str) -> Result<(), String> {
    p.iter().try_for_each(|&c| within(c, -MAX_COORD, MAX_COORD, what))
}

fn length(v: f32, what: &str) -> Result<(), String> {
    within(v, 0.0001, 10_000.0, what)
}

fn color(c: Color, what: &str) -> Result<(), String> {
    c.iter().try_for_each(|&c| within(c, 0.0, MAX_COLOR, what))
}

fn name(s: &str, what: &str) -> Result<(), String> {
    if s.is_empty() || s.len() > MAX_NAME_BYTES || s.chars().any(char::is_control) {
        return Err(format!("{what} name must be 1..={MAX_NAME_BYTES} bytes without control characters"));
    }
    Ok(())
}

fn picture(path: &str, what: &str) -> Result<(), String> {
    validate_asset_path(path, PICTURES, false, what)
}

/// Whether a mark's picture is one of the player's own game, not of the mod.
pub fn is_game_picture(path: &str) -> bool {
    path.get(..9).is_some_and(|start| start.eq_ignore_ascii_case("textures\\") || start.eq_ignore_ascii_case("textures/"))
}

fn sheet(path: &str) -> Result<(), String> {
    if !is_game_picture(path) {
        return picture(path, "sheet");
    }
    let plain = path.len() <= MAX_GAME_PATH_BYTES
        && path.to_ascii_lowercase().ends_with(".dds")
        && !path.bytes().any(|b| b < 0x20 || b == 0x7F || matches!(b, b':' | b'<' | b'>' | b'"' | b'|' | b'?' | b'*'))
        && path.split(['/', '\\']).all(|step| !matches!(step, "" | "." | ".."));
    if plain { Ok(()) } else { Err(format!("sheet {path:?} is not a texture path of the game")) }
}

fn layout(uv: u8) -> Result<(), String> {
    if uv > 1 {
        return Err("uv must be 0 or 1".into());
    }
    Ok(())
}

impl Tile {
    fn validate(&self) -> Result<(), String> {
        picture(&self.color, "tile color")?;
        self.normal.iter().try_for_each(|p| picture(p, "tile normal"))?;
        self.roughness.iter().try_for_each(|p| picture(p, "tile roughness"))?;
        length(self.size, "tile size")
    }
}

impl Layer {
    pub fn validate(&self) -> Result<(), String> {
        name(&self.name, "layer")?;
        match &self.mask {
            Mask::Full | Mask::Up => {}
            Mask::Map { map, channel, uv } => {
                picture(map, "mask map")?;
                layout(*uv)?;
                if *channel > 3 {
                    return Err("mask channel must be 1..=4".into());
                }
            }
            Mask::Height { low, high } => {
                within(*low, -MAX_COORD, MAX_COORD, "mask height")?;
                within(*high, -MAX_COORD, MAX_COORD, "mask height")?;
                if low >= high {
                    return Err("mask height must be {low, high}".into());
                }
            }
        }
        color(self.color, "layer color")?;
        within(self.cover, 0.0, 1.0, "cover")?;
        unit(self.roughness, "roughness")?;
        unit(self.metallic, "metallic")?;
        within(self.cutoff, -1.0, 2.0, "cutoff")?;
        within(self.softness, 0.001, 4.0, "softness")?;
        within(self.edge_detail, 0.0, 4.0, "edge_detail")?;
        within(self.strength, 0.0, 1.0, "strength")?;
        if self.wipe.is_some_and(|g| usize::from(g) >= GROUPS) {
            return Err(format!("wipe group must be 1..={GROUPS}"));
        }
        self.tile.as_ref().map_or(Ok(()), Tile::validate)
    }
}

impl LayerPatch {
    pub fn validate(&self) -> Result<(), String> {
        unit(self.strength, "strength")?;
        self.cutoff.map_or(Ok(()), |v| within(v, -1.0, 2.0, "cutoff"))?;
        self.color.map_or(Ok(()), |c| color(c, "layer color"))?;
        unit(self.roughness, "roughness")
    }
}

impl Material {
    pub fn validate(&self) -> Result<(), String> {
        self.base_map.iter().try_for_each(|p| picture(p, "base_map"))?;
        self.base_color.map_or(Ok(()), |c| color(c, "base_color"))?;
        self.color_map.iter().try_for_each(|p| picture(p, "color_map"))?;
        layout(self.uv)?;
        unit(self.roughness, "roughness")?;
        unit(self.metallic, "metallic")?;
        if self.layers.len() > MAX_LAYERS_PER_MATERIAL {
            return Err(format!("a material has at most {MAX_LAYERS_PER_MATERIAL} layers"));
        }
        let (mut names, mut maps, mut tiles) = (BTreeSet::new(), BTreeSet::new(), 0);
        for layer in &self.layers {
            layer.validate()?;
            if !names.insert(&layer.name) {
                return Err(format!("layer {} is in the material twice", layer.name));
            }
            if let Mask::Map { map, .. } = &layer.mask {
                maps.insert(map);
            }
            tiles += usize::from(layer.tile.is_some());
        }
        if maps.len() > MAX_MASK_MAPS {
            return Err(format!("a material has at most {MAX_MASK_MAPS} mask pictures"));
        }
        if tiles > MAX_TILES {
            return Err(format!("a material has at most {MAX_TILES} tiled layers"));
        }
        Ok(())
    }

    /// The same but for what is [`Live`].
    fn same_look(&self, other: &Self) -> bool {
        self.layers.len() == other.layers.len()
            && self.base_map == other.base_map
            && self.base_color == other.base_color
            && self.color_map == other.color_map
            && self.uv == other.uv
            && self.roughness == other.roughness
            && self.metallic == other.metallic
            && self.layers.iter().zip(&other.layers).all(|(a, b)| {
                let mut b = b.clone();
                b.set_live(a.live());
                *a == b
            })
    }
}

impl Mark {
    pub fn validate(&self) -> Result<(), String> {
        sheet(&self.sheet)?;
        if let Some(area) = self.area {
            area.iter().try_for_each(|&v| within(v, 0.0, 1.0, "area"))?;
            if area[0] >= area[2] || area[1] >= area[3] {
                return Err("area is left, top, right, bottom".into());
            }
            if self.grid != [1, 1] {
                return Err("a mark has a grid or an area, not both".into());
            }
        }
        if let Some(b) = &self.background {
            within(b.low, 0.0, 1.0, "background low")?;
            within(b.high, 0.0, 1.0, "background high")?;
            if b.low >= b.high {
                return Err("background low must be under high".into());
            }
            if let Ground::Color(c) = b.of {
                color(c, "background")?;
            }
        }
        self.tint.map_or(Ok(()), |c| color(c, "tint"))?;
        within(self.brightness, 0.0, 4.0, "brightness")?;
        let cut = self.painted || self.brightness != 1.0 || self.area.is_some() || self.background.is_some() || self.tint.is_some() || is_game_picture(&self.sheet);
        if cut && (self.normal_map.is_some() || self.orm.is_some()) {
            return Err("normal_map and orm go with a plain sheet of the mod only".into());
        }
        self.normal_map.iter().try_for_each(|p| picture(p, "normal_map"))?;
        self.orm.iter().try_for_each(|p| picture(p, "orm"))?;
        if self.parts.len() > MAX_MARK_PARTS {
            return Err(format!("a mark has at most {MAX_MARK_PARTS} part names"));
        }
        self.parts.iter().try_for_each(|p| name(p, "part"))?;
        for i in 0..2 {
            if self.grid[i] == 0 || self.grid[i] > MAX_SHEET_GRID || self.cell[i] >= self.grid[i] {
                return Err(format!("grid must be 1..={MAX_SHEET_GRID} each way and cell inside it"));
            }
        }
        point(self.at, "mark position")?;
        let n2 = self.normal.iter().map(|c| c * c).sum::<f32>();
        if !(0.98..=1.02).contains(&n2) {
            return Err("mark normal must have a direction".into());
        }
        within(self.angle, -1000.0, 1000.0, "angle")?;
        length(self.size, "size")?;
        within(self.strength, 0.0, 1.0, "strength")
    }
}

impl MarkPatch {
    pub fn validate(&self) -> Result<(), String> {
        unit(self.strength, "strength")?;
        self.size.map_or(Ok(()), |v| length(v, "size"))?;
        self.angle.map_or(Ok(()), |v| within(v, -1000.0, 1000.0, "angle"))
    }
}

/// `v` at unit length; none for one with no direction.
pub fn direction(v: [f32; 3]) -> Option<[f32; 3]> {
    let top = v.iter().fold(0.0_f32, |a, c| a.max(c.abs()));
    if !v.iter().all(|c| c.is_finite()) || top < 1e-12 {
        return None;
    }
    let s = v.map(|c| c / top);
    let len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    Some(s.map(|c| c / len))
}

impl WipeSpec {
    pub fn validate(&self) -> Result<(), String> {
        within(self.amount, -1.0, 1.0, "amount")?;
        if self.layers.is_empty() || self.layers.len() > MAX_LAYERS {
            return Err(format!("wipe names 1..={MAX_LAYERS} layers"));
        }
        self.layers.iter().try_for_each(|n| name(n, "layer"))?;
        if let Some(spot) = self.spot {
            // World points are farther out than any model is large.
            spot.at.iter().try_for_each(|&c| within(c, -1e7, 1e7, "at"))?;
            length(spot.radius, "radius")?;
        }
        Ok(())
    }
}

impl SurfaceState {
    /// Nothing that would draw or need keeping.
    pub fn is_empty(&self) -> bool {
        self.materials.is_empty() && self.marks.is_empty() && self.wipe.is_none()
    }

    /// Every bound of the contract. A state that came from a save or another machine passes
    /// here before anything reads it.
    pub fn validate(&self) -> Result<(), String> {
        if self.materials.len() > MAX_MATERIALS {
            return Err(format!("an object has at most {MAX_MATERIALS} materials"));
        }
        for (material, look) in &self.materials {
            name(material, "material")?;
            look.validate()?;
        }
        if self.materials.values().map(|m| m.layers.len()).sum::<usize>() > MAX_LAYERS {
            return Err(format!("an object has at most {MAX_LAYERS} layers"));
        }
        if self.marks.len() > MAX_MARKS {
            return Err(format!("an object has at most {MAX_MARKS} marks"));
        }
        self.marks.iter().try_for_each(Mark::validate)?;
        if !self.marks.windows(2).all(|w| w[0].id < w[1].id)
            || self.marks.first().is_some_and(|m| m.id == 0)
            || self.marks.last().is_some_and(|m| m.id > self.last_mark)
        {
            return Err("mark ids must rise".into());
        }
        self.wipe.as_ref().map_or(Ok(()), WipeGrid::validate)
    }

    fn layers_mut(&mut self) -> impl Iterator<Item = &mut Layer> {
        self.materials.values_mut().flat_map(|m| &mut m.layers)
    }

    fn layers(&self) -> impl Iterator<Item = &Layer> {
        self.materials.values().flat_map(|m| &m.layers)
    }

    /// `surface.set`. All or nothing. A layer the material already has keeps its strength.
    pub fn patch(&mut self, patch: &SurfacePatch) -> Result<Dirty, SurfaceError> {
        let mut next = self.materials.clone();
        for (material, look) in &patch.materials {
            name(material, "material")?;
            let Some(look) = look else {
                next.remove(material);
                continue;
            };
            look.validate()?;
            let mut look = look.clone();
            if let Some(old) = next.get(material) {
                for layer in &mut look.layers {
                    if let Some(had) = old.layers.iter().find(|l| l.name == layer.name) {
                        layer.strength = had.strength;
                    }
                }
            }
            next.insert(material.clone(), look);
        }
        if next.len() > MAX_MATERIALS {
            return Err(format!("an object has at most {MAX_MATERIALS} materials").into());
        }
        if next.values().map(|m| m.layers.len()).sum::<usize>() > MAX_LAYERS {
            return Err(format!("an object has at most {MAX_LAYERS} layers").into());
        }
        for (layer, now) in &patch.layers {
            now.validate()?;
            let mut found = false;
            for l in next.values_mut().flat_map(|m| &mut m.layers).filter(|l| &l.name == layer) {
                l.strength = now.strength.unwrap_or(l.strength);
                l.cutoff = now.cutoff.unwrap_or(l.cutoff);
                l.color = now.color.unwrap_or(l.color);
                l.roughness = now.roughness.or(l.roughness);
                found = true;
            }
            if !found {
                return Err(SurfaceError::not_found(format!("the object has no layer {layer}")));
            }
        }
        let dirty = looks_changed(&self.materials, &next);
        self.materials = next;
        Ok(dirty)
    }

    /// The wipe groups (bits) of the named layers, and whether one of them has none.
    pub fn groups(&self, layers: &[String]) -> Result<(u8, bool), SurfaceError> {
        let (mut groups, mut loose) = (0, false);
        for wanted in layers {
            let mut found = false;
            for layer in self.layers().filter(|l| &l.name == wanted) {
                found = true;
                match layer.wipe {
                    Some(g) => groups |= 1 << g,
                    None => loose = true,
                }
            }
            if !found {
                return Err(SurfaceError::not_found(format!("the object has no layer {wanted}")));
            }
        }
        Ok((groups, loose))
    }

    /// `surface.wipe` over the whole object: grouped layers on the grid, others by strength.
    pub fn wipe_all(&mut self, layers: &[String], amount: f32) -> Result<Dirty, SurfaceError> {
        within(amount, -1.0, 1.0, "amount")?;
        let (groups, _) = self.groups(layers)?;
        let mut dirty = Dirty::default();
        for layer in self.layers_mut().filter(|l| l.wipe.is_none() && layers.contains(&l.name)) {
            let next = (layer.strength - amount).clamp(0.0, 1.0);
            dirty.strengths |= next != layer.strength;
            layer.strength = next;
        }
        if groups != 0 && (amount > 0.0 || self.wipe.is_some()) {
            let grid = self.wipe.get_or_insert_with(WipeGrid::default);
            if grid.shift_all(groups, amount) {
                dirty.wipe = Some(CellBox::ALL);
            }
            self.drop_whole_grid();
        }
        Ok(dirty)
    }

    /// `surface.wipe` at a rest-space point. `bounds` is used only for the first spot.
    pub fn wipe_spot(&mut self, groups: u8, at: [f32; 3], radius: f32, amount: f32, bounds: Bounds) -> Result<Dirty, SurfaceError> {
        point(at, "at")?;
        length(radius, "radius")?;
        within(amount, -1.0, 1.0, "amount")?;
        bounds.validate()?;
        if groups == 0 || groups >> GROUPS != 0 {
            return Err("no such wipe group".to_string().into());
        }
        if amount <= 0.0 && self.wipe.is_none() {
            return Ok(Dirty::default());
        }
        let grid = self.wipe.get_or_insert_with(WipeGrid::default);
        let dirty = Dirty { wipe: grid.shift_spot(groups, at, radius, amount, bounds), ..Dirty::default() };
        self.drop_whole_grid();
        Ok(dirty)
    }

    fn drop_whole_grid(&mut self) {
        if self.wipe.as_ref().is_some_and(WipeGrid::is_whole) {
            self.wipe = None;
        }
    }

    /// `surface.add` in rest space. The mark's `id` is taken when it is free and higher than
    /// any before, else the next. Returns the id; the oldest mark goes when there are too many.
    pub fn add_mark(&mut self, mut mark: Mark) -> Result<(u32, Dirty), SurfaceError> {
        if mark.id <= self.last_mark || mark.id - self.last_mark > 1024 {
            mark.id = self.last_mark.checked_add(1).ok_or_else(|| "no mark ids left".to_string())?;
        }
        mark.validate()?;
        let id = mark.id;
        self.last_mark = id;
        self.marks.push(mark);
        if self.marks.len() > MAX_MARKS {
            // What passes over a surface makes room before what is painted on it; the new one stays.
            let oldest = self.marks[..MAX_MARKS].iter().position(|m| !m.painted).unwrap_or(0);
            self.marks.remove(oldest);
        }
        Ok((id, Dirty { marks: true, ..Dirty::default() }))
    }

    pub fn set_mark(&mut self, id: u32, patch: &MarkPatch) -> Result<Dirty, SurfaceError> {
        patch.validate()?;
        let mark = self.marks.iter_mut().find(|m| m.id == id)
            .ok_or_else(|| SurfaceError::not_found(format!("the object has no mark {id}")))?;
        let old = mark.clone();
        mark.strength = patch.strength.unwrap_or(mark.strength);
        mark.size = patch.size.unwrap_or(mark.size);
        mark.angle = patch.angle.unwrap_or(mark.angle);
        Ok(Dirty { marks: *mark != old, ..Dirty::default() })
    }

    pub fn remove_marks(&mut self, filter: &MarkFilter) -> Result<Dirty, SurfaceError> {
        let before = self.marks.len();
        match filter {
            MarkFilter::All => self.marks.clear(),
            MarkFilter::Part(part) => {
                name(part, "part")?;
                self.marks.retain(|m| !m.parts.contains(part));
            }
            MarkFilter::Id(id) => {
                self.marks.retain(|m| m.id != *id);
                if self.marks.len() == before {
                    return Err(SurfaceError::not_found(format!("the object has no mark {id}")));
                }
            }
            MarkFilter::Near { at, radius } => {
                point(*at, "near")?;
                length(*radius, "radius")?;
                self.marks.retain(|m| grid::distance2(m.at, *at) > radius * radius);
            }
        }
        Ok(Dirty { marks: self.marks.len() != before, ..Dirty::default() })
    }

    pub fn pack(&self) -> Vec<u8> {
        pack(self)
    }

    /// The state in `bytes`, if they hold a valid one and nothing else.
    pub fn unpack(bytes: &[u8]) -> Result<Self, String> {
        let state: Self = unpack(bytes)?;
        state.validate()?;
        Ok(state)
    }
}

fn pack<T: Serialize>(value: &T) -> Vec<u8> {
    // Plain data into a Vec: postcard has nothing to refuse here.
    postcard::to_extend(value, vec![PACK_VERSION]).unwrap_or_default()
}

fn unpack<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, String> {
    if bytes.len() > MAX_PACKED_BYTES {
        return Err("surface state too long".into());
    }
    let Some((&PACK_VERSION, rest)) = bytes.split_first() else {
        return Err("surface state of an unknown version".into());
    };
    let (value, left) = postcard::take_from_bytes(rest).map_err(|e| format!("surface state: {e}"))?;
    if !left.is_empty() {
        return Err("surface state: bytes left over".into());
    }
    Ok(value)
}

fn looks_changed(old: &BTreeMap<String, Material>, new: &BTreeMap<String, Material>) -> Dirty {
    let look = old.len() != new.len()
        || old.iter().zip(new).any(|((a, x), (b, y))| a != b || !x.same_look(y));
    let strengths = look
        || old.values().zip(new.values()).any(|(x, y)| {
            x.layers.iter().zip(&y.layers).any(|(a, b)| a.live() != b.live())
        });
    Dirty { look, strengths, ..Dirty::default() }
}

/// What makes one state into another.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SurfaceDelta {
    /// All of them, when more than what is live changed.
    materials: Option<BTreeMap<String, Material>>,
    /// Which material and layer, both by place, and its values.
    live: Vec<(u8, u8, Live)>,
    /// New and changed marks, by rising id.
    marks: Vec<Mark>,
    removed: Vec<u32>,
    last_mark: u32,
    wipe: grid::WipeDelta,
}

impl SurfaceDelta {
    pub fn between(old: &SurfaceState, new: &SurfaceState) -> Option<Self> {
        if old == new {
            return None;
        }
        let look = looks_changed(&old.materials, &new.materials);
        let mut live = Vec::new();
        if !look.look {
            for (m, (a, b)) in old.materials.values().zip(new.materials.values()).enumerate() {
                for (l, (a, b)) in a.layers.iter().zip(&b.layers).enumerate() {
                    if a.live() != b.live() {
                        live.push((m as u8, l as u8, b.live()));
                    }
                }
            }
        }
        Some(Self {
            materials: look.look.then(|| new.materials.clone()),
            live,
            marks: new.marks.iter().filter(|m| !old.marks.contains(m)).cloned().collect(),
            removed: old.marks.iter().map(|m| m.id).filter(|id| new.marks.iter().all(|m| m.id != *id)).collect(),
            last_mark: new.last_mark,
            wipe: grid::WipeDelta::between(old.wipe.as_ref(), new.wipe.as_ref()),
        })
    }

    pub fn pack(&self) -> Vec<u8> {
        pack(self)
    }

    pub fn unpack(bytes: &[u8]) -> Result<Self, String> {
        unpack(bytes)
    }

    /// `state` with this on top, or `state` as it was and why not.
    pub fn apply(self, state: &mut SurfaceState) -> Result<Dirty, String> {
        let mut next = state.clone();
        let mut dirty = Dirty::default();
        if let Some(materials) = self.materials {
            dirty = looks_changed(&next.materials, &materials);
            next.materials = materials;
        }
        for (m, l, live) in self.live {
            let layer = next.materials.values_mut().nth(m.into()).and_then(|m| m.layers.get_mut(usize::from(l)))
                .ok_or("values for a layer that is not there")?;
            layer.set_live(live);
            dirty.strengths = true;
        }
        dirty.marks = !self.marks.is_empty() || !self.removed.is_empty();
        next.marks.retain(|m| !self.removed.contains(&m.id) && self.marks.iter().all(|n| n.id != m.id));
        next.marks.extend(self.marks);
        next.marks.sort_by_key(|m| m.id);
        next.last_mark = self.last_mark;
        dirty.wipe = self.wipe.apply(&mut next.wipe)?;
        next.validate()?;
        *state = next;
        Ok(dirty)
    }
}

#[cfg(test)]
mod tests;
