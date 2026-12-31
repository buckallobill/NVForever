//! Co-op: what an item's pickup does to the host's story, whichever player took it (#6105)
//! [design].
//!
//! An item's script can move a story when a player gets it (an `OnAdd` block that adds a
//! note, counts a quest variable, sets a stage or an objective: the Hidden Valley patrol
//! holotapes [observed: FalloutNV.esm, SCPT 0x0015D9D3 to 0x0015D9D5, `fnvtool script
//! decompile`]). What the original's items do, and how it was read, is in
//! docs/spec-notes/story-item-pickups.md. With per-player loot a guest's take runs that
//! block in the guest's game only, and the host's story pages then overwrite what it wrote
//! (`crate::coop::HostStory`), so the host's quest never counted it. The host therefore runs
//! the block's story half itself when a guest takes such an item ([`Game::guest_took`]).
//!
//! **Which items** ([`Game::story_item`]) is read from the script: an `OnAdd` block that
//! writes a quest's variable or calls one of [`STORY_CALLS`]. An `OnAdd` block with an
//! extender statement (`let`, `eval`, a loop) or bytes the decoder cannot read is left out:
//! what such a statement does cannot be told here, and it stays the taker's own as before.
//!
//! **The two halves.** One block often does both: it moves the story and it acts on the
//! player who got the item. Each statement of the block belongs to one half ([`StoryRun`]):
//! - *the world's*: [`STORY_CALLS`], a write to a global or to another script's variable,
//!   `ShowMap` (the host's map is the session's, docs/design/coop-shared-progress.md §2),
//!   and a call on a named thing that is not the player (`SomeREF.Enable`). The last goes
//!   with the story because such scripts note in the quest that the thing was done: Sunset
//!   Sarsaparilla's star cap brings people in and marks the quest, and with the mark alone
//!   they would never come [observed: FalloutNV.esm, SCPT 0x00169E13, story-item-pickups.md §2];
//! - *the taker's*: every other call (on the player, or on nothing: `RemoveMe`,
//!   `ShowMessage`, `AddAchievement`, `player.AddItem`), and a call on a named thing with the
//!   player among its arguments (`SomeREF.StartCombat player`, `MoveTo`, `StartConversation`):
//!   it is about the player who got the item, and here it would find the host's player,
//!   wherever that one is. `KillActor` stays the world's: the player it names is only the
//!   killer. Three bounty heads kill their owner so and move the quest in the same block
//!   [observed: FalloutNV.esm, SCPT 0x000F81C1, 0x000F81C3 and 0x000F81C4, story-item-pickups.md §2].
//!
//! `PlaceAtMe` is told apart in an expression too (`set rNew to SomeREF.PlaceAtMe ...`): it
//! makes something each time it is asked. The add-ons' snow globes put their statue up so
//! [observed: SCPT xx00FE81 of DeadMoney.esm, xx00EDF4 of HonestHearts.esm, xx00CDC7 of
//! OldWorldBlues.esm and xx004686 of LonesomeRoad.esm, story-item-pickups.md §2].
//!
//! Conditions and the script's own variables run in both. A guest's take runs the world's
//! half here; the taker's half ran in the guest's own game. When the host's own player later
//! takes its copy, that run is the taker's half alone. A stage it sets runs its result script
//! whole, as any stage the host sets does.
//!
//! **The script's own variables** are kept for each half, so a script that guards itself with
//! one (`doonce`) moves the story once, whoever takes the first and the second of two placed
//! items, as one player taking both would [design]. A player's items of one kind share their
//! variables ([`crate::game::InstKey::Item`]). The world's half begins with those of the host player's item
//! and keeps its own where they differ ([`Game::coop_story_locals`]). While they do, the
//! host's take of a unit not counted runs the two halves one after the other, each with its
//! own variables: the host's player gets its part, the story moves only if the world's
//! guard is open. While they do not, and in a game no guest took such an item in, the host's
//! take of a unit not counted runs the script whole.
//!
//! A script that takes its own item away (`RemoveMe`, `DropMe`) stops there, and its
//! variables end with the last unit, so the next one starts afresh: the weapon schematics set
//! a guard, remove themselves and improve the note with each further copy [observed:
//! FalloutNV.esm, SCPT 0x000BAFF3 to 0x000BAFF9 and 0x000EFB3D, story-item-pickups.md §3]. The world's half leaves
//! the call out (the unit is the taker's) but does the same to the script
//! ([`Game::story_item_leaves`]). The last unit is here: the host's player has none of the
//! item, and the guest's take, if it was one, was of a single unit [design].
//!
//! **Once.** [`Game::coop_story_counted`] keeps, by where the item lay (the loose reference,
//! or the container or body) and the item, how many units of the host's own copy have been
//! counted for guests. A take counts only while the host's copy still holds an uncounted
//! unit, so a second player's copy of the same item, a guest that comes back and takes its
//! copy again, and an item the host took first count nothing. It is saved with the quests
//! it moved ([`crate::game::GameSnapshot::coop_story_counted`]). Several units of one stack taken at
//! once run the script once, as the host's own take of a stack does.
//!
//! What a guest puts into the host's world (a dropped item, a put into a shared container) is
//! marked as counted only for as many units as guests hold counted ones
//! ([`Game::coop_story_credit`]: a counted take adds to it, a put takes from it). The host
//! taking those up runs the taker's half alone; an item the guest bought, was given or brought
//! along is new to the story and runs whole ([`Game::guest_put`]).
//!
//! **Not covered.** A condition that asks about the player (`player.GetItemCount`,
//! `player.GetInCell`) asks the host's player. An item the host's player put back into a
//! container, or that came back with the container's reset, is told from the first only by
//! the count; a container whose reset takes such items away reads as if the host had taken
//! them, so the host's next pickup of one runs the taker's half alone. A block that waits
//! (JIP's ScriptWait, mods only) does not go on for the world's half after the wait. A script
//! that uses one function both as a statement and inside an expression gets no answer in the
//! half that leaves the function out. The credit is by item, not by player or unit: a guest
//! that leaves with a counted item leaves its credit behind. The host's take of a counted unit
//! runs after the story moved, so a condition of the taker's half that asks the story (a quest
//! variable, a note) sees it moved: a schematic then shows its message for an improvement.
//! Where both halves run, the taker's comes first, whatever their order in the script. A gain of
//! the same item by the host's player during the world's half (a stage's script gives it)
//! writes its variables into that half's. `KillActor` with the player as killer counts as the
//! host player's kill.

use crate::functions;
use crate::game::{event, Game, InstKey};
use fnv_script::ir::Stmt;
use fnv_script::unit::RefSlot;
use fnv_script::vm::{ArgValue, Value};
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The functions that move the story (`crate::functions`): AddNote, RemoveNote, SetStage,
/// SetObjectiveCompleted, SetObjectiveDisplayed, CompleteAllObjectives, CompleteQuest,
/// StartQuest, StopQuest and ResetQuest. RemoveNote is AddNote's pair: a script swaps one
/// note for another.
const STORY_CALLS: [u16; 10] = [0x117C, 0x117D, 0x1039, 0x11A2, 0x11A3, 0x11AD, 0x1071, 0x1036, 0x1037, 0x11DB];
/// ShowMap: of the world's half, but no story of its own (module notes).
const SHOW_MAP: u16 = 0x1055;
/// KillActor: its player argument is the killer (module notes).
const KILL_ACTOR: u16 = 0x108B;
/// PlaceAtMe: of a half in an expression too (module notes).
const PLACE_AT_ME: u16 = 0x1025;
/// RemoveMe and DropMe: the script's own item leaves its holder; always the taker's.
const ITEM_LEAVES: [u16; 2] = [0x10A5, 0x10A6];

/// Whether two sets of a script's variables read the same (one never written is 0).
fn same_vars(a: &BTreeMap<u16, Value>, b: &BTreeMap<u16, Value>) -> bool {
    let of = |m: &BTreeMap<u16, Value>, k: &u16| m.get(k).copied().unwrap_or_default();
    a.keys().chain(b.keys()).all(|k| of(a, k) == of(b, k))
}

/// One half of an item's `OnAdd` block being run (module notes).
#[derive(Debug, Clone)]
pub(crate) struct StoryRun {
    /// The item script's key (`Compiled::shared_key`).
    pub unit: Arc<str>,
    /// The nesting depth the block runs at: a script it starts (a stage's) runs whole.
    pub depth: u32,
    /// The world's half (else the taker's).
    pub world: bool,
    /// The functions the block calls as statements; one it only asks in an expression is
    /// a question and answers in both halves.
    pub calls: BTreeSet<u16>,
    /// The item whose script it is.
    pub item: FormId,
    /// The world's half: the units a guest just took (0: the host's player took them).
    pub units: i32,
    /// The world's half: the script took its item away ([`Game::story_item_leaves`]).
    pub left: bool,
}

/// What the host knows at the instant of a guest's take [design].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pickup {
    /// Units taken so far from this guest's own copy of the stack.
    Private(i32),
    /// Units left in the shared copy immediately after the grant.
    Shared(i32),
    /// Further grants of a stack whose block already ran.
    SharedTail(i32),
}

impl Game<'_> {
    /// `item`'s script and the functions its `OnAdd` blocks call, when they move the story
    /// (module notes).
    fn story_script(&self, item: FormId) -> Option<(FormId, BTreeSet<u16>)> {
        let script = self.data.script_of_base(item)?;
        let unit = self.data.enabled_script(script)?;
        let (mut story, mut unclear, mut calls) = (false, false, BTreeSet::new());
        unit.program.walk_event(event::ON_ADD, &mut |s| match s {
            Stmt::Set { target, .. } => {
                if let Some(RefSlot::Form(f)) = target.on.and_then(|r| unit.unit.slot(r)) {
                    story |= self.data.quests.contains_key(&FormId(f));
                }
            }
            Stmt::Call { call } => {
                story |= STORY_CALLS.contains(&call.opcode);
                calls.insert(call.opcode);
            }
            Stmt::Let { .. } | Stmt::Eval { .. } | Stmt::While { .. } | Stmt::ForEach { .. } | Stmt::GoToExpr { .. } | Stmt::Raw { .. } => unclear = true,
            _ => {}
        });
        (story && !unclear).then_some((script, calls))
    }

    /// Whether getting `item` moves the story (module notes).
    pub fn story_item(&self, item: FormId) -> bool {
        self.story_script(item).is_some()
    }

    /// How many of `item` the host's copy holds at `source`: the item lying there itself, or
    /// what the container or body holds. `None`: a holder that is gone.
    fn story_held(&mut self, source: FormId, item: FormId) -> Option<i32> {
        if functions::base_of(self, source) == Some(item) {
            // A placed item nobody touched has no state yet.
            let _ = self.world.get(source);
            return Some(self.world.peek(source).filter(|s| !s.deleted()).map_or(0, |s| s.count.max(1)));
        }
        if self.world.peek(source).is_some_and(|s| s.deleted()) {
            return None;
        }
        self.world.item_count(source, item).ok()
    }

    fn set_story_counted(&mut self, source: FormId, item: FormId, n: i32) {
        if n > 0 {
            self.coop_story_counted.insert((source, item), n);
        } else {
            self.coop_story_counted.remove(&(source, item));
        }
    }

    /// The host: a guest took `count` of `item` from `source`, checked by the network side.
    /// `None`: the item moves no story. Otherwise, whether its story half ran.
    pub fn guest_took(&mut self, source: FormId, item: FormId, count: i32, pickup: Pickup) -> Option<bool> {
        let (script, calls) = self.story_script(item)?;
        let counted = self.coop_story_counted.get(&(source, item)).copied().unwrap_or(0);
        let (new, back) = match pickup {
            Pickup::Shared(held) | Pickup::SharedTail(held) => {
                let spent = (counted - held).clamp(0, count);
                self.set_story_counted(source, item, counted.min(held));
                if matches!(pickup, Pickup::SharedTail(_)) {
                    (0, count)
                } else {
                    (count - spent, spent)
                }
            }
            Pickup::Private(through) => {
                let held = self.story_held(source, item).unwrap_or(0);
                ((through.min(held) - counted).clamp(0, count), 0)
            }
        };
        let ran = if new > 0 { self.run_item_story(item, script, calls, count) } else { None };
        if ran.is_some() && matches!(pickup, Pickup::Private(_)) {
            self.set_story_counted(source, item, counted + new);
        }
        // A script can take one of the new units away again.
        self.add_story_credit(item, back + ran.map_or(0, |left| new - i32::from(left)));
        Some(ran.is_some())
    }

    /// The host: a guest took the player's drop `source` of `item`, which left this world. It
    /// runs nothing; a unit counted goes back to the guests' hands counted.
    pub fn guest_took_drop(&mut self, source: FormId, item: FormId) {
        if let Some(n) = self.coop_story_counted.remove(&(source, item)) {
            self.add_story_credit(item, n);
        }
    }

    fn add_story_credit(&mut self, item: FormId, n: i32) {
        if n > 0 {
            let c = self.coop_story_credit.entry(item).or_default();
            *c = c.saturating_add(n);
        }
    }

    /// The script's own variables the world's half of `item`'s script runs with: its own where
    /// it keeps some, else those of the host player's item.
    pub(crate) fn story_locals(&self, item: FormId) -> BTreeMap<u16, Value> {
        self.coop_story_locals.get(&item).cloned().unwrap_or_else(|| self.host_item_vars(item))
    }

    fn host_item_vars(&self, item: FormId) -> BTreeMap<u16, Value> {
        self.instances.get(&InstKey::Item { holder: FormId::PLAYER_REF, item }).map(|i| i.vars.clone()).unwrap_or_default()
    }

    /// Keep `vars` for the world's half of `item`'s script, if the host player's item does not
    /// read the same.
    pub(crate) fn keep_story_locals(&mut self, item: FormId, vars: BTreeMap<u16, Value>) {
        if same_vars(&vars, &self.host_item_vars(item)) {
            self.coop_story_locals.remove(&item);
        } else {
            self.coop_story_locals.insert(item, vars);
        }
    }

    /// Split the host's pickup into personal and world effects. One inventory
    /// gain can come from several sources. `None` runs the whole script.
    pub(crate) fn story_split(&mut self, item: FormId, pickup: (&[FormId], i32)) -> Option<(StoryRun, bool)> {
        if self.coop_guest || (self.coop_story_counted.is_empty() && self.coop_story_locals.is_empty()) {
            return None;
        }
        let counted = self.story_counted_already(item, pickup);
        // Kept variables that read as the host player's item's again are not needed.
        if self.coop_story_locals.contains_key(&item) {
            let vars = self.story_locals(item);
            self.keep_story_locals(item, vars);
        }
        let world = !counted && self.coop_story_locals.contains_key(&item);
        if !counted && !world {
            return None;
        }
        let (script, calls) = self.story_script(item)?;
        let unit = self.data.enabled_script(script)?.shared_key().clone();
        Some((StoryRun { unit, depth: self.depth + 1, world: false, calls, item, units: 0, left: false }, world))
    }

    /// After the taker's half of `item`'s script ([`Game::story_split`]): the world's half,
    /// when `world`. Whether it ran.
    pub(crate) fn end_story_split(&mut self, item: FormId, world: bool) -> bool {
        if world {
            return self.story_script(item).is_some_and(|(script, calls)| self.run_item_story(item, script, calls, 0).is_some());
        }
        if let Some(vars) = self.coop_story_locals.get(&item).cloned() {
            self.keep_story_locals(item, vars);
        }
        false
    }

    /// A mixed stack runs one block if the gain exceeds the marks spent.
    fn story_counted_already(&mut self, item: FormId, (sources, count): (&[FormId], i32)) -> bool {
        let from: Vec<_> = self.coop_story_counted.iter()
            .filter(|((s, i), _)| *i == item && (sources.is_empty() || sources.contains(s)))
            .map(|((s, _), n)| (*s, *n)).collect();
        let mut spent = 0i32;
        for (s, counted) in from {
            // Without a source, infer container transfers only.
            if sources.is_empty() && functions::base_of(self, s) == Some(item) {
                continue;
            }
            // A holder that is gone holds nothing to count again.
            let Some(held) = self.story_held(s, item) else {
                self.set_story_counted(s, item, 0);
                continue;
            };
            if held < counted {
                self.set_story_counted(s, item, held);
                spent = spent.saturating_add(counted - held);
            }
        }
        spent >= count.max(1)
    }

    /// A drop may already be deleted when its take is still waiting in this batch.
    /// Reclaim stale marks only after all the takes have returned their credit.
    pub fn finish_guest_loot(&mut self) {
        let world = &self.world;
        self.coop_story_counted.retain(|(s, _), _| !s.is_dynamic() || world.peek(*s).is_some_and(|x| !x.deleted()));
    }

    /// The host: a guest put `count` of `item` into the host's world as `source` (its drop
    /// made here) or into the container `source` (shared loot). The story had as many of them
    /// as guests hold counted ([`Game::coop_story_credit`]); the rest is new to it.
    pub fn guest_put(&mut self, source: FormId, item: FormId, count: i32) {
        let credit = self.coop_story_credit.get(&item).copied().unwrap_or(0);
        let known = count.min(credit);
        if known <= 0 {
            return;
        }
        if credit > known {
            self.coop_story_credit.insert(item, credit - known);
        } else {
            self.coop_story_credit.remove(&item);
        }
        let n = self.coop_story_counted.entry((source, item)).or_default();
        *n = n.saturating_add(known);
    }

    /// The running half leaves out `opcode`: where the world's half leaves out the call that
    /// takes the script's own item away, the script stops as at the call, and its variables end
    /// with the last unit as [`crate::functions::items::remove_me`] ends them (module notes).
    pub(crate) fn story_item_leaves(&mut self, opcode: u16) {
        if !ITEM_LEAVES.contains(&opcode) {
            return;
        }
        let Some(run) = self.coop_story_run.as_mut().filter(|r| r.world) else { return };
        run.left = true;
        let (item, others) = (run.item, run.units - 1);
        if others <= 0 && self.world.item_count(FormId::PLAYER_REF, item).unwrap_or(0) == 0 {
            self.instances.remove(&InstKey::Item { holder: FormId::PLAYER_REF, item });
        }
        self.request_return();
    }

    /// Whether the call `opcode` on `on` with `args` belongs to the half that is not
    /// being run ([`StoryRun`]), and is left out. `unit` is the running script's key.
    pub(crate) fn story_leaves_out_call(&self, unit: &Arc<str>, opcode: u16, on: Option<Value>, args: &[ArgValue]) -> bool {
        let Some(run) = self.coop_story_run.as_ref().filter(|r| r.depth == self.depth && (r.calls.contains(&opcode) || opcode == PLACE_AT_ME) && r.unit == *unit) else { return false };
        let player = |f: FormId| f == FormId::PLAYER_REF || f == FormId::PLAYER_BASE;
        // A reference only: a plain number can have the same value.
        let about_player = opcode != KILL_ACTOR && args.iter().any(|a| matches!(a, ArgValue::Value(Value::Ref(f)) if player(FormId(*f))));
        let named = !about_player && !ITEM_LEAVES.contains(&opcode) && on.and_then(Value::as_form).map(FormId).is_some_and(|f| !player(f));
        (STORY_CALLS.contains(&opcode) || opcode == SHOW_MAP || named) != run.world
    }

    /// Whether a write to a global or another script's variable is left out: it is the
    /// world's half.
    pub(crate) fn story_leaves_out_write(&self, unit: &Arc<str>) -> bool {
        self.coop_story_run.as_ref().is_some_and(|r| r.depth == self.depth && !r.world && r.unit == *unit)
    }

    /// Nested stage and item scripts keep their own reward handling.
    pub(crate) fn story_taker(&self) -> bool {
        self.coop_story_run.as_ref().is_some_and(|r| !r.world && r.depth == self.depth)
    }
}
