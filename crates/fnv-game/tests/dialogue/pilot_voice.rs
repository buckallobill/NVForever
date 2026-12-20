use super::*;

#[test]
fn silent_pilot_keeps_responses_begin_end_and_goodbye() {
    let f = fixture();
    let mut g = game(&f);
    let normal = g.line_seconds(actor(), FormId(A_FIRST));
    g.cfg.fast_silent_voice = true;
    let shorter = g.line_seconds(actor(), FormId(A_FIRST));
    assert!((0.09..=0.11).contains(&shorter) && shorter < normal);
    let mark = g.softlock_seen.lines_begun;
    assert_eq!(g.start_dialogue(actor(), None), Ok(FormId(A_FIRST)));
    assert_eq!(out(&g), 1.0);
    assert!(
        g.softlock_seen
            .lines_since(mark)
            .any(|info| info == FormId(A_FIRST))
    );
    assert_eq!(g.dialogue_emotion(actor()), 3);
    g.frames(3);
    assert_eq!(g.dialogue_emotion(actor()), 5);
    assert_eq!(out(&g), 1.0);
    g.frames(3);
    assert_eq!(out(&g), 2.0);
    assert_eq!(pick(&mut g, T_BYE), FormId(C_BYE));
    assert!(g.dialogue.is_some());
    g.frames(6);
    assert_eq!(out(&g), 9.0);
    assert!(g.dialogue.is_none());
}

#[test]
fn silent_pilot_finishes_say_to_through_the_same_event_path() {
    let f = fixture();
    let mut g = game(&f);
    g.cfg.fast_silent_voice = true;
    let mark = g.softlock_seen.lines_begun;
    let (speaker, target) = (FormId(NPC1_REF), FormId(NPC2_REF));
    assert_eq!(
        g.say(speaker, Some(target), FormId(T_ARGUE), true),
        Some(FormId(K_OPEN))
    );
    assert!(g.is_talking(speaker));
    g.frames(6);
    assert!(!g.is_talking(speaker));
    assert!(
        g.softlock_seen
            .lines_since(mark)
            .any(|info| info == FormId(K_OPEN))
    );
    assert!(g.events.iter().any(|e| matches!(
        e.kind, EventKind::LineStarted { speaker: who, info, .. } if who == speaker && info == FormId(K_OPEN)
    )));
    let ended = g
        .events
        .iter()
        .filter(|e| {
            matches!(
                e.kind, EventKind::LineEnded { info, cut: false, .. } if info == FormId(K_OPEN)
            )
        })
        .count();
    assert_eq!(ended, 1);
}
