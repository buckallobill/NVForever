//! Rolls the belts of tracked vehicles: every mesh under a glTF node named `track_l` or
//! `track_r` scrolls its texture at the ground speed of that side. The direction and the
//! texture length come from the mesh's own UVs, so a model needs only the two node names.

use bevy::asset::UntypedAssetId;
use bevy::math::Affine2;
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::prelude::*;

use crate::codemod_gltf_pbr::CodemodPbrMaterial;
use crate::codemod_vehicles::CodemodVehiclesRenderState;

pub(crate) const TRACK_NODES: [&str; 2] = ["track_l", "track_r"];

/// A belt mesh with its own material, so two tanks from one file roll independently.
#[derive(Component)]
pub(crate) struct TrackBelt {
    /// Texture repeats per game unit the vehicle moves forward.
    rate: Vec2,
    offset: Vec2,
    applied: Vec2,
    material: Option<UntypedAssetId>,
}

/// Texture change per mesh unit along `forward`, read from the run that lies on the ground.
/// `up` and `forward` are unit vectors in the mesh's own space.
fn ground_uv_rate(mesh: &Mesh, forward: Vec3, up: Vec3) -> Option<Vec2> {
    let VertexAttributeValues::Float32x3(pos) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)? else {
        return None;
    };
    let VertexAttributeValues::Float32x2(uv) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)? else {
        return None;
    };
    let index: Vec<usize> = match mesh.indices() {
        Some(Indices::U16(i)) => i.iter().map(|&i| i as usize).collect(),
        Some(Indices::U32(i)) => i.iter().map(|&i| i as usize).collect(),
        None => (0..pos.len()).collect(),
    };
    let height = |i: usize| Vec3::from_array(pos[i]).dot(up);
    let (low, high) = (0..pos.len()).map(height).fold((f32::MAX, f32::MIN), |(a, b), h| (a.min(h), b.max(h)));
    let band = low + (high - low) * 0.12;
    let mut samples: Vec<(Vec2, f32)> = Vec::new();
    for tri in index.as_chunks::<3>().0 {
        if tri.iter().any(|&i| i >= pos.len() || i >= uv.len() || height(i) > band) {
            continue;
        }
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| Vec3::from_array(pos[i]));
        let [ta, tb, tc] = [tri[0], tri[1], tri[2]].map(|i| Vec2::from_array(uv[i]));
        let (ab, ac) = (b - a, c - a);
        let normal = ab.cross(ac);
        let area = normal.length();
        if area < 1e-8 || (normal.dot(up) / area).abs() < 0.8 {
            continue;
        }
        // The triangle's own plane, spanned by its edges: solve forward = s * ab + t * ac.
        let along = forward - normal * (forward.dot(normal) / (area * area));
        let s = along.cross(ac).dot(normal) / (area * area);
        let t = ab.cross(along).dot(normal) / (area * area);
        samples.push(((tb - ta) * s + (tc - ta) * t, area));
    }
    let total: f32 = samples.iter().map(|s| s.1).sum();
    if total <= 0.0 {
        return None;
    }
    let mut median = |axis: usize| {
        samples.sort_by(|a, b| a.0[axis].total_cmp(&b.0[axis]));
        let mut seen = 0.0;
        samples.iter().find(|s| { seen += s.1; seen * 2.0 >= total }).map_or(0.0, |s| s.0[axis])
    };
    let rate = Vec2::new(median(0), median(1));
    (rate.is_finite() && rate.length() > 1e-4).then_some(rate)
}

fn shift(transform: &mut Affine2, by: Vec2) {
    transform.translation = (transform.translation + transform.matrix2 * by).rem_euclid(Vec2::ONE);
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn roll_tracks(
    time: Res<Time>,
    state: Res<CodemodVehiclesRenderState>,
    meshes: Res<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut pbr_materials: Option<ResMut<Assets<CodemodPbrMaterial>>>,
    children: Query<&Children>,
    globals: Query<&GlobalTransform>,
    mut prims: Query<(
        &Mesh3d,
        Option<&crate::codemod_gltf::far::Part>,
        Option<&mut TrackBelt>,
        Option<&mut MeshMaterial3d<StandardMaterial>>,
        Option<&mut MeshMaterial3d<CodemodPbrMaterial>>,
    )>,
    mut commands: Commands,
) {
    let dt = time.delta_secs();
    for (root, model_rot, scale, node, speed) in state.track_nodes() {
        for entity in std::iter::once(node).chain(children.iter_descendants(node)) {
            let Ok((mesh, far, belt, standard, pbr)) = prims.get_mut(entity) else { continue };
            let Some(mut belt) = belt else {
                let (Ok(root_gt), Ok(prim_gt)) = (globals.get(root), globals.get(entity)) else { continue };
                let (root_scale, root_rot, _) = root_gt.to_scale_rotation_translation();
                let (_, prim_rot, _) = prim_gt.to_scale_rotation_translation();
                // The first frame has no propagated transforms yet.
                if (root_scale.x - scale).abs() > scale * 0.01 {
                    continue;
                }
                let to_mesh = prim_rot.inverse() * root_rot;
                let Some(source) = meshes.get(crate::codemod_gltf::far::source(mesh, far)) else { continue };
                let rate = ground_uv_rate(source, to_mesh * (model_rot.inverse() * Vec3::NEG_Z), to_mesh * Vec3::Y);
                if rate.is_none() {
                    warn!("vehicle track: no ground texture run on its mesh");
                }
                commands.entity(entity).insert(TrackBelt {
                    rate: rate.unwrap_or(Vec2::ZERO) / scale.max(1e-4),
                    offset: Vec2::ZERO,
                    applied: Vec2::ZERO,
                    material: None,
                });
                continue;
            };
            if speed.is_finite() && speed.abs() > 0.5 {
                belt.offset = (belt.offset + belt.rate * speed * dt).rem_euclid(Vec2::ONE);
            }
            let id = standard.as_ref().map(|m| m.0.id().untyped()).or_else(|| pbr.as_ref().map(|m| m.0.id().untyped()));
            let fresh = belt.material != id;
            if belt.rate == Vec2::ZERO || (!fresh && belt.offset == belt.applied) {
                continue;
            }
            // Paint and damage may swap the material: copy whatever is there now.
            let by = if fresh { belt.offset } else { belt.offset - belt.applied };
            if let Some(mut slot) = standard {
                if fresh {
                    let Some(copy) = materials.get(&slot.0).cloned() else { continue };
                    slot.0 = materials.add(copy);
                }
                if let Some(mut m) = materials.get_mut(&slot.0) {
                    shift(&mut m.uv_transform, by);
                }
                belt.material = Some(slot.0.id().untyped());
            } else if let (Some(mut slot), Some(pbr_materials)) = (pbr, pbr_materials.as_deref_mut()) {
                if fresh {
                    let Some(copy) = pbr_materials.get(&slot.0).cloned() else { continue };
                    slot.0 = pbr_materials.add(copy);
                }
                if let Some(mut m) = pbr_materials.get_mut(&slot.0) {
                    shift(&mut m.base.uv_transform, by);
                    let p = &mut m.extension.params;
                    for (m, t) in [
                        (p.normal_uv0, &mut p.normal_uv1),
                        (p.mr_uv0, &mut p.mr_uv1),
                        (p.occlusion_uv0, &mut p.occlusion_uv1),
                        (p.emissive_uv0, &mut p.emissive_uv1),
                    ] {
                        let moved = Mat2::from_cols_array(&m.to_array()) * by + Vec2::new(t.x, t.y);
                        let moved = moved.rem_euclid(Vec2::ONE);
                        (t.x, t.y) = (moved.x, moved.y);
                    }
                }
                belt.material = Some(slot.0.id().untyped());
            }
            belt.applied = belt.offset;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::PrimitiveTopology;

    /// A belt along X: the ground run at y = 0 and the return run at y = 1, texture V winding on.
    fn belt() -> Mesh {
        let pos: Vec<[f32; 3]> = vec![
            [-2., 0., 0.], [2., 0., 0.], [2., 0., 0.5], [-2., 0., 0.5],
            [-2., 1., 0.], [2., 1., 0.], [2., 1., 0.5], [-2., 1., 0.5],
        ];
        let uv: Vec<[f32; 2]> = vec![
            [0., 0.], [0., 6.], [1., 6.], [1., 0.],
            [0., 14.], [0., 8.], [1., 8.], [1., 14.],
        ];
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::MAIN_WORLD)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, pos)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uv)
            .with_inserted_indices(Indices::U32(vec![0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7]))
    }

    #[test]
    fn the_ground_run_sets_direction_and_texture_length() {
        let rate = ground_uv_rate(&belt(), Vec3::X, Vec3::Y).unwrap();
        assert!((rate - Vec2::new(0., 1.5)).length() < 1e-4, "{rate}");
        let back = ground_uv_rate(&belt(), Vec3::NEG_X, Vec3::Y).unwrap();
        assert!((back + Vec2::new(0., 1.5)).length() < 1e-4, "{back}");
        let flipped = ground_uv_rate(&belt(), Vec3::X, Vec3::NEG_Y).unwrap();
        assert!((flipped + Vec2::new(0., 1.5)).length() < 1e-4, "{flipped}");
    }

    #[test]
    fn a_link_on_the_ground_stays_put_while_the_vehicle_drives_over_it() {
        // The texel seen at x = 1 must be seen at x = 1 - d after driving d forward.
        let rate = ground_uv_rate(&belt(), Vec3::X, Vec3::Y).unwrap();
        let v = |x: f32| (x + 2.) * 1.5;
        let d = 0.4;
        assert!((v(1.) - (v(1. - d) + rate.y * d)).abs() < 1e-4);
    }
}
