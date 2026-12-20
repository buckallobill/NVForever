use super::itr_playback_event;

#[test]
fn only_firing_edges_have_itr_events() {
    assert!(itr_playback_event(false, false).is_none());
    assert!(itr_playback_event(true, true).is_none());
    assert_eq!(itr_playback_event(false, true).unwrap().1, "ITR:OnVATSEnter");
    assert_eq!(itr_playback_event(true, false).unwrap().1, "ITR:OnVATSLeave");
}
