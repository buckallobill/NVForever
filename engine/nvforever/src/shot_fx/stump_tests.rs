//! #9455: the blood of a limb blown off or cut keeps coming from the stump's bone.

use super::*;
use bevy::ecs::system::RunSystemOnce;
use fnv_sim::FormId;

const BOOM: FormId = FormId(0x1111);
const SPRAY: FormId = FormId(0x2222);

/// A world with a body's bone (turned, at an actor's scale) in it, an explosion and an
/// impact that show the fixture's model.
fn scene() -> (App, Entity, Entity, crate::outfits::tests::TestFiles) {
    let (mut app, files) = crate::outfits::tests::asset_fixture_with(|dir| std::fs::write(dir.join("meshes/blast.nif"), crate::outfits::tests::blast_nif(100.0)).unwrap());
    let model = || Some("weapon.nif".to_string());
    let mut fx = fnv_combat::fx::FxForms::default();
    fx.explosions.insert(BOOM, fnv_combat::fx::ExplosionFx { model: model(), ..Default::default() });
    fx.impacts.insert(SPRAY, fnv_combat::fx::Impact { model: model(), effect_duration: 3.0, ..Default::default() });
    app.insert_resource(Sfx::new(fx))
        .insert_resource(Combat::for_test_sighted_gun(FormId(0x99), 0.0))
        .init_resource::<Time>()
        .init_resource::<ShotFx>()
        .add_message::<ExplosionFx>()
        .add_message::<ImpactFx>();
    let place = crate::world::game_to_bevy();
    let world = app.world_mut();
    let root = world.spawn((WorldRoot, place, GlobalTransform::from(place), Visibility::Inherited)).id();
    let bone_t = Transform::from_xyz(-62000.0, 13000.0, 10100.0).with_rotation(Quat::from_rotation_z(1.0)).with_scale(Vec3::splat(1.5));
    let bone = world.spawn((bone_t, GlobalTransform::from(place) * bone_t, Visibility::Inherited, ChildOf(root))).id();
    (app, root, bone, files)
}

fn play(app: &mut App, stump: Option<Entity>) {
    let world = app.world_mut();
    let point = [-62000.0, 13000.0, 10110.0];
    world.write_message(ExplosionFx { explosion: BOOM, point, cause: None, normal: None, turn: None, look: ExplosionLook::Own, gore: true, shared: false, own: false, remote: false, stump });
    world.write_message(ImpactFx { impact: SPRAY, shooter: FormId(0), point, normal: [0.0, 0.0, 1.0], dir: [0.0, 0.0, -1.0], actor: None, no_spray: false, no_decal: false, splatter: false, shot: None, stump });
    world.run_system_once(explosions).unwrap();
    world.run_system_once(impacts).unwrap();
    // A system run on its own reads every message again.
    world.resource_mut::<Messages<ExplosionFx>>().clear();
    world.resource_mut::<Messages<ImpactFx>>().clear();
}

/// Each model emitter: itself, its parent and its place in the game's space now.
fn emitters(app: &mut App, root: Entity) -> Vec<(Entity, Entity, Affine3A)> {
    app.world_mut()
        .run_system_once(move |q: Query<(Entity, &ChildOf), With<crate::particles::ModelEmitter>>, transforms: Query<&Transform>, parents: Query<&ChildOf>| {
            q.iter().map(|(e, p)| (e, p.parent(), crate::particles::game_affine(e, &transforms, &parents, root))).collect::<Vec<_>>()
        })
        .unwrap()
}

#[test]
fn the_blood_of_a_stump_is_emitted_from_its_bone_as_the_body_falls() {
    let (mut app, root, bone, _files) = scene();
    play(&mut app, Some(bone));
    let start = emitters(&mut app, root);
    assert_eq!(start.len(), 2, "the explosion's and the impact's");
    for (_, parent, at) in &start {
        assert_eq!(*parent, bone);
        assert!(at.translation.distance(Vec3A::new(-62000.0, 13000.0, 10110.0)) < 0.05, "it starts at the wound: {at:?}");
        assert!((at.matrix3.x_axis.length() - 1.0).abs() < 1e-3, "at its own size, not the actor's");
    }
    // The drawn models stay where they went off, and emit nothing themselves.
    let world = app.world_mut();
    let still: Vec<Entity> = world.query_filtered::<(Entity, &ChildOf), With<Flash>>().iter(world).filter(|(_, p)| p.parent() == root).map(|(e, _)| e).collect();
    assert_eq!(still.len(), 2);
    let places: Vec<Vec3> = still.iter().map(|&e| world.get::<Transform>(e).unwrap().translation).collect();
    assert!(still.iter().all(|&e| world.get::<crate::particles::ModelEmitter>(e).is_none()));
    // The body falls: 90 units down, turned over.
    let turn = Quat::from_rotation_x(1.4);
    let mut t = world.get_mut::<Transform>(bone).unwrap();
    let was = t.compute_affine();
    t.translation += Vec3::new(20.0, 0.0, -90.0);
    t.rotation = turn * t.rotation;
    let now = t.compute_affine();
    assert_eq!(still.iter().map(|&e| world.get::<Transform>(e).unwrap().translation).collect::<Vec<_>>(), places);
    for ((e, _, at), (e0, _, at0)) in emitters(&mut app, root).into_iter().zip(start) {
        assert_eq!(e, e0);
        let wound = |bone: &Affine3A, at: &Affine3A| bone.inverse().transform_point3a(at.translation);
        assert!(at.translation.distance(at0.translation) > 80.0, "it went with the body");
        assert!(wound(&now, &at).distance(wound(&was, &at0)) < 0.05, "the same spot on the bone");
    }
    // They end with their effect, on the bone as in the world.
    app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(60));
    app.world_mut().run_system_once(age_flashes).unwrap();
    assert!(emitters(&mut app, root).is_empty());
    assert!(app.world().get_entity(bone).is_ok());
}

/// Every other explosion and impact is as it was: its model emits from where it went off,
/// and so does one whose bone is gone (its body unloaded).
#[test]
fn an_effect_off_a_body_stays_where_it_went_off() {
    let (mut app, root, bone, _files) = scene();
    play(&mut app, None);
    let gone = app.world_mut().spawn_empty().id();
    app.world_mut().despawn(gone);
    play(&mut app, Some(gone));
    let all = emitters(&mut app, root);
    assert!(all.len() == 4 && all.iter().all(|(_, parent, _)| *parent == root), "{all:?}");
    app.world_mut().get_mut::<Transform>(bone).unwrap().translation.z -= 90.0;
    assert_eq!(emitters(&mut app, root), all);
}

/// #10168, a made-up model for a blast of 100 units under a record of 300: three times its
/// size where it went off and on a stump, its emitters too; the record's radius 0, and
/// another explosion's model, at their own size.
#[test]
fn an_explosion_is_scaled_by_its_blast_radius() {
    let (mut app, root, bone, _files) = scene();
    let blast = |app: &mut App, model: &str, radius: f32, stump: Option<Entity>| {
        let mut forms = fnv_combat::fx::FxForms::default();
        forms.explosions.insert(BOOM, fnv_combat::fx::ExplosionFx { model: Some(model.into()), ..Default::default() });
        app.insert_resource(Sfx::new(forms));
        app.world_mut().resource_mut::<Combat>().forms.explosions.insert(BOOM, fnv_combat::data::ExplosionStats { radius, ..Default::default() });
        play(app, stump);
        let world = app.world_mut();
        let drawn: Vec<f32> = world.query_filtered::<(&Transform, &ChildOf), With<Flash>>().iter(world).filter(|(_, p)| p.parent() == root).map(|(t, _)| t.scale.x).collect();
        let sizes: Vec<f32> = world.query::<&crate::particles::ModelEmitter>().iter(world).map(|e| e.effect).collect();
        let places: Vec<f32> = emitters(app, root).iter().map(|(_, _, at)| (at.matrix3.x_axis.length() * 100.0).round() / 100.0).collect();
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_secs(60));
        app.world_mut().run_system_once(age_flashes).unwrap();
        (drawn, sizes, places)
    };
    for stump in [None, Some(bone)] {
        let (drawn, sizes, places) = blast(&mut app, "blast.nif", 300.0, stump);
        assert_eq!(drawn, [3.0], "{stump:?}");
        assert_eq!(sizes, [3.0], "{stump:?}");
        assert_eq!(places, [3.0], "{stump:?}: the emitter stands at the blast's scale, not the bone's");
    }
    assert_eq!(blast(&mut app, "blast.nif", 0.0, None), (vec![1.0], vec![1.0], vec![1.0]));
    assert_eq!(blast(&mut app, "weapon.nif", 300.0, None), (vec![1.0], vec![1.0], vec![1.0]));
}

#[test]
fn a_stumps_add_on_nodes_bleed_from_the_bone_too() {
    let node = |parent, z: f32, addon| nvf_assets::model::ModelNode { name: None, parent, local: Affine3A::from_translation(Vec3::Z * z), billboard: None, addon, damage_stages: None };
    let pm = Arc::new(PreparedModel { nodes: vec![node(None, 3.0, None), node(Some(0), 4.0, Some(12))], ..Default::default() });
    let still = without_addons(&pm);
    assert!(still.nodes.iter().all(|n| n.addon.is_none()) && still.nodes.len() == 2);
    let mut world = World::new();
    let bone = world.spawn(Transform::IDENTITY).id();
    let emitter = bleed_from(&mut world.commands(), bone, &GlobalTransform::IDENTITY, &Transform::IDENTITY, &pm, "x.nif", Transform::from_xyz(0.0, 0.0, 10.0), 1.0);
    world.flush();
    let (t, parent, a) = world.query::<(&Transform, &ChildOf, &crate::particles::AddonEmitter)>().single(&world).unwrap();
    assert_eq!((t.translation, parent.parent(), a.index), (Vec3::Z * 7.0, emitter, 12));
}

/// #10052: an impact's puff from add-on nodes ends with its model's clip, whatever the
/// record's duration; any other model stays for that duration.
#[test]
fn a_puff_lasts_as_long_as_its_models_clip() {
    let node = |addon| nvf_assets::model::ModelNode { name: None, parent: None, local: Affine3A::IDENTITY, billboard: None, addon, damage_stages: None };
    let model = |addon| PreparedModel { nodes: vec![node(None), node(addon)], ..Default::default() };
    for duration in [0.05, 0.3, 4.0] {
        assert_eq!(impact_secs(&model(Some(12)), 0.2, duration), 0.2);
        assert_eq!(impact_secs(&model(Some(12)), 0.0, duration), duration);
        assert_eq!(impact_secs(&model(None), 0.2, duration), duration);
    }
}
