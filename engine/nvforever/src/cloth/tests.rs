use super::*;
use bevy::asset::RenderAssetUsages;

#[test]
fn one_mesh_with_two_skeletons_has_two_cache_entries() {
    let id = AssetId::<Mesh>::default();
    let a = Arc::new(PreparedSkeleton::default());
    let b = Arc::new(PreparedSkeleton::default());
    let keys = [mesh_cache_key(id, &a), mesh_cache_key(id, &b), mesh_cache_key(id, &a.clone())];
    assert_eq!(keys.into_iter().collect::<HashSet<_>>().len(), 2);
}

#[test]
fn extracted_render_mesh_has_no_cpu_positions() {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32, 0.0, 7.0]; 3]);
    let cpu = mesh.clone();
    let _gpu = mesh.take_gpu_data().expect("extract");
    assert!(mesh_positions(&mesh).is_none());
    assert_eq!(mesh_positions(&cpu), Some(vec![Vec3::Z * 7.0; 3]));
}

#[test]
fn schedule_accepts_the_camera_and_transform_queries() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
        .add_plugins(ClothPlugin { enabled: true });
    app.world_mut().spawn((Camera3d::default(), Transform::IDENTITY));
    app.world_mut().run_schedule(PostUpdate);
}

#[test]
fn disabling_cloth_restores_the_draw_and_retires_generated_joints() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
        .add_plugins(ClothPlugin { enabled: false });
    let mesh = || Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    let source = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh());
    let drawn = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh());
    let original_binds = app.world_mut().resource_mut::<Assets<SkinnedMeshInverseBindposes>>()
        .add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
    let drawn_binds = app.world_mut().resource_mut::<Assets<SkinnedMeshInverseBindposes>>()
        .add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY; 2]));
    let root = app.world_mut().spawn_empty().id();
    let bone = app.world_mut().spawn_empty().id();
    let draw = app.world_mut().spawn((
        Mesh3d(drawn.clone()),
        SkinnedMesh { inverse_bindposes: drawn_binds.clone(), joints: vec![root, bone] },
        ClothRig {
            root,
            entities: vec![root, bone],
            made: vec![1],
            rig: Rig::new(vec![Bone::driven()], Vec::new(), &[Affine3A::IDENTITY]),
            state: State::default(),
            nodes: Arc::new(vec![root]),
            capsules: Vec::new(),
            bone_r: Vec::new(),
            last_root: None,
            held_at: None,
            source_mesh: Mesh3d(source.clone()),
            source_skin: Some(SkinnedMesh { inverse_bindposes: original_binds.clone(), joints: vec![root] }),
            placed: None,
            drawn_mesh: drawn.id(),
            drawn_binds: drawn_binds.id(),
            blowups: 0,
            label: String::new(),
            job: None,
        },
    )).id();
    app.world_mut().run_schedule(PostUpdate);
    let world = app.world();
    assert_eq!(world.get::<Mesh3d>(draw).unwrap().0, source);
    assert_eq!(world.get::<SkinnedMesh>(draw).unwrap().inverse_bindposes, original_binds);
    assert!(world.get::<ClothRig>(draw).is_none());
    assert!(world.get_entity(bone).is_err());
    assert!(world.get_entity(root).is_ok());
}

/// One coat bone resting close to the thigh gets the thigh capsule at its own rest
/// distance; the others keep the whole capsule (a coat's front panel went
/// through the thigh when one close bone shrank it for all).
#[test]
fn a_close_bone_shrinks_the_thigh_only_for_itself() {
    let skel = PreparedSkeleton {
        names: vec![Some("Bip01 L Thigh".into()), Some("Bip01 L Calf".into())],
        parents: vec![None, Some(0)],
        locals: vec![Transform::IDENTITY; 2],
        bind_world: vec![Affine3A::IDENTITY, Affine3A::from_translation(Vec3::new(0.0, 0.0, -20.0))],
        by_name: HashMap::new(),
        bbx_half_width: None,
    };
    let rest = [None, Some((Vec3::new(3.0, 0.0, -10.0), 1.0)), Some((Vec3::new(10.0, 0.0, -10.0), 1.0))];
    let (caps, bone_r) = fit_capsules(&skel, &rest, &lower_index(&skel).unwrap());
    assert_eq!(caps.len(), 1);
    assert_eq!(caps[0].r, 5.6);
    assert_eq!(bone_r.len(), 3);
    assert_eq!(bone_r[0], 5.6);
    assert!((bone_r[1] - 1.96).abs() < 1e-4, "{}", bone_r[1]);
    assert_eq!(bone_r[2], 5.6);
}

#[test]
fn cloth_runs_only_near_and_in_view() {
    // A camera at the origin looking down -z (Bevy's default), 60 degrees wide.
    use bevy::camera::CameraProjection;
    let clip = PerspectiveProjection { fov: 1.05, aspect_ratio: 1.0, ..default() }.get_clip_from_view();
    let view = Frustum(bevy::shape::ViewFrustum::from_clip_from_world_custom_far(&clip, &Vec3::ZERO, &Vec3::Z, 100_000.0));
    let eye = Some(Vec3::ZERO);
    let ahead = Vec3::new(0.0, -64.0, -500.0);
    assert!(in_view(ahead, 1.0, eye, Some(&view), 1500.0));
    // Behind the camera, and ahead but past the range.
    assert!(!in_view(Vec3::new(0.0, -64.0, 500.0), 1.0, eye, Some(&view), 1500.0));
    assert!(!in_view(Vec3::new(0.0, -64.0, -2000.0), 1.0, eye, Some(&view), 1500.0));
    // Just off the edge of the view, its cloth's reach still in it.
    assert!(in_view(Vec3::new(330.0, -64.0, -500.0), 1.0, eye, Some(&view), 1500.0));
    // Beside the camera (the player in first person): its sphere holds the eye.
    assert!(in_view(Vec3::new(0.0, -100.0, 10.0), 1.0, eye, Some(&view), 1500.0));
    // No camera: everything runs.
    assert!(in_view(Vec3::new(0.0, 0.0, 9000.0), 1.0, None, None, 1500.0));
}

#[test]
fn the_cloth_stands_still_in_photo_mode_and_menus() {
    use nvf_play::PlayState::*;
    assert!(cloth_held(true, false, Some(Playing)));
    assert!(cloth_held(false, true, Some(Playing)));
    assert!(cloth_held(false, false, Some(Menu)));
    assert!(cloth_held(false, false, Some(Loading)));
    assert!(!cloth_held(false, false, Some(Playing)));
    assert!(!cloth_held(false, false, Some(Dialogue)));
    assert!(!cloth_held(false, false, None));
}
