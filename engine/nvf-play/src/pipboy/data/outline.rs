//! The Local Map's outline of the place (docs/spec-notes/pipboy.md §5.3; the owner's
//! playtest list 5, item 52: "the local map is not rendering anything").
//!
//! The original renders the area from above [observed: its Local Map screenshot]; this
//! draws a plan of the collision the physics world holds instead [design]: a grid of rays
//! cast straight down, a few hundred a frame until the grid is done, then one picture.
//!
//! - **Indoors** the rays start a little over the player's head ([`INTERIOR_START`]) so
//!   the ceiling and the floors above are not seen; a sample whose ray lands near the
//!   player's feet is floor, one landing higher is something standing on it (furniture,
//!   a counter), one landing nowhere (or far below) is outside the rooms. The floor is
//!   filled faintly, what stands on it a little brighter, and the edge between the rooms
//!   and the outside (or a step up of [`EDGE_STEP`]) is drawn bright: the walls.
//! - **Outdoors** the rays start high over the player ([`EXTERIOR_START`]); the ground is
//!   shaded by its slope as lit from the north-west, and a step of [`EDGE_STEP`] between
//!   neighbours (a building's wall, a cliff) is drawn bright.
//!
//! The physics world holds only the 3×3 cells round the player (`phys::cells`), so a ray
//! outdoors that lands nowhere is answered by the cell's landscape heights instead (the
//! caller's `ray`): the 5×5 cells round the player, as the original's local map shows
//! [observed: uGridsToLoad=5, the owner's INI], are drawn, their buildings only where
//! the physics world holds them.

use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};

pub(crate) mod grid;
pub use grid::Rejected;
pub(crate) use grid::{Basis, CheckedGrid, Limits, OutlineGrid, Request as GridRequest};

/// The local map's scale indoors, game units to a canvas unit at a magnification of 1
/// [design: outdoors it is 28, fitted to the owner's screenshot; a house at that scale is
/// a speck, so indoors the map is drawn 3.5 times closer].
pub const INTERIOR_SCALE: f32 = 8.0;
/// Samples apart, game units [design: about 3.4 canvas units at a magnification of 1,
/// indoors and out].
pub const INTERIOR_STEP: f32 = 28.0;
pub const EXTERIOR_STEP: f32 = 96.0;
/// VFS-relative path for High Res Local Maps' configuration INI (resolved case-insensitively
/// through `fnv_vfs::Vfs`) [documented: High Res Local Maps v1.2
/// (`https://www.nexusmods.com/newvegas/mods/77963`), shipped
/// `Data\NVSE\Plugins\HighResLocalMaps.ini`; no DLL or source code consulted].
pub const HIGH_RES_LOCAL_MAPS_INI_PATH: &str = "NVSE\\Plugins\\HighResLocalMaps.ini";
/// Default Local Map outline sample-density multiplier when `HighResLocalMaps.ini` is present
/// and `[Main] iResScale` is omitted or out of range [documented: High Res Local Maps v1.2
/// (`https://www.nexusmods.com/newvegas/mods/77963`), shipped `HighResLocalMaps.ini` comments:
/// `; Set the resolution`, `; 0 = 256`, `; 1 = 512 (Default)`, `; 2 = 1024`,
/// `; Other values will fall back to default`; no DLL or source code consulted; design: maps
/// `512 / 256 = 2x` onto NVForever's raycast outline sample-density multiplier].
pub const DEFAULT_HIGH_RES_SCALE: u32 = 2;
/// Upper clamp on the Local Map outline sample-density multiplier [design: corresponds to
/// `1024 / 256 = 4x` and keeps local-map raycast cost and RGBA texture memory bounded while
/// supporting `1x..=4x` multipliers].
pub const MAX_RES_SCALE: u32 = 4;

/// Parsed `Data\NVSE\Plugins\HighResLocalMaps.ini` configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighResLocalMapsConfig {
    /// Outline sample-density multiplier derived from `[Main] iResScale` (`0 => 1`, `1 => 2`,
    /// `2 => 4`, missing/other => `2`) [documented: High Res Local Maps v1.2
    /// (`https://www.nexusmods.com/newvegas/mods/77963`), shipped `HighResLocalMaps.ini`
    /// comments (`; 0 = 256`, `; 1 = 512 (Default)`, `; 2 = 1024`,
    /// `; Other values will fall back to default`); no DLL or source code consulted; design:
    /// maps those tiers to `1x`/`2x`/`4x` outline sample-density multipliers, while absent INI
    /// defaults to `1x` so unmodded vanilla stays unchanged].
    pub res_scale: u32,
}

impl Default for HighResLocalMapsConfig {
    fn default() -> Self {
        Self { res_scale: DEFAULT_HIGH_RES_SCALE }
    }
}

impl HighResLocalMapsConfig {
    /// Load `Data\NVSE\Plugins\HighResLocalMaps.ini` from `vfs` (case-insensitive). Returns
    /// `None` when absent or unreadable so unmodded vanilla local maps stay bit-for-bit
    /// unchanged [design].
    pub fn load_from_vfs(vfs: &fnv_vfs::Vfs) -> Option<Self> {
        let bytes = vfs.read(HIGH_RES_LOCAL_MAPS_INI_PATH)?.ok()?;
        let text = String::from_utf8_lossy(&bytes);
        Some(Self::parse(&text))
    }

    /// Parse `HighResLocalMaps.ini` text. Strips an optional UTF-8 BOM, ignores `;`/`#`
    /// comments and unknown sections/keys, matches `[Main]` and `iResScale`
    /// case-insensitively, and maps `0 => 1x`, `1 => 2x`, `2 => 4x` (other/missing => `2x`
    /// default) [documented: High Res Local Maps v1.2 shipped INI comments; design: outline
    /// sample-density multiplier mapping].
    pub fn parse(text: &str) -> Self {
        let mut raw_setting: Option<i64> = None;
        let mut in_main = false;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        for raw_line in text.lines() {
            let line = raw_line.split([';', '#']).next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                in_main = sec.trim().eq_ignore_ascii_case("main");
                continue;
            }
            if !in_main {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                if k.trim().eq_ignore_ascii_case("iResScale") {
                    raw_setting = v.trim().parse::<i64>().ok();
                }
            }
        }
        let res_scale = match raw_setting {
            Some(0) => 1,
            Some(1) => 2,
            Some(2) => 4,
            _ => DEFAULT_HIGH_RES_SCALE,
        };
        Self { res_scale }
    }
}
/// The grid covers the map's window at a magnification of 1 and this much more each way
/// [design].
const MARGIN: f32 = 1.15;
/// Outdoors the grid spans at least this many cells each way, game units: the 5×5 cells
/// round the player and the margin [design].
const EXTERIOR_SPAN: f32 = 5.0 * 4096.0 * MARGIN;
/// Where the rays start above the player's feet and how far down they reach, game units
/// [design: under an ordinary ceiling indoors; over the hills round the player outdoors].
pub const INTERIOR_START: f32 = 150.0;
pub const INTERIOR_REACH: f32 = 450.0;
pub const EXTERIOR_START: f32 = 8000.0;
pub const EXTERIOR_REACH: f32 = 20000.0;
/// Indoors a sample is floor when its ray lands within this of the player's feet, below
/// or above [design: a stair's steps and a rug count as floor].
const FLOOR_BAND: (f32, f32) = (120.0, 40.0);
/// A height step down to a neighbour drawn as an edge (on the higher side), game units:
/// indoors furniture and ledges, outdoors only walls and cliffs, not the hills' slopes
/// at the wider spacing [design].
pub const EDGE_STEP: f32 = 64.0;
pub const EXTERIOR_EDGE_STEP: f32 = 192.0;
/// Alpha of the fills and the edge (the picture is tinted amber where drawn) [design].
const FLOOR_ALPHA: u8 = 45;
const RAISED_ALPHA: u8 = 100;
const EDGE_ALPHA: u8 = 210;
/// Outdoors: the darkest and brightest ground's alpha [design].
const GROUND_ALPHA: (f32, f32) = (6.0, 50.0);

/// The player's height steps that make a new grid (another floor), game units [design].
const FEET_SNAP: f32 = 128.0;

/// The game units a grid covers across and down: the window at a magnification of 1 and
/// the margin, outdoors at least [`EXTERIOR_SPAN`].
fn extent(interior: bool, window: Vec2, scale: f32) -> Vec2 {
    let e = window * scale * MARGIN;
    if interior {
        e
    } else {
        e.max(Vec2::splat(EXTERIOR_SPAN))
    }
}

/// What a grid was made for (see [`Outline::key`]).
pub type OutlineKey = (Option<u32>, u32, [i32; 3]);

/// The grid of samples and the picture made of it.
#[derive(Debug)]
pub struct Outline {
    /// What the grid was made for: the interior (or `None` outdoors and the worldspace)
    /// and the grid's anchor (game x, y of its middle, snapped, and the feet's height to
    /// [`FEET_SNAP`]).
    pub key: OutlineKey,
    /// The grid's top left corner, game x and y (y the largest).
    pub origin: [f32; 2],
    pub step: f32,
    pub size: [usize; 2],
    pub interior: bool,
    /// The player's feet's height when the grid was begun.
    pub feet: f32,
    /// Where each ray landed (row by row from the top), as far as the grid is done.
    pub heights: Vec<Option<f32>>,
    /// Pre-seeded samples carried over from an overlapping outline (`Some(height_opt)` skips
    /// raycasting; `None` or indices past the end still cast a ray). Cleared once consumed.
    pub(crate) preseeded: Vec<Option<Option<f32>>>,
    pub image: Option<Handle<Image>>,
}

/// Whether two outlines' keys share the same cell/worldspace and height band.
pub(crate) fn same_place_key(a: &OutlineKey, b: &OutlineKey) -> bool {
    a.0 == b.0 && a.1 == b.1 && a.2[2] == b.2[2]
}

impl Outline {
    /// A grid for the map's window (`window`, canvas units) at `scale` game units a unit,
    /// round `centre` (game x, y), anchored to a lattice a quarter of its size so a little
    /// panning keeps it.
    pub fn new(interior: Option<u32>, world: u32, centre: [f32; 2], feet: f32, window: Vec2, scale: f32) -> Outline {
        Self::new_scaled(interior, world, centre, feet, window, scale, 1)
    }

    /// As [`Outline::new`], applying a `HighResLocalMaps.ini` outline sample-density multiplier
    /// [design].
    pub fn new_scaled(interior: Option<u32>, world: u32, centre: [f32; 2], feet: f32, window: Vec2, scale: f32, res_scale: u32) -> Outline {
        let o = Outline::sized_scaled(interior, world, centre, feet, window, scale, res_scale);
        Outline { heights: Vec::with_capacity(o.size[0] * o.size[1]), ..o }
    }

    /// A grid constructed from a pre-validated [`CheckedGrid`] descriptor, allocating the
    /// sample buffer only after all limits and integer bounds have been checked [design].
    pub(crate) fn from_checked(checked: CheckedGrid) -> Outline {
        let g = checked.grid();
        let size = g.size();
        Outline {
            key: g.key(),
            origin: g.origin(),
            step: g.step(),
            size,
            interior: g.key().0.is_some(),
            feet: g.feet(),
            heights: Vec::with_capacity(size[0] * size[1]),
            preseeded: Vec::new(),
            image: None,
        }
    }

    /// [`Outline::new`]'s grid with no room made for its samples.
    #[cfg(test)]
    pub(super) fn sized(interior: Option<u32>, world: u32, centre: [f32; 2], feet: f32, window: Vec2, scale: f32) -> Outline {
        Self::sized_scaled(interior, world, centre, feet, window, scale, 1)
    }

    /// As [`Outline::sized`], applying a `HighResLocalMaps.ini` outline sample-density multiplier
    /// [design].
    pub(super) fn sized_scaled(interior: Option<u32>, world: u32, centre: [f32; 2], feet: f32, window: Vec2, scale: f32, res_scale: u32) -> Outline {
        let grid = OutlineGrid::legacy_scaled(interior, world, centre, feet, window, scale, res_scale);
        Outline {
            key: grid.key(),
            origin: grid.origin(),
            step: grid.step(),
            size: grid.size(),
            interior: interior.is_some(),
            feet,
            heights: Vec::new(),
            preseeded: Vec::new(),
            image: None,
        }
    }

    /// The top left (game x, y, y the largest) and the size (game units) of the grid
    /// [`Outline::new`] would make for these, without making it: the Local Map's frame before
    /// its outline is begun (`super::view::LocalProjection`).
    pub fn frame_for(interior: Option<u32>, world: u32, centre: [f32; 2], feet: f32, window: Vec2, scale: f32) -> ([f32; 2], Vec2) {
        Self::frame_for_scaled(interior, world, centre, feet, window, scale, 1)
    }

    /// As [`Outline::frame_for`], applying a `HighResLocalMaps.ini` outline sample-density
    /// multiplier [design].
    pub fn frame_for_scaled(interior: Option<u32>, world: u32, centre: [f32; 2], feet: f32, window: Vec2, scale: f32, res_scale: u32) -> ([f32; 2], Vec2) {
        let o = Outline::sized_scaled(interior, world, centre, feet, window, scale, res_scale);
        (o.origin, Vec2::new(o.size[0] as f32, o.size[1] as f32) * o.step)
    }

    /// The key a grid for these would have (to tell whether the one made still serves).
    pub fn key_for(interior: Option<u32>, world: u32, centre: [f32; 2], feet: f32, window: Vec2, scale: f32) -> OutlineKey {
        let snap = extent(interior.is_some(), window, scale) / 4.0;
        (interior, world, [(centre[0] / snap.x).round() as i32, (centre[1] / snap.y).round() as i32, (feet / FEET_SNAP).round() as i32])
    }

    pub fn done(&self) -> bool {
        self.heights.len() >= self.size[0] * self.size[1]
    }

    /// Whether the world rectangle `[min_x, max_x] x [min_y, max_y]` fits inside this grid's bounds.
    pub(crate) fn covers_rect(&self, min_x: f32, max_x: f32, min_y: f32, max_y: f32) -> bool {
        let west = self.origin[0];
        let east = self.origin[0] + self.size[0] as f32 * self.step;
        let north = self.origin[1];
        let south = self.origin[1] - self.size[1] as f32 * self.step;
        min_x >= west && max_x <= east && min_y >= south && max_y <= north
    }

    /// Reuse already-cast samples from overlapping same-place outlines of the same step size so
    /// panning only casts rays for newly exposed strips. Donors are checked in slice order.
    pub(crate) fn seed_from(&mut self, donors: &[&Outline]) {
        if !self.step.is_finite() || self.step <= 0.0 {
            return;
        }
        let total = self.size[0].saturating_mul(self.size[1]);
        if total == 0 || !self.heights.is_empty() {
            return;
        }
        let west = self.origin[0];
        let east = self.origin[0] + self.size[0] as f32 * self.step;
        let north = self.origin[1];
        let south = self.origin[1] - self.size[1] as f32 * self.step;
        let half_tol = 0.55 * self.step;

        for &donor in donors {
            if !same_place_key(&donor.key, &self.key) || (donor.step - self.step).abs() > 1e-4 || donor.heights.is_empty() || donor.size[0] == 0 || donor.size[1] == 0 {
                continue;
            }
            let d_west = donor.origin[0];
            let d_east = donor.origin[0] + donor.size[0] as f32 * donor.step;
            let d_north = donor.origin[1];
            let d_south = donor.origin[1] - donor.size[1] as f32 * donor.step;
            if west >= d_east || east <= d_west || south >= d_north || north <= d_south {
                continue;
            }
            let cols: Vec<Option<usize>> = (0..self.size[0])
                .map(|x| {
                    let wx = self.origin[0] + (x as f32 + 0.5) * self.step;
                    let c = ((wx - donor.origin[0]) / donor.step - 0.5).round() as isize;
                    (0..donor.size[0] as isize).contains(&c).then_some(c as usize).filter(|&cu| {
                        let d_wx = donor.origin[0] + (cu as f32 + 0.5) * donor.step;
                        (d_wx - wx).abs() <= half_tol
                    })
                })
                .collect();
            let rows: Vec<Option<usize>> = (0..self.size[1])
                .map(|y| {
                    let wy = self.origin[1] - (y as f32 + 0.5) * self.step;
                    let r = ((donor.origin[1] - wy) / donor.step - 0.5).round() as isize;
                    (0..donor.size[1] as isize).contains(&r).then_some(r as usize).filter(|&ru| {
                        let d_wy = donor.origin[1] - (ru as f32 + 0.5) * donor.step;
                        (d_wy - wy).abs() <= half_tol
                    })
                })
                .collect();
            if !cols.iter().any(Option::is_some) || !rows.iter().any(Option::is_some) {
                continue;
            }
            if self.preseeded.is_empty() {
                self.preseeded.resize(total, None);
            }
            for (y, &dr) in rows.iter().enumerate() {
                let Some(dr) = dr else { continue };
                let src_row = dr * donor.size[0];
                if src_row >= donor.heights.len() {
                    break;
                }
                let dst_row = y * self.size[0];
                for (x, &dc) in cols.iter().enumerate() {
                    let Some(dc) = dc else { continue };
                    let idx = dst_row + x;
                    if self.preseeded[idx].is_some() {
                        continue;
                    }
                    if let Some(&h) = donor.heights.get(src_row + dc) {
                        self.preseeded[idx] = Some(h);
                    }
                }
            }
        }
    }

    fn flush_preseeded(&mut self) {
        let total = self.size[0] * self.size[1];
        while self.heights.len() < total {
            let i = self.heights.len();
            let Some(Some(cached)) = self.preseeded.get(i).copied() else { break };
            self.heights.push(cached);
        }
        if !self.preseeded.is_empty() && self.heights.len() >= self.preseeded.len() {
            self.preseeded.clear();
            self.preseeded.shrink_to_fit();
        }
    }

    /// Reserve up to `ray_budget` uncached sample slots (flushing any pre-seeded runs for free)
    /// and return `(height_index, ray_origin, reach)` for each slot that still needs a raycast.
    pub(crate) fn collect_pending(&mut self, ray_budget: usize) -> Vec<(usize, [f32; 3], f32)> {
        let (start, reach) = if self.interior { (INTERIOR_START, INTERIOR_REACH) } else { (EXTERIOR_START, EXTERIOR_REACH) };
        let total = self.size[0] * self.size[1];
        let mut rays = Vec::new();
        self.flush_preseeded();
        for _ in 0..ray_budget {
            let i = self.heights.len();
            if i >= total {
                break;
            }
            let [x, y] = self.point(i);
            self.heights.push(None);
            rays.push((i, [x, y, self.feet + start], reach));
            self.flush_preseeded();
        }
        rays
    }

    /// The game point of sample `i`'s middle.
    fn point(&self, i: usize) -> [f32; 2] {
        let (x, y) = (i % self.size[0], i / self.size[0]);
        [self.origin[0] + (x as f32 + 0.5) * self.step, self.origin[1] - (y as f32 + 0.5) * self.step]
    }

    /// Cast up to `budget` more rays; `ray(origin, reach)` gives the height where a ray
    /// straight down from `origin` lands. Pre-seeded samples advance without consuming `budget`.
    pub fn advance(&mut self, budget: usize, mut ray: impl FnMut([f32; 3], f32) -> Option<f32>) {
        let (start, reach) = if self.interior { (INTERIOR_START, INTERIOR_REACH) } else { (EXTERIOR_START, EXTERIOR_REACH) };
        let total = self.size[0] * self.size[1];
        self.flush_preseeded();
        for _ in 0..budget {
            let i = self.heights.len();
            if i >= total {
                break;
            }
            let [x, y] = self.point(i);
            self.heights.push(ray([x, y, self.feet + start], reach));
            self.flush_preseeded();
        }
    }

    /// The picture's alpha, row by row from the top ([`Outline`]'s rules).
    pub fn alpha(&self) -> Vec<u8> {
        let [w, h] = self.size;
        let at = |x: i64, y: i64| -> Option<f32> {
            if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                return None;
            }
            self.heights.get(y as usize * w + x as usize).copied().flatten()
        };
        let mut out = vec![0u8; w * h];
        for y in 0..h as i64 {
            for x in 0..w as i64 {
                let Some(z) = at(x, y) else { continue };
                let near = [at(x - 1, y), at(x + 1, y), at(x, y - 1), at(x, y + 1)];
                let a = if self.interior {
                    let rel = z - self.feet;
                    let solid = |v: Option<f32>| v.is_some_and(|v| v - self.feet >= -FLOOR_BAND.0);
                    if rel < -FLOOR_BAND.0 {
                        0
                    } else if near.iter().any(|&n| !solid(n) || n.is_some_and(|n| z - n >= EDGE_STEP)) {
                        EDGE_ALPHA
                    } else if rel > FLOOR_BAND.1 {
                        RAISED_ALPHA
                    } else {
                        FLOOR_ALPHA
                    }
                } else if near.iter().any(|&n| n.is_some_and(|n| z - n >= EXTERIOR_EDGE_STEP)) {
                    EDGE_ALPHA
                } else {
                    // The slope lit from the north-west (up and left on the map).
                    let dx = (at(x + 1, y).unwrap_or(z) - at(x - 1, y).unwrap_or(z)) / (2.0 * self.step);
                    let dy = (at(x, y - 1).unwrap_or(z) - at(x, y + 1).unwrap_or(z)) / (2.0 * self.step);
                    let n = Vec3::new(-dx, -dy, 1.0).normalize();
                    let light = Vec3::new(-1.0, 1.0, 1.5).normalize();
                    let lit = n.dot(light).clamp(0.0, 1.0);
                    (GROUND_ALPHA.0 + (GROUND_ALPHA.1 - GROUND_ALPHA.0) * lit).round() as u8
                };
                out[y as usize * w + x as usize] = a;
            }
        }
        out
    }

    /// The picture: white of the alpha [`Outline::alpha`] gives (tinted when drawn).
    pub fn picture(&self) -> Image {
        let rgba: Vec<u8> = self.alpha().into_iter().flat_map(|a| [255, 255, 255, a]).collect();
        let size = Extent3d { width: self.size[0] as u32, height: self.size[1] as u32, depth_or_array_layers: 1 };
        let mut image = Image::new(size, TextureDimension::D2, rgba, TextureFormat::Rgba8Unorm, RenderAssetUsages::default());
        image.sampler = ImageSampler::linear();
        image
    }

    /// Write this outline's RGBA texels into an existing `Image` in place so a registered
    /// recipient can retain one stable `Handle<Image>` across updates [design].
    pub(crate) fn write_picture_into(&self, dst: &mut Image) {
        *dst = self.picture();
    }

    /// How many samples landed somewhere.
    pub fn hits(&self) -> usize {
        self.heights.iter().filter(|h| h.is_some()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A room 10 × 6 samples with a table, in a grid of 14 × 10.
    fn room() -> Outline {
        let mut o = Outline::new(Some(1), 2, [0.0, 0.0], 0.0, Vec2::new(14.0, 10.0) * INTERIOR_STEP / MARGIN / INTERIOR_SCALE, INTERIOR_SCALE);
        o.size = [14, 10];
        o.origin = [0.0, 0.0];
        o.advance(1000, |p, _| {
            let (x, y) = ((p[0] / INTERIOR_STEP) as i32, (-p[1] / INTERIOR_STEP) as i32);
            let inside = (2..12).contains(&x) && (2..8).contains(&y);
            let table = (6..8).contains(&x) && (4..6).contains(&y);
            inside.then_some(if table { 80.0 } else { 0.0 })
        });
        o
    }

    #[test]
    fn a_room_is_floor_inside_walls() {
        let o = room();
        assert!(o.done());
        assert_eq!(o.hits(), 60);
        let a = o.alpha();
        let at = |x: usize, y: usize| a[y * 14 + x];
        // Outside, the walls at the room's edge, the floor and the table.
        assert_eq!(at(0, 0), 0);
        assert_eq!(at(2, 2), EDGE_ALPHA);
        assert_eq!(at(11, 5), EDGE_ALPHA);
        assert_eq!(at(3, 3), FLOOR_ALPHA);
        // The table's edge is drawn on the table, the floor beside it stays floor.
        assert_eq!(at(6, 4), EDGE_ALPHA);
        assert_eq!(at(5, 4), FLOOR_ALPHA);
    }

    #[test]
    fn the_grid_is_kept_while_the_map_pans_a_little() {
        let w = Vec2::new(855.0, 500.0);
        let a = Outline::key_for(None, 7, [1000.0, 1000.0], 0.0, w, 28.0);
        assert_eq!(a, Outline::key_for(None, 7, [1500.0, 1300.0], 30.0, w, 28.0));
        assert_ne!(a, Outline::key_for(None, 7, [9000.0, 1000.0], 0.0, w, 28.0));
        // Another floor.
        assert_ne!(a, Outline::key_for(None, 7, [1000.0, 1000.0], 300.0, w, 28.0));
        let o = Outline::new(None, 7, [1000.0, 1000.0], 0.0, w, 28.0);
        assert_eq!(o.key, a);
        // It covers the window round its anchor, and the 5×5 cells.
        assert!(o.size[0] as f32 * o.step >= w.x * 28.0);
        assert!(o.size[1] as f32 * o.step >= 5.0 * 4096.0);
    }

    #[test]
    fn slopes_outdoors_are_shaded_and_cliffs_edged() {
        let mut o = Outline::new(None, 1, [0.0, 0.0], 0.0, Vec2::new(10.0, 10.0), 28.0);
        o.size = [8, 4];
        o.origin = [0.0, 0.0];
        o.heights.clear();
        o.advance(100, |p, _| Some(if p[0] > 4.0 * EXTERIOR_STEP { 500.0 } else { p[0] * 0.2 }));
        let a = o.alpha();
        // The cliff between columns 3 and 4 drawn on its top; the gentle slope shaded
        // between the limits.
        assert_ne!(a[3], EDGE_ALPHA);
        assert_eq!(a[4], EDGE_ALPHA);
        assert!(a[1] as f32 >= GROUND_ALPHA.0 && (a[1] as f32) <= GROUND_ALPHA.1);
    }

    #[test]
    fn high_res_local_maps_ini_parses_documented_tiers_and_falls_back_to_default() {
        assert_eq!(HighResLocalMapsConfig::parse("").res_scale, DEFAULT_HIGH_RES_SCALE);
        assert_eq!(HighResLocalMapsConfig::parse("[Main]\niResScale=0\n").res_scale, 1);
        assert_eq!(HighResLocalMapsConfig::parse("[Main]\niResScale= 1\n").res_scale, 2);
        assert_eq!(HighResLocalMapsConfig::parse("\u{feff}; comment\n[MAIN]\n  iresscale = 2 ; inline\n").res_scale, MAX_RES_SCALE);
        assert_eq!(HighResLocalMapsConfig::parse("[Other]\niResScale=0\n").res_scale, DEFAULT_HIGH_RES_SCALE);
        assert_eq!(HighResLocalMapsConfig::parse("[Main]\niResScale=-5\n").res_scale, DEFAULT_HIGH_RES_SCALE);
        assert_eq!(HighResLocalMapsConfig::parse("[Main]\niResScale=99\n").res_scale, DEFAULT_HIGH_RES_SCALE);
        assert_eq!(HighResLocalMapsConfig::parse("[Main]\niResScale=not_a_number\n").res_scale, DEFAULT_HIGH_RES_SCALE);
    }

    #[test]
    fn high_res_local_maps_ini_loads_from_vfs_and_defaults_none_when_absent() {
        let dir = std::env::temp_dir().join(format!("nvf-hrlm-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let vfs_absent = fnv_vfs::Vfs::open(&dir, &[]).unwrap();
        assert!(HighResLocalMapsConfig::load_from_vfs(&vfs_absent).is_none());

        let ini_dir = dir.join("NVSE").join("Plugins");
        std::fs::create_dir_all(&ini_dir).unwrap();
        std::fs::write(ini_dir.join("HighResLocalMaps.ini"), "[Main]\niResScale = 2\n").unwrap();
        let vfs_present = fnv_vfs::Vfs::open(&dir, &[]).unwrap();
        assert_eq!(HighResLocalMapsConfig::load_from_vfs(&vfs_present), Some(HighResLocalMapsConfig { res_scale: 4 }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scaled_outline_raises_resolution_while_preserving_world_alignment() {
        let w = Vec2::new(640.0, 480.0);
        for (interior, scale) in [(Some(0x0010_3DF9), INTERIOR_SCALE), (None, 28.0)] {
            let base = Outline::sized(interior, 0x000D_A726, [2350.0, 1600.0], 7360.0, w, scale);
            let same = Outline::sized_scaled(interior, 0x000D_A726, [2350.0, 1600.0], 7360.0, w, scale, 1);
            assert_eq!(same.key, base.key);
            assert_eq!(same.origin, base.origin);
            assert_eq!(same.step, base.step);
            assert_eq!(same.size, base.size);

            for factor in [2u32, 4u32] {
                let hi = Outline::sized_scaled(interior, 0x000D_A726, [2350.0, 1600.0], 7360.0, w, scale, factor);
                assert_eq!(hi.key, base.key);
                assert!((hi.step - base.step / factor as f32).abs() < 1e-6);
                let f = factor as usize;
                assert!(hi.size[0] >= base.size[0] * f - (f - 1) && hi.size[0] <= base.size[0] * f);
                assert!(hi.size[1] >= base.size[1] * f - (f - 1) && hi.size[1] <= base.size[1] * f);

                // World-space span and center stay aligned within one base step.
                let base_span = Vec2::new(base.size[0] as f32, base.size[1] as f32) * base.step;
                let hi_span = Vec2::new(hi.size[0] as f32, hi.size[1] as f32) * hi.step;
                assert!((hi_span.x - base_span.x).abs() <= base.step);
                assert!((hi_span.y - base_span.y).abs() <= base.step);
                let base_mid = [base.origin[0] + base_span.x / 2.0, base.origin[1] - base_span.y / 2.0];
                let hi_mid = [hi.origin[0] + hi_span.x / 2.0, hi.origin[1] - hi_span.y / 2.0];
                assert!((hi_mid[0] - base_mid[0]).abs() < 1e-3);
                assert!((hi_mid[1] - base_mid[1]).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn seed_from_pan_carries_over_hits_and_misses_and_casts_only_exposed_strip() {
        let mut donor = Outline::sized(Some(1), 0, [0.0, 0.0], 0.0, Vec2::new(8.0, 4.0), INTERIOR_SCALE);
        donor.size = [8, 4];
        donor.origin = [0.0, 4.0 * INTERIOR_STEP];
        // Include both hits and explicit `None` misses so we verify `None` misses aren't re-cast.
        donor.advance(100, |p, _| if p[0] > 4.0 * INTERIOR_STEP { Some(p[0] + p[1]) } else { None });
        assert!(donor.done());

        // Invalid or non-positive step sizes are ignored defensively without panicking.
        for bad_step in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let mut bad = Outline::sized(Some(1), 0, [0.0, 0.0], 0.0, Vec2::new(8.0, 4.0), INTERIOR_SCALE);
            bad.step = bad_step;
            bad.seed_from(&[&donor]);
            assert!(bad.preseeded.is_empty());
        }

        // Pan east by 2 columns and north by 0.25 step (testing nearest-cell reuse inside bounds).
        let mut next = Outline::sized(Some(1), 0, [2.0 * INTERIOR_STEP, 0.0], 0.0, Vec2::new(8.0, 4.0), INTERIOR_SCALE);
        next.size = [8, 4];
        next.origin = [2.0 * INTERIOR_STEP, 4.25 * INTERIOR_STEP];
        next.seed_from(&[&donor]);

        let mut cast_count = 0usize;
        next.advance(usize::MAX, |p, _| {
            cast_count += 1;
            Some(p[0] * 10.0)
        });
        assert!(next.done());
        // 6 overlapping columns * 4 rows = 24 reused (both Some and None), only 2 east columns * 4 rows = 8 cast.
        assert_eq!(cast_count, 8);
        // Column 0 of `next` came from donor's column 2 (`None` miss).
        assert_eq!(next.heights[0], None);
        // Column 7 of `next` (newly exposed) came from `next`'s fresh raycast.
        assert!(next.heights[7].is_some());
        assert!(next.preseeded.is_empty());
    }
}
