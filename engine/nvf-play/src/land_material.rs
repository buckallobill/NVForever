//! What the landscape is made of at a point: the Havok material (LTEX HNAM) of the
//! texture showing most there. Terrain colliders carry no material of their own
//! (`fnv_phys::RayHit::material`), so footsteps, weather on the ground and the wheels of
//! code mod vehicles ask here (docs/spec-notes/audio.md §10).

use crate::PlayData;
use fnv_actor::anim_sounds::land_texture_material;
use fnv_world::grass::Coverage;
use fnv_world::land::{load_land, LandParts};
use std::collections::HashMap;

/// The landscapes and landscape textures read so far. A LAND record is read (and
/// inflated) once per cell; after that a point costs a few array reads.
#[derive(Default)]
pub struct LandMaterials {
    /// Texture coverage by worldspace and exterior cell; `None` where there is no land.
    land: HashMap<(u32, i32, i32), Option<Coverage>>,
    textures: HashMap<u32, Option<u32>>,
}

impl LandMaterials {
    /// Landscapes kept; past that it starts again [design: more cells than have terrain
    /// loaded at once, so a long drive does not keep every cell it crossed].
    pub const KEPT: usize = 256;

    /// The Havok material of the landscape texture showing most at `p` (game space) in
    /// exterior cell (`x`, `y`) of `world`; `None` for the default texture.
    pub fn at(&mut self, d: &PlayData, world: u32, (x, y): (i32, i32), p: [f32; 3]) -> Option<u32> {
        if self.land.len() >= Self::KEPT && !self.land.contains_key(&(world, x, y)) {
            self.land.clear();
        }
        let cover = self
            .land
            .entry((world, x, y))
            .or_insert_with(|| {
                let cell = d.index.worldspaces.get(&world)?.grid.get(&(x, y))?;
                let land = d.index.cells.get(cell)?.land?;
                let parts = LandParts { heights: false, normals: false, colors: false, layers: true };
                load_land(d.lo, d.schema, land, parts).map(|l| Coverage::new(&l))
            })
            .as_ref()?;
        let size = fnv_world::CELL_SIZE;
        let (lx, ly) = (p[0] - x as f32 * size, p[1] - y as f32 * size);
        let (best, share) = cover.textures().into_iter().map(|t| (t, cover.at(t, lx, ly))).fold((None, 0.0f32), |b, (t, a)| if a > b.1 { (Some(t), a) } else { b });
        // The default texture shows where the named ones leave more than any one of them.
        let best = best.filter(|_| share >= 1.0 - share)?;
        *self.textures.entry(best).or_insert_with(|| land_texture_material(d.lo, d.schema, best))
    }
}
