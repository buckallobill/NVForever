//! One log line per change-tick check, in place of Bevy's line per idle system (#9473).
//!
//! Bevy checks a world's change ticks each time 518,400,000 of them have passed
//! (`CHECK_TICK_THRESHOLD`) and warns for every system whose last run is older than
//! `MAX_CHANGE_AGE` [documented: bevy_ecs 0.20.1 `check_system_change_tick`]. A system that
//! has never run starts out at exactly that age (`FunctionSystem::initialize`), so the first
//! check already warns for each one, although no change is that old yet. Split screen's
//! systems and other switched-off parts never run, which made it hundreds of lines after
//! 15 to 90 minutes of play [observed: 0.10.x logs]. [`LOG_DIRECTIVE`] turns those lines
//! off, and [`report`] gives the rate of the ticks, which would show a real rise.

use bevy::diagnostic::FrameCount;
use bevy::ecs::change_detection::CheckChangeTicks;
use bevy::prelude::*;

/// The log directive for Bevy's warning per idle system, the only line of that module
/// [documented: bevy_ecs 0.20.1 `system/system.rs`]. It stands before the `[Log]` levels, so
/// `bevy_ecs::system::system=warn` there brings the lines back.
pub const LOG_DIRECTIVE: &str = "bevy_ecs::system::system=error";

pub struct ChangeTicksPlugin;

impl Plugin for ChangeTicksPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(report);
    }
}

/// The main world's state at a check.
#[derive(Clone, Copy, Default)]
struct Mark {
    tick: u32,
    secs: f64,
    frame: u32,
}

/// Log the main world's change ticks since the last check (from the start for the first).
fn report(check: On<CheckChangeTicks>, time: Res<Time<Real>>, frame: Res<FrameCount>, mut last: Local<Mark>) {
    let now = Mark { tick: check.present_tick().get(), secs: time.elapsed_secs_f64(), frame: frame.0 };
    info!("{}", line(*last, now));
    *last = now;
}

fn line(last: Mark, now: Mark) -> String {
    // All three counters may wrap or stand still; a check never divides by zero.
    let ticks = now.tick.wrapping_sub(last.tick);
    let secs = (now.secs - last.secs).max(0.001);
    let frames = now.frame.wrapping_sub(last.frame).max(1);
    format!(
        "change ticks: {ticks} in {:.1} min, {:.0} a second, {} a frame",
        secs / 60.0,
        f64::from(ticks) / secs,
        ticks / frames
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_gives_the_rate_since_the_last_check() {
        let a = Mark { tick: 0, secs: 0.0, frame: 0 };
        let b = Mark { tick: 600_000_000, secs: 3000.0, frame: 200_000 };
        assert_eq!(line(a, b), "change ticks: 600000000 in 50.0 min, 200000 a second, 3000 a frame");
        // The tick counter wraps after a few hours.
        let (c, d) = (Mark { tick: u32::MAX - 99, ..b }, Mark { tick: 500, secs: 3001.0, frame: 200_001 });
        assert_eq!(line(c, d), "change ticks: 600 in 0.0 min, 600 a second, 600 a frame");
        // No time and no frame between two checks.
        assert!(line(b, b).starts_with("change ticks: 0 in 0.0 min"));
    }

    #[derive(Resource, Default)]
    struct Checks(u32);

    /// Why the warning is no sign of missed changes: a system that has never run counts as
    /// the oldest age from the start, and still sees every change after the check that warns.
    #[test]
    fn a_system_first_run_after_a_check_still_sees_older_changes() {
        #[derive(Component)]
        struct Old;
        let mut world = World::new();
        world.init_resource::<Checks>();
        world.add_observer(|_: On<CheckChangeTicks>, mut n: ResMut<Checks>| n.0 += 1);
        let mut idle = IntoSystem::into_system(|q: Query<(), Added<Old>>| q.iter().count());
        idle.initialize(&mut world);
        world.increment_change_tick();
        world.spawn(Old);
        let check = loop {
            if let Some(check) = world.check_change_ticks() {
                break check;
            }
            for _ in 0..1_000_000 {
                world.increment_change_tick();
            }
        };
        idle.check_change_tick(check); // Bevy's warning: at once, about a change it still sees
        assert_eq!(world.resource::<Checks>().0, 1);
        assert_eq!(idle.run((), &mut world).unwrap(), 1);
    }
}
