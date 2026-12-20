use super::*;

#[test]
fn itr_events_are_emitted_only_on_kill_camera_edges() {
    let target = Some(FormId::PLAYER_REF);
    assert!(itr_killcam_event(None, None).is_none());
    assert!(itr_killcam_event(target, target).is_none());
    assert_eq!(itr_killcam_event(None, target).unwrap().1, "ITR:OnKillCamStart");
    assert_eq!(itr_killcam_event(target, None).unwrap().1, "ITR:OnKillCamEnd");
}
