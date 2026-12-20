//! Convex hulls whose faces have more than four corners keep their whole face in contact
//! (docs/spec-notes/physics.md §5.5).
//!
//! rapier finds the contact between two convex shapes by clipping the face of each that
//! looks at the other, and parry hands it at most four corners of a face: the first four
//! in the face's order, whatever its size [documented: parry3d 0.31.1,
//! `ConvexPolyhedron::local_support_feature`, "TODO: if there are more than 4 vertices,
//! we need to select four vertices that maximize the area"]. A hull merges every
//! coplanar triangle into one face, so a table top or the bottom of a bottle is one face
//! of 8 to 18 corners, and four neighbours among them are a sliver along one edge. A body
//! lying on the rest of the face clipped against that sliver kept one contact point and
//! sank into the table by its weight, rocking about that point, and never slept: a
//! whetstone, an ashtray, reading glasses and a cigarette sank 3 to 13 units into the two
//! Goodsprings coffee tables (`SubCoffeeTableDirty01`, a hull whose top face has 11
//! corners) [observed: `fnvtool phys cell` with every dynamic reference awake,
//! 2026-11-11; again 2026-11-13: Doc Mitchell's paperweight 001062BB sank 10 units into
//! one and was awake after 20 s at 60 Hz; with `Hull` it rested on the top, asleep,
//! 0.8 units from where it was placed].
//!
//! [`Hull`] is parry's hull with that choice made well: of a face with more than four
//! corners it gives the four that span the most area (a table top all but whole, a round
//! bottom its inscribed square), or, when the contact lies outside them (near a round
//! bottom's rim), the four that span the most with the corner nearest the contact. Both
//! are worked out once, when the shape is made. Everything else (rays, distances, mass,
//! bounding boxes) is the hull's own. `NVF_PHYS_HULL_FACES=0` (a test aid, read once)
//! builds parry's hull as before.

use crate::tapered_cylinder::TaperedCylinder;
use rapier3d::math::{Pose, Real, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingSphere};
use rapier3d::parry::mass_properties::MassProperties;
use rapier3d::parry::query::{PointProjection, PointQuery, Ray, RayCast, RayIntersection};
use rapier3d::parry::shape::{
    ConvexPolyhedron, FeatureId, PackedFeatureId, PolygonalFeature, PolygonalFeatureMap, Shape, ShapeType, SharedShape, SubShapeId, SupportMap,
    TypedShape,
};

/// Whether hulls are built as [`Hull`]: `NVF_PHYS_HULL_FACES=0` builds parry's plain hull
/// (a test aid for comparing, read once).
pub fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("NVF_PHYS_HULL_FACES").map_or(true, |v| v != "0"))
}

/// The convex hull of `points` as a shape. When [`enabled`], use [`Hull`] for
/// wide contact faces or enough vertices to benefit from indexed support.
/// Degenerate points yield `None`.
pub fn convex_hull(points: &[Vector]) -> Option<SharedShape> {
    let poly = ConvexPolyhedron::from_convex_hull(points)?;
    Some(shared_hull(poly, enabled()))
}

fn shared_hull(poly: ConvexPolyhedron, optimize: bool) -> SharedShape {
    if optimize && should_wrap_hull(poly.points().len(), || has_wide_faces(&poly)) {
        SharedShape::new(Hull::new(poly))
    } else {
        SharedShape::new(poly)
    }
}

fn should_wrap_hull(vertex_count: usize, has_wide_faces: impl FnOnce() -> bool) -> bool {
    vertex_count <= MAX_HULL_SUPPORT_VERTICES && (vertex_count >= MIN_SUPPORT_ONLY_VERTICES || has_wide_faces())
}

fn has_wide_faces(poly: &ConvexPolyhedron) -> bool {
    poly.faces().iter().any(|f| f.num_vertices_or_edges > 4)
}

/// Four corners of a face, as positions in its corner loop, in loop order.
type Quad = [u32; 4];

/// The corners a face with more than four of them gives for contacts.
#[derive(Debug, Clone)]
struct FaceQuads {
    /// The four spanning the most area.
    best: Quad,
    /// For each corner, the four spanning the most area with it.
    with: Vec<Quad>,
}

/// A convex hull with its own support map and an outline available from its polygon.
/// For ordinary hulls with large faces it also picks the four corners that span the
/// face best (see the module notes).
#[derive(Debug, Clone)]
pub struct Hull {
    geometry: HullGeometry,
    local_aabb: Aabb,
    /// By face: `None` for a face of four corners or fewer. Empty if all faces are small.
    quads: Vec<Option<FaceQuads>>,
}

#[derive(Debug, Clone)]
enum HullGeometry {
    Polyhedron { poly: ConvexPolyhedron, support: Option<HullSupport> },
    Tapered(TaperedCylinder),
}

impl Hull {
    pub fn new(poly: ConvexPolyhedron) -> Hull {
        let quads = if has_wide_faces(&poly) {
            poly.faces()
                .iter()
                .map(|f| {
                    let n = f.num_vertices_or_edges as usize;
                    (n > 4).then(|| {
                        let first = f.first_vertex_or_edge as usize;
                        let corners: Vec<Vector> = poly.vertices_adj_to_face()[first..first + n].iter().map(|&v| poly.points()[v as usize]).collect();
                        face_quads(&corners)
                    })
                })
                .collect()
        } else {
            Vec::new()
        };
        let local_aabb = poly.compute_local_aabb();
        let support = HullSupport::new(&poly, local_aabb);
        Hull { geometry: HullGeometry::Polyhedron { poly, support }, local_aabb, quads }
    }

    /// Wrap a character shape so collision diagnostics can still draw its polygon.
    /// The taper supplies the original bounds and contact features.
    pub(crate) fn tapered(shape: TaperedCylinder) -> Self {
        let local_aabb = shape.compute_local_aabb();
        Self { geometry: HullGeometry::Tapered(shape), local_aabb, quads: Vec::new() }
    }

    /// The hull's polygon, also used for wireframe diagnostics.
    pub fn polyhedron(&self) -> &ConvexPolyhedron {
        match &self.geometry {
            HullGeometry::Polyhedron { poly, .. } => poly,
            HullGeometry::Tapered(shape) => shape.polyhedron(),
        }
    }
}

/// Twice the area of triangle `a b c`.
fn area2(a: Vector, b: Vector, c: Vector) -> Real {
    (b - a).cross(c - a).length()
}

/// The best quads of a convex polygon (`corners` in loop order, more than four).
fn face_quads(corners: &[Vector]) -> FaceQuads {
    let n = corners.len();
    let at = |i: usize| corners[i % n];
    // With corner `a`: the opposite corner `c`, and on either side of the diagonal the
    // corner farthest from it (the quad's area is the two triangles').
    let with = |a: usize| -> (Quad, Real) {
        let mut best = ([0; 4], -1.0);
        for c in 2..=n - 2 {
            let side = |range: std::ops::Range<usize>| {
                range.map(|j| (j, area2(at(a), at(a + j), at(a + c)))).fold((0, -1.0), |m, x| if x.1 > m.1 { x } else { m })
            };
            let (b, ab) = side(1..c);
            let (d, ad) = side(c + 1..n);
            if ab + ad > best.1 {
                best = ([a, a + b, a + c, a + d].map(|i| (i % n) as u32), ab + ad);
            }
        }
        best
    };
    let all: Vec<(Quad, Real)> = (0..n).map(with).collect();
    let best = all.iter().fold(all[0], |m, x| if x.1 > m.1 { *x } else { m }).0;
    FaceQuads { best, with: all.into_iter().map(|x| x.0).collect() }
}

/// Whether `p`, projected on the plane of `quad` (normal `n`), lies within it.
fn within(quad: &[Vector; 4], n: Vector, p: Vector) -> bool {
    (0..4).all(|i| (quad[(i + 1) % 4] - quad[i]).cross(p - quad[i]).dot(n) >= 0.0)
}

impl Hull {
    /// The face of the hull that looks most along `dir`, with the corners chosen for a
    /// contact near local point `hint` (see the module notes).
    fn feature(&self, dir: Vector, hint: Option<Vector>, out: &mut PolygonalFeature) {
        let poly = self.polyhedron();
        let faces = poly.faces();
        let mut best = 0;
        let mut best_dot = faces[0].normal.dot(dir);
        for (i, f) in faces.iter().enumerate().skip(1) {
            let d = f.normal.dot(dir);
            if d > best_dot {
                best = i;
                best_dot = d;
            }
        }
        let face = &faces[best];
        let first = face.first_vertex_or_edge as usize;
        let n = face.num_vertices_or_edges as usize;
        let verts = &self.polyhedron().vertices_adj_to_face()[first..first + n];
        let edges = &self.polyhedron().edges_adj_to_face()[first..first + n];
        let pick: Quad = match &self.quads[best] {
            None => [0, 1, 2, 3],
            Some(q) => {
                let corner = |i: u32| self.polyhedron().points()[verts[i as usize] as usize];
                match hint {
                    Some(h) if !within(&q.best.map(corner), face.normal, h) => {
                        let nearest = (0..n).min_by(|&a, &b| (corner(a as u32) - h).length_squared().total_cmp(&(corner(b as u32) - h).length_squared())).unwrap_or(0);
                        q.with[nearest]
                    }
                    _ => q.best,
                }
            }
        };
        let count = n.min(4);
        for (slot, &i) in pick[..count].iter().enumerate() {
            let v = verts[i as usize];
            out.vertices[slot] = self.polyhedron().points()[v as usize];
            out.vids[slot] = PackedFeatureId::vertex(v);
            out.eids[slot] = PackedFeatureId::edge(edges[i as usize]);
        }
        out.fid = PackedFeatureId::face(best as u32);
        out.num_vertices = count;
    }
}

#[derive(Debug, Clone)]
struct HullSupport {
    seeds: [u16; 26],
    offsets: Vec<usize>,
    neighbors: Vec<u16>,
    max_abs: Vector,
}

// [design] Keep small hulls on the linear scan and bound local plateau work.
const MIN_HULL_SUPPORT_VERTICES: usize = 17;
// [design: 2026-12-08 benchmark showed v18 regressed 19.1 -> 27.6 ns with crossover near 32
// vertices; keep 17 for wide-face hulls that already wrap in Hull]
const MIN_SUPPORT_ONLY_VERTICES: usize = 32;
// Each vertex index must fit in u16, including the last vertex at index u16::MAX.
const MAX_HULL_SUPPORT_VERTICES: usize = u16::MAX as usize + 1;
const MAX_SUPPORT_PLATEAU: usize = 24;

impl HullSupport {
    fn new(poly: &ConvexPolyhedron, aabb: Aabb) -> Option<Self> {
        let points = poly.points();
        if !(MIN_HULL_SUPPORT_VERTICES..=MAX_HULL_SUPPORT_VERTICES).contains(&points.len()) {
            return None;
        }
        let seeds = std::array::from_fn(|i| {
            let i = i + usize::from(i >= 13);
            let dir = Vector::new((i / 9) as f32 - 1.0, (i / 3 % 3) as f32 - 1.0, (i % 3) as f32 - 1.0);
            rapier3d::parry::utils::point_cloud_support_point_id(dir, points) as u16
        });
        let mut adjacency = vec![Vec::new(); points.len()];
        for e in poly.edges() {
            let [a, b] = e.vertices.map(|v| v as usize);
            adjacency[a].push(b as u16);
            adjacency[b].push(a as u16);
        }
        let mut offsets = Vec::with_capacity(points.len() + 1);
        let mut neighbors = Vec::new();
        for adj in adjacency {
            offsets.push(neighbors.len());
            neighbors.extend(adj);
        }
        offsets.push(neighbors.len());
        Some(Self { seeds, offsets, neighbors, max_abs: aabb.mins.abs().max(aabb.maxs.abs()) })
    }

    fn point(&self, points: &[Vector], dir: Vector) -> Option<Vector> {
        let largest = dir.abs().max_element();
        if largest == 0.0 || !dir.is_finite() {
            return None;
        }
        // Bound both vertices' dot-product rounding. Calculate the product bound
        // before scaling it so tiny coordinates cannot underflow prematurely.
        // Leave room for the dot products and their difference.
        let bound = self.max_abs.dot(dir.abs());
        if !bound.is_finite() || bound >= f32::MAX * 0.5 {
            return None;
        }
        let tolerance = (bound * (8.0 * f32::EPSILON)).max(f32::MIN_POSITIVE);
        let sector = |v: f32| if v.abs() < largest * 0.5 { 1 } else if v < 0.0 { 0 } else { 2 };
        let seed = 9 * sector(dir.x) + 3 * sector(dir.y) + sector(dir.z);
        let mut at = usize::from(self.seeds[seed - usize::from(seed > 13)]);
        let mut value = points[at].dot(dir);
        loop {
            let mut best = at;
            let mut best_value = value;
            let mut close = false;
            for &next in &self.neighbors[self.offsets[at]..self.offsets[at + 1]] {
                let next = usize::from(next);
                let dot = points[next].dot(dir);
                if dot > best_value {
                    best = next;
                    best_value = dot;
                }
                close |= value - dot <= tolerance;
            }
            if best == at {
                if !value.is_finite() {
                    return None;
                }
                return if close { self.plateau_point(points, dir, at, value, tolerance) } else { Some(points[at]) };
            }
            (at, value) = (best, best_value);
        }
    }

    fn plateau_point(&self, points: &[Vector], dir: Vector, at: usize, value: f32, tolerance: f32) -> Option<Vector> {
        let mut queue = [0u16; MAX_SUPPORT_PLATEAU];
        queue[0] = at as u16;
        let (mut head, mut len) = (0, 1);
        let (mut best, mut best_dot) = (at, value);
        while head < len {
            let vertex = usize::from(queue[head]);
            head += 1;
            for &next in &self.neighbors[self.offsets[vertex]..self.offsets[vertex + 1]] {
                let index = usize::from(next);
                let dot = points[index].dot(dir);
                // In exact arithmetic every vertex has a non-decreasing path to
                // the maximizing face. Paths from candidates that round to at least
                // `value` stay within the rounding tolerance of that fixed floor.
                if value - dot > tolerance || queue[..len].contains(&next) {
                    continue;
                }
                *queue.get_mut(len)? = next;
                len += 1;
                // Parry 0.31.1's point_cloud_support_point_id scans in vertex order
                // and replaces its best only on a strict improvement.
                if dot > best_dot || (dot == best_dot && index < best) {
                    (best, best_dot) = (index, dot);
                }
            }
        }
        Some(points[best])
    }
}

impl SupportMap for Hull {
    fn local_support_point(&self, dir: Vector) -> Vector {
        match &self.geometry {
            HullGeometry::Polyhedron { poly, support } => support.as_ref()
                .and_then(|s| s.point(poly.points(), dir))
                .unwrap_or_else(|| poly.local_support_point(dir)),
            HullGeometry::Tapered(shape) => shape.local_support_point(dir),
        }
    }
}

impl PolygonalFeatureMap for Hull {
    fn local_support_feature(&self, dir: Vector, out: &mut PolygonalFeature) {
        if self.quads.is_empty() {
            self.polyhedron().local_support_feature(dir, out);
        } else {
            self.feature(dir, None, out);
        }
    }

    fn local_support_feature_toward(&self, dir: Vector, hint: Vector, out: &mut PolygonalFeature) {
        if self.quads.is_empty() {
            self.polyhedron().local_support_feature_toward(dir, hint, out);
        } else {
            self.feature(dir, Some(hint), out);
        }
    }

    fn is_convex_polyhedron(&self) -> bool {
        true
    }
}

impl RayCast for Hull {
    fn cast_local_ray_and_get_normal(&self, ray: &Ray, max_time_of_impact: Real, solid: bool) -> Option<RayIntersection> {
        match &self.geometry {
            HullGeometry::Tapered(shape) => shape.cast_local_ray_and_get_normal(ray, max_time_of_impact, solid),
            HullGeometry::Polyhedron { poly, .. } => poly.cast_local_ray_and_get_normal(ray, max_time_of_impact, solid),
        }
    }
}

impl PointQuery for Hull {
    fn project_local_point(&self, point: Vector, solid: bool) -> PointProjection {
        self.polyhedron().project_local_point(point, solid)
    }

    fn project_local_point_and_get_feature(&self, point: Vector) -> (PointProjection, FeatureId) {
        self.polyhedron().project_local_point_and_get_feature(point)
    }
}

impl Shape for Hull {
    fn compute_local_aabb(&self) -> Aabb {
        self.local_aabb
    }

    fn compute_local_bounding_sphere(&self) -> BoundingSphere {
        self.polyhedron().compute_local_bounding_sphere()
    }

    fn compute_aabb(&self, position: &Pose) -> Aabb {
        match &self.geometry {
            HullGeometry::Tapered(shape) => shape.compute_aabb(position),
            HullGeometry::Polyhedron { poly, .. } if self.quads.is_empty() => poly.compute_aabb(position),
            HullGeometry::Polyhedron { .. } => self.local_aabb.transform_by(position),
        }
    }

    fn clone_dyn(&self) -> Box<dyn Shape> {
        Box::new(self.clone())
    }

    fn scale_dyn(&self, scale: Vector, num_subdivisions: u32) -> Option<Box<dyn Shape>> {
        match &self.geometry {
            HullGeometry::Tapered(shape) => shape.scale_dyn(scale, num_subdivisions),
            HullGeometry::Polyhedron { poly, .. } => Some(Box::new(Hull::new(poly.clone().scaled(scale)?))),
        }
    }

    fn mass_properties(&self, density: Real) -> MassProperties {
        self.polyhedron().mass_properties(density)
    }

    fn is_convex(&self) -> bool {
        true
    }

    fn shape_type(&self) -> ShapeType {
        ShapeType::Custom
    }

    fn as_typed_shape(&self) -> TypedShape<'_> {
        match &self.geometry {
            // A support-only wrapper has the exact geometry of its inner polyhedron.
            // Expose that view so Rapier can build its CCD proxy, including as a
            // compound child. The wrapper itself keeps its custom ShapeType.
            HullGeometry::Polyhedron { poly, support: Some(_) } if self.quads.is_empty() => poly.as_typed_shape(),
            _ => TypedShape::Custom(self),
        }
    }

    fn ccd_thickness(&self) -> Real {
        self.polyhedron().ccd_thickness()
    }

    fn ccd_angular_thickness(&self) -> Real {
        self.polyhedron().ccd_angular_thickness()
    }

    fn as_support_map(&self) -> Option<&dyn SupportMap> {
        Some(self as &dyn SupportMap)
    }

    fn as_polygonal_feature_map(&self) -> Option<(&dyn PolygonalFeatureMap, Real)> {
        match &self.geometry {
            HullGeometry::Tapered(shape) => shape.as_polygonal_feature_map(),
            HullGeometry::Polyhedron { .. } => Some((self as &dyn PolygonalFeatureMap, 0.0)),
        }
    }

    fn feature_normal_at_point(&self, subshape: SubShapeId, feature: FeatureId, point: Vector) -> Option<Vector> {
        self.polyhedron().feature_normal_at_point(subshape, feature, point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A slab `w` by `d` and `h` thick whose top and bottom are `n`-gons (a round table top
    /// when `n` is large; corners on the ellipse through the slab's corners otherwise).
    fn slab(n: usize, w: f32, d: f32, h: f32) -> Vec<Vector> {
        let mut pts = Vec::new();
        for i in 0..n {
            let a = std::f32::consts::TAU * (i as f32 + 0.5) / n as f32;
            for z in [0.0, h] {
                pts.push(Vector::new(w * a.cos(), d * a.sin(), z));
            }
        }
        pts
    }

    fn top_feature(shape: &dyn PolygonalFeatureMap, hint: Option<Vector>) -> Vec<Vector> {
        let mut f = PolygonalFeature::default();
        match hint {
            Some(h) => shape.local_support_feature_toward(Vector::Z, h, &mut f),
            None => shape.local_support_feature(Vector::Z, &mut f),
        }
        f.vertices[..f.num_vertices].to_vec()
    }

    /// Area of a convex polygon in the xy plane.
    fn area(p: &[Vector]) -> f32 {
        (0..p.len()).map(|i| p[i].x * p[(i + 1) % p.len()].y - p[(i + 1) % p.len()].x * p[i].y).sum::<f32>().abs() / 2.0
    }

    #[test]
    fn support_walk_matches_parry_vertex_for_a_thousand_directions() {
        let mut points = Vec::new();
        for i in 0..47 {
            let angle = i as f32 * std::f32::consts::TAU / 47.0;
            let (sin, cos) = angle.sin_cos();
            points.push(Vector::new(3.0 * cos, 2.0 * sin, -1.0));
            points.push(Vector::new(1.5 * cos + 0.2, sin, 2.0));
        }
        let hull = Hull::new(ConvexPolyhedron::from_convex_hull(&points).unwrap());
        assert!(matches!(hull.geometry, HullGeometry::Polyhedron { support: Some(_), .. }));
        for dir in [Vector::ZERO, Vector::X, Vector::Y, Vector::Z, -Vector::Z] {
            assert_eq!(hull.local_support_point(dir), hull.polyhedron().local_support_point(dir), "{dir:?}");
        }
        for i in 0..1000 {
            let z = -1.0 + (i as f32 + 0.5) * 0.002;
            let (y, x) = (i as f32 * 2.399_963_1).sin_cos();
            let radius = (1.0 - z * z).sqrt();
            let dir = Vector::new(x * radius, y * radius, z);
            assert_eq!(hull.local_support_point(dir), hull.polyhedron().local_support_point(dir), "{dir:?}");
        }
    }

    #[test]
    fn indexed_support_matches_parry_on_triangle_faces_edges_and_polygon_plateaus() {
        let mut bipyramid: Vec<_> = (0..32).map(|i| {
            let angle = std::f32::consts::TAU * i as f32 / 32.0;
            let (y, x) = angle.sin_cos();
            Vector::new(x, y, 0.0)
        }).collect();
        bipyramid.extend([Vector::Z, -Vector::Z]);
        let polygon = slab(12, 2.0, 1.0, 0.25);
        let mut rng = 41_u32;
        let mut component = || {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((rng >> 8) as f32) * (1.0 / 8_388_608.0) - 1.0
        };
        for (points, wide) in [(bipyramid, false), (polygon, true)] {
            let poly = ConvexPolyhedron::from_convex_hull(&points).unwrap();
            assert_eq!(has_wide_faces(&poly), wide);
            assert_eq!(convex_hull(&points).unwrap().as_shape::<Hull>().is_some(), enabled());
            let hull = Hull::new(poly);
            let HullGeometry::Polyhedron { poly, support: Some(support) } = &hull.geometry else {
                panic!("expected indexed support");
            };
            let compare = |dir: Vector| {
                let actual = hull.local_support_point(dir);
                let expected = poly.local_support_point(dir);
                assert_eq!(actual, expected, "vertex for {dir:?}");
                assert_eq!(actual.dot(dir).to_bits(), expected.dot(dir).to_bits(), "dot for {dir:?}");
            };
            for dir in [Vector::ZERO, Vector::X, -Vector::X, Vector::Y, -Vector::Y, Vector::Z, -Vector::Z] {
                compare(dir);
            }
            for face in poly.faces() {
                compare(face.normal);
            }
            for &edge_id in poly.edges_adj_to_face() {
                let edge = &poly.edges()[edge_id as usize];
                let [a, b] = edge.faces.map(|i| poly.faces()[i as usize].normal);
                compare(a + b);
            }
            for _ in 0..5_000 {
                compare(Vector::new(component(), component(), component()));
            }
            if wide {
                assert_eq!(support.point(poly.points(), Vector::Z), Some(poly.local_support_point(Vector::Z)));
            }
        }

        let poly = ConvexPolyhedron::from_convex_hull(&slab(MAX_SUPPORT_PLATEAU + 1, 1.0, 1.0, 0.25)).unwrap();
        let support = HullSupport::new(&poly, poly.compute_local_aabb()).unwrap();
        assert_eq!(support.point(poly.points(), Vector::Z), None, "an oversized plateau falls back");
        let expected = poly.local_support_point(Vector::Z);
        assert_eq!(Hull::new(poly).local_support_point(Vector::Z), expected);
    }

    #[test]
    fn indexed_support_uses_parry_for_small_hulls_and_invalid_directions() {
        let small = ConvexPolyhedron::from_convex_hull(&slab(8, 2.0, 1.0, 0.25)).unwrap();
        assert_eq!(small.points().len(), MIN_HULL_SUPPORT_VERTICES - 1);
        assert!(HullSupport::new(&small, small.compute_local_aabb()).is_none());
        let small = Hull::new(small);
        assert_eq!(small.local_support_point(Vector::Z), small.polyhedron().local_support_point(Vector::Z));

        let mut points = slab(16, 2.0, 1.0, 0.0);
        points.push(Vector::Z);
        let poly = ConvexPolyhedron::from_convex_hull(&points).unwrap();
        assert_eq!(poly.points().len(), MIN_HULL_SUPPORT_VERTICES);
        let support = HullSupport::new(&poly, poly.compute_local_aabb()).unwrap();
        assert_eq!(support.point(poly.points(), -Vector::Z), Some(poly.local_support_point(-Vector::Z)));
        let hull = Hull::new(poly);
        for dir in [Vector::ZERO, Vector::new(f32::NAN, 1.0, 0.0), Vector::splat(f32::INFINITY), Vector::splat(f32::MAX)] {
            assert_eq!(support.point(hull.polyhedron().points(), dir), None);
            assert_eq!(hull.local_support_point(dir), hull.polyhedron().local_support_point(dir));
        }
    }

    #[test]
    fn hull_wrapping_respects_index_capacity() {
        assert!(!should_wrap_hull(16, || false));
        assert!(should_wrap_hull(16, || true));
        assert!(!should_wrap_hull(17, || false));
        assert!(should_wrap_hull(17, || true));
        assert!(!should_wrap_hull(31, || false));
        assert!(should_wrap_hull(32, || false));
        assert!(should_wrap_hull(65_536, || false));
        assert!(!should_wrap_hull(65_537, || false));
        assert!(!should_wrap_hull(65_537, || true));
    }

    #[test]
    fn support_only_wrapping_boundary_respects_crossover_and_wide_face_threshold() {
        let mut pts31 = slab(MIN_SUPPORT_ONLY_VERTICES - 3, 0.5, 0.5, 0.0);
        pts31.extend([Vector::Z * 0.5, -Vector::Z * 0.5]);
        let poly31 = ConvexPolyhedron::from_convex_hull(&pts31).unwrap();
        assert_eq!(poly31.points().len(), 31);
        assert!(!has_wide_faces(&poly31));
        let shape31 = shared_hull(poly31, true);
        assert!(shape31.as_shape::<Hull>().is_none());
        assert!(shape31.as_convex_polyhedron().is_some());

        let mut pts32 = slab(MIN_SUPPORT_ONLY_VERTICES - 2, 0.5, 0.5, 0.0);
        pts32.extend([Vector::Z * 0.5, -Vector::Z * 0.5]);
        let poly32 = ConvexPolyhedron::from_convex_hull(&pts32).unwrap();
        assert_eq!(poly32.points().len(), 32);
        assert!(!has_wide_faces(&poly32));
        let shape32 = shared_hull(poly32, true);
        let hull32 = shape32.as_shape::<Hull>().expect("32-vertex support-only hull must wrap");
        assert!(matches!(hull32.geometry, HullGeometry::Polyhedron { support: Some(_), .. }));

        let mut pts17 = slab(MIN_HULL_SUPPORT_VERTICES - 1, 2.0, 1.0, 0.0);
        pts17.push(Vector::Z);
        let poly17 = ConvexPolyhedron::from_convex_hull(&pts17).unwrap();
        assert_eq!(poly17.points().len(), 17);
        assert!(has_wide_faces(&poly17));
        let shape17 = shared_hull(poly17, true);
        let hull17 = shape17.as_shape::<Hull>().expect("17-vertex wide-face hull must stay wrapped");
        assert!(matches!(hull17.geometry, HullGeometry::Polyhedron { support: Some(_), .. }));
    }

    #[test]
    fn indexed_hull_preserves_moving_compound_ccd() {
        use rapier3d::parry::query::sweep_toi::ToiProxy;
        use rapier3d::prelude::*;

        fn step_past_wall(hull: SharedShape, include_bystander: bool, ccd_substeps: usize) -> Real {
            let mut world = PhysicsWorld::new();
            world.gravity = Vector::ZERO;
            world.integration_parameters.max_ccd_substeps = ccd_substeps;
            world.insert_collider(ColliderBuilder::cuboid(0.05, 1.0, 1.0), None);

            let mut children = vec![(Pose::translation(0.75, 0.25, 0.0), hull)];
            if include_bystander {
                // The ball has a valid proxy but passes beside the wall.
                children.push((Pose::translation(0.0, 3.0, 0.0), SharedShape::ball(0.25)));
            }
            let body = world.insert_body(
                RigidBodyBuilder::dynamic()
                    .translation(Vector::new(-3.0, 0.0, 0.0))
                    .linvel(Vector::new(4.0 / world.integration_parameters.dt, 0.0, 0.0))
                    .ccd_enabled(true),
            );
            world.insert_collider(ColliderBuilder::compound(children), Some(body));
            world.step();
            world.bodies[body].translation().x
        }

        // A 32-vertex bipyramid with triangular faces. This was a plain polyhedron
        // before indexed support became available for hulls without wide faces.
        let mut points = slab(MIN_SUPPORT_ONLY_VERTICES - 2, 0.5, 0.5, 0.0);
        points.extend([Vector::Z * 0.5, -Vector::Z * 0.5]);
        let poly = ConvexPolyhedron::from_convex_hull(&points).unwrap();
        assert_eq!(poly.points().len(), MIN_SUPPORT_ONLY_VERTICES);
        assert!(!has_wide_faces(&poly));

        let plain = shared_hull(poly.clone(), false);
        assert!(plain.as_convex_polyhedron().is_some());
        let indexed = shared_hull(poly.clone(), true);
        let hull = indexed.as_shape::<Hull>().expect("the production constructor wrapped the hull");
        let HullGeometry::Polyhedron { support: Some(_), .. } = &hull.geometry else {
            panic!("the wrapped hull must have indexed support");
        };

        for include_bystander in [false, true] {
            let without_ccd = step_past_wall(plain.clone(), include_bystander, 0);
            assert!(without_ccd > 0.9, "without CCD, the hull must tunnel through the wall: {without_ccd}");

            let baseline = step_past_wall(plain.clone(), include_bystander, 1);
            assert!((-2.0..-1.0).contains(&baseline), "plain hull must stop just before the wall: {baseline}");
            let actual = step_past_wall(indexed.clone(), include_bystander, 1);
            assert!(
                (actual - baseline).abs() < 1.0e-5,
                "CCD stop position: wrapped={actual}, plain={baseline}, bystander={include_bystander}"
            );
        }

        let proxy = ToiProxy::from_shape(indexed.as_ref()).expect("indexed hull has a CCD proxy");
        assert_eq!(proxy.points(), poly.points());
        assert_eq!(proxy.radius, 0.0);
        assert!(indexed.as_convex_polyhedron().is_none(), "the wrapper keeps its actual concrete type");
    }

    #[test]
    fn a_large_face_gives_the_four_corners_spanning_most_of_it() {
        // A 12-gon top: parry's four are a third of the rim, under a quarter of the face;
        // the best four are its inscribed square (64 % of a circle; here of the 12-gon, 67 %).
        let poly = ConvexPolyhedron::from_convex_hull(&slab(12, 1.0, 1.0, 0.1)).unwrap();
        let top = poly.faces().iter().find(|f| f.normal.z > 0.99).unwrap();
        assert_eq!(top.num_vertices_or_edges, 12);
        let full = 3.0; // 12-gon of radius 1: 3 r²
        let plain = area(&top_feature(&poly, None));
        let hull = Hull::new(poly.clone());
        let best = area(&top_feature(&hull, None));
        assert!(plain < 0.25 * full, "parry's four: {plain}");
        assert!(best > 0.65 * full, "the best four: {best}");
        // A face of four corners or fewer (a side) is given as parry gives it.
        let side = |s: &dyn PolygonalFeatureMap| {
            let mut f = PolygonalFeature::default();
            s.local_support_feature(Vector::X, &mut f);
            (f.vertices[..f.num_vertices].to_vec(), f.fid)
        };
        assert_eq!(side(&hull), side(&poly));
        assert_eq!(side(&hull).0.len(), 4);
    }

    #[test]
    fn a_contact_outside_the_best_four_gets_four_around_it() {
        let hull = Hull::new(ConvexPolyhedron::from_convex_hull(&slab(12, 1.0, 1.0, 0.1)).unwrap());
        // On the rim between two corners of the inscribed square.
        let mut rim = None;
        for k in 0..12 {
            let a = std::f32::consts::TAU * k as f32 / 12.0;
            let p = Vector::new(0.97 * a.cos(), 0.97 * a.sin(), 0.1);
            let q = top_feature(&hull, None);
            let n = Vector::Z;
            if !within(&[q[0], q[1], q[2], q[3]], n, p) {
                rim = Some(p);
                break;
            }
        }
        let p = rim.expect("a rim point outside the best four");
        let q = top_feature(&hull, Some(p));
        assert!(within(&[q[0], q[1], q[2], q[3]], Vector::Z, p) || q.iter().any(|c| (*c - p).length() < 0.3), "{q:?} around {p:?}");
        assert!(area(&q) > 0.6 * 3.0, "{}", area(&q));
    }

    /// The table of [`a_table_top_of_eleven_corners_is_all_but_whole`]: 100 by 70 by 40 game
    /// units, top at z = 40.
    fn table_points() -> Vec<Vector> {
        let top = [(-50.0, -30.0), (-45.0, -35.0), (45.0, -35.0), (50.0, -30.0), (50.0, 30.0), (45.0, 35.0), (10.0, 35.0), (0.0, 35.0), (-10.0, 35.0), (-45.0, 35.0), (-50.0, 30.0)];
        top.iter().flat_map(|&(x, y)| [Vector::new(x, y, 40.0), Vector::new(x, y, 0.0)]).collect()
    }

    /// A whetstone (37 by 13 by 7 game units, 25 kg) laid on the table's top where parry's
    /// four corners of it are not; where it is after `secs` (centre z, game units) and
    /// whether it fell asleep, in a world of rapier units (70 game units a metre).
    fn stone_on_table(table: SharedShape, secs: f32) -> (f32, bool) {
        use rapier3d::prelude::*;
        let k = 1.0 / 70.0;
        let mut w = PhysicsWorld::new();
        w.gravity = Vector::new(0.0, 0.0, -9.81);
        let t = w.insert_body(RigidBodyBuilder::fixed());
        w.insert_collider(ColliderBuilder::new(table), Some(t));
        // Away from parry's four: opposite their middle across the top's middle.
        let poly = ConvexPolyhedron::from_convex_hull(&table_points()).unwrap();
        let four = top_feature(&poly, None);
        let mid = four.iter().fold(Vector::ZERO, |a, b| a + *b) / 4.0;
        let at = Vector::new(-mid.x.signum() * 25.0, -mid.y.signum() * 15.0, 40.0 + 3.5);
        let s = w.insert_body(RigidBodyBuilder::dynamic().translation(at * k));
        let c = ColliderBuilder::cuboid(18.5 * k, 6.5 * k, 3.5 * k).friction(0.5).restitution(0.4).mass(25.0);
        w.insert_collider(c, Some(s));
        let mut asleep = false;
        for _ in 0..(secs * 60.0) as usize {
            w.step();
            asleep = w.bodies[s].is_sleeping();
        }
        (w.bodies[s].translation().z / k, asleep)
    }

    #[test]
    fn a_stone_on_a_table_top_of_many_corners_rests_on_it() {
        let k = 1.0 / 70.0;
        let pts: Vec<Vector> = table_points().into_iter().map(|p| p * k).collect();
        let hull = SharedShape(Arc::new(Hull::new(ConvexPolyhedron::from_convex_hull(&pts).unwrap())));
        let (z, asleep) = stone_on_table(hull, 3.0);
        assert!((z - 43.5).abs() < 0.5 && asleep, "with its whole top: centre at z {z} (resting: 43.5), asleep {asleep}");
        // parry's own hull clips the stone against four corners along one edge: one point
        // is left and the stone sinks [observed 2026-11-11: 8 units in 3 s]. Should a parry
        // update choose the corners itself, this fails and `Hull` can go.
        let plain = SharedShape(Arc::new(ConvexPolyhedron::from_convex_hull(&pts).unwrap()));
        let (z, _) = stone_on_table(plain, 3.0);
        assert!(z < 42.5, "parry's hull: centre at z {z}");
    }

    #[test]
    fn a_table_top_of_eleven_corners_is_all_but_whole() {
        // A rectangle 100 by 70 with its corners cut (8 corners) plus three on one edge.
        let mut top = vec![(-50.0, -30.0), (-45.0, -35.0), (45.0, -35.0), (50.0, -30.0), (50.0, 30.0), (45.0, 35.0), (10.0, 35.0), (0.0, 35.0), (-10.0, 35.0), (-45.0, 35.0), (-50.0, 30.0)];
        top.reverse();
        let mut pts = Vec::new();
        for (x, y) in &top {
            pts.push(Vector::new(*x, *y, 40.0));
            pts.push(Vector::new(*x, *y, 0.0));
        }
        let poly = ConvexPolyhedron::from_convex_hull(&pts).unwrap();
        let full = 100.0 * 70.0 - 4.0 * 12.5;
        let plain = area(&top_feature(&poly, None));
        let a = area(&top_feature(&Hull::new(poly), None));
        assert!(plain < 0.5 * full, "parry's four: {plain}");
        assert!(a > 0.9 * full, "{a}");
    }
}
