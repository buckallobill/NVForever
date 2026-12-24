//! Drawing what a code mod writes once per movement tick between the ticks.
//!
//! The simulation steps at a fixed rate (`fnv_phys::Stepper`) and the screen draws at
//! whatever rate it manages, so a frame sees 0, 1 or 2 steps. The engine already draws the
//! player, the actors and the bodies between their last two steps (`PhysState::draw_alpha`).
//! What a code mod writes in its `movement-tick` handler (a skinned rig's root pose, a
//! camera layer's offsets) used to be drawn at the newest tick, so on a frame with no step it
//! stood still and on a frame with two it jumped two steps, while everything beside it moved
//! smoothly. A [`TickTrack`] keeps the last few of those writes, each stamped with the step
//! it answers, and [`TickTrack::sample`] reads them at the time the frame is drawn at (the
//! same time the player is drawn at: one step behind the newest). Only what is drawn is
//! blended; the mod, the physics and the network keep seeing the newest write.

use std::collections::VecDeque;

/// Samples kept per track: the pair being blended, one spare for the pace past the newest, and one
/// for a rig drawn two steps late between its writes.
const KEPT: usize = 4;
/// Writes waiting for their stamp that one commit may hold (a mod writing in a loop).
const MAX_PENDING: usize = 16;
/// Steps without a write after which the next one is drawn as it is, not blended from the
/// old one: a mod that was paused or stopped writing, so nothing smears across the gap.
pub const MAX_GAP_TICKS: u64 = 4;
/// Scripts answer the prior frame's steps, sometimes two behind the draw clock.
pub const MAX_EXTRAPOLATE_TICKS: f32 = 2.0;
/// A rig or camera layer moving farther than this in one step (game units) was placed, not
/// moved (about 7 m in 1/60 s): drawn there at once.
pub const TELEPORT_UNITS: f32 = 500.0;

/// Two writes of a part turned farther apart than this (radians, about 150 degrees) are not
/// blended: a blend turns the short way, which for a wheel near half a turn per step runs backwards.
pub const SPIN_LIMIT: f32 = 2.6;

/// Whether parts that move once a step (a mod vehicle's, a bike's) are drawn between steps
/// (`NVF_PART_INTERP=0` draws them as written), and whether each frame logs them
/// (`NVF_INTERP_TRACE=1`).
pub fn part_flags() -> (bool, bool) {
    static FLAGS: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    *FLAGS.get_or_init(|| {
        let is = |name: &str, value: &str| std::env::var_os(name).is_some_and(|v| v == value);
        (!is("NVF_PART_INTERP", "0"), is("NVF_INTERP_TRACE", "1"))
    })
}

/// Where a frame is drawn on the steps' clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TickClock {
    /// Steps taken so far (`fnv_phys::PhysWorld::steps`).
    pub tick: u64,
    /// The share of the next step the frame has gone into, 0 to 1 (`PhysState::draw_alpha`).
    pub alpha: f32,
}

impl TickClock {
    /// The time, in steps, the frame draws at: between the last two steps, as the player
    /// is (`player.feet = lerp(prev_feet, feet, alpha)`).
    pub fn render_time(self) -> f64 {
        self.tick as f64 - 1.0 + f64::from(self.alpha.clamp(0.0, 1.0))
    }
}

/// A value that can be drawn between two ticks.
pub trait Blend: Clone {
    /// The value `f` of the way from `self` to `newer` (`f` above 1 goes past `newer`).
    fn blend(&self, newer: &Self, f: f32) -> Self;
    /// Whether `newer` is a placement, not a move from `self`: it is drawn as it is.
    fn jumped(&self, newer: &Self) -> bool;
}

/// A mod's last writes, each with the step it answers.
#[derive(Debug, Clone)]
pub struct TickTrack<T> {
    samples: VecDeque<(u64, T)>,
    pending: Vec<T>,
}

impl<T> Default for TickTrack<T> {
    fn default() -> Self {
        Self { samples: VecDeque::new(), pending: Vec::new() }
    }
}

impl<T: Blend> TickTrack<T> {
    /// A write this frame, stamped by [`TickTrack::commit`] once the frame's scripts have run.
    pub fn write(&mut self, value: T) {
        if self.pending.len() >= MAX_PENDING {
            self.pending.remove(0);
        }
        self.pending.push(value);
    }

    /// Stamp the frame's writes. The mod ran once per step that frame, the last of them for
    /// step `tick`, so `k` writes answer steps `tick - k + 1 ..= tick`. A write for a step
    /// that already has one replaces it (a mod writing off its tick). Steps counting back
    /// (the clock was reset: a load, a travel) drop what was kept.
    pub fn commit(&mut self, tick: u64) {
        if self.pending.is_empty() {
            return;
        }
        if self.samples.back().is_some_and(|(s, _)| tick < *s) {
            self.samples.clear();
        }
        let k = self.pending.len() as u64;
        for (i, value) in self.pending.drain(..).enumerate() {
            let stamp = tick.saturating_sub(k - 1 - i as u64);
            match self.samples.back_mut() {
                Some((s, v)) if stamp <= *s && v.jumped(&value) => {
                    let last = *s;
                    self.samples.clear();
                    self.samples.push_back((last, value));
                }
                Some((s, v)) if stamp <= *s => *v = value,
                Some((s, v)) if stamp - *s > MAX_GAP_TICKS || v.jumped(&value) => {
                    self.samples.clear();
                    self.samples.push_back((stamp, value));
                }
                _ => {
                    self.samples.push_back((stamp, value));
                    if self.samples.len() > KEPT {
                        self.samples.pop_front();
                    }
                }
            }
        }
    }

    /// Keep one pending write for each step since the last stamp (at least one): a value
    /// written twice for a step is not two steps of motion.
    pub fn one_per_step(&mut self, tick: u64) {
        let steps = self.samples.back().map_or(1, |(last, _)| tick.saturating_sub(*last).max(1));
        let extra = (self.pending.len() as u64).saturating_sub(steps) as usize;
        self.pending.drain(..extra);
    }

    /// A persistent override remains in effect on steps without a command. Stamp
    /// that hold too, so a stopped channel cannot extrapolate forever.
    pub fn commit_persistent(&mut self, tick: u64) {
        if let Some(&(last, ref value)) = self.samples.back() {
            let hold = tick.saturating_sub(self.pending.len() as u64);
            let first_write = if self.pending.is_empty() { tick } else { hold.saturating_add(1) };
            if tick < last || first_write.saturating_sub(last) > MAX_GAP_TICKS {
                // A synthetic hold must not bridge a pause, load or travel.
                let held = self.pending.is_empty().then(|| value.clone());
                self.samples.clear();
                if let Some(value) = held {
                    self.samples.push_back((tick, value));
                }
            } else if hold > last {
                self.samples.push_back((hold, value.clone()));
                if self.samples.len() > KEPT {
                    self.samples.pop_front();
                }
            }
        }
        self.commit(tick);
    }

    /// Three adjacent movement samples and the render fraction along the final span.
    /// Never infer curvature across a gap, teleport, or incomplete history.
    pub fn arc_window(&self, time: f64) -> Option<(&T, &T, &T, f32)> {
        let mut it = self.samples.iter().rev();
        let (tc, c) = it.next()?;
        let (tb, b) = it.next()?;
        let (ta, a) = it.next()?;
        if tc - tb != 1 || tb - ta != 1 || time < *tb as f64 {
            return None;
        }
        Some((a, b, c, ((time - *tb as f64) as f32).min(1.0 + MAX_EXTRAPOLATE_TICKS)))
    }

    /// Forget everything: the next write is drawn as it is.
    pub fn reset(&mut self) {
        self.samples.clear();
        self.pending.clear();
    }

    /// The newest stamped write, if any.
    pub fn newest(&self) -> Option<&T> {
        self.samples.back().map(|(_, v)| v)
    }

    /// The value at `time` (steps): blended between the writes either side of it. Before the
    /// first write it is that one; past the newest it goes on along the last pair for at most
    /// `extrapolate` steps (a mod whose latest tick has not run yet this frame), then holds.
    /// A newest write more than [`MAX_GAP_TICKS`] behind is drawn as it is: after a hitch it
    /// is stamped as the step after the one before it but holds many steps' motion, and going
    /// on along that pair drew a horse and its camera metres past where they were written.
    pub fn sample(&self, time: f64, extrapolate: f32) -> Option<T> {
        let (s1, v1) = self.samples.back().map(|(s, v)| (*s, v))?;
        let Some((s0, v0)) = self.samples.iter().rev().nth(1).map(|(s, v)| (*s, v)) else {
            return Some(v1.clone());
        };
        if time >= s1 as f64 {
            let age = (time - s1 as f64) as f32;
            let over = if age > MAX_GAP_TICKS as f32 { 0.0 } else { age.min(extrapolate.max(0.0)) };
            if over <= 0.0 {
                return Some(v1.clone());
            }
            let f = 1.0 + over / (s1 - s0).max(1) as f32;
            return Some(v0.blend(v1, f));
        }
        // Inside or before the kept samples: the pair around `time`.
        let mut older = &self.samples[0];
        if time <= older.0 as f64 {
            return Some(older.1.clone());
        }
        for newer in self.samples.iter().skip(1) {
            if time <= newer.0 as f64 {
                let f = ((time - older.0 as f64) / (newer.0 - older.0).max(1) as f64) as f32;
                return Some(older.1.blend(&newer.1, f));
            }
            older = newer;
        }
        Some(v1.clone())
    }
}

/// A transform written by a mod, in the engine's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoseSample(pub bevy::prelude::Transform);

impl Blend for PoseSample {
    fn blend(&self, newer: &Self, f: f32) -> Self {
        let (a, b) = (self.0, newer.0);
        PoseSample(bevy::prelude::Transform {
            translation: a.translation.lerp(b.translation, f),
            rotation: a.rotation.slerp(b.rotation, f).normalize(),
            scale: a.scale.lerp(b.scale, f),
        })
    }

    fn jumped(&self, newer: &Self) -> bool {
        // Treat abrupt root reorientation as a placement. Joint turns have no such cutoff.
        self.0.translation.distance(newer.0.translation) > TELEPORT_UNITS || self.0.rotation.angle_between(newer.0.rotation) > 1.5
    }
}

/// `a + (b - a) * f` for an optional number: blended when both are set, else the newer.
pub fn blend_opt(a: Option<f32>, b: Option<f32>, f: f32) -> Option<f32> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a + (b - a) * f),
        (_, b) => b,
    }
}

/// [`blend_opt`] for a point, using the newest point on a teleport.
pub fn blend_opt3(a: Option<[f32; 3]>, b: Option<[f32; 3]>, f: f32) -> Option<[f32; 3]> {
    match (a, b) {
        (Some(a), Some(b)) if dist3(a, b) <= TELEPORT_UNITS => Some([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f]),
        (_, b) => b,
    }
}

/// Distance between two points.
pub fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::prelude::{Quat, Transform, Vec3};

    #[derive(Debug, Clone, PartialEq)]
    struct N(f32);
    impl Blend for N {
        fn blend(&self, newer: &Self, f: f32) -> Self {
            N(self.0 + (newer.0 - self.0) * f)
        }
        fn jumped(&self, newer: &Self) -> bool {
            (newer.0 - self.0).abs() > 100.0
        }
    }

    fn track(values: &[f32]) -> TickTrack<N> {
        let mut t = TickTrack::default();
        for (i, v) in values.iter().enumerate() {
            t.write(N(*v));
            t.commit(i as u64 + 1);
        }
        t
    }

    #[test]
    fn blends_between_the_writes_either_side() {
        let t = track(&[0.0, 10.0, 20.0]);
        assert_eq!(t.sample(2.5, 0.0), Some(N(15.0)));
        assert_eq!(t.sample(2.0, 0.0), Some(N(10.0)));
        assert_eq!(t.sample(1.25, 0.0), Some(N(2.5)));
    }

    #[test]
    fn alpha_zero_and_one_are_the_pair_ends() {
        let t = track(&[0.0, 10.0]);
        // Drawn one step behind the newest: the clock at tick 2 draws between steps 1 and 2.
        assert_eq!(t.sample(TickClock { tick: 2, alpha: 0.0 }.render_time(), 0.0), Some(N(0.0)));
        assert_eq!(t.sample(TickClock { tick: 2, alpha: 1.0 }.render_time(), 0.0), Some(N(10.0)));
        assert_eq!(t.sample(TickClock { tick: 2, alpha: 0.5 }.render_time(), 0.0), Some(N(5.0)));
    }

    #[test]
    fn a_frame_without_a_step_keeps_moving_and_one_with_two_does_not_jump() {
        // Steady 10 per step. Frame draws at 0.4 of the step without a new tick, then 1.1 later.
        let mut t = TickTrack::default();
        let mut prev = None;
        let mut jumps = Vec::new();
        // 59 fps against 60 Hz: the step clock advances 60/59 steps per frame.
        let mut clock = 0.0f64;
        let mut tick = 0u64;
        for _ in 0..240 {
            clock += 60.0 / 59.0;
            while (tick as f64) + 1.0 <= clock && tick < 1000 {
                tick += 1;
                t.write(N(tick as f32 * 10.0));
                t.commit(tick);
            }
            let alpha = (clock - tick as f64) as f32;
            let shown = t.sample(TickClock { tick, alpha }.render_time(), 0.0).unwrap().0;
            if let Some(p) = prev {
                jumps.push(shown - p);
            }
            prev = Some(shown);
        }
        // After the first steps every frame moves 10 * 60/59 (within float noise).
        for d in &jumps[3..] {
            assert!((d - 10.0 * 60.0 / 59.0).abs() < 0.05, "uneven step {d}");
        }
    }

    #[test]
    fn two_writes_in_a_frame_are_two_steps() {
        let mut t = TickTrack::default();
        t.write(N(0.0));
        t.commit(1);
        t.write(N(10.0));
        t.write(N(20.0));
        t.commit(3);
        assert_eq!(t.sample(2.0, 0.0), Some(N(10.0)));
        assert_eq!(t.sample(2.5, 0.0), Some(N(15.0)));
    }

    #[test]
    fn a_placement_is_drawn_where_it_is() {
        let mut t = track(&[0.0, 10.0]);
        t.write(N(5000.0));
        t.commit(3);
        assert_eq!(t.sample(2.5, 0.0), Some(N(5000.0)));
        assert_eq!(t.sample(3.0, 0.0), Some(N(5000.0)));
    }

    #[test]
    fn a_gap_in_the_writes_is_not_smeared() {
        let mut t = track(&[0.0, 10.0]);
        t.write(N(50.0));
        t.commit(2 + MAX_GAP_TICKS + 1);
        assert_eq!(t.sample(4.0, 0.0), Some(N(50.0)));
    }

    #[test]
    fn persistent_gap_and_same_tick_placement_snap_without_prediction() {
        let mut t = track(&[0.0, 10.0]);
        t.write(N(50.0));
        t.commit_persistent(3 + MAX_GAP_TICKS);
        assert_eq!(t.sample(6.5, 2.0), Some(N(50.0)));
        assert_eq!(t.sample(8.0, 2.0), Some(N(50.0)));
        t.write(N(60.0));
        t.commit_persistent(8);
        t.write(N(900.0));
        t.commit_persistent(8);
        assert_eq!(t.sample(7.5, 2.0), Some(N(900.0)));
        assert_eq!(t.sample(9.0, 2.0), Some(N(900.0)));
    }

    #[test]
    fn the_clock_counting_back_starts_over() {
        let mut t = track(&[0.0, 10.0, 20.0]);
        t.write(N(7.0));
        t.commit(1);
        assert_eq!(t.sample(0.0, 0.0), Some(N(7.0)));
        assert_eq!(t.sample(5.0, 0.0), Some(N(7.0)));
    }

    #[test]
    fn extrapolation_is_bounded() {
        let t = track(&[0.0, 10.0]);
        assert_eq!(t.sample(2.5, 1.0), Some(N(15.0)));
        assert_eq!(t.sample(4.0, 1.0), Some(N(20.0)));
        assert_eq!(t.sample(4.0, 0.0), Some(N(10.0)));
    }

    #[test]
    fn a_write_left_far_behind_by_a_hitch_is_not_run_past() {
        let t = track(&[0.0, 10.0]);
        let last = 2.0 + MAX_GAP_TICKS as f64;
        assert_eq!(t.sample(last, 2.0), Some(N(30.0)));
        assert_eq!(t.sample(last + 0.5, 2.0), Some(N(10.0)));
        assert_eq!(t.sample(last + 9.0, 2.0), Some(N(10.0)));
    }

    #[test]
    fn one_write_is_the_value_and_reset_forgets() {
        let mut t = track(&[3.0]);
        assert_eq!(t.sample(0.0, 0.0), Some(N(3.0)));
        assert_eq!(t.sample(9.0, 1.0), Some(N(3.0)));
        t.reset();
        assert_eq!(t.sample(1.0, 0.0), None);
    }

    #[test]
    fn poses_blend_position_and_turn_and_snap_on_a_placement() {
        let at = |x: f32, yaw: f32| PoseSample(Transform { translation: Vec3::new(x, 0.0, 0.0), rotation: Quat::from_rotation_y(yaw), scale: Vec3::ONE });
        let mut t = TickTrack::default();
        t.write(at(0.0, 0.0));
        t.commit(1);
        t.write(at(30.0, 0.2));
        t.commit(2);
        let mid = t.sample(1.5, 0.0).unwrap().0;
        assert!((mid.translation.x - 15.0).abs() < 1e-4);
        assert!(mid.rotation.angle_between(Quat::from_rotation_y(0.1)) < 1e-4);
        t.write(at(30.0, 3.0));
        t.commit(3);
        assert!(t.sample(2.5, 0.0).unwrap().0.rotation.angle_between(Quat::from_rotation_y(3.0)) < 1e-3);
        t.write(at(5000.0, 3.0));
        t.commit(4);
        assert_eq!(t.sample(3.5, 0.0).unwrap().0.translation.x, 5000.0);
    }

    #[test]
    fn optional_numbers_blend_only_when_both_are_set() {
        assert_eq!(blend_opt(Some(0.0), Some(10.0), 0.5), Some(5.0));
        assert_eq!(blend_opt(None, Some(10.0), 0.5), Some(10.0));
        assert_eq!(blend_opt(Some(1.0), None, 0.5), None);
        assert_eq!(blend_opt3(Some([0.0; 3]), Some([10.0, 0.0, 0.0]), 0.5), Some([5.0, 0.0, 0.0]));
        assert_eq!(blend_opt3(Some([0.0; 3]), Some([9000.0, 0.0, 0.0]), 0.5), Some([9000.0, 0.0, 0.0]));
    }
}
