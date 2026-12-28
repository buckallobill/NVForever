//! Visible body dents on Phase 2D code-mod vehicles (cars, trucks).
//!
//! The dents live on the vehicle in `nvf_play::codemod_p2d` (made by impacts, saved, cleared
//! by `vehicles.repair-vehicle`). Here, when a vehicle's damage revision changes, each body
//! primitive gets its own copy of its glTF mesh with the vertices pushed in
//! ([`nvf_play::vehicle_damage::apply_dents`]); the shared cached mesh stays untouched and is
//! put back on repair. Wheels, steering parts and see-through (BLEND) glass are skipped.
//!
//! Co-op: the host makes the dents; guests render whatever dents their bridge holds, which
//! `Phase2dBridge::set_vehicle_dents_from_host` fills.
// TODO(coop dents): the wire path (host `vehicle_damage_snapshot` -> guest
// `set_vehicle_dents_from_host`) is not carried yet; see `vehicle_paint` for the model.

use bevy::ecs::system::SystemParam;
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2d::Phase2dBridge;
use nvf_play::vehicle_damage::{apply_dents, normals_dirty_mask, recompute_normals, Dent};
use std::collections::{BTreeMap, BTreeSet};

use crate::codemod_gltf_pbr::CodemodPbrMaterial;
use crate::codemod_vehicles::CodemodVehiclesRenderState;

/// On a body primitive that shows a dented copy: the shared mesh to put back on repair.
#[derive(Component, Clone)]
pub(crate) struct DentedPrim {
    orig: Handle<Mesh>,
}

/// Last applied `(render root, damage revision)` per vehicle.
#[derive(Resource, Default)]
pub struct VehicleDentsState {
    applied: BTreeMap<HandleToken, (Entity, u32)>,
}

/// A vehicle model primitive's mesh, dent state and material handles.
pub type DentPrimData = (
    &'static Mesh3d,
    Option<&'static crate::codemod_gltf::far::Part>,
    Option<&'static DentedPrim>,
    Option<&'static MeshMaterial3d<StandardMaterial>>,
    Option<&'static MeshMaterial3d<CodemodPbrMaterial>>,
);

#[derive(SystemParam)]
pub struct VehicleDentQueries<'w, 's> {
    children: Query<'w, 's, &'static Children>,
    parents: Query<'w, 's, &'static ChildOf>,
    transforms: Query<'w, 's, &'static Transform>,
    names: Query<'w, 's, &'static Name>,
    prims: Query<'w, 's, DentPrimData>,
}

/// The read-only resources `sync_vehicle_dents` reads: the vehicle damage bridge, the rendered
/// vehicles, and the material assets used to tell glass from body.
#[derive(SystemParam)]
pub struct VehicleDentInputs<'w> {
    bridge2d: Option<Res<'w, Phase2dBridge>>,
    vehicles2d: Option<Res<'w, CodemodVehiclesRenderState>>,
    std_mats: Option<Res<'w, Assets<StandardMaterial>>>,
    pbr_mats: Option<Res<'w, Assets<CodemodPbrMaterial>>>,
}

/// Node names that never dent: wheels and steering parts.
pub(crate) fn is_undentable_part(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("wheel_") || n.starts_with("steer")
}

/// Vehicle-local game units (`+Z` up, `+Y` forward) to the render root's local space:
/// game -> Bevy axes, then undo the model's axis fix and its metre/game-unit scale
/// (the inverse of `codemod_vehicles::chassis_transform` without the pose).
pub(crate) fn game_to_root_local(model_rot: Quat, model_scale: f32) -> Mat4 {
    let inv_scale = if model_scale > 1e-4 { 1.0 / model_scale } else { 1.0 };
    Mat4::from_scale(Vec3::splat(inv_scale))
        * Mat4::from_quat(model_rot.conjugate())
        * Mat4::from_quat(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2))
}

/// Mesh-local -> root-local for `entity` under `root`, composed from local transforms (so it
/// is right on the frame the hierarchy spawns). `None` when `entity` isn't under `root`, or
/// when any node on the way is a wheel or steering part.
fn mesh_to_root(entity: Entity, root: Entity, q: &VehicleDentQueries) -> Option<Mat4> {
    let mut m = Mat4::IDENTITY;
    let mut cur = entity;
    for _ in 0..64 {
        if cur == root {
            return Some(m);
        }
        if q.names.get(cur).is_ok_and(|n| is_undentable_part(n.as_str())) {
            return None;
        }
        let tf = q.transforms.get(cur).ok()?;
        m = Mat4::from_scale_rotation_translation(tf.scale, tf.rotation, tf.translation) * m;
        cur = q.parents.get(cur).ok()?.parent();
    }
    None
}

fn is_glass(
    std_h: Option<&MeshMaterial3d<StandardMaterial>>,
    pbr_h: Option<&MeshMaterial3d<CodemodPbrMaterial>>,
    std_mats: &Assets<StandardMaterial>,
    pbr_mats: Option<&Assets<CodemodPbrMaterial>>,
) -> bool {
    if let Some(m) = std_h.and_then(|h| std_mats.get(&h.0)) {
        return matches!(m.alpha_mode, AlphaMode::Blend);
    }
    if let (Some(h), Some(mats)) = (pbr_h, pbr_mats) {
        if let Some(m) = mats.get(&h.0) {
            return matches!(m.base.alpha_mode, AlphaMode::Blend);
        }
    }
    false
}

/// A dented copy of `orig`, or `None` when no vertex moves.
pub(crate) fn dented_mesh(orig: &Mesh, dents: &[Dent], to_mesh_local: Mat4) -> Option<Mesh> {
    let Some(VertexAttributeValues::Float32x3(src)) = orig.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return None;
    };
    let mut pos = src.clone();
    apply_dents(&mut pos, dents, to_mesh_local);
    let moved: Vec<bool> = pos.iter().zip(src.iter()).map(|(a, b)| a != b).collect();
    if !moved.iter().any(|m| *m) {
        return None;
    }
    let indices: Vec<u32> = match orig.indices() {
        Some(Indices::U16(v)) => v.iter().map(|&i| u32::from(i)).collect(),
        Some(Indices::U32(v)) => v.clone(),
        None => (0..pos.len() as u32).collect(),
    };
    let mut normals = match orig.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(n)) if n.len() == pos.len() => Some(n.clone()),
        _ => None,
    };
    if let Some(n) = normals.as_mut() {
        let dirty = normals_dirty_mask(&indices, &moved);
        recompute_normals(&pos, &indices, n, &dirty);
    }
    let mut mesh = orig.clone();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
    if let Some(n) = normals {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, n);
    }
    Some(mesh)
}

/// Rebuild dented body meshes for every Phase 2D vehicle whose damage changed (or whose
/// render hierarchy was respawned), and restore the shared meshes after a repair.
pub fn sync_vehicle_dents(
    mut commands: Commands,
    mut state: ResMut<VehicleDentsState>,
    inputs: VehicleDentInputs,
    meshes: Option<ResMut<Assets<Mesh>>>,
    q: VehicleDentQueries,
) {
    let VehicleDentInputs { bridge2d, vehicles2d, std_mats, pbr_mats } = inputs;
    let (Some(bridge2d), Some(vehicles2d), Some(mut meshes), Some(std_mats)) =
        (bridge2d, vehicles2d, meshes, std_mats)
    else {
        return;
    };
    let damage = bridge2d.vehicle_damage_snapshot();
    let live: BTreeSet<HandleToken> = damage.iter().map(|(t, _)| *t).collect();
    state.applied.retain(|t, _| live.contains(t));
    for (token, dmg) in damage {
        let Some(rv) = vehicles2d.get_rendered(token) else {
            continue;
        };
        let want = (rv.root, dmg.revision);
        let prev = state.applied.get(&token).copied();
        if prev == Some(want) {
            continue;
        }
        if dmg.dents.is_empty() && prev.is_none_or(|(root, _)| root != rv.root) {
            // Factory body on a fresh hierarchy: nothing to restore.
            state.applied.insert(token, want);
            continue;
        }
        let to_root = game_to_root_local(rv.model_rot, rv.model_scale);
        let entities: Vec<Entity> = std::iter::once(rv.root)
            .chain(q.children.iter_descendants(rv.root))
            .collect();
        let mut visited = false;
        for e in entities {
            let Ok((mesh3d, far, dented, std_h, pbr_h)) = q.prims.get(e) else {
                continue;
            };
            visited = true;
            let source = crate::codemod_gltf::far::source(mesh3d, far);
            let orig = dented.map_or_else(|| source.clone(), |d| d.orig.clone());
            let mut next = None;
            if !dmg.dents.is_empty() && !is_glass(std_h, pbr_h, &std_mats, pbr_mats.as_deref()) {
                if let Some(m_root) = mesh_to_root(e, rv.root, &q) {
                    let to_mesh = m_root.inverse() * to_root;
                    next = meshes.get(&orig).and_then(|m| dented_mesh(m, &dmg.dents, to_mesh));
                }
            }
            match next {
                Some(mesh) => {
                    let h = meshes.add(mesh);
                    commands.entity(e).insert((Mesh3d(h), DentedPrim { orig }));
                }
                None => {
                    if dented.is_some() {
                        commands.entity(e).insert(Mesh3d(orig)).remove::<DentedPrim>();
                    }
                }
            }
        }
        if visited {
            state.applied.insert(token, want);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::PrimitiveTopology;

    #[test]
    fn game_to_root_local_matches_chassis_axes() {
        // Legacy game-unit model: game (x, y, z) -> Bevy (x, z, -y).
        let m = game_to_root_local(Quat::IDENTITY, 1.0);
        let p = m.transform_point3(Vec3::new(1.0, 84.0, 20.0));
        assert!(p.abs_diff_eq(Vec3::new(1.0, 20.0, -84.0), 1e-4), "{p:?}");
        // Metre +X-forward Blender export: the nose (game +Y) is glTF +X, in metres.
        let m = game_to_root_local(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2), 70.0);
        let p = m.transform_point3(Vec3::new(0.0, 84.0, 0.0));
        assert!(p.abs_diff_eq(Vec3::new(1.2, 0.0, 0.0), 1e-4), "{p:?}");
    }

    #[test]
    fn wheels_and_steering_never_dent() {
        for n in ["wheel_fl", "Wheel_RR", "steer", "steering_wheel", "steer_column"] {
            assert!(is_undentable_part(n), "{n}");
        }
        for n in ["body", "door_l", "hood", "bumper_front"] {
            assert!(!is_undentable_part(n), "{n}");
        }
    }

    #[test]
    fn dented_mesh_copies_and_leaves_the_original_alone() {
        let mut orig = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::MAIN_WORLD);
        let src: Vec<[f32; 3]> = vec![[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [100.0, 0.0, 0.0]];
        orig.insert_attribute(Mesh::ATTRIBUTE_POSITION, src.clone());
        orig.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 4]);
        orig.insert_indices(Indices::U32(vec![0, 1, 2]));
        let dent = Dent {
            local_pos: [0.0, 0.0, 0.0],
            normal_local: [0.0, 0.0, 1.0],
            radius: 20.0,
            depth: 4.0,
        };
        let out = dented_mesh(&orig, &[dent], Mat4::IDENTITY).expect("vertices move");
        let Some(VertexAttributeValues::Float32x3(p)) = out.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions");
        };
        assert!((p[0][2] + 4.0).abs() < 1e-4);
        assert_eq!(p[3], [100.0, 0.0, 0.0]);
        let Some(VertexAttributeValues::Float32x3(o)) = orig.attribute(Mesh::ATTRIBUTE_POSITION) else {
            panic!("positions");
        };
        assert_eq!(o, &src);
        // A dent that misses every vertex makes no copy.
        let far = Dent { local_pos: [1000.0, 0.0, 0.0], ..dent };
        assert!(dented_mesh(&orig, &[far], Mat4::IDENTITY).is_none());
    }
}
