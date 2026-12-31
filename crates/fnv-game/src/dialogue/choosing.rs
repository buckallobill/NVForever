//! What one choice of a line among a topic's ([`Game::select_line`]) keeps between the lines
//! it tries, so that a topic of a thousand lines does not ask who the speaker is a thousand
//! times. The line chosen, the random draws, the state conditions leave behind and what they
//! trace are those of asking every condition of every line [design].
//!
//! Only the functions [`settled`] lists are remembered or passed over. Everything else, a
//! failing call included, is called for every line, in its place, as
//! [`Game::eval_conditions`] calls it, and what is remembered is dropped after it.

use crate::cond::Condition;
use crate::data::GameData;
use crate::functions::{base_of, refs::list_members_contains};
use crate::game::Game;
use fnv_script::vm::{ArgValue, Value};
use fnv_sim::FormId;
use std::collections::HashMap;
use std::sync::Arc;

/// GetRandomPercent's condition index (opcode − 0x1000, the function catalogue).
const GET_RANDOM_PERCENT: u16 = 0x4D;
const GET_IS_ID: u16 = 0x48;
const GET_IS_VOICE_TYPE: u16 = 0x1AB;

/// The parameter of a condition whose function, run on a reference, only reads: it draws
/// no random number, changes nothing, brings no reference into being, cannot fail and has
/// nothing to trace, so its answer holds until something else runs. These are the functions
/// that say who the speaker is (GetIsID, GetIsVoiceType, GetInFaction, GetIsClass,
/// GetIsRace, IsInList, GetIsSex, GetIsCreature, GetIsCreatureType, IsChild) and GetDead.
/// `None` for every other function, and for a parameter of another kind than theirs: a call
/// that fails is traced, and a null form is answered without a call.
///
/// Before adding one, read it to the end: `world.get` materialises a reference, and an
/// actor value brings the actor's effects up to date.
fn settled(c: &Condition) -> Option<u32> {
    match (c.function, c.params.as_slice()) {
        // GetIsID, GetIsVoiceType, GetInFaction, GetIsClass, GetIsRace, IsInList.
        (GET_IS_ID | GET_IS_VOICE_TYPE | 0x47 | 0x44 | 0x45 | 0x174, [ArgValue::Value(Value::Ref(form))]) if *form != 0 => Some(*form),
        // GetIsSex, GetIsCreatureType.
        (0x46 | 0x1B6, [ArgValue::Enum(code)]) => Some(u32::from(*code)),
        // GetDead, GetIsCreature, IsChild.
        (0x2E | 0x40 | 0x16D, []) => Some(0),
        _ => None,
    }
}

/// Who a reference is, for GetIsID and GetIsVoiceType.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Who {
    base: Option<FormId>,
    pub(super) voice: Option<FormId>,
}

/// What a quest says to all of its lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum QuestGate {
    NotRunning,
    Refuses,
    Open,
}

/// Whether a list of conditions passes, and whether only [`settled`] functions were asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Answer {
    pub(super) passed: bool,
    pub(super) settled: bool,
}

/// What the lines tried so far in one choice have settled, for one speaker and listener.
#[derive(Default)]
pub(super) struct Choosing {
    listener: Option<Option<FormId>>,
    who: Vec<(FormId, Who)>,
    quests: HashMap<FormId, QuestGate>,
    /// By function, reference and parameter.
    values: HashMap<(u16, FormId, u32), f64>,
}

impl Choosing {
    /// Something ran that may have changed what is remembered.
    pub(super) fn forget(&mut self) {
        self.listener = None;
        self.who.clear();
        self.quests.clear();
        self.values.clear();
    }

    /// Whom the conditions take as the target for the listener `given`.
    pub(super) fn listener(&mut self, g: &Game, given: Option<FormId>) -> Option<FormId> {
        *self.listener.get_or_insert_with(|| given.map(|l| g.conditions_target(l)))
    }

    pub(super) fn who(&mut self, g: &Game, r: FormId) -> Who {
        if let Some((_, who)) = self.who.iter().find(|(known, _)| *known == r) {
            return *who;
        }
        let who = Who { base: base_of(g, r), voice: g.voice_type_of(r) };
        self.who.push((r, who));
        who
    }

    pub(super) fn quest(&self, quest: FormId) -> Option<QuestGate> {
        self.quests.get(&quest).copied()
    }

    /// `gate` was found with `target` as the conditions' target: it holds for the next
    /// lines if that is still their target.
    pub(super) fn keep_quest(&mut self, quest: FormId, gate: QuestGate, target: Option<FormId>) {
        if self.listener == Some(target) {
            self.quests.insert(quest, gate);
        }
    }
}

/// [`GameData::lines_tried`] of each topic asked for, with the data they were read from.
/// They depend on nothing else, so they hold while the data is the same [design].
#[derive(Default)]
pub(crate) struct TriedOrder<'a> {
    data: Option<&'a GameData>,
    topics: HashMap<FormId, Arc<[FormId]>>,
}

impl Game<'_> {
    /// [`GameData::lines_tried`], sorted once per topic.
    pub(super) fn tried(&mut self, topic: FormId) -> Arc<[FormId]> {
        let data = self.data;
        if !self.tried_order.data.is_some_and(|d| std::ptr::eq(d, data)) {
            self.tried_order = TriedOrder { data: Some(data), topics: HashMap::new() };
        }
        Arc::clone(self.tried_order.topics.entry(topic).or_insert_with(|| data.lines_tried(topic).into()))
    }

    /// Whether `conds` pass, as [`Game::eval_conditions`] and `cond::combine_results` say:
    /// a [`settled`] function is asked once per choice, and not at all once its answer
    /// cannot change the outcome (an earlier group failed, or its own already passes).
    pub(super) fn settle_conditions(&mut self, conds: &[Condition], subject: Option<FormId>, target: Option<FormId>, label: &dyn Fn() -> String, now: &mut Choosing) -> Answer {
        let outer = std::mem::replace(&mut self.condition_target, target);
        let mut unit: Option<String> = None;
        let mut settled_all = true;
        // The groups of `cond::combine_iter`.
        let (mut all, mut group, mut last_or) = (true, false, false);
        for c in conds {
            let on = self.condition_runs_on(c, subject, target);
            group |= match on.zip(settled(c)) {
                Some(_) if !all || group => false,
                Some((on, param)) => {
                    let value = self.settled_value(c, on, param, label, now);
                    c.cmp.test(value, self.condition_operand(c))
                }
                None => {
                    let value = self.condition_value(c, on, unit.get_or_insert_with(label));
                    // GetRandomPercent moves the generator on, which nothing kept reads.
                    if c.function != GET_RANDOM_PERCENT {
                        now.forget();
                    }
                    settled_all = false;
                    c.cmp.test(value, self.condition_operand(c))
                }
            };
            last_or = c.or;
            if !c.or {
                all &= group;
                group = false;
            }
        }
        if last_or {
            all &= group;
        }
        self.condition_target = outer;
        Answer { passed: all, settled: settled_all }
    }

    /// The value of a [`settled`] condition run on `on`: what [`Game::condition_value`] gives.
    fn settled_value(&mut self, c: &Condition, on: FormId, param: u32, label: &dyn Fn() -> String, now: &mut Choosing) -> f64 {
        let form = FormId(param);
        let yes = |b: bool| if b { 1.0 } else { 0.0 };
        match c.function {
            // As `functions::refs::get_is_id` and `functions::actor::get_is_voice_type`.
            GET_IS_ID => yes(on == form || now.who(self, on).base == Some(form)),
            GET_IS_VOICE_TYPE => yes(now.who(self, on).voice.is_some_and(|v| v == form || list_members_contains(self, form, v))),
            _ => {
                let key = (c.function, on, param);
                if let Some(&value) = now.values.get(&key) {
                    return value;
                }
                let value = self.condition_value(c, Some(on), &label());
                now.values.insert(key, value);
                value
            }
        }
    }
}

#[cfg(test)]
mod tests;
