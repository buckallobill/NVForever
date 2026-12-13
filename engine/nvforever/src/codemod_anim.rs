//! Owned animation clip layers, bone-attached props, and quantized weather-tick observer
//! for Code Mods 0.2 Phase 2B (`animations` + `weather-tick` hook).
//!
//! - Owned `.kf` clip layers ([`CodemodAnimState::play_anim`] / [`CodemodAnimState::stop_anim`])
//!   advance cleanly and publish via [`BlendPlayer::script_layers`] strictly in
//!   [`BoneOverrideSystems::BeforeRecord`] (before [`BoneOverrideSystems::Record`]), so M4c
//!   `visual-bones` layers right on top without breaking pose restoration.
//! - Bone-attached props ([`CodemodAnimState::attach_prop_to_bone`] / [`CodemodAnimState::detach_prop`])
//!   follow [`crate::anim_objects`] conventions, parenting spawned mesh roots to resolved live
//!   bone entities with automatic rebind on rig replacement and auto-despawn on detach or
//!   owner retirement.

// Stage 1 engine subsystem: public API entry points are consumed by Stage 2 WIT bindings.
#![allow(dead_code)]

use crate::limbs::ActorRig;
use crate::player_body::{PlayerBody, PlayerThirdLayer};
use crate::sky::SkyState;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_assets::actor::{ActorCtx, ActorParts, PreparedSkeleton, bind_clip};
use nvf_assets::anim_play::{BlendPlayer, BoundClip, Clip, ScriptLayer};
use nvf_assets::bone_overrides::BoneOverrideSystems;
use nvf_assets::model::ModelCtx;
use nvf_play::codemod_p2b::{Phase2bEventQueue, Phase2bHook};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Maximum clip playback speed multiplier [design].
pub const MAX_ANIM_SPEED: f32 = 10.0;
/// Maximum simultaneous active animation clips per owner [design].
pub const MAX_ANIMS_PER_OWNER: usize = 32;
/// Maximum simultaneous attached bone props per owner [design].
pub const MAX_PROPS_PER_OWNER: usize = 32;

/// Why an animation or bone-prop request was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimError {
    EmptyOwner,
    EmptyAsset,
    EmptyBone,
    InvalidParameter,
    OwnerQuota,
}

/// Request parameters for playing an owned `.kf` animation clip layer.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayAnimRequest {
    pub owner: String,
    pub target_ref: FormId,
    pub asset_path: String,
    /// Blend priority layer (higher wins over lower-priority tracks).
    pub layer: i32,
    /// Blend-in duration in seconds (`0.0` = immediate full weight).
    pub blend_in: f32,
    /// Playback speed multiplier (`> 0.0`, finite).
    pub speed: f32,
    pub looping: bool,
}

/// One active owned animation clip instance.
#[derive(Debug, Clone)]
pub struct ActiveAnim {
    #[allow(dead_code)]
    pub handle: u64,
    pub owner: String,
    pub target_ref: FormId,
    pub asset_path: String,
    pub layer: i32,
    pub blend_in: f32,
    pub speed: f32,
    pub looping: bool,
    /// Sequence playback time in seconds (from `clip.start`).
    pub time: f32,
    /// Current effective blend weight in `[0.0, 1.0]`.
    pub weight: f32,
    /// Elapsed wall time since clip started (for blend-in).
    pub elapsed: f32,
    /// Blend-out state when `stop_anim` was called with `blend_out > 0`.
    pub stopping: Option<BlendOut>,
    /// Loaded raw clip cache (optional for headless tests without VFS).
    pub loaded_clip: Option<Arc<Clip>>,
    /// Set once if VFS failed to load `asset_path` so we never retry every frame.
    pub load_failed: bool,
    /// Bound clip cached against the target rig entity `(rig_entity, bound)`.
    pub bound: Option<(Entity, Arc<BoundClip>)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendOut {
    pub start_weight: f32,
    pub elapsed: f32,
    pub duration: f32,
}

impl ActiveAnim {
    /// Advance clip time and blend-in/out weight by `dt` seconds.
    /// Returns `false` when the clip has finished and should be removed.
    pub fn advance(&mut self, dt: f32, clip_duration: Option<f32>) -> bool {
        if !(dt.is_finite() && dt >= 0.0) {
            return true;
        }
        self.elapsed += dt;
        self.time += dt * self.speed;

        if let Some(dur) = clip_duration.filter(|&d| d > 1e-4) {
            if self.looping {
                self.time = self.time.rem_euclid(dur);
            } else if self.time >= dur {
                self.time = dur;
                if self.stopping.is_none() {
                    return false;
                }
            }
        }

        if let Some(out) = self.stopping.as_mut() {
            out.elapsed += dt;
            if out.duration <= 1e-4 || out.elapsed >= out.duration {
                self.weight = 0.0;
                return false;
            }
            let frac = 1.0 - (out.elapsed / out.duration).clamp(0.0, 1.0);
            self.weight = (out.start_weight * frac).clamp(0.0, 1.0);
        } else if self.blend_in <= 1e-4 {
            self.weight = 1.0;
        } else {
            self.weight = (self.elapsed / self.blend_in).clamp(0.0, 1.0);
        }
        true
    }
}

/// Request parameters for attaching a mesh prop to a live actor skeleton bone.
#[derive(Debug, Clone, PartialEq)]
pub struct AttachPropRequest {
    pub owner: String,
    pub target_ref: FormId,
    pub bone_name: String,
    pub mesh_asset: String,
    pub local_transform: Transform,
}

/// One active owned bone-attached prop.
#[derive(Debug, Clone)]
pub struct AttachedProp {
    #[allow(dead_code)]
    pub handle: u64,
    pub owner: String,
    pub target_ref: FormId,
    pub bone_name: String,
    pub mesh_asset: String,
    pub local_transform: Transform,
    /// Live rig entity and parent bone entity currently hosting `spawned_root`.
    pub bound_rig: Option<(Entity, Entity)>,
    /// Spawned prop root entity (parented under the resolved bone entity).
    pub spawned_root: Option<Entity>,
    /// Resolved bone name (case-matched from skeleton, or `<root>` fallback).
    pub resolved_bone: Option<String>,
}

/// Resolve a bone index in `skel` case-insensitively, falling back to root index `0`.
pub fn resolve_bone_index(skel: &PreparedSkeleton, bone_name: &str) -> usize {
    skel.by_name
        .get(bone_name)
        .or_else(|| {
            skel.by_name
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(bone_name))
                .map(|(_, v)| v)
        })
        .copied()
        .unwrap_or(0)
}

/// Owner-scoped Phase 2B animation clip layer & bone-prop state.
#[derive(Resource, Debug, Default)]
pub struct CodemodAnimState {
    next_handle: u64,
    /// Active owned clip layers keyed by monotonic handle ID.
    pub anims: BTreeMap<u64, ActiveAnim>,
    /// Active owned bone-attached props keyed by monotonic handle ID.
    pub props: BTreeMap<u64, AttachedProp>,
    /// Entities queued for despawn on next drive pass (from detach/retire/rig replacement).
    pub pending_despawns: Vec<Entity>,
    /// Exact `Arc<BoundClip>` pointers pushed by `codemod_anim` onto each rig's
    /// `BlendPlayer::script_layers` on the previous frame, so cleanup removes ONLY
    /// codemod-owned layers by pointer identity without ever touching vanilla
    /// `ActivateAnim` / `idles::play_npc_sequences` layers.
    pub touched_rigs: HashMap<Entity, Vec<Arc<BoundClip>>>,
}

impl CodemodAnimState {
    fn alloc_handle(&mut self) -> u64 {
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        self.next_handle
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.anims.is_empty() && self.props.is_empty() && self.pending_despawns.is_empty()
    }

    /// Start an owned `.kf` animation clip layer on `target_ref`.
    pub fn play_anim(&mut self, req: PlayAnimRequest) -> Result<u64, AnimError> {
        if req.owner.is_empty() {
            return Err(AnimError::EmptyOwner);
        }
        if req.asset_path.is_empty() {
            return Err(AnimError::EmptyAsset);
        }
        if !req.blend_in.is_finite()
            || req.blend_in < 0.0
            || !req.speed.is_finite()
            || req.speed <= 0.0
            || req.speed > MAX_ANIM_SPEED
        {
            return Err(AnimError::InvalidParameter);
        }
        let owner_count = self.anims.values().filter(|a| a.owner == req.owner).count();
        if owner_count >= MAX_ANIMS_PER_OWNER {
            return Err(AnimError::OwnerQuota);
        }
        let handle = self.alloc_handle();
        let initial_weight = if req.blend_in <= 1e-4 { 1.0 } else { 0.0 };
        self.anims.insert(
            handle,
            ActiveAnim {
                handle,
                owner: req.owner,
                target_ref: req.target_ref,
                asset_path: req.asset_path,
                layer: req.layer,
                blend_in: req.blend_in,
                speed: req.speed,
                looping: req.looping,
                time: 0.0,
                weight: initial_weight,
                elapsed: 0.0,
                stopping: None,
                loaded_clip: None,
                load_failed: false,
                bound: None,
            },
        );
        Ok(handle)
    }

    /// Stop an owned animation clip layer (immediately when `blend_out <= 0`, else smooth fade-out).
    pub fn stop_anim(&mut self, owner: &str, handle: u64, blend_out: f32) -> bool {
        if !blend_out.is_finite() || blend_out < 0.0 {
            return false;
        }
        let Some(anim) = self.anims.get_mut(&handle) else {
            return false;
        };
        if anim.owner != owner {
            return false;
        }
        if blend_out <= 1e-4 {
            self.anims.remove(&handle);
        } else {
            anim.stopping = Some(BlendOut {
                start_weight: anim.weight,
                elapsed: 0.0,
                duration: blend_out,
            });
        }
        true
    }

    /// Register an owned bone-attached prop on `target_ref`.
    pub fn attach_prop_to_bone(&mut self, req: AttachPropRequest) -> Result<u64, AnimError> {
        if req.owner.is_empty() {
            return Err(AnimError::EmptyOwner);
        }
        if req.bone_name.is_empty() {
            return Err(AnimError::EmptyBone);
        }
        if req.mesh_asset.is_empty() {
            return Err(AnimError::EmptyAsset);
        }
        let t = req.local_transform;
        if !t.translation.is_finite() || !t.rotation.is_finite() || !t.scale.is_finite() {
            return Err(AnimError::InvalidParameter);
        }
        let owner_count = self.props.values().filter(|p| p.owner == req.owner).count();
        if owner_count >= MAX_PROPS_PER_OWNER {
            return Err(AnimError::OwnerQuota);
        }
        let handle = self.alloc_handle();
        self.props.insert(
            handle,
            AttachedProp {
                handle,
                owner: req.owner,
                target_ref: req.target_ref,
                bone_name: req.bone_name,
                mesh_asset: req.mesh_asset,
                local_transform: req.local_transform,
                bound_rig: None,
                spawned_root: None,
                resolved_bone: None,
            },
        );
        Ok(handle)
    }

    /// Detach an owned bone-attached prop and queue its spawned entity for despawn.
    #[allow(dead_code)]
    pub fn detach_prop(&mut self, owner: &str, handle: u64) -> bool {
        let Some(prop) = self.props.get(&handle) else {
            return false;
        };
        if prop.owner != owner {
            return false;
        }
        if let Some(removed) = self.props.remove(&handle) {
            if let Some(root) = removed.spawned_root {
                self.pending_despawns.push(root);
            }
            return true;
        }
        false
    }

    /// Retire every active clip layer and attached bone prop belonging to `owner`.
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let before_anims = self.anims.len();
        self.anims.retain(|_, a| a.owner != owner);
        let mut removed = before_anims - self.anims.len();

        let prop_handles: Vec<u64> = self
            .props
            .iter()
            .filter(|(_, p)| p.owner == owner)
            .map(|(&h, _)| h)
            .collect();
        for h in prop_handles {
            if let Some(p) = self.props.remove(&h) {
                if let Some(root) = p.spawned_root {
                    self.pending_despawns.push(root);
                }
                removed += 1;
            }
        }
        removed
    }
}

/// Resolve a live `(rig_entity, ActorRig, is_player_third)` for `target_ref`.
fn resolve_live_rig(
    target_ref: FormId,
    rigs: &Query<(Entity, &ActorRig)>,
    player_body: Option<&PlayerBody>,
) -> Option<(Entity, ActorRig, bool)> {
    if target_ref == FormId::PLAYER_REF {
        if let Some((e, rig)) = player_body.and_then(PlayerBody::third_rig) {
            return Some((e, rig, true));
        }
    }
    rigs.iter()
        .find(|(_, r)| r.reference == target_ref.0)
        .map(|(e, r)| (e, r.clone(), false))
}

/// Core animation layer driver (shared by [`drive_codemod_anims`] and headless tests).
#[allow(clippy::too_many_arguments)]
pub fn apply_codemod_anim_layers(
    dt: f32,
    state: &mut CodemodAnimState,
    player_body: Option<&PlayerBody>,
    rigs: &Query<(Entity, &ActorRig)>,
    players: &mut Query<&mut BlendPlayer>,
    transforms: &mut Query<&mut Transform>,
    scratch: &mut Vec<(usize, Transform)>,
    mut load_clip: impl FnMut(&str) -> Option<Arc<Clip>>,
) {
    // 1. Cleanly strip ONLY codemod-owned layers pushed on the previous frame by `Arc::ptr_eq`
    //    identity so vanilla `script_layers` (e.g. `ActivateAnim` / `play_npc_sequences`) are
    //    never clobbered even when rebuilt between frames.
    let previously_touched: Vec<(Entity, Vec<Arc<BoundClip>>)> = state.touched_rigs.drain().collect();
    let mut needs_repose: Vec<Entity> = Vec::new();
    for (rig_entity, owned_clips) in previously_touched {
        if owned_clips.is_empty() {
            continue;
        }
        if let Ok(mut bp) = players.get_mut(rig_entity) {
            let before = bp.script_layers.len();
            bp.script_layers
                .retain(|l| !owned_clips.iter().any(|p| Arc::ptr_eq(&l.clip, p)));
            if bp.script_layers.len() != before {
                needs_repose.push(rig_entity);
            }
        }
    }

    if state.anims.is_empty() {
        for rig_entity in needs_repose {
            if let Ok(mut bp) = players.get_mut(rig_entity) {
                bp.pose(scratch, transforms);
            }
        }
        return;
    }

    let dt = dt.max(0.0);
    let mut finished = Vec::new();
    let mut newly_touched: HashMap<Entity, Vec<Arc<BoundClip>>> = HashMap::new();

    for (&handle, anim) in &mut state.anims {
        // Lazily load `.kf` clip once from VFS; mark failed loads so we never retry every frame.
        if anim.loaded_clip.is_none() && !anim.load_failed {
            match load_clip(&anim.asset_path) {
                Some(clip) => anim.loaded_clip = Some(clip),
                None => {
                    anim.load_failed = true;
                    finished.push(handle);
                    continue;
                }
            }
        }
        let duration = anim.loaded_clip.as_ref().map(|c| c.length());
        if !anim.advance(dt, duration) {
            finished.push(handle);
            continue;
        }
        let Some(clip) = anim.loaded_clip.as_ref() else {
            continue;
        };
        let Some((rig_entity, rig, _)) = resolve_live_rig(anim.target_ref, rigs, player_body) else {
            anim.bound = None;
            continue;
        };
        let bound = match anim.bound.as_ref() {
            Some((cached_entity, b)) if *cached_entity == rig_entity => b.clone(),
            _ => {
                let b = Arc::new(bind_clip(&rig.skel, Arc::clone(clip)));
                anim.bound = Some((rig_entity, Arc::clone(&b)));
                b
            }
        };
        if let Ok(mut bp) = players.get_mut(rig_entity) {
            bp.script_layers.push(ScriptLayer {
                clip: Arc::clone(&bound),
                time: anim.time,
                weight: anim.weight,
                priority: anim.layer,
                additive: None,
            });
            newly_touched.entry(rig_entity).or_default().push(bound);
        }
    }

    for h in finished {
        state.anims.remove(&h);
    }

    // Re-pose every touched rig (including rigs whose last codemod clip just ended) BEFORE Record!
    let mut to_pose: Vec<Entity> = newly_touched.keys().copied().collect();
    for e in needs_repose {
        if !newly_touched.contains_key(&e) {
            to_pose.push(e);
        }
    }
    for rig_entity in to_pose {
        if let Ok(mut bp) = players.get_mut(rig_entity) {
            bp.pose(scratch, transforms);
        }
    }
    state.touched_rigs = newly_touched;
}

/// Advance owned `.kf` clip layers and publish them onto `BlendPlayer::script_layers`
/// strictly before `BoneOverrideSystems::Record` so M4c `visual-bones` layers right on top.
#[allow(clippy::too_many_arguments)]
pub fn drive_codemod_anims(
    time: Res<Time>,
    mut state: ResMut<CodemodAnimState>,
    mut parts: ResMut<ActorParts>,
    mut models: ModelCtx,
    player_body: Option<Res<PlayerBody>>,
    rigs: Query<(Entity, &ActorRig)>,
    mut players: Query<&mut BlendPlayer>,
    mut transforms: Query<&mut Transform>,
    mut scratch: Local<Vec<(usize, Transform)>>,
) {
    let mut actor_ctx = ActorCtx { cache: &mut parts, models: &mut models };
    apply_codemod_anim_layers(
        time.delta_secs(),
        &mut state,
        player_body.as_deref(),
        &rigs,
        &mut players,
        &mut transforms,
        &mut scratch,
        |path| actor_ctx.clip(path),
    );
}

/// Synchronize owned bone-attached props onto live resolved bone entities (modeled on
/// `anim_objects::attach_model`), auto-despawning on detach, owner retirement, or rig swap.
#[allow(clippy::too_many_arguments)]
pub fn drive_codemod_props(
    mut commands: Commands,
    mut state: ResMut<CodemodAnimState>,
    mut models: ModelCtx,
    player_body: Option<Res<PlayerBody>>,
    rigs: Query<(Entity, &ActorRig)>,
    mut prop_transforms: Query<&mut Transform>,
) {
    sync_codemod_props(
        &mut commands,
        &mut state,
        Some(&mut models),
        player_body.as_deref(),
        &rigs,
        &mut prop_transforms,
    );
}

#[allow(clippy::too_many_arguments)]
fn sync_codemod_props(
    commands: &mut Commands,
    state: &mut CodemodAnimState,
    mut models: Option<&mut ModelCtx>,
    player_body: Option<&PlayerBody>,
    rigs: &Query<(Entity, &ActorRig)>,
    prop_transforms: &mut Query<&mut Transform>,
) {
    // 1. Flush queued despawns from detach/retire.
    for entity in state.pending_despawns.drain(..) {
        if let Ok(mut ec) = commands.get_entity(entity) {
            ec.despawn();
        }
    }
    if state.props.is_empty() {
        return;
    }

    let third_layer = player_body.map(PlayerBody::third_person_layer);

    for prop in state.props.values_mut() {
        let Some((rig_entity, rig, is_player_third)) =
            resolve_live_rig(prop.target_ref, rigs, player_body)
        else {
            if let Some(old_root) = prop.spawned_root.take() {
                if let Ok(mut ec) = commands.get_entity(old_root) {
                    ec.despawn();
                }
            }
            prop.bound_rig = None;
            continue;
        };

        let bone_idx = resolve_bone_index(&rig.skel, &prop.bone_name);
        let Some(&bone_entity) = rig.nodes.get(bone_idx) else {
            continue;
        };

        // Already attached to this exact rig + bone entity: just sync local_transform if edited.
        if prop.bound_rig == Some((rig_entity, bone_entity)) {
            if let Some(root) = prop.spawned_root {
                if let Ok(mut t) = prop_transforms.get_mut(root) {
                    if *t != prop.local_transform {
                        *t = prop.local_transform;
                    }
                }
            }
            continue;
        }

        // Rig replaced or bone changed: despawn stale attachment before re-attaching.
        if let Some(old_root) = prop.spawned_root.take() {
            if let Ok(mut ec) = commands.get_entity(old_root) {
                ec.despawn();
            }
        }

        let resolved_name = rig
            .skel
            .names
            .get(bone_idx)
            .and_then(|n| n.clone())
            .unwrap_or_else(|| "<root>".to_string());

        let spawned_root = if let Some(prepared) = models.as_deref_mut().and_then(|m| m.model(&prop.mesh_asset)) {
            if let Some(part) = prepared.rig.as_ref() {
                let (root, _, _, all_entities) = part.spawn_indexed(
                    commands,
                    bone_entity,
                    prop.local_transform,
                    &prop.mesh_asset,
                    0.0,
                    part.idle.as_ref(),
                );
                if is_player_third {
                    if let Some(ref layer) = third_layer {
                        for &e in &all_entities {
                            commands.entity(e).insert((layer.clone(), PlayerThirdLayer));
                        }
                    }
                }
                root
            } else {
                let root = commands
                    .spawn((prop.local_transform, Visibility::Inherited, ChildOf(bone_entity)))
                    .id();
                if is_player_third {
                    if let Some(ref layer) = third_layer {
                        commands.entity(root).insert((layer.clone(), PlayerThirdLayer));
                    }
                }
                root
            }
        } else {
            // Headless/mock mode without loaded VFS models: still parent a live Transform node under the bone!
            commands
                .spawn((prop.local_transform, Visibility::Inherited, ChildOf(bone_entity)))
                .id()
        };

        prop.bound_rig = Some((rig_entity, bone_entity));
        prop.spawned_root = Some(spawned_root);
        prop.resolved_bone = Some(resolved_name);
    }
}

/// Compute quantized game-minute step from `(days_passed, hour)` for deterministic `weather-tick`.
pub fn weather_clock_quantum(days_passed: f32, hour: f32) -> u64 {
    let total_hours = (f64::from(days_passed.max(0.0)) * 24.0 + f64::from(hour.clamp(0.0, 24.0))).max(0.0);
    (total_hours * 60.0 + 1e-4).floor() as u64
}

/// Observe effective sky weather at quantized game-minute boundaries without editing `sky.rs`.
pub fn observe_weather_tick(
    sky: Option<Res<SkyState>>,
    location: Option<Res<nvf_play::Location>>,
    queue: Option<ResMut<Phase2bEventQueue>>,
) {
    let (Some(sky), Some(mut queue)) = (sky, queue) else {
        return;
    };
    if !queue.wants(Phase2bHook::WeatherTick) {
        return;
    }
    let worldspace = location.as_deref().map_or(0, |l| l.world);
    let real_hour = sky.real_hour();
    let quantum = weather_clock_quantum(sky.days_passed, real_hour);
    queue.record_weather_quantum(
        worldspace,
        sky.weather.form_id,
        sky.prev.as_ref().map(|w| w.form_id),
        sky.fade,
        real_hour,
        quantum,
    );
}

/// Maps `(OwnerScope, HandleToken)` from `Phase2bBridge` to `CodemodAnimState` handles.
#[derive(Resource, Default)]
pub struct CodemodAnimBridgeMap {
    anims: BTreeMap<(nvf_play::codemod_p2a::fnv_codemod::modifiers::OwnerScope, nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken), u64>,
    props: BTreeMap<(nvf_play::codemod_p2a::fnv_codemod::modifiers::OwnerScope, nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken), u64>,
}

/// Drain `Phase2bBridge::drain_anim()` into `CodemodAnimState` and report finished
/// non-looping animation handles back to the host for quota reclamation.
pub fn sync_phase2b_anim_bridge(
    bridge: Option<Res<nvf_play::codemod_p2b::Phase2bBridge>>,
    mut state: ResMut<CodemodAnimState>,
    mut map: ResMut<CodemodAnimBridgeMap>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleKind;
    use nvf_play::codemod_p2a::fnv_codemod::phase2b::{Phase2bAction, Phase2bCommand};
    use nvf_play::codemod_p2a::fnv_codemod::ScopeEvent;

    for action in bridge.drain_anim() {
        match action {
            Phase2bAction::Command(cmd) => match cmd {
                Phase2bCommand::PlayAnim {
                    owner,
                    token,
                    target,
                    asset_or_kf,
                    layer,
                    blend_in,
                    speed,
                    loop_anim,
                } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    if let Ok(h) = state.play_anim(PlayAnimRequest {
                        owner: okey,
                        target_ref: FormId(target),
                        asset_path: asset_or_kf,
                        layer: i32::from(layer),
                        blend_in,
                        speed,
                        looping: loop_anim,
                    }) {
                        map.anims.insert((owner, token), h);
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                Phase2bCommand::StopAnim {
                    owner,
                    token,
                    blend_out,
                } => {
                    if let Some(h) = map.anims.remove(&(owner.clone(), token)) {
                        let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                        state.stop_anim(&okey, h, blend_out);
                    }
                }
                Phase2bCommand::AttachPropToBone {
                    owner,
                    token,
                    target,
                    bone_name,
                    mesh_asset,
                    local_transform,
                } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    let raw_q = Quat::from_array(local_transform.rotation);
                    let rotation = if raw_q.length_squared() > 1e-12 {
                        raw_q.normalize()
                    } else {
                        Quat::IDENTITY
                    };
                    let tf = Transform {
                        translation: Vec3::from_array(local_transform.translation),
                        rotation,
                        scale: Vec3::splat(local_transform.scale),
                    };
                    if let Ok(h) = state.attach_prop_to_bone(AttachPropRequest {
                        owner: okey,
                        target_ref: FormId(target),
                        bone_name,
                        mesh_asset,
                        local_transform: tf,
                    }) {
                        map.props.insert((owner, token), h);
                    } else {
                        bridge.report_finished_handle(owner, token);
                    }
                }
                _ => {}
            },
            Phase2bAction::Scope(event) => match event {
                ScopeEvent::HandlesReleased { owner, released } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    for (token, res) in released {
                        match res.kind {
                            HandleKind::Animation => {
                                if let Some(h) = map.anims.remove(&(owner.clone(), token)) {
                                    state.stop_anim(&okey, h, 0.0);
                                }
                            }
                            HandleKind::AttachedProp => {
                                if let Some(h) = map.props.remove(&(owner.clone(), token)) {
                                    state.detach_prop(&okey, h);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                ScopeEvent::OwnerRetired { owner, .. } => {
                    let okey = nvf_play::codemod_p2b::owner_scope_key(&owner);
                    map.anims.retain(|(o, _), _| o != &owner);
                    map.props.retain(|(o, _), _| o != &owner);
                    state.retire_owner(&okey);
                }
                ScopeEvent::LayersCleared { .. } => {}
            },
        }
    }

    // Reclaim finished non-looping animation handles back to OwnedHandleRegistry.
    let mut finished = Vec::new();
    map.anims.retain(|(owner, token), h| {
        if state.anims.contains_key(h) {
            true
        } else {
            finished.push((owner.clone(), *token));
            false
        }
    });
    for (owner, token) in finished {
        bridge.report_finished_handle(owner, token);
    }
}

pub struct CodemodAnimPlugin;

impl Plugin for CodemodAnimPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CodemodAnimState>()
            .init_resource::<CodemodAnimBridgeMap>()
            .add_systems(
                PostUpdate,
                (sync_phase2b_anim_bridge, drive_codemod_anims, drive_codemod_props)
                    .chain()
                    .in_set(BoneOverrideSystems::BeforeRecord)
                    .run_if(resource_exists::<ActorParts>)
                    .run_if(resource_exists::<nvf_assets::GameData>),
            )
            .add_systems(
                Update,
                observe_weather_tick.after(crate::sky::update_sky),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_assets::bone_overrides::BoneOverridePlugin;

    #[test]
    fn codemod_anim_schedules_strictly_before_bone_override_record_and_visual() {
        #[derive(Resource, Default)]
        struct Trace(Vec<&'static str>);

        fn mark_anim(mut t: ResMut<Trace>) {
            t.0.push("codemod_anim");
        }
        fn mark_record(mut t: ResMut<Trace>) {
            t.0.push("record");
        }
        fn mark_visual(mut t: ResMut<Trace>) {
            t.0.push("visual");
        }

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(BoneOverridePlugin);
        app.init_resource::<Trace>();
        app.init_resource::<CodemodAnimState>();
        app.add_systems(
            PostUpdate,
            (
                mark_anim.in_set(BoneOverrideSystems::BeforeRecord),
                mark_record.in_set(BoneOverrideSystems::Record),
                mark_visual.in_set(BoneOverrideSystems::Visual),
            ),
        );
        app.update();

        let trace = &app.world().resource::<Trace>().0;
        let idx_anim = trace.iter().position(|&s| s == "codemod_anim").unwrap();
        let idx_rec = trace.iter().position(|&s| s == "record").unwrap();
        let idx_vis = trace.iter().position(|&s| s == "visual").unwrap();
        assert!(idx_anim < idx_rec && idx_rec < idx_vis, "unexpected order: {trace:?}");
    }

    #[test]
    fn anim_clip_lifecycle_blend_in_loop_blend_out_and_owner_retire() {
        let mut st = CodemodAnimState::default();
        assert_eq!(
            st.play_anim(PlayAnimRequest {
                owner: String::new(),
                target_ref: FormId::PLAYER_REF,
                asset_path: "meshes/anim.kf".into(),
                layer: 10,
                blend_in: 0.2,
                speed: 1.0,
                looping: false,
            }),
            Err(AnimError::EmptyOwner)
        );

        let h1 = st
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId::PLAYER_REF,
                asset_path: "meshes/swing.kf".into(),
                layer: 5,
                blend_in: 0.2,
                speed: 2.0,
                looping: true,
            })
            .unwrap();
        let anim = st.anims.get_mut(&h1).unwrap();
        assert_eq!(anim.weight, 0.0);
        // Halfway through 0.2s blend-in -> weight 0.5, time advances at 2.0x speed.
        assert!(anim.advance(0.1, Some(1.0)));
        assert!((anim.weight - 0.5).abs() < 1e-4);
        assert!((anim.time - 0.2).abs() < 1e-4);
        // Complete blend-in and wrap around looping duration 1.0.
        assert!(anim.advance(0.5, Some(1.0)));
        assert!((anim.weight - 1.0).abs() < 1e-4);
        assert!((anim.time - 0.2).abs() < 1e-4);

        // Wrong owner cannot stop h1.
        assert!(!st.stop_anim("other_mod", h1, 0.2));
        // Right owner starts 0.2s blend-out.
        assert!(st.stop_anim("web_mod", h1, 0.2));
        assert!(st.anims.get_mut(&h1).unwrap().advance(0.1, Some(1.0)));
        assert!((st.anims.get(&h1).unwrap().weight - 0.5).abs() < 1e-4);
        assert!(!st.anims.get_mut(&h1).unwrap().advance(0.15, Some(1.0)));

        // Owner retirement removes remaining animations.
        let h2 = st
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId::PLAYER_REF,
                asset_path: "meshes/wallrun.kf".into(),
                layer: 5,
                blend_in: 0.0,
                speed: 1.0,
                looping: false,
            })
            .unwrap();
        assert!(st.anims.contains_key(&h2));
        assert_eq!(st.retire_owner("web_mod"), 2);
        assert!(st.anims.is_empty());
    }

    #[test]
    fn bone_prop_attaches_to_resolved_bone_rebinds_on_rig_swap_and_despawns_on_retire() {
        use bevy::math::Affine3A;

        fn drive_props_headless(
            mut commands: Commands,
            mut state: ResMut<CodemodAnimState>,
            rigs: Query<(Entity, &ActorRig)>,
            mut prop_transforms: Query<&mut Transform>,
        ) {
            sync_codemod_props(&mut commands, &mut state, None, None, &rigs, &mut prop_transforms);
        }

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<CodemodAnimState>();
        app.add_systems(Update, drive_props_headless);

        // Spawn mock ActorRig with 2 bones: index 0 = Root, index 1 = Bip01 R Hand.
        let root_bone = app.world_mut().spawn(Transform::IDENTITY).id();
        let hand_bone = app.world_mut().spawn(Transform::from_xyz(1.0, 2.0, 3.0)).id();
        let mut by_name = HashMap::new();
        by_name.insert("Root".to_string(), 0usize);
        by_name.insert("Bip01 R Hand".to_string(), 1usize);
        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Root".to_string()), Some("Bip01 R Hand".to_string())],
            parents: vec![None, Some(0)],
            locals: vec![Transform::IDENTITY, Transform::from_xyz(1.0, 2.0, 3.0)],
            bind_world: vec![Affine3A::IDENTITY, Affine3A::from_translation(Vec3::new(1.0, 2.0, 3.0))],
            by_name,
            bbx_half_width: None,
        });
        let rig_entity = app
            .world_mut()
            .spawn(ActorRig {
                reference: 0x14,
                base: 0x07,
                body: 0x07,
                skeleton: "skeleton.nif".into(),
                skel: skel.clone(),
                nodes: vec![root_bone, hand_bone],
                base_scale: 1.0,
            })
            .id();

        let local = Transform::from_xyz(0.0, 5.0, 0.0);
        let handle = app
            .world_mut()
            .resource_mut::<CodemodAnimState>()
            .attach_prop_to_bone(AttachPropRequest {
                owner: "web_mod".into(),
                target_ref: FormId(0x14),
                bone_name: "bip01 r hand".into(), // case-insensitive lookup!
                mesh_asset: "meshes/web_shooter.nif".into(),
                local_transform: local,
            })
            .unwrap();

        app.update();

        let prop_entity = {
            let st = app.world().resource::<CodemodAnimState>();
            let p = st.props.get(&handle).unwrap();
            assert_eq!(p.bound_rig, Some((rig_entity, hand_bone)));
            assert_eq!(p.resolved_bone.as_deref(), Some("Bip01 R Hand"));
            p.spawned_root.expect("prop entity spawned")
        };
        assert_eq!(app.world().get::<ChildOf>(prop_entity).map(|c| c.parent()), Some(hand_bone));
        assert_eq!(app.world().get::<Transform>(prop_entity).copied(), Some(local));

        // Replace rig with a new rig entity -> old prop despawns and rebinds to new hand bone!
        app.world_mut().entity_mut(rig_entity).despawn();
        let new_hand = app.world_mut().spawn(Transform::IDENTITY).id();
        let new_rig = app
            .world_mut()
            .spawn(ActorRig {
                reference: 0x14,
                base: 0x07,
                body: 0x07,
                skeleton: "skeleton.nif".into(),
                skel,
                nodes: vec![root_bone, new_hand],
                base_scale: 1.0,
            })
            .id();
        app.update();

        assert!(app.world().get_entity(prop_entity).is_err(), "stale prop must despawn on rig swap");
        let rebound_entity = {
            let st = app.world().resource::<CodemodAnimState>();
            let p = st.props.get(&handle).unwrap();
            assert_eq!(p.bound_rig, Some((new_rig, new_hand)));
            p.spawned_root.expect("prop rebound to new rig")
        };
        assert_eq!(app.world().get::<ChildOf>(rebound_entity).map(|c| c.parent()), Some(new_hand));

        // Owner retirement despawns prop cleanly!
        assert!(!app.world().resource::<CodemodAnimState>().is_empty());
        assert!(!app.world_mut().resource_mut::<CodemodAnimState>().detach_prop("other_mod", handle));
        assert_eq!(app.world_mut().resource_mut::<CodemodAnimState>().retire_owner("web_mod"), 1);
        app.update();
        assert!(app.world().get_entity(rebound_entity).is_err(), "retired owner's prop must despawn");
        assert!(app.world().resource::<CodemodAnimState>().is_empty());
    }

    #[test]
    fn weather_clock_quantum_is_deterministic_per_game_minute() {
        assert_eq!(weather_clock_quantum(0.0, 12.0), 720);
        assert_eq!(weather_clock_quantum(0.0, 12.0 + 0.4 / 60.0), 720);
        assert_eq!(weather_clock_quantum(0.0, 12.0 + 1.0 / 60.0), 721);
        assert_eq!(weather_clock_quantum(2.0, 0.0), 2880);
    }

    #[test]
    fn codemod_anim_layer_removal_preserves_vanilla_script_layers_across_frames() {
        use bevy::math::Affine3A;

        #[derive(Resource, Default)]
        struct ClipBank {
            clips: HashMap<String, Arc<Clip>>,
            load_calls: usize,
        }

        fn drive_anims_headless(
            mut state: ResMut<CodemodAnimState>,
            mut bank: ResMut<ClipBank>,
            rigs: Query<(Entity, &ActorRig)>,
            mut players: Query<&mut BlendPlayer>,
            mut transforms: Query<&mut Transform>,
            mut scratch: Local<Vec<(usize, Transform)>>,
        ) {
            apply_codemod_anim_layers(
                1.0 / 60.0,
                &mut state,
                None,
                &rigs,
                &mut players,
                &mut transforms,
                &mut scratch,
                |path| {
                    bank.load_calls += 1;
                    bank.clips.get(path).cloned()
                },
            );
        }

        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<CodemodAnimState>();
        app.init_resource::<ClipBank>();
        app.add_systems(Update, drive_anims_headless);

        let root_bone = app.world_mut().spawn(Transform::IDENTITY).id();
        let mut by_name = HashMap::new();
        by_name.insert("Root".to_string(), 0usize);
        let skel = Arc::new(PreparedSkeleton {
            names: vec![Some("Root".to_string())],
            parents: vec![None],
            locals: vec![Transform::IDENTITY],
            bind_world: vec![Affine3A::IDENTITY],
            by_name,
            bbx_half_width: None,
        });
        let dummy_clip = |name: &str| {
            Arc::new(Clip {
                name: name.to_string(),
                start: 0.0,
                stop: 2.0,
                frequency: 1.0,
                cycle_type: 0,
                tracks: Vec::new(),
                priorities: Vec::new(),
                skipped: 0,
                accum_root: None,
                text_keys: Vec::new(),
                visibility: Vec::new(),
                emitters: Vec::new(),
                materials: Vec::new(),
                free: Vec::new(),
                free_visibility: Vec::new(),
                lights: Vec::new(),
            })
        };
        let vanilla_bound = Arc::new(bind_clip(&skel, dummy_clip("vanilla_activate")));
        let mod_clip = dummy_clip("codemod_swing");
        app.world_mut()
            .resource_mut::<ClipBank>()
            .clips
            .insert("meshes/swing.kf".into(), mod_clip);

        let mut bp = BlendPlayer::new(vec![root_bone], Arc::new(vec![Transform::IDENTITY]));
        bp.script_layers.push(ScriptLayer {
            clip: Arc::clone(&vanilla_bound),
            time: 0.1,
            weight: 1.0,
            priority: 1,
            additive: None,
        });
        let rig_entity = app
            .world_mut()
            .spawn((
                ActorRig {
                    reference: 0x14,
                    base: 0x07,
                    body: 0x07,
                    skeleton: "skeleton.nif".into(),
                    skel: skel.clone(),
                    nodes: vec![root_bone],
                    base_scale: 1.0,
                },
                bp,
            ))
            .id();

        let h = app
            .world_mut()
            .resource_mut::<CodemodAnimState>()
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId(0x14),
                asset_path: "meshes/swing.kf".into(),
                layer: 5,
                blend_in: 0.0,
                speed: 1.0,
                looping: true,
            })
            .unwrap();

        // Frame 1: both vanilla and codemod layers coexist on `script_layers`.
        app.update();
        {
            let bp = app.world().get::<BlendPlayer>(rig_entity).unwrap();
            assert_eq!(bp.script_layers.len(), 2);
            assert!(Arc::ptr_eq(&bp.script_layers[0].clip, &vanilla_bound));
        }

        // Simulate `idles::play_npc_sequences` clearing & rebuilding vanilla `script_layers`
        // between frames — old `truncate(len - count)` would have deleted `vanilla_bound`!
        {
            let mut bp = app.world_mut().get_mut::<BlendPlayer>(rig_entity).unwrap();
            bp.script_layers.clear();
            bp.script_layers.push(ScriptLayer {
                clip: Arc::clone(&vanilla_bound),
                time: 0.2,
                weight: 1.0,
                priority: 1,
                additive: None,
            });
        }
        app.update();
        {
            let bp = app.world().get::<BlendPlayer>(rig_entity).unwrap();
            assert_eq!(bp.script_layers.len(), 2, "vanilla layer must survive rebuild + codemod refresh");
            assert!(Arc::ptr_eq(&bp.script_layers[0].clip, &vanilla_bound));
        }

        // Stopping codemod layer removes ONLY the codemod clip, preserving vanilla `ActivateAnim`.
        assert!(app.world_mut().resource_mut::<CodemodAnimState>().stop_anim("web_mod", h, 0.0));
        app.update();
        {
            let bp = app.world().get::<BlendPlayer>(rig_entity).unwrap();
            assert_eq!(bp.script_layers.len(), 1, "only codemod layer should be removed");
            assert!(Arc::ptr_eq(&bp.script_layers[0].clip, &vanilla_bound));
        }

        // Missing `.kf` load fails once and is never retried on subsequent frames.
        let calls_before = app.world().resource::<ClipBank>().load_calls;
        app.world_mut()
            .resource_mut::<CodemodAnimState>()
            .play_anim(PlayAnimRequest {
                owner: "web_mod".into(),
                target_ref: FormId(0x14),
                asset_path: "meshes/missing_does_not_exist.kf".into(),
                layer: 5,
                blend_in: 0.0,
                speed: 1.0,
                looping: true,
            })
            .unwrap();
        app.update();
        app.update();
        app.update();
        assert_eq!(
            app.world().resource::<ClipBank>().load_calls,
            calls_before + 1,
            "failed .kf load must not retry on subsequent frames"
        );
        assert!(app.world().resource::<CodemodAnimState>().anims.is_empty());
    }

    #[test]
    fn failed_play_anim_and_attach_prop_report_finished_handles() {
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
        use nvf_play::codemod_p2a::fnv_codemod::phase2a::MeshTransform;
        use nvf_play::codemod_p2a::fnv_codemod::phase2b::{
            Phase2bAction, Phase2bCommand, Phase2bHost,
        };

        let mut app = App::new();
        app.init_resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .init_resource::<CodemodAnimState>()
            .init_resource::<CodemodAnimBridgeMap>()
            .add_systems(Update, sync_phase2b_anim_bridge);

        let owner = OwnerScope::new(
            SessionEpoch(1),
            "anim_mod",
            InstanceGeneration(1),
            TierKind::Visual,
        );
        let tok_anim = HandleToken::new(11).unwrap();
        let tok_prop = HandleToken::new(12).unwrap();
        {
            let bridge = app.world().resource::<nvf_play::codemod_p2b::Phase2bBridge>();
            // Invalid empty asset path -> `play_anim` returns Err -> must report finished handle.
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::PlayAnim {
                owner: owner.clone(),
                token: tok_anim,
                target: 0x14,
                asset_or_kf: String::new(),
                layer: 1,
                blend_in: 0.1,
                speed: 1.0,
                loop_anim: false,
            }));
            // Invalid empty bone name -> `attach_prop_to_bone` returns Err -> must report finished handle.
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::AttachPropToBone {
                owner: owner.clone(),
                token: tok_prop,
                target: 0x14,
                bone_name: String::new(),
                mesh_asset: "meshes/prop.nif".to_string(),
                local_transform: MeshTransform {
                    translation: [0.0; 3],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                },
            }));
        }

        app.update();
        let finished = app
            .world()
            .resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .drain_finished_handles();
        assert_eq!(
            finished,
            vec![(owner.clone(), tok_anim), (owner, tok_prop)],
            "failed PlayAnim and AttachPropToBone must reclaim handles immediately"
        );
    }

    #[test]
    fn stop_anim_before_handles_released_preserves_blend_out() {
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{
            InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
        };
        use nvf_play::codemod_p2a::fnv_codemod::owned_handles::{
            HandleKind, HandleToken, OwnedResource,
        };
        use nvf_play::codemod_p2a::fnv_codemod::phase2b::{
            Phase2bAction, Phase2bCommand, Phase2bHost,
        };
        use nvf_play::codemod_p2a::fnv_codemod::ScopeEvent;

        let mut app = App::new();
        app.init_resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .init_resource::<CodemodAnimState>()
            .init_resource::<CodemodAnimBridgeMap>()
            .add_systems(Update, sync_phase2b_anim_bridge);

        let owner = OwnerScope::new(
            SessionEpoch(1),
            "anim_mod",
            InstanceGeneration(1),
            TierKind::Visual,
        );
        let tok = HandleToken::new(77).unwrap();

        app.world()
            .resource::<nvf_play::codemod_p2b::Phase2bBridge>()
            .apply_action(Phase2bAction::Command(Phase2bCommand::PlayAnim {
                owner: owner.clone(),
                token: tok,
                target: 0x14,
                asset_or_kf: "meshes/characters/_male/specialanims/test.kf".to_string(),
                layer: 2,
                blend_in: 0.0,
                speed: 1.0,
                loop_anim: true,
            }));
        app.update();
        assert_eq!(app.world().resource::<CodemodAnimBridgeMap>().anims.len(), 1);
        assert_eq!(app.world().resource::<CodemodAnimState>().anims.len(), 1);

        // Drain StopAnim(blend_out=0.5) followed immediately by HandlesReleased in the same tick.
        {
            let bridge = app.world().resource::<nvf_play::codemod_p2b::Phase2bBridge>();
            bridge.apply_action(Phase2bAction::Command(Phase2bCommand::StopAnim {
                owner: owner.clone(),
                token: tok,
                blend_out: 0.5,
            }));
            bridge.apply_action(Phase2bAction::Scope(ScopeEvent::HandlesReleased {
                owner,
                released: vec![(tok, OwnedResource::new(HandleKind::Animation, 0))],
            }));
        }
        app.update();

        assert!(
            app.world().resource::<CodemodAnimBridgeMap>().anims.is_empty(),
            "StopAnim + HandlesReleased must detach the bridge handle mapping"
        );
        let anims = &app.world().resource::<CodemodAnimState>().anims;
        assert_eq!(
            anims.len(),
            1,
            "StopAnim(blend_out > 0) before HandlesReleased must keep the blend-out tail alive"
        );
        let anim = anims.values().next().unwrap();
        let stopping = anim.stopping.as_ref().expect("blend-out state must be active");
        assert!((stopping.duration - 0.5).abs() < 1e-6);
    }
}
