//! What `nvse_jip14` and the rules share: plain data, apart from the functions that work
//! on it (#9648).

use crate::game::Game;
use std::sync::Arc;
use std::collections::BTreeMap;
use std::collections::BTreeSet;
use crate::data::EffectItem;
use fnv_sim::FormId;

/// Projection target requested by `ProjectExtraCamera` [documented: ProjectExtraCamera; design].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtraCameraTarget {
    /// A named 3D geometry block (`NiTriShape`/`NiTriStrips`) on `reference`'s drawn model.
    Geometry { reference: FormId, node: String },
    /// A UI image tile path (originally prefixed with `*` in `targetGeometry`, stored
    /// without the leading `*`).
    UiTile { path: String },
}

/// An attached named extra camera (`AttachExtraCamera`) [documented: AttachExtraCamera; design].
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraCamera {
    /// Caller-supplied camera name (case-preserving; stored under its ASCII lowercase key).
    pub name: String,
    /// Calling reference that owns `parent_node`.
    pub reference: FormId,
    /// Optional parent node name on `reference`'s 3D model (`None` anchors at the root).
    pub parent_node: Option<String>,
    /// Most recent valid projection request for this camera, if any.
    pub projection: Option<ExtraCameraProjection>,
    /// Monotonic revision bumped whenever attach or projection parameters change.
    pub revision: u64,
}

/// Active projection parameters for a named extra camera (`ProjectExtraCamera`)
/// [documented: ProjectExtraCamera; design].
#[derive(Debug, Clone, PartialEq)]
pub struct ExtraCameraProjection {
    pub target: ExtraCameraTarget,
    /// Clamped field-of-view angle in degrees (`EXTRA_CAMERA_MIN_FOV_DEG..=EXTRA_CAMERA_MAX_FOV_DEG`).
    pub fov_deg: f32,
    /// Clamped square pixel resolution (`EXTRA_CAMERA_MIN_PX..=EXTRA_CAMERA_MAX_PX`).
    pub pixel_size: u32,
    /// Non-zero `grayscale` flag from `ProjectExtraCamera`.
    pub grayscale: bool,
    /// Monotonic update sequence for engine change detection.
    pub sequence: u64,
}

/// A primitive a script gave or changed: sphere or box (or a collision plane), half
/// extents (a sphere's radius first).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScriptPrimitive {
    /// 1 box, 2 sphere, 3 plane [documented: AddPrimitive].
    pub shape: u8,
    pub bounds: [f32; 3],
}

#[derive(Debug, Default)]
pub struct Jip14State {
    /// AddNewEffect's entries, by magic item: those put at the top (newest first) and
    /// those appended.
    pub added_effects: BTreeMap<FormId, (Vec<EffectItem>, Vec<EffectItem>)>,
    /// Signed script-level `[magnitude, area, duration]` trait overrides for `AddNewEffect`
    /// slots, keyed by `(item, back, at)` so `SetNthEffectTraitNumeric` preserves negative
    /// values while `EffectItem` keeps unsigned fields [observed:
    /// `w6d2_05_nth_effect_traits_and_base_edges`; design].
    pub added_effect_traits: BTreeMap<(FormId, bool, usize), [f64; 3]>,
    /// AddPrimitive's primitives and SetPrimitiveBound's changes, by reference.
    pub primitives: BTreeMap<FormId, ScriptPrimitive>,
    /// SetRefrModelPath's models (`None`: the base's again), by reference.
    pub ref_models: BTreeMap<FormId, Option<String>>,
    /// SetVATSTargetable 0's actors, for the session [documented: "targetable again once
    /// a saved game is loaded"].
    pub vats_off: BTreeSet<FormId>,
    /// The engine's VATS targets while VATS is up.
    pub vats_targets: Vec<FormId>,
    /// SetNoGunWobble's actors.
    pub no_wobble: BTreeSet<FormId>,
    /// The projectiles' fuses (seconds left) as the engine tells them, and the scripts'
    /// new fuses for it.
    pub fuses: BTreeMap<FormId, f32>,
    pub fuse_sets: Vec<(FormId, f32)>,
    /// SetAnimSequenceFrequency's frequencies, by reference and lower-case sequence ("*":
    /// every sequence).
    pub anim_freq: BTreeMap<(FormId, String), f32>,
    /// The item whose script runs now (its holder and base), for GetSelfAsInventoryRef.
    pub item_running: Option<(FormId, FormId)>,
    /// The drawn objects' sequence names (lower case), as the engine tells them.
    pub sequences: BTreeMap<FormId, Vec<String>>,
    /// Transient one-shot `UpdatePlayer3D` request for the engine's player body rebuild
    /// (not saved) [design].
    pub update_player_3d: bool,
    /// Attached named extra cameras (`AttachExtraCamera` / `ProjectExtraCamera`), keyed
    /// by ASCII lowercase camera name; session-transient (cleared on restore/new game)
    /// [documented: AttachExtraCamera, ProjectExtraCamera; design].
    pub extra_cameras: BTreeMap<String, ExtraCamera>,
    /// Monotonic counter incremented on any extra-camera attach, detach, projection
    /// update, or clear [design].
    pub extra_camera_revision: u64,
    /// Unique lifetime token for this `Game` instance so engine consumers can detect
    /// game/save replacement even when camera names match across sessions [design].
    pub extra_camera_session: Arc<()>,
}

/// The scripts' changes to magic items' effect lists ([`Game::take_effect_edits`]), each
/// map as `Game` keeps it.
#[derive(Debug, Default)]
pub(crate) struct EffectEdits {
    added: BTreeMap<FormId, (Vec<EffectItem>, Vec<EffectItem>)>,
    added_traits: BTreeMap<(FormId, bool, usize), [f64; 3]>,
    removed: BTreeMap<FormId, BTreeSet<usize>>,
    traits: std::collections::HashMap<(FormId, usize, usize), f64>,
    bases: std::collections::HashMap<(FormId, usize), FormId>,
}

impl<'a> Game<'a> {
    /// The effect list edits of the loaded plugins' magic items, for the session: they
    /// outlast a load as a `SetObjectEffect` does (`Session`), so what a script sets once
    /// per game start stays [hypothesis: session-scoped base-form edits are not
    /// save-baked]. Clones, and edits that name a form made at run time, end with the game.
    pub(crate) fn take_effect_edits(&mut self) -> EffectEdits {
        let sigs = &self.data.sigs;
        let kept = |f: &FormId| sigs.contains_key(f);
        let mut added = std::mem::take(&mut self.other.jip14.added_effects);
        added.retain(|f, (front, back)| kept(f) && front.iter().chain(back.iter()).all(|e| kept(&e.effect)));
        let mut added_traits = std::mem::take(&mut self.other.jip14.added_effect_traits);
        added_traits.retain(|(f, ..), _| added.contains_key(f));
        let mut removed = std::mem::take(&mut self.other.jip11.removed_effects);
        removed.retain(|f, _| kept(f));
        let mut traits = std::mem::take(&mut self.effect_overrides);
        traits.retain(|(f, ..), _| kept(f));
        let mut bases = std::mem::take(&mut self.gaps.effect_bases);
        bases.retain(|(f, _), base| kept(f) && kept(base));
        EffectEdits { added, added_traits, removed, traits, bases }
    }

    pub(crate) fn put_effect_edits(&mut self, edits: EffectEdits) {
        self.other.jip14.added_effects = edits.added;
        self.other.jip14.added_effect_traits = edits.added_traits;
        self.other.jip11.removed_effects = edits.removed;
        self.effect_overrides = edits.traits;
        self.gaps.effect_bases = edits.bases;
    }

    /// The record's effects of a magic item at their own places, with the magnitude, area
    /// and duration of SetNthEffectTraitNumeric and the base effect of SetNthEffectBase
    /// (#9747); an entry RemoveNthEffect took is still here. Borrows the record's when no
    /// script changed them.
    fn own_effects(&self, item: FormId) -> std::borrow::Cow<'a, [EffectItem]> {
        let data: &'a crate::data::GameData = self.data;
        let own = data.effect_items.get(&self.unclone(item)).map(Vec::as_slice).unwrap_or(&[]);
        let (traits, bases) = (&self.effect_overrides, &self.gaps.effect_bases);
        let changed = |i: usize| bases.contains_key(&(item, i)) || (0..3).any(|t| traits.contains_key(&(item, i, t)));
        if (traits.is_empty() && bases.is_empty()) || !(0..own.len()).any(changed) {
            return std::borrow::Cow::Borrowed(own);
        }
        let mut out = own.to_vec();
        for (i, e) in out.iter_mut().enumerate() {
            // A value below 0 counts as 0, as AddNewEffect's entries keep it [design]; the
            // getter gives it back as set.
            for (t, to) in [&mut e.magnitude, &mut e.area, &mut e.duration].into_iter().enumerate() {
                if let Some(v) = traits.get(&(item, i, t)) {
                    *to = v.max(0.0) as u32;
                }
            }
            if let Some(&base) = bases.get(&(item, i)).filter(|b| **b != e.effect) {
                // The entry's actor value is its old base effect's: the new one's counts, as
                // for AddNewEffect's entries [design].
                e.effect = base;
                e.actor_value = None;
            }
        }
        std::borrow::Cow::Owned(out)
    }

    /// Whether a script changed a magic item's effects: an entry's traits or base effect,
    /// one added or one removed.
    pub fn effects_edited(&self, item: FormId) -> bool {
        self.other.jip14.added_effects.contains_key(&item)
            || self.other.jip11.removed_effects.contains_key(&item)
            || matches!(self.own_effects(item), std::borrow::Cow::Owned(_))
    }

    /// A magic item's effects as scripts list them: AddNewEffect's at the top, newest
    /// first, the record's RemoveNthEffect left, AddNewEffect's appended. Every
    /// Nth-effect function indexes this list (`EffectSlot`, #2016).
    pub fn effect_list(&self, item: FormId) -> std::borrow::Cow<'a, [EffectItem]> {
        let own = self.own_effects(item);
        let added = self.other.jip14.added_effects.get(&item);
        if added.is_none() && !self.other.jip11.removed_effects.contains_key(&item) {
            return own;
        }
        let kept = self.effect_indices(item).into_iter().map(|i| own[i].clone());
        match added {
            None => std::borrow::Cow::Owned(kept.collect()),
            Some((front, back)) => std::borrow::Cow::Owned(front.iter().rev().cloned().chain(kept).chain(back.iter().cloned()).collect()),
        }
    }

    /// A magic item's effects as they are applied: the record's at their own places (the
    /// active effects keep a record index), then AddNewEffect's [decision: the order the
    /// effects take hold in is not the list's].
    pub fn applied_effects(&self, item: FormId) -> std::borrow::Cow<'a, [EffectItem]> {
        let own = self.own_effects(item);
        match self.other.jip14.added_effects.get(&item) {
            None => own,
            Some((front, back)) => std::borrow::Cow::Owned(own.iter().chain(front.iter().rev()).chain(back).cloned().collect()),
        }
    }
}

impl crate::game::Game<'_> {
    /// A reference's primitive as the scripts left it, if they gave or changed one:
    /// whether a sphere and its half extents.
    pub fn script_primitive(&self, r: FormId) -> Option<(bool, [f32; 3])> {
        self.other.jip14.primitives.get(&r).filter(|p| p.shape != 3).map(|p| (p.shape == 2, p.bounds))
    }
}
