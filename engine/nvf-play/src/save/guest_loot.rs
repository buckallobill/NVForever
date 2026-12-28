//! What a co-op guest took from placed loot, kept with its save (#6098,
//! docs/design/coop-save.md §5). A guest's save is its own game with the character as it is
//! now, so what it took beside a host would lie there again at its next visit. The takes are
//! kept beside that game, by host, and taken out again when it is back with that host.
use super::{EngineSnapshot, Solo, SoloBase};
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

// [design] Per character, then per host. Reject new entries at capacity without
// evicting another visit. Counts leave headroom for later inventory operations.
const HOSTS: usize = 32;
const REFS: usize = 2048;
const ROWS: usize = 4096;
const MAX_COUNT: i32 = 1_000_000;

type Counts = BTreeMap<FormId, i32>;

fn persistent(item: FormId) -> bool {
    !item.is_dynamic() && !fnv_game::ext_state::nvse_data::is_clone_alias(item)
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Takes {
    loose: BTreeSet<FormId>,
    containers: BTreeMap<FormId, Looted>,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Looted {
    // None until the first host clock after an early take.
    day: Option<f32>,
    // Absent for stable rolls. An empty map explicitly replaces a fresh roll.
    #[serde(skip_serializing_if = "Option::is_none")]
    left: Option<Counts>,
    // A quest flag set during the visit need not be set in the frozen game.
    // None keeps that form available even when the flag has gone.
    least: BTreeMap<FormId, Option<i32>>,
}

impl Looted {
    fn rows(&self) -> usize {
        self.least.len() + self.left.as_ref().map_or(0, Counts::len)
    }

    fn valid(&self, sim: &SimState) -> bool {
        let item = |id: FormId| persistent(id) && sim.forms.item(id).is_some();
        self.day.is_none_or(|d| d.is_finite() && d >= 0.0)
            && !self.least.is_empty()
            && self.least.iter().all(|(&id, n)| item(id) && n.is_none_or(|n| (0..=MAX_COUNT).contains(&n)))
            && self.left.iter().flatten().all(|(&id, n)| item(id) && (1..=MAX_COUNT).contains(n))
    }

    fn restore(&self, sim: &mut SimState, id: FormId, solo: &Solo) {
        if !container(sim, id) || !self.valid(sim) {
            warn!("guest loot: ignoring invalid container {id}");
            return;
        }
        let Ok(inv) = sim.world.inventory_mut(id) else { return };
        let mut next = inv.clone();
        let protect = |item| self.least.get(&item) == Some(&None) || recoverable(sim, item);
        if let Some(left) = self.left.as_ref().filter(|_| !solo.game.sim.refs.contains_key(&id)) {
            // Keep live units, runtime forms and uncarried quest gear. Change
            // only the difference, preserving extra data on surviving units.
            for (item, n) in next.free_iter().collect::<Vec<_>>() {
                let keep = left.get(&item).copied().unwrap_or(0);
                if n > keep && persistent(item) && !protect(item) && next.remove(item, n - keep) != n - keep {
                    return;
                }
            }
            for (&item, &n) in left {
                let add = n - next.free_count(item);
                if add > 0 {
                    if next.count(item).checked_add(add).is_none() {
                        return;
                    }
                    next.add(item, add);
                }
            }
        }
        for (&item, &limit) in &self.least {
            let n = next.free_count(item);
            if let Some(limit) = limit.filter(|_| !recoverable(sim, item)) {
                if n > limit && next.remove(item, n - limit) != n - limit {
                    return;
                }
            } else if next.count(item) == 0 {
                // Even a previously opened container can lack a scripted addition.
                next.add(item, 1);
            }
        }
        if let Ok(inv) = sim.world.inventory_mut(id) {
            *inv = next;
            if let Some(cell) = sim.refs.get(id).filter(|p| sim.world.container_respawns(p.base))
                .and_then(|p| p.cell).filter(|cell| solo.game.sim.detached_cells.contains_key(cell)) {
                sim.world.keep_guest_container(cell, id);
            }
        }
    }
}

fn recoverable(sim: &SimState, item: FormId) -> bool {
    (sim.world.is_quest_item(item) || sim.forms.is_quest_item(item) || sim.forms.get(item).is_some_and(|b| b.script.is_some()))
        && sim.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).is_none_or(|i| i.count(item) == 0)
}

/// A flag set beside the host can be the only sign this is quest gear.
fn temporary_quest(sim: &SimState, solo: &Solo, item: FormId) -> bool {
    sim.world.is_quest_item(item) && !sim.forms.is_quest_item(item) && solo.game.sim.quest_objects.get(&item) != Some(&true)
}

impl Takes {
    fn len(&self) -> usize {
        self.loose.len() + self.containers.len()
    }

    fn rows(&self) -> usize {
        self.containers.values().map(Looted::rows).sum()
    }

    fn room_for(&self, id: FormId, entry: &Looted) -> bool {
        let old = self.containers.get(&id);
        (old.is_some() || self.len() < REFS) && self.rows() - old.map_or(0, Looted::rows) + entry.rows() <= ROWS
    }

    fn record(&mut self, sim: &SimState, t: &ItemsTaken, solo: &Solo, day: Option<f32>) {
        let id = t.container;
        let old = self.containers.get(&id);
        let Some(inv) = sim.world.peek(id).and_then(|s| s.inventory.as_ref()) else { return };
        let mut entry = old.filter(|l| l.valid(sim)).cloned().unwrap_or_default();
        entry.day = day;
        entry.left = (!solo.game.sim.refs.contains_key(&id)).then(|| inv.free_iter().filter(|(item, _)| persistent(*item)).take(ROWS + 1).collect());
        for &(item, n) in &t.items {
            if entry.rows() > ROWS {
                break;
            }
            if n > 0 && persistent(item) {
                let left = (!temporary_quest(sim, solo, item)).then(|| inv.free_count(item));
                entry.least.entry(item).and_modify(|v| *v = (*v).min(left)).or_insert(left);
            }
        }
        if !self.room_for(id, &entry) || !entry.valid(sim) {
            warn!("guest loot: invalid or oversized take from {id}, keeping prior history");
            return;
        }
        // A second notice of the same remainder must not postpone a refill.
        if old.is_some_and(|l| l.least == entry.least && l.left == entry.left) {
            return;
        }
        self.containers.insert(id, entry);
    }
}

#[derive(Resource, Default, serde::Serialize, serde::Deserialize)]
pub struct GuestLoot {
    // The host can disconnect before the leave autosave.
    #[serde(skip)]
    last_private_host: Option<String>,
    visits: BTreeMap<String, Takes>,
    #[serde(skip)]
    private: Option<bool>,
    #[serde(skip)]
    awaiting_clock: bool,
    #[serde(skip)]
    submitted: BTreeSet<u32>,
    // Receipts already seen with sharing off, before the lobby turns it on.
    #[serde(skip)]
    closing: BTreeSet<u32>,
}

impl GuestLoot {
    fn forget_refills(&mut self, ids: BTreeSet<FormId>) {
        if ids.is_empty() {
            return;
        }
        let Some(host) = self.last_private_host.as_deref() else { return };
        if let Some(takes) = self.visits.get_mut(host) {
            takes.containers.retain(|id, _| !ids.contains(id));
            if takes.len() == 0 {
                self.visits.remove(host);
            }
        }
    }

    /// The earlier shared-loot reader already claimed this receipt.
    pub fn submitted_pickup(&mut self, reference: u32) {
        self.submitted.insert(reference);
    }

    /// Only takes the guest handled privately before this frame's lobby update.
    pub fn closing_pickups(&mut self, ids: impl Iterator<Item = u32>) {
        self.closing.extend(ids);
    }

    pub(super) fn save(&self, engine: &mut EngineSnapshot) {
        if !self.visits.is_empty() {
            engine.extra.insert(KEY.into(), serde_json::json!(self));
            if self.private == Some(true) {
                let loose: usize = self.visits.values().map(|t| t.loose.len()).sum();
                let containers: usize = self.visits.values().map(|t| t.containers.len()).sum();
                info!("save: private guest loot across visits: loose={loose}, containers={containers}");
            }
        }
    }

    pub(super) fn load(engine: &EngineSnapshot) -> Self {
        let Some(v) = engine.extra.get(KEY) else { return Self::default() };
        Self::decode(v).unwrap_or_else(|| {
            warn!("guest loot: invalid or oversized history");
            Self::default()
        })
    }

    fn decode(value: &serde_json::Value) -> Option<Self> {
        use serde::Deserialize;
        let visits = value.get("visits")?.as_object()?;
        if visits.len() > HOSTS {
            return None;
        }
        let mut loot = Self::default();
        for (host, visit) in visits {
            let loose = visit.get("loose")?;
            let containers = visit.get("containers")?.as_object()?;
            if host.len() > 64 || loose.as_array()?.len() + containers.len() > REFS {
                return None;
            }
            let mut takes = Takes { loose: BTreeSet::deserialize(loose).ok()?, ..Takes::default() };
            let mut rows = 0;
            for (key, value) in containers {
                // Count even the rows of a container we cannot read.
                for name in ["least", "left"] {
                    rows += value.get(name).and_then(serde_json::Value::as_object).map_or(0, |m| m.len());
                }
                if rows > ROWS {
                    return None;
                }
                match (key.parse::<FormId>(), Looted::deserialize(value)) {
                    (Ok(id), Ok(entry)) => {
                        takes.containers.insert(id, entry);
                    }
                    _ => warn!("guest loot: ignoring malformed container"),
                }
            }
            if takes.len() != 0 {
                loot.visits.insert(host.clone(), takes);
            }
        }
        Some(loot)
    }

    fn visit(&mut self, host: &str) -> Option<&mut Takes> {
        if host.len() > 64 || (self.visits.len() >= HOSTS && !self.visits.contains_key(host)) {
            warn!("guest loot: host limit reached, keeping prior history");
            return None;
        }
        Some(self.visits.entry(host.to_owned()).or_default())
    }

    fn restore(&mut self, host: &str, solo: &Solo, sim: &mut SimState, day: Option<f32>, changed: &mut MessageWriter<RefChanged>) {
        let Some(takes) = self.visits.get_mut(host) else { return };
        for &id in &takes.loose {
            if placed_item(sim, id) && sim.refs.get(id).is_some_and(|p| !recoverable(sim, p.base))
                && !sim.world.peek(id).is_some_and(|s| s.deleted()) && sim.world.set_deleted(id, true).is_ok()
            {
                changed.write(RefChanged::restored(id.0));
            }
        }
        // Expiry lifts the cap. Only the simulation resets a cell.
        takes.containers.retain(|&id, l| !l.day.zip(day).is_some_and(|(then, now)| expired(sim, id, then, now)));
        for (&id, l) in &takes.containers {
            l.restore(sim, id, solo);
        }
    }
}

/// [design] A late flag protects the source for later saves of this visit
/// too, just like a flag present when the pickup was first recorded.
pub(super) fn protect_visit(world: &mut World) {
    if !world.contains_resource::<GuestLoot>() {
        return;
    }
    world.resource_scope(|world, mut loot: Mut<GuestLoot>| {
        // SaveGame handlers ran after the frame's normal pickup reader.
        if loot.private == Some(true) {
            if let Some(mut sim) = world.get_resource_mut::<SimState>() {
                loot.forget_refills(sim.world.guest_refills(true));
            }
        }
        let Some(solo) = world.get_resource::<SoloBase>().and_then(|s| s.0.as_deref()) else { return };
        let Some(sim) = world.get_resource::<SimState>() else { return };
        let GuestLoot { last_private_host, visits, .. } = &mut *loot;
        let Some(takes) = last_private_host.as_deref().and_then(|host| visits.get_mut(host)) else { return };
        takes.loose.retain(|&id| !sim.refs.get(id).is_some_and(|p| temporary_quest(sim, solo, p.base)));
        for entry in takes.containers.values_mut() {
            for (&item, limit) in &mut entry.least {
                if temporary_quest(sim, solo, item) {
                    *limit = None;
                }
            }
        }
    });
}

fn placed_item(sim: &SimState, id: FormId) -> bool {
    !id.is_dynamic() && sim.refs.get(id).is_some_and(|p| sim.forms.item(p.base).is_some()) && !sim.world.peek(id).is_some_and(|s| s.player_drop)
}

fn container(sim: &SimState, id: FormId) -> bool {
    !id.is_dynamic() && sim.refs.get(id).and_then(|p| sim.forms.get(p.base)).is_some_and(|b| matches!(&b.data, BaseData::Container(_)))
}

/// Expiry only lifts the saved limit. Normal cell attachment handles refill.
fn expired(sim: &SimState, id: FormId, day: f32, now: f32) -> bool {
    let Some(p) = sim.refs.get(id) else { return false };
    sim.world.container_respawns(p.base) && !p.cell.is_some_and(|c| sim.world.cell_never_resets(c)) && reset_due(day, now, sim.world.respawn_hours())
}

fn reset_due(day: f32, now: f32, hours: f32) -> bool {
    (f64::from(now) - f64::from(day)) * 24.0 + 1e-3 >= f64::from(hours)
}

/// A guest with the host's Shared loot off: its takes from the last visits are taken out of its
/// world once, and what it takes now is noted. Waits for this game to be kept as the guest's
/// own (its world is not to change before), for the host's word on Shared loot (the default
/// shown until then is off too). The clock is needed only for expiry.
pub fn remember_guest_loot(
    progress: Res<CoopProgress>,
    solo: Option<Res<SoloBase>>,
    lobby: Option<Res<LobbySettings>>,
    sim: Option<ResMut<SimState>>,
    mut loot: ResMut<GuestLoot>,
    mut changes: ParamSet<(MessageReader<RefChanged>, MessageWriter<RefChanged>)>,
    mut taken: MessageReader<ItemsTaken>,
) {
    let submitted = std::mem::take(&mut loot.submitted);
    let closing = std::mem::take(&mut loot.closing);
    let mode = lobby.as_deref().and_then(LobbySettings::host).and_then(|rows| rows.get("shared-loot")).map(String::as_str);
    let host = progress.host_key.as_deref().or(progress.loot_peer.as_deref()).unwrap_or("direct");
    let base = solo.as_deref().and_then(|s| s.0.as_deref()).filter(|_| progress.role == Role::Guest && sim.is_some());
    let first = loot.private.is_none();
    let mut sim = sim;
    // Sharing off after a shared start keeps the current copy (coop-social.md).
    let private = base.and_then(|_| match mode {
        Some("0") => Some(true),
        Some("1") => Some(false),
        _ => loot.private,
    });
    let finishing = loot.private == Some(true) && private == Some(false) && !closing.is_empty();
    if loot.private != private {
        if loot.private == Some(true) {
            if let Some(sim) = sim.as_deref_mut() {
                loot.forget_refills(sim.world.guest_refills(false));
            }
        }
        loot.private = private;
    }
    let Some((base, mut sim)) = base.filter(|_| private == Some(true) || finishing).zip(sim) else {
        changes.p0().clear();
        taken.clear();
        return;
    };
    if loot.last_private_host.as_deref() != Some(host) {
        loot.last_private_host = Some(host.to_owned());
    }
    // Read the IDs where the simulation actually removed the inventories.
    // A take from a new roll in this frame starts a new history.
    let sim = &mut *sim;
    if !finishing {
        loot.forget_refills(sim.world.guest_refills(true));
    }
    // A delayed clock must never trigger a second restore over this visit's edits.
    let day = if progress.host_clock && (first || loot.awaiting_clock || !taken.is_empty()) {
        sim.world.calendar().ok().map(|c| c.days_passed).filter(|d| d.is_finite() && *d >= 0.0)
    } else {
        None
    };
    if first {
        loot.restore(host, base, sim, day, &mut changes.p1());
    }
    if !finishing && (first || loot.awaiting_clock) {
        if let Some(now) = day {
            if let Some(takes) = loot.visits.get_mut(host) {
                for (&id, entry) in &mut takes.containers {
                    let date = *entry.day.get_or_insert(now);
                    sim.world.date_guest_container(id, Some(date));
                }
            }
        }
        loot.awaiting_clock = day.is_none();
    }
    let skip = |id: u32| submitted.contains(&id) || (finishing && !closing.contains(&id));
    for c in changes.p0().read() {
        if skip(c.form_id) {
            continue;
        }
        let id = FormId(c.form_id);
        if c.taker == Some(FormId::PLAYER_REF.0) && !c.restored && !c.bought && placed_item(sim, id) && sim.world.peek(id).is_some_and(|s| s.deleted()) {
            let Some(takes) = loot.visit(host) else { continue };
            if sim.refs.get(id).is_some_and(|p| temporary_quest(sim, base, p.base)) {
                takes.loose.remove(&id);
            } else if takes.len() < REFS {
                takes.loose.insert(id);
            } else if !takes.loose.contains(&id) {
                warn!("guest loot: reference limit reached, ignoring {id}");
            }
        }
    }
    for t in taken.read() {
        if skip(t.container.0) || !container(sim, t.container) || !t.items.iter().any(|&(item, n)| n > 0 && persistent(item)) {
            continue;
        }
        if let Some(takes) = loot.visit(host) {
            takes.record(sim, t, base, day);
            if let Some(entry) = takes.containers.get(&t.container).filter(|_| !finishing) {
                if let Some(cell) = sim.refs.get(t.container).and_then(|p| p.cell) {
                    sim.world.keep_guest_container(cell, t.container);
                }
                sim.world.date_guest_container(t.container, entry.day);
            }
        }
        loot.awaiting_clock |= day.is_none();
    }
    if loot.visits.get(host).is_some_and(|t| t.len() == 0) {
        loot.visits.remove(host);
    }
}

#[cfg(test)]
mod tests {
    use super::reset_due;

    #[test]
    fn full_history_keeps_prior_hosts_and_rejects_excess_on_load() {
        let mut loot = super::GuestLoot::default();
        for i in 0..super::HOSTS {
            loot.visit(&i.to_string()).unwrap().loose.insert(super::FormId(1));
        }
        assert!(loot.visit("extra").is_none());
        let mut engine = super::EngineSnapshot::default();
        loot.save(&mut engine);
        assert_eq!(super::GuestLoot::load(&engine).visits.len(), super::HOSTS);
        let mut extra = super::Takes::default();
        extra.loose.insert(super::FormId(2));
        loot.visits.insert("extra".into(), extra);
        loot.save(&mut engine);
        assert!(super::GuestLoot::load(&engine).visits.is_empty());
    }

    #[test]
    fn malformed_container_does_not_discard_other_takes_on_resave() {
        use super::{EngineSnapshot, GuestLoot, KEY};
        let mut engine = EngineSnapshot::default();
        let good = serde_json::json!({"day": 10.0, "least": {"0x00000030": 0}});
        let visit = serde_json::json!({"loose": ["0x00000041"], "containers": {"0x00000042": good}});
        let expected = serde_json::json!({"visits": {"peer": visit, "another": visit}});
        let mut damaged = expected.clone();
        damaged["visits"]["peer"]["containers"]["0x00000043"] = serde_json::json!({"least": {"0x00000030": 2147483648_u64}});
        engine.extra.insert(KEY.into(), damaged);
        let loaded = GuestLoot::load(&engine);
        let mut saved = EngineSnapshot::default();
        loaded.save(&mut saved);
        assert_eq!(saved.extra.get(KEY), Some(&expected));
        assert_eq!(serde_json::to_value(GuestLoot::load(&saved)).unwrap(), expected);
    }

    #[test]
    fn full_visit_allows_replacement_but_not_an_extra_reference_or_row() {
        use super::{EngineSnapshot, FormId, GuestLoot, Looted, REFS, ROWS};
        let mut loot = GuestLoot::default();
        let id = FormId(1);
        let entry = Looted { least: (1..=ROWS as u32).map(|i| (FormId(i), Some(0))).collect(), ..Looted::default() };
        let takes = loot.visit("peer").unwrap();
        takes.loose.extend((2..=REFS as u32).map(FormId));
        assert!(takes.room_for(id, &entry));
        takes.containers.insert(id, entry.clone());
        assert!(takes.room_for(id, &entry));
        assert!(!takes.room_for(FormId(9000), &Looted::default()));
        let mut bigger = entry.clone();
        bigger.least.insert(FormId(9000), Some(0));
        assert!(!takes.room_for(id, &bigger));
        let mut engine = EngineSnapshot::default();
        loot.save(&mut engine);
        let loaded = GuestLoot::load(&engine);
        assert_eq!(loaded.visits["peer"].len(), REFS);
        assert_eq!(loaded.visits["peer"].rows(), ROWS);
        loot.visit("peer").unwrap().containers.insert(id, bigger);
        loot.save(&mut engine);
        assert!(GuestLoot::load(&engine).visits.is_empty());
        let takes = loot.visit("peer").unwrap();
        takes.containers.insert(id, entry);
        takes.loose.insert(FormId(9000));
        loot.save(&mut engine);
        assert!(GuestLoot::load(&engine).visits.is_empty());
    }

    #[test]
    fn ceilings_expire_on_elapsed_host_time_but_not_on_rollback() {
        assert!(!reset_due(10.0, 10.5, 72.0));
        assert!(!reset_due(10.0, 12.9, 72.0));
        assert!(reset_due(10.0, 13.0, 72.0));
        assert!(!reset_due(10.0, 2.0, 72.0));
    }
}
