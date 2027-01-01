//! Implementations of `nvf_play::codemod_hooks` traits & `CodemodsPlugin` (#9334).

use crate::codemod_p2a::Phase2aBridge;
use crate::codemod_p2b::{with_live_phase2b_queries, ScriptTickPhase2bQueries};
use crate::codemod_p2b1::Phase2b1Bridge;
use crate::codemod_p2c::{evaluate_dialogue_choice, ActiveCodemodDialogue, Phase2cBridge};
use crate::codemod_p2c1::Phase2c1Bridge;
use crate::codemod_p2d::Phase2dBridge;
use crate::codemod_p3b::{FailureReason, Phase3bBridge, INTERIOR_SHELL_COLLIDER_FORM_ID};
use crate::codemod_p3c::Phase3cBridge;
use crate::codemod_p3f::Phase3fBridge;
use crate::codemod_p3g::Phase3gBridge;
use crate::codemod_p4b::Phase4bBridge;
use crate::codemod_p4c_world::Phase4cWorldBridge;
use crate::codemods::{self, Launch, MenuSource, Session};
use bevy::prelude::*;
use fnv_codemod::modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind};
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2b1::{DamageKind, PreDamageEvent};
use fnv_codemod::phase2c1::{EffectCategory, ObjectiveState, ObjectiveTarget};
use fnv_codemod::phase2d::{SeatRole, VehicleUsePrompt};
use fnv_codemod::phase4b::VatsTarget;
use fnv_codemod::{ConfigKey, ConfigSchema, ConfigValue, ConfigWidget};
use fnv_sim::FormId;
use nvf_base::{Location, Travel};
use nvf_play::codemod_hooks::{
    consts, register_live_phase2b_scope, ActiveVatsPartView, ActivatorPromptView,
    CodemodCombatHooks, CodemodDialogueHooks, CodemodEffectLineView, CodemodFxHooks,
    CodemodLaunchHooks, CodemodModalHooks, CodemodNoteView, CodemodObjectiveView,
    CodemodProjectileImpactView, CodemodQuestView, CodemodSession, CodemodSettingsRowKind,
    CodemodSettingsRowView, CodemodVehicleHooks, CodemodWorldHooks, CombatVatsAudioHooks,
    ConfigKeyView, ConfigSchemaView, ConfigValueView, ConfigWidgetView, DamageKindView,
    ContainerView, DialogueHooks, EffectCategoryView, FoldedDamageOutput, HandleId, InteriorCellView,
    LaunchHooks, MeleeStrikeSpecView, ObjectiveStateView, ObjectiveTargetView, OwnerScopeKey, PreDamageInput,
    PreparedShellCollisionView, RenderFxHooks, SavedCodemods, SeatRoleView, SeatSnapshotView,
    RadioSourceLineView, RadioSourceView, StemDescriptorView, VatsTargetView, VehicleHooks,
    VehicleSeatSnapshotView, VehicleUsePromptView, WorldHooks,
};
use nvf_play::phys::PhysState;
use nvf_play::script::{with_world, Runtime, ScriptState};
use nvf_play::sim::SimState;
use std::any::Any;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, RwLock};

// Compile-time assertions verifying `nvf_play::codemod_hooks::consts` stays bit-for-bit identical
// to `fnv_codemod` without `nvf-play` depending on `fnv-codemod`.
const _: () = {
    assert!(consts::CODEMOD_QUEST_FORM_BASE == fnv_codemod::phase2c1::CODEMOD_QUEST_FORM_BASE);
    assert!(consts::CODEMOD_QUEST_FORM_END == fnv_codemod::phase2c1::CODEMOD_QUEST_FORM_END);
    assert!(consts::CODEMOD_MARKER_FORM_BASE == fnv_codemod::phase2c1::CODEMOD_MARKER_FORM_BASE);
    assert!(consts::CODEMOD_MARKER_FORM_END == fnv_codemod::phase2c1::CODEMOD_MARKER_FORM_END);
    assert!(consts::CODEMOD_NOTE_FORM_BASE == fnv_codemod::phase2c1::CODEMOD_NOTE_FORM_BASE);
    assert!(consts::CODEMOD_NOTE_FORM_END == fnv_codemod::phase2c1::CODEMOD_NOTE_FORM_END);
    assert!(consts::CODEMOD_INTERIOR_CELL_FORM_BASE == fnv_codemod::phase3b::CODEMOD_INTERIOR_CELL_FORM_BASE);
    assert!(consts::CODEMOD_INTERIOR_CELL_FORM_END == fnv_codemod::phase3b::CODEMOD_INTERIOR_CELL_FORM_END);
    assert!(consts::CODEMOD_DOOR_PORTAL_FORM_BASE == fnv_codemod::phase3b::CODEMOD_DOOR_PORTAL_FORM_BASE);
    assert!(consts::CODEMOD_DOOR_PORTAL_FORM_END == fnv_codemod::phase3b::CODEMOD_DOOR_PORTAL_FORM_END);
    assert!(consts::CODEMOD_SCULPT_COLLIDER_FORM_END == fnv_codemod::phase3b::CODEMOD_SCULPT_COLLIDER_FORM_END);
    assert!(consts::INTERIOR_SHELL_COLLIDER_FORM_ID == INTERIOR_SHELL_COLLIDER_FORM_ID);
    assert!(consts::MAX_MUSIC_STEMS == fnv_codemod::phase4b::MAX_MUSIC_STEMS);
    assert!(consts::MAX_RADIO_SOURCES == fnv_codemod::phase4b::MAX_RADIO_SOURCES);
    assert!(consts::MAX_MELEE_STRIKES_WAITING == fnv_codemod::phase2b1::MAX_MELEE_STRIKES_WAITING);
};

// ---------------------------------------------------------------------------
// Conversion helpers
// ---------------------------------------------------------------------------

pub(crate) fn owner_scope_to_key(o: &OwnerScope) -> OwnerScopeKey {
    let tier = match o.tier {
        TierKind::Gameplay => 0,
        TierKind::Visual => 1,
        TierKind::Motion => 2,
    };
    OwnerScopeKey::new(o.session.0, o.mod_id.clone(), o.generation.0, tier, o.worker)
}

pub(crate) fn owner_key_to_scope(k: &OwnerScopeKey) -> OwnerScope {
    let tier = match k.tier {
        1 => TierKind::Visual,
        2 => TierKind::Motion,
        _ => TierKind::Gameplay,
    };
    let mut scope = OwnerScope::new(
        SessionEpoch(k.epoch),
        k.mod_id.as_ref(),
        InstanceGeneration(k.generation),
        tier,
    );
    scope.worker = k.worker;
    scope
}

pub(crate) fn to_hook_body_visibility(
    v: fnv_codemod::phase2b::BodyVisibility,
) -> nvf_play::codemod_hooks::BodyVisibility {
    match v {
        fnv_codemod::phase2b::BodyVisibility::Inherit => nvf_play::codemod_hooks::BodyVisibility::Inherit,
        fnv_codemod::phase2b::BodyVisibility::HideThirdPerson => nvf_play::codemod_hooks::BodyVisibility::HideThirdPerson,
        fnv_codemod::phase2b::BodyVisibility::HideAll => nvf_play::codemod_hooks::BodyVisibility::HideAll,
    }
}

fn to_handle_id(tok: HandleToken) -> HandleId {
    HandleId::new(tok.get()).expect("HandleToken is non-zero")
}

fn from_handle_id(id: HandleId) -> HandleToken {
    HandleToken::new(id.get()).expect("HandleId is non-zero")
}

pub(crate) fn to_radio_line_view(line: fnv_codemod::phase4b::SourceLine) -> RadioSourceLineView {
    RadioSourceLineView {
        file: line.file,
        flat_file: line.flat_file,
        song: line.song,
        into: line.into,
    }
}

pub(crate) fn from_radio_line_view(line: RadioSourceLineView) -> fnv_codemod::phase4b::SourceLine {
    fnv_codemod::phase4b::SourceLine {
        file: line.file,
        flat_file: line.flat_file,
        song: line.song,
        into: line.into,
    }
}

fn to_vats_target(t: VatsTargetView) -> VatsTarget {
    match t {
        VatsTargetView::ActorRef(r) => VatsTarget::ActorRef(r),
        VatsTargetView::Vehicle(h) => VatsTarget::Vehicle(from_handle_id(h)),
        VatsTargetView::Rig(h) => VatsTarget::Rig(from_handle_id(h)),
    }
}

fn to_damage_kind(k: DamageKindView) -> DamageKind {
    match k {
        DamageKindView::Ballistic => DamageKind::Ballistic,
        DamageKindView::Explosion => DamageKind::Explosion,
        DamageKindView::Fall => DamageKind::Fall,
        DamageKindView::Melee => DamageKind::Melee,
        DamageKindView::Projectile => DamageKind::Projectile,
    }
}

fn to_config_value_view(v: &ConfigValue) -> ConfigValueView {
    match v {
        ConfigValue::Bool(b) => ConfigValueView::Bool(*b),
        ConfigValue::Text(s) => ConfigValueView::Text(s.clone()),
        ConfigValue::Int(i) => ConfigValueView::Int(*i),
        ConfigValue::Float(f) => ConfigValueView::Float(*f),
    }
}

fn from_config_value_view(v: &ConfigValueView) -> ConfigValue {
    match v {
        ConfigValueView::Bool(b) => ConfigValue::Bool(*b),
        ConfigValueView::Text(s) => ConfigValue::Text(s.clone()),
        ConfigValueView::Int(i) => ConfigValue::Int(*i),
        ConfigValueView::Float(f) => ConfigValue::Float(*f),
    }
}

fn to_config_widget_view(w: &ConfigWidget) -> ConfigWidgetView {
    match w {
        ConfigWidget::Toggle => ConfigWidgetView::Toggle,
        ConfigWidget::Slider { step, decimals, suffix } => ConfigWidgetView::Slider {
            step: *step,
            decimals: *decimals,
            suffix: suffix.clone(),
        },
        ConfigWidget::Choice(c) => ConfigWidgetView::Choice(c.clone()),
        ConfigWidget::Keybind => ConfigWidgetView::Keybind,
        ConfigWidget::Text => ConfigWidgetView::Text,
    }
}

fn from_config_widget_view(w: &ConfigWidgetView) -> ConfigWidget {
    match w {
        ConfigWidgetView::Toggle => ConfigWidget::Toggle,
        ConfigWidgetView::Slider { step, decimals, suffix } => ConfigWidget::Slider {
            step: *step,
            decimals: *decimals,
            suffix: suffix.clone(),
        },
        ConfigWidgetView::Choice(c) => ConfigWidget::Choice(c.clone()),
        ConfigWidgetView::Keybind => ConfigWidget::Keybind,
        ConfigWidgetView::Text => ConfigWidget::Text,
    }
}

fn to_config_key_view(k: &ConfigKey) -> ConfigKeyView {
    ConfigKeyView {
        default: to_config_value_view(&k.default),
        min: k.min.as_ref().map(to_config_value_view),
        max: k.max.as_ref().map(to_config_value_view),
        label: k.label.clone(),
        category: k.category.clone(),
        description: k.description.clone(),
        restart_required: k.restart_required,
        widget: k.widget.as_ref().map(to_config_widget_view),
    }
}

fn from_config_key_view(k: &ConfigKeyView) -> ConfigKey {
    ConfigKey {
        default: from_config_value_view(&k.default),
        min: k.min.as_ref().map(from_config_value_view),
        max: k.max.as_ref().map(from_config_value_view),
        label: k.label.clone(),
        category: k.category.clone(),
        description: k.description.clone(),
        restart_required: k.restart_required,
        widget: k.widget.as_ref().map(from_config_widget_view),
    }
}

fn to_schema_view(s: &ConfigSchema) -> ConfigSchemaView {
    ConfigSchemaView {
        keys: s.keys.iter().map(|(k, v)| (k.clone(), to_config_key_view(v))).collect(),
    }
}

// ---------------------------------------------------------------------------
// Live Phase 2B thread-local query bridge
// ---------------------------------------------------------------------------

fn live_phase2b_scope(
    phys_cell: &std::sync::Mutex<&mut PhysState>,
    worldspace: u32,
    regions: Option<&HashMap<FormId, fnv_game::data::RegionDef>>,
    inner: &mut dyn FnMut(),
) {
    let queries = ScriptTickPhase2bQueries::new_lazy(phys_cell, worldspace, regions);
    with_live_phase2b_queries(&queries, inner);
}

// ---------------------------------------------------------------------------
// CodemodSession impl on `codemods::Session`
// ---------------------------------------------------------------------------

impl CodemodSession for Session {
    fn is_host_active(&self) -> bool {
        self.host.is_some()
    }

    fn accepts_light_input(&self) -> bool {
        self.host.as_ref().is_some_and(|host| {
            host.try_lock().is_ok_and(|h| h.accepts_light_input())
        })
    }

    fn begin_frame(&mut self, game: &fnv_game::Game<'_>, world: &fnv_sim::World<'_>, frame: Option<u32>) {
        Session::begin_frame(self, game, world, frame);
    }

    fn game_loaded(&mut self, game: &mut fnv_game::Game<'_>) {
        Session::game_loaded(self, game);
    }

    fn tick(&mut self, game: &mut fnv_game::Game<'_>) {
        Session::tick(self, game);
    }


    fn snapshot(&self) -> BTreeMap<String, fnv_save::CodeModSaveState> {
        Session::snapshot(self)
    }

    fn loaded_version(&self, id: &str) -> Option<String> {
        Session::loaded_version(self, id).map(|v| v.to_string())
    }

    fn call_script(
        &self,
        game: &mut fnv_game::Game<'_>,
        func: &str,
        args: &[String],
        on: Option<FormId>,
    ) -> Option<Result<String, String>> {
        Session::call(self, game, func, args, on)
    }

    fn console_command(
        &mut self,
        game: &mut fnv_game::Game<'_>,
        word: &str,
        args: &[String],
    ) -> Option<Vec<String>> {
        codemods::console_command_on_session(self, game, word, args)
    }

    fn run_pre_damage(
        &mut self,
        rt: &mut Runtime,
        sim: &mut SimState,
        event: &dyn Fn(&SimState) -> PreDamageInput,
    ) -> Option<FoldedDamageOutput> {
        let host = self.host.as_ref()?;
        let mut guard = host.try_lock().ok()?;
        if !guard.has_pre_damage_subscribers() {
            return None;
        }
        // Read positions only for listeners, before with_world swaps the live world out of sim.
        let event = event(sim);
        let native = PreDamageEvent {
            attacker: event.attacker,
            target: event.target,
            base_damage: event.base_damage,
            weapon: event.weapon,
            damage_kind: to_damage_kind(event.damage_kind),
            is_critical: event.is_critical,
            is_headshot: event.is_headshot,
            hit_pos: event.hit_pos,
            blast_center: event.blast_center,
            source_pos: event.source_pos,
            victim_pos: event.victim_pos,
        };
        let folded = with_world(rt, sim, |rt| guard.run_pre_damage(Some(&mut rt.game), &native))?;
        Some(FoldedDamageOutput {
            effective_damage: folded.effective_damage,
            reflect_to_attacker: folded.reflect_to_attacker,
            cancelled: folded.cancelled,
        })
    }

    fn dispatch_custom_activate(
        &mut self,
        game: &mut fnv_game::Game<'_>,
        owner_mod_id: String,
        target: u32,
        actor: u32,
    ) {
        let Some(host) = self.host.as_ref() else { return };
        let Ok(mut guard) = host.try_lock() else { return };
        let event = fnv_codemod::phase2b::EventV02::CustomActivate {
            owner_mod_id: Some(owner_mod_id),
            target,
            actor,
        };
        guard.dispatch_event_v02(Some(game), event);
    }

    fn pipboy_input(&mut self, game: &mut fnv_game::Game<'_>, owner: &OwnerScopeKey, action: &str) {
        let Some(host) = self.host.as_ref() else { return };
        let Ok(mut guard) = host.try_lock() else { return };
        let scope = owner_key_to_scope(owner);
        guard.pipboy_input(game, &scope, action);
    }

    fn live_pipboy_page(&self) -> Option<u16> {
        self.live_pipboy_page
    }

    fn set_live_pipboy_page(&mut self, page: Option<u16>) {
        self.live_pipboy_page = page;
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

// ---------------------------------------------------------------------------
// Bridge Hook Trait Impls
// ---------------------------------------------------------------------------

impl RenderFxHooks for Phase3cBridge {
    fn suppress_vanilla_scope(&self) -> bool {
        Phase3cBridge::suppress_vanilla_scope(self)
    }
    fn hud_hidden(&self, part: &str) -> bool {
        Phase3cBridge::hud_hidden(self, part)
    }
    fn captured_owner(&self, app_open: bool) -> Option<OwnerScopeKey> {
        Phase3cBridge::captured_owner(self, app_open).map(|o| owner_scope_to_key(&o))
    }
}

impl DialogueHooks for Phase2cBridge {
    fn container_view(&self, world_ref: u32, base: u32) -> Option<ContainerView> {
        Phase2cBridge::container_view(self, world_ref, base)
    }

    fn activator_prompt(&self, world_ref: u32, base_form: Option<u32>) -> Option<ActivatorPromptView> {
        let p = Phase2cBridge::activator_prompt(self, world_ref, base_form)?;
        Some(ActivatorPromptView {
            owner_mod_id: p.owner.mod_id.to_string(),
            verb: p.verb,
            prompt_text: p.prompt_text,
        })
    }

    fn resolve_bridge_ref(&self, world_ref: u32) -> u32 {
        Phase2cBridge::resolve_bridge_ref(self, world_ref)
    }

    fn resolve_world_ref(&self, raw_ref: u32) -> u32 {
        Phase2cBridge::resolve_world_ref(self, raw_ref)
    }

    fn try_open_dialogue(
        &self,
        rt: &mut Runtime,
        sim: &mut SimState,
        actor_ref: FormId,
        actor_base: Option<u32>,
        speaker_name: &str,
    ) -> bool {
        let Some(root) = self.find_dialogue_root(actor_ref.0, actor_base, None) else {
            return false;
        };
        let guest_ref_id = self.resolve_bridge_ref(actor_ref.0);
        let evaluated = with_world(rt, sim, |rt| {
            root.choices
                .iter()
                .map(|c| evaluate_dialogue_choice(c, &mut rt.game))
                .collect::<Vec<_>>()
        });
        self.set_active_dialogue(Some(ActiveCodemodDialogue {
            owner_mod_id: root.owner.mod_id.to_string(),
            root_token: Some(root.token.get()),
            npc: guest_ref_id,
            speaker_name: speaker_name.to_owned(),
            node_id: root.node_id,
            line_text: Some(root.greeting),
            line_remaining: 0.0,
            choices: evaluated,
            selected: 0,
            close_after_line: false,
        }));
        true
    }

    fn export_runtime_forms_section(&self) -> Option<fnv_save::RuntimeFormsSection> {
        Phase2cBridge::export_runtime_forms_section(self)
    }
}

struct WorldHooksImpl {
    p2a: Option<Phase2aBridge>,
    p2c: Option<Phase2cBridge>,
    p2c1: Option<Phase2c1Bridge>,
    p3b: Option<Phase3bBridge>,
    p4c_world: Option<Phase4cWorldBridge>,
}

impl WorldHooks for WorldHooksImpl {
    fn second_action_for(&self, form_id: u32) -> Option<nvf_play::codemod_hooks::ModSecondAction> {
        self.p2c.as_ref()?.second_action_for(form_id)
    }

    fn dispatch_second_action(&self, rt: &mut nvf_play::script::Runtime, sim: &mut nvf_play::sim::SimState, mod_id: &str, target: u32) {
        crate::codemods::dispatch_second_action(rt, sim, mod_id, target);
    }

    fn revive_item_claim(&self) -> Option<fnv_sim::FormId> {
        self.p2c.as_ref()?.revive_item_claim()
    }

    fn has_interaction_provider(&self) -> bool {
        self.p3b.is_some()
    }

    fn find_targeted_portal(
        &self,
        cur_interior: Option<u32>,
        eye: [f32; 3],
        dir: [f32; 3],
        feet: [f32; 3],
        picked_ref: Option<u32>,
        picked_bridge_ref: Option<u32>,
    ) -> Option<(u32, String, f32)> {
        let p = self.p3b.as_ref()?.find_targeted_portal(
            cur_interior,
            eye,
            dir,
            feet,
            picked_ref,
            picked_bridge_ref,
        )?;
        Some((p.form_id, p.prompt_text, p.distance))
    }

    fn pick_interaction(
        &self,
        loc: Location,
        eye: [f32; 3],
        dir: [f32; 3],
        reach: f32,
        has_los: &mut dyn FnMut([f32; 3]) -> bool,
    ) -> Option<(u32, String, String, f32)> {
        self.p3b.as_ref()?.pick_interaction(loc, eye, dir, reach, has_los)
    }

    fn activate_interaction(&self, form_id: u32, loc: Location, eye: [f32; 3], reach: f32) -> bool {
        self.p3b
            .as_ref()
            .is_some_and(|b| b.activate_interaction(form_id, loc, eye, reach))
    }

    fn activate_portal(&self, form_id: u32, loc: Location, feet: [f32; 3], heading_deg: f32) -> Option<Travel> {
        self.p3b.as_ref()?.activate_portal(form_id, loc, feet, heading_deg)
    }

    fn on_phys_travel(&self, to: Location) {
        if let Some(b) = &self.p3b {
            b.on_travel(to);
        }
    }

    fn interior_cell_by_form(&self, form_id: u32) -> Option<InteriorCellView> {
        let c = self.p3b.as_ref()?.interior_cell_by_form(form_id)?;
        Some(InteriorCellView {
            owner_mod_id: c.owner.mod_id.to_string(),
            default_spawn_pos: c.spec.default_spawn.pos,
            bounds_min: c.spec.bounds_min,
            bounds_max: c.spec.bounds_max,
            shell_asset: c.spec.shell_asset,
        })
    }

    fn prepared_shell_collision(
        &self,
        mod_id: &str,
        shell_asset: &str,
    ) -> Result<Option<PreparedShellCollisionView>, String> {
        let Some(b) = &self.p3b else { return Ok(None) };
        match b.get_prepared_shell_collision(mod_id, shell_asset)? {
            Some(c) => Ok(Some(PreparedShellCollisionView { verts: c.verts, indices: c.indices })),
            None => Ok(None),
        }
    }

    fn fail_travel_invalid_asset(&self, cell_id: u32) {
        if let Some(b) = &self.p3b {
            b.fail_travel_for_cell(cell_id, FailureReason::InvalidAsset);
        }
    }

    fn confirm_phys_travel(&self, to: Location, feet: [f32; 3], heading_deg: f32) {
        if let Some(b) = &self.p3b {
            b.confirm_travel_committed(to, feet, heading_deg);
        }
    }

    fn take_force_active_quest(&self) -> Option<u32> {
        self.p2c1.as_ref()?.take_force_active_quest()
    }

    fn quests_snapshot(&self) -> Vec<CodemodQuestView> {
        self.p2c1
            .as_ref()
            .map(|b| {
                b.quests_snapshot()
                    .into_iter()
                    .map(map_quest)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn quest_by_form(&self, form_id: u32) -> Option<CodemodQuestView> {
        self.p2c1.as_ref()?.quest_by_form(form_id).map(map_quest)
    }

    fn notes_snapshot(&self) -> Vec<CodemodNoteView> {
        self.p2c1
            .as_ref()
            .map(|b| {
                b.notes_snapshot()
                    .into_iter()
                    .map(|n| CodemodNoteView {
                        form_id: n.form_id,
                        owner_mod_id: n.owner.mod_id.to_string(),
                        title: n.spec.title,
                        text: n.spec.text,
                        audio_asset: n.spec.audio_asset,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn note_by_form(&self, form_id: u32) -> Option<CodemodNoteView> {
        let n = self.p2c1.as_ref()?.note_by_form(form_id)?;
        Some(CodemodNoteView {
            form_id: n.form_id,
            owner_mod_id: n.owner.mod_id.to_string(),
            title: n.spec.title,
            text: n.spec.text,
            audio_asset: n.spec.audio_asset,
        })
    }

    fn player_effect_lines(&self) -> Vec<CodemodEffectLineView> {
        self.p2c1
            .as_ref()
            .map(|b| {
                b.player_effect_lines()
                    .into_iter()
                    .map(|e| CodemodEffectLineView {
                        name: e.name,
                        category: match e.category {
                            EffectCategory::Buff => EffectCategoryView::Buff,
                            EffectCategory::Debuff => EffectCategoryView::Debuff,
                            EffectCategory::Chem => EffectCategoryView::Chem,
                            EffectCategory::Disease => EffectCategoryView::Disease,
                        },
                        remaining_secs: e.remaining_secs,
                        modifiers: e.modifiers,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn export_world_section(&self) -> Option<fnv_save::CodemodWorldSection> {
        self.p2c1.as_ref()?.export_world_section()
    }

    fn read_mod_asset(
        &self,
        mod_id: &str,
        path: &str,
        allowed_exts: &[&str],
        max_bytes: usize,
    ) -> Result<Vec<u8>, String> {
        self.p2a
            .as_ref()
            .ok_or_else(|| "Phase2aBridge unavailable".to_string())?
            .read_mod_asset(mod_id, path, allowed_exts, max_bytes)
    }

    fn apply_hit_to_rig_proxy(&self, point: [f32; 3], damage: f32) -> Option<(f32, String)> {
        self.p4c_world.as_ref()?.apply_hit_to_rig_proxy(point, damage)
    }
}

fn map_quest(q: crate::codemod_p2c1::CodemodQuestRecord) -> CodemodQuestView {
    let is_done = q.is_done();
    CodemodQuestView {
        form_id: q.form_id,
        title: q.title,
        description: q.description,
        is_done,
        log_entry: q.log_entry,
        objectives: q
            .objectives
            .into_iter()
            .map(|(idx, o)| {
                (
                    idx,
                    CodemodObjectiveView {
                        index: idx,
                        text: o.text,
                        state: match o.state {
                            ObjectiveState::Active => ObjectiveStateView::Active,
                            ObjectiveState::Completed => ObjectiveStateView::Completed,
                            ObjectiveState::Failed => ObjectiveStateView::Failed,
                        },
                        target: match o.target {
                            ObjectiveTarget::None => ObjectiveTargetView::None,
                            ObjectiveTarget::WorldPos { worldspace, position } => {
                                ObjectiveTargetView::WorldPos { worldspace, position }
                            }
                            ObjectiveTarget::RefTarget(r) => ObjectiveTargetView::RefTarget(r),
                        },
                    },
                )
            })
            .collect(),
    }
}

impl VehicleHooks for Phase2dBridge {
    fn seat_snapshots(&self) -> Vec<VehicleSeatSnapshotView> {
        self.vehicles_snapshot()
            .into_iter()
            .map(|v| VehicleSeatSnapshotView {
                use_prompt: match v.use_prompt {
                    VehicleUsePrompt::Default => VehicleUsePromptView::Default,
                    VehicleUsePrompt::None => VehicleUsePromptView::None,
                    VehicleUsePrompt::Label(label) => VehicleUsePromptView::Label(label),
                },
                name: v.name,
                pos: v.pos,
                rot: v.rot,
                half_extents: v.half_extents,
                has_trunk: v.has_trunk,
                seats: v
                    .seats
                    .into_iter()
                    .map(|s| SeatSnapshotView {
                        role: match s.role {
                            SeatRole::Driver => SeatRoleView::Driver,
                            SeatRole::Passenger => SeatRoleView::Passenger,
                            SeatRole::Gunner => SeatRoleView::Gunner,
                        },
                        local_pos: s.local_pos,
                        occupant: s.occupant,
                    })
                    .collect(),
            })
            .collect()
    }

    fn export_vehicles_section(&self, sim: &SimState) -> Option<fnv_save::CodemodVehiclesSection> {
        self.build_save_section(sim)
    }
}

struct CombatHooksImpl {
    p2b1: Option<Phase2b1Bridge>,
    p4b: Option<Phase4bBridge>,
}

impl CombatVatsAudioHooks for CombatHooksImpl {
    fn drain_projectile_impacts(&self) -> Vec<CodemodProjectileImpactView> {
        self.p2b1
            .as_ref()
            .map(|b| {
                b.drain_projectile_impacts()
                    .into_iter()
                    .map(|i| CodemodProjectileImpactView {
                        shooter: i.shooter,
                        direct_target: i.direct_target,
                        game_pos: i.game_pos,
                        damage: i.damage,
                        impact_radius: i.impact_radius,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn drain_melee_retired(&self) -> Vec<OwnerScopeKey> {
        self.p2b1
            .as_ref()
            .map(|b| {
                b.drain_melee_retired()
                    .iter()
                    .map(owner_scope_to_key)
                    .collect()
            })
            .unwrap_or_default()
    }

    fn drain_melee_strikes(&self) -> Vec<(OwnerScopeKey, MeleeStrikeSpecView)> {
        self.p2b1
            .as_ref()
            .map(|b| {
                b.drain_melee_strikes()
                    .into_iter()
                    .map(|(owner, spec)| {
                        (
                            owner_scope_to_key(&owner),
                            MeleeStrikeSpecView {
                                damage: spec.damage,
                                reach: spec.reach,
                                delay: spec.delay,
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn drain_weapon_swaps(&self) -> Vec<(OwnerScopeKey, u32)> {
        self.p2b1
            .as_ref()
            .map(|b| {
                b.drain_weapon_swaps()
                    .into_iter()
                    .map(|(owner, item)| (owner_scope_to_key(&owner), item))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn apply_world_ref_damage(
        &self,
        ref_id: u32,
        impact_point: [f32; 3],
        impulse: [f32; 3],
        damage: f32,
    ) -> bool {
        self.p4b
            .as_ref()
            .is_some_and(|b| b.apply_world_ref_damage(ref_id, impact_point, impulse, damage))
    }

    fn vats_parts_for_target(&self, target: VatsTargetView) -> Vec<ActiveVatsPartView> {
        self.p4b
            .as_ref()
            .map(|b| {
                b.vats_parts_for_target(to_vats_target(target))
                    .into_iter()
                    .map(|(tok, p)| ActiveVatsPartView {
                        token: to_handle_id(tok),
                        display_name: p.spec.display_name,
                        hit_chance_mod: p.spec.hit_chance_mod,
                        hp: p.hp,
                        max_hp: p.spec.max_hp,
                        local_offset: p.spec.local_offset,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn bound_vats_objects(&self) -> Vec<(u32, [f32; 3])> {
        self.p4b.as_ref().map(|b| b.bound_vats_objects()).unwrap_or_default()
    }

    fn bound_object_pose(&self, ref_id: u32) -> Option<[f32; 3]> {
        self.p4b.as_ref()?.bound_object_pose(ref_id)
    }

    fn vehicle_token_for_ref(&self, ref_id: u32) -> Option<HandleId> {
        self.p4b.as_ref()?.vehicle_token_for_ref(ref_id).map(to_handle_id)
    }

    fn vehicle_binding_for_hit(&self, object: u32) -> Option<(u32, HandleId)> {
        let (reference, token) = self.p4b.as_ref()?.vehicle_binding_for_hit(object)?;
        Some((reference, to_handle_id(token)))
    }

    fn rig_token_for_ref(&self, ref_id: u32) -> Option<HandleId> {
        self.p4b.as_ref()?.rig_token_for_ref(ref_id).map(to_handle_id)
    }

    fn apply_vats_hit_with_effective(
        &self,
        token: HandleId,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)> {
        self.p4b.as_ref()?.apply_vats_hit_with_effective(from_handle_id(token), raw_damage)
    }

    fn apply_vats_hit_by_target(
        &self,
        target: VatsTargetView,
        part_name: &str,
        raw_damage: f32,
    ) -> Option<(f32, f32, bool)> {
        self.p4b
            .as_ref()?
            .apply_vats_hit_by_target(to_vats_target(target), part_name, raw_damage)
    }

    fn active_stem_descriptors(&self) -> Vec<StemDescriptorView> {
        self.p4b
            .as_ref()
            .map(|b| {
                b.active_stem_descriptors()
                    .into_iter()
                    .map(|d| StemDescriptorView {
                        handle: to_handle_id(d.handle),
                        owner_mod_id: d.owner_mod_id,
                        volume: d.volume,
                        stems: d.stems,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn radio_sources(&self) -> Option<Vec<RadioSourceView>> {
        self.p4b.as_ref()?.radio_sources()
    }

    fn reset_radio_sources(&self) {
        if let Some(bridge) = &self.p4b {
            bridge.reset_radio_sources();
        }
    }

    fn wants_stations(&self) -> bool {
        self.p4b.as_ref().is_some_and(Phase4bBridge::wants_stations)
    }

    fn set_game_stations(&self, stations: Vec<(u32, String, bool)>) {
        if let Some(bridge) = &self.p4b {
            bridge.set_game_stations(stations);
        }
    }

    fn set_radio_report(&self, lines: BTreeMap<(OwnerScopeKey, String), RadioSourceLineView>) {
        if let Some(bridge) = &self.p4b {
            // Only valid game sound paths and offsets may reach a guest.
            let lines = lines
                .into_iter()
                .filter_map(|((owner, key), line)| {
                    let line = from_radio_line_view(line);
                    fnv_codemod::phase4b::validate_source_line(&line).ok()?;
                    Some(((owner_key_to_scope(&owner), key), line))
                })
                .collect();
            bridge.set_radio_report(lines);
        }
    }

    fn active_radio_stations(&self) -> Vec<(HandleId, String, String, f32)> {
        self.p4b
            .as_ref()
            .map(|b| {
                b.active_radio_stations()
                    .into_iter()
                    .map(|(h, k, n, s)| (to_handle_id(h), k, n, s))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn note_radio_pick(&self, token: HandleId) {
        if let Some(bridge) = &self.p4b {
            bridge.note_radio_pick(from_handle_id(token));
        }
    }

    fn active_radio_playback(&self, token: HandleId) -> Option<(String, String, f32)> {
        self.p4b.as_ref()?.active_radio_playback(from_handle_id(token))
    }

    fn read_package_asset(&self, owner_mod_id: &str, asset: &str) -> Result<Vec<u8>, String> {
        self.p4b
            .as_ref()
            .ok_or_else(|| "Phase4bBridge unavailable".to_string())?
            .read_mod_asset(owner_mod_id, asset)
    }
}

// ---------------------------------------------------------------------------
// LaunchHooks Impl (backed by shared RwLock<Option<Launch>> kept in sync with Res<Launch>)
// ---------------------------------------------------------------------------

struct LaunchHooksImpl {
    launch: Arc<RwLock<Option<Launch>>>,
}

impl LaunchHooks for LaunchHooksImpl {
    fn has_launch(&self) -> bool {
        self.launch.read().unwrap().is_some()
    }

    fn start_session(
        &self,
        saved: SavedCodemods,
        game: &mut fnv_game::Game<'_>,
    ) -> Option<Box<dyn CodemodSession>> {
        let guard = self.launch.read().unwrap();
        if let Some(b2c) = guard.as_ref().and_then(|l| l.phase2c_bridge()) {
            b2c.reset_for_new_session(game.world.instance_id(), game.world.legacy_spawn_ids());
        }
        Session::start(guard.as_ref(), saved, game).map(|s| s as Box<dyn CodemodSession>)
    }

    fn restore_bridges_from_save(&self, saved: &SavedCodemods) {
        let guard = self.launch.read().unwrap();
        let Some(launch) = guard.as_ref() else {
            return;
        };
        if let Some(b2c1) = launch.phase2c1_bridge() {
            let active_mods = launch.enabled_mod_ids();
            b2c1.import_world_section(saved.codemod_world_v1.clone(), &active_mods);
        }
        if let Some(b2d) = launch.phase2d_bridge() {
            b2d.restore_from_save(saved.codemod_vehicles_v1.clone());
        }
    }

    fn plan_runtime_forms_restore(
        &self,
        rf_section: &fnv_save::RuntimeFormsSection,
    ) -> (BTreeMap<u32, u32>, BTreeSet<u32>) {
        let guard = self.launch.read().unwrap();
        let active_mods = guard
            .as_ref()
            .map(|l| l.enabled_mod_ids())
            .unwrap_or_default();
        if let Some(b2c) = guard.as_ref().and_then(|l| l.phase2c_bridge()) {
            b2c.plan_runtime_forms_restore(rf_section, &active_mods)
        } else {
            let ts = rf_section
                .bindings
                .iter()
                .filter(|b| fnv_save::is_codemod_runtime_form(b.form_id) && !active_mods.contains(&b.mod_id))
                .map(|b| b.form_id)
                .collect();
            (Default::default(), ts)
        }
    }

    fn menu_source(
        &self,
        base: Box<dyn fnv_ui::Source + Send + Sync>,
    ) -> Box<dyn fnv_ui::Source + Send + Sync> {
        let guard = self.launch.read().unwrap();
        let Some(launch) = guard.as_ref() else {
            return base;
        };
        let xml = launch.xml();
        if xml.is_empty() {
            base
        } else {
            Box::new(MenuSource::new_boxed(base, xml))
        }
    }

    fn load_menu_warnings(
        &self,
        script: Option<&ScriptState>,
        header: &fnv_save::SaveHeader,
    ) -> Vec<String> {
        let guard = self.launch.read().unwrap();
        codemods::load_menu_warnings(script, guard.as_ref(), header)
    }

    fn package_rows(&self) -> usize {
        let guard = self.launch.read().unwrap();
        let Some(launch) = guard.as_ref() else {
            return 0;
        };
        launch
            .packages()
            .map(|(id, _)| {
                1 + if launch.enabled(id) {
                    launch.schema(id).map_or(0, |s| s.keys.len())
                } else {
                    0
                }
            })
            .sum()
    }

    fn settings_rows(&self) -> Vec<CodemodSettingsRowView> {
        use fnv_util::words::tr;
        let guard = self.launch.read().unwrap();
        let Some(launch) = guard.as_ref() else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (id, package) in launch.packages() {
            let enabled = launch.enabled(id);
            let permissions = codemods::permissions(package);
            let authors = package.manifest.authors.join(", ");
            let shown_permissions = if permissions.is_empty() { tr("None") } else { &permissions };
            let mut detail = fnv_util::words::trf(
                "Author: {author}. Permissions: {permissions}.",
                &[("author", &authors), ("permissions", &shown_permissions)],
            );
            if let Some(reason) = launch.disabled_reason(id) {
                detail.push_str(&format!(" {reason}"));
            }
            rows.push(CodemodSettingsRowView {
                id: id.into(),
                key: None,
                label: format!("{id} {}", package.manifest.version),
                detail,
                value: tr(if enabled { "On" } else { "Off" }).into(),
                kind: CodemodSettingsRowKind::Package { enabled },
                available: launch.can_toggle(id),
            });
            if enabled {
                if let Some(hosts) = launch.network_hosts_display(id) {
                    let approved = launch.network_approved(id);
                    rows.push(CodemodSettingsRowView {
                        id: id.into(),
                        key: None,
                        label: "Network access".into(),
                        detail: format!("Off by default. Allowed hosts: {hosts}"),
                        value: tr(if approved { "On" } else { "Off" }).into(),
                        kind: CodemodSettingsRowKind::NetworkApproval { approved },
                        available: launch.can_toggle(id),
                    });
                }
                for (key, setting) in launch.schema(id).into_iter().flat_map(|s| &s.keys) {
                    let (kind, name) = match setting.default {
                        ConfigValue::Bool(_) => (CodemodSettingsRowKind::Bool, "Boolean"),
                        ConfigValue::Text(_) => (CodemodSettingsRowKind::Text, "Text"),
                        ConfigValue::Int(_) => (CodemodSettingsRowKind::Int, "Integer"),
                        ConfigValue::Float(_) => (CodemodSettingsRowKind::Float, "Decimal"),
                    };
                    let mut detail = tr(name).to_owned();
                    if let Some(min) = &setting.min {
                        detail.push_str(&format!("  {} {}", tr("Minimum"), codemods::config_value_text(min)));
                    }
                    if let Some(max) = &setting.max {
                        detail.push_str(&format!("  {} {}", tr("Maximum"), codemods::config_value_text(max)));
                    }
                    if let Some(description) = &setting.description {
                        detail.push_str(" · ");
                        detail.push_str(description);
                    }
                    if setting.restart_required {
                        detail.push_str(" · ");
                        detail.push_str(tr("Restart required"));
                    }
                    let label = setting.label.clone().unwrap_or_else(|| key.clone());
                    rows.push(CodemodSettingsRowView {
                        id: id.into(),
                        key: Some(key.clone()),
                        label,
                        detail,
                        value: launch.configurable_value(id, key, setting),
                        kind,
                        available: launch.can_configure(id),
                    });
                }
            }
        }
        rows
    }

    fn permissions_for(&self, id: &str) -> String {
        let guard = self.launch.read().unwrap();
        let Some(launch) = guard.as_ref() else {
            return String::new();
        };
        let out = launch
            .packages()
            .find(|(name, _)| *name == id)
            .map_or_else(String::new, |(_, pkg)| codemods::permissions(pkg));
        out
    }

    fn network_approval_info(&self, id: &str) -> Option<(String, String)> {
        let guard = self.launch.read().unwrap();
        let launch = guard.as_ref()?;
        Some((launch.network_hosts_display(id)?, launch.network_approval_signature(id)?))
    }

    fn configurable_codemods(&self) -> Vec<(String, String)> {
        let guard = self.launch.read().unwrap();
        let Some(launch) = guard.as_ref() else {
            return Vec::new();
        };
        launch
            .packages()
            .filter(|(id, _)| launch.can_configure(id) && launch.schema(id).is_some_and(|s| !s.keys.is_empty()))
            .map(|(id, pkg)| (id.to_owned(), pkg.manifest.name.clone()))
            .collect()
    }

    fn can_configure(&self, id: &str) -> bool {
        self.launch
            .read()
            .unwrap()
            .as_ref()
            .is_some_and(|launch| launch.can_configure(id))
    }

    fn schema_view(&self, id: &str) -> Option<ConfigSchemaView> {
        self.launch
            .read()
            .unwrap()
            .as_ref()
            .and_then(|launch| launch.schema(id))
            .map(to_schema_view)
    }

    fn configurable_value(&self, id: &str, key: &str, setting: &ConfigKeyView) -> String {
        let native = from_config_key_view(setting);
        self.launch
            .read()
            .unwrap()
            .as_ref()
            .map_or_else(String::new, |launch| launch.configurable_value(id, key, &native))
    }

    fn set_enabled_in_world(&self, world: &mut World, id: &str, approved: Option<&str>) -> (std::io::Result<()>, bool) {
        let Some(mut launch) = world.get_resource_mut::<Launch>() else {
            return (Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no code mod launch")), false);
        };
        let result = launch.set_enabled(id, approved);
        let applied = result.is_ok() && codemods::sync_live_session(world);
        if let Some(l) = world.get_resource::<Launch>() {
            *self.launch.write().unwrap() = Some(l.clone());
        }
        (result, applied)
    }

    fn change_config_in_world(&self, world: &mut World, id: &str, key: &str, value: &str) -> std::io::Result<()> {
        if !world.contains_resource::<Launch>() {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no code mod launch"));
        }
        let res = codemods::change_config(world, id, key, value);
        if let Some(l) = world.get_resource::<Launch>() {
            *self.launch.write().unwrap() = Some(l.clone());
        }
        res
    }

    fn set_network_approved_in_world(&self, world: &mut World, id: &str, sig: Option<&str>) -> std::io::Result<()> {
        let Some(mut launch) = world.get_resource_mut::<Launch>() else {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no code mod launch"));
        };
        let res = launch.set_network_approved(id, sig);
        if let Some(l) = world.get_resource::<Launch>() {
            *self.launch.write().unwrap() = Some(l.clone());
        }
        res
    }
}

/// Insert `Launch` AND its `CodemodLaunchHooks` mirror into `app`.
pub fn install_launch(app: &mut App, launch: Launch) {
    let mirror = Arc::new(RwLock::new(Some(launch.clone())));
    app.insert_resource(launch);
    app.insert_resource(CodemodLaunchHooks(Arc::new(LaunchHooksImpl { launch: mirror })));
}

/// Adapt a test bridge through the live combat implementation.
#[cfg(any(test, feature = "test-support"))]
pub fn combat_hooks_from_p4b(p4b: Phase4bBridge) -> CodemodCombatHooks {
    CodemodCombatHooks(Arc::new(CombatHooksImpl { p2b1: None, p4b: Some(p4b) }))
}

#[cfg(test)]
pub(crate) fn combat_hooks_from_p2b1(p2b1: Phase2b1Bridge) -> CodemodCombatHooks {
    CodemodCombatHooks(Arc::new(CombatHooksImpl { p2b1: Some(p2b1), p4b: None }))
}

#[cfg(test)]
pub(crate) fn world_hooks_from_p3b(p3b: Phase3bBridge) -> CodemodWorldHooks {
    CodemodWorldHooks(Arc::new(WorldHooksImpl {
        p2a: None,
        p2c: None,
        p2c1: None,
        p3b: Some(p3b),
        p4c_world: None,
    }))
}

#[cfg(test)]
pub(crate) fn world_hooks_from_p2c1(p2c1: Phase2c1Bridge) -> CodemodWorldHooks {
    CodemodWorldHooks(Arc::new(WorldHooksImpl {
        p2a: None,
        p2c: None,
        p2c1: Some(p2c1),
        p3b: None,
        p4c_world: None,
    }))
}

// ---------------------------------------------------------------------------
// CodemodsPlugin: registers all 21 codemod_* plugins & wires nvf-play hooks
// ---------------------------------------------------------------------------

pub struct CodemodsPlugin;

impl Plugin for CodemodsPlugin {
    fn build(&self, app: &mut App) {
        register_live_phase2b_scope(live_phase2b_scope);
        app.insert_resource(nvf_play::codemod_hooks::FailingMods(fnv_codemod::take_failing_mods));
        codemods::schedule_frame_begin(app);
        app.init_resource::<CodemodModalHooks>();
        // Keep no-launch hooks installed even when no code mod is active or --no-codemods is set,
        // so loading a save preserves parked code-mod records/versions and the load page warns.
        if !app.world().contains_resource::<CodemodLaunchHooks>() {
            app.insert_resource(CodemodLaunchHooks(Arc::new(LaunchHooksImpl {
                launch: Arc::new(RwLock::new(None)),
            })));
        }
        app.add_plugins((
            crate::codemod_p2a::CodemodPhase2aPlugin,
            crate::codemod_audio_live::CodemodAudioLivePlugin,
            crate::codemod_p2b::CodemodPhase2bPlugin,
            crate::codemod_p2b1::CodemodPhase2b1Plugin,
            crate::codemod_p2c::Phase2cPlugin,
            crate::codemod_p2c1::CodemodPhase2c1Plugin,
            crate::codemod_p2d::CodemodPhase2dPlugin,
            crate::codemod_p4b::CodemodPhase4bPlugin,
            crate::codemod_p4c_bridge::CodemodPhase4cBridgePlugin,
        ));
        app.add_systems(PreUpdate, (sync_modal_flags, sync_bridge_hooks).after(crate::codemods::FrameBegin));
    }
}

fn sync_modal_flags(
    modals: Res<CodemodModalHooks>,
    p3f: Option<Res<Phase3fBridge>>,
    p3g: Option<Res<Phase3gBridge>>,
) {
    modals.set_modal_open(p3f.as_deref().is_some_and(Phase3fBridge::has_modal_open));
    modals.set_devtools_open(p3g.as_deref().is_some_and(Phase3gBridge::is_devtools_open));
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_bridge_hooks(
    mut commands: Commands,
    (p2a, p2b1, p2c, p2c1, p2d): (
        Option<Res<Phase2aBridge>>,
        Option<Res<Phase2b1Bridge>>,
        Option<Res<Phase2cBridge>>,
        Option<Res<Phase2c1Bridge>>,
        Option<Res<Phase2dBridge>>,
    ),
    (p3b, p3c, p4b, p4c_world, launch): (
        Option<Res<Phase3bBridge>>,
        Option<Res<Phase3cBridge>>,
        Option<Res<Phase4bBridge>>,
        Option<Res<Phase4cWorldBridge>>,
        Option<Res<Launch>>,
    ),
    (has_fx, has_dlg, has_world, has_veh, has_combat, has_launch): (
        Option<Res<CodemodFxHooks>>,
        Option<Res<CodemodDialogueHooks>>,
        Option<Res<CodemodWorldHooks>>,
        Option<Res<CodemodVehicleHooks>>,
        Option<Res<CodemodCombatHooks>>,
        Option<Res<CodemodLaunchHooks>>,
    ),
) {
    if has_fx.is_none() {
        if let Some(b) = p3c.as_deref() {
            commands.insert_resource(CodemodFxHooks(Arc::new(b.clone())));
        }
    }
    if has_dlg.is_none() {
        if let Some(b) = p2c.as_deref() {
            commands.insert_resource(CodemodDialogueHooks(Arc::new(b.clone())));
        }
    }
    if has_veh.is_none() {
        if let Some(b) = p2d.as_deref() {
            commands.insert_resource(CodemodVehicleHooks(Arc::new(b.clone())));
        }
    }
    let world_added = p2a.as_ref().is_some_and(|r| r.is_added())
        || p2c.as_ref().is_some_and(|r| r.is_added())
        || p2c1.as_ref().is_some_and(|r| r.is_added())
        || p3b.as_ref().is_some_and(|r| r.is_added())
        || p4c_world.as_ref().is_some_and(|r| r.is_added());
    if (has_world.is_none() || world_added) && (p2a.is_some() || p2c.is_some() || p2c1.is_some() || p3b.is_some() || p4c_world.is_some()) {
        commands.insert_resource(CodemodWorldHooks(Arc::new(WorldHooksImpl {
            p2a: p2a.as_deref().cloned(),
            p2c: p2c.as_deref().cloned(),
            p2c1: p2c1.as_deref().cloned(),
            p3b: p3b.as_deref().cloned(),
            p4c_world: p4c_world.as_deref().cloned(),
        })));
    }
    let combat_added = p2b1.as_ref().is_some_and(|r| r.is_added())
        || p4b.as_ref().is_some_and(|r| r.is_added());
    if (has_combat.is_none() || combat_added) && (p2b1.is_some() || p4b.is_some()) {
        commands.insert_resource(CodemodCombatHooks(Arc::new(CombatHooksImpl {
            p2b1: p2b1.as_deref().cloned(),
            p4b: p4b.as_deref().cloned(),
        })));
    }
    if let Some(l) = launch.as_ref() {
        if has_launch.is_none()
            || l.is_changed()
            || !has_launch.as_ref().is_some_and(|h| h.0.has_launch())
        {
            let mirror = Arc::new(RwLock::new(Some((**l).clone())));
            commands.insert_resource(CodemodLaunchHooks(Arc::new(LaunchHooksImpl { launch: mirror })));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_code_mod_is_named_once() {
        use nvf_play::corner_messages::{CornerMessages, failing_mod_text, failing_mods};
        let mut app = App::new();
        app.insert_resource(nvf_play::codemod_hooks::FailingMods(fnv_codemod::take_failing_mods));
        app.init_resource::<CornerMessages>().add_systems(Update, failing_mods);
        fnv_codemod::mark_failing_mod_for_test("broken-test-mod", "main.luau:3: attempt to index nil with 'clock'");
        fnv_codemod::mark_failing_mod_for_test("broken-test-mod", "the visual tier's failure");
        app.update();
        fnv_codemod::mark_failing_mod_for_test("broken-test-mod", "again");
        app.update();
        let corner = app.world().resource::<CornerMessages>();
        assert_eq!(corner.total(), 1);
        assert!(failing_mod_text("broken-test-mod").contains("broken-test-mod is not working"));
    }

    #[test]
    fn live_phase2b_scope_lends_and_restores_real_spatial_queries() {
        register_live_phase2b_scope(live_phase2b_scope);
        let mut phys = nvf_play::phys::PhysState::default();
        let phys_cell = std::sync::Mutex::new(&mut phys);
        assert!(!nvf_play::codemod_hooks::live_phase2b_queries_lent());
        let inside = nvf_play::codemod_hooks::with_live_phase2b_queries_scope(
            &phys_cell,
            0,
            None,
            nvf_play::codemod_hooks::live_phase2b_queries_lent,
        );
        assert!(inside, "registered nvf-codemods scope must mark Phase 2B queries lent");
        assert!(!nvf_play::codemod_hooks::live_phase2b_queries_lent(), "Phase 2B lent flag must clear on exit");
    }

    #[test]
    fn launch_hooks_filters_configurable_codemods_and_converts_schema_view() {
        let dir = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(dir.path());
        let installed = home.root.join("codemods");
        std::fs::create_dir_all(&installed).unwrap();
        let wasm = crate::codemods::tests::fixture("", "", "");

        let write_pkg = |id: &str, name: &str, prefix: &str, perms: &str, config: Option<&str>| {
            let folder = installed.join(id);
            std::fs::create_dir_all(&folder).unwrap();
            let manifest = format!(
                "id = \"{id}\"\n\
                 name = \"{name}\"\n\
                 version = \"0.1.0\"\n\
                 api = \"0.1\"\n\
                 component = \"mod.wasm\"\n\
                 authors = [\"Test author\"]\n\
                 license = \"MIT OR Apache-2.0\"\n\
                 description = \"Test package for LaunchHooksImpl.\"\n\
                 permissions = [{perms}]\n\
                 function-prefix = \"{prefix}\"\n"
            );
            std::fs::write(folder.join("codemod.toml"), manifest).unwrap();
            std::fs::write(folder.join("mod.wasm"), &wasm).unwrap();
            if let Some(toml) = config {
                std::fs::write(folder.join("config.toml"), toml).unwrap();
            }
        };

        let simple_cfg = "[flag]\ntype = \"bool\"\ndefault = true\n";
        let rich_cfg = "\
[enabled_hud]\n\
type = \"bool\"\n\
default = true\n\
label = \"Show HUD\"\n\
category = \"Display\"\n\
description = \"Toggle the overlay.\"\n\
widget = \"toggle\"\n\
\n\
[gain]\n\
type = \"float\"\n\
default = 1.5\n\
min = 0.5\n\
max = 3.0\n\
label = \"Gain\"\n\
category = \"Audio\"\n\
description = \"Output scale.\"\n\
restart_required = true\n\
widget = \"slider\"\n\
step = 0.25\n\
decimals = 2\n\
suffix = \"x\"\n\
\n\
[retries]\n\
type = \"int\"\n\
default = 2\n\
min = 0\n\
max = 5\n\
widget = \"keybind\"\n\
\n\
[preset]\n\
type = \"text\"\n\
default = \"balanced\"\n\
widget = \"choice\"\n\
choices = [\"low\", \"balanced\", \"high\"]\n\
\n\
[tag]\n\
type = \"text\"\n\
default = \"mojave\"\n\
widget = \"text\"\n";

        write_pkg("disabled-mod", "Disabled Mod", "Dis_", "\"config\"", Some(simple_cfg));
        write_pkg("no-perm-mod", "No Perm Mod", "NoPerm_", "\"save\"", Some(simple_cfg));
        write_pkg("empty-schema-mod", "Empty Schema Mod", "Empty_", "\"config\"", None);
        write_pkg("configured-mod", "Configured Mod", "Cfg_", "\"config\"", Some(rich_cfg));

        let vfs = Arc::new(fnv_vfs::Vfs::open(&home.root, &[]).unwrap());
        let mut launch = Launch::discover(Some(&home), vfs, &[], None).unwrap();
        // Enable every package except `disabled-mod`.
        for (id, perm) in [
            ("no-perm-mod", "save"),
            ("empty-schema-mod", "config"),
            ("configured-mod", "config"),
        ] {
            launch.set_enabled(id, Some(perm)).unwrap();
        }

        let mut app = App::new();
        install_launch(&mut app, launch);
        let hooks = app.world().resource::<CodemodLaunchHooks>();

        // Only enabled + `config` permission + non-empty schema qualifies.
        assert_eq!(
            hooks.0.configurable_codemods(),
            vec![("configured-mod".to_owned(), "Configured Mod".to_owned())]
        );
        assert!(!hooks.0.can_configure("disabled-mod"));
        assert!(!hooks.0.can_configure("no-perm-mod"));
        assert!(hooks.0.can_configure("empty-schema-mod"));
        assert!(hooks.0.can_configure("configured-mod"));
        assert!(hooks.0.schema_view("empty-schema-mod").is_none_or(|s| s.keys.is_empty()));
        assert!(hooks.0.schema_view("missing-mod").is_none());

        // `to_schema_view` preserves every field, value type, and widget variant.
        let view = hooks.0.schema_view("configured-mod").expect("schema view");
        assert_eq!(view.keys.len(), 5);

        let hud = &view.keys["enabled_hud"];
        assert_eq!(hud.default, ConfigValueView::Bool(true));
        assert_eq!(hud.min, None);
        assert_eq!(hud.max, None);
        assert_eq!(hud.label.as_deref(), Some("Show HUD"));
        assert_eq!(hud.category.as_deref(), Some("Display"));
        assert_eq!(hud.description.as_deref(), Some("Toggle the overlay."));
        assert!(!hud.restart_required);
        assert_eq!(hud.widget, Some(ConfigWidgetView::Toggle));

        let gain = &view.keys["gain"];
        assert_eq!(gain.default, ConfigValueView::Float(1.5));
        assert_eq!(gain.min, Some(ConfigValueView::Float(0.5)));
        assert_eq!(gain.max, Some(ConfigValueView::Float(3.0)));
        assert_eq!(gain.label.as_deref(), Some("Gain"));
        assert_eq!(gain.category.as_deref(), Some("Audio"));
        assert_eq!(gain.description.as_deref(), Some("Output scale."));
        assert!(gain.restart_required);
        assert_eq!(
            gain.widget,
            Some(ConfigWidgetView::Slider {
                step: 0.25,
                decimals: 2,
                suffix: Some("x".to_owned()),
            })
        );
        assert_eq!(hooks.0.configurable_value("configured-mod", "gain", gain), "1.5");

        let retries = &view.keys["retries"];
        assert_eq!(retries.default, ConfigValueView::Int(2));
        assert_eq!(retries.min, Some(ConfigValueView::Int(0)));
        assert_eq!(retries.max, Some(ConfigValueView::Int(5)));
        assert_eq!(retries.widget, Some(ConfigWidgetView::Keybind));

        let preset = &view.keys["preset"];
        assert_eq!(preset.default, ConfigValueView::Text("balanced".to_owned()));
        assert_eq!(
            preset.widget,
            Some(ConfigWidgetView::Choice(vec![
                "low".to_owned(),
                "balanced".to_owned(),
                "high".to_owned(),
            ]))
        );

        let tag = &view.keys["tag"];
        assert_eq!(tag.default, ConfigValueView::Text("mojave".to_owned()));
        assert_eq!(tag.widget, Some(ConfigWidgetView::Text));
    }
}
