//! #10155: a forward decal is drawn only on the surface behind its square
//! (bevy_pbr decal/forward.wesl). Composed through Bevy's cache and validated with Naga
//! (support/mod.rs), and its numbers checked on made-up geometry: a camera's rays against a
//! few triangles stand in for the depth prepass, and an f32 mirror of the shader (pinned to
//! its lines by `the_mirror_copies_the_wesl_lines`) says where the mark shows. The rule from
//! before ([`before`]) is run on the same rays, to show that the scenes have the fault.

use crate::support;
use glam::{vec2, Mat4, Quat, Vec2, Vec3};
use support::Compiler;

const FACING_FULL: f32 = 0.5;
const FACING_NONE: f32 = 0.25;
/// The game's: a blood splatter's depth, and what a world decal takes before its plane.
const DEPTH: f32 = 24.0;
const FRONT: f32 = 3.0;

fn source() -> String {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../vendor/bevy_pbr/src/decal/forward.wesl");
    std::fs::read_to_string(path).expect("the decal shader")
}

/// The lines of `get_forward_decal_info` that [`cut`] and [`shown`] mirror.
const MIRRORED: &[&str] = &[
    "const FACING_FULL: f32 = 0.5;",
    "const FACING_NONE: f32 = 0.25;",
    "let empty = surface_ndc <= 0.0;",
    "var to_surface = (in.world_position.xyz - view.world_position) * ((surface_depth - frag_depth) / frag_depth);",
    "let uv = in.uv + vec2(dot(to_surface, across) / dot(across, across), dot(to_surface, along) / dot(along, along));",
    "let inside = all(uv >= vec2(0.0)) && all(uv <= vec2(1.0));",
    "let height = dot(to_surface, N);",
    "let inv_fade = select(forward_decal_fade.inv_depth_fade_factor, forward_decal_fade.inv_front_fade_factor, height > 0.0);",
    "var alpha = saturate(1.0 - abs(height) * inv_fade);",
    "let place = across * in.uv.x + along * in.uv.y + to_surface;",
    "let turned = cross(dpdx(place), dpdy(place));",
    "let facing = abs(dot(turned, N)) / max(length(turned), 1e-20);",
    "alpha *= mix(1.0, smoothstep(FACING_NONE, FACING_FULL, facing), forward_decal_fade.facing_limit);",
    "alpha = select(0.0, alpha, inside && !empty);",
];

#[test]
fn the_mirror_copies_the_wesl_lines() {
    let source = source();
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    for line in MIRRORED {
        assert_eq!(lines.iter().filter(|l| *l == line).count(), 1, "#10155: `{line}` changed; change the Rust mirror in this file with it");
    }
}

/// The decal's shader composes and validates, with the display-value and the physical light.
#[test]
fn the_decal_shader_compiles() {
    for mut compiler in [Compiler::new(&[]), Compiler::with_physical_pbr()] {
        compiler.compile("bevy_pbr/render/pbr.wesl", &["FORWARD_DECAL", "DEPTH_PREPASS"]);
    }
}

type Triangle = [Vec3; 3];

/// A box's twelve triangles.
fn cuboid(min: Vec3, max: Vec3) -> Vec<Triangle> {
    let p = |i: usize| Vec3::new([min.x, max.x][i & 1], [min.y, max.y][i >> 1 & 1], [min.z, max.z][i >> 2 & 1]);
    [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]]
        .iter()
        .flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]])
        .collect()
}

/// A round rock of few triangles: an octahedron, each face cut in four and pushed out.
fn rock(radius: f32) -> Vec<Triangle> {
    let mut out = Vec::new();
    for i in 0..8 {
        let s = |bit: usize| if i >> bit & 1 == 0 { 1.0f32 } else { -1.0 };
        let [a, b, c] = [Vec3::X * s(0), Vec3::Y * s(1), Vec3::Z * s(2)];
        let [ab, bc, ca] = [a + b, b + c, c + a].map(Vec3::normalize);
        for t in [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]] {
            out.push(t.map(|p| p * radius));
        }
    }
    out
}

/// How far along `dir` from `from` the triangle is.
fn meets(from: Vec3, dir: Vec3, [a, b, c]: Triangle) -> Option<f32> {
    let (e, f) = (b - a, c - a);
    let p = dir.cross(f);
    let det = e.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let to = from - a;
    let u = to.dot(p) / det;
    let q = to.cross(e);
    let v = dir.dot(q) / det;
    let t = f.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 1e-3).then_some(t)
}

/// A decal's square and the camera that looks at it.
struct Scene {
    drawn: Vec<Triangle>,
    decal: Mat4,
    eye: Vec3,
    at: Vec3,
}

/// The pixels a side of a scene's picture, half a view 0.7 across.
const PIXELS: i32 = 260;

/// What a pixel of the square sees: the fragment's place and UV, the surface behind it if any,
/// and both view depths.
#[derive(Clone, Copy)]
struct Fragment {
    position: Vec3,
    uv: Vec2,
    frag_depth: f32,
    /// The surface's view depth, and its true place and normal.
    surface: Option<(f32, Vec3, Vec3)>,
}

impl Scene {
    fn new(drawn: Vec<Triangle>, point: Vec3, normal: Vec3, spin: f32, side: f32, eye: Vec3) -> Scene {
        let turn = Quat::from_rotation_arc(Vec3::Y, normal) * Quat::from_rotation_y(spin);
        Scene { drawn, decal: Mat4::from_scale_rotation_translation(Vec3::new(side, 1.0, side), turn, point), eye, at: point }
    }

    /// `free`: the square's plane without its edges, for a neighbouring pixel (a GPU runs those
    /// past the triangle too).
    fn fragment(&self, x: i32, y: i32, free: bool) -> Option<Fragment> {
        let ahead = (self.at - self.eye).normalize();
        let right = ahead.cross(Vec3::Y).normalize();
        let up = right.cross(ahead);
        let k = 1.4 / PIXELS as f32;
        let dir = ahead + right * ((x as f32 + 0.5) * k - 0.7) + up * (0.7 - (y as f32 + 0.5) * k);
        // `dir` is 1 along the view, so distances along it are view depths.
        let (centre, n) = (self.decal.w_axis.truncate(), self.decal.y_axis.truncate());
        let t = (centre - self.eye).dot(n) / dir.dot(n);
        let position = self.eye + dir * t;
        let local = self.decal.inverse().transform_point3(position);
        let uv = vec2(local.x + 0.5, local.z + 0.5);
        if !(t.is_finite() && t > 0.0) || !free && !(uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all()) {
            return None;
        }
        let surface = self
            .drawn
            .iter()
            .filter_map(|tri| Some((meets(self.eye, dir, *tri)?, (tri[1] - tri[0]).cross(tri[2] - tri[0]).normalize())))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(s, n)| (s, self.eye + dir * s, n));
        Some(Fragment { position, uv, frag_depth: -t, surface: surface.map(|(s, p, n)| (-s, p, n)) })
    }

    /// The shader's `place` and the rest of it that needs no neighbour: (place, uv, height).
    fn cut(&self, f: &Fragment) -> (Vec3, Vec2, f32) {
        let (across, along, n) = (self.decal.x_axis.truncate(), self.decal.z_axis.truncate(), self.decal.y_axis.truncate().normalize());
        let surface_depth = f.surface.map_or(f.frag_depth, |s| s.0);
        let to_surface = (f.position - self.eye) * ((surface_depth - f.frag_depth) / f.frag_depth);
        let uv = f.uv + vec2(to_surface.dot(across) / across.dot(across), to_surface.dot(along) / along.dot(along));
        (across * f.uv.x + along * f.uv.y + to_surface, uv, to_surface.dot(n))
    }

    /// The mark's strength and UV at a pixel.
    fn shown(&self, x: i32, y: i32) -> Option<(f32, Vec2, Fragment)> {
        let f = self.fragment(x, y, false)?;
        let n = self.decal.y_axis.truncate().normalize();
        let (place, uv, height) = self.cut(&f);
        let mut alpha = (1.0 - height.abs() / if height > 0.0 { FRONT } else { DEPTH }).clamp(0.0, 1.0);
        // The derivatives over the pixel's own 2 x 2 block.
        let at = |x, y| self.fragment(x, y, true).map_or(place, |f| self.cut(&f).0);
        let (dx, dy) = ((at(x | 1, y) - at(x & !1, y)), (at(x, y | 1) - at(x, y & !1)));
        let turned = dx.cross(dy);
        let facing = turned.dot(n).abs() / turned.length().max(1e-20);
        let s = ((facing - FACING_NONE) / (FACING_FULL - FACING_NONE)).clamp(0.0, 1.0);
        alpha *= s * s * (3.0 - 2.0 * s);
        let inside = uv.cmpge(Vec2::ZERO).all() && uv.cmple(Vec2::ONE).all();
        Some((if inside && f.surface.is_some() { alpha } else { 0.0 }, uv, f))
    }

    /// The strength at a pixel by the rule before #10155: the height over the plane alone.
    fn before(&self, f: &Fragment) -> f32 {
        let Some((_, p, _)) = f.surface else { return 0.0 };
        let height = (p - self.at).dot(self.decal.y_axis.truncate().normalize());
        (1.0 - height.abs() / if height > 0.0 { FRONT } else { DEPTH }).clamp(0.0, 1.0)
    }

    /// What the picture shows: the pixels the mark shows on, those the old rule showed on a
    /// surface outside the square, and that every shown one lies on a surface under the square
    /// that is not turned away, with the UV of the true place there.
    fn check(&self) -> (usize, usize) {
        let to_local = self.decal.inverse();
        let n = self.decal.y_axis.truncate().normalize();
        let (mut shown, mut past) = (0, 0);
        for (x, y) in (0..PIXELS).flat_map(|y| (0..PIXELS).map(move |x| (x, y))) {
            let Some((alpha, uv, f)) = self.shown(x, y) else { continue };
            let Some((_, p, normal)) = f.surface else {
                assert_eq!(alpha, 0.0, "a mark on nothing at {x} {y}");
                continue;
            };
            let local = to_local.transform_point3(p);
            let outside = local.x.abs() > 0.501 || local.z.abs() > 0.501;
            past += usize::from(outside && self.before(&f) > 0.05);
            if alpha == 0.0 {
                continue;
            }
            shown += 1;
            assert!(!outside, "a mark past its square at {x} {y}: {local}");
            assert!(uv.distance(vec2(local.x + 0.5, local.z + 0.5)) < 1e-3, "{uv} at {local}");
            // A block that spans two faces has no one slope: its pixels may take either's.
            let block = [(x & !1, y & !1), (x | 1, y & !1), (x & !1, y | 1), (x | 1, y | 1)];
            let one_face = block.iter().all(|&(x, y)| self.fragment(x, y, true).and_then(|f| f.surface).is_some_and(|s| s.2.dot(normal) > 0.999));
            assert!(!one_face || normal.dot(n).abs() > FACING_NONE - 0.01, "a mark on a face turned away at {x} {y}: {normal}");
        }
        (shown, past)
    }
}

/// A splatter on a box's face, half of it past the upright edge, a floor behind: the mark ends
/// at the edge, with nothing down the next side and nothing on the floor past it.
#[test]
fn a_mark_ends_at_a_boxs_edge() {
    let mut drawn = cuboid(Vec3::new(-100.0, -100.0, -50.0), Vec3::new(0.0, 0.0, 50.0));
    drawn.extend(cuboid(Vec3::new(-2000.0, -70.0, -2000.0), Vec3::new(2000.0, -60.0, 2000.0)));
    let scene = Scene::new(drawn, Vec3::new(0.0, -20.0, 42.0), Vec3::X, 0.6, 40.0, Vec3::new(60.0, 30.0, 110.0));
    let (shown, past) = scene.check();
    assert!(shown > 1000, "{shown}");
    assert!(past > 20, "the scene has the fault: {past}");
}

/// A splatter over a thin ledge narrower than it, seen low over the ledge with far ground
/// beyond: only the ledge's top has it.
#[test]
fn a_mark_stays_on_a_thin_ledge() {
    let mut drawn = cuboid(Vec3::new(-100.0, -2.0, -8.0), Vec3::new(100.0, 0.0, 8.0));
    drawn.extend(cuboid(Vec3::new(-4000.0, -14.0, -4000.0), Vec3::new(4000.0, -12.0, -300.0)));
    let scene = Scene::new(drawn, Vec3::ZERO, Vec3::Y, 0.4, 40.0, Vec3::new(10.0, 3.0, 60.0));
    let (shown, past) = scene.check();
    assert!(shown > 100, "{shown}");
    assert!(past > 20, "the scene has the fault: {past}");
}

/// A round rock of a few triangles in a collision box larger than it: the square lies on the
/// box, 3 units off the rock at its nearest. The mark follows the rock and ends with it.
#[test]
fn a_mark_follows_a_rock_smaller_than_its_collision() {
    let mut drawn = rock(40.0);
    drawn.extend(cuboid(Vec3::new(-2000.0, -40.0, -2000.0), Vec3::new(2000.0, -30.0, 2000.0)));
    let scene = Scene::new(drawn, Vec3::new(43.0, 12.0, 10.0), Vec3::X, 0.6, 40.0, Vec3::new(90.0, 40.0, 90.0));
    let (shown, past) = scene.check();
    assert!(shown > 1000, "{shown}");
    assert!(past > 100, "the scene has the fault: {past}");
}

/// On wide flat ground nothing changes: every pixel of the square shows the mark whole, with
/// the UV it had.
#[test]
fn a_mark_on_flat_ground_is_whole() {
    let drawn = cuboid(Vec3::new(-2000.0, -10.0, -2000.0), Vec3::new(2000.0, 0.0, 2000.0));
    let scene = Scene::new(drawn, Vec3::ZERO, Vec3::Y, 1.1, 40.0, Vec3::new(30.0, 60.0, 50.0));
    let mut pixels = 0;
    for (x, y) in (0..PIXELS).flat_map(|y| (0..PIXELS).map(move |x| (x, y))) {
        let Some((alpha, uv, f)) = scene.shown(x, y) else { continue };
        // The outermost hair of the square may round to just outside.
        if (f.uv - 0.5).abs().max_element() > 0.4999 {
            continue;
        }
        pixels += 1;
        assert!(alpha > 0.999 && uv.distance(f.uv) < 1e-4, "{alpha} {uv} {}", f.uv);
    }
    assert!(pixels > 1000, "{pixels}");
}
