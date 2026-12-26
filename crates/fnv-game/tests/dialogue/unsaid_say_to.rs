//! SayTo calls that say nothing, and the pace of the SayToDone blocks that ask again
//! (`Game::run_unsaid_ends`, #9352; docs/spec-notes/scripts.md §7.7).

use super::*;
use fnv_game::game::{menus, InstKey, SAY_TO_REPEAT_SECONDS};

const ASKER_SCRIPT: u32 = 0xAC0;
const T_AGAIN: u32 = 0xAC1;
const L_AGAIN: u32 = 0xAC2;
const T_CHAIN_A: u32 = 0xAC3;
const T_CHAIN_B: u32 = 0xAC4;
const T_CHAIN_C: u32 = 0xAC5;
const T_AGAIN_2: u32 = 0xAC6;
const T_AGAIN_3: u32 = 0xAC7;
const T_STARTER: u32 = 0xAC8;
const T_CYCLE: u32 = 0xAC9;
const PARTNER_SCRIPT: u32 = 0xACA;
/// The script's variables: how often each topic's block ran.
const N_AGAIN: u16 = 1;
const N_A: u16 = 2;
const N_B: u16 = 3;
const N_C: u16 = 4;
const N_AGAIN_2: u16 = 5;
const N_AGAIN_3: u16 = 6;
const N_CYCLE: u16 = 7;
/// TalkerREF's: how often its block for the cycle ran.
const N_PARTNER: u16 = 1;

/// ChatterREF with a script of the shape of the Sierra Madre casino's loudspeaker's
/// (DeadMoney.esm SCPT 0x01013D98) [observed: fnvtool script decompile]: `Begin SayToDone Again` counts and asks for Again once
/// more, with no condition; its one line needs TestGate 1. Again2 and Again3 do the same and
/// have no line. Beside them a chain A, B, C of topics without a line, each block asking for
/// the next; Starter, whose block asks for Again; and Cycle, which ChatterREF's block has
/// TalkerREF ask for and TalkerREF's block ChatterREF (blocks that have another reference
/// say the topic that ended: FalloutNV.esm SCPT 0x0012424B, 0x0012424C [observed: fnvtool
/// script decompile]).
fn asker_fixture() -> Fixture {
    let r = |i: u16| var(b'r', i);
    let count = |v: u16| set(var(b's', v), ex(&[var(b's', v), a("1"), a("+")]));
    let say_to = |topic: u16| st(0x1034, &[le16(2), r(1), r(topic)].concat());
    let block = |topic: u16, body: Vec<u8>| (0x07, Some([le16(1), r(topic)].concat()), body);
    let blocks = [
        block(2, [count(N_AGAIN), say_to(2)].concat()),
        block(3, [count(N_A), say_to(4)].concat()),
        block(4, [count(N_B), say_to(5)].concat()),
        block(5, count(N_C)),
        block(6, [count(N_AGAIN_2), say_to(6)].concat()),
        block(7, [count(N_AGAIN_3), say_to(7)].concat()),
        block(8, say_to(2)),
        block(9, [count(N_CYCLE), le16(0x1C), le16(10), say_to(9)].concat()),
    ];
    let vars = [(N_AGAIN, "nAgain"), (N_A, "nA"), (N_B, "nB"), (N_C, "nC"), (N_AGAIN_2, "nAgain2"), (N_AGAIN_3, "nAgain3"), (N_CYCLE, "nCycle")].map(|(i, name)| (u32::from(i), name, 1));
    let refs = [FormId::PLAYER_REF.0, T_AGAIN, T_CHAIN_A, T_CHAIN_B, T_CHAIN_C, T_AGAIN_2, T_AGAIN_3, T_STARTER, T_CYCLE, NPC1_REF];
    // TalkerREF's: `Begin SayToDone Cycle` counts and has ChatterREF ask (references 1 the
    // player, 2 Cycle, 3 ChatterREF).
    let back = [count(N_PARTNER), le16(0x1C), le16(3), say_to(2)].concat();
    let partner = record(b"SCPT", 0, PARTNER_SCRIPT, &[vec![sub(b"EDID", z("PartnerScript"))], unit(0, &script(&[block(2, back)]), &[(u32::from(N_PARTNER), "nPartner", 1)], &[FormId::PLAYER_REF.0, T_CYCLE, NPC2_REF])].concat());
    let scpt = record(b"SCPT", 0, ASKER_SCRIPT, &[vec![sub(b"EDID", z("AskerScript"))], unit(0, &script(&blocks), &vars, &refs)].concat());
    let line = L { id: L_AGAIN, quest: QA, conds: vec![gate(EQ, 1.0)], responses: vec![(1, "Can you hear me?", 0)], ..L::default() };
    let empty = |id: u32, edid: &str| topic(id, edid, "", topic_type::TOPIC, 0, 50.0, vec![]);
    let dial = [
        topic(T_AGAIN, "Again", "", topic_type::TOPIC, 0, 50.0, vec![line]),
        empty(T_CHAIN_A, "ChainA"),
        empty(T_CHAIN_B, "ChainB"),
        empty(T_CHAIN_C, "ChainC"),
        empty(T_AGAIN_2, "Again2"),
        empty(T_AGAIN_3, "Again3"),
        empty(T_STARTER, "Starter"),
        empty(T_CYCLE, "Cycle"),
    ]
    .concat();
    let mut f = fixture_bytes(&[plugin_bytes(), top(b"DIAL", &dial), top(b"SCPT", &[scpt, partner].concat())].concat());
    f.data.form_script.insert(FormId(NPC2), FormId(ASKER_SCRIPT));
    f.data.form_script.insert(FormId(NPC1), FormId(PARTNER_SCRIPT));
    f
}

fn asker() -> FormId {
    FormId(NPC2_REF)
}

fn ask(g: &mut Game, topic: u32) -> Option<FormId> {
    g.say_by_script(asker(), Some(FormId::PLAYER_REF), FormId(topic), true)
}

fn ran(g: &Game, counter: u16) -> f64 {
    g.var(InstKey::Ref { reference: asker() }, counter).num()
}

/// Frames that make up `seconds`.
fn frames_in(g: &Game, seconds: f64) -> u64 {
    (seconds / g.cfg.frame_seconds).round() as u64
}

#[test]
fn a_say_to_done_block_that_asks_again_in_vain_runs_about_once_a_second() {
    let f = asker_fixture();
    let mut g = game(&f);
    assert_eq!(ask(&mut g, T_AGAIN), None);
    assert_eq!(ran(&g, N_AGAIN), 0.0);
    g.tick();
    assert_eq!(ran(&g, N_AGAIN), 1.0, "the first end comes in the next frame");
    let pause = frames_in(&g, SAY_TO_REPEAT_SECONDS);
    g.frames(pause - 1);
    assert_eq!(ran(&g, N_AGAIN), 1.0, "its repeat waits");
    assert_eq!(g.say_to_unsaid, vec![(asker(), FormId(T_AGAIN))], "and is not lost");
    g.tick();
    assert_eq!(ran(&g, N_AGAIN), 2.0);
    g.frames(8 * pause);
    assert_eq!(ran(&g, N_AGAIN), 10.0);
    // A speaker switched off goes on asking at the same pace.
    g.world.set_enabled(asker(), false).unwrap();
    g.frames(5 * pause);
    assert_eq!(ran(&g, N_AGAIN), 15.0);
}

#[test]
fn a_topic_asked_for_again_is_said_once_its_condition_comes_true() {
    let f = asker_fixture();
    let mut g = game(&f);
    ask(&mut g, T_AGAIN);
    g.frames(200);
    assert!(g.speech.is_empty());
    set_global(&mut g, G_GATE, 1.0);
    g.frames(frames_in(&g, SAY_TO_REPEAT_SECONDS));
    assert_eq!(g.speech.iter().map(|s| (s.speaker, s.info)).collect::<Vec<_>>(), vec![(asker(), FormId(L_AGAIN))]);
    // The end of a line that was said is not paced: its block runs as the line ends, and
    // asks for the line again at once.
    let before = ran(&g, N_AGAIN);
    g.speech[0].remaining = 0.0;
    g.tick();
    assert_eq!(ran(&g, N_AGAIN), before + 1.0);
    assert_eq!(g.speech.iter().map(|s| s.info).collect::<Vec<_>>(), vec![FormId(L_AGAIN)]);
}

#[test]
fn a_chain_through_other_topics_goes_on_every_frame() {
    let f = asker_fixture();
    let mut g = game(&f);
    // The topic asked for again waits for its turn meanwhile.
    ask(&mut g, T_AGAIN);
    g.frames(2);
    ask(&mut g, T_CHAIN_A);
    let counts = |g: &Game| [N_A, N_B, N_C].map(|v| ran(g, v));
    g.tick();
    assert_eq!(counts(&g), [1.0, 0.0, 0.0]);
    g.tick();
    assert_eq!(counts(&g), [1.0, 1.0, 0.0]);
    g.tick();
    assert_eq!(counts(&g), [1.0, 1.0, 1.0]);
    assert_eq!(ran(&g, N_AGAIN), 1.0);
}

#[test]
fn several_unsaid_say_tos_of_a_topic_in_a_frame_end_once() {
    let f = asker_fixture();
    let mut g = game(&f);
    for _ in 0..3 {
        ask(&mut g, T_CHAIN_C);
        ask(&mut g, T_AGAIN);
    }
    g.tick();
    assert_eq!((ran(&g, N_C), ran(&g, N_AGAIN)), (1.0, 1.0));
    g.frames(3 * frames_in(&g, SAY_TO_REPEAT_SECONDS));
    assert_eq!((ran(&g, N_C), ran(&g, N_AGAIN)), (1.0, 4.0), "no copy is left over");
}

#[test]
fn a_repeats_wait_stands_still_in_a_menu() {
    let f = asker_fixture();
    let mut g = game(&f);
    ask(&mut g, T_AGAIN);
    let half = frames_in(&g, SAY_TO_REPEAT_SECONDS) / 2;
    g.frames(half);
    g.open_menu(menus::STATS);
    g.frames(10 * half);
    assert_eq!(ran(&g, N_AGAIN), 1.0, "nothing runs in the menu");
    g.close_menu();
    g.frames(half);
    assert_eq!(ran(&g, N_AGAIN), 1.0, "nor did its seconds count");
    g.tick();
    assert_eq!(ran(&g, N_AGAIN), 2.0);
}

/// Two speakers whose blocks have each other ask for the same topic: each goes on about once
/// a second, not every other frame.
#[test]
fn two_speakers_asking_each_other_in_vain_are_paced() {
    let f = asker_fixture();
    let mut g = game(&f);
    ask(&mut g, T_CYCLE);
    let counts = |g: &Game| (ran(g, N_CYCLE), g.var(InstKey::Ref { reference: actor() }, N_PARTNER).num());
    g.tick();
    assert_eq!(counts(&g), (1.0, 0.0));
    g.tick();
    assert_eq!(counts(&g), (1.0, 1.0), "the other's first end is not held up");
    g.frames(3 * frames_in(&g, SAY_TO_REPEAT_SECONDS));
    assert_eq!(counts(&g), (4.0, 4.0));
}

/// A line of the topic that starts while its repeat waits takes its place: no block in the
/// middle of the line, one when it ends.
#[test]
fn a_line_said_while_the_repeat_waits_runs_the_block_at_its_end() {
    let f = asker_fixture();
    let mut g = game(&f);
    ask(&mut g, T_AGAIN);
    g.frames(10);
    assert_eq!((ran(&g, N_AGAIN), g.say_to_unsaid.len()), (1.0, 1));
    set_global(&mut g, G_GATE, 1.0);
    assert_eq!(g.say_by_script(asker(), None, FormId(T_AGAIN), false), Some(FormId(L_AGAIN)));
    assert!(g.say_to_unsaid.is_empty());
    set_global(&mut g, G_GATE, 0.0);
    g.speech[0].remaining = 5.0 * SAY_TO_REPEAT_SECONDS;
    g.frames(3 * frames_in(&g, SAY_TO_REPEAT_SECONDS));
    assert_eq!((ran(&g, N_AGAIN), g.speech.len()), (1.0, 1), "no block runs mid-line");
    g.speech[0].remaining = 0.0;
    g.tick();
    assert_eq!((ran(&g, N_AGAIN), g.speech.len()), (2.0, 0), "one runs at its end");
}

/// The same when the line is started by the block of another end of that very frame.
#[test]
fn a_line_started_by_an_earlier_end_of_the_frame_takes_the_later_ones_place() {
    let f = asker_fixture();
    let mut g = game(&f);
    ask(&mut g, T_STARTER);
    ask(&mut g, T_AGAIN);
    assert_eq!(g.say_to_unsaid.len(), 2);
    set_global(&mut g, G_GATE, 1.0);
    g.tick();
    assert_eq!(g.speech.iter().map(|s| s.info).collect::<Vec<_>>(), vec![FormId(L_AGAIN)]);
    assert_eq!(ran(&g, N_AGAIN), 0.0);
    assert!(g.say_to_unsaid.is_empty());
}

/// A save made in the loop as the casino leaves it (three topics of one speaker waiting)
/// loads and recovers: the three run in the first frame, and after that one a frame at most,
/// each about once a second. What is written is the list as before, with no field of its own.
#[test]
fn a_save_made_in_the_loop_recovers() {
    let f = asker_fixture();
    let mut g = game(&f);
    let topics = [T_AGAIN, T_AGAIN_2, T_AGAIN_3].map(|t| (asker(), FormId(t)));
    g.say_to_unsaid = topics.to_vec();
    let restore = |g: &Game| {
        let text = serde_json::to_string(&g.snapshot()).unwrap();
        assert!(!text.contains("say_to_paced"));
        let back: GameSnapshot = serde_json::from_str(&text).unwrap();
        let world = World::restore(&f.forms, &f.refs, &back.sim).unwrap();
        fnv_extender::restore(&f.data, world, g.cfg, &back).unwrap()
    };
    let counts = |g: &Game| [N_AGAIN, N_AGAIN_2, N_AGAIN_3].map(|v| ran(g, v));
    let mut h = restore(&g);
    assert_eq!(h.say_to_unsaid, topics);
    h.tick();
    assert_eq!(counts(&h), [1.0; 3]);
    let pause = frames_in(&h, SAY_TO_REPEAT_SECONDS);
    let mut before = 3.0;
    // Two frames more than ten seconds: the third topic runs two frames after the first.
    for frame in 0..10 * pause + 2 {
        h.tick();
        let now = counts(&h).iter().sum::<f64>();
        assert!(now - before <= 1.0, "frame {frame}: {} blocks", now - before);
        before = now;
    }
    assert_eq!(counts(&h), [11.0; 3]);
    // Saved while the repeats wait: each once, and the first frame after the load runs them.
    let mut k = restore(&h);
    assert_eq!(k.say_to_unsaid, topics);
    k.tick();
    assert_eq!(counts(&k), [12.0; 3]);
    k.frames(pause - 1);
    assert_eq!(counts(&k), [12.0; 3]);
}
