//! The pace of drinking from water sources ([`SipPace`], #5896).
use super::*;

const FOUNTAIN: u32 = 0x000A_FA46;
const SINK: u32 = 0x0001_2345;

#[test]
fn tapping_faster_drinks_no_faster() {
    let mut p = SipPace::default();
    // The report's presses: 0.09-0.12 s apart.
    let sips: Vec<bool> = [0.0, 0.12, 0.21, 0.33, 1.05].iter().map(|&t| {
        let s = p.sip(FOUNTAIN, true, true, false, t);
        p.release();
        s
    }).collect();
    assert_eq!(sips, [true, false, false, false, true]);
}

#[test]
fn holding_activate_keeps_drinking_at_the_pace() {
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, false, 0.0));
    // Held: a sip each SIP_SECONDS, none between.
    let held: Vec<bool> = (1..=12).map(|i| p.sip(FOUNTAIN, false, true, false, i as f32 * 0.25)).collect();
    assert_eq!(held, [false, false, false, true, false, false, false, true, false, false, false, true]);
    // Let go: nothing more until a press.
    p.release();
    assert!(!p.sip(FOUNTAIN, false, false, false, 5.0));
    assert!(p.sip(FOUNTAIN, true, true, false, 5.0));
}

#[test]
fn a_hold_carried_onto_other_water_does_not_drink() {
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, false, 0.0));
    assert!(!p.sip(SINK, false, true, false, 2.0), "the hold began on the fountain");
    assert!(p.sip(SINK, true, true, false, 2.1), "a press on the sink drinks");
}

/// #10051: the drink's animation holds the player for about 2.4 s.
#[test]
fn a_held_key_waits_for_the_animation_and_drinks_again_once_it_lets_go() {
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, false, 0.0));
    for i in 1..=9 {
        assert!(!p.sip(FOUNTAIN, false, true, true, i as f32 * 0.25), "asks for nothing at {i}");
    }
    assert!(p.sip(FOUNTAIN, false, true, false, 2.4), "at once when let go: a second and more has passed");
    // A tap during the next one is passed on, to be turned down, and is not a sip.
    p.release();
    assert!(p.sip(FOUNTAIN, true, true, true, 4.5));
    p.release();
    assert!(p.sip(FOUNTAIN, true, true, false, 4.8), "it did not use up the pace");
}

/// #10229: the animation takes the crosshair off the water for a while.
#[test]
fn a_hold_outlasts_the_animation_taking_the_crosshair_off_the_water() {
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, false, 0.0));
    assert!(p.off_water(true, true));
    assert!(!p.sip(FOUNTAIN, false, true, true, 2.0), "back on it, still held by the animation");
    assert!(p.sip(FOUNTAIN, false, true, false, 2.4), "drinks again once let go");
    // Back on other water: the hold was not on that.
    assert!(p.off_water(true, true));
    assert!(!p.sip(SINK, false, true, false, 4.8));
}

#[test]
fn letting_go_or_looking_away_once_free_ends_the_hold() {
    // Activate let go during the animation, then down again before the water is back.
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, false, 0.0));
    assert!(!p.off_water(false, true));
    assert!(p.off_water(true, true), "held on nothing");
    assert!(!p.sip(FOUNTAIN, false, true, false, 2.4));
    // Off the water with the player free.
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, false, 0.0));
    assert!(p.off_water(true, true));
    assert!(!p.off_water(true, false));
    assert!(!p.sip(FOUNTAIN, false, true, false, 3.0));
}
