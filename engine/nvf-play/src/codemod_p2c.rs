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
    ActivatorTarget, AiOrderSpec, ContainerRules, DialogueCheck, DialogueChoice, DialogueResponse, DialogueTarget,
    EncounterSpawnerSpec, EquipmentChange, FormLayerPatch, Phase2cAction, Phase2cCommand, Phase2cHost,
    RuntimeFormKind, RuntimeFormSpec, SpawnRefSpec, SpawnTarget, CODEMOD_RUNTIME_FORM_BASE,
    CODEMOD_RUNTIME_FORM_END,
};
use fnv_codemod::ScopeEvent;
use fnv_save::{RuntimeFormBinding, RuntimeFormsSection};
use fnv_sim::forms::{BaseData, BaseForm, Entry, Item, ItemKind, LeveledEntry, RuntimeLook};
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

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

/// A code mod's item as it asked to be drawn, for `nvforever`'s `codemod_weapons.rs`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinedLook {
    pub form_id: u32,
    pub mod_id: String,
    pub key: String,
    /// A weapon: it gets an entry of its own in the renderer's weapon table.
    pub weapon: bool,
    pub clone_from: Option<u32>,
    /// `assets/...` of the mod, `meshes\...` of the game, or `procedural:...`.
    pub model: Option<String>,
    /// `assets/*.png` or `assets/*.dds` of the mod.
    pub icon: Option<String>,
}

/// The files the renderer found for a [`DefinedLook`]; without one the item looks as what
/// it was cloned from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedLook {
    /// The own model as an archive path.
    pub model: Option<String>,
    /// The own picture, as a path under `textures\`.
    pub icon: Option<String>,
}

/// Most (actor, weapon) pairs `set-held-shown` hides at a time [design].
const MAX_HELD_HIDDEN: usize = 1024;
const MAX_CONTAINER_RULES: usize = 1024;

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
    mouth: crate::codemod_mouth::MouthTrack,
    lip: Option<fnv_voice::Lip>,
    /// Tells this line's sound from the actor's other ones ([`CodemodVoiceSound`]).
    serial: u64,
}

impl ActiveCodemodVoice {
    /// The mouth now: from the line's `.lip` file if present, otherwise its letters
    /// shaped by how loud the sound is.
    pub fn mouth(&self) -> crate::codemod_mouth::Mouth {
        if self.elapsed >= self.duration {
            return Default::default();
        }
        if let Some(lip) = &self.lip {
            return lip
                .sample(f64::from(self.elapsed))
                .map(|frame| {
                    let mut mouth = [0.0; fnv_voice::lip::PHONEMES];
                    mouth.copy_from_slice(&frame[..fnv_voice::lip::PHONEMES]);
                    mouth
                })
                .unwrap_or_default();
        }
        let mut mouth = self.mouth.at(self.elapsed);
        if !self.envelope.is_empty() {
            let open = crate::codemod_mouth::opening(&self.envelope, self.elapsed, self.duration);
            mouth.iter_mut().for_each(|x| *x *= open);
        }
        mouth
    }

    /// How far the sound opens the jaw; 0 for a line without one.
    pub fn jaw_open(&self) -> f32 {
        if self.duration <= 0.0 || self.elapsed >= self.duration || self.envelope.is_empty() {
            return 0.0;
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
    spec: SpawnRefSpec,
    pending_equipment: Vec<EquipmentChange>,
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
    // Active allocations plus only this load's parked dependencies.
    occupied_forms: BTreeSet<u32>,
    next_ref_id: u32,
    world_instance: Option<u64>,
    next_av_write: u64,
    /// Durable `(mod_id, content_key) -> form_id` bindings (persisted in `runtime_forms_v1`).
    bindings: BTreeMap<(String, String), u32>,
    /// The numbers this load keeps for a mod that is off, given back if it is switched on.
    parked_forms: BTreeMap<(String, String), u32>,
    binding_meta: BTreeMap<u32, (String, String, RuntimeFormKind, String, Option<u32>)>,
    /// Active runtime form definitions.
    runtime_forms: BTreeMap<u32, RuntimeFormRecord>,
    /// Active spawned world refs.
    spawned_refs: BTreeMap<u32, SpawnedRefRecord>,
    /// Mapping from bridge-allocated ref IDs ([`WORLD_REF_ALIAS_BASE`] and up) to actual `World::place` ref IDs.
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
    dirty_leveled_add: Vec<LeveledInjectionRecord>,
    dirty_leveled_remove: Vec<(u64, bool)>,
    /// Active AI orders & pending updates to push into `fnv_ai::Ai`.
    ai_orders: BTreeMap<u32, AiOrderRecord>,
    pending_ai_set: Vec<(u32, u64, AiOrderSpec)>,
    pending_ai_clear: Vec<u32>,
    /// Companion registrations owned by mods (`actor -> active owners`).
    companion_owners: BTreeMap<u32, BTreeSet<OwnerScope>>,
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
    voice_serial: u64,
    /// Lines cut short since [`stop_ended_voices`] last looked.
    ended_voices: Vec<u64>,
    /// Own pictures of runtime items (`item-looks.set-item-icon`), by form.
    item_icons: BTreeMap<u32, String>,
    /// Counts the changes of what [`Phase2cBridge::defined_looks`] gives.
    looks_epoch: u64,
    /// The files found for them, as the renderer told.
    resolved_looks: BTreeMap<u32, ResolvedLook>,
    /// (actor, weapon) whose held model a mod hides (`item-looks.set-held-shown`).
    held_hidden: BTreeSet<(u32, u32)>,
    /// What the player may put into a mod's container (`container-rules.set-rules`): its base
    /// form and the rules, by reference.
    container_rules: BTreeMap<u32, (u32, Arc<ContainerRules>)>,
    /// Visual generation counter so `codemod_content.rs` knows when visuals/swaps changed.
    visual_epoch: u64,
}

/// The numbers a mod gets for its spawned references before the world has made them. Lookups
/// take an alias and a live number alike, so no live one may be in this range: the world numbers
/// what it creates from `0xFF00_0000`, a co-op guest's from `0xFF80_0000`, more than six million
/// below. Script sounds start at the end (`0xFFF0_0000`). Never saved and never sent.
const WORLD_REF_ALIAS_BASE: u32 = 0xFFE0_0000;
const WORLD_REF_ALIAS_END: u32 = 0xFFF0_0000;

impl Phase2cState {
    fn ensure_allocators(&mut self) {
        if self.next_form_id < CODEMOD_RUNTIME_FORM_BASE {
            self.next_form_id = CODEMOD_RUNTIME_FORM_BASE;
        }
        if self.next_ref_id < WORLD_REF_ALIAS_BASE {
            self.next_ref_id = WORLD_REF_ALIAS_BASE;
        }
    }

    fn free_form(&mut self) -> Option<u32> {
        self.ensure_allocators();
        while self.next_form_id < CODEMOD_RUNTIME_FORM_END {
            let id = self.next_form_id;
            self.next_form_id += 1;
            if self.occupied_forms.insert(id) {
                return Some(id);
            }
        }
        None
    }

    fn actor_key(&self, id: u32) -> Option<u32> {
        self.bridge_to_world.get(&id).copied().or_else(|| {
            let alias = (WORLD_REF_ALIAS_BASE..WORLD_REF_ALIAS_END).contains(&id);
            (!alias || self.spawned_refs.contains_key(&id)).then_some(id)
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
        self.clear_actor_target(id);
        if self.ai_orders.remove(&id).is_some() {
            self.pending_ai_clear.push(id);
        }
        self.pending_ai_set.retain(|(actor, _, _)| *actor != id);
        self.container_rules.remove(&id);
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

    /// The runtime form `form_id` goes, and all that was said of it.
    fn drop_runtime_form(&mut self, form_id: u32) {
        self.runtime_forms.remove(&form_id);
        self.removed_forms.insert(form_id);
        self.dirty_forms.remove(&form_id);
        self.item_icons.remove(&form_id);
        self.resolved_looks.remove(&form_id);
        self.held_hidden.retain(|&(_, weapon)| weapon != form_id);
        self.container_rules.retain(|_, (base, _)| *base != form_id);
        self.looks_epoch = self.looks_epoch.wrapping_add(1);
    }

    /// Whether `owner` defined the runtime form `form_id` and still has it.
    fn owns_form(&self, owner: &OwnerScope, form_id: u32) -> bool {
        self.runtime_forms.get(&form_id).is_some_and(|r| &r.owner == owner)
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
            self.drop_runtime_form(id);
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
            self.drop_runtime_form(form_id);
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

/// Shared engine bridge for Code Mods 0.2 Phase 2C.
#[derive(Resource, Clone, Default)]
pub struct Phase2cBridge {
    state: Arc<Mutex<Phase2cState>>,
}

impl Phase2cBridge {
    /// Reset per-world runtime overlays and pending queues on save load or new game while
    /// preserving durable `(mod_id, content_key) -> form_id` bindings.
    pub(crate) fn reset_for_new_session(&self, world_instance: u64) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        Self::reset_world_state(&mut st, world_instance);
    }

    fn reset_world_state(st: &mut Phase2cState, world_instance: u64) {
        st.world_instance = Some(world_instance);
        st.spawned_refs.clear();
        st.bridge_to_world.clear();
        st.world_to_bridge.clear();
        st.pending_despawn_refs.clear();
        st.runtime_visuals.clear();
        st.ai_orders.clear();
        st.pending_ai_set.clear();
        st.pending_ai_clear.clear();
        st.companion_owners.clear();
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
        st.held_hidden.clear();
        st.container_rules.clear();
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
        st.occupied_forms = st.bindings.values().copied().collect();
        st.next_form_id = CODEMOD_RUNTIME_FORM_BASE;
        st.parked_forms.clear();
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
            } else if fnv_codemod::phase2c::is_runtime_form_id(b.form_id)
                && st.occupied_forms.insert(b.form_id)
            {
                st.bindings.insert(key, b.form_id);
            } else if let Some(fresh) = st.free_form() {
                st.bindings.insert(key, fresh);
                rebind.insert(b.form_id, fresh);
            }
        }
        (rebind, tombstones)
    }

    /// Keep the numbers of forms that parked things name, before mods allocate any in this
    /// world, and give those that have another number now. An inactive mod's stay unresolvable.
    pub(crate) fn reserve_parked(&self, bindings: &[RuntimeFormBinding]) -> BTreeMap<u32, u32> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut moved = BTreeMap::new();
        for b in bindings {
            let key = (b.mod_id.clone(), b.content_key.clone());
            let id = if let Some(&live) = st.bindings.get(&key) {
                live
            } else if fnv_codemod::phase2c::is_runtime_form_id(b.form_id)
                && st.occupied_forms.insert(b.form_id)
            {
                b.form_id
            } else if let Some(fresh) = st.free_form() {
                fresh
            } else {
                warn!("load: no form number left for {}:{} of a mod that is off", b.mod_id, b.content_key);
                continue;
            };
            if id != b.form_id {
                moved.insert(b.form_id, id);
            }
            if !st.bindings.contains_key(&key) {
                st.parked_forms.insert(key, id);
            }
        }
        moved
    }

    /// Current visual epoch (increments whenever runtime visuals or `.glb` model swaps change).
    pub fn visual_epoch(&self) -> u64 {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).visual_epoch
    }

    /// The looks the mods asked for their items, with their count of
    /// changes; `None` while that is still `seen`.
    pub fn defined_looks(&self, seen: Option<u64>) -> Option<(u64, Vec<DefinedLook>)> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if seen == Some(st.looks_epoch) {
            return None;
        }
        let looks = st
            .runtime_forms
            .iter()
            .filter_map(|(&form_id, r)| {
                let icon = st.item_icons.get(&form_id).cloned();
                let model = match r.spec.item_model() {
                    Some(model) => model.cloned(),
                    None if icon.is_none() => return None,
                    None => None,
                };
                Some(DefinedLook {
                    form_id,
                    mod_id: r.owner.mod_id.to_string(),
                    key: r.spec.key().to_string(),
                    weapon: matches!(r.spec, RuntimeFormSpec::Weapon(_)),
                    clone_from: r.spec.clone_from(),
                    model,
                    icon,
                })
            })
            .collect();
        Some((st.looks_epoch, looks))
    }

    /// The files the renderer found for [`Self::defined_looks`]; the items whose files
    /// changed are written again.
    pub fn set_resolved_looks(&self, looks: BTreeMap<u32, ResolvedLook>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let changed: Vec<u32> = looks
            .keys()
            .chain(st.resolved_looks.keys())
            .filter(|id| looks.get(*id) != st.resolved_looks.get(*id) && st.runtime_forms.contains_key(*id))
            .copied()
            .collect();
        st.dirty_forms.extend(changed);
        st.resolved_looks = looks;
    }

    /// The files the renderer found for the item `form_id`.
    pub fn resolved_look(&self, form_id: u32) -> Option<ResolvedLook> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).resolved_looks.get(&form_id).cloned()
    }

    /// The (actor, weapon) pairs whose held model a mod hides.
    pub fn held_hidden(&self) -> BTreeSet<(u32, u32)> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).held_hidden.clone()
    }

    /// What the player may put into the container reference `container`, when a mod says.
    pub fn container_rules(&self, container: u32) -> Option<Arc<ContainerRules>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).container_rules.get(&container).map(|(_, rules)| Arc::clone(rules))
    }

    /// `actor` no longer holds `weapon`: held again later, it is shown.
    pub fn show_held_again(&self, actor: u32, weapon: u32) {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).held_hidden.remove(&(actor, weapon));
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

    /// Return `(world_npc_form_id, speaker_name, is_speaking)` when a programmatic dialogue
    /// conversation is active, resolving the guest/bridge ref to the live world FormID so
    /// `dialogue_look`, `dialogue_zoom`, and `dialogue::sync_state` frame the real NPC.
    pub fn active_dialogue_world_npc(&self) -> Option<(u32, String, bool)> {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let active = st.active_dialogue.as_ref()?;
        let world_npc = st
            .bridge_to_world
            .get(&active.npc)
            .copied()
            .unwrap_or(active.npc);
        Some((world_npc, active.speaker_name.clone(), active.line_remaining > 0.0))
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

    /// The mouth of an actor saying a code mod's line.
    pub fn mouth(&self, actor: u32) -> Option<crate::codemod_mouth::Mouth> {
        self.with_voice(actor, ActiveCodemodVoice::mouth)
    }

    /// End what the actor is saying, its sound too: the line was skipped.
    fn end_voice(&self, actor: u32) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let live = st.bridge_to_world.get(&actor).copied().unwrap_or(actor);
        if let Some(v) = st.active_voices.remove(&live) {
            st.ended_voices.push(v.serial);
        }
    }

    /// Whether the actor is saying a code mod's line now.
    pub(crate) fn is_talking(&self, actor: u32) -> bool {
        self.with_voice(actor, |_| ()).is_some()
    }

    fn with_voice<T>(&self, actor: u32, f: impl Fn(&ActiveCodemodVoice) -> T) -> Option<T> {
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
            .map(f)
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
    ) -> u64 {
        self.push_active_voice_with_lip(owner_mod_id, actor, text, duration, envelope, None)
    }

    fn push_active_voice_with_lip(
        &self,
        owner_mod_id: String,
        actor: u32,
        text: String,
        duration: f32,
        envelope: Vec<f32>,
        lip: Option<fnv_voice::Lip>,
    ) -> u64 {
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
        st.voice_serial += 1;
        let serial = st.voice_serial;
        let said = st.active_voices.insert(
            live_actor,
            ActiveCodemodVoice {
                owner_mod_id,
                actor: live_actor,
                mouth: if lip.is_some() {
                    crate::codemod_mouth::MouthTrack::default()
                } else if envelope.is_empty() {
                    crate::codemod_mouth::MouthTrack::silent(&text, duration)
                } else {
                    crate::codemod_mouth::MouthTrack::voiced(&text, duration.max(0.25), &envelope)
                },
                lip,
                serial,
                text,
                elapsed: 0.0,
                duration: duration.max(0.25),
                envelope,
            },
        );
        // Nobody says two lines at once.
        if let Some(v) = said {
            st.ended_voices.push(v.serial);
        }
        serial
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

    /// Translate a bridge-allocated ref ID ([`WORLD_REF_ALIAS_BASE`] and up) to its live `World::place` ref ID.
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
    fn spawn_target(&self, raw: u32) -> SpawnTarget {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match st.spawned_refs.get(&raw) {
            Some(rec) => rec.world_ref_id.map_or(SpawnTarget::Pending, SpawnTarget::Live),
            None => SpawnTarget::Live(raw),
        }
    }

    fn reference_handle(&self, owner: &OwnerScope, raw: u32) -> Option<HandleToken> {
        let alias = self.resolve_bridge_ref(raw);
        self.state.lock().ok()?.spawned_refs.get(&alias)
            .filter(|rec| &rec.owner == owner).map(|rec| rec.token)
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
        // A mod switched on in the running game: trunks and the save name its forms by these.
        let id = st.parked_forms.remove(&map_key).or_else(|| st.free_form())
            .ok_or_else(|| "Code Mods 0.2 runtime FormID range exhausted".to_string())?;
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

    fn allocate_world_ref(&self, _base: u32) -> Result<u32, String> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.ensure_allocators();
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
                        st.item_icons.remove(form_id);
                        st.held_hidden.retain(|(_, weapon)| weapon != form_id);
                        st.looks_epoch = st.looks_epoch.wrapping_add(1);
                    }
                    Phase2cCommand::SetItemIcon { owner, item, icon } => {
                        if st.owns_form(owner, *item) {
                            match icon {
                                Some(path) => st.item_icons.insert(*item, path.clone()),
                                None => st.item_icons.remove(item),
                            };
                            st.looks_epoch = st.looks_epoch.wrapping_add(1);
                        }
                    }
                    Phase2cCommand::SetHeldShown { owner, actor, weapon, shown } => {
                        let actor = st.bridge_to_world.get(actor).copied().unwrap_or(*actor);
                        if *shown {
                            st.held_hidden.remove(&(actor, *weapon));
                        } else if st.owns_form(owner, *weapon) && st.held_hidden.len() < MAX_HELD_HIDDEN {
                            st.held_hidden.insert((actor, *weapon));
                        }
                    }
                    Phase2cCommand::SetContainerRules { owner, container, base, rules } => {
                        if st.owns_form(owner, *base) {
                            match rules {
                                None => {
                                    st.container_rules.remove(container);
                                }
                                Some(rules) if st.container_rules.contains_key(container) || st.container_rules.len() < MAX_CONTAINER_RULES => {
                                    st.container_rules.insert(*container, (*base, Arc::new(rules.clone())));
                                }
                                Some(_) => warn!("code mod {}: container {container:08X} gets no rules, {MAX_CONTAINER_RULES} have some", owner.mod_id),
                            }
                        }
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
                                spec: *spec,
                                pending_equipment: Vec::new(),
                            },
                        );
                    }
                    Phase2cCommand::ChangeSpawnEquipment { ref_id, change } => {
                        if let Some(rec) = st.spawned_refs.get_mut(ref_id).filter(|r| r.world_ref_id.is_none()) {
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
    bridge: Res<Phase2cBridge>,
    mut sim: ResMut<crate::sim::SimState>,
    mut script: ResMut<crate::script::ScriptState>,
    mut combat: Option<ResMut<crate::combat::Combat>>,
    mut pcm_assets: Option<ResMut<Assets<crate::sfx::PcmSound>>>,
    bridge2a: Option<Res<crate::codemod_p2a::Phase2aBridge>>,
) {
    {
        let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
        let world_instance = sim.world.instance_id();
        match st.world_instance {
            Some(previous) if previous != world_instance => Phase2cBridge::reset_world_state(&mut st, world_instance),
            None => st.world_instance = Some(world_instance),
            _ => {}
        }
    }
    let dt = time.delta_secs().clamp(0.0, 0.25);
    bridge.tick_voices(dt);

    // 1. Apply dirty / removed forms and leveled injections into FormStore, GameData, CombatForms.
    let (dirty_forms, removed_forms, leveled_add, leveled_remove, spawns, despawns, voices) = {
        let mut st = bridge.state.lock().unwrap_or_else(PoisonError::into_inner);
        let dirty: Vec<(u32, Option<RuntimeFormSpec>, Vec<FormLayerEntry>, ResolvedLook)> = std::mem::take(&mut st.dirty_forms)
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
                (id, spec, layers, st.resolved_looks.get(&id).cloned().unwrap_or_default())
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

    for (id, spec_opt, layers, look) in dirty_forms {
        let fid = FormId(id);
        // Build or clone BaseForm for `FormStore`.
        let mut base = if let Some(ref spec) = spec_opt {
            build_base_form(sim.forms, fid, spec)
        } else if let Some(existing) = sim.forms.bases.get(&fid) {
            existing.clone()
        } else {
            continue;
        };
        if let (Some(icon), BaseData::Item(item)) = (&look.icon, &mut base.data) {
            item.icon = Some(icon.clone());
        }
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
        let items = match &spec_opt {
            Some(RuntimeFormSpec::Npc(npc)) => npc.inventory.iter()
                .map(|i| (Entry::new(FormId(i.item), i.count as i32), i.equip))
                .collect(),
            _ => Vec::new(),
        };
        sim.forms.upsert_runtime_base_with_items(base, items);
        if let Some(spec) = spec_opt.as_ref().filter(|s| s.item_model().is_some()) {
            // On the ground it is drawn as the item it was cloned from, or by its own model.
            sim.forms.set_runtime_look(fid, Some(RuntimeLook { source: spec.clone_from().map(FormId), model: look.model }));
        }

        // Mirror metadata (and ActorDef for NPCs) into `GameData`.
        if let Some(ref rt) = script.rt {
            let actor_def = spec_opt.as_ref().and_then(|s| match s {
                RuntimeFormSpec::Npc(npc) => {
                    let mut def = npc
                        .clone_from
                        .and_then(|src| rt.game.data.actors.get(&FormId(src)).cloned())
                        .unwrap_or_default();
                    def.sig = *b"NPC_";
                    def.female = npc.female;
                    if let Some(race) = npc.race {
                        def.race = Some(FormId(race));
                    }
                    // The resident assembler uses the donor's complete NPC_ appearance.
                    // Keep simulation sex and race consistent with that skeleton.
                    if let Some(donor) = npc.face_from.and_then(|id| rt.game.data.actors.get(&FormId(id))) {
                        def.race = donor.race;
                        def.female = donor.female;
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
                let mut def = runtime_perk_def(rt.game.data, perk, full_name.as_deref());
                // Its own picture (`item-looks.set-item-icon`), as a runtime item's.
                if let Some(icon) = &look.icon {
                    def.icon = Some(icon.clone());
                }
                rt.game.data.upsert_runtime_perk(fid, def);
            }
            rt.game
                .data
                .upsert_runtime_form_meta(fid, sig, edid, full_name, actor_def);
            if let Some(RuntimeFormSpec::Npc(npc)) = &spec_opt {
                if let Some(src) = npc.face_from.filter(|id| rt.game.data.sig(FormId(*id)) == Some(*b"NPC_")).or(npc.clone_from) {
                    rt.game.data.set_runtime_template_base(fid, src);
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
        crate::script::with_world(rt, &mut sim, |rt| {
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
                    // Gameplay verbs can dispatch events. Release the bridge lock first.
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
            for ref_id in despawns {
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

    // 4. Play any queued `say-line` voice clips + compute PCM amplitude envelope for `lips.rs`.
    for req in voices {
        let mut envelope = Vec::new();
        let mut sound = None;
        let mut lip = None;
        if let (Some(ref asset_path), Some(ref b2a)) = (&req.audio_asset, &bridge2a) {
            if let Ok(bytes) = b2a.read_mod_asset(
                &req.owner_mod_id,
                asset_path,
                &[".wav", ".ogg"],
                crate::codemod_p2a::MAX_MOD_ASSET_BYTES,
            ) {
                let decoded = if asset_path.to_ascii_lowercase().ends_with(".wav") {
                    crate::sfx::PcmSound::from_wav(&bytes)
                } else {
                    crate::sfx::PcmSound::from_encoded(bytes)
                };
                if let Ok(pcm) = decoded {
                    envelope = pcm.pcm_envelope_30hz();
                    if let Some(ref mut assets) = pcm_assets {
                        let handle = assets.add(pcm);
                        sound = Some(handle);
                    }
                }
            }
            lip = load_voice_lip(b2a, &req.owner_mod_id, asset_path);
        }
        let serial = bridge.push_active_voice_with_lip(
            req.owner_mod_id,
            req.actor,
            req.text,
            req.duration_secs,
            envelope,
            lip,
        );
        if let Some(handle) = sound {
            commands.spawn((
                bevy::audio::AudioPlayer(handle),
                bevy::audio::PlaybackSettings {
                    mode: bevy::audio::PlaybackMode::Despawn,
                    ..default()
                },
                crate::audio_out::SoundCategory::Voice,
                CodemodVoiceSound(serial),
            ));
        }
    }
}

const MAX_VOICE_LIP_BYTES: usize = 2 << 20;
const MAX_VOICE_LIP_UNPACKED: u32 = 4 << 20;

/// Read an optional companion `.lip` file beside a mod's `.ogg`/`.wav` voice asset.
fn load_voice_lip(
    bridge2a: &crate::codemod_p2a::Phase2aBridge,
    owner_mod_id: &str,
    audio_asset: &str,
) -> Option<fnv_voice::Lip> {
    let lower = audio_asset.to_ascii_lowercase();
    if !lower.ends_with(".ogg") && !lower.ends_with(".wav") {
        return None;
    }
    let lip_path = fnv_voice::lip::lip_path(audio_asset);
    let bytes = match bridge2a.read_mod_asset(owner_mod_id, &lip_path, &[".lip"], MAX_VOICE_LIP_BYTES) {
        Ok(bytes) => bytes,
        Err(e) => {
            if e.starts_with("could not read ") {
                warn!("codemod[{owner_mod_id}]: ignoring lip file {lip_path:?}: {e}");
            }
            return None;
        }
    };
    if bytes.len() < fnv_voice::lip::HEADER_BYTES
        || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) > MAX_VOICE_LIP_UNPACKED
    {
        warn!("codemod[{owner_mod_id}]: ignoring invalid or oversized lip file {lip_path:?}");
        return None;
    }
    match fnv_voice::Lip::parse(&bytes) {
        Ok(lip) => Some(lip),
        Err(e) => {
            warn!("codemod[{owner_mod_id}]: ignoring invalid lip file {lip_path:?}: {e}");
            None
        }
    }
}

/// The sound of a code mod's spoken line.
#[derive(Component)]
struct CodemodVoiceSound(u64);

/// Silence the lines that were skipped, or that the actor's next line cut short.
fn stop_ended_voices(bridge: Res<Phase2cBridge>, sounds: Query<(Entity, &CodemodVoiceSound)>, mut commands: Commands) {
    let ended = std::mem::take(&mut bridge.state.lock().unwrap_or_else(PoisonError::into_inner).ended_voices);
    if ended.is_empty() {
        return;
    }
    for (e, sound) in &sounds {
        if ended.contains(&sound.0) {
            commands.entity(e).despawn();
        }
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
        RuntimeFormSpec::Npc(_) => BaseData::Actor(fnv_sim::forms::ActorBase {
            // The overlay adds the declared items to both fresh and cloned actors.
            entries: Vec::new(),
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
        _ => {}
    }
}

/// The seconds a greeting stays before the choices come: it has no voice to time it. A key
/// skips it, as any line [design].
pub(crate) fn reading_secs(text: &str) -> f32 {
    if text.trim().is_empty() {
        return 0.0;
    }
    (1.0 + text.chars().count() as f32 * 0.06).clamp(2.0, 14.0)
}

/// Process pending `open-dialogue` calls, keyboard/click choice selection, and
/// `on-dialogue-choice` responses for Code Mods 0.2 programmatic dialogue.
#[allow(clippy::too_many_arguments)]
fn codemod_dialogue_input(
    time: Res<Time>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    gamepads: Query<&Gamepad>,
    bridge: Res<Phase2cBridge>,
    mut sim: ResMut<crate::sim::SimState>,
    mut script: ResMut<crate::script::ScriptState>,
    mut menu: ResMut<crate::dialogue_menu::DialogueMenu>,
    clicks: Query<(&crate::ui_pointer::PointerState, &crate::dialogue::ChoiceButton), Changed<crate::ui_pointer::PointerState>>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.25);
    let pad_up = gamepads.iter().any(|g| g.just_pressed(GamepadButton::DPadUp));
    let pad_down = gamepads.iter().any(|g| g.just_pressed(GamepadButton::DPadDown));
    let pad_south = gamepads.iter().any(|g| g.just_pressed(GamepadButton::South));
    let pad_east = gamepads.iter().any(|g| g.just_pressed(GamepadButton::East));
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
                let evaluated = crate::script::with_world(rt, &mut sim, |rt| {
                    root.choices
                        .iter()
                        .map(|c| evaluate_dialogue_choice(c, &mut rt.game))
                        .collect::<Vec<_>>()
                });
                // The mod may be saying it with a sound of its own (`say-line`).
                if !bridge.is_talking(npc) {
                    bridge.push_active_voice(owner_mod_id.clone(), npc, root.greeting.clone(), reading_secs(&root.greeting), Vec::new());
                }
                bridge.set_active_dialogue(Some(ActiveCodemodDialogue {
                    owner_mod_id,
                    root_token: Some(root.token.get()),
                    npc,
                    speaker_name,
                    node_id: root.node_id,
                    line_remaining: reading_secs(&root.greeting),
                    line_text: Some(root.greeting),
                    choices: evaluated,
                    selected: 0,
                    close_after_line: false,
                }));
                // Skip choice-pick input on the opening frame so the activate key (`E`) doesn't auto-pick choice 0.
                return;
            }
        }
    }

    let Some(mut active) = bridge.active_dialogue() else {
        return;
    };

    // Esc is the conversation's: the pause menu, which looks after this, does not open on it too.
    let esc = keys.clear_just_pressed(KeyCode::Escape);

    // 2. Advance spoken line timer if a voiced response line is playing (allow skip on confirm/cancel).
    if active.line_remaining > 0.0 {
        let skip = keys.just_pressed(KeyCode::Space)
            || keys.just_pressed(KeyCode::Enter)
            || keys.just_pressed(KeyCode::NumpadEnter)
            || keys.just_pressed(KeyCode::KeyE)
            || keys.just_pressed(KeyCode::Tab)
            || esc
            || pad_south
            || pad_east;
        active.line_remaining = if skip { 0.0 } else { (active.line_remaining - dt).max(0.0) };
        if active.line_remaining <= 0.0 {
            if skip {
                bridge.end_voice(active.npc);
            }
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

    // 3. Handle Escape / Tab / Pad East to close, Up/Down to navigate, Enter/Space/E/Pad South or click to pick.
    let mut picked: Option<usize> = None;
    if esc || keys.just_pressed(KeyCode::Tab) || pad_east {
        if let Some(idx) = active.choices.iter().position(|c| c.goodbye) {
            picked = Some(idx);
        } else {
            bridge.set_active_dialogue(None);
            menu.view = None;
            return;
        }
    } else {
        let count = active.choices.len();
        if count > 0 {
            if keys.just_pressed(KeyCode::ArrowUp) || keys.just_pressed(KeyCode::KeyW) || pad_up {
                active.selected = active.selected.saturating_sub(1);
            }
            if keys.just_pressed(KeyCode::ArrowDown) || keys.just_pressed(KeyCode::KeyS) || pad_down {
                active.selected = (active.selected + 1).min(count - 1);
            }
        }
        for (ptr, btn) in &clicks {
            if *ptr == crate::ui_pointer::PointerState::Pressed && btn.0 < count {
                picked = Some(btn.0);
            }
        }
        if picked.is_none()
            && count > 0
            && (keys.just_pressed(KeyCode::Enter)
                || keys.just_pressed(KeyCode::NumpadEnter)
                || keys.just_pressed(KeyCode::Space)
                || keys.just_pressed(KeyCode::KeyE)
                || pad_south)
        {
            picked = Some(active.selected);
        }
    }

    if let Some(idx) = picked {
        let choice = active.choices[idx].clone();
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
            let has_line = !resp.text.is_empty() && resp.duration_secs > 0.0;
            if has_line {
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
            if choice.goodbye {
                if has_line {
                    active.line_text = Some(resp.text);
                    active.line_remaining = resp.duration_secs;
                    active.choices.clear();
                    active.selected = 0;
                    active.close_after_line = true;
                    bridge.set_active_dialogue(Some(active));
                } else {
                    bridge.set_active_dialogue(None);
                    menu.view = None;
                }
                return;
            }
            if resp.close && resp.duration_secs <= 0.0 {
                bridge.set_active_dialogue(None);
                menu.view = None;
                return;
            }
            let evaluated = script.rt.as_mut().map(|rt| {
                crate::script::with_world(rt, &mut sim, |rt| {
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
    mut menu: ResMut<crate::dialogue_menu::DialogueMenu>,
) {
    // Never clobber an active vanilla conversation (`crate::dialogue::draw` runs immediately before us).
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
            .map(|c| crate::dialogue_menu::ChoiceRow {
                label: c.label.clone(),
                darkened: false,
                short: c.has_check && !c.check_passed,
            })
            .collect()
    };
    let goodbye = active.choices.iter().any(|c| c.goodbye);
    menu.selected = active.selected.min(choices.len().saturating_sub(1));
    menu.view = Some(crate::dialogue_menu::MenuView {
        speaker: active.speaker_name,
        line: if speaking { active.line_text } else { None },
        choices,
        goodbye,
    });
}

fn in_playing_or_dialogue(state: Res<State<crate::PlayState>>) -> bool {
    matches!(
        state.get(),
        crate::PlayState::Playing | crate::PlayState::Dialogue
    )
}

pub struct Phase2cPlugin;

impl Plugin for Phase2cPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::CodeModForms.configure(app);
        app.init_resource::<Phase2cBridge>()
            .add_systems(
                Update,
                (sync_phase2c_world, codemod_dialogue_input, stop_ended_voices)
                    .chain()
                    .in_set(crate::ScriptStep::CodeModForms)
                    .run_if(in_playing_or_dialogue)
                    .run_if(crate::codemods::host_active_or_standalone),
            )
            .add_systems(
                Update,
                codemod_dialogue_draw
                    .in_set(crate::PlaySet::Ui)
                    .after(crate::dialogue::draw)
                    .before(crate::dialogue_menu::DrawMenu)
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
        {
            let mut st = bridge.state.lock().unwrap();
            st.spawned_refs.get_mut(&bridge_actor).unwrap().world_ref_id = Some(live_actor);
            st.spawned_refs.get_mut(&bridge_target).unwrap().world_ref_id = Some(live_target);
            st.bridge_to_world.insert(bridge_actor, live_actor);
            st.world_to_bridge.insert(live_actor, bridge_actor);
            st.bridge_to_world.insert(bridge_target, live_target);
            st.world_to_bridge.insert(live_target, bridge_target);
        }

        bridge.set_active_dialogue(Some(ActiveCodemodDialogue {
            owner_mod_id: "sample".into(), root_token: None, npc: bridge_actor,
            speaker_name: "Scout".into(), node_id: "root".into(), line_text: None,
            line_remaining: 1.0, choices: vec![], selected: 0, close_after_line: false,
        }));
        assert_eq!(bridge.active_dialogue_world_npc(), Some((live_actor, "Scout".into(), true)));
        bridge.set_active_dialogue(None);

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

        // Voice lip-sync works when pushed with bridge_actor and queried with live_actor.
        bridge.push_active_voice("mod-a".into(), bridge_actor, "Hello".into(), 2.0, vec![0.75]);
        assert!((bridge.jaw_open(live_actor).unwrap() - 0.75).abs() < 1e-4);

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
        let st = bridge.state.lock().unwrap();
        assert!(!st.dirty_companions.contains(&live_actor));
        assert!(st.pending_despawn_refs.contains(&live_actor));
        assert!(!st.companion_owners.contains_key(&live_actor));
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
    fn a_line_without_a_sound_moves_the_mouth_by_its_letters_until_it_is_skipped() {
        let bridge = Phase2cBridge::default();
        bridge.push_active_voice("mod-a".into(), 0x100, "Hey. What's up?".into(), 3.0, Vec::new());
        let moved = |b: &Phase2cBridge| b.mouth(0x100).is_some_and(|m| m.iter().sum::<f32>() > 0.1);
        let mut seen = false;
        for _ in 0..30 {
            bridge.tick_voices(0.02);
            seen |= moved(&bridge);
            assert_eq!(bridge.jaw_open(0x100), Some(0.0));
        }
        assert!(seen);
        bridge.end_voice(0x100);
        assert!(!bridge.is_talking(0x100) && bridge.mouth(0x100).is_none());
    }

    #[test]
    fn a_line_with_a_sound_moves_the_mouth_as_loud_as_it_is_and_the_next_line_ends_it() {
        let bridge = Phase2cBridge::default();
        let ended = |b: &Phase2cBridge| std::mem::take(&mut b.state.lock().unwrap().ended_voices);
        // Loud, then silent.
        let first = bridge.push_active_voice("mod-a".into(), 0x100, "aaaaaaaa".into(), 2.0, vec![1.0, 0.0]);
        let open = |b: &Phase2cBridge| b.mouth(0x100).unwrap().iter().sum::<f32>();
        bridge.tick_voices(0.5);
        assert!(open(&bridge) > 0.3);
        bridge.tick_voices(1.0);
        assert_eq!(open(&bridge), 0.0);
        assert!(ended(&bridge).is_empty());
        let second = bridge.push_active_voice("mod-a".into(), 0x100, "bb".into(), 2.0, Vec::new());
        assert_eq!(ended(&bridge), [first]);
        bridge.end_voice(0x100);
        assert_eq!(ended(&bridge), [second]);
        // One that ran out has nothing to stop.
        bridge.push_active_voice("mod-a".into(), 0x100, "c".into(), 1.0, Vec::new());
        bridge.tick_voices(1.1);
        bridge.end_voice(0x100);
        assert!(ended(&bridge).is_empty());
    }

    #[test]
    fn a_greeting_stays_long_enough_to_read() {
        assert_eq!(reading_secs(" "), 0.0);
        assert_eq!(reading_secs("Hey."), 2.0);
        assert!((reading_secs(&"a".repeat(100)) - 7.0).abs() < 1e-3);
        assert_eq!(reading_secs(&"a".repeat(1000)), 14.0);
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
    const SYNC_CELL: u32 = 0x300;
    const SYNC_NPC_REF: u32 = 0x400;
    const SYNC_BOONE_REF: u32 = 0x401;

    fn build_actor_play_world(dir: &std::path::Path, bridge: &Phase2cBridge) -> World {
        use crate::script::ScriptState;
        use crate::script_draw::tests::{play_over, record, sub, top};
        use crate::sim::SimState;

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
        let carried = |item: u32| sub(b"CNTO", [item.to_le_bytes(), 1i32.to_le_bytes()].concat());
        let armor = |id, mask: u32| record(b"ARMO", 0, id, &[
            sub(b"BMDT", [mask.to_le_bytes(), [0; 4]].concat()),
            sub(b"DATA", vec![0; 12]),
        ]);
        let npcs = [
            record(b"NPC_", 0, 0x7, &[sub(b"EDID", z("Player")), aidt(0, 2)]),
            record(b"NPC_", 0, 0x202, &[sub(b"EDID", z("OutfitSource")), carried(0x500), carried(0x501)]),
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
                &[sub(b"EDID", z("SyncBooneBase")), aidt(1, 3)],
            ),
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
            top(b"ARMO", &[armor(0x500, 4), armor(0x501, 1), armor(0x502, 4)].concat()),
            top(b"WEAP", &record(b"WEAP", 0, 0x503, &[sub(b"EDID", z("TestSidearm"))])),
            top(b"NPC_", &npcs),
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
        world.insert_resource(ScriptState::over_plugins(play.lo.plugins));
        world.insert_resource(SimState::new(play.lo, play.schema, &index));
        world.insert_resource(play);
        world.insert_resource(crate::save::SaveConfig::with_dir(Some(dir.to_owned())));
        world.init_resource::<crate::save::SaveHooks>();
        world.init_resource::<crate::save::SaveWrites>();
        world.init_resource::<crate::save::SaveLog>();
        world.init_resource::<Messages<crate::save::SaveDone>>();
        world.init_resource::<Messages<AppExit>>();
        world
    }

    fn save_and_read_body(world: &mut World, name: &str) -> crate::save::SaveBody {
        crate::save::save_now_for_exit(
            world,
            &crate::save::SaveRequest {
                name: name.into(),
                kind: fnv_save::SaveKind::Manual,
            },
        )
        .unwrap();
        world.write_message(AppExit::Success);
        crate::save::flush_on_exit(world);
        let path = world
            .resource::<crate::save::SaveConfig>()
            .path_of(name)
            .unwrap();
        let plugins = crate::save::plugin_list(&world.resource::<crate::PlayWorld>().0);
        let (_header, body, _) = crate::save::read_for_load(&path, &plugins).unwrap();
        body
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
                }),
            })]);
            FormId(form_id)
        };
        let first = define("night-shift", "Night Shift", None, 4, 1);
        world.run_system_once(sync_phase2c_world).unwrap();
        let second = define("day-shift", "Day Shift", Some(first.0), 6, 2);
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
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
        // Its own picture reaches the game's data once its file is found; the clone keeps its own.
        bridge.set_resolved_looks([(first.0, ResolvedLook { icon: Some("own.dds".into()), ..Default::default() })].into());
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert_eq!(rt.game.data.perk(first).unwrap().icon.as_deref(), Some("own.dds"));
            assert_eq!(rt.game.data.perk(second).unwrap().icon, None);
        }
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired {
            owner,
            reason: RetireReason::Unload,
            targets: Vec::new(),
            released: Vec::new(),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let mut script = world.resource_mut::<crate::script::ScriptState>();
        let rt = script.rt.as_mut().unwrap();
        assert!(!rt.game.data.is_perk(first) && !rt.game.data.is_perk(second));
        assert!(!PerkSheet::of_player(&mut rt.game, 10).perks.contains(&second));
    }

    fn define_weapon(bridge: &Phase2cBridge, owner: &OwnerScope, key: &str, model: Option<&str>) -> u32 {
        use fnv_codemod::phase2c::WeaponDef;
        let form_id = bridge.allocate_runtime_form(owner.mod_id.as_ref(), key, RuntimeFormKind::Weapon).unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner: owner.clone(),
            token: HandleToken::new(u64::from(form_id)).unwrap(),
            form_id,
            spec: RuntimeFormSpec::Weapon(WeaponDef {
                key: key.into(), clone_from: Some(0x503), name: "Coil".into(), model: model.map(str::to_owned),
                damage: None, fire_rate: None, spread: None, clip_size: None, ammo: None, value: Some(5), weight: Some(1.0),
            }),
        })]);
        form_id
    }

    #[test]
    fn a_weapons_look_is_told_once_and_belongs_to_its_mod() {
        let bridge = Phase2cBridge::default();
        let (owner, other) = (test_owner("tools", 1), test_owner("other", 1));
        let coil = define_weapon(&bridge, &owner, "coil", Some("assets/coil.glb"));
        let (epoch, looks) = bridge.defined_looks(None).unwrap();
        assert_eq!(looks, [DefinedLook { form_id: coil, mod_id: "tools".into(), key: "coil".into(), weapon: true, clone_from: Some(0x503), model: Some("assets/coil.glb".into()), icon: None }]);
        assert!(bridge.defined_looks(Some(epoch)).is_none());

        let icon = |owner: &OwnerScope, icon: Option<&str>| bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetItemIcon { owner: owner.clone(), item: coil, icon: icon.map(str::to_owned) })]);
        icon(&other, Some("assets/no.png"));
        assert!(bridge.defined_looks(Some(epoch)).is_none(), "another mod's item");
        icon(&owner, Some("assets/coil.png"));
        let (epoch, looks) = bridge.defined_looks(Some(epoch)).unwrap();
        assert_eq!(looks[0].icon.as_deref(), Some("assets/coil.png"));

        let held = |owner: &OwnerScope, shown: bool| bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetHeldShown { owner: owner.clone(), actor: 0x14, weapon: coil, shown })]);
        held(&other, false);
        assert!(bridge.held_hidden().is_empty(), "another mod's weapon");
        held(&owner, false);
        assert_eq!(bridge.held_hidden(), BTreeSet::from([(0x14, coil)]));
        held(&owner, true);
        assert!(bridge.held_hidden().is_empty());
        held(&owner, false);
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired { owner: owner.clone(), reason: RetireReason::Unload, targets: Vec::new(), released: Vec::new() })]);
        assert!(bridge.held_hidden().is_empty(), "undone with the mod");
        assert!(bridge.defined_looks(Some(epoch)).unwrap().1.is_empty());
    }

    #[test]
    fn container_rules_belong_to_the_mod_that_defined_the_container() {
        use fnv_codemod::phase2c::{WorldObjectDef, WorldObjectKind};
        const PLACED: u32 = 0xFF00_0123;
        let bridge = Phase2cBridge::default();
        let (owner, other) = (test_owner("racks", 1), test_owner("other", 1));
        let rack = bridge.allocate_runtime_form("racks", "rack", RuntimeFormKind::WorldContainer).unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner: owner.clone(),
            token: HandleToken::new(u64::from(rack)).unwrap(),
            form_id: rack,
            spec: RuntimeFormSpec::WorldObject(WorldObjectDef {
                key: "rack".into(), clone_from: None, kind: WorldObjectKind::Container, name: "Rack".into(), model: None, light_radius: None, light_color: None,
            }),
        })]);
        let set = |owner: &OwnerScope, text: Option<&str>| {
            let rules = text.map(|text| ContainerRules { only: Some(Vec::new()), text: Some(text.into()), ..Default::default() });
            bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SetContainerRules { owner: owner.clone(), container: PLACED, base: rack, rules })]);
            bridge.container_rules(PLACED).and_then(|r| r.text.clone())
        };
        assert_eq!(set(&other, Some("no")), None, "another mod's container");
        assert_eq!(set(&owner, Some("Rifles only.")).as_deref(), Some("Rifles only."));
        assert_eq!(set(&owner, Some("Full.")).as_deref(), Some("Full."), "the newest rules");
        assert_eq!(set(&other, None).as_deref(), Some("Full."));
        assert_eq!(set(&owner, None), None);
        set(&owner, Some("Full."));
        assert!(bridge.container_rules(PLACED + 1).is_none(), "another box made from the same form");
        bridge.apply_actions(&[Phase2cAction::Scope(ScopeEvent::OwnerRetired { owner: owner.clone(), reason: RetireReason::Unload, targets: Vec::new(), released: Vec::new() })]);
        assert!(bridge.container_rules(PLACED).is_none(), "gone with the mod");
    }

    #[test]
    fn spawned_misc_reports_the_taker_and_saves_only_the_inventory_copy() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_game::code_mod::Event;
        use crate::script::ScriptState;
        use crate::sim::SimState;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("tools", 1);
        let id = bridge.allocate_runtime_form("tools", "pump", RuntimeFormKind::Misc).unwrap();
        let alias = bridge.allocate_world_ref(id).unwrap();
        bridge.apply_actions(&[
            Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
                owner: owner.clone(), token: HandleToken::new(1).unwrap(), form_id: id,
                spec: RuntimeFormSpec::Misc(fnv_codemod::phase2c::MiscDef {
                    key: "pump".into(), clone_from: None, name: "Pump".into(),
                    model: Some("assets/pump.nif".into()), weight: Some(1.25), value: Some(35),
                }),
            }),
            Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                owner, token: HandleToken::new(2).unwrap(), ref_id: alias,
                spec: SpawnRefSpec {
                    base: id, cell: Some(SYNC_CELL), position: [0.0; 3], rotation: [0.0; 3], scale: 1.0,
                },
            }),
        ]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let live = bridge.resolve_world_ref(alias);
        assert_ne!(live, alias);
        let player = FormId::PLAYER_REF;
        world.resource_scope(|world, mut sim: Mut<SimState>| {
            let index = world.resource::<crate::PlayWorld>().0.index;
            let (name, action) = crate::activate::describe(&sim, index, live).unwrap();
            assert_eq!(name, "Pump");
            assert_eq!(action, crate::activate::outcome::Action::Take { count: 1 });
            assert_eq!(crate::reticle::item_figures(&sim, live, &action), Some(["1.25".into(), "35".into()]));
            assert!(crate::menu::model::shown(sim.forms, FormId(id), true));
            assert!(sim.world.is_transient_reference(FormId(live)));
            let mut script = world.resource_mut::<ScriptState>();
            let host = fnv_codemod::Host::new(None, 777, std::time::Duration::ZERO).unwrap();
            fnv_codemod::Host::attach_to_game(Arc::new(Mutex::new(host)), &mut script.rt.as_mut().unwrap().game);
            let done = crate::script::activate_by_hand(Some(&mut script), &mut sim, live).unwrap();
            assert!(matches!(done, crate::script::ByHand::Default(a)
                if matches!(a.outcome, fnv_sim::world::Outcome::PickedUp { item, count: 1, .. } if item == FormId(id))));
            assert!(!sim.present(live));
            let rt = script.rt.as_mut().unwrap();
            let events: Vec<_> = std::iter::from_fn(|| rt.game.next_code_mod_event()).collect();
            assert!(events.iter().any(|e| matches!(e, Event::Activate { target, by }
                if *target == FormId(live) && *by == player)));
            assert_eq!(events.iter().filter(|e| matches!(e, Event::Item { holder, item, count: 1, .. }
                if *holder == player && *item == FormId(id))).count(), 1);
            let added = rt.game.events.iter().position(|e| matches!(e.kind,
                fnv_game::trace::EventKind::ItemAdded { item, silent: false, .. } if item == FormId(id))).unwrap();
            assert!(!rt.is_event_skipped(added), "the corner queue needs the added event");
            rt.game.set_code_mod_runtime(None);
        });
        let body = save_and_read_body(&mut world, "picked-pump");
        assert!(!body.game.sim.refs.contains_key(&FormId(live)));
        let section = body.runtime_forms_v1.as_ref().unwrap();
        let (rebind, gone) = Phase2cBridge::default().plan_runtime_forms_restore(section, &BTreeSet::new());
        assert!(gone.contains(&id));
        let mut without = serde_json::to_value(&body.game).unwrap();
        fnv_save::rebind_runtime_forms_json(&mut without, &rebind, &gone);
        world.resource_scope(|world, mut sim: Mut<SimState>| {
            let mut script = world.resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().restore_save(&mut sim, body.game).unwrap();
            assert!(sim.world.peek(FormId(live)).is_none());
            assert_eq!(sim.world.inspect_inventory(player).unwrap().count(FormId(id)), 1);
        });
        let mut clean = build_actor_play_world(dir.path(), &Phase2cBridge::default());
        clean.resource_scope(|world, mut sim: Mut<SimState>| {
            let mut script = world.resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().restore_save(&mut sim, serde_json::from_value(without).unwrap()).unwrap();
            assert_eq!(sim.world.inspect_inventory(player).unwrap().count(FormId(id)), 0);
        });
    }

    #[test]
    fn every_kind_of_item_has_a_look_on_the_ground() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let item = bridge.allocate_runtime_form("tools", "tin", RuntimeFormKind::Misc).unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner: test_owner("tools", 1),
            token: HandleToken::new(u64::from(item)).unwrap(),
            form_id: item,
            spec: RuntimeFormSpec::Misc(fnv_codemod::phase2c::MiscDef {
                key: "tin".into(), clone_from: Some(0x500), name: "Tin".into(), model: Some("assets/tin.glb".into()), value: Some(1), weight: Some(1.0),
            }),
        })]);
        let (_, looks) = bridge.defined_looks(None).unwrap();
        assert_eq!((looks[0].weapon, looks[0].model.as_deref()), (false, Some("assets/tin.glb")));
        // Before its file is read it lies there as what it was cloned from.
        world.run_system_once(sync_phase2c_world).unwrap();
        let look = world.resource::<crate::sim::SimState>().forms.runtime_look(FormId(item)).unwrap();
        assert_eq!((look.source, look.model.as_deref()), (Some(FormId(0x500)), None));
        let own = r"meshes\codemod\provided\t.nif";
        bridge.set_resolved_looks(BTreeMap::from([(item, ResolvedLook { model: Some(own.into()), icon: None })]));
        world.run_system_once(sync_phase2c_world).unwrap();
        let look = world.resource::<crate::sim::SimState>().forms.runtime_look(FormId(item)).unwrap();
        assert_eq!(look.model.as_deref(), Some(own));
    }

    /// A save with such a weapon carried and equipped loads without the mod: the weapon is
    /// gone, everything else stays.
    #[test]
    fn a_save_with_a_mods_weapon_in_the_hand_loads_without_the_mod() {
        use bevy::ecs::system::RunSystemOnce;
        const PLAYER: FormId = FormId::PLAYER_REF;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let coil = FormId(define_weapon(&bridge, &test_owner("tools", 1), "coil", Some("assets/coil.glb")));
        let own = r"meshes\codemod\provided\a.nif";
        bridge.set_resolved_looks(BTreeMap::from([(coil.0, ResolvedLook { model: Some(own.into()), icon: Some(r"codemod\provided\a.dds".into()) })]));
        world.run_system_once(sync_phase2c_world).unwrap();
        {
            let mut sim = world.resource_mut::<crate::sim::SimState>();
            let look = sim.forms.runtime_look(coil).unwrap();
            assert_eq!((look.source, look.model.as_deref()), (Some(FormId(0x503)), Some(own)));
            let form = sim.forms.get(coil).unwrap();
            let BaseData::Item(item) = &form.data else { panic!("not an item") };
            assert_eq!(item.icon.as_deref(), Some(r"codemod\provided\a.dds"));
            let state = sim.world.get(PLAYER).unwrap();
            let inventory = state.inventory.get_or_insert_with(Default::default);
            inventory.add(FormId(0x500), 1);
            inventory.add(coil, 1);
            inventory.set_equipped(coil);
        }
        let body = save_and_read_body(&mut world, "with-the-weapon");
        let section = body.runtime_forms_v1.clone().unwrap();
        assert_eq!(section.bindings.len(), 1);

        // What `script.rs` does with a save whose mod is not there.
        let clean_bridge = Phase2cBridge::default();
        let mut clean = build_actor_play_world(dir.path(), &clean_bridge);
        let (rebind, gone) = clean_bridge.plan_runtime_forms_restore(&section, &BTreeSet::new());
        assert!(rebind.is_empty() && gone == BTreeSet::from([coil.0]));
        let mut saved = serde_json::to_value(&body.game).unwrap();
        fnv_save::rebind_runtime_forms_json(&mut saved, &rebind, &gone);
        clean.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            script.rt.as_mut().unwrap().restore_save(&mut sim, serde_json::from_value(saved).unwrap()).unwrap();
            let inventory = sim.world.inspect_inventory(PLAYER).unwrap();
            assert_eq!((inventory.count(FormId(0x500)), inventory.count(coil)), (1, 0));
            assert!(!sim.world.equipment(PLAYER).unwrap().contains(&coil));
        });
    }

    #[test]
    fn runtime_npc_starting_gear_survives_inventory_templates_and_resets() {
        use bevy::ecs::system::RunSystemOnce;
        use fnv_codemod::phase2c::{NpcDef, NpcItem};

        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let form_id = bridge.allocate_runtime_form("sample", "guard", RuntimeFormKind::Npc).unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner: test_owner("sample", 1), token: HandleToken::new(42).unwrap(), form_id,
            spec: RuntimeFormSpec::Npc(NpcDef {
                key: "guard".into(), name: "Guard".into(), clone_from: Some(0x202),
                face_from: Some(SYNC_NPC_BASE), race: None, female: false,
                level: 1, health: None, factions: vec![],
                inventory: vec![
                    NpcItem { item: 0x502, count: 2, equip: true },
                    NpcItem { item: 0x503, count: 1, equip: true },
                ],
            }),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let mut sim = world.resource_mut::<crate::sim::SimState>();
        let actor = sim.world.place(FormId(form_id), None, [0.0; 3], [0.0; 3], 1).unwrap();
        let check = |sim: &crate::sim::SimState| {
            let inv = sim.world.inspect_inventory(actor).unwrap();
            assert_eq!(inv.count(FormId(0x500)), 1);
            assert_eq!(inv.count(FormId(0x502)), 2);
            assert_eq!(sim.world.equipment(actor).unwrap(), [FormId(0x501), FormId(0x502), FormId(0x503)]);
        };
        check(&sim);
        sim.world.give_items_of(actor, FormId(0x202)).unwrap();
        check(&sim);
        sim.world.unequip(actor, FormId(0x502)).unwrap();
        assert!(!sim.world.equipment(actor).unwrap().contains(&FormId(0x502)));
        sim.world.reset_inventory(actor).unwrap();
        check(&sim);
    }

    #[test]
    fn luau_equipment_follows_spawn_alias_before_and_after_world_sync() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let mut host = fnv_codemod::Host::new(None, 777, std::time::Duration::ZERO).unwrap();
        host.set_phase2c_host(Arc::new(bridge.clone())).unwrap();
        let mut load = |world: &mut World, id: &str, source: &str| {
            let path = dir.path().join(id);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("main.luau"), source).unwrap();
            std::fs::write(path.join("codemod.toml"), format!(r#"id = "{id}"
name = "Equipment test"
version = "1.0.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Exercise equipment on a spawned NPC."
permissions = ["content.define", "game.write", "game.read"]
function-prefix = "{id}_"
"#)).unwrap();
            let package = fnv_codemod::Package::open(&path).unwrap();
            world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
                let mut script = world.resource_mut::<crate::script::ScriptState>();
                crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
                    host.load_package_in_game(&package, dir.path(), None, &mut rt.game).unwrap();
                });
            });
        };
        load(&mut world, "outfitter", r#"
local npc = assert(content.define_npc({
    key = "guard", name = "Guard", clone_from = 0x202, face_from = 0x200,
    inventory = { { item = 0x502, count = 1 } },
}))
local ref = assert(content.spawn_world_ref({
    base = npc.form_id, position = { x = 0, y = 0, z = 0 },
    rotation = { x = 0, y = 0, z = 0 }, scale = 1,
})).ref_id
actors.unequip(ref, 0x501, true)
actors.equip(ref, 0x502, true)
"#);
        let alias = *bridge.state.lock().unwrap().spawned_refs.keys().next().unwrap();
        assert_eq!(bridge.spawn_target(alias), SpawnTarget::Pending);
        world.run_system_once(sync_phase2c_world).unwrap();
        let live = FormId(bridge.resolve_world_ref(alias));
        assert_ne!(live.0, alias);
        assert_eq!(world.resource::<crate::sim::SimState>().world.equipment(live).unwrap(), [FormId(0x502)]);
        load(&mut world, "redress", &format!(r#"
local ref = {alias}
assert(actors.equipped(ref)[1] == 0x502)
actors.unequip(ref, 0x502, true)
assert(#actors.equipped(ref) == 0)
actors.equip(ref, 0x500, true)
"#));
        world.run_system_once(sync_phase2c_world).unwrap();
        assert_eq!(world.resource::<crate::sim::SimState>().world.equipment(live).unwrap(), [FormId(0x500)]);
    }

    #[test]
    fn face_donor_overrides_clone_for_rendering_and_actor_traits() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let form_id = bridge.allocate_runtime_form("sample", "scout", RuntimeFormKind::Npc).unwrap();
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::DefineRuntimeForm {
            owner: test_owner("sample", 1), token: HandleToken::new(42).unwrap(), form_id,
            spec: RuntimeFormSpec::Npc(fnv_codemod::phase2c::NpcDef {
                key: "scout".into(), name: "Scout".into(), clone_from: Some(SYNC_BOONE_BASE),
                face_from: Some(SYNC_NPC_BASE), race: Some(123), female: true,
                level: 1, health: None, factions: vec![], inventory: vec![],
            }),
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let script = world.resource::<crate::script::ScriptState>();
        let data = &script.rt.as_ref().unwrap().game.data;
        assert_eq!(data.runtime_template_base(FormId(form_id)), Some(SYNC_NPC_BASE));
        let actor = data.runtime_actor(FormId(form_id)).unwrap();
        let donor = data.runtime_actor(FormId(SYNC_NPC_BASE)).unwrap();
        assert_eq!((actor.race, actor.female), (donor.race, donor.female));
        assert_eq!(data.name(FormId(form_id)), "Scout");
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
            let mut script = world.resource_mut::<crate::script::ScriptState>();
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
            let mut script = world.resource_mut::<crate::script::ScriptState>();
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
            let mut script = world.resource_mut::<crate::script::ScriptState>();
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
            let mut script = world.resource_mut::<crate::script::ScriptState>();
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
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 2.0);
        }

        // Read both saves in a detached Game fixture without starting a mod host.
        let clean_bridge = Phase2cBridge::default();
        let mut clean = build_actor_play_world(dir.path(), &clean_bridge);
        clean.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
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

    /// A co-op guest's world numbers what it creates from 0xFF80_0000, where the aliases once
    /// began too: the prompt of a mod's first person showed on its second one.
    #[test]
    fn a_guests_live_reference_is_never_another_ones_alias() {
        use bevy::ecs::system::RunSystemOnce;
        const GUEST_CREATED: u32 = 0xFF80_0000;
        let dir = tempfile::tempdir().unwrap();
        let bridge = Phase2cBridge::default();
        let mut world = build_actor_play_world(dir.path(), &bridge);
        let owner = test_owner("mod-a", 1);
        let spawn = |world: &mut World, n: u64, text: &str| {
            let alias = bridge.allocate_world_ref(SYNC_NPC_BASE).unwrap();
            bridge.apply_actions(&[
                Phase2cAction::Command(Phase2cCommand::SpawnWorldRef {
                    owner: owner.clone(),
                    token: HandleToken::new(n).unwrap(),
                    ref_id: alias,
                    spec: SpawnRefSpec {
                        base: SYNC_NPC_BASE,
                        cell: Some(SYNC_CELL),
                        position: [0.0; 3],
                        rotation: [0.0; 3],
                        scale: 1.0,
                    },
                }),
                Phase2cAction::Command(Phase2cCommand::RegisterActivatorPrompt {
                    owner: owner.clone(),
                    token: HandleToken::new(n + 10).unwrap(),
                    target: ActivatorTarget::WorldRef(alias),
                    prompt_text: text.into(),
                    verb: "Talk".into(),
                }),
            ]);
            world.run_system_once(sync_phase2c_world).unwrap();
            (alias, bridge.resolve_world_ref(alias))
        };
        let (first, first_live) = spawn(&mut world, 1, "First");
        // The player joins a host between the two.
        world.resource_mut::<crate::sim::SimState>().world.number_created_from(GUEST_CREATED);
        let (second, second_live) = spawn(&mut world, 2, "Second");
        assert_eq!(second_live, GUEST_CREATED, "the number the first alias had");
        for (alias, live, text) in [(first, first_live, "First"), (second, second_live, "Second")] {
            assert_eq!(bridge.activator_prompt(live, None).unwrap().prompt_text, text);
            assert_eq!(bridge.resolve_world_ref(live), live);
            assert_eq!(bridge.resolve_bridge_ref(live), alias);
            assert_eq!(bridge.spawn_target(live), SpawnTarget::Live(live));
        }
        let mut st = bridge.state.lock().unwrap();
        assert_eq!(st.actor_key(second_live), Some(second_live));
        assert_eq!(st.actor_key(second), Some(second_live));
        assert_eq!(st.actor_key(GUEST_CREATED + 9), Some(GUEST_CREATED + 9), "what the guest made itself");
        assert_eq!(st.actor_key(second + 1), None, "an alias nobody has");
        st.next_ref_id = WORLD_REF_ALIAS_END;
        drop(st);
        assert!(bridge.allocate_world_ref(SYNC_NPC_BASE).is_err());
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
            world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
                let mut script = world.resource_mut::<crate::script::ScriptState>();
                crate::script::with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| {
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
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.game.extra.entry(boone).or_default().teammate = true;
        }
        assert!(crate::codemods::sync_live_session(&mut world));
        world.run_system_once(sync_phase2c_world).unwrap();

        {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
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
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        }

        // Read the save in a detached Game fixture without starting a mod host.
        let mut clean = build_actor_play_world(dir.path(), &Phase2cBridge::default());
        clean.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            let mut script = world.resource_mut::<crate::script::ScriptState>();
            let rt = script.rt.as_mut().unwrap();
            rt.restore_save(&mut sim, saved_with_mod.game).unwrap();
            assert!(!rt.game.is_teammate(npc));
            assert!(rt.game.is_teammate(boone));
            assert_eq!(actor_value(&mut rt.game, npc, AGGRESSION).unwrap(), 1.0);
            assert_eq!(actor_value(&mut rt.game, npc, CONFIDENCE).unwrap(), 2.0);
        });
    }

    fn build_dialogue_luau_world(dir: &std::path::Path, mod_id: &str, script: &str) -> (World, Phase2cBridge) {
        let home = fnv_install::EngineHome::new(dir);
        let mod_dir = home.root.join("codemods").join(mod_id);
        std::fs::create_dir_all(&mod_dir).unwrap();
        std::fs::write(mod_dir.join("main.luau"), script).unwrap();
        std::fs::write(
            mod_dir.join("codemod.toml"),
            format!(
                r#"id = "{mod_id}"
name = "Dialogue test"
version = "0.2.0"
api = "0.2"
runtime = "luau"
scripts = ["main.luau"]
authors = ["Test"]
license = "MIT"
description = "Exercise goodbye dialogue replies."
permissions = ["dialogue.write"]
function-prefix = "DlgTest_"
"#
            ),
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
        launch.set_enabled(mod_id, Some("dialogue.write")).unwrap();
        let mut world = build_actor_play_world(dir, &bridge);
        world.insert_resource(launch);
        world.init_resource::<ButtonInput<KeyCode>>();
        world.init_resource::<crate::dialogue_menu::DialogueMenu>();
        assert!(crate::codemods::sync_live_session(&mut world));
        (world, bridge)
    }

    fn open_test_dialogue(bridge: &Phase2cBridge, mod_id: &str, goodbye: bool) {
        let choices = if goodbye {
            vec![EvaluatedDialogueChoice {
                id: "bye".into(),
                label: "Goodbye.".into(),
                check_passed: true,
                has_check: false,
                goodbye: true,
            }]
        } else {
            vec![EvaluatedDialogueChoice {
                id: "ask".into(),
                label: "Ask.".into(),
                check_passed: true,
                has_check: false,
                goodbye: false,
            }]
        };
        bridge.set_active_dialogue(Some(ActiveCodemodDialogue {
            owner_mod_id: mod_id.into(),
            root_token: None,
            npc: SYNC_NPC_REF,
            speaker_name: "Scout".into(),
            node_id: "root".into(),
            line_text: None,
            line_remaining: 0.0,
            choices,
            selected: 0,
            close_after_line: false,
        }));
    }

    #[test]
    fn goodbye_choice_and_tab_can_speak_a_reply_before_closing() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        let script = r#"
local calls = 0
function on_dialogue_choice(ev)
    calls = calls + 1
    if ev.choice_id == "bye" then
        assert(calls <= 2, "goodbye ran twice for one exit")
        return { text = "Safe travels.", duration_secs = 0.4, choices = { { id = "no", text = "No" } } }
    end
end
"#;
        let (mut world, bridge) = build_dialogue_luau_world(dir.path(), "bye-reply", script);

        // Enter on a goodbye choice speaks the reply with no choices, then closes when it ends.
        open_test_dialogue(&bridge, "bye-reply", true);
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        world.run_system_once(codemod_dialogue_input).unwrap();
        let active = bridge.active_dialogue().expect("goodbye reply stays open");
        assert_eq!(active.line_text.as_deref(), Some("Safe travels."));
        assert!(active.choices.is_empty() && active.close_after_line);
        assert_eq!(bridge.drain_pending_voice().len(), 1);
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(0.25));
        world.run_system_once(codemod_dialogue_input).unwrap();
        assert!(bridge.active_dialogue().is_some());
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(0.25));
        world.run_system_once(codemod_dialogue_input).unwrap();
        assert!(bridge.active_dialogue().is_none());

        // Tab with a goodbye choice speaks the reply and can be skipped without firing twice.
        open_test_dialogue(&bridge, "bye-reply", true);
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        world.run_system_once(codemod_dialogue_input).unwrap();
        assert!(bridge.active_dialogue().is_some());
        assert_eq!(bridge.drain_pending_voice().len(), 1);
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        world.run_system_once(codemod_dialogue_input).unwrap();
        assert!(bridge.active_dialogue().is_none());

        // Tab with no goodbye choice closes at once without calling the mod.
        open_test_dialogue(&bridge, "bye-reply", false);
        world.insert_resource(ButtonInput::<KeyCode>::default());
        world.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Tab);
        world.run_system_once(codemod_dialogue_input).unwrap();
        assert!(bridge.active_dialogue().is_none());
        assert!(bridge.drain_pending_voice().is_empty());

        // A goodbye choice with no reply closes at once.
        let dir2 = tempfile::tempdir().unwrap();
        let (mut world2, bridge2) = build_dialogue_luau_world(dir2.path(), "bye-silent", "function on_dialogue_choice(_) return nil end\n");
        open_test_dialogue(&bridge2, "bye-silent", true);
        world2.resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        world2.run_system_once(codemod_dialogue_input).unwrap();
        assert!(bridge2.active_dialogue().is_none());
        assert!(bridge2.drain_pending_voice().is_empty());
    }

    #[test]
    fn voice_line_uses_companion_lip_file_and_falls_back_when_broken() {
        use bevy::ecs::system::RunSystemOnce;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("assets")).unwrap();
        let mut frame = [0.0f32; fnv_voice::lip::CHANNELS];
        frame[2] = 0.75;
        frame[fnv_voice::lip::PHONEMES] = 1.0;
        let lip = fnv_voice::Lip { version: 1, flag: 1, start_frame: 0, frames: vec![frame; 16] };
        std::fs::write(dir.path().join("assets/hi.lip"), lip.to_bytes()).unwrap();
        std::fs::write(dir.path().join("assets/bad.lip"), b"not a lip").unwrap();

        let bridge = Phase2cBridge::default();
        let bridge2a = crate::codemod_p2a::Phase2aBridge::default();
        bridge2a.register_package_root("mod-a", dir.path().to_path_buf());
        let mut world = build_actor_play_world(dir.path(), &bridge);
        world.insert_resource(bridge2a);
        let owner = test_owner("mod-a", 1);

        // Companion `.lip` drives the 16 mouth channels and drops to zero after its end.
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SayLine {
            owner: owner.clone(),
            actor: SYNC_NPC_REF,
            text: "aaaa".into(),
            audio_asset: Some("assets/hi.ogg".into()),
            duration_secs: 2.0,
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let m = bridge.mouth(SYNC_NPC_REF).unwrap();
        assert!((m[2] - 0.75).abs() < 1e-4 && (m.iter().sum::<f32>() - 0.75).abs() < 1e-4);
        bridge.tick_voices(0.6);
        assert_eq!(bridge.mouth(SYNC_NPC_REF), Some([0.0; fnv_voice::lip::PHONEMES]));

        // Loudness gate does not suppress a `.lip` file.
        bridge.push_active_voice_with_lip("mod-a".into(), SYNC_NPC_REF, "aaaa".into(), 2.0, vec![0.0; 30], Some(lip));
        assert!((bridge.mouth(SYNC_NPC_REF).unwrap()[2] - 0.75).abs() < 1e-4);

        // Broken `.lip` falls back to the letter guess.
        bridge.apply_actions(&[Phase2cAction::Command(Phase2cCommand::SayLine {
            owner,
            actor: SYNC_NPC_REF,
            text: "Hey. What's up?".into(),
            audio_asset: Some("assets/bad.ogg".into()),
            duration_secs: 2.0,
        })]);
        world.run_system_once(sync_phase2c_world).unwrap();
        let mut seen = false;
        for _ in 0..30 {
            bridge.tick_voices(0.02);
            seen |= bridge.mouth(SYNC_NPC_REF).is_some_and(|m| m.iter().sum::<f32>() > 0.1);
        }
        assert!(seen);
    }
}
