//! Constant-time support for the regular, tapered character hulls.

use rapier3d::math::{Pose, Real, Rotation, Vector};
use rapier3d::parry::bounding_volume::{Aabb, BoundingSphere};
use rapier3d::parry::query::{PointProjection, PointQuery, Ray, RayCast, RayIntersection};
use rapier3d::parry::shape::{
    FeatureId, PackedFeatureId, PolygonalFeature, PolygonalFeatureMap, Shape, ShapeType,
    SupportMap, TypedShape,
};
use rapier3d::prelude::{ConvexPolyhedron, MassProperties};
use std::sync::{Arc, OnceLock};

/// A regular prism with a truncated cone at each end. All four rings share the same
/// angular grid, so the nearest spoke supports every ring. Contact features keep the
/// polygon's vertices, winding and feature IDs.
#[derive(Debug, Clone)]
pub(crate) struct TaperedCylinder {
    rim: Vec<[usize; 4]>,
    spokes: Arc<[[usize; 2]]>,
    axial: [usize; 2],
    face_sectors: FaceSectors,
    axial_faces: [usize; 2],
    axial_unique: [bool; 2],
    poly: ConvexPolyhedron,
    aabb: Aabb,
    ray_aabb: Aabb,
}

impl TaperedCylinder {
    pub(crate) fn polyhedron(&self) -> &ConvexPolyhedron {
        &self.poly
    }

    pub(crate) fn new(
        radius: f32,
        flat: f32,
        half: f32,
        cone: f32,
        k: f32,
        rings: usize,
    ) -> Option<Self> {
        let circum = (std::f32::consts::PI / rings as f32).cos();
        let (radius, tip) = (radius / circum, flat / circum);
        let mut points = Vec::with_capacity(2 + rings * 4);
        points.extend([
            Vector::new(0.0, 0.0, -half) * k,
            Vector::new(0.0, 0.0, half) * k,
        ]);
        for i in 0..rings {
            let a = i as f32 / rings as f32 * std::f32::consts::TAU;
            for (r, z) in [
                (tip, -half),
                (radius, cone - half),
                (radius, half - cone),
                (tip, half),
            ] {
                points.push(Vector::new(r * a.cos(), r * a.sin(), z) * k);
            }
        }
        let poly = ConvexPolyhedron::from_convex_hull(&points)?;
        let point_key = |p: Vector| p.to_array().map(|v| if v == 0.0 { 0 } else { v.to_bits() });
        let ranks: std::collections::HashMap<_, _> = poly
            .points()
            .iter()
            .enumerate()
            .map(|(i, &p)| (point_key(p), i))
            .collect();
        let rim = points[2..]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|spoke| {
                std::array::from_fn(|i| {
                    ranks
                        .get(&point_key(spoke[i]))
                        .copied()
                        .unwrap_or(usize::MAX)
                })
            })
            .collect();
        static SPOKES_12: OnceLock<Arc<[[usize; 2]]>> = OnceLock::new();
        static SPOKES_48: OnceLock<Arc<[[usize; 2]]>> = OnceLock::new();
        let spokes = match rings {
            12 => Arc::clone(SPOKES_12.get_or_init(|| spoke_table(12))),
            48 => Arc::clone(SPOKES_48.get_or_init(|| spoke_table(48))),
            _ => spoke_table(rings),
        };
        let aabb = poly.compute_local_aabb();
        let axial =
            [-Vector::Z, Vector::Z].map(|dir| ranks[&point_key(poly.local_support_point(dir))]);
        let axial_faces = [-Vector::Z, Vector::Z].map(|dir| best_face(&poly, dir));
        let axial_unique = [-Vector::Z, Vector::Z].map(|dir| {
            let best = axial_faces[usize::from(dir.z > 0.0)];
            let dot = poly.faces()[best].normal.dot(dir);
            poly.faces().iter().enumerate().all(|(id, face)| {
                id == best || dot - face.normal.dot(dir) > 4.0 * f32::EPSILON
            })
        });
        let face_sectors = face_sectors(&poly, axial_faces);
        Some(Self {
            rim,
            spokes,
            axial,
            face_sectors,
            axial_faces,
            axial_unique,
            poly,
            aabb,
            ray_aabb: ray_bounds(aabb),
        })
    }
}

fn spoke_table(rings: usize) -> Arc<[[usize; 2]]> {
    // A slope bin in an octant spans at most 1/128 radian. For the
    // supported ring counts it contains at most one spoke boundary.
    const BINS: usize = 128;
    let to_index = rings as f32 / std::f32::consts::TAU;
    (0..8 * BINS)
        .map(|i| {
            let octant = i / BINS;
            let bin = i % BINS;
            let start = octant as f32 * std::f32::consts::FRAC_PI_4;
            let angle = |slope: f32| {
                if octant.is_multiple_of(2) {
                    start + slope.atan()
                } else {
                    start + std::f32::consts::FRAC_PI_4 - slope.atan()
                }
            };
            let a = angle(bin as f32 / BINS as f32);
            let b = angle((bin + 1) as f32 / BINS as f32);
            let first = (a.min(b) * to_index - 0.0001).round() as isize;
            let last = (a.max(b) * to_index + 0.0001).round() as isize;
            [first, last].map(|index| index.rem_euclid(rings as isize) as usize)
        })
        .collect()
}

impl SupportMap for TaperedCylinder {
    fn local_support_point(&self, dir: Vector) -> Vector {
        let points = self.poly.points();
        let axial = if dir.z == 0.0 {
            0
        } else {
            self.axial[usize::from(dir.z > 0.0)]
        };
        if dir.x == 0.0 && dir.y == 0.0 {
            return points[axial];
        }
        let x = dir.x.abs();
        let y = dir.y.abs();
        if self.rim.len() > 128 || !dir.is_finite() || x.max(y) <= dir.z.abs() * f32::EPSILON * 8.0
        {
            return self.poly.local_support_point(dir);
        }
        let bins = self.spokes.len() / 8;
        let sector = direction_sector(dir, bins);
        let [first, last] = self.spokes[sector];
        let mut best = (points[axial].dot(dir), axial);
        // Compare with the neighboring spoke at a face boundary, where float
        // rounding can select either one. Exact projection ties keep the original
        // hull vertex order so GJK starts from the same corner.
        let mut consider = |i: usize| {
            for rank in self.rim[i] {
                if let Some(p) = points.get(rank) {
                    let dot = p.dot(dir);
                    if dot > best.0 || (dot == best.0 && rank < best.1) {
                        best = (dot, rank);
                    }
                }
            }
        };
        consider(first);
        if first != last {
            consider(last);
        }
        points[best.1]
    }
}

fn direction_sector(dir: Vector, bins: usize) -> usize {
    let (x, y) = (dir.x.abs(), dir.y.abs());
    let octant = match (dir.x < 0.0, dir.y < 0.0, y > x) {
        (false, false, false) => 0,
        (false, false, true) => 1,
        (true, false, true) => 2,
        (true, false, false) => 3,
        (true, true, false) => 4,
        (true, true, true) => 5,
        (false, true, true) => 6,
        (false, true, false) => 7,
    };
    let bin = ((x.min(y) / x.max(y) * bins as f32) as usize).min(bins - 1);
    octant * bins + bin
}

const FACE_BINS: usize = 8;
const MAX_FACE_SLOPE: f64 = 16.0;

#[derive(Debug, Clone)]
struct FaceSectors {
    offsets: Vec<usize>,
    faces: Vec<usize>,
}

impl FaceSectors {
    fn sector(&self, index: usize) -> &[usize] {
        &self.faces[self.offsets[index]..self.offsets[index + 1]]
    }
}

fn best_face(poly: &ConvexPolyhedron, dir: Vector) -> usize {
    let mut feature = PolygonalFeature::default();
    poly.local_support_feature(dir, &mut feature);
    feature.fid.unpack().unwrap_face() as usize
}

/// Bound which face normals can win in each horizontal slope bin, over all supported
/// elevations. A face must at least tie every anchor. Each anchor narrows the range
/// of elevations in which that face can win, using the most favorable horizontal
/// slope anywhere in the bin. Query-time comparisons use the original f32 normals.
fn face_sectors(poly: &ConvexPolyhedron, axial: [usize; 2]) -> FaceSectors {
    let faces = poly.faces();
    let xy = |octant, t| match octant {
        0 => (1.0, t),
        1 => (t, 1.0),
        2 => (-t, 1.0),
        3 => (-1.0, t),
        4 => (-1.0, -t),
        5 => (-t, -1.0),
        6 => (t, -1.0),
        _ => (1.0, -t),
    };
    let mut sectors = FaceSectors { offsets: Vec::with_capacity(8 * FACE_BINS + 1), faces: Vec::new() };
    for sector in 0..8 * FACE_BINS {
        sectors.offsets.push(sectors.faces.len());
        let octant = sector / FACE_BINS;
        let bin = sector % FACE_BINS;
        let (x0, y0) = xy(octant, bin as f64 / FACE_BINS as f64);
        let (x1, y1) = xy(octant, (bin + 1) as f64 / FACE_BINS as f64);
        let (xm, ym) = (((x0 + x1) * 0.5) as f32, ((y0 + y1) * 0.5) as f32);
        let [bottom, side, top] = [-1.0, 0.0, 1.0].map(|z| best_face(poly, Vector::new(xm, ym, z)));
        sectors.faces.extend(faces.iter().enumerate().filter_map(|(id, face)| {
            let [mut lower, mut upper] = [-MAX_FACE_SLOPE, MAX_FACE_SLOPE];
            for anchor in [axial[0], bottom, side, top, axial[1]] {
                let other = faces[anchor].normal;
                let dx = f64::from(face.normal.x) - f64::from(other.x);
                let dy = f64::from(face.normal.y) - f64::from(other.y);
                let dz = f64::from(face.normal.z) - f64::from(other.z);
                // Allow for f32 dot products and bin-edge rounding.
                let gap = (x0 * dx + y0 * dy).max(x1 * dx + y1 * dy) + 0.00002;
                if dz > 0.0 {
                    lower = lower.max(-gap / dz);
                } else if dz < 0.0 {
                    upper = upper.min(-gap / dz);
                } else if gap < 0.0 {
                    return None;
                }
            }
            (lower <= upper).then_some(id)
        }));
    }
    sectors.offsets.push(sectors.faces.len());
    sectors
}

impl PolygonalFeatureMap for TaperedCylinder {
    fn local_support_feature(&self, dir: Vector, out: &mut PolygonalFeature) {
        let horizontal = dir.x.abs().max(dir.y.abs());
        let axial_side = usize::from(dir.z > 0.0);
        let face_id = if dir.is_finite()
            && horizontal == 0.0
            && (1e-20..=1e20).contains(&dir.z.abs())
            && self.axial_unique[axial_side]
        {
            self.axial_faces[axial_side]
        } else if dir.is_finite()
            && (1e-20..=1e20).contains(&horizontal)
            && dir.z.abs() <= (MAX_FACE_SLOPE as f32 * horizontal)
        {
            let faces = self.poly.faces();
            let sector = self.face_sectors.sector(direction_sector(dir, FACE_BINS));
            let Some((&first, rest)) = sector.split_first() else {
                self.poly.local_support_feature(dir, out);
                return;
            };
            let mut best = first;
            let mut best_dot = faces[best].normal.dot(dir);
            for &id in rest {
                let dot = faces[id].normal.dot(dir);
                if dot > best_dot {
                    best = id;
                    best_dot = dot;
                }
            }
            best
        } else {
            // Degenerate and nearly axial directions may tie entire bands.
            self.poly.local_support_feature(dir, out);
            return;
        };
        let face = &self.poly.faces()[face_id];
        let start = face.first_vertex_or_edge as usize;
        let count = face.num_vertices_or_edges.min(4) as usize;
        for i in 0..count {
            let vid = self.poly.vertices_adj_to_face()[start + i];
            let eid = self.poly.edges_adj_to_face()[start + i];
            out.vertices[i] = self.poly.points()[vid as usize];
            out.vids[i] = PackedFeatureId::vertex(vid);
            out.eids[i] = PackedFeatureId::edge(eid);
        }
        out.fid = PackedFeatureId::face(face_id as u32);
        out.num_vertices = count;
    }

    fn is_convex_polyhedron(&self) -> bool {
        true
    }
}

/// Keep grazing rays within the GJK ray test's scaled tolerance.
fn ray_bounds(aabb: Aabb) -> Aabb {
    let extent = aabb.mins.abs().max(aabb.maxs.abs()).length().max(1.0);
    let slop = Vector::splat(2.0 * rapier3d::parry::query::gjk::eps_tol() * extent);
    Aabb::new(aabb.mins - slop, aabb.maxs + slop)
}

impl RayCast for TaperedCylinder {
    fn cast_local_ray_and_get_normal(
        &self,
        ray: &Ray,
        max_time_of_impact: Real,
        solid: bool,
    ) -> Option<RayIntersection> {
        self.ray_aabb.cast_local_ray(ray, max_time_of_impact, true)?;
        self.poly
            .cast_local_ray_and_get_normal(ray, max_time_of_impact, solid)
    }
}

impl PointQuery for TaperedCylinder {
    fn project_local_point(&self, point: Vector, solid: bool) -> PointProjection {
        self.poly.project_local_point(point, solid)
    }

    fn project_local_point_and_get_feature(&self, point: Vector) -> (PointProjection, FeatureId) {
        self.poly.project_local_point_and_get_feature(point)
    }
}

impl Shape for TaperedCylinder {
    fn compute_local_aabb(&self) -> Aabb {
        self.aabb
    }

    fn compute_aabb(&self, position: &Pose) -> Aabb {
        if position.rotation == Rotation::IDENTITY {
            return Aabb::new(
                self.aabb.mins + position.translation,
                self.aabb.maxs + position.translation,
            );
        }
        let inverse = position.rotation.inverse();
        let axes = [Vector::X, Vector::Y, Vector::Z].map(|axis| inverse * axis);
        let maxs = axes.map(|axis| self.local_support_point(axis).dot(axis));
        let mins = axes.map(|axis| self.local_support_point(-axis).dot(axis));
        Aabb::new(
            Vector::from(mins) + position.translation,
            Vector::from(maxs) + position.translation,
        )
    }

    fn compute_local_bounding_sphere(&self) -> BoundingSphere {
        self.poly.compute_local_bounding_sphere()
    }

    fn clone_dyn(&self) -> Box<dyn Shape> {
        Box::new(self.clone())
    }

    fn scale_dyn(&self, scale: Vector, num_subdivisions: u32) -> Option<Box<dyn Shape>> {
        self.poly.scale_dyn(scale, num_subdivisions)
    }

    fn mass_properties(&self, density: Real) -> MassProperties {
        self.poly.mass_properties(density)
    }

    fn is_convex(&self) -> bool {
        true
    }

    fn shape_type(&self) -> ShapeType {
        ShapeType::Custom
    }

    fn as_typed_shape(&self) -> TypedShape<'_> {
        TypedShape::Custom(self)
    }

    fn ccd_thickness(&self) -> Real {
        self.poly.ccd_thickness()
    }

    fn ccd_angular_thickness(&self) -> Real {
        self.poly.ccd_angular_thickness()
    }

    fn as_support_map(&self) -> Option<&dyn SupportMap> {
        Some(self)
    }

    fn as_polygonal_feature_map(
        &self,
    ) -> Option<(&dyn PolygonalFeatureMap, Real)> {
        Some((self, 0.0))
    }

    fn feature_normal_at_point(
        &self,
        subshape: u32,
        feature: FeatureId,
        point: Vector,
    ) -> Option<Vector> {
        self.poly.feature_normal_at_point(subshape, feature, point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_shape_dispatches_contacts_and_casts_like_its_polygon() {
        use rapier3d::parry::query::{DefaultQueryDispatcher, QueryDispatcher, ShapeCastOptions};
        use rapier3d::parry::shape::SharedShape;
        use rapier3d::parry::utils::Array2;

        let corners = [
            Vector::new(-2.0, 0.0, -2.0),
            Vector::new(-2.0, 0.0, 2.0),
            Vector::new(2.0, 0.0, 2.0),
            Vector::new(2.0, 0.0, -2.0),
        ];
        let cube: Vec<_> = [-0.5, 0.5]
            .into_iter()
            .flat_map(|y| corners.map(|v| Vector::new(v.x, y, v.z)))
            .collect();
        let cases = [
            (
                "trimesh",
                SharedShape::trimesh(corners.to_vec(), vec![[0, 1, 2], [0, 2, 3]]).unwrap(),
                0.0,
            ),
            ("cuboid", SharedShape::cuboid(2.0, 0.5, 2.0), 0.5),
            ("convex hull", SharedShape::convex_hull(&cube).unwrap(), 0.5),
            ("capsule", SharedShape::capsule_y(0.25, 0.25), 0.5),
            (
                "heightfield",
                SharedShape::heightfield(Array2::repeat(3, 3, 0.0), Vector::splat(4.0)),
                0.0,
            ),
        ];
        let dispatcher = DefaultQueryDispatcher;
        for rings in [12, 48] {
            let shape = TaperedCylinder::new(15.0, 2.0, 48.0, 18.98, 0.01, rings).unwrap();
            assert_eq!(shape.shape_type(), ShapeType::Custom);
            assert!(matches!(shape.as_typed_shape(), TypedShape::Custom(_)));
            for (name, surface, top) in &cases {
                let other = surface.as_ref();
                for (first, second) in
                    [(other, &shape as &dyn Shape), (&shape as &dyn Shape, other)]
                {
                    let slab_first = first.shape_type() != ShapeType::Custom;
                    let sign = if slab_first { 1.0 } else { -1.0 };
                    let old_first = if slab_first { first } else { &shape.poly };
                    let old_second = if slab_first { &shape.poly } else { second };
                    let relative =
                        |rise: f32| Pose::from_translation(Vector::Y * (sign * (*top + rise)));
                    let contact = |a, b| {
                        dispatcher
                            .contact(&relative(0.21), a, b, 0.15)
                            .unwrap()
                            .unwrap()
                    };
                    let (actual, expected) =
                        (contact(first, second), contact(old_first, old_second));
                    assert!(
                        (actual.dist - expected.dist).abs() < 1e-4,
                        "{name}, {rings}: {actual:?} vs {expected:?}"
                    );
                    assert!(
                        actual.normal1.dot(expected.normal1) > 0.99,
                        "{name}, {rings}: {actual:?} vs {expected:?}"
                    );

                    let cast = |a, b| {
                        dispatcher
                            .cast_shapes(
                                &relative(0.8),
                                -Vector::Y * sign,
                                a,
                                b,
                                ShapeCastOptions::with_max_time_of_impact(1.0),
                            )
                            .unwrap()
                            .unwrap()
                    };
                    let (actual, expected) = (cast(first, second), cast(old_first, old_second));
                    assert!(
                        (actual.time_of_impact - expected.time_of_impact).abs() < 1e-4,
                        "{name}, {rings}: {actual:?} vs {expected:?}"
                    );
                    assert!(
                        actual.normal1.dot(expected.normal1) > 0.99,
                        "{name}, {rings}: {actual:?} vs {expected:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn dispatched_features_match_polygon_faces_and_support_vertices() {
        let mut seed = 4_u32;
        let mut sample = || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) as f32 / 8_388_608.0 - 1.0
        };
        for rings in [12, 48] {
            for tip in [0.0, 2.0] {
                let shape = TaperedCylinder::new(15.0, tip, 48.0, (15.0 - tip) * 1.46, 0.01, rings).unwrap();
                let (map, border) = shape.as_polygonal_feature_map().unwrap();
                assert_eq!(border, 0.0);
                assert!(map.is_convex_polyhedron());
                let directions = [Vector::Z, -Vector::Z, Vector::X, Vector::new(0.3, 0.2, 1.0), Vector::new(-0.3, 0.2, -1.0), Vector::new(0.0, f32::EPSILON, -1.0)]
                    .into_iter()
                    .chain(shape.poly.faces().iter().map(|f| f.normal))
                    .chain((0..2048).map(|_| Vector::new(sample(), sample(), sample())));
                for dir in directions {
                    let actual = map.local_support_point(dir);
                    let expected = shape.poly.local_support_point(dir);
                    assert_eq!(actual, expected, "support point for {dir:?}");
                    let mut actual = PolygonalFeature::default();
                    let mut expected = PolygonalFeature::default();
                    map.local_support_feature(dir, &mut actual);
                    shape.poly.local_support_feature(dir, &mut expected);
                    let n = expected.num_vertices;
                    assert_eq!(actual.num_vertices, n, "direction {dir:?}");
                    assert_eq!(actual.fid, expected.fid, "direction {dir:?}");
                    let face_normal = |feature: &PolygonalFeature| shape.poly.faces()[feature.fid.unpack().unwrap_face() as usize].normal;
                    assert_eq!(face_normal(&actual), face_normal(&expected));
                    assert_eq!(actual.vertices[..n], expected.vertices[..n]);
                    assert_eq!(actual.vids[..n], expected.vids[..n]);
                    assert_eq!(actual.eids[..n], expected.eids[..n]);
                }
            }
        }
    }

    #[test]
    fn bounds_reject_ray_misses_without_changing_hits() {
        let shape = TaperedCylinder::new(15.0, 2.0, 48.0, 18.98, 0.01, 48).unwrap();
        for ray in [
            Ray::new(Vector::Z * 2.0, -Vector::Z),
            Ray::new(Vector::ZERO, Vector::X),
            Ray::new(Vector::new(1.0, 0.0, 2.0), -Vector::Z),
            Ray::new(Vector::Z * 2.0, Vector::Z),
        ] {
            for solid in [true, false] {
                for limit in [0.01, 1.0, 4.0] {
                    let hit = |shape: &dyn RayCast| shape.cast_local_ray_and_get_normal(&ray, limit, solid)
                        .map(|hit| (hit.time_of_impact, hit.normal, hit.feature));
                    assert_eq!(hit(&shape), hit(&shape.poly));
                }
            }
        }
    }

    #[test]
    fn support_planes_and_bounds_match_both_character_polygons() {
        for rings in [48, 12] {
            for tip in [0.0, 2.0] {
                let shape = TaperedCylinder::new(15.0, tip, 48.0, (15.0 - tip) * 1.46, 0.01, rings)
                    .unwrap();
                for z in [
                    -3.0,
                    -1.46_f32.recip(),
                    -0.2,
                    0.0,
                    0.2,
                    1.46_f32.recip(),
                    3.0,
                ] {
                    for i in 0..192 {
                        let a = i as f32 * std::f32::consts::TAU / 192.0;
                        let dir = Vector::new(a.cos(), a.sin(), z).normalize();
                        let expected = shape.poly.local_support_point(dir).dot(dir);
                        assert!(
                            (shape.local_support_point(dir).dot(dir) - expected).abs() < 1e-6,
                            "{rings} rings, direction {dir:?}"
                        );
                    }
                }
                for dir in [
                    Vector::new(1.0, 0.0, -0.5),
                    Vector::new(1.0, 1.0, 0.4),
                    Vector::new(-2.0, 1.0, -1.0),
                ] {
                    assert_eq!(
                        shape.local_support_point(dir),
                        shape.poly.local_support_point(dir),
                        "{rings} rings, direction {dir:?}"
                    );
                }
                for dir in [Vector::Z, -Vector::Z] {
                    assert_eq!(
                        shape.local_support_point(dir).dot(dir),
                        shape.poly.local_support_point(dir).dot(dir)
                    );
                }
                for rotation in [
                    Rotation::IDENTITY,
                    Rotation::from_rotation_x(0.4) * Rotation::from_rotation_z(0.37),
                ] {
                    let pose = Pose::from_parts(Vector::new(1.0, -2.0, 3.0), rotation);
                    let actual = shape.compute_aabb(&pose);
                    let expected = shape.poly.compute_aabb(&pose);
                    assert!(
                        actual.mins.abs_diff_eq(expected.mins, 1e-6),
                        "{actual:?} vs {expected:?}"
                    );
                    assert!(
                        actual.maxs.abs_diff_eq(expected.maxs, 1e-6),
                        "{actual:?} vs {expected:?}"
                    );
                }
            }
        }
    }
}
