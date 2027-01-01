//! Host-owned API 0.2 scope state: layers, owned handles, call transactions
//! and generation-scoped retirement.
//!
//! Every store holds a [`TierScope`] for its [`OwnerScope`]. Guest
//! `mod-scope` calls and subsystem producers mutate the shared
//! [`ScopeState`]; committed changes reach the pluggable [`ScopeAdapter`].
//! Retirement is host-owned, idempotent and independent of guest code: an
//! explicit path names its reason and the store's drop is the backstop.

use super::{Game, GuestCall};
use crate::modifiers::{
    LayerEntry, LayerName, LayerRow, LayeredModifierRegistry, ModifierError, OwnerScope,
    SessionEpoch, TierKind,
};
use crate::owned_handles::{
    HandleError, HandleKind, HandleToken, OwnedEntry, OwnedHandleRegistry, OwnedResource,
};
use crate::phase2a::{Phase2aAction, Phase2aCommand, Phase2aHost, WeatherStateSnapshot};
use crate::phase2b::{Phase2bAction, Phase2bCommand, Phase2bHost};
use crate::phase2b1::{Phase2b1Action, Phase2b1Command, Phase2b1Host};
use crate::phase2c::{Phase2cAction, Phase2cCommand, Phase2cHost, RuntimeFormSpec, SpawnTarget};
use crate::phase2c1::{Phase2c1Action, Phase2c1Command, Phase2c1Host};
use crate::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost};
use crate::phase3a::{ModRateLimiter, Phase3aAction, Phase3aCommand, Phase3aHost};
use crate::phase3_1_world::Phase3_1AssetsHost;
use crate::phase3b::{Phase3bAction, Phase3bCommand, Phase3bHost};
use crate::phase3c::{Phase3cAction, Phase3cCommand, Phase3cHost};
use crate::phase3e::{Phase3eAction, Phase3eCommand, Phase3eHost};
use crate::phase3f::{
    Phase3fAction, Phase3fCommand, Phase3fHost, UiMenuEvent, MAX_GLOBAL_PREVIEW_3D,
    MAX_PREVIEW_3D_PER_PANEL, MAX_WIDGETS_PER_PANEL,
};
use crate::phase4a::{Phase4aAction, Phase4aCommand, Phase4aHost};
use crate::phase4b::{Phase4bCommand, Phase4bHost};
use crate::phase4c_bridge::Phase4cBridgeHost;
use crate::phase4c_procedural::{Phase4cProceduralCommand, Phase4cProceduralHost};
use crate::phase4c_world::{Phase4cWorldCommand, Phase4cWorldHost};
use crate::phase3h::{
    ActiveReverbInfo, Phase3hAction, Phase3hCommand, Phase3hHost, ReverbPresetParams,
    SimAgentEvent, SimAgentSnapshot, SimAgentState, MAX_GLOBAL_REVERB_ZONES,
    MAX_REVERB_ZONES_PER_MOD,
};
use crate::phase3_1_audio::{
    AudioLiveAction, AudioLiveCommand, AudioLiveHost, AudioLiveRuleTracker, CategoryAudioRule,
};
use crate::phase3d::{ExportedFnInfo, InteropRegistry, InteropTopicDelivery, InteropUndo};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// A layer target: a stable property path such as `weather.fog.start`.
/// Subsystem slices define their own paths.
pub type ScopeTarget = String;

/// Why an owner's resources were retired.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RetireReason {
    /// `Host::unload` / `Host::unload_in_game`.
    Unload,
    /// The generation was replaced by a hot reload.
    Reload,
    /// The gameplay store trapped or its host operation failed.
    GameplayTrap,
    /// The visual store trapped or overran its epoch deadline.
    VisualFault,
    /// Gameplay reclaimed the visual store's memory.
    VisualEviction,
    /// The motion store failed too many calls in a row.
    MotionFault,
    /// `Host::shutdown`.
    Shutdown,
    /// A save restore started a new session.
    Restore,
    /// The instance failed before its init completed.
    InitFailed,
    /// The store was dropped without an explicit reason (host drop backstop).
    Dropped,
}

/// A committed change, delivered to the [`ScopeAdapter`] in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScopeEvent {
    /// `mod-scope.clear-layer` removed layers; recompute these targets.
    LayersCleared {
        owner: OwnerScope,
        name: LayerName,
        targets: Vec<ScopeTarget>,
    },
    /// `mod-scope.release-handle` released handles, dependents first.
    HandlesReleased {
        owner: OwnerScope,
        released: Vec<(HandleToken, OwnedResource)>,
    },
    /// Every layer and handle of `owner` was retired.
    OwnerRetired {
        owner: OwnerScope,
        reason: RetireReason,
        targets: Vec<ScopeTarget>,
        released: Vec<(HandleToken, OwnedResource)>,
    },
}

/// Receives committed scope changes. Engine subsystems (Phase 2A–2D)
/// implement this to recompute layered properties and despawn resources at
/// their next safe boundary. Implementations must be idempotent per event.
pub trait ScopeAdapter: Send {
    fn apply(&mut self, event: &ScopeEvent);
}

/// The default adapter: the in-memory registries are the only state.
#[derive(Debug, Default)]
pub struct NullScopeAdapter;

impl ScopeAdapter for NullScopeAdapter {
    fn apply(&mut self, _: &ScopeEvent) {}
}

/// Records every committed event; cloned handles share the log.
#[derive(Clone, Debug, Default)]
pub struct RecordingScopeAdapter(Arc<Mutex<Vec<ScopeEvent>>>);

impl RecordingScopeAdapter {
    pub fn events(&self) -> Vec<ScopeEvent> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn take(&self) -> Vec<ScopeEvent> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl ScopeAdapter for RecordingScopeAdapter {
    fn apply(&mut self, event: &ScopeEvent) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event.clone());
    }
}

enum Undo {
    LayerRestore(ScopeTarget, LayerName, LayerEntry<f64>),
    LayerRemove(ScopeTarget, LayerName),
    HandleRestore(HandleToken, OwnedEntry),
    HandleRemove(HandleToken),
    AudioLiveRuleRestore(String),
    AudioLiveRuleRemove(String),
    Interop(InteropUndo),
}

enum ScopeAction {
    RadioSource {
        key: String,
        spec: Option<crate::phase4b::RadioSource>,
    },
    Phase2a(Phase2aCommand),
    Phase2b(Phase2bCommand),
    Phase2b1(Phase2b1Command),
    Phase2c(Phase2cCommand),
    Phase2c1(Phase2c1Command),
    Phase2d {
        owner: OwnerScope,
        command: Phase2dCommand,
    },
    Phase3a {
        owner: OwnerScope,
        command: Phase3aCommand,
    },
    Phase3b {
        owner: OwnerScope,
        command: Phase3bCommand,
    },
    Phase3c {
        owner: OwnerScope,
        command: Phase3cCommand,
    },
    Phase3e {
        owner: OwnerScope,
        command: Phase3eCommand,
    },
    Phase3f {
        owner: OwnerScope,
        command: Phase3fCommand,
    },
    Phase3h {
        owner: OwnerScope,
        command: Phase3hCommand,
    },
    AudioLive {
        owner: OwnerScope,
        command: AudioLiveCommand,
    },
    Phase4a {
        owner: OwnerScope,
        command: Phase4aCommand,
    },
    InteropPublish {
        publisher_mod_id: String,
        topic: String,
        payload: Vec<u8>,
    },
    Scope(ScopeEvent),
}

type StagedSimUpdate = (Option<[f32; 3]>, Option<Vec<u8>>);

pub(super) const MAX_TRANSACTION_ACTIONS: usize = 4096;
const MAX_CONTAINER_WRITES: u8 = 32;

/// Changes staged by one guest call. Commit publishes the events; rollback
/// restores the registries and drops the events.
#[derive(Default)]
struct Transaction {
    radio_picks: Vec<HandleToken>,
    /// Writes of the current callback. A failed callback does not get them back.
    container_writes: u8,
    radio_writes: u8,
    // Only the final prompt matters. Resolve its bindings after the other commands.
    prompt: Option<(u32, Box<crate::phase2b::PromptSpec>)>,
    undo: Vec<Undo>,
    actions: Vec<ScopeAction>,
    pending: Pending,
    savepoint: Option<Box<CallbackSavepoint>>,
}

// The logs only grow. Snapshot the mutable staging indexes as well so a later
// export sees the same quota and lookup results after a recoverable error.
#[derive(Clone, Default)]
struct CallbackSavepoint {
    undo_len: usize,
    actions_len: usize,
    radio_picks_len: usize,
    pending: Pending,
}

#[derive(Clone, Default)]
struct Pending {
    rollback_on_script_error: bool,
    weather: crate::surface_weather::Pending,
    /// The parts of each vehicle whose pivots this call set, as they will be after it.
    staged_parts: BTreeMap<HandleToken, crate::phase2d::PartAngles>,
    // Only this call's spawns and releases override the host's live mapping.
    staged_spawns: BTreeMap<u32, SpawnTarget>,
    staged_equipment: BTreeMap<u32, usize>,
    staged_state_sets: BTreeSet<(String, String)>,
    staged_state_deletes: BTreeSet<(String, String)>,
    staged_entities: BTreeMap<HandleToken, String>,
    staged_interior_cells: BTreeSet<String>,
    staged_door_portals: BTreeSet<String>,
    staged_navmesh_regions: BTreeMap<HandleToken, String>,
    staged_sculpt_sets: BTreeSet<String>,
    staged_sculpt_clears: BTreeSet<String>,
    staged_post_shaders: BTreeMap<HandleToken, String>,
    staged_removed_post_shaders: BTreeSet<HandleToken>,
    staged_render_cameras: BTreeMap<HandleToken, String>,
    staged_removed_render_cameras: BTreeSet<HandleToken>,
    staged_material_sets: BTreeSet<String>,
    staged_material_clears: BTreeSet<String>,
    staged_bones: BTreeSet<(u32, String)>,
    staged_ik_sets: BTreeSet<String>,
    staged_ik_clears: BTreeSet<String>,
    staged_ik_cleared_all: bool,
    staged_ragdoll_sets: BTreeSet<String>,
    staged_ragdoll_clears: BTreeSet<String>,
    staged_ui_upserts: BTreeMap<(HandleToken, String), bool>,
    staged_ui_removes: BTreeSet<(HandleToken, String)>,
    staged_ui_destroyed_panels: BTreeSet<HandleToken>,
    staged_sim_agents: BTreeMap<HandleToken, SimAgentSnapshot>,
    staged_sim_updates: BTreeMap<HandleToken, StagedSimUpdate>,
    staged_removed_sim_agents: BTreeSet<HandleToken>,
    staged_reverb_sets: BTreeSet<String>,
    staged_reverb_clears: BTreeSet<String>,
    staged_reverb_cleared_all: bool,
}

/// Registries and adapter shared by every store of one host.
pub struct ScopeState {
    pub(super) weather: Option<crate::surface_weather::SurfaceWeather>,
    layers: LayeredModifierRegistry<ScopeTarget, f64>,
    handles: OwnedHandleRegistry,
    adapter: Box<dyn ScopeAdapter>,
    phase2a: Option<Arc<dyn Phase2aHost>>,
    phase2b: Option<Arc<dyn Phase2bHost>>,
    phase2b1: Option<Arc<dyn Phase2b1Host>>,
    phase2c: Option<Arc<dyn Phase2cHost>>,
    phase2c1: Option<Arc<dyn Phase2c1Host>>,
    phase2d: Option<Arc<dyn Phase2dHost>>,
    phase3a: Option<Arc<dyn Phase3aHost>>,
    phase3b: Option<Arc<dyn Phase3bHost>>,
    phase3c: Option<Arc<dyn Phase3cHost>>,
    phase3e: Option<Arc<dyn Phase3eHost>>,
    phase3f: Option<Arc<dyn Phase3fHost>>,
    phase3h: Option<Arc<dyn Phase3hHost>>,
    phase3_1_assets: Option<Arc<dyn Phase3_1AssetsHost>>,
    audio_live: Option<Arc<dyn AudioLiveHost>>,
    audio_live_rules: AudioLiveRuleTracker,
    new_sounds_this_frame: BTreeMap<String, usize>,
    phase4a: Option<Arc<dyn Phase4aHost>>,
    phase4b: Option<Arc<dyn Phase4bHost>>,
    phase4c_procedural: Option<Arc<dyn Phase4cProceduralHost>>,
    phase4c_bridge: Option<Arc<dyn Phase4cBridgeHost>>,
    phase4c_world: Option<Arc<dyn Phase4cWorldHost>>,
    // Only the current definition's handle can retire a donor-backed key.
    committed_face_forms: BTreeMap<OwnerScope, BTreeMap<u32, HandleToken>>,
    committed_sim_agent_keys: BTreeMap<OwnerScope, BTreeMap<HandleToken, String>>,
    committed_reverb_layers: BTreeMap<OwnerScope, BTreeSet<String>>,
    interop: InteropRegistry,
    rate_limiter: ModRateLimiter,
    open: BTreeMap<OwnerScope, Transaction>,
    // Only stores register owners. Absence denies stale producers and duplicate retirement.
    active: BTreeSet<OwnerScope>,
}

impl Default for ScopeState {
    fn default() -> Self {
        Self::new(Box::new(NullScopeAdapter))
    }
}

impl ScopeState {
    pub fn new(adapter: Box<dyn ScopeAdapter>) -> Self {
        Self {
            layers: LayeredModifierRegistry::default(),
            handles: OwnedHandleRegistry::default(),
            adapter,
            phase2a: None,
            phase2b: None,
            phase2b1: None,
            phase2c: None,
            phase2c1: None,
            phase2d: None,
            phase3a: None,
            phase3b: None,
            phase3c: None,
            phase3e: None,
            phase3f: None,
            phase3h: None,
            phase3_1_assets: None,
            audio_live: None,
            audio_live_rules: AudioLiveRuleTracker::default(),
            new_sounds_this_frame: BTreeMap::new(),
            phase4a: None,
            weather: None,
            phase4b: None,
            phase4c_procedural: None,
            phase4c_bridge: None,
            phase4c_world: None,
            committed_face_forms: BTreeMap::new(),
            committed_sim_agent_keys: BTreeMap::new(),
            committed_reverb_layers: BTreeMap::new(),
            interop: InteropRegistry::default(),
            rate_limiter: ModRateLimiter::default(),
            open: BTreeMap::new(),
            active: BTreeSet::new(),
        }
    }

    pub(super) fn set_adapter(&mut self, adapter: Box<dyn ScopeAdapter>) {
        self.adapter = adapter;
    }

    pub(super) fn set_phase2a(&mut self, host: Arc<dyn Phase2aHost>) {
        self.phase2a = Some(host);
    }

    pub(super) fn set_phase2b(&mut self, host: Arc<dyn Phase2bHost>) {
        self.phase2b = Some(host);
    }

    pub(super) fn phase2b(&self) -> Option<Arc<dyn Phase2bHost>> {
        self.phase2b.clone()
    }

    pub(super) fn set_phase2b1(&mut self, host: Arc<dyn Phase2b1Host>) {
        self.phase2b1 = Some(host);
    }

    pub(super) fn phase2b1(&self) -> Option<Arc<dyn Phase2b1Host>> {
        self.phase2b1.clone()
    }

    pub(super) fn set_phase2c(&mut self, host: Arc<dyn Phase2cHost>) {
        self.phase2c = Some(host);
    }

    pub(super) fn phase2c(&self) -> Option<Arc<dyn Phase2cHost>> {
        self.phase2c.clone()
    }

    pub(super) fn set_phase2c1(&mut self, host: Arc<dyn Phase2c1Host>) {
        self.phase2c1 = Some(host);
    }

    pub(super) fn phase2c1(&self) -> Option<Arc<dyn Phase2c1Host>> {
        self.phase2c1.clone()
    }

    pub(super) fn set_phase2d(&mut self, host: Arc<dyn Phase2dHost>) {
        self.phase2d = Some(host);
    }

    pub(super) fn phase2d(&self) -> Option<Arc<dyn Phase2dHost>> {
        self.phase2d.clone()
    }

    pub(super) fn set_phase3a(&mut self, host: Arc<dyn Phase3aHost>) {
        self.phase3a = Some(host);
    }

    pub(super) fn phase3a(&self) -> Option<Arc<dyn Phase3aHost>> {
        self.phase3a.clone()
    }

    pub(super) fn set_phase3b(&mut self, host: Arc<dyn Phase3bHost>) {
        self.phase3b = Some(host);
    }

    pub(super) fn phase3b(&self) -> Option<Arc<dyn Phase3bHost>> {
        self.phase3b.clone()
    }

    pub(super) fn set_phase3c(&mut self, host: Arc<dyn Phase3cHost>) {
        self.phase3c = Some(host);
    }

    pub(super) fn set_phase3e(&mut self, host: Arc<dyn Phase3eHost>) {
        self.phase3e = Some(host);
    }

    pub(super) fn set_phase3f(&mut self, host: Arc<dyn Phase3fHost>) {
        self.phase3f = Some(host);
    }

    pub(super) fn drain_phase3f_events(&self) -> Vec<UiMenuEvent> {
        self.phase3f
            .as_ref()
            .map_or_else(Vec::new, |h| h.drain_events())
    }

    pub(super) fn set_phase3h(&mut self, host: Arc<dyn Phase3hHost>) {
        self.phase3h = Some(host);
    }

    pub(super) fn phase3e(&self) -> Option<Arc<dyn Phase3eHost>> {
        self.phase3e.clone()
    }

    pub(super) fn set_phase4a(&mut self, host: Arc<dyn Phase4aHost>) {
        self.phase4a = Some(host);
    }

    pub(super) fn phase4a(&self) -> Option<Arc<dyn Phase4aHost>> {
        self.phase4a.clone()
    }

    pub(super) fn set_phase4b(&mut self, host: Arc<dyn Phase4bHost>) {
        self.phase4b = Some(host);
    }

    pub(super) fn take_tune(&mut self, owner: &OwnerScope, token: HandleToken) -> bool {
        let Some(tx) = self.open.get_mut(owner) else {
            return false;
        };
        if self
            .phase4b
            .as_ref()
            .is_some_and(|host| host.take_tune(owner, token))
        {
            tx.radio_picks.push(token);
            return true;
        }
        false
    }

    pub(super) fn phase4b(&self) -> Option<Arc<dyn Phase4bHost>> {
        self.phase4b.clone()
    }

    pub(super) fn set_phase4c_procedural(&mut self, host: Arc<dyn Phase4cProceduralHost>) {
        self.phase4c_procedural = Some(host);
    }

    pub(super) fn phase4c_procedural(&self) -> Option<Arc<dyn Phase4cProceduralHost>> {
        self.phase4c_procedural.clone()
    }

    pub(super) fn set_phase4c_world(&mut self, host: Arc<dyn Phase4cWorldHost>) {
        self.phase4c_world = Some(host);
    }

    pub(super) fn phase4c_world(&self) -> Option<Arc<dyn Phase4cWorldHost>> {
        self.phase4c_world.clone()
    }

    pub(super) fn set_phase4c_bridge(&mut self, host: Arc<dyn Phase4cBridgeHost>) {
        self.phase4c_bridge = Some(host);
    }

    pub(super) fn phase4c_bridge(&self) -> Option<Arc<dyn Phase4cBridgeHost>> {
        self.phase4c_bridge.clone()
    }

    pub(super) fn drain_phase3h_events(&self) -> Vec<SimAgentEvent> {
        self.phase3h
            .as_ref()
            .map_or_else(Vec::new, |h| h.drain_events())
    }

    pub(super) fn set_phase3_1_assets(&mut self, host: Arc<dyn Phase3_1AssetsHost>) {
        self.phase3_1_assets = Some(host);
    }

    pub(super) fn phase3_1_assets(&self) -> Option<Arc<dyn Phase3_1AssetsHost>> {
        self.phase3_1_assets.clone()
    }

    pub(super) fn drain_phase3_1_events(&self) -> Vec<crate::phase3_1_world::ExtensionEvent> {
        let mut out = self
            .phase3_1_assets
            .as_ref()
            .map_or_else(Vec::new, |h| h.drain_events());
        if let Some(p3b) = &self.phase3b {
            out.extend(p3b.drain_v031_events());
        }
        out
    }

    pub(super) fn get_active_reverb_zone(&self) -> Option<ActiveReverbInfo> {
        self.phase3h
            .as_ref()
            .and_then(|h| h.get_active_reverb_zone())
    }

    pub(super) fn preset_at(&self, pos: [f32; 3]) -> Option<ReverbPresetParams> {
        self.phase3h.as_ref().and_then(|h| h.preset_at(pos))
    }

    pub(super) fn set_audio_live(&mut self, host: Arc<dyn AudioLiveHost>) {
        self.audio_live = Some(host);
    }

    pub(super) fn audio_live(&self) -> Option<Arc<dyn AudioLiveHost>> {
        self.audio_live.clone()
    }

    pub(super) fn is_sound_playing(&self, owner: &OwnerScope, token: HandleToken) -> bool {
        if self
            .handles
            .get(owner, token, HandleKind::Sound)
            .is_err()
        {
            return false;
        }
        self.phase2a
            .as_ref()
            .is_none_or(|h| h.is_sound_playing(owner, token))
    }

    pub(super) fn reset_frame_sound_rate(&mut self) {
        self.new_sounds_this_frame.clear();
    }

    pub(super) fn check_and_bump_new_sound_rate(&mut self, mod_id: &str) -> Result<(), String> {
        let count = self
            .new_sounds_this_frame
            .entry(mod_id.to_string())
            .or_insert(0);
        if *count >= crate::phase2a::MAX_NEW_SOUNDS_PER_MOD_PER_FRAME {
            return Err(format!(
                "audio-3d per-frame start rate limit exceeded (max {} new sounds/frame)",
                crate::phase2a::MAX_NEW_SOUNDS_PER_MOD_PER_FRAME
            ));
        }
        *count += 1;
        Ok(())
    }

    pub(super) fn record_audio_live_command(
        &mut self,
        owner: &OwnerScope,
        command: AudioLiveCommand,
    ) {
        match self.open.get_mut(owner) {
            Some(transaction) => transaction.actions.push(ScopeAction::AudioLive {
                owner: owner.clone(),
                command,
            }),
            None => {
                if let Some(host) = &self.audio_live {
                    host.apply_actions(&[AudioLiveAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn set_audio_live_rule(
        &mut self,
        owner: &OwnerScope,
        load_ordinal: u32,
        category: String,
        rule: CategoryAudioRule,
    ) {
        let newly_added = self.audio_live_rules.set_rule(owner, &category);
        if newly_added {
            if let Some(transaction) = self.open.get_mut(owner) {
                transaction
                    .undo
                    .push(Undo::AudioLiveRuleRemove(category.clone()));
            }
        }
        self.record_audio_live_command(
            owner,
            AudioLiveCommand::SetCategoryRule {
                load_ordinal,
                category,
                rule,
            },
        );
    }

    pub(super) fn clear_audio_live_rule(&mut self, owner: &OwnerScope, category: String) -> bool {
        if !self.audio_live_rules.clear_rule(owner, &category) {
            return false;
        }
        if let Some(transaction) = self.open.get_mut(owner) {
            transaction
                .undo
                .push(Undo::AudioLiveRuleRestore(category.clone()));
        }
        self.record_audio_live_command(owner, AudioLiveCommand::ClearCategoryRule { category });
        true
    }

    pub(super) fn retire_audio_live_mod(&mut self, mod_id: &str) {
        self.audio_live_rules.retire_mod(mod_id);
        if let Some(host) = &self.audio_live {
            host.retire_mod(mod_id);
        }
        if let Some(phase3h) = &self.phase3h {
            phase3h.clear_listener_override_for_mod(mod_id);
        }
    }

    pub(super) fn inspect_modifiers(&self) -> Vec<crate::phase3g::ModifierLayerSnapshot> {
        self.layers
            .iter_all()
            .map(|(target, id, entry)| {
                let mode = match entry.layer.mode {
                    crate::modifiers::BlendMode::Add => "add",
                    crate::modifiers::BlendMode::Multiply => "multiply",
                    crate::modifiers::BlendMode::Override => "override",
                };
                crate::phase3g::ModifierLayerSnapshot {
                    mod_id: id.owner.mod_id.to_string(),
                    target: target.clone(),
                    layer: id.name.as_str().to_owned(),
                    priority: entry.layer.priority,
                    weight: entry.layer.weight,
                    mode,
                    value: entry.layer.value,
                }
            })
            .collect()
    }

    pub(super) fn inspect_handles(&self) -> (Vec<crate::phase3g::OwnedHandleSummary>, usize) {
        let total = self.handles.len();
        let summary = self
            .handles
            .counts_by_owner_kind()
            .into_iter()
            .map(|((mod_id, kind), count)| crate::phase3g::OwnedHandleSummary {
                mod_id,
                kind,
                domain: kind.domain(),
                count,
            })
            .collect();
        (summary, total)
    }

    pub(super) fn inspect_interop(&self) -> crate::phase3g::InteropInspectorSnapshot {
        let exports = self
            .interop
            .list_exports(None)
            .into_iter()
            .map(|e| (e.mod_id, e.fn_name, e.schema_hint))
            .collect();
        let subscriptions = self.interop.list_subscriptions();
        crate::phase3g::InteropInspectorSnapshot {
            exports,
            subscriptions,
        }
    }

    pub(super) fn has_sim_agent_key(&self, owner: &OwnerScope, key: &str) -> bool {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        if let Some(tx) = tx {
            if tx.staged_sim_agents.values().any(|s| s.agent_key == key) {
                return true;
            }
        }
        if let Some(committed) = self.committed_sim_agent_keys.get(owner) {
            for (tok, k) in committed {
                if k == key
                    && !tx.is_some_and(|t| t.staged_removed_sim_agents.contains(tok))
                {
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn get_sim_agent_effective(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
    ) -> Option<SimAgentSnapshot> {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        if let Some(tx) = tx {
            if tx.staged_removed_sim_agents.contains(&token) {
                return None;
            }
            if let Some(snap) = tx.staged_sim_agents.get(&token) {
                return Some(snap.clone());
            }
        }
        let mut snap = self.phase3h.as_ref()?.get_sim_agent(owner, token)?;
        if let Some(tx) = tx {
            if let Some((pos, payload)) = tx.staged_sim_updates.get(&token) {
                if let Some(p) = pos {
                    snap.pos = *p;
                }
                if let Some(pl) = payload {
                    snap.payload = pl.clone();
                }
            }
        }
        Some(snap)
    }

    pub(super) fn list_sim_agents_effective(&self, owner: &OwnerScope) -> Vec<SimAgentSnapshot> {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let mut by_token: BTreeMap<HandleToken, SimAgentSnapshot> = BTreeMap::new();
        if let Some(phase3h) = &self.phase3h {
            for mut snap in phase3h.list_sim_agents(owner) {
                if tx.is_some_and(|t| t.staged_removed_sim_agents.contains(&snap.token)) {
                    continue;
                }
                if let Some(tx) = tx {
                    if let Some((pos, payload)) = tx.staged_sim_updates.get(&snap.token) {
                        if let Some(p) = pos {
                            snap.pos = *p;
                        }
                        if let Some(pl) = payload {
                            snap.payload = pl.clone();
                        }
                    }
                }
                by_token.insert(snap.token, snap);
            }
        }
        if let Some(tx) = tx {
            for (tok, snap) in &tx.staged_sim_agents {
                if !tx.staged_removed_sim_agents.contains(tok) {
                    by_token.insert(*tok, snap.clone());
                }
            }
        }
        let mut out: Vec<SimAgentSnapshot> = by_token.into_values().collect();
        out.sort_by(|a, b| a.agent_key.cmp(&b.agent_key).then(a.token.cmp(&b.token)));
        out
    }

    pub(super) fn can_insert_reverb_layer(
        &self,
        owner: &OwnerScope,
        layer: &str,
    ) -> Result<(), String> {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let cleared_all = tx.is_some_and(|t| t.staged_reverb_cleared_all);
        let committed_owner = self.committed_reverb_layers.get(owner);
        let committed_exists = !cleared_all
            && committed_owner.is_some_and(|s| s.contains(layer));
        let staged_set = tx.is_some_and(|t| t.staged_reverb_sets.contains(layer));
        let staged_clear = tx.is_some_and(|t| t.staged_reverb_clears.contains(layer));
        if staged_set || (committed_exists && !staged_clear) {
            return Ok(());
        }
        let committed_owner_count = if cleared_all {
            0
        } else {
            committed_owner.map_or(0, BTreeSet::len)
        };
        let added = tx.map_or(0, |t| {
            t.staged_reverb_sets
                .iter()
                .filter(|k| cleared_all || committed_owner.is_none_or(|s| !s.contains(k.as_str())))
                .count()
        });
        let removed = if cleared_all {
            0
        } else {
            tx.map_or(0, |t| {
                t.staged_reverb_clears
                    .iter()
                    .filter(|k| committed_owner.is_some_and(|s| s.contains(k.as_str())))
                    .count()
            })
        };
        let effective_owner = committed_owner_count
            .saturating_add(added)
            .saturating_sub(removed);
        if effective_owner >= MAX_REVERB_ZONES_PER_MOD {
            return Err(format!(
                "reverb zone quota exceeded (max {MAX_REVERB_ZONES_PER_MOD} per mod)"
            ));
        }
        let other_global: usize = self
            .committed_reverb_layers
            .iter()
            .filter(|(k, _)| *k != owner)
            .map(|(_, s)| s.len())
            .sum();
        if other_global.saturating_add(effective_owner) >= MAX_GLOBAL_REVERB_ZONES {
            return Err(format!(
                "global reverb zone quota exceeded (max {MAX_GLOBAL_REVERB_ZONES} total)"
            ));
        }
        Ok(())
    }

    fn apply_committed_phase3h_tracking(
        committed_sim_agent_keys: &mut BTreeMap<OwnerScope, BTreeMap<HandleToken, String>>,
        committed_reverb_layers: &mut BTreeMap<OwnerScope, BTreeSet<String>>,
        owner: &OwnerScope,
        command: &Phase3hCommand,
    ) {
        match command {
            Phase3hCommand::RegisterSimAgent { token, spec } => {
                committed_sim_agent_keys
                    .entry(owner.clone())
                    .or_default()
                    .insert(*token, spec.agent_key.clone());
            }
            Phase3hCommand::UnregisterSimAgent { token } => {
                if let Some(map) = committed_sim_agent_keys.get_mut(owner) {
                    map.remove(token);
                    if map.is_empty() {
                        committed_sim_agent_keys.remove(owner);
                    }
                }
            }
            Phase3hCommand::UpdateSimAgent { .. } => {}
            Phase3hCommand::SetReverbZone { layer, .. } => {
                committed_reverb_layers
                    .entry(owner.clone())
                    .or_default()
                    .insert(layer.as_str().to_owned());
            }
            Phase3hCommand::ClearReverbZone { layer } => {
                if let Some(set) = committed_reverb_layers.get_mut(owner) {
                    set.remove(layer.as_str());
                    if set.is_empty() {
                        committed_reverb_layers.remove(owner);
                    }
                }
            }
            Phase3hCommand::ClearAllReverbZones => {
                committed_reverb_layers.remove(owner);
            }
            Phase3hCommand::SetListenerOverride { .. } => {}
        }
    }

    /// Check per-panel widget (`<= 128`), per-panel 3D preview (`<= 2`), and global
    /// 3D preview (`<= 4`) quotas, accounting for same-tick staged upserts/removes.
    pub(super) fn check_ui_widget_quotas(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        widget_id: &str,
        is_preview: bool,
    ) -> Result<(), String> {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let key = (token, widget_id.to_owned());

        // Determine whether this widget already exists on the panel (and if it was a preview).
        let existing_preview: Option<bool> = if let Some(tx) = tx {
            if tx.staged_ui_destroyed_panels.contains(&token) {
                None
            } else if let Some(&staged_is_preview) = tx.staged_ui_upserts.get(&key) {
                Some(staged_is_preview)
            } else if tx.staged_ui_removes.contains(&key) {
                None
            } else {
                self.phase3f
                    .as_ref()
                    .and_then(|h| h.panel_widget_info(owner, token, widget_id))
            }
        } else {
            self.phase3f
                .as_ref()
                .and_then(|h| h.panel_widget_info(owner, token, widget_id))
        };

        // Compute effective widget count on this panel.
        let mut effective_widgets = if tx.is_some_and(|t| t.staged_ui_destroyed_panels.contains(&token)) {
            0usize
        } else {
            self.phase3f
                .as_ref()
                .map_or(0, |h| h.panel_widget_count(owner, token))
        };
        if let Some(tx) = tx {
            if !tx.staged_ui_destroyed_panels.contains(&token) {
                for (t, wid) in &tx.staged_ui_removes {
                    if *t == token
                        && self
                            .phase3f
                            .as_ref()
                            .and_then(|h| h.panel_widget_info(owner, token, wid))
                            .is_some()
                    {
                        effective_widgets = effective_widgets.saturating_sub(1);
                    }
                }
                for (t, wid) in tx.staged_ui_upserts.keys() {
                    if *t == token
                        && self
                            .phase3f
                            .as_ref()
                            .and_then(|h| h.panel_widget_info(owner, token, wid))
                            .is_none()
                    {
                        effective_widgets += 1;
                    }
                }
            }
        }
        if existing_preview.is_none() && effective_widgets >= MAX_WIDGETS_PER_PANEL {
            return Err(format!(
                "panel widget quota exceeded (max {MAX_WIDGETS_PER_PANEL} widgets per panel)"
            ));
        }

        if is_preview && existing_preview != Some(true) {
            let mut panel_previews = if tx.is_some_and(|t| t.staged_ui_destroyed_panels.contains(&token)) {
                0usize
            } else {
                self.phase3f
                    .as_ref()
                    .map_or(0, |h| h.panel_preview_count(owner, token))
            };
            let mut global_previews = self
                .phase3f
                .as_ref()
                .map_or(0, |h| h.global_preview_count());
            if let Some(tx) = tx {
                for &destroyed in &tx.staged_ui_destroyed_panels {
                    let count = self
                        .phase3f
                        .as_ref()
                        .map_or(0, |h| h.panel_preview_count(owner, destroyed));
                    global_previews = global_previews.saturating_sub(count);
                }
                for (t, wid) in &tx.staged_ui_removes {
                    if !tx.staged_ui_destroyed_panels.contains(t)
                        && self
                            .phase3f
                            .as_ref()
                            .and_then(|h| h.panel_widget_info(owner, *t, wid))
                            == Some(true)
                    {
                        global_previews = global_previews.saturating_sub(1);
                        if *t == token {
                            panel_previews = panel_previews.saturating_sub(1);
                        }
                    }
                }
                for ((t, wid), &staged_is_preview) in &tx.staged_ui_upserts {
                    if tx.staged_ui_destroyed_panels.contains(t) {
                        continue;
                    }
                    let was_preview = self
                        .phase3f
                        .as_ref()
                        .and_then(|h| h.panel_widget_info(owner, *t, wid))
                        == Some(true);
                    if staged_is_preview && !was_preview {
                        global_previews += 1;
                        if *t == token {
                            panel_previews += 1;
                        }
                    } else if !staged_is_preview && was_preview {
                        global_previews = global_previews.saturating_sub(1);
                        if *t == token {
                            panel_previews = panel_previews.saturating_sub(1);
                        }
                    }
                }
            }
            if panel_previews >= MAX_PREVIEW_3D_PER_PANEL {
                return Err(format!(
                    "panel 3D preview quota exceeded (max {MAX_PREVIEW_3D_PER_PANEL} per panel)"
                ));
            }
            if global_previews >= MAX_GLOBAL_PREVIEW_3D {
                return Err(format!(
                    "global 3D preview quota exceeded (max {MAX_GLOBAL_PREVIEW_3D} active globally)"
                ));
            }
        }
        Ok(())
    }

    pub(super) fn interop(&self) -> &InteropRegistry {
        &self.interop
    }

    pub(super) fn interop_mut(&mut self) -> &mut InteropRegistry {
        &mut self.interop
    }

    pub(super) fn interop_export_function(
        &mut self,
        owner: &OwnerScope,
        fn_name: String,
        schema_hint: String,
    ) -> Result<(), String> {
        if self.is_retired(owner) {
            return Err("the owner scope has been retired".into());
        }
        let undo = self
            .interop
            .export_function(&owner.mod_id, fn_name, schema_hint)?;
        if let Some(tx) = self.open.get_mut(owner) {
            tx.undo.push(Undo::Interop(undo));
        }
        Ok(())
    }

    pub(super) fn interop_unexport_function(
        &mut self,
        owner: &OwnerScope,
        fn_name: &str,
    ) -> Result<(), String> {
        if self.is_retired(owner) {
            return Err("the owner scope has been retired".into());
        }
        let undo = self.interop.unexport_function(&owner.mod_id, fn_name)?;
        if let Some(tx) = self.open.get_mut(owner) {
            tx.undo.push(Undo::Interop(undo));
        }
        Ok(())
    }

    pub(super) fn interop_subscribe_topic(
        &mut self,
        owner: &OwnerScope,
        publisher_mod_id: String,
        topic: String,
    ) -> Result<(), String> {
        if self.is_retired(owner) {
            return Err("the owner scope has been retired".into());
        }
        let undo = self
            .interop
            .subscribe_topic(&owner.mod_id, publisher_mod_id, topic)?;
        if let Some(tx) = self.open.get_mut(owner) {
            tx.undo.push(Undo::Interop(undo));
        }
        Ok(())
    }

    pub(super) fn interop_unsubscribe_topic(
        &mut self,
        owner: &OwnerScope,
        publisher_mod_id: &str,
        topic: &str,
    ) -> Result<(), String> {
        if self.is_retired(owner) {
            return Err("the owner scope has been retired".into());
        }
        let undo = self
            .interop
            .unsubscribe_topic(&owner.mod_id, publisher_mod_id, topic)?;
        if let Some(tx) = self.open.get_mut(owner) {
            tx.undo.push(Undo::Interop(undo));
        }
        Ok(())
    }

    pub(super) fn interop_publish_topic(
        &mut self,
        owner: &OwnerScope,
        topic: String,
        payload: Vec<u8>,
    ) -> Result<u32, String> {
        if self.is_retired(owner) {
            return Err("the owner scope has been retired".into());
        }
        let cost = topic.len().saturating_add(payload.len());
        if !self.interop.check_topic_rate(&owner.mod_id, cost) {
            return Err("interop topic publish rate limit exceeded".into());
        }
        let sub_count = self.interop.subscribers_for(&owner.mod_id, &topic).len();
        let queued = match self.open.get_mut(owner) {
            Some(tx) => {
                tx.actions.push(ScopeAction::InteropPublish {
                    publisher_mod_id: owner.mod_id.to_string(),
                    topic,
                    payload,
                });
                sub_count
            }
            None => self
                .interop
                .enqueue_topic_deliveries(&owner.mod_id, &topic, &payload),
        };
        Ok(u32::try_from(queued).unwrap_or(u32::MAX))
    }

    pub(super) fn interop_list_exports(&self, target_mod_id: Option<&str>) -> Vec<ExportedFnInfo> {
        self.interop.list_exports(target_mod_id)
    }

    pub(super) fn drain_interop_topics(&mut self) -> Vec<InteropTopicDelivery> {
        self.interop.drain_pending_topics()
    }

    pub(super) fn player_view(&self) -> Option<crate::phase3c::PlayerView> {
        self.phase3c.as_deref()?.player_view()
    }

    pub(super) fn shader_budget(&self) -> crate::phase3c::ShaderBudget {
        self.phase3c.as_deref().map(|host| host.shader_budget()).unwrap_or_default()
    }

    pub(super) fn has_effective_post_shader(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        shader_key: &str,
    ) -> bool {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        if tx.is_some_and(|t| t.staged_post_shaders.values().any(|k| k == shader_key)) {
            return true;
        }
        if let Some(tok) = self
            .phase3c
            .as_deref()
            .and_then(|h| h.post_shader_token(mod_id, shader_key))
        {
            return !tx.is_some_and(|t| t.staged_removed_post_shaders.contains(&tok));
        }
        false
    }

    pub(super) fn has_effective_render_camera(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        camera_key: &str,
    ) -> bool {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        if tx.is_some_and(|t| t.staged_render_cameras.values().any(|k| k == camera_key)) {
            return true;
        }
        if let Some(tok) = self
            .phase3c
            .as_deref()
            .and_then(|h| h.render_camera_token(mod_id, camera_key))
        {
            return !tx.is_some_and(|t| t.staged_removed_render_cameras.contains(&tok));
        }
        false
    }

    pub(super) fn can_insert_material_layer(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        layer: &str,
    ) -> bool {
        let committed_exists = self
            .phase3c
            .as_deref()
            .is_some_and(|h| h.has_material_layer(mod_id, layer));
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let staged_set = tx.is_some_and(|t| t.staged_material_sets.contains(layer));
        let staged_clear = tx.is_some_and(|t| t.staged_material_clears.contains(layer));
        if staged_set || (committed_exists && !staged_clear) {
            return true;
        }
        let committed_count = self
            .phase3c
            .as_deref()
            .map_or(0, |h| h.material_layer_count(mod_id));
        let added = tx.map_or(0, |t| {
            t.staged_material_sets
                .iter()
                .filter(|k| {
                    self.phase3c
                        .as_deref()
                        .is_none_or(|h| !h.has_material_layer(mod_id, k))
                })
                .count()
        });
        let removed = tx.map_or(0, |t| {
            t.staged_material_clears
                .iter()
                .filter(|k| {
                    self.phase3c
                        .as_deref()
                        .is_some_and(|h| h.has_material_layer(mod_id, k))
                })
                .count()
        });
        let effective = committed_count.saturating_add(added).saturating_sub(removed);
        effective < crate::phase3c::MAX_MATERIAL_LAYERS_PER_MOD
    }

    pub(super) fn can_insert_ik_layer(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        layer: &str,
    ) -> bool {
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let cleared_all = tx.is_some_and(|t| t.staged_ik_cleared_all);
        let committed_exists = !cleared_all
            && self
                .phase3e
                .as_deref()
                .is_some_and(|h| h.has_ik_layer(mod_id, layer));
        let staged_set = tx.is_some_and(|t| t.staged_ik_sets.contains(layer));
        let staged_clear = tx.is_some_and(|t| t.staged_ik_clears.contains(layer));
        if staged_set || (committed_exists && !staged_clear) {
            return true;
        }
        let committed_count = if cleared_all {
            0
        } else {
            self.phase3e
                .as_deref()
                .map_or(0, |h| h.ik_layer_count(mod_id))
        };
        let added = tx.map_or(0, |t| {
            t.staged_ik_sets
                .iter()
                .filter(|k| {
                    cleared_all
                        || self
                            .phase3e
                            .as_deref()
                            .is_none_or(|h| !h.has_ik_layer(mod_id, k))
                })
                .count()
        });
        let removed = if cleared_all {
            0
        } else {
            tx.map_or(0, |t| {
                t.staged_ik_clears
                    .iter()
                    .filter(|k| {
                        self.phase3e
                            .as_deref()
                            .is_some_and(|h| h.has_ik_layer(mod_id, k))
                    })
                    .count()
            })
        };
        let effective = committed_count.saturating_add(added).saturating_sub(removed);
        effective < crate::phase3e::MAX_IK_LAYERS_PER_MOD
    }

    pub(super) fn can_insert_ragdoll_layer(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        layer: &str,
    ) -> bool {
        let committed_exists = self
            .phase3e
            .as_deref()
            .is_some_and(|h| h.has_ragdoll_layer(mod_id, layer));
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let staged_set = tx.is_some_and(|t| t.staged_ragdoll_sets.contains(layer));
        let staged_clear = tx.is_some_and(|t| t.staged_ragdoll_clears.contains(layer));
        if staged_set || (committed_exists && !staged_clear) {
            return true;
        }
        let committed_count = self
            .phase3e
            .as_deref()
            .map_or(0, |h| h.ragdoll_layer_count(mod_id));
        let added = tx.map_or(0, |t| {
            t.staged_ragdoll_sets
                .iter()
                .filter(|k| {
                    self.phase3e
                        .as_deref()
                        .is_none_or(|h| !h.has_ragdoll_layer(mod_id, k))
                })
                .count()
        });
        let removed = tx.map_or(0, |t| {
            t.staged_ragdoll_clears
                .iter()
                .filter(|k| {
                    self.phase3e
                        .as_deref()
                        .is_some_and(|h| h.has_ragdoll_layer(mod_id, k))
                })
                .count()
        });
        let effective = committed_count.saturating_add(added).saturating_sub(removed);
        effective < crate::phase3e::MAX_RAGDOLL_LAYERS_PER_MOD
    }

    pub(super) fn has_effective_interior_cell(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        cell_key: &str,
    ) -> bool {
        if self
            .open
            .get(owner)
            .is_some_and(|t| t.pending.staged_interior_cells.contains(cell_key))
        {
            return true;
        }
        self.phase3b
            .as_deref()
            .is_some_and(|h| h.has_interior_cell(mod_id, cell_key))
    }

    pub(super) fn has_effective_door_portal(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        portal_key: &str,
    ) -> bool {
        if self
            .open
            .get(owner)
            .is_some_and(|t| t.pending.staged_door_portals.contains(portal_key))
        {
            return true;
        }
        self.phase3b
            .as_deref()
            .is_some_and(|h| h.has_door_portal(mod_id, portal_key))
    }

    pub(super) fn has_effective_navmesh_region(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        region_key: &str,
    ) -> bool {
        if self
            .open
            .get(owner)
            .is_some_and(|t| t.pending.staged_navmesh_regions.values().any(|k| k == region_key))
        {
            return true;
        }
        self.phase3b
            .as_deref()
            .is_some_and(|h| h.has_navmesh_region(mod_id, region_key))
    }

    pub(super) fn can_insert_sculpt_layer(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        layer: &str,
    ) -> bool {
        let committed_exists = self
            .phase3b
            .as_deref()
            .is_some_and(|h| h.has_sculpt_layer(mod_id, layer));
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let staged_set = tx.is_some_and(|t| t.staged_sculpt_sets.contains(layer));
        let staged_clear = tx.is_some_and(|t| t.staged_sculpt_clears.contains(layer));
        if staged_set || (committed_exists && !staged_clear) {
            return true;
        }
        let committed_count = self
            .phase3b
            .as_deref()
            .map_or(0, |h| h.committed_sculpt_layer_count(mod_id));
        let added = tx.map_or(0, |t| {
            t.staged_sculpt_sets
                .iter()
                .filter(|k| {
                    self.phase3b
                        .as_deref()
                        .is_none_or(|h| !h.has_sculpt_layer(mod_id, k))
                })
                .count()
        });
        let removed = tx.map_or(0, |t| {
            t.staged_sculpt_clears
                .iter()
                .filter(|k| {
                    self.phase3b
                        .as_deref()
                        .is_some_and(|h| h.has_sculpt_layer(mod_id, k))
                })
                .count()
        });
        let effective = committed_count.saturating_add(added).saturating_sub(removed);
        effective < crate::phase3b::MAX_TERRAIN_SCULPT_LAYERS_PER_MOD
    }

    pub(super) fn check_net_rate(&mut self, mod_id: &str, bytes: usize) -> bool {
        self.rate_limiter
            .check_and_consume(mod_id, std::time::Instant::now(), bytes)
    }

    /// Check whether `(table_key, entry_key)` can be inserted without exceeding
    /// `MAX_REPLICATED_ENTRIES_PER_MOD`, accounting for both committed state and
    /// same-turn staged sets/deletes.
    pub(super) fn can_insert_replicated_state(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        table_key: &str,
        entry_key: &str,
    ) -> bool {
        let key = (table_key.to_owned(), entry_key.to_owned());
        let committed_exists = self
            .phase3a
            .as_deref()
            .is_some_and(|h| h.get_replicated_state(mod_id, table_key, entry_key).is_some());
        let tx = self.open.get(owner).map(|tx| &tx.pending);
        let staged_set = tx.is_some_and(|t| t.staged_state_sets.contains(&key));
        let staged_del = tx.is_some_and(|t| t.staged_state_deletes.contains(&key));
        if staged_set || (committed_exists && !staged_del) {
            return true;
        }
        let committed_count = self
            .phase3a
            .as_deref()
            .map_or(0, |h| h.replicated_state_count(mod_id));
        let added = tx.map_or(0, |t| {
            t.staged_state_sets
                .iter()
                .filter(|(tk, ek)| {
                    self.phase3a
                        .as_deref()
                        .is_none_or(|h| h.get_replicated_state(mod_id, tk, ek).is_none())
                })
                .count()
        });
        let removed = tx.map_or(0, |t| {
            t.staged_state_deletes
                .iter()
                .filter(|(tk, ek)| {
                    self.phase3a
                        .as_deref()
                        .is_some_and(|h| h.get_replicated_state(mod_id, tk, ek).is_some())
                })
                .count()
        });
        let effective = committed_count.saturating_add(added).saturating_sub(removed);
        effective < crate::phase3a::MAX_REPLICATED_ENTRIES_PER_MOD
    }

    /// Check whether `entity_key` is already registered in committed state or
    /// earlier in the same guest call transaction.
    pub(super) fn has_effective_entity_key(
        &self,
        owner: &OwnerScope,
        mod_id: &str,
        entity_key: &str,
    ) -> bool {
        if self
            .open
            .get(owner)
            .is_some_and(|t| t.pending.staged_entities.values().any(|k| k == entity_key))
        {
            return true;
        }
        self.phase3a
            .as_deref()
            .is_some_and(|h| h.has_replicated_entity_key(mod_id, entity_key))
    }

    pub(super) fn weather_state(&self) -> WeatherStateSnapshot {
        self.phase2a
            .as_deref()
            .map_or_else(WeatherStateSnapshot::default, Phase2aHost::weather_state)
    }

    pub fn layers(&self) -> &LayeredModifierRegistry<ScopeTarget, f64> {
        &self.layers
    }

    pub fn handles(&self) -> &OwnedHandleRegistry {
        &self.handles
    }

    /// Whether the owner is unavailable to producers, including owners never registered here.
    pub fn is_retired(&self, owner: &OwnerScope) -> bool {
        !self.active.contains(owner)
    }

    pub(super) fn register(&mut self, owner: &OwnerScope) {
        assert!(
            self.active.insert(owner.clone()),
            "duplicate live owner {owner}"
        );
    }

    /// Start staging `owner`'s changes for one guest call. An already open
    /// transaction for the same owner keeps staging.
    pub(super) fn begin(&mut self, owner: &OwnerScope) {
        if self.active.contains(owner) {
            self.open.entry(owner.clone()).or_default();
        }
    }

    pub(super) fn surface_request(
        &mut self,
        owner: &OwnerScope,
        op: &str,
        bytes: &[u8],
    ) -> Result<Vec<u8>, &'static str> {
        let weather = self.weather.as_ref().ok_or("surface weather unavailable")?;
        let tx = self.open.get_mut(owner).ok_or("no active guest transaction")?;
        weather.request(owner, &mut tx.pending.weather, op, bytes)
    }

    /// Publish `owner`'s staged changes to the adapters in exact chronological order.
    pub(super) fn commit(&mut self, owner: &OwnerScope) {
        if let Some(mut transaction) = self.open.remove(owner) {
            if let Some(weather) = &self.weather {
                weather.commit(owner, transaction.pending.weather);
            }
            if let Some((load_ordinal, spec)) = transaction.prompt {
                transaction
                    .actions
                    .push(ScopeAction::Phase2b(Phase2bCommand::Prompt {
                        owner: owner.clone(),
                        load_ordinal,
                        spec,
                    }));
            }
            for action in transaction.actions {
                match action {
                    ScopeAction::RadioSource { key, spec } => {
                        if let Some(host) = &self.phase4b {
                            if let Err(err) = host.execute(Phase4bCommand::SetRadioSource {
                                owner: owner.clone(),
                                key,
                                spec,
                            }) {
                                tracing::warn!("codemod[{owner}]: {err}");
                            }
                        }
                    }
                    ScopeAction::Phase2a(command) => {
                        if let Some(phase2a) = &self.phase2a {
                            phase2a.apply_action(Phase2aAction::Command(command));
                        }
                    }
                    ScopeAction::Phase2b(command) => {
                        if let Some(phase2b) = &self.phase2b {
                            phase2b.apply_action(Phase2bAction::Command(command));
                        }
                    }
                    ScopeAction::Phase2b1(command) => {
                        if let Some(phase2b1) = &self.phase2b1 {
                            phase2b1.apply_action(Phase2b1Action::Command(command));
                        }
                    }
                    ScopeAction::Phase2c(command) => {
                        if let Phase2cCommand::DefineRuntimeForm { form_id, spec, token, .. } = &command {
                            if matches!(spec, RuntimeFormSpec::Npc(npc) if npc.face_from.is_some()) {
                                self.committed_face_forms.entry(owner.clone()).or_default().insert(*form_id, *token);
                            } else if let Some(forms) = self.committed_face_forms.get_mut(owner) {
                                forms.remove(form_id);
                            }
                        }
                        if let Some(phase2c) = &self.phase2c {
                            phase2c.apply_actions(&[Phase2cAction::Command(command)]);
                        }
                    }
                    ScopeAction::Phase2c1(command) => {
                        if let Some(phase2c1) = &self.phase2c1 {
                            phase2c1.apply_actions(&[Phase2c1Action::Command(command)]);
                        }
                    }
                    ScopeAction::Phase2d { owner, command } => {
                        if let Some(phase2d) = &self.phase2d {
                            phase2d.apply_actions(&[Phase2dAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::Phase3a { owner, command } => {
                        if let Some(phase3a) = &self.phase3a {
                            phase3a.apply_actions(&[Phase3aAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::Phase3b { owner, command } => {
                        if let Some(phase3b) = &self.phase3b {
                            phase3b.apply_actions(&[Phase3bAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::Phase3c { owner, command } => {
                        if let Some(phase3c) = &self.phase3c {
                            phase3c.apply_actions(&[Phase3cAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::Phase3e { owner, command } => {
                        if let Some(phase3e) = &self.phase3e {
                            phase3e.apply_actions(&[Phase3eAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::Phase4a { owner, command } => {
                        if let Some(phase4a) = &self.phase4a {
                            phase4a.apply_actions(&[Phase4aAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::Phase3f { owner, command } => {
                        if let Some(phase3f) = &self.phase3f {
                            phase3f.apply_actions(&[Phase3fAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::Phase3h { owner, command } => {
                        Self::apply_committed_phase3h_tracking(
                            &mut self.committed_sim_agent_keys,
                            &mut self.committed_reverb_layers,
                            &owner,
                            &command,
                        );
                        if let Some(phase3h) = &self.phase3h {
                            phase3h.apply_actions(&[Phase3hAction::Command { owner, command }]);
                        }
                    }
                    ScopeAction::AudioLive { owner, command } => {
                        if let Some(audio_live) = &self.audio_live {
                            audio_live.apply_actions(&[AudioLiveAction::Command {
                                owner,
                                command,
                            }]);
                        }
                    }
                    ScopeAction::InteropPublish {
                        publisher_mod_id,
                        topic,
                        payload,
                    } => {
                        self.interop
                            .enqueue_topic_deliveries(&publisher_mod_id, &topic, &payload);
                    }
                    ScopeAction::Scope(event) => {
                        match &event {
                            ScopeEvent::HandlesReleased { owner, released } => {
                                if let Some(forms) = self.committed_face_forms.get_mut(owner) {
                                    for (token, res) in released {
                                        if res.kind == HandleKind::RuntimeForm {
                                            let id = res.backend as u32;
                                            if forms.get(&id) == Some(token) {
                                                forms.remove(&id);
                                            }
                                        }
                                    }
                                }
                                if let Some(map) = self.committed_sim_agent_keys.get_mut(owner) {
                                    for (tok, res) in released {
                                        if res.kind == HandleKind::SimAgent {
                                            map.remove(tok);
                                        }
                                    }
                                    if map.is_empty() {
                                        self.committed_sim_agent_keys.remove(owner);
                                    }
                                }
                            }
                            ScopeEvent::LayersCleared {
                                owner,
                                name,
                                targets,
                            } if targets.iter().any(|t| {
                                t.starts_with(crate::phase3h::REVERB_LAYER_TARGET_PREFIX)
                            }) =>
                            {
                                if let Some(set) = self.committed_reverb_layers.get_mut(owner) {
                                    set.remove(name.as_str());
                                    if set.is_empty() {
                                        self.committed_reverb_layers.remove(owner);
                                    }
                                }
                            }
                            _ => {}
                        }
                        self.adapter.apply(&event);
                        if let Some(phase2a) = &self.phase2a {
                            phase2a.apply_action(Phase2aAction::Scope(event.clone()));
                        }
                        if let Some(phase2b) = &self.phase2b {
                            phase2b.apply_action(Phase2bAction::Scope(event.clone()));
                        }
                        if let Some(phase2b1) = &self.phase2b1 {
                            phase2b1.apply_action(Phase2b1Action::Scope(event.clone()));
                        }
                        if let Some(phase2c) = &self.phase2c {
                            phase2c.apply_actions(&[Phase2cAction::Scope(event.clone())]);
                        }
                        if let Some(phase2c1) = &self.phase2c1 {
                            phase2c1.apply_actions(&[Phase2c1Action::Scope(event.clone())]);
                        }
                        if let Some(phase2d) = &self.phase2d {
                            phase2d.apply_actions(&[Phase2dAction::Scope(event.clone())]);
                        }
                        if let Some(phase3a) = &self.phase3a {
                            phase3a.apply_actions(&[Phase3aAction::Scope(event.clone())]);
                        }
                        if let Some(phase3b) = &self.phase3b {
                            phase3b.apply_actions(&[Phase3bAction::Scope(event.clone())]);
                        }
                        if let Some(phase3c) = &self.phase3c {
                            phase3c.apply_actions(&[Phase3cAction::Scope(event.clone())]);
                        }
                        if let Some(phase3e) = &self.phase3e {
                            phase3e.apply_actions(&[Phase3eAction::Scope(event.clone())]);
                        }
                        if let Some(phase3f) = &self.phase3f {
                            phase3f.apply_actions(&[Phase3fAction::Scope(event.clone())]);
                        }
                        if let Some(phase4a) = &self.phase4a {
                            phase4a.apply_actions(&[Phase4aAction::Scope(event.clone())]);
                        }
                        forward_phase4b_release(&self.phase4b, &event);
        forward_phase4c_release(
            &self.phase4c_procedural,
            &self.phase4c_bridge,
            &self.phase4c_world,
            &event,
        );
                        if let Some(phase3h) = &self.phase3h {
                            phase3h.apply_actions(&[Phase3hAction::Scope(event)]);
                        }
                    }
                }
            }
        }
    }

    /// Reclaim transient handles that the engine adapters reported as finished
    /// (e.g. completed one-shot sounds, expired timed decals, non-looping anims, released grabs).
    pub(super) fn drain_finished_phase2a_handles(&mut self) -> usize {
        let mut released_count = 0;
        if let Some(phase2a) = &self.phase2a {
            for (owner, token) in phase2a.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase2b) = &self.phase2b {
            for (owner, token) in phase2b.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase2b1) = &self.phase2b1 {
            for (owner, token) in phase2b1.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase2c) = &self.phase2c {
            for (owner, token) in phase2c.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase2c1) = &self.phase2c1 {
            for (owner, token) in phase2c1.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase2d) = &self.phase2d {
            for (owner, token) in phase2d.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase3a) = &self.phase3a {
            for (owner, token) in phase3a.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase3b) = &self.phase3b {
            for (owner, token) in phase3b.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase3c) = &self.phase3c {
            for (owner, token) in phase3c.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase3e) = &self.phase3e {
            for (owner, token) in phase3e.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase3f) = &self.phase3f {
            for (owner, token) in phase3f.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase4a) = &self.phase4a {
            for (owner, token) in phase4a.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase4c_world) = &self.phase4c_world {
            for (owner, token) in phase4c_world.drain_finished_handles() {
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        if let Some(phase3h) = &self.phase3h {
            for (owner, token) in phase3h.drain_finished_handles() {
                if let Some(map) = self.committed_sim_agent_keys.get_mut(&owner) {
                    map.remove(&token);
                    if map.is_empty() {
                        self.committed_sim_agent_keys.remove(&owner);
                    }
                }
                released_count += self.handles.release_any(&owner, token).len();
            }
        }
        released_count
    }

    /// Start the next callback of an outer transaction. The first export starts at the
    /// beginning of the outer transaction and needs no savepoint.
    pub(super) fn callback_savepoint(&mut self, owner: &OwnerScope) {
        if let Some(tx) = self.open.get_mut(owner) {
            tx.container_writes = 0;
            tx.radio_writes = 0;
            tx.savepoint = Some(Box::new(CallbackSavepoint {
                undo_len: tx.undo.len(),
                actions_len: tx.actions.len(),
                radio_picks_len: tx.radio_picks.len(),
                pending: tx.pending.clone(),
            }));
        }
    }

    /// Luau reports recoverable script errors before returning normally to the host.
    /// The failed callback's own requests of the kinds below always go. The rest of its
    /// changes go only when one of them needs the whole callback undone.
    pub(super) fn discard_failed_callback(&mut self, owner: &OwnerScope) {
        let Some(tx) = self.open.get_mut(owner) else { return };
        let saved = tx.savepoint.as_deref().cloned().unwrap_or_default();
        let picks = tx.radio_picks.split_off(saved.radio_picks_len);
        if let Some(host) = &self.phase4b {
            for token in picks {
                host.restore_tune(owner, token);
            }
        }
        // Audio callbacks cannot ask for a prompt, so an earlier export never has one here.
        tx.prompt = None;
        let failed = tx.actions.split_off(saved.actions_len);
        if !tx.pending.rollback_on_script_error {
            tx.pending.staged_bones = saved.pending.staged_bones;
            // The next pivot rebuilds this from the commands that are left.
            tx.pending.staged_parts.clear();
            tx.actions.extend(failed.into_iter().filter(|action| {
                !matches!(
                    action,
                    ScopeAction::RadioSource { .. }
                        | ScopeAction::Phase3e { command: Phase3eCommand::SampleBone { .. }, .. }
                        | ScopeAction::Phase2d { command: Phase2dCommand::SetPivot { .. }, .. }
                )
            }));
            return;
        }
        tx.pending = saved.pending;
        let undo = tx.undo.split_off(saved.undo_len);
        self.undo_changes(owner, undo);
    }

    /// Undo `owner`'s staged changes; the adapter never sees them.
    pub(super) fn rollback(&mut self, owner: &OwnerScope) {
        let Some(transaction) = self.open.remove(owner) else {
            return;
        };
        if let Some(host) = &self.phase4b {
            for token in transaction.radio_picks {
                host.restore_tune(owner, token);
            }
        }
        self.undo_changes(owner, transaction.undo);
    }

    fn undo_changes(&mut self, owner: &OwnerScope, undo: Vec<Undo>) {
        for undo in undo.into_iter().rev() {
            match undo {
                Undo::LayerRestore(target, name, entry) => {
                    self.layers.insert_unchecked(owner, target, name, entry);
                }
                Undo::LayerRemove(target, name) => {
                    self.layers.remove_one(owner, &target, &name);
                }
                Undo::HandleRestore(token, entry) => self.handles.restore(token, entry),
                Undo::HandleRemove(token) => self.handles.remove_uncommitted(owner, token),
                Undo::AudioLiveRuleRestore(category) => {
                    self.audio_live_rules.set_rule(owner, &category);
                }
                Undo::AudioLiveRuleRemove(category) => {
                    self.audio_live_rules.clear_rule(owner, &category);
                }
                Undo::Interop(undo) => self.interop.apply_undo(undo),
            }
        }
    }

    fn record(&mut self, owner: &OwnerScope, event: ScopeEvent, undo: Vec<Undo>) {
        match self.open.get_mut(owner) {
            Some(transaction) => {
                transaction.undo.extend(undo);
                transaction.actions.push(ScopeAction::Scope(event));
            }
            None => {
                self.adapter.apply(&event);
                if let Some(phase2a) = &self.phase2a {
                    phase2a.apply_action(Phase2aAction::Scope(event.clone()));
                }
                if let Some(phase2b) = &self.phase2b {
                    phase2b.apply_action(Phase2bAction::Scope(event.clone()));
                }
                if let Some(phase2b1) = &self.phase2b1 {
                    phase2b1.apply_action(Phase2b1Action::Scope(event.clone()));
                }
                if let Some(phase2c) = &self.phase2c {
                    phase2c.apply_actions(&[Phase2cAction::Scope(event.clone())]);
                }
                if let Some(phase2c1) = &self.phase2c1 {
                    phase2c1.apply_actions(&[Phase2c1Action::Scope(event.clone())]);
                }
                if let Some(phase2d) = &self.phase2d {
                    phase2d.apply_actions(&[Phase2dAction::Scope(event.clone())]);
                }
                if let Some(phase3a) = &self.phase3a {
                    phase3a.apply_actions(&[Phase3aAction::Scope(event.clone())]);
                }
                if let Some(phase3b) = &self.phase3b {
                    phase3b.apply_actions(&[Phase3bAction::Scope(event.clone())]);
                }
                if let Some(phase3c) = &self.phase3c {
                    phase3c.apply_actions(&[Phase3cAction::Scope(event.clone())]);
                }
                if let Some(phase3e) = &self.phase3e {
                    phase3e.apply_actions(&[Phase3eAction::Scope(event.clone())]);
                }
                if let Some(phase3f) = &self.phase3f {
                    phase3f.apply_actions(&[Phase3fAction::Scope(event.clone())]);
                }
                if let Some(phase4a) = &self.phase4a {
                    phase4a.apply_actions(&[Phase4aAction::Scope(event.clone())]);
                }
                forward_phase4b_release(&self.phase4b, &event);
        forward_phase4c_release(
            &self.phase4c_procedural,
            &self.phase4c_bridge,
            &self.phase4c_world,
            &event,
        );
                if let Some(phase3h) = &self.phase3h {
                    phase3h.apply_actions(&[Phase3hAction::Scope(event)]);
                }
            }
        }
    }

    pub(super) fn discard_prompt(&mut self, owner: &OwnerScope) {
        if let Some(tx) = self.open.get_mut(owner) {
            tx.prompt = None;
        }
    }

    pub(super) fn stage_radio_source(
        &mut self,
        owner: &OwnerScope,
        key: String,
        spec: Option<crate::phase4b::RadioSource>,
    ) -> Result<(), String> {
        let host = self.phase4b.as_ref().ok_or("radio host unavailable")?;
        let tx = self.open.get(owner).ok_or("no active callback")?;
        if tx.actions.len() >= MAX_TRANSACTION_ACTIONS {
            return Err("per-call command queue full".into());
        }
        if tx.radio_writes >= 32 {
            return Err("too many radio writes in one callback".into());
        }
        // Replay pending stops and starts in order before promising a free slot.
        let mut keys: BTreeSet<_> = host.radio_source_keys().into_iter().collect();
        let mut reserved = 0;
        for (who, pending) in &self.open {
            // The per-callback counter can be zero with earlier writes still pending.
            if pending.actions.is_empty() {
                continue;
            }
            // A nested call may commit before its caller. Reserve the caller's
            // peak demand, without depending on a stop it could roll back.
            let mut live = keys.clone();
            let mut peak = live.len();
            for action in &pending.actions {
                if let ScopeAction::RadioSource { key, spec } = action {
                    let id = (who.clone(), key.clone());
                    if spec.is_some() {
                        live.insert(id);
                        peak = peak.max(live.len());
                    } else {
                        live.remove(&id);
                    }
                }
            }
            if who == owner {
                keys = live;
            } else {
                reserved += peak - keys.len();
            }
        }
        if spec.is_some()
            && keys.len() + reserved >= crate::phase4b::MAX_RADIO_SOURCES
            && !keys.contains(&(owner.clone(), key.clone()))
        {
            return Err("too many radio sources".into());
        }
        let tx = self.open.get_mut(owner).expect("active callback");
        tx.radio_writes += 1;
        tx.actions.push(ScopeAction::RadioSource { key, spec });
        Ok(())
    }

    pub(super) fn discard_sources(&mut self, owner: &OwnerScope) {
        if let Some(tx) = self.open.get_mut(owner) {
            // A guest can request this itself. Never refund its callback's write budget.
            let start = tx.savepoint.as_ref().map_or(0, |saved| saved.actions_len);
            tx.actions
                .extract_if(start.., |a| {
                    matches!(a, ScopeAction::RadioSource { .. })
                })
                .for_each(drop);
        }
    }

    pub(super) fn record_command(&mut self, owner: &OwnerScope, command: Phase2aCommand) {
        match self.open.get_mut(owner) {
            Some(transaction) => transaction.actions.push(ScopeAction::Phase2a(command)),
            None => {
                if let Some(phase2a) = &self.phase2a {
                    phase2a.apply_action(Phase2aAction::Command(command));
                }
            }
        }
    }

    pub(super) fn command_queue_full(&self, owner: &OwnerScope) -> bool {
        self.open
            .get(owner)
            .is_some_and(|tx| tx.actions.len() >= MAX_TRANSACTION_ACTIONS)
    }

    fn push_bounded_action(owner: &OwnerScope, transaction: &mut Transaction, action: ScopeAction) {
        let _ = Self::try_push_bounded_action(owner, transaction, action);
    }

    fn try_push_bounded_action(
        owner: &OwnerScope,
        transaction: &mut Transaction,
        action: ScopeAction,
    ) -> Result<(), &'static str> {
        if transaction.actions.len() < MAX_TRANSACTION_ACTIONS {
            // Index only accepted actions. Commit still publishes the original sequence.
            match &action {
                ScopeAction::Phase2c(Phase2cCommand::SpawnWorldRef { ref_id, .. }) => {
                    transaction.pending.staged_spawns.insert(*ref_id, SpawnTarget::Pending(0));
                    transaction.pending.staged_equipment.remove(ref_id);
                }
                ScopeAction::Phase2c(Phase2cCommand::ChangeSpawnEquipment { ref_id, .. }) => {
                    *transaction.pending.staged_equipment.entry(*ref_id).or_default() += 1;
                }
                ScopeAction::Phase2d {
                    command: Phase2dCommand::SetPartTransform { token, part_name, .. },
                    ..
                } => {
                    if let Some(parts) = transaction.pending.staged_parts.get_mut(token) {
                        let _ = Self::project_part(parts, part_name, None);
                    }
                }
                _ => {}
            }
            transaction.actions.push(action);
            return Ok(());
        }
        if transaction.actions.len() == MAX_TRANSACTION_ACTIONS {
            tracing::warn!(
                "codemod[{owner}]: per-call command queue reached {MAX_TRANSACTION_ACTIONS}; \
                 dropping further commands in this call"
            );
        }
        Err("per-call command queue is full")
    }

    pub(super) fn record_phase2b_command(&mut self, owner: &OwnerScope, command: Phase2bCommand) -> bool {
        match self.open.get_mut(owner) {
            Some(transaction) => match command {
                Phase2bCommand::Prompt {
                    load_ordinal, spec, ..
                } => {
                    transaction.prompt = Some((load_ordinal, spec));
                    true
                }
                other => Self::try_push_bounded_action(owner, transaction, ScopeAction::Phase2b(other)).is_ok(),
            },
            None => {
                if let Some(phase2b) = &self.phase2b {
                    phase2b.apply_action(Phase2bAction::Command(command));
                }
                true
            }
        }
    }

    pub(super) fn record_phase2b1_command(&mut self, owner: &OwnerScope, command: Phase2b1Command) {
        match self.open.get_mut(owner) {
            Some(transaction) => {
                Self::push_bounded_action(owner, transaction, ScopeAction::Phase2b1(command));
            }
            None => {
                if let Some(phase2b1) = &self.phase2b1 {
                    phase2b1.apply_action(Phase2b1Action::Command(command));
                }
            }
        }
    }

    pub(super) fn stage_container_rules(
        &mut self,
        owner: &OwnerScope,
        container: u32,
        reference: Option<HandleToken>,
        base: u32,
        rules: Option<crate::phase2c::ContainerRules>,
    ) -> Result<(), super::types::Error> {
        use super::{gameplay::error, ErrorCode};
        use crate::phase2c::{RuntimeFormKind, MAX_CONTAINER_RULES};

        let host = self
            .phase2c
            .as_ref()
            .ok_or_else(|| error(ErrorCode::NotLoaded, "no container host"))?;
        let tx = self
            .open
            .get(owner)
            .ok_or_else(|| error(ErrorCode::WrongStage, "no active guest transaction"))?;
        if tx.container_writes >= MAX_CONTAINER_WRITES || tx.actions.len() >= MAX_TRANSACTION_ACTIONS {
            return Err(error(ErrorCode::Failed, "container rules quota exceeded"));
        }
        let mut definition = host.container_token(owner, base);
        let mut active: BTreeSet<_> = host.ruled_containers().into_iter().collect();
        // A nested call can commit before its caller. Reserve the caller's additions,
        // but don't depend on its removals until it actually commits.
        for (other, pending) in &self.open {
            if other != owner {
                for action in &pending.actions {
                    if let ScopeAction::Phase2c(Phase2cCommand::SetContainerRules {
                        container,
                        rules: Some(_),
                        ..
                    }) = action
                    {
                        active.insert(*container);
                    }
                }
            }
        }
        for action in &tx.actions {
            match action {
                ScopeAction::Phase2c(Phase2cCommand::DefineRuntimeForm {
                    form_id,
                    token,
                    spec,
                    ..
                }) if *form_id == base => {
                    definition = (spec.kind() == RuntimeFormKind::WorldContainer).then_some(*token);
                }
                ScopeAction::Phase2c(Phase2cCommand::SetContainerRules {
                    container,
                    rules,
                    ..
                }) => {
                    if rules.is_some() {
                        active.insert(*container);
                    } else {
                        active.remove(container);
                    }
                }
                _ => {}
            }
        }
        let live = |token, kind| self.handles.get(owner, token, kind).is_ok();
        if !definition.is_some_and(|token| live(token, HandleKind::RuntimeForm))
            || reference.is_some_and(|token| !live(token, HandleKind::WorldReference))
        {
            return Err(error(
                ErrorCode::Denied,
                "expected a live container defined by this mod",
            ));
        }
        if rules.is_some() && active.len() >= MAX_CONTAINER_RULES && !active.contains(&container) {
            return Err(error(ErrorCode::Failed, "container rules quota exceeded"));
        }
        if let Some(tx) = self.open.get_mut(owner) {
            tx.pending.rollback_on_script_error = true;
            tx.container_writes += 1;
        }
        self.record_phase2c_command(
            owner,
            Phase2cCommand::SetContainerRules {
                owner: owner.clone(),
                container,
                base,
                rules,
            },
        );
        Ok(())
    }

    pub(super) fn spawn_target(&self, owner: &OwnerScope, raw: u32) -> SpawnTarget {
        let tx = self.open.get(owner);
        let target = tx
            .and_then(|t| t.pending.staged_spawns.get(&raw).copied())
            .unwrap_or_else(|| {
                self.phase2c
                    .as_ref()
                    .map_or(SpawnTarget::Live(raw), |host| host.spawn_target(owner, raw))
            });
        match target {
            SpawnTarget::Pending(n) => {
                let queued = tx.and_then(|t| t.pending.staged_equipment.get(&raw)).copied().unwrap_or(0);
                SpawnTarget::Pending(n + queued)
            }
            _ => target,
        }
    }

    pub(super) fn record_phase2c_command(
        &mut self,
        owner: &OwnerScope,
        command: Phase2cCommand,
    ) -> bool {
        if let Some(transaction) = self.open.get_mut(owner) {
            // Reusing the key can remove a donor even when the new spec omits it.
            if let Phase2cCommand::DefineRuntimeForm { form_id, spec, .. } = &command {
                transaction.pending.rollback_on_script_error |=
                    matches!(spec, RuntimeFormSpec::Npc(npc) if npc.face_from.is_some())
                        || self.committed_face_forms.get(owner).is_some_and(|forms| forms.contains_key(form_id));
            }
            let action = ScopeAction::Phase2c(command);
            return Self::try_push_bounded_action(owner, transaction, action).is_ok();
        }
        if let Some(phase2c) = &self.phase2c {
            phase2c.apply_actions(&[Phase2cAction::Command(command)]);
            return true;
        }
        false
    }

    pub(super) fn record_phase2c1_command(
        &mut self,
        owner: &OwnerScope,
        command: Phase2c1Command,
    ) {
        match self.open.get_mut(owner) {
            Some(transaction) => {
                Self::push_bounded_action(owner, transaction, ScopeAction::Phase2c1(command));
            }
            None => {
                if let Some(phase2c1) = &self.phase2c1 {
                    phase2c1.apply_actions(&[Phase2c1Action::Command(command)]);
                }
            }
        }
    }

    /// Project a command the same way the vehicle bridge applies it. A direct
    /// transform past the part limit is a successful no-op for the caller.
    fn project_part(
        parts: &mut crate::phase2d::PartAngles,
        node: &str,
        limits: Option<(f32, f32)>,
    ) -> Result<f32, String> {
        if parts.len() >= 64 && !parts.contains_key(node) {
            return Err("part limit reached".into());
        }
        let previous = parts.get(node).copied().flatten();
        if limits.is_some() && previous.is_none() && parts.values().flatten().count() >= 16 {
            return Err("pivot limit reached".into());
        }
        let angle = previous.unwrap_or(0.0);
        let next = limits.map(|(lo, hi)| crate::phase2d::pivot_angle_in_range(angle, lo, hi));
        parts.insert(node.to_owned(), next);
        Ok(angle)
    }

    /// Only pivot users need a snapshot. Include earlier direct writes, and
    /// replay surviving commands if a failed audio callback invalidated it.
    pub(super) fn reserve_pivot(
        &mut self,
        owner: &OwnerScope,
        token: HandleToken,
        node: &str,
        limits: (f32, f32),
    ) -> Result<f32, String> {
        use std::collections::btree_map::Entry;

        let host = self.phase2d.as_ref().ok_or("vehicle host unavailable")?;
        let tx = self.open.get_mut(owner).ok_or("no vehicle transaction")?;
        if tx.actions.len() >= MAX_TRANSACTION_ACTIONS {
            return Err("command queue full".into());
        }
        let parts = match tx.pending.staged_parts.entry(token) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let commands = tx.actions.iter().filter_map(|action| match action {
                    ScopeAction::Phase2d { command, .. } => Some(command),
                    _ => None,
                });
                let spawned = commands.clone().any(|cmd| {
                    matches!(cmd, Phase2dCommand::SpawnVehicle { token: t, .. } if *t == token)
                });
                let mut parts = if spawned { BTreeMap::new() } else { host.part_angles(owner, token)? };
                for cmd in commands {
                    match cmd {
                        Phase2dCommand::SetPartTransform { token: t, part_name, .. } if *t == token => {
                            let _ = Self::project_part(&mut parts, part_name, None);
                        }
                        Phase2dCommand::SetPivot { token: t, node, lower, upper, .. } if *t == token => {
                            Self::project_part(&mut parts, node, Some((*lower, *upper)))?;
                        }
                        _ => {}
                    }
                }
                entry.insert(parts)
            }
        };
        Self::project_part(parts, node, Some(limits))
    }

    pub(super) fn record_phase2d_command(
        &mut self,
        owner: &OwnerScope,
        command: Phase2dCommand,
    ) -> bool {
        self.try_record_phase2d_command(owner, command).is_ok()
    }

    pub(super) fn try_record_phase2d_command(
        &mut self,
        owner: &OwnerScope,
        command: Phase2dCommand,
    ) -> Result<(), &'static str> {
        match self.open.get_mut(owner) {
            Some(transaction) => Self::try_push_bounded_action(
                owner,
                transaction,
                ScopeAction::Phase2d {
                    owner: owner.clone(),
                    command,
                },
            ),
            None => {
                if let Some(phase2d) = &self.phase2d {
                    phase2d.apply_actions(&[Phase2dAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
                Ok(())
            }
        }
    }

    pub(super) fn record_phase3a_command(
        &mut self,
        owner: &OwnerScope,
        command: Phase3aCommand,
    ) {
        match self.open.get_mut(owner) {
            Some(tx) => {
                let transaction = &mut tx.pending;
                match &command {
                    Phase3aCommand::SetReplicatedState {
                        table_key,
                        entry_key,
                        ..
                    } => {
                        let k = (table_key.clone(), entry_key.clone());
                        transaction.staged_state_deletes.remove(&k);
                        transaction.staged_state_sets.insert(k);
                    }
                    Phase3aCommand::DeleteReplicatedState {
                        table_key,
                        entry_key,
                    } => {
                        let k = (table_key.clone(), entry_key.clone());
                        transaction.staged_state_sets.remove(&k);
                        transaction.staged_state_deletes.insert(k);
                    }
                    Phase3aCommand::RegisterReplicatedEntity { token, spec } => {
                        transaction
                            .staged_entities
                            .insert(*token, spec.entity_key.clone());
                    }
                    Phase3aCommand::RemoveReplicatedEntity { token } => {
                        transaction.staged_entities.remove(token);
                    }
                    _ => {}
                }
                tx.actions.push(ScopeAction::Phase3a {
                    owner: owner.clone(),
                    command,
                });
            }
            None => {
                if let Some(phase3a) = &self.phase3a {
                    phase3a.apply_actions(&[Phase3aAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn record_phase3b_command(&mut self, owner: &OwnerScope, command: Phase3bCommand) {
        match self.open.get_mut(owner) {
            Some(tx) => {
                let transaction = &mut tx.pending;
                match &command {
                    Phase3bCommand::DefineInteriorCell { spec, .. } => {
                        transaction.staged_interior_cells.insert(spec.cell_key.clone());
                    }
                    Phase3bCommand::RegisterDoorPortal { spec, .. } => {
                        transaction.staged_door_portals.insert(spec.portal_key.clone());
                    }
                    Phase3bCommand::BakeNavmeshRegion { token, spec } => {
                        transaction
                            .staged_navmesh_regions
                            .insert(*token, spec.region_key.clone());
                    }
                    Phase3bCommand::ClearNavmeshRegion { token } => {
                        transaction.staged_navmesh_regions.remove(token);
                    }
                    Phase3bCommand::SetTerrainSculptLayer { layer, .. } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_sculpt_clears.remove(&name);
                        transaction.staged_sculpt_sets.insert(name);
                    }
                    Phase3bCommand::ClearTerrainSculptLayer { layer } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_sculpt_sets.remove(&name);
                        transaction.staged_sculpt_clears.insert(name);
                    }
                    Phase3bCommand::TeleportToInterior { .. } | Phase3bCommand::ExitInterior => {}
                }
                tx.actions.push(ScopeAction::Phase3b {
                    owner: owner.clone(),
                    command,
                });
            }
            None => {
                if let Some(phase3b) = &self.phase3b {
                    phase3b.apply_actions(&[Phase3bAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn record_phase3c_command(&mut self, owner: &OwnerScope, command: Phase3cCommand) {
        match self.open.get_mut(owner) {
            Some(tx) => {
                let transaction = &mut tx.pending;
                match &command {
                    Phase3cCommand::RegisterPostShader { token, spec } => {
                        transaction.staged_removed_post_shaders.remove(token);
                        transaction
                            .staged_post_shaders
                            .insert(*token, spec.shader_key.clone());
                    }
                    Phase3cCommand::RemovePostShader { token } => {
                        transaction.staged_post_shaders.remove(token);
                        transaction.staged_removed_post_shaders.insert(*token);
                    }
                    Phase3cCommand::CreateRenderCamera { token, spec } => {
                        transaction.staged_removed_render_cameras.remove(token);
                        transaction
                            .staged_render_cameras
                            .insert(*token, spec.camera_key.clone());
                    }
                    Phase3cCommand::DestroyRenderCamera { token } => {
                        transaction.staged_render_cameras.remove(token);
                        transaction.staged_removed_render_cameras.insert(*token);
                    }
                    Phase3cCommand::SetMaterialOverrideLayer { layer, .. } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_material_clears.remove(&name);
                        transaction.staged_material_sets.insert(name);
                    }
                    Phase3cCommand::ClearMaterialOverrideLayer { layer } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_material_sets.remove(&name);
                        transaction.staged_material_clears.insert(name);
                    }
                    Phase3cCommand::UpdatePostShaderUniforms { .. }
                    | Phase3cCommand::UpdateRenderCamera { .. }
                    | Phase3cCommand::BindRenderCameraToHud { .. }
                    | Phase3cCommand::CameraShader { .. }
                    | Phase3cCommand::CapturePipboy(_)
                    | Phase3cCommand::HudHidden { .. }
                    | Phase3cCommand::PipboyCamera(_)
                    | Phase3cCommand::ViewmodelOffset { .. }
                    | Phase3cCommand::SuppressVanillaScope(_)
                    | Phase3cCommand::BindRenderCameraToMesh { .. } => {}
                }
                tx.actions.push(ScopeAction::Phase3c {
                    owner: owner.clone(),
                    command,
                });
            }
            None => {
                if let Some(phase3c) = &self.phase3c {
                    phase3c.apply_actions(&[Phase3cAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn record_phase3e_command(&mut self, owner: &OwnerScope, command: Phase3eCommand) {
        match self.open.get_mut(owner) {
            Some(tx) => {
                let transaction = &mut tx.pending;
                match &command {
                    Phase3eCommand::SetIkTarget { layer, .. } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_ik_clears.remove(&name);
                        transaction.staged_ik_sets.insert(name);
                    }
                    Phase3eCommand::ClearIkTarget { layer } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_ik_sets.remove(&name);
                        transaction.staged_ik_clears.insert(name);
                    }
                    Phase3eCommand::ClearAllIkTargets => {
                        transaction.staged_ik_sets.clear();
                        transaction.staged_ik_clears.clear();
                        transaction.staged_ik_cleared_all = true;
                    }
                    Phase3eCommand::SetActiveRagdoll { layer, .. } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_ragdoll_clears.remove(&name);
                        transaction.staged_ragdoll_sets.insert(name);
                    }
                    Phase3eCommand::ClearActiveRagdoll { layer } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_ragdoll_sets.remove(&name);
                        transaction.staged_ragdoll_clears.insert(name);
                    }
                    Phase3eCommand::SampleBone { actor, name } => {
                        if transaction.staged_bones.len() >= 16
                            || !transaction.staged_bones.insert((*actor, name.clone()))
                        {
                            return;
                        }
                    }
                    Phase3eCommand::SpawnSkinnedRig { .. }
                    | Phase3eCommand::SetRigTransform { .. }
                    | Phase3eCommand::PlayRigClip { .. }
                    | Phase3eCommand::StopRigClip { .. }
                    | Phase3eCommand::SetRigJointOverride { .. }
                    | Phase3eCommand::ClearRigJointOverride { .. }
                    | Phase3eCommand::DestroySkinnedRig { .. }
                    | Phase3eCommand::ImpulseActiveRagdoll { .. } => {}
                }
                tx.actions.push(ScopeAction::Phase3e {
                    owner: owner.clone(),
                    command,
                });
            }
            None => {
                if let Some(phase3e) = &self.phase3e {
                    phase3e.apply_actions(&[Phase3eAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn record_phase4a_command(&mut self, owner: &OwnerScope, command: Phase4aCommand) {
        match self.open.get_mut(owner) {
            Some(transaction) => transaction.actions.push(ScopeAction::Phase4a {
                owner: owner.clone(),
                command,
            }),
            None => {
                if let Some(phase4a) = &self.phase4a {
                    phase4a.apply_actions(&[Phase4aAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn record_phase3f_command(&mut self, owner: &OwnerScope, command: Phase3fCommand) {
        match self.open.get_mut(owner) {
            Some(tx) => {
                let transaction = &mut tx.pending;
                match &command {
                    Phase3fCommand::UpsertWidget { token, widget } => {
                        let key = (*token, widget.widget_id.clone());
                        transaction.staged_ui_removes.remove(&key);
                        transaction
                            .staged_ui_upserts
                            .insert(key, widget.kind.is_preview_3d());
                    }
                    Phase3fCommand::RemoveWidget { token, widget_id } => {
                        let key = (*token, widget_id.clone());
                        transaction.staged_ui_upserts.remove(&key);
                        transaction.staged_ui_removes.insert(key);
                    }
                    Phase3fCommand::DestroyPanel { token } => {
                        transaction.staged_ui_destroyed_panels.insert(*token);
                        transaction.staged_ui_upserts.retain(|(t, _), _| t != token);
                        transaction.staged_ui_removes.retain(|(t, _)| t != token);
                    }
                    Phase3fCommand::CreatePanel { .. }
                    | Phase3fCommand::SetPanelVisible { .. }
                    | Phase3fCommand::SetWidgetValue { .. } => {}
                }
                tx.actions.push(ScopeAction::Phase3f {
                    owner: owner.clone(),
                    command,
                });
            }
            None => {
                if let Some(phase3f) = &self.phase3f {
                    phase3f.apply_actions(&[Phase3fAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn record_phase3h_command(&mut self, owner: &OwnerScope, command: Phase3hCommand) {
        match self.open.get_mut(owner) {
            Some(tx) => {
                let transaction = &mut tx.pending;
                match &command {
                    Phase3hCommand::RegisterSimAgent { token, spec } => {
                        transaction.staged_removed_sim_agents.remove(token);
                        transaction.staged_sim_agents.insert(
                            *token,
                            SimAgentSnapshot {
                                token: *token,
                                agent_key: spec.agent_key.clone(),
                                kind: spec.kind,
                                state: SimAgentState::VirtualOffscreen,
                                world_id: spec.world_id,
                                pos: spec.pos,
                                yaw: 0.0,
                                waypoint_index: 0,
                                materialized_ref: None,
                                payload: spec.payload.clone(),
                            },
                        );
                    }
                    Phase3hCommand::UpdateSimAgent {
                        token,
                        pos,
                        payload,
                        ..
                    } => {
                        if let Some(snap) = transaction.staged_sim_agents.get_mut(token) {
                            if let Some(p) = pos {
                                snap.pos = *p;
                            }
                            if let Some(pl) = payload {
                                snap.payload = pl.clone();
                            }
                        } else {
                            let entry = transaction
                                .staged_sim_updates
                                .entry(*token)
                                .or_insert((None, None));
                            if let Some(p) = pos {
                                entry.0 = Some(*p);
                            }
                            if let Some(pl) = payload {
                                entry.1 = Some(pl.clone());
                            }
                        }
                    }
                    Phase3hCommand::UnregisterSimAgent { token } => {
                        transaction.staged_sim_agents.remove(token);
                        transaction.staged_sim_updates.remove(token);
                        transaction.staged_removed_sim_agents.insert(*token);
                    }
                    Phase3hCommand::SetReverbZone { layer, .. } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_reverb_clears.remove(&name);
                        transaction.staged_reverb_sets.insert(name);
                    }
                    Phase3hCommand::ClearReverbZone { layer } => {
                        let name = layer.as_str().to_owned();
                        transaction.staged_reverb_sets.remove(&name);
                        transaction.staged_reverb_clears.insert(name);
                    }
                    Phase3hCommand::ClearAllReverbZones => {
                        transaction.staged_reverb_sets.clear();
                        transaction.staged_reverb_clears.clear();
                        transaction.staged_reverb_cleared_all = true;
                    }
                    Phase3hCommand::SetListenerOverride { .. } => {}
                }
                tx.actions.push(ScopeAction::Phase3h {
                    owner: owner.clone(),
                    command,
                });
            }
            None => {
                Self::apply_committed_phase3h_tracking(
                    &mut self.committed_sim_agent_keys,
                    &mut self.committed_reverb_layers,
                    owner,
                    &command,
                );
                if let Some(phase3h) = &self.phase3h {
                    phase3h.apply_actions(&[Phase3hAction::Command {
                        owner: owner.clone(),
                        command,
                    }]);
                }
            }
        }
    }

    pub(super) fn clear_all_layers_prefix(&mut self, owner: &OwnerScope, prefix: &str) -> bool {
        let removed = self
            .layers
            .remove_owner_matching(owner, |t| t.starts_with(prefix));
        if removed.is_empty() {
            return false;
        }
        if let Some(transaction) = self.open.get_mut(owner) {
            for (target, name, entry) in removed {
                transaction
                    .undo
                    .push(Undo::LayerRestore(target, name, entry));
            }
        }
        true
    }

    /// Remove `owner`'s layer named `name` on one specific target (for subsystem
    /// `clear-*-layer` calls without disturbing same-named layers in other subsystems).
    pub(super) fn clear_layer_target(
        &mut self,
        owner: &OwnerScope,
        target: &str,
        name: &LayerName,
    ) -> bool {
        let key = target.to_owned();
        let removed = self.layers.remove_one_entry(owner, &key, name);
        let Some(entry) = removed else {
            return false;
        };
        if let Some(transaction) = self.open.get_mut(owner) {
            transaction
                .undo
                .push(Undo::LayerRestore(key, name.clone(), entry));
        }
        true
    }

    /// Remove `owner`'s layers named `name` whose target starts with `prefix`
    /// (for subsystem `clear-*-layer` calls without touching same-named layers in other subsystems).
    pub(super) fn clear_layer_prefix(
        &mut self,
        owner: &OwnerScope,
        prefix: &str,
        name: &LayerName,
    ) -> bool {
        let removed = self
            .layers
            .remove_named_matching(owner, name, |t| t.starts_with(prefix));
        if removed.is_empty() {
            return false;
        }
        if let Some(transaction) = self.open.get_mut(owner) {
            for (target, entry) in removed {
                transaction
                    .undo
                    .push(Undo::LayerRestore(target, name.clone(), entry));
            }
        }
        true
    }

    /// Remove `owner`'s layers named `name` across targets.
    pub fn clear_layer(&mut self, owner: &OwnerScope, name: &LayerName) -> bool {
        let removed = self.layers.remove_named(owner, name);
        if removed.is_empty() {
            return false;
        }
        let targets: Vec<ScopeTarget> = removed.iter().map(|(target, _)| target.clone()).collect();
        if targets
            .iter()
            .any(|t| t.starts_with(crate::phase3h::REVERB_LAYER_TARGET_PREFIX))
        {
            if let Some(transaction) = self.open.get_mut(owner).map(|tx| &mut tx.pending) {
                transaction.staged_reverb_sets.remove(name.as_str());
                transaction
                    .staged_reverb_clears
                    .insert(name.as_str().to_owned());
            }
        }
        let undo = removed
            .into_iter()
            .map(|(target, entry)| Undo::LayerRestore(target, name.clone(), entry))
            .collect();
        self.record(
            owner,
            ScopeEvent::LayersCleared {
                owner: owner.clone(),
                name: name.clone(),
                targets,
            },
            undo,
        );
        true
    }

    /// Release one of `owner`'s handles and its dependents.
    pub fn release_handle(
        &mut self,
        owner: &OwnerScope,
        token: HandleToken,
        kind: HandleKind,
    ) -> Result<(), HandleError> {
        let released = self.handles.release(owner, token, kind)?;
        if let Some(transaction) = self.open.get_mut(owner).map(|tx| &mut tx.pending) {
            for (rel_tok, entry) in &released {
                match entry.resource.kind {
                    HandleKind::WorldReference => {
                        if let Ok(id) = u32::try_from(entry.resource.backend) {
                            transaction.staged_spawns.insert(id, SpawnTarget::Invalid);
                        }
                    }
                    HandleKind::PostShader => {
                        transaction.staged_post_shaders.remove(rel_tok);
                        transaction.staged_removed_post_shaders.insert(*rel_tok);
                    }
                    HandleKind::RenderCamera => {
                        transaction.staged_render_cameras.remove(rel_tok);
                        transaction.staged_removed_render_cameras.insert(*rel_tok);
                    }
                    HandleKind::SimAgent => {
                        transaction.staged_sim_agents.remove(rel_tok);
                        transaction.staged_sim_updates.remove(rel_tok);
                        transaction.staged_removed_sim_agents.insert(*rel_tok);
                    }
                    _ => {}
                }
            }
        }
        let summary = released
            .iter()
            .map(|(token, entry)| (*token, entry.resource))
            .collect();
        let undo = released
            .into_iter()
            .map(|(token, entry)| Undo::HandleRestore(token, entry))
            .collect();
        self.record(
            owner,
            ScopeEvent::HandlesReleased {
                owner: owner.clone(),
                released: summary,
            },
            undo,
        );
        Ok(())
    }

    /// Discard staged changes, then retire every layer and handle of
    /// `owner`. Returns `false` when the owner is no longer registered.
    pub fn retire_owner(&mut self, owner: &OwnerScope, reason: RetireReason) -> bool {
        if !self.active.remove(owner) {
            return false;
        }
        self.rollback(owner);
        if let Some(weather) = &self.weather {
            weather.retire(owner);
        }
        let mut targets: Vec<_> = self
            .layers
            .remove_owner(owner)
            .into_iter()
            .map(|(target, _, _)| target)
            .collect();
        targets.dedup();
        let released = self
            .handles
            .retire_owner(owner)
            .into_iter()
            .map(|(token, entry)| (token, entry.resource))
            .collect();
        let event = ScopeEvent::OwnerRetired {
            owner: owner.clone(),
            reason,
            targets,
            released,
        };
        self.adapter.apply(&event);
        if let Some(phase2a) = &self.phase2a {
            phase2a.apply_action(Phase2aAction::Scope(event.clone()));
        }
        if let Some(phase2b) = &self.phase2b {
            phase2b.apply_action(Phase2bAction::Scope(event.clone()));
        }
        if let Some(phase2b1) = &self.phase2b1 {
            phase2b1.apply_action(Phase2b1Action::Scope(event.clone()));
        }
        if let Some(phase2c) = &self.phase2c {
            phase2c.apply_actions(&[Phase2cAction::Scope(event.clone())]);
        }
        if let Some(phase2c1) = &self.phase2c1 {
            phase2c1.apply_actions(&[Phase2c1Action::Scope(event.clone())]);
        }
        if let Some(phase2d) = &self.phase2d {
            phase2d.apply_actions(&[Phase2dAction::Scope(event.clone())]);
        }
        // A visual store cannot use coop-net. Retiring it must neither tell
        // the bridge to retire the whole mod nor refill its gameplay quota.
        if owner.tier != TierKind::Visual {
            if let Some(phase3a) = &self.phase3a {
                phase3a.apply_actions(&[Phase3aAction::Scope(event.clone())]);
            }
            self.rate_limiter.remove_mod(&owner.mod_id);
        }
        if let Some(phase3b) = &self.phase3b {
            phase3b.apply_actions(&[Phase3bAction::Scope(event.clone())]);
        }
        if let Some(phase3c) = &self.phase3c {
            phase3c.apply_actions(&[Phase3cAction::Scope(event.clone())]);
        }
        if let Some(phase3e) = &self.phase3e {
            phase3e.apply_actions(&[Phase3eAction::Scope(event.clone())]);
        }
        if let Some(phase3f) = &self.phase3f {
            phase3f.apply_actions(&[Phase3fAction::Scope(event.clone())]);
        }
        self.committed_face_forms.remove(owner);
        self.committed_sim_agent_keys.remove(owner);
        self.committed_reverb_layers.remove(owner);
        if let Some(phase4a) = &self.phase4a {
            phase4a.apply_actions(&[Phase4aAction::Scope(event.clone())]);
        }
        forward_phase4b_release(&self.phase4b, &event);
        forward_phase4c_release(
            &self.phase4c_procedural,
            &self.phase4c_bridge,
            &self.phase4c_world,
            &event,
        );
        if let Some(phase3h) = &self.phase3h {
            phase3h.apply_actions(&[Phase3hAction::Scope(event)]);
        }
        if let Some(assets) = &self.phase3_1_assets {
            assets.retire_owner(owner);
        }
        self.audio_live_rules.retire_owner(owner);
        if let Some(audio_live) = &self.audio_live {
            audio_live.apply_actions(&[AudioLiveAction::RetireOwner { owner: owner.clone() }]);
        }
        if owner.tier == TierKind::Gameplay {
            if reason == RetireReason::Restore {
                self.interop.clear_pending_topics_for_mod(&owner.mod_id);
            } else {
                self.interop.retire_mod(&owner.mod_id);
            }
        }
        true
    }

    /// Producer: add or replace layers for a live owner.
    pub fn upsert_layers(
        &mut self,
        owner: &OwnerScope,
        load_ordinal: u32,
        rows: Vec<LayerRow<ScopeTarget, f64>>,
    ) -> Result<(), ScopeError> {
        if self.is_retired(owner) {
            return Err(ScopeError::Retired);
        }
        let previous = self.layers.upsert_batch_recording(owner, load_ordinal, rows)?;
        if let Some(transaction) = self.open.get_mut(owner) {
            for (target, name, prev) in previous {
                match prev {
                    Some(entry) => transaction.undo.push(Undo::LayerRestore(target, name, entry)),
                    None => transaction.undo.push(Undo::LayerRemove(target, name)),
                }
            }
        }
        Ok(())
    }

    /// Producer: register a resource for a live owner.
    pub fn insert_handle(
        &mut self,
        owner: &OwnerScope,
        resource: OwnedResource,
        depends_on: BTreeSet<HandleToken>,
    ) -> Result<HandleToken, ScopeError> {
        if self.is_retired(owner) {
            return Err(ScopeError::Retired);
        }
        let token = self.handles.insert(owner, resource, depends_on)?;
        if let Some(transaction) = self.open.get_mut(owner) {
            transaction.undo.push(Undo::HandleRemove(token));
        }
        Ok(token)
    }
}

/// A refused producer call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeError {
    Retired,
    Layer(ModifierError),
    Handle(HandleError),
}

impl From<ModifierError> for ScopeError {
    fn from(error: ModifierError) -> Self {
        Self::Layer(error)
    }
}

impl From<HandleError> for ScopeError {
    fn from(error: HandleError) -> Self {
        Self::Handle(error)
    }
}

impl std::fmt::Display for ScopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Retired => f.write_str("the owner scope has been retired"),
            Self::Layer(error) => error.fmt(f),
            Self::Handle(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ScopeError {}

pub(super) type SharedScope = Arc<Mutex<ScopeState>>;

pub(super) fn lock(scope: &SharedScope) -> MutexGuard<'_, ScopeState> {
    scope.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One store's owner. Dropping it retires the owner, so every path that
/// disposes of a store (trap, fault, eviction, reload, shutdown, host drop)
/// cleans up even without an explicit call.
pub(super) struct TierScope {
    state: SharedScope,
    pub(super) owner: OwnerScope,
    /// Reason reported if the store is dropped before an explicit retire.
    pub(super) reason: RetireReason,
}

impl TierScope {
    pub(super) fn new(state: SharedScope, owner: OwnerScope) -> Self {
        lock(&state).register(&owner);
        Self {
            state,
            owner,
            reason: RetireReason::InitFailed,
        }
    }

    pub(super) fn state(&self) -> MutexGuard<'_, ScopeState> {
        lock(&self.state)
    }

    pub(super) fn begin(&self) {
        self.state().begin(&self.owner);
    }

    /// A fresh transaction starts at zero. Advance only between exports in a batch.
    pub(super) fn next_callback(&self) {
        self.state().callback_savepoint(&self.owner);
    }

    pub(super) fn commit(&self) {
        self.state().commit(&self.owner);
    }

    pub(super) fn rollback(&self) {
        self.state().rollback(&self.owner);
    }

    pub(super) fn retire(&self, reason: RetireReason) -> bool {
        self.state().retire_owner(&self.owner, reason)
    }

    /// Move a live store to a new owner, retiring the old one.
    pub(super) fn rebind(&mut self, owner: OwnerScope, reason: RetireReason) {
        {
            let mut state = self.state();
            state.retire_owner(&self.owner, reason);
            state.register(&owner);
        }
        self.owner = owner;
    }
}

impl Drop for TierScope {
    fn drop(&mut self) {
        self.state().retire_owner(&self.owner, self.reason);
    }
}

impl super::Host {
    /// The current session epoch. Each save restore starts a new one.
    pub fn session_epoch(&self) -> SessionEpoch {
        self.session
    }

    /// The live owner of `id`'s store in `tier`, if that store is running.
    pub fn scope_owner(&self, id: &str, tier: TierKind) -> Option<OwnerScope> {
        let module = self.mods.iter().find(|m| m.id == id)?;
        match tier {
            TierKind::Gameplay => Some(module.gameplay.as_ref()?.store.data().scope.owner.clone()),
            TierKind::Motion => Some(module.motion.as_ref()?.store.data().scope.owner.clone()),
            TierKind::Visual => Some(
                module
                    .visual
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .as_ref()?
                    .store
                    .data()
                    .scope
                    .owner
                    .clone(),
            ),
        }
    }

    fn live_owner(&self, id: &str, tier: TierKind) -> anyhow::Result<(OwnerScope, u32)> {
        let owner = self
            .scope_owner(id, tier)
            .ok_or_else(|| anyhow::anyhow!("code mod {id} has no running {tier:?} store"))?;
        let ordinal = self.mods.iter().position(|m| m.id == id).unwrap_or_default();
        Ok((owner, u32::try_from(ordinal)?))
    }

    /// Producer for engine subsystems and tests: add or replace layers owned
    /// by `id`'s live store in `tier`. The batch is validated as a whole.
    pub fn scope_upsert_layers(
        &mut self,
        id: &str,
        tier: TierKind,
        rows: Vec<LayerRow<ScopeTarget, f64>>,
    ) -> anyhow::Result<()> {
        let (owner, ordinal) = self.live_owner(id, tier)?;
        lock(&self.scope).upsert_layers(&owner, ordinal, rows)?;
        Ok(())
    }

    /// Producer for engine subsystems and tests: register a resource owned by
    /// `id`'s live store in `tier` and return its guest-visible token.
    pub fn scope_insert_handle(
        &mut self,
        id: &str,
        tier: TierKind,
        resource: OwnedResource,
        depends_on: BTreeSet<HandleToken>,
    ) -> anyhow::Result<HandleToken> {
        let (owner, _) = self.live_owner(id, tier)?;
        Ok(lock(&self.scope).insert_handle(&owner, resource, depends_on)?)
    }

    /// Read the shared scope state, e.g. to fold a layered property.
    pub fn with_scope<R>(&self, read: impl FnOnce(&ScopeState) -> R) -> R {
        read(&lock(&self.scope))
    }

    /// Stop `id` in place: run its bounded `on-shutdown`, park its storage
    /// and RNG for the save, retire both scopes and remove its registrations.
    /// Returns `false` when `id` has no running store. Reload the package to
    /// start a new generation.
    pub fn unload_in_game(&mut self, id: &str, game: &mut Game<'_>) -> anyhow::Result<bool> {
        self.unload_impl(id, Some(game))
    }

    /// Retire every active guest while the game is attached, then return its
    /// post-shutdown records. Each unload also purges that guest's message boxes.
    /// Goes from the last of the load order to the first, so that a dependent's
    /// `on-shutdown` runs while its dependencies are loaded.
    pub fn retire_all_in_game(&mut self, game: &mut Game<'_>) -> BTreeMap<String, fnv_save::CodeModSaveState> {
        let ids: Vec<_> = self.mods.iter()
            .filter(|module| module.gameplay.is_some())
            .map(|module| module.id.clone())
            .collect();
        for id in ids.into_iter().rev() {
            let _ = self.unload_in_game(&id, game);
        }
        self.snapshot()
    }

    /// [`Self::unload_in_game`] without a game; message-box purges are queued.
    pub fn unload(&mut self, id: &str) -> anyhow::Result<bool> {
        self.unload_impl(id, None)
    }

    fn unload_impl(&mut self, id: &str, mut game: Option<&mut Game<'_>>) -> anyhow::Result<bool> {
        self.purge_faulted_boxes(game.as_deref_mut());
        let Some(index) = self.mods.iter().position(|m| m.id == id) else {
            return Ok(false);
        };
        if self.mods[index].gameplay.is_none() {
            return Ok(false);
        }
        // A trapping shutdown retires through the gameplay-trap path instead.
        let _ = self.lifecycle_call(id, game.as_deref_mut(), GuestCall::Shutdown);
        self.retire_owner(index, RetireReason::Unload);
        let module = &mut self.mods[index];
        if let Some(tier) = module.gameplay.take() {
            self.saved.insert(
                module.id.clone(),
                super::persistence::snapshot_tier(&module.version, &tier),
            );
            let instance = tier.store.data().instance_id;
            match game {
                Some(game) => game.code_mod_purge_boxes(instance),
                None => self.pending_box_purges.push(super::InstanceIdentity {
                    index,
                    id: instance,
                }),
            }
        }
        *module.visual.lock().unwrap_or_else(PoisonError::into_inner) = None;
        module.motion = None;
        self.loaded
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        self.loaded_api
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        self.registry.remove_mod(index);
        Ok(true)
    }

    /// Retire both scopes of the mod at `index` with an explicit reason.
    pub(super) fn retire_owner(&self, index: usize, reason: RetireReason) {
        if let Some(module) = self.mods.get(index) {
            module.retire(reason);
        }
    }

    /// Start a new session: retire every live owner and rebind the running
    /// stores to fresh owners in the new epoch.
    pub(super) fn begin_session(&mut self) -> anyhow::Result<()> {
        self.session = SessionEpoch(
            self.session
                .0
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("code-mod session epoch exhausted"))?,
        );
        let session = self.session;
        for module in &mut self.mods {
            if let Some(tier) = module.gameplay.as_mut() {
                let scope = &mut tier.store.data_mut().scope;
                let owner = OwnerScope {
                    session,
                    ..scope.owner.clone()
                };
                scope.rebind(owner, RetireReason::Restore);
            }
            if let Some(tier) = module
                .visual
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_mut()
            {
                let scope = &mut tier.store.data_mut().scope;
                let owner = OwnerScope {
                    session,
                    ..scope.owner.clone()
                };
                scope.rebind(owner, RetireReason::Restore);
            }
            // Rig writes compare each motion store's epoch to gameplay's.
            for tier in module.motion.iter_mut().chain(&mut module.motion_workers) {
                let scope = &mut tier.store.data_mut().scope;
                let owner = OwnerScope { session, ..scope.owner.clone() };
                scope.rebind(owner, RetireReason::Restore);
            }
        }
        Ok(())
    }
}

fn forward_phase4b_release(phase4b: &Option<Arc<dyn Phase4bHost>>, event: &ScopeEvent) {
    let Some(host) = phase4b else {
        return;
    };
    let (owner, released, is_owner_retire) = match event {
        ScopeEvent::HandlesReleased { owner, released } => (owner, released, false),
        ScopeEvent::OwnerRetired {
            owner, released, ..
        } => (owner, released, true),
        ScopeEvent::LayersCleared { .. } => return,
    };
    let filtered: Vec<_> = released
        .iter()
        .filter(|(_, res)| {
            matches!(
                res.kind,
                HandleKind::RadioStation
                    | HandleKind::MusicStems
                    | HandleKind::VatsPart
                    | HandleKind::Cutscene
                    | HandleKind::Destructible
            )
        })
        .cloned()
        .collect();
    if !filtered.is_empty() {
        let _ = host.execute(Phase4bCommand::ReleaseHandles {
            owner: owner.clone(),
            released: filtered,
        });
    }
    if is_owner_retire {
        let _ = host.execute(Phase4bCommand::RetireOwner {
            owner: owner.clone(),
        });
    }
}

fn forward_phase4c_release(
    phase4c_procedural: &Option<Arc<dyn Phase4cProceduralHost>>,
    phase4c_bridge: &Option<Arc<dyn Phase4cBridgeHost>>,
    phase4c_world: &Option<Arc<dyn Phase4cWorldHost>>,
    event: &ScopeEvent,
) {
    let (owner, released, is_owner_retire) = match event {
        ScopeEvent::HandlesReleased { owner, released } => (owner, released, false),
        ScopeEvent::OwnerRetired {
            owner, released, ..
        } => (owner, released, true),
        ScopeEvent::LayersCleared { .. } => return,
    };
    if let Some(host) = phase4c_procedural {
        let filtered: Vec<_> = released
            .iter()
            .filter(|(_, res)| {
                matches!(
                    res.kind,
                    HandleKind::DynamicTexture
                        | HandleKind::ProceduralMesh
                        | HandleKind::MeshInstance
                        | HandleKind::HudElement
                )
            })
            .cloned()
            .collect();
        if !filtered.is_empty() {
            let _ = host.execute(Phase4cProceduralCommand::ReleaseHandles {
                owner: owner.clone(),
                released: filtered,
            });
        }
        if is_owner_retire {
            let _ = host.execute(Phase4cProceduralCommand::RetireOwner {
                owner: owner.clone(),
            });
        }
    }
    if let Some(host) = phase4c_bridge {
        let filtered: Vec<_> = released
            .iter()
            .filter(|(_, res)| res.kind == HandleKind::WebSocket)
            .cloned()
            .collect();
        if !filtered.is_empty() {
            host.release_handles(owner, &filtered);
        }
        if is_owner_retire {
            host.retire_owner(owner);
        }
    }
    if let Some(host) = phase4c_world {
        let filtered: Vec<_> = released
            .iter()
            .filter(|(_, res)| {
                matches!(
                    res.kind,
                    HandleKind::Worldspace
                        | HandleKind::WorldCell
                        | HandleKind::StaticChunk
                        | HandleKind::Heightfield
                        | HandleKind::LightingVolume
                        | HandleKind::StaticBatch
                        | HandleKind::ReflectionProbe
                        | HandleKind::RigHitProxy
                        | HandleKind::DialogueScene
                        | HandleKind::SkinnedRig
                )
            })
            .cloned()
            .collect();
        if !filtered.is_empty() {
            let _ = host.execute(Phase4cWorldCommand::ReleaseHandles {
                owner: owner.clone(),
                handles: filtered,
            });
        }
        if is_owner_retire {
            let _ = host.execute(Phase4cWorldCommand::RetireOwner {
                owner: owner.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modifiers::{BlendMode, InstanceGeneration, Layer, SessionEpoch, TierKind};

    fn owner(generation: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch::FIRST,
            "m",
            InstanceGeneration(generation),
            TierKind::Gameplay,
        )
    }

    #[test]
    fn spawn_equipment_is_private_until_commit_and_discarded_on_rollback() {
        use crate::phase2c::{EquipmentChange, RecordingPhase2cHost, SpawnRefSpec};

        let mut state = ScopeState::new(Box::new(RecordingScopeAdapter::default()));
        let host = RecordingPhase2cHost::new();
        state.set_phase2c(host.clone());
        let m = owner(1);
        state.register(&m);
        let ref_id = 123;
        let live = SpawnTarget::Live(ref_id);
        assert_eq!(state.spawn_target(&m, ref_id), live);
        state.begin(&m);
        let resource = OwnedResource::new(HandleKind::WorldReference, u64::from(ref_id));
        let token = state.insert_handle(&m, resource, BTreeSet::new()).unwrap();
        state.record_phase2c_command(
            &m,
            Phase2cCommand::SpawnWorldRef {
                owner: m.clone(),
                token,
                ref_id,
                spec: SpawnRefSpec {
                    base: 42,
                    cell: None,
                    position: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                },
            },
        );
        state.record_phase2c_command(
            &m,
            Phase2cCommand::ChangeSpawnEquipment {
                owner: m.clone(),
                ref_id,
                change: EquipmentChange {
                    item: 7,
                    equip: true,
                    silent: false,
                },
            },
        );
        assert_eq!(state.spawn_target(&m, ref_id), SpawnTarget::Pending(1));
        assert_eq!(state.spawn_target(&owner(2), ref_id), live);
        // Unrelated actions must not grow the lookup tables or change the count.
        for _ in 0..4000 {
            assert!(state.record_phase2c_command(
                &m,
                Phase2cCommand::SetHeldDown {
                    owner: m.clone(),
                    actor: 42,
                    held: true,
                },
            ));
        }
        let tx = &state.open[&m];
        assert_eq!(tx.pending.staged_spawns.len(), 1);
        assert_eq!(tx.pending.staged_equipment.len(), 1);
        assert_eq!(tx.pending.staged_equipment[&ref_id], 1);
        assert_eq!(state.spawn_target(&m, 42), SpawnTarget::Live(42));
        assert_eq!(state.spawn_target(&m, ref_id), SpawnTarget::Pending(1));
        state
            .release_handle(&m, token, HandleKind::WorldReference)
            .unwrap();
        assert_eq!(state.spawn_target(&m, ref_id), SpawnTarget::Invalid);
        state.rollback(&m);
        assert!(host.actions().is_empty());
        assert_eq!(state.spawn_target(&m, ref_id), live);
    }

    fn layer(target: &str, name: &str) -> LayerRow<ScopeTarget, f64> {
        LayerRow {
            target: target.into(),
            name: LayerName::new(name).unwrap(),
            layer: Layer {
                priority: 0,
                weight: 1.0,
                mode: BlendMode::Add,
                value: 1.0,
            },
        }
    }

    #[test]
    fn a_failed_callback_leaves_the_station_pick_available() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct Station(AtomicBool);
        impl Phase4bHost for Station {
            fn execute(&self, _: Phase4bCommand) -> Result<(), String> {
                Ok(())
            }

            fn take_tune(&self, _: &OwnerScope, _: HandleToken) -> bool {
                self.0.swap(false, Ordering::Relaxed)
            }

            fn restore_tune(&self, _: &OwnerScope, _: HandleToken) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let mut state = ScopeState::default();
        let station = HandleToken::new(1).unwrap();
        let owner = owner(1);
        state.register(&owner);
        state.set_phase4b(Arc::new(Station(AtomicBool::new(true))));
        state.begin(&owner);
        assert!(state.take_tune(&owner, station));
        assert!(!state.take_tune(&owner, station));
        state.rollback(&owner);
        state.begin(&owner);
        assert!(state.take_tune(&owner, station));
        state.commit(&owner);
        state.begin(&owner);
        assert!(!state.take_tune(&owner, station));
        state.commit(&owner);

        // A subsequent warning leaves the first callback's read alone,
        // but a trap still rolls back the entire pass on a surviving station.
        let scope = TierScope::new(SharedScope::default(), owner.clone());
        scope.state().set_phase4b(Arc::new(Station(AtomicBool::new(true))));
        scope.begin();
        assert!(scope.state().take_tune(&owner, station));
        scope.state().callback_savepoint(&owner);
        scope.state().discard_failed_callback(&owner);
        assert!(!scope.state().take_tune(&owner, station));
        scope.rollback();
        scope.begin();
        assert!(scope.state().take_tune(&owner, station));
        scope.commit();
    }

    #[test]
    fn a_failed_callback_undoes_its_requests_and_keeps_those_of_the_one_before() {
        let mut state = ScopeState::new(Box::new(NullScopeAdapter));
        state.set_phase4b(Arc::new(crate::phase4b::RecordingPhase4bHost::default()));
        let m = owner(1);
        state.register(&m);
        // The last action of each callback stands for one that a plain error leaves alone.
        let stage = |state: &mut ScopeState, name: &str| {
            state.stage_radio_source(&m, name.into(), None).unwrap();
            state.record_phase3e_command(
                &m,
                Phase3eCommand::SampleBone { actor: 1, name: name.into() },
            );
            state.record_phase2d_command(
                &m,
                Phase2dCommand::SetPivot {
                    token: HandleToken::new(1).unwrap(),
                    node: name.into(),
                    pitch: false,
                    lower: -1.0,
                    upper: 1.0,
                    rate: 1.0,
                    target: 0.5,
                },
            );
            state.open.get_mut(&m).unwrap().actions.push(ScopeAction::Scope(
                ScopeEvent::HandlesReleased { owner: m.clone(), released: Vec::new() },
            ));
        };
        for (whole, left) in [(false, 5), (true, 4)] {
            state.begin(&m);
            stage(&mut state, "first");
            state.callback_savepoint(&m);
            stage(&mut state, "failed");
            state.record_phase2b_command(
                &m,
                Phase2bCommand::Prompt {
                    owner: m.clone(),
                    load_ordinal: 0,
                    spec: Box::default(),
                },
            );
            state.open.get_mut(&m).unwrap().pending.rollback_on_script_error = whole;
            state.discard_failed_callback(&m);
            let tx = &state.open[&m];
            assert_eq!(tx.actions.len(), left);
            assert_eq!(tx.pending.staged_bones, BTreeSet::from([(1, "first".to_owned())]));
            assert!(tx.prompt.is_none());
            assert_eq!(tx.radio_writes, 1, "a failed callback keeps its write count");
            assert!(!tx.pending.rollback_on_script_error);
            state.rollback(&m);
        }
    }

    #[test]
    fn donor_definition_needs_one_free_command_slot() {
        let mut state = ScopeState::new(Box::new(NullScopeAdapter));
        let m = owner(1);
        state.register(&m);
        state.begin(&m);
        let action = || {
            ScopeAction::Scope(ScopeEvent::HandlesReleased {
                owner: m.clone(),
                released: Vec::new(),
            })
        };
        state
            .open
            .get_mut(&m)
            .unwrap()
            .actions
            .resize_with(MAX_TRANSACTION_ACTIONS - 1, action);
        assert!(!state.command_queue_full(&m));
        state.open.get_mut(&m).unwrap().actions.push(action());
        assert!(state.command_queue_full(&m));
        state.rollback(&m);
        assert!(!state.command_queue_full(&m));
    }

    #[test]
    fn full_queue_rejects_rules_before_looking_for_a_definition() {
        let mut state = ScopeState::new(Box::new(RecordingScopeAdapter::default()));
        state.set_phase2c(crate::phase2c::RecordingPhase2cHost::new());
        let m = owner(1);
        state.register(&m);
        state.begin(&m);
        let tx = state.open.get_mut(&m).unwrap();
        tx.actions.resize_with(MAX_TRANSACTION_ACTIONS, || {
            ScopeAction::Scope(ScopeEvent::HandlesReleased {
                owner: m.clone(),
                released: Vec::new(),
            })
        });
        let err = state.stage_container_rules(&m, 1, None, 2, None).unwrap_err();
        assert!(matches!(err.code, super::super::ErrorCode::Failed));
        assert_eq!(state.open[&m].container_writes, 0);
    }

    #[test]
    fn rule_capacity_counts_pending_adds_replacements_and_removals() {
        use crate::phase2c::{
            ContainerRules, RecordingPhase2cHost, RuntimeFormSpec, WorldObjectDef, WorldObjectKind,
            CODEMOD_RUNTIME_FORM_BASE, MAX_CONTAINER_RULES,
        };

        let mut state = ScopeState::new(Box::new(RecordingScopeAdapter::default()));
        let recording = RecordingPhase2cHost::new();
        state.set_phase2c(recording.clone());
        let m = owner(1);
        state.register(&m);
        state.begin(&m);
        let base = CODEMOD_RUNTIME_FORM_BASE;
        let resource = OwnedResource::new(HandleKind::RuntimeForm, u64::from(base));
        let token = state.insert_handle(&m, resource, BTreeSet::new()).unwrap();
        state.record_phase2c_command(
            &m,
            Phase2cCommand::DefineRuntimeForm {
                owner: m.clone(),
                token,
                form_id: base,
                spec: RuntimeFormSpec::WorldObject(WorldObjectDef {
                    key: "rack".into(),
                    clone_from: None,
                    kind: WorldObjectKind::Container,
                    name: "Rack".into(),
                    model: None,
                    light_radius: None,
                    light_color: None,
                }),
            },
        );
        for container in 1..=MAX_CONTAINER_RULES as u32 {
            state.record_phase2c_command(
                &m,
                Phase2cCommand::SetContainerRules {
                    owner: m.clone(),
                    container,
                    base,
                    rules: Some(ContainerRules::default()),
                },
            );
        }
        let extra = MAX_CONTAINER_RULES as u32 + 1;
        let mut set = |id, rules| state.stage_container_rules(&m, id, None, base, rules);
        assert!(set(extra, Some(ContainerRules::default())).is_err());
        set(1, Some(ContainerRules::default())).unwrap();
        set(2, None).unwrap();
        set(extra, Some(ContainerRules::default())).unwrap();
        state
            .release_handle(&m, token, HandleKind::RuntimeForm)
            .unwrap();
        assert!(state
            .stage_container_rules(&m, 1, None, base, None)
            .is_err());
        state.rollback(&m);
        assert!(recording.actions().is_empty());
    }

    #[test]
    fn only_the_last_prompt_is_queued_even_after_many_replacements() {
        let mut state = ScopeState::new(Box::new(RecordingScopeAdapter::default()));
        let host = Arc::new(crate::phase2b::RecordingPhase2bHost::default());
        state.set_phase2b(host.clone());
        let m = owner(1);
        state.register(&m);
        state.begin(&m);
        for i in 0..=4096 {
            state.record_phase2b_command(
                &m,
                Phase2bCommand::Prompt {
                    owner: m.clone(),
                    load_ordinal: 0,
                    spec: Box::new(crate::phase2b::PromptSpec {
                        action: i.to_string(),
                        ..Default::default()
                    }),
                },
            );
        }
        state.commit(&m);
        assert!(matches!(host.commands().as_slice(),
            [Phase2bCommand::Prompt { spec, .. }] if spec.action == "4096"));
    }

    #[test]
    fn nested_radio_calls_respect_reservations_and_discard_keeps_the_write_limit() {
        let mut state = ScopeState::new(Box::new(RecordingScopeAdapter::default()));
        state.set_phase4b(Arc::new(crate::phase4b::RecordingPhase4bHost::default()));
        let outer = owner(1);
        let inner = OwnerScope::new(
            SessionEpoch::FIRST,
            "inner",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let source = crate::phase4b::RadioSource {
            station: 1,
            pos: [0.0; 3],
            range: 100.0,
            volume: 1.0,
            listener_inside: false,
            line: None,
        };
        for who in [&outer, &inner] {
            state.register(who);
        }
        state.begin(&outer);
        for i in 0..crate::phase4b::MAX_RADIO_SOURCES {
            state
                .stage_radio_source(&outer, i.to_string(), Some(source.clone()))
                .unwrap();
        }
        state.stage_radio_source(&outer, "0".into(), None).unwrap();
        state.begin(&inner);
        assert!(state
            .stage_radio_source(&inner, "new".into(), Some(source.clone()))
            .is_err());
        state.rollback(&inner);
        state.rollback(&outer);
        state.begin(&inner);
        for _ in 0..32 {
            state
                .stage_radio_source(&inner, "new".into(), Some(source.clone()))
                .unwrap();
            state.discard_sources(&inner);
        }
        assert!(state
            .stage_radio_source(&inner, "new".into(), None)
            .is_err());
    }

    #[test]
    fn transactions_commit_publish_and_rollback_restore() {
        let recorder = RecordingScopeAdapter::default();
        let mut state = ScopeState::new(Box::new(recorder.clone()));
        let m = owner(1);
        state.register(&m);
        state
            .upsert_layers(&m, 0, vec![layer("fog", "storm"), layer("wind", "storm")])
            .unwrap();
        let light = state
            .insert_handle(&m, OwnedResource::new(HandleKind::Light, 9), BTreeSet::new())
            .unwrap();
        let storm = LayerName::new("storm").unwrap();

        state.begin(&m);
        assert!(state.clear_layer(&m, &storm));
        assert!(!state.clear_layer(&m, &storm));
        state.release_handle(&m, light, HandleKind::Light).unwrap();
        assert_eq!(
            state.release_handle(&m, light, HandleKind::Light),
            Err(HandleError::NotFound)
        );
        assert!(recorder.events().is_empty());
        state.rollback(&m);
        assert_eq!(state.layers().owner_len(&m), 2);
        assert!(state.handles().get(&m, light, HandleKind::Light).is_ok());
        assert!(recorder.events().is_empty());

        state.begin(&m);
        assert!(state.clear_layer(&m, &storm));
        state.release_handle(&m, light, HandleKind::Light).unwrap();
        state.commit(&m);
        assert_eq!(
            recorder.take(),
            [
                ScopeEvent::LayersCleared {
                    owner: m.clone(),
                    name: storm,
                    targets: vec!["fog".into(), "wind".into()],
                },
                ScopeEvent::HandlesReleased {
                    owner: m.clone(),
                    released: vec![(light, OwnedResource::new(HandleKind::Light, 9))],
                },
            ]
        );
    }

    #[test]
    fn visual_fault_preserves_the_gameplay_network_budget() {
        let mut state = ScopeState::default();
        let gameplay = owner(1);
        let visual = gameplay.with_tier(TierKind::Visual);
        state.register(&gameplay);
        state.register(&visual);

        // Use one timestamp so the bucket cannot refill between checks.
        let now = std::time::Instant::now();
        let bytes = crate::phase3a::MAX_BYTES_PER_SEC as usize;
        let id = gameplay.mod_id.as_ref();
        assert!(state.rate_limiter.check_and_consume(id, now, bytes));
        assert!(state.retire_owner(&visual, RetireReason::VisualFault));
        assert!(!state.rate_limiter.check_and_consume(id, now, 1));
        assert!(state.retire_owner(&gameplay, RetireReason::Shutdown));
        assert!(state.rate_limiter.check_and_consume(id, now, bytes));
    }

    #[test]
    fn retirement_rolls_back_then_retires_once_and_blocks_producers() {
        let recorder = RecordingScopeAdapter::default();
        let mut state = ScopeState::new(Box::new(recorder.clone()));
        let m = owner(1);
        let next = owner(2);
        state.register(&m);
        state.register(&next);
        state.upsert_layers(&m, 0, vec![layer("fog", "a")]).unwrap();
        let light = state
            .insert_handle(&m, OwnedResource::new(HandleKind::Light, 1), BTreeSet::new())
            .unwrap();
        state.upsert_layers(&next, 0, vec![layer("fog", "a")]).unwrap();
        state.begin(&m);
        state.release_handle(&m, light, HandleKind::Light).unwrap();
        // A trap mid-call: the staged release is undone and retirement
        // reports the handle, so its backend is still cleaned up.
        assert!(state.retire_owner(&m, RetireReason::GameplayTrap));
        assert!(!state.retire_owner(&m, RetireReason::Dropped));
        assert_eq!(
            recorder.take(),
            [ScopeEvent::OwnerRetired {
                owner: m.clone(),
                reason: RetireReason::GameplayTrap,
                targets: vec!["fog".into()],
                released: vec![(light, OwnedResource::new(HandleKind::Light, 1))],
            }]
        );
        assert_eq!(
            state.upsert_layers(&m, 0, vec![layer("fog", "b")]),
            Err(ScopeError::Retired)
        );
        assert_eq!(state.layers().owner_len(&next), 1);
    }

    #[test]
    fn repeated_replacement_retains_only_live_owners() {
        let recorder = RecordingScopeAdapter::default();
        let shared = Arc::new(Mutex::new(ScopeState::new(Box::new(recorder.clone()))));
        let first = owner(1);
        let visual = TierScope::new(Arc::clone(&shared), first.with_tier(TierKind::Visual));

        for generation in 1..=128 {
            let current = owner(generation);
            let gameplay = TierScope::new(Arc::clone(&shared), current.clone());
            assert_eq!(lock(&shared).active.len(), 2);
            assert!(gameplay.retire(RetireReason::Reload));
            drop(gameplay);

            let mut state = lock(&shared);
            assert_eq!(state.active.len(), 1);
            assert!(!state.is_retired(&visual.owner));
            state.begin(&first);
            assert!(state.open.is_empty());
            assert_eq!(
                state.upsert_layers(&first, 0, vec![layer("fog", "late")]),
                Err(ScopeError::Retired)
            );
            assert_eq!(
                state.insert_handle(
                    &current,
                    OwnedResource::new(HandleKind::Light, 1),
                    BTreeSet::new()
                ),
                Err(ScopeError::Retired)
            );
            assert!(!state.retire_owner(&first, RetireReason::Dropped));
            assert_eq!(
                recorder.take(),
                [ScopeEvent::OwnerRetired {
                    owner: current,
                    reason: RetireReason::Reload,
                    targets: vec![],
                    released: vec![],
                }]
            );
        }

        drop(visual);
        assert!(lock(&shared).active.is_empty());
    }

    #[test]
    fn tier_scope_drop_is_the_retirement_backstop() {
        let recorder = RecordingScopeAdapter::default();
        let shared: SharedScope = Arc::new(Mutex::new(ScopeState::new(Box::new(recorder.clone()))));
        let mut tier = TierScope::new(Arc::clone(&shared), owner(1));
        tier.reason = RetireReason::Dropped;
        tier.rebind(owner(2), RetireReason::Restore);
        drop(tier);
        let reasons: Vec<_> = recorder
            .take()
            .into_iter()
            .map(|event| match event {
                ScopeEvent::OwnerRetired { owner, reason, .. } => (owner.generation.0, reason),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(
            reasons,
            [(1, RetireReason::Restore), (2, RetireReason::Dropped)]
        );
    }

    #[test]
    fn rollback_undoes_in_transaction_upserts_overwrites_and_handle_mints() {
        let recorder = RecordingScopeAdapter::default();
        let mut state = ScopeState::new(Box::new(recorder.clone()));
        let m = owner(1);
        state.register(&m);
        state
            .upsert_layers(&m, 0, vec![layer("fog", "base")])
            .unwrap();
        let kept = state
            .insert_handle(&m, OwnedResource::new(HandleKind::Light, 1), BTreeSet::new())
            .unwrap();

        state.begin(&m);
        let mut overwrite = layer("fog", "base");
        overwrite.layer.value = 99.0;
        state
            .upsert_layers(&m, 0, vec![overwrite, layer("wind", "gust")])
            .unwrap();
        let transient = state
            .insert_handle(&m, OwnedResource::new(HandleKind::Beam, 2), BTreeSet::new())
            .unwrap();
        assert_eq!(state.layers().fold(&"fog".into(), 0.0).unwrap(), 99.0);
        assert_eq!(state.layers().owner_len(&m), 2);
        assert!(state.handles().get(&m, transient, HandleKind::Beam).is_ok());

        state.rollback(&m);
        assert_eq!(state.layers().fold(&"fog".into(), 0.0).unwrap(), 1.0);
        assert_eq!(state.layers().owner_len(&m), 1);
        assert!(!state.layers().has_layers(&"wind".into()));
        assert_eq!(
            state.handles().get(&m, transient, HandleKind::Beam),
            Err(HandleError::NotFound)
        );
        assert!(state.handles().get(&m, kept, HandleKind::Light).is_ok());
        assert!(recorder.events().is_empty());

        // Token monotonicity holds even after a rolled-back mint.
        let next = state
            .insert_handle(&m, OwnedResource::new(HandleKind::Beam, 3), BTreeSet::new())
            .unwrap();
        assert!(next.get() > transient.get());
    }
}
