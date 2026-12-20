use super::{fixture, game, FormId};

#[test]
fn stop_idle_with_or_without_an_idle_form_queues_the_actor_stop() {
    let f = fixture();
    let mut g = game(&f);
    for command in ["PlayerREF.StopIdle", "PlayerREF.StopIdle LooseWake"] {
        let warnings = g.run_source(command, Default::default()).unwrap();
        assert!(warnings.is_empty(), "{command}: {warnings:?}");
        assert_eq!(std::mem::take(&mut g.gaps.idle_stops), vec![FormId::PLAYER_REF]);
    }
}
