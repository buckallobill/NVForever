//! A skinned shape drawn in a pose other than its file's bind pose, baked once on the CPU
//! (issue #8961: a gory corpse torso posed from its reference's `XRGD` stood upright in
//! the air, its skin drawn in the bind pose while its collision lay on the street).
//!
//! The static path draws a skinned shape's own vertices, which are its bind pose
//! (docs/spec-notes/nif.md §6). A reference posed from its stored ragdoll entries moves
//! the bone nodes; its skin follows them here by linear blend skinning: each vertex is
//! the weighted sum, over its (up to four) bones, of `posed bone · inverse bind · v`,
//! the inverse bind being the bone's stored skin transform, `inverse(bone world) ∘ shape
//! world` in the bind pose [observed: nif.md §6, 401 of 417 sampled skinned shapes]. With
//! the bones where the file has them the result is the shape's own transform times its
//! vertices, so an unmoved bone leaves the shape where the static path draws it.
//!
//! Baked once per posed reference, at spawn, rather than skinned on the GPU each frame
//! [design]: the pose never changes after it is drawn (the collision is held where it
//! lies), the shapes are small, and a baked mesh needs no joint entities, no skinned
//! copy of the mesh and no skinned bounds; about 500 such references exist in the two
//! master files (#8961), only those in loaded cells are drawn, and each costs one mesh of
//! its own instead of the shared one.

use bevy::asset::RenderAssetUsages;
use bevy::math::{Affine3A, Vec3, Vec4};
use bevy::mesh::{Mesh, VertexAttributeValues};
use std::collections::HashMap;

/// A skinned shape's skin, kept with the prepared model so that a posed reference can
/// draw it from its posed bones ([`ShapeSkin::posed`]).
#[derive(Debug)]
pub struct ShapeSkin {
    /// Per bone: its node ([`super::PreparedModel::nodes`]; `None`: the model's root)
    /// and its inverse bind transform (shape space to bone space).
    pub bones: Vec<(Option<usize>, Affine3A)>,
    /// Per vertex: up to four bones (indices into `bones`) and their weights.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// The shape's mesh in its bind pose, in shape space (the static path's mesh before
    /// it went to the GPU).
    pub bind: Mesh,
}

impl ShapeSkin {
    /// The skin of a shape whose bones are the blocks `bones` (the root block `root`, the
    /// other nodes by `node_index`), or `None` when a bone is not one of the model's
    /// nodes, an inverse bind is not finite (a corrupt model), or the counts do not match
    /// the mesh.
    pub(crate) fn of(bind: &Mesh, bones: &[usize], inverse_binds: &[bevy::math::Mat4], weights: &crate::nif_spawn::SkinWeights, root: Option<usize>, node_index: &HashMap<usize, usize>) -> Option<ShapeSkin> {
        let nodes: Vec<Option<usize>> = bones
            .iter()
            .map(|b| if Some(*b) == root { Some(None) } else { node_index.get(b).map(|&i| Some(i)) })
            .collect::<Option<_>>()?;
        let (joints, w) = weights;
        let n = bind.count_vertices();
        if nodes.len() != inverse_binds.len() || !inverse_binds.iter().all(|m| m.is_finite()) || joints.len() != n || w.len() != n || joints.iter().flatten().any(|&j| usize::from(j) >= nodes.len()) {
            return None;
        }
        let bones = nodes.into_iter().zip(inverse_binds).map(|(n, m)| (n, Affine3A::from_mat4(*m))).collect();
        Some(ShapeSkin { bones, joints: joints.clone(), weights: w.clone(), bind: bind.clone() })
    }

    /// The mesh posed: every vertex skinned from the bones' transforms from the model's
    /// root (`node(i)`: node `i`'s, `node(None)`: the root's, the identity in a posed
    /// model), in the model's root space, so drawn at the reference's transform alone.
    /// `None` when a bone's transform is missing or a vertex attribute is not the
    /// expected kind.
    pub fn posed(&self, node: impl Fn(Option<usize>) -> Option<Affine3A>) -> Option<Mesh> {
        let skin: Vec<Affine3A> = self.bones.iter().map(|(n, inv)| node(*n).map(|t| t * *inv)).collect::<Option<_>>()?;
        let blend = |v: usize| -> Affine3A {
            let mut m = [Vec4::ZERO; 4];
            for (j, w) in self.joints[v].iter().zip(self.weights[v]) {
                if w == 0.0 {
                    continue;
                }
                let t = &skin[usize::from(*j)];
                m[0] += Vec3::from(t.matrix3.x_axis).extend(0.0) * w;
                m[1] += Vec3::from(t.matrix3.y_axis).extend(0.0) * w;
                m[2] += Vec3::from(t.matrix3.z_axis).extend(0.0) * w;
                m[3] += Vec3::from(t.translation).extend(0.0) * w;
            }
            Affine3A::from_cols(m[0].truncate().into(), m[1].truncate().into(), m[2].truncate().into(), m[3].truncate().into())
        };
        let per_vertex: Vec<Affine3A> = (0..self.joints.len()).map(blend).collect();
        let mut mesh = self.bind.clone();
        mesh.asset_usage = RenderAssetUsages::RENDER_WORLD;
        let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION) else { return None };
        if p.len() != per_vertex.len() {
            return None;
        }
        for (v, m) in p.iter_mut().zip(&per_vertex) {
            *v = m.transform_point3(Vec3::from_array(*v)).to_array();
        }
        // Directions: by the blended matrix's linear part, renormalised (the bones carry
        // rotation and uniform scale, nif.md §6).
        let turn = |m: &Affine3A, d: Vec3| m.transform_vector3(d).normalize_or(d);
        if let Some(VertexAttributeValues::Float32x3(n)) = mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL) {
            for (v, m) in n.iter_mut().zip(&per_vertex) {
                *v = turn(m, Vec3::from_array(*v)).to_array();
            }
        }
        if let Some(VertexAttributeValues::Float32x4(t)) = mesh.attribute_mut(Mesh::ATTRIBUTE_TANGENT) {
            for (v, m) in t.iter_mut().zip(&per_vertex) {
                let d = turn(m, Vec3::new(v[0], v[1], v[2]));
                *v = [d.x, d.y, d.z, v[3]];
            }
        }
        Some(mesh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{Mat3, Mat4, Quat};
    use bevy::mesh::{Indices, PrimitiveTopology};

    /// A two-bone strip standing along +Z: bone 0 (`Spine01`, node 0) at the origin holds
    /// the lower two vertices, bone 1 (`Spine02`, node 1, 10 units up) the upper two.
    fn standing() -> (ShapeSkin, Vec<Affine3A>) {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::all());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 20.0], [1.0, 0.0, 20.0]]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, -1.0, 0.0]; 4]);
        mesh.insert_indices(Indices::U32(vec![0, 1, 2, 2, 1, 3]));
        let bind = vec![Affine3A::IDENTITY, Affine3A::from_translation(Vec3::new(0.0, 0.0, 10.0))];
        let inverse: Vec<Mat4> = bind.iter().map(|b| Mat4::from(b.inverse())).collect();
        let weights = (vec![[0, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]], vec![[1.0, 0.0, 0.0, 0.0]; 4]);
        let index = HashMap::from([(7, 0), (8, 1)]);
        (ShapeSkin::of(&mesh, &[7, 8], &inverse, &weights, Some(1), &index).expect("a skin"), bind)
    }

    fn positions(m: &Mesh) -> Vec<Vec3> {
        let Some(VertexAttributeValues::Float32x3(p)) = m.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("positions") };
        p.iter().map(|v| Vec3::from_array(*v)).collect()
    }

    #[test]
    fn bones_where_the_file_has_them_give_the_bind_pose() {
        let (skin, bind) = standing();
        let m = skin.posed(|n| n.map_or(Some(Affine3A::IDENTITY), |i| bind.get(i).copied())).expect("posed");
        for (a, b) in positions(&m).iter().zip(positions(&skin.bind)) {
            assert!(a.distance(b) < 1e-5, "{a} against {b}");
        }
    }

    #[test]
    fn a_posed_pair_of_bones_lays_the_strip_down() {
        let (skin, _) = standing();
        // Lying along +X: both bones turned 90° about Y, the second 10 units along X.
        let lie = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let posed = [Affine3A::from_rotation_translation(lie, Vec3::ZERO), Affine3A::from_rotation_translation(lie, Vec3::new(10.0, 0.0, 0.0))];
        let m = skin.posed(|n| n.map_or(Some(Affine3A::IDENTITY), |i| posed.get(i).copied())).expect("posed");
        let p = positions(&m);
        // Every vertex at the height of the floor (z within 1 of 0): lying, not standing.
        assert!(p.iter().all(|v| v.z.abs() < 1.0 + 1e-4), "{p:?}");
        assert!(p[2].distance(Vec3::new(20.0, 0.0, 0.0)) < 1e-4, "the top vertex lies at the far end: {}", p[2]);
        let Some(VertexAttributeValues::Float32x3(n)) = m.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!("normals") };
        assert!(Vec3::from_array(n[0]).distance(Mat3::from_quat(lie) * Vec3::NEG_Y) < 1e-5);
    }

    #[test]
    fn a_bone_outside_the_model_or_a_missing_pose_gives_none() {
        let (skin, _) = standing();
        assert!(skin.posed(|n| n.map_or(Some(Affine3A::IDENTITY), |_| None)).is_none());
        let mesh = skin.bind.clone();
        let weights = (skin.joints.clone(), skin.weights.clone());
        let inverse = vec![Mat4::IDENTITY; 2];
        assert!(ShapeSkin::of(&mesh, &[7, 99], &inverse, &weights, Some(1), &HashMap::from([(7, 0)])).is_none());
        // A corrupt inverse bind: no posable skin (the shape keeps its static path).
        let index = HashMap::from([(7, 0), (8, 1)]);
        assert!(ShapeSkin::of(&mesh, &[7, 8], &inverse, &weights, Some(1), &index).is_some());
        let corrupt = vec![Mat4::IDENTITY, Mat4::from_translation(Vec3::new(f32::NAN, 0.0, 0.0))];
        assert!(ShapeSkin::of(&mesh, &[7, 8], &corrupt, &weights, Some(1), &index).is_none());
    }
}
