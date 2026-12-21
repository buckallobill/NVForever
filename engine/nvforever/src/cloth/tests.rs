use super::*;
use bevy::asset::RenderAssetUsages;

#[test]
fn cloth_systems_are_absent_until_enabled() {
    let mut app = App::new();
    app.add_plugins(ClothPlugin { enabled: false });
    assert!(!app.world().contains_resource::<ClothSystemsInstalled>());
    assert!(!app.world().contains_resource::<Profiles>());
    assert!(!app.world().contains_resource::<ClothCache>());
    set_enabled(app.world_mut(), true);
    assert!(app.world().contains_resource::<ClothSystemsInstalled>());
    set_enabled(app.world_mut(), false);
    assert!(!app.world().contains_resource::<ClothSystemsInstalled>());
}

#[test]
fn weapon_fits_the_combined_shapes_before_posing_the_mount() {
    let half = Vec3::new(2.0, 6.0, 3.0);
    let shapes = [-6.0, 6.0].into_iter().map(|y| {
        (Affine3A::from_translation(Vec3::Y * y), Aabb::from_min_max(-half, half))
    });
    let mount = Affine3A::from_scale_rotation_translation(
        Vec3::splat(2.0), Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), Vec3::Z,
    );
    let c = weapon_capsule(mount, shapes).unwrap();
    assert!(c.a.distance(Vec3::new(20.0, 0.0, 1.0)) < 1e-4);
    assert!(c.b.distance(Vec3::new(-20.0, 0.0, 1.0)) < 1e-4);
    assert!((c.r - 4.0).abs() < 1e-5);
    assert!(!c.thigh && c.fit == 0.0);
}

#[test]
fn weapon_skips_missing_or_invalid_bounds_and_clamps_thin_and_wide_models() {
    let id = Affine3A::IDENTITY;
    assert!(weapon_capsule(id, std::iter::empty()).is_none());
    let fit = |half: Vec3| weapon_capsule(id, std::iter::once((id, Aabb::from_min_max(-half, half))));
    assert!(fit(Vec3::ZERO).is_none());
    assert!(fit(Vec3::splat(f32::NAN)).is_none());
    let short = fit(Vec3::Z * 0.25).unwrap();
    assert_eq!((short.a, short.b, short.r), (Vec3::ZERO, Vec3::ZERO, 1.0));
    let wide = fit(Vec3::new(20.0, 8.0, 6.0)).unwrap();
    assert_eq!((wide.b, wide.r), (Vec3::X * 15.0, 5.0));
}

// Synthetic profiles for the grid and cylinder fixtures.
pub(super) fn outfit() -> Outfit {
    Outfit {
        rules: Region {
            leg_margin: 1.75, near_leg_looseness: 0.4, hip_margin: 1.5,
            min_panel: 5, strip_width: 1.0, strip_thickness: 2.0,
            strip_below: 12.0, strip_above: 0.0, strip_weight: 0.9,
            seam_margin: 1.0, sample_weight: 0.75, min_samples: 6,
            sample_quantile: 0.3,
            min_radius: 1.0, lower_weight: 0.8, hem_fraction: 0.2,
            hem_band: 2.0, strip_enabled: true, shared_hem: true, inherit_support: true,
        },
        drape: Drape {
            sectors: 8, seg: 4.0, blend: 4.0,
            waist_pin: 1.0, hem_pin: 0.0, hem_lift: 0.0,
            min_len: 6.0, max_links: 4, min_members: 4,
            sample_span: 0.75, mass: 1.0, damping: 0.42,
            wind: 0.0, radius: 1.0, swing: 1.0,
            stiffness: 1.0, tie_slack: 1.0, tie_stiffness: 1.0,
        },
    }
}

pub(super) fn sheet_profile() -> Sheet {
    Sheet {
        strips: 4, knots: 6, min_span: 10.0,
        edge_fraction: 0.05, pole_height: 0.6, pole_inset: 0.1,
        pole_width: 0.04, pole_gap: 0.01, rod_margin: 0.05,
        rod_min: 1.0, rod_max: 10.0, rod_height: 0.15,
        rod_overlap: 0.5, frame_margin: 0.02, frame_min: 1.0,
        frame_max: 4.0, hull_depth: 0.1, fade: 0.1,
        min_free: 0.1, min_members: 4, cap_fraction: 0.05,
        cap_limit: 4.0, normal_weight: 0.8, damping: 0.8,
        wind: 5.0, swing: 0.4, stiffness: 10.0,
        tie_slack: 0.2, tie_stiffness: 15.0,
    }
}

#[test]
fn wind_only_layers_override_and_restore_the_previous_field() {
    let layer = |medium| Arc::new(Registrations {
        paths: default(),
        wind: Some(WindField {
            acceleration: 10.0, min_breeze: 0.0, gust_base: 1.0, gust_amplitude: 0.0,
            gust_frequency: 0.0, mod_frequency: 0.0, mod_phase: 0.0,
            subtle: 0.1, medium, high: 0.9,
        }),
    });
    let mut profiles = Profiles::default();
    let first = layer(0.4);
    profiles.resolve(vec![first.clone(), layer(0.8), Arc::default()], |_| false);
    assert_eq!(strength_gain(profiles.wind, 1), 0.8);
    profiles.resolve(vec![first], |_| false);
    assert_eq!(strength_gain(profiles.wind, 1), 0.4);
    profiles.resolve(vec![], |_| false);
    assert!(profiles.wind.is_none());
}

#[test]
fn registration_layers_restore_prior_paths_and_respect_source() {
    let mut profiles = Profiles::default();
    let path = r"meshes\sheet.nif";
    let layer = |entry| Arc::new(Registrations {
        paths: [(path.to_owned(), entry)].into(),
        wind: None,
    });
    let first = layer(Registration::Placed {
        base_only: true, kind: Support::Flag, panel: sheet_profile(),
    });
    let disabled = layer(Registration::Disabled);
    assert!(profiles.resolve(vec![first.clone()], |_| false).placed.is_empty());
    assert!(profiles.resolve(vec![first.clone(), disabled], |_| true).placed.is_empty());
    assert_eq!(profiles.resolve(vec![first], |_| true).placed[path], PlacedCloth::Flag);
    assert!(profiles.resolve(Vec::new(), |_| true).placed.is_empty());
    assert!(profiles.sheets.is_empty());
}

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
    app.init_resource::<Profiles>().init_resource::<ClothCache>();
    app.world_mut().spawn((Camera3d::default(), Transform::IDENTITY));
    app.world_mut().run_schedule(PostUpdate);
}

#[test]
fn disabling_cloth_restores_the_draw_and_retires_generated_joints() {
    let mut app = App::new();
    app.init_resource::<Time>()
        .init_resource::<Assets<Mesh>>()
        .init_resource::<Assets<SkinnedMeshInverseBindposes>>()
        .add_plugins(ClothPlugin { enabled: true });
    app.init_resource::<Profiles>().init_resource::<ClothCache>();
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
    set_enabled(app.world_mut(), false);
    let world = app.world();
    assert!(!world.contains_resource::<Profiles>());
    assert!(!world.contains_resource::<ClothCache>());
    assert_eq!(world.get::<Mesh3d>(draw).unwrap().0, source);
    assert_eq!(world.get::<SkinnedMesh>(draw).unwrap().inverse_bindposes, original_binds);
    assert!(world.get::<ClothRig>(draw).is_none());
    assert!(world.get_entity(bone).is_err());
    assert!(world.get_entity(root).is_ok());
}

#[test]
fn skin_samples_use_the_dominant_slot_and_its_bind_frame() {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[1.0f32, 2.0, 3.0]; 2]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[1, 0, 0, 0]; 2]));
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[0.2f32, 0.8, 0.0, 0.0], [0.0; 4]]);
    let mut samples = vec![Vec::new(); 2];
    let palette = [Some((1, Mat4::from_translation(Vec3::X))), Some((0, Mat4::IDENTITY))];
    sample_skin(&mut samples, &mesh, &palette, None);
    assert!(samples[0].is_empty());
    assert_eq!(samples[1], [Vec3::new(2.0, 2.0, 3.0)]);
}

#[test]
fn skin_radius_trims_outliers_and_ignores_vertices_beyond_the_segment() {
    let a = Vec3::new(2.0, 1.0, 0.0);
    let b = a + Vec3::Y * 10.0;
    let mut points = vec![a + Vec3::new(4.0, 5.0, 0.0); 18];
    points.extend([a + Vec3::Z * 6.0, a + Vec3::Z * 50.0, b + Vec3::new(100.0, 1.0, 0.0)]);
    assert_eq!(skin_radius(&points, a, b), Some(6.0));
    assert_eq!(skin_radius(&points, a, a), None);
    assert_eq!(skin_radius(&[], a, b), None);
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
    let by = lower_index(&skel).unwrap();
    let (fitted, _) = fit_capsules(&skel, &rest, &by, &[vec![Vec3::new(7.0, 0.0, -10.0)]]);
    assert_eq!(fitted[0].r, 7.0);
    assert!(fitted[0].thigh);
    let (caps, bone_r) = fit_capsules(&skel, &rest, &by, &[]);
    assert_eq!(caps.len(), 1);
    assert_eq!(caps[0].r, 5.6);
    assert_eq!(bone_r.len(), 3);
    assert_eq!(bone_r[0], 5.6);
    assert!((bone_r[1] - 1.96).abs() < 1e-4, "{}", bone_r[1]);
    assert_eq!(bone_r[2], 5.6);

    // Turning the actor preserves the fit. Folding the thigh restores its radius.
    let root = Affine3A::from_rotation_translation(Quat::from_rotation_x(1.0), Vec3::Y);
    let hip = root.transform_point3(Vec3::ZERO);
    let straight = caps[0].posed(root, hip, root.transform_point3(Vec3::NEG_Z * 20.0), 1.0);
    let folded = caps[0].posed(root, hip, root.transform_point3(Vec3::X * 20.0), 1.0);
    assert!((straight.fit - 1.0).abs() < 1e-5);
    assert_eq!(folded.fit, 0.0);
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
