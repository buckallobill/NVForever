use super::{fixture, glob, new_game, run, KEY_COUNT, KEY_LAST, ORDER_LOG, PLAIN_COUNT};
use fnv_game::Game;

const KEY: u16 = 34;

fn register(g: &mut Game<'_>) {
    run(g, r#"
SetEventHandler "ITR:OnDoubleTap" (Begin Function {int code}
    set KeyCount to KeyCount + 1
    set KeyLast to code
End)
SetEventHandler "ITR:OnKeyHeld" (Begin Function {int code, float elapsed}
    set PlainCount to PlainCount + 1
    set KeyLast to code
    set OrderLog to elapsed
End)
"#);
}

fn frames(g: &mut Game<'_>, code: Option<u16>, count: usize) {
    g.input.held = code.into_iter().collect();
    for _ in 0..count {
        g.page_tick(1013);
    }
}

#[test]
fn double_tap_fires_once_inside_the_window() {
    let f = fixture();
    let mut g = new_game(&f);
    register(&mut g);
    frames(&mut g, Some(KEY), 1);
    assert_eq!(glob(&g, KEY_COUNT), 0.0, "one press is not a double tap");
    frames(&mut g, None, 4);
    frames(&mut g, Some(KEY), 1);
    assert_eq!(glob(&g, KEY_COUNT), 1.0);
    assert_eq!(glob(&g, KEY_LAST), f32::from(KEY));
    frames(&mut g, None, 1);
    frames(&mut g, Some(KEY), 1);
    assert_eq!(glob(&g, KEY_COUNT), 1.0, "the first pair was consumed");
}

#[test]
fn presses_outside_the_window_and_different_keys_do_not_pair() {
    let f = fixture();
    let mut g = new_game(&f);
    register(&mut g);
    frames(&mut g, Some(KEY), 1);
    frames(&mut g, None, 16);
    frames(&mut g, Some(KEY), 1);
    frames(&mut g, None, 1);
    frames(&mut g, Some(KEY + 1), 1);
    assert_eq!(glob(&g, KEY_COUNT), 0.0);
}

#[test]
fn holding_repeats_with_total_elapsed_time_and_rearms_on_release() {
    let f = fixture();
    let mut g = new_game(&f);
    g.cfg.frame_seconds = 0.01;
    register(&mut g);
    frames(&mut g, Some(KEY), 50);
    assert_eq!(glob(&g, PLAIN_COUNT), 0.0);
    frames(&mut g, Some(KEY), 1);
    assert_eq!(glob(&g, PLAIN_COUNT), 1.0);
    assert_eq!(glob(&g, KEY_LAST), f32::from(KEY));
    assert_eq!(glob(&g, ORDER_LOG), 0.50);
    frames(&mut g, Some(KEY), 24);
    assert_eq!(glob(&g, PLAIN_COUNT), 1.0);
    frames(&mut g, Some(KEY), 1);
    assert_eq!(glob(&g, PLAIN_COUNT), 2.0);
    assert_eq!(glob(&g, ORDER_LOG), 0.75);
    frames(&mut g, None, 50);
    assert_eq!(glob(&g, PLAIN_COUNT), 2.0);
    frames(&mut g, Some(KEY), 50);
    assert_eq!(glob(&g, PLAIN_COUNT), 2.0);
    frames(&mut g, Some(KEY), 1);
    assert_eq!(glob(&g, PLAIN_COUNT), 3.0);
    assert_eq!(glob(&g, ORDER_LOG), 0.50);
    assert_eq!(glob(&g, KEY_COUNT), 0.0);
}

#[test]
fn release_discards_partial_hold_time_and_rearms_a_completed_hold() {
    let f = fixture();
    let mut g = new_game(&f);
    register(&mut g);
    frames(&mut g, Some(KEY), 15);
    frames(&mut g, None, 1);
    frames(&mut g, Some(KEY), 15);
    assert_eq!(glob(&g, PLAIN_COUNT), 0.0);
    frames(&mut g, Some(KEY), 12);
    assert_eq!(glob(&g, PLAIN_COUNT), 1.0);
    frames(&mut g, None, 1);
    frames(&mut g, Some(KEY), 27);
    assert_eq!(glob(&g, PLAIN_COUNT), 2.0);
}

#[test]
fn unregistered_presses_do_not_seed_gestures_and_mouse_codes_are_ignored() {
    let f = fixture();
    let mut g = new_game(&f);
    frames(&mut g, Some(KEY), 1);
    frames(&mut g, None, 1);
    register(&mut g);
    frames(&mut g, Some(KEY), 1);
    frames(&mut g, None, 1);
    let mouse = fnv_game::script_input::MOUSE_BASE;
    frames(&mut g, Some(mouse), 1);
    frames(&mut g, None, 1);
    frames(&mut g, Some(mouse), 27);
    assert_eq!(glob(&g, KEY_COUNT), 0.0);
    assert_eq!(glob(&g, PLAIN_COUNT), 0.0);
}
