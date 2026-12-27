//! Which of a package's end idles play out before the actor's next package walks it away
//! (#9506, docs/spec-notes/idles.md §15.1), and what lets one go early.
//!
//! An idle that poses its actor's legs ends as soon as the actor has somewhere to go
//! (`idles.rs`) [design: owner 2026-10-31]. A package's end idle is asked for in the very
//! moment the package is over, so the next package's walk cut it every time: Dad's death
//! at Project Purity 0.57 s in [observed: report R-NXC7T555's log]. What the next package is
//! decides:
//!
//! - **One of the actor's own list:** the end idle of a Must Complete package plays to its
//!   end, the actor standing, though the idle leaves its legs to the walk; without the flag
//!   the actor walks off at once [observed: p87a_package_end_idle_then_walk_9506,
//!   p87c_next_package_during_the_end_idle_9506]. One whose clip ends in a held pose plays
//!   out whatever its flags ([`PlaysOut::ToPose`]).
//! - **One a script added while the idle played:** the idle stops at once, with the flag or
//!   without [observed: the same jobs] ([`cut_by_script`]).

use fnv_actor::idle_play::IdlePlay;
use fnv_game::idles::IdleSource;
use fnv_sim::FormId;

/// The longest clip, seconds, that is played out [design: Dad's death is 8 s, Colonel
/// Autumn's 10 s (#9506)].
const LONGEST_SECONDS: f32 = 15.0;

/// How long the last pose is held once it is reached, seconds; then the actor gets up and
/// goes where its package wants it [design: Dad's timer kills him 6.7 s after he reaches
/// it (#9506), and nobody may lie there for good].
pub const POSE_HOLD_SECONDS: f32 = 15.0;

/// How a package's end idle plays out though its actor has somewhere to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaysOut {
    /// To the pose its clip ends in (`IdleKeys::ends_in_pose`), held for
    /// [`POSE_HOLD_SECONDS`] [design: an exception to the owner's rule of 2026-10-31,
    /// docs/owner-review.md]. Its package need not be Must Complete: Dad's is not, and he
    /// stayed in place until the script's timer ran out, about 15 s after his end idle
    /// began [observed: p87b_dads_death_scene_9506].
    ToPose,
    /// To its end, once: its package is Must Complete [observed:
    /// p87c_next_package_during_the_end_idle_9506].
    ToEnd,
}

impl PlaysOut {
    /// Whether and how `play`, asked for by `source`, plays out. `poses_legs`: its legs win
    /// over the walk (`idles::holds_in_place`); `must_complete`: its package's flag. A held
    /// pose is one of a clip no longer than [`LONGEST_SECONDS`] that poses the legs.
    pub fn of(source: IdleSource, play: &IdlePlay, poses_legs: bool, must_complete: bool) -> Option<PlaysOut> {
        if source != IdleSource::PackageEnd {
            None
        } else if poses_legs && play.keys.length <= LONGEST_SECONDS && play.keys.ends_in_pose() {
            Some(PlaysOut::ToPose)
        } else {
            must_complete.then_some(PlaysOut::ToEnd)
        }
    }
}

/// Whether a script's package cuts an end idle: the actor's package now (`now`) is the one
/// a script added (`script`), and it was not when the idle began (`then`) [observed:
/// p87a_package_end_idle_then_walk_9506, p87c_next_package_during_the_end_idle_9506]. One
/// already there as the idle begins (its package's end script adds it) was not measured:
/// the actor then breaks out to walk as from any idle, or plays to its held pose
/// [hypothesis].
pub fn cut_by_script(then: Option<FormId>, now: Option<FormId>, script: Option<FormId>) -> bool {
    now.is_some() && now == script && now != then
}

/// What may have befallen an actor whose end idle plays out. (Its death is not here: the
/// body falls from the pose, `deaths.rs`.)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Befell {
    /// A script disabled it.
    pub disabled: bool,
    /// A script put it somewhere else.
    pub moved: bool,
    /// It is alerted, fights (or flees from a fight) or searches.
    pub fights: bool,
    /// It was hit.
    pub hit: bool,
    /// It is in a conversation, with the player or another actor. (A line it says by
    /// itself is none: Dad may speak as he lies there.)
    pub talks: bool,
}

impl Befell {
    /// Why its idle is let go, if it is [design].
    pub fn lets_go(&self) -> Option<&'static str> {
        [(self.disabled, "it is disabled"), (self.moved, "it was moved"), (self.fights, "it is alerted or fights"), (self.hit, "it was hit"), (self.talks, "it is talked to")]
            .into_iter()
            .find_map(|(is, why)| is.then_some(why))
    }
}

#[cfg(test)]
#[path = "end_idles_tests.rs"]
mod tests;
