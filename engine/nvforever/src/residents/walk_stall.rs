//! Actors that are on their way and go nowhere, for the log (#9214): one that stood within
//! [`STALL_REACH`] of a spot for [`STALL_AFTER`] seconds of a walk is told once, with what
//! keeps it there. It says why, and changes nothing.

use std::collections::{HashMap, HashSet};

/// Seconds without progress before it is told [design: longer than a door or a turn takes].
const STALL_AFTER: f32 = 5.0;
/// Less than this moved (units) is no progress [design: about a body's width].
const STALL_REACH: f32 = 32.0;

#[derive(Debug)]
struct Stall {
    from: [f32; 3],
    since: f32,
    told: bool,
}

/// The walks under way, by actor.
#[derive(Debug, Default)]
pub(super) struct Stalls(HashMap<u32, Stall>);

impl Stalls {
    /// `id`, on its way, is at `feet` at `now`: true once when it has made no progress for
    /// [`STALL_AFTER`].
    pub fn step(&mut self, id: u32, feet: [f32; 3], now: f32) -> bool {
        let s = self.0.entry(id).or_insert(Stall { from: feet, since: now, told: false });
        if (feet[0] - s.from[0]).hypot(feet[1] - s.from[1]) >= STALL_REACH {
            *s = Stall { from: feet, since: now, told: false };
        }
        let due = !s.told && now - s.since >= STALL_AFTER;
        s.told |= due;
        due
    }

    /// Who is not on its way any more starts anew.
    pub fn keep(&mut self, on_way: &HashSet<u32>) {
        self.0.retain(|id, _| on_way.contains(id));
    }
}

/// What is known of a walker that makes no progress.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Facts {
    pub line: bool,
    pub talk: bool,
    pub furniture: bool,
    pub staggers: bool,
    pub draws: bool,
    pub idle: bool,
    pub held: bool,
    pub speed: f32,
    /// The collision world is loaded where it stands.
    pub physics: bool,
}

/// Why it stands: the first that applies.
pub(super) fn reason(f: &Facts) -> &'static str {
    if f.line {
        "held by a line between it and another actor"
    } else if f.talk {
        "held by a conversation or a greeting"
    } else if f.furniture {
        "on furniture or getting up"
    } else if f.staggers {
        "staggering"
    } else if f.draws {
        "drawing its stance"
    } else if f.idle {
        "held by an idle"
    } else if f.held {
        "held by a script or in panic"
    } else if f.speed <= 0.0 {
        "its speed is 0"
    } else if f.physics {
        "nothing holds it: blocked, waiting or not moved"
    } else {
        "nothing holds it, no collision loaded there: the plain walker does not move it"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_without_progress_is_told_once() {
        let mut s = Stalls::default();
        let told = |s: &mut Stalls, x: f32, now: f32| s.step(7, [x, 0.0, 0.0], now);
        assert!(!told(&mut s, 0.0, 10.0) && !told(&mut s, 5.0, 14.9));
        assert!(told(&mut s, 5.0, 15.0));
        assert!(!told(&mut s, 5.0, 30.0), "once");
        // On its way again, and stuck again.
        assert!(!told(&mut s, 100.0, 31.0) && !told(&mut s, 101.0, 35.0));
        assert!(told(&mut s, 101.0, 36.0));
        // A walk that ended starts anew.
        s.keep(&HashSet::new());
        assert!(!told(&mut s, 101.0, 60.0));
    }

    #[test]
    fn the_reasons_tell_the_causes_apart() {
        let walks = Facts { speed: 100.0, physics: true, ..Facts::default() };
        let said = [reason(&Facts { line: true, held: true, ..walks }), reason(&Facts { held: true, ..walks }), reason(&walks), reason(&Facts { physics: false, ..walks }), reason(&Facts { speed: 0.0, ..walks })];
        assert_eq!(said.iter().collect::<HashSet<_>>().len(), said.len());
        assert!(said[0].contains("line"));
    }
}
