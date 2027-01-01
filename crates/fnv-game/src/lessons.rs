//! Lessons: lines whose whole point is a perk no level-up offers, taught to the player who
//! asks. Each player of a co-op game can have one, not only the first who asked.
//!
//! - Such a line is over once it was said, or once a quest variable its own script sets says
//!   that it was [observed: FalloutNV.esm INFO 0x0008F070 for the first kind, 0x0015CA8E for the
//!   second, read with `fnvtool dialogue lines` and `fnvtool script decompile`]. In the original the one player there is has the perk from then on.
//! - In co-op the world is shared and perks are each player's own, so the first to learn shut
//!   the other out [observed: NVForever's own co-op, two games of one session, 0x0008F070].
//! - **The rule** [design]: in a co-op game ([`Game::coop_game`]) such a line stays open to a
//!   player without its perk. Neither Say Once nor the variable its own script sets to 1 holds
//!   it back then; its other conditions (a skill, the story) do. For whoever has the perk, and
//!   in a game alone, everything is as in the original.
//! - **What counts** is narrow: the scripts give one or more unplayable perks to the player and
//!   do nothing else but show a message, tint the screen and set variables. A line that also
//!   gives an item, sets a stage or takes a payment is a reward or a sale and is left alone, as
//!   are companions' perks, which are the host's (`crate::coop_uniques`).
//! - **Experience** may come with it: mods give 0x0008F070 some, and a variable that holds it
//!   back [observed: that INFO in YUPTTW.esm and BraveNewWorld.esm, read with
//!   `fnvtool esm decode`]. Script XP goes to every player at once
//!   (`crate::coop_rewards`), so it is paid the first time the lesson is given and not again
//!   ([`Game::lesson_paid`]): a guest who joined later learns the perk without it, as it gets
//!   no other script XP from before it came [design].

use crate::cond::{Cmp, CondResult, Condition, Operand};
use crate::game::Game;
use fnv_script::ir::{Arg, Stmt, Token, VarRef, VarSlot};
use fnv_script::unit::RefSlot;
use fnv_script::vm::{ArgValue, Value};
use fnv_sim::FormId;

/// GetQuestVariable's condition function index [observed: INFO 0x0015CA8E's CTDAs,
/// `fnvtool esm decode`].
const GET_QUEST_VARIABLE: u16 = 79;

/// What a lesson line teaches, and the quest variables it sets to 1.
#[derive(Debug, Default)]
struct Lesson {
    perks: Vec<FormId>,
    taught: Vec<(FormId, u16)>,
}

impl Lesson {
    /// Whether `c` only asks that the lesson was not given yet: a variable the line's own
    /// script sets to 1, equal to 0.
    fn asks_untaught(&self, c: &Condition) -> bool {
        let num = |p: &ArgValue| match p.value() {
            Some(Value::Num(n)) => Some(n as u16),
            _ => None,
        };
        c.function == GET_QUEST_VARIABLE
            && c.cmp == Cmp::Eq
            && matches!(c.rhs, Operand::Value(v) if v == 0.0)
            && matches!((c.params.first().and_then(ArgValue::value), c.params.get(1).and_then(num)), (Some(Value::Ref(q)), Some(v)) if self.taught.contains(&(FormId(q), v)))
    }
}

impl Game<'_> {
    /// Whether `info` is a lesson the player of this co-op game has not had (module notes).
    pub(crate) fn lesson_open(&self, info: FormId) -> bool {
        self.open_lesson(info).is_some()
    }

    /// Whether `info`, whose conditions `conds` do not all pass, may still be open as a lesson
    /// ([`Game::pass_untaught`] decides).
    pub(crate) fn may_be_untaught(&self, info: FormId, conds: &[Condition]) -> bool {
        self.coop_game && conds.iter().any(|c| c.function == GET_QUEST_VARIABLE) && self.lesson_open(info)
    }

    /// The results `r` of the line's conditions `conds`: those that only ask that the lesson
    /// was not given yet pass for a player who has not had it (module notes). Results and
    /// conditions stay in step, as the debugger reads them.
    pub(crate) fn pass_untaught(&self, info: FormId, conds: &[Condition], r: &mut [CondResult]) {
        if !conds.iter().zip(&*r).any(|(c, r)| c.function == GET_QUEST_VARIABLE && !r.passed) {
            return;
        }
        let Some(lesson) = self.open_lesson(info) else { return };
        for (c, r) in conds.iter().zip(r) {
            r.passed |= lesson.asks_untaught(c);
        }
    }

    /// The lesson `info` is for a player without its perk; `None` for any other line, for a
    /// player who has learned it, and in a game alone.
    fn open_lesson(&self, info: FormId) -> Option<Lesson> {
        if !self.coop_game {
            return None;
        }
        let lesson = self.lesson(info)?;
        lesson.perks.iter().any(|p| !self.player.perks.contains_key(p)).then_some(lesson)
    }

    /// Whether the line whose script runs now is a lesson somebody of this co-op game was given
    /// before: its experience went to every player there then (module notes).
    pub(crate) fn lesson_paid(&self) -> bool {
        self.coop_line.is_some_and(|(info, _)| self.lessons_again.contains(&info))
    }

    /// `info` is being said: whether it is a lesson given before ([`Game::lesson_paid`]). Kept
    /// for each lesson: others speak before the end script of a long line runs.
    pub(crate) fn note_lesson(&mut self, info: FormId) {
        let again = self.coop_game && self.said.iter().any(|&(_, i)| i == info) && self.lesson(info).is_some();
        if again {
            self.lessons_again.insert(info);
        } else {
            self.lessons_again.remove(&info);
        }
    }

    /// The line `info` was cut off. A first lesson whose end script had not given it yet was
    /// not given: it is no longer said, so the next time pays its experience.
    pub(crate) fn forget_cut_lesson(&mut self, info: FormId) {
        if !self.lessons_again.contains(&info) && self.lesson_open(info) {
            self.said.remove_info(info);
        }
    }

    /// What `info` teaches, if it is a lesson (module notes, "What counts").
    fn lesson(&self, info: FormId) -> Option<Lesson> {
        let data = self.data;
        let dv = self.dialogue_view();
        let def = dv.info(&info)?;
        let mut lesson = Lesson::default();
        for u in [def.begin, def.end].into_iter().flatten() {
            let c = data.unit(u);
            if !c.program.blocks.is_empty() {
                return None;
            }
            let form = |r| match c.unit.slot(r) {
                Some(RefSlot::Form(f)) => Some(FormId(f)),
                _ => None,
            };
            for st in &c.program.top {
                match st {
                    Stmt::Return => {}
                    Stmt::Set { target: VarRef { on, var }, expr } => {
                        if let (Some(q), VarSlot::Local { index, .. }) = (on.and_then(form), var) {
                            if data.is_quest(q) && matches!(expr.0.as_slice(), [Token::Num { value, .. }] if *value == 1.0) {
                                lesson.taught.push((q, *index));
                            }
                        }
                    }
                    Stmt::Call { call } => {
                        let name = &data.table.get(call.opcode)?.name;
                        let is = |n: &str| name.eq_ignore_ascii_case(n);
                        if is("AddPerk") {
                            let to = call.on.and_then(form)?;
                            let Some(Arg::Ref(r)) = call.args.first() else { return None };
                            let perk = form(*r)?;
                            if to != FormId::PLAYER_REF || data.perks.get(&perk).is_none_or(|p| p.playable) {
                                return None;
                            }
                            lesson.perks.push(perk);
                        } else if !(is("ShowMessage") || is("ApplyImageSpaceModifier") || is("RewardXP")) {
                            return None;
                        }
                    }
                    _ => return None,
                }
            }
        }
        // Asked last: the walk behind it is over the whole load order, once.
        (!lesson.perks.is_empty() && !lesson.perks.iter().any(|p| self.coop_uniques().is_companion_perk(*p))).then_some(lesson)
    }
}
