//! When another player's states count from, and how far behind the newest one the player
//! is drawn (#6391; docs/spec-notes/coop-player-stand-in.md).
//!
//! The states go out at a steady rate and come unevenly: one late, the next with it, some
//! not at all (lost, or replaced by a newer one before this game took it). Stamped when
//! they came, a steady run was drawn standing still and then hurrying. Each state carries
//! its number, so its time here follows from the one before it: that many rounds later,
//! led slowly after the times they come at.

use nvf_coop::net;

/// The least a player is drawn behind its newest state (seconds), so there are two to
/// blend [design: two send intervals].
pub(super) const DELAY: f32 = 0.1;
/// The most (seconds) [design: a stretch without states longer than this is drawn as one].
const DELAY_MAX: f32 = 0.25;
/// Added to the longest wait for a state (seconds): it is taken at the start of a frame
/// [design: a frame at 60 a second].
const DELAY_ROOM: f32 = 1.0 / 60.0;
/// The most a stand-in runs faster or slower than its player while its clock or its delay
/// goes over to another value [design].
const PACE_ROOM: f32 = 0.2;
/// How much of a state's lateness its time takes over [design: the lateness of one state
/// hardly shows, a clock that is off is right again in about a second].
const FOLLOW: f32 = 0.1;
/// How fast the time between two states sent is learned, a share per state [design]: a
/// game sends at its first frame after a send interval, so it depends on its frame rate.
const ROUND_FOLLOW: f32 = 0.05;
/// A state further than this (seconds) from the time it was due counts from when it came
/// [design: the clocks are apart, not the link uneven].
const OFF_MAX: f32 = 0.25;
/// No state for this long (seconds), or more than [`SKIPPED_MAX`] states between two: a
/// break in the link, a load or a new run, not its unevenness [design].
const BREAK: f32 = 0.5;
const SKIPPED_MAX: u32 = 20;
/// The share of the longest wait kept from state to state [design: a wait is forgotten
/// over a few seconds].
const WAIT_KEPT: f32 = 0.98;

/// One player's clock on this screen.
#[derive(Clone, Copy, Debug)]
pub(super) struct PlayerClock {
    /// The newest state's number, and when it came (seconds of `Time`).
    newest: Option<(u32, f32)>,
    /// The time between two states sent, as learned (seconds).
    round: f32,
    /// The longest lately from a state's time to the next one's coming (seconds).
    wait: f32,
    /// How far behind now the player is drawn (seconds).
    delay: f32,
}

impl Default for PlayerClock {
    fn default() -> Self {
        Self { newest: None, round: 1.0 / net::SEND_HZ as f32, wait: 0.0, delay: DELAY }
    }
}

impl PlayerClock {
    /// The time state number `seq`, come at `now`, counts from; `last`: that of the state
    /// before it, never later than the answer.
    pub(super) fn stamp(&mut self, now: f32, seq: u32, last: Option<f32>) -> f32 {
        let before = self.newest.replace((seq, now));
        let (Some((was, came)), Some(last)) = (before, last) else { return now };
        let (sent, gap) = (seq.wrapping_sub(was), now - came);
        if !(1..=SKIPPED_MAX).contains(&sent) || gap > BREAK {
            return now.max(last);
        }
        self.wait = (now - last).min(DELAY_MAX).max(self.wait * WAIT_KEPT);
        let sent = sent as f32;
        self.round += (gap / sent - self.round) * ROUND_FOLLOW;
        let due = last + sent * self.round;
        let off = now - due;
        if off.abs() > OFF_MAX {
            return now.max(last);
        }
        let room = PACE_ROOM * sent * self.round;
        due + (off * FOLLOW).clamp(-room, room)
    }

    /// Go over to the delay the link needs, a frame of `dt` seconds.
    pub(super) fn ease(&mut self, dt: f32) {
        let want = (self.wait + DELAY_ROOM).clamp(DELAY, DELAY_MAX);
        let room = PACE_ROOM * dt.max(0.0);
        self.delay += (want - self.delay).clamp(-room, room);
    }

    /// How far behind now the player is drawn (seconds).
    pub(super) fn delay(&self) -> f32 {
        self.delay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUND: f32 = 1.0 / net::SEND_HZ as f32;

    #[test]
    fn states_on_time_count_from_when_they_came() {
        let (mut c, mut last) = (PlayerClock::default(), None);
        for i in 0..60u32 {
            let now = i as f32 * ROUND;
            let at = c.stamp(now, i, last);
            assert!((at - now).abs() < 1e-3, "{at} for {now}");
            last = Some(at);
            c.ease(ROUND);
        }
        assert!((c.delay() - DELAY).abs() < 1e-3, "{}", c.delay());
    }

    #[test]
    fn a_skipped_state_leaves_its_time_free() {
        let mut c = PlayerClock::default();
        let a = c.stamp(1.0, 7, None);
        let b = c.stamp(1.0 + 3.0 * ROUND, 10, Some(a));
        assert!((b - a - 3.0 * ROUND).abs() < 1e-3, "{}", b - a);
    }

    #[test]
    fn a_late_state_and_the_one_with_it_keep_their_distance() {
        let mut c = PlayerClock::default();
        let a = c.stamp(1.0, 1, None);
        // The next comes 80 ms late, the one after it right behind.
        let b = c.stamp(1.13, 2, Some(a));
        let d = c.stamp(1.135, 3, Some(b));
        for step in [b - a, d - b] {
            assert!(step > ROUND * 0.75 && step < ROUND * 1.35, "{step}");
        }
    }

    /// Never back in time, whatever comes: a break, a new run's low number, the same number.
    #[test]
    fn a_break_or_a_new_run_starts_the_clock_again() {
        let mut c = PlayerClock::default();
        let mut last = c.stamp(1.0, 500, None);
        for (now, seq) in [(4.0, 501), (4.05, 3), (4.1, 3), (4.15, 4), (4.2, 90)] {
            let at = c.stamp(now, seq, Some(last));
            assert!(at >= last, "{at} after {last}");
            assert!((at - now).abs() < 0.02, "{at} for {now}");
            last = at;
        }
    }

    #[test]
    fn the_delay_follows_the_link_within_its_bounds() {
        let mut c = PlayerClock { wait: 10.0, ..Default::default() };
        c.ease(0.1);
        assert!((c.delay() - (DELAY + 0.1 * PACE_ROOM)).abs() < 1e-6, "no faster than its pace: {}", c.delay());
        for _ in 0..100 {
            c.ease(0.1);
        }
        assert!((c.delay() - DELAY_MAX).abs() < 1e-6);
        c.wait = 0.0;
        for _ in 0..100 {
            c.ease(0.1);
        }
        assert!((c.delay() - DELAY).abs() < 1e-6);
    }
}
