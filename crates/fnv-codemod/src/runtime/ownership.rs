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
use crate::phase2c::{Phase2cAction, Phase2cCommand, Phase2cHost};
use crate::phase2c1::{Phase2c1Action, Phase2c1Command, Phase2c1Host};
use crate::phase2d::{Phase2dAction, Phase2dCommand, Phase2dHost};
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
}

enum ScopeAction {
    Phase2a(Phase2aCommand),
    Phase2b(Phase2bCommand),
    Phase2b1(Phase2b1Command),
    Phase2c(Phase2cCommand),
    Phase2c1(Phase2c1Command),
    Phase2d {
        owner: OwnerScope,
        command: Phase2dCommand,
    },
    Scope(ScopeEvent),
}

/// Changes staged by one guest call. Commit publishes the events; rollback
/// restores the registries and drops the events.
#[derive(Default)]
struct Transaction {
    undo: Vec<Undo>,
    actions: Vec<ScopeAction>,
}

/// Registries and adapter shared by every store of one host.
pub struct ScopeState {
    layers: LayeredModifierRegistry<ScopeTarget, f64>,
    handles: OwnedHandleRegistry,
    adapter: Box<dyn ScopeAdapter>,
    phase2a: Option<Arc<dyn Phase2aHost>>,
    phase2b: Option<Arc<dyn Phase2bHost>>,
    phase2b1: Option<Arc<dyn Phase2b1Host>>,
    phase2c: Option<Arc<dyn Phase2cHost>>,
    phase2c1: Option<Arc<dyn Phase2c1Host>>,
    phase2d: Option<Arc<dyn Phase2dHost>>,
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

    /// Publish `owner`'s staged changes to the adapters in exact chronological order.
    pub(super) fn commit(&mut self, owner: &OwnerScope) {
        if let Some(transaction) = self.open.remove(owner) {
            for action in transaction.actions {
                match action {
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
                    ScopeAction::Scope(event) => {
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
                            phase2d.apply_actions(&[Phase2dAction::Scope(event)]);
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
        released_count
    }

    /// Undo `owner`'s staged changes; the adapter never sees them.
    pub(super) fn rollback(&mut self, owner: &OwnerScope) {
        let Some(transaction) = self.open.remove(owner) else {
            return;
        };
        for undo in transaction.undo.into_iter().rev() {
            match undo {
                Undo::LayerRestore(target, name, entry) => {
                    self.layers.insert_unchecked(owner, target, name, entry);
                }
                Undo::LayerRemove(target, name) => {
                    self.layers.remove_one(owner, &target, &name);
                }
                Undo::HandleRestore(token, entry) => self.handles.restore(token, entry),
                Undo::HandleRemove(token) => self.handles.remove_uncommitted(owner, token),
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
                    phase2d.apply_actions(&[Phase2dAction::Scope(event)]);
                }
            }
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

    fn push_bounded_action(owner: &OwnerScope, transaction: &mut Transaction, action: ScopeAction) {
        const MAX_TRANSACTION_ACTIONS: usize = 4096;
        if transaction.actions.len() < MAX_TRANSACTION_ACTIONS {
            transaction.actions.push(action);
        } else if transaction.actions.len() == MAX_TRANSACTION_ACTIONS {
            tracing::warn!(
                "codemod[{owner}]: per-call command queue reached {MAX_TRANSACTION_ACTIONS}; \
                 dropping further commands in this call"
            );
        }
    }

    pub(super) fn record_phase2b_command(&mut self, owner: &OwnerScope, command: Phase2bCommand) {
        match self.open.get_mut(owner) {
            Some(transaction) => Self::push_bounded_action(owner, transaction, ScopeAction::Phase2b(command)),
            None => {
                if let Some(phase2b) = &self.phase2b {
                    phase2b.apply_action(Phase2bAction::Command(command));
                }
            }
        }
    }

    pub(super) fn record_phase2b1_command(&mut self, owner: &OwnerScope, command: Phase2b1Command) {
        match self.open.get_mut(owner) {
            Some(transaction) => Self::push_bounded_action(owner, transaction, ScopeAction::Phase2b1(command)),
            None => {
                if let Some(phase2b1) = &self.phase2b1 {
                    phase2b1.apply_action(Phase2b1Action::Command(command));
                }
            }
        }
    }

    pub(super) fn record_phase2c_command(&mut self, owner: &OwnerScope, command: Phase2cCommand) {
        match self.open.get_mut(owner) {
            Some(transaction) => Self::push_bounded_action(owner, transaction, ScopeAction::Phase2c(command)),
            None => {
                if let Some(phase2c) = &self.phase2c {
                    phase2c.apply_actions(&[Phase2cAction::Command(command)]);
                }
            }
        }
    }

    pub(super) fn record_phase2c1_command(
        &mut self,
        owner: &OwnerScope,
        command: Phase2c1Command,
    ) {
        match self.open.get_mut(owner) {
            Some(transaction) => Self::push_bounded_action(owner, transaction, ScopeAction::Phase2c1(command)),
            None => {
                if let Some(phase2c1) = &self.phase2c1 {
                    phase2c1.apply_actions(&[Phase2c1Action::Command(command)]);
                }
            }
        }
    }

    pub(super) fn record_phase2d_command(
        &mut self,
        owner: &OwnerScope,
        command: Phase2dCommand,
    ) {
        match self.open.get_mut(owner) {
            Some(transaction) => Self::push_bounded_action(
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
            }
        }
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
        let targets = removed.iter().map(|(target, _)| target.clone()).collect();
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
            phase2d.apply_actions(&[Phase2dAction::Scope(event)]);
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

    pub(super) fn commit(&self) {
        self.state().commit(&self.owner);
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
    pub fn retire_all_in_game(&mut self, game: &mut Game<'_>) -> BTreeMap<String, fnv_save::CodeModSaveState> {
        let ids: Vec<_> = self.mods.iter()
            .filter(|module| module.gameplay.is_some())
            .map(|module| module.id.clone())
            .collect();
        for id in ids {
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
        self.loaded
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
        }
        Ok(())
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
