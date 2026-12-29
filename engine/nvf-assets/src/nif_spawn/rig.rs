//! Rigid NIF import only. Pose, ownership and lifetime remain with the caller.
use super::*;
use crate::texture::{self, SolidTexels, TextureUsage};
use std::collections::{BTreeMap, HashSet};

pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_OBJECTS: usize = 512;
const MAX_JOINTS: usize = 128;
const MAX_PARTS: usize = 192;
const MAX_VERTICES: usize = 120_000;
const MAX_TRIANGLES: usize = 240_000;
const MAX_TEXTURES: usize = 64;
const MAX_PRIVATE: usize = 32 * 1024 * 1024;

/// Native Z-up locals, in parent-first order. Only named, selected nodes
/// are exported. The other nodes still carry their bind transform.
pub struct Node {
    pub block: usize,
    pub parent: Option<usize>,
    pub local: Transform,
}

pub struct Part {
    pub parent: Option<usize>,
    pub local: Transform,
    pub mesh: Mesh,
    pub material: NifMaterial,
}

pub struct Prepared {
    pub nodes: Vec<Node>,
    pub names: BTreeMap<String, usize>,
    pub parts: Vec<Part>,
    pub bounds: (Vec3, Vec3),
}

/// No ECS changes during preparation. A failed import drops private handles.
pub fn prepare(
    bytes: &[u8],
    root: Option<&str>,
    joints: Option<&[String]>,
    data: &GameData,
    stores: (&mut TextureCache, &mut Assets<Image>, Option<&CompressedImageFormatSupport>),
    package: impl FnMut(&str, usize) -> Result<Option<Vec<u8>>, String>,
) -> Result<Prepared, String> {
    let (textures, images, formats) = stores;
    crate::guard::guarded(|| {
        let mut source = RigTextures {
            game: StoreTextures { textures, data, images, formats },
            package,
            private: HashMap::new(),
            checked: HashSet::new(),
            bytes_left: MAX_PRIVATE,
            error: None,
        };
        let rig = decode(bytes, root, joints, &data.schema, &mut source)?;
        source.error.map_or(Ok(rig), Err)
    })
}

fn named_root(objects: &[SceneObject], name: &str) -> Result<usize, String> {
    let mut found = objects.iter().filter(|o| o.is_node && o.name.as_deref() == Some(name));
    let root = found.next().ok_or_else(|| format!("no NIF root node {name:?}"))?;
    if found.next().is_some() {
        return Err(format!("ambiguous NIF root node {name:?}"));
    }
    Ok(root.block)
}

fn check_texture(raw: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Ok(());
    }
    if raw.len() > 240 || raw.contains("..") || raw.contains([':', '<', '>', '"', '|', '?', '*'])
        || raw.chars().any(char::is_control)
        || raw.split(['/', '\\']).any(|s| s.is_empty() || s.ends_with([' ', '.']))
    {
        return Err("unsafe NIF texture path".into());
    }
    Ok(())
}

// Validate untrusted rotations before converting them to a unit quaternion.
fn rigid_transform(t: &NifTransform) -> Result<Transform, String> {
    let m = Mat3::from_cols_array(&t.rotation).transpose();
    if !m.is_finite() || !(0.98..=1.02).contains(&m.determinant())
        || [m.x_axis, m.y_axis, m.z_axis].iter().any(|a| !(0.98..=1.02).contains(&a.length_squared()))
    {
        return Err("invalid NIF rotation".into());
    }
    let x = m.x_axis.normalize();
    let z = x.cross(m.y_axis).normalize();
    let basis = Mat3::from_cols(x, z.cross(x), z);
    Ok(Transform {
        translation: Vec3::from_array(t.translation),
        rotation: Quat::from_mat3(&basis).normalize(),
        scale: Vec3::splat(t.scale),
    })
}

fn check_material(p: &Props) -> Result<(), String> {
    let values = [p.material_alpha, p.glossiness, p.emissive_mult, p.refraction,
        Some(p.fire_period), p.env.as_ref().map(|e| e.scale)];
    if values.into_iter().flatten().chain(p.emissive.into_iter().flatten()).any(|v| !v.is_finite())
        || p.falloff.as_ref().is_some_and(|f| !f.params.is_finite())
    {
        return Err("non-finite NIF material".into());
    }
    Ok(())
}

pub(crate) fn decode(
    bytes: &[u8], root: Option<&str>, joints: Option<&[String]>,
    schema: &fnv_nif::Schema, source: &mut impl TextureSource,
) -> Result<Prepared, String> {
    if bytes.len() > MAX_BYTES {
        return Err("NIF exceeds 4 MiB".into());
    }
    let file = NifFile::parse_rigid(bytes).map_err(|e| e.to_string())?;
    // Skip animation, physics and other unrelated payloads, even in the
    // selected subtree. Keep indices intact for the shared material reader.
    let mut dec = Decoded { blocks: Vec::new(), lineage: Vec::new() };
    for (i, b) in file.blocks.iter().enumerate() {
        let lineage = schema.block(&b.type_name).map(|d| d.lineage.clone()).unwrap_or_default();
        let scene = lineage.iter().any(|ty| matches!(ty.as_str(),
            "NiNode" | "NiTriBasedGeom" | "NiTriBasedGeomData" | "NiProperty"
            | "NiSourceTexture" | "BSShaderTextureSet" | "NiPSysMeshEmitter"));
        let record = if scene {
            file.decode_block(schema, bytes, i)
        } else {
            Err(fnv_nif::BlockStatus::Unknown)
        };
        if record.as_ref().is_ok_and(|s| {
            s.refs("properties").is_some_and(|r| r.len() > 32)
                || s.list("textures").is_some_and(|r| r.len() > 16)
                || s.refs("children").is_some_and(|r| r.len() > MAX_OBJECTS)
        }) {
            return Err(format!("too many links or texture slots in NIF block {i}"));
        }
        dec.blocks.push(record);
        dec.lineage.push(lineage);
    }
    let mut objects = scene_objects(&file, &dec);
    let selected = root.map(|n| named_root(&objects, n)).transpose()?;
    // shape_props also walks upward. A selected subtree must not inherit
    // hidden ancestors' textures or material flags outside the selection.
    if let Some(block) = selected {
        if let Some(node) = objects.iter_mut().find(|o| o.block == block) {
            node.parent = None;
        }
    }
    let by_block: HashMap<_, _> = objects.iter().map(|o| (o.block, o)).collect();
    let roots = match selected {
        Some(b) => vec![b],
        None => file.footer.roots.iter().filter_map(|&b| usize::try_from(b).ok()).collect(),
    };
    let mut open: Vec<_> = roots.into_iter().rev().map(|b| (b, None, Transform::IDENTITY, false, 1)).collect();
    let emitters = crate::particles::emitter_mesh_blocks(&dec);
    let shaded = shaded_model(&file, &dec);
    let mut rig = Prepared {
        nodes: Vec::new(), names: BTreeMap::new(), parts: Vec::new(),
        bounds: (Vec3::MAX, Vec3::MIN),
    };
    let mut seen = HashSet::new();
    let mut names = HashSet::new();
    let mut textures = HashSet::new();
    let (mut vertices, mut triangles) = (0, 0);
    while let Some((block, parent, above, hidden, depth)) = open.pop() {
        let Some(&o) = by_block.get(&block) else {
            if dec.is_a(block, "NiNode") || dec.is_a(block, "NiTriBasedGeom") {
                return Err(format!("unreadable NIF scene block {block}"));
            }
            continue; // Lights, particles and other non-geometry children.
        };
        if !seen.insert(block) || o.parent != parent {
            return Err(format!("cycle or shared NIF child at block {block}"));
        }
        if seen.len() > MAX_OBJECTS || depth > 64 {
            return Err("NIF exceeds 512 objects or depth 64".into());
        }
        let record = dec.get(block as i32).ok_or_else(|| format!("bad NIF block {block}"))?;
        let local = if Some(block) == selected { Transform::IDENTITY } else { rigid_transform(&o.transform)? };
        let world = above * local;
        if !world.rotation.is_finite() || !world.translation.is_finite()
            || world.translation.abs().max_element() > 100_000.
            || !(0.00001..=1000.).contains(&world.scale.x)
        {
            return Err(format!("invalid NIF transform at block {block}"));
        }
        let hidden = hidden || record.int("flags").unwrap_or(0) & 1 != 0
            || is_editor_marker(o.name.as_deref().and_then(|n| n.get(..12))) || emitters.contains(&block);
        if o.is_node {
            rig.nodes.push(Node { block, parent, local });
            if let Some(name) = o.name.as_ref().filter(|n| !n.is_empty())
                .filter(|n| joints.is_none_or(|list| list.contains(n)))
            {
                if name.len() > 96 || name.trim() != name || name.chars().any(char::is_control)
                    || !names.insert(name.to_ascii_lowercase())
                {
                    return Err(format!("invalid or ambiguous NIF joint {name:?}"));
                }
                if names.len() > MAX_JOINTS {
                    return Err("more than 128 NIF joints, select fewer nodes".into());
                }
                rig.names.insert(name.clone(), block);
            }
            if open.len() + o.children.len() > MAX_OBJECTS {
                return Err("too many NIF child links".into());
            }
            open.extend(o.children.iter().rev().map(|&b| (b, Some(block), world, hidden, depth + 1)));
            continue;
        }
        if hidden {
            continue;
        }
        let props = shape_props(&file, &dec, o, &by_block);
        if props.is_helper(shaded) {
            continue;
        }
        check_material(&props)?;
        if record.block_ref("skin_instance").is_some_and(|r| r >= 0) {
            return Err(format!("skinned NIF shape {block} requires a skeleton"));
        }
        for path in props.textures.iter().chain(props.glow.iter()).filter(|p| !p.is_empty()) {
            check_texture(path)?;
            textures.insert(fnv_vfs::texture_path(path));
            if textures.len() > MAX_TEXTURES {
                return Err("more than 64 NIF texture paths".into());
            }
        }
        let data = record.block_ref("data").and_then(|r| dec.get(r))
            .ok_or_else(|| format!("missing geometry for NIF shape {block}"))?;
        let (mut mesh, count, stored) = build_mesh(data)
            .map_err(|e| format!("invalid NIF geometry {block}: {e:?}"))?
            .ok_or_else(|| format!("empty NIF geometry {block}"))?;
        vertices += mesh.count_vertices();
        triangles += count;
        if rig.parts.len() >= MAX_PARTS || vertices > MAX_VERTICES || triangles > MAX_TRIANGLES {
            return Err("NIF exceeds 192 parts, 120000 vertices or 240000 triangles".into());
        }
        if mesh.indices().is_none_or(|i| i.len() != count * 3) {
            return Err(format!("invalid NIF indices at block {block}"));
        }
        let (material, missing) = shape_material_with(
            &props, &mut mesh, source, Tangents::Stored(&stored, crate::tangents::Shapes::Models),
        );
        if let Some(path) = missing {
            warn!("NIF rig shape {block}: missing diffuse {path:?}");
        }
        finite_mesh(&mesh).map_err(|e| format!("invalid NIF mesh {block}: {e:?}"))?;
        let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else {
            return Err(format!("missing positions at NIF block {block}"));
        };
        for p in points {
            let v = world.transform_point(Vec3::from_array(*p));
            if !v.is_finite() || v.abs().max_element() > 100_000. {
                return Err(format!("NIF bounds out of range at block {block}"));
            }
            rig.bounds = (rig.bounds.0.min(v), rig.bounds.1.max(v));
        }
        rig.parts.push(Part { parent, local, mesh, material });
    }
    for name in joints.unwrap_or_default() {
        if !rig.names.contains_key(name) {
            return Err(format!("no joint {name:?} in selected NIF tree"));
        }
    }
    if rig.parts.is_empty() {
        return Err("no visible rigid triangles in selected NIF tree".into());
    }
    Ok(rig)
}

// Private overrides use the same DDS decoder but never enter the game's
// path-keyed caches. A second mod may supply another image at the same path.
struct PrivateImage {
    handle: Handle<Image>,
    unmasked: bool,
    mask: bool,
    opaque: bool,
    solid: SolidTexels,
}

type Key = (String, TextureUsage, bool);

struct RigTextures<'a, F> {
    game: StoreTextures<'a>,
    package: F,
    private: HashMap<Key, PrivateImage>,
    checked: HashSet<Key>,
    bytes_left: usize,
    error: Option<String>,
}

impl<F: FnMut(&str, usize) -> Result<Option<Vec<u8>>, String>> RigTextures<'_, F> {
    fn load(&mut self, raw: &str, usage: TextureUsage) -> Option<(Handle<Image>, bool)> {
        let (file, cube) = texture::split_cube(raw);
        let key = (fnv_vfs::texture_path(file), usage, cube);
        if self.error.is_some() {
            return None;
        }
        if self.checked.insert(key.clone()) {
            let path = format!("assets/{}", key.0.replace('\\', "/"));
            if self.checked.len() > MAX_TEXTURES {
                self.error = Some("more than 64 NIF texture roles".into());
                return None;
            }
            let private = match (self.package)(&path, self.bytes_left) {
                Ok(bytes) => bytes,
                Err(reason) => {
                    self.error = Some(reason);
                    return None;
                }
            };
            if let Some(bytes) = private {
                let (image, unmasked) = match texture::rig_dds(&bytes, usage, cube, self.game.formats) {
                    Ok(d) => d,
                    Err(e) => {
                        self.error = Some(format!("package texture {path}: {e}"));
                        return None;
                    }
                };
                let cost = bytes.len().max(image.data.as_ref().map_or(0, Vec::len));
                let Some(left) = self.bytes_left.checked_sub(cost) else {
                    self.error = Some("private NIF textures exceed 32 MiB".into());
                    return None;
                };
                self.bytes_left = left;
                let diffuse = usage == TextureUsage::Color && !cube;
                self.private.insert(key.clone(), PrivateImage {
                    handle: self.game.images.add(image),
                    unmasked,
                    mask: diffuse && texture::alpha_shares(&bytes).is_some_and(|a| a.is_mask()),
                    opaque: diffuse && texture::alpha_all_opaque(&bytes).unwrap_or(false),
                    solid: if diffuse { texture::alpha_solidity(&bytes).unwrap_or(SolidTexels::None) }
                        else { SolidTexels::None },
                });
            }
        }
        if let Some(p) = self.private.get(&key) {
            return Some((p.handle.clone(), p.unmasked));
        }
        if usage == TextureUsage::Normal {
            self.game.normal(raw)
        } else {
            self.game.texture(raw, usage == TextureUsage::Color).map(|h| (h, false))
        }
    }

    fn diffuse(&self, raw: &str) -> Option<&PrivateImage> {
        self.private.get(&(fnv_vfs::texture_path(raw), TextureUsage::Color, false))
    }
}

impl<F: FnMut(&str, usize) -> Result<Option<Vec<u8>>, String>> TextureSource for RigTextures<'_, F> {
    fn texture(&mut self, path: &str, srgb: bool) -> Option<Handle<Image>> {
        self.load(path, if srgb { TextureUsage::Color } else { TextureUsage::Linear }).map(|p| p.0)
    }
    fn normal(&mut self, path: &str) -> Option<(Handle<Image>, bool)> {
        self.load(path, TextureUsage::Normal)
    }
    fn lacks_alpha(&self, h: &Handle<Image>) -> bool {
        self.game.lacks_alpha(h)
    }
    fn alpha_is_mask(&self, path: &str) -> bool {
        self.diffuse(path).map_or_else(|| self.game.alpha_is_mask(path), |p| p.mask)
    }
    fn alpha_is_opaque(&self, path: &str) -> bool {
        self.diffuse(path).map_or_else(|| self.game.alpha_is_opaque(path), |p| p.opaque)
    }
    fn solid_texels(&self, path: &str) -> SolidTexels {
        self.diffuse(path).map_or_else(|| self.game.solid_texels(path), |p| p.solid)
    }
    fn resolve(&self, path: &str) -> String {
        if self.diffuse(path).is_some() { fnv_vfs::texture_path(path) } else { self.game.resolve(path) }
    }
    fn pbr_set(&mut self, path: &str) -> Option<crate::authored::PbrSet> {
        if self.diffuse(path).is_some() { None } else { self.game.pbr_set(path) }
    }
    fn authored_on(&self) -> bool {
        self.game.authored_on()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_degenerate_rotations_and_nonfinite_shader_inputs() {
        assert!(rigid_transform(&NifTransform::IDENTITY).is_ok());
        for rotation in [[0.; 9], [f32::NAN; 9], [f32::MAX; 9]] {
            assert!(rigid_transform(&NifTransform { rotation, ..NifTransform::IDENTITY }).is_err());
        }
        assert!(check_material(&Props::default()).is_ok());
        for bad in [
            Props { emissive: Some([0., f32::NAN, 0.]), ..Default::default() },
            Props { glossiness: Some(f32::INFINITY), ..Default::default() },
            Props { refraction: Some(f32::NEG_INFINITY), ..Default::default() },
        ] {
            assert!(check_material(&bad).is_err());
        }
    }

    #[test]
    fn package_samplers_never_get_a_traversal_or_absolute_path() {
        for bad in ["../a.dds", r"textures\..\b.dds", r"C:\textures\a.dds", "//server/a.dds",
                    "textures/a.dds:stream", "textures/./a.dds", "a\0b.dds", "foo//bar.dds"] {
            assert!(check_texture(bad).is_err(), "{bad:?}");
        }
        assert!(check_texture(r"textures\parts\panel_n.dds").is_ok());
    }
}
