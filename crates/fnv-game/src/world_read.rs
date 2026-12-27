//! Two reads of the world for code mods (Code Mods 0.4 `world-read-v04`, #9732;
//! docs/design/code-mods-0.4.md §11c) [design].
//!
//! - [`Game::refs_near`]: the enabled, not deleted references in a reference's cell
//!   within a radius of it, placed or created, with or without a physics body. The
//!   mods' older radius search (`spatial-query.refs-in-radius`) only knows references
//!   with a body, so a placed light is not among its answers.
//! - [`GameData::script_forms`]: the forms a base's script names (its SCRO list).
//!
//! Both are the rule `crate::campfire` reads the world by, made general.

use crate::data::GameData;
use crate::game::Game;
use fnv_sim::FormId;

/// The widest [`Game::refs_near`] searches (game units) and the most it answers.
pub const REFS_NEAR_MAX_RADIUS: f32 = 4096.0;
pub const REFS_NEAR_MAX_COUNT: usize = 256;
/// The most forms [`GameData::script_forms`] answers.
pub const SCRIPT_FORMS_MAX: usize = 256;

impl GameData {
    /// The forms the script of `base` names among its references (SCRO), in the script's
    /// order, each once, at most [`SCRIPT_FORMS_MAX`]; empty when the base has no script.
    pub fn script_forms(&self, base: FormId) -> Vec<FormId> {
        let Some(unit) = self.script_of_base(base).and_then(|s| self.script(s)) else { return Vec::new() };
        let mut out: Vec<FormId> = Vec::new();
        for slot in &unit.unit.refs {
            if let fnv_script::unit::RefSlot::Form(x) = slot {
                let f = FormId(*x);
                if !out.contains(&f) {
                    out.push(f);
                    if out.len() == SCRIPT_FORMS_MAX {
                        break;
                    }
                }
            }
        }
        out
    }
}

impl Game<'_> {
    /// The references in `of`'s cell within `radius` units of it (not `of` itself):
    /// enabled and not deleted, placed or created, whose base's record type is one of
    /// `types` (any type when `types` is empty), the nearest first (ties by FormID), at
    /// most `max`. Empty when `of` is in no cell. `radius` is held to
    /// [`REFS_NEAR_MAX_RADIUS`] and `max` to [`REFS_NEAR_MAX_COUNT`].
    pub fn refs_near(&self, of: FormId, radius: f32, types: &[[u8; 4]], max: usize) -> Vec<FormId> {
        let (Some(cell), Some(at)) = (self.cell_of(of), self.ref_place(of)) else { return Vec::new() };
        if !radius.is_finite() || radius < 0.0 {
            return Vec::new();
        }
        let radius = radius.min(REFS_NEAR_MAX_RADIUS);
        let placed = self.world.placed.by_cell.get(&cell).into_iter().flatten().copied();
        let created = self.world.created().filter(|(_, s)| s.cell == Some(cell)).map(|(id, _)| id);
        let mut hits: Vec<(f32, FormId)> = placed
            .chain(created)
            .filter(|&other| other != of && self.cell_of(other) == Some(cell) && self.present(other))
            .filter(|&other| {
                types.is_empty() || crate::functions::base_of(self, other).and_then(|b| self.data.sig(b)).is_some_and(|s| types.contains(&s))
            })
            .filter_map(|other| {
                let p = self.ref_place(other)?;
                let d = (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f32>().sqrt();
                (d <= radius).then_some((d, other))
            })
            .collect();
        hits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1 .0.cmp(&b.1 .0)));
        hits.dedup_by_key(|h| h.1);
        hits.truncate(max.min(REFS_NEAR_MAX_COUNT));
        hits.into_iter().map(|(_, r)| r).collect()
    }

    /// Where reference `r` stands now, without materialising it.
    fn ref_place(&self, r: FormId) -> Option<[f32; 3]> {
        match self.world.peek(r) {
            Some(s) => Some(s.pos),
            None => self.world.placed.get(r).map(|p| p.pos),
        }
    }
}
