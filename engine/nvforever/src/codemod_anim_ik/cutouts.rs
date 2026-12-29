//! One replacement mesh per list and affected rigid primitive. Render passes all see
//! the same indices. Work in source rest space, independent of pose writes.
use super::*;
use bevy::mesh::{Indices, PrimitiveTopology, VertexAttributeValues};
use fnv_codemod::phase3e::RigCutout;
use nvf_play::photo_mode::PhotoMode;

// Split the remaining polygon at each face. Emit the outside immediately
// and pass only the inside to the next plane. The final inside disappears.
// Barycentric weights let all vertex streams use exactly the same crossings.
#[derive(Clone, Copy)]
struct Point {
    at: Vec3,
    weights: Vec3,
}

type Polygon = Vec<Point>;

fn subtract(mut poly: Polygon, volume: RigCutout, out: &mut Vec<Polygon>) {
    let c = Vec3::from_array(volume.center);
    let h = Vec3::from_array(volume.half_extents);
    let lo = c - h;
    let hi = c + h;
    for axis in 0..3 {
        if poly.iter().all(|v| v.at[axis] < lo[axis]) || poly.iter().all(|v| v.at[axis] > hi[axis]) {
            out.push(poly);
            return;
        }
    }
    for axis in 0..3 {
        for (edge, sign) in [(lo[axis], 1.), (hi[axis], -1.)] {
            let distance = |v: Point| (v.at[axis] - edge) * sign;
            if poly.iter().all(|&v| distance(v) >= 0.) {
                continue;
            }
            let mut inside = Vec::with_capacity(poly.len() + 1);
            let mut outside = Vec::with_capacity(poly.len() + 1);
            let mut a = poly[poly.len() - 1];
            for b in poly {
                let (da, db) = (distance(a), distance(b));
                if (da < 0. && db > 0.) || (db < 0. && da > 0.) {
                    let t = da / (da - db);
                    let mut v = Point { at: a.at.lerp(b.at, t), weights: a.weights.lerp(b.weights, t) };
                    v.at[axis] = edge;
                    inside.push(v);
                    outside.push(v);
                }
                if db >= 0. { inside.push(b); }
                if db <= 0. { outside.push(b); }
                a = b;
            }
            if outside.len() >= 3 { out.push(outside); }
            if inside.len() < 3 { return; }
            poly = inside;
        }
    }
}

struct Extra {
    tri: [usize; 3],
    weights: Vec3,
}

fn extend<const N: usize>(values: &mut Vec<[f32; N]>, extra: &[Extra]) -> Option<()> {
    for v in extra {
        let [a, b, c] = v.tri;
        let w = v.weights;
        let value: [f32; N] = std::array::from_fn(|i| values[a][i]*w.x + values[b][i]*w.y + values[c][i]*w.z);
        if !value.iter().all(|x| x.is_finite()) { return None; }
        values.push(value);
    }
    Some(())
}

enum Change {
    Keep,
    Hide,
    Replace(Box<Mesh>),
}

struct Budget {
    vertices: usize,
    triangles: usize,
    extra: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self { vertices: 120_000, triangles: 240_000, extra: 120_000 }
    }
}

fn clip(mesh: &Mesh, local: Mat4, boxes: &[RigCutout], budget: &mut Budget) -> Option<Change> {
    let VertexAttributeValues::Float32x3(pos) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).ok()? else {
        return None;
    };
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList || mesh.has_morph_targets()
        || mesh.contains_attribute(Mesh::ATTRIBUTE_JOINT_INDEX)
    {
        return Some(Change::Keep);
    }
    let indices = mesh.indices()?;
    budget.vertices = budget.vertices.checked_sub(pos.len())?;
    budget.triangles = budget.triangles.checked_sub(indices.len() / 3)?;
    let points: Vec<_> = pos.iter().map(|p| local.transform_point3(Vec3::from_array(*p))).collect();
    if !points.iter().all(|p| p.is_finite()) { return None; }
    let mut out = Vec::new();
    let mut extra = Vec::new();
    let mut changed = false;
    let mut input = indices.iter();
    while let Some(a) = input.next() {
        let tri = [a, input.next()?, input.next()?];
        if tri.iter().any(|&i| i >= points.len()) { return None; }
        let [a, b, c] = tri.map(|i| points[i]);
        let low = a.min(b).min(c);
        let high = a.max(b).max(c);
        if !boxes.iter().any(|v| {
            let mid = Vec3::from_array(v.center);
            let half = Vec3::from_array(v.half_extents);
            high.cmpge(mid-half).all() && low.cmple(mid+half).all()
        }) {
            out.extend(tri.map(|i| i as u32));
            continue;
        }
        changed = true;
        let mut pieces = vec![vec![
            Point { at: a, weights: Vec3::X },
            Point { at: b, weights: Vec3::Y },
            Point { at: c, weights: Vec3::Z },
        ]];
        for &volume in boxes {
            let mut next = Vec::new();
            for piece in pieces { subtract(piece, volume, &mut next); }
            pieces = next;
        }
        for poly in pieces {
            budget.extra = budget.extra.checked_sub(poly.len())?;
            let base = (pos.len() + extra.len()) as u32;
            for i in 2..poly.len() as u32 {
                out.extend([base, base+i-1, base+i]);
            }
            extra.extend(poly.into_iter().map(|v| Extra { tri, weights: v.weights }));
        }
    }
    if !changed { return Some(Change::Keep); }
    if out.is_empty() { return Some(Change::Hide); }
    let mut result = mesh.clone();
    for (_, stream) in result.attributes_mut() {
        if stream.len() != pos.len() { return None; }
        match stream {
            VertexAttributeValues::Float32x2(v) => extend(v, &extra)?,
            VertexAttributeValues::Float32x3(v) => extend(v, &extra)?,
            VertexAttributeValues::Float32x4(v) => extend(v, &extra)?,
            _ => return None,
        }
    }
    result.insert_indices(Indices::U32(out));
    Some(Change::Replace(Box::new(result)))
}

struct Part {
    parent: usize,
    entity: Entity,
    mesh: Handle<Mesh>,
    visibility: Visibility,
    transform: Mat4,
    // Only NIFs discard CPU vertices on upload. glTF keeps its shared source.
    source: Option<Mesh>,
}

struct CutList {
    node: usize,
    boxes: Vec<RigCutout>,
    // Index in the shared originals and the replacement. None hides the part.
    edits: Vec<(usize, Option<Handle<Mesh>>)>,
}

#[derive(Component, Default)]
pub(super) struct Originals {
    parts: Vec<Part>,
    normal: Option<CutList>,
    // Some with no boxes explicitly draws the uncut rig.
    photo: Option<CutList>,
    // None forces a refresh after replacing the displayed list.
    showing_photo: Option<bool>,
    changed: Vec<usize>,
}

impl Originals {
    pub(super) fn has_source(&self) -> bool {
        !self.parts.is_empty()
    }

    pub(super) fn matches(&self, photo: bool, node: usize, boxes: &[RigCutout]) -> bool {
        let list = if photo { &self.photo } else { &self.normal };
        match list {
            Some(l) => l.node == node && l.boxes == boxes,
            None => !photo && boxes.is_empty(),
        }
    }
}

// Runs after both the mode toggle and the queued edits. A switch only swaps
// handles and visibility, including when the gameplay schedule is paused.
pub(super) fn sync(
    photo: Option<Res<PhotoMode>>,
    mut rigs: Query<(Entity, &mut Originals)>,
    mut meshes: Query<(&mut Mesh3d, &mut Visibility)>,
    mut commands: Commands,
) {
    let on = photo.is_some_and(|p| p.on);
    for (root, mut state) in &mut rigs {
        let use_photo = on && state.photo.is_some();
        if state.showing_photo == Some(use_photo) { continue; }
        let state = &mut *state;
        for i in state.changed.drain(..) {
            let part = &state.parts[i];
            if let Ok((mut mesh, mut visibility)) = meshes.get_mut(part.entity) {
                mesh.0 = part.mesh.clone();
                *visibility = part.visibility;
            }
        }
        let selected = if use_photo { &state.photo } else { &state.normal };
        if let Some(list) = selected {
            for (i, replacement) in &list.edits {
                let Ok((mut mesh, mut visibility)) = meshes.get_mut(state.parts[*i].entity) else { continue };
                if let Some(handle) = replacement {
                    mesh.0 = handle.clone();
                } else {
                    *visibility = Visibility::Hidden;
                }
                state.changed.push(*i);
            }
        }
        state.showing_photo = Some(use_photo);
        if state.normal.is_none() && state.photo.is_none() {
            commands.entity(root).remove::<Originals>();
        }
    }
}

fn originals(
    world: &World, nodes: &BTreeMap<usize, Entity>, is_nif: bool,
    reload: Option<Vec<nvf_assets::nif_spawn::rig::Part>>,
) -> Option<Vec<Part>> {
    let late = reload.is_some();
    let mut sources: HashMap<usize, Vec<Mesh>> = HashMap::new();
    // spawn_parts appends primitives in file order within each parent.
    for part in reload.unwrap_or_default().into_iter().rev() {
        if let Some(parent) = part.parent { sources.entry(parent).or_default().push(part.mesh); }
    }
    let mut parts = Vec::new();
    let meshes = world.resource::<Assets<Mesh>>();
    for (&parent, &entity) in nodes {
        let Some(children) = world.get::<Children>(entity) else { continue };
        for child in children.iter() {
            let Some(mesh) = world.get::<Mesh3d>(child) else { continue };
            if world.get::<bevy::mesh::skinning::SkinnedMesh>(child).is_some()
                || world.get::<bevy::mesh::morph::MeshMorphWeights>(child).is_some()
            {
                continue;
            }
            let source = if late {
                Some(sources.get_mut(&parent)?.pop()?)
            } else if is_nif {
                Some(meshes.get(&mesh.0)?.clone())
            } else {
                None
            };
            parts.push(Part {
                parent, entity: child, mesh: mesh.0.clone(), source,
                visibility: *world.get::<Visibility>(child)?,
                transform: world.get::<Transform>(child)?.to_matrix(),
            });
        }
    }
    if sources.values().any(|m| !m.is_empty()) { return None; }
    Some(parts)
}

fn plan(
    originals: &Originals, meshes: &Assets<Mesh>, frames: &HashMap<usize, Mat4>, boxes: &[RigCutout],
) -> Option<Vec<(usize, Change)>> {
    let mut budget = Budget::default();
    let mut edits = Vec::new();
    for (i, part) in originals.parts.iter().enumerate() {
        let Some(frame) = frames.get(&part.parent) else { continue };
        let mesh = part.source.as_ref().or_else(|| meshes.get(&part.mesh))?;
        let change = clip(mesh, *frame * part.transform, boxes, &mut budget)?;
        if !matches!(change, Change::Keep) { edits.push((i, change)); }
    }
    Some(edits)
}

pub(super) fn queue(
    commands: &mut Commands, rig: &LiveSkinnedRig, photo: bool, node: usize, boxes: Vec<RigCutout>,
    reload: Option<Vec<nvf_assets::nif_spawn::rig::Part>>,
) {
    let root = rig.root;
    let is_nif = rig.tracks.nif.is_some();
    let basis = if is_nif { Mat4::from_quat(nif::basis().conjugate()) } else { Mat4::IDENTITY };
    let nodes = if boxes.is_empty() { BTreeMap::new() } else { rig.node_entities.clone() };
    let mut frames = HashMap::new();
    for &idx in nodes.keys() {
        let mut ancestor = idx;
        let mut transform = Mat4::IDENTITY;
        for _ in 0..nodes.len() {
            if ancestor == node { break; }
            let Some(&Some(parent)) = rig.node_parents.get(&ancestor) else { break };
            let Some(bind) = rig.node_base_transforms.get(&ancestor) else { break };
            transform = bind.to_matrix() * transform;
            ancestor = parent;
        }
        if ancestor == node { frames.insert(idx, basis * transform); }
    }
    // Spawn and all ChildOf links must exist, even for same-callback edits.
    commands.queue(move |world: &mut World| {
        let Ok(mut entity) = world.get_entity_mut(root) else { return };
        let mut state = entity.take::<Originals>().unwrap_or_default();
        if !boxes.is_empty() && !state.has_source() {
            let Some(parts) = originals(world, &nodes, is_nif, reload) else {
                world.entity_mut(root).insert(state);
                warn!("codemod[anim-ik]: missing cutout geometry");
                return;
            };
            state.parts = parts;
        }
        // Build the entire replacement before touching a single visible part.
        let mut edits = Vec::new();
        if !boxes.is_empty() {
            let Some(changes) = plan(&state, world.resource::<Assets<Mesh>>(), &frames, &boxes) else {
                world.entity_mut(root).insert(state);
                warn!("codemod[anim-ik]: cutout mesh unsupported or over budget");
                return;
            };
            let mut meshes = world.resource_mut::<Assets<Mesh>>();
            for (i, change) in changes {
                let replacement = match change {
                    Change::Keep => continue,
                    Change::Hide => None,
                    Change::Replace(mesh) => Some(meshes.add(*mesh)),
                };
                edits.push((i, replacement));
            }
        }
        let list = CutList { node, boxes, edits };
        if photo {
            state.photo = Some(list);
        } else {
            state.normal = (!list.boxes.is_empty()).then_some(list);
        }
        if state.showing_photo == Some(photo) { state.showing_photo = None; }
        world.entity_mut(root).insert(state);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};

    fn panel() -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![
            [-2_f32,-2.,0.], [2.,-2.,0.], [2.,2.,0.], [-2.,2.,0.],
        ]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0_f32,0.], [1.,0.], [1.,1.], [0.,1.]]);
        mesh.insert_indices(Indices::U16(vec![0,1,2,0,2,3]));
        mesh
    }

    fn area(mesh: &Mesh) -> f32 {
        let Some(VertexAttributeValues::Float32x3(p)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
        for (v, t) in p.iter().zip(uv) {
            assert!((v[0] - (t[0]*4.-2.)).abs() < 1e-5 && (v[1] - (t[1]*4.-2.)).abs() < 1e-5);
        }
        let idx: Vec<_> = mesh.indices().unwrap().iter().collect();
        idx.as_chunks::<3>().0.iter().map(|t| {
            let [a,b,c] = [t[0],t[1],t[2]].map(|i| Vec3::from_array(p[i]));
            let twice = (b-a).cross(c-a).z;
            assert!(twice >= -1e-5, "winding reversed");
            twice * 0.5
        }).sum()
    }

    #[test]
    fn a_hole_inside_large_faces_keeps_uvs_winding_and_the_union_of_overlaps() {
        let mesh = panel();
        let a = RigCutout { center: [0.; 3], half_extents: [1.; 3] };
        let b = RigCutout { center: [1., 0., 0.], ..a };
        let Change::Replace(cut) = clip(&mesh, Mat4::IDENTITY, &[a,b], &mut Budget::default()).unwrap()
            else { panic!() };
        assert!((area(&cut) - 10.).abs() < 1e-4);
        assert_eq!(area(&mesh), 16.);
        let mut small = Budget { extra: 1, ..default() };
        assert!(clip(&mesh, Mat4::IDENTITY, &[a], &mut small).is_none());
        let away = Mat4::from_translation(Vec3::Z * 5.);
        assert!(matches!(clip(&mesh, away, &[a], &mut Budget::default()), Some(Change::Keep)));
    }

    const OPENING: RigCutout = RigCutout { center: [0., 0., 8.], half_extents: [1.; 3] };

    fn nif_panel(world: &mut World) -> (LiveSkinnedRig, Entity, Handle<Mesh>) {
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<PhotoMode>();
        let handle = world.resource_mut::<Assets<Mesh>>().add(panel());
        let owner = OwnerScope::new(SessionEpoch(1), "test", InstanceGeneration(1), TierKind::Gameplay);
        let mut rig = super::super::tests::bare_rig(owner);
        rig.tracks.nif = Some(("meshes/panel.nif".into(),
            fnv_codemod::phase3e::NifSelection { root_node: None, joints: None }));
        let mut commands = world.commands();
        rig.root = commands.spawn_empty().id();
        let node = commands.spawn(ChildOf(rig.root)).id();
        rig.node_entities.insert(1, node);
        let local = Transform::from_rotation(nif::basis()) * Transform::from_xyz(0.,0.,8.);
        let child = commands.spawn((ChildOf(node), local, Visibility::Inherited, Mesh3d(handle.clone()))).id();
        (rig, child, handle)
    }

    fn draw(world: &mut World, on: bool) {
        world.flush();
        world.resource_mut::<PhotoMode>().on = on;
        world.run_system_once(sync).unwrap();
    }

    #[test]
    fn nif_axes_same_callback_replacement_and_clear_leave_another_instance_untouched() {
        let mut world = World::new();
        let (rig, child, handle) = nif_panel(&mut world);
        let other = world.commands().spawn(Mesh3d(handle.clone())).id();
        queue(&mut world.commands(), &rig, false, 1, vec![OPENING], None);
        draw(&mut world, false);
        let cut = &world.get::<Mesh3d>(child).unwrap().0;
        assert_ne!(cut, &handle);
        assert!((area(world.resource::<Assets<Mesh>>().get(cut).unwrap())-12.).abs() < 1e-4);
        assert_eq!(world.get::<Mesh3d>(other).unwrap().0, handle);
        let all = RigCutout { half_extents: [4.; 3], ..OPENING };
        queue(&mut world.commands(), &rig, false, 1, vec![all], None);
        draw(&mut world, false);
        assert_eq!(world.get::<Visibility>(child), Some(&Visibility::Hidden));
        queue(&mut world.commands(), &rig, false, 1, vec![], None);
        draw(&mut world, false);
        assert_eq!(world.get::<Visibility>(child), Some(&Visibility::Inherited));
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, handle);
        assert!(world.get::<Originals>(rig.root).is_none());
    }

    #[test]
    fn toggling_without_mod_commands_reuses_both_meshes_and_defaults_to_normal() {
        let mut world = World::new();
        let (rig, child, original) = nif_panel(&mut world);
        queue(&mut world.commands(), &rig, false, 1, vec![OPENING], None);
        draw(&mut world, false);
        let normal = world.get::<Mesh3d>(child).unwrap().0.clone();
        draw(&mut world, true);
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, normal);

        // A later list must still clip the original after NIF upload drops CPU data.
        assert!(world.resource_mut::<Assets<Mesh>>().remove(original.id()).is_some());
        let smaller = RigCutout { half_extents: [0.5; 3], ..OPENING };
        queue(&mut world.commands(), &rig, true, 1, vec![smaller], None);
        draw(&mut world, true);
        let photo = world.get::<Mesh3d>(child).unwrap().0.clone();
        assert!((area(world.resource::<Assets<Mesh>>().get(&photo).unwrap()) - 15.).abs() < 1e-4);
        draw(&mut world, false);
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, normal);
        draw(&mut world, true);
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, photo);
        draw(&mut world, false);
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, normal);
    }

    #[test]
    fn clearing_normal_and_replacing_photo_only_change_the_requested_view() {
        let mut world = World::new();
        let (rig, child, original) = nif_panel(&mut world);
        let all = RigCutout { half_extents: [4.; 3], ..OPENING };
        queue(&mut world.commands(), &rig, false, 1, vec![OPENING], None);
        queue(&mut world.commands(), &rig, true, 1, vec![all], None);
        draw(&mut world, false);
        assert_ne!(world.get::<Mesh3d>(child).unwrap().0, original);
        assert_eq!(world.get::<Visibility>(child), Some(&Visibility::Inherited));
        queue(&mut world.commands(), &rig, false, 1, vec![], None);
        draw(&mut world, false);
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, original);
        draw(&mut world, true);
        assert_eq!(world.get::<Visibility>(child), Some(&Visibility::Hidden));
        queue(&mut world.commands(), &rig, true, 1, vec![], None);
        draw(&mut world, true);
        assert_eq!(world.get::<Visibility>(child), Some(&Visibility::Inherited));
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, original);
    }

    #[test]
    fn empty_photo_list_restores_hidden_parts_and_defers_coop_normal_writes() {
        let mut world = World::new();
        let (rig, child, original) = nif_panel(&mut world);
        world.resource_mut::<PhotoMode>().coop = true;
        let all = RigCutout { half_extents: [4.; 3], ..OPENING };
        queue(&mut world.commands(), &rig, true, 1, vec![], None);
        queue(&mut world.commands(), &rig, false, 1, vec![all], None);
        draw(&mut world, false);
        assert_eq!(world.get::<Visibility>(child), Some(&Visibility::Hidden));
        draw(&mut world, true);
        assert_eq!(world.get::<Visibility>(child), Some(&Visibility::Inherited));
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, original);
        queue(&mut world.commands(), &rig, false, 1, vec![OPENING], None);
        draw(&mut world, true);
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, original);
        draw(&mut world, false);
        let cut = &world.get::<Mesh3d>(child).unwrap().0;
        assert!((area(world.resource::<Assets<Mesh>>().get(cut).unwrap()) - 12.).abs() < 1e-4);
        draw(&mut world, true);
        assert_eq!(world.get::<Mesh3d>(child).unwrap().0, original);
    }
}
