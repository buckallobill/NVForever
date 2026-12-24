//! The rest pose of a code-mod model: where a vertex lies in the model file's own space before
//! any joint moves, and the way back there from a point in the world.

use std::collections::BTreeMap;

use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::VertexAttributeValues;
use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod::surface::Bounds;

use crate::codemod_gltf::{ParsedGltfAsset, ParsedGltfNode};

/// A part's vertices to the model's rest space.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub(crate) struct RestFromMesh(pub Mat4);

/// The root of a spawned code-mod model. Another one under it is a model of its own.
#[derive(Component)]
pub(crate) struct ModelRoot;

/// Vertices read of each part to tell whether one matrix places all of it.
const SAMPLES: usize = 256;

/// The matrix of every part, by node. A skinned part stands where its joints put it. When the
/// file's rest pose is its bind pose, as exporters write it, all of a part's joints say the same;
/// otherwise the part takes its first vertex's place, and the log says so.
pub(crate) fn matrices(asset: &ParsedGltfAsset, name: &str) -> BTreeMap<usize, Vec<Mat4>> {
    fn walk<'a>(node: &'a ParsedGltfNode, parent: Mat4, out: &mut BTreeMap<usize, (Mat4, &'a ParsedGltfNode)>) {
        let here = parent * node.transform.to_matrix();
        out.insert(node.node_index, (here, node));
        node.children.iter().for_each(|c| walk(c, here, out));
    }
    let mut nodes = BTreeMap::new();
    asset.roots.iter().for_each(|root| walk(root, Mat4::IDENTITY, &mut nodes));
    let part = |here: Mat4, node: &ParsedGltfNode, mesh: &Mesh| {
        let Some(skin) = node.skin.and_then(|s| asset.skins.get(s)) else { return here };
        let bones: Vec<Mat4> = skin
            .joints
            .iter()
            .enumerate()
            .map(|(i, j)| nodes.get(j).map_or(Mat4::IDENTITY, |n| n.0) * skin.inverse_bind_matrices.get(i).copied().unwrap_or(Mat4::IDENTITY))
            .collect();
        let Some(vertices) = Vertices::of(mesh) else { return here };
        let Some(first) = vertices.blend(0, &bones) else { return here };
        let (mut low, mut high, mut off) = (Vec3::MAX, Vec3::MIN, 0.0_f32);
        for i in (0..vertices.at.len()).step_by((vertices.at.len() / SAMPLES).max(1)) {
            let Some(bone) = vertices.blend(i, &bones) else { continue };
            let p = Vec3::from(vertices.at[i]);
            let true_place = bone.transform_point3(p);
            (low, high) = (low.min(true_place), high.max(true_place));
            off = off.max(true_place.distance(first.transform_point3(p)));
        }
        if off > 0.02 * (high - low).length() {
            warn!("{name}: a skinned part's rest pose is not its bind pose ({off:.3} apart): a surface look on it slides");
        }
        first
    };
    nodes.iter().map(|(&index, &(here, node))| (index, node.primitives.iter().map(|p| part(here, node, &p.mesh)).collect())).collect()
}

/// The bones each vertex hangs on, and how much.
type Skin<'a> = (&'a [[u16; 4]], &'a [[f32; 4]]);

/// A mesh's vertices with their bone weights, if it has them.
pub(super) struct Vertices<'a> {
    pub at: &'a [[f32; 3]],
    pub skin: Option<Skin<'a>>,
}

impl<'a> Vertices<'a> {
    pub fn of(mesh: &'a Mesh) -> Option<Self> {
        let at = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
        let skin = match (mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX), mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT)) {
            (Some(VertexAttributeValues::Uint16x4(j)), Some(VertexAttributeValues::Float32x4(w))) if j.len() == at.len() && w.len() == at.len() => Some((&j[..], &w[..])),
            _ => None,
        };
        Some(Self { at, skin })
    }

    /// What the bones make of vertex `i`; none for one that hangs on no bone.
    fn blend(&self, i: usize, bones: &[Mat4]) -> Option<Mat4> {
        let (joints, weights) = self.skin?;
        let (mut sum, mut total) = (Mat4::ZERO, 0.0);
        for (&joint, &weight) in joints.get(i)?.iter().zip(weights.get(i)?) {
            if let Some(bone) = bones.get(usize::from(joint)).filter(|_| weight > 0.0) {
                sum += *bone * weight;
                total += weight;
            }
        }
        (total > 1e-6).then(|| sum * (1.0 / total))
    }
}

/// The triangles of a mesh, by vertex.
pub(super) fn triangles(mesh: &Mesh, count: usize) -> impl Iterator<Item = [usize; 3]> + '_ {
    let mut indices: Box<dyn Iterator<Item = usize>> = match mesh.indices() {
        Some(indices) => Box::new(indices.iter()),
        None => Box::new(0..count),
    };
    std::iter::from_fn(move || Some([indices.next()?, indices.next()?, indices.next()?])).filter(move |t| t.iter().all(|&i| i < count))
}

/// Where the vertices of a part are drawn, in the world.
pub(super) fn posed(vertices: &Vertices, place: &GlobalTransform, skin: Option<(&SkinnedMesh, &SkinnedMeshInverseBindposes)>, joints: &Query<&GlobalTransform>) -> Vec<Vec3> {
    let place = place.to_matrix();
    let bones: Vec<Mat4> = skin.map_or_else(Vec::new, |(skin, binds)| {
        skin.joints.iter().zip(binds.iter()).map(|(&j, bind)| joints.get(j).map_or(place, GlobalTransform::to_matrix) * *bind).collect()
    });
    (0..vertices.at.len())
        .map(|i| vertices.blend(i, &bones).unwrap_or(place).transform_point3(Vec3::from(vertices.at[i])))
        .collect()
}

/// A place on a surface: how far off it is, the triangle and the weights of its corners.
#[derive(Clone, Copy, Debug)]
pub(super) struct Nearest {
    pub distance: f32,
    pub triangle: [usize; 3],
    pub weights: Vec3,
}

/// The nearest point of the triangles over `at` to `p`, no farther than `reach`. With a normal,
/// a triangle that faces away from it is taken only when none faces it: a point on a thin panel
/// belongs to the side that was hit.
pub(super) fn nearest(at: &[Vec3], triangles: impl Iterator<Item = [usize; 3]>, p: Vec3, normal: Option<Vec3>, reach: f32) -> Option<Nearest> {
    let mut best: Option<(bool, Nearest)> = None;
    for triangle in triangles {
        let [a, b, c] = triangle.map(|i| at[i]);
        let weights = closest(p, a, b, c);
        let distance = p.distance(a * weights.x + b * weights.y + c * weights.z);
        if !distance.is_finite() || distance > reach {
            continue;
        }
        let away = normal.is_some_and(|n| (b - a).cross(c - a).dot(n) < 0.0);
        if best.is_none_or(|(b_away, b)| (away, distance) < (b_away, b.distance)) {
            best = Some((away, Nearest { distance, triangle, weights }));
        }
    }
    best.map(|(_, hit)| hit)
}

/// The first triangle facing `normal` (of length one) on the line from `p` along it, `way` 1 or
/// against it, -1, no farther than `reach`.
pub(super) fn along(at: &[Vec3], triangles: impl Iterator<Item = [usize; 3]>, p: Vec3, normal: Vec3, way: f32, reach: f32) -> Option<Nearest> {
    // So the line does not slip through between two triangles that share an edge.
    const EDGE: f32 = -1e-4;
    let mut best: Option<Nearest> = None;
    for triangle in triangles {
        let [a, b, c] = triangle.map(|i| at[i]);
        let (ab, ac) = (b - a, c - a);
        let n = ab.cross(ac);
        let facing = n.dot(normal);
        if facing <= 1e-6 * n.length() {
            continue;
        }
        let distance = (a - p).dot(n) / (facing * way);
        if !(0.0..=best.map_or(reach, |b| b.distance)).contains(&distance) {
            continue;
        }
        let on = p + normal * (way * distance) - a;
        let area = n.length_squared();
        let (v, w) = (on.cross(ac).dot(n) / area, ab.cross(on).dot(n) / area);
        let weights = Vec3::new(1.0 - v - w, v, w);
        if weights.min_element() >= EDGE {
            best = Some(Nearest { distance, triangle, weights });
        }
    }
    best
}

/// The corner weights of the point of a triangle nearest to `p`.
fn closest(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let along = |from: Vec3, to: Vec3| {
        let edge = to - from;
        ((p - from).dot(edge) / edge.length_squared().max(1e-20)).clamp(0.0, 1.0)
    };
    let (ab, ac) = (b - a, c - a);
    let n = ab.cross(ac);
    let area = n.length_squared();
    if area > 1e-20 {
        let v = (p - a).cross(ac).dot(n) / area;
        let w = ab.cross(p - a).dot(n) / area;
        if v >= 0.0 && w >= 0.0 && v + w <= 1.0 {
            return Vec3::new(1.0 - v - w, v, w);
        }
    }
    let (s, t, u) = (along(a, b), along(b, c), along(c, a));
    [Vec3::new(1.0 - s, s, 0.0), Vec3::new(0.0, 1.0 - t, t), Vec3::new(u, 0.0, 1.0 - u)]
        .into_iter()
        .min_by(|x, y| {
            let far = |k: &Vec3| p.distance_squared(a * k.x + b * k.y + c * k.z);
            far(x).total_cmp(&far(y))
        })
        .unwrap_or(Vec3::X)
}

/// The box round the rest places of `parts`.
pub(super) fn bounds<'a>(parts: impl Iterator<Item = (&'a Mesh, Mat4)>) -> Option<Bounds> {
    let (mut low, mut high) = (Vec3::MAX, Vec3::MIN);
    for (mesh, rest) in parts {
        for p in Vertices::of(mesh).map_or(&[][..], |v| v.at) {
            let p = rest.transform_point3(Vec3::from(*p));
            if p.is_finite() {
                (low, high) = (low.min(p), high.max(p));
            }
        }
    }
    // A flat model still has a box with a size.
    let thin = 1e-3 * (high - low).max_element().max(1.0);
    low.cmple(high).all().then(|| {
        let half = ((high - low) * 0.5).max(Vec3::splat(thin));
        let middle = (low + high) * 0.5;
        Bounds { min: (middle - half).to_array(), max: (middle + half).to_array() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_point_is_found_inside_on_an_edge_and_at_a_corner() {
        let (a, b, c) = (Vec3::ZERO, Vec3::X, Vec3::Y);
        let at = |k: Vec3| a * k.x + b * k.y + c * k.z;
        assert!(at(closest(Vec3::new(0.25, 0.25, 3.0), a, b, c)).distance(Vec3::new(0.25, 0.25, 0.0)) < 1e-6);
        assert!(at(closest(Vec3::new(0.5, -2.0, 0.0), a, b, c)).distance(Vec3::new(0.5, 0.0, 0.0)) < 1e-6);
        assert!(at(closest(Vec3::new(-1.0, 4.0, 1.0), a, b, c)).distance(c) < 1e-6);
        assert!(at(closest(Vec3::new(1.0, 1.0, 0.0), a, b, c)).distance(Vec3::new(0.5, 0.5, 0.0)) < 1e-6);
    }

    #[test]
    fn a_thin_panel_gives_the_side_that_was_hit() {
        // Two sheets back to back, a hair apart; the point lies on the far one.
        let at = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(0.0, 0.0, -0.1), Vec3::new(0.0, 1.0, -0.1), Vec3::new(1.0, 0.0, -0.1)];
        let sheets = [[0, 1, 2], [3, 4, 5]];
        let p = Vec3::new(0.2, 0.2, -0.1);
        let hit = |n| nearest(&at, sheets.into_iter(), p, n, 1.0).expect("hit").triangle;
        assert_eq!(hit(None), [3, 4, 5]);
        assert_eq!(hit(Some(Vec3::Z)), [0, 1, 2]);
        assert!(nearest(&at, sheets.into_iter(), p + Vec3::Z * 5.0, None, 1.0).is_none());
    }
}
