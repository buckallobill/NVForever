//! A topic with a name but no line of its own, reached only through a line it shares
//! (INFC / INFX, "Shared Infos", dialogue.md §1.2), offered in the topic list after an
//! answer adds it (#10550). The shape of Veronica's first talk at the 188, with our own ids
//! and texts [observed: p168na-p168nd, FalloutNV.esm]:
//!
//! - her question offers a yes (Say Once) and a refusal;
//! - the refusal adds a topic that has a name but no line, and whose record connects it
//!   to the line of the yes;
//! - the original offers that topic beside Goodbye, in that talk and in later ones.

use super::*;

const T_ASKS: u32 = 0xC70;
const T_YES: u32 = 0xC71;
const T_REFUSE: u32 = 0xC72;
const T_COME_BACK: u32 = 0xC73;
const ASKS: u32 = 0xC80;
const YES: u32 = 0xC81;
const REFUSED: u32 = 0xC82;

fn line(id: u32, text: &'static str) -> L {
    L { id, quest: QA, speaker: Some(NPC1), responses: vec![(1, text, 0)], ..L::default() }
}

fn fixture_10550() -> Fixture {
    let asks = topic(T_ASKS, "RecruitAsks", "May I come?", topic_type::TOPIC, 0, 50.0, vec![L { choices: vec![T_YES, T_REFUSE], ..line(ASKS, "May I?") }]);
    let go = topic(T_YES, "RecruitYes", "Count me in.", topic_type::TOPIC, 0, 50.0, vec![L { flags: info_flag::SAY_ONCE, ..line(YES, "Off we go.") }]);
    let refuse = topic(T_REFUSE, "RecruitRefuse", "Not today.", topic_type::TOPIC, 0, 50.0, vec![L { add: vec![T_COME_BACK], end: Some("5"), ..line(REFUSED, "Suit yourself.") }]);
    let back = topic_sharing(T_COME_BACK, "RecruitComeBack", "About that offer.", topic_type::TOPIC, 0, 50.0, &[(QA, YES, 0)], vec![]);
    fixture_bytes(&[plugin_bytes(), top(b"DIAL", &[asks, go, refuse, back].concat())].concat())
}

/// After the refusal the topic that has no line of its own is offered with the topic list,
/// in that talk and in the next one, and choosing it says the line it shares
/// [observed: capture `p212_veronica_asked_later_10550`, 2026-12-29; `GameData::lines_tried`].
#[test]
fn a_topic_with_no_line_of_its_own_is_offered_by_the_line_it_shares() {
    let f = fixture_10550();
    assert!(f.data.lines_by_priority(FormId(T_COME_BACK)).is_empty(), "no line of its own");
    assert_eq!(f.data.lines_tried(FormId(T_COME_BACK)), vec![FormId(YES)]);
    let mut g = game(&f);
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_ASKS))), Ok(FormId(ASKS)));
    listen(&mut g);
    assert_eq!(pick(&mut g, T_REFUSE), FormId(REFUSED));
    listen(&mut g);
    assert!(offered(&g).contains(&T_COME_BACK), "in that talk: {:X?}", offered(&g));
    assert!(g.dialogue_choices().iter().any(|c| c.goodbye), "beside a Goodbye: {:X?}", offered(&g));
    assert!(g.end_dialogue());
    // A later talk opens with the greeting that leads to the topic list (`at_topic_list`).
    g.said.insert((actor(), FormId(A_FIRST)));
    assert_eq!(g.start_dialogue(actor(), None), Ok(FormId(A_LATER)));
    listen(&mut g);
    assert!(offered(&g).contains(&T_COME_BACK), "in a later talk: {:X?}", offered(&g));
    assert_eq!(pick(&mut g, T_COME_BACK), FormId(YES), "says the line it shares");
}

/// The player's talk is closed while the answer the player chose is still being said (a script,
/// the walkthrough's end_talk): the line teaches none of its Add Topics and its end script does
/// not run, so later talks do not offer the way back [observed: the original, captures p213,
/// 2026-12-30, closed by CloseAllMenus, 2 of 2; #10550].
#[test]
fn a_line_cut_by_a_closed_talk_teaches_nothing() {
    let f = fixture_10550();
    let mut g = refusing(&f);
    assert!(g.end_dialogue(), "closed");
    assert!(!g.player.topics.contains(&FormId(T_COME_BACK)), "not learned");
    assert_eq!(out(&g), 0.0, "its end script did not run");
    assert!(!offered_later(&mut g).contains(&T_COME_BACK), "nor offered in a later talk");
}

/// The player clicks the same answer away: it is over early, not cut, so it teaches its topics
/// and runs its end script [observed: the same captures, a click skips the line and the topic is
/// offered in later talks, 2 of 2].
#[test]
fn a_line_the_player_skips_teaches_its_topics() {
    let f = fixture_10550();
    let mut g = refusing(&f);
    while g.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
        assert!(g.skip_response());
    }
    assert!(g.player.topics.contains(&FormId(T_COME_BACK)));
    assert!(g.end_dialogue());
    assert!(offered_later(&mut g).contains(&T_COME_BACK));
}

/// The world ends the talk during the line where the original's would have gone on (a co-op
/// player down or on a loading screen, a seamless door that leaves the speaker behind): the
/// player keeps the way back [design, #10550]. A co-op player who walks off hears the line out
/// first, so it teaches as usual.
#[test]
fn a_talk_the_world_ends_still_teaches_the_lines_topics() {
    let f = fixture_10550();
    let mut g = refusing(&f);
    assert!(g.break_off_dialogue());
    assert_eq!(out(&g), 0.0, "its end script did not run");
    assert!(offered_later(&mut g).contains(&T_COME_BACK), "down, a loading screen, a door");

    let mut h = refusing(&f);
    assert!(!h.break_off_after_line("walked away"), "waits for the line");
    listen(&mut h);
    assert!(h.dialogue.is_none(), "closed after it");
    assert!(offered_later(&mut h).contains(&T_COME_BACK), "walked away");
}

/// The talk up to the refusal, which is being said.
fn refusing(f: &Fixture) -> Game<'_> {
    let mut g = game(f);
    assert_eq!(g.start_dialogue(actor(), Some(FormId(T_ASKS))), Ok(FormId(ASKS)));
    listen(&mut g);
    assert_eq!(pick(&mut g, T_REFUSE), FormId(REFUSED));
    assert!(g.dialogue.as_ref().is_some_and(|c| c.line.is_some()), "the answer is being said");
    g
}

/// What a later talk offers.
fn offered_later(g: &mut Game) -> Vec<u32> {
    g.said.insert((actor(), FormId(A_FIRST)));
    assert_eq!(g.start_dialogue(actor(), None), Ok(FormId(A_LATER)));
    listen(g);
    offered(g)
}
