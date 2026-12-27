//! Which of a package's end idles play out before the actor's next package walks it away
//! (#9506, docs/spec-notes/idles.md §15.1), and what lets one go early.
//!
//! An idle that poses its actor's legs ends as soon as the actor has somewhere to go
//! (`idles.rs`) [design: owner 2026-10-31]. A package's end idle is asked for in the very
//! moment the package is over, so the next package's walk cut it every time: Dad's death
//! at Project Purity 0.57 s in [observed: report R-NXC7T555's log]. One whose clip ends in a
//! held pose is left to play out ([`plays_to_pose`]); every other idle keeps the owner's
//! rule, a Must Complete package's end idle too (the original plays that one out before the
//! actor's own next package [observed: p87c_next_package_during_the_end_idle_9506], #9506).

use fnv_actor::idle_play::IdlePlay;
use fnv_game::idles::IdleSource;

/// The longest clip, seconds, that is played out [design: Dad's death is 8 s, Colonel
/// Autumn's 10 s (#9506)].
const LONGEST_SECONDS: f32 = 15.0;

/// How long the last pose is held once it is reached, seconds; then the actor gets up and
/// goes where its package wants it [design: Dad's timer kills him 6.7 s after he reaches
/// it (#9506), and nobody may lie there for good].
pub const POSE_HOLD_SECONDS: f32 = 15.0;

/// Whether `play`, asked for by `source`, plays to the pose its clip ends in
/// (`IdleKeys::ends_in_pose`), held for [`POSE_HOLD_SECONDS`], though its actor has
/// somewhere to go [design: an exception to the owner's rule of 2026-10-31,
/// docs/owner-review.md; what the original does: observer check
/// 9506-package-end-idle-walk]. Only a package's end idle no longer than
/// [`LONGEST_SECONDS`] does; of any other idle the actor breaks out to walk.
pub fn plays_to_pose(source: IdleSource, play: &IdlePlay) -> bool {
    source == IdleSource::PackageEnd && play.keys.length <= LONGEST_SECONDS && play.keys.ends_in_pose()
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
