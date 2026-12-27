//! The simulation as a resource: `fnv_sim::World` over the loaded plugins. The system that
//! runs its game clock is `nvf_play::sim`'s.

use bevy::prelude::*;
use fnv_esm::{LoadOrder, Schema};
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};
use fnv_world::WorldIndex;

#[derive(Resource)]
pub struct SimState {
    pub forms: &'static FormStore,
    pub refs: &'static RefTable,
    pub world: World<'static>,
}

impl SimState {
    /// Build the simulation's tables from the plugins (they live for the whole run).
    pub fn new(lo: &LoadOrder, schema: &Schema, index: &WorldIndex) -> SimState {
        let mut forms = FormStore::build(lo, schema);
        let (files, applied) = fnv_game::stewie_inis::apply_modular_game_settings_to_forms(&mut forms);
        if files > 0 {
            info!("stewie: applied {applied} GMST override(s) from {files} modular GameSettings INI file(s)");
        }
        let forms: &'static FormStore = Box::leak(Box::new(forms));
        crate::labels::set(&forms.settings);
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::from_index(lo, schema, index)));
        SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
    }

    /// Build the simulation's tables applying Stewie modular `GameSettings\*.ini`
    /// overrides from explicit `roots` (without touching process-global `mod_files`
    /// roots).
    pub fn new_with_mod_roots(lo: &LoadOrder, schema: &Schema, index: &WorldIndex, roots: &[std::path::PathBuf]) -> SimState {
        let mut forms = FormStore::build(lo, schema);
        let _ = fnv_game::stewie_inis::apply_modular_game_settings_to_forms_from_roots(&mut forms, roots);
        let forms: &'static FormStore = Box::leak(Box::new(forms));
        crate::labels::set(&forms.settings);
        let refs: &'static RefTable = Box::leak(Box::new(RefTable::from_index(lo, schema, index)));
        SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
    }

    /// The level `r` reads leveled lists at: fixed when its cell loaded, else what it would
    /// be fixed at now (`fnv_game::Game::leveled_at`). Read from this world, the one played:
    /// outside a game turn `game.world` is an empty stand-in (`script::with_world`), so
    /// `game.leveled_at` there would miss every fixed level.
    pub fn leveled_at(&self, game: &fnv_game::Game<'_>, r: FormId) -> fnv_sim::zones::LevelAt {
        let player = game.player.level.map_or(self.world.config().player_level, |l| l.clamp(1, i32::from(u16::MAX)) as u16);
        self.world.level_at_with_zone_lock(r, player, !game.tweaks.no_lock_encounter_zone_levels)
    }

    /// The seed and level `r`'s leveled picks are made with, as the game makes them in a
    /// turn ([`fnv_game::Game::pick_seed`], [`SimState::leveled_at`]): for the data's
    /// template lookups outside a turn (docs/spec-notes/actors.md §1.3).
    pub fn pick(&self, game: &fnv_game::Game<'_>, r: FormId) -> (FormId, fnv_sim::zones::LevelAt) {
        (game.pick_seed(r), self.leveled_at(game, r))
    }

    /// The base form of a reference as the simulation sees it now.
    pub fn base_of(&self, form_id: u32) -> Option<FormId> {
        let id = FormId(form_id);
        self.world.peek(id).map(|s| s.base).or_else(|| self.refs.get(id).map(|p| p.base))
    }

    /// Whether a reference is an actor: a placed ACHR or ACRE, or a reference created at
    /// run time (PlaceAtMe) of an actor base. Created actors are not among the placed
    /// references; tests of the placed table alone left them without a hit volume, so no
    /// shot could hit them (the stress tests' battle, 2026-10-18: the NCR troopers' rifle
    /// fire went through the created Legion raiders into the ground).
    pub fn is_actor(&self, form_id: u32) -> bool {
        let id = FormId(form_id);
        let placed = self.refs.get(id).map(|p| p.sig);
        let created = id.is_dynamic().then(|| self.world.peek(id).and_then(|s| self.forms.sig(s.base))).flatten();
        actor_ref(placed, created)
    }

    /// Whether a reference is a creature: a placed ACRE, or a reference created at run time
    /// (PlaceAtMe, PlaceLeveledActorAtMe) of a CREA or LVLC base, read as [`SimState::is_actor`]
    /// reads it. A created creature has no placement, so its record type alone told it
    /// from an NPC and it was offered Talk (#3124).
    pub fn is_creature(&self, form_id: u32) -> bool {
        let id = FormId(form_id);
        let placed = self.refs.get(id).map(|p| p.sig);
        let created = id.is_dynamic().then(|| self.world.peek(id).and_then(|s| self.forms.sig(s.base))).flatten();
        creature_ref(placed, created)
    }

    /// Whether a reference could pass [`SimState::is_actor`] now or later, whatever the
    /// simulation does: a placed ACHR or ACRE (a placed reference's record type never
    /// changes) or any id without a placement that is dynamic (a created reference's base
    /// is read from the world, and the id may be given to another base). Everything
    /// `is_actor` accepts passes this; the reverse is not so, it is no substitute for it.
    pub fn may_be_actor(&self, form_id: u32) -> bool {
        let id = FormId(form_id);
        match self.refs.get(id) {
            Some(p) => actor_ref(Some(p.sig), None),
            None => id.is_dynamic(),
        }
    }

    /// Display name of a base form (FULL), else its Editor ID.
    pub fn name(&self, base: FormId) -> Option<std::borrow::Cow<'_, str>> {
        match self.forms.get(base)? {
            fnv_sim::forms::FormRef::Static(b) => b.name.as_deref().or(b.edid.as_deref()).map(std::borrow::Cow::Borrowed),
            fnv_sim::forms::FormRef::Runtime(arc) => arc.name.as_deref().or(arc.edid.as_deref()).map(|s| std::borrow::Cow::Owned(s.to_owned())),
        }
    }

    /// The name a placed reference is shown by: for an actor, its "Base Data" template
    /// source's ([`fnv_game::GameData::display_base`]: an actor placed from a template
    /// actor with no name of its own shows the name of the actor its template, through a
    /// leveled list, leads to; owner's playtest list 4, item 20); otherwise, and without
    /// the game data, its base form's ([`SimState::name`]). A name a script gave the base
    /// (SetActorFullName, [`fnv_game::Game::script_name`]) comes first: it renames every
    /// reference of the base [documented: GECK wiki SetActorFullName].
    ///
    /// `own` names a reference the game above this crate names itself: after a co-op
    /// player's name, before the data's. `nvf_play::sim::RefNames::ref_name` is this with
    /// the game's own names.
    pub fn ref_name_with<'s>(&'s self, game: Option<&'s fnv_game::Game<'_>>, form_id: u32, own: impl FnOnce(&SimState) -> Option<&'static str>) -> Option<std::borrow::Cow<'s, str>> {
        // Another player of a co-op game goes by its player's name (none outside co-op).
        if let Some(n) = game.and_then(|g| g.coop_actors.get(&FormId(form_id))) {
            return Some(std::borrow::Cow::Borrowed(n));
        }
        // What the game above names itself (NVForever's poker tables).
        if let Some(n) = own(self) {
            return Some(std::borrow::Cow::Borrowed(n));
        }
        let base = self.base_of(form_id)?;
        let shown = self.shown_base(game, base, form_id);
        let renamed = game
            .and_then(|g| g.script_name(base).or_else(|| g.script_name(shown)))
            .map(std::borrow::Cow::Borrowed);
        renamed.or_else(|| self.name(shown)).or_else(|| self.name(base))
    }

    /// [`SimState::ref_name_with`] for the screen: the name the data (or a script) gives, never
    /// an Editor ID. `None` for a reference with no name anywhere in its chain, which is
    /// then shown without one (#3445: a Lonesome Road deathclaw placed from the nameless
    /// `NVDLC04DeathclawAmbusherLVL` was named by that Editor ID in VATS).
    pub fn ref_shown_name<'s>(&'s self, game: Option<&'s fnv_game::Game<'_>>, form_id: u32) -> Option<std::borrow::Cow<'s, str>> {
        let base = self.base_of(form_id)?;
        let shown = self.shown_base(game, base, form_id);
        let full = |id: FormId| -> Option<std::borrow::Cow<'s, str>> {
            match self.forms.get(id)? {
                fnv_sim::forms::FormRef::Static(b) => b.name.as_deref().filter(|n| !n.is_empty()).map(std::borrow::Cow::Borrowed),
                fnv_sim::forms::FormRef::Runtime(arc) => arc.name.as_deref().filter(|n| !n.is_empty()).map(|s| std::borrow::Cow::Owned(s.to_owned())),
            }
        };
        let renamed = game
            .and_then(|g| g.script_name(base).or_else(|| g.script_name(shown)))
            .map(std::borrow::Cow::Borrowed);
        renamed.or_else(|| full(shown)).or_else(|| full(base))
    }

    /// The actor base whose name the reference `form_id` (placed with `base`) is shown
    /// by: the "Base Data" source of its template chain, its leveled lists read with the
    /// seed and at the level the drawn actor's are ([`SimState::pick`]). `base` itself
    /// without the game data or a chain to follow.
    fn shown_base(&self, game: Option<&fnv_game::Game<'_>>, base: FormId, form_id: u32) -> FormId {
        game.map_or(base, |g| {
            let (seed, at) = self.pick(g, FormId(form_id));
            g.runtime_template_source(base, seed, at, |d| d.template_base).map_or(base, |(id, _)| id)
        })
    }

    /// A placed reference's pose in the simulation (position, Euler angles in radians)
    /// when it differs from its placement: moved by physics (pushed or knocked clutter,
    /// `nvf_play::phys::PhysState::settle_placed`) or by a script. `None` for references the
    /// plugins do not place (the player, dropped items) and for those still where the
    /// plugins put them.
    pub fn moved_pose(&self, form_id: u32) -> Option<([f32; 3], [f32; 3])> {
        let id = FormId(form_id);
        let (s, p) = (self.world.peek(id)?, self.refs.get(id)?);
        (s.pos != p.pos || s.rot != p.rot).then_some((s.pos, s.rot))
    }

    /// The scale a reference is drawn and collides at: a script's (SetScale), else its
    /// placement's (XSCL), else 1; never below [`MIN_DRAWN_SCALE`].
    pub fn ref_scale(&self, form_id: u32) -> f32 {
        let id = FormId(form_id);
        self.script_scale(form_id).or_else(|| self.refs.get(id).and_then(|p| p.scale)).unwrap_or(1.0).max(MIN_DRAWN_SCALE)
    }

    /// The scale a script set on a reference (SetScale), if any.
    pub fn script_scale(&self, form_id: u32) -> Option<f32> {
        self.world.peek(FormId(form_id)).and_then(|s| s.scale)
    }

    /// Whether a placed reference is in the world now (not taken or deleted, enabled).
    pub fn present(&self, form_id: u32) -> bool {
        let id = FormId(form_id);
        !self.world.peek(id).is_some_and(|s| s.deleted()) && self.world.is_enabled(id).unwrap_or(true)
    }
}

impl SimState {
    /// A simulation of these placed references, with no base forms (no game data): for
    /// tests.
    pub fn over_placed(placed: impl IntoIterator<Item = fnv_sim::refs::PlacedRef>) -> SimState {
        let mut refs = RefTable::default();
        refs.refs.extend(placed.into_iter().map(|p| (p.id, p)));
        let forms: &'static FormStore = Box::leak(Box::default());
        let refs: &'static RefTable = Box::leak(Box::new(refs));
        SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) }
    }
}

/// The smallest scale a reference is drawn at: `SetScale 0` (an artillery piece the
/// scripts hide that way, FalloutNV.esm SCPT 0x001043CC) draws it this small, too small
/// to see, so that the drawn transform stays invertible; below it the reference has no
/// collision (`nvf_play::phys`) [design].
pub const MIN_DRAWN_SCALE: f32 = 1e-3;

/// [`SimState::is_actor`]'s rule: a placed reference by its record type (ACHR, ACRE), a
/// created one by its base's (NPC_, CREA, or a leveled list of them).
pub fn actor_ref(placed_sig: Option<[u8; 4]>, created_base_sig: Option<[u8; 4]>) -> bool {
    match (placed_sig, created_base_sig) {
        (Some(s), _) => matches!(&s, b"ACHR" | b"ACRE"),
        (None, Some(b)) => matches!(&b, b"NPC_" | b"CREA" | b"LVLN" | b"LVLC"),
        (None, None) => false,
    }
}

/// Whether a reference is a creature, as [`actor_ref`] tells an actor: by its placed record
/// type (ACRE), else by its created base's (CREA, or the LVLC it was made from).
pub fn creature_ref(placed_sig: Option<[u8; 4]>, created_base_sig: Option<[u8; 4]>) -> bool {
    match (placed_sig, created_base_sig) {
        (Some(s), _) => &s == b"ACRE",
        (None, Some(b)) => matches!(&b, b"CREA" | b"LVLC"),
        (None, None) => false,
    }
}
