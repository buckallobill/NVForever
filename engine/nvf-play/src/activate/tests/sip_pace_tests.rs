//! The pace of drinking from water sources ([`SipPace`], #5896).
use super::*;

const FOUNTAIN: u32 = 0x000A_FA46;
const SINK: u32 = 0x0001_2345;

#[test]
fn tapping_faster_drinks_no_faster() {
    let mut p = SipPace::default();
    // The report's presses: 0.09-0.12 s apart.
    let sips: Vec<bool> = [0.0, 0.12, 0.21, 0.33, 1.05].iter().map(|&t| {
        let s = p.sip(FOUNTAIN, true, true, t);
        p.release();
        s
    }).collect();
    assert_eq!(sips, [true, false, false, false, true]);
}

#[test]
fn holding_activate_keeps_drinking_at_the_pace() {
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, 0.0));
    // Held: a sip each SIP_SECONDS, none between.
    let held: Vec<bool> = (1..=12).map(|i| p.sip(FOUNTAIN, false, true, i as f32 * 0.25)).collect();
    assert_eq!(held, [false, false, false, true, false, false, false, true, false, false, false, true]);
    // Let go: nothing more until a press.
    p.release();
    assert!(!p.sip(FOUNTAIN, false, false, 5.0));
    assert!(p.sip(FOUNTAIN, true, true, 5.0));
}

#[test]
fn a_hold_carried_onto_other_water_does_not_drink() {
    let mut p = SipPace::default();
    assert!(p.sip(FOUNTAIN, true, true, 0.0));
    assert!(!p.sip(SINK, false, true, 2.0), "the hold began on the fountain");
    assert!(p.sip(SINK, true, true, 2.1), "a press on the sink drinks");
}
