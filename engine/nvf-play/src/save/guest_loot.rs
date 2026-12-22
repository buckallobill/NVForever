//! What a co-op guest took from placed loot, kept with its save (#6098,
//! docs/design/coop-save.md §5). A guest's save is its own game with the character as it is
//! now, so what it took beside a host would lie there again at its next visit. The takes are
//! kept beside that game, by host, and taken out again when it is back with that host.
use super::{EngineSnapshot, SoloBase};
use crate::coop_progress::{CoopProgress, Role};
use crate::crime::ItemsTaken;
use crate::lobby_settings::LobbySettings;
use crate::sim::SimState;
use crate::RefChanged;
use bevy::prelude::*;
use fnv_sim::forms::BaseData;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

/// Its part of the engine's save ([`EngineSnapshot::extra`]).
pub(super) const KEY: &str = "guest_loot";

/// The takes beside one host. The FormIDs are map keys and list entries, so a save made with
/// another load order moves or drops them (`fnv_save::remap_json_with`).
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Takes {
    /// Items that lay in the world.
    loose: BTreeSet<FormId>,
    containers: BTreeMap<FormId, Looted>,
}

/// A container as the last take left it.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Looted {
    /// GameDaysPassed then (the host's clock).
    day: f32,
    /// All it held then.
    left: BTreeMap<FormId, i32>,
    /// The fewest left of each item taken, so an item put in and taken out again is no
    /// second take.
    least: BTreeMap<FormId, i32>,
}

#[derive(Resource, Default, serde::Serialize, serde::Deserialize)]
pub struct GuestLoot {
    /// By the host's key ([`CoopProgress::host_key`]); [`DIRECT`] for a join by address.
    visits: BTreeMap<String, Takes>,
    /// The hosts whose takes were taken out of this run's world already.
    #[serde(skip)]
    restored: BTreeSet<String>,
}

const DIRECT: &str = "direct";

impl GuestLoot {
    pub(super) fn save(&self, engine: &mut EngineSnapshot) {
        if !self.visits.is_empty() {
            engine.extra.insert(KEY.into(), serde_json::json!(self));
        }
    }

    pub(super) fn load(engine: &EngineSnapshot) -> Self {
        let Some(v) = engine.extra.get(KEY) else { return Self::default() };
        serde_json::from_value(v.clone()).unwrap_or_else(|e| {
            warn!("guest loot: the save's takes cannot be read ({e}): none kept");
            Self::default()
        })
    }

    /// Take what this player took beside `host` out of its world again, once a run.
    fn restore(&mut self, host: &str, sim: &mut SimState, changed: &mut MessageWriter<RefChanged>) {
        if !self.restored.insert(host.to_owned()) {
            return;
        }
        let Some(takes) = self.visits.get_mut(host) else { return };
        for &id in &takes.loose {
            if placed_item(sim, id) && !sim.world.peek(id).is_some_and(|s| s.deleted()) && sim.world.set_deleted(id, true).is_ok() {
                changed.write(RefChanged::restored(id.0));
                info!("guest loot: {id} stays taken");
            }
        }
        // One that has respawned since is full again.
        takes.containers.retain(|&id, l| !respawned(sim, id, l.day));
        for (&id, l) in &takes.containers {
            let Some(p) = sim.refs.get(id).filter(|_| container(sim, id)) else { continue };
            // Its cell's reset clock in this player's own game may be older than the visit.
            if let Some(cell) = p.cell.filter(|&c| sim.world.detached_since(c).is_some_and(|d| d < l.day)) {
                sim.world.set_cell_detached_at(cell, l.day);
            }
            if sim.world.peek(id).is_some() {
                // This player's own game has rolled its contents, the same at every visit.
                for (&item, &least) in &l.least {
                    let more = sim.world.item_count(id, item).unwrap_or(0) - least;
                    if more > 0 {
                        let _ = sim.world.remove_item(id, item, more);
                    }
                }
            } else if sim.world.get(id).is_ok() {
                // Rolled anew here, it would hold other loot: it is as it was left.
                for (item, n) in contents(sim, id) {
                    let _ = sim.world.remove_item(id, item, n);
                }
                for (&item, &n) in &l.left {
                    let _ = sim.world.add_item(id, item, n);
                }
            }
            info!("guest loot: {id} stays looted, {} kind(s) of item left", contents(sim, id).len());
        }
    }
}

fn placed_item(sim: &SimState, id: FormId) -> bool {
    !id.is_dynamic() && sim.refs.get(id).is_some_and(|p| sim.forms.item(p.base).is_some()) && !sim.world.peek(id).is_some_and(|s| s.player_drop)
}

fn container(sim: &SimState, id: FormId) -> bool {
    !id.is_dynamic() && sim.refs.get(id).and_then(|p| sim.forms.get(p.base)).is_some_and(|b| matches!(&b.data, BaseData::Container(_)))
}

/// What a container holds, by item.
fn contents(sim: &SimState, id: FormId) -> BTreeMap<FormId, i32> {
    sim.world.peek(id).and_then(|s| s.inventory.as_ref()).map(|i| i.free_iter().filter(|&(item, n)| n > 0 && !item.is_dynamic()).collect()).unwrap_or_default()
}

/// Whether a container last taken from on `day` has respawned since: its base respawns, its
/// cell's zone lets it, and the cell reset time has gone by [design: counted from the take, not
/// from when the cell was left].
fn respawned(sim: &SimState, id: FormId, day: f32) -> bool {
    let (Some(p), Ok(now)) = (sim.refs.get(id), sim.world.calendar()) else { return false };
    sim.world.container_respawns(p.base) && !p.cell.is_some_and(|c| sim.world.cell_never_resets(c)) && reset_due(day, now.days_passed, sim.world.respawn_hours())
}

fn reset_due(day: f32, now: f32, hours: f32) -> bool {
    (f64::from(now) - f64::from(day)) * 24.0 + 1e-3 >= f64::from(hours)
}

/// A guest with the host's Shared loot off: its takes from the last visits are taken out of its
/// world once, and what it takes now is noted. Waits for this game to be kept as the guest's
/// own (its world is not to change before), for the host's word on Shared loot (the default
/// shown until then is off too) and for the host's clock.
pub fn remember_guest_loot(
    progress: Res<CoopProgress>,
    solo: Option<Res<SoloBase>>,
    lobby: Option<Res<LobbySettings>>,
    sim: Option<ResMut<SimState>>,
    mut loot: ResMut<GuestLoot>,
    mut changes: ParamSet<(MessageReader<RefChanged>, MessageWriter<RefChanged>)>,
    mut taken: MessageReader<ItemsTaken>,
) {
    let own_loot = lobby.as_deref().and_then(LobbySettings::host).and_then(|rows| rows.get("shared-loot")).is_some_and(|v| v == "0");
    let visiting = progress.role == Role::Guest && progress.host_clock && solo.is_some() && own_loot;
    let Some(mut sim) = sim.filter(|_| visiting) else {
        changes.p0().clear();
        taken.clear();
        return;
    };
    let host = progress.host_key.as_deref().unwrap_or(DIRECT);
    loot.restore(host, &mut sim, &mut changes.p1());
    for c in changes.p0().read() {
        let id = FormId(c.form_id);
        if c.taker == Some(FormId::PLAYER_REF.0) && !c.restored && !c.bought && placed_item(&sim, id) && sim.world.peek(id).is_some_and(|s| s.deleted()) {
            loot.visits.entry(host.to_owned()).or_default().loose.insert(id);
        }
    }
    for t in taken.read().filter(|t| container(&sim, t.container)) {
        let l = loot.visits.entry(host.to_owned()).or_default().containers.entry(t.container).or_default();
        if respawned(&sim, t.container, l.day) {
            *l = Looted::default();
        }
        l.day = sim.world.calendar().map_or(0.0, |c| c.days_passed);
        l.left = contents(&sim, t.container);
        for &(item, _) in t.items.iter().filter(|(item, n)| *n > 0 && !item.is_dynamic()) {
            let left = l.left.get(&item).copied().unwrap_or(0);
            l.least.entry(item).and_modify(|n| *n = (*n).min(left)).or_insert(left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::reset_due;

    /// A looted container is full again once the cell reset time has gone by since, never
    /// for a host's clock that went back (an earlier save loaded).
    #[test]
    fn a_looted_container_respawns_after_the_cell_reset_time() {
        assert!(!reset_due(10.0, 10.5, 72.0));
        assert!(!reset_due(10.0, 12.9, 72.0));
        assert!(reset_due(10.0, 13.0, 72.0));
        assert!(!reset_due(10.0, 2.0, 72.0));
    }
}
