//! Turns a code mod's own `.glb`, `.gltf` or `.png` into the file kinds the game's loaders
//! read, so a mod's weapon goes through the same code as every other weapon: held, on the
//! hip, for other players and on the ground.
//!
//! The model keeps its rest pose: node places are baked in, animations are left out. Its
//! axes are the game's when it was exported with "+Y up", one unit is one game unit, and
//! the origin is where the hand holds it. Colour, normal map, cut-out or blended alpha,
//! glow colour and double-sided parts carry over; metal and roughness only set how much it
//! shines [design: the game's own weapon surface has no metal/roughness picture].

use crate::codemod_gltf::{ParsedGltfAsset, ParsedGltfNode, ParsedGltfPrimitive};
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

/// Where the pictures a code mod's model names are provided, under `textures\`.
const TEXTURES: &str = r"codemod\provided\";

/// Most points a part can have: its triangles name them with 16 bits.
const MAX_POINTS: usize = u16::MAX as usize;

/// A name made of what a file holds: the same bytes always get the same name, so a changed
/// file is never mistaken for the one it replaces.
pub fn content_name(bytes: &[u8]) -> String {
    use std::hash::Hasher;
    let half = |salt: u8| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        h.write_u8(salt);
        h.write(bytes);
        h.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

/// A texture's path as models and menus name it (under `textures\`).
pub fn texture_path(bytes: &[u8]) -> String {
    format!("{TEXTURES}{}.dds", content_name(bytes))
}

/// A converted model: the `.nif`, and the textures it names (path under `textures\`, file).
#[derive(Debug)]
pub struct ConvertedModel {
    pub nif: Vec<u8>,
    pub textures: Vec<(String, Vec<u8>)>,
}

/// An uncompressed `.dds` of `levels` (width and height of the first; RGBA, largest first).
fn dds(width: u32, height: u32, levels: u32, mut rgba: Vec<u8>) -> Vec<u8> {
    let mut out = vec![0u8; 128];
    out[..4].copy_from_slice(b"DDS ");
    for (at, v) in [
        (4, 124),
        (8, 0x0002_1007), // caps, height, width, pixel format, mip count
        (12, height),
        (16, width),
        (28, levels),
        (76, 32),
        (80, 0x41), // RGB with alpha
        (88, 32),
        (92, 0x00FF_0000),
        (96, 0x0000_FF00),
        (100, 0x0000_00FF),
        (104, 0xFF00_0000),
        (108, 0x0040_1008),
    ] {
        out[at..at + 4].copy_from_slice(&u32::to_le_bytes(v));
    }
    for texel in rgba.as_chunks_mut::<4>().0 {
        texel.swap(0, 2);
    }
    out.extend_from_slice(&rgba);
    out
}

/// A decoded 8-bit RGBA picture as a `.dds`, its texels changed by `change`.
pub fn image_dds(image: &Image, change: impl Fn(&mut [u8])) -> Result<Vec<u8>, String> {
    use bevy::render::render_resource::TextureFormat;
    let d = &image.texture_descriptor;
    if !matches!(d.format, TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb) {
        return Err(format!("picture format {:?} is not supported", d.format));
    }
    let mut data = image.data.clone().ok_or("picture has no data")?;
    let (width, height) = (d.size.width, d.size.height);
    let wanted: usize = (0..d.mip_level_count).map(|i| 4 * (width >> i).max(1) as usize * (height >> i).max(1) as usize).sum();
    if d.size.depth_or_array_layers != 1 || data.len() != wanted {
        return Err(format!("picture of {width}x{height} has {} bytes, not {wanted}", data.len()));
    }
    for texel in data.as_chunks_mut::<4>().0 {
        change(texel);
    }
    Ok(dds(width, height, d.mip_level_count, data))
}

/// One part, in game space.
struct Part {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    /// The way the picture runs along the surface, and the sign of its other direction.
    tangents: Option<Vec<Vec4>>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    triangles: Vec<[u16; 3]>,
    /// Colour and normal picture, under `textures\`; the second may be empty.
    textures: [String; 2],
    shine: f32,
    emissive: [f32; 3],
    opacity: f32,
    /// NiAlphaProperty flags and threshold.
    alpha: Option<(u16, u8)>,
    double_sided: bool,
}

/// glTF's axes (Y up) to the game's (Z up).
fn game(v: Vec3) -> Vec3 {
    Vec3::new(v.x, -v.z, v.y)
}

fn vec3s(mesh: &Mesh, attribute: bevy::mesh::MeshVertexAttribute) -> Option<Vec<Vec3>> {
    match mesh.attribute(attribute)? {
        VertexAttributeValues::Float32x3(v) => Some(v.iter().copied().map(Vec3::from_array).collect()),
        _ => None,
    }
}

/// The normals of points without any: of the triangles they belong to.
fn face_normals(positions: &[Vec3], triangles: &[[u16; 3]]) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; positions.len()];
    for t in triangles {
        let [a, b, c] = t.map(|i| positions[usize::from(i)]);
        for i in t {
            out[usize::from(*i)] += (b - a).cross(c - a);
        }
    }
    out.into_iter().map(|n| n.try_normalize().unwrap_or(Vec3::Z)).collect()
}

/// Reads the parts of a model and collects the pictures they name.
struct Reader<'a> {
    asset: &'a ParsedGltfAsset,
    parts: Vec<Part>,
    textures: Vec<(String, Vec<u8>)>,
}

impl Reader<'_> {
    /// Keeps `file` and gives its path.
    fn texture(&mut self, file: Vec<u8>) -> String {
        let path = texture_path(&file);
        if !self.textures.iter().any(|(p, _)| *p == path) {
            self.textures.push((path.clone(), file));
        }
        path
    }

    fn node(&mut self, node: &ParsedGltfNode, parent: Mat4) -> Result<(), String> {
        let place = parent * node.transform.to_matrix();
        if node.skin.is_some() && !node.primitives.is_empty() {
            return Err(format!("part {:?} is skinned to bones; a weapon's model must be rigid", node.name.as_deref().unwrap_or("unnamed")));
        }
        for primitive in &node.primitives {
            self.primitive(primitive, place)?;
        }
        node.children.iter().try_for_each(|child| self.node(child, place))
    }

    fn primitive(&mut self, p: &ParsedGltfPrimitive, place: Mat4) -> Result<(), String> {
        if p.mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return Err("only triangle lists are supported".to_string());
        }
        let points = vec3s(&p.mesh, Mesh::ATTRIBUTE_POSITION).ok_or("a part has no positions")?;
        if points.len() > MAX_POINTS {
            return Err(format!("a part has {} points; split it into parts of at most {MAX_POINTS}", points.len()));
        }
        let positions: Vec<Vec3> = points.iter().map(|&v| game(place.transform_point3(v))).collect();
        if positions.iter().any(|v| !v.is_finite()) {
            return Err("a part has a point that is not finite".to_string());
        }
        let index = |i: usize| u16::try_from(i).ok().filter(|i| usize::from(*i) < positions.len()).ok_or("a triangle names a point the part does not have");
        let indices: Vec<u16> = match p.mesh.indices() {
            Some(Indices::U16(v)) => v.iter().map(|&i| index(usize::from(i))).collect::<Result<_, _>>()?,
            Some(Indices::U32(v)) => v.iter().map(|&i| index(i as usize)).collect::<Result<_, _>>()?,
            None => (0..positions.len()).map(index).collect::<Result<_, _>>()?,
        };
        let turn = Mat3::from_mat4(place);
        // A mirrored node shows its triangles from behind.
        let mirrored = turn.determinant() < 0.0;
        let triangles: Vec<[u16; 3]> = indices.as_chunks::<3>().0.iter().map(|&[a, b, c]| if mirrored { [a, c, b] } else { [a, b, c] }).collect();
        if triangles.is_empty() {
            return Ok(());
        }
        if triangles.len() > MAX_POINTS {
            return Err(format!("a part has {} triangles; split it into parts of at most {MAX_POINTS}", triangles.len()));
        }
        let across = if turn.determinant() == 0.0 { Mat3::IDENTITY } else { turn.inverse().transpose() };
        let normals = match vec3s(&p.mesh, Mesh::ATTRIBUTE_NORMAL) {
            Some(n) if n.len() == positions.len() => n.iter().map(|&n| game(across * n).try_normalize().unwrap_or(Vec3::Z)).collect(),
            _ => face_normals(&positions, &triangles),
        };
        let uvs = match p.mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(v)) if v.len() == positions.len() => v.clone(),
            _ => vec![[0.0; 2]; positions.len()],
        };
        let tangents = match p.mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(VertexAttributeValues::Float32x4(v)) if v.len() == positions.len() => {
                let side = if mirrored { -1.0 } else { 1.0 };
                Some(v.iter().map(|t| game(turn * Vec3::new(t[0], t[1], t[2])).normalize_or(Vec3::X).extend(t[3] * side)).collect())
            }
            _ => None,
        };
        let m = &p.material;
        let base = m.base_color.to_linear();
        let colors = match p.mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
            Some(VertexAttributeValues::Float32x4(v)) if v.len() == positions.len() => {
                v.iter().map(|c| [c[0] * base.red, c[1] * base.green, c[2] * base.blue, 1.0]).collect()
            }
            _ => vec![[base.red, base.green, base.blue, 1.0]; positions.len()],
        };
        let shine = 1.0 - m.perceptual_roughness.clamp(0.0, 1.0);
        let asset = self.asset;
        let color = match p.base_color_image.and_then(|key| asset.images.get(&key)) {
            Some(image) => image_dds(image, |_| ())?,
            None => dds(4, 4, 1, vec![255; 64]),
        };
        let normal = match p.normal_image.and_then(|key| asset.images.get(&key)) {
            // The game's normal maps run the other way up, and their alpha is the shine.
            Some(image) => Some(image_dds(image, |texel| {
                texel[1] = 255 - texel[1];
                texel[3] = (shine * 255.0).round() as u8;
            })?),
            None => None,
        };
        let textures = [self.texture(color), normal.map_or_else(String::new, |file| self.texture(file))];
        let glow = Color::from(m.emissive).to_srgba();
        self.parts.push(Part {
            positions,
            normals,
            tangents,
            uvs,
            colors,
            triangles,
            textures,
            shine,
            emissive: [glow.red, glow.green, glow.blue].map(|c| c.clamp(0.0, 1.0)),
            opacity: base.alpha.clamp(0.0, 1.0),
            alpha: match m.alpha_mode {
                // Tested (greater than), not blended.
                AlphaMode::Mask(cutoff) => Some((0x12EC, (cutoff.clamp(0.0, 1.0) * 255.0) as u8)),
                AlphaMode::Opaque => None,
                _ => Some((0x12ED, 0)),
            },
            double_sided: m.double_sided || m.cull_mode.is_none(),
        });
        Ok(())
    }
}

/// `asset` as a `.nif` of a held weapon.
pub fn gltf_to_nif(asset: &ParsedGltfAsset) -> Result<ConvertedModel, String> {
    let mut reader = Reader { asset, parts: Vec::new(), textures: Vec::new() };
    for root in &asset.roots {
        reader.node(root, Mat4::IDENTITY)?;
    }
    if reader.parts.is_empty() {
        return Err("the model draws nothing".to_string());
    }
    Ok(ConvertedModel { nif: write_nif(&reader.parts)?, textures: reader.textures })
}

/// Little-endian fields of a `.nif` block.
#[derive(Default)]
struct Fields(Vec<u8>);

impl Fields {
    fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    fn u16(mut self, v: u16) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    /// A link to another block, or none.
    fn link(self, v: Option<u32>) -> Self {
        self.u32(v.unwrap_or(u32::MAX))
    }
    fn floats(mut self, v: impl IntoIterator<Item = f32>) -> Self {
        for f in v {
            self.0.extend_from_slice(&f.to_le_bytes());
        }
        self
    }
    fn vectors<'a>(self, v: impl IntoIterator<Item = &'a Vec3>) -> Self {
        self.floats(v.into_iter().flat_map(|v| v.to_array()))
    }
    fn text(mut self, v: &str) -> Self {
        self = self.u32(v.len() as u32);
        self.0.extend_from_slice(v.as_bytes());
        self
    }
    /// Name (in the string table), no extra data, no controller.
    fn named(self, name: Option<u32>) -> Self {
        self.link(name).u32(0).link(None)
    }
    /// Flags, then a place that changes nothing.
    fn unmoved(self) -> Self {
        self.u32(0x8000E).floats([0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0])
    }
}

/// The block kinds written, in the order of the file's type table.
const TYPES: [&str; 9] = [
    "BSFadeNode",
    "NiStringExtraData",
    "NiTriShape",
    "NiTriShapeData",
    "BSShaderPPLightingProperty",
    "BSShaderTextureSet",
    "NiMaterialProperty",
    "NiAlphaProperty",
    "NiStencilProperty",
];

/// The file's strings: the node, the mark that hangs it from the weapon bone, the material.
const STRINGS: [&str; 4] = ["CodeModWeapon", "Prn", "Weapon", "Material"];

fn count16(n: usize) -> Result<u16, String> {
    u16::try_from(n).map_err(|_| format!("{n} is more than a part can have"))
}

fn shape_data(p: &Part) -> Result<Vec<u8>, String> {
    let points = count16(p.positions.len())?;
    let (low, high) = p.positions.iter().fold((Vec3::MAX, Vec3::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    let middle = (low + high) / 2.0;
    let radius = p.positions.iter().map(|v| v.distance(middle)).fold(0.0, f32::max);
    // One picture place per point; the second bit group: tangents follow the normals.
    let vectors = 1 | if p.tangents.is_some() { 0x1000 } else { 0 };
    let mut f = Fields::default().u32(0).u16(points).u8(0).u8(0).u8(1).vectors(&p.positions).u16(vectors).u8(1).vectors(&p.normals);
    if let Some(tangents) = &p.tangents {
        // As the game's files name them, the picture's width is the "bitangent" and its
        // height, upwards, the "tangent" (`nvf_assets::tangents`).
        let height: Vec<Vec3> = p.normals.iter().zip(tangents).map(|(n, t)| -t.w * n.cross(t.truncate())).collect();
        let width: Vec<Vec3> = tangents.iter().map(|t| t.truncate()).collect();
        f = f.vectors(&height).vectors(&width);
    }
    f = f.floats(middle.to_array()).floats([radius]).u8(1).floats(p.colors.iter().flatten().copied()).floats(p.uvs.iter().flatten().copied());
    let triangles = count16(p.triangles.len())?;
    f = f.u16(0x4000).link(None).u16(triangles).u32(3 * u32::from(triangles)).u8(1);
    for i in p.triangles.iter().flatten() {
        f = f.u16(*i);
    }
    Ok(f.u16(0).0)
}

fn write_nif(parts: &[Part]) -> Result<Vec<u8>, String> {
    // (index in TYPES, block)
    let mut blocks: Vec<(u16, Vec<u8>)> = vec![(0, Vec::new()), (1, Fields::default().u32(1).u32(2).0)];
    let mut shapes = Vec::new();
    for p in parts {
        let shape = blocks.len() as u32;
        let (data, shader, textures, material) = (shape + 1, shape + 2, shape + 3, shape + 4);
        let mut properties = vec![shader, material];
        let mut extra = Vec::new();
        if let Some((flags, threshold)) = p.alpha {
            properties.push(material + 1 + extra.len() as u32);
            extra.push((7, Fields::default().named(None).u16(flags).u8(threshold).0));
        }
        if p.double_sided {
            properties.push(material + 1 + extra.len() as u32);
            // Draw both sides; the stencil itself stays off.
            extra.push((8, Fields::default().named(None).u16(3 << 10).u32(0).u32(u32::MAX).0));
        }
        let mut f = Fields::default().named(None).unmoved().u32(properties.len() as u32);
        for q in &properties {
            f = f.u32(*q);
        }
        blocks.push((2, f.link(None).u32(data).link(None).u32(0).u32(0).u8(0).0));
        blocks.push((3, shape_data(p)?));
        // Lit, casting a shadow, with specular light; both picture axes repeat.
        blocks.push((4, Fields::default().named(None).u16(1).u32(1).u32(0x8200_0001).u32(0x21).floats([1.0]).u32(3).u32(textures).floats([0.0]).u32(0).floats([4.0, 1.0]).0));
        let mut set = Fields::default().u32(6);
        for path in &p.textures {
            set = if path.is_empty() { set.text("") } else { set.text(&format!(r"textures\{path}")) };
        }
        for _ in p.textures.len()..6 {
            set = set.text("");
        }
        blocks.push((5, set.0));
        blocks.push((6, Fields::default().named(Some(3)).floats([p.shine * 0.5; 3]).floats(p.emissive).floats([5.0 + p.shine * 60.0, p.opacity, 1.0]).0));
        blocks.extend(extra);
        shapes.push(shape);
    }
    let mut root = Fields::default().link(Some(0)).u32(1).u32(1).link(None).unmoved().u32(0).link(None).u32(shapes.len() as u32);
    for s in &shapes {
        root = root.u32(*s);
    }
    blocks[0].1 = root.u32(0).0;

    let mut out = b"Gamebryo File Format, Version 20.2.0.7\n".to_vec();
    let mut head = Fields::default().u32(0x1402_0007).u8(1).u32(11).u32(blocks.len() as u32).u32(34);
    for _ in 0..3 {
        // Three empty texts of the exporter: their length counts the end mark.
        head = head.u8(1).u8(0);
    }
    head = head.u16(TYPES.len() as u16);
    for t in TYPES {
        head = head.text(t);
    }
    for (kind, _) in &blocks {
        head = head.u16(*kind);
    }
    for (_, block) in &blocks {
        head = head.u32(block.len() as u32);
    }
    head = head.u32(STRINGS.len() as u32).u32(STRINGS.iter().map(|s| s.len()).max().unwrap_or(0) as u32);
    for s in STRINGS {
        head = head.text(s);
    }
    out.extend(head.u32(0).0);
    for (_, block) in blocks {
        out.extend(block);
    }
    out.extend(Fields::default().u32(1).u32(0).0);
    Ok(out)
}

#[cfg(test)]
#[path = "codemod_weapon_model/tests.rs"]
mod tests;
