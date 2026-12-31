//! The talk between two actors that a Dialogue package carries, and the package's end
//! (docs/spec-notes/dialogue.md §5.1, issues #9508 and #9161).
//!
//! The package lasts for its whole talk [hypothesis, from the data: TTW's
//! MQ06ElderTalktoLi (0x0605FD14) has the condition `MQ06.LiConv == 0`, each line of its
//! talk raises `LiConv`, and its end script starts Doctor Li's force greet of the player;
//! ended on its condition, it cut its own talk after two of its lines; observer check
//! 9508-package-talk-outlasts-its-condition]. So while the talk goes on:
//! - neither side's periodic choice, nor a duration running out, changes its package
//!   ([`Game::in_package_talk`]);
//! - the package's goal is met, and its end script runs, once the talk is over.
//!
//! What a script asks for outright is obeyed at once, as before: EvaluatePackage drops
//! even a Must Complete package [documented: GECK wiki, EvaluatePackage].
//!
//! The end script of the talk's last line may ask for it too. The talk is over then, so the
//! package is done first and its end script runs, as after a talk with the player
//! ([`Game::let_go_talked_package`]) [hypothesis; before, the package was dropped with its
//! end script never run; observer check 9508-package-talk-outlasts-its-condition].
//!
//! A line's end script may instead have the talk again (ResetAI, which forgets the met goal):
//! the talk that ends with that line then says nothing of the package begun afresh
//! ([`Game::finish_package_talks`]), which talks once more. Honest Hearts' arrival is told
//! that way, one Say Once line for each time the package is taken up [observed:
//! HonestHearts.esm, the end scripts of INFO 0x0101118A and 0x01011187, `fnvtool script
//! decompile`] (#9673).
//!
//! Nobody is held for longer than the lines are said: whether the talk goes on is read
//! from the lines themselves ([`Game::speech`]), so whatever ends or cuts them (a side
//! dead or disabled, the player's talk with either) ends the hold too. A side that fights
//! or that a script moved is not held at all.

use crate::data::InfoDef;
use crate::game::{Game, Speech};
use fnv_sim::FormId;

/// A talk an actor's Dialogue package carries ([`Game::begin_package_talk`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PackageTalk {
    pub(crate) package: FormId,
    /// The other side: an actor, or a talking activator.
    pub(crate) target: FormId,
    /// The topic of a Say To package's one line, which opens the talk.
    pub(crate) say_to: Option<FormId>,
}

/// Whether the talk between two actors that `s`'s line belongs to is over with it: a Goodbye
/// line that leads nowhere ([`Game::next_conversation_line`]). What other lines lead to is
/// known only once their end script has run.
pub(crate) fn ends_the_talk(s: &Speech, line: &InfoDef) -> bool {
    (s.conversation.is_some() || s.leads_on) && line.goodbye && line.choices.is_empty() && line.follow_ups.is_empty()
}

impl Game<'_> {
    /// `actor`'s Dialogue package `package` talks with `target`, another actor or a
    /// talking activator: its conversation or its Say To line (of the topic `say_to`) has
    /// begun, or was going on already (after a load).
    pub fn begin_package_talk(&mut self, actor: FormId, package: FormId, target: FormId, say_to: Option<FormId>) {
        // The first line's own script may have given it another package.
        if self.extra.get(&actor).and_then(|e| e.current_package) == Some(package) {
            self.package_talks.insert(actor, PackageTalk { package, target, say_to });
        }
    }

    /// Whether a line of a conversation between `a` and `b` is being said.
    pub fn talk_together(&self, a: FormId, b: FormId) -> bool {
        self.speech.iter().any(|s| s.conversation.is_some() && s.target.is_some_and(|t| (s.place(), t) == (a, b) || (s.place(), t) == (b, a)))
    }

    fn talk_goes_on(&self, actor: FormId, t: &PackageTalk) -> bool {
        self.talk_together(actor, t.target)
            || t.say_to.is_some_and(|topic| self.speech.iter().any(|s| s.say_to && s.conversation.is_none() && s.speaker == actor && s.topic == topic))
    }

    /// Whether the talk of `actor`'s own current package goes on.
    pub fn package_talks_on(&self, actor: FormId) -> bool {
        self.package_talks.get(&actor).is_some_and(|t| self.extra.get(&actor).and_then(|e| e.current_package) == Some(t.package) && self.talk_goes_on(actor, t))
    }

    /// Whether `actor` is on either side of a talk a Dialogue package carries, which keeps
    /// it in its package until the talk is over (module notes). Not while it fights.
    pub fn in_package_talk(&self, actor: FormId) -> bool {
        !self.package_talks.is_empty()
            && !self.awareness.state(actor).in_combat()
            && self.package_talks.iter().any(|(a, t)| (*a == actor || t.target == actor) && self.package_talks_on(*a))
    }

    /// The packages whose talk is over have met their goal: their end scripts run now,
    /// before anyone chooses a package again. The layer that carries packages out
    /// (`fnv_ai`) would tell the same at its next update of the actor, but a choice in
    /// between would leave a package whose condition the talk failed without its end, and
    /// an actor out of the loaded area is not told of at all. One that is dead, gone or
    /// whose AI is off, or that has another package by now, is left as it is; one a co-op
    /// conversation holds waits for that to close ([`Game::in_player_conversation`]). One
    /// that is to be taken up afresh (ResetAI in the last line's end script,
    /// `RefExtra::ai_reset`) keeps the goal that forgot: met again here, before the AI had
    /// begun it, it never talked again, or did, by which of the two came first (#9673).
    pub(crate) fn finish_package_talks(&mut self) {
        if self.package_talks.is_empty() {
            return;
        }
        let over: Vec<FormId> = self.package_talks.keys().copied().filter(|a| !self.package_talks_on(*a) && !self.in_player_conversation(*a)).collect();
        for a in over {
            let Some(t) = self.package_talks.remove(&a) else { continue };
            let own = self.extra.get(&a).is_some_and(|e| e.current_package == Some(t.package) && !e.ai_reset);
            if own && self.present(a) && !self.is_dead(a) && !self.ai_off(a) {
                self.package_goal_met(a);
                self.no_hold_after_talk(a);
            }
        }
    }

    /// [`Game::finish_package_talks`] when the end script of a talk's last line is what runs
    /// (EvaluatePackage, ResetAI).
    pub(crate) fn finish_talks_of_last_line(&mut self) {
        if self.last_line_ending {
            self.finish_package_talks();
        }
    }

    /// The Dialogue package `actor` has done its talking to another actor with is over: a
    /// script package (AddScriptPackage) goes at once and the actor chooses again, with
    /// neither the hold of [`crate::ai::FINISHED_SCRIPT_PACKAGE_HOLD`] nor Continue If PC
    /// Near keeping it, unless its schedule duration still runs ([`Game::select_package`])
    /// [hypothesis, from the data: TTW's Protector Casdin refuses the player while
    /// Defender Morgan's current package is FFOutcastMorganYellForCasdin (0x0A0777B5), one
    /// Say To line to him (#9161); documented: GECK wiki AddScriptPackage, it takes
    /// precedence "until it is done". The hold was observed on a Use Item At and a
    /// stay-in-place package, not on a Dialogue one; observer check
    /// 9161-script-talk-package-end]. A list package waits for the periodic choice.
    pub fn let_go_script_talk(&mut self, actor: FormId) {
        if self.runs_packages() && self.no_hold_after_talk(actor) {
            self.evaluate_package(actor);
        }
    }

    /// A script asks `actor` for a new choice (EvaluatePackage) at the moment the script
    /// Dialogue package it had for a talk with the player is done, as that package's end
    /// script does: the package goes with that choice, without the hold of
    /// [`crate::ai::FINISHED_SCRIPT_PACKAGE_HOLD`] [observed: #8343, captures
    /// `p56h_orris_near_8343` and `p56h_orris_far_8343`: PACK 0x00118AAD, whose end script
    /// calls it, gave way to the next package 0.06 to 0.08 s after the dialogue menu closed,
    /// 5 of 5 runs]. A Dialogue package nobody asks for a new choice after, and one asked for
    /// it later on, keep the hold: neither was measured.
    pub(crate) fn no_hold_for_asked_choice(&mut self, actor: FormId) {
        let Some(e) = self.extra.get(&actor).filter(|e| e.package_goal_met_at == Some(self.time)) else { return };
        let target = e.current_package.and_then(|p| self.package_def(&p)).and_then(|d| d.target).map(|t| t.kind);
        if target == Some(crate::package::TargetKind::Reference(Some(FormId::PLAYER_REF))) {
            self.no_hold_after_talk(actor);
        }
    }

    /// `actor`'s current package, if it is a finished Dialogue package a script gave it,
    /// goes at its next choice. Returns whether it is one.
    fn no_hold_after_talk(&mut self, actor: FormId) -> bool {
        let Some(e) = self.extra.get(&actor).filter(|e| e.package_goal_met && e.script_package == e.current_package) else { return false };
        let dialogue = e.script_package.and_then(|p| self.package_def(&p)).is_some_and(|d| d.ty == crate::package::PackageType::Dialogue);
        if let Some(e) = self.extra.get_mut(&actor).filter(|_| dialogue) {
            e.package_goal_met_at = None;
        }
        dialogue
    }
}
