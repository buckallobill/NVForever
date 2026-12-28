//! A cached ride can supply one alternate triangle list per primitive.
//! The original vertex order keeps the rig, morphs, UVs and bounds intact.
use super::*;
use bevy::camera::visibility::RenderLayers;

// Reserve all the normal meshes first. Reduced limits may disable optional
// data, but a valid near mesh later in the scene must still fit.
pub(super) fn finish(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    mut asset: ParsedGltfAsset,
    mut budget: BuildBudget,
) -> ParsedGltfAsset {
    if !root.meshes.iter().any(|m| m.extras.as_ref().is_some_and(|e| e.get("nvfFar20").is_some())) {
        return asset;
    }
    // Include images, skins and every near primitive before allocating any optional copy.
    let limit = budget.limits.max_cpu_staging_bytes
        .min(budget.limits.max_mod_gpu_resident_bytes)
        .min(budget.limits.max_global_gpu_resident_bytes);
    let mut room = limit.saturating_sub(asset.upload_bytes());
    prepare(root, buffers, &mut asset.roots, &mut budget, &mut room);
    asset.total_vertices = budget.vertices;
    asset.total_indices = budget.indices;
    asset
}

impl ParsedGltfAsset {
    pub(crate) fn discard_far_meshes(&mut self) {
        fn discard(nodes: &mut [ParsedGltfNode], vertices: &mut usize, indices: &mut usize) {
            for node in nodes {
                for part in &mut node.primitives {
                    if let Some(mesh) = part.far_mesh.take() {
                        *vertices -= mesh.count_vertices();
                        *indices -= mesh.indices().map_or(0, |ids| ids.len());
                    }
                }
                discard(&mut node.children, vertices, indices);
            }
        }
        discard(&mut self.roots, &mut self.total_vertices, &mut self.total_indices);
    }
}

fn prepare(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    nodes: &mut [ParsedGltfNode],
    budget: &mut BuildBudget,
    room: &mut usize,
) {
    for node in nodes {
        for part in &mut node.primitives {
            if let Some(id) = part.far_accessor.take() {
                // Headlight damage partitions this primitive's original index buffer.
                if part.material_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case("headlight_glass")) {
                    continue;
                }
                part.far_mesh = alternate(root, buffers, id, &part.mesh, budget, room).map(Box::new);
            }
        }
        prepare(root, buffers, &mut node.children, budget, room);
    }
}

fn alternate(
    root: &GltfRoot,
    buffers: &[Cow<'_, [u8]>],
    id: usize,
    mesh: &Mesh,
    budget: &mut BuildBudget,
    bytes_left: &mut usize,
) -> Option<Mesh> {
    let vertices = mesh.count_vertices();
    let room = budget.limits.max_indices.saturating_sub(budget.indices);
    let cap = room.min(mesh.indices()?.len().saturating_sub(1));
    let count = root.accessors.get(id)?.count;
    if count == 0 || count > cap || !count.is_multiple_of(3)
        || vertices > budget.limits.max_vertices.saturating_sub(budget.vertices)
    {
        return None;
    }
    let morph = mesh.morph_targets().map_or(0, |m| std::mem::size_of_val(m.as_slice()));
    if budget.morph_bytes.saturating_add(morph) > budget.limits.max_cpu_staging_bytes.min(64 << 20) {
        return None;
    }
    let full_indices = mesh.indices()?.len() * 4;
    let bytes = estimate_mesh_gpu_bytes(mesh).saturating_sub(full_indices).saturating_add(count * 4);
    if bytes > *bytes_left { return None; }
    let ids = read_indices(root, buffers, id, cap).ok()?;
    if ids.iter().any(|&i| i as usize >= vertices) {
        return None;
    }
    *bytes_left -= bytes;
    budget.vertices += vertices;
    budget.indices += count;
    budget.morph_bytes += morph;
    let mut low = mesh.clone();
    low.insert_indices(Indices::U32(ids));
    Some(low)
}

#[derive(Component)]
pub struct Part {
    root: Entity,
    full: Handle<Mesh>,
    low: Handle<Mesh>,
}

pub(super) fn bind(commands: &mut Commands, root: Entity, entity: Entity, prim: &CachedGltfPrimitive) {
    if let Some(low) = &prim.far_mesh {
        commands.entity(entity).insert(Part { root, full: prim.mesh.clone(), low: low.clone() });
    }
}

/// A view must never decide where a mark lands or which mesh a repair restores.
pub(crate) fn source<'a>(mesh: &'a Mesh3d, part: Option<&'a Part>) -> &'a Handle<Mesh> {
    match part {
        Some(p) if mesh.0 == p.low => &p.full,
        _ => &mesh.0,
    }
}

// Pixels per model metre. Reserve seven metres towards the eye for offsets,
// open doors and extremities. Inflate for perspective away from the optical axis.
fn density(camera: &Camera, projection: &Projection, eye: &GlobalTransform, root: &GlobalTransform) -> f32 {
    let Some(size) = camera.physical_viewport_size() else { return f32::INFINITY };
    let scale = root.to_scale_rotation_translation().0.abs().max_element();
    let height = size.y as f32;
    if !scale.is_finite() || scale <= 0. || height <= 0. {
        return f32::INFINITY;
    }
    match projection {
        Projection::Perspective(p) => {
            let offset = (root.translation() - eye.translation()) / scale;
            let z = eye.forward().as_vec3().dot(offset);
            if z <= 7. {
                return f32::INFINITY;
            }
            let focal = height / (2. * (p.fov * 0.5).tan());
            focal * (offset.length() / z).max(1.) / (z - 7.)
        }
        Projection::Orthographic(p) => height * scale / p.area.height(),
        _ => f32::INFINITY,
    }
}

fn use_low(density: f32, was_low: bool) -> bool {
    density.is_finite() && density > 0. && density <= if was_low { 18. } else { 15. }
}

#[allow(clippy::type_complexity)]
pub(crate) fn select(
    cameras: Query<(&Camera, &Projection, &GlobalTransform, Option<&RenderLayers>), With<Camera3d>>,
    roots: Query<&GlobalTransform>,
    mut parts: Query<(&Part, &mut Mesh3d, Option<&RenderLayers>)>,
) {
    let world = RenderLayers::default();
    for (part, mut drawn, layers) in &mut parts {
        let was_low = drawn.0 == part.low;
        if !was_low && drawn.0 != part.full {
            continue; // A per-instance replacement (e.g. a dent) owns this primitive.
        }
        let mut peak = 0.0_f32;
        if let Ok(root) = roots.get(part.root) {
            for (cam, proj, eye, mask) in &cameras {
                if cam.is_active && mask.unwrap_or(&world).intersects(layers.unwrap_or(&world)) {
                    let projected = density(cam, proj, eye, root);
                    if !projected.is_finite() || projected <= 0. {
                        peak = f32::INFINITY;
                        break;
                    }
                    peak = peak.max(projected);
                }
            }
        }
        let low = use_low(peak, was_low);
        if low != was_low {
            drawn.0 = if low { part.low.clone() } else { part.full.clone() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_thresholds_keep_the_previous_choice_in_between() {
        assert!(use_low(15., false));
        assert!(!use_low(16., false));
        assert!(use_low(16., true));
        assert!(!use_low(18.1, true));
        assert!(!use_low(0., true));
        assert!(!use_low(f32::NAN, true));
    }

    #[test]
    fn far_source_keeps_per_instance_replacements() {
        let mut meshes = Assets::<Mesh>::default();
        let mut make = || meshes.add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()));
        let part = Part { root: Entity::PLACEHOLDER, full: make(), low: make() };
        let damaged = Mesh3d(make());
        assert_eq!(source(&Mesh3d(part.low.clone()), Some(&part)), &part.full);
        assert_eq!(source(&damaged, Some(&part)), &damaged.0);
        assert_eq!(source(&damaged, None), &damaged.0);
    }

    #[test]
    fn far_selection_follows_the_closest_view_and_leaves_replacements_alone() {
        let mut app = App::new();
        app.add_systems(Update, select);
        let mut meshes = Assets::<Mesh>::default();
        let mut make = || meshes.add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()));
        let (full, low, dent) = (make(), make(), make());
        let root = app.world_mut().spawn(GlobalTransform::from_translation(Vec3::NEG_Z * 200.)).id();
        let part = app.world_mut().spawn((
            Part { root, full: full.clone(), low: low.clone() }, Mesh3d(full.clone()),
        )).id();
        let camera = |z: f32| (
            Camera3d::default(),
            Camera {
                viewport: Some(bevy::camera::Viewport {
                    physical_size: UVec2::new(1920, 1080), ..default()
                }),
                ..default()
            },
            GlobalTransform::from_translation(Vec3::Z * z),
        );
        let wide = app.world_mut().spawn(camera(0.)).id();
        let drawn = |app: &App| app.world().get::<Mesh3d>(part).unwrap().0.clone();
        app.update();
        assert_eq!(drawn(&app), low);
        let close = app.world_mut().spawn(camera(-190.)).id();
        app.update();
        assert_eq!(drawn(&app), full);
        app.world_mut().despawn(close);
        app.world_mut().entity_mut(part).insert(Mesh3d(dent.clone()));
        app.update();
        assert_eq!(drawn(&app), dent);
        app.world_mut().entity_mut(part).insert(Mesh3d(full.clone()));
        app.update();
        assert_eq!(drawn(&app), low);
        app.world_mut().despawn(wide);
        app.update();
        assert_eq!(drawn(&app), full);
    }

    #[test]
    fn far_indices_are_optional_bounded_and_charged() {
        let bytes = super::super::tests::build_minimal_glb([0.; 3]);
        let (json, bin) = split_glb_chunks(&bytes).unwrap();
        let mut doc: serde_json::Value = serde_json::from_slice(json).unwrap();
        let mut data = bin.unwrap()[..42].to_vec();
        data.extend_from_within(36..42);
        doc["buffers"][0] = serde_json::json!({"uri":"part.bin", "byteLength":48});
        doc["bufferViews"][1]["byteLength"] = 12.into();
        doc["accessors"][1]["count"] = 6.into();
        doc["accessors"].as_array_mut().unwrap().push(serde_json::json!({"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}));
        doc["meshes"][0]["extras"] = serde_json::json!({"nvfFar20":[2]});
        let parse = |d: &serde_json::Value, limits: &CodeModAssetBudget| {
            parse_gltf_bytes_with_budget(&serde_json::to_vec(d).unwrap(), false, "assets", None, limits,
                &|_, _| Ok(data.clone())).unwrap()
        };
        let mut limits = CodeModAssetBudget::standard();
        let both = parse(&doc, &limits);
        assert_eq!((both.total_vertices, both.total_indices), (6, 9));
        let prim = &both.roots[0].primitives[0];
        assert_eq!(prim.mesh.indices().unwrap().len(), 6);
        assert_eq!(prim.far_mesh.as_ref().unwrap().indices().unwrap().len(), 3);
        limits.max_indices = 8;
        let full = parse(&doc, &limits);
        assert!(full.roots[0].primitives[0].far_mesh.is_none());
        assert!(full.upload_bytes() < both.upload_bytes());
        let mut slim = parse(&doc, &CodeModAssetBudget::standard());
        slim.discard_far_meshes();
        assert_eq!((slim.total_vertices, slim.total_indices, slim.upload_bytes()),
            (full.total_vertices, full.total_indices, full.upload_bytes()));
        limits = CodeModAssetBudget::standard();
        limits.max_cpu_staging_bytes = full.upload_bytes();
        assert_eq!(parse(&doc, &limits).upload_bytes(), full.upload_bytes());
        limits = CodeModAssetBudget::standard();
        limits.max_mod_gpu_resident_bytes = full.upload_bytes();
        assert_eq!(parse(&doc, &limits).upload_bytes(), full.upload_bytes());
        limits = CodeModAssetBudget::standard();
        let mut lens = doc.clone();
        lens["materials"][0]["name"] = "headlight_glass".into();
        assert!(parse(&lens, &limits).roots[0].primitives[0].far_mesh.is_none());
        // A second instance must get its full geometry before any far copy.
        let mut twin = doc.clone();
        twin["nodes"] = serde_json::json!([{"mesh":0}, {"mesh":0}]);
        twin["scenes"][0]["nodes"] = serde_json::json!([0, 1]);
        limits.max_vertices = 6;
        let pair = parse(&twin, &limits);
        assert_eq!((pair.total_vertices, pair.total_indices), (6, 12));
        assert!(pair.roots.iter().all(|n| n.primitives[0].far_mesh.is_none()));
        for slot in [serde_json::Value::Null, 999.into(), 0.into(), 1.into()] {
            doc["meshes"][0]["extras"]["nvfFar20"][0] = slot;
            assert!(parse(&doc, &limits).roots[0].primitives[0].far_mesh.is_none());
        }
    }
}
