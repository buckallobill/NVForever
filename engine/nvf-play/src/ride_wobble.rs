//! [design] A hit that does not throw the rider kicks a ridden bike into a wobble
//! (`SetRideWobble from full`). Steering against the lean and easing off saves it; left
//! alone, or steered into, a big one tips the bike.

use std::f32::consts::TAU;

// [design] Severity: a hit at `from` is the least, at `full` it is one.
const LEAST: f32 = 0.25;
const MOST: f32 = 1.25;
const ENERGY_MOST: f32 = 1.6;
/// Lean a hit of severity one adds, and the lean at which the bike is gone.
const KICK: f32 = 17.0_f32.to_radians();
const TIP: f32 = 34.0_f32.to_radians();
/// Energy under which a wobble only dies away, and under which its lean stands up again.
const CALM: f32 = 0.5;
const OVER: f32 = 0.2;
/// How fast the lean falls further per unit of energy above [`CALM`], a second.
const PUSH: f32 = 90.0_f32.to_radians();
const SETTLE: f32 = 7.0_f32.to_radians();
const SAVE: f32 = 100.0_f32.to_radians();
const WRONG: f32 = 35.0_f32.to_radians();
const STAND_UP: f32 = 20.0_f32.to_radians();
/// Seconds after a hit before the bike starts to go, and the seconds that takes to build.
const GRACE: f32 = 0.3;
const BUILD: f32 = 0.5;
const ONE_HIT: f32 = 0.2;
/// Slower than this (game units a second) the rider's feet take it.
const FEET: f32 = 250.0;
const SWAY: f32 = 6.0_f32.to_radians();
const SWAY_HZ: f32 = 2.4;
const SHAKE: f32 = 9.0_f32.to_radians();
const SHAKE_HZ: f32 = 3.6;

/// The wobble of one bike. The default is a bike that rides straight.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Wobble {
    energy: f32,
    lean: f32,
    /// 1 leaning left, -1 right.
    side: f32,
    since: f32,
    clock: f32,
    /// Clear riding still needed before another contact can kick the bike.
    contact: f32,
    /// Drawn lean and energy, which come over to the ones above rather than jump.
    shown: [f32; 2],
}

impl Wobble {
    pub(crate) fn clear_road(&mut self, dt: f32) {
        self.contact = (self.contact - dt).max(0.0);
    }

    /// A hit that took `lost` from the speed and did not throw. `toward_left` is the way it
    /// pushes the bike. `[from, full]` of zero ignore every hit.
    pub(crate) fn hit(&mut self, lost: f32, [from, full]: [f32; 2], toward_left: bool) {
        if from <= 0.0 || full <= from {
            return;
        }
        // Keep one latch through changes of collider, idle ticks and the visual tail.
        if self.contact > 0.0 {
            self.contact = ONE_HIT;
            return;
        }
        if !lost.is_finite() || lost < from {
            return;
        }
        self.contact = ONE_HIT;
        let share = (lost - from) / (full - from);
        let severity = (LEAST + (1.0 - LEAST) * share).min(MOST);
        // A second hit makes the wobble it finds worse, from whichever side it comes.
        if self.energy <= OVER {
            let side = if toward_left { 1.0 } else { -1.0 };
            if side != self.side {
                // Keep the displayed bank in world space as the new target changes side.
                self.shown[0] = -self.shown[0];
                self.lean = 0.0;
                self.side = side;
            }
        }
        self.energy = (self.energy + severity).min(ENERGY_MOST);
        // [design] Another kick raises the pressure but still leaves time to react.
        self.lean = (self.lean + severity * KICK).min(TIP - SETTLE * GRACE);
        self.since = 0.0;
    }

    /// One tick. `steer` is positive to the left, `gas` 0 to 1. True when the bike tips.
    pub(crate) fn step(
        &mut self,
        steer: f32,
        gas: f32,
        speed: f32,
        airborne: bool,
        dt: f32,
    ) -> bool {
        if self.energy == 0.0 && self.lean == 0.0 && self.shown == [0.0; 2] {
            return false;
        }
        self.clock += dt;
        let ease = (12.0 * dt).min(1.0);
        self.shown[0] += (self.lean - self.shown[0]) * ease;
        self.shown[1] += (self.energy - self.shown[1]) * ease;
        if self.energy == 0.0 && self.lean == 0.0 {
            if self.shown[0].abs() < 0.002 && self.shown[1].abs() < 0.002 {
                *self = Self {
                    contact: self.contact,
                    ..Self::default()
                };
            }
            return false;
        }
        if airborne {
            return false;
        }
        self.since += dt;
        if speed.abs() < FEET {
            self.energy = (self.energy - 3.0 * dt).max(0.0);
            self.lean = (self.lean - 2.0 * STAND_UP * dt).max(0.0);
            return false;
        }
        // A light touch of a stick counts in full.
        let against = (-self.side * steer * 1.5).clamp(-1.0, 1.0);
        let (save, wrong) = (against.max(0.0), (-against).max(0.0));
        let eased = gas < 0.2;
        let built = ((self.since - GRACE) / BUILD).clamp(0.0, 1.0);
        let over = (self.energy - CALM).max(0.0);
        let fall = if self.energy > OVER {
            PUSH * over * built + WRONG * wrong * (2.0 * over).min(1.0) * built
                - SETTLE * if eased { 2.0 } else { 1.0 }
                - SAVE * save
        } else {
            -STAND_UP
        };
        self.lean = (self.lean + fall * dt).max(0.0);
        let dies = if self.energy > CALM + 0.05 { 0.15 } else { 0.5 };
        // [design] A deliberate lift can bleed off a full kick during the recovery window.
        let dies = dies + 2.0 * save + if eased { 1.5 } else { 0.0 };
        self.energy = (self.energy - dies * dt).max(0.0);
        self.since >= GRACE && self.lean >= TIP && self.energy > OVER
    }

    /// What to add to the lean the bike is drawn at, radians, positive to the left.
    pub(crate) fn lean(&self) -> f32 {
        let [lean, energy] = self.shown;
        self.side * lean + energy * SWAY * (TAU * SWAY_HZ * self.clock).sin()
    }

    /// What to add to the drawn turn of the handlebars, radians.
    pub(crate) fn bars(&self) -> f32 {
        self.shown[1] * SHAKE * (TAU * SHAKE_HZ * self.clock).sin()
    }
}

/// Whether a hit with contact `normal` (out of what was struck) pushes a bike heading
/// `yaw` to its left.
pub(crate) fn toward_left(normal: [f32; 3], yaw: f32) -> bool {
    normal[1] * yaw.cos() - normal[0] * yaw.sin() >= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: [f32; 2] = [650.0, 1600.0];

    #[test]
    fn wobble_gives_a_second_hit_time_to_be_saved_by_either_control() {
        let limits = [100.0, 400.0];
        let dt = 1.0 / 60.0;
        for (steer, gas, falls) in [
            (0.0, 1.0, true),
            (1.0, 1.0, true),
            (-1.0, 1.0, false),
            (0.0, 0.0, false),
        ] {
            let mut w = Wobble::default();
            w.hit(500.0, limits, true);
            for _ in 0..15 {
                w.clear_road(dt);
                assert!(!w.step(0.0, 1.0, 900.0, false, dt));
            }
            w.hit(500.0, limits, true);
            let tip = (1..=300).find(|_| w.step(steer, gas, 900.0, false, dt));
            assert_eq!(tip.is_some(), falls);
            if let Some(tick) = tip {
                assert!(tick as f32 * dt >= GRACE);
            } else {
                assert_eq!((w.lean(), w.bars()), (0.0, 0.0));
            }
        }
    }

    /// Ride for `seconds` with the steering `steer` gives for the time and the side leaned
    /// to; the time it tipped, if it did.
    fn ride(
        hits: &[(f32, f32)],
        seconds: f32,
        steer: impl Fn(f32, f32) -> f32,
    ) -> (Option<f32>, Wobble) {
        let (mut w, dt) = (Wobble::default(), 1.0 / 60.0);
        let mut hits = hits.iter().copied().peekable();
        for i in 0..(seconds / dt) as u32 {
            w.clear_road(dt);
            let t = i as f32 * dt;
            while let Some((_, lost)) = hits.next_if(|h| h.0 <= t) {
                w.hit(lost, LIMITS, true);
            }
            if w.step(steer(t, w.lean), 1.0, 1800.0, false, dt) {
                return (Some(t), w);
            }
        }
        (None, w)
    }

    const CLIP: [(f32, f32); 2] = [(0.0, 1399.0), (0.35, 1080.0)];

    #[test]
    fn two_hits_left_alone_tip_the_bike_and_one_does_not() {
        let tipped = ride(&CLIP, 8.0, |_, _| 0.0).0.expect("tips");
        assert!((0.9..1.6).contains(&tipped), "{tipped}");
        for lost in [700.0, 1080.0, 1399.0] {
            let (tipped, w) = ride(&[(0.0, lost)], 8.0, |_, _| 0.0);
            assert!(
                tipped.is_none() && w.lean() == 0.0 && w.bars() == 0.0,
                "{lost} {w:?}"
            );
        }
    }

    #[test]
    fn a_short_late_correction_saves_it_and_steering_into_it_does_not() {
        for start in [0.4, 0.5, 0.8] {
            let tap = move |t: f32, _: f32| {
                if (start..start + 0.3).contains(&t) {
                    -1.0
                } else {
                    0.0
                }
            };
            assert!(ride(&CLIP, 8.0, tap).0.is_none(), "tap at {start}");
        }
        let wrong = ride(&CLIP, 8.0, |t, _| if t >= 0.4 { 1.0 } else { 0.0 }).0;
        assert!(wrong.expect("tips") < ride(&CLIP, 8.0, |_, _| 0.0).0.expect("tips"));
    }

    #[test]
    fn wobble_reaches_full_strength_across_a_fractional_interval() {
        let mut w = Wobble::default();
        w.hit(100.5, [100.0, 100.5], true);
        assert_eq!(w.energy, 1.0);
    }

    #[test]
    fn a_scrape_or_an_unasked_bike_does_nothing() {
        let mut w = Wobble::default();
        w.hit(137.0, LIMITS, true);
        w.hit(1400.0, [0.0; 2], true);
        assert!(!w.step(0.0, 1.0, 1800.0, false, 0.016) && w.lean() == 0.0 && w.bars() == 0.0);
    }

    #[test]
    fn wobble_does_not_mirror_the_previous_lean_on_an_opposite_hit() {
        let mut w = Wobble::default();
        w.hit(500.0, [100.0, 400.0], true);
        for _ in 0..22 {
            w.clear_road(1.0 / 60.0);
            w.step(0.0, 0.0, 100.0, false, 1.0 / 60.0);
        }
        let before = w.lean();
        assert!(before > 0.05 && w.energy <= OVER);
        w.hit(400.0, [100.0, 400.0], false);
        assert_eq!(w.lean(), before);
        for _ in 0..12 {
            w.step(0.0, 1.0, 900.0, false, 1.0 / 60.0);
        }
        assert!(w.lean() < 0.0);
    }

    #[test]
    fn the_hit_pushes_the_way_told_and_stopping_ends_it() {
        let mut w = Wobble::default();
        w.hit(1400.0, LIMITS, false);
        for _ in 0..12 {
            w.step(0.0, 1.0, 1800.0, false, 1.0 / 60.0);
        }
        assert!(w.shown[0] > 0.1 && w.side == -1.0);
        for _ in 0..240 {
            assert!(!w.step(0.0, 0.0, 0.0, false, 1.0 / 60.0));
        }
        assert_eq!(w.lean(), 0.0);
    }
}
