//! Marks: small pictures on a model's surface.
//!
//! A mark is drawn on the model's own triangles under it, vertex for vertex and with their bone
//! weights, so it bends exactly as they do; the shader cuts it to its square. All marks of a part
//! from the same pictures are one mesh. Parts of one model may move on their own, so each has its own.

use std::collections::HashMap;

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, RenderPipelineDescriptor, SpecializedMeshPipelineError};
use bevy::shader::ShaderRef;
use nvf_play::codemod_p2a::fnv_codemod::surface::Mark;

use super::cut::{Cut, INSIDE};
use super::rest::{triangles, Vertices};

/// Embedded by [`super::embed`].
pub(super) const SHADER: &str = "embedded://nvforever/surface_mark.wesl";

pub(super) type MarkMaterial = ExtendedMaterial<StandardMaterial, MarkExt>;

/// The pictures of a mark.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Art {
    pub sheet: String,
    pub relief: Option<String>,
    pub orm: Option<String>,
    /// The mark is this and not a cell of the sheet.
    pub cut: Option<Cut>,
    /// Drawn with its part's own material ([`super::ink_on`]), not with a [`MarkMaterial`].
    pub painted: bool,
}

impl From<&Mark> for Art {
    fn from(mark: &Mark) -> Self {
        Self { sheet: mark.sheet.clone(), relief: mark.normal_map.clone(), orm: mark.orm.clone(), cut: Cut::of(mark), painted: mark.painted }
    }
}

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
#[bind_group_data(MarkKey)]
pub(crate) struct MarkExt {
    #[texture(100)]
    #[sampler(101)]
    sheet: Option<Handle<Image>>,
    #[texture(102)]
    relief: Option<Handle<Image>>,
    #[texture(103)]
    orm: Option<Handle<Image>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct MarkKey {
    relief: bool,
    orm: bool,
}

impl From<&MarkExt> for MarkKey {
    fn from(ext: &MarkExt) -> Self {
        Self { relief: ext.relief.is_some(), orm: ext.orm.is_some() }
    }
}

impl MaterialExtension for MarkExt {
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _: &MeshVertexBufferLayoutRef,
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(fragment) = &mut descriptor.fragment {
            let MarkKey { relief, orm } = key.bind_group_data;
            fragment.shader_defs.extend(relief.then(|| "NVF_MARK_RELIEF".into()));
            fragment.shader_defs.extend(orm.then(|| "NVF_MARK_ORM".into()));
        }
        Ok(())
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    // The surface under it is in the depth and the shadows already.
    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }
}

pub(super) fn plugin(app: &mut App) {
    app.add_plugins(MaterialPlugin::<MarkMaterial>::default());
    app.add_systems(Update, warm_marks);
}

// [design] Keep these tiny stand-ins alive for the ID-only specialization queue.
// No entity, mark, mod file or save state is created.
struct Samples {
    meshes: [Handle<Mesh>; 2],
    materials: Vec<Handle<MarkMaterial>>,
    queued: bool,
}

fn warm_marks(
    launch: Option<Res<nvf_play::codemods::Launch>>,
    cache: Option<ResMut<crate::codemod_gltf_pbr::CodemodAssetCache>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<MarkMaterial>>,
    mut images: ResMut<Assets<Image>>,
    room: Res<super::Room>,
    (mut samples, mut wanted): (Local<Option<Samples>>, Local<bool>),
) {
    if samples.as_ref().is_some_and(|s| s.queued) {
        return;
    }
    if let Some(launch) = launch.filter(|l| l.is_changed()) {
        *wanted = launch.uses_surface_materials();
    }
    let Some(mut cache) = cache.filter(|_| *wanted) else { return };
    // Not before the first model of a mod is there: the shaders depend on how the player's view
    // is drawn, and the main menu's can differ from the game's.
    if cache.entries.is_empty() {
        return;
    }
    let Some(queue) = cache.bypass_change_detection().prewarm.as_mut() else { return };
    let set = samples.get_or_insert_with(|| {
        if room.get() == 0 {
            room.set(super::Room::ASKED);
        }
        let pixel = images.add(Image::default());
        let mut variants = Vec::new();
        for relief in [false, true] {
            for orm in [false, true] {
                variants.push(materials.add(material(pixel.clone(), relief.then(|| pixel.clone()), orm.then(|| pixel.clone()))));
            }
        }
        Samples { meshes: [false, true].map(|skin| meshes.add(sample_mesh(skin))), materials: variants, queued: false }
    });
    let ids: Vec<_> = set.materials.iter().map(|m| m.id().untyped()).collect();
    set.queued = queue.marks(set.meshes.each_ref().map(Handle::id), &ids);
}

/// The vertex layout of a non-painted patch. Painted ink uses the underlying part's shader.
fn sample_mesh(skin: bool) -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0; 3]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0; 4]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0; 2]; 3])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, vec![[1.0; 2]; 3])
        .with_inserted_indices(Indices::U32(vec![0, 1, 2]));
    if skin {
        mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 3]));
        mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; 3]);
    }
    mesh
}

pub(super) fn material(sheet: Handle<Image>, relief: Option<Handle<Image>>, orm: Option<Handle<Image>>) -> MarkMaterial {
    MarkMaterial {
        base: StandardMaterial { alpha_mode: AlphaMode::Blend, perceptual_roughness: 0.7, depth_bias: 1.0, ..default() },
        extension: MarkExt { sheet: Some(sheet), relief, orm },
    }
}

/// How far a mark reaches off its plane, in its own size: over the bend of the surface, not to
/// what lies behind it [design].
const DEPTH: f32 = 0.5;
/// A triangle takes a mark when it faces its way by at least this cosine [design].
const FACING: f32 = 0.2;

/// The mark's right and up on the surface.
fn axes(mark: &Mark) -> (Vec3, Vec3, Vec3) {
    let n = Vec3::from(mark.normal).normalize_or(Vec3::Y);
    let up = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let right = up.cross(n).normalize();
    let turn = Quat::from_axis_angle(n, mark.angle);
    (turn * right, turn * n.cross(right), n)
}

/// The mesh of `marks`, all of one [`Art`], on a part, or none when they miss it. `lift` is how
/// far it stands off the surface, in rest units.
///
/// A painted mark's keeps the part's own texture layouts and tangents, and has its place in the
/// mark and its strength in the vertex colour, each with 1 added: the shader divides them out of
/// the base colour, which vertex colours are multiplied into.
pub(super) fn patch<'m>(mesh: &Mesh, rest: Mat4, art: &Art, marks: impl Iterator<Item = &'m Mark>, lift: f32) -> Option<Mesh> {
    let vertices = Vertices::of(mesh)?;
    let normals = mesh.attribute(Mesh::ATTRIBUTE_NORMAL)?.as_float3().filter(|n| n.len() == vertices.at.len())?;
    let at: Vec<Vec3> = vertices.at.iter().map(|p| rest.transform_point3(Vec3::from(*p))).collect();
    let to_mesh = lift / rest.transform_vector3(Vec3::X).length().max(1e-9);
    let mut taken: Vec<usize> = Vec::new();
    let (mut uv, mut size, mut color, mut indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for mark in marks.filter(|m| m.strength > 0.0) {
        let (right, up, n) = axes(mark);
        let middle = Vec3::from(mark.at);
        let (grid, column_row, side) = if art.cut.is_some() { ([1, 1], [0, 0], mark.size / INSIDE) } else { (mark.grid, mark.cell, mark.size) };
        let cell = [1.0 / f32::from(grid[0]), 1.0 / f32::from(grid[1])];
        let corner = [f32::from(column_row[0]) * cell[0], f32::from(column_row[1]) * cell[1], mark.strength, 1.0];
        // Right, down and out of the surface, the mark's square being 0 to 1.
        let local = |i: usize| {
            let d = (at[i] - middle) / side;
            Vec3::new(d.dot(right) + 0.5, 0.5 - d.dot(up), d.dot(n))
        };
        let mut own: HashMap<usize, u32> = HashMap::new();
        for triangle in triangles(mesh, at.len()) {
            let corners = triangle.map(local);
            let low = corners[0].min(corners[1]).min(corners[2]);
            let high = corners[0].max(corners[1]).max(corners[2]);
            if low.max_element() > 1.0 || low.z > DEPTH || high.x < 0.0 || high.y < 0.0 || high.z < -DEPTH {
                continue;
            }
            let [a, b, c] = triangle.map(|i| at[i]);
            if (b - a).cross(c - a).normalize_or_zero().dot(n) < FACING {
                continue;
            }
            for (i, corner_at) in triangle.into_iter().zip(corners) {
                indices.push(*own.entry(i).or_insert_with(|| {
                    taken.push(i);
                    uv.push([corner_at.x, corner_at.y]);
                    size.push(cell);
                    color.push(if art.painted { [corner_at.x + 1.0, corner_at.y + 1.0, mark.strength + 1.0, 1.0] } else { corner });
                    taken.len() as u32 - 1
                }));
            }
        }
    }
    if indices.is_empty() {
        return None;
    }
    let place = |&i: &usize| (Vec3::from(vertices.at[i]) + Vec3::from(normals[i]).normalize_or_zero() * to_mesh).to_array();
    let mut out = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD)
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, taken.iter().map(place).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, taken.iter().map(|&i| normals[i]).collect::<Vec<_>>())
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, color)
        .with_inserted_indices(Indices::U32(indices));
    if art.painted {
        for layout in [Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_UV_1] {
            if let Some(VertexAttributeValues::Float32x2(own)) = mesh.attribute(layout).filter(|own| own.len() == at.len()) {
                out.insert_attribute(layout, taken.iter().map(|&i| own[i]).collect::<Vec<_>>());
            }
        }
        if let Some(VertexAttributeValues::Float32x4(own)) = mesh.attribute(Mesh::ATTRIBUTE_TANGENT).filter(|own| own.len() == at.len()) {
            out.insert_attribute(Mesh::ATTRIBUTE_TANGENT, taken.iter().map(|&i| own[i]).collect::<Vec<_>>());
        }
    } else {
        out.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
        out.insert_attribute(Mesh::ATTRIBUTE_UV_1, size);
    }
    if let Some((joints, weights)) = vertices.skin {
        out.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(taken.iter().map(|&i| joints[i]).collect()));
        out.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, taken.iter().map(|&i| weights[i]).collect::<Vec<_>>());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sheet of 1x1 squares in the XY plane facing +Z, from 0 to `side`, on bone `x % 2`.
    fn sheet(side: u32) -> Mesh {
        let row = side + 1;
        let at: Vec<[f32; 3]> = (0..row * row).map(|i| [(i % row) as f32, (i / row) as f32, 0.0]).collect();
        let indices = (0..side * side).flat_map(|i| {
            let a = i / side * row + i % side;
            [a, a + 1, a + row, a + 1, a + row + 1, a + row]
        });
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; at.len()])
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4((0..row * row).map(|i| [(i % row % 2) as u16, 0, 0, 0]).collect()))
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; at.len()])
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, at)
            .with_inserted_indices(Indices::U32(indices.collect()))
    }

    fn mark(x: f32, y: f32, size: f32) -> Mark {
        Mark { id: 1, sheet: "assets/m.png".into(), grid: [4, 2], cell: [3, 1], at: [x, y, 0.0], normal: [0.0, 0.0, 1.0], angle: 0.0, size, strength: 0.5, normal_map: None, orm: None, parts: Vec::new(), area: None, background: None, tint: None, brightness: 1.0, painted: false }
    }

    fn of(mark: &Mark, rest: Mat4, lift: f32) -> Option<Mesh> {
        patch(&sheet(8), rest, &Art::from(mark), std::iter::once(mark), lift)
    }

    #[test]
    fn warm_layouts_match_real_marks_with_and_without_joints() {
        for skin in [false, true] {
            let mut part = sheet(3);
            if !skin {
                part.remove_attribute(Mesh::ATTRIBUTE_JOINT_INDEX);
                part.remove_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT);
            }
            let m = mark(1.5, 1.5, 1.0);
            let real = patch(&part, Mat4::IDENTITY, &Art::from(&m), std::iter::once(&m), 0.0).unwrap();
            let layout = |mesh: &Mesh| mesh.attributes().map(|(a, _)| (a.id, a.format)).collect::<Vec<_>>();
            assert_eq!(layout(&sample_mesh(skin)), layout(&real));
        }
    }

    #[test]
    fn a_painted_mark_keeps_the_parts_layout_and_brings_its_own_in_the_colour() {
        let mut part = sheet(8);
        let layout: Vec<[f32; 2]> = (0..81).map(|i| [i as f32, 0.5]).collect();
        part.insert_attribute(Mesh::ATTRIBUTE_UV_0, layout);
        let m = Mark { grid: [1, 1], cell: [0, 0], painted: true, size: INSIDE, ..mark(3.5, 3.5, 0.0) };
        let patch = patch(&part, Mat4::IDENTITY, &Art::from(&m), std::iter::once(&m), 0.0).expect("patch");
        let (at, uv, color) = (floats::<3>(&patch, Mesh::ATTRIBUTE_POSITION), floats::<2>(&patch, Mesh::ATTRIBUTE_UV_0), floats::<4>(&patch, Mesh::ATTRIBUTE_COLOR));
        assert!(patch.attribute(Mesh::ATTRIBUTE_UV_1).is_none(), "the part has none");
        for ((at, uv), color) in at.iter().zip(&uv).zip(&color).filter(|((p, _), _)| (3.0..=4.0).contains(&p[0]) && (3.0..=4.0).contains(&p[1])) {
            assert_eq!(uv[0], at[1] * 9.0 + at[0]);
            assert!((color[0] - (at[0] - 2.0)).abs() < 1e-5 && (color[1] - (5.0 - at[1])).abs() < 1e-5, "{at:?} {color:?}");
            assert_eq!((color[2], color[3]), (1.5, 1.0));
        }
    }

    fn floats<const N: usize>(mesh: &Mesh, what: bevy::mesh::MeshVertexAttribute) -> Vec<[f32; N]> {
        let values = mesh.attribute(what).expect("attribute");
        let all: Vec<f32> = values.get_bytes().as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        all.as_chunks::<N>().0.to_vec()
    }

    #[test]
    fn a_mark_takes_the_triangles_under_it_with_their_bones_and_its_own_cell() {
        let patch = of(&mark(3.5, 3.5, 0.5), Mat4::IDENTITY, 0.01).expect("patch");
        // One square of the sheet: two triangles, four corners.
        assert_eq!(patch.indices().map(Indices::len), Some(6));
        let at = floats::<3>(&patch, Mesh::ATTRIBUTE_POSITION);
        assert_eq!(at.len(), 4);
        assert!(at.iter().all(|p| (p[2] - 0.01).abs() < 1e-6));
        // The square is twice the mark, so its corners lie half a mark outside.
        let uv = floats::<2>(&patch, Mesh::ATTRIBUTE_UV_0);
        assert!(uv.iter().flatten().all(|v| (v + 0.5).abs() < 1e-5 || (v - 1.5).abs() < 1e-5), "{uv:?}");
        assert_eq!(floats::<4>(&patch, Mesh::ATTRIBUTE_COLOR)[0], [0.75, 0.5, 0.5, 1.0]);
        assert_eq!(floats::<2>(&patch, Mesh::ATTRIBUTE_UV_1)[0], [0.25, 0.5]);
        let Some(VertexAttributeValues::Uint16x4(joints)) = patch.attribute(Mesh::ATTRIBUTE_JOINT_INDEX) else { panic!("joints") };
        assert!(joints.iter().zip(&at).all(|(j, p)| u32::from(j[0]) == p[0] as u32 % 2));
    }

    #[test]
    fn the_picture_stands_upright_and_turns_with_the_angle() {
        let mut m = mark(4.0, 4.0, 2.0);
        let top_left = |m: &Mark| {
            let patch = of(m, Mat4::IDENTITY, 0.0).expect("patch");
            let (at, uv) = (floats::<3>(&patch, Mesh::ATTRIBUTE_POSITION), floats::<2>(&patch, Mesh::ATTRIBUTE_UV_0));
            at.iter().zip(&uv).find(|(_, uv)| uv[0].abs() < 1e-4 && uv[1].abs() < 1e-4).map(|(p, _)| [p[0], p[1]]).expect("corner")
        };
        assert_eq!(top_left(&m), [3.0, 5.0]);
        m.angle = std::f32::consts::FRAC_PI_2;
        assert_eq!(top_left(&m), [3.0, 3.0]);
    }

    #[test]
    fn a_mark_leaves_out_what_faces_away_and_what_is_behind() {
        let mut m = mark(4.0, 4.0, 1.0);
        m.normal = [0.0, 0.0, -1.0];
        assert!(of(&m, Mat4::IDENTITY, 0.0).is_none());
        m.normal = [0.0, 0.0, 1.0];
        m.at[2] = 0.8;
        assert!(of(&m, Mat4::IDENTITY, 0.0).is_none());
        // The same place through a part whose own units are ten to one.
        m.at = [40.0, 40.0, 0.0];
        m.size = 5.0;
        let far = of(&m, Mat4::from_scale(Vec3::splat(10.0)), 0.1).expect("scaled");
        assert!(floats::<3>(&far, Mesh::ATTRIBUTE_POSITION).iter().all(|p| (p[2] - 0.01).abs() < 1e-6));
    }
}
