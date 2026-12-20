//! Allies who see the player only assist against foes in their loaded space.

use super::*;

fn ally_sees_player_in_fight(g: &mut Game) {
    const SET_ALLY: u16 = 0x1079;
    let player = FormId::PLAYER_REF;
    let helper = FormId(HELPER_REF);
    g.set_actor_place(player, Some(FormId(CELL)), [0.0; 3], 0.0).unwrap();
    let ctx = Ctx { unit: "test".into(), opcode: SET_ALLY, on: None, self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
    g.call_function(&ctx, &[form(RATS), form(PLAYER_FACTION)]);
    assert_eq!(g.reaction_to(helper, player), fnv_game::provocation::ALLY);
    fighting(g, BANDIT_REF, PLAYER);
    g.detection.record(helper, player, Detection { value: 5.0, band: Band::Detected, ..Default::default() }, g.time);
}

#[test]
fn call_allies_ignores_an_attacker_in_another_loaded_interior() {
    let f = fixture();
    let mut g = game(&f);
    ally_sees_player_in_fight(&mut g);
    let (bandit, helper) = (FormId(BANDIT_REF), FormId(HELPER_REF));
    g.set_actor_place(bandit, Some(FormId(OTHER_CELL)), [0.0; 3], 0.0).unwrap();
    g.set_coop_cells([FormId(OTHER_CELL)].into_iter().collect());
    assert!(g.loaded_cells.contains(&FormId(OTHER_CELL)));
    assert!(g.present(bandit));

    assert_eq!(g.call_allies(), 0);
    assert!(!g.provocations.holds(helper, bandit));
}

#[test]
fn call_allies_ignores_a_disabled_attacker_in_the_same_cell() {
    let f = fixture();
    let mut g = game(&f);
    ally_sees_player_in_fight(&mut g);
    let (bandit, helper) = (FormId(BANDIT_REF), FormId(HELPER_REF));
    g.world.set_enabled(bandit, false).unwrap();
    assert!(!g.present(bandit));

    assert_eq!(g.call_allies(), 0);
    assert!(!g.provocations.holds(helper, bandit));
}

#[test]
fn call_allies_assists_against_alert_and_combat_foes_in_the_same_cell() {
    let f = fixture();
    let (bandit, helper) = (FormId(BANDIT_REF), FormId(HELPER_REF));
    for state in [State::Alert, State::Combat] {
        let mut g = game(&f);
        ally_sees_player_in_fight(&mut g);
        g.awareness.actors.get_mut(&bandit).unwrap().state = state;

        assert_eq!(g.call_allies(), 1, "{state:?}");
        assert!(g.provocations.holds(helper, bandit));
        assert!(g.awareness.get(helper).unwrap().alarms.iter().any(|x| x.owner == bandit && x.cause == Cause::Ally));
    }
}
