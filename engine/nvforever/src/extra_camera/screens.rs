//! Camera pictures on parts of the mods' own objects (`camera-screens@0.4.0`, `vfx.show_camera`):
//! mirrors, reversing cameras, monitors. The cameras are the ones JIP's extra cameras use and
//! share their limit.
//!
//! The part itself is left as it is and only hidden: a copy of its mesh beside it, with its
//! picture coordinates laid flat over its face, shows the picture. So paint, dents and dirt never
//! meet the picture, and switching off is showing the part again. Nothing runs while no mod shows
//! a camera [design].

use super::{camera_bundle, same_fog, target_image, ExtraCameraState, ExtraCameraTag, MainCamQuery};
use crate::codemod_gltf::GltfMaterialName;
use crate::codemod_vehicles::CodemodVehiclesRenderState;
use crate::codemod_vfx::CodemodVfxState;
use bevy::camera::primitives::{Frustum, Sphere};
use bevy::ecs::system::SystemParam;
use bevy::light::NotShadowCaster;
use bevy::mesh::VertexAttributeValues;
use bevy::pbr::DistanceFog;
use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2a::{CameraScreen, CameraView};
use fnv_game::nvse_jip14::EXTRA_CAMERA_MAX;
use nvf_play::codemod_p2a::{fnv_codemod, Phase2aBridge};
use nvf_play::PlayerCamera;
use std::collections::BTreeMap;

/// Before the scripts' extra cameras (`EXTRA_CAMERA_BASE_ORDER` and down) [design].
const BASE_ORDER: isize = -20;

type Key = (OwnerScope, HandleToken, CameraScreen);

struct Live {
    root: Entity,
    /// The part whose place the picture has taken, and how it was shown.
    part: Entity,
    was: Visibility,
    picture: Entity,
    camera: Entity,
    view: CameraView,
    /// The middle of the screen, the way it faces (both in the part's space) and its size.
    face: Face,
}

#[derive(Resource, Default)]
pub(crate) struct ObjectScreens {
    live: BTreeMap<Key, Live>,
}

/// A mesh's flat face, in its own space.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Face {
    middle: Vec3,
    normal: Vec3,
    radius: f32,
}

fn triangles(mesh: &Mesh) -> Option<Vec<[usize; 3]>> {
    let count = mesh.count_vertices();
    let list: Vec<usize> = match mesh.indices() {
        Some(indices) => indices.iter().collect(),
        None => (0..count).collect(),
    };
    list.iter().all(|&i| i < count).then(|| list.as_chunks::<3>().0.to_vec())
}

/// `mesh` with its picture laid flat over its face: upright along `up` (the mesh's space), its
/// left edge at the left of someone looking at the face, or at the right with `flip`.
fn screen_mesh(mesh: &Mesh, up: Vec3, flip: bool) -> Option<(Mesh, Face)> {
    let VertexAttributeValues::Float32x3(at) = mesh.try_attribute(Mesh::ATTRIBUTE_POSITION).ok()? else { return None };
    let at: Vec<Vec3> = at.iter().map(|p| Vec3::from(*p)).collect();
    let mut normal = Vec3::ZERO;
    let mut sides = Vec3::ZERO;
    let authored = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(VertexAttributeValues::Float32x3(n)) => Some(n),
        _ => None,
    };
    for [a, b, c] in triangles(mesh)? {
        let by_area = (at[b] - at[a]).cross(at[c] - at[a]);
        sides += by_area;
        if let Some(n) = authored {
            normal += Vec3::from(n[a]) * by_area.length();
        }
    }
    // The drawn normals say which side is the front; a glass may be wound either way.
    let normal = normal.try_normalize().or_else(|| sides.try_normalize())?;
    let right = up.cross(normal).try_normalize()?;
    let up = normal.cross(right);
    let across: Vec<Vec2> = at.iter().map(|p| Vec2::new(p.dot(right), p.dot(up))).collect();
    let (low, high) = across.iter().fold((Vec2::INFINITY, Vec2::NEG_INFINITY), |(l, h), p| (l.min(*p), h.max(*p)));
    let size = high - low;
    if !size.is_finite() || size.min_element() <= 0.0 {
        return None;
    }
    let uv: Vec<[f32; 2]> = across
        .iter()
        .map(|p| {
            let t = (*p - low) / size;
            [if flip { 1.0 - t.x } else { t.x }, 1.0 - t.y]
        })
        .collect();
    let deep = at.iter().map(|p| p.dot(normal)).sum::<f32>() / at.len() as f32;
    let middle = right * (low.x + high.x) * 0.5 + up * (low.y + high.y) * 0.5 + normal * deep;
    let radius = at.iter().map(|p| p.distance(middle)).fold(0.0, f32::max);
    let mut out = mesh.clone();
    out.insert_attribute(Mesh::ATTRIBUTE_UV_0, uv);
    Some((out, Face { middle, normal, radius }))
}

/// Where the camera is: carried by the screen, turned with the object. `axes` is the turn from
/// the object's own axes to the drawn root's.
fn camera_place(view: &CameraView, root: &GlobalTransform, axes: Quat, middle: Vec3) -> Option<Transform> {
    let turn = root.to_scale_rotation_translation().1 * axes;
    let of = |v: [f32; 3]| turn * nvf_play::space::to_bevy(v);
    let place = Transform::from_translation(middle + of(view.offset)).looking_to(Dir3::new(of(view.direction)).ok()?, Dir3::new(of(view.up)).ok()?);
    place.is_finite().then_some(place)
}

/// Whether the player's view can see the screen's face.
fn looked_at(place: &GlobalTransform, face: &Face, eye: &GlobalTransform, sight: Option<&Frustum>) -> bool {
    let middle = place.transform_point(face.middle);
    let normal = place.affine().inverse().matrix3.transpose() * face.normal;
    if normal.dot(eye.translation() - middle) <= 0.0 {
        return false;
    }
    let scale = place.to_scale_rotation_translation().0.abs().max_element();
    // The view's bounds are last frame's: some room for a turn.
    let sphere = Sphere { center: middle.into(), radius: face.radius * scale * 1.5 };
    sight.is_none_or(|f| f.intersects_sphere(&sphere, false))
}

type Parts<'w, 's> =
    Query<'w, 's, (&'static Mesh3d, Option<&'static GltfMaterialName>, &'static ChildOf, &'static Visibility), Without<ExtraCameraTag>>;

#[derive(SystemParam)]
pub(super) struct Objects<'w, 's> {
    vehicles: Option<Res<'w, CodemodVehiclesRenderState>>,
    meshes: Option<Res<'w, CodemodVfxState>>,
    children: Query<'w, 's, &'static Children>,
    names: Query<'w, 's, &'static Name>,
    parts: Parts<'w, 's>,
    places: Query<'w, 's, &'static GlobalTransform, Without<ExtraCameraTag>>,
    shown: Query<'w, 's, &'static InheritedVisibility>,
}

impl Objects<'_, '_> {
    /// The object's drawn root and the turn from its own axes to the root's.
    fn root(&self, token: HandleToken) -> Option<(Entity, Quat)> {
        if let Some(v) = self.vehicles.as_deref().and_then(|v| v.get_rendered(token)) {
            return Some((v.root, v.model_rot.conjugate()));
        }
        Some((self.meshes.as_deref()?.mesh_root_by_token(token)?, Quat::IDENTITY))
    }

    fn find(&self, root: Entity, screen: &CameraScreen) -> Option<Entity> {
        let material = |e: Entity| match &screen.material {
            None => true,
            Some(want) => self.parts.get(e).is_ok_and(|p| p.1.is_some_and(|m| m.0 == *want)),
        };
        let mut all = std::iter::once(root).chain(self.children.iter_descendants(root));
        match &screen.node {
            None => all.find(|&e| self.parts.contains(e) && material(e)),
            Some(name) => {
                let node = all.find(|&e| self.names.get(e).is_ok_and(|n| n.as_str() == name))?;
                self.children.get(node).ok()?.iter().find(|&e| self.parts.contains(e) && material(e))
            }
        }
    }
}

type LiveCameras<'w, 's> = Query<
    'w,
    's,
    (&'static mut Camera, &'static mut Projection, &'static mut DistanceFog, &'static mut Transform, &'static mut GlobalTransform),
    (With<ExtraCameraTag>, Without<PlayerCamera>),
>;

fn take_down(live: Live, commands: &mut Commands) {
    commands.entity(live.camera).try_despawn();
    commands.entity(live.picture).try_despawn();
    commands.entity(live.part).try_insert(live.was);
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn sync(
    bridge: Option<Res<Phase2aBridge>>,
    scripted: Res<ExtraCameraState>,
    mut screens: ResMut<ObjectScreens>,
    mut commands: Commands,
    objects: Objects,
    main: MainCamQuery,
    eyes: Query<(&GlobalTransform, Option<&Frustum>), (With<PlayerCamera>, Without<ExtraCameraTag>)>,
    mut cameras: LiveCameras,
    meshes: Option<ResMut<Assets<Mesh>>>,
    images: Option<ResMut<Assets<Image>>>,
    materials: Option<ResMut<Assets<StandardMaterial>>>,
) {
    let Some(bridge) = bridge else { return };
    let wanted = bridge.camera_screens();
    if wanted.is_empty() && screens.live.is_empty() {
        return;
    }
    let (Some(mut meshes), Some(mut images), Some(mut materials)) = (meshes, images, materials) else { return };
    let room = EXTRA_CAMERA_MAX.saturating_sub(scripted.active.len());
    let live = &mut screens.live;

    // Gone: switched off, changed in a way that needs a new picture, or its object rebuilt.
    let gone: Vec<Key> = live
        .iter()
        .filter(|(key, l)| {
            let same = wanted.get(*key).is_some_and(|v| (v.width, v.height, v.flip, v.up) == (l.view.width, l.view.height, l.view.flip, l.view.up));
            !same || objects.root(key.1).map(|(root, _)| root) != Some(l.root) || !objects.parts.contains(l.part) || !objects.parts.contains(l.picture)
        })
        .map(|(key, _)| key.clone())
        .chain(live.keys().skip(room).cloned())
        .collect();
    // The parts put back are read again next frame, as they were.
    let settled = gone.is_empty();
    for key in gone {
        if let Some(l) = live.remove(&key) {
            take_down(l, &mut commands);
        }
    }

    let (far, fog) = match main.single() {
        Ok((Projection::Perspective(p), fog)) => (p.far, fog.clone()),
        Ok((_, fog)) => (crate::sky::OUTDOOR_FAR, fog.clone()),
        Err(_) => (crate::sky::OUTDOOR_FAR, crate::sky::initial_fog()),
    };
    let eye = eyes.single().ok();

    for (index, (key, view)) in wanted.iter().enumerate() {
        let Some((root, axes)) = objects.root(key.1) else { continue };
        let Ok(root_place) = objects.places.get(root) else { continue };
        let order = BASE_ORDER - index as isize;
        let lens = PerspectiveProjection {
            fov: view.fov.to_radians(),
            near: view.near,
            far: far.max(view.near * 2.0),
            aspect_ratio: view.width as f32 / view.height as f32,
            ..default()
        };
        if let Some(l) = live.get_mut(key) {
            l.view = *view;
            let Ok((mut camera, mut projection, mut own_fog, mut tf, mut global)) = cameras.get_mut(l.camera) else { continue };
            let part_place = objects.places.get(l.part).ok();
            let seen = objects.shown.get(l.picture).is_ok_and(|v| v.get())
                && part_place.is_some_and(|p| eye.is_none_or(|(at, sight)| looked_at(p, &l.face, at, sight)));
            let place = part_place.and_then(|p| camera_place(view, root_place, axes, p.transform_point(l.face.middle)));
            let on = seen && place.is_some();
            if camera.is_active != on {
                camera.is_active = on;
            }
            let Some(place) = place.filter(|_| on) else { continue };
            if camera.order != order {
                camera.order = order;
            }
            if !matches!(&*projection, Projection::Perspective(p) if (p.fov, p.near, p.far) == (lens.fov, lens.near, lens.far)) {
                *projection = Projection::Perspective(lens);
            }
            if !same_fog(&own_fog, &fog) {
                *own_fog = fog.clone();
            }
            *tf = place;
            *global = place.into();
            continue;
        }
        if !settled || live.len() >= room {
            continue;
        }
        let Some(part) = objects.find(root, &key.2) else { continue };
        // One picture to a part: the first keeps it.
        if live.values().any(|l| l.part == part) {
            continue;
        }
        let (Ok((mesh, _, parent, was)), Ok(part_place)) = (objects.parts.get(part), objects.places.get(part)) else { continue };
        let up = root_place.to_scale_rotation_translation().1 * axes * nvf_play::space::to_bevy(view.up);
        let up = part_place.to_scale_rotation_translation().1.inverse() * up;
        let Some((picture_mesh, face)) = meshes.get(&mesh.0).and_then(|m| screen_mesh(m, up, view.flip)) else { continue };
        let Some(place) = camera_place(view, root_place, axes, part_place.transform_point(face.middle)) else { continue };
        let image = target_image(&mut images, view.width, view.height);
        let camera = commands.spawn(camera_bundle(format!("CameraScreen {}", key.0.mod_id), order, &image, lens, fog.clone(), place)).id();
        let picture = commands
            .spawn((
                Name::new("CameraScreen picture"),
                Mesh3d(meshes.add(picture_mesh)),
                MeshMaterial3d(materials.add(StandardMaterial {
                    base_color_texture: Some(image),
                    unlit: true,
                    fog_enabled: false,
                    double_sided: true,
                    cull_mode: None,
                    ..default()
                })),
                NotShadowCaster,
                Transform::IDENTITY,
                *part_place,
                Visibility::Inherited,
                ChildOf(parent.parent()),
            ))
            .id();
        let was = *was;
        commands.entity(part).try_insert(Visibility::Hidden);
        info!("codemod {}: camera picture {:?} on, {} x {}", key.0.mod_id, key.2, view.width, view.height);
        live.insert(key.clone(), Live { root, part, was, picture, camera, view: *view, face });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, PrimitiveTopology};
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::owned_handles::{HandleKind, OwnedResource};
    use fnv_codemod::phase2a::{Phase2aAction, Phase2aCommand, Phase2aHost};
    use fnv_codemod::ScopeEvent;

    /// A glass 4 wide and 2 high that faces +Z (toward someone at +Z looking along -Z).
    fn glass() -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-2.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [-2.0, 2.0, 0.0]])
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.3, 0.3]; 4])
            // Wound the other way round: the normals decide the front.
            .with_inserted_indices(Indices::U32(vec![0, 2, 1, 0, 3, 2]))
    }

    fn uvs(mesh: &Mesh) -> Vec<[f32; 2]> {
        match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(uv)) => uv.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_picture_covers_the_face_and_a_mirror_swaps_its_sides() {
        let (plain, face) = screen_mesh(&glass(), Vec3::Y, false).unwrap();
        // The viewer's left is -X: the picture's left edge, its top edge up.
        assert_eq!(uvs(&plain), [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]]);
        assert_eq!((face.middle, face.normal), (Vec3::Y, Vec3::Z));
        let (mirror, _) = screen_mesh(&glass(), Vec3::Y, true).unwrap();
        assert_eq!(uvs(&mirror), [[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 0.0]]);
        assert!(screen_mesh(&glass(), Vec3::Z, false).is_none(), "up along the face's normal");
    }

    /// What is behind on the driver's right shows on the right of the mirror.
    #[test]
    fn a_mirror_shows_the_right_side_on_the_right() {
        let view = CameraView { offset: [0.0; 3], direction: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0], fov: 60.0, near: 5.0, width: 64, height: 32, flip: true };
        // Game forward is -Z here: the glass faces back, +Z.
        let camera = camera_place(&view, &GlobalTransform::IDENTITY, Quat::IDENTITY, Vec3::Y).unwrap();
        assert!(camera.forward().abs_diff_eq(Vec3::Z, 1e-5));
        let behind_right = Vec3::new(1.0, 1.0, 10.0);
        // In the camera's picture it is left of the middle ...
        assert!(camera.compute_affine().inverse().transform_point3(behind_right).x < 0.0);
        // ... and the picture's left edge is at the glass's right.
        let (mirror, _) = screen_mesh(&glass(), Vec3::Y, view.flip).unwrap();
        assert_eq!(uvs(&mirror)[1][0], 0.0);
    }

    #[test]
    fn a_picture_waits_while_its_face_is_out_of_view() {
        let face = Face { middle: Vec3::Y, normal: Vec3::Z, radius: 2.0 };
        let from = |at: Vec3| looked_at(&GlobalTransform::IDENTITY, &face, &GlobalTransform::from_translation(at), None);
        assert!(from(Vec3::new(3.0, 0.0, 5.0)));
        assert!(!from(Vec3::new(3.0, 0.0, -5.0)));
    }

    #[test]
    fn a_mods_mirror_comes_on_goes_off_and_leaves_with_its_object() {
        let owner = OwnerScope::new(SessionEpoch(1), "mirrors", InstanceGeneration(1), TierKind::Gameplay);
        let token = HandleToken::new(7).unwrap();
        let screen = CameraScreen { node: Some("body".into()), material: Some("Glass".into()) };
        let view = CameraView { offset: [0.0; 3], direction: [0.0, -1.0, 0.0], up: [0.0, 0.0, 1.0], fov: 20.0, near: 5.0, width: 256, height: 80, flip: true };
        let bridge = Phase2aBridge::default();
        let mut app = App::new();
        app.insert_resource(bridge.clone())
            .init_resource::<Assets<Image>>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<CodemodVfxState>()
            .init_resource::<ExtraCameraState>()
            .init_resource::<ObjectScreens>()
            .add_systems(Update, sync);
        let mesh = app.world_mut().resource_mut::<Assets<Mesh>>().add(glass());
        let shown = |parent| (GlobalTransform::IDENTITY, Visibility::Inherited, InheritedVisibility::VISIBLE, ChildOf(parent));
        let root = app.world_mut().spawn((GlobalTransform::IDENTITY, Visibility::Visible)).id();
        let body = app.world_mut().spawn((Name::new("body"), shown(root))).id();
        app.world_mut().spawn((Mesh3d(mesh.clone()), GltfMaterialName("Paint".into()), shown(body)));
        let part = app.world_mut().spawn((Mesh3d(mesh), GltfMaterialName("Glass".into()), shown(body))).id();
        app.world_mut().resource_mut::<CodemodVfxState>().insert_test_mesh_root(owner.clone(), token, root);
        let show = |view| {
            bridge.apply_action(Phase2aAction::Command(Phase2aCommand::ShowCamera { owner: owner.clone(), token, screen: screen.clone(), view }));
        };
        let count = |app: &mut App| {
            let world = app.world_mut();
            (world.query::<&ExtraCameraTag>().iter(world).count(), world.query::<&Mesh3d>().iter(world).count())
        };
        app.update();
        assert_eq!(count(&mut app), (0, 2), "nothing until it is asked for");

        show(Some(view));
        app.update();
        assert_eq!(count(&mut app), (1, 3));
        assert_eq!(app.world().get::<Visibility>(part), Some(&Visibility::Hidden));
        show(Some(CameraView { fov: 30.0, ..view }));
        app.update();
        let live = app.world().resource::<ObjectScreens>().live.values().next().map(|l| l.camera).unwrap();
        assert!(matches!(app.world().get::<Projection>(live), Some(Projection::Perspective(p)) if p.fov == 30f32.to_radians()));

        // A new size is a new picture, a frame later; the part's own state is not lost.
        show(Some(CameraView { width: 128, ..view }));
        app.update();
        app.update();
        assert_eq!(count(&mut app), (1, 3));

        show(None);
        app.update();
        assert_eq!(count(&mut app), (0, 2));
        assert_eq!(app.world().get::<Visibility>(part), Some(&Visibility::Inherited));

        show(Some(view));
        app.update();
        bridge.apply_action(Phase2aAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner.clone(),
            released: vec![(token, OwnedResource::new(HandleKind::MeshInstance, 0))],
        }));
        app.update();
        assert_eq!(count(&mut app), (0, 2));

        // Its object gone without a word: the camera goes too.
        show(Some(view));
        app.update();
        app.world_mut().entity_mut(root).despawn();
        app.update();
        assert_eq!(count(&mut app).0, 0);
    }
}
