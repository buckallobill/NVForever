//! Binding and publication for ordinary unskinned reference draws.

use super::{
    attribute, gen, mesh_positions, Sheet, Affine3A, Aabb, Bone, ClothRig, DynamicSkinnedMeshBounds,
    Frustum, Link, LinkKind, PrimitiveTopology, Rig, SkinnedMesh, SkinnedMeshInverseBindposes,
    Sphere, State, VertexAttributeValues, MAX_JOINTS, RANGE,
};
use bevy::prelude::*;
use std::sync::Arc;
use nvf_assets::model::{PlacedCloth, PlacedClothCandidate, PreparedShape};

pub(super) struct Binding {
    mesh: Handle<Mesh>,
    binds: Handle<SkinnedMeshInverseBindposes>,
    rig: Rig,
    rest: Vec<Vec3>,
    cap: f32,
    cap_limit: f32,
    normal_weight: f32,
    normals: Vec<Vec3>,
    to_model: Affine3A,
}

pub(super) struct Motion {
    rest: Vec<Vec3>,
    cap: f32,
    cap_limit: f32,
    normal_weight: f32,
    normals: Vec<Vec3>,
    to_model: Affine3A,
    to_mesh: Affine3A,
    pub source_bounds: Aabb,
}

pub(super) fn in_view(
    bounds: &Aabb,
    root: Affine3A,
    eye: Option<Vec3>,
    frustum: Option<&Frustum>,
) -> Option<f32> {
    let center = root.transform_point3(bounds.center.into());
    let scale = root.matrix3.x_axis.length().max(root.matrix3.y_axis.length()).max(root.matrix3.z_axis.length());
    let radius = bounds.half_extents.length() * scale * 1.17;
    let distance = eye.map_or(0.0, |eye| eye.distance(center));
    (distance <= RANGE && frustum.is_none_or(|f| f.intersects_sphere(&Sphere { center: center.into(), radius }, true)))
        .then_some(distance)
}

fn model_points(mesh: &Mesh, shape: &PreparedShape) -> Option<Vec<Vec3>> {
    (mesh.count_vertices() <= 4096).then_some(())?;
    Some(mesh_positions(mesh)?.into_iter().map(|p| shape.transform.transform_point3(p)).collect())
}

pub(super) fn make_binding(
    candidate: &PlacedClothCandidate,
    sheet: &Sheet,
    meshes: &mut Assets<Mesh>,
    binds: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Result<Binding, &'static str> {
    let shape = &candidate.model.shapes[candidate.shape];
    let mesh = shape.cpu.as_deref().ok_or("missing placed CPU mesh")?;
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList
        || attribute(mesh, Mesh::ATTRIBUTE_JOINT_INDEX).is_some()
    {
        return Err("unsupported placed draw topology or skin");
    }
    let to_model = shape.transform;
    let to_mesh = to_model.inverse();
    if !to_mesh.to_cols_array().iter().all(|v| v.is_finite()) {
        return Err("invalid placed shape transform");
    }
    let points = model_points(mesh, shape).ok_or("missing or oversized placed geometry")?;
    let indices = mesh.indices().filter(|i| (3..=24_576).contains(&i.len()) && i.len().is_multiple_of(3))
        .ok_or("missing or oversized placed topology")?;
    let indices: Vec<_> = indices.iter().collect();
    if indices.iter().any(|&i| i >= points.len()) || !indices.as_chunks::<3>().0.iter().any(|t| {
        (points[t[1]] - points[t[0]]).cross(points[t[2]] - points[t[0]]).length_squared() > 1.0
    }) {
        return Err("degenerate placed topology");
    }
    let rod = match candidate.kind {
        PlacedCloth::Banner if candidate.model.shapes.len() == 2 => {
            let other = &candidate.model.shapes[1 - candidate.shape];
            Some(model_points(other.cpu.as_deref().ok_or("missing rod mesh")?, other).ok_or("invalid rod geometry")?)
        }
        PlacedCloth::Banner => return Err("expected cloth and rod"),
        _ => None,
    };
    let panel = gen::placed(candidate.kind, &points, rod.as_deref(), sheet).ok_or("unsupported placed cloth panel")?;
    let g = panel.generated;
    if g.bones.len() >= MAX_JOINTS {
        return Err("placed joint limit");
    }

    let rest: Vec<_> = std::iter::once(Vec3::ZERO)
        .chain(g.bones.iter().map(|b| to_mesh.transform_point3(b.rest.translation.into())))
        .collect();
    let rests: Vec<_> = rest.iter().copied().map(Affine3A::from_translation).collect();
    let mut bones = vec![Bone::driven()];
    for (i, b) in g.bones.iter().enumerate() {
        let parent = b.parent.map_or(0, |p| p + 1);
        bones.push(Bone {
            parent: Some(parent),
            rest_local: Affine3A::from_translation(rest[i + 1] - rest[parent]),
            driven: false,
            dynamic: b.dynamic,
            inv_mass: if b.dynamic { 1.0 } else { 0.0 },
            damping: sheet.damping,
            wind: sheet.wind,
            radius: 0.0,
            collide_body: false,
            collide_ground: false,
        });
    }
    let mut links: Vec<_> = g.joints.iter().map(|&(a, b)| Link {
        a: a + 1, b: b + 1,
        kind: LinkKind::Joint { off: rest[a + 1] - rest[b + 1], swing: sheet.swing, k: sheet.stiffness },
    }).collect();
    links.extend(g.ties.iter().map(|&(a, b)| Link {
        a: a + 1, b: b + 1,
        kind: LinkKind::Spring { rest: 0.0, slack: sheet.tie_slack, k: sheet.tie_stiffness },
    }));

    let mut replacement = mesh.clone();
    let joint_indices: Vec<_> = g.weights.iter().map(|w| w.map(|(i, _)| i)).collect();
    let joint_weights: Vec<_> = g.weights.iter().map(|w| w.map(|(_, w)| w)).collect();
    replacement.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(joint_indices));
    replacement.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, VertexAttributeValues::Float32x4(joint_weights));
    let replacement = replacement.with_generated_skinned_mesh_bounds().map_err(|_| "unsupported placed skinned bounds")?;
    let ibps: Vec<_> = rests.iter().map(|b| Mat4::from(b.inverse())).collect();
    Ok(Binding {
        mesh: meshes.add(replacement),
        binds: binds.add(SkinnedMeshInverseBindposes::from(ibps)),
        rig: Rig::new(bones, links, &rests),
        rest,
        cap: panel.cap,
        cap_limit: sheet.cap_limit,
        normal_weight: sheet.normal_weight,
        normals: panel.normals,
        to_model,
    })
}

pub(super) fn instantiate(
    commands: &mut Commands,
    entity: Entity,
    binding: &Binding,
    root: Affine3A,
    source_mesh: &Mesh3d,
    source_bounds: Aabb,
    label: String,
) -> ClothRig {
    // The draw keeps its ordinary transform and owner. The rigid joint is
    // coincident with it and has an identity inverse bind.
    let baseline = commands.spawn((Transform::IDENTITY, GlobalTransform::from(root), ChildOf(entity))).id();
    let mut entities = vec![baseline];
    for &at in binding.rest.iter().skip(1) {
        entities.push(commands.spawn((
            Transform::from_translation(at),
            GlobalTransform::from(root * Affine3A::from_translation(at)),
            Name::new("Placed cloth joint"),
            ChildOf(baseline),
        )).id());
    }
    commands.entity(entity).insert((
        Mesh3d(binding.mesh.clone()),
        SkinnedMesh { inverse_bindposes: binding.binds.clone(), joints: entities.clone() },
        DynamicSkinnedMeshBounds,
    ));
    ClothRig {
        root: baseline,
        made: (1..entities.len()).collect(),
        entities,
        rig: binding.rig.clone(),
        state: State::default(),
        nodes: Arc::default(),
        capsules: Vec::new(),
        bone_r: Vec::new(),
        last_root: None,
        held_at: None,
        source_mesh: source_mesh.clone(),
        source_skin: None,
        drawn_mesh: binding.mesh.id(),
        drawn_binds: binding.binds.id(),
        blowups: 0,
        label,
        job: None,
        placed: Some(Motion {
            rest: binding.rest.clone(),
            cap: binding.cap,
            cap_limit: binding.cap_limit,
            normal_weight: binding.normal_weight,
            normals: binding.normals.clone(),
            to_model: binding.to_model,
            to_mesh: binding.to_model.inverse(),
            source_bounds,
        }),
    }
}

/// Limit translation before skinning. A normalized blend of translations of
/// length <= cap is also limited to cap, including along the support fade.
fn displacement(delta: Vec3, normal: Option<Vec3>, cap: f32, weight: f32) -> Vec3 {
    let delta = normal.map_or(delta, |n| n * (weight * delta.dot(n)) + delta * (1.0 - weight));
    delta.clamp_length_max(cap)
}

impl Motion {
    pub fn draw_pose(&self, i: usize, solved: Affine3A, root: Affine3A) -> Affine3A {
        let rest = self.rest[i];
        let delta = self.to_model.transform_vector3(Vec3::from(solved.translation) - rest);
        let normal = self.normals.get(i - 1).copied();
        let offset = self.to_mesh.transform_vector3(displacement(delta, normal, self.cap, self.normal_weight));
        let offset = if normal.is_some() {
            // Scaled references still keep the visible surface close to fixed collision.
            let world_length = root.transform_vector3(offset).length();
            offset * (self.cap_limit / world_length.max(self.cap_limit))
        } else {
            offset
        };
        Affine3A::from_translation(rest + offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloth::tests::sheet_profile;
    use crate::cloth::{wind, ClothPlugin, Env, WindField};
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::Indices;
    use nvf_assets::model::PreparedModel;

    const GRID: usize = 9;

    fn sheet(vertex: impl Fn(usize, usize) -> Vec3) -> Vec<Vec3> {
        (0..GRID).flat_map(|z| (0..GRID).map(move |x| (x, z))).map(|(x, z)| vertex(x, z)).collect()
    }

    fn held(panel: &gen::PlacedPanel, x: usize, z: usize) -> bool {
        panel.generated.weights[z * GRID + x][0] == (0, 1.0)
    }

    #[test]
    fn tent_panel_pins_ridge_hem_and_frame_and_caps_the_skinned_motion() {
        let points = sheet(|x, z| Vec3::new(x as f32 * 20.0, 0.0, z as f32 * 20.0));
        let panel = gen::placed(PlacedCloth::Tent, &points, None, &sheet_profile()).unwrap();
        for i in 0..GRID {
            assert!(held(&panel, i, 0) && held(&panel, i, GRID - 1));
            assert!(held(&panel, 0, i) && held(&panel, GRID - 1, i));
        }
        assert!(!held(&panel, 4, 4));
        assert_eq!(panel.cap, 4.0);

        let mut cpu = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        cpu.insert_attribute(Mesh::ATTRIBUTE_POSITION, points.iter().map(|p| p.to_array()).collect::<Vec<_>>());
        let mut indices = Vec::new();
        for z in 0..GRID - 1 {
            for x in 0..GRID - 1 {
                let i = (z * GRID + x) as u32;
                let upper = i + GRID as u32;
                indices.extend([i, i + 1, upper, upper, i + 1, upper + 1]);
            }
        }
        cpu.insert_indices(Indices::U32(indices));
        let model = Arc::new(PreparedModel {
            shapes: vec![PreparedShape {
                mesh: Handle::default(),
                material: Handle::default(),
                transform: Affine3A::IDENTITY,
                name: None,
                ancestors: Vec::new(),
                node: None,
                own: Affine3A::IDENTITY,
                cpu: Some(Arc::new(cpu)),
                segments: Vec::new(),
                external_emittance: false,
                look: nvf_assets::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
                missing_diffuse: None,
                block: 0,
            }],
            ..default()
        });

        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
            .add_plugins(ClothPlugin { enabled: false });
        let world = app.world_mut();
        let cell = world.spawn(nvf_play::RenderCell::Exterior { world: 1, x: 0, y: 0 }).id();
        let mut paths = nvf_assets::data::ClothPaths::default();
        paths.placed.insert("tent.nif".into(), PlacedCloth::Tent);
        assert!(PlacedClothCandidate::new(None, "tent.nif", &model, 0, cell).is_none());
        let candidate = PlacedClothCandidate::new(Some(&paths), "tent.nif", &model, 0, cell).unwrap();
        let mut meshes = Assets::default();
        let mut binds = Assets::default();
        let binding = make_binding(&candidate, &sheet_profile(), &mut meshes, &mut binds).unwrap();

        let source_mesh = Mesh3d(model.shapes[0].mesh.clone());
        let bounds = Aabb::from_min_max(Vec3::ZERO, Vec3::new(160.0, 0.0, 160.0));
        let draw = world.spawn((source_mesh.clone(), bounds, ChildOf(cell))).id();
        let mut commands = world.commands();
        let mut rig = instantiate(&mut commands, draw, &binding, Affine3A::IDENTITY, &source_mesh, bounds, "synthetic panel".into());
        let joints = rig.entities.clone();
        let motion = rig.placed.as_ref().unwrap();
        let max_wind = Env {
            gravity: Vec3::ZERO, wind: Vec3::Y * 80.0, capsules: &[], bone_r: &[], ground: None,
            scale: 1.0, iterations: 4, min_fps: 100.0, max_substeps: 4,
        };
        let mut moved = false;
        let driven = vec![Affine3A::IDENTITY; binding.rest.len()];
        for _ in 0..120 {
            assert!(!rig.state.step(&rig.rig, &driven, &max_wind, 1.0 / 60.0));
            let mut offsets = vec![Vec3::ZERO];
            for (i, &solved) in rig.state.world.iter().enumerate().skip(1) {
                let pose = motion.draw_pose(i, solved, Affine3A::IDENTITY);
                offsets.push(Vec3::from(pose.translation) - binding.rest[i]);
            }
            for weights in &panel.generated.weights {
                let offset: Vec3 = weights.iter().map(|&(i, w)| offsets[usize::from(i)] * w).sum();
                assert!(offset.length() <= panel.cap + 1e-4);
                if weights[0] == (0, 1.0) {
                    assert_eq!(offset, Vec3::ZERO);
                }
                moved |= offset.length() > 0.1;
            }
        }
        assert!(moved);
        commands.entity(draw).insert(rig);
        world.flush();
        // Turning cloth off puts every draw back.
        crate::cloth::set_enabled(app.world_mut(), true);
        crate::cloth::set_enabled(app.world_mut(), false);
        assert_eq!(app.world().get::<Mesh3d>(draw).unwrap().0, source_mesh.0);
        assert!(app.world().get::<SkinnedMesh>(draw).is_none());
        assert!(app.world().get::<DynamicSkinnedMeshBounds>(draw).is_none());
        assert!(joints.into_iter().all(|e| app.world().get_entity(e).is_err()));
    }

    #[test]
    fn banner_checks_the_rod_against_the_cloth_top_in_model_space() {
        let points = sheet(|x, z| Vec3::new(x as f32 * 20.0, 0.0, z as f32 * 20.0 - 80.0));
        let rod = [Vec3::new(0.0, 0.0, 78.0), Vec3::new(160.0, 0.0, 82.0)];
        let panel = gen::placed(PlacedCloth::Banner, &points, Some(&rod), &sheet_profile()).unwrap();
        assert!((0..GRID).all(|x| held(&panel, x, GRID - 1)));
        assert!(!held(&panel, 4, 0));
        let misplaced = rod.map(|p| p - Vec3::Z * 80.0);
        assert!(gen::placed(PlacedCloth::Banner, &points, Some(&misplaced), &sheet_profile()).is_none());
    }

    #[test]
    fn static_flag_selects_the_straighter_pole_edge_and_refuses_a_tie() {
        let flat = sheet(|x, z| Vec3::new(x as f32 * 30.0, 0.0, z as f32 * 10.0));
        assert!(gen::placed(PlacedCloth::Flag, &flat, None, &sheet_profile()).is_none());
        let wavy = sheet(|x, z| {
            let wave = if x == 0 { 0.0 } else { (z as f32 - 4.0) * 3.0 };
            Vec3::new(x as f32 * 30.0, wave, z as f32 * 10.0)
        });
        let panel = gen::placed(PlacedCloth::Flag, &wavy, None, &sheet_profile()).unwrap();
        assert!((0..GRID).all(|z| held(&panel, 0, z) && !held(&panel, GRID - 1, z)));
        let mirrored: Vec<_> = wavy.iter().map(|p| Vec3::new(-p.x, p.y, p.z)).collect();
        let panel = gen::placed(PlacedCloth::Flag, &mirrored, None, &sheet_profile()).unwrap();
        assert!((0..GRID).all(|z| held(&panel, 0, z) && !held(&panel, GRID - 1, z)));
    }

    #[test]
    fn inside_weather_is_calm_even_at_maximum_strength() {
        let mut sky = crate::sky::SkyState::default();
        sky.weather.wind_speed = u8::MAX;
        let field = Some(WindField {
            acceleration: 20.0, min_breeze: 0.2, gust_base: 1.0, gust_amplitude: 0.5,
            gust_frequency: std::f32::consts::FRAC_PI_2, mod_frequency: 0.0,
            mod_phase: std::f32::consts::FRAC_PI_2, subtle: 0.2, medium: 0.6, high: 1.0,
        });
        assert_eq!(wind(Some(&sky), 1.0, None), Vec3::ZERO);
        assert!((wind(Some(&sky), 1.0, field).length() - 30.0).abs() < 1e-4);
        sky.weather.wind_speed = 0;
        assert!((wind(Some(&sky), 0.0, field).length() - 4.0).abs() < 1e-4);
        sky.interior = Some(fnv_world::lighting::CellLighting::default());
        assert_eq!(wind(Some(&sky), 1.0, field), Vec3::ZERO);
    }
}
