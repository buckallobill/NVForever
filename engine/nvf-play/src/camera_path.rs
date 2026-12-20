//! Camera paths: keys in game space and the camera's pose between them.
//!
//! One copy for every user: the benchmark's routes (`nvforever` `benchmark/path.rs`,
//! docs/design/benchmark-mode.md "Camera path schema 1") and paths made in the game.
//!
//! - A key ([`Waypoint`]) is the camera's eye in game units (Z up), a compass heading in
//!   degrees (0 north, clockwise) and a pitch in degrees (negative looks down), with the
//!   seconds of travel from the key before it. The first key's seconds are not used.
//! - [`Motion::Eased`] [design, #4973] is the benchmark's motion, unchanged: each step
//!   eases in and out (cubic smoothstep), so the camera stands still for an instant at
//!   every key. The heading turns the short way round.
//! - [`Motion::Smooth`] [design] is for a filmed move: one curve through all the keys
//!   that keeps its speed across them and eases only at the two ends.
//!   - The curve is a cubic Hermite spline over the keys' times. A key's velocity is the
//!     slope between its two neighbours (the step to its one neighbour at either end), so
//!     the speed is continuous at every key and two keys alone give a straight line.
//!   - The heading is first unwound along the keys, each step the short way round, and
//!     then follows the same curve; the result is brought back into `[0, 360)`.
//!   - A curve may swing past its keys. The pitch is held inside ±[`MAX_PITCH`]; a value
//!     from [`value`] is held inside the range its keys span.
//!   - The ends: the camera's speed along the curve rises from nothing over the first
//!     [`ease_secs`] and falls to nothing over the last, at the same total time
//!     ([`ease_ends`]).
//! - Neither motion knows about walls: a path is clear of them or it is not.

use serde::{Deserialize, Serialize};

/// The pitch a pose is held inside, degrees: the range a key's pitch may have.
pub const MAX_PITCH: f32 = 89.0;

/// The longest ease at either end of a smooth path, seconds.
pub const EASE_SECS: f64 = 1.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Waypoint {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub yaw: f32,
    pub pitch: f32,
    /// Travel time from the preceding key. The first key is at zero.
    pub duration_secs: f64,
}

/// How the camera moves between the keys (module notes).
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Motion {
    /// Every step eases in and out: the benchmark's motion.
    #[default]
    Eased,
    /// One curve through the keys, eased at the two ends only.
    Smooth,
}

/// The whole path's travel time, seconds.
pub fn duration(keys: &[Waypoint]) -> f64 {
    keys.iter().skip(1).map(|w| w.duration_secs).sum()
}

/// The camera's pose `elapsed` seconds into the path; past the end, the last key.
/// `keys` holds at least one key. Between keys the pose's `duration_secs` is 0; at or past
/// the end the last key is given as it is.
pub fn pose(keys: &[Waypoint], motion: Motion, elapsed: f64) -> Waypoint {
    match motion {
        Motion::Eased => pose_eased(keys, elapsed),
        Motion::Smooth => pose_smooth(keys, elapsed),
    }
}

/// A value that rides the path beside the camera (a field of view, say): `values[i]` is
/// its value at `keys[i]`, and it moves between them as the pose does.
pub fn value(values: &[f32], keys: &[Waypoint], motion: Motion, elapsed: f64) -> f32 {
    debug_assert_eq!(values.len(), keys.len());
    let (Some(&first), Some(&last)) = (values.first(), values.last()) else { return 0.0 };
    match motion {
        Motion::Eased => {
            let mut elapsed = elapsed;
            let mut from = first;
            for (to, key) in values.iter().zip(keys).skip(1) {
                if elapsed < key.duration_secs {
                    let t = (elapsed / key.duration_secs).clamp(0.0, 1.0) as f32;
                    let eased = t * t * (3.0 - 2.0 * t);
                    return from + (to - from) * eased;
                }
                elapsed -= key.duration_secs;
                from = *to;
            }
            last
        }
        Motion::Smooth => {
            let times = times(keys);
            let (low, high) = values.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(l, h), v| (l.min(*v), h.max(*v)));
            hermite(values, &times, ease_ends(elapsed, duration(keys))).clamp(low, high)
        }
    }
}

/// [`Motion::Eased`]: the benchmark's pose, as `Scene::pose` computed it.
pub fn pose_eased(keys: &[Waypoint], mut elapsed: f64) -> Waypoint {
    let mut from = keys[0];
    for &to in &keys[1..] {
        if elapsed < to.duration_secs {
            let t = (elapsed / to.duration_secs).clamp(0.0, 1.0) as f32;
            let eased = t * t * (3.0 - 2.0 * t);
            let lerp = |a, b| a + (b - a) * eased;
            let turn = short_turn(from.yaw, to.yaw);
            return Waypoint {
                x: lerp(from.x, to.x),
                y: lerp(from.y, to.y),
                z: lerp(from.z, to.z),
                yaw: (from.yaw + turn * eased).rem_euclid(360.0),
                pitch: lerp(from.pitch, to.pitch),
                duration_secs: 0.0,
            };
        }
        elapsed -= to.duration_secs;
        from = to;
    }
    from
}

/// [`Motion::Smooth`]: the pose on the curve through the keys (module notes).
pub fn pose_smooth(keys: &[Waypoint], elapsed: f64) -> Waypoint {
    let total = duration(keys);
    if keys.len() < 2 || elapsed >= total {
        return Waypoint { duration_secs: 0.0, ..keys[keys.len() - 1] };
    }
    let times = times(keys);
    let at = ease_ends(elapsed, total);
    let channel = |of: fn(&Waypoint) -> f32| hermite(&keys.iter().map(of).collect::<Vec<_>>(), &times, at);
    // The heading, unwound: each key the short way round from the one before.
    let mut headings = Vec::with_capacity(keys.len());
    let mut heading = keys[0].yaw;
    headings.push(heading);
    for pair in keys.windows(2) {
        heading += short_turn(pair[0].yaw, pair[1].yaw);
        headings.push(heading);
    }
    Waypoint {
        x: channel(|w| w.x),
        y: channel(|w| w.y),
        z: channel(|w| w.z),
        yaw: wrap_heading(hermite(&headings, &times, at)),
        pitch: channel(|w| w.pitch).clamp(-MAX_PITCH, MAX_PITCH),
        duration_secs: 0.0,
    }
}

/// The ease at either end of a smooth path of `total` seconds: [`EASE_SECS`], or a
/// quarter of a shorter path.
pub fn ease_secs(total: f64) -> f64 {
    EASE_SECS.min(total / 4.0)
}

/// Where on the curve's own clock the camera is `elapsed` seconds into a smooth path of
/// `total` seconds: its speed rises in a straight line from nothing over the first
/// [`ease_secs`], holds, and falls to nothing over the last, and the path still takes
/// `total` seconds.
pub fn ease_ends(elapsed: f64, total: f64) -> f64 {
    if total <= 0.0 {
        return 0.0;
    }
    let t = elapsed.clamp(0.0, total);
    let ramp = ease_secs(total);
    // The speed held in the middle, so that the eased ends lose no time.
    let speed = total / (total - ramp);
    if t < ramp {
        speed * t * t / (2.0 * ramp)
    } else if t <= total - ramp {
        speed * (t - ramp / 2.0)
    } else {
        total - speed * (total - t) * (total - t) / (2.0 * ramp)
    }
}

/// A heading brought into `[0, 360)`: f32 `rem_euclid` gives 360.0 itself for a tiny
/// negative value.
fn wrap_heading(deg: f32) -> f32 {
    let h = deg.rem_euclid(360.0);
    if h >= 360.0 { 0.0 } else { h }
}

/// The turn from one heading to another the short way round, degrees in `[-180, 180)`.
fn short_turn(from: f32, to: f32) -> f32 {
    (to - from + 180.0).rem_euclid(360.0) - 180.0
}

/// The time each key is reached, seconds from the first.
fn times(keys: &[Waypoint]) -> Vec<f64> {
    let mut at = 0.0;
    keys.iter()
        .enumerate()
        .map(|(i, w)| {
            if i > 0 {
                at += w.duration_secs;
            }
            at
        })
        .collect()
}

/// The cubic Hermite curve through `values` at `times`, read at `at` (clamped to the
/// path). A key's slope is that between its neighbours.
fn hermite(values: &[f32], times: &[f64], at: f64) -> f32 {
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 || at <= times[0] {
        return values[0];
    }
    if at >= times[n - 1] {
        return values[n - 1];
    }
    // The step `at` is in: the last key reached at or before it.
    let i = times.partition_point(|t| *t <= at).clamp(1, n - 1) - 1;
    let slope = |k: usize| {
        let (a, b) = (k.saturating_sub(1), (k + 1).min(n - 1));
        let span = times[b] - times[a];
        if span > 0.0 { f64::from(values[b] - values[a]) / span } else { 0.0 }
    };
    let h = times[i + 1] - times[i];
    if h <= 0.0 {
        return values[i + 1];
    }
    let s = (at - times[i]) / h;
    let (s2, s3) = (s * s, s * s * s);
    let (from, to) = (f64::from(values[i]), f64::from(values[i + 1]));
    let v = (2.0 * s3 - 3.0 * s2 + 1.0) * from + (s3 - 2.0 * s2 + s) * h * slope(i) + (-2.0 * s3 + 3.0 * s2) * to + (s3 - s2) * h * slope(i + 1);
    v as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(x: f32, y: f32, yaw: f32, pitch: f32, secs: f64) -> Waypoint {
        Waypoint { x, y, z: 100.0, yaw, pitch, duration_secs: secs }
    }

    /// Where the curve is at its own clock's `at`, without the eased ends.
    fn on_curve(keys: &[Waypoint], at: f64) -> (f32, f32) {
        let t = times(keys);
        (hermite(&keys.iter().map(|w| w.x).collect::<Vec<_>>(), &t, at), hermite(&keys.iter().map(|w| w.y).collect::<Vec<_>>(), &t, at))
    }

    #[test]
    fn eased_is_the_benchmarks_pose() {
        let keys = [key(0.0, 0.0, 350.0, 0.0, 0.0), key(64.0, 0.0, 10.0, 0.0, 4.0)];
        assert_eq!(pose(&keys, Motion::Eased, 1.0).x, 10.0);
        assert_eq!(pose(&keys, Motion::Eased, 2.0).yaw, 0.0);
        assert_eq!(pose(&keys, Motion::Eased, 8.0), keys[1]);
        assert_eq!(pose(&keys, Motion::Eased, 0.0), Waypoint { duration_secs: 0.0, ..keys[0] });
        assert_eq!(duration(&keys), 4.0);
    }

    #[test]
    fn the_first_keys_seconds_are_not_travel() {
        let keys = [key(0.0, 0.0, 0.0, 0.0, 9.0), key(10.0, 0.0, 0.0, 0.0, 2.0)];
        assert_eq!(duration(&keys), 2.0);
        assert_eq!(times(&keys), vec![0.0, 2.0]);
    }

    #[test]
    fn smooth_starts_and_ends_on_the_keys() {
        let keys = [key(0.0, 0.0, 10.0, -5.0, 0.0), key(100.0, 50.0, 80.0, 10.0, 3.0), key(150.0, 200.0, 170.0, -20.0, 2.0)];
        assert_eq!(pose(&keys, Motion::Smooth, 0.0), keys[0]);
        assert_eq!(pose(&keys, Motion::Smooth, 5.0), Waypoint { duration_secs: 0.0, ..keys[2] });
        assert_eq!(pose(&keys, Motion::Smooth, 99.0), Waypoint { duration_secs: 0.0, ..keys[2] });
        assert_eq!(pose(&keys, Motion::Smooth, -1.0), keys[0]);
    }

    #[test]
    fn the_curve_passes_through_every_key_at_its_time() {
        let keys = [key(0.0, 0.0, 0.0, 0.0, 0.0), key(100.0, 50.0, 0.0, 0.0, 3.0), key(150.0, 200.0, 0.0, 0.0, 2.0), key(-40.0, 260.0, 0.0, 0.0, 4.0)];
        for (k, at) in keys.iter().zip(times(&keys)) {
            assert_eq!(on_curve(&keys, at), (k.x, k.y));
        }
    }

    #[test]
    fn two_keys_are_a_straight_line() {
        let keys = [key(0.0, 0.0, 0.0, 0.0, 0.0), key(80.0, 40.0, 0.0, 0.0, 4.0)];
        for at in [0.5, 1.0, 2.0, 3.3] {
            let (x, y) = on_curve(&keys, at);
            assert!((x - 20.0 * at as f32).abs() < 1e-3 && (y - 10.0 * at as f32).abs() < 1e-3, "{at}: {x}, {y}");
        }
    }

    #[test]
    fn evenly_spaced_keys_in_a_line_keep_one_speed() {
        let keys = [key(0.0, 0.0, 0.0, 0.0, 0.0), key(10.0, 0.0, 0.0, 0.0, 1.0), key(20.0, 0.0, 0.0, 0.0, 1.0), key(30.0, 0.0, 0.0, 0.0, 1.0)];
        for at in [0.25, 0.9, 1.5, 2.75] {
            assert!((on_curve(&keys, at).0 - 10.0 * at as f32).abs() < 1e-3, "{at}");
        }
    }

    #[test]
    fn the_speed_does_not_jump_at_a_key() {
        // Uneven steps: a slow one, then a fast one.
        let keys = [key(0.0, 0.0, 0.0, 0.0, 0.0), key(50.0, 0.0, 0.0, 0.0, 5.0), key(300.0, 80.0, 0.0, 0.0, 1.0), key(320.0, 200.0, 0.0, 0.0, 2.0)];
        let d = 1e-3;
        for at in [5.0, 6.0] {
            let (before, here, after) = (on_curve(&keys, at - d), on_curve(&keys, at), on_curve(&keys, at + d));
            let (vx0, vx1) = ((here.0 - before.0) / d as f32, (after.0 - here.0) / d as f32);
            let (vy0, vy1) = ((here.1 - before.1) / d as f32, (after.1 - here.1) / d as f32);
            assert!((vx0 - vx1).abs() < 1.0 && (vy0 - vy1).abs() < 1.0, "{at}: {vx0} {vx1}, {vy0} {vy1}");
        }
    }

    #[test]
    fn the_heading_turns_the_short_way_through_north() {
        let keys = [key(0.0, 0.0, 340.0, 0.0, 0.0), key(10.0, 0.0, 0.0, 0.0, 4.0), key(20.0, 0.0, 20.0, 0.0, 4.0)];
        // Evenly turning keys: the middle of the path is the middle key.
        assert!(pose(&keys, Motion::Smooth, 4.0).yaw.min(360.0 - pose(&keys, Motion::Smooth, 4.0).yaw) < 1e-3);
        let mut last = -20.0f32;
        for step in 0..=80 {
            let yaw = pose(&keys, Motion::Smooth, f64::from(step) * 0.1).yaw;
            assert!((0.0..360.0).contains(&yaw));
            let unwound = if yaw > 180.0 { yaw - 360.0 } else { yaw };
            assert!(unwound >= last - 1e-3 && (-20.0..=20.0).contains(&unwound.round()), "step {step}: {yaw}");
            last = unwound;
        }
    }

    #[test]
    fn the_heading_never_reads_360() {
        assert_eq!(wrap_heading(-1e-8), 0.0);
        assert_eq!(wrap_heading(360.0), 0.0);
        assert_eq!(wrap_heading(-10.0), 350.0);
        let keys = [key(0.0, 0.0, 0.0, 0.0, 0.0), key(10.0, 0.0, 350.0, 0.0, 4.0)];
        for step in 0..=400 {
            let yaw = pose(&keys, Motion::Smooth, f64::from(step) * 0.01).yaw;
            assert!((0.0..360.0).contains(&yaw), "step {step}: {yaw}");
        }
    }

    #[test]
    fn the_pitch_stays_inside_its_range() {
        let keys = [key(0.0, 0.0, 0.0, 0.0, 0.0), key(1.0, 0.0, 0.0, 89.0, 1.0), key(2.0, 0.0, 0.0, 89.0, 3.0), key(3.0, 0.0, 0.0, 0.0, 1.0)];
        for step in 0..=50 {
            let p = pose(&keys, Motion::Smooth, f64::from(step) * 0.1).pitch;
            assert!((-MAX_PITCH..=MAX_PITCH).contains(&p), "step {step}: {p}");
        }
    }

    #[test]
    fn the_ends_ease_and_lose_no_time() {
        for total in [0.4, 2.0, 10.0, 300.0] {
            assert_eq!(ease_ends(0.0, total), 0.0);
            assert!((ease_ends(total, total) - total).abs() < 1e-9);
            assert!((ease_ends(total / 2.0, total) - total / 2.0).abs() < 1e-9, "the middle of the path is the middle of the curve");
            let mut last = 0.0;
            for step in 1..=1000 {
                let at = ease_ends(total * f64::from(step) / 1000.0, total);
                assert!(at > last, "total {total}, step {step}");
                last = at;
            }
        }
        assert_eq!(ease_secs(10.0), 1.0);
        assert_eq!(ease_secs(2.0), 0.5);
        // Slower than the clock at the ends, faster in the middle.
        assert!(ease_ends(0.5, 10.0) < 0.5 && ease_ends(9.5, 10.0) > 9.5);
        assert_eq!(ease_ends(3.0, 0.0), 0.0);
    }

    #[test]
    fn a_value_rides_the_path() {
        let keys = [key(0.0, 0.0, 0.0, 0.0, 0.0), key(10.0, 0.0, 0.0, 0.0, 2.0), key(20.0, 0.0, 0.0, 0.0, 2.0)];
        let fov = [75.0, 40.0, 75.0];
        for motion in [Motion::Eased, Motion::Smooth] {
            assert_eq!(value(&fov, &keys, motion, 0.0), 75.0);
            assert_eq!(value(&fov, &keys, motion, 4.0), 75.0);
            assert_eq!(value(&fov, &keys, motion, 9.0), 75.0);
            for step in 0..=40 {
                let v = value(&fov, &keys, motion, f64::from(step) * 0.1);
                assert!((40.0..=75.0).contains(&v), "{motion:?} step {step}: {v}");
            }
        }
        assert_eq!(value(&fov, &keys, Motion::Eased, 2.0), 40.0);
        assert!((value(&fov, &keys, Motion::Smooth, 2.0) - 40.0).abs() < 1e-3);
        assert_eq!(value(&fov, &keys, Motion::Eased, 1.0), 57.5);
    }

    #[test]
    fn one_key_is_a_still_camera() {
        let keys = [key(5.0, 6.0, 90.0, -10.0, 0.0)];
        for motion in [Motion::Eased, Motion::Smooth] {
            assert_eq!(pose(&keys, motion, 3.0), keys[0]);
        }
        assert_eq!(value(&[60.0], &keys, Motion::Smooth, 3.0), 60.0);
    }

    #[test]
    fn the_motion_reads_and_writes_in_lower_case() {
        assert_eq!(serde_json::to_string(&Motion::Smooth).unwrap(), "\"smooth\"");
        assert_eq!(serde_json::from_str::<Motion>("\"eased\"").unwrap(), Motion::Eased);
        assert_eq!(Motion::default(), Motion::Eased);
    }
}
