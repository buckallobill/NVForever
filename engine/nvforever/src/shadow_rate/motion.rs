//! Invalidate a held sun map only for motion of a model that can affect that layer.

use super::{Kept, Lit, STAGGERED_SCHEDULE};
use crate::sky::{self, Sun};
use bevy::camera::primitives::{Aabb, Frustum};
use bevy::camera::visibility::{
    CascadesVisibleEntities, NoCpuCulling, NoFrustumCulling, RenderLayers, VisibilityRange, VisibleEntityRanges, VisibleMeshEntities,
};
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::ecs::system::SystemParam;
use bevy::light::{NotShadowCaster, NvfDirLightSliceHull};
use bevy::prelude::*;

/// On the visual root, independent of who drives it. A parked model may still have
/// animated parts or receive the same transform every tick. Track translation in world
/// space, once per scheduled layer, and only visit parts after half a texel of travel.
#[derive(Component, Default)]
pub(crate) struct ShadowMotion {
    drawn: [Option<Vec3>; STAGGERED_SCHEDULE.len()],
}

type SunData = (&'static GlobalTransform, Option<&'static RenderLayers>, Option<&'static CascadesVisibleEntities>);
type Part = (
    &'static GlobalTransform,
    &'static Aabb,
    &'static InheritedVisibility,
    Option<&'static RenderLayers>,
    Has<NoFrustumCulling>,
    Has<VisibilityRange>,
);
type Caster = (With<Mesh3d>, Without<NotShadowCaster>, Without<NoCpuCulling>);

#[derive(SystemParam)]
pub(crate) struct Models<'w, 's> {
    movers: Movers<'w, 's>,
    cameras: Query<'w, 's, (&'static GlobalTransform, &'static Projection)>,
    suns: Query<'w, 's, SunData, With<Sun>>,
}

#[derive(SystemParam)]
struct Movers<'w, 's> {
    roots: Query<'w, 's, (Entity, &'static GlobalTransform, &'static mut ShadowMotion)>,
    children: Query<'w, 's, &'static Children>,
    parts: Query<'w, 's, Part, Caster>,
    ranges: Option<Res<'w, VisibleEntityRanges>>,
    moved: Local<'s, EntityHashSet>,
}

struct Slice {
    frustum: Frustum,
    hull: NvfDirLightSliceHull,
    min_radius_sq: f32,
}

impl Slice {
    /// Mirror bevy_light's small-caster, open-near-plane and slice tests. Projection
    /// along sunlight includes receivers across a split even if the model is off screen.
    fn accepts(&self, bounds: &Aabb, at: &GlobalTransform, unculled: bool) -> bool {
        if !unculled {
            let place = at.affine();
            let basis = place.matrix3;
            let scale_sq = basis.x_axis.length_squared().max(basis.y_axis.length_squared()).max(basis.z_axis.length_squared());
            if bounds.half_extents.length_squared() * scale_sq < self.min_radius_sq
                || !self.frustum.intersects_obb(bounds, &place, false, true)
            {
                return false;
            }
        }
        let h = &self.hull;
        let (centre, half) = sky::project_caster_bounds(bounds, at, h.lx.into(), h.ly.into());
        let reach = half + Vec2::splat(h.margin);
        h.edges.iter().all(|&(n, abs, limit)| {
            let support = abs.dot(reach);
            let tolerance = 8.0 * f32::EPSILON * (abs.dot(centre.abs()) + support + limit.abs());
            n.dot(centre) - support <= limit + tolerance
        })
    }
}

impl Movers<'_, '_> {
    fn affects(
        &mut self,
        view: Entity,
        layers: &RenderLayers,
        i: usize,
        texel: f32,
        previous: Option<&VisibleMeshEntities>,
        build_slice: impl Fn() -> Slice,
    ) -> bool {
        let threshold_sq = (0.5 * texel).powi(2);
        let mut slice = None;
        self.moved.clear();
        for (root, at, history) in &self.roots {
            let Some(from) = history.drawn[i] else { continue };
            if from.distance_squared(at.translation()) <= threshold_sq {
                continue;
            }
            for e in std::iter::once(root).chain(self.children.iter_descendants(root)) {
                let Ok((place, bounds, shown, part_layers, unculled, ranged)) = self.parts.get(e) else { continue };
                if !shown.get() || !layers.intersects(part_layers.unwrap_or_default())
                    || (ranged && self.ranges.as_ref().is_some_and(|r| !r.entity_is_in_range_of_view(e, view)))
                {
                    continue;
                }
                if slice.get_or_insert_with(&build_slice).accepts(bounds, place, unculled) {
                    return true;
                }
                self.moved.insert(e);
            }
        }
        // Erase a departing shadow too. Scan the previous list at most once
        // per missed layer, never per part, and never for a parked fleet.
        !self.moved.is_empty() && previous.is_some_and(|l| l.entities.iter().any(|e| self.moved.contains(e)))
    }
}

impl Models<'_, '_> {
    pub(super) fn release_holds(&mut self, view: Entity, lights: &[Lit], kept: &EntityHashMap<Kept>, mut mask: u32) -> u32 {
        if self.movers.roots.is_empty() {
            return mask;
        }
        if let Some(camera) = self.cameras.get(view).ok().filter(|_| mask != 0) {
            for &(id, cascades, config) in lights {
                let Ok((sun, layers, visible)) = self.suns.get(id) else { continue };
                let Some(config) = config else { continue };
                let Some(current) = cascades.cascades.get(&view) else { continue };
                // same_layout already verified this pair. The list still describes the
                // last draw, including its camera, even across consecutive holds.
                let old = &kept[&id].cascades.cascades[&view];
                let lists = visible.and_then(|v| v.entities.get(&view));
                for (i, c) in current.iter().take(STAGGERED_SCHEDULE.len().min(config.bounds.len())).enumerate() {
                    let bit = 1 << i;
                    if mask & bit == 0 {
                        continue;
                    }
                    let previous = lists.and_then(|l| l.get(i));
                    if self.movers.affects(view, layers.unwrap_or_default(), i, old[i].texel_size, previous, || Slice {
                        frustum: Frustum(bevy::shape::ViewFrustum::from_clip_from_world(&c.clip_from_world)),
                        hull: sky::sun_slice_hull(camera, Mat3::from_quat(sun.rotation()).transpose(), config, i, c.texel_size),
                        min_radius_sq: (bevy::light::nvf_small_caster_texels() * c.texel_size).powi(2),
                    }) {
                        mask &= !bit;
                    }
                }
            }
        }
        // Commit only after every mover has voted. A new root starts at rest even if
        // spawned during a hold. Despawning it drops all history with the component.
        for (_, at, mut history) in &mut self.movers.roots {
            let now = Some(at.translation());
            for i in 0..history.drawn.len() {
                let old = history.drawn[i];
                if old != now && (old.is_none() || mask & (1 << i) == 0) {
                    history.drawn[i] = now;
                }
            }
        }
        mask
    }
}

#[cfg(test)]
mod tests;
