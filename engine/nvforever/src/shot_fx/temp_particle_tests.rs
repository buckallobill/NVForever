use super::*;
use fnv_game::mod_files::{self, Roots};
use fnv_script::vm::XVal;
use nvf_play::script::ScriptState;

struct RestoreRoots(Roots);

impl Drop for RestoreRoots {
    fn drop(&mut self) {
        mod_files::set_roots(self.0.clone());
    }
}

fn spawn_temp_particle(duration: f64) -> (App, Entity, crate::outfits::tests::TestFiles) {
    let _roots_lock = crate::MOD_FILE_ROOTS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (mut app, files) = crate::outfits::tests::asset_fixture();
    std::fs::copy(files.path().join("meshes/weapon.nif"), files.path().join("meshes/nvf-temp-test.nif")).unwrap();
    let mut old_roots = RestoreRoots(Roots::default());
    mod_files::update_roots(|roots| {
        old_roots.0 = roots.clone();
        roots.read.insert(0, files.path().to_owned());
    });
    let mut script = ScriptState::over_plugins(&[]);
    let game = &mut script.rt.as_mut().unwrap().game;
    let query = format!(r#"Begin Function {{}}
SetFunctionValue (player.SpawnTempParticle "nvf-temp-test.nif" 1 2 3 0 1 0 2 {duration:.2})
End"#);
    assert_eq!(game.run_query(&query, Default::default()).unwrap(), XVal::Num(1.0));

    let schema = app.world().resource::<nvf_assets::GameData>().schema.clone();
    let vfs = fnv_vfs::Vfs::open(files.path(), &[]).unwrap();
    app.insert_resource(nvf_assets::GameData::new(Arc::new(vfs), schema))
        .insert_resource(script)
        .init_resource::<Time>()
        .add_plugins(ShotFxPlugin);
    let root = app.world_mut().spawn((WorldRoot, Transform::IDENTITY, Visibility::Inherited)).id();
    app.update();
    (app, root, files)
}

#[test]
fn temp_particle_script_request_spawns_a_nif_and_expires() {
    let (mut app, root, _files) = spawn_temp_particle(1.25);
    app.update();
    let world = app.world_mut();
    let (entity, pose, expiry, parent) = world.query_filtered::<(Entity, &Transform, &TempParticleExpiry, &ChildOf), With<crate::particles::ModelEmitter>>()
        .single(world).unwrap();
    assert_eq!(parent.parent(), root);
    assert_eq!(pose.translation, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(pose.scale, Vec3::splat(2.0));
    assert!((pose.rotation * Vec3::Z).abs_diff_eq(Vec3::Y, 1e-6));
    assert_eq!(expiry.0, 1.25);
    assert!(world.query::<&Mesh3d>().iter(world).count() > 0);
    world.resource_mut::<Time>().advance_by(std::time::Duration::from_millis(1250));
    app.update();
    let world = app.world_mut();
    assert!(world.get_entity(entity).is_err());
    assert_eq!(world.query::<&Mesh3d>().iter(world).count(), 0);
}

#[test]
fn temp_particle_large_finite_duration_caps_and_expires_at_the_boundary() {
    let (mut app, _, _files) = spawn_temp_particle(100_000_000.0);
    let world = app.world_mut();
    let (entity, expiry) = world.query::<(Entity, &TempParticleExpiry)>().single(world).unwrap();
    assert_eq!(expiry.0, MAX_TEMP_PARTICLE_SECONDS);
    let max = std::time::Duration::from_secs_f64(MAX_TEMP_PARTICLE_SECONDS);
    let frame = std::time::Duration::from_millis(16);
    world.resource_mut::<Time>().advance_by(max - frame);
    app.update();
    assert!(app.world().get_entity(entity).is_ok());
    app.world_mut().resource_mut::<Time>().advance_by(frame);
    app.update();
    assert!(app.world().get_entity(entity).is_err());
}
