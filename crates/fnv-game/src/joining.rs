//! When the comrades of an actor that begins to fight a sneaking target join it (#9443).
//!
//! The original [observed: 2026-12-24, three Powder Gangers in the open, the player sneaking,
//! one run each]: the others joined 1 to 2 s after the first one's fight began, once they
//! detected the player as well. With the first shot dead before that (after 0.4 s and
//! 1.4 s) they did not take the fight up, though they detected the player at that moment:
//! the sneak word read `[DETECTED]`, then `[HIDDEN]` once they lost the player, and they
//! attacked about 20 s and 60 s later in two runs, not within 40 s in the third. With it shot after they had joined (after
//! 1.8 s and 5.8 s) they fought on to the end of the run, 40 s or more, under `[DANGER]`.
//!
//! The rule [design, the simplest that fits those runs]: a hostile in Normal that perceives a
//! sneaking player, or has a clear line to it when a comrade calls, while a comrade's
//! fight with that player is younger than [`JOIN_DELAY`], waits ([`Waiting`]) and neither
//! searches nor fights.
//! - The comrade still fights at the end of the delay: the wait is over. The one waiting
//!   takes up what it detects, and the call if there was one.
//! - The comrade died, went down or calmed before that: nobody called it. It lets the target
//!   be until it has lost it (Hidden, no longer measured), or for [`Timers::alarm`] seconds
//!   [design: a bound, so nobody watches a target for good].
//! - It hears a shot of the target's, is hurt by it, or the target stands up: over at once.
//!
//! Not tried in the original, and left as they were: a target that does not sneak,
//! comrades without a clear line to it (they are called in the round the fight begins),
//! groups indoors (the same rule holds there) [hypothesis]. Observer check
//! 9443-comrades-without-a-view. Docs: docs/spec-notes/combat-groups.md §5.
//!
//! [`Timers::alarm`]: crate::awareness::Timers::alarm

use crate::awareness::{Cause, State};
use crate::detection::{Band, Detection};
use crate::game::Game;
use fnv_sim::FormId;

/// Seconds of `Game::time` a comrade's fight with a sneaking target goes on before the
/// others join [design: between the latest kill that left them out, 1.4 s, and the
/// earliest that did not, 1.8 s (observed, one run each; the module notes)]. No game
/// setting is known for it.
pub const JOIN_DELAY: f64 = 1.5;

/// An actor waiting to join a comrade's fight with a sneaking target (module notes).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Waiting {
    /// The comrade whose fight it is, and `Game::time` that fight began.
    pub by: FormId,
    pub since: f64,
    /// The comrade called it ([`Game::raise_alarms`]): whom about, and where that one was.
    pub called: Option<(FormId, [f32; 3])>,
}

impl Game<'_> {
    /// The comrade of `actor` that has fought `target` longest, and since when.
    fn first_to_fight(&self, actor: FormId, target: FormId) -> Option<(FormId, f64)> {
        let mut first: Option<(FormId, f64)> = None;
        for (&id, a) in &self.awareness.actors {
            // One that detected it in this round is about to fight it.
            let about_to = matches!(a.state, State::Normal | State::Alert);
            if id == actor || a.state == State::Lost || !a.targets.get(&target).is_some_and(|t| !about_to || t.band == Band::Detected) || !self.fights_on(id) || !self.comrades(actor, id) {
                continue;
            }
            let began = if about_to { self.time } else { a.combat_began.unwrap_or(a.since) };
            if first.is_none_or(|(_, t)| began < t) {
                first = Some((id, began));
            }
        }
        first
    }

    /// Whether the rule covers `target`: a player, the only sneaking target the trials had
    /// (a fighter crouched to fire sneaks too) [design].
    fn a_player(&self, target: FormId) -> bool {
        target == FormId::PLAYER_REF || self.is_coop_player(target)
    }

    /// Whether `who` can still fight: alive, up and here.
    fn fights_on(&self, who: FormId) -> bool {
        !self.is_dead(who) && !self.is_out_cold(who) && self.present(who)
    }

    /// `actor`, measuring `target`, waits for a comrade's fight with it instead of taking the
    /// measurement up (module notes). Called by [`Game::observe_threat`].
    pub(crate) fn waits_to_join(&mut self, actor: FormId, target: FormId, det: &Detection) -> bool {
        let key = (actor, target);
        if !det.target_sneaking || !self.a_player(target) || self.awareness.state(actor) != State::Normal || self.knows_of(actor, target) {
            // Standing up ends the wait, a comrade's call included: it is in the fight.
            if let Some(w) = self.awareness.waiting.remove(&key) {
                self.answer_call(actor, w);
            }
            return false;
        }
        let kept = self.awareness.waiting.get(&key).copied();
        if kept.is_some_and(|w| self.still_fighting(w.by)) {
            return true;
        }
        if det.band == Band::Hidden {
            // It lost the target after its comrade's death: it starts afresh.
            self.awareness.waiting.remove(&key);
            return false;
        }
        match self.first_to_fight(actor, target) {
            Some((by, since)) if self.time - since < JOIN_DELAY => {
                self.awareness.waiting.insert(key, Waiting { by, since, called: None });
                true
            }
            Some(_) => {
                self.awareness.waiting.remove(&key);
                false
            }
            None => kept.is_some(),
        }
    }

    fn still_fighting(&self, who: FormId) -> bool {
        self.fights_on(who) && self.awareness.state(who).in_combat()
    }

    /// `sender` calls `receiver` about `about`, fighting `foe` at `at`: whether `receiver`
    /// waits instead of being alarmed now (module notes).
    pub(crate) fn call_waits(&mut self, receiver: FormId, sender: FormId, foe: FormId, about: FormId, at: [f32; 3]) -> bool {
        let has_view = self.detection.pairs.get(&(receiver, foe)).is_some_and(|(d, _)| d.target_sneaking && (d.clear || d.band != Band::Hidden));
        if !has_view || !self.a_player(foe) || self.awareness.state(receiver) != State::Normal || self.knows_of(receiver, foe) {
            return false;
        }
        let since = self.awareness.get(sender).map_or(self.time, |a| a.combat_began.unwrap_or(a.since));
        if self.time - since >= JOIN_DELAY {
            return false;
        }
        let w = self.awareness.waiting.entry((receiver, foe)).or_insert(Waiting { by: sender, since, called: None });
        // The sender's fight, after its notice, starts the delay anew.
        (w.by, w.since, w.called) = (sender, since, Some((about, at)));
        true
    }

    /// The waits that are over ([`Game::raise_alarms`], once a round): the comrade fought on
    /// for [`JOIN_DELAY`], or the bound after its death ran out.
    pub(crate) fn end_waits(&mut self) {
        let (now, bound) = (self.time, self.awareness_timers().alarm);
        for (key, w) in std::mem::take(&mut self.awareness.waiting) {
            let (actor, target) = key;
            if !self.fights_on(actor) || self.is_dead(target) {
                continue;
            }
            // The sums of round times, within a rounding error.
            let age = now - w.since + 1e-9;
            if self.still_fighting(w.by) {
                if age >= JOIN_DELAY {
                    self.answer_call(actor, w);
                } else {
                    self.awareness.waiting.insert(key, w);
                }
            } else if age < bound && self.detection.pairs.contains_key(&key) {
                self.awareness.waiting.insert(key, Waiting { called: None, ..w });
            }
        }
    }

    /// The call `actor` waited with reaches it, if its comrade still fights.
    fn answer_call(&mut self, actor: FormId, w: Waiting) {
        let Some((about, at)) = w.called.filter(|(about, _)| self.still_fighting(w.by) && !self.is_dead(*about)) else { return };
        // Where the comrade knows the foe to be by now.
        let at = self.awareness.get(w.by).and_then(|a| a.targets.get(&about)).map_or(at, |t| t.at);
        let (now, t) = (self.time, self.awareness_timers());
        self.awareness.actors.entry(actor).or_default().alarm(about, at, 0.0, Cause::Ally, now, &t);
    }
}
