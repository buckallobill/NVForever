//! The sneak word and a sneak attack's "unseen" in a co-op game (#8176,
//! docs/design/detection.md §12).
//!
//! A guest's game runs no detection of its own: its NPCs are the host's, drawn here with
//! their AI off, and an actor whose AI is off detects no one (SetActorsAI 0 [documented:
//! GECK wiki SetActorsAI]). Read from this game, every guest was always HIDDEN and every
//! hit it made crouched was a sneak attack, on a foe fighting it too [observed: player
//! report R-XBCEVNCY, #8176]. The host measures each guest's stand-in as it measures its
//! own player, so the host says what its NPCs know of the guest ([`Game::sneak_seen`] of
//! the stand-in), and the guest reads that ([`Game::coop_sneak`]) [design].

use fnv_sim::FormId;
use crate::detection::{Band, SneakState};
use crate::game::Game;

/// What the world's actors know of one target (the player, or another player's actor on
/// the host): the inputs of the sneak word (HIDDEN, DETECTED, CAUTION, DANGER;
/// [`SneakSeen::state`]) and of a sneak attack's "unseen".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SneakSeen {
    /// The first actor (by FormID) in Combat with the target as its combat target: DANGER.
    pub fighting: Option<FormId>,
    /// The first actor (by FormID) searching for the target: CAUTION. One that searches for
    /// a cloaked target it detects is among [`SneakSeen::detected_by`] alone (#9881).
    pub searching: Option<FormId>,
    /// The actors with the target in their Detected band, the most sure first: DETECTED.
    pub detected_by: Vec<FormId>,
}

impl SneakSeen {
    /// The sneak state this gives, and the actor behind it: `Danger` with the one fighting,
    /// else `Caution` with the one searching, else `Detected` with the most sure detector,
    /// else `Hidden` with none ([`Game::player_sneak_state`]'s rule, #9519).
    pub fn state(&self) -> (SneakState, Option<FormId>) {
        if let Some(who) = self.fighting {
            return (SneakState::Danger, Some(who));
        }
        if let Some(who) = self.searching {
            return (SneakState::Caution, Some(who));
        }
        match self.detected_by.first() {
            Some(&who) => (SneakState::Detected, Some(who)),
            None => (SneakState::Hidden, None),
        }
    }
}

impl Game<'_> {
    /// Whether `actor` fights `target`, a player: [`Game::fights_player`] for this game's
    /// own player, the same rule with another player's actor as the target (without its reach
    /// check, #8268, which measures from this game's own player).
    pub fn fights_for_sneak(&self, actor: FormId, target: FormId) -> bool {
        if target == FormId::PLAYER_REF {
            return self.fights_player(actor);
        }
        !self.is_coop_actor(actor)
            && self.fighting_target_of(actor) == Some(target)
            && self.takes_part_against_player(actor)
    }

    /// Whether `actor` searches for `target`, a player: [`Game::searches_for_player`] for
    /// this game's own player, the same rule with another player's actor as the target.
    pub fn searches_for_sneak(&self, actor: FormId, target: FormId) -> bool {
        if target == FormId::PLAYER_REF {
            return self.searches_for_player(actor);
        }
        !self.is_coop_actor(actor)
            && self.awareness.get(actor).is_some_and(|a| a.state.searching() && a.hunts(target))
            && !self.awareness.calm_to_player.contains(&actor)
            && !self.with_player(actor)
            && self.takes_part_against_player(actor)
    }

    /// What this game's actors know of `target` (this game's player, or on the host another
    /// player's actor): the first fighting it, the first searching for it (both by FormID,
    /// as the sneak word has always picked them) and those with it Detected, leaving out
    /// the player's companions (#1159), the dead, and the players themselves.
    pub fn sneak_seen(&self, target: FormId) -> SneakSeen {
        let fighting = self.awareness.actors.keys().copied().find(|&id| self.fights_for_sneak(id, target));
        let searching = self.awareness.actors.keys().copied().find(|&id| self.searches_for_sneak(id, target) && !self.detects_cloaked(id, target));
        let detected_by = if target == FormId::PLAYER_REF {
            self.player_detectors_for_sneak()
        } else {
            self.detection.detected_by(target, |d| d != FormId::PLAYER_REF && d != target && !self.is_coop_actor(d) && !self.with_player(d) && !self.is_dead(d))
        };
        SneakSeen { fighting, searching, detected_by }
    }

    /// What the world's actors know of this game's player, for its sneak word: this game's
    /// own measure ([`Game::sneak_seen`]), or on a co-op guest the host's
    /// ([`Game::coop_sneak`]); with none heard from the host, the guest's own rule
    /// ([`Game::guest_sneak_unheard`]).
    pub fn player_sneak_seen(&self) -> SneakSeen {
        if !self.coop_guest {
            return self.sneak_seen(FormId::PLAYER_REF);
        }
        let mut seen = self.coop_sneak.clone().unwrap_or_else(|| self.guest_sneak_unheard());
        // The host's actors that are dead here (killed since) see no one.
        let alive = |r: &FormId| !self.is_dead(*r);
        seen.fighting = seen.fighting.filter(alive);
        seen.searching = seen.searching.filter(alive);
        seen.detected_by.retain(alive);
        seen
    }

    /// A guest's word while the host's is not heard (not yet, the host lost, or a host
    /// without the lane): every one of the host's actors hostile to the players
    /// ([`Game::coop_hostile`]) is taken to be searching for this player, CAUTION, and to
    /// see it, so no hit on one is a sneak attack [design: the guest cannot measure; never
    /// claiming HIDDEN near a foe it cannot vouch for is the safe side].
    fn guest_sneak_unheard(&self) -> SneakSeen {
        let foes: Vec<FormId> = self.coop_hostile.iter().copied().filter(|&r| !self.is_dead(r)).collect();
        SneakSeen { fighting: None, searching: foes.first().copied(), detected_by: foes }
    }

    /// Whether `target` sees this game's player as a sneak attack reads it (a hit on a
    /// target that does not is a sneak attack, `nvf_play::combat`): it has the player in
    /// its Detected band; on a co-op guest, by the host's word ([`Game::player_sneak_seen`]),
    /// where a foe fighting the player sees it too.
    pub fn sees_player_for_sneak_attack(&self, target: FormId) -> bool {
        let own = self.detection.get(target, FormId::PLAYER_REF).is_some_and(|d| d.band == Band::Detected);
        if !self.coop_guest {
            return own;
        }
        let seen = self.player_sneak_seen();
        own || seen.fighting == Some(target) || seen.detected_by.contains(&target)
    }
}

#[cfg(test)]
#[path = "coop_sneak_tests.rs"]
mod tests;
