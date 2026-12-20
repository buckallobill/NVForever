//! A Find package can reach the player while dialogue is already holding its greeting.

use super::*;
use fnv_ai::errand::Errand;
use fnv_game::cond::{Cmp, Condition, Operand, RunOn};
use fnv_game::functions::Ctx;
use fnv_script::vm::{ArgValue, Value};

fn waiting_find(talked_to_pc: Cmp) -> Fixture {
    let mut f = fixture();
    f.data.package_defs.get_mut(&FormId(P_FIND_PLAYER)).unwrap().conditions.push(Condition {
        cmp: talked_to_pc,
        or: false,
        run_on: RunOn::Subject,
        function: 50, // GetTalkedToPC
        params: vec![],
        rhs: Operand::Value(0.0),
    });
    f
}

fn player_talks_before_force_greet(s: &mut Sim<'_>) {
    let actor = FormId(R_FINDER);
    // Prime the periodic scanner before dialogue pauses it.
    s.game.tick();
    assert_eq!(s.game.evaluate_package(actor), Some(FormId(P_FIND_PLAYER)));
    s.game.start_dialogue(actor, None).unwrap();
    assert!(s.game.extra[&actor].talked_to_pc);
    s.run(0.25);
    assert_eq!(s.talks(), 0);
    assert!(matches!(s.agent(R_FINDER).errand, Some(Errand::Find { at: Some(FormId::PLAYER_REF), .. })));
    assert!(s.game.end_dialogue());
    s.game.tick();
    assert_eq!(s.game.current_package(actor), Some(FormId(P_FIND_PLAYER)));
}

fn assert_invalid_find_finishes(s: &mut Sim<'_>) {
    let actor = FormId(R_FINDER);
    s.ai.update(&mut s.game, &s.nav, 0.25);
    assert_eq!(s.game.dialogue_actor(), None);
    assert_eq!(s.talks(), 0);
    assert!(s.agent(R_FINDER).errand.is_none());
    assert!(s.game.extra[&actor].package_goal_met);
    assert_eq!(s.game.update_package(actor), None);
}

#[test]
fn find_force_greet_skips_a_package_whose_condition_the_conversation_invalidated() {
    let f = waiting_find(Cmp::Eq);
    let mut s = sim(&f, R_FINDER, CORNER);
    player_talks_before_force_greet(&mut s);

    assert_invalid_find_finishes(&mut s);
}

#[test]
fn invalid_find_force_greet_releases_a_must_complete_package() {
    let mut f = waiting_find(Cmp::Eq);
    f.data.package_defs.get_mut(&FormId(P_FIND_PLAYER)).unwrap().flags |= flags::MUST_COMPLETE;
    let mut s = sim(&f, R_FINDER, CORNER);
    player_talks_before_force_greet(&mut s);

    assert_eq!(s.game.package_held(FormId(R_FINDER)), Some("must complete"));
    assert_invalid_find_finishes(&mut s);
}

#[test]
fn invalid_find_force_greet_releases_a_script_package() {
    let f = waiting_find(Cmp::Eq);
    let mut s = sim(&f, R_FINDER, CORNER);
    let actor = FormId(R_FINDER);
    let opcode = s.game.data.table.by_name("AddScriptPackage").unwrap();
    let ctx = Ctx { unit: "test".into(), opcode, on: Some(actor), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    s.game.call_function(&ctx, &[ArgValue::Value(Value::Ref(P_FIND_PLAYER))]);
    player_talks_before_force_greet(&mut s);

    assert_eq!(s.game.extra[&actor].script_package, Some(FormId(P_FIND_PLAYER)));
    assert_invalid_find_finishes(&mut s);
    assert_eq!(s.game.extra[&actor].script_package, None);
}

#[test]
fn find_force_greet_resumes_when_its_package_condition_still_passes() {
    let f = waiting_find(Cmp::Ge);
    let mut s = sim(&f, R_FINDER, CORNER);
    player_talks_before_force_greet(&mut s);

    s.ai.update(&mut s.game, &s.nav, 0.25);

    assert_eq!(s.game.dialogue_actor(), Some(FormId(R_FINDER)));
    assert_eq!(s.talks(), 1);
    assert!(s.game.extra[&FormId(R_FINDER)].package_goal_met);
}

#[test]
fn invalidated_find_force_greet_can_restart_when_reevaluation_selects_it_again() {
    let f = waiting_find(Cmp::Eq);
    let mut s = sim(&f, R_FINDER, CORNER);
    let actor = FormId(R_FINDER);
    let package = FormId(P_FIND_PLAYER);
    player_talks_before_force_greet(&mut s);

    s.ai.update(&mut s.game, &s.nav, 0.25);
    assert!(s.agent(R_FINDER).errand.is_none());
    assert!(s.game.extra[&actor].package_goal_met);
    assert_eq!(s.talks(), 0);

    s.game.extra.get_mut(&actor).unwrap().talked_to_pc = false;
    assert_eq!(s.game.current_package(actor), Some(package));
    assert_eq!(s.game.update_package(actor), Some(package));
    assert!(!s.game.extra[&actor].package_goal_met);
    s.run(1.0);

    assert_eq!(s.game.dialogue_actor(), Some(actor));
    assert_eq!(s.talks(), 1);
}
