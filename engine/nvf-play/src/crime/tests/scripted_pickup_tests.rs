use super::*;
use std::collections::BTreeSet;

#[test]
fn itr_scripted_pickups_report_each_transfer_after_the_last_copy_is_removed() {
    let target = FormId(IN_THE_SAVE);
    let item = FormId(CARTON);
    let mut sim = sim(vec![item_base(CARTON)], vec![
        PlacedRef { owner: Some(FormId(OWNER)), count: Some(3), ..placed(target.0, CARTON) },
    ]);
    let mut script = ScriptState::over_no_plugins();
    let changes = with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
        let g = &mut rt.game;
        g.run_source(r#"SetEventHandler "ITR:OnSteal" (Begin Function {ref thief, ref target, ref item, ref owner, int count}
PrintC "%i|%g" item count
End)"#, Default::default()).unwrap();
        let from = g.events.len();
        for _ in 0..2 {
            let outcome = g.activate(FormId::PLAYER_REF, target, fnv_game::game::ActMode::Default).unwrap();
            assert_eq!(outcome["count"], 1);
        }
        assert_eq!(g.world.item_count(FormId::PLAYER_REF, item).unwrap(), 2);
        g.world.remove_item(FormId::PLAYER_REF, item, 2).unwrap();
        crate::script::scripted_pickups(&g.events[from..], &BTreeSet::new())
    });
    assert_eq!(sim.world.item_count(FormId::PLAYER_REF, item).unwrap(), 0);
    let mut app = App::new();
    app.insert_resource(sim)
        .insert_resource(script)
        .init_resource::<CrimeStats>()
        .add_message::<RefChanged>()
        .add_message::<ItemsTaken>()
        .add_message::<LockOpened>()
        .add_systems(Update, report_deeds);
    tell(&mut app, &[RefChanged::new(target.0)]);
    tell(&mut app, &changes);
    app.update();
    assert_eq!(judged(&mut app), (2, 2));
    tell(&mut app, &[RefChanged::new(target.0)]);
    app.update();
    let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
    assert_eq!(game.console_out, ["00000100|1", "00000100|1"]);
}
