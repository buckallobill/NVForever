//! Body dents on code-mod vehicles: made by hard impacts, kept (and saved) until a
//! mechanic repairs them (`vehicles.repair-vehicle`).
//!
//! Pure math only: turning a physics impact into a dent, merging dents, and pushing mesh
//! vertices in. The live record sits on the Phase 2D vehicle (`codemod_p2d`); the renderer
//! (`nvforever::vehicle_dents`) deforms per-vehicle copies of the body meshes.

use bevy::math::{Mat4, Quat, Vec3};

/// Game units per metre.
pub const UNITS_PER_M: f32 = 70.0;
/// Most dents one vehicle keeps.
pub const MAX_DENTS: usize = 24;
/// Speed change (km/h) a single impact must exceed before it dents the body. A 5 km/h
/// parking bump stays clean; a resting chassis (gravity alone is ~0.6 km/h per step at
/// 60 Hz) can never reach it.
pub const DENT_MIN_DV_KMH: f32 = 8.0;
/// Speed change (km/h) at which a dent reaches its widest radius.
pub const DENT_FULL_DV_KMH: f32 = 40.0;
/// Dent depth (game units) per km/h of speed change above [`DENT_MIN_DV_KMH`]:
/// a 25 km/h wall hit leaves ~3.4 units (~5 cm).
pub const DENT_DEPTH_PER_KMH: f32 = 0.2;
/// Deepest dent: 9 cm.
pub const DENT_MAX_DEPTH: f32 = 0.09 * UNITS_PER_M;
/// Smallest and widest dent radius: 25 cm and 60 cm.
pub const DENT_MIN_RADIUS: f32 = 0.25 * UNITS_PER_M;
pub const DENT_MAX_RADIUS: f32 = 0.6 * UNITS_PER_M;
/// A new dent whose centre lies within this fraction of an old dent's radius deepens the
/// old one instead of adding another.
pub const DENT_MERGE_FRACTION: f32 = 0.5;
/// Summed depth (in max-depth dents) that counts as fully wrecked for `severity`.
const SEVERITY_FULL_DENTS: f32 = 6.0;

/// One dent, all in vehicle-local game units (`+Y` forward, `+Z` up).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dent {
    /// Contact point on the body.
    pub local_pos: [f32; 3],
    /// Outward surface normal at the contact (unit length). Vertices move along `-normal`.
    pub normal_local: [f32; 3],
    pub radius: f32,
    pub depth: f32,
}

impl Dent {
    /// Finite, unit-ish normal, positive radius and depth within the caps.
    pub fn sanitized(self) -> Option<Dent> {
        let n = Vec3::from_array(self.normal_local);
        if !self.local_pos.iter().all(|x| x.is_finite())
            || !n.is_finite()
            || n.length_squared() < 1e-6
            || !self.radius.is_finite()
            || !self.depth.is_finite()
            || self.radius <= 0.0
            || self.depth <= 0.0
        {
            return None;
        }
        Some(Dent {
            local_pos: self.local_pos,
            normal_local: n.normalize().to_array(),
            radius: self.radius.clamp(DENT_MIN_RADIUS, DENT_MAX_RADIUS),
            depth: self.depth.min(DENT_MAX_DEPTH),
        })
    }
}

/// All damage a vehicle carries. `revision` bumps on every change so the renderer
/// rebuilds only when something changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VehicleDamage {
    pub dents: Vec<Dent>,
    pub revision: u32,
}

impl VehicleDamage {
    pub fn from_dents(dents: impl IntoIterator<Item = Dent>) -> Self {
        let mut out = VehicleDamage::default();
        for d in dents.into_iter().filter_map(Dent::sanitized) {
            if out.dents.len() >= MAX_DENTS {
                break;
            }
            out.dents.push(d);
        }
        if !out.dents.is_empty() {
            out.revision = 1;
        }
        out
    }

    /// Add a dent: deepen an old one whose centre is within half its radius, else append;
    /// when full, the new dent replaces the shallowest one if it is deeper. Returns whether
    /// anything changed.
    pub fn add_dent(&mut self, dent: Dent) -> bool {
        let Some(dent) = dent.sanitized() else {
            return false;
        };
        let p = Vec3::from_array(dent.local_pos);
        if let Some(old) = self.dents.iter_mut().find(|old| {
            Vec3::from_array(old.local_pos).distance(p) < DENT_MERGE_FRACTION * old.radius
        }) {
            let depth = (old.depth + dent.depth).min(DENT_MAX_DEPTH);
            let radius = old.radius.max(dent.radius);
            if depth == old.depth && radius == old.radius {
                return false;
            }
            old.depth = depth;
            old.radius = radius;
        } else if self.dents.len() < MAX_DENTS {
            self.dents.push(dent);
        } else {
            let Some((idx, shallowest)) = self
                .dents
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.depth.total_cmp(&b.1.depth))
            else {
                return false;
            };
            if shallowest.depth >= dent.depth {
                return false;
            }
            self.dents[idx] = dent;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Mechanic repair: drop every dent.
    pub fn clear(&mut self) -> bool {
        if self.dents.is_empty() {
            return false;
        }
        self.dents.clear();
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// 0 (factory) ..= 1 (wrecked): summed depth over six max-depth dents.
    pub fn severity(&self) -> f32 {
        let sum: f32 = self.dents.iter().map(|d| d.depth).sum();
        (sum / (SEVERITY_FULL_DENTS * DENT_MAX_DEPTH)).clamp(0.0, 1.0)
    }
}

/// Dent `(radius, depth)` for an impact that changed the vehicle's speed by `dv_kmh`;
/// `None` below the threshold.
pub fn dent_size(dv_kmh: f32) -> Option<(f32, f32)> {
    if !dv_kmh.is_finite() || dv_kmh <= DENT_MIN_DV_KMH {
        return None;
    }
    let over = dv_kmh - DENT_MIN_DV_KMH;
    let depth = (DENT_DEPTH_PER_KMH * over).clamp(0.0, DENT_MAX_DEPTH);
    let t = (over / (DENT_FULL_DV_KMH - DENT_MIN_DV_KMH)).clamp(0.0, 1.0);
    let radius = DENT_MIN_RADIUS + (DENT_MAX_RADIUS - DENT_MIN_RADIUS) * t;
    Some((radius, depth))
}

/// Speed change (km/h) an impulse (N·s) gives a body of `mass_kg`.
pub fn impact_dv_kmh(impulse_ns: f32, mass_kg: f32) -> f32 {
    if !impulse_ns.is_finite() || !mass_kg.is_finite() || mass_kg <= 1.0 {
        return 0.0;
    }
    impulse_ns.abs() / mass_kg * 3.6
}

fn quat_of(rot: [f32; 4]) -> Quat {
    let q = Quat::from_xyzw(rot[0], rot[1], rot[2], rot[3]);
    if q.is_finite() && q.length_squared() > 1e-8 {
        q.normalize()
    } else {
        Quat::IDENTITY
    }
}

/// Turn a physics impact (world point and outward normal in game units, total impulse in
/// N·s) on a vehicle at `veh_pos`/`veh_rot` into a vehicle-local dent, or `None` when the
/// hit is too soft.
pub fn dent_from_impact(
    total_impulse_ns: f32,
    mass_kg: f32,
    point_world: [f32; 3],
    normal_world: [f32; 3],
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
) -> Option<Dent> {
    let (radius, depth) = dent_size(impact_dv_kmh(total_impulse_ns, mass_kg))?;
    let inv = quat_of(veh_rot).conjugate();
    let local = inv * (Vec3::from_array(point_world) - Vec3::from_array(veh_pos));
    let n = inv * Vec3::from_array(normal_world);
    Dent {
        local_pos: local.to_array(),
        normal_local: n.to_array(),
        radius,
        depth,
    }
    .sanitized()
}

/// Push mesh vertices in for every dent. `to_mesh_local` maps vehicle-local game units into
/// the mesh's own space (any uniform scale is applied to radius and depth too).
///
/// A vertex within `radius` of a dent centre moves along `-normal` by
/// `depth * (1 - (d/radius)^2)^2`. Vertices more than a quarter radius behind the contact
/// plane fade out and stop moving at half a radius, so inner panels and the far side of a
/// thin part are never pulled through.
pub fn apply_dents(positions: &mut [[f32; 3]], dents: &[Dent], to_mesh_local: Mat4) {
    for dent in dents {
        let n_raw = to_mesh_local.transform_vector3(Vec3::from_array(dent.normal_local));
        let scale = n_raw.length();
        if !scale.is_finite() || scale < 1e-8 {
            continue;
        }
        let n = n_raw / scale;
        let c = to_mesh_local.transform_point3(Vec3::from_array(dent.local_pos));
        let r = dent.radius * scale;
        let depth = dent.depth * scale;
        if r <= 0.0 || depth <= 0.0 || !r.is_finite() || !depth.is_finite() || !c.is_finite() {
            continue;
        }
        let r2 = r * r;
        let behind_start = -0.25 * r;
        let behind_span = 0.25 * r;
        for p in positions.iter_mut() {
            let v = Vec3::from_array(*p);
            let rel = v - c;
            let d2 = rel.length_squared();
            if d2 >= r2 {
                continue;
            }
            let h = rel.dot(n);
            let behind = if h >= behind_start {
                1.0
            } else {
                (1.0 + (h - behind_start) / behind_span).clamp(0.0, 1.0)
            };
            if behind <= 0.0 {
                continue;
            }
            let q = 1.0 - d2 / r2;
            let push = depth * q * q * behind;
            *p = (v - n * push).to_array();
        }
    }
}

/// Recompute area-weighted normals for the vertices flagged in `dirty` (and only those),
/// from every triangle that touches them. `indices` is a triangle list.
pub fn recompute_normals(
    positions: &[[f32; 3]],
    indices: &[u32],
    normals: &mut [[f32; 3]],
    dirty: &[bool],
) {
    let n = positions.len().min(normals.len()).min(dirty.len());
    let mut acc = vec![Vec3::ZERO; n];
    for tri in indices.as_chunks::<3>().0 {
        let (a, b, c) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if a >= n || b >= n || c >= n {
            continue;
        }
        if !(dirty[a] || dirty[b] || dirty[c]) {
            continue;
        }
        let pa = Vec3::from_array(positions[a]);
        let face = (Vec3::from_array(positions[b]) - pa).cross(Vec3::from_array(positions[c]) - pa);
        for i in [a, b, c] {
            if dirty[i] {
                acc[i] += face;
            }
        }
    }
    for (i, sum) in acc.into_iter().enumerate() {
        if dirty[i] {
            if let Some(nn) = sum.try_normalize() {
                normals[i] = nn.to_array();
            }
        }
    }
}

/// Vertices whose normals change when `moved` vertices moved: every vertex of a triangle
/// that has a moved corner.
pub fn normals_dirty_mask(indices: &[u32], moved: &[bool]) -> Vec<bool> {
    let mut dirty = moved.to_vec();
    for tri in indices.as_chunks::<3>().0 {
        let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if idx.iter().any(|&i| moved.get(i).copied().unwrap_or(false)) {
            for i in idx {
                if let Some(slot) = dirty.get_mut(i) {
                    *slot = true;
                }
            }
        }
    }
    dirty
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dent_at(pos: [f32; 3], normal: [f32; 3], radius: f32, depth: f32) -> Dent {
        Dent {
            local_pos: pos,
            normal_local: normal,
            radius,
            depth,
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn soft_bump_leaves_no_dent_and_wall_hit_leaves_a_clear_one() {
        // 1500 kg car stopping dead: impulse = m * dv.
        let mass = 1500.0;
        let bump = mass * (5.0 / 3.6);
        let wall = mass * (25.0 / 3.6);
        let p = [0.0, 100.0, 20.0];
        let n = [0.0, 1.0, 0.0];
        let id = [0.0, 0.0, 0.0, 1.0];
        assert!(dent_from_impact(bump, mass, p, n, [0.0; 3], id).is_none());
        let d = dent_from_impact(wall, mass, p, n, [0.0; 3], id).expect("25 km/h dents");
        assert!(d.depth > 3.0 && d.depth < DENT_MAX_DEPTH, "depth {}", d.depth);
        assert!(d.radius > DENT_MIN_RADIUS && d.radius < DENT_MAX_RADIUS);
        // Same km/h on a bike (mass-normalised) gives the same dent.
        let bike = dent_from_impact(360.0 * (25.0 / 3.6), 360.0, p, n, [0.0; 3], id).unwrap();
        assert!(close(bike.depth, d.depth));
    }

    #[test]
    fn dent_size_caps_depth_and_radius() {
        assert!(dent_size(DENT_MIN_DV_KMH).is_none());
        assert!(dent_size(f32::NAN).is_none());
        let (r, dpt) = dent_size(500.0).unwrap();
        assert!(close(r, DENT_MAX_RADIUS));
        assert!(close(dpt, DENT_MAX_DEPTH));
        let (r_small, _) = dent_size(DENT_MIN_DV_KMH + 0.01).unwrap();
        assert!((DENT_MIN_RADIUS..DENT_MIN_RADIUS + 0.1).contains(&r_small));
    }

    #[test]
    fn impact_is_stored_in_vehicle_local_space() {
        // Vehicle at (1000, 0, 0) yawed 90 deg left: its +Y forward faces world -X.
        let rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let veh_pos = [1000.0, 0.0, 0.0];
        let point = [1000.0 - 120.0, 0.0, 30.0]; // 120 units ahead of the car
        let normal = [-1.0, 0.0, 0.0]; // pointing out of the nose
        let d = dent_from_impact(1500.0 * 10.0, 1500.0, point, normal, veh_pos, rot.to_array())
            .unwrap();
        assert!(close(d.local_pos[0], 0.0) && close(d.local_pos[1], 120.0) && close(d.local_pos[2], 30.0), "{:?}", d.local_pos);
        assert!(close(d.normal_local[1], 1.0), "{:?}", d.normal_local);
    }

    #[test]
    fn nearby_dent_deepens_instead_of_adding_and_caps() {
        let mut dmg = VehicleDamage::default();
        assert!(dmg.add_dent(dent_at([0.0, 100.0, 20.0], [0.0, 1.0, 0.0], 20.0, 3.0)));
        assert!(dmg.add_dent(dent_at([4.0, 100.0, 20.0], [0.0, 1.0, 0.0], 30.0, 3.0)));
        assert_eq!(dmg.dents.len(), 1);
        assert!(close(dmg.dents[0].depth, DENT_MAX_DEPTH.min(6.0)));
        assert!(close(dmg.dents[0].radius, 30.0));
        for _ in 0..10 {
            dmg.add_dent(dent_at([0.0, 100.0, 20.0], [0.0, 1.0, 0.0], 20.0, 3.0));
        }
        assert!(close(dmg.dents[0].depth, DENT_MAX_DEPTH));
        // A far one adds.
        assert!(dmg.add_dent(dent_at([0.0, -100.0, 20.0], [0.0, -1.0, 0.0], 20.0, 1.0)));
        assert_eq!(dmg.dents.len(), 2);
    }

    #[test]
    fn dent_count_is_capped_and_deeper_dents_replace_the_shallowest() {
        let mut dmg = VehicleDamage::default();
        for i in 0..(MAX_DENTS + 5) {
            dmg.add_dent(dent_at([i as f32 * 100.0, 0.0, 0.0], [1.0, 0.0, 0.0], 20.0, 1.0 + i as f32 * 0.1));
        }
        assert_eq!(dmg.dents.len(), MAX_DENTS);
        let rev = dmg.revision;
        // Shallower than every kept dent: ignored.
        assert!(!dmg.add_dent(dent_at([1.0e5, 0.0, 0.0], [1.0, 0.0, 0.0], 20.0, 0.5)));
        assert_eq!(dmg.revision, rev);
        assert!(dmg.add_dent(dent_at([2.0e5, 0.0, 0.0], [1.0, 0.0, 0.0], 20.0, 6.0)));
        assert_eq!(dmg.dents.len(), MAX_DENTS);
        assert!(dmg.dents.iter().any(|d| close(d.depth, 6.0)));
    }

    #[test]
    fn repair_clears_and_severity_tracks_depth() {
        let mut dmg = VehicleDamage::default();
        assert_eq!(dmg.severity(), 0.0);
        assert!(!dmg.clear());
        dmg.add_dent(dent_at([0.0; 3], [0.0, 0.0, 1.0], 20.0, DENT_MAX_DEPTH));
        assert!(dmg.severity() > 0.1 && dmg.severity() < 0.2);
        for i in 1..12 {
            dmg.add_dent(dent_at([i as f32 * 100.0, 0.0, 0.0], [0.0, 0.0, 1.0], 20.0, DENT_MAX_DEPTH));
        }
        assert_eq!(dmg.severity(), 1.0);
        let rev = dmg.revision;
        assert!(dmg.clear());
        assert!(dmg.dents.is_empty());
        assert_ne!(dmg.revision, rev);
    }

    #[test]
    fn invalid_dents_are_rejected() {
        let mut dmg = VehicleDamage::default();
        assert!(!dmg.add_dent(dent_at([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], 20.0, 1.0)));
        assert!(!dmg.add_dent(dent_at([0.0; 3], [0.0, 0.0, 0.0], 20.0, 1.0)));
        assert!(!dmg.add_dent(dent_at([0.0; 3], [1.0, 0.0, 0.0], 20.0, -1.0)));
        assert!(dmg.dents.is_empty());
        assert_eq!(dmg.revision, 0);
    }

    #[test]
    fn apply_dents_moves_centre_by_depth_and_leaves_rim_and_far_side() {
        let dent = dent_at([0.0, 100.0, 20.0], [0.0, 1.0, 0.0], 30.0, 4.0);
        let mut pos = [
            [0.0, 100.0, 20.0],  // centre
            [30.0, 100.0, 20.0], // exactly at radius
            [15.0, 100.0, 20.0], // half radius
            [0.0, 80.0, 20.0],   // 20 units behind the contact plane (inner panel)
            [0.0, -100.0, 20.0], // far side of the car
        ];
        apply_dents(&mut pos, &[dent], Mat4::IDENTITY);
        assert!(close(pos[0][1], 96.0), "centre {:?}", pos[0]);
        assert!(close(pos[1][1], 100.0), "rim {:?}", pos[1]);
        let q = 1.0 - 0.25f32;
        assert!(close(pos[2][1], 100.0 - 4.0 * q * q), "half {:?}", pos[2]);
        assert!(close(pos[3][1], 80.0), "behind {:?}", pos[3]);
        assert!(close(pos[4][1], -100.0));
        // Only along -normal.
        assert!(close(pos[0][0], 0.0) && close(pos[0][2], 20.0));
    }

    #[test]
    fn apply_dents_honours_mesh_space_scale_and_rotation() {
        // Metre-scale mesh rotated 90 deg about Z: game (x,y,z) -> mesh (-y, x, z) / 70.
        let to_mesh = Mat4::from_scale(Vec3::splat(1.0 / UNITS_PER_M))
            * Mat4::from_quat(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2));
        let dent = dent_at([0.0, 70.0, 0.0], [0.0, 1.0, 0.0], 21.0, 3.5);
        // Dent centre in mesh space: (-1, 0, 0); normal (-1, 0, 0).
        let mut pos = [[-1.0, 0.0, 0.0], [-1.0, 0.3, 0.0]];
        apply_dents(&mut pos, &[dent], to_mesh);
        assert!(close(pos[0][0], -1.0 + 0.05), "{:?}", pos[0]);
        assert!(close(pos[1][0], -1.0), "rim {:?}", pos[1]);
    }

    #[test]
    fn normals_recompute_only_touches_dirty_vertices() {
        // Two triangles in the z=0 plane; lift vertex 2 and recompute.
        let mut pos = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [5.0, 5.0, 0.0], [6.0, 5.0, 0.0], [5.0, 6.0, 0.0]];
        let idx = [0u32, 1, 2, 3, 4, 5];
        let mut normals = [[0.0f32, 0.0, 1.0]; 6];
        pos[2][2] = -1.0;
        let mut moved = [false; 6];
        moved[2] = true;
        let dirty = normals_dirty_mask(&idx, &moved);
        assert_eq!(dirty, vec![true, true, true, false, false, false]);
        recompute_normals(&pos, &idx, &mut normals, &dirty);
        let n0 = Vec3::from_array(normals[0]);
        assert!(close(n0.length(), 1.0));
        assert!(n0.z < 0.99 && n0.z > 0.5, "tilted {n0:?}");
        assert_eq!(normals[3], [0.0, 0.0, 1.0]);
    }

    #[test]
    fn from_dents_sanitizes_and_caps() {
        let many = (0..40).map(|i| dent_at([i as f32 * 100.0, 0.0, 0.0], [2.0, 0.0, 0.0], 1000.0, 1000.0));
        let dmg = VehicleDamage::from_dents(many);
        assert_eq!(dmg.dents.len(), MAX_DENTS);
        assert_eq!(dmg.revision, 1);
        assert!(close(dmg.dents[0].radius, DENT_MAX_RADIUS));
        assert!(close(dmg.dents[0].depth, DENT_MAX_DEPTH));
        assert!(close(dmg.dents[0].normal_local[0], 1.0));
        assert_eq!(VehicleDamage::from_dents([]).revision, 0);
    }
}
