//! #8594: a light ray that crosses a face fades by its distance to the face, not facet by
//! facet (nvf-assets nif_material.wesl `soft_fade`, `roundness_behind`). The rule keeps a soft
//! shape whole where it lies along the surface behind it, told by the two facings; a head's
//! triangles face every way, so each was whole or faded by itself. The shader's numbers are
//! checked on made-up geometry: rays of a camera against a few triangles stand in for the
//! depth prepass, and an f32 mirror (pinned to the shader's lines by
//! `the_mirror_copies_the_wesl_lines`) says how much of "lies along it" is left.

use glam::{Vec2, Vec3};

const BEND_NEAR: f32 = 2.0;
const BEND_FAR: f32 = 6.0;
const BEND_FLAT: f32 = 0.04;
const BEND_ROUND: f32 = 0.12;
const BEND_AWAY: f32 = 3.0;
const BEND_ON: f32 = 1.5;

const HEIGHT: f32 = 720.0;
/// The projection's y scale: a view 60 degrees high.
const FOCAL: f32 = 1.732;

/// The lines of the shader that the functions below mirror.
const MIRRORED: &[&str] = &[
    "const BEND_NEAR: f32 = 2.0;",
    "const BEND_FAR: f32 = 6.0;",
    "const BEND_FLAT: f32 = 0.04;",
    "const BEND_ROUND: f32 = 0.12;",
    "const BEND_AWAY: f32 = 3.0;",
    "const BEND_ON: f32 = 1.5;",
    "let to = behind_in_view(xy + side) - at;",
    "let on = behind_in_view(xy + round(side * BEND_ON)) - at;",
    "let off = abs(dot(n, to));",
    "let bend = off / max(length(to), 1e-6);",
    "let goes_on = smoothstep(1.01, 1.08, abs(dot(n, on)) / max(off, 1e-6));",
    "return vec2(bend * goes_on, step(BEND_AWAY * units, length(to)));",
    "return min(mix(a.x, b.x, a.y), mix(b.x, a.x, b.y)) * (1.0 - a.y * b.y);",
    "let pixel = 2.0 * abs(at.z) / (view.clip_from_view[1][1] * view.main_pass_viewport.w);",
    "let reach = units / max(pixel, 1e-6);",
    "if reach < 2.0 { return 0.0; }",
    "let across = vec2(round(min(reach, 256.0)), 0.0);",
    "let bend = max(both_sides(units, at, n, xy, across), both_sides(units, at, n, xy, across.yx));",
    "return bend * smoothstep(2.0, 4.0, reach);",
    "return smoothstep(BEND_FLAT, BEND_ROUND, max(bend_within(BEND_NEAR, at, n, xy), bend_within(BEND_FAR, at, n, xy)));",
    "var flat_on = smoothstep(0.85, 0.95, along);",
    "if soft.y < 0.0 && flat_on > 0.0 { flat_on *= 1.0 - roundness_behind(frag_coord.xy, normalize((view.view_from_world * vec4(scene_n, 0.0)).xyz)); }",
    "let fade = mix(saturate(gap / max(distance, 1e-3)), 1.0, flat_on);",
];

#[test]
fn the_mirror_copies_the_wesl_lines() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../nvf-assets/src/nif_material.wesl");
    let source = std::fs::read_to_string(path).expect("the NIF shader");
    // A line's own gate (`@if(...) `) is not part of what is mirrored.
    let lines: Vec<&str> = source
        .lines()
        .map(str::trim)
        .map(|l| if l.starts_with("@if(") { l.split_once(") ").map_or(l, |(_, code)| code) } else { l })
        .collect();
    for line in MIRRORED {
        assert_eq!(lines.iter().filter(|l| *l == line).count(), 1, "#8594: `{line}` changed; change the Rust mirror in this file with it");
    }
}

type Triangle = [Vec3; 3];

/// The surface behind pixel `xy` in view space (the eye at the origin, looking down -Z), and
/// its triangle's normal. A miss lies far away, as an empty depth texel does.
fn behind(scene: &[Triangle], xy: Vec2) -> (Vec3, Vec3) {
    let dir = Vec3::new(xy.x / (HEIGHT * 0.5) / FOCAL, -xy.y / (HEIGHT * 0.5) / FOCAL, -1.0);
    let mut best = (1e6, Vec3::Z);
    for [a, b, c] in scene {
        let (e1, e2) = (*b - *a, *c - *a);
        let p = dir.cross(e2);
        let det = e1.dot(p);
        if det.abs() < 1e-9 {
            continue;
        }
        let u = -a.dot(p) / det;
        let q = (-*a).cross(e1);
        let v = dir.dot(q) / det;
        let t = e2.dot(q) / det;
        if u >= -1e-5 && v >= -1e-5 && u + v <= 1.00001 && t > 0.0 && t < best.0 {
            best = (t, e1.cross(e2).normalize());
        }
    }
    (dir * best.0, best.1)
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn leaves_plane(units: f32, scene: &[Triangle], at: Vec3, n: Vec3, xy: Vec2, side: Vec2) -> Vec2 {
    let to = behind(scene, xy + side).0 - at;
    let on = behind(scene, xy + (side * BEND_ON).round()).0 - at;
    let off = n.dot(to).abs();
    let bend = off / to.length().max(1e-6);
    let goes_on = smoothstep(1.01, 1.08, n.dot(on).abs() / off.max(1e-6));
    Vec2::new(bend * goes_on, f32::from(to.length() >= BEND_AWAY * units))
}

fn both_sides(units: f32, scene: &[Triangle], at: Vec3, n: Vec3, xy: Vec2, side: Vec2) -> f32 {
    let (a, b) = (leaves_plane(units, scene, at, n, xy, side), leaves_plane(units, scene, at, n, xy, -side));
    let mix = |x: f32, y: f32, t: f32| x + (y - x) * t;
    mix(a.x, b.x, a.y).min(mix(b.x, a.x, b.y)) * (1.0 - a.y * b.y)
}

fn bend_within(units: f32, scene: &[Triangle], at: Vec3, n: Vec3, xy: Vec2) -> f32 {
    let pixel = 2.0 * at.z.abs() / (FOCAL * HEIGHT);
    let reach = units / pixel.max(1e-6);
    if reach < 2.0 {
        return 0.0;
    }
    let side = reach.min(256.0).round();
    let both = |d: Vec2| both_sides(units, scene, at, n, xy, d * side);
    both(Vec2::X).max(both(Vec2::Y)) * smoothstep(2.0, 4.0, reach)
}

fn roundness(scene: &[Triangle], xy: Vec2) -> f32 {
    let (at, n) = behind(scene, xy);
    smoothstep(BEND_FLAT, BEND_ROUND, bend_within(BEND_NEAR, scene, at, n, xy).max(bend_within(BEND_FAR, scene, at, n, xy)))
}

/// How much of the soft shape with the facing `card` counts as lying along the surface: the
/// rule from before, and the rule now.
fn flat_on(scene: &[Triangle], card: Vec3, xy: Vec2) -> (f32, f32) {
    let before = smoothstep(0.85, 0.95, behind(scene, xy).1.dot(card).abs());
    (before, before * (1.0 - roundness(scene, xy)))
}

fn quad(p: [Vec3; 4]) -> [Triangle; 2] {
    [[p[0], p[1], p[2]], [p[0], p[2], p[3]]]
}

/// A ball of few triangles, `radius` wide each way.
fn ball(centre: Vec3, radius: f32) -> Vec<Triangle> {
    let (rows, columns) = (8, 12);
    let p = |r: usize, c: usize| {
        let (a, b) = (std::f32::consts::PI * r as f32 / rows as f32, std::f32::consts::TAU * c as f32 / columns as f32);
        centre + radius * Vec3::new(a.sin() * b.cos(), a.cos(), a.sin() * b.sin())
    };
    (0..rows).flat_map(|r| (0..columns).flat_map(move |c| quad([p(r, c), p(r + 1, c), p(r + 1, c + 1), p(r, c + 1)]))).collect()
}

/// An upright wall facing the eye from `x0` to `x1`, `z` in front of it.
fn wall(x0: f32, x1: f32, z: f32) -> Vec<Triangle> {
    quad([Vec3::new(x0, -200.0, -z), Vec3::new(x1, -200.0, -z), Vec3::new(x1, 200.0, -z), Vec3::new(x0, 200.0, -z)]).to_vec()
}

/// A head 40 units off, in dialogue, and a body: with the old rule some of their triangles are
/// whole and their neighbours faded; now next to nothing of that is left.
#[test]
fn a_head_has_no_whole_facets() {
    let card = Vec3::new(0.5, 0.0, 1.0).normalize();
    for radius in [4.0, 9.0] {
        let mut scene = ball(Vec3::new(0.0, 0.0, -40.0), radius);
        scene.extend(wall(-400.0, 400.0, 120.0));
        // The ball's edge on the screen, in pixels.
        let edge = radius / 40.0 * FOCAL * HEIGHT * 0.5;
        let (mut whole, mut faded, mut left, mut seen) = (0, 0, 0, 0);
        for i in 0..1600 {
            let xy = (Vec2::new((i % 40) as f32, (i / 40) as f32) / 19.5 - 1.0) * edge;
            if xy.length() > 0.85 * edge {
                continue;
            }
            let (before, now) = flat_on(&scene, card, xy);
            seen += 1;
            whole += usize::from(before > 0.9);
            faded += usize::from(before < 0.1);
            left += usize::from(now > 0.3);
        }
        assert!(whole * 8 > seen && faded * 8 > seen, "radius {radius}: the scene has the fault: of {seen}, {whole} whole, {faded} faded");
        assert!(left * 50 < seen, "radius {radius}: of {seen}, {left} still stand out ({whole} before)");
    }
}

/// Light on a flat wall keeps all of itself, up to the wall's edge, on a wall with a corner
/// on planks with gaps between them, and on boards raised a little off the wall.
#[test]
fn a_flat_surface_is_flat_up_to_its_edges() {
    let floor = quad([Vec3::new(-400.0, -30.0, -10.0), Vec3::new(400.0, -30.0, -10.0), Vec3::new(400.0, -30.0, -400.0), Vec3::new(-400.0, -30.0, -400.0)]);
    let mut corner = wall(-400.0, 400.0, 100.0);
    corner.extend(floor);
    let mut edge = wall(-400.0, 5.0, 100.0);
    edge.extend(wall(-400.0, 400.0, 160.0));
    let mut planks: Vec<Triangle> = (-20..20).flat_map(|i| wall(i as f32 * 9.0, i as f32 * 9.0 + 8.0, 100.0)).collect();
    planks.extend(wall(-400.0, 400.0, 140.0));
    let mut boards: Vec<Triangle> = (-20..20).flat_map(|i| wall(i as f32 * 12.0, i as f32 * 12.0 + 3.0, 100.0)).collect();
    boards.extend(wall(-400.0, 400.0, 101.0));
    for (name, scene, z) in [("boards", boards, 100.0), ("wall", wall(-400.0, 400.0, 100.0), 100.0), ("corner", corner, 100.0), ("edge", edge, 100.0), ("planks", planks, 100.0)] {
        for y in (-160..=160).step_by(16) {
            for x in (-160..=160).step_by(4) {
                let xy = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                if (behind(&scene, xy).0.z + z).abs() > 0.01 {
                    continue;
                }
                let (before, now) = flat_on(&scene, Vec3::Z, xy);
                assert_eq!((before, now), (1.0, 1.0), "{name} at {xy}");
            }
        }
    }
}
