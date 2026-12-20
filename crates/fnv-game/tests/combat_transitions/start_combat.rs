use super::{fixture, game, reloaded, round, Band, Fixture, FormId, State, RAIDER, RAIDER_REF, WATCHMAN, WATCHMAN_REF};
use fnv_game::awareness::Timers;
use fnv_game::combat::HitInfo;
use fnv_game::unconscious::Cause;

const ATTACKER: FormId = FormId(RAIDER_REF);
const TARGET: FormId = FormId(WATCHMAN_REF);

fn neutral_fixture() -> Fixture {
    let mut fixture = fixture();
    fixture.data.actors.get_mut(&FormId(RAIDER)).unwrap().aggression = Some(0);
    let target = fixture.data.actors.get_mut(&FormId(WATCHMAN)).unwrap();
    target.aggression = Some(0);
    target.confidence = Some(0);
    target.base_health = 100;
    fixture
}

#[test]
fn a_neutral_cowardly_target_remains_available_to_the_shooter_until_it_dies() {
    let fixture = neutral_fixture();
    let mut game = game(&fixture);
    assert!(!game.would_attack(ATTACKER, TARGET));
    assert!(!game.would_attack(TARGET, ATTACKER));
    assert!(game.always_flees(TARGET));

    game.start_combat(ATTACKER, TARGET);
    round(&mut game, 1.0, &[ATTACKER, TARGET], &[(ATTACKER, TARGET, Band::Detected)]);
    assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET));

    // Restraint can be set after the fight has already begun.
    game.extra.entry(TARGET).or_default().restrained = true;
    let hit = HitInfo { attacker: Some(ATTACKER), ..HitInfo::default() };
    for _ in 0..4 {
        round(&mut game, 1.0, &[ATTACKER, TARGET], &[(ATTACKER, TARGET, Band::Detected)]);
        assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET));
        assert_eq!(game.awareness.state(TARGET), State::Normal);
        let wound = game.hit(TARGET, 1.0, hit);
        assert!(wound.dealt > 0.0 && !wound.died);
    }
    assert!(game.hit(TARGET, 10000.0, hit).died);
    game.settle_awareness();
    assert_eq!(game.awareness.state(ATTACKER), State::Normal);
    assert!(!game.awareness.forced.contains(&(ATTACKER, TARGET)));
}

#[test]
fn a_measured_order_survives_a_search_until_stop_combat() {
    let fixture = neutral_fixture();
    let mut game = game(&fixture);
    game.start_combat(ATTACKER, TARGET);
    let timers = Timers::default();
    round(&mut game, timers.lost + 1.0, &[ATTACKER, TARGET], &[(ATTACKER, TARGET, Band::Hidden)]);
    assert_eq!(game.awareness.state(ATTACKER), State::Lost);
    assert_eq!(game.fighting_target_of(ATTACKER), None);
    for _ in 0..game.group_settings().remove_search_count {
        assert!(!game.searched_once(ATTACKER, TARGET));
    }
    round(&mut game, timers.forget_target + timers.alarm + 1.0, &[ATTACKER, TARGET], &[(ATTACKER, TARGET, Band::Hidden)]);
    assert_eq!(game.combat_target_of(ATTACKER), Some(TARGET));
    round(&mut game, 1.0, &[ATTACKER, TARGET], &[(ATTACKER, TARGET, Band::Detected)]);
    assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET));
    game.stop_combat(ATTACKER);
    round(&mut game, 1.0, &[ATTACKER, TARGET], &[(ATTACKER, TARGET, Band::Detected)]);
    assert_eq!(game.awareness.state(ATTACKER), State::Normal);
    assert!(!game.awareness.forced.contains(&(ATTACKER, TARGET)));
}

#[test]
fn a_loaded_neutral_target_can_leave_detection_range_and_be_found_again() {
    let fixture = neutral_fixture();
    let mut game = game(&fixture);
    let drawn = [ATTACKER, TARGET];
    let detected = [(ATTACKER, TARGET, Band::Detected)];
    assert!(!game.would_attack(ATTACKER, TARGET));

    game.start_combat(ATTACKER, TARGET);
    round(&mut game, 1.0, &drawn, &detected);
    assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET));

    let timers = Timers::default();
    round(&mut game, 2.0, &drawn, &[]);
    round(&mut game, timers.lost + 1.0, &drawn, &[]);
    assert_eq!(game.awareness.state(ATTACKER), State::Lost);
    assert_eq!(game.fighting_target_of(ATTACKER), None);
    for _ in 0..game.group_settings().remove_search_count {
        game.searched_once(ATTACKER, TARGET);
    }
    round(&mut game, timers.forget_target + 1.0, &drawn, &[]);
    round(&mut game, 1.0, &drawn, &detected);
    assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET), "the neutral target is still ordered after search");
}

#[test]
fn an_order_resumes_after_either_actor_recovers_from_knockout() {
    let fixture = neutral_fixture();
    let drawn = [ATTACKER, TARGET];
    let detected = [(ATTACKER, TARGET, Band::Detected)];
    for knocked in drawn {
        let mut game = game(&fixture);
        assert!(!game.would_attack(ATTACKER, TARGET));
        game.start_combat(ATTACKER, TARGET);
        round(&mut game, 1.0, &drawn, &detected);
        assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET));

        assert!(game.knock_out(knocked, Cause::Fatigue, None));
        round(&mut game, 1.0, &drawn, &detected);
        assert!(!game.would_attack(ATTACKER, TARGET));
        assert_eq!(game.fighting_target_of(ATTACKER), None);

        let dt = Timers::default().forget_target + 1.0;
        // The ragdolled actor remains loaded but is omitted from detection pairs.
        round(&mut game, dt, &drawn, &[]);
        assert_eq!(game.fighting_target_of(ATTACKER), None);
        let mut game = reloaded(&fixture, &game, false);
        assert!(game.tick_knockouts(dt).contains(&knocked));
        game.finish_getting_up(knocked);
        assert!(game.knockout(knocked).is_none());
        round(&mut game, 1.0, &drawn, &detected);
        assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET), "the order resumes after {knocked:?} gets up");
    }
}

#[test]
fn an_offscreen_order_survives_knockout_before_first_measurement() {
    let fixture = neutral_fixture();
    let drawn = [ATTACKER, TARGET];
    let detected = [(ATTACKER, TARGET, Band::Detected)];
    for measured_while_down in [false, true] {
        let mut game = game(&fixture);
        assert!(!game.would_attack(ATTACKER, TARGET));
        round(&mut game, 1.0, &[], &[]);
        game.start_combat(ATTACKER, TARGET);
        assert!(game.knock_out(TARGET, Cause::Fatigue, None));

        if measured_while_down {
            // A pair evaluated while the target is down cannot make it a combat target.
            round(&mut game, 1.0, &drawn, &detected);
        }
        round(&mut game, 1.0, &[], &[]);
        assert!(!game.would_attack(ATTACKER, TARGET));
        assert_eq!(game.fighting_target_of(ATTACKER), None);

        let dt = Timers::default().forget_target + 1.0;
        round(&mut game, dt, &[], &[]);
        let mut game = reloaded(&fixture, &game, false);
        assert!(game.tick_knockouts(dt).contains(&TARGET));
        game.finish_getting_up(TARGET);
        assert!(game.knockout(TARGET).is_none());

        round(&mut game, 1.0, &[], &[]);
        assert_eq!(game.fighting_target_of(ATTACKER), None);
        round(&mut game, 1.0, &drawn, &detected);
        assert_eq!(game.fighting_target_of(ATTACKER), Some(TARGET), "the first detection resumes the offscreen order after recovery");
    }
}

#[test]
fn disabling_killing_or_stopping_clears_a_suspended_offscreen_order() {
    enum EndOrder {
        Disable,
        Death,
        StopCombat,
    }

    let fixture = neutral_fixture();
    for end in [EndOrder::Disable, EndOrder::Death, EndOrder::StopCombat] {
        let mut game = game(&fixture);
        game.start_combat(ATTACKER, TARGET);
        assert!(game.knock_out(TARGET, Cause::Fatigue, None));
        round(&mut game, 1.0, &[], &[]);
        assert!(game.awareness.forced.contains(&(ATTACKER, TARGET)));
        assert_eq!(game.fighting_target_of(ATTACKER), None);

        match end {
            EndOrder::Disable => game.world.set_enabled(TARGET, false).unwrap(),
            EndOrder::Death => {
                assert!(game.kill(TARGET, None));
            }
            EndOrder::StopCombat => game.stop_combat(ATTACKER),
        }
        game.settle_awareness();
        assert!(!game.awareness.forced.contains(&(ATTACKER, TARGET)));
        assert!(game.awareness.get(ATTACKER).is_none_or(|a| !a.scripted.contains(&TARGET)));
    }
}

#[test]
fn either_actor_unloading_clears_an_order_after_both_have_loaded() {
    let fixture = neutral_fixture();
    let drawn = [ATTACKER, TARGET];
    let detected = [(ATTACKER, TARGET, Band::Detected)];
    for still_loaded in drawn {
        let mut game = game(&fixture);
        game.start_combat(ATTACKER, TARGET);
        round(&mut game, 1.0, &drawn, &detected);
        assert!(game.awareness.forced.contains(&(ATTACKER, TARGET)));

        round(&mut game, 2.0, &[still_loaded], &[]);
        assert!(!game.awareness.forced.contains(&(ATTACKER, TARGET)));
        round(&mut game, 1.0, &drawn, &detected);
        assert!(!game.would_attack(ATTACKER, TARGET));
        assert_eq!(game.fighting_target_of(ATTACKER), None);
    }
}

#[test]
fn disabling_or_deleting_the_target_clears_the_order() {
    let fixture = fixture();
    for deleted in [false, true] {
        let mut game = game(&fixture);
        game.start_combat(ATTACKER, TARGET);
        if deleted {
            game.world.set_deleted(TARGET, true).unwrap();
        } else {
            game.world.set_enabled(TARGET, false).unwrap();
        }
        game.settle_awareness();
        assert_eq!(game.awareness.state(ATTACKER), State::Normal);
        assert_eq!(game.combat_target_of(ATTACKER), None);
        assert!(!game.awareness.forced.contains(&(ATTACKER, TARGET)));
    }
}
