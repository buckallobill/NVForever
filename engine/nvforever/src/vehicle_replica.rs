//! Guest-side smoothing for host-driven vehicles.
//!
//! The host sends a vehicle pose about 20 times a second. Drawing each packet as it arrives
//! makes the car step and lag. Instead the guest keeps the last few poses (stamped with their
//! local arrival time) and draws the car a little in the past, so there are usually two real
//! poses to blend between. When packets run late it keeps the car moving along its last speed
//! and turn rate for a short while, then holds.
//!
//! Positions are in game space (Z up). All math here is pure so it can be unit tested.

use bevy::math::{Quat, Vec3};
use std::collections::VecDeque;

/// How far behind the newest packet the car is drawn (seconds).
pub const RENDER_DELAY: f64 = 0.055;
/// Longest time to keep guessing ahead with no new packet (seconds).
pub const MAX_EXTRAPOLATE: f64 = 0.5;
/// Nominal host cadence shared by the sender and the arrival-time estimator.
pub(crate) const POSE_SYNC_INTERVAL: f32 = 1.0 / 30.0;
/// Poses stamped as they arrive ([`VehicleReplica::push_arrival`]): the least time their speed is
/// taken over, as two alone can be any distance apart, and how long it is kept up with nothing new.
const ARRIVAL_SPAN: f64 = 0.1;
const ARRIVAL_AHEAD: f64 = 0.25;
/// A jump bigger than this (game units, ~8 m) is a teleport: drop history and snap.
pub const SNAP_DISTANCE: f32 = 8.0 / 0.0142875;
const KEEP: usize = 8;
/// A source clock this far ahead of the drawn one (seconds) is taken at once.
const CLOCK_SNAP: f64 = 0.25;
/// Most the drawn clock runs fast or slow to meet the source's, as a share of real time.
const CLOCK_SLEW: f64 = 0.1;
/// Share of the clocks' difference made up each second, up to [`CLOCK_SLEW`].
const CLOCK_GAIN: f64 = 2.0;

/// The guest's vehicle clock one frame of `step` seconds on. `latest` is the newest pose time
/// that arrived this frame; `newest` runs on from it between packets. The host's clock stands
/// still behind its loading screen while the guest's runs, so the guest's can be well ahead:
/// it is eased back in every frame, never turned back.
pub fn advance_clock(clock: f64, newest: &mut Option<f64>, latest: Option<f64>, step: f64) -> f64 {
    let next = clock + step;
    let first = newest.is_none();
    *newest = latest.or(newest.map(|t| t + step));
    let Some(host) = *newest else { return next };
    if latest.is_some() && (first || host - next > CLOCK_SNAP) {
        return host;
    }
    next + step * ((host - next) * CLOCK_GAIN).clamp(-CLOCK_SLEW, CLOCK_SLEW)
}

#[derive(Clone, Copy, Debug)]
struct Snap {
    t: f64,
    pos: Vec3,
    rot: Quat,
    speed_kmh: f32,
    velocity: Option<Vec3>,
    arrival_no: u32,
}

/// Drawn pose for one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub pos: Vec3,
    pub rot: Quat,
    pub speed_kmh: f32,
    pub extrapolating: bool,
}

/// Pose history of one remote vehicle.
#[derive(Default, Debug)]
pub struct VehicleReplica {
    snaps: VecDeque<Snap>,
}

impl VehicleReplica {
    /// Record a pose with source time `t` in seconds.
    pub fn push(&mut self, t: f64, pos: [f32; 3], rot: [f32; 4], speed_kmh: f32) {
        let pos = Vec3::from_array(pos);
        let q = Quat::from_xyzw(rot[0], rot[1], rot[2], rot[3]);
        if !pos.is_finite() || !q.is_finite() || q.length_squared() < 1e-8 {
            return;
        }
        let rot = q.normalize();
        if let Some(last) = self.snaps.back() {
            if t <= last.t {
                return; // duplicate or out of order
            }
            if last.pos.distance(pos) > SNAP_DISTANCE {
                self.snaps.clear();
            }
        }
        self.snaps.push_back(Snap { t, pos, rot, speed_kmh, velocity: None, arrival_no: 0 });
        while self.snaps.len() > KEEP {
            self.snaps.pop_front();
        }
    }

    /// [`VehicleReplica::push`] for poses with no time of their own, in the order they were sent:
    /// `t` is when this one came. Of several in one frame the last counts.
    pub fn push_arrival(&mut self, t: f64, pos: [f32; 3], rot: [f32; 4]) {
        let arrival_no = self.snaps.back().map_or(0, |s| s.arrival_no.wrapping_add(1));
        if self.snaps.back().is_some_and(|s| s.t == t) {
            self.snaps.pop_back();
        }
        self.push(t, pos, rot, 0.0);
        if let Some(s) = self.snaps.back_mut().filter(|s| s.t == t) {
            s.arrival_no = arrival_no;
        }
    }

    /// [`VehicleReplica::sample`] for those. Past the newest it goes on at the speed of the last
    /// [`ARRIVAL_SPAN`] or of all it has, the slower: held up on the way, many come at once and
    /// look fast. Where they do not reach back that far it holds.
    pub fn sample_arrival(&self, now: f64) -> Option<Sample> {
        let last = *self.snaps.back()?;
        let ahead = now - RENDER_DELAY - last.t;
        if ahead <= 0.0 {
            return self.sample(now);
        }
        // A whole history may be compressed. Count every received pose,
        // including earlier ones in the same frame, at the nominal send rate.
        // Only the projection uses this estimate. Keep arrival times for interpolation.
        let span = |s: &&Snap| last.t - s.t >= ARRIVAL_SPAN;
        let Some(near) = self.snaps.iter().rfind(span) else {
            return Some(run_on(last, last, ahead.min(ARRIVAL_AHEAD)));
        };
        let estimate = |mut s: Snap| {
            let intervals = last.arrival_no.wrapping_sub(s.arrival_no);
            s.t = s.t.min(last.t - f64::from(intervals) * f64::from(POSE_SYNC_INTERVAL));
            s
        };
        let far = estimate(*self.snaps.front()?);
        let near = estimate(*near);
        let speed = |s: &Snap| f64::from(s.pos.distance(last.pos)) / (last.t - s.t);
        let from = if speed(&far) < speed(&near) { far } else { near };
        Some(run_on(from, last, ahead.min(ARRIVAL_AHEAD)))
    }

    pub fn push_host(&mut self, t: f64, pos: [f32; 3], rot: [f32; 4], speed: f32, velocity: [f32; 3]) {
        if self.snaps.back().is_some_and(|s| s.t >= t) { return; }
        self.push(t, pos, rot, speed);
        if let Some(last) = self.snaps.back_mut().filter(|s| s.t == t) {
            last.velocity = Some(Vec3::from_array(velocity));
        }
    }

    pub fn velocity_at(&self, now: f64) -> [f32; 3] {
        let t = now - RENDER_DELAY;
        // Undoing the render delay can round just below the contact timestamp.
        // One microsecond is well below the wire's millisecond resolution.
        self.snaps.iter().rfind(|s| s.t <= t + 1e-6).or_else(|| self.snaps.front())
            .and_then(|s| s.velocity).unwrap_or_default().to_array()
    }

    /// Pose to draw at local time `now`.
    pub fn sample(&self, now: f64) -> Option<Sample> {
        let last = *self.snaps.back()?;
        if self.snaps.len() == 1 {
            return Some(Sample { pos: last.pos, rot: last.rot, speed_kmh: last.speed_kmh, extrapolating: false });
        }
        let rt = now - RENDER_DELAY;
        let n = self.snaps.len();
        if rt >= last.t {
            return Some(self.extrapolate(rt - last.t));
        }
        let first = self.snaps[0];
        if rt <= first.t {
            return Some(Sample { pos: first.pos, rot: first.rot, speed_kmh: first.speed_kmh, extrapolating: false });
        }
        let i = (1..n).find(|&i| self.snaps[i].t >= rt)?;
        let a = self.snaps[i - 1];
        let b = self.snaps[i];
        let u = ((rt - a.t) / (b.t - a.t).max(1e-6)) as f32;
        // Catmull-Rom through the neighbours keeps speed continuous across packets.
        let p0 = if i >= 2 { self.snaps[i - 2].pos } else { a.pos * 2.0 - b.pos };
        let p3 = if i + 1 < n { self.snaps[i + 1].pos } else { b.pos * 2.0 - a.pos };
        // No cubic overshoot across an abrupt reversal or a stop.
        let pos = if a.velocity.zip(b.velocity).is_some_and(|(x, y)|
            x.dot(y) <= 0.0 || x.distance(y) > 250.0) {
            a.pos.lerp(b.pos, u)
        } else {
            catmull_rom(p0, a.pos, b.pos, p3, u).clamp(a.pos.min(b.pos), a.pos.max(b.pos))
        };
        Some(Sample {
            pos,
            rot: a.rot.slerp(b.rot, u),
            speed_kmh: a.speed_kmh + (b.speed_kmh - a.speed_kmh) * u,
            extrapolating: false,
        })
    }

    /// Guess ahead `ahead` seconds past the newest pose using its velocity and yaw rate.
    fn extrapolate(&self, ahead: f64) -> Sample {
        let n = self.snaps.len();
        let b = self.snaps[n - 1];
        let a = self.snaps[n - 2];
        run_on(a, b, ahead.min(if b.velocity.is_some() { 0.035 } else { MAX_EXTRAPOLATE }))
    }
}

/// `ahead` seconds on from `b`, at the speed and turn rate from `a` to it.
fn run_on(a: Snap, b: Snap, ahead: f64) -> Sample {
    let dt = (b.t - a.t).max(1e-3) as f32;
    let ahead = ahead as f32;
    let vel = b.velocity.unwrap_or_else(|| (b.pos - a.pos) / dt);
    let yaw_rate = yaw_of(b.rot, a.rot) / dt;
    // Integrate a constant turn: rotate velocity about Z as time passes.
    let pos = if yaw_rate.abs() < 1e-4 {
        b.pos + vel * ahead
    } else {
        let th = yaw_rate * ahead;
        let (s, c) = th.sin_cos();
        let (vx, vy) = (vel.x, vel.y);
        let dx = (vx * s - vy * (1.0 - c)) / yaw_rate;
        let dy = (vy * s + vx * (1.0 - c)) / yaw_rate;
        b.pos + Vec3::new(dx, dy, vel.z * ahead)
    };
    let rot = Quat::from_rotation_z(yaw_rate * ahead) * b.rot;
    Sample { pos, rot, speed_kmh: b.speed_kmh, extrapolating: true }
}

/// Signed yaw (about +Z) taking `from` to `to`, wrapped to (-pi, pi].
fn yaw_of(to: Quat, from: Quat) -> f32 {
    let f0 = from * Vec3::Y;
    let f1 = to * Vec3::Y;
    let a0 = f0.y.atan2(f0.x);
    let a1 = f1.y.atan2(f1.x);
    let mut d = a1 - a0;
    while d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    while d <= -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d
}

fn catmull_rom(p0: Vec3, p1: Vec3, p2: Vec3, p3: Vec3, u: f32) -> Vec3 {
    let u2 = u * u;
    let u3 = u2 * u;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * u
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * u2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * u3)
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: f32 = 1.0 / 0.0142875; // game units per metre

    fn q_yaw(y: f32) -> [f32; 4] {
        Quat::from_rotation_z(y).to_array()
    }

    #[test]
    fn poses_that_arrive_bunched_neither_lag_nor_fling_their_rider() {
        let step = 1.0 / 30.0;
        let speed = 600.0_f32;
        let mut r = VehicleReplica::default();
        for k in 0..=6 {
            r.push_arrival(f64::from(k) * step, [speed * k as f32 * step as f32, 0.0, 0.0], q_yaw(0.0));
        }
        // Two late ones in one frame, and the next 4 ms after them.
        let t = 8.0 * step;
        r.push_arrival(t, [140.0, 0.0, 0.0], q_yaw(0.0));
        r.push_arrival(t, [160.0, 0.0, 0.0], q_yaw(0.0));
        assert!((r.sample_arrival(t + RENDER_DELAY).unwrap().pos.x - 160.0).abs() < 0.01);
        r.push_arrival(t + 0.004, [180.0, 0.0, 0.0], q_yaw(0.0));
        let ahead = |s: f64| r.sample_arrival(t + 0.004 + RENDER_DELAY + s).unwrap().pos.x - 180.0;
        assert!((ahead(0.1) - 60.0).abs() < 25.0, "{}", ahead(0.1));
        assert!((ahead(0.25) - ahead(3.0)).abs() < 0.01);
        // A run held up on the way comes within a tenth of a second: no faster than all of it.
        let mut late = VehicleReplica::default();
        for (t, x) in [(0.0, 0.0), (0.5, 20.0), (0.601, 360.0)] {
            late.push_arrival(t, [x, 0.0, 0.0], q_yaw(0.0));
        }
        let on = late.sample_arrival(3.0).unwrap().pos.x - 360.0;
        assert!((on - 360.0 / 0.601 * 0.25).abs() < 1.0, "{on}");
        // Eight frames, two poses each. The entire earlier history is gone.
        let mut burst = VehicleReplica::default();
        for frame in 0..8 {
            for offset in 0..2 {
                let x = (2 * frame + offset) as f32 * 20.0;
                burst.push_arrival(f64::from(frame) * 0.015, [x, 0., 0.], q_yaw(0.));
            }
        }
        let extra = burst.sample_arrival(0.5).unwrap().pos.x - 300.0;
        assert!((extra - speed * 0.25).abs() < 1.0, "{extra}");
        // Too few to tell a speed from: it holds.
        let mut new = VehicleReplica::default();
        new.push_arrival(0.0, [0.0; 3], q_yaw(0.0));
        new.push_arrival(0.004, [20.0, 0.0, 0.0], q_yaw(0.0));
        assert_eq!(new.sample_arrival(0.5).unwrap().pos.x, 20.0);
    }

    #[test]
    fn contact_anchor_uses_the_new_velocity() {
        let mut r = VehicleReplica::default();
        r.push_host(0.0, [0.0; 3], q_yaw(0.0), 36.0, [700.0, 0.0, 0.0]);
        for ms in 1..=1000 {
            let t = f64::from(ms) * 0.001;
            let vel = [ms as f32, 0.0, 0.0];
            r.push_host(t, [0.0; 3], q_yaw(0.0), 0.0, vel);
            assert_eq!(r.velocity_at(t + RENDER_DELAY), vel);
        }
    }

    #[test]
    fn host_stop_does_not_coast_on_pre_impact_velocity() {
        let mut r = VehicleReplica::default();
        r.push_host(0.0, [0.0; 3], q_yaw(0.0), 50.0, [1000.0, 0.0, 0.0]);
        r.push_host(0.05, [50.0, 0.0, 0.0], q_yaw(0.0), 0.0, [0.0; 3]);
        assert_eq!(r.sample(0.3).unwrap().pos.x, 50.0);
        assert_eq!(r.velocity_at(0.3), [0.0; 3]);
    }

    #[test]
    fn straight_line_with_jitter_stays_on_the_true_path() {
        let mut r = VehicleReplica::default();
        let speed = 20.0 * M; // 20 m/s
        let jitter = [0.0, 0.03, 0.01, 0.05, 0.0, 0.02, 0.04, 0.01];
        let mut max_err = 0.0f32;
        for k in 0..40 {
            let t_send = k as f64 * 0.05;
            r.push(t_send + 0.03 + jitter[k % 8], [speed * t_send as f32, 0.0, 0.0], q_yaw(0.0), 72.0);
            let now = t_send + 0.06;
            if k > 4 {
                let s = r.sample(now).unwrap();
                assert!(s.pos.y.abs() < 1e-3);
                // Truth at the drawn time is somewhere on the line; check it never runs backwards
                // or leaps: error against the ideal line point at (now - delay - mean latency).
                let ideal = speed * (now - RENDER_DELAY - 0.05) as f32;
                max_err = max_err.max((s.pos.x - ideal).abs() / M);
            }
        }
        assert!(max_err < 1.2, "max error {max_err} m");
    }

    #[test]
    fn drawn_speed_has_no_frame_spikes() {
        let mut r = VehicleReplica::default();
        let speed = 20.0 * M;
        for k in 0..30 {
            let t = k as f64 * 0.05;
            r.push(t, [speed * t as f32, 0.0, 0.0], q_yaw(0.0), 72.0);
        }
        let mut prev = r.sample(1.35).unwrap().pos.x;
        let mut prev_v: Option<f32> = None;
        for f in 1..60 {
            let now = 1.35 + f as f64 / 170.0;
            let x = r.sample(now).unwrap().pos.x;
            let v = (x - prev) * 170.0;
            if let Some(pv) = prev_v {
                assert!((v - pv).abs() < pv.abs() * 0.10 + 1.0, "speed jump {pv} -> {v}");
            }
            prev_v = Some(v);
            prev = x;
        }
    }

    /// The host stood behind a loading screen: the guest's clock is 0.2 s ahead, so the car sits
    /// at the end of its extrapolation and steps with the packets. It comes back between two
    /// real poses within 2.5 s, without the clock or the car going backwards.
    #[test]
    fn a_clock_ahead_of_the_host_eases_back_to_interpolating() {
        let speed = 1500.0_f32;
        let step = 0.005;
        let mut r = VehicleReplica::default();
        let mut newest = Some(0.0);
        let mut clock = 0.2;
        let mut last_x = f32::MIN;
        for ms in (0..4000).step_by(5) {
            let host = f64::from(ms) * 0.001;
            let packet = (ms % 45 == 0).then_some(host);
            if let Some(t) = packet {
                r.push_host(t, [speed * t as f32, 0.0, 0.0], q_yaw(0.0), 77.0, [speed, 0.0, 0.0]);
            }
            if ms > 0 {
                let before = clock;
                clock = advance_clock(clock, &mut newest, packet, step);
                assert!(clock - before >= step * 0.89, "at {ms} ms the clock went {}", clock - before);
            }
            let s = r.sample(clock).unwrap();
            assert!(s.pos.x >= last_x - 0.01, "at {ms} ms the car went back from {last_x} to {}", s.pos.x);
            if (45..500).contains(&ms) {
                assert!(s.extrapolating, "at {ms} ms");
            }
            if ms > 2500 {
                assert!(!s.extrapolating, "at {ms} ms");
                let moved = s.pos.x - last_x;
                assert!((moved - speed * step as f32).abs() < 0.5, "at {ms} ms it moved {moved}");
            }
            last_x = s.pos.x;
        }
    }

    #[test]
    fn a_clock_behind_the_host_catches_up() {
        // The first pose sets the clock, and so does one far ahead (the guest was loading).
        let mut newest = None;
        assert_eq!(advance_clock(5.0, &mut newest, None, 0.01), 5.01);
        assert_eq!(advance_clock(5.0, &mut newest, Some(90.0), 0.01), 90.0);
        assert_eq!(advance_clock(90.0, &mut newest, Some(90.5), 0.01), 90.5);
        // A little behind: it runs faster, by a tenth at most.
        let next = advance_clock(90.5, &mut newest, Some(90.7), 0.01);
        assert!((next - 90.511).abs() < 1e-9, "{next}");
    }

    #[test]
    fn a_late_packet_follows_the_turn_better_than_a_straight_line() {
        let mut r = VehicleReplica::default();
        let radius = 30.0 * M;
        let w = 0.5f32; // rad/s
        let truth = |t: f32| Vec3::new(radius * (w * t).sin(), radius * (1.0 - (w * t).cos()), 0.0);
        for k in 0..20 {
            let t = k as f32 * 0.05;
            r.push(t as f64, truth(t).to_array(), q_yaw(w * t), 54.0);
        }
        let last_t = 19.0 * 0.05;
        let ahead = 0.35f32;
        let s = r.sample((last_t + ahead) as f64 + RENDER_DELAY).unwrap();
        assert!(s.extrapolating);
        let want = truth(last_t + ahead);
        let err = s.pos.distance(want) / M;
        let n = 20;
        let straight = {
            let a = truth(last_t - 0.05);
            let b = truth(last_t);
            b + (b - a) / 0.05 * ahead
        };
        let straight_err = straight.distance(want) / M;
        let _ = n;
        assert!(err < 0.6, "turn error {err} m");
        assert!(err < straight_err, "turn {err} m vs straight {straight_err} m");
    }

    #[test]
    fn a_stopped_car_settles_and_stays() {
        let mut r = VehicleReplica::default();
        for k in 0..10 {
            r.push(k as f64 * 0.05, [100.0 * k as f32, 0.0, 0.0], q_yaw(0.0), 30.0);
        }
        for k in 10..14 {
            r.push(k as f64 * 0.05, [900.0, 0.0, 0.0], q_yaw(0.0), 0.0);
        }
        let a = r.sample(0.65 + RENDER_DELAY + 0.3).unwrap();
        let b = r.sample(0.65 + RENDER_DELAY + 3.0).unwrap();
        assert!((a.pos.x - 900.0).abs() < 1.0);
        assert_eq!(a.pos, b.pos, "no drift while stopped");
    }

    #[test]
    fn extrapolation_stops_after_the_cap() {
        let mut r = VehicleReplica::default();
        r.push(0.0, [0.0; 3], q_yaw(0.0), 30.0);
        r.push(0.05, [50.0, 0.0, 0.0], q_yaw(0.0), 30.0);
        let a = r.sample(0.05 + RENDER_DELAY + MAX_EXTRAPOLATE).unwrap();
        let b = r.sample(0.05 + RENDER_DELAY + 5.0).unwrap();
        assert_eq!(a.pos, b.pos);
    }

    #[test]
    fn teleport_snaps_and_bad_packets_are_ignored() {
        let mut r = VehicleReplica::default();
        r.push(0.0, [0.0; 3], q_yaw(0.0), 0.0);
        r.push(0.05, [10.0, 0.0, 0.0], q_yaw(0.0), 0.0);
        r.push(0.10, [20.0 * M, 0.0, 0.0], q_yaw(0.0), 0.0);
        let s = r.sample(0.10).unwrap();
        assert_eq!(s.pos.x, 20.0 * M);
        r.push(0.10, [0.0; 3], q_yaw(0.0), 0.0); // duplicate time
        r.push(0.02, [0.0; 3], q_yaw(0.0), 0.0); // out of order
        r.push(0.2, [f32::NAN, 0.0, 0.0], q_yaw(0.0), 0.0);
        assert_eq!(r.sample(0.10).unwrap().pos.x, 20.0 * M);
    }
}
