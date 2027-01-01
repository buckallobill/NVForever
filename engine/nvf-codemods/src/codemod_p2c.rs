//! Live engine bridge for Code Mods 0.2 Phase 2C (`content`, `ai-patrols`,
//! and `dialogue-audio`).
//!
//! Connects `fnv_codemod::Host` to `SimState` (`FormStore`), `Game` (`GameData`,
//! `Companions`), `CombatForms`, `fnv_ai::Ai`, `DialogueMenu`, `activate`,
//! `voice`, `AudioOut`, and `engine/nvforever` (`codemod_content`, `lips`).

use bevy::prelude::*;
use fnv_codemod::modifiers::{BlendMode, LayerName, OwnerScope};
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2c::{
    ActivatorTarget, AiOrderSpec, ContainerRules, DialogueCheck, DialogueChoice, DialogueResponse,
    DialogueTarget, EncounterSpawnerSpec, EquipmentChange, FormLayerPatch, Phase2cAction,
    Phase2cCommand, Phase2cHost, RuntimeFormKind, RuntimeFormSpec, SpawnRefSpec, SpawnTarget,
    CODEMOD_RUNTIME_FORM_BASE, CODEMOD_RUNTIME_FORM_END, MAX_NPC_ITEMS,
};
use fnv_codemod::ScopeEvent;
use fnv_save::{RuntimeFormBinding, RuntimeFormsSection};
use fnv_sim::forms::{BaseData, BaseForm, Entry, Item, ItemKind, LeveledEntry};
use fnv_sim::FormId;
use nvf_play::codemod_hooks::{ContainerItemRuleView, ContainerRulesView, ContainerView, HandleId};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError, Weak};

/// One active `.glb`/`.gltf`/`procedural:*` model swap or runtime world object visual
/// consumed by `engine/nvforever/src/codemod_content.rs`.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelVisualEntry {
    pub mod_id: String,
    pub model_asset: String,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
}

/// Active layered model swap for a base form (`form_id -> (mod_id, model_asset)`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormModelSwap {
    pub mod_id: String,
    pub model_asset: String,
}

/// Active custom `[E]` activator prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivatorPromptEntry {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub target: ActivatorTarget,
    pub prompt_text: String,
    pub verb: String,
}

/// Active programmatic dialogue root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DialogueRootEntry {
    pub owner: OwnerScope,
    pub token: HandleToken,
    pub target: DialogueTarget,
    pub node_id: String,
    pub greeting: String,
    pub choices: Vec<DialogueChoice>,
}

/// One choice in an open programmatic dialogue menu, with pre-evaluated check state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvaluatedDialogueChoice {
    pub id: String,
    pub label: String,
    pub check_passed: bool,
    pub has_check: bool,
    pub goodbye: bool,
}

/// Live programmatic dialogue conversation currently displayed in `DialogueMenu`.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveCodemodDialogue {
    pub owner_mod_id: String,
    pub root_token: Option<u64>,
    pub npc: u32,
    pub speaker_name: String,
    pub node_id: String,
    pub line_text: Option<String>,
    pub line_remaining: f32,
    pub choices: Vec<EvaluatedDialogueChoice>,
    pub selected: usize,
    pub close_after_line: bool,
}

/// Pending voice line + subtitle + PCM jaw-motion envelope request.
#[derive(Clone, Debug, PartialEq)]
pub struct CodemodVoiceRequest {
    pub owner_mod_id: String,
    pub actor: u32,
    pub text: String,
    pub audio_asset: Option<String>,
    pub duration_secs: f32,
}

/// Active subtitle + PCM jaw-motion state for a spoken `say-line` or dialogue response.
#[derive(Clone, Debug)]
pub struct ActiveCodemodVoice {
    pub owner_mod_id: String,
    pub actor: u32,
    pub text: String,
    pub elapsed: f32,
    pub duration: f32,
    /// Normalized 0.0..=1.0 amplitude envelope sampled at ~30 Hz for jaw lip-sync fallback.
    pub envelope: Vec<f32>,
    lip: Option<VoiceLip>,
}

#[derive(Clone, Debug)]
struct VoiceLip {
    track: Arc<fnv_voice::Lip>,
    seconds: f64,
    // Negative while waiting for the device (real seconds), then clip seconds.
    // Without an audio clock, headless callers can still tick the line.
    playback: Option<f64>,
}

/// A jaw fallback can move an existing face. Only a loaded track needs its own.
#[derive(Clone, Copy, Debug)]
pub struct ActiveMouth {
    pub weights: [f32; fnv_voice::lip::PHONEMES],
    pub has_lip: bool,
}

// [design] Use the same package limits as facial voices in codemod_p2a.
fn load_voice_lip(
    bridge: &crate::codemod_p2a::Phase2aBridge,
    owner: &str,
    path: &str,
) -> Option<fnv_voice::Lip> {
    let bytes = bridge
        .read_package_asset(owner, path, &[".lip"], 2 << 20)
        .ok()?;
    let declared = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
    if declared > 4 << 20 {
        return None;
    }
    let mut lip = fnv_voice::Lip::parse(&bytes).ok()?;
    if lip.frames.is_empty() {
        return None;
    }
    // Bound guest weights before interpolation. Ignore head and expression channels.
    for frame in &mut lip.frames {
        for weight in &mut frame[..fnv_voice::lip::PHONEMES] {
            *weight = weight.clamp(0.0, 1.0);
        }
    }
    Some(lip)
}

impl ActiveCodemodVoice {
    fn phonemes(&self) -> [f32; fnv_voice::lip::PHONEMES] {
        let mut mouth = [0.0; fnv_voice::lip::PHONEMES];
        if let Some(lip) = &self.lip {
            let t = lip.playback.unwrap_or(f64::from(self.elapsed));
            if t < 0.0 || t >= lip.seconds {
                return mouth;
            }
            if let Some(frame) = lip.track.sample(t) {
                mouth.copy_from_slice(&frame[..fnv_voice::lip::PHONEMES]);
            }
        } else {
            mouth[0] = self.jaw_open();
        }
        mouth
    }

    pub fn jaw_open(&self) -> f32 {
        if self.duration <= 0.0 || self.elapsed >= self.duration {
            return 0.0;
        }
        if self.envelope.is_empty() {
            // Smooth synthetic speech cadence fallback when no PCM audio asset was provided.
            let t = self.elapsed;
            return ((t * 14.0).sin().abs() * 0.55 + (t * 7.3).cos().abs() * 0.25).clamp(0.0, 0.85);
        }
        let frac = (self.elapsed / self.duration).clamp(0.0, 0.999);
        let idx = ((frac * self.envelope.len() as f32) as usize).min(self.envelope.len() - 1);
        self.envelope[idx].clamp(0.0, 1.0)
    }
}

#[derive(Clone, Debug)]
struct FormLayerEntry {
    owner: OwnerScope,
    load_ordinal: usize,
    name: LayerName,
    priority: i32,
    weight: f32,
    mode: BlendMode,
    patch: FormLayerPatch,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct RuntimeFormRecord {
    owner: OwnerScope,
    token: HandleToken,
    form_id: u32,
    spec: RuntimeFormSpec,
}

#[derive(Clone, Debug)]
struct SpawnedRefRecord {
    owner: OwnerScope,
    token: HandleToken,
    ref_id: u32,
    world_ref_id: Option<u32>,
    pending_equipment: Vec<EquipmentChange>,
    spec: SpawnRefSpec,
}

#[derive(Clone, Debug)]
struct LeveledInjectionRecord {
    owner: OwnerScope,
    token: HandleToken,
    is_actor: bool,
    list_id: u32,
    target_id: u32,
    level: u16,
    count: u16,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct AiOrderRecord {
    owner: OwnerScope,
    token: HandleToken,
    actor: u32,
    order: AiOrderSpec,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct EncounterSpawnerRecord {
    owner: OwnerScope,
    token: HandleToken,
    spec: EncounterSpawnerSpec,
    spawned_refs: Vec<u32>,
    cooldown: f32,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct StatLayerEntry {
    write_order: u64,
    owner: OwnerScope,
    load_ordinal: usize,
    name: LayerName,
    priority: i32,
    weight: f32,
    mode: BlendMode,
    value: u8,
}

/// Maximum queued `say-line` voice requests retained before oldest eviction [design].
pub const MAX_PENDING_VOICES: usize = 32;
/// Maximum simultaneous active codemod voice overlays [design].
pub const MAX_ACTIVE_VOICES: usize = 64;

fn push_pending_voice_bounded(queue: &mut Vec<CodemodVoiceRequest>, req: CodemodVoiceRequest) {
    if queue.len() >= MAX_PENDING_VOICES {
        queue.remove(0);
    }
    queue.push(req);
}

#[derive(Default)]
struct Phase2cState {
    next_form_id: u32,
    next_ref_id: u32,
    legacy_refs: BTreeSet<u32>,
    world_instance: Option<u64>,
    next_av_write: u64,
    /// Durable `(mod_id, content_key) -> form_id` bindings (persisted in `runtime_forms_v1`).
    bindings: BTreeMap<(String, String), u32>,
    binding_meta: BTreeMap<u32, (String, String, RuntimeFormKind, String, Option<u32>)>,
    /// Active runtime form definitions.
    runtime_forms: BTreeMap<u32, RuntimeFormRecord>,
    /// Live reference to its defining base and current menu restrictions.
    container_rules: BTreeMap<u32, (u32, Arc<ContainerRulesView>)>,
    rules_world: Option<u32>,
    rules_presence: Option<u64>,
    /// Active spawned world refs.
    spawned_refs: BTreeMap<u32, SpawnedRefRecord>,
    /// Map each active spawn alias to its live `World::place` reference.
    bridge_to_world: BTreeMap<u32, u32>,
    /// Reverse mapping from actual `World::place` ref IDs back to bridge-allocated ref IDs.
    world_to_bridge: BTreeMap<u32, u32>,
    /// Retired world refs pending removal from `SimState::world`.
    pending_despawn_refs: Vec<u32>,
    /// Active leveled-list injections.
    leveled_injections: BTreeMap<u64, LeveledInjectionRecord>,
    /// Active layered form patches per target FormID.
    form_layers: BTreeMap<u32, Vec<FormLayerEntry>>,
    /// Active model swaps derived from folded `form_layers` (`base_form_id -> FormModelSwap`).
    model_swaps: BTreeMap<u32, FormModelSwap>,
    /// Active runtime world-object visuals (`ref_id -> ModelVisualEntry`).
    runtime_visuals: BTreeMap<u32, ModelVisualEntry>,
    /// Dirty forms whose `FormStore` / `GameData` / `CombatForms` overlays need syncing.
    dirty_forms: BTreeSet<u32>,
    removed_forms: BTreeSet<u32>,
    /// Runtime NPCs defined since this world began: the first definition gives the
    /// references from its save their face donor again.
    defined_npcs: BTreeSet<u32>,
    dirty_leveled_add: Vec<LeveledInjectionRecord>,
    dirty_leveled_remove: Vec<(u64, bool)>,
    /// Active AI orders & pending updates to push into `fnv_ai::Ai`.
    ai_orders: BTreeMap<u32, AiOrderRecord>,
    pending_ai_set: Vec<(u32, u64, AiOrderSpec)>,
    pending_ai_clear: Vec<u32>,
    /// Companion registrations owned by mods (`actor -> active owners`).
    companion_owners: BTreeMap<u32, BTreeSet<OwnerScope>>,
    /// `actor-control-v04` (#7405): who holds which actor down, and the actors whose
    /// holders changed since the last sync.
    held_down: Vec<(OwnerScope, u32)>,
    held_changed: BTreeSet<u32>,
    /// `split-premades-v04` (#9735): the premade characters mods registered, in the
    /// order they came, and whether the game has them yet.
    premades: Vec<(OwnerScope, fnv_game::split_premade::Premade)>,
    premades_dirty: bool,
    /// `second-action-v04` claims (#9732): each owner's one claim with its mod's place
    /// in the load order.
    second_actions: Vec<(OwnerScope, usize, fnv_codemod::phase2c::SecondActionClaim)>,
    /// `coop-revive-v04.set-revive-item` claims (#9740): each owner's item with its
    /// mod's place in the load order.
    revive_items: Vec<(OwnerScope, usize, u32)>,
    /// The co-op players down now, as `nvforever`'s co-op tells it
    /// (`coop-revive-v04.downed-peers`).
    coop_downed: Vec<u32>,
    dirty_companions: BTreeSet<u32>,
    /// Layered aggression / confidence overrides + dirty actor sets (applied nonpersistently on `Game`).
    aggression_layers: BTreeMap<u32, Vec<StatLayerEntry>>,
    confidence_layers: BTreeMap<u32, Vec<StatLayerEntry>>,
    dirty_aggression: BTreeSet<u32>,
    dirty_confidence: BTreeSet<u32>,
    /// Encounter spawners.
    spawners: BTreeMap<u64, EncounterSpawnerRecord>,
    /// Dialogue roots & active programmatic conversation.
    dialogue_roots: BTreeMap<u64, DialogueRootEntry>,
    pending_open_dialogue: Option<(String, u32, String)>,
    active_dialogue: Option<ActiveCodemodDialogue>,
    /// Custom `[E]` activator prompts & custom-activate event queue.
    activator_prompts: BTreeMap<u64, ActivatorPromptEntry>,
    custom_activate_events: Vec<(String, u32, u32)>,
    /// Pending & active `say-line` voice playback + jaw lip-sync state.
    pending_voice: Vec<CodemodVoiceRequest>,
    active_voices: BTreeMap<u32, ActiveCodemodVoice>,
    /// Visual generation counter so `codemod_content.rs` knows when visuals/swaps changed.
    visual_epoch: u64,
}

const WORLD_REF_ALIAS_BASE: u32 = fnv_sim::world::WORLD_REF_ALIASES.start;
const WORLD_REF_ALIAS_END: u32 = fnv_sim::world::WORLD_REF_ALIASES.end;

// Convert once at commit. Open menus share the snapshot until a rule is replaced.
fn container_rules_view(rules: &ContainerRules) -> ContainerRulesView {
    ContainerRulesView {
        only: rules.only.as_ref().map(|rows| {
            rows.iter()
                .map(|row| ContainerItemRuleView {
                    item: row.item,
                    most: row.most,
                    text: row.text.clone(),
                })
                .collect()
        }),
        text: rules.text.clone(),
        quest_text: rules.quest_text.clone(),
        max_weight: rules.max_weight,
        weight_text: rules.weight_text.clone(),
    }
}

impl Phase2cState {
    fn prune_deleted_containers(&mut self, world: &fnv_sim::World<'_>) {
        if self.container_rules.is_empty() {
            self.rules_presence = None;
            return;
        }
        let serial = world.presence_serial();
        if self.rules_presence.replace(serial) != Some(serial) {
            self.container_rules.retain(|&id, _| {
                let id = FormId(id);
                world.deleted_base(id).is_none() && world.peek(id).is_none_or(|r| !r.deleted())
            });
        }
    }

    fn ensure_allocators(&mut self) {
        if self.next_form_id < CODEMOD_RUNTIME_FORM_BASE {
            self.next_form_id = CODEMOD_RUNTIME_FORM_BASE;
        }
        if self.next_ref_id < WORLD_REF_ALIAS_BASE {
            self.next_ref_id = WORLD_REF_ALIAS_BASE;
        }
    }

    fn actor_key(&self, id: u32) -> Option<u32> {
        self.bridge_to_world.get(&id).copied().or_else(|| {
            let alias = (WORLD_REF_ALIAS_BASE..WORLD_REF_ALIAS_END).contains(&id);
            (!alias || self.legacy_refs.contains(&id) || self.spawned_refs.contains_key(&id)).then_some(id)
        })
    }

    fn clear_actor_target(&mut self, id: u32) {
        self.companion_owners.remove(&id);
        self.aggression_layers.remove(&id);
        self.confidence_layers.remove(&id);
        self.dirty_companions.remove(&id);
        self.dirty_aggression.remove(&id);
        self.dirty_confidence.remove(&id);
    }

    fn retire_spawned_ref(&mut self, alias: u32) {
        if let Some(rec) = self.spawned_refs.remove(&alias) {
            self.clear_actor_target(alias);
            self.runtime_visuals.remove(&alias);
            self.bridge_to_world.remove(&alias);
            if let Some(actual) = rec.world_ref_id {
                self.runtime_visuals.remove(&actual);
                self.world_to_bridge.remove(&actual);
                self.retire_world_target(actual);
            }
            self.visual_epoch = self.visual_epoch.wrapping_add(1);
        }
    }

    fn retire_world_target(&mut self, id: u32) {
        self.container_rules.remove(&id);
        self.clear_actor_target(id);
        if self.ai_orders.remove(&id).is_some() {
            self.pending_ai_clear.push(id);
        }
        self.pending_ai_set.retain(|(actor, _, _)| *actor != id);
        self.pending_despawn_refs.push(id);
    }

    fn recompute_model_swap(&mut self, form_id: u32) {
        let Some(layers) = self.form_layers.get(&form_id) else {
            if self.model_swaps.remove(&form_id).is_some() {
                self.visual_epoch = self.visual_epoch.wrapping_add(1);
            }
            return;
        };
        let mut sorted: Vec<&FormLayerEntry> = layers.iter().collect();
        sorted.sort_by(|a, b| {
            (a.priority, a.load_ordinal, &*a.owner.mod_id, a.name.as_str()).cmp(&(
                b.priority,
                b.load_ordinal,
                &*b.owner.mod_id,
                b.name.as_str(),
            ))
        });
        let mut winning: Option<FormModelSwap> = None;
        for entry in sorted {
            if let Some(ref model) = entry.patch.model {
                winning = Some(FormModelSwap {
                    mod_id: entry.owner.mod_id.to_string(),
                    model_asset: model.clone(),
                });
            }
        }
        if self.model_swaps.get(&form_id) != winning.as_ref() {
            match winning {
                Some(swap) => {
                    self.model_swaps.insert(form_id, swap);
                }
                None => {
                    self.model_swaps.remove(&form_id);
                }
            }
            self.visual_epoch = self.visual_epoch.wrapping_add(1);
        }
    }

    fn retire_owner(&mut self, owner: &OwnerScope) {
        // Retire runtime forms.
        let retired_forms: Vec<u32> = self
            .runtime_forms
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&id, _)| id)
            .collect();
        for id in retired_forms {
            self.container_rules.retain(|_, (base, _)| *base != id);
            self.runtime_forms.remove(&id);
            self.removed_forms.insert(id);
            self.dirty_forms.remove(&id);
        }
        // Retire AI orders BEFORE clearing `bridge_to_world` so live world IDs resolve accurately.
        let retired_ai: Vec<u32> = self
            .ai_orders
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&actor, _)| actor)
            .collect();
        for actor in retired_ai {
            self.ai_orders.remove(&actor);
            let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
            self.pending_ai_clear.push(live);
        }
        self.revive_items.retain(|(o, _, _)| o != owner);
        self.second_actions.retain(|(o, _, _)| o != owner);
        // An actor no other mod holds down is let go on the next sync.
        self.held_changed.extend(self.held_down.iter().filter(|(o, _)| o == owner).map(|(_, a)| *a));
        self.held_down.retain(|(o, _)| o != owner);
        if self.premades.iter().any(|(o, _)| o == owner) {
            self.premades.retain(|(o, _)| o != owner);
            self.premades_dirty = true;
        }
        // Retire companions BEFORE clearing `bridge_to_world`.
        let mut dirty_comp = Vec::new();
        for (&actor, owners) in self.companion_owners.iter_mut() {
            if owners.remove(owner) {
                let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                dirty_comp.push(live);
            }
        }
        self.dirty_companions.extend(dirty_comp);
        self.companion_owners.retain(|_, owners| !owners.is_empty());
        // Retire aggression/confidence layers BEFORE clearing `bridge_to_world`.
        let mut dirty_agg = Vec::new();
        for (&actor, layers) in self.aggression_layers.iter_mut() {
            let before = layers.len();
            layers.retain(|e| &e.owner != owner);
            if layers.len() != before {
                let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                dirty_agg.push(live);
            }
        }
        self.dirty_aggression.extend(dirty_agg);
        self.aggression_layers.retain(|_, v| !v.is_empty());
        let mut dirty_conf = Vec::new();
        for (&actor, layers) in self.confidence_layers.iter_mut() {
            let before = layers.len();
            layers.retain(|e| &e.owner != owner);
            if layers.len() != before {
                let live = self.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                dirty_conf.push(live);
            }
        }
        self.dirty_confidence.extend(dirty_conf);
        self.confidence_layers.retain(|_, v| !v.is_empty());
        // Retire spawned world refs (clearing both forward and reverse ref maps).
        let retired_refs: Vec<u32> = self
            .spawned_refs
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&id, _)| id)
            .collect();
        for ref_id in retired_refs {
            self.retire_spawned_ref(ref_id);
        }
        // Retire leveled injections.
        let retired_lv: Vec<(u64, bool)> = self
            .leveled_injections
            .iter()
            .filter(|(_, r)| &r.owner == owner)
            .map(|(&t, r)| (t, r.is_actor))
            .collect();
        for (tok, is_actor) in retired_lv {
            self.leveled_injections.remove(&tok);
            self.dirty_leveled_remove.push((tok, is_actor));
        }
        // Retire layered form patches.
        let affected_forms: Vec<u32> = self.form_layers.keys().copied().collect();
        for form_id in affected_forms {
            let mut changed = false;
            if let Some(entries) = self.form_layers.get_mut(&form_id) {
                let before = entries.len();
                entries.retain(|e| &e.owner != owner);
                changed = entries.len() != before;
                if entries.is_empty() {
                    self.form_layers.remove(&form_id);
                }
            }
            if changed {
                self.recompute_model_swap(form_id);
                if self.form_layers.contains_key(&form_id) || self.runtime_forms.contains_key(&form_id) {
                    self.dirty_forms.insert(form_id);
                } else {
                    self.removed_forms.insert(form_id);
                }
            }
        }
        // Retire encounter spawners & their spawned refs.
        let retired_spawners: Vec<u64> = self
            .spawners
            .iter()
            .filter(|(_, s)| &s.owner == owner)
            .map(|(&t, _)| t)
            .collect();
        for tok in retired_spawners {
            if let Some(sp) = self.spawners.remove(&tok) {
                for id in sp.spawned_refs {
                    self.retire_world_target(id);
                }
            }
        }
        // Retire dialogue roots & close active dialogue if owned by this mod.
        self.dialogue_roots.retain(|_, r| &r.owner != owner);
        if self
            .active_dialogue
            .as_ref()
            .is_some_and(|d| d.owner_mod_id == *owner.mod_id)
        {
            self.active_dialogue = None;
        }
        // Retire activator prompts & purge pending/active voices for this mod.
        self.activator_prompts.retain(|_, p| &p.owner != owner);
        self.pending_voice.retain(|v| v.owner_mod_id != *owner.mod_id);
        self.active_voices.retain(|_, v| v.owner_mod_id != *owner.mod_id);
    }

    fn release_handle(&mut self, owner: &OwnerScope, token: HandleToken) {
        let raw = token.get();
        // Runtime form handle.
        if let Some(&form_id) = self
            .runtime_forms
            .iter()
            .find(|(_, r)| &r.owner == owner && r.token == token)
            .map(|(id, _)| id)
        {
            self.runtime_forms.remove(&form_id);
            self.container_rules.retain(|_, (base, _)| *base != form_id);
            self.removed_forms.insert(form_id);
            self.dirty_forms.remove(&form_id);
        }
        // World ref handle.
        if let Some(&ref_id) = self
            .spawned_refs
            .iter()
            .find(|(_, r)| &r.owner == owner && r.token == token)
            .map(|(id, _)| id)
        {
            self.retire_spawned_ref(ref_id);
        }
        // Leveled injection handle.
        if let Some(rec) = self.leveled_injections.remove(&raw) {
            self.dirty_leveled_remove.push((raw, rec.is_actor));
        }
        // AI order handle.
        if let Some(&actor) = self
            .ai_orders
            .iter()
            .find(|(_, r)| &r.owner == owner && r.token == token)
            .map(|(a, _)| a)
        {
            self.ai_orders.remove(&actor);
            self.pending_ai_clear.push(actor);
        }
        // Encounter spawner handle.
        if self.spawners.get(&raw).is_some_and(|sp| &sp.owner == owner) {
            let sp = self.spawners.remove(&raw).unwrap();
            for id in sp.spawned_refs {
                self.retire_world_target(id);
            }
        }
        // Dialogue root & activator prompt handles (verify owner before removing).
        if self.dialogue_roots.get(&raw).is_some_and(|r| &r.owner == owner) {
            self.dialogue_roots.remove(&raw);
            if self
                .active_dialogue
                .as_ref()
                .is_some_and(|d| d.root_token == Some(raw))
            {
                self.active_dialogue = None;
            }
        }
        if self.activator_prompts.get(&raw).is_some_and(|p| &p.owner == owner) {
            self.activator_prompts.remove(&raw);
        }
    }
}

pub use nvf_play::codemod_hooks::ModSecondAction;

/// Shared engine bridge for Code Mods 0.2 Phase 2C.
#[derive(Resource, Clone, Default)]
pub struct Phase2cBridge {
    state: Arc<Mutex<Phase2cState>>,
}

impl Phase2cBridge {
    /// The second action a mod claimed on reference `form_id` (`second-action-v04`,
    /// #9732), of the last mod in load order that claims it; `None` for a reference no
    /// mod claims, which is every reference while no mod uses the interface.
    pub fn second_action_for(&self, form_id: u32) -> Option<ModSecondAction> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.second_actions.is_empty() {
            return None;
        }
        // A reference a mod spawned has the id the mod was given beside the world's.
        let alias = st.world_to_bridge.get(&form_id).copied();
        st.second_actions
            .iter()
            .filter(|(_, _, claim)| claim.target == form_id || Some(claim.target) == alias)
            .max_by_key(|(owner, ordinal, _)| (*ordinal, owner.mod_id.to_string()))
            .map(|(owner, _, claim)| ModSecondAction {
                mod_id: owner.mod_id.to_string(),
                target: claim.target,
                word: claim.word.clone(),
                activate_word: claim.activate_word.clone(),
            })
    }

    /// What a mod claimed this player's co-op revives use (`coop-revive-v04`, #9740):
    /// the claim of the last mod in load order that has one. The caller checks the item
    /// (`nvf_play::coop_mates::revive_item`).
    pub fn revive_item_claim(&self) -> Option<FormId> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.revive_items.iter().max_by_key(|(owner, ordinal, _)| (*ordinal, owner.mod_id.to_string())).map(|(_, _, item)| FormId(*item))
    }

    /// The co-op players down now (their `coop-net` peer ids), for
    /// `coop-revive-v04.downed-peers`; `nvforever`'s co-op keeps it.
    pub fn set_coop_downed_peers(&self, peers: Vec<u32>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.coop_downed != peers {
            st.coop_downed = peers;
        }
    }

    /// Reset per-world runtime overlays and pending queues on save load or new game while
    /// preserving durable `(mod_id, content_key) -> form_id` bindings.
    pub(crate) fn reset_for_new_session(&self, world_instance: u64, legacy: impl IntoIterator<Item = u32>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Self::reset_world_state(&mut st, world_instance, legacy);
    }

    fn reset_world_state(st: &mut Phase2cState, world_instance: u64, legacy: impl IntoIterator<Item = u32>) {
        st.legacy_refs = legacy.into_iter().collect();
        st.world_instance = Some(world_instance);
        st.spawned_refs.clear();
        st.defined_npcs.clear();
        st.container_rules.clear();
        st.rules_world = None;
        st.rules_presence = None;
        st.bridge_to_world.clear();
        st.world_to_bridge.clear();
        st.pending_despawn_refs.clear();
        st.runtime_visuals.clear();
        st.ai_orders.clear();
        st.pending_ai_set.clear();
        st.pending_ai_clear.clear();
        st.companion_owners.clear();
        st.revive_items.clear();
        st.second_actions.clear();
        st.held_down.clear();
        st.held_changed.clear();
        st.premades_dirty |= !st.premades.is_empty();
        st.premades.clear();
        st.coop_downed.clear();
        st.dirty_companions.clear();
        st.aggression_layers.clear();
        st.confidence_layers.clear();
        st.dirty_aggression.clear();
        st.dirty_confidence.clear();
        st.spawners.clear();
        st.dialogue_roots.clear();
        st.pending_open_dialogue = None;
        st.active_dialogue = None;
        st.activator_prompts.clear();
        st.custom_activate_events.clear();
        st.pending_voice.clear();
        st.active_voices.clear();
        st.visual_epoch = st.visual_epoch.wrapping_add(1);
    }

    /// Export all active `(mod_id, content_key) <-> form_id` bindings for `.nvfsave`'s
    /// `runtime_forms_v1` section. Returns `None` when no runtime forms exist.
    pub fn export_runtime_forms_section(&self) -> Option<RuntimeFormsSection> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.binding_meta.is_empty() {
            return None;
        }
        let bindings = st
            .binding_meta
            .iter()
            .map(|(&form_id, (mod_id, key, kind, name, clone_from))| RuntimeFormBinding {
                mod_id: mod_id.clone(),
                content_key: key.clone(),
                kind: kind.as_str().to_string(),
                form_id,
                fallback_name: Some(name.clone()),
                fallback_base: *clone_from,
            })
            .collect();
        Some(RuntimeFormsSection::new(bindings))
    }

    /// Pre-seed durable runtime FormID bindings from a loaded save's `runtime_forms_v1`
    /// section BEFORE `World::restore`, returning `(rebind_map, tombstones)` for any
    /// mods that are currently loaded vs uninstalled.
    pub fn plan_runtime_forms_restore(
        &self,
        section: &RuntimeFormsSection,
        loaded_mod_ids: &BTreeSet<String>,
    ) -> (BTreeMap<u32, u32>, BTreeSet<u32>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.ensure_allocators();
        let mut rebind = BTreeMap::new();
        let mut tombstones = BTreeSet::new();
        let mut occupied: BTreeSet<u32> = st.bindings.values().copied().collect();
        for b in &section.bindings {
            if !fnv_save::is_codemod_runtime_form(b.form_id) {
                continue;
            }
            if !loaded_mod_ids.contains(&b.mod_id) {
                tombstones.insert(b.form_id);
                continue;
            }
            let key = (b.mod_id.clone(), b.content_key.clone());
            if let Some(&live_id) = st.bindings.get(&key) {
                if live_id != b.form_id {
                    rebind.insert(b.form_id, live_id);
                }
            } else if b.form_id >= CODEMOD_RUNTIME_FORM_BASE && b.form_id < CODEMOD_RUNTIME_FORM_END {
                if occupied.contains(&b.form_id) {
                    // Saved FormID is already claimed by another `(mod_id, content_key)`:
                    // allocate a fresh non-colliding FormID and record a rebind.
                    while occupied.contains(&st.next_form_id) && st.next_form_id < CODEMOD_RUNTIME_FORM_END {
                        st.next_form_id += 1;
                    }
                    if st.next_form_id < CODEMOD_RUNTIME_FORM_END {
                        let fresh = st.next_form_id;
                        st.next_form_id += 1;
                        st.bindings.insert(key, fresh);
                        occupied.insert(fresh);
                        rebind.insert(b.form_id, fresh);
                    }
                } else {
                    st.bindings.insert(key, b.form_id);
                    occupied.insert(b.form_id);
                    st.next_form_id = st.next_form_id.max(b.form_id.saturating_add(1));
                }
            }
        }
        (rebind, tombstones)
    }

    /// Current visual epoch (increments whenever runtime visuals or `.glb` model swaps change).
    pub fn visual_epoch(&self) -> u64 {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).visual_epoch
    }

    /// Snapshot of active layered `.glb`/`.gltf`/`.nif` model swaps (`base_form_id -> FormModelSwap`).
    pub fn model_swaps_snapshot(&self) -> BTreeMap<u32, FormModelSwap> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .model_swaps
            .clone()
    }

    /// Snapshot of active runtime world-object `.glb`/`procedural:*` visuals (`ref_id -> ModelVisualEntry`).
    pub fn runtime_visuals_snapshot(&self) -> BTreeMap<u32, ModelVisualEntry> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .runtime_visuals
            .clone()
    }

    /// Look up a custom `[E]` activator prompt for `(world_ref, base_form)`.
    /// Prefers an exact `WorldRef` match (checking both live world ref and bridge ref alias)
    /// over a `BaseForm` match.
    pub fn activator_prompt(&self, world_ref: u32, base_form: Option<u32>) -> Option<ActivatorPromptEntry> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let bridge_alias = st.world_to_bridge.get(&world_ref).copied();
        if let Some(p) = st.activator_prompts.values().find(|p| {
            p.target == ActivatorTarget::WorldRef(world_ref)
                || bridge_alias.is_some_and(|b| p.target == ActivatorTarget::WorldRef(b))
        }) {
            return Some(p.clone());
        }
        if let Some(base) = base_form {
            if let Some(p) = st
                .activator_prompts
                .values()
                .find(|p| p.target == ActivatorTarget::BaseForm(base))
            {
                return Some(p.clone());
            }
        }
        None
    }

    /// Enqueue a `custom-activate` event for `events-v02` delivery.
    pub fn push_custom_activate(&self, owner_mod_id: String, target: u32, actor: u32) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .custom_activate_events
            .push((owner_mod_id, target, actor));
    }

    /// Drain queued `custom-activate` events.
    pub fn drain_custom_activate_events(&self) -> Vec<(String, u32, u32)> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .custom_activate_events,
        )
    }

    /// Look up a programmatic dialogue root for `(actor_ref, actor_base, optional node_id)`.
    /// Matches both live world ref and bridge ref alias.
    pub fn find_dialogue_root(
        &self,
        actor_ref: u32,
        actor_base: Option<u32>,
        node_id: Option<&str>,
    ) -> Option<DialogueRootEntry> {
        self.find_dialogue_root_inner(None, actor_ref, actor_base, node_id)
    }

    /// Look up a programmatic dialogue root owned strictly by `owner_mod_id`.
    pub fn find_dialogue_root_for_mod(
        &self,
        owner_mod_id: &str,
        actor_ref: u32,
        actor_base: Option<u32>,
        node_id: Option<&str>,
    ) -> Option<DialogueRootEntry> {
        self.find_dialogue_root_inner(Some(owner_mod_id), actor_ref, actor_base, node_id)
    }

    fn find_dialogue_root_inner(
        &self,
        owner_mod_id: Option<&str>,
        actor_ref: u32,
        actor_base: Option<u32>,
        node_id: Option<&str>,
    ) -> Option<DialogueRootEntry> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let bridge_alias = st.world_to_bridge.get(&actor_ref).copied();
        let world_alias = st.bridge_to_world.get(&actor_ref).copied();
        let matches_meta = |r: &DialogueRootEntry| {
            owner_mod_id.is_none_or(|m| &*r.owner.mod_id == m)
                && node_id.is_none_or(|n| r.node_id == n)
        };
        if let Some(r) = st.dialogue_roots.values().find(|r| {
            matches_meta(r)
                && (r.target == DialogueTarget::ActorRef(actor_ref)
                    || bridge_alias.is_some_and(|b| r.target == DialogueTarget::ActorRef(b))
                    || world_alias.is_some_and(|w| r.target == DialogueTarget::ActorRef(w)))
        }) {
            return Some(r.clone());
        }
        if let Some(base) = actor_base {
            if let Some(r) = st
                .dialogue_roots
                .values()
                .find(|r| matches_meta(r) && r.target == DialogueTarget::ActorBase(base))
            {
                return Some(r.clone());
            }
        }
        None
    }

    /// Return a clone of the active programmatic dialogue conversation, if any.
    pub fn active_dialogue(&self) -> Option<ActiveCodemodDialogue> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_dialogue
            .clone()
    }

    /// Set or clear the active programmatic dialogue conversation.
    pub fn set_active_dialogue(&self, dlg: Option<ActiveCodemodDialogue>) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_dialogue = dlg;
    }

    /// Take any pending `open-dialogue(npc, node_id)` request.
    pub fn take_pending_open_dialogue(&self) -> Option<(String, u32, String)> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pending_open_dialogue
            .take()
    }

    /// Return active PCM amplitude jaw-open amount (`0.0..=1.0`) for `actor`, if speaking a
    /// Code Mod `say-line` / dialogue response (resolving bridge/world ref aliases).
    pub fn jaw_open(&self, actor: u32) -> Option<f32> {
        self.with_voice(actor, ActiveCodemodVoice::jaw_open)
    }

    /// Sample just the mouth, falling back to the usual jaw weight without a sidecar.
    pub fn phonemes(&self, actor: u32) -> Option<[f32; fnv_voice::lip::PHONEMES]> {
        self.with_voice(actor, ActiveCodemodVoice::phonemes)
    }

    /// Mouths keyed by drawn world reference, including silent frames of active lines.
    pub fn active_mouths(&self) -> BTreeMap<u32, ActiveMouth> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut mouths = BTreeMap::new();
        for (&id, voice) in &st.active_voices {
            // A line may predate placement. Prefer a direct world entry, as with_voice does.
            let actor = st.bridge_to_world.get(&id).copied().unwrap_or(id);
            if actor == id || !st.active_voices.contains_key(&actor) {
                mouths.insert(actor, ActiveMouth {
                    weights: voice.phonemes(),
                    has_lip: voice.lip.is_some(),
                });
            }
        }
        mouths
    }

    fn with_voice<T>(
        &self,
        actor: u32,
        sample: impl FnOnce(&ActiveCodemodVoice) -> T,
    ) -> Option<T> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.active_voices
            .get(&actor)
            .or_else(|| {
                st.world_to_bridge
                    .get(&actor)
                    .and_then(|b| st.active_voices.get(b))
            })
            .or_else(|| {
                st.bridge_to_world
                    .get(&actor)
                    .and_then(|w| st.active_voices.get(w))
            })
            .map(sample)
    }

    /// Return the most recent active subtitle from `say-line`, if any.
    pub fn active_subtitle(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_voices
            .values()
            .next_back()
            .map(|v| v.text.clone())
    }

    /// Record an active voice line (called when `say-line` or a voiced dialogue response begins),
    /// keyed by the live `World::place` ref ID when spawned.
    pub fn push_active_voice(
        &self,
        owner_mod_id: String,
        actor: u32,
        text: String,
        duration: f32,
        envelope: Vec<f32>,
    ) {
        self.push_active_voice_with_lip(owner_mod_id, actor, text, duration, envelope, None);
    }

    #[cfg(feature = "test-support")]
    pub fn test_voice_lip(&self, actor: u32, lip: fnv_voice::Lip) {
        let lip = VoiceLip { track: Arc::new(lip), seconds: 1.0, playback: None };
        self.push_active_voice_with_lip("speaker".into(), actor, "Line".into(), 1.0, vec![], Some(lip));
    }

    fn push_active_voice_with_lip(
        &self,
        owner_mod_id: String,
        actor: u32,
        text: String,
        duration: f32,
        envelope: Vec<f32>,
        lip: Option<VoiceLip>,
    ) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let live_actor = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
        if !st.active_voices.contains_key(&live_actor) && st.active_voices.len() >= MAX_ACTIVE_VOICES {
            if let Some(evict) = st
                .active_voices
                .iter()
                .max_by(|a, b| a.1.elapsed.total_cmp(&b.1.elapsed))
                .map(|(&k, _)| k)
            {
                st.active_voices.remove(&evict);
            }
        }
        st.active_voices.insert(
            live_actor,
            ActiveCodemodVoice {
                owner_mod_id,
                actor: live_actor,
                text,
                elapsed: 0.0,
                duration: duration.max(0.25),
                envelope,
                lip,
            },
        );
    }

    /// Advance active voice timers and retire finished lines.
    pub fn tick_voices(&self, dt: f32) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for v in st.active_voices.values_mut() {
            v.elapsed += dt;
        }
        st.active_voices.retain(|_, v| v.elapsed < v.duration);
    }

    /// Drain pending `say-line` voice requests.
    pub fn drain_pending_voice(&self) -> Vec<CodemodVoiceRequest> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pending_voice,
        )
    }

    /// Ingest optional `dialogue-v04` voice lip-sync cues into the live voice/jaw queue.
    pub fn ingest_dialogue_v04_voice_cues(
        &self,
        cues: Vec<crate::codemod_p4c_world::DialogueVoiceCue>,
    ) {
        if cues.is_empty() {
            return;
        }
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for cue in cues {
            push_pending_voice_bounded(
                &mut st.pending_voice,
                CodemodVoiceRequest {
                    owner_mod_id: cue.owner_mod_id,
                    actor: cue.actor,
                    text: cue.text,
                    audio_asset: Some(cue.voice_asset),
                    duration_secs: cue.duration_secs,
                },
            );
        }
    }

    /// Drain pending AI directive sets and clears for `fnv_ai::Ai`, translating BOTH `actor`
    /// and any `Follow`/`Attack` target ref IDs to live `World::place` ref IDs where spawned.
    pub fn drain_ai_updates(&self) -> (Vec<(u32, u64, AiOrderSpec)>, Vec<u32>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let map_ref = |id: u32, tbl: &BTreeMap<u32, u32>| tbl.get(&id).copied().unwrap_or(id);
        let pending_set = std::mem::take(&mut st.pending_ai_set);
        let pending_clear = std::mem::take(&mut st.pending_ai_clear);
        let sets = pending_set
            .into_iter()
            .map(|(actor, tok, ord)| {
                let live_actor = map_ref(actor, &st.bridge_to_world);
                let translated_ord = match ord {
                    AiOrderSpec::Follow { target, distance } => AiOrderSpec::Follow {
                        target: map_ref(target, &st.bridge_to_world),
                        distance,
                    },
                    AiOrderSpec::Attack { target } => AiOrderSpec::Attack {
                        target: map_ref(target, &st.bridge_to_world),
                    },
                    other => other,
                };
                (live_actor, tok, translated_ord)
            })
            .collect();
        let clears = pending_clear
            .into_iter()
            .map(|actor| map_ref(actor, &st.bridge_to_world))
            .collect();
        (sets, clears)
    }

    /// Apply the known exclusions now. Keep the request until the next world sync
    /// gives newly spawned references their live IDs (or retires failed spawns).
    pub(crate) fn take_vehicle_exclusions(&self, request: &mut Option<Vec<u32>>) -> Option<Vec<u32>> {
        let refs = request.as_ref()?;
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let live: Vec<_> = refs
            .iter()
            .filter_map(|&id| match st.spawned_refs.get(&id) {
                Some(rec) => rec.world_ref_id,
                None => Some(id),
            })
            .collect();
        if live.len() == refs.len() {
            *request = None;
        }
        Some(live)
    }

    pub(crate) fn container_view(&self, container: u32, base: u32) -> Option<ContainerView> {
        if !fnv_codemod::phase2c::is_runtime_form_id(base) {
            return None;
        }
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let form = st.runtime_forms.get(&base)?;
        if form.spec.kind() != RuntimeFormKind::WorldContainer {
            return None;
        }
        let rules = st.container_rules.get(&container)
            .filter(|(expected, _)| *expected == base)
            .map(|(_, rules)| Arc::clone(rules));
        Some(ContainerView {
            definition: HandleId::new(form.token.get())?,
            rules,
        })
    }

    /// Translate a spawn alias to its live `World::place` reference.
    pub fn resolve_world_ref(&self, ref_id: u32) -> u32 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bridge_to_world
            .get(&ref_id)
            .copied()
            .unwrap_or(ref_id)
    }

    /// Translate a live `World::place` ref ID back to its bridge-allocated guest ref ID.
    pub fn resolve_bridge_ref(&self, world_ref: u32) -> u32 {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .world_to_bridge
            .get(&world_ref)
            .copied()
            .unwrap_or(world_ref)
    }
}

impl Phase2cHost for Phase2cBridge {
    fn container_target(&self, owner: &OwnerScope, id: u32) -> Option<(u32, Option<HandleToken>)> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let alias = st.world_to_bridge.get(&id).copied().unwrap_or(id);
        if let Some(spawn) = st.spawned_refs.get(&alias) {
            return (&spawn.owner == owner).then_some((spawn.world_ref_id?, Some(spawn.token)));
        }
        // An unknown spawn alias is refused. Any other id is a reference of this world.
        let alias = (WORLD_REF_ALIAS_BASE..WORLD_REF_ALIAS_END).contains(&id) && !st.legacy_refs.contains(&id);
        (!alias && !st.pending_despawn_refs.contains(&id)).then_some((id, None))
    }

    fn container_token(&self, owner: &OwnerScope, base: u32) -> Option<HandleToken> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let form = st.runtime_forms.get(&base)?;
        (&form.owner == owner && form.spec.kind() == RuntimeFormKind::WorldContainer)
            .then_some(form.token)
    }

    fn ruled_containers(&self) -> Vec<u32> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.container_rules.keys().copied().collect()
    }

    fn spawn_target(&self, owner: &OwnerScope, raw: u32) -> SpawnTarget {
        if !(WORLD_REF_ALIAS_BASE..WORLD_REF_ALIAS_END).contains(&raw) {
            return SpawnTarget::Live(raw);
        }
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.legacy_refs.contains(&raw) {
            return SpawnTarget::Live(raw);
        }
        let Some(rec) = st.spawned_refs.get(&raw).filter(|rec| &rec.owner == owner) else {
            return SpawnTarget::Invalid;
        };
        rec.world_ref_id.map_or(
            SpawnTarget::Pending(rec.pending_equipment.len()),
            SpawnTarget::Live,
        )
    }

    fn resolve_world_ref(&self, ref_id: u32) -> u32 {
        // The inherent lookup: its map from the ids `spawn-world-ref` hands out (#8461).
        Phase2cBridge::resolve_world_ref(self, ref_id)
    }

    fn allocate_runtime_form(
        &self,
        mod_id: &str,
        key: &str,
        _kind: RuntimeFormKind,
    ) -> Result<u32, String> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.ensure_allocators();
        let map_key = (mod_id.to_string(), key.to_string());
        if let Some(&existing) = st.bindings.get(&map_key) {
            return Ok(existing);
        }
        if st.next_form_id >= CODEMOD_RUNTIME_FORM_END {
            return Err("Code Mods 0.2 runtime FormID range exhausted".to_string());
        }
        let id = st.next_form_id;
        st.next_form_id += 1;
        st.bindings.insert(map_key, id);
        Ok(id)
    }

    fn resolve_runtime_form(&self, mod_id: &str, key: &str) -> Option<u32> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .bindings
            .get(&(mod_id.to_string(), key.to_string()))
            .copied()
    }

    fn coop_downed_peers(&self) -> Vec<u32> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).coop_downed.clone()
    }

    fn allocate_world_ref(&self, _base: u32) -> Result<u32, String> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.ensure_allocators();
        while st.next_ref_id < WORLD_REF_ALIAS_END && st.legacy_refs.contains(&st.next_ref_id) {
            st.next_ref_id += 1;
        }
        let id = st.next_ref_id;
        if id >= WORLD_REF_ALIAS_END {
            return Err("Code Mods 0.2 world reference range exhausted".into());
        }
        st.next_ref_id += 1;
        Ok(id)
    }

    fn apply_actions(&self, actions: &[Phase2cAction]) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let st = &mut *state;
        for action in actions {
            match action {
                Phase2cAction::Scope(ScopeEvent::OwnerRetired { owner, .. }) => {
                    st.retire_owner(owner);
                }
                Phase2cAction::Scope(ScopeEvent::HandlesReleased { owner, released }) => {
                    for &(token, _) in released {
                        st.release_handle(owner, token);
                    }
                }
                Phase2cAction::Scope(ScopeEvent::LayersCleared { owner, name, .. }) => {
                    let affected: Vec<u32> = st.form_layers.keys().copied().collect();
                    for form_id in affected {
                        let mut changed = false;
                        if let Some(entries) = st.form_layers.get_mut(&form_id) {
                            let before = entries.len();
                            entries.retain(|e| !(&e.owner == owner && &e.name == name));
                            changed = entries.len() != before;
                            if entries.is_empty() {
                                st.form_layers.remove(&form_id);
                            }
                        }
                        if changed {
                            st.recompute_model_swap(form_id);
                            if st.form_layers.contains_key(&form_id) || st.runtime_forms.contains_key(&form_id) {
                                st.dirty_forms.insert(form_id);
                            } else {
                                st.removed_forms.insert(form_id);
                            }
                        }
                    }
                    let mut dirty_agg = Vec::new();
                    for (&actor, layers) in st.aggression_layers.iter_mut() {
                        let before = layers.len();
                        layers.retain(|e| !(&e.owner == owner && &e.name == name));
                        if layers.len() != before {
                            let live = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            dirty_agg.push(live);
                        }
                    }
                    st.dirty_aggression.extend(dirty_agg);
                    st.aggression_layers.retain(|_, v| !v.is_empty());
                    let mut dirty_conf = Vec::new();
                    for (&actor, layers) in st.confidence_layers.iter_mut() {
                        let before = layers.len();
                        layers.retain(|e| !(&e.owner == owner && &e.name == name));
                        if layers.len() != before {
                            let live = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            dirty_conf.push(live);
                        }
                    }
                    st.dirty_confidence.extend(dirty_conf);
                    st.confidence_layers.retain(|_, v| !v.is_empty());
                }
                Phase2cAction::Command(cmd) => match cmd {
                    Phase2cCommand::DefineRuntimeForm {
                        owner,
                        token,
                        form_id,
                        spec,
                    } => {
                        st.binding_meta.insert(
                            *form_id,
                            (
                                owner.mod_id.to_string(),
                                spec.key().to_string(),
                                spec.kind(),
                                spec.name().to_string(),
                                spec.clone_from(),
                            ),
                        );
                        if spec.kind() != RuntimeFormKind::WorldContainer {
                            st.container_rules.retain(|_, (base, _)| *base != *form_id);
                        }
                        st.runtime_forms.insert(
                            *form_id,
                            RuntimeFormRecord {
                                owner: owner.clone(),
                                token: *token,
                                form_id: *form_id,
                                spec: spec.clone(),
                            },
                        );
                        st.removed_forms.remove(form_id);
                        st.dirty_forms.insert(*form_id);
                    }
                    Phase2cCommand::SpawnWorldRef {
                        owner,
                        token,
                        ref_id,
                        spec,
                    } => {
                        // If the base is a runtime world object with a `.glb`/`procedural:*` model,
                        // register its visual immediately for `codemod_content.rs`.
                        let visual_model = st.runtime_forms.get(&spec.base).and_then(|rf| {
                            if let RuntimeFormSpec::WorldObject(wo) = &rf.spec {
                                wo.model.clone()
                            } else {
                                None
                            }
                        });
                        if let Some(model_asset) = visual_model {
                            st.runtime_visuals.insert(
                                *ref_id,
                                ModelVisualEntry {
                                    mod_id: owner.mod_id.to_string(),
                                    model_asset,
                                    position: spec.position,
                                    rotation: spec.rotation,
                                    scale: spec.scale,
                                },
                            );
                            st.visual_epoch = st.visual_epoch.wrapping_add(1);
                        }
                        st.spawned_refs.insert(
                            *ref_id,
                            SpawnedRefRecord {
                                owner: owner.clone(),
                                token: *token,
                                ref_id: *ref_id,
                                world_ref_id: None,
                                pending_equipment: Vec::new(),
                                spec: *spec,
                            },
                        );
                    }
                    Phase2cCommand::ChangeSpawnEquipment {
                        owner,
                        ref_id,
                        change,
                    } => {
                        if let Some(rec) = st.spawned_refs.get_mut(ref_id).filter(|rec| {
                            &rec.owner == owner
                                && rec.world_ref_id.is_none()
                                && rec.pending_equipment.len() < MAX_NPC_ITEMS
                        }) {
                            rec.pending_equipment.push(*change);
                        }
                    }
                    Phase2cCommand::InjectLeveledItem {
                        owner,
                        token,
                        list_id,
                        item,
                        level,
                        count,
                    } => {
                        let rec = LeveledInjectionRecord {
                            owner: owner.clone(),
                            token: *token,
                            is_actor: false,
                            list_id: *list_id,
                            target_id: *item,
                            level: *level,
                            count: *count,
                        };
                        st.leveled_injections.insert(token.get(), rec.clone());
                        st.dirty_leveled_add.push(rec);
                    }
                    Phase2cCommand::InjectLeveledActor {
                        owner,
                        token,
                        list_id,
                        actor_base,
                        level,
                        count,
                    } => {
                        let rec = LeveledInjectionRecord {
                            owner: owner.clone(),
                            token: *token,
                            is_actor: true,
                            list_id: *list_id,
                            target_id: *actor_base,
                            level: *level,
                            count: *count,
                        };
                        st.leveled_injections.insert(token.get(), rec.clone());
                        st.dirty_leveled_add.push(rec);
                    }
                    Phase2cCommand::PatchFormLayer {
                        owner,
                        load_ordinal,
                        form_id,
                        name,
                        priority,
                        weight,
                        mode,
                        patch,
                    } => {
                        let entries = st.form_layers.entry(*form_id).or_default();
                        entries.retain(|e| !(&e.owner == owner && &e.name == name));
                        entries.push(FormLayerEntry {
                            owner: owner.clone(),
                            load_ordinal: *load_ordinal,
                            name: name.clone(),
                            priority: *priority,
                            weight: *weight,
                            mode: *mode,
                            patch: patch.clone(),
                        });
                        st.recompute_model_swap(*form_id);
                        st.removed_forms.remove(form_id);
                        st.dirty_forms.insert(*form_id);
                    }
                    Phase2cCommand::ClearFormLayer { owner, name } => {
                        let affected: Vec<u32> = st.form_layers.keys().copied().collect();
                        for form_id in affected {
                            let mut changed = false;
                            if let Some(entries) = st.form_layers.get_mut(&form_id) {
                                let before = entries.len();
                                entries.retain(|e| !(&e.owner == owner && &e.name == name));
                                changed = entries.len() != before;
                                if entries.is_empty() {
                                    st.form_layers.remove(&form_id);
                                }
                            }
                            if changed {
                                st.recompute_model_swap(form_id);
                                if st.form_layers.contains_key(&form_id)
                                    || st.runtime_forms.contains_key(&form_id)
                                {
                                    st.dirty_forms.insert(form_id);
                                } else {
                                    st.removed_forms.insert(form_id);
                                }
                            }
                        }
                    }
                    Phase2cCommand::SetAiOrder {
                        owner,
                        token,
                        actor,
                        order,
                    } => {
                        st.ai_orders.insert(
                            *actor,
                            AiOrderRecord {
                                owner: owner.clone(),
                                token: *token,
                                actor: *actor,
                                order: order.clone(),
                            },
                        );
                        st.pending_ai_set.push((*actor, token.get(), order.clone()));
                    }
                    Phase2cCommand::ClearAiOrders { actor, .. } => {
                        st.ai_orders.remove(actor);
                        st.pending_ai_clear.push(*actor);
                    }
                    Phase2cCommand::SetHeldDown { owner, actor, held } => {
                        st.held_down.retain(|(o, a)| !(o == owner && a == actor));
                        if *held {
                            if st.held_down.iter().filter(|(o, _)| o == owner).count() < fnv_codemod::phase2c::MAX_HELD_DOWN_PER_MOD {
                                st.held_down.push((owner.clone(), *actor));
                            } else {
                                warn!("codemod[{}]: 0x{actor:08X} not held down: the mod holds {} already", owner.mod_id, fnv_codemod::phase2c::MAX_HELD_DOWN_PER_MOD);
                            }
                        }
                        st.held_changed.insert(*actor);
                    }
                    Phase2cCommand::RegisterPremade { owner, premade } => {
                        // The same name again replaces the first; no more than the most.
                        st.premades.retain(|(_, p)| !p.name.eq_ignore_ascii_case(&premade.name));
                        if st.premades.len() < fnv_game::split_premade::MAX_PREMADES {
                            st.premades.push((owner.clone(), premade.clone()));
                        } else {
                            warn!("codemod[{}]: premade {} not taken: {} are registered already", owner.mod_id, premade.name, st.premades.len());
                        }
                        st.premades_dirty = true;
                    }
                    Phase2cCommand::SetSecondAction { owner, load_ordinal, claim } => {
                        st.second_actions.retain(|(o, _, _)| o != owner);
                        if let Some(claim) = claim {
                            st.second_actions.push((owner.clone(), *load_ordinal, claim.clone()));
                        }
                    }
                    Phase2cCommand::SetReviveItem { owner, load_ordinal, item } => {
                        st.revive_items.retain(|(o, _, _)| o != owner);
                        if let Some(item) = item {
                            st.revive_items.push((owner.clone(), *load_ordinal, *item));
                        }
                    }
                    Phase2cCommand::SetContainerRules {
                        owner,
                        container,
                        base,
                        rules,
                    } => {
                        if !st.runtime_forms.get(base).is_some_and(|form| {
                            &form.owner == owner
                                && form.spec.kind() == RuntimeFormKind::WorldContainer
                        }) {
                            continue;
                        }
                        if let Some(rules) = rules {
                            st.container_rules
                                .insert(*container, (*base, Arc::new(container_rules_view(rules))));
                        } else {
                            st.container_rules.remove(container);
                        }
                    }
                    Phase2cCommand::SetCompanion {
                        owner,
                        actor,
                        enabled,
                    } => {
                        let Some(key) = st.actor_key(*actor) else { continue };
                        if *enabled {
                            st.companion_owners
                                .entry(key)
                                .or_default()
                                .insert(owner.clone());
                        } else if let Some(owners) = st.companion_owners.get_mut(&key) {
                            owners.remove(owner);
                            if owners.is_empty() {
                                st.companion_owners.remove(&key);
                            }
                        }
                        st.dirty_companions.insert(key);
                    }
                    Phase2cCommand::SetAggressionLayer {
                        owner,
                        load_ordinal,
                        actor,
                        name,
                        priority,
                        weight,
                        mode,
                        value,
                    } => {
                        let Some(key) = st.actor_key(*actor) else { continue };
                        st.next_av_write += 1;
                        let write_order = st.next_av_write;
                        let entries = st.aggression_layers.entry(key).or_default();
                        entries.retain(|e| !(&e.owner == owner && &e.name == name));
                        entries.push(StatLayerEntry {
                            write_order,
                            owner: owner.clone(),
                            load_ordinal: *load_ordinal,
                            name: name.clone(),
                            priority: *priority,
                            weight: *weight,
                            mode: *mode,
                            value: *value,
                        });
                        st.dirty_aggression.insert(key);
                    }
                    Phase2cCommand::SetConfidenceLayer {
                        owner,
                        load_ordinal,
                        actor,
                        name,
                        priority,
                        weight,
                        mode,
                        value,
                    } => {
                        let Some(key) = st.actor_key(*actor) else { continue };
                        st.next_av_write += 1;
                        let write_order = st.next_av_write;
                        let entries = st.confidence_layers.entry(key).or_default();
                        entries.retain(|e| !(&e.owner == owner && &e.name == name));
                        entries.push(StatLayerEntry {
                            write_order,
                            owner: owner.clone(),
                            load_ordinal: *load_ordinal,
                            name: name.clone(),
                            priority: *priority,
                            weight: *weight,
                            mode: *mode,
                            value: *value,
                        });
                        st.dirty_confidence.insert(key);
                    }
                    Phase2cCommand::RegisterEncounterSpawner { owner, token, spec } => {
                        st.spawners.insert(
                            token.get(),
                            EncounterSpawnerRecord {
                                owner: owner.clone(),
                                token: *token,
                                spec: spec.clone(),
                                spawned_refs: Vec::new(),
                                cooldown: 0.0,
                            },
                        );
                    }
                    Phase2cCommand::RegisterDialogueRoot {
                        owner,
                        token,
                        target,
                        node_id,
                        greeting,
                        choices,
                    } => {
                        st.dialogue_roots.insert(
                            token.get(),
                            DialogueRootEntry {
                                owner: owner.clone(),
                                token: *token,
                                target: *target,
                                node_id: node_id.clone(),
                                greeting: greeting.clone(),
                                choices: choices.clone(),
                            },
                        );
                    }
                    Phase2cCommand::OpenDialogue {
                        owner,
                        npc,
                        node_id,
                    } => {
                        st.pending_open_dialogue =
                            Some((owner.mod_id.to_string(), *npc, node_id.clone()));
                    }
                    Phase2cCommand::RegisterActivatorPrompt {
                        owner,
                        token,
                        target,
                        prompt_text,
                        verb,
                    } => {
                        st.activator_prompts.insert(
                            token.get(),
                            ActivatorPromptEntry {
                                owner: owner.clone(),
                                token: *token,
                                target: *target,
                                prompt_text: prompt_text.clone(),
                                verb: verb.clone(),
                            },
                        );
                    }
                    Phase2cCommand::SayLine {
                        owner,
                        actor,
                        text,
                        audio_asset,
                        duration_secs,
                    } => {
                        push_pending_voice_bounded(
                            &mut st.pending_voice,
                            CodemodVoiceRequest {
                                owner_mod_id: owner.mod_id.to_string(),
                                actor: *actor,
                                text: text.clone(),
                                audio_asset: audio_asset.clone(),
                                duration_secs: *duration_secs,
                            },
                        );
                    }
                },
            }
        }
    }
}

/// Format a native New Vegas skill / SPECIAL / Caps check badge (`[Speech 50/50]`,
/// `[Science 65]`, `[Caps 200]`) and evaluate whether the player currently passes it.
pub fn evaluate_dialogue_choice(
    choice: &DialogueChoice,
    game: &mut fnv_game::game::Game<'_>,
) -> EvaluatedDialogueChoice {
    let Some(check) = choice.check else {
        return EvaluatedDialogueChoice {
            id: choice.id.clone(),
            label: choice.text.clone(),
            check_passed: true,
            has_check: false,
            goodbye: choice.goodbye,
        };
    };
    let (badge, passed) = match check {
        DialogueCheck::Skill { av, threshold } => {
            let have = fnv_game::functions::actor_value(game, FormId::PLAYER_REF, av)
                .unwrap_or(0.0)
                .floor()
                .max(0.0) as u32;
            let name = av_display_name(av);
            let ok = have >= threshold;
            let tag = if ok {
                format!("[{name} {threshold}]")
            } else {
                format!("[{name} {have}/{threshold}]")
            };
            (tag, ok)
        }
        DialogueCheck::Special { av, threshold } => {
            let have = fnv_game::functions::actor_value(game, FormId::PLAYER_REF, av)
                .unwrap_or(0.0)
                .floor()
                .max(0.0) as u32;
            let name = av_display_name(av);
            let ok = have >= threshold;
            let tag = if ok {
                format!("[{name} {threshold}]")
            } else {
                format!("[{name} {have}/{threshold}]")
            };
            (tag, ok)
        }
        DialogueCheck::Caps(amount) => {
            let caps_form = FormId(0x0000_000F);
            let have = game
                .world
                .peek(FormId::PLAYER_REF)
                .and_then(|s| s.inventory.as_ref())
                .map_or(0u32, |inv| {
                    inv.iter()
                        .filter(|(id, _)| *id == caps_form)
                        .map(|(_, n)| n.max(0) as u32)
                        .sum()
                });
            let ok = have >= amount;
            let tag = if ok {
                format!("[Caps {amount}]")
            } else {
                format!("[Caps {have}/{amount}]")
            };
            (tag, ok)
        }
    };
    EvaluatedDialogueChoice {
        id: choice.id.clone(),
        label: format!("{badge}  {}", choice.text),
        check_passed: passed,
        has_check: true,
        goodbye: choice.goodbye,
    }
}

fn av_display_name(av: u16) -> &'static str {
    match av {
        5 => "Strength",
        6 => "Perception",
        7 => "Endurance",
        8 => "Charisma",
        9 => "Intelligence",
        10 => "Agility",
        11 => "Luck",
        32 => "Barter",
        34 => "Energy Weapons",
        35 => "Explosives",
        36 => "Lockpick",
        37 => "Medicine",
        38 => "Melee Weapons",
        39 => "Repair",
        40 => "Science",
        41 => "Guns",
        42 => "Sneak",
        43 => "Speech",
        44 => "Survival",
        45 => "Unarmed",
        _ => "Skill",
    }
}

fn merge_actor_layers(layers: &mut BTreeMap<u32, Vec<StatLayerEntry>>, alias: u32, live: u32) {
    let Some(staged) = layers.remove(&alias) else { return };
    let active = layers.entry(live).or_default();
    for layer in staged {
        if let Some(prior) = active.iter_mut().find(|e| e.owner == layer.owner && e.name == layer.name) {
            if prior.write_order < layer.write_order {
                *prior = layer;
            }
        } else {
            active.push(layer);
        }
    }
}

fn to_av_layers(entries: Vec<StatLayerEntry>) -> Vec<fnv_game::code_mod::AvLayer> {
    entries
        .into_iter()
        .map(|e| fnv_game::code_mod::AvLayer {
            priority: e.priority,
            load_ordinal: e.load_ordinal,
            mod_id: e.owner.mod_id.to_string(),
            name: e.name.as_str().to_owned(),
            weight: e.weight,
            mode: match e.mode {
                BlendMode::Add => fnv_game::code_mod::AvLayerMode::Add,
                BlendMode::Multiply => fnv_game::code_mod::AvLayerMode::Multiply,
                BlendMode::Override => fnv_game::code_mod::AvLayerMode::Override,
            },
            value: f32::from(e.value),
        })
        .collect()
}

fn fold_f32(base: f32, value: f32, weight: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Add => base + weight * value,
        BlendMode::Multiply => base * (1.0 + weight * (value - 1.0)),
        BlendMode::Override => base + weight * (value - base),
    }
}

#[cfg(test)]
fn fold_stat_layers(base: f32, entries: &[StatLayerEntry], max_val: f32) -> f32 {
    fnv_game::code_mod::fold_av_layers(
        f64::from(base),
        &to_av_layers(entries.to_vec()),
        max_val,
    ) as f32
}

/// Compute a 30 Hz normalized amplitude envelope from decoded mono/stereo f32 PCM samples.
pub fn compute_pcm_envelope(samples: &[f32], sample_rate: u32, channels: u16) -> Vec<f32> {
    if samples.is_empty() || sample_rate == 0 || channels == 0 {
        return Vec::new();
    }
    let ch = usize::from(channels);
    let frames_per_bin = ((sample_rate as usize) / 30).max(1);
    let total_frames = samples.len() / ch;
    let mut out = Vec::with_capacity((total_frames / frames_per_bin).max(1));
    let mut i = 0;
    while i < total_frames {
        let end = (i + frames_per_bin).min(total_frames);
        let mut sum_sq = 0.0f32;
        let mut count = 0usize;
        for f in i..end {
            let s = samples[f * ch];
            sum_sq += s * s;
            count += 1;
        }
        let rms = if count > 0 {
            (sum_sq / count as f32).sqrt()
        } else {
            0.0
        };
        out.push((rms * 3.5).clamp(0.0, 1.0));
        i = end;
    }
    out
}

/// Apply pending Phase 2C form overlays, world ref spawns/despawns, leveled-list
/// injections, companion registrations, and `say-line` voice playback into live engine state.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sync_phase2c_world(
    mut commands: Commands,
    time: Res<Time>,
    location: Option<Res<nvf_play::Location>>,
    bridge: Res<Phase2cBridge>,
    mut sim: ResMut<nvf_play::sim::SimState>,
    mut script: ResMut<nvf_play::script::ScriptState>,
    mut combat: Option<ResMut<nvf_play::combat::Combat>>,
    mut pcm_assets: Option<ResMut<Assets<nvf_play::sfx::PcmSound>>>,
    out: Option<Res<nvf_play::audio_out::AudioOut>>,
    bridge2a: Option<Res<crate::codemod_p2a::Phase2aBridge>>,
    mut changed: Option<ResMut<Messages<nvf_play::RefChanged>>>,
) {
    {
        let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
        let world_instance = sim.world.instance_id();
        match st.world_instance {
            Some(previous) if previous != world_instance => {
                Phase2cBridge::reset_world_state(&mut st, world_instance, sim.world.legacy_spawn_ids());
            }
            None => {
                st.world_instance = Some(world_instance);
                st.legacy_refs = sim.world.legacy_spawn_ids().collect();
            }
            _ => {}
        }
        st.prune_deleted_containers(&sim.world);
        // The first rule may be committed after this sync, just before travel.
        if let Some(place) = location.as_deref() {
            let previous = st.rules_world.replace(place.world);
            if previous.is_some_and(|old| old != place.world) {
                st.container_rules.clear();
            }
        }
        if let Some(rt) = script.rt.as_mut() {
            // Who mods hold down (#7405): those let go first, then those held, each time,
            // as a respawn or a load can drop an actor's state and the hold with it.
            for actor in std::mem::take(&mut st.held_changed) {
                rt.game.set_codemod_hold(FormId(actor), false);
            }
            for (_, actor) in &st.held_down {
                rt.game.set_codemod_hold(FormId(*actor), true);
            }
            // Split screen's premade characters reach the game when they change, and a
            // game made anew takes the ones registered (#9735).
            if std::mem::take(&mut st.premades_dirty) || rt.game.split_premades.len() != st.premades.len() {
                rt.game.split_premades = st.premades.iter().map(|(_, p)| p.clone()).collect();
            }
        }
    }
    let dt = time.delta_secs().clamp(0.0, 0.25);
    bridge.tick_voices(dt);

    // 1. Apply dirty / removed forms and leveled injections into FormStore, GameData, CombatForms.
    let (dirty_forms, removed_forms, leveled_add, leveled_remove, spawns, despawns, voices) = {
        let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
        let dirty: Vec<(u32, Option<RuntimeFormSpec>, Vec<FormLayerEntry>)> = std::mem::take(&mut st.dirty_forms)
            .into_iter()
            .map(|id| {
                let spec = st.runtime_forms.get(&id).map(|r| r.spec.clone());
                let mut layers = st.form_layers.get(&id).cloned().unwrap_or_default();
                layers.sort_by(|a, b| {
                    (a.priority, a.load_ordinal, &*a.owner.mod_id, a.name.as_str()).cmp(&(
                        b.priority,
                        b.load_ordinal,
                        &*b.owner.mod_id,
                        b.name.as_str(),
                    ))
                });
                (id, spec, layers)
            })
            .collect();
        let removed: Vec<u32> = std::mem::take(&mut st.removed_forms).into_iter().collect();
        let lv_add = std::mem::take(&mut st.dirty_leveled_add);
        let lv_rem = std::mem::take(&mut st.dirty_leveled_remove);
        let (spawns, despawns) = if script.rt.is_some() {
            let spawns: Vec<_> = st.spawned_refs.values()
                .filter(|rec| rec.world_ref_id.is_none())
                .map(|rec| (rec.ref_id, rec.spec))
                .collect();
            (spawns, std::mem::take(&mut st.pending_despawn_refs))
        } else {
            (Vec::new(), Vec::new())
        };
        let voices = std::mem::take(&mut st.pending_voice);
        (dirty, removed, lv_add, lv_rem, spawns, despawns, voices)
    };

    for id in removed_forms {
        let fid = FormId(id);
        sim.forms.remove_runtime_base(fid);
        if let Some(ref rt) = script.rt {
            rt.game.data.remove_runtime_form_meta(fid);
        }
        if let Some(ref mut c) = combat {
            c.forms.remove_runtime_form(fid);
        }
    }

    let mut first_defined = Vec::new();
    for (id, mut spec_opt, layers) in dirty_forms {
        let fid = FormId(id);
        // Filter the local copy once so inventory, traits and fallback appearance
        // all use the same NPC. Keep the original request for the next sync.
        if let Some(RuntimeFormSpec::Npc(npc)) = &mut spec_opt {
            if npc.face_from.is_some() {
                npc.clone_from = npc.clone_from.filter(|&src| {
                    let id = FormId(src);
                    sim.forms.bases.get(&id).is_some_and(|base| {
                        base.sig == *b"NPC_" && matches!(&base.data, BaseData::Actor(_))
                    }) && script.rt.as_ref().and_then(|rt| rt.game.data.actors.get(&id))
                        .is_some_and(|actor| actor.sig == *b"NPC_")
                });
            }
        }
        // Build or clone BaseForm for `FormStore`.
        let mut base = if let Some(ref spec) = spec_opt {
            build_base_form(sim.forms, fid, spec)
        } else if let Some(existing) = sim.forms.bases.get(&fid) {
            existing.clone()
        } else {
            continue;
        };
        // Fold layered patches onto BaseForm (name, value, weight).
        for layer in &layers {
            if let Some(ref name) = layer.patch.name {
                base.name = Some(name.clone());
            }
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = layer.patch.value {
                    let cur = item.value.unwrap_or(0) as f32;
                    item.value = Some(fold_f32(cur, v as f32, layer.weight, layer.mode).max(0.0) as i32);
                }
                if let Some(w) = layer.patch.weight {
                    let cur = item.weight.unwrap_or(0.0);
                    item.weight = Some(fold_f32(cur, w, layer.weight, layer.mode).max(0.0));
                }
            }
        }
        let sig = base.sig;
        let edid = base.edid.clone();
        let full_name = base.name.clone();
        sim.forms.upsert_runtime_base(base);
        // Rules may predate this overlay (restore or a new clone under the same key).
        if sig != *b"CONT"
            && spec_opt.as_ref().is_some_and(|s| s.kind() == RuntimeFormKind::WorldContainer)
        {
            let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.container_rules.retain(|_, (base, _)| *base != id);
        }

        // Mirror metadata (and ActorDef for NPCs) into `GameData`.
        if let Some(ref rt) = script.rt {
            let mut face_donor = None;
            let actor_def = spec_opt.as_ref().and_then(|s| match s {
                RuntimeFormSpec::Npc(npc) => {
                    let template = npc.clone_from.and_then(|src| rt.game.data.actors.get(&FormId(src)));
                    let mut def = template.cloned().unwrap_or_default();
                    def.sig = *b"NPC_";
                    def.female = npc.female;
                    if let Some(race) = npc.race {
                        def.race = Some(FormId(race));
                    }
                    // Only a loaded NPC base can supply the resident's complete rig.
                    let donor = npc.face_from.and_then(|id| {
                        let actor = rt.game.data.actors.get(&FormId(id))?;
                        (actor.sig == *b"NPC_").then_some((id, actor))
                    });
                    if let Some((id, actor)) = donor {
                        face_donor = Some(id);
                        def.race = actor.race;
                        def.female = actor.female;
                    } else if template.is_some() {
                        face_donor = npc.clone_from;
                    }
                    if npc.face_from.is_some() {
                        def.template_factions = false;
                    }
                    def.factions = npc
                        .factions
                        .iter()
                        .map(|f| (FormId(f.faction), f.rank))
                        .collect();
                    Some(def)
                }
                _ => None,
            });
            // A registered perk is a PERK to the game: the level-up list, the Pip-Boy and
            // the perk functions read it from the game's data (#6540).
            if let Some(RuntimeFormSpec::Perk(perk)) = &spec_opt {
                rt.game
                    .data
                    .upsert_runtime_perk(fid, runtime_perk_def(rt.game.data, perk, full_name.as_deref()));
                rt.game
                    .data
                    .set_runtime_perk_coop_only(fid, perk.extras.as_ref().is_some_and(|e| e.coop_only));
            }
            rt.game
                .data
                .upsert_runtime_form_meta(fid, sig, edid, full_name, actor_def);
            if let Some(RuntimeFormSpec::Npc(npc)) = &spec_opt {
                if npc.face_from.is_some() {
                    rt.game.data.set_runtime_face_donor(fid, face_donor);
                } else if let Some(src) = npc.clone_from {
                    rt.game.data.set_runtime_template_base(fid, src);
                }
                if bridge.state.lock().unwrap_or_else(PoisonError::into_inner).defined_npcs.insert(id) {
                    first_defined.push(fid);
                }
            }
        }

        // Mirror WEAP / AMMO / ARMO stats + layered patches into `CombatForms` (in-place, zero leaks,
        // always folding from unpatched `original_*` baselines so Add/Multiply layers never compound).
        if let Some(ref mut c) = combat {
            apply_combat_form_overlay(&mut c.forms, fid, sig, spec_opt.as_ref(), &layers);
        }
    }

    // 2. Apply leveled-list injections & removals.
    for (tok, is_actor) in leveled_remove {
        if is_actor {
            if let Some(ref rt) = script.rt {
                rt.game.data.remove_runtime_leveled_actor(tok);
            }
        } else {
            sim.forms.remove_runtime_leveled_item(tok);
        }
    }
    for rec in leveled_add {
        if rec.is_actor {
            if let Some(ref rt) = script.rt {
                rt.game.data.add_runtime_leveled_actor(
                    FormId(rec.list_id),
                    rec.token.get(),
                    FormId(rec.target_id),
                    rec.level,
                    rec.count,
                );
            }
        } else {
            sim.forms.add_runtime_leveled_item(
                FormId(rec.list_id),
                rec.token.get(),
                LeveledEntry {
                    item: FormId(rec.target_id),
                    level: rec.level,
                    count: rec.count,
                    condition: None,
                },
            );
        }
    }

    // 3. Apply world spawns (with scale & bidirectional ref maps), despawns, companions,
    //    nonpersistent aggression/confidence layered overrides, and encounter spawner ticking.
    if let Some(rt) = script.rt.as_mut() {
        nvf_play::script::with_world(rt, &mut sim, |rt| {
            for base in first_defined {
                rt.game.restore_codemod_faces(base);
            }
            let player_cell = rt.game.world.peek(FormId::PLAYER_REF).and_then(|s| s.cell);
            for (ref_id, spec) in spawns {
                let cell = spec.cell.map(FormId).or(player_cell);
                if let Ok(actual) = rt.game.create_at(FormId(spec.base), cell, spec.position, spec.rotation) {
                    rt.game.world.mark_transient_reference(actual).expect("newly created Phase 2C reference");
                    if (spec.scale - 1.0).abs() > 1e-4 {
                        if let Ok(r) = rt.game.world.get(actual) {
                            r.scale = Some(spec.scale);
                        }
                    }
                    let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                    let Some(rec) = st.spawned_refs.get_mut(&ref_id) else {
                        let _ = rt.game.world.set_enabled(actual, false);
                        continue;
                    };
                    rec.world_ref_id = Some(actual.0);
                    let equipment = std::mem::take(&mut rec.pending_equipment);
                    st.bridge_to_world.insert(ref_id, actual.0);
                    st.world_to_bridge.insert(actual.0, ref_id);
                    if let Some(vis) = st.runtime_visuals.remove(&ref_id) {
                        st.runtime_visuals.insert(actual.0, vis);
                        st.visual_epoch = st.visual_epoch.wrapping_add(1);
                    }
                    if let Some(owners) = st.companion_owners.remove(&ref_id) {
                        st.companion_owners.entry(actual.0).or_default().extend(owners);
                    }
                    if st.dirty_companions.remove(&ref_id) {
                        st.dirty_companions.insert(actual.0);
                    }
                    merge_actor_layers(&mut st.aggression_layers, ref_id, actual.0);
                    if st.dirty_aggression.remove(&ref_id) {
                        st.dirty_aggression.insert(actual.0);
                    }
                    merge_actor_layers(&mut st.confidence_layers, ref_id, actual.0);
                    if st.dirty_confidence.remove(&ref_id) {
                        st.dirty_confidence.insert(actual.0);
                    }
                    // Equipment verbs can dispatch events back into the bridge.
                    drop(st);
                    for change in equipment {
                        if let Err(error) = change.apply_to_spawn(&mut rt.game, actual.0) {
                            warn!("code mod equipment for {actual}: {error}");
                        }
                    }
                } else {
                    let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                    st.retire_spawned_ref(ref_id);
                }
            }
            for &ref_id in &despawns {
                let actor = FormId(ref_id);
                let _ = rt.game.world.set_enabled(actor, false);
                rt.game.set_mod_companion(actor, false);
                rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::AGGRESSION, Vec::new());
                rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::CONFIDENCE, Vec::new());
            }

            let (companions, dirty_agg, dirty_conf) = {
                let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                // Death ends companion ownership even if resurrection happened before sync.
                // AV layers belong to the reference and survive death until target or owner retirement.
                for actor in rt.game.take_codemod_companion_deaths() {
                    st.companion_owners.remove(&actor.0);
                    st.dirty_companions.remove(&actor.0);
                }
                let targets: BTreeSet<_> = st.dirty_companions.iter()
                    .chain(&st.dirty_aggression).chain(&st.dirty_confidence).copied().collect();
                for id in targets {
                    let actor = FormId(id);
                    let base = rt.game.world.get(actor).ok()
                        .filter(|state| state.enabled()).map(|state| state.base);
                    if actor != FormId::PLAYER_REF
                        && !base.is_some_and(|base| fnv_game::ai::is_actor_base(rt.game.world.forms, base))
                    {
                        st.clear_actor_target(id);
                        rt.game.set_mod_companion(actor, false);
                        rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::AGGRESSION, Vec::new());
                        rt.game.set_codemod_av_layers(actor, fnv_game::actor_values::CONFIDENCE, Vec::new());
                    } else if rt.game.is_dead(actor) {
                        st.companion_owners.remove(&id);
                    }
                }
                let comp: Vec<(u32, bool)> = std::mem::take(&mut st.dirty_companions)
                    .into_iter()
                    .map(|actor| {
                        let key = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                        let enabled = st
                            .companion_owners
                            .get(&key)
                            .is_some_and(|owners| !owners.is_empty());
                        (key, enabled)
                    })
                    .collect();
                let agg: Vec<(u32, Vec<fnv_game::code_mod::AvLayer>)> =
                    std::mem::take(&mut st.dirty_aggression)
                        .into_iter()
                        .map(|actor| {
                            let key = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            let layers = st
                                .aggression_layers
                                .get(&key)
                                .cloned()
                                .map(to_av_layers)
                                .unwrap_or_default();
                            (key, layers)
                        })
                        .collect();
                let conf: Vec<(u32, Vec<fnv_game::code_mod::AvLayer>)> =
                    std::mem::take(&mut st.dirty_confidence)
                        .into_iter()
                        .map(|actor| {
                            let key = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
                            let layers = st
                                .confidence_layers
                                .get(&key)
                                .cloned()
                                .map(to_av_layers)
                                .unwrap_or_default();
                            (key, layers)
                        })
                        .collect();
                (comp, agg, conf)
            };
            for (actor, enabled) in companions {
                rt.game.set_mod_companion(FormId(actor), enabled);
            }
            for (actor, layers) in dirty_agg {
                rt.game.set_codemod_av_layers(
                    FormId(actor),
                    fnv_game::actor_values::AGGRESSION,
                    layers,
                );
            }
            for (actor, layers) in dirty_conf {
                rt.game.set_codemod_av_layers(
                    FormId(actor),
                    fnv_game::actor_values::CONFIDENCE,
                    layers,
                );
            }

            // Tick active encounter spawners: prune dead/disabled refs & spawn up to `max_alive`.
            let spawner_work: Vec<(u64, u32, [f32; 3], f32)> = {
                let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                let mut to_spawn = Vec::new();
                let mut retired = Vec::new();
                for (&tok, sp) in st.spawners.iter_mut() {
                    sp.spawned_refs.retain(|&r| {
                        let fid = FormId(r);
                        let alive = rt.game.world.peek(fid).is_some_and(|s| s.enabled()) && !rt.game.is_dead(fid);
                        if !alive {
                            retired.push(r);
                        }
                        alive
                    });
                    let alive = sp.spawned_refs.len();
                    sp.cooldown = (sp.cooldown - dt).max(0.0);
                    if sp.cooldown <= 0.0
                        && alive < usize::from(sp.spec.max_alive)
                        && !sp.spec.actor_bases.is_empty()
                    {
                        let idx = alive % sp.spec.actor_bases.len();
                        let base = sp.spec.actor_bases[idx];
                        let angle = (alive as f32) * 2.094_395_2;
                        let r_off = (sp.spec.radius * 0.25).min(128.0);
                        let pos = [
                            sp.spec.center[0] + angle.cos() * r_off,
                            sp.spec.center[1] + angle.sin() * r_off,
                            sp.spec.center[2],
                        ];
                        sp.cooldown = sp.spec.respawn_secs.max(0.25);
                        to_spawn.push((tok, base, pos, sp.spec.respawn_secs));
                    }
                }
                for id in retired {
                    st.retire_world_target(id);
                }
                to_spawn
            };
            for (tok, base, pos, _) in spawner_work {
                if let Ok(actual) = rt.game.create_at(FormId(base), player_cell, pos, [0.0; 3]) {
                    rt.game.world.mark_transient_reference(actual).expect("newly created encounter reference");
                    let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(sp) = st.spawners.get_mut(&tok) {
                        sp.spawned_refs.push(actual.0);
                    } else {
                        let _ = rt.game.world.set_enabled(actual, false);
                    }
                }
            }
        });
    }
    // A released reference is gone from physics too, not only from the drawing, which polls
    // what is present: its collision follows a `RefChanged` (`phys::sync_ref`, #8647).
    if let Some(changed) = changed.as_mut() {
        for &ref_id in &despawns {
            changed.write(nvf_play::RefChanged::new(ref_id));
        }
    }

    // 4. Play any queued `say-line` voice clips + compute PCM amplitude envelope for `lips.rs`.
    // Share live decodes within this drain without pinning replaced voices or stale files.
    let mut lips = BTreeMap::new();
    for req in voices {
        let mut lip = None;
        let mut envelope = Vec::new();
        if let (Some(ref asset_path), Some(ref b2a)) = (&req.audio_asset, &bridge2a) {
            if let Ok(bytes) = b2a.read_mod_asset(
                &req.owner_mod_id,
                asset_path,
                &[".wav", ".ogg"],
                crate::codemod_p2a::MAX_MOD_ASSET_BYTES,
            ) {
                let decoded = if asset_path.to_ascii_lowercase().ends_with(".wav") {
                    nvf_play::sfx::PcmSound::from_wav(&bytes)
                } else {
                    nvf_play::sfx::PcmSound::from_encoded(bytes)
                };
                if let Ok(pcm) = decoded {
                    let key = (req.owner_mod_id.clone(), fnv_voice::lip::lip_path(asset_path));
                    let track = lips.get(&key).and_then(Weak::upgrade).or_else(|| {
                        let track = Arc::new(load_voice_lip(b2a, &key.0, &key.1)?);
                        lips.insert(key, Arc::downgrade(&track));
                        Some(track)
                    });
                    lip = track.map(|track| VoiceLip {
                        track,
                        seconds: pcm.seconds(),
                        playback: out.as_ref().map(|o| -o.added_delay().as_secs_f64()),
                    });
                    envelope = pcm.pcm_envelope_30hz();
                    if let Some(ref mut assets) = pcm_assets {
                        let handle = assets.add(pcm);
                        commands.spawn((
                            bevy::audio::AudioPlayer(handle),
                            bevy::audio::PlaybackSettings {
                                mode: bevy::audio::PlaybackMode::Despawn,
                                ..default()
                            },
                            nvf_play::audio_out::SoundCategory::Voice,
                        ));
                    }
                }
            }
        }
        bridge.push_active_voice_with_lip(
            req.owner_mod_id,
            req.actor,
            req.text,
            req.duration_secs,
            envelope,
            lip,
        );
    }
}

fn apply_combat_form_overlay(
    forms: &mut fnv_combat::CombatForms,
    fid: FormId,
    sig: [u8; 4],
    spec_opt: Option<&RuntimeFormSpec>,
    layers: &[FormLayerEntry],
) {
    if sig == *b"WEAP" {
        let mut ws = spec_opt
            .and_then(|s| match s {
                RuntimeFormSpec::Weapon(w) => {
                    w.clone_from.and_then(|src| forms.original_weapon(FormId(src)).cloned())
                }
                _ => None,
            })
            .or_else(|| forms.original_weapon(fid).cloned())
            .unwrap_or_default();
        if let Some(RuntimeFormSpec::Weapon(w)) = spec_opt {
            if let Some(d) = w.damage {
                ws.base_damage = d.round().max(0.0) as i32;
            }
            if let Some(fr) = w.fire_rate {
                ws.fire_rate = fr;
            }
            if let Some(sp) = w.spread {
                ws.min_spread = sp;
            }
            if let Some(clip) = w.clip_size {
                ws.clip_size = u32::from(clip);
            }
            if let Some(ammo) = w.ammo {
                ws.ammo = Some(FormId(ammo));
            }
        }
        for layer in layers {
            if let Some(d) = layer.patch.damage {
                ws.base_damage = fold_f32(ws.base_damage as f32, d, layer.weight, layer.mode)
                    .round()
                    .max(0.0) as i32;
            }
            if let Some(fr) = layer.patch.fire_rate {
                ws.fire_rate = fold_f32(ws.fire_rate, fr, layer.weight, layer.mode).max(0.05);
            }
            if let Some(sp) = layer.patch.spread {
                ws.min_spread = fold_f32(ws.min_spread, sp, layer.weight, layer.mode).max(0.0);
            }
        }
        forms.upsert_runtime_weapon(fid, ws);
    } else if sig == *b"ARMO" {
        let mut ar = spec_opt
            .and_then(|s| match s {
                RuntimeFormSpec::Armor(a) => {
                    a.clone_from.and_then(|src| forms.original_armor(FormId(src)).cloned())
                }
                _ => None,
            })
            .or_else(|| forms.original_armor(fid).cloned())
            .unwrap_or_default();
        if let Some(RuntimeFormSpec::Armor(a)) = spec_opt {
            if let Some(dt) = a.dt {
                ar.dt = dt;
            }
            if let Some(dr) = a.dr {
                ar.dr_raw = (dr * 100.0).round() as i32;
            }
        }
        for layer in layers {
            if let Some(dt) = layer.patch.dt {
                ar.dt = fold_f32(ar.dt, dt, layer.weight, layer.mode).max(0.0);
            }
            if let Some(dr) = layer.patch.dr {
                let cur_dr = ar.dr_raw as f32 / 100.0;
                ar.dr_raw = (fold_f32(cur_dr, dr, layer.weight, layer.mode).clamp(0.0, 100.0) * 100.0).round() as i32;
            }
        }
        forms.upsert_runtime_armor(fid, ar);
    } else if sig == *b"AMMO" {
        let mut am = spec_opt
            .and_then(|s| match s {
                RuntimeFormSpec::Ammo(a) => {
                    a.clone_from.and_then(|src| forms.original_ammo(FormId(src)).cloned())
                }
                _ => None,
            })
            .or_else(|| forms.original_ammo(fid).cloned())
            .unwrap_or_default();
        if let Some(RuntimeFormSpec::Ammo(a)) = spec_opt {
            am.name = Some(a.name.clone());
            if let Some(ref sn) = a.short_name {
                am.short_name = Some(sn.clone());
            }
            if let Some(v) = a.value {
                am.value = v as i32;
            }
            if let Some(w) = a.weight {
                am.weight = w;
            }
        }
        for layer in layers {
            if let Some(ref name) = layer.patch.name {
                am.name = Some(name.clone());
            }
            if let Some(v) = layer.patch.value {
                am.value = fold_f32(am.value as f32, v as f32, layer.weight, layer.mode)
                    .round()
                    .max(0.0) as i32;
            }
            if let Some(w) = layer.patch.weight {
                am.weight = fold_f32(am.weight, w, layer.weight, layer.mode).max(0.0);
            }
        }
        forms.upsert_runtime_ammo(fid, am);
    }
}

/// A perk a code mod registered (`define-perk`), as the game's data holds a PERK. With
/// `clone-from` naming a perk, that perk's picture, requirements and effects are the
/// start; else it has no picture, no requirement and no effect of its own. `name` is the
/// name after the form's layers.
///
/// As for a plugin's perks, the level-up list offers it when it is playable and its
/// least level is 1 or more (`fnv_game::levelup::PerkSheet::of_player`).
fn runtime_perk_def(
    data: &fnv_game::GameData,
    spec: &fnv_codemod::phase2c::PerkDef,
    name: Option<&str>,
) -> fnv_game::data::PerkDef {
    let mut def = match spec.clone_from.and_then(|src| data.perk(FormId(src))) {
        Some(src) => src.clone(),
        None => fnv_game::data::PerkDef { conditions: Some(Vec::new()), ..Default::default() },
    };
    def.name = name.unwrap_or(&spec.name).to_string();
    def.description = spec.description.clone();
    def.min_level = spec.min_level;
    def.ranks = spec.ranks.max(1);
    def.playable = spec.playable;
    // 0.4's `define-perk-v04`: a picture and requirements of the perk's own.
    if let Some(extras) = &spec.extras {
        if let Some(icon) = &extras.icon {
            def.icon = Some(icon.clone());
        }
        def.conditions = Some(
            extras
                .requirements
                .iter()
                .map(|&(code, least)| fnv_game::cond::Condition::permanent_value_at_least(code, f64::from(least)))
                .collect(),
        );
    }
    def
}

fn build_base_form(forms: &fnv_sim::FormStore, id: FormId, spec: &RuntimeFormSpec) -> BaseForm {
    if let Some(clone_from) = spec.clone_from() {
        if let Some(src) = forms.bases.get(&FormId(clone_from)) {
            let mut b = src.clone();
            b.id = id;
            b.edid = Some(spec.key().to_string());
            b.name = Some(spec.name().to_string());
            apply_spec_to_base_form(&mut b, spec);
            return b;
        }
    }
    let data = match spec {
        RuntimeFormSpec::Weapon(w) => {
            BaseData::Item(Item::minimal(ItemKind::Weapon, w.value.map(|v| v as i32), Some(w.weight.unwrap_or(2.0))))
        }
        RuntimeFormSpec::Ammo(a) => {
            BaseData::Item(Item::minimal(ItemKind::Ammo, a.value.map(|v| v as i32), Some(a.weight.unwrap_or(0.0))))
        }
        RuntimeFormSpec::Armor(a) => {
            BaseData::Item(Item::minimal(ItemKind::Armor, a.value.map(|v| v as i32), Some(a.weight.unwrap_or(5.0))))
        }
        RuntimeFormSpec::Consumable(c) => {
            BaseData::Item(Item::minimal(ItemKind::Aid, c.value.map(|v| v as i32), Some(c.weight.unwrap_or(0.5))))
        }
        RuntimeFormSpec::Misc(m) => {
            BaseData::Item(Item::minimal(ItemKind::Misc, m.value.map(|v| v as i32), Some(m.weight.unwrap_or(1.0))))
        }
        RuntimeFormSpec::Npc(n) => BaseData::Actor(fnv_sim::forms::ActorBase {
            entries: npc_entries(n).collect(),
            attributes: None,
        }),
        RuntimeFormSpec::WorldObject(wo) => match wo.kind {
            fnv_codemod::phase2c::WorldObjectKind::Activator
            | fnv_codemod::phase2c::WorldObjectKind::Static
            | fnv_codemod::phase2c::WorldObjectKind::Light => BaseData::Activator,
            fnv_codemod::phase2c::WorldObjectKind::Container => {
                BaseData::Container(fnv_sim::forms::Container {
                    respawns: false,
                    entries: Vec::new(),
                })
            }
        },
        RuntimeFormSpec::Perk(_) | RuntimeFormSpec::Faction(_) => BaseData::Activator,
    };
    BaseForm {
        id,
        sig: spec.kind().sig(),
        edid: Some(spec.key().to_string()),
        name: Some(spec.name().to_string()),
        script: None,
        prompt: None,
        voice_filter: false,
        data,
    }
}

fn apply_spec_to_base_form(base: &mut BaseForm, spec: &RuntimeFormSpec) {
    match spec {
        RuntimeFormSpec::Weapon(w) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = w.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = w.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Ammo(a) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = a.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = a.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Armor(a) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = a.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = a.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Consumable(c) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = c.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = c.weight {
                    item.weight = Some(wt);
                }
            }
        }
        RuntimeFormSpec::Misc(m) => {
            if let BaseData::Item(ref mut item) = base.data {
                if let Some(v) = m.value {
                    item.value = Some(v as i32);
                }
                if let Some(wt) = m.weight {
                    item.weight = Some(wt);
                }
            }
        }
        // On top of what the cloned actor carries (#11013).
        RuntimeFormSpec::Npc(n) => {
            if let BaseData::Actor(ref mut actor) = base.data {
                actor.entries.extend(npc_entries(n));
            }
        }
        _ => {}
    }
}

/// The items a mod gives its NPC, as an actor base carries them: marked as added, so they
/// stay when the cloned actor's own come from a template.
fn npc_entries(npc: &fnv_codemod::phase2c::NpcDef) -> impl Iterator<Item = Entry> + '_ {
    npc.inventory.iter().map(|i| Entry::added(FormId(i.item), i.count as i32))
}

/// Process pending `open-dialogue` calls, keyboard/click choice selection, and
/// `on-dialogue-choice` responses for Code Mods 0.2 programmatic dialogue.
#[allow(clippy::too_many_arguments)]
fn codemod_dialogue_input(
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    bridge: Res<Phase2cBridge>,
    mut sim: ResMut<nvf_play::sim::SimState>,
    mut script: ResMut<nvf_play::script::ScriptState>,
    mut menu: ResMut<nvf_play::dialogue_menu::DialogueMenu>,
    clicks: Query<(&nvf_play::ui_pointer::PointerState, &nvf_play::dialogue::ChoiceButton), Changed<nvf_play::ui_pointer::PointerState>>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    // 1. Open any pending `open-dialogue(npc, node_id)` request (strictly scoped to caller mod).
    if let Some((owner_mod_id, npc, node_id)) = bridge.take_pending_open_dialogue() {
        let world_npc = bridge.resolve_world_ref(npc);
        let base_id = sim.base_of(world_npc).or_else(|| sim.base_of(npc)).map(|f| f.0);
        if let Some(root) = bridge
            .find_dialogue_root_for_mod(&owner_mod_id, npc, base_id, Some(&node_id))
            .or_else(|| bridge.find_dialogue_root_for_mod(&owner_mod_id, npc, base_id, None))
        {
            if let Some(rt) = script.rt.as_mut() {
                let speaker_name = base_id
                    .and_then(|b| sim.name(FormId(b)).map(|s| s.to_string()))
                    .unwrap_or_else(|| format!("0x{npc:08X}"));
                let evaluated = nvf_play::script::with_world(rt, &mut sim, |rt| {
                    root.choices
                        .iter()
                        .map(|c| evaluate_dialogue_choice(c, &mut rt.game))
                        .collect::<Vec<_>>()
                });
                bridge.set_active_dialogue(Some(ActiveCodemodDialogue {
                    owner_mod_id,
                    root_token: Some(root.token.get()),
                    npc,
                    speaker_name,
                    node_id: root.node_id,
                    line_text: Some(root.greeting),
                    line_remaining: 0.0,
                    choices: evaluated,
                    selected: 0,
                    close_after_line: false,
                }));
            }
        }
    }

    let Some(mut active) = bridge.active_dialogue() else {
        return;
    };

    // 2. Advance spoken line timer if a voiced response line is playing.
    if active.line_remaining > 0.0 {
        active.line_remaining = (active.line_remaining - dt).max(0.0);
        if active.line_remaining <= 0.0 {
            if active.close_after_line {
                bridge.set_active_dialogue(None);
                menu.view = None;
                return;
            }
            active.line_text = None;
        }
        bridge.set_active_dialogue(Some(active));
        return;
    }

    // 3. Handle Escape / Tab to close, Up/Down to navigate, Enter/Space or click to pick.
    if keys.just_pressed(KeyCode::Escape) || keys.just_pressed(KeyCode::Tab) {
        bridge.set_active_dialogue(None);
        menu.view = None;
        return;
    }
    let count = active.choices.len();
    if count > 0 {
        if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) {
            active.selected = active.selected.saturating_sub(1);
        }
        if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) {
            active.selected = (active.selected + 1).min(count - 1);
        }
    }
    let mut picked: Option<usize> = None;
    for (ptr, btn) in &clicks {
        if *ptr == nvf_play::ui_pointer::PointerState::Pressed && btn.0 < count {
            picked = Some(btn.0);
        }
    }
    if picked.is_none()
        && count > 0
        && (keys.just_pressed(KeyCode::Enter)
            || keys.just_pressed(KeyCode::NumpadEnter)
            || keys.just_pressed(KeyCode::Space))
    {
        picked = Some(active.selected);
    }

    if let Some(idx) = picked {
        let choice = active.choices[idx].clone();
        if choice.goodbye {
            bridge.set_active_dialogue(None);
            menu.view = None;
            return;
        }
        let event = fnv_codemod::phase2c::DialogueChoiceEvent {
            npc: active.npc,
            node_id: active.node_id.clone(),
            choice_id: choice.id.clone(),
            check_passed: choice.check_passed,
        };
        let resp: Option<DialogueResponse> = script.rt.as_mut().and_then(|rt| {
            crate::codemods::run_dialogue_choice(rt, &mut sim, &active.owner_mod_id, &event)
        });
        if let Some(resp) = resp {
            if !resp.text.is_empty() && resp.duration_secs > 0.0 {
                let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
                push_pending_voice_bounded(
                    &mut st.pending_voice,
                    CodemodVoiceRequest {
                        owner_mod_id: active.owner_mod_id.clone(),
                        actor: active.npc,
                        text: resp.text.clone(),
                        audio_asset: resp.audio_asset.clone(),
                        duration_secs: resp.duration_secs,
                    },
                );
            }
            if resp.close && resp.duration_secs <= 0.0 {
                bridge.set_active_dialogue(None);
                menu.view = None;
                return;
            }
            let evaluated = script.rt.as_mut().map(|rt| {
                nvf_play::script::with_world(rt, &mut sim, |rt| {
                    resp.choices
                        .iter()
                        .map(|c| evaluate_dialogue_choice(c, &mut rt.game))
                        .collect::<Vec<_>>()
                })
            }).unwrap_or_default();
            active.node_id = if resp.next_node_id.is_empty() {
                active.node_id
            } else {
                resp.next_node_id
            };
            active.line_text = (!resp.text.is_empty()).then_some(resp.text);
            active.line_remaining = resp.duration_secs.max(0.0);
            active.choices = evaluated;
            active.selected = 0;
            active.close_after_line = resp.close;
            bridge.set_active_dialogue(Some(active));
        } else {
            bridge.set_active_dialogue(None);
            menu.view = None;
        }
    } else {
        bridge.set_active_dialogue(Some(active));
    }
}

/// Publish the active programmatic dialogue into `DialogueMenu` right before `DrawMenu`
/// so it draws with native NVForever fonts, red check-failure frames, and `[Tab] Goodbye`.
fn codemod_dialogue_draw(
    bridge: Res<Phase2cBridge>,
    mut menu: ResMut<nvf_play::dialogue_menu::DialogueMenu>,
) {
    // Never clobber an active vanilla conversation (`nvf_play::dialogue::draw` runs immediately before us).
    if menu.view.is_some() {
        return;
    }
    let Some(active) = bridge.active_dialogue() else {
        return;
    };
    let speaking = active.line_remaining > 0.0;
    let choices = if speaking {
        Vec::new()
    } else {
        active
            .choices
            .iter()
            .map(|c| nvf_play::dialogue_menu::ChoiceRow {
                label: c.label.clone(),
                darkened: false,
                short: c.has_check && !c.check_passed,
                votes: Vec::new(),
                alpha: None,
            })
            .collect()
    };
    let goodbye = active.choices.iter().any(|c| c.goodbye);
    menu.selected = active.selected.min(choices.len().saturating_sub(1));
    menu.view = Some(nvf_play::dialogue_menu::MenuView {
        speaker: active.speaker_name,
        line: if speaking { active.line_text } else { None },
        choices,
        goodbye,
    });
}

// Existing PCM voices continue in menus. Use the rate applied to the sinks last
// PostUpdate, before Update can change it or start another line. Leave subtitles alone.
fn advance_voice_lips(
    bridge: Res<Phase2cBridge>,
    real: Option<Res<Time<Real>>>,
    speed: Option<Res<nvf_play::audio_out::SoundSpeed>>,
) {
    let (Some(real), Some(speed)) = (real, speed) else { return };
    let rate = f64::from(speed.0);
    let dt = real.delta_secs_f64();
    let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
    for lip in st.active_voices.values_mut().filter_map(|v| v.lip.as_mut()) {
        let t = lip.playback.get_or_insert(0.0);
        // Speed changes affect only the part of this step after the buffer delay.
        let wait = (-*t).clamp(0.0, dt);
        *t += wait;
        *t += (dt - wait) * rate;
    }
}

pub struct Phase2cPlugin;

impl Plugin for Phase2cPlugin {
    fn build(&self, app: &mut App) {
        nvf_play::ScriptStep::CodeModForms.configure(app);
        app.init_resource::<Phase2cBridge>()
            .add_systems(PreUpdate, advance_voice_lips.run_if(crate::codemods::host_active_or_standalone))
            .add_systems(
                Update,
                (sync_phase2c_world, codemod_dialogue_input)
                    .chain()
                    .in_set(nvf_play::ScriptStep::CodeModForms)
                    .run_if(in_state(nvf_play::PlayState::Playing))
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                codemod_dialogue_draw
                    .in_set(nvf_play::PlaySet::Ui)
                    .after(nvf_play::dialogue::draw)
                    .before(nvf_play::dialogue_menu::DrawMenu)
                    .run_if(crate::codemods::host_active_or_standalone),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{
        BlendMode, InstanceGeneration, LayerName, OwnerScope, SessionEpoch, TierKind,
    };
    use fnv_codemod::owned_handles::HandleToken;
    use fnv_codemod::phase2c::{
        ActivatorTarget, AiOrderSpec, DialogueChoice, DialogueTarget, EncounterSpawnerSpec,
        Phase2cAction, Phase2cCommand, Phase2cHost, SpawnRefSpec,
    };
    use fnv_codemod::{RetireReason, ScopeEvent};

    fn test_owner(mod_id: &str, generation: u64) -> OwnerScope {
        OwnerScope::new(
            SessionEpoch(1),
            mod_id.to_owned(),
            InstanceGeneration(generation),
            TierKind::Gameplay,
        )
    }

    /// A reference the sync disables for a released handle is reported changed, so physics
    /// drops its collision too (#8647: released window planks left an invisible wall).
    #[test]
    fn released_references_are_reported_changed_for_their_collision() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        world.init_resource::<Messages<nvf_play::RefChanged>>();
        bridge.state.lock().unwrap().pending_despawn_refs.push(SYNC_NPC_REF);
        world.run_system_once(sync_phase2c_world).unwrap();
        let changed: Vec<u32> = world
            .resource::<Messages<nvf_play::RefChanged>>()
            .iter_current_update_messages()
            .map(|m| m.form_id)
            .collect();
        assert_eq!(changed, [SYNC_NPC_REF]);
    }

    impl Phase2cBridge {
        // Mirror the mapping published by sync_phase2c_world after placement.
        fn link_spawn_for_test(&self, alias: u32, live: u32) {
            let mut st = self.state.lock().unwrap();
            st.spawned_refs.get_mut(&alias).unwrap().world_ref_id = Some(live);
            st.bridge_to_world.insert(alias, live);
            st.world_to_bridge.insert(live, alias);
        }
    }

    #[test]
    fn bidirectional_ref_translation_for_activator_dialogue_voice_ai_and_retire() {
        let bridge = Phase2cBridge::default();
        let owner = test_owner("mod-a", 1);
        let tok_ref = HandleToken::new(1).unwrap();
        let tok_tgt = HandleToken::new(2).unwrap();
        let tok_act = HandleToken::new(3).unwrap();
        let tok_dlg = HandleToken::new(4).unwrap();
        let tok_ai = HandleToken::new(5).unwrap();

        let bridge_actor = bridge.allocate_world_ref(0xFE7F_8001).unwrap();
        let bridge_target = bridge.allocate_world_ref(0xFE7F_8002).unwrap();
        let live_actor = 0xFF00_0010;
        let live_target = 0xFF00_0011;

        // Spawn two refs and record bridge <-> world mapping as `sync_phase2c_world` does.
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner: owner.clone(),
                token: tok_ref,
                ref_id: bridge_actor,
                spec: SpawnRefSpec {
                    base: 0xFE7F_8001,
                    cell: None,
                    position: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.5,
                },
            }),
            Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner: owner.clone(),
                token: tok_tgt,
                ref_id: bridge_target,
                spec: SpawnRefSpec {
                    base: 0xFE7F_8002,
                    cell: None,
                    position: [10.0, 0.0, 0.0],
                    rotation: [0.0; 3],
                    scale: 1.0,
                },
            }),
        ]);
        // This voice starts before its actor is placed.
        bridge.push_active_voice("mod-a".into(), bridge_actor, "Early".into(), 2.0, vec![0.25]);
        assert!(bridge.container_target(&owner, bridge_target).is_none());
        bridge.link_spawn_for_test(bridge_actor, live_actor);
        bridge.link_spawn_for_test(bridge_target, live_target);

        for id in [bridge_target, live_target] {
            assert_eq!(Phase2cHost::resolve_world_ref(&bridge, id), live_target);
            assert_eq!(
                bridge.container_target(&owner, id),
                Some((live_target, Some(tok_tgt)))
            );
            assert!(bridge
                .container_target(&test_owner("mod-a", 2), id)
                .is_none());
        }

        // Register activator prompt, dialogue root, companion, and Follow(bridge_actor -> bridge_target).
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::RegisterActivatorPrompt {
                owner: owner.clone(),
                token: tok_act,
                target: ActivatorTarget::WorldRef(bridge_actor),
                prompt_text: "Beacon".into(),
                verb: "Tune".into(),
            }),
            Phase2cAction::Command(Phase2cCommand::RegisterDialogueRoot {
                owner: owner.clone(),
                token: tok_dlg,
                target: DialogueTarget::ActorRef(bridge_actor),
                node_id: "root".into(),
                greeting: "Hi".into(),
                choices: vec![DialogueChoice {
                    id: "bye".into(),
                    text: "Bye".into(),
                    check: None,
                    goodbye: true,
                }],
            }),
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner.clone(),
                actor: bridge_actor,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetAiOrder {
                owner: owner.clone(),
                token: tok_ai,
                actor: bridge_actor,
                order: AiOrderSpec::Follow {
                    target: bridge_target,
                    distance: 120.0,
                },
            }),
        ]);

        // Live world ref resolves activator prompt, dialogue root, and reverse bridge ref.
        assert_eq!(bridge.resolve_bridge_ref(live_actor), bridge_actor);
        assert!(bridge.activator_prompt(live_actor, None).is_some());
        assert!(bridge.find_dialogue_root(live_actor, None, Some("root")).is_some());

        // Cross-mod isolation: mod-b cannot look up mod-a's root.
        assert!(bridge.find_dialogue_root_for_mod("mod-b", live_actor, None, Some("root")).is_none());
        assert!(bridge.find_dialogue_root_for_mod("mod-a", live_actor, None, Some("root")).is_some());

        assert_eq!(bridge.active_mouths()[&live_actor].weights[0], 0.25);
        // A subsequent line keyed by the live actor takes precedence.
        bridge.push_active_voice("mod-a".into(), bridge_actor, "Hello".into(), 2.0, vec![0.75]);
        assert!((bridge.jaw_open(live_actor).unwrap() - 0.75).abs() < 1e-4);
        assert_eq!(bridge.active_mouths()[&live_actor].weights[0], 0.75);

        // AI Follow translates BOTH actor and target to live world ref IDs.
        let (sets, _) = bridge.drain_ai_updates();
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].0, live_actor);
        assert_eq!(
            sets[0].2,
            AiOrderSpec::Follow {
                target: live_target,
                distance: 120.0,
            }
        );

        // Retiring owner pushes LIVE world IDs for AI clear & companion removal BEFORE clearing maps,
        // and purges active voices for that mod.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner.clone(),
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        let (_, clears) = bridge.drain_ai_updates();
        assert_eq!(clears, vec![live_actor]);
        assert!(bridge.jaw_open(live_actor).is_none());
        assert!(bridge.container_target(&owner, bridge_target).is_none());
        assert!(bridge.container_target(&owner, live_target).is_none());
        assert!(bridge.active_mouths().is_empty());
        let st = bridge.state.lock().unwrap();
        assert!(!st.dirty_companions.contains(&live_actor));
        assert!(st.pending_despawn_refs.contains(&live_actor));
        assert!(!st.companion_owners.contains_key(&live_actor));
    }

    #[test]
    fn deleting_a_container_releases_its_rule_slot() {
        let id = FormId(0x123);
        let mut sim = nvf_play::sim::SimState::over_placed([nvf_play::sim::placed_ref(id.0)]);
        let mut state = Phase2cState::default();
        state
            .container_rules
            .insert(id.0, (1, Arc::new(ContainerRulesView::default())));
        state.prune_deleted_containers(&sim.world);
        assert_eq!(state.container_rules.len(), 1);
        sim.world.set_deleted(id, true).unwrap();
        state.prune_deleted_containers(&sim.world);
        assert!(state.container_rules.is_empty());
    }

    fn define_rack(
        bridge: &Phase2cBridge,
        owner: &OwnerScope,
        token: HandleToken,
        clone_from: Option<u32>,
    ) -> u32 {
        use fnv_codemod::phase2c::{WorldObjectDef, WorldObjectKind};

        let base = bridge
            .allocate_runtime_form(&owner.mod_id, "rack", RuntimeFormKind::WorldContainer)
            .unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner: owner.clone(),
            token,
            form_id: base,
            spec: RuntimeFormSpec::WorldObject(WorldObjectDef {
                key: "rack".into(),
                clone_from,
                kind: WorldObjectKind::Container,
                name: "Rack".into(),
                model: None,
                light_radius: None,
                light_color: None,
            }),
        })]);
        base
    }

    mod container_menus {
        use super::*;
        use fnv_codemod::owned_handles::{HandleKind, OwnedResource};
        use nvf_play::codemod_hooks::CodemodDialogueHooks;
        use nvf_play::menu::model::{Command, MenuModel, Side};

        const AMMO: u32 = 0x176;

        // A cloned box and a stack large enough to open the quantity prompt.
        fn runtime_box() -> (fnv_sim::World<'static>, Phase2cBridge, u32, OwnerScope, HandleToken) {
            use bevy::ecs::system::RunSystemOnce;
            use nvf_play::script::ScriptState;
            use nvf_play::script_draw::tests::{play_over, record, sub, top};
            use nvf_play::sim::SimState;

            const BOX: u32 = 0x120;
            let ammo = record(b"AMMO", 0, AMMO, &[
                sub(b"EDID", b"TestBullets\0".to_vec()),
                sub(b"FULL", b"Ammo\0".to_vec()),
                sub(b"DATA", [1f32.to_le_bytes().as_slice(), &[0; 4], &2i32.to_le_bytes(), &[10]].concat()),
                sub(b"DAT2", [1u32.to_le_bytes(), 0u32.to_le_bytes(), 0.1f32.to_le_bytes()].concat()),
            ]);
            let player = record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[
                sub(b"EDID", b"Player\0".to_vec()),
                sub(b"CNTO", [AMMO.to_le_bytes(), 10i32.to_le_bytes()].concat()),
            ]);
            let container = record(b"CONT", 0, BOX, &[
                sub(b"EDID", b"TestBox\0".to_vec()),
                sub(b"DATA", vec![0; 5]),
            ]);
            let play = play_over(&[top(b"AMMO", &ammo), top(b"CONT", &container), top(b"NPC_", &player)]);
            let bridge = Phase2cBridge::default();
            let owner = test_owner("rack", 1);
            let token = HandleToken::new(1).unwrap();
            let base = define_rack(&bridge, &owner, token, Some(BOX));
            let mut world = World::new();
            world.init_resource::<Time>();
            world.insert_resource(bridge.clone());
            world.insert_resource(ScriptState::over_plugins(play.lo.plugins));
            world.insert_resource(SimState::new_with_mod_roots(play.lo, play.schema, play.index, &[]));
            world.run_system_once(sync_phase2c_world).unwrap();
            let sim = world.remove_resource::<SimState>().unwrap();
            (sim.world, bridge, base, owner, token)
        }

        fn select_ammo(m: &mut MenuModel) {
            m.focus = Side::Player;
            m.selected[Side::Player as usize] = m.list(Side::Player).rows.iter()
                .position(|r| r.name == "Ammo").unwrap();
        }

        #[test]
        fn replacement_rules_reach_an_open_quantity_prompt() {
            use fnv_codemod::phase2c::ContainerItemRule;

            let (mut w, bridge, base, owner, _) = runtime_box();
            let hooks = CodemodDialogueHooks(Arc::new(bridge.clone()));
            let c = w.place(FormId(base), None, [0.0; 3], [0.0; 3], 1).unwrap();
            let mut m = MenuModel::open_container(&mut w, c).unwrap();
            assert!(m.test_refresh_container_rules(&w, None));
            let limit = |most| {
                let rules = ContainerRules {
                    only: Some(vec![ContainerItemRule {
                        item: AMMO,
                        most: Some(most),
                        text: Some("Full.".into()),
                    }]),
                    ..Default::default()
                };
                bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetContainerRules {
                    owner: owner.clone(),
                    container: c.0,
                    base,
                    rules: Some(rules),
                })]);
            };
            limit(4);
            assert!(m.test_refresh_container_rules(&w, Some(&hooks)));
            select_ammo(&mut m);
            m.apply(&mut w, Command::One);
            assert_eq!(m.quantity.map(|q| q.amount), Some(4));
            limit(2);
            assert!(m.test_refresh_container_rules(&w, Some(&hooks)));
            let result = m.apply(&mut w, Command::AmountOk);
            assert!(result.refused && !result.changed);
            assert_eq!(m.status.as_deref(), Some("Full."));
            assert_eq!(w.item_count(c, FormId(AMMO)).unwrap(), 0);
        }

        #[test]
        fn pending_deposit_allows_a_clear_but_requires_a_live_definition() {
            let (mut w, bridge, base, owner, token) = runtime_box();
            let hooks = CodemodDialogueHooks(Arc::new(bridge.clone()));
            let c = w.place(FormId(base), None, [0.0; 3], [0.0; 3], 1).unwrap();
            let mut m = MenuModel::open_container(&mut w, c).unwrap();
            let set = |rules| {
                bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetContainerRules {
                    owner: owner.clone(),
                    container: c.0,
                    base,
                    rules,
                })]);
            };
            let refresh = |m: &mut MenuModel, w: &fnv_sim::World<'_>| {
                m.test_refresh_container_rules(w, Some(&hooks))
            };
            set(Some(ContainerRules::default()));
            assert!(refresh(&mut m, &w) && m.test_has_container_rules());
            select_ammo(&mut m);
            m.apply(&mut w, Command::One);
            assert!(m.quantity.is_some());
            set(None);
            assert!(refresh(&mut m, &w) && !m.test_has_container_rules());
            let mut cleared = m.clone();
            assert!(!cleared.test_refresh_container_rules(&w, None));
            set(Some(ContainerRules::default()));
            assert!(refresh(&mut m, &w) && m.test_has_container_rules());
            bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::HandlesReleased {
                owner,
                released: vec![(token, OwnedResource::new(HandleKind::RuntimeForm, u64::from(base)))],
            })]);
            assert!(!w.peek(c).unwrap().deleted());
            assert!(bridge.container_view(c.0, base).is_none());
            assert!(bridge.ruled_containers().is_empty());
            assert!(!refresh(&mut m, &w));
            assert!(cleared.quantity.is_some());
            assert!(!refresh(&mut cleared, &w));
        }

        #[test]
        fn quantity_confirmation_allows_a_clear_only_on_the_same_container_definition() {
            use nvf_play::menu::{test_input_app, ActiveMenu, MenuInput};
            use nvf_play::sim::SimState;
            use nvf_play::PlayState;

            #[derive(Debug)]
            enum Change {
                ReuseId,
                NonContainerClone,
                Clear,
            }
            for change in [Change::ReuseId, Change::NonContainerClone, Change::Clear] {
                let (mut w, bridge, base, owner, token) = runtime_box();
                let c = w.place(FormId(base), None, [0.0; 3], [0.0; 3], 1).unwrap();
                let mut m = MenuModel::open_container(&mut w, c).unwrap();
                select_ammo(&mut m);
                let mut app = test_input_app(w, m);
                app.insert_resource(CodemodDialogueHooks(Arc::new(bridge.clone())));
                let set = |rules| {
                    bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetContainerRules {
                        owner: owner.clone(),
                        container: c.0,
                        base,
                        rules,
                    })]);
                };
                set(Some(ContainerRules::default()));
                app.world_mut().write_message(MenuInput(Command::One));
                app.update();
                let menu = app.world().resource::<ActiveMenu>().0.as_ref().unwrap();
                assert!(menu.test_has_container_rules());
                assert_eq!(menu.quantity.unwrap().amount, 10);

                match change {
                    Change::ReuseId => {
                        let resource = OwnedResource::new(HandleKind::RuntimeForm, u64::from(base));
                        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::HandlesReleased {
                            owner: owner.clone(),
                            released: vec![(token, resource)],
                        })]);
                        let new_token = HandleToken::new(2).unwrap();
                        assert_eq!(define_rack(&bridge, &owner, new_token, None), base);
                    }
                    Change::NonContainerClone => {
                        // Model sync's overlay and rule removal with the same token
                        // so a token mismatch cannot mask a missing signature check.
                        let forms = app.world().resource::<SimState>().forms;
                        let mut clone = forms.bases[&FormId::PLAYER_BASE].clone();
                        clone.id = FormId(base);
                        forms.upsert_runtime_base(clone);
                        set(None);
                    }
                    Change::Clear => set(None),
                }
                assert!(bridge.container_view(c.0, base).unwrap().rules.is_none());
                app.world_mut().write_message(MenuInput(Command::AmountOk));
                app.update();
                app.update(); // Apply the requested state transition on close.
                let state = app.world().resource::<State<PlayState>>();
                let w = &app.world().resource::<SimState>().world;
                let count = |id| w.inspect_inventory(id).unwrap().count(FormId(AMMO));
                let counts = (count(FormId::PLAYER_REF), count(c));
                if matches!(change, Change::Clear) {
                    assert_eq!(counts, (0, 10));
                    assert_eq!(*state.get(), PlayState::Menu);
                } else {
                    assert_eq!(counts, (10, 0), "{change:?}");
                    assert_eq!(*state.get(), PlayState::Playing, "{change:?}");
                }
            }
        }

        #[test]
        fn retired_spawn_cannot_receive_a_pending_transfer() {
            let (mut w, bridge, base, owner, _) = runtime_box();
            let hooks = CodemodDialogueHooks(Arc::new(bridge.clone()));
            let c = w.place(FormId(base), None, [0.0; 3], [0.0; 3], 1).unwrap();
            w.mark_transient_reference(c).unwrap();
            // An unruled transient (e.g. an encounter) need not have a spawn alias.
            let mut unruled = MenuModel::open_container(&mut w, c).unwrap();
            assert!(unruled.test_refresh_container_rules(&w, Some(&hooks)));
            let alias = bridge.allocate_world_ref(base).unwrap();
            let token = HandleToken::new(2).unwrap();
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner: owner.clone(),
                token,
                ref_id: alias,
                spec: SpawnRefSpec {
                    base,
                    cell: None,
                    position: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                },
            })]);
            bridge.link_spawn_for_test(alias, c.0);
            let set = |rules| {
                bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetContainerRules {
                    owner: owner.clone(),
                    container: c.0,
                    base,
                    rules,
                })]);
            };
            let refresh = |m: &mut MenuModel, w: &fnv_sim::World<'_>| {
                m.test_refresh_container_rules(w, Some(&hooks))
            };
            let mut m = MenuModel::open_container(&mut w, c).unwrap();
            set(Some(ContainerRules::default()));
            assert!(refresh(&mut m, &w) && m.test_has_container_rules());
            let mut ruled = m.clone();
            select_ammo(&mut ruled);
            ruled.apply(&mut w, Command::One);
            assert!(ruled.quantity.is_some());
            set(None);
            assert!(refresh(&mut m, &w) && !m.test_has_container_rules());
            select_ammo(&mut m);
            m.apply(&mut w, Command::One);
            assert!(m.quantity.is_some());
            bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::HandlesReleased {
                owner,
                released: vec![(token, OwnedResource::new(HandleKind::WorldReference, u64::from(alias)))],
            })]);
            assert!(bridge.container_view(c.0, base).is_some());
            assert!(w.peek(c).unwrap().enabled());
            assert!(!refresh(&mut m, &w));
            w.set_enabled(c, false).unwrap();
            assert!(!refresh(&mut ruled, &w));
            assert!(ruled.test_has_container_rules());
        }
    }

    fn world_with_first_rule(dir: &std::path::Path) -> (World, Phase2cBridge, OwnerScope) {
        use bevy::ecs::system::RunSystemOnce;
        let bridge = Phase2cBridge::default();
        let owner = test_owner("racks", 1);
        let base = define_rack(&bridge, &owner, HandleToken::new(1).unwrap(), None);
        let mut world = build_actor_play_world(dir, &bridge);
        world.insert_resource(nvf_play::Location { world: 1, interior: None });
        world.run_system_once(sync_phase2c_world).unwrap();
        let container = world
            .resource_mut::<nvf_play::sim::SimState>()
            .world
            .place(FormId(base), None, [0.0; 3], [0.0; 3], 1)
            .unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetContainerRules {
            owner: owner.clone(),
            container: container.0,
            base,
            rules: Some(ContainerRules::default()),
        })]);
        assert!(bridge.container_view(container.0, base).unwrap().rules.is_some());
        (world, bridge, owner)
    }

    #[test]
    fn first_rule_between_sync_and_travel_expires_on_arrival() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let (mut world, bridge, _) = world_with_first_rule(dir.path());
        world.resource_mut::<nvf_play::Location>().world = 2;
        world.run_system_once(sync_phase2c_world).unwrap();
        assert!(bridge.ruled_containers().is_empty());
    }

    #[test]
    fn replacing_a_container_with_an_actor_clone_releases_its_rule_slot() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let (mut world, bridge, owner) = world_with_first_rule(dir.path());
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_eq!(bridge.ruled_containers().len(), 1);
        let base = define_rack(
            &bridge,
            &owner,
            HandleToken::new(2).unwrap(),
            Some(SYNC_NPC_BASE),
        );
        world.run_system_once(sync_phase2c_world).unwrap();
        let sim = world.resource::<nvf_play::sim::SimState>();
        assert_eq!(sim.forms.sig(FormId(base)), Some(*b"NPC_"));
        assert!(bridge.ruled_containers().is_empty());
    }

    #[test]
    fn container_rules_follow_the_reference_and_the_defining_owner() {
        const PLACED: u32 = 0xFF00_0123;
        let bridge = Phase2cBridge::default();
        let owner = test_owner("racks", 1);
        let other = test_owner("other", 1);
        let token = HandleToken::new(42).unwrap();
        let base = define_rack(&bridge, &owner, token, None);
        let set = |who: &OwnerScope, text: Option<&str>| {
            let rules = text.map(|s| ContainerRules {
                only: Some(Vec::new()),
                text: Some(s.into()),
                ..Default::default()
            });
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetContainerRules {
                owner: who.clone(),
                container: PLACED,
                base,
                rules,
            })]);
            bridge
                .container_view(PLACED, base)
                .and_then(|view| view.rules)
                .and_then(|r| r.text.clone())
        };
        assert!(bridge.container_token(&other, base).is_none());
        assert_eq!(bridge.container_token(&owner, base), Some(token));
        assert!(bridge
            .container_target(&owner, WORLD_REF_ALIAS_BASE)
            .is_none());
        assert_eq!(set(&other, Some("No.")), None);
        assert_eq!(
            set(&owner, Some("Tools only.")).as_deref(),
            Some("Tools only.")
        );
        assert_eq!(set(&owner, Some("Full.")).as_deref(), Some("Full."));
        assert_eq!(set(&other, None).as_deref(), Some("Full."));
        assert!(bridge.container_view(PLACED + 1, base).unwrap().rules.is_none());
        assert!(bridge.container_view(PLACED, base + 1).is_none());
        assert_eq!(set(&owner, None), None);
        set(&owner, Some("Full."));
        bridge.reset_for_new_session(2, []);
        assert!(bridge.ruled_containers().is_empty());
        set(&owner, Some("Full."));
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        assert!(bridge.ruled_containers().is_empty());
    }

    #[test]
    fn plan_runtime_forms_restore_avoids_duplicate_form_id_collision() {
        let bridge = Phase2cBridge::default();
        // Mod A already owns CODEMOD_RUNTIME_FORM_BASE for ("mod-a", "sword").
        let first = bridge
            .allocate_runtime_form("mod-a", "sword", fnv_codemod::phase2c::RuntimeFormKind::Weapon)
            .unwrap();
        assert_eq!(first, CODEMOD_RUNTIME_FORM_BASE);

        // A save claims ("mod-b", "rifle") ALSO had CODEMOD_RUNTIME_FORM_BASE.
        let section = RuntimeFormsSection::new(vec![fnv_save::RuntimeFormBinding {
            mod_id: "mod-b".into(),
            content_key: "rifle".into(),
            kind: "weapon".into(),
            form_id: CODEMOD_RUNTIME_FORM_BASE,
            fallback_name: Some("Rifle".into()),
            fallback_base: None,
        }]);
        let loaded = BTreeSet::from(["mod-a".to_owned(), "mod-b".to_owned()]);
        let (rebind, tombstones) = bridge.plan_runtime_forms_restore(&section, &loaded);
        assert!(tombstones.is_empty());
        let new_id = *rebind.get(&CODEMOD_RUNTIME_FORM_BASE).expect("collision must rebind");
        assert_ne!(new_id, CODEMOD_RUNTIME_FORM_BASE);
        assert_eq!(bridge.resolve_runtime_form("mod-a", "sword"), Some(CODEMOD_RUNTIME_FORM_BASE));
        assert_eq!(bridge.resolve_runtime_form("mod-b", "rifle"), Some(new_id));
    }

    #[test]
    fn release_dialogue_handle_checks_owner_and_closes_active_dialogue() {
        let bridge = Phase2cBridge::default();
        let owner_a = test_owner("mod-a", 1);
        let owner_b = test_owner("mod-b", 1);
        let tok_dlg = HandleToken::new(77).unwrap();

        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::RegisterDialogueRoot {
            owner: owner_a.clone(),
            token: tok_dlg,
            target: DialogueTarget::ActorRef(0x14),
            node_id: "root".into(),
            greeting: "Hi".into(),
            choices: Vec::new(),
        })]);
        bridge.set_active_dialogue(Some(ActiveCodemodDialogue {
            owner_mod_id: "mod-a".into(),
            root_token: Some(tok_dlg.get()),
            npc: 0x14,
            speaker_name: "Vera".into(),
            node_id: "root".into(),
            line_text: None,
            line_remaining: 0.0,
            choices: Vec::new(),
            selected: 0,
            close_after_line: false,
        }));

        let dlg_res = fnv_codemod::owned_handles::OwnedResource::new(
            fnv_codemod::owned_handles::HandleKind::DialogueTree,
            tok_dlg.get(),
        );
        // Mod B releasing token 77 must NOT remove Mod A's dialogue root or close active dialogue.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner_b,
            released: vec![(tok_dlg, dlg_res)],
        })]);
        assert!(bridge.active_dialogue().is_some());
        assert!(bridge.find_dialogue_root(0x14, None, Some("root")).is_some());

        // Mod A releasing token 77 removes the root AND closes active dialogue.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::HandlesReleased {
            owner: owner_a,
            released: vec![(tok_dlg, dlg_res)],
        })]);
        assert!(bridge.active_dialogue().is_none());
        assert!(bridge.find_dialogue_root(0x14, None, Some("root")).is_none());
    }

    #[test]
    fn fold_stat_layers_and_spawner_registration_mark_dirty_and_clean_on_retire() {
        let bridge = Phase2cBridge::default();
        let owner = test_owner("mod-ai", 1);
        let tok_sp = HandleToken::new(91).unwrap();
        let layer = LayerName::new("aggro-boost").unwrap();

        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: owner.clone(),
                load_ordinal: 0,
                actor: 0x100,
                name: layer.clone(),
                priority: 10,
                weight: 1.0,
                mode: BlendMode::Override,
                value: 3,
            }),
            Phase2cAction::Command(Phase2cCommand::RegisterEncounterSpawner {
                owner: owner.clone(),
                token: tok_sp,
                spec: EncounterSpawnerSpec {
                    name: "raiders".into(),
                    center: [0.0, 0.0, 0.0],
                    radius: 256.0,
                    actor_bases: vec![0x0010_4E83],
                    max_alive: 2,
                    respawn_secs: 5.0,
                },
            }),
        ]);
        {
            let st = bridge.state.lock().unwrap();
            assert!(st.dirty_aggression.contains(&0x100));
            let folded = fold_stat_layers(0.0, &st.aggression_layers[&0x100], 3.0);
            assert_eq!(folded, 3.0);
            assert!(st.spawners.contains_key(&tok_sp.get()));
        }

        // Retiring owner clears layers, marks actor dirty for restoration, and retires spawner.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        let st = bridge.state.lock().unwrap();
        assert!(st.aggression_layers.is_empty());
        assert!(st.dirty_aggression.contains(&0x100));
        assert!(st.spawners.is_empty());
    }

    #[test]
    fn combat_form_layer_refold_does_not_compound_add_or_multiply() {
        let mut forms = fnv_combat::CombatForms::default();
        let fid = FormId(0x0000_4344);
        let base = fnv_combat::data::WeaponStats {
            base_damage: 30,
            ..Default::default()
        };
        forms.weapons.insert(fid, base);
        forms.sigs.insert(fid, *b"WEAP");

        let layer_mul = FormLayerEntry {
            owner: test_owner("mod-a", 1),
            load_ordinal: 0,
            name: LayerName::new("double-dmg").unwrap(),
            priority: 10,
            weight: 1.0,
            mode: BlendMode::Multiply,
            patch: FormLayerPatch {
                damage: Some(2.0),
                ..Default::default()
            },
        };
        let layer_add = FormLayerEntry {
            owner: test_owner("mod-b", 1),
            load_ordinal: 1,
            name: LayerName::new("bonus-dmg").unwrap(),
            priority: 20,
            weight: 1.0,
            mode: BlendMode::Add,
            patch: FormLayerPatch {
                damage: Some(15.0),
                ..Default::default()
            },
        };

        // First fold with Multiply(2.0) -> 30 * 2 = 60.
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, std::slice::from_ref(&layer_mul));
        assert_eq!(forms.weapons[&fid].base_damage, 60);

        // Repeated re-fold with the exact same Multiply(2.0) must stay 60 (NOT compound to 120!).
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, std::slice::from_ref(&layer_mul));
        assert_eq!(forms.weapons[&fid].base_damage, 60);

        // Adding a second layer Add(15.0) folds from vanilla 30 -> (30 * 2) + 15 = 75.
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, &[layer_mul.clone(), layer_add.clone()]);
        assert_eq!(forms.weapons[&fid].base_damage, 75);

        // Removing layer_mul while keeping layer_add drops Multiply cleanly: 30 + 15 = 45!
        apply_combat_form_overlay(&mut forms, fid, *b"WEAP", None, &[layer_add]);
        assert_eq!(forms.weapons[&fid].base_damage, 45);
    }

    #[test]
    fn plan_runtime_forms_restore_ignores_non_codemod_form_ids() {
        let bridge = Phase2cBridge::default();
        let section = RuntimeFormsSection {
            version: RuntimeFormsSection::CURRENT_VERSION,
            bindings: vec![
                RuntimeFormBinding {
                    mod_id: "uninstalled-mod".into(),
                    content_key: "player".into(),
                    kind: "npc".into(),
                    form_id: 0x0000_0014,
                    fallback_name: None,
                    fallback_base: None,
                },
                RuntimeFormBinding {
                    mod_id: "loaded-mod".into(),
                    content_key: "caps".into(),
                    kind: "misc".into(),
                    form_id: 0x0000_000F,
                    fallback_name: None,
                    fallback_base: None,
                },
            ],
        };
        let loaded = BTreeSet::from(["loaded-mod".to_string()]);
        let (rebind, tombstones) = bridge.plan_runtime_forms_restore(&section, &loaded);
        assert!(rebind.is_empty(), "vanilla FormIDs must never be rebound");
        assert!(tombstones.is_empty(), "vanilla FormIDs must never be tombstoned");
    }

    fn line_wav() -> Vec<u8> {
        // 128 ms of mono PCM, long enough to outlast the two-frame track.
        let mut wav = b"RIFF\x24\x08\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        wav.extend(8000u32.to_le_bytes());
        wav.extend(16000u32.to_le_bytes());
        wav.extend(b"\x02\0\x10\0data\0\x08\0\0");
        wav.extend([0u8, 64].repeat(1024));
        wav
    }

    fn queue_line(bridge: &Phase2cBridge, owner: &str, actor: u32, path: &str) {
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SayLine {
            owner: test_owner(owner, 1),
            actor,
            text: "Over here.".into(),
            audio_asset: Some(path.into()),
            duration_secs: 1.0,
        })]);
    }

    #[test]
    fn voiced_lines_use_only_their_own_lip_phonemes_or_the_usual_jaw() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_voice::lip::{CHANNELS, PHONEMES};

        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        std::fs::create_dir_all(&assets).unwrap();
        let package = crate::codemod_p2a::Phase2aBridge::default();
        package.register_package_root("speaker", dir.path().to_path_buf());
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        world.insert_resource(package.clone());
        assert!(bridge.phonemes(SYNC_NPC_REF).is_none());

        let wav = line_wav();
        std::fs::write(assets.join("line.wav"), &wav).unwrap();
        let other = dir.path().join("other");
        std::fs::create_dir_all(other.join("assets")).unwrap();
        std::fs::write(other.join("assets/line.wav"), wav).unwrap();
        package.register_package_root("other", other);
        let play = |world: &mut World| {
            queue_line(&bridge, "speaker", SYNC_NPC_REF, "assets/line.wav");
            world.run_system_once(sync_phase2c_world).unwrap();
            bridge.phonemes(SYNC_NPC_REF).unwrap()
        };
        let plain = play(&mut world);
        assert_eq!(plain[0], 1.0, "expected the decoded PCM envelope");
        assert!(!bridge.active_mouths()[&SYNC_NPC_REF].has_lip);
        assert!(plain[1..].iter().all(|&w| w == 0.0));

        let path = assets.join("line.lip");
        let mut frame = [0.0; CHANNELS];
        frame[2] = 0.75;
        frame[PHONEMES] = 1.0;
        let mut lip = fnv_voice::Lip {
            version: 1,
            flag: 1,
            start_frame: 0,
            frames: vec![frame; 2],
        };
        std::fs::write(&path, lip.to_bytes()).unwrap();
        assert!(load_voice_lip(&package, "other", "assets/line.lip").is_none());
        let mut expected = [0.0; PHONEMES];
        expected[2] = 0.75;
        queue_line(&bridge, "speaker", SYNC_BOONE_REF, "assets/line.wav");
        queue_line(&bridge, "other", 0x402, "assets/line.wav");
        assert_eq!(play(&mut world), expected);
        assert_eq!(bridge.phonemes(0x402), Some(plain));
        {
            let st = bridge.state.lock().unwrap();
            let first = st.active_voices[&SYNC_NPC_REF].lip.as_ref().unwrap();
            let second = st.active_voices[&SYNC_BOONE_REF].lip.as_ref().unwrap();
            assert!(Arc::ptr_eq(&first.track, &second.track));
        }
        bridge.tick_voices(0.1);
        assert_eq!(bridge.phonemes(SYNC_NPC_REF), Some([0.0; PHONEMES]));

        std::fs::write(&path, b"bad").unwrap();
        assert_eq!(play(&mut world), plain);
        let mut truncated = lip.to_bytes();
        truncated.truncate(fnv_voice::lip::HEADER_BYTES);
        std::fs::write(&path, truncated).unwrap();
        assert_eq!(play(&mut world), plain);
        // Each file parses and crosses just one package limit.
        lip.frames = vec![frame; 32_000];
        let unpacked = lip.to_bytes();
        assert!(unpacked.len() < 2 << 20 && fnv_voice::Lip::parse(&unpacked).is_ok());
        assert!(u32::from_le_bytes(unpacked[4..8].try_into().unwrap()) > 4 << 20);
        std::fs::write(&path, unpacked).unwrap();
        assert_eq!(play(&mut world), plain);
        lip.frames = vec![[0.1; CHANNELS]; 16_000];
        let packed = lip.to_bytes();
        assert!(packed.len() > 2 << 20 && fnv_voice::Lip::parse(&packed).is_ok());
        assert!(u32::from_le_bytes(packed[4..8].try_into().unwrap()) < 4 << 20);
        std::fs::write(&path, packed).unwrap();
        assert_eq!(play(&mut world), plain);
        lip.frames.clear();
        std::fs::write(path, lip.to_bytes()).unwrap();
        assert_eq!(play(&mut world), plain);
        bridge.tick_voices(1.0);
        assert!(bridge.phonemes(SYNC_NPC_REF).is_none());
    }

    fn write_voiced_line(dir: &std::path::Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("line.wav"), line_wav()).unwrap();
        let mut frame = [0.0; fnv_voice::lip::CHANNELS];
        frame[2] = 0.75;
        let lip = fnv_voice::Lip { version: 1, flag: 1, start_frame: 0, frames: vec![frame; 2] };
        std::fs::write(dir.join("line.lip"), lip.to_bytes()).unwrap();
    }

    #[test]
    fn game_audio_uses_the_pcm_jaw_even_with_a_readable_game_lip() {
        use bevy::ecs::system::RunSystemOnce;

        let game = tempfile::tempdir().unwrap();
        write_voiced_line(&game.path().join("sound"));

        let dir = tempfile::tempdir().unwrap();
        let package = crate::codemod_p2a::Phase2aBridge::default();
        package.register_package_root("speaker", dir.path().to_path_buf());
        package.register_game_capable("speaker");
        package.set_game_vfs(Arc::new(fnv_vfs::Vfs::open(game.path(), &[]).unwrap()));
        let bytes = package.read_mod_asset("speaker", "game:/sound/line.lip", &[".lip"], 2 << 20).unwrap();
        assert!(fnv_voice::Lip::parse(&bytes).is_ok());

        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        world.insert_resource(package);
        queue_line(&bridge, "speaker", SYNC_NPC_REF, "game:/sound/line.wav");
        world.run_system_once(sync_phase2c_world).unwrap();
        let mouth = bridge.active_mouths()[&SYNC_NPC_REF];
        assert!(!mouth.has_lip);
        assert_eq!(mouth.weights[0], 1.0, "the game WAV still decoded");
        assert_eq!(mouth.weights[2], 0.0);
    }

    #[test]
    fn lip_rests_from_the_first_draw_until_the_output_delay_passes() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_voice::lip::PHONEMES;
        use nvf_play::audio_out::{AudioOut, SoundSpeed};
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        write_voiced_line(&dir.path().join("assets"));
        let package = crate::codemod_p2a::Phase2aBridge::default();
        package.register_package_root("speaker", dir.path().to_path_buf());
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        world.insert_resource(package);
        world.insert_resource(AudioOut::test_with_added_delay(Duration::from_millis(80)));
        world.insert_resource(SoundSpeed(0.5));
        let mut real = Time::<Real>::default();
        real.update_with_duration(Duration::ZERO);
        world.insert_resource(real);
        queue_line(&bridge, "speaker", SYNC_NPC_REF, "assets/line.wav");
        world.run_system_once(sync_phase2c_world).unwrap();
        let mouth = || bridge.active_mouths()[&SYNC_NPC_REF];
        assert!(mouth().has_lip);
        assert_eq!(mouth().weights, [0.0; PHONEMES], "before the first PreUpdate");

        let advance = |world: &mut World| {
            world.resource_mut::<Time<Real>>().update_with_duration(Duration::from_millis(40));
            world.run_system_once(advance_voice_lips).unwrap();
        };
        advance(&mut world);
        assert_eq!(mouth().weights, [0.0; PHONEMES], "still waiting for the device");
        world.resource_mut::<SoundSpeed>().0 = 1.0;
        advance(&mut world);
        assert_eq!(mouth().weights[2], 0.75, "frame zero at sound start");
    }

    #[test]
    fn lip_follows_sound_speed_while_the_line_timer_is_stopped() {
        use fnv_voice::lip::CHANNELS;
        use std::time::Duration;

        let bridge = Phase2cBridge::default();
        let mut frames = vec![[0.0; CHANNELS]; 10];
        frames[1][2] = 0.25;
        frames[2][2] = 0.75;
        frames[4][2] = 0.875;
        frames[5][2] = 0.875;
        frames[7][2] = 1.0;
        frames[8][2] = 1.0;
        let track = Arc::new(fnv_voice::Lip { version: 1, flag: 1, start_frame: 0, frames });
        let lip = VoiceLip { track, seconds: 0.2, playback: None };
        bridge.push_active_voice_with_lip("speaker".into(), 1, "Line".into(), 1.0, vec![], Some(lip));
        let mut app = App::new();
        app.insert_resource(bridge.clone()).add_plugins(Phase2cPlugin);
        let world = app.world_mut();
        world.insert_resource(State::new(nvf_play::PlayState::Menu));
        world.insert_resource(nvf_play::audio_out::SoundSpeed(0.5));
        let mut real = Time::<Real>::default();
        real.update_with_duration(Duration::ZERO);
        world.insert_resource(real);
        // No dialogue ticks. Three real steps reach frames 1.5, 4.5 and 7.5.
        let advance = |world: &mut World| {
            world.resource_mut::<Time<Real>>().update_with_duration(Duration::from_millis(100));
            world.run_schedule(PreUpdate);
            bridge.active_mouths()[&1].weights[2]
        };
        assert!((advance(world) - 0.5).abs() < 1e-5);
        world.resource_mut::<nvf_play::audio_out::SoundSpeed>().0 = 1.0;
        assert_eq!(advance(world), 0.875);
        assert_eq!(advance(world), 0.0, "clip ended before the track");
        assert_eq!(bridge.active_subtitle().as_deref(), Some("Line"));
    }

    #[test]
    fn voice_queues_are_bounded_and_uncommitted_allocate_does_not_leak_export() {
        let bridge = Phase2cBridge::default();
        let owner = test_owner("voice-mod", 1);
        for i in 0..100u32 {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SayLine {
                owner: owner.clone(),
                actor: 0x0010_0000 + i,
                text: format!("line {i}"),
                audio_asset: None,
                duration_secs: 2.0,
            })]);
        }
        let drained = bridge.drain_pending_voice();
        assert_eq!(drained.len(), MAX_PENDING_VOICES);

        for i in 0..120u32 {
            bridge.push_active_voice("voice-mod".into(), 0x0020_0000 + i, format!("v{i}"), 5.0, vec![0.5]);
        }
        assert_eq!(
            bridge.state.lock().unwrap().active_voices.len(),
            MAX_ACTIVE_VOICES
        );

        // Calling allocate_runtime_form without committing DefineRuntimeForm (e.g. guest trap
        // rollback) must NOT leak entries into export_runtime_forms_section().
        let id = bridge
            .allocate_runtime_form("trap-mod", "uncommitted_sword", RuntimeFormKind::Weapon)
            .unwrap();
        assert!(fnv_save::is_codemod_runtime_form(id));
        assert!(
            bridge.export_runtime_forms_section().is_none(),
            "uncommitted allocate_runtime_form must not leak into runtime_forms_v1 export"
        );
    }

    const SYNC_NPC_BASE: u32 = 0x200;
    const SYNC_BOONE_BASE: u32 = 0x201;
    const SYNC_ITEM: u32 = 0x20c;
    const SYNC_CREATURE: u32 = 0x203;
    const SYNC_FACE: u32 = 0x204;
    const SYNC_INHERITED: u32 = 0x205;
    const SYNC_RACE: u32 = 0x206;
    const SYNC_CLASS: u32 = 0x208;
    const SYNC_VOICE: u32 = 0x209;
    const SYNC_FORM_ONLY: u32 = 0x20a;
    const SYNC_ACTOR_ONLY: u32 = 0x20b;
    const SYNC_CELL: u32 = 0x300;
    const SYNC_NPC_REF: u32 = 0x400;
    const SYNC_BOONE_REF: u32 = 0x401;

    fn build_actor_play_world(dir: &std::path::Path, bridge: &Phase2cBridge) -> World {
        use nvf_play::script::ScriptState;
        use nvf_play::script_draw::tests::{play_over, record, sub, top};
        use nvf_play::sim::SimState;

        fn cell_group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
            [
                &b"GRUP"[..],
                &((24 + body.len()) as u32).to_le_bytes(),
                &label,
                &kind.to_le_bytes(),
                &[0; 8],
                body,
            ]
            .concat()
        }

        let z = |s: &str| [s.as_bytes(), &[0]].concat();
        let aidt = |agg: u8, conf: u8| {
            let mut d = vec![agg, conf, 50, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            d.extend(0i32.to_le_bytes());
            sub(b"AIDT", d)
        };
        let mut female = vec![0; 24];
        female[0] = 1;
        let mut inherited = vec![0; 24];
        inherited[22] = 0x05; // Use Traits and Factions (fnv-game/tests/factions.rs).

        let carried = |item: u32| sub(b"CNTO", [item.to_le_bytes(), 1i32.to_le_bytes()].concat());
        let armor = |id, mask: u32| {
            record(
                b"ARMO",
                0,
                id,
                &[
                    sub(b"BMDT", [mask.to_le_bytes(), [0; 4]].concat()),
                    sub(b"DATA", vec![0; 12]),
                ],
            )
        };
        let npcs = [
            record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), aidt(0, 2)]),
            record(
                b"NPC_",
                0,
                0x202,
                &[sub(b"EDID", z("Outfitter")), carried(0x500), carried(0x501)],
            ),
            record(
                b"NPC_",
                0,
                SYNC_NPC_BASE,
                &[sub(b"EDID", z("SyncNpcBase")), aidt(1, 2)],
            ),
            record(
                b"NPC_",
                0,
                SYNC_BOONE_BASE,
                &[
                    sub(b"EDID", z("SyncBooneBase")), aidt(1, 3),
                    sub(b"CNAM", SYNC_CLASS.to_le_bytes().to_vec()),
                    sub(b"VTCK", SYNC_VOICE.to_le_bytes().to_vec()),
                ],
            ),
            record(b"NPC_", 0, SYNC_FORM_ONLY, &[aidt(1, 3)]),
            record(b"NPC_", 0, SYNC_FACE, &[
                sub(b"ACBS", female), sub(b"RNAM", SYNC_RACE.to_le_bytes().to_vec()),
            ]),
            record(b"NPC_", 0, SYNC_INHERITED, &[
                sub(b"ACBS", inherited), sub(b"TPLT", SYNC_FACE.to_le_bytes().to_vec()),
            ]),
        ]
        .concat();
        let cell = record(
            b"CELL",
            0,
            SYNC_CELL,
            &[sub(b"EDID", z("SyncActorCell"))],
        );
        let placed = |fid: u32, base: u32| {
            record(
                b"ACHR",
                0,
                fid,
                &[
                    sub(b"NAME", base.to_le_bytes().to_vec()),
                    sub(b"DATA", vec![0; 24]),
                ],
            )
        };
        let refs = [
            placed(SYNC_NPC_REF, SYNC_NPC_BASE),
            placed(SYNC_BOONE_REF, SYNC_BOONE_BASE),
        ]
        .concat();
        let children = cell_group(
            SYNC_CELL.to_le_bytes(),
            6,
            &cell_group(SYNC_CELL.to_le_bytes(), 9, &refs),
        );
        let groups = vec![
            top(b"ARMO", &[armor(0x500, 4), armor(0x501, 1)].concat()),
            top(b"NPC_", &npcs),
            top(b"RACE", &record(b"RACE", 0, SYNC_RACE, &[sub(b"EDID", z("SyncRace"))])),
            top(b"MISC", &record(b"MISC", 0, SYNC_ITEM, &[sub(b"EDID", z("SyncItem"))])),
            top(b"CREA", &record(b"CREA", 0, SYNC_CREATURE, &[aidt(1, 4)])),
            top(
                b"CELL",
                &cell_group(
                    0i32.to_le_bytes(),
                    2,
                    &cell_group(0i32.to_le_bytes(), 3, &[cell, children].concat()),
                ),
            ),
        ];

        let play = play_over(&groups);
        let mut world = World::new();
        world.init_resource::<Time>();
        world.insert_resource(bridge.clone());
        let index = fnv_world::WorldIndex::build(play.lo, play.schema);
        world.insert_resource(ScriptState::over_plugins_with(play.lo.plugins, |data| {
            // Move just the actor definition to simulate disagreement in both directions.
            let actor = data.actors.remove(&FormId(SYNC_FORM_ONLY)).unwrap();
            data.actors.insert(FormId(SYNC_ACTOR_ONLY), actor);
        }));
        world.insert_resource(SimState::new(play.lo, play.schema, &index));
        world.insert_resource(play);
        world.insert_resource(nvf_play::save::SaveConfig::with_dir(Some(dir.to_owned())));
        world.init_resource::<nvf_play::save::SaveHooks>();
        world.init_resource::<nvf_play::save::SaveWrites>();
        world.init_resource::<nvf_play::save::SaveLog>();
        world.init_resource::<Messages<nvf_play::save::SaveDone>>();
        world.init_resource::<Messages<AppExit>>();
        world
    }

    #[test]
    fn spawn_equipment_respects_legacy_refs_on_load() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_play::sim::SimState;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let old = FormId(WORLD_REF_ALIAS_BASE);
        let original = {
            let mut sim = world.resource_mut::<SimState>();
            let actor = sim.world.place(FormId(0x202), None, [0.0; 3], [0.0; 3], 1).unwrap();
            let mut save = sim.world.snapshot();
            let state = save.refs.remove(&actor).unwrap();
            save.refs.insert(old, state);
            save.deleted_created.insert(FormId(old.0 + 1), FormId(0x202));
            save.next_dynamic = old.0 + 2;
            let restored = fnv_sim::World::restore(sim.world.forms, sim.world.placed, &save).unwrap();
            std::mem::replace(&mut sim.world, restored)
        };
        world.run_system_once(sync_phase2c_world).unwrap();
        let owner = test_owner("sample", 1);
        assert_eq!(bridge.spawn_target(&owner, old.0), SpawnTarget::Live(old.0));
        assert_eq!(bridge.allocate_world_ref(0x202).unwrap(), old.0 + 2);
        assert_eq!(bridge.state.lock().unwrap().actor_key(old.0), Some(old.0));
        assert_eq!(bridge.resolve_world_ref(old.0), old.0);

        // Changing worlds forgets the old references without recycling aliases.
        world.resource_mut::<SimState>().world = original;
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_eq!(bridge.spawn_target(&owner, old.0), SpawnTarget::Invalid);
        assert_eq!(bridge.allocate_world_ref(0x202).unwrap(), old.0 + 3);
    }

    #[test]
    fn spawn_equipment_leaves_an_ordinary_actor_alone() {
        let bridge = Phase2cBridge::default();
        let owner = test_owner("sample", 1);
        let actor = SYNC_NPC_REF;
        assert_eq!(bridge.spawn_target(&owner, actor), SpawnTarget::Live(actor));
        assert!(bridge.state.lock().unwrap().spawned_refs.is_empty());
    }

    #[test]
    fn spawn_equipment_follows_the_owned_alias_once_on_a_guest() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_play::sim::SimState;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let mut host = fnv_codemod::Host::new(None, 777, std::time::Duration::ZERO).unwrap();
        host.set_phase2c_host(Arc::new(bridge.clone())).unwrap();
        std::fs::write(
            dir.path().join("codemod.toml"),
            r#"id = "outfitter"
name = "Equipment test"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Exercise equipment on a spawned NPC."
permissions = ["content.define", "game.write", "game.read"]
function-prefix = "Outfit_"
"#,
        )
        .unwrap();
        std::fs::write(
            dir.path().join("main.luau"),
            r#"
local ref = assert(content.spawn_world_ref({
    base = 0x202, cell = 0x300, position = { x = 0, y = 0, z = 0 },
    rotation = { x = 0, y = 0, z = 0 }, scale = 1,
})).ref_id
actors.unequip(ref, 0x500, true)
actors.equip(ref, 0x500, true)
actors.unequip(ref, 0x501, true)
assert(#actors.equipped(ref) == 0)
"#,
        )
        .unwrap();
        let package = fnv_codemod::Package::open(dir.path()).unwrap();
        world.resource_scope(|world, mut sim: Mut<SimState>| {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            nvf_play::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                host.load_package_in_game(&package, dir.path(), None, &mut rt.game)
                    .unwrap();
            });
        });
        let owner = host.scope_owner("outfitter", TierKind::Gameplay).unwrap();
        let alias = WORLD_REF_ALIAS_BASE;
        assert_eq!(bridge.spawn_target(&owner, alias), SpawnTarget::Pending(3));
        let other = test_owner("other", 1);
        assert_eq!(bridge.spawn_target(&other, alias), SpawnTarget::Invalid);
        let guest = FormId(0xFF80_0000);
        world
            .resource_mut::<SimState>()
            .world
            .number_created_from(guest.0);
        world.run_system_once(sync_phase2c_world).unwrap();
        for id in [alias, guest.0] {
            assert_eq!(bridge.spawn_target(&owner, id), SpawnTarget::Live(guest.0));
            assert_eq!(Phase2cHost::resolve_world_ref(&bridge, id), guest.0);
        }
        assert_eq!(bridge.spawn_target(&other, alias), SpawnTarget::Invalid);
        {
            let mut sim = world.resource_mut::<SimState>();
            assert_eq!(sim.world.equipment(guest).unwrap(), [FormId(0x500)]);
            sim.world.unequip(guest, FormId(0x500)).unwrap();
        }
        world.run_system_once(sync_phase2c_world).unwrap();
        let sim = world.resource::<SimState>();
        assert!(sim.world.equipment(guest).unwrap().is_empty());
        bridge.reset_for_new_session(sim.world.instance_id(), sim.world.legacy_spawn_ids());
        assert_eq!(bridge.spawn_target(&owner, alias), SpawnTarget::Invalid);
        assert_ne!(bridge.allocate_world_ref(0x202).unwrap(), alias);
        bridge.state.lock().unwrap().next_ref_id = WORLD_REF_ALIAS_END;
        assert!(bridge.allocate_world_ref(0x202).is_err());
    }

    fn save_and_read_body(world: &mut World, name: &str) -> nvf_play::save::SaveBody {
        nvf_play::save::save_now_for_exit(
            world,
            &nvf_play::save::SaveRequest {
                name: name.into(),
                kind: fnv_save::SaveKind::Manual,
            },
        )
        .unwrap();
        world.write_message(AppExit::Success);
        nvf_play::save::flush_on_exit(world);
        let path = world
            .resource::<nvf_play::save::SaveConfig>()
            .path_of(name)
            .unwrap();
        let plugins = nvf_play::save::plugin_list(&world.resource::<nvf_play::PlayWorld>().0);
        let (_header, body, _) = nvf_play::save::read_for_load(&path, &plugins).unwrap();
        body
    }

    #[test]
    fn face_donor_changes_appearance_and_keeps_the_clone_and_runtime_identity() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::{NpcDef, NpcItem};

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("sample", 1);
        let form_id = bridge
            .allocate_runtime_form("sample", "scout", RuntimeFormKind::Npc)
            .unwrap();
        let fid = FormId(form_id);
        let clone = Some(SYNC_BOONE_BASE);
        let donor = Some(SYNC_NPC_BASE);
        let forms = world.resource::<nvf_play::sim::SimState>().forms;
        assert_eq!(forms.bases[&FormId(SYNC_ITEM)].sig, *b"MISC");
        let script = world.resource::<nvf_play::script::ScriptState>();
        let data = &script.rt.as_ref().unwrap().game.data;
        assert_eq!(data.actors[&FormId(SYNC_CREATURE)].confidence, Some(4));
        for (token, clone_from, face_from, expected) in [
            (1, clone, None, clone),
            (2, None, None, clone),
            (3, None, Some(SYNC_CELL), None),
            (4, clone, Some(SYNC_CELL), clone),
            (5, clone, donor, donor),
            (6, None, None, None),
            (7, Some(SYNC_ITEM), donor, donor),
            (8, Some(SYNC_CREATURE), Some(SYNC_CELL), None),
            (9, Some(SYNC_FORM_ONLY), Some(SYNC_CELL), None),
            (10, Some(SYNC_ACTOR_ONLY), Some(SYNC_CELL), None),
        ] {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                owner: owner.clone(),
                token: HandleToken::new(token).unwrap(),
                form_id,
                spec: RuntimeFormSpec::Npc(NpcDef {
                    key: "scout".into(),
                    name: "Scout".into(),
                    clone_from,
                    face_from,
                    race: Some(123),
                    female: true,
                    level: 1,
                    health: None,
                    factions: vec![],
                    inventory: vec![NpcItem { item: SYNC_ITEM, count: 2, equip: false }],
                }),
            })]);
            world.run_system_once(sync_phase2c_world).unwrap();
            let script = world.resource::<nvf_play::script::ScriptState>();
            let data = &script.rt.as_ref().unwrap().game.data;
            assert_eq!(data.runtime_template_base(fid), expected);
            assert_eq!(data.name(fid), "Scout");
            let actor = data.runtime_actor(fid).unwrap();
            let base = forms.get(fid).unwrap();
            assert_eq!(base.sig, *b"NPC_");
            let BaseData::Actor(npc) = &base.data else { panic!("expected an NPC") };
            // The mod's items come on top of a matching clone's (the clone here has none).
            assert_eq!(npc.entries, [Entry::added(FormId(SYNC_ITEM), 2)]);
            if clone_from == clone {
                let template = data.runtime_actor(FormId(SYNC_BOONE_BASE)).unwrap();
                assert_eq!(actor.confidence, template.confidence);
            } else {
                assert_eq!(actor.confidence, None);
            }
            if face_from == donor {
                let source = data.runtime_actor(FormId(SYNC_NPC_BASE)).unwrap();
                assert_eq!((actor.race, actor.female), (source.race, source.female));
            } else {
                assert_eq!((actor.race, actor.female), (Some(FormId(123)), true));
            }
        }
    }

    #[test]
    fn spawned_donor_uses_resolved_traits_and_definition_factions() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::{NpcDef, NpcFactionRank};

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("sample", 1);
        let form_id = bridge.allocate_runtime_form("sample", "scout", RuntimeFormKind::Npc).unwrap();
        let faction = FormId(0x207);
        let mut first = None;
        for (token, clone_from, face_from, female) in [
            (1, SYNC_BOONE_BASE, SYNC_INHERITED, true),
            (3, SYNC_INHERITED, SYNC_CELL, true), // Missing donor falls back to the clone.
            (5, SYNC_INHERITED, SYNC_NPC_BASE, false),
            (7, SYNC_ITEM, SYNC_CELL, false), // No valid donor or fallback, still has factions.
        ] {
            let alias = bridge.allocate_world_ref(form_id).unwrap();
            bridge.apply_actions(&[
                Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                    owner: owner.clone(),
                    token: HandleToken::new(token).unwrap(),
                    form_id,
                    spec: RuntimeFormSpec::Npc(NpcDef {
                        key: "scout".into(), name: "Scout".into(),
                        clone_from: Some(clone_from), face_from: Some(face_from),
                        race: None, female: false, level: 1, health: None,
                        factions: vec![NpcFactionRank { faction: faction.0, rank: 3 }],
                        inventory: vec![],
                    }),
                }),
                Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                    owner: owner.clone(),
                    token: HandleToken::new(token + 1).unwrap(),
                    ref_id: alias,
                    spec: SpawnRefSpec {
                        base: form_id, cell: Some(SYNC_CELL), position: [0.0; 3],
                        rotation: [0.0; 3], scale: 1.0,
                    },
                }),
            ]);
            world.run_system_once(sync_phase2c_world).unwrap();
            let live = FormId(bridge.resolve_world_ref(alias));
            let original = *first.get_or_insert(live);
            world.resource_scope(|world, mut sim: Mut<nvf_play::sim::SimState>| {
                let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
                nvf_play::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                    let game = &mut rt.game;
                    assert!(game.world.is_transient_reference(live));
                    assert_eq!(game.world.peek(live).unwrap().base, FormId(form_id));
                    assert_eq!(game.actor_race(live), female.then_some(FormId(SYNC_RACE)));
                    assert_eq!(game.actor_female(live), female);
                    if clone_from == SYNC_BOONE_BASE {
                        use fnv_game::functions::{actor, Args, Ctx};
                        use fnv_script::vm::{ArgValue, Value};

                        let ctx = Ctx {
                            unit: "scout".into(), opcode: 0, on: Some(live), self_ref: None,
                            action_ref: None, quest: None, inst: None, in_condition: true,
                        };
                        let class = [ArgValue::Value(Value::Ref(SYNC_CLASS))];
                        let voice = [ArgValue::Value(Value::Ref(SYNC_VOICE))];
                        assert_eq!(actor::get_is_class(game, &ctx, &Args(&class)).unwrap(), Value::Num(1.0));
                        assert_eq!(actor::get_is_voice_type(game, &ctx, &Args(&voice)).unwrap(), Value::Num(1.0));
                    }
                    assert!(!game.data.runtime_actor(FormId(form_id)).unwrap().template_factions);
                    assert_eq!(fnv_game::functions::faction_rank(game, live, faction), 3);
                    assert_eq!(fnv_game::functions::factions_of(game, live), [faction]);
                    assert_eq!(game.actor_race(original), Some(FormId(SYNC_RACE)));
                    assert!(game.actor_female(original));
                    // The donor must not be sent to the renderer as AgeRace or SexChange.
                    assert!(game.extra.get(&live).is_none_or(|e| e.race.is_none() && e.female.is_none()));
                    if face_from == SYNC_NPC_BASE {
                        // BaseCopyFaceGenFrom takes the copied template's race but
                        // leaves each spawn's donor sex alone, even on a shared base.
                        game.face_from_base.insert(FormId(form_id), FormId(SYNC_INHERITED));
                        assert_eq!(game.actor_race(live), Some(FormId(SYNC_RACE)));
                        assert!(!game.actor_female(live));
                        assert!(game.actor_female(original));
                        game.face_from_base.remove(&FormId(form_id));
                    }
                });
            });
        }
    }

    /// A save keeps no face donor: after a load the references in it take race and sex from
    /// the mod's first definition again, also when the form was rebound to another FormID or
    /// the donor is another one now.
    #[test]
    fn saved_references_take_the_donor_of_the_first_definition_after_a_load() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::NpcDef;
        use nvf_play::{script::ScriptState, sim::SimState};

        fn in_game<R>(world: &mut World, f: impl FnOnce(&mut fnv_game::Game<'_>) -> R) -> R {
            world.resource_scope(|world, mut sim: Mut<SimState>| {
                let mut script = world.resource_mut::<ScriptState>();
                nvf_play::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| f(&mut rt.game))
            })
        }
        let looks = |world: &mut World, r: FormId| in_game(world, |g| (g.actor_race(r), g.actor_female(r)));
        let place = |world: &mut World, base: u32| {
            in_game(world, |g| g.create_at(FormId(base), Some(FormId(SYNC_CELL)), [0.0; 3], [0.0; 3]).unwrap())
        };
        let define = |world: &mut World, bridge: &Phase2cBridge, token: u64, form_id: u32, face_from: Option<u32>| {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                owner: test_owner("sample", 1),
                token: HandleToken::new(token).unwrap(),
                form_id,
                spec: RuntimeFormSpec::Npc(NpcDef {
                    key: "scout".into(), name: "Scout".into(),
                    clone_from: None, face_from,
                    race: None, female: false, level: 1, health: None,
                    factions: vec![], inventory: vec![],
                }),
            })]);
            world.run_system_once(sync_phase2c_world).unwrap();
        };
        let donors_look = (Some(FormId(SYNC_RACE)), true);
        let no_look = (None, false);

        // The donor before the save: the same female one as after it, then a male one.
        for (saved_donor, saved_look) in [(SYNC_INHERITED, donors_look), (SYNC_NPC_BASE, no_look)] {
            let dir = tempfile::tempdir().unwrap();
            let bridge = Phase2cBridge::default();
            let mut world = build_actor_play_world(dir.path(), &bridge);
            let saved_id = bridge.allocate_runtime_form("sample", "scout", RuntimeFormKind::Npc).unwrap();
            define(&mut world, &bridge, 1, saved_id, None);
            let plain = place(&mut world, saved_id);
            define(&mut world, &bridge, 2, saved_id, Some(saved_donor));
            let scout = place(&mut world, saved_id);
            assert_eq!(looks(&mut world, scout), saved_look);
            // Within a session a definition leaves the references made before it alone.
            define(&mut world, &bridge, 3, saved_id, Some(SYNC_INHERITED));
            assert_eq!(looks(&mut world, plain), no_look);
            assert_eq!(looks(&mut world, scout), saved_look);
            let section = bridge.export_runtime_forms_section().unwrap();
            let body = save_and_read_body(&mut world, "scout");

            // Another mod has the saved FormID now, so the load rebinds the scout's.
            let bridge = Phase2cBridge::default();
            let mut world = build_actor_play_world(dir.path(), &bridge);
            assert_eq!(bridge.allocate_runtime_form("other", "first", RuntimeFormKind::Misc).unwrap(), saved_id);
            let (rebind, tombstones) = bridge.plan_runtime_forms_restore(&section, &["sample".to_string()].into());
            let mut value = fnv_game::snapshot_serde::snapshot_to_value(&body.game).unwrap();
            fnv_save::rebind_runtime_forms_json(&mut value, &rebind, &tombstones);
            let snapshot = fnv_game::snapshot_serde::snapshot_from_value(value).unwrap();
            world.resource_scope(|world, mut sim: Mut<SimState>| {
                let mut script = world.resource_mut::<ScriptState>();
                script.rt.as_mut().unwrap().restore_save(&mut sim, snapshot).unwrap();
                bridge.reset_for_new_session(sim.world.instance_id(), sim.world.legacy_spawn_ids());
            });
            let live_id = bridge.allocate_runtime_form("sample", "scout", RuntimeFormKind::Npc).unwrap();
            assert_ne!(live_id, saved_id);
            in_game(&mut world, |g| {
                assert_eq!(g.world.peek(scout).unwrap().base, FormId(live_id));
                assert!(!g.loaded_cells.contains(&FormId(SYNC_CELL)), "the scout's cell is not loaded");
            });
            // Without the definition nothing supplies them.
            world.run_system_once(sync_phase2c_world).unwrap();
            assert_eq!(looks(&mut world, scout), no_look);

            define(&mut world, &bridge, 1, live_id, Some(SYNC_INHERITED));
            assert_eq!(looks(&mut world, scout), donors_look);
            // The renderer draws this one from the definition after a load as well.
            assert_eq!(looks(&mut world, plain), donors_look);
            // Only the first definition does this.
            define(&mut world, &bridge, 2, live_id, Some(SYNC_NPC_BASE));
            assert_eq!(looks(&mut world, scout), donors_look);
            let later = place(&mut world, live_id);
            assert_eq!(looks(&mut world, later), no_look);
        }
    }

    #[test]
    fn replacing_a_donor_npc_with_an_item_retires_its_actor_metadata() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::NpcDef;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("sample", 1);
        let form_id = bridge.allocate_runtime_form("sample", "scout", RuntimeFormKind::Npc).unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner: owner.clone(), token: HandleToken::new(1).unwrap(), form_id,
            spec: RuntimeFormSpec::Npc(NpcDef {
                key: "scout".into(), name: "Scout".into(),
                clone_from: None, face_from: Some(SYNC_NPC_BASE),
                race: None, female: false, level: 1, health: None,
                factions: vec![], inventory: vec![],
            }),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let data = world.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.data;
        assert!(data.runtime_actor(FormId(form_id)).is_some());
        assert_eq!(data.runtime_template_base(FormId(form_id)), Some(SYNC_NPC_BASE));
        let item = bridge.allocate_runtime_form("sample", "scout", RuntimeFormKind::Misc).unwrap();
        assert_eq!(item, form_id);
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner, token: HandleToken::new(2).unwrap(), form_id: item,
            spec: RuntimeFormSpec::Misc(fnv_codemod::phase2c::MiscDef {
                key: "scout".into(), name: "Token".into(), clone_from: None,
                model: None, value: None, weight: None,
            }),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let data = world.resource::<nvf_play::script::ScriptState>().rt.as_ref().unwrap().game.data;
        assert_eq!(data.sig(FormId(item)), Some(*b"MISC"));
        assert_eq!(data.runtime_template_base(FormId(item)), None);
        assert!(data.runtime_actor(FormId(item)).is_none());
    }

    /// A perk a mod registers with `define-perk` is a PERK in the game's data: the
    /// level-up list offers it from its least level, and it is taken as any perk. A
    /// second perk cloned from it starts from its values. Both go when the mod is
    /// retired (#6540).
    #[test]
    fn a_defined_perk_is_a_perk_of_the_game_and_goes_with_its_mod() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::PerkDef;
        use fnv_game::levelup::PerkSheet;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("mod-a", 1);
        let define = |key: &str, name: &str, clone_from: Option<u32>, min_level: u8, token: u64| {
            let form_id = bridge.allocate_runtime_form("mod-a", key, RuntimeFormKind::Perk).unwrap();
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                owner: owner.clone(),
                token: HandleToken::new(token).unwrap(),
                form_id,
                spec: RuntimeFormSpec::Perk(PerkDef {
                    key: key.to_owned(),
                    clone_from,
                    name: name.to_owned(),
                    description: format!("{name} in our own words."),
                    min_level,
                    ranks: 2,
                    playable: true,
                    extras: None,
                }),
            })]);
            FormId(form_id)
        };
        let first = define("night-shift", "Night Shift", None, 4, 1);
        world.run_system_once(sync_phase2c_world).unwrap();
        let second = define("day-shift", "Day Shift", Some(first.0), 6, 2);
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            let p = rt.game.data.perk(first).expect("the first perk is in the game's data");
            assert_eq!((p.name.as_str(), p.min_level, p.ranks, p.playable, p.is_trait, p.hidden), ("Night Shift", 4, 2, true, false, false));
            assert_eq!(p.description, "Night Shift in our own words.");
            assert_eq!(p.conditions, Some(Vec::new()), "no requirement of its own");
            let q = rt.game.data.perk(second).expect("the clone is in the game's data");
            assert_eq!((q.name.as_str(), q.min_level, q.ranks), ("Day Shift", 6, 2));
            assert_eq!(rt.game.data.sig(first), Some(*b"PERK"));
            assert!(!PerkSheet::of_player(&mut rt.game, 3).can_take(first));
            let sheet = PerkSheet::of_player(&mut rt.game, 4);
            assert!(sheet.can_take(first) && sheet.perks.contains(&second) && !sheet.can_take(second));
            assert_eq!(fnv_game::perks::gain_rank(&mut rt.game, first), 1);
        }
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
        let rt = script.rt.as_mut().unwrap();
        assert!(!rt.game.data.is_perk(first) && !rt.game.data.is_perk(second));
        assert!(!PerkSheet::of_player(&mut rt.game, 10).perks.contains(&second));
    }

    /// Code Mods 0.4's perk extras (#6540): the picture and the requirements are the
    /// perk's own (they replace a cloned perk's requirements), and a perk marked "only in
    /// co-op" is offered at a level-up only in a co-op game.
    #[test]
    fn a_defined_perks_picture_requirements_and_coop_only_reach_the_game() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::{PerkDef, PerkExtras};
        use fnv_game::actor_values::CHARISMA;
        use fnv_game::levelup::PerkSheet;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("mod-a", 1);
        let define = |key: &str, clone_from: Option<u32>, extras: Option<PerkExtras>, token: u64| {
            let form_id = bridge.allocate_runtime_form("mod-a", key, RuntimeFormKind::Perk).unwrap();
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                owner: owner.clone(),
                token: HandleToken::new(token).unwrap(),
                form_id,
                spec: RuntimeFormSpec::Perk(PerkDef {
                    key: key.to_owned(),
                    clone_from,
                    name: key.to_owned(),
                    description: String::new(),
                    min_level: 2,
                    ranks: 1,
                    playable: true,
                    extras,
                }),
            })]);
            FormId(form_id)
        };
        let icon = r"interface\icons\ours\medic.dds";
        // Charisma no player has: the requirement is what keeps the perk from being taken.
        let medic = define("medic", None, Some(PerkExtras { icon: Some(icon.into()), requirements: vec![(CHARISMA, 11.0)], coop_only: true }), 1);
        world.run_system_once(sync_phase2c_world).unwrap();
        // A clone with extras that name no requirement: the source's requirement is gone,
        // its picture is kept.
        let open = define("open", Some(medic.0), Some(PerkExtras::default()), 2);
        // A 0.2 clone (no extras): everything of the source's is kept.
        let same = define("same", Some(medic.0), None, 3);
        world.run_system_once(sync_phase2c_world).unwrap();

        let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
        let rt = script.rt.as_mut().unwrap();
        let data = rt.game.data;
        let p = data.perk(medic).unwrap();
        assert_eq!(p.icon.as_deref(), Some(icon));
        assert_eq!(p.conditions, Some(vec![fnv_game::cond::Condition::permanent_value_at_least(CHARISMA, 11.0)]));
        assert_eq!(data.perk(open).unwrap().conditions, Some(Vec::new()));
        assert_eq!(data.perk(open).unwrap().icon.as_deref(), Some(icon));
        assert_eq!(data.perk(same).unwrap().conditions, p.conditions);
        assert!(data.perk_coop_only(medic) && !data.perk_coop_only(open) && !data.perk_coop_only(same));

        // Out of a co-op game the co-op perk is not on the list at all.
        rt.game.coop_session = false;
        let sheet = PerkSheet::of_player(&mut rt.game, 10);
        assert!(!sheet.perks.contains(&medic) && sheet.can_take(open));
        assert!(sheet.perks.contains(&same) && !sheet.can_take(same), "listed, its requirement unmet");
        // In one it is listed, and its requirement still decides.
        rt.game.coop_session = true;
        let sheet = PerkSheet::of_player(&mut rt.game, 10);
        assert!(sheet.perks.contains(&medic) && !sheet.can_take(medic));
        rt.game.coop_session = false;
    }

    /// `coop-revive-v04.set-revive-item` (#9740): one claim per mod, the last mod in load
    /// order wins, `none` takes a claim back, and a claim goes with its mod and with the
    /// session. `downed-peers` answers what the co-op side last told the bridge.
    #[test]
    fn revive_item_claims_follow_load_order_and_go_with_their_mod() {
        let bridge = Phase2cBridge::default();
        let (first, last) = (test_owner("mod-a", 1), test_owner("mod-b", 1));
        let claim = |owner: &OwnerScope, load_ordinal: usize, item: Option<u32>| {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetReviveItem { owner: owner.clone(), load_ordinal, item })]);
        };
        let retire = |owner: &OwnerScope| {
            bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
                owner: owner.clone(),
                reason: RetireReason::Unload,
                targets: Vec::new(),
                released: Vec::new(),
            })]);
        };
        assert_eq!(bridge.revive_item_claim(), None);
        claim(&last, 1, Some(0x20));
        claim(&first, 0, Some(0x10));
        assert_eq!(bridge.revive_item_claim(), Some(FormId(0x20)), "the later mod's");
        claim(&last, 1, Some(0x21));
        assert_eq!(bridge.revive_item_claim(), Some(FormId(0x21)), "a mod's new claim replaces its old one");
        claim(&last, 1, None);
        assert_eq!(bridge.revive_item_claim(), Some(FormId(0x10)));
        claim(&last, 1, Some(0x20));
        retire(&last);
        assert_eq!(bridge.revive_item_claim(), Some(FormId(0x10)), "a retired mod's claim is gone");
        bridge.reset_for_new_session(1, []);
        assert_eq!(bridge.revive_item_claim(), None);

        assert!(bridge.coop_downed_peers().is_empty());
        bridge.set_coop_downed_peers(vec![2, 3]);
        assert_eq!(bridge.coop_downed_peers(), vec![2, 3]);
        bridge.reset_for_new_session(2, []);
        assert!(bridge.coop_downed_peers().is_empty());
    }

    /// `second-action-v04` (#9732): one claim per mod, for one reference; where two mods
    /// claim one reference the later in load order wins; a claim goes with its mod and
    /// with the session.
    #[test]
    fn second_action_claims_are_per_reference_and_go_with_their_mod() {
        use fnv_codemod::phase2c::SecondActionClaim;
        let bridge = Phase2cBridge::default();
        let (first, last) = (test_owner("mod-a", 1), test_owner("mod-b", 1));
        let claim = |owner: &OwnerScope, load_ordinal: usize, claim: Option<(u32, &str, Option<&str>)>| {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetSecondAction {
                owner: owner.clone(),
                load_ordinal,
                claim: claim.map(|(target, word, activate)| SecondActionClaim { target, word: word.into(), activate_word: activate.map(str::to_owned) }),
            })]);
        };
        assert_eq!(bridge.second_action_for(0x501), None);
        claim(&first, 0, Some((0x501, "Light fire", Some("Craft"))));
        let got = bridge.second_action_for(0x501).unwrap();
        assert_eq!((got.mod_id.as_str(), got.word.as_str(), got.activate_word.as_deref()), ("mod-a", "Light fire", Some("Craft")));
        assert_eq!(bridge.second_action_for(0x502), None, "another reference has none");
        // One a mod spawned: the crosshair has the world's id, the mod the bridge's.
        let alias = WORLD_REF_ALIAS_BASE + 1;
        bridge.state.lock().unwrap().world_to_bridge.insert(0xFF00_0801, alias);
        claim(&last, 1, Some((alias, "Kick over", None)));
        let got = bridge.second_action_for(0xFF00_0801).unwrap();
        assert_eq!((got.mod_id.as_str(), got.target), ("mod-b", alias), "told by the id it claimed");
        claim(&last, 1, Some((0x501, "Kick over", None)));
        assert_eq!(bridge.second_action_for(0x501).unwrap().mod_id, "mod-b", "the later mod's");
        // A mod's new claim replaces its old one.
        claim(&last, 1, Some((0x502, "Kick over", None)));
        assert_eq!(bridge.second_action_for(0x501).unwrap().mod_id, "mod-a");
        assert_eq!(bridge.second_action_for(0x502).unwrap().mod_id, "mod-b");
        claim(&last, 1, None);
        assert_eq!(bridge.second_action_for(0x502), None);
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: first.clone(),
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        assert_eq!(bridge.second_action_for(0x501), None, "a retired mod's claim is gone");
        claim(&first, 0, Some((0x501, "Light fire", None)));
        bridge.reset_for_new_session(1, []);
        assert_eq!(bridge.second_action_for(0x501), None);
    }

    /// `split-premades-v04` (#9735): premades come in the order registered, the same name
    /// again replaces the first, no more than the most are kept, they reach the game on
    /// the next sync, and they go with their mod.
    #[test]
    fn registered_premades_reach_the_game_and_go_with_their_mod() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::split_premade::{Premade, MAX_PREMADES};
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let (a, b) = (test_owner("mod-a", 1), test_owner("mod-b", 1));
        let premade = |name: &str, luck: i32| Premade { name: name.into(), special: [5, 5, 5, 5, 5, 5, luck], tags: [32, 33, 34], trait_edid: None };
        let register = |owner: &OwnerScope, p: Premade| {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::RegisterPremade { owner: owner.clone(), premade: p })]);
        };
        let in_game = |world: &mut World| -> Vec<(String, i32)> {
            world.run_system_once(sync_phase2c_world).unwrap();
            let script = world.resource::<nvf_play::script::ScriptState>();
            script.rt.as_ref().unwrap().game.split_premades.iter().map(|p| (p.name.clone(), p.special[6])).collect()
        };
        assert!(in_game(&mut world).is_empty(), "no mod registered any");
        register(&a, premade("One", 10));
        register(&b, premade("Two", 10));
        register(&a, premade("one", 9));
        assert_eq!(in_game(&mut world), [("Two".to_string(), 10), ("one".to_string(), 9)], "the same name again replaces the first");
        for n in 0..MAX_PREMADES {
            register(&b, premade(&format!("Extra {n}"), 10));
        }
        assert_eq!(in_game(&mut world).len(), MAX_PREMADES);
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: b,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        assert_eq!(in_game(&mut world), [("one".to_string(), 9)], "a retired mod's premades are gone");
    }

    /// `actor-control-v04` (#7405): an actor a mod holds down is let go when that mod is
    /// retired or lets go, unless another mod still holds it; a mod holds no more than
    /// the most.
    #[test]
    fn a_held_down_actor_is_let_go_when_its_holder_is_retired() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let (a, b) = (test_owner("mod-a", 1), test_owner("mod-b", 1));
        let player = FormId::PLAYER_REF;
        let hold = |owner: &OwnerScope, held: bool| {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetHeldDown { owner: owner.clone(), actor: player.0, held })]);
        };
        let retire = |owner: &OwnerScope| {
            bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
                owner: owner.clone(),
                reason: RetireReason::Unload,
                targets: Vec::new(),
                released: Vec::new(),
            })]);
        };
        let held = |world: &mut World| -> bool {
            world.run_system_once(sync_phase2c_world).unwrap();
            let script = world.resource::<nvf_play::script::ScriptState>();
            script.rt.as_ref().unwrap().game.is_out_cold(player)
        };
        hold(&a, true);
        hold(&b, true);
        assert!(held(&mut world));
        hold(&b, false);
        assert!(held(&mut world), "one mod cannot end another's hold");
        hold(&b, true);
        retire(&a);
        assert!(held(&mut world), "another mod still holds it");
        world.resource_mut::<nvf_play::script::ScriptState>().rt.as_mut().unwrap().game.extra.remove(&player);
        assert!(held(&mut world), "the actor's state was dropped: held again");
        retire(&b);
        assert!(!held(&mut world), "its last holder is gone: let go");
        for n in 0..fnv_codemod::phase2c::MAX_HELD_DOWN_PER_MOD as u32 {
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetHeldDown { owner: a.clone(), actor: 0x9000 + n, held: true })]);
        }
        hold(&a, true);
        assert!(!held(&mut world), "one more than a mod may hold");
    }

    #[test]
    fn sync_phase2c_world_nonpersistent_av_and_multi_owner_companions_across_save_restore() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::actor_values::{AGGRESSION, CONFIDENCE};
        use fnv_game::functions::{actor_value, inspect_actor_value_base};

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);

        let npc = FormId(SYNC_NPC_REF);
        let boone = FormId(SYNC_BOONE_REF);

        // Boone is a persistent vanilla companion.
        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.game.extra.entry(boone).or_default().teammate = true;
            assert!(rt.game.is_teammate(boone));
            assert!(!rt.game.is_teammate(npc));
        }

        let owner_a = test_owner("mod-a", 1);
        let owner_b = test_owner("mod-b", 1);
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner_a.clone(),
                actor: SYNC_NPC_REF,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner_b.clone(),
                actor: SYNC_NPC_REF,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner_a.clone(),
                actor: SYNC_BOONE_REF,
                enabled: true,
            }),
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: owner_a.clone(),
                load_ordinal: 0,
                actor: SYNC_NPC_REF,
                name: LayerName::new("agg-base").unwrap(),
                priority: 0,
                weight: 1.0,
                mode: BlendMode::Override,
                value: 0,
            }),
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: owner_b.clone(),
                load_ordinal: 1,
                actor: SYNC_NPC_REF,
                name: LayerName::new("agg-delta").unwrap(),
                priority: 1,
                weight: 1.0,
                mode: BlendMode::Add,
                value: 2,
            }),
            Phase2cAction::Command(Phase2cCommand::SetConfidenceLayer {
                owner: owner_a.clone(),
                load_ordinal: 0,
                actor: SYNC_NPC_REF,
                name: LayerName::new("conf-brave").unwrap(),
                priority: 0,
                weight: 1.0,
                mode: BlendMode::Override,
                value: 4,
            }),
        ]);
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert!(!rt.game.extra.get(&npc).is_some_and(|e| e.teammate));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 2.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 4.0);
            assert_eq!(inspect_actor_value_base(&rt.game, npc, AGGRESSION).unwrap(), 1.0);
        }

        let all_active = save_and_read_body(&mut world, "both-mods-active");
        assert!(all_active.game.extra[&boone].teammate);
        assert!(!all_active.game.extra.get(&npc).is_some_and(|extra| {
            extra.teammate || extra.actor_values.contains_key(&AGGRESSION)
                || extra.actor_values.contains_key(&CONFIDENCE)
        }));

        // Retire mod-a while mod-b stays active: companion ownership on NPC survives via mod-b,
        // Boone stays vanilla teammate, Aggression recomposes to 3, Confidence restores to 2.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner_a,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert!(rt.game.extra[&boone].teammate);
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 3.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        }

        // Save while mod-b is still active, then later vanilla SetActorValue sets Aggression = 2.
        let body_while_mod_active = save_and_read_body(&mut world, "while-mod-active");

        // Replace mod-b's layer with Add(+1) and run a persistent vanilla SetActorValue Aggression 2
        // -> live reads clamp(2 + 1) = 3, and save without mods preserves the vanilla 2.
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
            owner: owner_b.clone(),
            load_ordinal: 1,
            actor: SYNC_NPC_REF,
            name: LayerName::new("agg-delta").unwrap(),
            priority: 1,
            weight: 1.0,
            mode: BlendMode::Add,
            value: 1,
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.game
                .run_query(
                    "Begin Function { }\nSetActorValue Aggression 2\nEnd\n",
                    fnv_game::game::RunCtx {
                        self_ref: Some(npc),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 3.0);
        }
        let body_after_vanilla_edit = save_and_read_body(&mut world, "after-vanilla-edit");

        // Retiring the last owner (mod-b) removes mod-only companion and clears mod AV layers.
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner_b,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 2.0);
        }

        // Read both saves in a detached Game fixture without starting a mod host.
        let clean_bridge = Phase2cBridge::default();
        let mut clean = build_actor_play_world(dir.path(), &clean_bridge);
        clean.resource_scope(|world, mut sim: Mut<nvf_play::sim::SimState>| {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.restore_save(&mut sim, body_while_mod_active.game).unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);

            rt.restore_save(&mut sim, body_after_vanilla_edit.game).unwrap();
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 2.0);
        });
    }

    #[test]
    fn sync_phase2c_retires_companion_owners_on_death_and_creator_retirement() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::actor_values::AGGRESSION;
        use fnv_game::functions::actor_value;

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let a = test_owner("mod-a", 1);
        let b = test_owner("mod-b", 1);
        let token = HandleToken::new(1).unwrap();
        let alias = bridge.allocate_world_ref(SYNC_NPC_BASE).unwrap();
        let register = |owner: &OwnerScope, actor| {
            Phase2cAction::Command(Phase2cCommand::SetCompanion {
                owner: owner.clone(),
                actor,
                enabled: true,
            })
        };
        let layer = |actor, value| {
            Phase2cAction::Command(Phase2cCommand::SetAggressionLayer {
                owner: b.clone(),
                load_ordinal: 1,
                actor,
                name: LayerName::new("rage").unwrap(),
                priority: 0,
                weight: 1.0,
                mode: BlendMode::Override,
                value,
            })
        };
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner: a.clone(),
                token,
                ref_id: alias,
                spec: SpawnRefSpec {
                    base: SYNC_NPC_BASE,
                    cell: Some(SYNC_CELL),
                    position: [0.0; 3],
                    rotation: [0.0; 3],
                    scale: 1.0,
                },
            }),
            register(&a, alias),
            register(&b, alias),
            register(&b, SYNC_NPC_REF),
            layer(alias, 3),
        ]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let live = FormId(bridge.resolve_world_ref(alias));
        assert_ne!(live.0, alias);
        let assert_actor = |world: &mut World, check: fn(&mut fnv_game::Game<'_>, FormId)| {
            world.resource_scope(|world, mut sim: Mut<nvf_play::sim::SimState>| {
                let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
                nvf_play::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                    check(&mut rt.game, live);
                });
            });
        };
        assert_actor(&mut world, |game, live| {
            assert!(game.world.is_transient_reference(live));
            assert!(game.has_teammate_flag(live));
            assert_eq!(actor_value(game, live, AGGRESSION).unwrap(), 3.0);
            assert!(game.kill(live, None));
            assert!(game.is_dead(live));
            assert!(!game.has_teammate_flag(live));
            assert!(!game.has_companion_wheel(live));
            game.resurrect(live, false);
            assert!(!game.is_dead(live));
        });
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_actor(&mut world, |game, live| {
            assert!(!game.has_teammate_flag(live));
            assert_eq!(actor_value(game, live, AGGRESSION).unwrap(), 3.0);
        });
        bridge.apply_actions(&[register(&b, alias)]);
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_actor(&mut world, |game, live| assert!(game.has_teammate_flag(live)));

        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner: a,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        // The creator's retirement removes this target, including the peer's pending write.
        bridge.apply_actions(&[register(&b, alias), register(&b, live.0), layer(live.0, 2)]);
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_actor(&mut world, |game, live| {
            assert!(!game.world.peek(live).unwrap().enabled());
            assert!(!game.has_teammate_flag(live));
            assert!(!game.codemod_av_layers.contains_key(&(live, AGGRESSION)));
            assert!(game.is_teammate(FormId(SYNC_NPC_REF)));
            let save = game.checked_snapshot().unwrap();
            assert!(!save.sim.refs.contains_key(&live));
            assert!(!save.extra.contains_key(&live));
        });
    }

    #[test]
    fn luau_v02_codemod_live_disable_and_detached_restore_vanilla_state() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::actor_values::{AGGRESSION, CONFIDENCE};
        use fnv_game::functions::{actor_value, inspect_actor_value_base};

        let dir = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(dir.path());
        let mod_dir = home.root.join("codemods").join("ai-owner-luau");
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::write(
            mod_dir.join("main.luau"),
            format!(
                "assert(ai_patrols.set_companion({SYNC_NPC_REF}, true))\n\
                 assert(ai_patrols.set_companion({SYNC_BOONE_REF}, true))\n\
                 assert(ai_patrols.set_aggression({{ name = \"rage\", priority = 10, weight = 1.0, mode = \"override\" }}, {SYNC_NPC_REF}, 3))\n\
                 assert(ai_patrols.set_confidence({{ name = \"fearless\", priority = 10, weight = 1.0, mode = \"override\" }}, {SYNC_NPC_REF}, 4))\n"
            ),
        )
        .unwrap();
        std::fs::write(
            mod_dir.join("codemod.toml"),
            r#"id = "ai-owner-luau"
name = "AI Owner Luau"
version = "0.2.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Verifies safe ownership for aggression, confidence, and companions."
permissions = ["ai.control"]
function-prefix = "AiOwn_"
"#,
        )
        .unwrap();

        let bridge = Phase2cBridge::default();
        let mut launch = crate::codemods::Launch::discover(
            Some(&home),
            Arc::new(fnv_vfs::Vfs::open(&home.root, &[]).unwrap()),
            &[],
            None,
        )
        .unwrap();
        launch.set_phase2c_bridge(bridge.clone());
        launch.set_enabled("ai-owner-luau", Some("ai.control")).unwrap();

        let mut world = build_actor_play_world(dir.path(), &bridge);
        world.insert_resource(launch);

        let npc = FormId(SYNC_NPC_REF);
        let boone = FormId(SYNC_BOONE_REF);
        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.game.extra.entry(boone).or_default().teammate = true;
        }
        assert!(crate::codemods::sync_live_session(&mut world));
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 3.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 4.0);
            assert_eq!(inspect_actor_value_base(&rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(inspect_actor_value_base(&rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        }

        // Save while the Luau mod owns the overrides.
        let saved_with_mod = save_and_read_body(&mut world, "luau-mod-active");

        // Live-disable the mod via settings + `sync_live_session`: everything reverts cleanly.
        world
            .resource_mut::<crate::codemods::Launch>()
            .set_enabled("ai-owner-luau", None)
            .unwrap();
        assert!(crate::codemods::sync_live_session(&mut world));
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        }

        // Read the save in a detached Game fixture without starting a mod host.
        let mut clean = build_actor_play_world(dir.path(), &Phase2cBridge::default());
        clean.resource_scope(|world, mut sim: Mut<nvf_play::sim::SimState>| {
            let mut script = world.resource_mut::<nvf_play::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.restore_save(&mut sim, saved_with_mod.game).unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        });
    }

    /// An NPC a mod defines from another actor carries that actor's things and the mod's
    /// own; one with no list of its own, the cloned actor's alone (#11013).
    #[test]
    fn a_cloned_npc_carries_the_mods_items_on_top_of_the_cloned_actors() {
        use fnv_codemod::phase2c::{NpcDef, NpcItem};
        let (source, clothes, rifle, ammo) = (FormId(0x0001_5001), FormId(0x0001_5002), FormId(CODEMOD_RUNTIME_FORM_BASE + 1), FormId(0x0001_5003));
        let mut forms = fnv_sim::FormStore::default();
        forms.bases.insert(source, BaseForm {
            id: source,
            sig: *b"NPC_",
            edid: None,
            name: None,
            script: None,
            prompt: None,
            voice_filter: false,
            data: BaseData::Actor(fnv_sim::forms::ActorBase { entries: vec![Entry::new(clothes, 1)], attributes: None }),
        });
        let npc = |clone_from: Option<FormId>, inventory: &[(FormId, u32)]| {
            let spec = RuntimeFormSpec::Npc(NpcDef {
                key: "scout".into(),
                clone_from: clone_from.map(|f| f.0),
                face_from: None,
                name: "Scout".into(),
                race: None,
                female: false,
                level: 1,
                health: None,
                factions: Vec::new(),
                inventory: inventory.iter().map(|&(item, count)| NpcItem { item: item.0, count, equip: false }).collect(),
            });
            match build_base_form(&forms, FormId(CODEMOD_RUNTIME_FORM_BASE), &spec).data {
                BaseData::Actor(a) => {
                    assert!(a.entries.iter().all(|e| e.added == (e.item != clothes)), "the mod's own are marked, the cloned actor's are not");
                    a.entries.iter().map(|e| (e.item, e.count as u32)).collect::<Vec<_>>()
                }
                _ => panic!("not an actor"),
            }
        };
        let own = [(rifle, 1), (ammo, 40)];
        assert_eq!(npc(Some(source), &own), [(clothes, 1), (rifle, 1), (ammo, 40)]);
        assert_eq!(npc(Some(source), &[]), [(clothes, 1)]);
        assert_eq!(npc(None, &own), own);
    }
}
