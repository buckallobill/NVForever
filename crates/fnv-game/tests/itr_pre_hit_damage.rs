//! ITR pre-hit callbacks through the combat health-damage path.
#[path = "common/itr_combat.rs"]
mod fixture;

use fixture::{listen, run, with_game, NPC, PLAYER};
use fnv_game::{
    combat::{HitInfo, HitResult, LimbHit, LEFT_MOBILITY},
    functions::actor_value,
    Game,
};

const EVENT: &str = "ITR:OnPreHitDamage";
const PARAMS: &str = "ref target, ref attacker, ref weapon, float damage, int hitLocation";

fn health(game: &mut Game<'_>) -> f64 {
    actor_value(game, NPC, fnv_game::actor_values::HEALTH).unwrap()
}

fn hit(game: &mut Game<'_>, damage: f64) -> HitResult {
    game.hit(NPC, damage, HitInfo { attacker: Some(PLAYER), ..Default::default() })
}

#[test]
fn zero_listener_keeps_normal_hit_damage() {
    with_game(|game| {
        run(game, "CombatNPC.SetAV Health 100");
        let result = hit(game, 20.0);
        assert_eq!(result.dealt, 20.0);
        assert_eq!(result.health, 80.0);
        assert_eq!(health(game), 80.0);
        assert!(game.console_out.is_empty());
    });
}

#[test]
fn dispatch_passes_all_five_arguments_before_health_changes() {
    with_game(|game| {
        run(game, "CombatNPC.SetAV Health 100");
        listen(game, EVENT, PARAMS, r#"PrintC "Hit %i %i %i %.2f %.0f %.2f" target attacker weapon damage hitLocation (target.GetAV Health)"#);
        let info = HitInfo {
            attacker: Some(PLAYER),
            weapon: Some(fnv_sim::FormId(0x811)),
            location: 4,
            ..Default::default()
        };
        assert_eq!(game.hit(NPC, 20.25, info).dealt, 20.25);
        assert_eq!(health(game), 79.75);

        let without_source = HitInfo { location: 2, ..Default::default() };
        assert_eq!(game.hit(NPC, 5.5, without_source).dealt, 5.5);
        assert_eq!(game.console_out, [
            "Hit 00000310 00000014 00000811 20.25 4 100.00",
            "Hit 00000310 00000000 00000000 5.50 2 79.75",
        ]);
        assert_eq!(health(game), 74.25);
    });
}

#[test]
fn explicit_zero_cancels_health_damage() {
    with_game(|game| {
        run(game, "CombatNPC.SetAV Health 100");
        listen(game, EVENT, PARAMS, "SetFunctionValue 0");
        listen(game, EVENT, PARAMS, "SetFunctionValue 2");
        let result = hit(game, 200.0);
        assert_eq!(result.dealt, 0.0);
        assert_eq!(health(game), 100.0);
        assert!(!result.died);
    });
}

#[test]
fn explicit_positive_returns_multiply_health_damage() {
    with_game(|game| {
        run(game, "CombatNPC.SetAV Health 100");
        listen(game, EVENT, PARAMS, "SetFunctionValue 0.5");
        listen(game, EVENT, PARAMS, "SetFunctionValue 1.5");
        assert_eq!(hit(game, 20.0).dealt, 15.0);
        assert_eq!(health(game), 85.0);
    });
}

#[test]
fn non_hit_health_drains_do_not_dispatch() {
    with_game(|game| {
        run(game, "CombatNPC.SetAV Health 100");
        listen(game, EVENT, PARAMS, "SetFunctionValue 0");
        run(game, "CombatNPC.DamageAV Health 10");
        assert_eq!(health(game), 90.0);
        run(game, "CombatNPC.FakeHit PlayerRef 10 0 0 0 1");
        assert_eq!(health(game), 80.0);
        let fall = HitInfo {
            location: -1,
            limb: Some(LimbHit { condition: LEFT_MOBILITY, health_percent: 0.0, damage: 10.0, points: true }),
            ..Default::default()
        };
        assert_eq!(game.hit(NPC, 10.0, fall).dealt, 10.0);
        assert_eq!(health(game), 70.0);
        let drowning = HitInfo { location: -1, ..Default::default() };
        assert_eq!(game.hit_without_lines(NPC, 10.0, drowning).dealt, 10.0);
        assert_eq!(health(game), 60.0);
    });
}

#[test]
fn nested_fake_hit_applies_without_recursing_into_the_callback() {
    with_game(|game| {
        run(game, "CombatNPC.SetAV Health 100");
        listen(game, EVENT, PARAMS, r#"PrintC "Called"
target.FakeHit attacker 5
SetFunctionValue 0"#);
        assert_eq!(hit(game, 20.0).dealt, 0.0);
        assert_eq!(health(game), 95.0);
        assert_eq!(game.console_out, ["Called"]);
    });
}
