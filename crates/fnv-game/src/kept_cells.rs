//! The cells kept after the player left them, and which references have had their OnLoad
//! (docs/spec-notes/scripts.md §7.2.1, #10169).
//!
//! A cell that is left stays in a buffer. Coming back to it while it is there runs no
//! OnLoad; a cell read again runs it on every scripted reference in it [observed: observer
//! captures p101a-p101e, p103a-p103d, p104a and p104b, base game, exterior cell buffer 36,
//! interior buffer 3, grid 5; travel by `coc` and `cow`, not through a door].
//!
//! What the buffer keeps: a count of cells, not those within a distance [observed: p101c,
//! p103a, p103b, p104a, p104b]. Outdoors `uExterior Cell Buffer` cells, the attached ones
//! counted in, so 11 beside a grid of 25 [hypothesis: 11 follows from the INI value; 10 or
//! 11 fit the readings]; indoors `uInterior Cell Buffer`, the current room counted in
//! [hypothesis]. The least recently left goes first, in FormID order among those left in
//! one step [design: that order is not known]. An interior pushes no exterior cell out,
//! nor the other way round.
//!
//! The attached cells are those scripts and actors run in (`Game::own_cells`, the 5 × 5
//! round the player's or its room), not those drawn or in the physics world, which can be
//! more or fewer. A co-op guest's cells are attached too, but take no room.
//!
//! Not saved: a loaded game starts with nothing kept.

use crate::game::{event, Game};
use fnv_sim::FormId;
use std::collections::BTreeSet;

/// `uExterior Cell Buffer` [observed: Fallout_default.ini].
pub const EXTERIOR_CELLS: usize = 36;
/// `uInterior Cell Buffer` [observed: Fallout_default.ini].
pub const INTERIOR_CELLS: usize = 3;

#[derive(Debug, Clone, Default)]
pub struct KeptCells {
    /// Left and still in memory, the least recently left first.
    exterior: Vec<FormId>,
    interior: Vec<FormId>,
    /// References of the attached and the kept cells whose 3D has loaded since their cell
    /// was read: they had their OnLoad (or have none).
    told: BTreeSet<FormId>,
}

/// How many of the `kept` cells of one kind go, from the front of the list, when the buffer
/// holds `size` with the `attached` ones.
fn too_many(kept: usize, attached: usize, size: usize) -> usize {
    kept.saturating_sub(size.saturating_sub(attached))
}

impl KeptCells {
    fn holds(&self, cell: FormId) -> bool {
        self.exterior.contains(&cell) || self.interior.contains(&cell)
    }

    fn forget(&mut self, cells: &[FormId]) {
        self.exterior.retain(|c| !cells.contains(c));
        self.interior.retain(|c| !cells.contains(c));
    }

    /// `r` runs its OnLoad now.
    pub(crate) fn tell(&mut self, r: FormId) {
        self.told.insert(r);
    }

    /// `r` was enabled, or put in the world: its 3D is still to load.
    pub(crate) fn untell(&mut self, r: FormId) {
        self.told.remove(&r);
    }

    pub(crate) fn was_told(&self, r: FormId) -> bool {
        self.told.contains(&r)
    }
}

impl Game<'_> {
    /// The cells left and still kept.
    pub fn kept_cells(&self) -> impl Iterator<Item = FormId> + '_ {
        self.kept.exterior.iter().chain(&self.kept.interior).copied()
    }

    /// The buffers' sizes: the INI's, else its defaults.
    fn buffer_sizes(&mut self) -> (usize, usize) {
        let ini = self.ini.values(&self.data.ini_texts);
        let size = |key: &str, default| ini.get(key).and_then(|v| v.parse::<usize>().ok()).unwrap_or(default);
        (size("uexterior cell buffer:general", EXTERIOR_CELLS), size("uinterior cell buffer:general", INTERIOR_CELLS))
    }

    /// The references of the cells `left` whose 3D was loaded there: all but the disabled
    /// actors and those whose OnLoad still waits for the next frame. Asked while the cells
    /// are still attached.
    pub(crate) fn tell_left(&mut self, left: &[FormId]) {
        let all = self.handled("onload");
        let mut there = Vec::new();
        for &c in left {
            there.extend(self.scripted_refs_in(&BTreeSet::from([c])));
            there.extend(self.template_scripted_in(c));
            if all {
                there.extend(self.refs_in_cell(c, false));
            }
        }
        for r in there {
            if !self.pending_onload.contains(&r) && !self.restored_onload.contains(&r) && !self.is_disabled_actor(r) {
                self.kept.tell(r);
            }
        }
    }

    /// The loaded cells changed: `left` are kept, `new` ones taken out of the buffer, and
    /// what no longer fits goes. Returns those of `new` that were still kept.
    pub(crate) fn keep_cells(&mut self, left: &[FormId], new: &[FormId]) -> BTreeSet<FormId> {
        // A co-op guest runs no OnLoad here (`Game::world_logic_off`), so nobody is told.
        if self.world_logic_off {
            self.kept = KeptCells::default();
            return BTreeSet::new();
        }
        let back = new.iter().copied().filter(|&c| self.kept.holds(c)).collect();
        self.kept.forget(new);
        let placed = self.world.placed;
        let outside = |c: &FormId| placed.world_of(*c).is_some();
        for &c in left {
            if outside(&c) { self.kept.exterior.push(c) } else { self.kept.interior.push(c) }
        }
        let (exterior, interior) = self.buffer_sizes();
        // The player's own cells fill the buffer; those loaded for a co-op guest do not.
        let own = |out: bool| self.loaded_cells.iter().filter(|c| outside(c) == out && (self.coop_cells.is_empty() || self.own_cells.contains(c))).count();
        let go = (too_many(self.kept.exterior.len(), own(true), exterior), too_many(self.kept.interior.len(), own(false), interior));
        self.kept.exterior.drain(..go.0);
        self.kept.interior.drain(..go.1);
        if go != (0, 0) {
            self.forget_told_elsewhere();
        }
        back
    }

    /// PurgeCellBuffers: every cell that is not attached is dropped [observed: capture
    /// p101, OnLoad runs again after it].
    pub(crate) fn purge_kept_cells(&mut self) {
        self.kept.exterior.clear();
        self.kept.interior.clear();
        self.forget_told_elsewhere();
    }

    /// Only references in attached and kept cells count as told.
    fn forget_told_elsewhere(&mut self) {
        let mut told = std::mem::take(&mut self.kept.told);
        told.retain(|&r| self.cell_of(r).is_some_and(|c| self.loaded_cells.contains(&c) || self.kept.holds(c)));
        self.kept.told = told;
    }

    /// Whether `r`'s script has an OnLoad block that may run.
    pub(crate) fn has_onload(&self, r: FormId) -> bool {
        self.ref_script(r).and_then(|s| self.data.enabled_script(s)).is_some_and(|u| u.has_block(event::ON_LOAD))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_attached_cells_count_in_the_buffer() {
        // Outdoors, 25 attached: 11 more. Indoors no exterior cell is attached: all 36.
        assert_eq!(too_many(11, 25, EXTERIOR_CELLS), 0);
        assert_eq!(too_many(16, 25, EXTERIOR_CELLS), 5);
        assert_eq!(too_many(36, 0, EXTERIOR_CELLS), 0);
        // The room the player is in and two more.
        assert_eq!(too_many(2, 1, INTERIOR_CELLS), 0);
        assert_eq!(too_many(3, 1, INTERIOR_CELLS), 1);
        // More attached than it holds (a bigger grid): none kept.
        assert_eq!(too_many(5, 49, EXTERIOR_CELLS), 5);
    }
}
