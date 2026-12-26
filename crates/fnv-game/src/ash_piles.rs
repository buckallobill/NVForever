//! Ash and goo piles (docs/spec-notes/ash-piles.md): what an energy weapon's critical
//! kill leaves of the body.
//!
//! - A weapon's critical effect (WEAP CRDT: an actor effect and the On Death flag) is
//!   applied to the one hit by a critical hit; with On Death only when that hit kills
//!   ([`Game::apply_crit_effect`]; §1).
//! - The shipped critical effects that disintegrate (the laser's and the alien
//!   weapons' Disintegration, the plasma weapons' Gooification) are Script effects whose
//!   scripts do the rest: SetCriticalStage …Start, the effect shaders, then
//!   `AttachAshPile` and SetCriticalStage …End, which culls the body
//!   (`functions::objects::set_critical_stage`; §2).
//! - `AttachAshPile [type]` places the pile activator at the actor ([`Game::attach_ash_pile`]);
//!   activating the pile opens the dead actor's inventory (the engine's activation,
//!   [`Game::ash_pile_source`]; §3).

use crate::game::Game;
use fnv_sim::FormId;

/// `DefaultAshPile1` "Ash Pile" (ACTI, `Effects\AshPile01.NIF`) [observed: FalloutNV.esm
/// 0000001B]; found by Editor ID first.
pub const ASH_PILE: FormId = FormId(0x0000_001B);
/// `DefaultAshPile2` "Goo Pile" (ACTI, `Effects\GooPile01.NIF`) [observed: FalloutNV.esm
/// 00000022].
pub const GOO_PILE: FormId = FormId(0x0000_0022);

/// What a critical effect did ([`Game::apply_crit_effect`]).
#[derive(Debug, Clone, PartialEq)]
pub enum CritEffect {
    /// Its effects started (their ids).
    Applied(Vec<u32>),
    /// An On Death effect on a hit that did not kill.
    NotKilled,
    /// The target was already dead, cannot be harmed, or is the player.
    NotApplied,
}

/// One reference's critical stage and pile link, for co-op ([`Game::critical_marks`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CriticalMark {
    pub reference: FormId,
    /// Its SetCriticalStage code (0: none).
    pub stage: u16,
    /// On a pile: the actor it came from.
    pub source: Option<FormId>,
}

/// What [`Game::follow_ash_pile`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PileLink {
    /// Linked (true), or already so (false).
    Linked(bool),
    /// The pile or its source is not in this world yet, or the pile is still deleted here.
    Wait,
    /// Not a pile link this world can hold; never asked again.
    Refused(&'static str),
}

impl Game<'_> {
    /// The pile base `AttachAshPile type` places: 2 the goo pile, anything else the ash
    /// pile [documented: GECK wiki AttachAshPile, 1 normal ash pile, 2 plasma goo pile;
    /// hypothesis: other numbers give the ash pile].
    pub fn ash_pile_base(&self, kind: i64) -> FormId {
        let (edid, id) = if kind == 2 { ("defaultashpile2", GOO_PILE) } else { ("defaultashpile1", ASH_PILE) };
        self.data.edids.get(edid).copied().unwrap_or(id)
    }

    /// `actor.AttachAshPile [type]`: the pile is placed where the actor is, turned as it
    /// is (upright, its heading), and linked to it both ways (`RefExtra::ash_pile`,
    /// `ash_pile_source`) [documented: GECK wiki AttachAshPile "attaches an ash pile to
    /// the calling reference"; JIP's GetAshPileSource returns the actor a pile came from;
    /// hypothesis: the place and the angles]. An actor that has a pile gets no second one
    /// [hypothesis]. When the player killed the actor, Disintegrations counts one
    /// [hypothesis: the statistic's name; misc-stats.md]. Returns the pile.
    pub fn attach_ash_pile(&mut self, actor: FormId, kind: i64) -> Result<FormId, String> {
        let base = self.ash_pile_base(kind);
        self.attach_ash_pile_of(actor, base)
    }

    /// [`Game::attach_ash_pile`] with the pile activator `base` (JIP's AttachAshPileEx,
    /// `crate::nvse_ttw`).
    pub fn attach_ash_pile_of(&mut self, actor: FormId, base: FormId) -> Result<FormId, String> {
        if let Some(p) = self.extra.get(&actor).and_then(|e| e.ash_pile) {
            return Ok(p);
        }
        let s = self.world.get(actor).map_err(|e| e.to_string())?;
        let (cell, pos, rot) = (s.cell, s.pos, [0.0, 0.0, s.rot[2]]);
        let pile = self.create_at(base, cell, pos, rot)?;
        // The player's tweak sizes the pile to the actor [design: docs/design/tweaks.md].
        if self.tweaks.scale_ash_piles {
            let scale = crate::functions::objects::scale_of(self, actor).clamp(0.5, 2.0) as f32;
            if (scale - 1.0).abs() > 1e-3 {
                if let Ok(s) = self.world.get(pile) {
                    s.scale = Some(scale);
                }
            }
        }
        self.extra.entry(actor).or_default().ash_pile = Some(pile);
        self.extra.entry(pile).or_default().ash_pile_source = Some(actor);
        let by_player = self.extra.get(&actor).is_some_and(|e| e.killer == Some(FormId::PLAYER_REF));
        if by_player {
            self.count_stat(crate::misc_stats::DISINTEGRATIONS, 1.0);
        }
        tracing::info!("ash pile: {pile} ({}) replaces the body of {actor} at [{:.0}, {:.0}, {:.0}]", self.data.name(base), pos[0], pos[1], pos[2]);
        Ok(pile)
    }

    /// The actor a pile came from (JIP's GetAshPileSource): activating the pile searches
    /// that actor's inventory.
    pub fn ash_pile_source(&self, pile: FormId) -> Option<FormId> {
        self.extra.get(&pile).and_then(|e| e.ash_pile_source)
    }

    /// A weapon's critical effect `spell` on the one a critical hit struck, after the
    /// hit's damage: with On Death (`on_death`) only when the hit killed (`died`), else on
    /// every critical hit [documented: GECK wiki Weapons, "Crit Effect: The Actor Effect
    /// that is applied to the target on a critical hit … On Death: If checked, the
    /// Critical Effect is only applied when the target is killed"]. An effect for a
    /// living target is not given to a corpse, and the player takes none
    /// [hypothesis: the player's death camera has no culled body; ash-piles.md §1].
    pub fn apply_crit_effect(&mut self, target: FormId, spell: FormId, on_death: bool, died: bool, caster: Option<FormId>) -> CritEffect {
        if target == FormId::PLAYER_REF || self.is_immune(target) {
            return CritEffect::NotApplied;
        }
        if on_death && !died {
            return CritEffect::NotKilled;
        }
        if !on_death && self.is_dead(target) && !died {
            return CritEffect::NotApplied;
        }
        CritEffect::Applied(self.apply_magic_item(target, spell, caster, false))
    }

    /// Co-op host: every reference this world holds a critical stage or an ash pile link
    /// for, as [`CriticalMark`]s, for the guests (`nvf_coop::repl::Value::Critical`,
    /// `Value::Pile`). The stage is the host's own; the link is one-way (pile to source).
    pub fn critical_marks(&mut self) -> Vec<CriticalMark> {
        self.extra.refresh_index();
        self.extra.index.critical.iter().map(|&reference| {
            let e = &self.extra[&reference];
            CriticalMark { reference, stage: e.critical_stage, source: e.ash_pile_source }
        }).collect()
    }

    /// A script and a co-op update cross the same visibility boundaries.
    pub(crate) fn change_critical_stage(&mut self, actor: FormId, stage: u16) -> bool {
        let previous = self.extra.get(&actor).map_or(0, |e| e.critical_stage);
        if previous == stage {
            return false;
        }
        self.extra.entry(actor).or_default().critical_stage = stage;
        if crate::functions::critical_stage_culls(previous) != crate::functions::critical_stage_culls(stage) {
            self.script_looks.critical_changed.push(actor);
        }
        true
    }

    /// Co-op guest: the host put `actor` in critical `stage` (SetCriticalStage there). The
    /// stage is kept as a script's SetCriticalStage keeps it, so the ends cull the body
    /// here too (`Game::culled`) and `script_looks.critical_changed` names it for the
    /// engine to hide or draw again. Back to none (the host resurrected the actor) takes
    /// its pile link away as `ResurrectActor` does, and stops the stage's shaders even when
    /// the stage itself never got here. Whether the stage changed.
    pub fn follow_critical_stage(&mut self, actor: FormId, stage: u16) -> bool {
        if stage == 0 {
            self.script_looks.stop_all(actor);
        }
        if !self.change_critical_stage(actor, stage) {
            return false;
        }
        if stage == 0 {
            self.remove_ash_pile(actor);
        }
        true
    }

    /// Co-op guest: the host's stream starts again, and it tells only what holds in its
    /// world now, not what no longer does (it loaded a save from before a kill). So every
    /// critical stage and pile here goes first: the bodies are drawn, their shaders stop and
    /// their piles are taken away, until the host tells them again. This game's own save may
    /// have brought some of them; the world shown is the host's all the same. References
    /// numbered from `own` up are this game's own and stay. The references changed.
    pub fn put_back_critical_marks(&mut self, own: FormId) -> Vec<FormId> {
        let marks: Vec<CriticalMark> = self.critical_marks().into_iter().filter(|m| m.reference < own).collect();
        for m in &marks {
            if m.stage != 0 {
                // Clear the stage here. Only the pile's own entry below can authorize deletion.
                self.script_looks.stop_all(m.reference);
                self.change_critical_stage(m.reference, 0);
            }
            // This includes a pile whose actor was in no stage.
            if self.ash_pile_source(m.reference).is_some() {
                if let Some(e) = m.source.and_then(|s| self.extra.get_mut(&s)).filter(|e| e.ash_pile == Some(m.reference)) {
                    e.ash_pile = None;
                }
                self.extra.entry(m.reference).or_default().ash_pile_source = None;
                let _ = self.world.set_deleted(m.reference, true);
            }
        }
        marks.into_iter().map(|m| m.reference).collect()
    }

    /// Co-op guest: the host says `pile` is the ash or goo pile of `source`. Both must be
    /// in this world, under the host's numbers, and the pile a created reference of an
    /// activator (any: JIP's AttachAshPileEx names its own); then the two are linked both ways as `attach_ash_pile` links them, so
    /// activating the pile searches `source`'s body (`ash_pile_source`) here as on the host.
    /// [`PileLink::Wait`]: one of them is not made here yet (the host's reference arrives
    /// in its own time); ask again.
    pub fn follow_ash_pile(&mut self, pile: FormId, source: FormId) -> PileLink {
        if pile == source || !pile.is_dynamic() {
            return PileLink::Refused("a pile is a created reference other than its source");
        }
        let Some(state) = self.world.peek(pile) else { return PileLink::Wait };
        // Taken away here ([`Game::put_back_critical_marks`]) and not brought back yet: the
        // host's word that it is there comes with its place, on another item.
        if state.deleted() {
            return PileLink::Wait;
        }
        let base = state.base;
        if self.world.peek(source).is_none() && self.world.placed.get(source).is_none() {
            return PileLink::Wait;
        }
        if !self.world.forms.get(base).is_some_and(|b| matches!(b.data, fnv_sim::forms::BaseData::Activator)) {
            return PileLink::Refused("the reference is no activator here");
        }
        if self.extra.get(&pile).and_then(|e| e.ash_pile_source) == Some(source) && self.extra.get(&source).and_then(|e| e.ash_pile) == Some(pile) {
            return PileLink::Linked(false);
        }
        self.extra.entry(pile).or_default().ash_pile_source = Some(source);
        self.extra.entry(source).or_default().ash_pile = Some(pile);
        PileLink::Linked(true)
    }

    /// Co-op guest: the host gave the number of created reference `id` to another reference
    /// (its game loaded a save and numbers what it creates from there again). What this game
    /// has under it goes whole, its pile links from both ends too, so the host's can be made
    /// (`World::place_as`). Whether there was one.
    pub fn free_created_number(&mut self, id: FormId) -> bool {
        if !self.world.remove_created(id) {
            return false;
        }
        if let Some(e) = self.extra.remove(&id) {
            if let Some(source) = e.ash_pile_source.and_then(|s| self.extra.get_mut(&s)).filter(|s| s.ash_pile == Some(id)) {
                source.ash_pile = None;
            }
            if let Some(pile) = e.ash_pile.and_then(|p| self.extra.get_mut(&p)).filter(|p| p.ash_pile_source == Some(id)) {
                pile.ash_pile_source = None;
            }
        }
        self.instances.remove(&crate::game::InstKey::Ref { reference: id });
        self.script_looks.stop_all(id);
        self.moved.remove(&id);
        true
    }

    /// ResurrectActor of an actor that left a pile, or its cell's reset bringing it back:
    /// the pile is removed, and no longer leads to the living actor's inventory
    /// [hypothesis] (#7044).
    pub(crate) fn remove_ash_pile(&mut self, actor: FormId) {
        let Some(pile) = self.extra.get_mut(&actor).and_then(|e| e.ash_pile.take()) else { return };
        let _ = self.world.set_deleted(pile, true);
        if let Some(e) = self.extra.get_mut(&pile) {
            e.ash_pile_source = None;
        }
        tracing::info!("ash pile: {pile} removed, {actor} is alive again");
    }
}
