//! ResurrectActor: a dead actor alive again (docs/spec-notes/resurrect.md).
//!
//! - **The rules** [observed: function probes fp5, 2026-10-17: after `KillActor player 0
//!   1` then `ResurrectActor 0` on Ringo, GetDead 0, GetCauseofDeath −1,
//!   GetHealthPercentage 1.0]: not dead or unconscious, its killer and cause of death
//!   forgotten, unharmed (every actor value's damage gone, the limbs' too [hypothesis:
//!   the owner's "generated again from its record", below]). With Anim 0 its severed and
//!   exploded limbs come back ([`RefExtra::limbs_gone`](crate::game::RefExtra::limbs_gone)
//!   cleared, so the engine draws it whole); with 1 they stay gone [documented: "body data
//!   will not be updated"].
//! - **Generated again** [observed: owner, 2026-10-17: "resurrect rerolls any level list
//!   or random gen on the actor record so if it comes from a template with an item list
//!   or its a generic that can be male female all this will be re rolled on the
//!   resurrected actor"]: with `ResurrectActor 0` (and the engine's revivals, below) a
//!   dead actor's random choices are rolled again
//!   ([`RefExtra::rolls`](crate::game::RefExtra::rolls), the seed
//!   `fnv_sim::leveled::roll_seed`): the entry a leveled actor list stands for (which can
//!   be a man or a woman), and, when its carried items come through such a pick, the
//!   template they come from and the items themselves (`fnv_sim::World::reset_inventory`).
//!   Otherwise (the engine's revivals, below) an actor with its own item list keeps what
//!   it carries, looted or given [observed: capture rs1, 2026-10-17: Ringo given three
//!   Stimpaks, two taken from his corpse, one left after ResurrectActor 0; o43 shows
//!   ResurrectActor 0 taking given items back, so rs1's kept one is unexplained and this
//!   rule is kept for the engine's revivals, design], and the items of that list are made up again: the
//!   list is rolled anew and what the actor has fewer of is added
//!   (`fnv_sim::World::restock_inventory`, issue #2683) [hypothesis: the owner's "rerolls
//!   any level list" read for an actor's own list; rs1 gave Ringo none of his own items
//!   to lose, so it does not say. Design: made up, not replaced, so the given Stimpak of
//!   rs1 stays]. The faction hit squads are four placed references the shipped script
//!   resurrects for every visit (VFactionSquadListSCRIPT: `rActor01.Resurrect`), each
//!   with its weapons in leveled lists of its own item list: without this the second
//!   squad came with fists, its guns left beside the first one's bodies [observed: owner
//!   playtest 2026-11-15].
//! - **The two modes** (#7395) [observed: w6d7_38, 2026-11-25, for ModAV, the added
//!   items and faction ranks; o43, 2026-12-13, #7739, console reads through nvf_capture,
//!   for SetAV and items on placed Easy Pete and a PlaceAtMe settler; hypothesis:
//!   reported in #7395 from capture t4b_07, 2026-12-11, not committed, for spells: two
//!   spawned GSSettlerAAM given
//!   SetAV Variable05, ModAV Strength 3, AddItem Caps 123 and AddSpell
//!   JasonBrightGlowSpell, killed and raised]:
//!   - `ResurrectActor 0` (`Game::resurrect_actor` with 0) is a full reset: everything
//!     above, and what scripts gave it goes: actor values set or modified, S.P.E.C.I.A.L.
//!     included (Variable05 1 to 0, Strength 8 to 5), the spells added (IsSpellTarget 1 to
//!     0) and the items added (Caps 123 to 0). Faction ranks stay (w6d7_38). The items:
//!     placed or created at run time alike, it carries its record's items again, rolled
//!     anew (`fnv_sim::World::reset_inventory`) [observed: o43, placed Easy Pete lost 123
//!     given caps and came back with 4 of his own].
//!   - `ResurrectActor 1` stands it up as it was: nothing rolled again, no items made up
//!     or taken, actor values, items and spells as scripts left them (Variable05 2, Strength
//!     8, Caps 131, IsSpellTarget 1, all kept). That a leveled actor's picks are not
//!     rolled again is [hypothesis: both captures raised actors with no TPLT; the owner's
//!     2026-10-17 "rerolls any level list" names no flag; observer check 7395-resurrect-actor-items-and-picks].
//!   - Not settled by the captures and kept as they were [hypothesis]: packages,
//!     essential, AI off, dispositions stay with both; the temporary modifiers of effects
//!     still on it; the player (`ResurrectActor` on the player resets nothing).
//!   - The engine's own revivals ([`Game::resurrect`]: SetUnconscious on a corpse,
//!     ResurrectActorEx, ResurrectAll, a co-op revive, the player's death recovery) keep
//!     the rules before #7395: rolled again, what scripts gave kept [hypothesis: the
//!     captures tried ResurrectActor only].
//! - **Where**: where its body lies [observed: rs1: Ringo's reference followed his
//!   ragdoll from (685, -5602) to (730, -5609) and he stood up there, at once and still
//!   after 180 frames], which is where it died or where a script moved the corpse
//!   [observed: the shipped scripts move the corpse first, e.g. Yes Man's `MoveTo` to a
//!   marker and `ResurrectActor` after it, VMQYesManSupport, and the robot squads'
//!   `bot01.MoveTo` then `bot01.ResurrectActor` a frame later, decompiled 2026-10-17].
//!   The engine tells where the body came to rest ([`Game::stand_where_the_body_lies`]).
//!   It stands there in its default standing pose [observed: owner, 2026-10-17: "they
//!   respawn in their default standing position"; rs1: standing in the first frame after
//!   ResurrectActor 0, GetKnockedState 0 throughout].
//! - **The animate flag** (0 just standing, 1 standing up [documented: GECK wiki
//!   ResurrectActor]) is kept with the resurrection for the engine; both stand at once
//!   [design: the owner, 2026-10-17, "we shouldnt need a getup animation for
//!   resurrect"]. (With 1 the original showed a torn body in the air for a second or two,
//!   GetKnockedState 0, then the actor walking on [observed: rs1 screenshots]; not
//!   copied.)
//! - **A script's own death** [design: co-op only, #6601]: in the original the player's death
//!   is a reload, so a script that kills the player and then tears down its own state (stops
//!   its quest, zeroes its counters) never lives on in that state. A co-op revive or respawn
//!   brings the player back in the same game, with the script's work after the kill done.
//!   So when a script of a quest, reference or item runs `KillActor` on the player in a co-op
//!   game, the state it owns (its quest's [`QuestState`], its instance's variables) is kept as
//!   it stood just before the kill ([`Game::scripted_death_snapshot`]), and the engine
//!   gives it back on a co-op revive or respawn ([`Game::resurrect_coop_player`]).
//!   The snapshot belongs to the accepted kill and covers the killing script's state.
//!   The world goes on while the player lies there, so only the script's own work after the
//!   kill is undone: the same state is kept again when the run that killed is over, and what
//!   differs from that copy at the revive was changed later, by others, and stays. A run
//!   includes its callees through the end of the killing event or stage. Work the caller
//!   does after that stays. A ScriptWait continues that run unless another block replaces
//!   it or the player comes back first. The later runs of the same script's per-frame blocks
//!   while the player is down are its own work too (it may tear down a frame later, or every
//!   frame); its event blocks are not, others cause them. A variable both changed keeps the
//!   later value; one that was only counted up or down (`set n to n - 1`) keeps that step,
//!   taken from the value before the kill. Items, notes and XP already handed out are not taken back.
//!   The state just before the kill is the state in which the script decided to kill: a
//!   condition it holds in its own variables (a countdown that ran out, a flag) is back too,
//!   and a player revived where it fell would be killed again in the script's next run. A
//!   reload from before the condition held would give the player time to get away.
//!   The per-frame blocks (GameMode,
//!   MenuMode, ScriptEffectUpdate) of the script instance that ran the kill are held for
//!   [`SCRIPTED_DEATH_HOLD`] seconds of game time after the player is brought back
//!   ([`Game::scripted_death_holds`]); its event blocks and every other script run on, so
//!   what other scripts tell it (the player left, a count went down) reaches its variables.
//!   When the hold ends it runs on from the state before the kill: a condition that has
//!   cleared stays cleared, and one that still holds kills again, as it would a player who
//!   stayed there after a reload. Removed instances stay gone. For a repeatable stage,
//!   only the killing entry (result and flags) is held for the same time.
//! - **A living actor** (scripts call it from OnHit when Health is below 0, decompiled)
//!   is only healed: nothing is rolled again [hypothesis: generating a living actor again
//!   would strip a companion of its gear].
//! - **Not loaded**: the rules are the same; it stays where it was and is drawn alive
//!   when its cell is [observed: rs1: Chet killed and raised in the unloaded general
//!   store, GetDead 0, position unchanged, standing when the player arrived].
//! - A dead actor leaves combat (`Game::stop_combat`), with either flag [hypothesis: a
//!   new actor starts calm].
//! - A roll that gives a pick with another record or race swaps the abilities the old
//!   pick's record and race gave it (SPLO) for the new pick's, their effects with them
//!   (`Game::regive_pick_abilities`, #7044) [hypothesis: as the roll itself, observed: owner 2026-10-17, "generated
//!   again"]; with `ResurrectActor 0` the abilities a script added go after it
//!   (`Game::drop_added_spells`, #7395).
//! - A dead actor's effect shaders played by script stop (`ScriptLooks::stop_all`): a
//!   plasma or laser death plays its goo or ash until stopped, ending with the body
//!   dissolved (GooificationEffect's script 0x000C7691: two `PlayMagicShaderVisuals`
//!   without a duration [observed: decompiled 2026-12-06]), and a spore carrier its own
//!   script got up again was drawn dissolved, fighting unseen [observed: player report
//!   R-ZXBXX3C5, #6104]. [design: a body generated again starts with no death looks.]

use crate::functions::base_of;
use crate::coop_joint::{CharacterId, SessionPresence, StageOffer};
use crate::game::{Game, InstKey, Instance};
use crate::quest::QuestState;
use fnv_script::vm::Value;
use fnv_sim::leveled::roll_seed;
use fnv_sim::FormId;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// What the script that killed the player owned just before it did (module notes, "A script's
/// own death"): kept by [`Game::scripted_death_snapshot`], given back by
/// [`Game::restore_scripted_death`].
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptedDeath {
    /// The quest whose script or stage result ran the kill, as it stood.
    pub quest: Option<(FormId, QuestState)>,
    /// The running script instance (its variables), as it stood.
    pub instance: Option<(InstKey, Instance)>,
    /// The quest's state and the instance's variables when the run that killed was over;
    /// `None` while it runs.
    after: Option<(QuestState, BTreeMap<u16, Value>)>,
    /// Quest slots a guest could have seen, even if a later block cleared them.
    quest_slots: BTreeSet<u16>,
    /// Depth of the event, stage or standalone script that owns the open run.
    owner: u32,
    /// The killing stage entry, whether or not the quest allows repeats.
    result: Option<crate::data::UnitId>,
    /// The instance's current ScriptWait belongs to the killing run.
    waits: bool,
    /// GetCurrentObjective before this run first touched one of its own objectives.
    pub(crate) previous_objective: Option<i32>,
    /// One offer per reversible stage, in first-set order. Remember characters,
    /// since a different guest can occupy the same actor slot before a raise.
    offers: Vec<(StageOffer, BTreeSet<CharacterId>)>,
}

impl ScriptedDeath {
    fn owns(&self, key: InstKey) -> bool {
        self.instance.as_ref().is_some_and(|(k, _)| *k == key)
    }

    /// The live ending that a normal raise would keep and a co-op revive would undo.
    fn pending_ending(&self, quests: &BTreeMap<FormId, QuestState>) -> Option<(FormId, bool)> {
        let (q, before) = self.quest.as_ref()?;
        let live = quests.get(q)?;
        if live.failed && !before.failed {
            Some((*q, true))
        } else if live.completed && !before.completed {
            Some((*q, false))
        } else {
            None
        }
    }

    fn keep_presence(&self, presence: &mut SessionPresence) {
        for (offer, who) in &self.offers {
            if !who.is_empty() {
                presence.stages.entry(offer.quest).or_default().entry(offer.stage).or_default().extend(who);
            }
        }
    }

    /// Take what changed since the run that killed was over, by others, into the copies from
    /// before the kill: `quest` and `vars` are the state now.
    fn settle(&mut self, quest: &QuestState, vars: &BTreeMap<u16, Value>) {
        let Some((quest_after, vars_after)) = &self.after else { return };
        if let Some((_, before)) = &mut self.quest {
            settle_quest(before, quest_after, quest);
        }
        if let Some((key, before)) = &mut self.instance {
            if matches!(key, InstKey::Quest { .. }) {
                self.quest_slots.extend(before.vars.keys().chain(vars_after.keys()).chain(vars.keys()).copied());
            }
            for i in vars_after.keys().chain(vars.keys()) {
                match vars.get(i) {
                    now if now == vars_after.get(i) => {}
                    Some(v) => {
                        before.vars.insert(*i, *v);
                    }
                    None => {
                        before.vars.remove(i);
                    }
                }
            }
        }
    }
}

/// Whether `event`'s blocks run every frame.
pub(crate) fn per_frame(event: u16) -> bool {
    use crate::game::event::{GAME_MODE, MENU_MODE, SCRIPT_EFFECT_UPDATE};
    matches!(event, GAME_MODE | MENU_MODE | SCRIPT_EFFECT_UPDATE)
}

/// `before` takes `now` when it is no longer what it was `after` the script's run.
fn settle_one<T: PartialEq + Copy>(before: &mut T, after: T, now: T) {
    if now != after {
        *before = now;
    }
}

fn settle_stages(stages_done: &mut BTreeSet<i32>, after: &QuestState, now: &QuestState) {
    stages_done.extend(now.stages_done.difference(&after.stages_done));
    stages_done.retain(|s| now.stages_done.contains(s) || !after.stages_done.contains(s));
}

/// [`ScriptedDeath::settle`] for a quest: field by field, stage by stage, objective by
/// objective.
fn settle_quest(before: &mut QuestState, after: &QuestState, now: &QuestState) {
    // Every field by name, so a new one is not forgotten here.
    let QuestState { journal_added, running, completed, failed, stages_done, objectives, since_run, since_menu_run, delay, stage_override, current_stage } = before;
    settle_one(journal_added, after.journal_added, now.journal_added);
    settle_one(running, after.running, now.running);
    settle_one(completed, after.completed, now.completed);
    settle_one(failed, after.failed, now.failed);
    settle_one(since_run, after.since_run, now.since_run);
    settle_one(since_menu_run, after.since_menu_run, now.since_menu_run);
    settle_one(delay, after.delay, now.delay);
    settle_one(stage_override, after.stage_override, now.stage_override);
    settle_one(current_stage, after.current_stage, now.current_stage);
    settle_stages(stages_done, after, now);
    for i in after.objectives.keys().chain(now.objectives.keys()) {
        let (a, n) = (after.objectives.get(i).copied().unwrap_or_default(), now.objectives.get(i).copied().unwrap_or_default());
        if a != n || (!after.objectives.contains_key(i) && now.objectives.contains_key(i)) {
            let o = objectives.entry(*i).or_default();
            settle_one(&mut o.displayed, a.displayed, n.displayed);
            settle_one(&mut o.completed, a.completed, n.completed);
        }
    }
}

/// How long (seconds of game time) the script that killed the player is held after the
/// player is brought back (module notes, "A script's own death") [design: co-op only; the
/// original has no revive, a reload gives the player the time the save had left].
pub const SCRIPTED_DEATH_HOLD: f64 = 10.0;

/// One ResurrectActor for the engine (`Game::take_resurrections`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Resurrection {
    pub actor: FormId,
    /// The animate flag (1: stand up; module notes).
    pub animate: bool,
    /// It was dead: the engine draws it anew, standing (its look may have changed when
    /// its picks were rolled again; not with `ResurrectActor 1`, #7395).
    pub regenerated: bool,
    /// Its rolls after this one (`RefExtra::rolls`).
    pub rolls: u32,
    /// How many items of its own list were made up again (module notes, #2683).
    pub restocked: u32,
}

/// How an actor is raised: the script command's two modes, or the engine's own
/// revivals (module notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Raise {
    /// `ResurrectActor 0`: generated again from its record, what scripts gave it gone.
    Reset,
    /// `ResurrectActor 1`: up again as it was, nothing rolled or taken away.
    AsItWas,
    /// SetUnconscious on a corpse, ResurrectActorEx, ResurrectAll, a co-op revive, the
    /// player's death recovery: generated again with what scripts gave it kept (the rules
    /// before #7395, left as they were: the captures do not cover them).
    Revive,
}

impl Game<'_> {
    /// The engine's own revival of `r` (SetUnconscious on a corpse, ResurrectActorEx,
    /// ResurrectAll, a co-op revive, the player's death recovery): healed, its picks
    /// rolled again when dead, what scripts gave it kept (module notes). The script
    /// command is [`Game::resurrect_actor`].
    pub fn resurrect(&mut self, r: FormId, animate: bool) {
        self.raise(r, animate, Raise::Revive);
    }

    /// `actor.ResurrectActor animate` (module notes): with 0 a dead actor is generated
    /// again and loses what scripts gave it (actor values set and modified, items added,
    /// spells added); with 1 it stands up as it was, nothing rolled again [observed:
    /// w6d7_38 for ModAV and items; o43, #7739, for SetAV and a placed reference's items;
    /// hypothesis: t4b_07, reported in #7395, for spells, and the picks not rolled with 1,
    /// observer check 7395-resurrect-actor-items-and-picks].
    pub fn resurrect_actor(&mut self, r: FormId, animate: bool) {
        self.raise(r, animate, if animate { Raise::AsItWas } else { Raise::Reset });
    }

    /// Bring the local player back through the co-op revive or respawn path.
    pub fn resurrect_coop_player(&mut self) {
        if !self.is_dead(FormId::PLAYER_REF) {
            return;
        }
        if self.coop_game {
            self.restore_scripted_death();
        }
        self.resurrect(FormId::PLAYER_REF, false);
    }

    fn raise(&mut self, r: FormId, animate: bool, how: Raise) {
        if r == FormId::PLAYER_REF {
            self.keep_scripted_progress();
        }
        let was_dead = self.is_dead(r);
        // Generated again: its picks rolled anew (not with ResurrectActor 1
        // [hypothesis], module notes).
        let regenerate = was_dead && how != Raise::AsItWas;
        // What scripts gave it goes: ResurrectActor 0 on a dead actor that is not the
        // player (ResurrectActor on the player is not settled, resurrect.md §4).
        let reset = regenerate && how == Raise::Reset && r != FormId::PLAYER_REF;
        // The abilities its pick gave it, read before the pick is rolled again (#7044).
        let old_abilities = if regenerate { self.given_pick_abilities(r) } else { Vec::new() };
        // Back up while dying: its OnDeath never comes [hypothesis] (#7372).
        self.dying.retain(|d| d.0 != r);
        let e = self.extra.entry(r).or_default();
        e.dead = false;
        (e.unconscious, e.unconscious_on_load) = (false, false);
        e.knocked_out = None;
        e.killer = None;
        e.death_cause = None;
        e.av_damage.clear();
        e.last_hit = None;
        e.killing_hit = None;
        e.player_damage = 0.0;
        e.total_damage = 0.0;
        let was_culled = crate::functions::critical_stage_culls(e.critical_stage);
        e.critical_stage = 0;
        e.furniture = None;
        e.weapon_out = false;
        // With 1 "body data will not be updated" [documented: GECK wiki ResurrectActor]: a
        // severed limb stays gone; with 0 the actor comes back whole [hypothesis: read
        // from that note].
        if !animate {
            e.limbs_gone.clear();
            e.dismembered_limb_velocity.clear();
        }
        let old_rolls = e.rolls;
        if regenerate {
            e.rolls += 1;
            // A new pick may bring other movement flags (#7419).
            self.actor_flags_gen += 1;
        }
        let rolls = e.rolls;
        if regenerate {
            self.unpin_seed(roll_seed(r, old_rolls));
            if let Some(base) = base_of(self, r) {
                self.pin_actor_picks_at(base, roll_seed(r, rolls), self.leveled_at(r));
            }
        }
        if was_culled {
            self.script_looks.critical_changed.push(r);
        }
        self.remove_ash_pile(r);
        // A dead actor's shaders played by script stop: the death's goo or ash plays
        // until stopped and ends with the body dissolved, and the body drawn alive again
        // took it back on and stood there invisible (#6104).
        if was_dead && self.script_looks.stop_all(r) {
            tracing::info!("resurrect: {r}: the effect shaders scripts played on its body stop");
        }
        let mut restocked = 0;
        if was_dead {
            if regenerate {
                restocked = self.roll_again(r, rolls, reset);
            }
            self.stop_combat(r);
            if regenerate {
                self.regive_pick_abilities(r, &old_abilities);
            }
            if reset {
                self.forget_what_scripts_gave(r);
            }
        }
        self.resurrections.push(Resurrection { actor: r, animate, regenerated: was_dead, rolls, restocked });
    }

    /// ResurrectActor 0: the actor values scripts set or modified go back to the
    /// record's, S.P.E.C.I.A.L. included, and the spells scripts added leave it with their
    /// effects [observed: w6d7_38, ModAV gone; o43, #7739, SetAV Variable05 1 to 0 on
    /// placed Easy Pete; hypothesis: reported in #7395 from t4b_07, JasonBrightGlowSpell
    /// gone]. Faction
    /// ranks stay [observed: w6d7_38]. Its carried items are reset in [`Game::roll_again`].
    fn forget_what_scripts_gave(&mut self, r: FormId) {
        if let Some(e) = self.extra.get_mut(&r) {
            e.actor_values.clear();
            e.av_permanent.clear();
            e.ability_mods.clear();
        }
        // The world holds an attribute's permanent value once one was set or modified.
        if self.world.peek(r).is_some_and(|s| !s.actor_values.is_empty()) {
            if let Ok(s) = self.world.get(r) {
                s.actor_values.clear();
            }
            crate::functions::actor::sync_carry(self, r, crate::actor_values::STRENGTH);
        }
        self.drop_added_spells(r);
    }

    /// Roll the carried items of `r` again when they come through a leveled pick (its
    /// base or a template in its Inventory chain is a leveled actor list); an actor with
    /// its own item list keeps what it carries and has the items of that list made up
    /// again (module notes): how many were added. With `reset` (ResurrectActor 0) it
    /// carries its record's items again, rolled anew, and what it was given is gone,
    /// placed or created at run time alike (module notes).
    fn roll_again(&mut self, r: FormId, rolls: u32, reset: bool) -> u32 {
        let Some(base) = base_of(self, r) else { return 0 };
        let through_pick = self.inventory_chain_has_list_edit(base) || self.data.template_sources_any_pick(base, |d| d.template_inventory).len() >= 2;
        if !through_pick && !reset {
            let added = self.world.restock_inventory(r).unwrap_or_default();
            if !added.is_empty() {
                let said = |items: &[(FormId, i32)]| items.iter().map(|(i, n)| format!("{n} {}", self.data.name(*i))).collect::<Vec<_>>().join(", ");
                let all: Vec<(FormId, i32)> = self.world.peek(r).and_then(|s| s.inventory.as_ref()).map(|inv| inv.iter().filter(|(_, n)| *n > 0).collect()).unwrap_or_default();
                tracing::info!("resurrect: {r} has its own items made up again: {}; it carries {}", said(&added), said(&all));
            }
            return added.iter().map(|(_, n)| *n as u32).sum();
        }
        if through_pick {
            let source = self.runtime_template_source_id(base, roll_seed(r, rolls), self.leveled_at(r), |d| d.template_inventory).filter(|&s| s != base);
            self.world.set_inventory_source(r, source);
        }
        // A source with no carried items: it carries nothing (but a planted explosive's
        // live unit, `Extra::live`, #1640).
        if !self.world.reset_inventory(r).unwrap_or(true) {
            let _ = self.world.clear_inventory_but_live(r);
        } else {
            self.clear_npc_weapon_mods_roll(r);
            self.maybe_apply_npc_weapon_mods(r);
        }
        if reset && !through_pick {
            let all: Vec<String> = self
                .world
                .peek(r)
                .and_then(|s| s.inventory.as_ref())
                .map(|inv| inv.iter().filter(|(_, n)| *n > 0).map(|(i, n)| format!("{n} {}", self.data.name(i))).collect())
                .unwrap_or_default();
            tracing::info!("resurrect: {r} carries its record's items again, what it was given gone; it carries {}", all.join(", "));
        }
        0
    }

    /// Only an edited actor list reachable through this actor's Inventory chain can
    /// change its regeneration policy. An unrelated list must not discard carried gear.
    fn inventory_chain_has_list_edit(&self, base: FormId) -> bool {
        if self.forms.actor_list_additions.is_empty() && self.other.lev_actors.is_empty() { return false; }
        fn visit(g: &Game, id: FormId, depth: usize, seen: &mut std::collections::HashSet<FormId>) -> bool {
            if depth > 32 || !seen.insert(id) { return false; }
            if let Some(actor) = g.data.actors.get(&id) {
                return actor.template.filter(|_| actor.template_inventory).is_some_and(|next| visit(g, next, depth + 1, seen));
            }
            let Some(list) = g.data.leveled_actors.get(&id) else { return false };
            g.forms.actor_list_additions.contains_key(&id) || g.other.lev_actors.contains_key(&id)
                || list.entries.iter().any(|(_, entry)| visit(g, *entry, depth + 1, seen))
        }
        visit(self, base, 0, &mut std::collections::HashSet::new())
    }

    /// The engine found the body of resurrected `r` lying at `pos` (game units): the
    /// reference is put there and the actor stands up from there (module notes), its
    /// walker started again (`Game::teleported`).
    pub fn stand_where_the_body_lies(&mut self, r: FormId, pos: [f32; 3]) {
        if let Ok(s) = self.world.get(r) {
            s.pos = pos;
        }
        self.teleported.insert(r);
    }

    /// How many times ResurrectActor rolled the actor's random choices again.
    pub fn rolls(&self, r: FormId) -> u32 {
        self.extra.get(&r).map_or(0, |e| e.rolls)
    }

    /// The resurrections since the last call (the engine stands the actors up).
    pub fn take_resurrections(&mut self) -> Vec<Resurrection> {
        std::mem::take(&mut self.resurrections)
    }
}

/// Keep the owner depth balanced even when the host catches an unwind.
struct ScriptRun<'g, 'a>(&'g mut Game<'a>);

impl Drop for ScriptRun<'_, '_> {
    fn drop(&mut self) {
        self.0.script_run_ends();
    }
}

impl Game<'_> {
    /// Synchronize the game with its co-op session. A later lobby starts with no
    /// scripted death or hold carried over.
    pub fn set_coop_game(&mut self, active: bool) {
        self.coop_game = active;
        if !active {
            self.keep_scripted_progress();
            self.scripted_holds.clear();
            self.scripted_stage_holds.clear();
        }
    }

    /// Capture a killing script's state before pre-death callbacks. The kill path
    /// publishes it only once the death is accepted.
    pub(crate) fn scripted_death_snapshot(&self, ctx: &crate::functions::Ctx) -> Option<ScriptedDeath> {
        if !self.coop_game {
            return None;
        }
        let quest = ctx.quest.map(|q| (q, self.quest_state(q)));
        let instance = ctx.inst.and_then(|k| self.instances.get(&k).map(|i| (k, i.clone())));
        if quest.is_none() && instance.is_none() {
            return None;
        }
        let result = ctx.quest.and_then(|_| self.data.unit_by_key.get(ctx.unit.as_ref()).copied())
            .filter(|&u| matches!(self.data.unit(u).unit.owner, fnv_script::UnitOwner::QuestStage { .. }));
        Some(ScriptedDeath {
            quest, instance, after: None, quest_slots: BTreeSet::new(), owner: self.script_runs, result, waits: false, previous_objective: None, offers: Vec::new(),
        })
    }

    /// A run that can kill the player begins: a script's statements, all blocks of an event,
    /// a quest stage with its flags. A nested kill belongs to the innermost such run.
    pub(crate) fn script_run_begins<T>(&mut self, run: impl FnOnce(&mut Self) -> T) -> T {
        self.script_runs += 1;
        let guard = ScriptRun(self);
        run(guard.0)
    }

    /// The run of [`Game::script_run_begins`] is over.
    fn script_run_ends(&mut self) {
        if self.scripted_death.as_ref().is_some_and(|d| d.owner == self.script_runs && d.after.is_none()) {
            self.close_scripted_death();
        }
        self.script_runs -= 1;
    }

    /// Keep the second copy of the killing script's state, if its run was still open.
    fn close_scripted_death(&mut self) {
        let Some(mut kept) = self.scripted_death.take_if(|d| d.after.is_none()) else { return };
        kept.after = Some(self.scripted_death_now(&kept));
        self.scripted_death = Some(kept);
    }

    /// The state `kept` covers as it is now.
    fn scripted_death_now(&self, kept: &ScriptedDeath) -> (QuestState, BTreeMap<u16, Value>) {
        let quest = kept.quest.as_ref().map(|(q, _)| self.quest_state(*q)).unwrap_or_default();
        let vars = kept.instance.as_ref().and_then(|(k, _)| self.instances.get(k)).map(|i| i.vars.clone()).unwrap_or_default();
        (quest, vars)
    }

    /// [design] A later reset retires the old instance or stage result even if the same
    /// script immediately starts again. A reset inside the killing run
    /// still belongs to that run.
    pub(crate) fn scripted_quest_reset(&mut self, q: FormId) {
        let key = InstKey::Quest { quest: q };
        self.scripted_holds.remove(&key);
        self.scripted_stage_holds.retain(|&unit, _| self.data.unit(unit).unit.owner.form() != q.0);
        if let Some(d) = self.scripted_death.as_mut().filter(|d| d.quest.as_ref().is_some_and(|(id, _)| *id == q)) {
            d.offers.clear();
        }
        if let Some(d) = self.scripted_death.as_ref().filter(|d| {
            let stage = d.result.is_some() && d.quest.as_ref().is_some_and(|(id, _)| *id == q);
            d.after.is_some() && (d.owns(key) || stage)
        }) {
            // A replacement wait belongs to another run. Only retire ours.
            if d.waits {
                self.jip.waits.remove(&key);
            }
            self.scripted_death = None;
        }
    }

    /// The last copy left the holder. A new copy may reuse both the key and the script.
    pub(crate) fn scripted_item_removed(&mut self, key: InstKey) {
        self.instances.remove(&key);
        self.scripted_holds.remove(&key);
        if self.scripted_death.take_if(|d| d.owns(key)).is_some_and(|d| d.waits) {
            self.jip.waits.remove(&key);
        }
    }

    /// SetScript changes the base binding without replacing the instance on this key.
    /// Retire the old restore before the new script can write locals or start its own wait.
    pub(crate) fn scripted_death_dispatch(&mut self, key: InstKey, script: FormId, event: u16) {
        let Some(d) = self.scripted_death.as_mut() else { return };
        let Some((k, before)) = &d.instance else { return };
        if *k != key {
            return;
        }
        if matches!(key, InstKey::Ref { .. }) && before.script != Some(script) {
            d.instance = None;
            if std::mem::take(&mut d.waits) {
                self.jip.waits.remove(&key);
            }
        } else if per_frame(event) {
            self.scripted_death_goes_on(key);
        }
    }

    /// One wait per instance. Replacing it also replaces its ownership.
    pub(crate) fn scripted_death_waits(&mut self, key: InstKey) {
        if let Some(d) = self.scripted_death.as_mut().filter(|d| d.owns(key)) {
            d.waits = d.after.is_none();
        }
    }

    /// The matching block consumed the wait. A later wait must claim ownership anew.
    pub(crate) fn scripted_death_resumes(&mut self, key: InstKey) {
        if let Some(d) = self.scripted_death.as_mut().filter(|d| d.waits && d.owns(key)) {
            d.waits = false;
            self.scripted_death_goes_on(key);
        }
    }

    /// `key`'s script runs on, in a per-frame block or after its ScriptWait:
    /// when it is the script that killed the player, what it does in this run is its own work
    /// too. What others changed since its last run is taken in first, so it stays.
    fn scripted_death_goes_on(&mut self, key: InstKey) {
        let Some(mut kept) = self.scripted_death.take_if(|d| d.after.is_some() && d.owns(key)) else { return };
        let (quest, vars) = self.scripted_death_now(&kept);
        kept.settle(&quest, &vars);
        kept.after = None;
        kept.owner = self.script_runs;
        self.scripted_death = Some(kept);
    }

    /// A guest's live read may be the host's. Apply the same operand independently
    /// to the saved counter, then convert it just as a normal store would.
    pub(crate) fn scripted_death_step(&self, key: InstKey, index: u16, step: f64, letter_int: bool) -> Option<Value> {
        let ScriptedDeath { instance: Some((k, before)), after: Some(_), .. } = self.scripted_death.as_ref()? else { return None };
        if *k != key {
            return None;
        }
        let n = before.vars.get(&index).copied().unwrap_or_default().num() + step;
        let int = self.integer_slot(before.script, index).unwrap_or(letter_int);
        Some(Value::Num(if int { f64::from(fnv_script::vm::to_int_storage(n)) } else { n }))
    }

    /// Keep the later write (or its rebased step) even if the live value did not change.
    pub(crate) fn scripted_death_wrote(&mut self, key: InstKey, index: u16, restored: Value) {
        let now = self.var(key, index);
        let Some(ScriptedDeath { instance: Some((k, before)), after: Some((_, after)), .. }) = &mut self.scripted_death else { return };
        if *k == key {
            before.vars.insert(index, restored);
            after.insert(index, now);
        }
    }

    /// The current objective is shared across quests. A later first touch,
    /// even of the same index in another quest, supersedes our change.
    pub(crate) fn scripted_objective_touched(&mut self, q: FormId) {
        if let Some(d) = self.scripted_death.as_mut() {
            if d.after.is_none() && d.quest.as_ref().is_some_and(|(id, _)| *id == q) {
                d.previous_objective.get_or_insert(self.other.last_current_objective);
            } else {
                d.previous_objective = None;
            }
        }
    }

    /// A later display or completion independently puts the quest in the journal,
    /// even if the killing run already set the flag and the objective is hidden again.
    pub(crate) fn scripted_journal_added(&mut self, q: FormId) {
        if let Some(ScriptedDeath { quest: Some((id, before)), after: Some(_), .. }) = &mut self.scripted_death {
            if *id == q {
                before.journal_added = true;
            }
        }
    }

    /// Irreversible co-op notices and statistics must exclude the work we will undo.
    pub(crate) fn scripted_teardown(&self, q: FormId) -> bool {
        self.scripted_death.as_ref().is_some_and(|d| {
            d.after.is_none() && d.quest.as_ref().is_some_and(|(id, _)| *id == q)
        })
    }

    /// Use the same stages for continuity as a revive would keep. A repeat of
    /// a pending stage still has no durable done bit. A stage hidden by a
    /// self-reset can still be a prerequisite.
    pub(crate) fn scripted_offer(&mut self, offer: &mut StageOffer, who: &[CharacterId]) -> bool {
        let Some(d) = &mut self.scripted_death else { return true };
        let Some((q, before)) = &d.quest else { return true };
        if *q != offer.quest {
            return true;
        }
        let mut stages = before.stages_done.clone();
        if let (Some((after, _)), Some(now)) = (&d.after, self.quests.get(q)) {
            settle_stages(&mut stages, after, now);
        }
        if stages.remove(&offer.stage) {
            offer.prior = stages.into_iter().collect();
            return true;
        }
        if let Some((_, guests)) = d.offers.iter_mut().find(|(o, _)| o.stage == offer.stage) {
            guests.extend(who);
        } else {
            d.offers.push((offer.clone(), who.iter().copied().collect()));
        }
        false
    }

    /// A save keeps the live quest but never the pending rollback. Account
    /// for the corresponding presence and statistic in the copy alone.
    pub(crate) fn save_scripted_progress(&self, snap: &mut crate::game::GameSnapshot) {
        let Some(d) = &self.scripted_death else { return };
        d.keep_presence(&mut snap.coop_presence);
        if let Some((_, false)) = d.pending_ending(&snap.quests) {
            *snap.player.misc_stats.entry(crate::misc_stats::QUESTS_COMPLETED).or_default() += 1.0;
        }
    }

    /// A non-co-op raise or lobby exit keeps the live quest. Only a raise
    /// in the same lobby can still send the original guests their offers.
    fn keep_scripted_progress(&mut self) {
        let Some(d) = self.scripted_death.take() else { return };
        d.keep_presence(&mut self.coop_presence);
        if let Some((q, failed)) = d.pending_ending(&self.quests) {
            if self.coop_game && self.coop_rewards.on {
                self.coop_rewards.ended.push((q, failed));
            }
            if !failed {
                self.count_stat(crate::misc_stats::QUESTS_COMPLETED, 1.0);
            }
        }
        if self.coop_game {
            for (mut offer, who) in d.offers {
                offer.to = self.coop_joint_guests.iter()
                    .filter(|(_, j)| j.on && who.contains(&j.character))
                    .map(|(a, _)| *a).collect();
                if !offer.to.is_empty() || self.coop_joint_away {
                    self.coop_joint_out.push(offer);
                }
            }
        }
    }

    /// Only a lasting success protects a quest from an independent Fail Quest stage.
    /// Inside the killing run, stage entries still see the live flags.
    pub(crate) fn completed_before_stage(&self, q: FormId) -> bool {
        if let Some(ScriptedDeath { quest: Some((id, before)), after: Some(_), .. }) = &self.scripted_death {
            if *id == q {
                return before.completed && !before.failed;
            }
        }
        self.quests.get(&q).is_some_and(|s| s.completed && !s.failed)
    }

    /// A later outcome counts even when the killing run already set the live bit.
    /// The normal command only reports a transition, so publish that case here.
    pub fn scripted_quest_outcome(&mut self, q: FormId, failed: bool) {
        let Some(ScriptedDeath { quest: Some((id, before)), after: Some(_), .. }) = &mut self.scripted_death else { return };
        if *id != q {
            return;
        }
        let first = if failed { !before.failed } else { !before.completed };
        before.completed = true;
        before.failed |= failed;
        let Some(live) = self.quests.get(&q) else { return };
        let already_set = if failed { live.failed } else { live.completed };
        if first && already_set {
            if !failed {
                self.count_stat(crate::misc_stats::QUESTS_COMPLETED, 1.0);
            }
            // Even a temporary success may have drained its reward window already.
            // Collect the lasting success's payment and publish its ending together.
            if !failed && !self.coop_replaying {
                self.coop_rewards.completed(self.frame, q);
            } else if self.coop_rewards.on {
                self.coop_rewards.ended.push((q, failed));
            }
        }
    }

    /// Undo what the killing script did after the kill, once, before the engine raises the
    /// player. Returns whether a snapshot was kept.
    pub fn restore_scripted_death(&mut self) -> bool {
        self.close_scripted_death();
        let Some(mut kept) = self.scripted_death.take() else { return false };
        let now = self.time;
        let (was, vars) = self.scripted_death_now(&kept);
        kept.settle(&was, &vars);
        if let Some((q, state)) = kept.quest {
            *self.quest(q) = state;
            if let Some(index) = kept.previous_objective {
                self.other.last_current_objective = index;
            }
            let key = InstKey::Quest { quest: q };
            if !was.running && self.quest_state(q).running && kept.instance.as_ref().is_none_or(|(k, _)| *k != key) {
                // Running again, its clock starts now (as `Game::start_quest` does).
                // A killing instance has its own clock and identity check below.
                if let Some(inst) = self.instances.get_mut(&key) {
                    inst.run_last = Some(now);
                    (inst.run_prev, inst.page_last, inst.page_prev) = (None, None, None);
                }
            }
            tracing::info!("resurrect: the player's death was a script's: quest {q} is back as it stood before the kill (running {} -> {})", was.running, self.quest_state(q).running);
            if let Some(unit) = kept.result.filter(|_| self.data.quests.get(&q).is_some_and(|d| d.repeated_stages())) {
                self.scripted_stage_holds.retain(|_, until| now < *until);
                self.scripted_stage_holds.insert(unit, now + SCRIPTED_DEATH_HOLD);
            }
        }
        if let Some((k, before)) = kept.instance {
            // A self-reset can drop the instance before its block starts a wait.
            if kept.waits {
                self.jip.waits.remove(&k);
            }
            // The new binding may not have run yet, or RemoveScript left none.
            if let InstKey::Ref { reference } = k {
                if self.ref_script(reference) != before.script {
                    return true;
                }
            }
            // A finished effect has already dropped its instance. A replacement script
            // on the same key owns its own variables and clock.
            let Some(inst) = self.instances.get_mut(&k).filter(|i| i.script == before.script) else { return true };
            tracing::info!("resurrect: the player's death was a script's: its variables ({}) are back as they stood before the kill; its per-frame blocks are held for {SCRIPTED_DEATH_HOLD} s", k.label());
            let mut restored = before.vars;
            if matches!(k, InstKey::Quest { .. }) {
                // Guests merge story pages. Omission would leave a post-kill write in
                // their copy even after every page had been sent again.
                for index in kept.quest_slots {
                    restored.entry(index).or_default();
                }
            }
            inst.vars = restored;
            // Preserve the locals without charging the script for the time spent dead.
            inst.run_last = Some(now);
            (inst.run_prev, inst.page_last, inst.page_prev) = (None, None, None);
            self.scripted_holds.retain(|_, (_, until)| now < *until);
            self.scripted_holds.insert(k, (before.script, now + SCRIPTED_DEATH_HOLD));
        }
        true
    }

    /// Whether `key`'s block for `event` is held: the per-frame blocks of the script that
    /// killed the player, for [`SCRIPTED_DEATH_HOLD`] seconds after the player was brought
    /// back (module notes, "A script's own death"). Forgets the hold once it is over.
    pub(crate) fn scripted_death_holds(&mut self, key: InstKey, script: FormId, event: u16) -> bool {
        let Some(&(held, until)) = self.scripted_holds.get(&key) else { return false };
        if self.instances.get(&key).is_none_or(|i| i.script != held) {
            self.scripted_holds.remove(&key);
            return false;
        }
        if self.time >= until {
            tracing::info!("resurrect: the script that killed the player ({}) runs again", key.label());
            self.scripted_holds.remove(&key);
            return false;
        }
        held.is_none_or(|s| s == script) && per_frame(event)
    }
}
