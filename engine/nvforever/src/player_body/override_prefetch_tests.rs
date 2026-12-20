use super::*;

#[test]
fn only_the_latest_complete_override_set_reaches_the_rig() {
    let previous = Arc::new(HashMap::from([("idle.kf".into(), vec!["previous/idle.kf".into()])]));
    let stale = Arc::new(HashMap::from([("idle.kf".into(), vec!["stale/idle.kf".into()])]));
    let newest = Arc::new(HashMap::from([("idle.kf".into(), vec!["new/idle.kf".into()])]));
    let mut view = PlayerOverrides {
        paths: vec!["stale/idle.kf".into()],
        active: previous.clone(),
        pending: Some(stale),
    };
    view.activate_ready(|_| false);
    assert!(Arc::ptr_eq(&view.active, &previous));

    view.paths = vec!["new/idle.kf".into(), "new/walk.kf".into()];
    view.pending = Some(newest.clone());
    view.activate_ready(|path| path.ends_with("idle.kf"));
    assert!(Arc::ptr_eq(&view.active, &previous));
    view.activate_ready(|_| true);
    assert!(Arc::ptr_eq(&view.active, &newest));
    assert!(view.pending.is_none());
}
