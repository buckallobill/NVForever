//! Co-op "Listen to Conversation": the listeners' skills count in the speaker's checks
//! [design: while someone listens to a conversation, any skill of theirs higher than the
//! speaker's counts towards its skill checks].
//!
//! - The engine (nvf-play `coop_listen`) gives the speaker's game, each frame, the
//!   highest value of each skill and S.P.E.C.I.A.L. attribute among the players listening
//!   in ([`Game::coop_listen_boost`], built by [`combine`]); empty with nobody listening
//!   and outside a session, so solo is unchanged.
//! - While the boost is set (only during this player's conversation), an actor-value condition of a dialogue line
//!   (GetActorValue, GetBaseActorValue, GetPermanentActorValue) run on the player reads
//!   the higher of the player's value and the boost ([`boosted`]): the line's own
//!   conditions (`Game::line_verdict`, which decide pass or fail for the New Vegas KNAM
//!   pairs, `>= N` and `< N`), and the numbers of the choice's tag
//!   (`Game::challenge_levels`). A Fallout 3 style speech challenge's chance uses the
//!   boosted Speech and Charisma (`Game::speech_challenge_chance`).
//! - Nothing else reads the boost [design: the simplest rule]: the player's own values,
//!   result scripts, perks and quest conditions outside the conversation's lines stay the
//!   player's, so XP, rewards and quest results go to the speaker as they would alone.

use crate::cond::Condition;
use crate::game::Game;
use fnv_sim::FormId;
use std::collections::BTreeMap;

/// GetActorValue, GetBaseActorValue, GetPermanentActorValue (as `crate::dialogue`'s).
const ACTOR_VALUE_OPCODES: [u16; 3] = [0x100E, 0x1115, 0x11EF];

/// Whether an actor value is one the listeners lend: a skill or a S.P.E.C.I.A.L.
/// attribute [design: both, so a listener helps with either kind of check].
pub fn lent(code: u16) -> bool {
    crate::actor_values::SKILLS.contains(&code) || crate::actor_values::SPECIALS.contains(&code)
}

/// The most a lent value may stand at [design: skills stop at 100, with room for what raises
/// them].
pub const LENT_MAX: f32 = 255.0;

/// Whether another player's game may lend `v` for actor value `code`: a skill or attribute
/// ([`lent`]), a number from 0 to [`LENT_MAX`].
pub fn lendable(code: u16, v: f32) -> bool {
    lent(code) && (0.0..=LENT_MAX).contains(&v)
}

/// The boost from every listener's values: for each lent actor value, the highest any
/// listener has. A listener that left is simply not among `listeners`.
pub fn combine<'a>(listeners: impl IntoIterator<Item = &'a BTreeMap<u16, f64>>) -> BTreeMap<u16, f64> {
    let mut out: BTreeMap<u16, f64> = BTreeMap::new();
    for values in listeners {
        for (&code, &v) in values.iter().filter(|(c, v)| lent(**c) && v.is_finite()) {
            out.entry(code).and_modify(|m| *m = m.max(v)).or_insert(v);
        }
    }
    out
}

/// The speaker's `own` value of `code` with the boost: the higher of the two.
pub fn boosted(own: f64, code: u16, boost: &BTreeMap<u16, f64>) -> f64 {
    match boost.get(&code) {
        Some(&b) if lent(code) => own.max(b),
        _ => own,
    }
}

impl Game<'_> {
    /// Whether the boost applies now: someone listens in. The engine sets the boost only
    /// while this player is in a conversation (the choices of its first line are built
    /// as it starts, so this does not ask [`Game::dialogue`]).
    pub(crate) fn listen_boost_live(&self) -> bool {
        !self.coop_listen_boost.is_empty()
    }

    /// The value of condition `c` run `on` a reference, `raw` as read, with the
    /// listeners' boost where it applies (module notes): only inside a dialogue line's
    /// conditions ([`Game::listen_boost_on`]), only on the player, only the actor-value
    /// functions.
    pub(crate) fn listen_boosted(&self, c: &Condition, on: Option<FormId>, raw: f64) -> f64 {
        if !self.listen_boost_on || on != Some(FormId::PLAYER_REF) || !ACTOR_VALUE_OPCODES.contains(&c.opcode()) || !self.listen_boost_live() {
            return raw;
        }
        let Some(fnv_script::vm::ArgValue::Enum(code)) = c.params.first() else { return raw };
        boosted(raw, *code, &self.coop_listen_boost)
    }

    /// Runs `f` with dialogue-line boosting on (when it is live), restoring the flag after.
    pub(crate) fn with_listen_boost<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let live = self.listen_boost_live();
        let outer = std::mem::replace(&mut self.listen_boost_on, live);
        let out = f(self);
        self.listen_boost_on = outer;
        out
    }

    /// Builds the choices on offer again, after the boost changed (a listener came or
    /// left): a check passes or fails, and its tag's numbers change, as the list stands.
    /// True when the list changed (a guest in Party mode: when the host was asked for it).
    /// Nothing while a line is said or ends.
    pub fn refresh_listen_choices(&mut self) -> bool {
        // A guest's conversation in Party mode is the host's to build
        // (`crate::coop_party`): it is asked again, and is told the boost beside this
        // player's own values (`Game::party_my_listeners`).
        if self.party.guest.is_some() {
            return self.party_ask_refresh();
        }
        let Some((actor, topic, info)) = self.listen_offered else { return false };
        if !self.dialogue.as_ref().is_some_and(|c| c.actor == actor && c.line.is_none() && !c.ending && !c.choices.is_empty()) {
            return false;
        }
        let dv = self.dialogue_view();
        let Some(def) = dv.info(&info) else { return false };
        let choices = self.build_choices(actor, topic, def);
        // A Party refresh still adds the guest's services and returns the result via party_then.
        if choices.is_empty() && self.party.acting.is_none() {
            return self.end_dialogue_as(crate::dialogue::ended::NO_CHOICES);
        }
        match self.dialogue.as_mut() {
            Some(c) if c.choices != choices => {
                c.choices = choices;
                true
            }
            _ => false,
        }
    }

    /// The player's value of `code` for a conversation's own reckoning (the speech
    /// challenge's chance): boosted while someone listens in.
    pub(crate) fn player_value_in_talk(&self, code: u16, own: f64) -> f64 {
        if self.listen_boost_live() {
            boosted(own, code, &self.coop_listen_boost)
        } else {
            own
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actor_values::{BARTER, HEALTH, INTELLIGENCE, SCIENCE, SPEECH};

    fn values(v: &[(u16, f64)]) -> BTreeMap<u16, f64> {
        v.iter().copied().collect()
    }

    #[test]
    fn each_skill_takes_the_highest_listener() {
        let b = values(&[(SPEECH, 35.0), (SCIENCE, 80.0), (INTELLIGENCE, 4.0)]);
        let c = values(&[(SPEECH, 62.0), (SCIENCE, 20.0), (BARTER, 15.0)]);
        let boost = combine([&b, &c]);
        assert_eq!(boost.get(&SPEECH), Some(&62.0));
        assert_eq!(boost.get(&SCIENCE), Some(&80.0));
        assert_eq!(boost.get(&BARTER), Some(&15.0));
        assert_eq!(boost.get(&INTELLIGENCE), Some(&4.0));
        // The speaker keeps a value higher than every listener's.
        assert_eq!(boosted(40.0, SPEECH, &boost), 62.0);
        assert_eq!(boosted(90.0, SCIENCE, &boost), 90.0);
        assert_eq!(boosted(7.0, INTELLIGENCE, &boost), 7.0);
    }

    #[test]
    fn a_listener_that_leaves_takes_its_values_away() {
        let b = values(&[(SPEECH, 35.0)]);
        let c = values(&[(SPEECH, 62.0)]);
        assert_eq!(boosted(40.0, SPEECH, &combine([&b, &c])), 62.0);
        // C leaves: only B's 35, under the speaker's own 40.
        assert_eq!(boosted(40.0, SPEECH, &combine([&b])), 40.0);
        // Everyone leaves: no boost at all.
        let none = combine(std::iter::empty::<&BTreeMap<u16, f64>>());
        assert!(none.is_empty());
        assert_eq!(boosted(40.0, SPEECH, &none), 40.0);
    }

    #[test]
    fn only_skills_and_attributes_are_lent() {
        // Health and anything not a skill or attribute is never taken.
        let b = values(&[(HEALTH, 500.0), (SPEECH, f64::NAN)]);
        let boost = combine([&b]);
        assert!(boost.is_empty());
        assert_eq!(boosted(100.0, HEALTH, &values(&[(HEALTH, 500.0)])), 100.0);
        assert!(lendable(SPEECH, 0.0) && lendable(SPEECH, LENT_MAX) && lendable(INTELLIGENCE, 9.0));
        for (code, v) in [(HEALTH, 50.0), (SPEECH, -1.0), (SPEECH, LENT_MAX + 1.0), (SPEECH, f32::NAN), (SPEECH, f32::INFINITY)] {
            assert!(!lendable(code, v), "{code} at {v}");
        }
    }
}
