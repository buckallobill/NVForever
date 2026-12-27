//! Diagnostic (#4698): where the fitted window-beam prisms sit against the ray cards they
//! replace. For each ray shape of each model named, in the shape's own space: its vertices
//! (bounds, and per vertex-alpha class), the whole-shape beam and each shaft (every field, the
//! 8 corners of the prism the renderer draws), and how the vertices lie in each prism and in
//! the union of the shafts, and how far the prisms reach past the vertices.
//!
//! cargo run --release -p nvf-assets --example ray_fit_probe -- <Data dir> <model path>...
//!
//! Prints geometry numbers only: a private dump, never committed.

use bevy::math::{Affine3A, Vec3};
use nvf_assets::data::GameData;
use nvf_assets::room_rays::{ray_shapes_with_geometry, RayBeam};
use std::collections::BTreeMap;
use std::path::Path;

/// engine/nvforever/src/room_beam.rs `MIN_ASPECT` (copied: the example cannot reach that crate).
const MIN_ASPECT: f32 = 0.35;
/// Slack for "inside", in model units.
const EPS: f32 = 0.01;

/// The prism the renderer draws, in the space `world` maps into.
struct Prism {
    a: Vec3,
    u: Vec3,
    v: Vec3,
    axis: Vec3,
    half: [f32; 2],
    length: f32,
    lean: [f32; 2],
}

/// room_beam.rs `section`, replicated.
fn section(h: [f32; 2], min_aspect: f32) -> [f32; 2] {
    let floor = min_aspect.clamp(0.0, 1.0) * h[0].max(h[1]);
    [h[0].max(floor), h[1].max(floor)]
}

/// room_beam.rs `gpu_beam`, replicated line by line without the colour, the start fade and the
/// packing into `GpuBeam` (`a.w` = length, `u.w`/`v.w` = the half widths, `lean.xy` = lean, all
/// as here); the lean across `v` changes sign with it under a mirroring transform, as there.
fn gpu_beam(b: &RayBeam, world: &Affine3A, min_aspect: f32) -> Option<Prism> {
    let along = world.transform_vector3(b.axis);
    let k = along.length();
    if !(k.is_finite() && k > 1e-6) {
        return None;
    }
    let axis = along / k;
    let u = world.transform_vector3(b.u).normalize_or_zero();
    let v = axis.cross(u).normalize_or_zero();
    if u == Vec3::ZERO || v == Vec3::ZERO {
        return None;
    }
    let v_sign = if world.transform_vector3(b.v).dot(v) < 0.0 { -1.0 } else { 1.0 };
    let mean = [0, 1].map(|i| 0.5 * (b.half_a[i] + b.half_b[i]) * k);
    let half = section(mean, min_aspect);
    if half[0] <= 1e-3 || half[1] <= 1e-3 {
        return None;
    }
    Some(Prism { a: world.transform_point3(b.a), u, v, axis, half, length: b.length * k, lean: [b.lean[0], v_sign * b.lean[1]] })
}

impl Prism {
    /// room_beam.rs `gpu_corners` and room_beam.wesl `beam_vertex`, replicated: the bright
    /// end's ring, then the far end's.
    fn corners(&self) -> [Vec3; 8] {
        let ring = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        std::array::from_fn(|i| {
            let (x, y) = (ring[i % 4].0 * self.half[0], ring[i % 4].1 * self.half[1]);
            let z = if i < 4 { 0.0 } else { self.length } + self.lean[0] * x + self.lean[1] * y;
            self.a + self.u * x + self.v * y + self.axis * z
        })
    }

    /// A point in the prism's frame as room_beam.wesl `beam_ray` and `beam_clip` read it:
    /// (s, x, y) with s the distance from the bright end's leaning plane as a share of the
    /// length, x and y as shares of the half widths; and how far outside it is in model units
    /// (0 inside).
    fn frame(&self, p: Vec3) -> ([f32; 3], f32) {
        let rel = p - self.a;
        let (x, y, z) = (rel.dot(self.u), rel.dot(self.v), rel.dot(self.axis));
        let s = z - self.lean[0] * x - self.lean[1] * y;
        let out = (x.abs() - self.half[0]).max(y.abs() - self.half[1]).max(-s).max(s - self.length).max(0.0);
        ([s / self.length, x / self.half[0], y / self.half[1]], out)
    }
}

fn bounds(points: impl IntoIterator<Item = Vec3>) -> Option<(Vec3, Vec3)> {
    points.into_iter().fold(None, |b, p| Some(b.map_or((p, p), |(l, h): (Vec3, Vec3)| (l.min(p), h.max(p)))))
}

fn v3(p: Vec3) -> String {
    format!("({:9.3}, {:9.3}, {:9.3})", p.x, p.y, p.z)
}

fn print_beam(label: &str, b: &RayBeam) {
    println!("    {label}:");
    println!("      a {}  axis {}  length {:.3}  share {:.3}", v3(b.a), v3(b.axis), b.length, b.share);
    println!("      u {}  v {}", v3(b.u), v3(b.v));
    println!("      half_a [{:.3}, {:.3}]  half_b [{:.3}, {:.3}]  lean [{:.4}, {:.4}]  width {:.3}  long {}",
        b.half_a[0], b.half_a[1], b.half_b[0], b.half_b[1], b.lean[0], b.lean[1], b.width(), b.is_long());
}

/// The containment of `verts` in `prisms` (each alone, then the union).
fn containment(label: &str, prisms: &[Prism], verts: &[Vec3]) {
    for (i, p) in prisms.iter().enumerate() {
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        let (mut inside, mut worst) = (0usize, 0.0f32);
        for &q in verts {
            let (f, out) = p.frame(q);
            for k in 0..3 {
                lo[k] = lo[k].min(f[k]);
                hi[k] = hi[k].max(f[k]);
            }
            inside += usize::from(out <= EPS);
            worst = worst.max(out);
        }
        println!("      {label} prism {i}: vertices s [{:.3}, {:.3}]  x [{:.3}, {:.3}]  y [{:.3}, {:.3}]  inside {}/{} ({:.1}%)  largest overshoot {:.3}",
            lo[0], hi[0], lo[1], hi[1], lo[2], hi[2], inside, verts.len(), 100.0 * inside as f32 / verts.len().max(1) as f32, worst);
    }
    if prisms.len() > 1 {
        let (mut inside, mut worst) = (0usize, 0.0f32);
        for &q in verts {
            let out = prisms.iter().map(|p| p.frame(q).1).fold(f32::MAX, f32::min);
            inside += usize::from(out <= EPS);
            worst = worst.max(out);
        }
        println!("      {label} union: inside {}/{} ({:.1}%)  largest overshoot {:.3}", inside, verts.len(), 100.0 * inside as f32 / verts.len().max(1) as f32, worst);
    }
    // The reverse: the prisms' corners against the vertices' bounds, per model axis.
    let (Some((cl, ch)), Some((vl, vh))) = (bounds(prisms.iter().flat_map(|p| p.corners())), bounds(verts.iter().copied())) else { return };
    println!("      {label} corners bounds {} .. {}", v3(cl), v3(ch));
    println!("      {label} reach past the vertices: below min {}  above max {}", v3(vl - cl), v3(ch - vh));
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 3 {
        eprintln!("usage: ray_fit_probe <Data dir> <model path>...");
        std::process::exit(2);
    }
    let schema = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/nif");
    let data = GameData::open(a[1].as_ref(), &schema).expect("game data");
    for path in &a[2..] {
        let shapes = ray_shapes_with_geometry(&data, path);
        println!("{path}: {} ray shapes", shapes.len());
        for (shape, g) in &shapes {
            let m = g.to_model.matrix3;
            println!("  block {} {:?}: {} vertices, {} triangles", shape.block, shape.name, g.verts.len(), g.tris.len());
            println!("    to model: translation {}  det {:.4}  columns {} {} {}",
                v3(g.to_model.translation.into()), m.determinant(), v3(m.x_axis.into()), v3(m.y_axis.into()), v3(m.z_axis.into()));
            if let Some((l, h)) = bounds(g.verts.iter().copied()) {
                println!("    vertex bounds {} .. {}", v3(l), v3(h));
            }
            // The vertices by alpha class (rounded to 0.01).
            let whole_prism = shape.beam.as_ref().ok().and_then(|b| gpu_beam(b, &Affine3A::IDENTITY, MIN_ASPECT));
            match &g.alphas {
                None => println!("    no vertex alpha in the material"),
                Some(alphas) => {
                    let mut classes: BTreeMap<i32, Vec<Vec3>> = BTreeMap::new();
                    for (p, al) in g.verts.iter().zip(alphas) {
                        classes.entry((al * 100.0).round() as i32).or_default().push(*p);
                    }
                    for (k, pts) in &classes {
                        let (l, h) = bounds(pts.iter().copied()).unwrap();
                        let c = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
                        print!("    alpha {:.2}: {:5} vertices  bounds {} .. {}  centroid {}", *k as f32 / 100.0, pts.len(), v3(l), v3(h), v3(c));
                        if let Some(p) = &whole_prism {
                            let fr: Vec<[f32; 3]> = pts.iter().map(|q| p.frame(*q).0).collect();
                            let r = |k: usize| fr.iter().fold((f32::MAX, f32::MIN), |(l, h), f| (l.min(f[k]), h.max(f[k])));
                            let cf = p.frame(c).0;
                            print!("  in the whole prism: s [{:.3}, {:.3}] x [{:.3}, {:.3}] y [{:.3}, {:.3}]; centroid s {:.3} x {:.3} y {:.3}",
                                r(0).0, r(0).1, r(1).0, r(1).1, r(2).0, r(2).1, cf[0], cf[1], cf[2]);
                        }
                        println!();
                    }
                }
            }
            let whole = match &shape.beam {
                Ok(b) => b,
                Err(why) => {
                    println!("    no beam: {why}");
                    continue;
                }
            };
            print_beam("whole beam", whole);
            for (i, s) in shape.shafts.iter().enumerate() {
                print_beam(&format!("shaft {i}"), s);
            }
            for (label, aspect) in [("drawn (MIN_ASPECT)", MIN_ASPECT), ("fitted (no MIN_ASPECT)", 0.0)] {
                println!("    {label}, identity world transform:");
                let whole_p: Vec<Prism> = gpu_beam(whole, &Affine3A::IDENTITY, aspect).into_iter().collect();
                let shafts_p: Vec<Prism> = shape.shafts.iter().filter_map(|s| gpu_beam(s, &Affine3A::IDENTITY, aspect)).collect();
                for (name, ps) in [("whole", &whole_p), ("shafts", &shafts_p)] {
                    for (i, p) in ps.iter().enumerate() {
                        let c = p.corners();
                        println!("      {name} prism {i}: half [{:.3}, {:.3}] length {:.3}; bright end {} {} {} {}; far end {} {} {} {}",
                            p.half[0], p.half[1], p.length, v3(c[0]), v3(c[1]), v3(c[2]), v3(c[3]), v3(c[4]), v3(c[5]), v3(c[6]), v3(c[7]));
                    }
                }
                containment("whole", &whole_p, &g.verts);
                if !shafts_p.is_empty() {
                    containment("shafts", &shafts_p, &g.verts);
                }
            }
        }
    }
}
