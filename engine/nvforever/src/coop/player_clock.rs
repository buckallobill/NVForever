//! When another player's states count from, and how far behind the newest one the player
//! is drawn (#6391; docs/spec-notes/coop-player-stand-in.md).
//!
//! The states go out at a steady rate and come unevenly: one late, the next with it, some
//! not at all (lost, or replaced by a newer one before this game took it). Stamped when
//! they came, a steady run was drawn standing still and then hurrying. Each state carries
//! its number, so its time here follows from the one before it: that many rounds later,
//! led slowly after the times they come at.
//!
//! The times are the game's clock's (`Time`), which a menu or a loading screen stops and
//! VATS slows while the states go on coming: the time between two states is learned at full
//! speed, and not at all while the clock stands.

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
/// The time between two states sent is learned within these (seconds) [design: a game
/// sends no faster than [`net::SEND_HZ`], less a little for bunched ones; at four frames a
/// second it still sends with every frame].
const ROUND_LEAST: f32 = 0.8 / net::SEND_HZ as f32;
const ROUND_MOST: f32 = 0.25;
/// A player who made this many rounds' way in one: its game stood still for a moment and
/// sent nothing, the state was not late ([design]: over any change of pace of the clock).
const HITCH_ROUNDS: f32 = 1.5;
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
    /// The time between two states sent, as learned (seconds at full speed).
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
    /// before it, never later than the answer. `speed`: the game's clock's now (1: full, 0:
    /// it stands). `way`: how long the player's step since the state before takes at the
    /// pace it had (seconds), when it moved.
    pub(super) fn stamp(&mut self, now: f32, speed: f32, seq: u32, last: Option<f32>, way: Option<f32>) -> f32 {
        let before = self.newest.replace((seq, now));
        let (Some((was, came)), Some(last)) = (before, last) else { return now };
        let (sent, gap) = (seq.wrapping_sub(was), now - came);
        if speed <= 0.0 || !(1..=SKIPPED_MAX).contains(&sent) || gap > BREAK * speed {
            return now.max(last);
        }
        self.wait = (now - last).min(DELAY_MAX).max(self.wait * WAIT_KEPT);
        let sent = sent as f32;
        let usual = sent * self.round * speed;
        let mut took = way.map_or(usual, |w| w.min(gap).max(usual));
        if took < HITCH_ROUNDS * usual {
            self.round = (self.round + (gap / speed / sent - self.round) * ROUND_FOLLOW).clamp(ROUND_LEAST, ROUND_MOST);
            took = took.max(sent * self.round * speed);
        }
        let due = last + took;
        let off = now - due;
        if off.abs() > OFF_MAX {
            return now.max(last);
        }
        let room = PACE_ROOM * took;
        due + (off * FOLLOW).clamp(-room, room)
    }

    /// Go over to the delay the link needs, a frame of `dt` seconds.
    pub(super) fn ease(&mut self, dt: f32) {
        let want = (self.wait + DELAY_ROOM).clamp(DELAY, DELAY_MAX);
        let room = PACE_ROOM * dt.max(0.0);
        self.delay += (want - self.delay).clamp(-room, room);
    }

    /// When the newest state came, whatever time it counts from (`None` before the first).
    pub(super) fn came(&self) -> Option<f32> {
        self.newest.map(|(_, came)| came)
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
            let at = c.stamp(now, 1.0, i, last, None);
            assert!((at - now).abs() < 1e-3, "{at} for {now}");
            last = Some(at);
            c.ease(ROUND);
        }
        assert!((c.delay() - DELAY).abs() < 1e-3, "{}", c.delay());
    }

    #[test]
    fn a_skipped_state_leaves_its_time_free() {
        let mut c = PlayerClock::default();
        let a = c.stamp(1.0, 1.0, 7, None, None);
        let b = c.stamp(1.0 + 3.0 * ROUND, 1.0, 10, Some(a), None);
        assert!((b - a - 3.0 * ROUND).abs() < 1e-3, "{}", b - a);
    }

    #[test]
    fn a_late_state_and_the_one_with_it_keep_their_distance() {
        let mut c = PlayerClock::default();
        let a = c.stamp(1.0, 1.0, 1, None, None);
        // The next comes 80 ms late, the one after it right behind.
        let b = c.stamp(1.13, 1.0, 2, Some(a), Some(ROUND));
        let d = c.stamp(1.135, 1.0, 3, Some(b), Some(ROUND));
        for step in [b - a, d - b] {
            assert!(step > ROUND * 0.75 && step < ROUND * 1.35, "{step}");
        }
    }

    /// Never back in time, whatever comes: a break, a new run's low number, the same number.
    #[test]
    fn a_break_or_a_new_run_starts_the_clock_again() {
        let mut c = PlayerClock::default();
        let mut last = c.stamp(1.0, 1.0, 500, None, None);
        for (now, seq) in [(4.0, 501), (4.05, 3), (4.1, 3), (4.15, 4), (4.2, 90)] {
            let at = c.stamp(now, 1.0, seq, Some(last), None);
            assert!(at >= last, "{at} after {last}");
            assert!((at - now).abs() < 0.02, "{at} for {now}");
            last = at;
        }
    }

    /// A menu or a loading screen stops this game's clock while the states go on coming: the
    /// time between two is not learned from it. A slowed clock does not change it either.
    #[test]
    fn a_stopped_or_slowed_clock_does_not_teach_a_shorter_round() {
        let mut c = PlayerClock::default();
        let (mut now, mut last) = (10.0, None);
        for seq in 0..260u32 {
            let speed = match seq {
                40..100 => 0.0,
                140..200 => 0.2,
                _ => 1.0,
            };
            now += ROUND * speed;
            let at = c.stamp(now, speed, seq, last, None);
            assert!(last.is_none_or(|l| at >= l));
            assert!((at - now).abs() < 0.02, "state {seq}: {at} for {now}");
            assert!((c.round - ROUND).abs() < 0.005, "state {seq}: a round of {}", c.round);
            last = Some(at);
        }
        // Whatever comes, the round stays one a game can send at.
        for seq in 260..400u32 {
            now += 0.0001;
            last = Some(c.stamp(now, 1.0, seq, last, None));
        }
        assert!(c.round >= ROUND_LEAST);
    }

    /// The player's game stood still for 0.2 s: its next state has the way of that time in
    /// it and counts from about when it came. As long a gap with one round's way is a late one.
    #[test]
    fn a_hitch_of_the_players_game_is_not_a_late_state() {
        let gap = ROUND + 0.2;
        let mut c = PlayerClock::default();
        let a = c.stamp(1.0, 1.0, 1, None, None);
        let b = c.stamp(1.0 + gap, 1.0, 2, Some(a), Some(gap));
        assert!((b - a - gap).abs() < 1e-3, "{}", b - a);
        assert!((c.round - ROUND).abs() < 1e-6, "not learned from: {}", c.round);
        let mut c = PlayerClock::default();
        let a = c.stamp(1.0, 1.0, 1, None, None);
        let b = c.stamp(1.0 + gap, 1.0, 2, Some(a), Some(ROUND));
        assert!(b - a < 0.08, "{}", b - a);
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
