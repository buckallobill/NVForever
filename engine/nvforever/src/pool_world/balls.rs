//! [design] One shared sphere, painted from the game's billiards sheet and UI font.
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use fnv_font::{Font, Tex};
use nvf_assets::GameData;

const W: usize = 256;
const H: usize = 128;
const COLORS: [[u8; 3]; 8] = [
    [255, 206, 29], [37, 87, 202], [223, 40, 36], [121, 53, 157],
    [255, 121, 24], [31, 143, 82], [136, 33, 51], [28, 28, 32],
];

/// At rest the poles point along table Y. U=1/4 faces +Z, with increasing U
/// along X and increasing V down the cloth (-Y). The holder supplies all roll.
pub(super) fn sphere() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let (mut positions, mut normals, mut uv, mut indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let radius = fnv_game::pool::R / fnv_game::pool::SIM_PER_UNIT;
    for row in 0..=20 {
        let v = row as f32 / 20.0;
        let (ring, y) = (v * std::f32::consts::PI).sin_cos();
        for col in 0..=40 {
            let u = col as f32 / 40.0;
            let (x, z) = ((u - 0.25) * std::f32::consts::TAU).sin_cos();
            let n = Vec3::new(x * ring, y, z * ring);
            positions.push((radius * n).to_array());
            normals.push(n.to_array());
            uv.push([u, v]);
            if row < 20 && col < 40 {
                let a = row * 41 + col;
                if row > 0 {
                    indices.extend([a, a + 41, a + 1]);
                }
                if row < 19 {
                    indices.extend([a + 1, a + 41, a + 42]);
                }
            }
        }
    }
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn rgba(data: &GameData, path: &str) -> Option<Tex> {
    let bytes = data.read(path)?;
    let dds = fnv_dds::Dds::parse(&bytes).ok()?;
    let (width, height) = (dds.header.width, dds.header.height);
    let src = dds.levels.first()?.first()?;
    let rgba = fnv_dds::decode_blocks(dds.format, width, height, src)
        .or_else(|| fnv_dds::to_rgba8_rect(dds.format, width, height, src, [0, 0, width, height]))?;
    Some(Tex { width, height, rgba })
}

fn digits(data: &GameData) -> Option<(Font, Tex)> {
    [r"textures\fonts\monofonto_large.fnt", r"textures\fonts\glow_monofonto_large.fnt"].into_iter().find_map(|path| {
        let font = Font::parse(&data.read(path)?).ok()?;
        let tex = nvf_play::interface::font_tex(&font, data).or_else(|| rgba(data, &font.texture_path()))?;
        Some((font, tex))
    })
}

fn ink((font, tex): &(Font, Tex), number: usize, x: f32, y: f32) -> u8 {
    let (digit, middle) = match number {
        10.. if x < 0.0 => (1, -6.0),
        10.. => (number % 10, 6.0),
        _ => (number, 0.0),
    };
    let u = (x - middle) / 12.0 + 0.5;
    let v = y / 22.0 + 0.5;
    if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
        return 0;
    }
    let [l, t, r, b] = font.glyph(b'0' + digit as u8).uv;
    let col = ((l + (r - l) * u) * tex.width as f32) as u32;
    let row = ((t + (b - t) * v) * tex.height as f32) as u32;
    if col >= tex.width || row >= tex.height {
        return 0;
    }
    tex.rgba[4 * (row * tex.width + col) as usize + 3]
}

fn paint(number: usize, sheet: Option<&Tex>, font: Option<&(Font, Tex)>) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(W * H * 4);
    for y in 0..H {
        for x in 0..W {
            // [observed] Clear paper above the numerals, inset from the tile edges.
            let mut rgb = [239, 231, 207];
            if let Some(tex) = sheet {
                let col = (176 + x % 76) * tex.width as usize / 256;
                let row = (3 + y % 48) * tex.height as usize / 256;
                let start = (row * tex.width as usize + col) * 4;
                rgb.copy_from_slice(&tex.rgba[start..start + 3]);
            }
            let dx = (x % H) as f32 + 0.5 - 64.0;
            let dy = y as f32 + 0.5 - 64.0;
            if number != 0 && dx * dx + dy * dy <= 17.0 * 17.0 {
                let alpha = font.map_or(0, |f| ink(f, number, dx, dy));
                rgb = rgb.map(|c| (u16::from(c) * u16::from(255 - alpha) / 255) as u8);
            } else if number != 0 && (number <= 8 || dy.abs() < 32.0) {
                for (c, tint) in rgb.iter_mut().zip(COLORS[(number - 1) % 8]) {
                    *c = (u16::from(*c) * u16::from(tint) / 255) as u8;
                }
            }
            pixels.extend(rgb);
            pixels.push(255);
        }
    }
    pixels
}

pub(super) fn materials(data: &GameData, images: &mut Assets<Image>, assets: &mut Assets<StandardMaterial>) -> Vec<Handle<StandardMaterial>> {
    let sheet = rgba(data, r"textures\clutter\billiards\poolballsandtriangle.dds");
    let font = digits(data);
    if sheet.is_none() || font.is_none() {
        warn!("pool: billiards sheet loaded {}, number font loaded {}", sheet.is_some(), font.is_some());
    }
    (0..16).map(|n| {
        let pixels = paint(n, sheet.as_ref(), font.as_ref());
        let image = nvf_assets::texture::checked_image(W as u32, H as u32, 1, TextureFormat::Rgba8UnormSrgb, pixels)
            .expect("fixed-size RGBA pool ball");
        assets.add(StandardMaterial { base_color_texture: Some(images.add(image)), perceptual_roughness: 0.32, ..default() })
    }).collect()
}

#[test]
fn sphere_has_physics_radius_and_outward_faces() {
    let mesh = sphere();
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(vertices)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
        panic!("missing positions");
    };
    let radius = fnv_game::pool::R / fnv_game::pool::SIM_PER_UNIT;
    for &p in vertices {
        assert!((Vec3::from_array(p).length() - radius).abs() < 1e-5);
    }
    let Some(Indices::U32(indices)) = mesh.indices() else { panic!("missing indices") };
    for tri in indices.chunks_exact(3) {
        let vertex = |i: usize| Vec3::from_array(vertices[tri[i] as usize]);
        let (a, b, c) = (vertex(0), vertex(1), vertex(2));
        assert!((b - a).cross(c - a).dot(a) > 0.0);
    }
}

#[test]
fn two_digit_numbers_use_both_glyphs_on_both_faces() {
    let mut font = Font { size: 1.0, texture: String::new(), glyphs: vec![fnv_font::Glyph::default(); 256], extra: default() };
    font.glyphs[b'1' as usize].uv = [0.0, 0.0, 0.5, 1.0];
    font.glyphs[b'5' as usize].uv = [0.5, 0.0, 1.0, 1.0];
    let atlas = Tex { width: 2, height: 1, rgba: vec![0, 0, 0, 255, 0, 0, 0, 128] };
    let pixels = paint(15, None, Some(&(font, atlas)));
    for middle in [64, 192] {
        let i = (64 * W + middle) * 4;
        assert_eq!(pixels[i - 24], 0);
        assert_eq!(pixels[i + 24], 119);
    }
}

#[test]
fn stripes_leave_cream_caps_and_both_discs() {
    let cue = paint(0, None, None);
    let solid = paint(2, None, None);
    let stripe = paint(10, None, None);
    for (x, y) in [(64, 64), (192, 64), (0, 0), (128, 127)] {
        let i = (y * W + x) * 4;
        assert_eq!(stripe[i..i + 4], cue[i..i + 4]);
    }
    assert_ne!(solid[..4], cue[..4]);
    let i = 64 * W * 4;
    assert_eq!(stripe[i..i + 4], solid[i..i + 4]);
    assert_ne!(stripe[i..i + 4], cue[i..i + 4]);
}
