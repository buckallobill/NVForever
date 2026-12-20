//! Trait 3 through the scripted launch and physical hit consumers [design, #5656].
use super::*;
use bevy::ecs::message::Messages;

fn clone_projectile(app: &mut App) -> u32 {
    let XVal::Ref(clone) = query(app, "ref r\nlet r := TempCloneForm OwnedProjectile 1\nSetFunctionValue r") else {
        panic!("expected a temporary projectile clone");
    };
    clone
}

fn aim_at_target(app: &mut App, target: u32, distance: f32) {
    // The fixture fires along +Y from [10, 20, 94].
    let y = 20.0 + distance;
    query(app, &format!("ref r\nlet r := StringToRef \"{target:08X}\"\nr.SetPos X 10\nr.SetPos Y {y}\nr.SetPos Z 30"));
    app.world_mut().resource_mut::<PhysState>().world.set_actor_volume(target, fnv_phys::HitVolume {
        feet: [10.0, y, 30.0], radius: 8.0, height: 120.0, dead: false,
    });
}

fn check_shot(app: &mut App, target: u32, projectile: FormId, range: f32, hit: bool) {
    fire(app, "OwnedGun", false);
    let c = app.world().resource::<Combat>();
    let shot = c.flying.last().unwrap();
    assert_eq!((shot.proj, shot.p.range), (projectile, range));
    assert_eq!(c.forms.projectiles[&PROJ].range, 5000.0);

    let mut hit_target = false;
    for _ in 0..30 {
        tick(app);
        hit_target |= app.world_mut().resource_mut::<Messages<ActorHit>>().drain().any(|h| h.form_id == target);
        let c = app.world().resource::<Combat>();
        if c.flying.is_empty() && c.pending.is_empty() {
            assert_eq!(hit_target, hit, "target hit for {projectile} at range {range}");
            return;
        }
    }
    panic!("shot did not finish for {projectile} at range {range}");
}

#[test]
fn fireweapon_uses_projectile_range_and_isolates_clone_snapshots() {
    let mut app = app();
    let XVal::Ref(target) = query(&mut app, "SetFunctionValue (Player.PlaceAtMe 0x00000007 1)") else {
        panic!("expected a target reference");
    };
    aim_at_target(&mut app, target, 165.0);
    check_shot(&mut app, target, PROJ, 5000.0, true);
    let untouched = clone_projectile(&mut app);

    query(&mut app, "SetProjectileTraitNumeric OwnedProjectile 3 80");
    let snapshot = clone_projectile(&mut app);
    aim_at_target(&mut app, target, 65.0);
    check_shot(&mut app, target, PROJ, 80.0, true);
    aim_at_target(&mut app, target, 165.0);
    check_shot(&mut app, target, PROJ, 80.0, false);

    query(&mut app, &format!("SetProjectileTraitNumeric OwnedProjectile 3 200\nSetAmmoProjectile OwnedAmmo {snapshot:#010X}"));
    check_shot(&mut app, target, FormId(snapshot), 80.0, false);
    query(&mut app, &format!("SetAmmoProjectile OwnedAmmo {untouched:#010X}"));
    check_shot(&mut app, target, FormId(untouched), 5000.0, true);
    query(&mut app, "SetAmmoProjectile OwnedAmmo OwnedProjectile");
    check_shot(&mut app, target, PROJ, 200.0, true);
}
