//! Drawing the parts a code mod writes once per movement tick (wheels, suspension, a
//! steering wheel) between the ticks, at the time the vehicle under them is drawn at
//! ([`crate::tick_interp`]). Only the drawn copy changes: the mod and the network keep
//! the newest write.

use super::{PartTransform, Phase2dBridge, VehicleRenderItem};
use crate::tick_interp::{Blend, TickClock, TickTrack, MAX_EXTRAPOLATE_TICKS};
use bevy::prelude::{Quat, Vec3};
use fnv_codemod::owned_handles::HandleToken;

/// Two writes turned farther apart than this (radians, about 150 degrees) are not blended:
/// a blend turns the short way, which for a wheel near half a turn per step runs backwards.
const SPIN_LIMIT: f32 = 2.6;
/// A part moved farther than this (game units) in one step was placed, not moved.
const JUMP_UNITS: f32 = 100.0;
/// A scale changed by more than this in one step hides or shows a part.
const JUMP_SCALE: f32 = 0.5;

/// A written rotation as a unit quaternion; `None` for one that is all zero.
fn turn(q: [f32; 4]) -> Option<Quat> {
    let q = Quat::from_array(q);
    (q.length_squared() > 1e-8).then(|| q.normalize())
}

impl Blend for PartTransform {
    fn blend(&self, newer: &Self, f: f32) -> Self {
        let mix = |a: [f32; 3], b: [f32; 3]| Vec3::from_array(a).lerp(Vec3::from_array(b), f).to_array();
        let local_rot = match (turn(self.local_rot), turn(newer.local_rot)) {
            (Some(a), Some(b)) if a.angle_between(b) <= SPIN_LIMIT => a.slerp(b, f).normalize().to_array(),
            _ => newer.local_rot,
        };
        Self { local_pos: mix(self.local_pos, newer.local_pos), local_rot, local_scale: mix(self.local_scale, newer.local_scale) }
    }

    fn jumped(&self, newer: &Self) -> bool {
        Vec3::from_array(self.local_pos).distance(Vec3::from_array(newer.local_pos)) > JUMP_UNITS
            || (Vec3::from_array(self.local_scale) - Vec3::from_array(newer.local_scale)).abs().max_element() > JUMP_SCALE
    }
}

/// Stamp the writes made since the last frame with the step they answer (`tick`).
fn stamp(track: &mut TickTrack<PartTransform>, tick: u64) {
    track.one_per_step(tick);
    track.commit_persistent(tick);
}

/// The part to draw this frame; `current` is what the vehicle holds for it now.
fn drawn(track: &TickTrack<PartTransform>, current: &PartTransform, clock: TickClock) -> PartTransform {
    // Another writer (a pivot, the host's look) changed the part since: draw that.
    if track.newest() != Some(current) {
        return *current;
    }
    let time = clock.render_time();
    // A part at rest until its last write is not run on past it, so a snap does not overshoot.
    let rested = track.arc_window(time).is_some_and(|(a, b, _, _)| a == b);
    track.sample(time, if rested { 0.0 } else { MAX_EXTRAPOLATE_TICKS }).unwrap_or(*current)
}

impl Phase2dBridge {
    /// Put every part in `snapshot` that a mod writes at the frame's time on the steps'
    /// clock, stamping this frame's writes with the step they answer (`tick`). `each` gets
    /// every such part as written and as drawn. With `smooth` off they are drawn as written.
    pub fn draw_parts(
        &self,
        snapshot: &mut [VehicleRenderItem],
        tick: u64,
        clock: TickClock,
        smooth: bool,
        each: &mut dyn FnMut(HandleToken, &str, &PartTransform, &PartTransform),
    ) {
        let mut st = self.lock();
        for vehicle in st.vehicles.values_mut() {
            for track in vehicle.part_tracks.values_mut() {
                stamp(track, tick);
            }
        }
        for item in snapshot {
            let Some(vehicle) = st.vehicles.get(&item.token) else { continue };
            for (name, track) in &vehicle.part_tracks {
                let Some(part) = item.part_transforms.get_mut(name) else { continue };
                let written = *part;
                if smooth {
                    *part = drawn(track, &written, clock);
                }
                each(item.token, name, &written, part);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32) -> PartTransform {
        PartTransform { local_pos: [x, 0.0, 0.0], local_rot: [0.0, 0.0, 0.0, 1.0], local_scale: [1.0; 3] }
    }

    fn turned(radians: f32) -> PartTransform {
        PartTransform { local_rot: Quat::from_rotation_x(radians).to_array(), ..at(0.0) }
    }

    fn track(writes: &[PartTransform]) -> TickTrack<PartTransform> {
        let mut track = TickTrack::default();
        for (tick, value) in (1u64..).zip(writes) {
            track.write(*value);
            stamp(&mut track, tick);
        }
        track
    }

    /// The frame drawn `alpha` of the way through the step after `tick`.
    fn clock(tick: u64, alpha: f32) -> TickClock {
        TickClock { tick, alpha }
    }

    #[test]
    fn a_part_is_drawn_between_its_last_two_writes_at_the_body_time() {
        let t = track(&[at(0.0), at(10.0)]);
        assert!((drawn(&t, &at(10.0), clock(2, 0.5)).local_pos[0] - 5.0).abs() < 1e-4);
        // The frame stepped, and this step's write has not come yet: run on along the pair.
        assert!((drawn(&t, &at(10.0), clock(3, 0.5)).local_pos[0] - 15.0).abs() < 1e-4);
    }

    #[test]
    fn a_wheel_is_never_blended_near_half_a_turn() {
        let t = track(&[turned(0.0), turned(2.0)]);
        let half = Quat::from_array(drawn(&t, &turned(2.0), clock(2, 0.5)).local_rot);
        assert!(half.angle_between(Quat::from_rotation_x(1.0)) < 1e-2);
        let t = track(&[turned(0.0), turned(2.9)]);
        assert_eq!(drawn(&t, &turned(2.9), clock(2, 0.5)).local_rot, turned(2.9).local_rot);
    }

    #[test]
    fn a_hidden_or_moved_part_is_drawn_as_written() {
        let hidden = PartTransform { local_scale: [0.001; 3], ..at(0.0) };
        assert_eq!(drawn(&track(&[at(0.0), hidden]), &hidden, clock(2, 0.5)), hidden);
        assert_eq!(drawn(&track(&[at(0.0), at(500.0)]), &at(500.0), clock(2, 0.5)), at(500.0));
        // Newly set: one write.
        assert_eq!(drawn(&track(&[at(7.0)]), &at(7.0), clock(1, 0.5)), at(7.0));
    }

    #[test]
    fn a_snap_from_rest_does_not_overshoot() {
        let t = track(&[at(0.0), at(0.0), at(10.0)]);
        assert_eq!(drawn(&t, &at(10.0), clock(4, 0.5)), at(10.0));
    }

    #[test]
    fn two_writes_for_one_step_keep_the_last() {
        let mut t = track(&[at(0.0)]);
        t.write(at(50.0));
        t.write(at(10.0));
        stamp(&mut t, 2);
        assert!((drawn(&t, &at(10.0), clock(2, 0.5)).local_pos[0] - 5.0).abs() < 1e-4);
    }

    #[test]
    fn another_writer_is_drawn_as_it_is() {
        let t = track(&[at(0.0), at(10.0)]);
        assert_eq!(drawn(&t, &at(3.0), clock(2, 0.5)), at(3.0));
    }
}
