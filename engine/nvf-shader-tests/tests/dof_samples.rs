//! #10228: the depth of field's weight on a multisampled picture (`imagespace_blur.wesl`
//! `dof_share`). A CPU mirror of its two passes (held to the WESL's lines by
//! `the_mirror_copies_the_wesl_lines`) runs over made-up edges at each sample count's
//! standard sample places; the rule from before, sample 0 alone, is run on the same edges to
//! show that they have the fault: lines one pixel high along level edges.

use crate::support::Compiler;

const SHADER: &str = "nvforever/imagespace_blur.wesl";
const W: usize = 96;
const H: usize = 96;
/// `0.5 * radius * dims.y * REACH_PER_RADIUS` at radius 3 and the report's 800 lines.
const SIGMA: f32 = 0.5 * 3.0 * 800.0 / 270.0;

/// The lines of the shader that [`shares`], [`gauss`] and [`depth_of_field`] mirror.
const MIRRORED: &[&str] = &[
    "const REACH_PER_RADIUS: f32 = 1.0 / 270.0;",
    "const DOF_BLUR_RADIUS: f32 = 3.0;",
    "let sigma = 0.5 * radius * dims.y * REACH_PER_RADIUS;",
    "let k = -0.5 / (sigma * sigma);",
    "let pairs = min(i32(ceil(1.25 * sigma)), MAX_PAIRS);",
    "for (var i = 0; i < samples; i++) {",
    "return sum / f32(samples);",
];

/// The standard sample places (Vulkan's, D3D's) in a pixel, sample 0 first.
fn places(samples: u32) -> Vec<(f32, f32)> {
    let sixteenths: &[(u8, u8)] = match samples {
        2 => &[(12, 12), (4, 4)],
        4 => &[(6, 2), (14, 6), (2, 10), (10, 14)],
        8 => &[(9, 5), (7, 11), (13, 9), (5, 3), (3, 13), (1, 7), (11, 15), (15, 1)],
        n => panic!("{n} samples"),
    };
    sixteenths.iter().map(|&(x, y)| (f32::from(x) / 16.0, f32::from(y) / 16.0)).collect()
}

/// For each pixel, which samples see the weapon: a block under a nearly level edge.
fn weapon(samples: u32) -> Vec<Vec<bool>> {
    let places = places(samples);
    (0..W * H).map(|i| places.iter().map(|(sx, sy)| ((i / W) as f32 + sy) > 48.0 + 0.02 * ((i % W) as f32 + sx)).collect()).collect()
}

/// `dof_share`: the mean of the samples' weights; `before`: sample 0's.
fn shares(seen: &[Vec<bool>], on_weapon: f32, behind: f32, before: bool) -> Vec<f32> {
    let weight = |s: &bool| if *s { on_weapon } else { behind };
    seen.iter().map(|p| if before { weight(&p[0]) } else { p.iter().map(weight).sum::<f32>() / p.len() as f32 }).collect()
}

/// `gauss` along one axis (each filtered pair of the shader is its two pixels, weighed).
fn gauss(picture: &[f32], x: usize, y: usize, across: bool) -> f32 {
    let k = -0.5 / (SIGMA * SIGMA);
    let reach = 2 * (1.25 * SIGMA).ceil() as i32;
    let (mut sum, mut total) = (0.0, 0.0);
    for o in -reach..=reach {
        let at = |v: usize, size: usize| (v as i32 + o).clamp(0, size as i32 - 1) as usize;
        let (px, py) = if across { (at(x, W), y) } else { (x, at(y, H)) };
        let w = (k * (o * o) as f32).exp();
        sum += w * picture[py * W + px];
        total += w;
    }
    sum / total
}

/// Both passes: across, then down.
fn depth_of_field(mut picture: Vec<f32>, share: &[f32]) -> Vec<f32> {
    for across in [true, false] {
        picture = (0..W * H).map(|i| picture[i] + (gauss(&picture, i % W, i / W, across) - picture[i]) * share[i]).collect();
    }
    picture
}

/// Pixels that stand out from the one above and the one below the same way by more than 4%.
fn level_lines(picture: &[f32]) -> usize {
    (W..W * (H - 1))
        .filter(|&i| {
            let (up, down) = (picture[i] - picture[i - W], picture[i] - picture[i + W]);
            up * down > 0.0 && up.abs().min(down.abs()) > 0.04
        })
        .count()
}

fn lines(samples: u32, on_weapon: f32, behind: f32, before: bool) -> usize {
    let seen = weapon(samples);
    // A dark weapon before a bright background, resolved: the mean of the samples.
    let picture = seen.iter().map(|p| 1.0 - 0.9 * p.iter().filter(|s| **s).count() as f32 / p.len() as f32).collect();
    level_lines(&depth_of_field(picture, &shares(&seen, on_weapon, behind, before)))
}

#[test]
fn a_blurred_weapons_level_edge_has_no_lines() {
    for samples in [2, 4, 8] {
        for (on_weapon, behind) in [(1.0, 0.0), (0.6, 0.0), (0.0, 1.0)] {
            assert_eq!(lines(samples, on_weapon, behind, false), 0, "{samples} samples, weapon {on_weapon}, behind {behind}");
        }
    }
}

/// The edges above do have the fault under the rule from before.
#[test]
fn sample_0_alone_drew_lines() {
    let found = lines(4, 1.0, 0.0, true);
    assert!(found > 10, "{found}");
}

#[test]
fn the_mirror_copies_the_wesl_lines() {
    let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../nvforever/src/imagespace_blur.wesl")).expect("the blur shader");
    for line in MIRRORED {
        assert_eq!(source.lines().filter(|l| l.trim() == *line).count(), 1, "#10228: `{line}` changed; change the Rust mirror in this file with it");
    }
}

#[test]
fn the_blur_compiles_with_and_without_samples() {
    let mut compiler = Compiler::new(&[]);
    // bevy_core_pipeline is not vendored: its fullscreen vertex output, as Bevy declares it.
    compiler.register(
        "bevy_core_pipeline/fullscreen_vertex_shader.wesl",
        "struct FullscreenVertexOutput {\n    @builtin(position) position: vec4<f32>,\n    @location(0) uv: vec2<f32>,\n};\n".into(),
    );
    compiler.compile(SHADER, &[]);
    compiler.compile(SHADER, &["MULTISAMPLED"]);
}
