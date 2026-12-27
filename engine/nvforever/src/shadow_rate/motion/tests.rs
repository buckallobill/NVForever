use super::*;
use bevy::camera::visibility::VisibleMeshEntities;
use crate::shadow_rate::{hold_cascades, staggered, PerformanceShadows};
use bevy::light::{cascade::Cascade, CascadeShadowConfig, Cascades, DirectionalLight, NvfSkipDirLightShadowView};
use bevy::pbr::HoldDirectionalShadowMaps;

struct Scene {
    world: World,
    schedule: Schedule,
    light: Entity,
    view: Entity,
}

impl Scene {
    fn new(performance: bool) -> Self {
        let mut world = World::new();
        world.insert_resource(PerformanceShadows(performance));
        world.init_resource::<HoldDirectionalShadowMaps>();
        world.init_resource::<NvfSkipDirLightShadowView>();
        let view = world.spawn((
            Camera3d::default(),
            Camera::default(),
            GlobalTransform::IDENTITY,
            Projection::Perspective(PerspectiveProjection { fov: std::f32::consts::FRAC_PI_4, aspect_ratio: 1.0, ..default() }),
        )).id();
        let mut bounds = vec![100.0, 400.0, 900.0];
        if !performance {
            bounds.push(1600.0);
        }
        let light = world.spawn((
            Sun,
            DirectionalLight { shadow_maps_enabled: true, ..default() },
            CascadeShadowConfig { bounds, overlap_proportion: 0.2, minimum_distance: 1.0 },
            GlobalTransform::from(Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2))),
        )).id();
        let mut schedule = Schedule::default();
        schedule.add_systems(hold_cascades);
        Self { world, schedule, light, view }
    }

    fn model(&mut self, depth: f32) -> Entity {
        self.world.spawn((
            ShadowMotion::default(),
            GlobalTransform::from_xyz(0.0, 0.0, -depth),
            Mesh3d::default(),
            InheritedVisibility::VISIBLE,
            Aabb::from_min_max(Vec3::splat(-4.0), Vec3::splat(4.0)),
        )).id()
    }

    fn place(&mut self, e: Entity, x: f32, depth: f32) {
        self.world.entity_mut(e).insert(GlobalTransform::from_xyz(x, 0.0, -depth));
    }

    fn frame(&mut self, tag: u8) -> u32 {
        // A generous square around each slice, so only the receiver hull separates
        // them. Tag the matrices to distinguish fresh from restored on a mixed frame.
        let count = self.world.get::<CascadeShadowConfig>(self.light).unwrap().bounds.len();
        let rotation = self.world.get::<GlobalTransform>(self.light).unwrap().rotation();
        let mut clip = bevy::math::proj::orthographic(-2000.0, 2000.0, -2000.0, 2000.0, -2000.0, 2000.0);
        clip.w_axis.x = f32::from(tag) / 1024.0;
        let basis = Mat4::from_quat(rotation);
        let c = Cascade { clip_from_world: clip * basis.transpose(), world_from_cascade: basis, clip_from_cascade: clip, texel_size: 1.0 };
        self.world.get_mut::<Cascades>(self.light).unwrap().cascades.insert(self.view, vec![c; count]);
        self.schedule.run(&mut self.world);
        let mask = self.world.resource::<HoldDirectionalShadowMaps>().0;
        assert_eq!(mask, self.world.resource::<NvfSkipDirLightShadowView>().held_mask);
        mask
    }
}

#[test]
fn parked_models_keep_the_schedule_even_when_transforms_are_rewritten() {
    let mut s = Scene::new(true);
    let fleet: Vec<_> = (0..20).map(|_| s.model(200.0)).collect();
    assert_eq!(s.frame(1), 0);
    for (frame, mask) in [(2, 4), (3, 3), (4, 4), (5, 7)] {
        for &e in &fleet {
            s.place(e, 0.0, 200.0);
        }
        assert_eq!(s.frame(frame), mask);
    }
}

#[test]
fn moving_only_releases_its_slice_and_stopping_resumes_the_original_phase() {
    let mut s = Scene::new(true);
    for _ in 0..20 {
        s.model(50.0);
    }
    let e = s.model(200.0);
    s.frame(1);
    s.frame(2);
    s.place(e, 10.0, 200.0);
    assert_eq!(s.frame(3), 0b001);
    let maps = &s.world.get::<Cascades>(s.light).unwrap().cascades[&s.view];
    assert_eq!(maps[0].clip_from_world.w_axis.x, 2.0 / 1024.0);
    assert_eq!(maps[1].clip_from_world.w_axis.x, 3.0 / 1024.0);
    s.place(e, 20.0, 200.0);
    assert_eq!(s.frame(4), 0b100);
    assert_eq!(s.frame(5), 0b111);
}

#[test]
fn straddling_child_bounds_release_both_slices() {
    let mut s = Scene::new(true);
    let root = s.world.spawn((ShadowMotion::default(), GlobalTransform::IDENTITY)).id();
    let child = s.model(65.0);
    let half = Vec3::new(5.0, 5.0, 40.0);
    s.world.entity_mut(child).remove::<ShadowMotion>().insert((ChildOf(root), Aabb::from_min_max(-half, half)));
    s.frame(1);
    s.frame(2);
    s.place(root, 10.0, 0.0);
    s.place(child, 10.0, 65.0);
    assert_eq!(s.frame(3), 0);
}

#[test]
fn a_shadow_can_reach_the_next_slice_without_the_model_crossing() {
    let mut s = Scene::new(true);
    s.world.entity_mut(s.light).insert(GlobalTransform::from(Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_4))));
    let e = s.model(40.0);
    s.frame(1);
    s.frame(2);
    // At 45 degrees the shadow reaches y=0 at depth 120, beyond the first split.
    s.world.entity_mut(e).insert(GlobalTransform::from_xyz(0.0, 80.0, -40.0));
    assert_eq!(s.frame(3), 0);
}

#[test]
fn previous_caster_list_releases_the_departed_slice_too() {
    let mut s = Scene::new(true);
    let e = s.model(50.0);
    s.frame(1);
    s.frame(2);
    let mut lists = vec![VisibleMeshEntities::default(), VisibleMeshEntities::default(), VisibleMeshEntities::default()];
    lists[0].entities.push(e);
    s.world.get_mut::<CascadesVisibleEntities>(s.light).unwrap().entities.insert(s.view, lists);
    s.place(e, 0.0, 200.0);
    assert_eq!(s.frame(3), 0);
}

#[test]
fn moving_out_of_visibility_still_erases_the_old_shadow() {
    let mut s = Scene::new(true);
    let e = s.model(600.0);
    for frame in 1..=3 {
        s.frame(frame);
    }
    let mut lists = vec![VisibleMeshEntities::default(); 3];
    lists[2].entities.push(e);
    s.world.get_mut::<CascadesVisibleEntities>(s.light).unwrap().entities.insert(s.view, lists);
    s.world.entity_mut(e).insert(InheritedVisibility::HIDDEN);
    s.place(e, 0.3, 600.0);
    assert_eq!(s.frame(4), 0b100);
    // The renderer prunes hidden entities even when it keeps the texture.
    s.world.get_mut::<CascadesVisibleEntities>(s.light).unwrap().entities.get_mut(&s.view).unwrap()[2].entities.clear();
    s.place(e, 0.6, 600.0);
    assert_eq!(s.frame(5), 0b011);
    s.place(e, 1.2, 600.0);
    assert_eq!(s.frame(6), 0b100);
}

#[test]
fn moving_unbounded_mesh_matches_directional_light_culling() {
    let mut s = Scene::new(true);
    let e = s.model(50.0);
    s.world.entity_mut(e).remove::<Aabb>();
    s.frame(1);
    s.frame(2);
    s.place(e, 10.0, 50.0);
    assert_eq!(s.frame(3), 0);
}

#[test]
fn sub_threshold_steps_accumulate_since_the_last_draw_and_reset_on_forced_draw() {
    let mut s = Scene::new(true);
    let e = s.model(600.0);
    for frame in 1..=3 {
        s.frame(frame);
    }
    s.place(e, 0.3, 600.0);
    assert_eq!(s.frame(4), 0b100);
    s.place(e, 0.6, 600.0);
    assert_eq!(s.frame(5), 0b011);
    assert_eq!(s.frame(6), 0b100);
}

#[test]
fn ordinary_meshes_and_noncasters_cannot_release_holds() {
    let mut s = Scene::new(true);
    let ordinary = s.model(50.0);
    s.world.entity_mut(ordinary).remove::<ShadowMotion>();
    s.frame(1);
    s.frame(2);
    s.place(ordinary, 10.0, 50.0);
    assert_eq!(s.frame(3), 0b011);
    let hidden = s.model(200.0);
    s.world.entity_mut(hidden).insert(NotShadowCaster);
    s.frame(4);
    s.place(hidden, 20.0, 200.0);
    assert_eq!(s.frame(5), 0b111);
}

#[test]
fn quality_refreshes_the_second_layer_without_releasing_the_fourth() {
    let mut s = Scene::new(false);
    let e = s.model(200.0);
    s.frame(1);
    s.place(e, 10.0, 200.0);
    assert_eq!(s.frame(2), if staggered() { 0b1000 } else { 0 });
}

#[test]
fn a_shared_mirror_follows_the_main_views_near_refresh() {
    let mut s = Scene::new(true);
    s.world.entity_mut(s.view).insert(crate::fly::FlyCam { yaw: 0.0, pitch: 0.0, speed: 0.0 });
    let mirror = s.world.spawn((
        Camera3d::default(),
        Camera { order: -1, ..default() },
        crate::reflection::ReflectionCamera,
        GlobalTransform::from_xyz(0.0, 0.0, 500.0),
    )).id();
    s.world.get_mut::<Cascades>(s.light).unwrap().cascades.insert(mirror, vec![Cascade::default(); 3]);
    let e = s.model(50.0);
    s.frame(1);
    s.frame(2);
    s.place(e, 10.0, 50.0);
    assert_eq!(s.frame(3), 0b010);
    let maps = &s.world.get::<Cascades>(s.light).unwrap().cascades;
    for (main, reflected) in maps[&s.view].iter().zip(&maps[&mirror]) {
        assert_eq!(main.clip_from_world, reflected.clip_from_world);
    }
}
