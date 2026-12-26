//! Destruction stages in co-op (#5574, docs/spec-notes/destruction-stages.md §5): the host's
//! world alone damages the destructibles (cars, barrels, gas clouds), and a guest's game
//! holds the stage the host's object has reached.
//!
//! Only the stage goes, never the damage: a burning car's damage grows every frame, while
//! everything a guest shows (the replacement model, the model's damage nodes, the collision)
//! depends on the stage alone. The guest keeps the least damage that makes that stage, so
//! every reader of the stage answers as in the host's game.
use std::collections::{BTreeMap, BTreeSet};

use fnv_sim::FormId;

use crate::combat::{destruction_damage_threshold, DestructionChange};
use crate::functions::objects::{destruction_stage, script_destruction_stage};
use crate::game::Game;

impl Game<'_> {
    /// A destructible object, not an actor: a creature with destruction data goes by its
    /// death (`crate::turret_death`).
    fn is_destructible_object(&self, r: FormId) -> bool {
        crate::functions::base_of(self, r).is_some_and(|b| self.destruction(b).is_some() && !self.data.actors.contains_key(&b))
    }

    /// The destructible objects damaged now, each with its stage as GetDestructionStage
    /// counts it (0: damaged above every stage). A co-op host reads it each tick.
    pub fn destruction_stages(&mut self) -> BTreeMap<FormId, i32> {
        self.extra.refresh_index();
        let game = &*self;
        game.extra.index.damaged.iter().filter(|&&r| game.is_destructible_object(r)).map(|&r| (r, script_destruction_stage(game, r))).filter(|(_, stage)| *stage >= 0).collect()
    }

    /// A co-op guest takes the host's word on how far `r` is destroyed: `stage` as
    /// [`Game::destruction_stages`] gives it, -1 for whole. No block runs and nothing
    /// explodes: the host's world has done both, and sends the blast. With `fresh` (it
    /// happened just now) the debris of the stages passed is left in
    /// [`Game::destruction_changes`] for the engine to throw. The destroyed flag and a
    /// stage's Disable come from the host by themselves. Returns whether the stage changed.
    pub fn follow_destruction_stage(&mut self, r: FormId, stage: i32, fresh: bool) -> bool {
        if !self.is_destructible_object(r) {
            return false;
        }
        let Some(def) = self.ref_destruction(r).cloned() else { return false };
        let (was, before) = (script_destruction_stage(self, r), destruction_stage(self, r));
        let health = f64::from(def.health.max(0));
        let at = def.stages.iter().find(|s| i32::from(s.index) + 1 == stage);
        if stage > 0 && at.is_none() {
            // Not a stage this game's records have.
            return false;
        }
        let damage = (stage >= 0).then(|| at.map_or(0.0, |s| destruction_damage_threshold(health, s.health_percent)));
        let burning = at.filter(|s| s.self_damage_per_second > 0 && damage.is_some_and(|d| d < health)).map(|s| f64::from(s.self_damage_per_second));
        let same = self.extra.get(&r).map_or((None, None), |e| (e.damage, e.burning)) == (damage, burning);
        if !same {
            let e = self.extra.entry(r).or_default();
            (e.damage, e.burning) = (damage, burning);
        }
        let after = destruction_stage(self, r);
        if fresh && after > before {
            let debris = def.stages.iter().filter(|s| i32::from(s.index) > before && i32::from(s.index) <= after).filter_map(|s| s.debris.filter(|_| s.debris_count > 0).map(|d| (d, s.debris_count))).collect();
            self.destruction_changes.push((r, DestructionChange { before, after, debris, ..DestructionChange::default() }));
        }
        script_destruction_stage(self, r) != was
    }

    /// A guest forgets the host's stages and destroyed flags below its own number range
    /// (its own save's, or an earlier save's of the host): the host tells the ones of its
    /// world, all of the destroyed ones wherever they are, so one it does not tell is not
    /// destroyed there. A gas cloud left destroyed here could never be set alight again.
    /// Returns the references that were not whole.
    pub fn forget_destruction(&mut self, own: FormId) -> Vec<FormId> {
        let mut held: BTreeSet<FormId> = self.destruction_stages().into_keys().filter(|&r| r < own).collect();
        for &r in &held {
            self.follow_destruction_stage(r, -1, false);
        }
        for r in self.destroyed_refs().into_iter().filter(|&r| r < own) {
            self.follow_host_destroyed(r, false);
            held.insert(r);
        }
        held.into_iter().collect()
    }
}
