//! Dependency-inverted Code Mods hook seams for `nvf-play` (#9334).
//!
//! Nothing in `nvf-play` depends on `fnv-codemod` or `wasmtime`. Feature modules emit events,
//! read lightweight overlay resources, or invoke optional trait hooks defined here. The
//! `nvf-codemods` crate sits above `nvf-play`, implements these hooks, and registers its
//! resources/plugins when Code Mods are enabled. When absent (`None`), vanilla gameplay takes
//! a single predicted branch with zero overhead.

pub mod p2b_state;
pub use super::codemod_second_action::{SECOND, ShownSecond};

/// Drain repeated code-mod errors for the HUD when the host is installed.
#[derive(Resource)]
pub struct FailingMods(pub fn() -> Vec<(String, String)>);

/// Drop bridge bindings and contacts awaiting guest dispatch on pilot reload.
#[derive(Resource)]
pub struct ResetVehicleContacts(pub fn(&World));

/// Pilot keeps the app and its event queues, but the new host reuses handle numbers.
pub fn reset_vehicle_contacts(world: &mut World) {
    if let Some(mut hooks) = world.get_resource_mut::<Phase2bEventQueue>() {
        hooks.discard_vehicle_hits();
    }
    if let Some(reset) = world.get_resource::<ResetVehicleContacts>() {
        (reset.0)(world);
    }
}

pub use p2b_state::{
    actors_in_radius, collect_spatial_candidates, filter_and_sort_spatial, get_biome,
    parse_control_name, refs_in_radius, sample_terrain_height, set_ragdoll, BlastContact, BodyVisibility,
    CameraLayerSpec, CameraLayerState, CameraPoseLayer, ControlConsumeState, Phase2bEvent,
    Phase2bEventQueue, Phase2bHook, RagdollError, ResolvedCameraPose, SpatialCandidate,
    TimeScaleLayerState, TraumaShake, VehicleContact, MAX_CAMERA_ROLL_RAD, MAX_EFFECTIVE_VFOV_DEG,
    MAX_FOV_OFFSET_DEG, MAX_TIME_SCALE, MAX_TRAUMA_ENTRIES, MAX_TRAUMA_TURN_RAD,
    MIN_EFFECTIVE_VFOV_DEG, MIN_TIME_SCALE,
};

use crate::phys::PhysState;
use crate::script::Runtime;
use crate::sim::SimState;
use bevy::prelude::*;
use fnv_sim::FormId;
use std::any::Any;
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU64;
use std::sync::Arc;

/// Exact FormID ranges and resource limits shared between `nvf-play` and `nvf-codemods`.
/// `nvf-codemods` enforces compile-time equality against `fnv_codemod` via `const` asserts.
pub mod consts {
    pub const CODEMOD_QUEST_FORM_BASE: u32 = 0xFE7F_0000;
    pub const CODEMOD_QUEST_FORM_END: u32 = 0xFE7F_2000;
    pub const CODEMOD_MARKER_FORM_BASE: u32 = 0xFE7F_2000;
    pub const CODEMOD_MARKER_FORM_END: u32 = 0xFE7F_4000;
    pub const CODEMOD_NOTE_FORM_BASE: u32 = 0xFE7F_4000;
    pub const CODEMOD_NOTE_FORM_END: u32 = 0xFE7F_5000;
    pub const CODEMOD_INTERIOR_CELL_FORM_BASE: u32 = 0xFE7F_B000;
    pub const CODEMOD_INTERIOR_CELL_FORM_END: u32 = 0xFE7F_C000;
    pub const CODEMOD_DOOR_PORTAL_FORM_BASE: u32 = 0xFE7F_C000;
    pub const CODEMOD_DOOR_PORTAL_FORM_END: u32 = 0xFE7F_D000;
    pub const CODEMOD_SCULPT_COLLIDER_FORM_END: u32 = 0xFE7F_F000;
    pub const INTERIOR_SHELL_COLLIDER_FORM_ID: u32 = 0xFE7F_BFF0;
    pub const MAX_MUSIC_STEMS: usize = 8;
    pub const MAX_RADIO_SOURCES: usize = 8;
    pub const MAX_PHASE4B_ASSET_BYTES: usize = 16 * 1024 * 1024;
    pub const MAX_MELEE_STRIKES_WAITING: usize = 16;
}

/// System set in `PreUpdate` where Code Mods roll over per-frame budgets before input/gameplay.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FrameBegin;

/// Opaque non-zero handle identifier mirroring `HandleToken`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HandleId(pub NonZeroU64);

impl HandleId {
    pub const fn new(raw: u64) -> Option<Self> {
        match NonZeroU64::new(raw) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

/// Owner scope identifier mirroring `OwnerScope` without depending on it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OwnerScopeKey {
    pub epoch: u64,
    pub mod_id: Arc<str>,
    pub generation: u64,
    pub tier: u8,
    pub worker: u8,
}

impl OwnerScopeKey {
    pub fn new(epoch: u64, mod_id: impl Into<Arc<str>>, generation: u64, tier: u8, worker: u8) -> Self {
        Self { epoch, mod_id: mod_id.into(), generation, tier, worker }
    }
}

/// Root motion for this frame's player step, from the mod holding a movement claim on the player.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct RootMotionOverride {
    pub player: Option<[f32; 2]>,
    pub player_pass: Option<[f32; 3]>,
    pub player_view: Option<[f32; 2]>,
    pub npcs: HashMap<u32, [f32; 2]>,
    pub carried: HashMap<u32, [f32; 2]>,
}

/// Code Mod save data carried between save loading and script runtime startup.
#[derive(Clone, Debug, Default)]
pub struct SavedCodemods {
    pub records: BTreeMap<String, fnv_save::CodeModSaveState>,
    pub versions: Vec<(String, String)>,
    pub runtime_forms_v1: Option<fnv_save::RuntimeFormsSection>,
    pub codemod_world_v1: Option<fnv_save::CodemodWorldSection>,
    pub codemod_vehicles_v1: Option<fnv_save::CodemodVehiclesSection>,
}

// ---------------------------------------------------------------------------
// Thread-local live Phase 2B queries hook (installed by `nvf-codemods`)
// ---------------------------------------------------------------------------

pub type LivePhase2bScopeFn = fn(
    phys_cell: &std::sync::Mutex<&mut PhysState>,
    worldspace: u32,
    regions: Option<&HashMap<FormId, fnv_game::data::RegionDef>>,
    inner: &mut dyn FnMut(),
);

static LIVE_P2B_SCOPE: std::sync::OnceLock<LivePhase2bScopeFn> = std::sync::OnceLock::new();

thread_local! {
    static LIVE_P2B_LENT_FLAG: Cell<bool> = const { Cell::new(false) };
    #[cfg(test)]
    static TEST_LIVE_P2B_SCOPE: Cell<Option<LivePhase2bScopeFn>> = const { Cell::new(None) };
}

pub fn register_live_phase2b_scope(f: LivePhase2bScopeFn) {
    let _ = LIVE_P2B_SCOPE.set(f);
}

#[cfg(test)]
pub fn with_test_live_phase2b_scope<R>(f: LivePhase2bScopeFn, body: impl FnOnce() -> R) -> R {
    struct Restore(Option<LivePhase2bScopeFn>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_LIVE_P2B_SCOPE.with(|c| c.set(self.0));
        }
    }
    let _restore = Restore(TEST_LIVE_P2B_SCOPE.with(|c| c.replace(Some(f))));
    body()
}

pub fn set_live_phase2b_lent_flag(v: bool) -> bool {
    LIVE_P2B_LENT_FLAG.with(|c| c.replace(v))
}

pub fn live_phase2b_queries_lent() -> bool {
    LIVE_P2B_LENT_FLAG.with(Cell::get)
}

pub fn with_live_phase2b_queries_scope<R>(
    phys_cell: &std::sync::Mutex<&mut PhysState>,
    worldspace: u32,
    regions: Option<&HashMap<FormId, fnv_game::data::RegionDef>>,
    f: impl FnOnce() -> R,
) -> R {
    #[cfg(test)]
    let scope_opt = TEST_LIVE_P2B_SCOPE.with(Cell::get).or_else(|| LIVE_P2B_SCOPE.get().copied());
    #[cfg(not(test))]
    let scope_opt = LIVE_P2B_SCOPE.get().copied();
    if let Some(scope_fn) = scope_opt {
        let mut f = Some(f);
        let mut out = None;
        scope_fn(phys_cell, worldspace, regions, &mut || {
            if let Some(cb) = f.take() {
                out = Some(cb());
            }
        });
        out.expect("live Phase 2B scope function must invoke its inner closure")
    } else {
        f()
    }
}

/// The native light decision and optional (binding label, prefix with "Hold").
pub struct LightToggleView {
    pub fired: bool,
    pub hint: Option<(String, bool)>,
}

#[derive(Default)]
struct InputState {
    crosshair: std::sync::atomic::AtomicBool,
    light: std::sync::Mutex<crate::flashlight::LightFrame>,
}

/// Shared with the Phase 2B host. The light is staged before scripts and drained
/// afterwards. The reticle publishes visibility before applying a one-frame hold.
#[derive(Resource, Default, Clone)]
pub struct CodemodInputHooks(Arc<InputState>);

impl CodemodInputHooks {
    pub(crate) fn set_crosshair_visible(&self, visible: bool) {
        self.0.crosshair.store(visible, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn crosshair_visible(&self) -> bool {
        self.0.crosshair.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn light(&self) -> std::sync::MutexGuard<'_, crate::flashlight::LightFrame> {
        self.0.light.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn replace_light_frame(
        &self,
        frame: crate::flashlight::LightFrame,
    ) -> crate::flashlight::LightFrame {
        std::mem::replace(&mut *self.light(), frame)
    }

    pub fn clear_light_frame(&self) {
        *self.light() = Default::default();
    }

    pub fn light_toggle(&self) -> LightToggleView {
        self.light().snapshot()
    }

    pub fn claim_light_toggle(&self) {
        self.light().claim();
    }
}

// ---------------------------------------------------------------------------
// Modal & DevTools Hooks (Phase 3F / 3G) — lock-free AtomicBool state
// ---------------------------------------------------------------------------

#[derive(Default, Debug)]
struct ModalFlagAtomics {
    modal_open: std::sync::atomic::AtomicBool,
    devtools_open: std::sync::atomic::AtomicBool,
}

#[derive(Resource, Default, Clone, Debug)]
pub struct CodemodModalHooks(Arc<ModalFlagAtomics>);

impl CodemodModalHooks {
    pub fn has_modal_open(&self) -> bool {
        self.0.modal_open.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn is_devtools_open(&self) -> bool {
        self.0.devtools_open.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn has_devtools_open(&self) -> bool {
        self.is_devtools_open()
    }
    pub fn set_modal_open(&self, open: bool) {
        self.0.modal_open.store(open, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn set_devtools_open(&self, open: bool) {
        self.0.devtools_open.store(open, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn any_open(&self) -> bool {
        self.has_modal_open() || self.is_devtools_open()
    }
}

// ---------------------------------------------------------------------------
// Render FX / HUD / Pip-Boy Capture Hooks (Phase 3C)
// ---------------------------------------------------------------------------

pub trait RenderFxHooks: Send + Sync {
    fn suppress_vanilla_scope(&self) -> bool;
    fn hud_hidden(&self, part: &str) -> bool;
    fn captured_owner(&self, app_open: bool) -> Option<OwnerScopeKey>;
}

#[derive(Resource, Clone)]
pub struct CodemodFxHooks(pub Arc<dyn RenderFxHooks>);

impl CodemodFxHooks {
    pub fn suppress_vanilla_scope(&self) -> bool {
        self.0.suppress_vanilla_scope()
    }
    pub fn hud_hidden(&self, part: &str) -> bool {
        self.0.hud_hidden(part)
    }
    pub fn captured_owner(&self, app_open: bool) -> Option<OwnerScopeKey> {
        self.0.captured_owner(app_open)
    }
}

// ---------------------------------------------------------------------------
// Dialogue & Activator Hooks (Phase 2C)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ActivatorPromptView {
    pub owner_mod_id: String,
    pub verb: String,
    pub prompt_text: String,
}

#[derive(Debug)]
pub struct ContainerItemRuleView {
    pub item: u32,
    pub most: Option<u32>,
    pub text: Option<String>,
}

#[derive(Debug, Default)]
pub struct ContainerRulesView {
    /// None allows any item, an empty list blocks all deposits.
    pub only: Option<Vec<ContainerItemRuleView>>,
    pub text: Option<String>,
    pub quest_text: Option<String>,
    pub max_weight: Option<f32>,
    pub weight_text: Option<String>,
}

/// A live container definition can outlast the rules on a particular reference.
pub struct ContainerView {
    /// Stable across rule edits and clears, distinct even when a base ID is reused.
    pub definition: HandleId,
    pub rules: Option<Arc<ContainerRulesView>>,
}

pub trait DialogueHooks: Send + Sync {
    /// None when the base has no live container definition.
    fn container_view(&self, _world_ref: u32, _base: u32) -> Option<ContainerView> {
        None
    }
    fn activator_prompt(&self, world_ref: u32, base_form: Option<u32>) -> Option<ActivatorPromptView>;
    fn resolve_bridge_ref(&self, world_ref: u32) -> u32;
    fn resolve_world_ref(&self, raw_ref: u32) -> u32;
    /// Attempt to open a programmatic codemod dialogue on `actor_ref`. Returns true if opened.
    fn try_open_dialogue(
        &self,
        rt: &mut Runtime,
        sim: &mut SimState,
        actor_ref: FormId,
        actor_base: Option<u32>,
        speaker_name: &str,
    ) -> bool;
    fn export_runtime_forms_section(&self) -> Option<fnv_save::RuntimeFormsSection>;
}

#[derive(Resource, Clone)]
pub struct CodemodDialogueHooks(pub Arc<dyn DialogueHooks>);

// ---------------------------------------------------------------------------
// World / Portals / Quests / Notes / Effects / Proxy Hits (Phase 2A / 2C.1 / 3B / 4C)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectiveStateView {
    Active,
    Completed,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ObjectiveTargetView {
    None,
    WorldPos { worldspace: u32, position: [f32; 3] },
    RefTarget(u32),
}

#[derive(Clone, Debug)]
pub struct CodemodObjectiveView {
    pub index: u32,
    pub text: String,
    pub state: ObjectiveStateView,
    pub target: ObjectiveTargetView,
}

#[derive(Clone, Debug)]
pub struct CodemodQuestView {
    pub form_id: u32,
    pub title: String,
    pub description: String,
    pub is_done: bool,
    pub log_entry: Option<String>,
    pub objectives: BTreeMap<u32, CodemodObjectiveView>,
}

#[derive(Clone, Debug)]
pub struct CodemodNoteView {
    pub form_id: u32,
    pub owner_mod_id: String,
    pub title: String,
    pub text: String,
    pub audio_asset: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectCategoryView {
    Buff,
    Debuff,
    Chem,
    Disease,
}

#[derive(Clone, Debug)]
pub struct CodemodEffectLineView {
    pub name: String,
    pub category: EffectCategoryView,
    pub remaining_secs: f32,
    pub modifiers: Vec<(u16, f64)>,
}

#[derive(Clone, Debug)]
pub struct PortalPromptView {
    pub form_id: u32,
    pub label: String,
    pub verb: String,
    pub destination_world: Option<u32>,
    pub destination_interior: Option<u32>,
    pub destination_pos: [f32; 3],
    pub destination_heading_deg: f32,
    pub locked: bool,
    pub lock_level: Option<u32>,
    pub key_form: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct PreparedShellCollisionView {
    pub verts: Arc<Vec<[f32; 3]>>,
    pub indices: Arc<Vec<[u32; 3]>>,
}

#[derive(Clone, Debug)]
pub struct InteriorCellView {
    pub owner_mod_id: String,
    pub default_spawn_pos: [f32; 3],
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub shell_asset: Option<String>,
}

/// A mod's second action on the reference under the crosshair
/// ([`WorldHooks::second_action_for`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModSecondAction {
    pub mod_id: String,
    /// The reference by the id the mod claimed it with.
    pub target: u32,
    /// The second action's word.
    pub word: String,
    /// What the prompt calls the object's own action meanwhile; `None`: as it is.
    pub activate_word: Option<String>,
}

pub trait WorldHooks: Send + Sync {
    fn second_action_for(&self, form_id: u32) -> Option<ModSecondAction>;
    fn dispatch_second_action(&self, rt: &mut Runtime, sim: &mut SimState, mod_id: &str, target: u32);
    fn revive_item_claim(&self) -> Option<FormId>;

    // Phase 3B (portals & interior shells)
    /// Other world hooks can be installed without a portal or interaction provider.
    fn has_interaction_provider(&self) -> bool {
        false
    }

    fn find_targeted_portal(
        &self,
        cur_interior: Option<u32>,
        eye: [f32; 3],
        dir: [f32; 3],
        feet: [f32; 3],
        picked_ref: Option<u32>,
        picked_bridge_ref: Option<u32>,
    ) -> Option<(u32, String, f32)>;
    fn pick_interaction(
        &self,
        loc: nvf_base::Location,
        eye: [f32; 3],
        dir: [f32; 3],
        reach: f32,
        has_los: &mut dyn FnMut([f32; 3]) -> bool,
    ) -> Option<(u32, String, String, f32)>;
    fn activate_interaction(&self, form_id: u32, loc: nvf_base::Location, eye: [f32; 3], reach: f32) -> bool;
    fn activate_portal(&self, form_id: u32, loc: nvf_base::Location, feet: [f32; 3], heading_deg: f32) -> Option<nvf_base::Travel>;
    fn on_phys_travel(&self, to: nvf_base::Location);
    fn interior_cell_by_form(&self, form_id: u32) -> Option<InteriorCellView>;
    fn prepared_shell_collision(
        &self,
        mod_id: &str,
        shell_asset: &str,
    ) -> Result<Option<PreparedShellCollisionView>, String>;
    fn fail_travel_invalid_asset(&self, cell_id: u32);
    fn confirm_phys_travel(&self, to: nvf_base::Location, feet: [f32; 3], heading_deg: f32);

    // Phase 2C.1 (quests, notes, effects)
    fn take_force_active_quest(&self) -> Option<u32>;
    fn quests_snapshot(&self) -> Vec<CodemodQuestView>;
    fn quest_by_form(&self, form_id: u32) -> Option<CodemodQuestView>;
    fn notes_snapshot(&self) -> Vec<CodemodNoteView>;
    fn note_by_form(&self, form_id: u32) -> Option<CodemodNoteView>;
    fn player_effect_lines(&self) -> Vec<CodemodEffectLineView>;
    fn export_world_section(&self) -> Option<fnv_save::CodemodWorldSection>;

    // Phase 2A asset read (for holotape audio)
    fn read_mod_asset(
        &self,
        mod_id: &str,
        path: &str,
        allowed_exts: &[&str],
        max_bytes: usize,
    ) -> Result<Vec<u8>, String>;

    // Phase 4C world proxy hit
    fn apply_hit_to_rig_proxy(&self, point: [f32; 3], damage: f32) -> Option<(f32, String)>;
}

#[derive(Resource, Clone)]
pub struct CodemodWorldHooks(pub Arc<dyn WorldHooks>);

// ---------------------------------------------------------------------------
// Vehicle Hooks (Phase 2D)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatRoleView {
    Driver,
    Passenger,
    Gunner,
}

#[derive(Clone, Debug)]
pub struct SeatSnapshotView {
    pub role: SeatRoleView,
    pub local_pos: [f32; 3],
    pub occupant: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VehicleUsePromptView {
    Default,
    None,
    Label(String),
}

#[derive(Clone, Debug)]
pub struct VehicleSeatSnapshotView {
    pub use_prompt: VehicleUsePromptView,
    pub name: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub half_extents: [f32; 3],
    pub has_trunk: bool,
    pub seats: Vec<SeatSnapshotView>,
}

pub trait VehicleHooks: Send + Sync {
    fn seat_snapshots(&self) -> Vec<VehicleSeatSnapshotView>;
    fn export_vehicles_section(&self, sim: &SimState) -> Option<fnv_save::CodemodVehiclesSection>;
}

#[derive(Resource, Clone)]
pub struct CodemodVehicleHooks(pub Arc<dyn VehicleHooks>);

// ---------------------------------------------------------------------------
// Combat / VATS / Adaptive Music / Radio Hooks (Phase 2B.1 & 4B)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageKindView {
    Ballistic,
    Explosion,
    Fall,
    Melee,
    Projectile,
}

#[derive(Clone, Debug)]
pub struct PreDamageInput {
    pub attacker: Option<u32>,
    pub target: u32,
    pub base_damage: f32,
    pub weapon: Option<u32>,
    pub damage_kind: DamageKindView,
    pub is_critical: bool,
    pub is_headshot: bool,
    pub hit_pos: Option<[f32; 3]>,
    pub blast_center: Option<[f32; 3]>,
    pub source_pos: Option<[f32; 3]>,
    pub victim_pos: Option<[f32; 3]>,
}

#[derive(Clone, Debug)]
pub struct FoldedDamageOutput {
    pub effective_damage: f32,
    pub reflect_to_attacker: f32,
    pub cancelled: bool,
}

#[derive(Clone, Debug)]
pub struct CodemodProjectileImpactView {
    pub shooter: Option<u32>,
    pub direct_target: Option<u32>,
    pub game_pos: [f32; 3],
    pub damage: f32,
    pub impact_radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeleeStrikeSpecView {
    pub damage: f32,
    pub reach: Option<f32>,
    pub delay: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VatsTargetView {
    ActorRef(u32),
    Vehicle(HandleId),
    Rig(HandleId),
}

#[derive(Clone, Debug)]
pub struct ActiveVatsPartView {
    pub token: HandleId,
    pub display_name: String,
    pub hit_chance_mod: f32,
    pub hp: f32,
    pub max_hp: f32,
    pub local_offset: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct StemDescriptorView {
    pub handle: HandleId,
    pub owner_mod_id: String,
    pub volume: f32,
    pub stems: Vec<(String, String, f32)>,
}

/// One station response, with its positional and flat files and playback offset.
#[derive(Clone, Debug, PartialEq)]
pub struct RadioSourceLineView {
    pub file: String,
    pub flat_file: String,
    pub song: bool,
    pub into: f32,
}

/// A validated receiver snapshot. A reused slot gets a new instance on restart.
#[derive(Clone, Debug)]
pub struct RadioSourceView {
    pub owner: OwnerScopeKey,
    pub key: String,
    pub slot: usize,
    pub instance: u64,
    pub station: u32,
    pub pos: [f32; 3],
    pub range: f32,
    pub volume: f32,
    pub listener_inside: bool,
    pub line: Option<RadioSourceLineView>,
}

pub trait CombatVatsAudioHooks: Send + Sync {
    fn drain_projectile_impacts(&self) -> Vec<CodemodProjectileImpactView>;
    fn drain_melee_retired(&self) -> Vec<OwnerScopeKey>;
    fn drain_melee_strikes(&self) -> Vec<(OwnerScopeKey, MeleeStrikeSpecView)>;
    fn drain_weapon_swaps(&self) -> Vec<(OwnerScopeKey, u32)>;
    fn apply_world_ref_damage(
        &self,
        ref_id: u32,
        impact_point: [f32; 3],
        impulse: [f32; 3],
        damage: f32,
    ) -> bool;
    fn vats_parts_for_target(&self, target: VatsTargetView) -> Vec<ActiveVatsPartView>;
    fn bound_vats_objects(&self) -> Vec<(u32, [f32; 3])>;
    fn bound_object_pose(&self, ref_id: u32) -> Option<[f32; 3]>;
    fn vehicle_token_for_ref(&self, ref_id: u32) -> Option<HandleId>;
    /// Resolve a physics body or a query reference to the same live vehicle.
    fn vehicle_binding_for_hit(&self, object: u32) -> Option<(u32, HandleId)>;
    fn rig_token_for_ref(&self, ref_id: u32) -> Option<HandleId>;
    fn apply_vats_hit_with_effective(
        &self,
        token: HandleId,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)>;
    fn apply_vats_hit_by_target(
        &self,
        target: VatsTargetView,
        part_name: &str,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)>;
    fn active_stem_descriptors(&self) -> Vec<StemDescriptorView>;
    /// None means no change. An empty snapshot stops all mod receivers.
    fn radio_sources(&self) -> Option<Vec<RadioSourceView>>;
    fn reset_radio_sources(&self);
    fn wants_stations(&self) -> bool;
    fn set_game_stations(&self, stations: Vec<(u32, String, bool)>);
    fn set_radio_report(&self, lines: BTreeMap<(OwnerScopeKey, String), RadioSourceLineView>);
    fn active_radio_stations(&self) -> Vec<(HandleId, String, String, f32)>;
    fn note_radio_pick(&self, token: HandleId);
    fn active_radio_playback(&self, token: HandleId) -> Option<(String, String, f32)>;
    fn read_package_asset(&self, owner_mod_id: &str, asset: &str) -> Result<Vec<u8>, String>;
}

#[derive(Resource, Clone)]
pub struct CodemodCombatHooks(pub Arc<dyn CombatVatsAudioHooks>);

// ---------------------------------------------------------------------------
// Session & Launcher Hooks (`codemods::Session`, `codemods::Launch`, Pause/MCM UI)
// ---------------------------------------------------------------------------

/// Runtime Code Mod session stored on `script::Runtime` without naming `fnv-codemod`.
pub trait CodemodSession: Send + Sync {
    fn is_host_active(&self) -> bool;
    fn accepts_light_input(&self) -> bool;
    fn begin_frame(&mut self, game: &fnv_game::Game<'_>, world: &fnv_sim::World<'_>, frame: Option<u32>);
    fn game_loaded(&mut self, game: &mut fnv_game::Game<'_>);
    fn tick(&mut self, game: &mut fnv_game::Game<'_>);
    fn snapshot(&self) -> BTreeMap<String, fnv_save::CodeModSaveState>;
    fn loaded_version(&self, id: &str) -> Option<String>;
    fn call_script(
        &self,
        game: &mut fnv_game::Game<'_>,
        func: &str,
        args: &[String],
        on: Option<FormId>,
    ) -> Option<Result<String, String>>;
    fn console_command(
        &mut self,
        game: &mut fnv_game::Game<'_>,
        word: &str,
        args: &[String],
    ) -> Option<Vec<String>>;
    fn run_pre_damage(
        &mut self,
        rt: &mut Runtime,
        sim: &mut SimState,
        event: &dyn Fn(&SimState) -> PreDamageInput,
    ) -> Option<FoldedDamageOutput>;
    fn dispatch_custom_activate(
        &mut self,
        game: &mut fnv_game::Game<'_>,
        owner_mod_id: String,
        target: u32,
        actor: u32,
    );
    fn pipboy_input(&mut self, game: &mut fnv_game::Game<'_>, owner: &OwnerScopeKey, action: &str);
    fn live_pipboy_page(&self) -> Option<u16>;
    fn set_live_pipboy_page(&mut self, page: Option<u16>);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// Pure-data mirror of `ConfigValue, ConfigWidget, ConfigKey, ConfigSchema`
/// for the Code Mods settings tab and Native MCM without depending on `fnv-codemod`.
#[derive(Clone, Debug, PartialEq)]
pub enum ConfigValueView {
    Bool(bool),
    Text(String),
    Int(i64),
    Float(f64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ConfigWidgetView {
    Toggle,
    Slider { step: f64, decimals: u8, suffix: Option<String> },
    Choice(Vec<String>),
    Keybind,
    Text,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigKeyView {
    pub default: ConfigValueView,
    pub min: Option<ConfigValueView>,
    pub max: Option<ConfigValueView>,
    pub label: Option<String>,
    pub category: Option<String>,
    pub description: Option<String>,
    pub restart_required: bool,
    pub widget: Option<ConfigWidgetView>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConfigSchemaView {
    pub keys: BTreeMap<String, ConfigKeyView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodemodSettingsRowView {
    pub id: String,
    pub key: Option<String>,
    pub label: String,
    pub detail: String,
    pub value: String,
    pub kind: CodemodSettingsRowKind,
    pub available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodemodSettingsRowKind {
    Package { enabled: bool },
    NetworkApproval { approved: bool },
    Bool,
    Text,
    Int,
    Float,
}

pub trait LaunchHooks: Send + Sync {
    /// Whether a live discovered `Launch` is installed (false under `--no-codemods` or when no
    /// code-mod launch was created, while save-preservation and load-warning hooks stay active).
    fn has_launch(&self) -> bool {
        true
    }
    fn start_session(
        &self,
        saved: SavedCodemods,
        game: &mut fnv_game::Game<'_>,
    ) -> Option<Box<dyn CodemodSession>>;
    fn restore_bridges_from_save(&self, saved: &SavedCodemods);
    fn plan_runtime_forms_restore(
        &self,
        rf_section: &fnv_save::RuntimeFormsSection,
    ) -> (std::collections::BTreeMap<u32, u32>, std::collections::BTreeSet<u32>);
    fn menu_source(
        &self,
        base: Box<dyn fnv_ui::Source + Send + Sync>,
    ) -> Box<dyn fnv_ui::Source + Send + Sync>;
    fn load_menu_warnings(
        &self,
        script: Option<&crate::script::ScriptState>,
        header: &fnv_save::SaveHeader,
    ) -> Vec<String>;
    fn package_rows(&self) -> usize;
    fn settings_rows(&self) -> Vec<CodemodSettingsRowView>;
    fn permissions_for(&self, id: &str) -> String;
    fn network_approval_info(&self, id: &str) -> Option<(String, String)>;
    fn configurable_codemods(&self) -> Vec<(String, String)>;
    fn can_configure(&self, id: &str) -> bool;
    fn schema_view(&self, id: &str) -> Option<ConfigSchemaView>;
    fn configurable_value(&self, id: &str, key: &str, setting: &ConfigKeyView) -> String;
    fn set_enabled_in_world(&self, world: &mut World, id: &str, approved: Option<&str>) -> (std::io::Result<()>, bool);
    fn change_config_in_world(&self, world: &mut World, id: &str, key: &str, value: &str) -> std::io::Result<()>;
    fn set_network_approved_in_world(&self, world: &mut World, id: &str, sig: Option<&str>) -> std::io::Result<()>;
}

#[derive(Resource, Clone)]
pub struct CodemodLaunchHooks(pub Arc<dyn LaunchHooks>);

/// Run condition: true only when a live Code Mod Wasm host is active on `ScriptState`.
pub fn host_active_or_standalone(script: Option<Res<crate::script::ScriptState>>) -> bool {
    script.is_none_or(|s| {
        s.rt.as_ref()
            .is_some_and(|rt| rt.codemods.as_ref().is_some_and(|c| c.is_host_active()))
    })
}

pub fn host_active(script: Option<Res<crate::script::ScriptState>>) -> bool {
    script.is_some_and(|s| {
        s.rt.as_ref()
            .is_some_and(|rt| rt.codemods.as_ref().is_some_and(|c| c.is_host_active()))
    })
}

/// [`host_active_or_standalone`], and one run more after the host has ended, for a system that keeps
/// something of a mod's: the end of the mods' scopes is queued as the host shuts down, and
/// is taken in that run.
pub fn host_active_or_ending(script: Option<Res<crate::script::ScriptState>>, mut was: Local<bool>) -> bool {
    let active = host_active_or_standalone(script);
    std::mem::replace(&mut *was, active) || active
}

/// Inline numeric hook helper (`FallDamage`, `HitChance`, etc.). Zero cost when no codemod is active.
pub fn run_hook(
    script: Option<&mut crate::script::ScriptState>,
    sim: &mut SimState,
    hook: fnv_game::code_mod::Hook,
    original: f32,
) -> f32 {
    let Some(rt) = script
        .and_then(|state| state.rt.as_mut())
        .filter(|rt| rt.codemods.as_ref().is_some_and(|m| m.is_host_active()))
    else {
        return original;
    };
    let base = f64::from(original);
    let result = crate::script::with_world(rt, sim, |rt| rt.game.code_mod_hook(hook, base));
    if result.to_bits() == base.to_bits() {
        original
    } else {
        result as f32
    }
}

/// Inline pre-damage hook helper. Zero cost when no codemod is active.
pub fn run_pre_damage(
    rt: &mut Runtime,
    sim: &mut SimState,
    event: impl Fn(&SimState) -> PreDamageInput,
) -> Option<FoldedDamageOutput> {
    if !rt.codemods.as_ref().is_some_and(|m| m.is_host_active()) {
        return None;
    }
    let mut mods = rt.codemods.take()?;
    let out = mods.run_pre_damage(rt, sim, &event);
    rt.codemods = Some(mods);
    out
}

/// Inline custom activator dispatch helper. Zero cost when no codemod is active.
pub fn dispatch_custom_activate(
    rt: &mut Runtime,
    sim: &mut SimState,
    owner_mod_id: String,
    target: u32,
    actor: u32,
) {
    if !rt.codemods.as_ref().is_some_and(|m| m.is_host_active()) {
        return;
    }
    let Some(mut mods) = rt.codemods.take() else {
        return;
    };
    crate::script::with_world(rt, sim, |rt| {
        mods.dispatch_custom_activate(&mut rt.game, owner_mod_id, target, actor)
    });
    rt.codemods = Some(mods);
}

/// Console command dispatch (`codemods` / mod commands).
pub fn console_command(rt: &mut Runtime, word: &str, args: &[String]) -> Option<Vec<String>> {
    if let Some(mut mods) = rt.codemods.take() {
        let out = mods.console_command(&mut rt.game, word, args);
        rt.codemods = Some(mods);
        return out;
    }
    if word.eq_ignore_ascii_case("codemods") {
        return Some(vec!["codemod[host]: no code mods available".into()]);
    }
    if word.eq_ignore_ascii_case("codemod") {
        let [verb, id] = args else {
            return Some(vec!["codemod[host]: usage: codemod reload <id>".into()]);
        };
        if !verb.eq_ignore_ascii_case("reload") {
            return Some(vec!["codemod[host]: usage: codemod reload <id>".into()]);
        }
        return Some(vec![format!(
            "codemod[{id}]: reload requires --codemod for this mod"
        )]);
    }
    None
}

/// Exercise the game's price hook through the live menu without a Wasm dependency.
/// The matching guest is exercised in nvf-codemods' m3b_tests.
#[cfg(test)]
pub(crate) fn install_barter_test_hook(script: &mut crate::script::ScriptState) {
    use fnv_game::{Game, code_mod::Hook, functions::Ctx};
    use fnv_script::vm::XVal;

    struct DoublePrice;
    impl fnv_game::functions::codemod::Runtime for DoublePrice {
        fn hook(&self, _: &mut Game<'_>, hook: Hook, value: f64) -> f64 {
            match hook {
                Hook::BarterPrice { .. } => value * 2.0,
                _ => value,
            }
        }

        fn call(&self, _: &mut Game<'_>, name: &str, _: &Ctx, _: Vec<XVal>) -> Result<XVal, String> {
            Err(format!("unexpected script call: {name}"))
        }
    }

    script.rt.as_mut().unwrap().game.set_code_mod_runtime(Some(Arc::new(DoublePrice)));
}
