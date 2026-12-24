//! A balance ring: steer a small circle so it stays inside a ring while pushes throw it about.
//! The drinking contest's way of play on its own, for code mods (`ui-menus` `balance-start`).
//! Units: the play field's radius is 1.

use crate::drink_contest::Rng;

/// Fixed steps a second.
pub const TICK_HZ: u32 = 60;
const DT: f32 = 1.0 / TICK_HZ as f32;
/// Steps before the pushes start and the time counts.
pub const COUNTDOWN: u32 = 3 * TICK_HZ / 2;
/// The circle's centre never leaves this radius.
const BOUND: f32 = 2.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// Radius of the ring to stay inside.
    pub ring: f32,
    /// Radius of the steered circle.
    pub ball: f32,
    /// Speed a push adds.
    pub push: f32,
    /// Seconds between pushes.
    pub push_gap: f32,
    /// Speed of full steering.
    pub steer: f32,
    /// How fast a push dies away (per second).
    pub damping: f32,
    /// Seconds inside the ring that win.
    pub hold_secs: f32,
    /// Seconds outside in one go that lose.
    pub out_secs: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Countdown,
    Running,
    Won,
    Lost,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub rules: Rules,
    rng: Rng,
    pub tick: u32,
    pub pos: [f32; 2],
    drift: [f32; 2],
    next_push: u32,
    inside: u32,
    outside: u32,
    phase: f32,
    pub outcome: Outcome,
}

fn steps(secs: f32) -> u32 {
    (secs * TICK_HZ as f32).round().max(1.0) as u32
}

impl Balance {
    pub fn new(rules: Rules, seed: u64) -> Balance {
        let mut rng = Rng::stream(seed, 0, 1);
        let phase = rng.range(0.0, std::f32::consts::TAU);
        let next_push = COUNTDOWN + steps(rules.push_gap * rng.range(0.3, 0.7));
        Balance {
            rules,
            rng,
            tick: 0,
            pos: [0.0; 2],
            drift: [0.0; 2],
            next_push,
            inside: 0,
            outside: 0,
            phase,
            outcome: Outcome::Countdown,
        }
    }

    pub fn over(&self) -> bool {
        matches!(self.outcome, Outcome::Won | Outcome::Lost)
    }

    /// Whether any part of the circle is past the ring.
    pub fn off(&self) -> bool {
        self.pos[0].hypot(self.pos[1]) + self.rules.ball > self.rules.ring
    }

    /// Seconds inside the ring so far.
    pub fn held(&self) -> f32 {
        self.inside as f32 * DT
    }

    /// Seconds outside the ring in this go.
    pub fn out(&self) -> f32 {
        self.outside as f32 * DT
    }

    /// One step with the player's `steer` (each axis -1..1, y up).
    pub fn step(&mut self, steer: [f32; 2]) {
        if self.over() {
            return;
        }
        self.tick += 1;
        if self.tick <= COUNTDOWN {
            return;
        }
        self.outcome = Outcome::Running;
        if self.tick >= self.next_push {
            let angle = self.rng.range(0.0, std::f32::consts::TAU);
            let force = self.rules.push * self.rng.range(0.7, 1.3);
            self.drift = [
                self.drift[0] + angle.cos() * force,
                self.drift[1] + angle.sin() * force,
            ];
            self.next_push = self.tick + steps(self.rules.push_gap * self.rng.range(0.6, 1.4));
        }
        let mut s = steer.map(|v| if v.is_finite() { v } else { 0.0 });
        let len = s[0].hypot(s[1]);
        if len > 1.0 {
            s = [s[0] / len, s[1] / len];
        }
        let t = self.tick as f32 * DT;
        let sway = self.rules.push * 0.2;
        let wobble = [
            sway * (t * 1.7 + self.phase).sin(),
            sway * (t * 1.1 + self.phase * 2.0).cos(),
        ];
        for k in 0..2 {
            self.pos[k] += (s[k] * self.rules.steer + self.drift[k] + wobble[k]) * DT;
        }
        let d = self.pos[0].hypot(self.pos[1]);
        if d > BOUND {
            self.pos = [self.pos[0] * BOUND / d, self.pos[1] * BOUND / d];
        }
        let decay = (-self.rules.damping * DT).exp();
        self.drift = [self.drift[0] * decay, self.drift[1] * decay];
        if self.off() {
            self.outside += 1;
            if self.outside >= steps(self.rules.out_secs) {
                self.outcome = Outcome::Lost;
            }
        } else {
            self.outside = 0;
            self.inside += 1;
            if self.inside >= steps(self.rules.hold_secs) {
                self.outcome = Outcome::Won;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules {
            ring: 0.5,
            ball: 0.14,
            push: 0.6,
            push_gap: 1.0,
            steer: 0.9,
            damping: 1.8,
            hold_secs: 3.0,
            out_secs: 1.5,
        }
    }

    fn play(mut game: Balance, steer: impl Fn(&Balance) -> [f32; 2]) -> Balance {
        for _ in 0..60 * TICK_HZ {
            let s = steer(&game);
            game.step(s);
        }
        game
    }

    #[test]
    fn steering_back_to_the_middle_wins_and_steering_away_loses() {
        for seed in 0..20 {
            let won = play(Balance::new(rules(), seed), |g| {
                [-g.pos[0] * 6.0, -g.pos[1] * 6.0]
            });
            assert_eq!(won.outcome, Outcome::Won, "seed {seed}");
            let lost = play(Balance::new(rules(), seed), |_| [1.0, 0.0]);
            assert_eq!(lost.outcome, Outcome::Lost, "seed {seed}");
        }
    }

    #[test]
    fn nothing_moves_during_the_countdown() {
        let mut game = Balance::new(rules(), 7);
        for _ in 0..COUNTDOWN {
            game.step([1.0, 1.0]);
        }
        assert_eq!(
            (game.outcome, game.pos, game.held()),
            (Outcome::Countdown, [0.0; 2], 0.0)
        );
        game.step([1.0, 0.0]);
        assert_eq!(game.outcome, Outcome::Running);
    }

    #[test]
    fn the_same_seed_plays_the_same_and_bad_steering_is_ignored() {
        let one = play(Balance::new(rules(), 3), |_| [0.0, 0.0]);
        let two = play(Balance::new(rules(), 3), |_| [f32::NAN, 0.0]);
        assert_eq!(one, two);
    }
}
