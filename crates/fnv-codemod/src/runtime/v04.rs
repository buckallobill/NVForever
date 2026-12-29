//! API 0.4 host bindings: the `code-mod-host-v04` world (the character motion
//! tier, docs/design/code-mods-0.4-animation.md).
//!
//! Every 0.1, 0.2 and 0.3 interface is mapped onto the existing generated
//! modules, so a 0.4 store reuses all of their host implementations unchanged.
//! `pose-control` and `movement-control` run on the gameplay instance only;
//! `anim-assets` also runs on the motion instance.

use super::ownership::ScopeError;
use super::{gameplay, types, Data, ErrorCode};
use crate::owned_handles::{HandleError, HandleKind, HandleToken, OwnedResource};
use crate::phase3e;
use crate::phase4a::{
    self, ActionFlags, ActorFrameIn, ActorPost, BonePose, ClaimBones, ClaimSpec, FrameFlags,
    GroundSample, Intent, MotionOut, Phase4aCommand, RootMotionMode, RootTransform,
    SkeletonInfo, SpeedClass, Stance,
};
use crate::phase4b::{self, Phase4bCommand};
use crate::phase4c_bridge::{self, Phase4cBridgeHost};
use crate::phase4c_procedural::{self, Phase4cProceduralCommand, Phase4cProceduralHost};
use crate::phase4c_world::{self, Phase4cWorldCommand, Phase4cWorldHost, Phase4cWorldResult};

mod surfaces;
mod moving;

mod wit_v04 {
    wasmtime::component::bindgen!({
        path: "../../schemas/codemod/wit-v04",
        world: "code-mod-host-v04",
        imports: {
            "nvforever:api/container-rules": async,
            "nvforever:api/events-v04.effect-profile": async,
        },
        exports: { default: async },
        with: {
            "nvforever:api/types@0.1.0": crate::runtime::nvforever::api::types,
            "nvforever:api/log@0.1.0": crate::runtime::nvforever::api::log,
            "nvforever:api/game-time@0.1.0": crate::runtime::nvforever::api::game_time,
            "nvforever:api/random@0.1.0": crate::runtime::nvforever::api::random,
            "nvforever:api/codemod@0.1.0": crate::runtime::nvforever::api::codemod,
            "nvforever:api/forms@0.1.0": crate::runtime::nvforever::api::forms,
            "nvforever:api/refs@0.1.0": crate::runtime::nvforever::api::refs,
            "nvforever:api/actors@0.1.0": crate::runtime::nvforever::api::actors,
            "nvforever:api/inventory@0.1.0": crate::runtime::nvforever::api::inventory,
            "nvforever:api/quests@0.1.0": crate::runtime::nvforever::api::quests,
            "nvforever:api/globals@0.1.0": crate::runtime::nvforever::api::globals,
            "nvforever:api/script@0.1.0": crate::runtime::nvforever::api::script,
            "nvforever:api/storage@0.1.0": crate::runtime::nvforever::api::storage,
            "nvforever:api/events@0.1.0": crate::runtime::nvforever::api::events,
            "nvforever:api/hooks@0.1.0": crate::runtime::nvforever::api::hooks,
            "nvforever:api/config@0.1.0": crate::runtime::nvforever::api::config,
            "nvforever:api/ui@0.1.0": crate::runtime::nvforever::api::ui,
            "nvforever:api/visual-bones@0.1.0": crate::runtime::nvforever::api::visual_bones,
            "nvforever:api/nif-data@0.1.0": crate::runtime::nvforever::api::nif_data,
            "nvforever:api/world-query@0.1.0": crate::runtime::nvforever::api::world_query,
            "nvforever:api/modifier-types@0.2.0": crate::runtime::v02::nvforever::api0_2_0::modifier_types,
            "nvforever:api/mod-scope@0.2.0": crate::runtime::v02::nvforever::api0_2_0::mod_scope,
            "nvforever:api/weather-sky@0.2.0": crate::runtime::v02::nvforever::api0_2_0::weather_sky,
            "nvforever:api/vfx-render@0.2.0": crate::runtime::v02::nvforever::api0_2_0::vfx_render,
            "nvforever:api/audio-3d@0.2.0": crate::runtime::v02::nvforever::api0_2_0::audio_3d,
            "nvforever:api/physics-movement@0.2.0": crate::runtime::v02::nvforever::api0_2_0::physics_movement,
            "nvforever:api/input-camera@0.2.0": crate::runtime::v02::nvforever::api0_2_0::input_camera,
            "nvforever:api/animations@0.2.0": crate::runtime::v02::nvforever::api0_2_0::animations,
            "nvforever:api/spatial-query@0.2.0": crate::runtime::v02::nvforever::api0_2_0::spatial_query,
            "nvforever:api/events-v02@0.2.0": crate::runtime::v02::nvforever::api0_2_0::events_v02,
            "nvforever:api/hud-overlay@0.2.0": crate::runtime::v02::nvforever::api0_2_0::hud_overlay,
            "nvforever:api/combat-pipeline@0.2.0": crate::runtime::v02::nvforever::api0_2_0::combat_pipeline,
            "nvforever:api/content@0.2.0": crate::runtime::v02::nvforever::api0_2_0::content,
            "nvforever:api/ai-patrols@0.2.0": crate::runtime::v02::nvforever::api0_2_0::ai_patrols,
            "nvforever:api/dialogue-audio@0.2.0": crate::runtime::v02::nvforever::api0_2_0::dialogue_audio,
            "nvforever:api/quests-world@0.2.0": crate::runtime::v02::nvforever::api0_2_0::quests_world,
            "nvforever:api/rpg-economy@0.2.0": crate::runtime::v02::nvforever::api0_2_0::rpg_economy,
            "nvforever:api/status-effects@0.2.0": crate::runtime::v02::nvforever::api0_2_0::status_effects,
            "nvforever:api/objects@0.2.0": crate::runtime::v02::nvforever::api0_2_0::objects,
            "nvforever:api/attachments@0.2.0": crate::runtime::v02::nvforever::api0_2_0::attachments,
            "nvforever:api/rig-collision@0.2.0": crate::runtime::v02::nvforever::api0_2_0::rig_collision,
            "nvforever:api/vehicles@0.2.0": crate::runtime::v02::nvforever::api0_2_0::vehicles,
            "nvforever:api/coop-net@0.3.0": crate::runtime::v03::coop_net,
            "nvforever:api/world-builder@0.3.0": crate::runtime::v03::world_builder,
            "nvforever:api/render-fx@0.3.0": crate::runtime::v03::render_fx,
            "nvforever:api/mod-interop@0.3.0": crate::runtime::v03::mod_interop,
            "nvforever:api/anim-ik@0.3.0": crate::runtime::v03::anim_ik,
            "nvforever:api/ui-menus@0.3.0": crate::runtime::v03::ui_menus,
            "nvforever:api/world-sim@0.3.0": crate::runtime::v03::world_sim,
            "nvforever:api/events-v03@0.3.0": crate::runtime::v03::events_v03,
            "nvforever:api/pad-input@0.3.0": crate::runtime::v03::pad_input,
            "nvforever:api/player-facing@0.3.0": crate::runtime::v03::player_facing,
            "nvforever:api/visual-share@0.3.0": crate::runtime::v03::visual_share,
            "nvforever:api/input-camera-ext@0.3.1": crate::runtime::v031::input_camera_ext,
            "nvforever:api/assets@0.3.1": crate::runtime::v031::assets,
            "nvforever:api/world-builder-ext@0.3.1": crate::runtime::v031::world_builder_ext,
            "nvforever:api/anim-ik-ext@0.3.1": crate::runtime::v031::anim_ik_ext,
            "nvforever:api/events-v031@0.3.1": crate::runtime::v031::events_v031,
            "nvforever:api/audio-3d-ext@0.3.1": crate::runtime::v031::audio_3d_ext,
            "nvforever:api/spatial-query-ext@0.3.1": crate::runtime::v031::spatial_query_ext,
            "nvforever:api/world-sim-ext@0.3.1": crate::runtime::v031::world_sim_ext,
            "nvforever:api/audio-live@0.3.1": crate::runtime::v031::audio_live,
            "nvforever:api/actor-query@0.3.1": crate::runtime::v031::actor_query,
            "nvforever:api/render-ext@0.3.1": crate::runtime::v031::render_ext,
        },
    });
}
pub(super) use wit_v04::nvforever::api0_4_0::{
    ride_crash, dust, vehicle_motion, motion_types, pose_control, movement_control,
    anim_assets, motion_kernels, anim_events, physical_rig, rig_joints, rig_chains, surface,
    motion_debug, radio_audio, combat_vats, camera_cinematic, world_destruct, procedural_gfx,
    external_bridge, world_builder_v04, vfx_render_v04, anim_ik_v04, dialogue_v04, events_v04,
    balance_game, coop_players, item_looks, light_input, crosshair, water, container_rules,
    limp_bodies, local_rig_colliders, vehicle_impacts, vehicle_shot_boxes, moving_spaces,
};
pub(super) use wit_v04::{CodeModHostV04, CodeModHostV04Pre};

/// `on-event-v04`: `(event) -> ()`.
pub(super) type EventV04Func = wasmtime::component::TypedFunc<(events_v04::EventV04,), ()>;
pub(super) type EffectEventsFunc =
    wasmtime::component::TypedFunc<(Vec<events_v04::EffectEvent>,), ()>;

pub(super) fn effect_event(event: crate::phase2a::EffectEvent) -> events_v04::EffectEvent {
    use crate::phase2a::{EffectEvent, FragmentSample};
    use events_v04::{EffectEvent as Out, FragmentInfo, ImpactInfo};
    let fragment = |f: FragmentSample| FragmentInfo {
        actor: f.actor,
        id: f.id,
        point: to_vec3(f.point),
        normal: f.normal.map(to_vec3),
        velocity: to_vec3(f.velocity),
        body_part: f.body_part,
        landed: f.landed,
    };
    match event {
        EffectEvent::Contact(f) => Out::Contact(fragment(f)),
        EffectEvent::Motion(f) => Out::Motion(fragment(f)),
        EffectEvent::Impact(e) => Out::Impact(ImpactInfo {
            target: e.target,
            attacker: e.attacker,
            weapon: e.weapon,
            damage_kind: e.damage_kind.into(),
            weapon_kind: e.weapon_kind,
            base_damage: e.base_damage,
            damage: e.damage,
            is_critical: e.is_critical,
            is_headshot: e.is_headshot,
            unarmed: e.unarmed,
            body_part: e.body_part,
            material: e.material.into(),
            victim_kind: e.victim_kind.map(str::to_owned),
            hit_pos: e.hit_pos.map(to_vec3),
            direction: e.direction.map(to_vec3),
            source_pos: e.source_pos.map(to_vec3),
            victim_pos: e.victim_pos.map(to_vec3),
            blast_center: e.blast_center.map(to_vec3),
            severed: e.severed,
            exploded: e.exploded,
            bone: e.bone,
        }),
    }
}

/// `on-motion-prepare`: `(dt, frames) -> motion-outs`.
pub(super) type MotionPrepareFunc = wasmtime::component::TypedFunc<
    (f32, Vec<motion_types::ActorFrameIn>),
    (Vec<motion_types::MotionOut>,),
>;
/// `on-pose-finalize`: `(dt, posts) -> pose-outs`.
pub(super) type PoseFinalizeFunc = wasmtime::component::TypedFunc<
    (f32, Vec<motion_types::ActorPost>),
    (Vec<motion_types::PoseOut>,),
>;

fn invalid_arg(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::InvalidArg, message.into())
}

fn denied(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::Denied, message.into())
}

fn failed(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::Failed, message.into())
}

fn wrong_stage(message: impl Into<String>) -> types::Error {
    gameplay::error(ErrorCode::WrongStage, message.into())
}

fn handle_error(err: HandleError) -> types::Error {
    scope_error(ScopeError::Handle(err))
}

fn scope_error(err: ScopeError) -> types::Error {
    match err {
        ScopeError::Retired => wrong_stage(err.to_string()),
        ScopeError::Layer(_) => invalid_arg(err.to_string()),
        ScopeError::Handle(HandleError::NotFound) => {
            gameplay::error(ErrorCode::NotFound, err.to_string())
        }
        ScopeError::Handle(
            HandleError::InvalidDependency | HandleError::Cycle | HandleError::TooManyDependencies,
        ) => invalid_arg(err.to_string()),
        ScopeError::Handle(
            HandleError::OwnerQuota | HandleError::GlobalQuota | HandleError::Exhausted,
        ) => failed(err.to_string()),
    }
}

impl Data {
    pub(super) fn remote_drive_read(&self, name: &str, on: Option<u32>, args: &[types::Value])
        -> Result<types::Value, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        self.permit("script.functions")?;
        if on.is_some() { return Err(invalid_arg("expected no calling reference")); }
        if args.is_empty() { return Ok(types::Value::Number(1.)); }
        let (args, form) = if name == "DetonateVehicle" || (name == "GetVehicleArea" && args.len() == 2) {
            let form = match args {
                [_, types::Value::Int(n)] if *n > 0 => *n as u32,
                [_, types::Value::Number(n)] if (1.0..=f64::from(u32::MAX)).contains(n) && n.fract() == 0. => *n as u32,
                _ => return Err(invalid_arg("expected vehicle token and explosion form")),
            };
            (&args[..1], form)
        } else { (args, 0) };
        let bike = name.eq_ignore_ascii_case("GetRemoteRideStep");
        let (args, pivot) = if name.eq_ignore_ascii_case("GetRemotePivot") {
            let [_, types::Value::Text(node)] = args else {
                return Err(invalid_arg("expected a vehicle token and pivot name"));
            };
            if node.is_empty() || node.len() > 44 || node.contains(char::is_control) {
                return Err(invalid_arg("invalid pivot name"));
            }
            (&args[..1], Some(node.as_str()))
        } else {
            (args, None)
        };
        let raw = match args {
            [types::Value::Int(n)] if *n > 0 => *n as u64,
            [types::Value::Number(n)] if (1.0..=9_007_199_254_740_991.0).contains(n) && n.fract() == 0.0 => *n as u64,
            _ => return Err(invalid_arg("expected one positive handle token")),
        };
        let token = HandleToken::new(raw).ok_or_else(|| invalid_arg("invalid token"))?;
        let kind = if bike { HandleKind::MeshInstance } else { HandleKind::Vehicle };
        let owner = &self.scope.owner;
        let host = {
            let state = self.scope.state();
            let entry = state.handles().get(owner, token, kind).map_err(|_| invalid_arg("wrong vehicle token"))?;
            if bike && entry.resource.backend != 0 { return Err(invalid_arg("expected a root mesh")); }
            state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?
        };
        if matches!(name, "GetVehicleArea" | "BeginVehicleFire" | "EndVehicleFire" | "DetonateVehicle") {
            if name != "GetVehicleArea" {
                self.permit("combat.write")?;
                if host.is_guest() { return Err(denied("host only")); }
            }
            let form = if name == "BeginVehicleFire" {
                self.fire_source
                    .filter(|(vehicle, _)| vehicle.is_none_or(|v| v == token.get()))
                    .map_or(0, |(_, shooter)| shooter)
            } else {
                form
            };
            return Ok(host.vehicle_area(owner, token, name, form).map_or(types::Value::None, types::Value::Text));
        }
        if let Some(node) = pivot {
            if !host.is_guest() { return Ok(types::Value::None); }
            return Ok(host.pivot_angle(owner, token, node).ok()
                .map_or(types::Value::None, |angle| types::Value::Number(f64::from(angle))));
        }
        if host.is_guest() { return Ok(types::Value::None); }
        let value = if bike {
            host.remote_ride_step(owner, token).map(|s| format!("{}|{}|{}|{}|{}|{}|{}|{}",
                s.generation, u8::from(s.waiting), s.speed_kmh, s.gas, u8::from(s.airborne),
                s.pitch, s.bank, s.power_key))
        } else {
            host.remote_pedals(owner, token).map(|(gas, brake, hand)| format!("{gas}|{brake}|{}", u8::from(hand)))
        };
        Ok(value.map_or(types::Value::None, types::Value::Text))
    }

    fn v04_api(&self, interface: &str) -> Result<(), types::Error> {
        if self.api < crate::ApiVersion::V04 {
            return Err(denied(format!(
                "{interface} requires api = \"0.4\" (manifest declares api = \"{}\")",
                self.api.as_str()
            )));
        }
        Ok(())
    }

    /// Claims: gameplay instance only, outside hooks and shutdown.
    fn v04_claim_stage(&self, interface: &str, permission: &str) -> Result<(), types::Error> {
        self.v04_api(interface)?;
        if self.motion || self.visual_state.is_some() {
            return Err(wrong_stage(format!(
                "{interface} is only available on the gameplay tier"
            )));
        }
        self.permit(permission)?;
        if self.in_hook {
            return Err(wrong_stage(format!("{interface} cannot run inside a hook")));
        }
        if self.in_shutdown {
            return Err(wrong_stage(format!(
                "{interface} cannot run during shutdown"
            )));
        }
        Ok(())
    }

    /// Reads: the gameplay or the motion instance, never the visual one.
    fn v04_read_stage(&self, interface: &str, permission: &str) -> Result<(), types::Error> {
        self.v04_api(interface)?;
        self.check_permission(permission)?;
        if self.visual_state.is_some() || (self.visual_log.is_some() && !self.motion) {
            return Err(wrong_stage(format!(
                "{interface} is not available on the visual tier"
            )));
        }
        Ok(())
    }

    fn phase4a_host(&self) -> Result<std::sync::Arc<dyn phase4a::Phase4aHost>, types::Error> {
        self.scope
            .state()
            .phase4a()
            .ok_or_else(|| gameplay::error(ErrorCode::NotLoaded, "motion host is not attached"))
    }

    fn claim(
        &mut self,
        interface: &str,
        permission: &str,
        actor: u32,
        kind: HandleKind,
        quota: usize,
        command: impl FnOnce(HandleToken) -> Phase4aCommand,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage(interface, permission)?;
        if actor == 0 {
            return Err(invalid_arg("actor ref cannot be 0"));
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        let held = state.handles().owner_kind_backends(&owner, kind);
        if held.iter().any(|&(_, backend)| backend == u64::from(actor)) {
            return Err(failed(format!(
                "this mod already holds a {} on actor {actor:#x}",
                kind.name()
            )));
        }
        if held.len() >= quota {
            return Err(failed(format!(
                "{} quota exceeded (max {quota} per mod)",
                kind.name()
            )));
        }
        let token = state
            .insert_handle(
                &owner,
                OwnedResource::new(kind, u64::from(actor)),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)?;
        state.record_phase4a_command(&owner, command(token));
        Ok(token.get())
    }

    /// The token of a movement claim this mod holds.
    fn movement_token(&mut self, raw: u64) -> Result<HandleToken, types::Error> {
        self.v04_claim_stage("movement-control", "anim.movement")?;
        let token = HandleToken::new(raw).ok_or_else(|| invalid_arg("claim token cannot be 0"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .handles()
            .get(&owner, token, HandleKind::MovementClaim)
            .map_err(handle_error)?;
        Ok(token)
    }

    fn release(
        &mut self,
        interface: &str,
        permission: &str,
        raw: u64,
        kind: HandleKind,
        command: impl FnOnce(HandleToken) -> Phase4aCommand,
    ) -> Result<(), types::Error> {
        self.v04_claim_stage(interface, permission)?;
        let token = HandleToken::new(raw).ok_or_else(|| invalid_arg("claim token cannot be 0"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state
            .release_handle(&owner, token, kind)
            .map_err(handle_error)?;
        state.record_phase4a_command(&owner, command(token));
        Ok(())
    }
}

impl motion_types::Host for Data {
    fn in_motion_tier(&mut self) -> bool {
        self.motion
    }

    fn motion_load(&mut self) -> f32 {
        if !self.motion {
            return 0.0;
        }
        self.phase4a_host()
            .ok()
            .and_then(|host| host.motion_load(&self.id))
            .filter(|load| load.is_finite())
            .map_or(0.0, |load| load.max(0.0))
    }

    fn draw_clock(&mut self) -> f64 {
        if !self.motion {
            return 0.0;
        }
        self.phase4a_host()
            .ok()
            .and_then(|host| host.draw_clock())
            .filter(|clock| clock.is_finite())
            .map_or(0.0, |clock| clock.max(0.0))
    }
}

impl pose_control::Host for Data {
    fn claim_pose(
        &mut self,
        actor: u32,
        spec: pose_control::ClaimSpec,
    ) -> Result<pose_control::PoseClaim, types::Error> {
        let spec = ClaimSpec {
            bones: match spec.bones {
                pose_control::ClaimBones::All => ClaimBones::All,
                pose_control::ClaimBones::LowerBody => ClaimBones::LowerBody,
                pose_control::ClaimBones::UpperBody => ClaimBones::UpperBody,
            },
            extra: spec.extra,
            priority: spec.priority,
            vanilla_as_input: spec.vanilla_as_input,
        };
        let spec = phase4a::validate_claim_spec(actor, &spec).map_err(invalid_arg)?;
        let token = self.claim(
            "pose-control",
            "anim.pose",
            actor,
            HandleKind::PoseClaim,
            phase4a::MAX_POSE_CLAIMS_PER_MOD,
            |token| Phase4aCommand::ClaimPose { token, actor, spec },
        )?;
        Ok(pose_control::PoseClaim { token })
    }

    fn release_pose(&mut self, claim: pose_control::PoseClaim) -> Result<(), types::Error> {
        self.release(
            "pose-control",
            "anim.pose",
            claim.token,
            HandleKind::PoseClaim,
            |token| Phase4aCommand::ReleasePose { token },
        )
    }

    fn draw_as_written(&mut self, claim: pose_control::PoseClaim, on: bool) -> Result<(), types::Error> {
        self.v04_claim_stage("pose-control", "anim.pose")?;
        let token = HandleToken::new(claim.token).ok_or_else(|| invalid_arg("claim token cannot be 0"))?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state.handles().get(&owner, token, HandleKind::PoseClaim).map_err(handle_error)?;
        state.record_phase4a_command(&owner, Phase4aCommand::DrawAsWritten { token, on });
        Ok(())
    }

    fn claimed_actors(&mut self) -> Vec<u32> {
        if self.v04_read_stage("pose-control", "anim.pose").is_err() {
            return Vec::new();
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        // Claims belong to the gameplay instance; the motion instance asks
        // about the same mod.
        let owner = owner.with_tier(crate::modifiers::TierKind::Gameplay);
        let mut actors: Vec<u32> = state
            .handles()
            .owner_kind_backends(&owner, HandleKind::PoseClaim)
            .into_iter()
            .filter_map(|(_, backend)| u32::try_from(backend).ok())
            .collect();
        actors.sort_unstable();
        actors
    }
}

impl movement_control::Host for Data {
    fn claim_movement(
        &mut self,
        actor: u32,
        mode: movement_control::RootMotionMode,
    ) -> Result<movement_control::MovementClaim, types::Error> {
        let mode = match mode {
            movement_control::RootMotionMode::ModDisplacement => RootMotionMode::ModDisplacement,
            movement_control::RootMotionMode::EngineVelocity => RootMotionMode::EngineVelocity,
        };
        let token = self.claim(
            "movement-control",
            "anim.movement",
            actor,
            HandleKind::MovementClaim,
            phase4a::MAX_MOVEMENT_CLAIMS_PER_MOD,
            |token| Phase4aCommand::ClaimMovement { token, actor, mode },
        )?;
        Ok(movement_control::MovementClaim { token })
    }

    fn release_movement(
        &mut self,
        claim: movement_control::MovementClaim,
    ) -> Result<(), types::Error> {
        self.release(
            "movement-control",
            "anim.movement",
            claim.token,
            HandleKind::MovementClaim,
            |token| Phase4aCommand::ReleaseMovement { token },
        )
    }

    fn walk_to(
        &mut self,
        claim: movement_control::MovementClaim,
        x: f32,
        y: f32,
        heading: Option<f32>,
    ) -> Result<(), types::Error> {
        if !(x.is_finite() && y.is_finite() && heading.is_none_or(f32::is_finite)) {
            return Err(invalid_arg("x, y and heading must be finite"));
        }
        let token = self.movement_token(claim.token)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase4a_command(&owner, Phase4aCommand::WalkTo { token, x, y, heading });
        Ok(())
    }

    fn get_walk_state(
        &mut self,
        claim: movement_control::MovementClaim,
    ) -> Result<movement_control::WalkState, types::Error> {
        let token = self.movement_token(claim.token)?;
        Ok(match self.phase4a_host()?.walk_state(&self.scope.owner, token) {
            phase4a::WalkState::Idle => movement_control::WalkState::Idle,
            phase4a::WalkState::Walking => movement_control::WalkState::Walking,
            phase4a::WalkState::Arrived => movement_control::WalkState::Arrived,
            phase4a::WalkState::Blocked => movement_control::WalkState::Blocked,
            phase4a::WalkState::LetGo => movement_control::WalkState::LetGo,
        })
    }

    fn stop_walk(&mut self, claim: movement_control::MovementClaim) -> Result<(), types::Error> {
        let token = self.movement_token(claim.token)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase4a_command(&owner, Phase4aCommand::StopWalk { token });
        Ok(())
    }
}

fn from_vec3(v: types::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn to_vec3(v: [f32; 3]) -> types::Vec3 {
    types::Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn from_quat(q: types::Quat) -> [f32; 4] {
    [q.x, q.y, q.z, q.w]
}

fn to_quat(q: [f32; 4]) -> types::Quat {
    types::Quat {
        x: q[0],
        y: q[1],
        z: q[2],
        w: q[3],
    }
}

impl anim_assets::Host for Data {
    fn read_package_file(&mut self, path: String) -> Result<Vec<u8>, types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        phase4a::validate_package_path(&path).map_err(invalid_arg)?;
        let host = self.phase4a_host()?;
        let bytes = host
            .read_package_file(&self.id, &path)
            .map_err(|e| gameplay::error(ErrorCode::NotFound, e))?;
        if bytes.len() > phase4a::MAX_PACKAGE_FILE_BYTES {
            return Err(failed(format!(
                "{path} is larger than {} bytes",
                phase4a::MAX_PACKAGE_FILE_BYTES
            )));
        }
        Ok(bytes)
    }

    fn read_cache_file(&mut self, name: String) -> Result<Option<Vec<u8>>, types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        crate::mod_cache::validate_cache_name(&name).map_err(invalid_arg)?;
        self.phase4a_host()?
            .read_cache_file(&self.id, &name)
            .map_err(failed)
    }

    fn write_cache_file(&mut self, name: String, bytes: Vec<u8>) -> Result<(), types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        crate::mod_cache::validate_cache_name(&name).map_err(invalid_arg)?;
        if bytes.len() > crate::mod_cache::MAX_CACHE_FILE_BYTES {
            return Err(invalid_arg(format!(
                "a cache file is at most {} bytes",
                crate::mod_cache::MAX_CACHE_FILE_BYTES
            )));
        }
        self.phase4a_host()?
            .write_cache_file(&self.id, &name, &bytes)
            .map_err(failed)
    }

    fn read_game_clip(&mut self, path: String) -> Result<anim_assets::GameClip, types::Error> {
        self.v04_read_stage("anim-assets", "anim.assets")?;
        let path = phase4a::validate_game_clip_path(&path).map_err(invalid_arg)?;
        let clip = self
            .phase4a_host()?
            .read_game_clip(&path)
            .map_err(|e| gameplay::error(ErrorCode::NotFound, e))?;
        Ok(anim_assets::GameClip {
            name: clip.name,
            length: clip.length,
            rate: clip.rate,
            looping: clip.looping,
            tracks: clip
                .tracks
                .into_iter()
                .map(|t| anim_assets::GameClipTrack {
                    bone: t.bone,
                    rotations: t.rotations.into_iter().map(to_quat).collect(),
                    positions: t.positions.into_iter().map(to_vec3).collect(),
                })
                .collect(),
            text_keys: clip.text_keys,
        })
    }
}

fn kernel_error(err: crate::motion_kernels::KernelError) -> types::Error {
    match err {
        crate::motion_kernels::KernelError::Invalid(m) => invalid_arg(m),
        crate::motion_kernels::KernelError::Limit(m) => failed(m),
    }
}

impl motion_kernels::Host for Data {
    fn upload_matrix(
        &mut self,
        rows: u32,
        cols: u32,
        data: Vec<f32>,
    ) -> Result<motion_kernels::FeatureMatrix, types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        let token = self
            .kernels
            .upload(rows, cols, data)
            .map_err(kernel_error)?;
        Ok(motion_kernels::FeatureMatrix { token })
    }

    fn build_index(
        &mut self,
        m: motion_kernels::FeatureMatrix,
        kind: motion_kernels::IndexKind,
    ) -> Result<(), types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        let kind = match kind {
            motion_kernels::IndexKind::None => crate::motion_kernels::IndexKind::None,
            motion_kernels::IndexKind::AabbTree => crate::motion_kernels::IndexKind::AabbTree,
        };
        self.kernels
            .get_mut(m.token)
            .map_err(kernel_error)?
            .build_index(kind);
        Ok(())
    }

    fn nearest(
        &mut self,
        m: motion_kernels::FeatureMatrix,
        query: Vec<f32>,
        weights: Vec<f32>,
        exclude: Vec<motion_kernels::RowRange>,
        k: u8,
    ) -> Result<Vec<(u32, f32)>, types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        let exclude: Vec<crate::motion_kernels::RowRange> = exclude
            .into_iter()
            .map(|r| crate::motion_kernels::RowRange {
                start: r.start,
                end: r.end,
            })
            .collect();
        self.kernels
            .get(m.token)
            .map_err(kernel_error)?
            .nearest(&query, &weights, &exclude, k)
            .map_err(kernel_error)
    }

    fn release_matrix(&mut self, m: motion_kernels::FeatureMatrix) -> Result<(), types::Error> {
        self.v04_read_stage("motion-kernels", "anim.pose")?;
        self.kernels.release(m.token).map_err(kernel_error)
    }
}

impl Data {
    /// Rig commands: the motion instance, inside a motion stage.
    fn rig_command(&mut self, command: phase4a::RigCommand) -> Result<(), types::Error> {
        self.v04_api("physical-rig")?;
        self.check_permission("physics.rig")?;
        if self.keys.is_none() {
            return Err(wrong_stage(
                "physical-rig commands run only inside on-motion-prepare or on-pose-finalize",
            ));
        }
        // What the engine would not do is said here, while the mod can act on it.
        let refusal = self.phase4a_host().ok().and_then(|h| h.rig_refusal(command.actor()));
        if let Some(why) = refusal {
            let code = match why {
                phase4a::RigRefusal::NotBuilt => ErrorCode::NotFound,
                _ => ErrorCode::Denied,
            };
            return Err(gameplay::error(code, why.to_string()));
        }
        let Some(buffer) = self.keys.as_mut() else {
            return Err(wrong_stage("the motion call is over"));
        };
        buffer
            .push_rig(command)
            .map_err(|e| invalid_arg(e.to_string()))
    }

    /// Rig reads: the motion instance.
    fn rig_read(&self) -> Result<std::sync::Arc<dyn phase4a::Phase4aHost>, types::Error> {
        self.v04_read_stage("physical-rig", "physics.rig")?;
        if !self.motion {
            return Err(wrong_stage("physical-rig reads run on the motion tier"));
        }
        self.phase4a_host()
    }
}

impl Data {
    /// A `motion-debug` shape: kept when the call may draw and drawings are
    /// shown; otherwise dropped without an error.
    fn debug_shape(&mut self, shape: phase4a::DebugShape) {
        if self.v04_api("motion-debug").is_err()
            || self.check_permission("debug.draw").is_err()
            || !self.motion
            || self.keys.is_none()
            || !motion_debug::Host::shown(self)
        {
            return;
        }
        if let Some(buffer) = self.keys.as_mut() {
            buffer.push_debug(shape);
        }
    }
}

fn from_rgba(c: motion_debug::Rgba) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

impl motion_debug::Host for Data {
    fn shown(&mut self) -> bool {
        self.motion
            && self.check_permission("debug.draw").is_ok()
            && self
                .phase4a_host()
                .ok()
                .and_then(|host| host.debug_shown())
                .unwrap_or(false)
    }

    fn line(&mut self, start: types::Vec3, end: types::Vec3, color: motion_debug::Rgba) {
        self.debug_shape(phase4a::DebugShape::Line {
            from: from_vec3(start),
            to: from_vec3(end),
            color: from_rgba(color),
        });
    }

    fn label(&mut self, at: types::Vec3, text: String, color: motion_debug::Rgba) {
        self.debug_shape(phase4a::DebugShape::Label {
            at: from_vec3(at),
            text,
            color: from_rgba(color),
        });
    }
}

impl physical_rig::Host for Data {
    fn create_rig(&mut self, actor: u32) -> Result<physical_rig::Rig, types::Error> {
        let token = self.claim(
            "physical-rig",
            "physics.rig",
            actor,
            HandleKind::PhysicalRig,
            phase4a::MAX_RIGS_PER_MOD,
            |token| Phase4aCommand::CreateRig { token, actor },
        )?;
        Ok(physical_rig::Rig { token })
    }

    fn destroy_rig(&mut self, rig: physical_rig::Rig) -> Result<(), types::Error> {
        self.release(
            "physical-rig",
            "physics.rig",
            rig.token,
            HandleKind::PhysicalRig,
            |token| Phase4aCommand::DestroyRig { token },
        )
    }

    fn set_modes(
        &mut self,
        actor: u32,
        modes: Vec<(u16, physical_rig::BodyMode)>,
    ) -> Result<(), types::Error> {
        let modes = modes
            .into_iter()
            .map(|(b, m)| {
                (
                    b,
                    match m {
                        physical_rig::BodyMode::Kinematic => phase4a::BodyMode::Kinematic,
                        physical_rig::BodyMode::Powered => phase4a::BodyMode::Powered,
                        physical_rig::BodyMode::Limp => phase4a::BodyMode::Limp,
                    },
                )
            })
            .collect();
        self.rig_command(phase4a::RigCommand::SetModes { actor, modes })
    }

    fn set_targets(
        &mut self,
        actor: u32,
        targets: Vec<physical_rig::MotorTarget>,
    ) -> Result<(), types::Error> {
        let targets = targets
            .into_iter()
            .map(|t| phase4a::MotorTarget {
                body: t.body,
                rot: from_quat(t.rot),
                stiffness: t.stiffness,
                damping: t.damping,
                max_torque: t.max_torque,
            })
            .collect();
        self.rig_command(phase4a::RigCommand::SetTargets { actor, targets })
    }

    fn impulse_at(
        &mut self,
        actor: u32,
        body: u16,
        point: types::Vec3,
        impulse: types::Vec3,
    ) -> Result<(), types::Error> {
        self.rig_command(phase4a::RigCommand::Impulse {
            actor,
            body,
            point: from_vec3(point),
            impulse: from_vec3(impulse),
        })
    }

    fn set_hit_reactions(&mut self, actor: u32, engine: bool) -> Result<(), types::Error> {
        self.rig_command(phase4a::RigCommand::HitReactions { actor, engine })
    }

    fn set_death_hold(&mut self, actor: u32, seconds: f32) -> Result<(), types::Error> {
        self.rig_command(phase4a::RigCommand::DeathHold { actor, seconds })
    }

    fn layout(&mut self, actor: u32) -> Result<physical_rig::RigLayout, types::Error> {
        let info = self
            .rig_read()?
            .rig_info(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(physical_rig::RigLayout {
            bodies: info.bodies,
            parents: info.parents,
            masses: info.masses,
        })
    }

    fn body_states(&mut self, actor: u32) -> Result<Vec<physical_rig::BodyState>, types::Error> {
        let states = self
            .rig_read()?
            .rig_body_states(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(states
            .into_iter()
            .map(|s| physical_rig::BodyState {
                body: s.body,
                pos: to_vec3(s.pos),
                rot: to_quat(s.rot),
                lin_vel: to_vec3(s.lin_vel),
                ang_vel: to_vec3(s.ang_vel),
            })
            .collect())
    }

    fn center_of_mass(&mut self, actor: u32) -> Result<physical_rig::MassCenter, types::Error> {
        let b = self
            .rig_read()?
            .rig_balance(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(physical_rig::MassCenter { pos: to_vec3(b.center), vel: to_vec3(b.velocity), mass: b.mass })
    }

    fn contacts(&mut self, actor: u32) -> Result<Vec<physical_rig::Contact>, types::Error> {
        let b = self
            .rig_read()?
            .rig_balance(actor)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "no rig built for this actor"))?;
        Ok(b.contacts
            .into_iter()
            .map(|c| physical_rig::Contact {
                body: c.body,
                point: to_vec3(c.point),
                normal: to_vec3(c.normal),
                impulse: c.impulse,
                other: c.other,
            })
            .collect())
    }
}

impl anim_events::Host for Data {
    fn emit(&mut self, actor: u32, key: anim_events::AnimKey) -> Result<(), types::Error> {
        self.v04_api("anim-events")?;
        self.check_permission("anim.pose")?;
        let Some(buffer) = self.keys.as_mut() else {
            return Err(wrong_stage(
                "anim-events.emit runs only inside on-motion-prepare or on-pose-finalize",
            ));
        };
        use anim_events::AnimKey as W;
        use phase4a::AnimKey as K;
        let key = match key {
            W::WeaponAttach => K::WeaponAttach,
            W::WeaponDetach => K::WeaponDetach,
            W::MeleeHitWindow(open) => K::MeleeHitWindow(open),
            W::ThrowRelease => K::ThrowRelease,
            W::ReloadStage(s) => K::ReloadStage(s),
            W::Footstep(motion_types::Foot::Left) => K::Footstep(phase4a::Foot::Left),
            W::Footstep(motion_types::Foot::Right) => K::Footstep(phase4a::Foot::Right),
            W::Land => K::Land,
            W::Sound(name) => K::Sound(name),
        };
        buffer
            .push(actor, key)
            .map_err(|e| invalid_arg(e.to_string()))
    }
}

// ---- motion tier export conversions ----

fn to_pose(p: BonePose) -> motion_types::BonePose {
    motion_types::BonePose {
        rot: to_quat(p.rot),
        pos: to_vec3(p.pos),
    }
}

fn from_pose(p: motion_types::BonePose) -> BonePose {
    BonePose {
        rot: from_quat(p.rot),
        pos: from_vec3(p.pos),
    }
}

fn to_root(r: RootTransform) -> motion_types::RootTransform {
    motion_types::RootTransform {
        pos: to_vec3(r.pos),
        yaw: r.yaw,
    }
}

fn to_ground(g: GroundSample) -> motion_types::GroundSample {
    motion_types::GroundSample {
        grounded: g.grounded,
        normal: to_vec3(g.normal),
        height: g.height,
    }
}

fn to_action_flags(f: ActionFlags) -> motion_types::ActionFlags {
    use motion_types::ActionFlags as W;
    let mut out = W::empty();
    for (bit, flag) in [
        (ActionFlags::JUMP, W::JUMP),
        (ActionFlags::FIRE, W::FIRE),
        (ActionFlags::RELOAD, W::RELOAD),
        (ActionFlags::EQUIP, W::EQUIP),
        (ActionFlags::UNEQUIP, W::UNEQUIP),
        (ActionFlags::MELEE, W::MELEE),
        (ActionFlags::BLOCK, W::BLOCK),
        (ActionFlags::ACTIVATE, W::ACTIVATE),
    ] {
        if f.contains(bit) {
            out |= flag;
        }
    }
    out
}

fn to_frame_flags(f: FrameFlags) -> motion_types::FrameFlags {
    use motion_types::FrameFlags as W;
    let mut out = W::empty();
    for (bit, flag) in [
        (FrameFlags::FIRST_PERSON, W::FIRST_PERSON),
        (FrameFlags::IN_COMBAT, W::IN_COMBAT),
        (FrameFlags::SUSPENDED, W::SUSPENDED),
        (FrameFlags::RAGDOLLED, W::RAGDOLLED),
        (FrameFlags::DEAD, W::DEAD),
    ] {
        if f.contains(bit) {
            out |= flag;
        }
    }
    out
}

fn to_intent(i: &Intent) -> motion_types::Intent {
    motion_types::Intent {
        desired_velocity: to_vec3(i.desired_velocity),
        desired_facing: i.desired_facing,
        stance: match i.stance {
            Stance::Stand => motion_types::Stance::Stand,
            Stance::Sneak => motion_types::Stance::Sneak,
            Stance::Swim => motion_types::Stance::Swim,
            Stance::Airborne => motion_types::Stance::Airborne,
        },
        speed_class: match i.speed_class {
            SpeedClass::Idle => motion_types::SpeedClass::Idle,
            SpeedClass::Walk => motion_types::SpeedClass::Walk,
            SpeedClass::Run => motion_types::SpeedClass::Run,
            SpeedClass::Sprint => motion_types::SpeedClass::Sprint,
        },
        aim_target: i.aim_target.map(to_vec3),
        look_target: i.look_target.map(to_vec3),
        weapon_type: i.weapon_type.clone(),
        weapon_drawn: i.weapon_drawn,
        actions: to_action_flags(i.actions),
        path_corners: i.path_corners.iter().copied().map(to_vec3).collect(),
        analog: i.analog.map(|a| motion_types::AnalogPush {
            push: a.push,
            walk_speed: a.walk_speed,
            full_speed: a.full_speed,
        }),
    }
}

fn to_skeleton(s: &SkeletonInfo) -> motion_types::SkeletonInfo {
    motion_types::SkeletonInfo {
        skeleton_id: s.skeleton_id,
        skeleton_path: s.skeleton_path.clone(),
        names: s.names.clone(),
        parents: s.parents.clone(),
        rest: s.rest.iter().copied().map(to_pose).collect(),
        accum_root: s.accum_root,
        non_accum_root: s.non_accum_root,
    }
}

pub(super) fn to_wit_frame(f: ActorFrameIn) -> motion_types::ActorFrameIn {
    motion_types::ActorFrameIn {
        actor: f.actor,
        lod: f.lod,
        skeleton_id: f.skeleton_id,
        skeleton: f.skeleton.as_ref().map(to_skeleton),
        root: to_root(f.root),
        velocity: to_vec3(f.velocity),
        ground: to_ground(f.ground),
        intent: to_intent(&f.intent),
        speed_mult: f.speed_mult,
        flags: to_frame_flags(f.flags),
        state: f.state,
        events: f
            .events
            .into_iter()
            .rev()
            .take(phase4a::MAX_EVENTS_PER_ACTOR)
            .rev()
            .map(to_event)
            .collect(),
    }
}

fn to_event(e: phase4a::AnimEvent) -> motion_types::AnimEvent {
    use motion_types::AnimEvent as W;
    use phase4a::AnimEvent as E;
    match e {
        E::Equip(t) => W::Equip(t),
        E::Unequip => W::Unequip,
        E::Fire => W::Fire,
        E::ReloadStart(s) => W::ReloadStart(s),
        E::MeleeStart => W::MeleeStart,
        E::Jump => W::Jump,
        E::Land(v) => W::Land(v),
        E::SneakOn => W::SneakOn,
        E::SneakOff => W::SneakOff,
        E::HitTaken(h) => W::HitTaken(motion_types::HitInfo {
            point: to_vec3(h.point),
            direction: to_vec3(h.direction),
            force: h.force,
            body_part: h.body_part,
            weapon_type: h.weapon_type,
            crippled: h.crippled,
        }),
        E::LimbCrippled(l) => W::LimbCrippled(l),
        E::Death => W::Death,
        E::PoseSuspended(r) => W::PoseSuspended(match r {
            phase4a::SuspendReason::Dialogue => motion_types::SuspendReason::Dialogue,
            phase4a::SuspendReason::Dead => motion_types::SuspendReason::Dead,
            phase4a::SuspendReason::OutCold => motion_types::SuspendReason::OutCold,
            phase4a::SuspendReason::Scripted => motion_types::SuspendReason::Scripted,
            phase4a::SuspendReason::Other => motion_types::SuspendReason::Other,
        }),
        E::PoseResumed => W::PoseResumed,
    }
}

pub(super) fn from_wit_motion_out(m: motion_types::MotionOut) -> MotionOut {
    MotionOut {
        actor: m.actor,
        state: m.state,
        displacement: from_vec3(m.displacement),
        facing: m.facing,
        pass_through: m.pass_through,
        view: m.view.map(|v| [v.drop, v.roll]),
    }
}

pub(super) fn to_wit_post(p: ActorPost) -> motion_types::ActorPost {
    motion_types::ActorPost {
        actor: p.actor,
        skeleton_id: p.skeleton_id,
        actual_displacement: to_vec3(p.actual_displacement),
        root: to_root(p.root),
        ground: to_ground(p.ground),
        vanilla_pose: p
            .vanilla_pose
            .map(|pose| pose.into_iter().map(to_pose).collect()),
    }
}

pub(super) fn from_wit_pose_out(p: motion_types::PoseOut) -> (u32, Vec<BonePose>, Vec<u64>) {
    (p.actor, p.pose.into_iter().map(from_pose).collect(), p.mask)
}

// ---------------------------------------------------------------------------
// Cut 4A (Pillars 1–3): radio-audio, combat-vats, camera-cinematic,
// world-destruct, events-v04
// ---------------------------------------------------------------------------

const MAX_RADIO_STATIONS_PER_MOD: usize = 8;
const MAX_MUSIC_STEMS_PER_MOD: usize = 8;
const MAX_VATS_PARTS_PER_MOD: usize = 64;
const MAX_CUTSCENES_PER_MOD: usize = 8;
const MAX_DESTRUCTIBLES_PER_MOD: usize = 256;

fn wit_vec3(v: types::Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn to_wit_vec3(v: [f32; 3]) -> types::Vec3 {
    types::Vec3 {
        x: v[0],
        y: v[1],
        z: v[2],
    }
}

fn from_wit_body_visibility(
    v: crate::runtime::v031::input_camera_ext::BodyVisibility,
) -> crate::phase2b::BodyVisibility {
    use crate::runtime::v031::input_camera_ext::BodyVisibility as W;
    match v {
        W::Inherit => crate::phase2b::BodyVisibility::Inherit,
        W::HideThirdPerson => crate::phase2b::BodyVisibility::HideThirdPerson,
        W::HideAll => crate::phase2b::BodyVisibility::HideAll,
        W::HideHead => crate::phase2b::BodyVisibility::HideHead,
    }
}

fn to_wit_cutscene_state(s: phase4b::CutsceneState) -> camera_cinematic::CutsceneState {
    match s {
        phase4b::CutsceneState::Playing => camera_cinematic::CutsceneState::Playing,
        phase4b::CutsceneState::Completed => camera_cinematic::CutsceneState::Completed,
        phase4b::CutsceneState::Skipped => camera_cinematic::CutsceneState::Skipped,
        phase4b::CutsceneState::Cancelled => camera_cinematic::CutsceneState::Cancelled,
    }
}

fn from_wit_event_kind_v04(kind: events_v04::EventV04Kind) -> phase4b::EventV04Kind {
    match kind {
        events_v04::EventV04Kind::RadioTrackFinished => phase4b::EventV04Kind::RadioTrackFinished,
        events_v04::EventV04Kind::RadioQuestNews => phase4b::EventV04Kind::RadioQuestNews,
        events_v04::EventV04Kind::VatsPartHit => phase4b::EventV04Kind::VatsPartHit,
        events_v04::EventV04Kind::VatsPartDestroyed => phase4b::EventV04Kind::VatsPartDestroyed,
        events_v04::EventV04Kind::CutsceneFinished => phase4b::EventV04Kind::CutsceneFinished,
        events_v04::EventV04Kind::PropStageChanged => phase4b::EventV04Kind::PropStageChanged,
        events_v04::EventV04Kind::PropFractured => phase4b::EventV04Kind::PropFractured,
        events_v04::EventV04Kind::NetHttpResponse => phase4b::EventV04Kind::NetHttpResponse,
        events_v04::EventV04Kind::NetWsMessage => phase4b::EventV04Kind::NetWsMessage,
        events_v04::EventV04Kind::NetWsClosed => phase4b::EventV04Kind::NetWsClosed,
        events_v04::EventV04Kind::DialogueChoice => phase4b::EventV04Kind::DialogueChoice,
        events_v04::EventV04Kind::DialogueClosed => phase4b::EventV04Kind::DialogueClosed,
    }
}

pub(super) fn to_wit_event_v04(event: &phase4b::EventV04) -> events_v04::EventV04 {
    match event {
        phase4b::EventV04::RadioTrackFinished {
            station,
            station_key,
            track_id,
            ..
        } => events_v04::EventV04::RadioTrackFinished(events_v04::RadioTrackEvent {
            station: station.get(),
            station_key: station_key.clone(),
            track_id: track_id.clone(),
        }),
        phase4b::EventV04::RadioQuestNews {
            station,
            station_key,
            quest,
            stage,
            ..
        } => events_v04::EventV04::RadioQuestNews(events_v04::RadioQuestNewsEvent {
            station: station.get(),
            station_key: station_key.clone(),
            quest: *quest,
            stage: *stage,
        }),
        phase4b::EventV04::VatsPartHit {
            part,
            part_id,
            damage,
            remaining_hp,
            destroyed,
            ..
        } => events_v04::EventV04::VatsPartHit(events_v04::VatsPartHitEvent {
            part: part.get(),
            part_id: part_id.clone(),
            damage: *damage,
            remaining_hp: *remaining_hp,
            destroyed: *destroyed,
        }),
        phase4b::EventV04::VatsPartDestroyed {
            part,
            part_id,
            damage,
            remaining_hp,
            destroyed,
            ..
        } => events_v04::EventV04::VatsPartDestroyed(events_v04::VatsPartHitEvent {
            part: part.get(),
            part_id: part_id.clone(),
            damage: *damage,
            remaining_hp: *remaining_hp,
            destroyed: *destroyed,
        }),
        phase4b::EventV04::CutsceneFinished {
            cutscene,
            key,
            state,
            ..
        } => events_v04::EventV04::CutsceneFinished(events_v04::CutsceneFinishedEvent {
            cutscene: cutscene.get(),
            key: key.clone(),
            state: to_wit_cutscene_state(*state),
        }),
        phase4b::EventV04::PropStageChanged {
            handle,
            stage_index,
            remaining_hp,
            breached,
            impact_point,
            ..
        } => events_v04::EventV04::PropStageChanged(events_v04::PropFractureEvent {
            handle: handle.get(),
            stage_index: *stage_index,
            remaining_hp: *remaining_hp,
            breached: *breached,
            impact_point: to_wit_vec3(*impact_point),
        }),
        phase4b::EventV04::PropFractured {
            handle,
            stage_index,
            remaining_hp,
            breached,
            impact_point,
            ..
        } => events_v04::EventV04::PropFractured(events_v04::PropFractureEvent {
            handle: handle.get(),
            stage_index: *stage_index,
            remaining_hp: *remaining_hp,
            breached: *breached,
            impact_point: to_wit_vec3(*impact_point),
        }),
        phase4b::EventV04::NetHttpResponse {
            ticket,
            status,
            headers,
            body,
            error,
            ..
        } => events_v04::EventV04::NetHttpResponse(events_v04::NetHttpResponseEvent {
            ticket: *ticket,
            status: *status,
            headers: headers.clone(),
            body: body.clone(),
            error: error.clone(),
        }),
        phase4b::EventV04::NetWsMessage {
            handle, payload, ..
        } => events_v04::EventV04::NetWsMessage(events_v04::NetWsMessageEvent {
            handle: handle.get(),
            payload: match payload {
                phase4b::NetWsPayload::Text(t) => events_v04::NetWsPayload::Text(t.clone()),
                phase4b::NetWsPayload::Binary(b) => events_v04::NetWsPayload::Binary(b.clone()),
            },
        }),
        phase4b::EventV04::NetWsClosed {
            handle,
            code,
            reason,
            ..
        } => events_v04::EventV04::NetWsClosed(events_v04::NetWsClosedEvent {
            handle: handle.get(),
            code: *code,
            reason: reason.clone(),
        }),
        phase4b::EventV04::DialogueChoice {
            scene, choice_id, ..
        } => events_v04::EventV04::DialogueChoice(events_v04::DialogueChoiceEvent {
            scene: scene.get(),
            choice_id: choice_id.clone(),
        }),
        phase4b::EventV04::DialogueClosed { scene, reason, .. } => {
            events_v04::EventV04::DialogueClosed(events_v04::DialogueClosedEvent {
                scene: scene.get(),
                reason: match reason {
                    phase4b::DialogueCloseReason::ChoiceClosed => {
                        events_v04::DialogueCloseReason::ChoiceClosed
                    }
                    phase4b::DialogueCloseReason::ModClosed => {
                        events_v04::DialogueCloseReason::ModClosed
                    }
                    phase4b::DialogueCloseReason::Escaped => {
                        events_v04::DialogueCloseReason::Escaped
                    }
                    phase4b::DialogueCloseReason::OwnerRetired => {
                        events_v04::DialogueCloseReason::OwnerRetired
                    }
                    phase4b::DialogueCloseReason::Interrupted => {
                        events_v04::DialogueCloseReason::Interrupted
                    }
                },
            })
        }
    }
}

impl Data {
    fn phase4b_host(&self) -> Result<std::sync::Arc<dyn phase4b::Phase4bHost>, types::Error> {
        let state = self.scope.state();
        Ok(state
            .phase4b()
            .unwrap_or_else(|| std::sync::Arc::new(phase4b::NullPhase4bHost)))
    }

    fn alloc_phase4b_handle(
        &self,
        kind: HandleKind,
        quota: usize,
    ) -> Result<HandleToken, types::Error> {
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.handles().owner_kind_backends(&owner, kind).len() >= quota {
            return Err(failed(format!(
                "{} quota exceeded (max {quota} per mod)",
                kind.name()
            )));
        }
        state
            .insert_handle(
                &owner,
                OwnedResource::new(kind, 0),
                std::collections::BTreeSet::new(),
            )
            .map_err(scope_error)
    }

    fn check_phase4b_handle(&self, raw: u64, kind: HandleKind) -> Result<HandleToken, types::Error> {
        let token = HandleToken::new(raw)
            .ok_or_else(|| invalid_arg(format!("invalid {} handle", kind.name())))?;
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.handles().get(&self.scope.owner, token, kind).is_err() {
            return Err(gameplay::error(
                ErrorCode::NotFound,
                format!("{} handle {raw} not owned by this mod", kind.name()),
            ));
        }
        Ok(token)
    }

    fn release_phase4b_handle(
        &self,
        raw: u64,
        kind: HandleKind,
    ) -> Result<Option<HandleToken>, types::Error> {
        let Some(token) = HandleToken::new(raw) else {
            return Ok(None);
        };
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        if state.handles().get(&self.scope.owner, token, kind).is_err() {
            return Ok(None);
        }
        state
            .release_handle(&self.scope.owner, token, kind)
            .map_err(handle_error)?;
        Ok(Some(token))
    }
}

impl balance_game::Host for Data {
    fn balance_start(&mut self, spec: balance_game::BalanceSpec) -> Result<(), types::Error> {
        self.v04_claim_stage("balance-game", "ui.menus")?;
        let spec = phase4b::BalanceSpec {
            title: spec.title,
            ring: spec.ring,
            ball: spec.ball,
            push: spec.push,
            push_gap: spec.push_gap,
            steer: spec.steer,
            damping: spec.damping,
            hold_secs: spec.hold_secs,
            out_secs: spec.out_secs,
        };
        phase4b::validate_balance_spec(&spec).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.phase4b_host()?
            .execute(phase4b::Phase4bCommand::Balance { owner, spec: Some(spec) })
            .map_err(failed)
    }

    fn balance_stop(&mut self) -> Result<(), types::Error> {
        self.v04_claim_stage("balance-game", "ui.menus")?;
        let owner = self.scope.owner.clone();
        self.phase4b_host()?
            .execute(phase4b::Phase4bCommand::Balance { owner, spec: None })
            .map_err(failed)
    }

    fn balance_now(&mut self) -> Result<Option<balance_game::BalanceView>, types::Error> {
        self.v04_api("balance-game")?;
        let owner = self.scope.owner.clone();
        Ok(self.phase4b_host()?.balance_view(&owner).map(|v| balance_game::BalanceView {
            state: match v.state {
                phase4b::BalanceOutcome::Countdown => balance_game::BalanceOutcome::Countdown,
                phase4b::BalanceOutcome::Running => balance_game::BalanceOutcome::Running,
                phase4b::BalanceOutcome::Won => balance_game::BalanceOutcome::Won,
                phase4b::BalanceOutcome::Lost => balance_game::BalanceOutcome::Lost,
            },
            held: v.held,
            out: v.out,
            x: v.x,
            y: v.y,
        }))
    }
}

impl coop_players::Host for Data {
    fn player_actor(&mut self, peer: u8) -> Result<Option<u32>, types::Error> {
        self.v04_api("coop-players")?;
        Ok(self.phase4b_host()?.player_actor(peer))
    }

    fn friendly_fire_on(&mut self) -> Result<bool, types::Error> {
        self.v04_api("coop-players")?;
        Ok(self.phase4b_host()?.friendly_fire())
    }
}

impl water::Host for Data {
    fn surface_at(&mut self, point: types::Vec3) -> Result<Option<f32>, types::Error> {
        self.v04_read_stage("water", "game.read")?;
        let point = [point.x, point.y, point.z];
        crate::phase2a::validate_vec3(point, "point").map_err(invalid_arg)?;
        Ok(self.phase2b_host().and_then(|h| h.water_surface_at(point)))
    }
}

impl limp_bodies::Host for Data {
    fn set_limp_feel(&mut self, actor: u32, feel: Option<limp_bodies::LimpFeel>) -> Result<(), types::Error> {
        self.v04_claim_stage("limp-bodies", "physics.write")?;
        let feel = feel.map(|f| phase4a::LimpFeel {
            soft: f.soft,
            pull: f.pull,
            scatter: f.scatter,
            relaxed: f.relaxed.into_iter().map(|j| phase4a::RelaxedJoint { bone: j.bone, bend: j.bend, out: j.out }).collect(),
        });
        phase4a::validate_limp_feel(actor, feel.as_ref().unwrap_or(&phase4a::LimpFeel::default())).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase4a_command(&owner, Phase4aCommand::SetLimpFeel { actor, feel });
        Ok(())
    }
}

impl light_input::Host for Data {
    fn take_light_toggle(&mut self) -> Result<light_input::LightToggle, types::Error> {
        use super::LightTick;
        self.v04_claim_stage("light-input", "input.bind")?;
        if self.light_tick == LightTick::Closed {
            return Ok(light_input::LightToggle { fired: false, label: None, hold: None });
        }
        let toggle = self.phase2b_host().map(|h| h.light_toggle()).unwrap_or_default();
        let fired = toggle.fired && self.light_tick == LightTick::Ready;
        if fired {
            self.light_tick = LightTick::Taken;
        }
        let (label, hold) = toggle.hint.unzip();
        Ok(light_input::LightToggle { fired, label, hold })
    }
}

impl crosshair::Host for Data {
    fn visible(&mut self) -> Result<bool, types::Error> {
        self.v04_read_stage("crosshair", "ui.overlay")?;
        Ok(self.phase2b_host().is_some_and(|h| h.crosshair_visible()))
    }

    fn hud_color(&mut self) -> Result<crosshair::Rgb, types::Error> {
        self.v04_read_stage("crosshair", "ui.overlay")?;
        let host = self.phase2b1_host().ok_or_else(|| failed("no HUD to read"))?;
        let [r, g, b] = host.hud_color();
        Ok(crosshair::Rgb { r, g, b })
    }

    fn prompt(&mut self, spec: crosshair::PromptSpec) -> Result<(), types::Error> {
        use crate::phase2b::{Phase2bCommand, PromptLine, PromptSpec};
        self.v04_claim_stage("crosshair", "ui.overlay")?;
        if spec.lines.len() > 4 {
            return Err(invalid_arg("prompt allows at most four extra lines"));
        }
        let spec = PromptSpec {
            action: spec.action,
            name: spec.name.unwrap_or_default(),
            key: spec.key,
            form: spec.form,
            weight: spec.weight,
            value: spec.value,
            note: spec.note.filter(|s| !s.is_empty()),
            grey: spec.grey,
            lines: spec.lines.into_iter().map(|l| PromptLine {
                key: l.key, hold: l.hold, action: l.action,
            }).collect(),
        };
        spec.validate().map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let load_ordinal = self.load_ordinal();
        self.scope.state().record_phase2b_command(&owner, Phase2bCommand::Prompt {
            owner: owner.clone(), load_ordinal, spec: Box::new(spec),
        });
        Ok(())
    }
}

impl Data {
    /// `form` when it is an item this mod defined and still has.
    fn own_runtime_form(&self, form: u32, field: &str) -> Result<u32, types::Error> {
        self.scope
            .state()
            .handles()
            .owner_kind_backends(&self.scope.owner, HandleKind::RuntimeForm)
            .iter()
            .any(|&(_, backend)| backend == u64::from(form))
            .then_some(form)
            .ok_or_else(|| denied(format!("{field} {form:#010x} is not an item this mod defined")))
    }
}

impl item_looks::Host for Data {
    fn set_item_icon(&mut self, item: u32, icon: Option<String>) -> Result<(), types::Error> {
        self.v04_claim_stage("item-looks", "content.define")?;
        if let Some(path) = &icon {
            crate::phase2a::validate_asset_path(path, crate::phase2c::ICON_ASSET_EXTS, false, "icon").map_err(invalid_arg)?;
        }
        let item = self.own_runtime_form(item, "item")?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(&owner, crate::phase2c::Phase2cCommand::SetItemIcon { owner: owner.clone(), item, icon });
        Ok(())
    }

    fn set_held_shown(&mut self, actor: u32, weapon: u32, shown: bool) -> Result<(), types::Error> {
        self.v04_claim_stage("item-looks", "content.define")?;
        if actor != 0x14 {
            self.permit("game.write")?;
        }
        crate::phase2b::validate_ref_id(actor, "actor").map_err(invalid_arg)?;
        let weapon = self.own_runtime_form(weapon, "weapon")?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(&owner, crate::phase2c::Phase2cCommand::SetHeldShown { owner: owner.clone(), actor, weapon, shown });
        Ok(())
    }
}

impl container_rules::Host for Data {
    async fn set_rules(&mut self, container: u32, rules: Option<container_rules::Rules>) -> Result<(), types::Error> {
        self.v04_claim_stage("container-rules", "game.write")?;
        crate::phase2b::validate_ref_id(container, "container").map_err(invalid_arg)?;
        let rules = rules.map(|r| crate::phase2c::ContainerRules {
            only: r.only.map(|rows| {
                rows.into_iter().map(|row| crate::phase2c::ContainerItemRule { item: row.item, most: row.most, text: row.text }).collect()
            }),
            text: r.text,
            quest_text: r.quest_text,
            max_weight: r.max_weight,
            weight_text: r.weight_text,
        });
        if let Some(rules) = &rules {
            crate::phase2c::validate_container_rules(rules).map_err(invalid_arg)?;
        }
        let target = self.scope.state().spawn_target(&self.scope.owner, container);
        let crate::phase2c::SpawnTarget::Live(container) = target else {
            return Err(gameplay::error(ErrorCode::NotLoaded, "the container is not in the world yet"));
        };
        let base = self
            .game("game.write", move |game| {
                let id = fnv_sim::FormId(container);
                let world = &game.world;
                Ok(world.peek(id).map(|r| r.base).or_else(|| world.placed.get(id).map(|r| r.base)).map(|base| base.0))
            })
            .await?
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, format!("no reference {container:#010x}")))?;
        let base = self.own_runtime_form(base, "container base")?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2c_command(&owner, crate::phase2c::Phase2cCommand::SetContainerRules { owner: owner.clone(), container, base, rules });
        Ok(())
    }
}

impl radio_audio::Host for Data {
    fn game_stations(&mut self) -> Result<Vec<radio_audio::GameStation>, types::Error> {
        self.v04_api("radio-audio")?;
        Ok(self
            .phase4b_host()?
            .game_stations()
            .into_iter()
            .map(|(form, name, receivable)| radio_audio::GameStation { form, name, receivable })
            .collect())
    }

    fn set_source(&mut self, key: String, spec: Option<radio_audio::RadioSource>) -> Result<(), types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let spec = spec.map(|s| phase4b::RadioSource {
            station: s.station,
            pos: wit_vec3(s.pos),
            range: s.range,
            volume: s.volume,
            listener_inside: s.listener_inside,
            line: s.line.map(|l| phase4b::SourceLine { file: l.file, flat_file: l.flat_file, into: l.into }),
        });
        if let Some(spec) = &spec {
            phase4b::validate_radio_source(&key, spec).map_err(invalid_arg)?;
        }
        let owner = self.scope.owner.clone();
        self.phase4b_host()?
            .execute(phase4b::Phase4bCommand::SetRadioSource { owner, key, spec })
            .map_err(failed)
    }

    fn source_line_now(&mut self, key: String) -> Result<Option<radio_audio::SourceLine>, types::Error> {
        self.v04_api("radio-audio")?;
        let owner = self.scope.owner.clone();
        Ok(self
            .phase4b_host()?
            .radio_source_line(&owner, &key)
            .map(|l| radio_audio::SourceLine { file: l.file, flat_file: l.flat_file, into: l.into }))
    }

    fn register_radio_station(
        &mut self,
        spec: radio_audio::RadioStationSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let spec = phase4b::RadioStationSpec {
            key: spec.key,
            name: spec.name,
            transmitter: spec.transmitter.map(|tx| phase4b::RadioTransmitter {
                world_id: tx.world_id,
                position: wit_vec3(tx.position),
                radius: tx.radius,
                static_falloff: tx.static_falloff,
            }),
            tracks: spec
                .tracks
                .into_iter()
                .map(|t| phase4b::RadioTrack {
                    id: t.id,
                    asset: t.asset,
                    title: t.title,
                    artist: t.artist,
                    duration_secs: t.duration_secs,
                })
                .collect(),
            shuffle: spec.shuffle,
            loop_playlist: spec.loop_playlist,
            initial_enabled: spec.initial_enabled,
        };
        phase4b::validate_radio_station(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::RadioStation, MAX_RADIO_STATIONS_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::RegisterRadioStation {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::RadioStation);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn unregister_radio_station(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::RadioStation)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UnregisterRadioStation {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn take_tune(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let token = self.check_phase4b_handle(handle, HandleKind::RadioStation)?;
        Ok(self.phase4b_host()?.take_tune(&self.scope.owner, token))
    }

    fn queue_radio_dj_line(
        &mut self,
        station: u64,
        asset: String,
        subtitle: Option<String>,
        interrupt: bool,
    ) -> Result<(), types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        phase4b::validate_dj_line(&asset, subtitle.as_deref()).map_err(invalid_arg)?;
        let token = self.check_phase4b_handle(station, HandleKind::RadioStation)?;
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::QueueRadioDjLine {
            owner: self.scope.owner.clone(),
            station: token,
            asset,
            subtitle,
            interrupt,
        })
        .map_err(failed)
    }

    fn set_music_stems(
        &mut self,
        spec: radio_audio::MusicStemsSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        let spec = phase4b::MusicStemsSpec {
            key: spec.key,
            stems: spec
                .stems
                .into_iter()
                .map(|s| phase4b::MusicStem {
                    name: s.name,
                    asset: s.asset,
                    weight: s.weight,
                })
                .collect(),
            crossfade_ms: spec.crossfade_ms,
            volume: spec.volume,
        };
        phase4b::validate_music_stems(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::MusicStems, MAX_MUSIC_STEMS_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::SetMusicStems {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::MusicStems);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn update_music_stem_weights(
        &mut self,
        handle: u64,
        weights: Vec<(String, f32)>,
        crossfade_ms: u32,
    ) -> Result<(), types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        phase4b::validate_stem_weights(&weights, crossfade_ms).map_err(invalid_arg)?;
        let token = self.check_phase4b_handle(handle, HandleKind::MusicStems)?;
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UpdateMusicStemWeights {
            owner: self.scope.owner.clone(),
            token,
            weights,
            crossfade_ms,
        })
        .map_err(failed)
    }

    fn clear_music_stems(&mut self, handle: u64, fade_ms: u32) -> Result<bool, types::Error> {
        self.v04_api("radio-audio")?;
        self.permit_mutation("audio.radio")?;
        if fade_ms > 30_000 {
            return Err(invalid_arg("fade_ms must be <= 30000"));
        }
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::MusicStems)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::ClearMusicStems {
            owner: self.scope.owner.clone(),
            token,
            fade_ms,
        })
        .map_err(failed)?;
        Ok(true)
    }
}

impl combat_vats::Host for Data {
    fn register_vats_part(
        &mut self,
        target: combat_vats::VatsTarget,
        spec: combat_vats::VatsPartSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("combat-vats")?;
        self.permit_mutation("combat.vats")?;
        let target = match target {
            combat_vats::VatsTarget::ActorRef(r) => phase4b::VatsTarget::ActorRef(r),
            combat_vats::VatsTarget::Vehicle(h) => {
                let tok = self.check_phase4b_handle(h, HandleKind::Vehicle)?;
                phase4b::VatsTarget::Vehicle(tok)
            }
            combat_vats::VatsTarget::Rig(h) => {
                let tok = self.check_phase4b_handle(h, HandleKind::SkinnedRig)?;
                phase4b::VatsTarget::Rig(tok)
            }
        };
        let spec = phase4b::VatsPartSpec {
            part_id: spec.part_id,
            display_name: spec.display_name,
            bone_or_node: spec.bone_or_node,
            local_offset: wit_vec3(spec.local_offset),
            hit_radius: spec.hit_radius,
            hit_chance_mod: spec.hit_chance_mod,
            damage_mult: spec.damage_mult,
            max_hp: spec.max_hp,
            destructible: spec.destructible,
        };
        phase4b::validate_vats_part(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::VatsPart, MAX_VATS_PARTS_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::RegisterVatsPart {
            owner: self.scope.owner.clone(),
            token,
            target,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::VatsPart);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn unregister_vats_part(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("combat-vats")?;
        self.permit_mutation("combat.vats")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::VatsPart)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UnregisterVatsPart {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn get_vats_part_hp(&mut self, handle: u64) -> Result<f32, types::Error> {
        self.v04_api("combat-vats")?;
        self.permit("combat.vats")?;
        let token = self.check_phase4b_handle(handle, HandleKind::VatsPart)?;
        let host = self.phase4b_host()?;
        host.get_vats_part_hp(&self.scope.owner, token)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "VATS part not found"))
    }
}

impl camera_cinematic::Host for Data {
    fn play_cutscene(&mut self, spec: camera_cinematic::CutsceneSpec) -> Result<u64, types::Error> {
        self.v04_api("camera-cinematic")?;
        self.permit_mutation("camera.cinematic")?;
        let spec = phase4b::CutsceneSpec {
            key: spec.key,
            duration_secs: spec.duration_secs,
            camera_track: spec
                .camera_track
                .into_iter()
                .map(|kf| phase4b::CameraKeyframe {
                    time_secs: kf.time_secs,
                    position: wit_vec3(kf.position),
                    look_at: wit_vec3(kf.look_at),
                    fov_deg: kf.fov_deg,
                    roll_deg: kf.roll_deg,
                })
                .collect(),
            actor_cues: spec
                .actor_cues
                .into_iter()
                .map(|c| phase4b::ActorCue {
                    time_secs: c.time_secs,
                    actor: c.actor,
                    move_to: c.move_to.map(wit_vec3),
                    anim_group: c.anim_group,
                    look_at: c.look_at.map(wit_vec3),
                })
                .collect(),
            subtitles: spec
                .subtitles
                .into_iter()
                .map(|s| phase4b::SubtitleCue {
                    time_secs: s.time_secs,
                    duration_secs: s.duration_secs,
                    speaker: s.speaker,
                    text: s.text,
                    voice_asset: s.voice_asset,
                })
                .collect(),
            letterbox: spec.letterbox,
            body_visibility: from_wit_body_visibility(spec.body_visibility),
            skippable: spec.skippable,
            lock_movement: spec.lock_movement,
            priority: spec.priority,
        };
        phase4b::validate_cutscene(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::Cutscene, MAX_CUTSCENES_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::PlayCutscene {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Cutscene);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn stop_cutscene(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("camera-cinematic")?;
        self.permit_mutation("camera.cinematic")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::Cutscene)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::StopCutscene {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn cutscene_status(
        &mut self,
        handle: u64,
    ) -> Result<camera_cinematic::CutsceneState, types::Error> {
        self.v04_api("camera-cinematic")?;
        self.permit("camera.cinematic")?;
        let token = self.check_phase4b_handle(handle, HandleKind::Cutscene)?;
        let host = self.phase4b_host()?;
        host.cutscene_status(&self.scope.owner, token)
            .map(to_wit_cutscene_state)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "cutscene not found"))
    }
}

impl world_destruct::Host for Data {
    fn register_destructible(
        &mut self,
        target: world_destruct::DestructTarget,
        spec: world_destruct::DestructibleSpec,
    ) -> Result<u64, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit_mutation("world.destruct")?;
        let target = match target {
            world_destruct::DestructTarget::WorldRef(r) => phase4b::DestructTarget::WorldRef(r),
            world_destruct::DestructTarget::PropHandle(h) => {
                let tok = self.check_phase4b_handle(h, HandleKind::MeshInstance)?;
                phase4b::DestructTarget::PropHandle(tok)
            }
        };
        let spec = phase4b::DestructibleSpec {
            max_hp: spec.max_hp,
            stages: spec
                .stages
                .into_iter()
                .map(|s| phase4b::FractureStage {
                    hp_threshold: s.hp_threshold,
                    replacement_asset: s.replacement_asset,
                    sound_asset: s.sound_asset,
                    vfx_id: s.vfx_id,
                })
                .collect(),
            debris: spec.debris.map(|d| phase4b::DebrisSpec {
                chunk_count: d.chunk_count,
                chunk_asset: d.chunk_asset,
                impulse_scale: d.impulse_scale,
                lifetime_secs: d.lifetime_secs,
            }),
            invalidate_navmesh: spec.invalidate_navmesh,
            disable_collision_on_breach: spec.disable_collision_on_breach,
        };
        phase4b::validate_destructible(&spec).map_err(invalid_arg)?;
        let token = self.alloc_phase4b_handle(HandleKind::Destructible, MAX_DESTRUCTIBLES_PER_MOD)?;
        let host = self.phase4b_host()?;
        if let Err(err) = host.execute(Phase4bCommand::RegisterDestructible {
            owner: self.scope.owner.clone(),
            token,
            target,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Destructible);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn unregister_destructible(&mut self, handle: u64) -> Result<bool, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit_mutation("world.destruct")?;
        let Some(token) = self.release_phase4b_handle(handle, HandleKind::Destructible)? else {
            return Ok(false);
        };
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::UnregisterDestructible {
            owner: self.scope.owner.clone(),
            token,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn fracture_prop(
        &mut self,
        handle: u64,
        impact_point: types::Vec3,
        impulse: types::Vec3,
        damage: f32,
    ) -> Result<bool, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit_mutation("world.destruct")?;
        let impact_point = wit_vec3(impact_point);
        let impulse = wit_vec3(impulse);
        phase4b::validate_fracture_impulse(impact_point, impulse, damage).map_err(invalid_arg)?;
        let token = self.check_phase4b_handle(handle, HandleKind::Destructible)?;
        let host = self.phase4b_host()?;
        host.execute(Phase4bCommand::FractureProp {
            owner: self.scope.owner.clone(),
            token,
            impact_point,
            impulse,
            damage,
        })
        .map_err(failed)?;
        Ok(true)
    }

    fn get_destructible_hp(&mut self, handle: u64) -> Result<f32, types::Error> {
        self.v04_api("world-destruct")?;
        self.permit("world.destruct")?;
        let token = self.check_phase4b_handle(handle, HandleKind::Destructible)?;
        let host = self.phase4b_host()?;
        host.get_destructible_hp(&self.scope.owner, token)
            .ok_or_else(|| gameplay::error(ErrorCode::NotFound, "destructible not found"))
    }
}

impl dust::Host for Data {
    fn emit_dust(&mut self, d: dust::DustSpec) -> Result<(), types::Error> {
        self.puff(d, None)
    }

    fn emit_puff(&mut self, d: dust::DustSpec, m: dust::PuffMotion) -> Result<(), types::Error> {
        let motion = crate::phase2a::PuffMotion {
            growth: m.growth,
            wind: m.wind,
            rise: m.rise,
            drag: m.drag,
            swirl: m.swirl,
            camera_fade: m.camera_fade,
        };
        self.puff(d, Some(motion))
    }
}

impl Data {
    fn puff(&mut self, d: dust::DustSpec, motion: Option<crate::phase2a::PuffMotion>) -> Result<(), types::Error> {
        use crate::phase2a::{validate_particle_spec, ParticleEmitterSpec, Phase2aCommand, Rgb, VfxAnchor};
        self.v04_claim_stage("dust", "vfx.draw")?;
        if !(0.0..=512.0).contains(&d.size) || !(0.0..=15.0).contains(&d.lifetime) {
            return Err(invalid_arg("dust size or lifetime out of range"));
        }
        let color = Rgb { r: d.color.r, g: d.color.g, b: d.color.b };
        let spec = ParticleEmitterSpec {
            anchor: VfxAnchor::World(from_vec3(d.pos)),
            velocity: from_vec3(d.vel),
            spread_angle: 0.15,
            rate: 0.0,
            lifetime: d.lifetime,
            size_start: d.size,
            size_end: d.size * 2.2,
            color_start: color,
            color_end: color,
            alpha: d.strength,
            gravity: 0.0,
            texture: None,
            burst_count: 1,
            additive: false,
            emit_radius: 0.0,
        };
        validate_particle_spec(&spec, true).map_err(invalid_arg)?;
        if let Some(motion) = &motion {
            crate::phase2a::validate_puff_motion(motion).map_err(invalid_arg)?;
        }
        if d.strength > 0.0 {
            let owner = self.scope.owner.clone();
            self.scope.state().record_command(&owner, Phase2aCommand::EmitDust { spec, motion, facing_light: d.facing_light });
        }
        Ok(())
    }
}

fn seat_motion(m: vehicle_motion::SeatMotion) -> crate::phase2d::SeatMotion {
    use crate::phase2d::{SeatAnchor, SeatKey, SeatMotion, SeatPart};
    use vehicle_motion::{SeatAnchor as A, SeatPart as P};
    SeatMotion {
        duration: m.duration,
        keys: m.keys.into_iter().map(|k| SeatKey {
            part: match k.part {
                P::Hips => SeatPart::Hips, P::Head => SeatPart::Head,
                P::LeftHand => SeatPart::LeftHand, P::RightHand => SeatPart::RightHand,
                P::LeftFoot => SeatPart::LeftFoot, P::RightFoot => SeatPart::RightFoot,
                P::Turn => SeatPart::Turn, P::Door => SeatPart::Door,
            },
            time: k.time,
            anchor: match k.anchor {
                A::Standing => SeatAnchor::Standing, A::Seated => SeatAnchor::Seated,
                A::Vehicle => SeatAnchor::Vehicle, A::Door => SeatAnchor::Door,
                A::Body => SeatAnchor::Body,
            },
            pos: from_vec3(k.pos),
            lift: k.lift,
        }).collect(),
    }
}

impl vehicle_impacts::Host for Data {
    fn set_hit_dismember(&mut self, enabled: bool) -> Result<(), types::Error> {
        self.v04_claim_stage("vehicle-impacts", "vehicles.control")?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        if host.is_guest() { return Err(invalid_arg("only the host decides what vehicle hits do")); }
        state.record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetHitDismember { enabled });
        Ok(())
    }
}

impl vehicle_shot_boxes::Host for Data {
    fn set_shot_boxes(&mut self, vehicle_key: String, boxes: Vec<vehicle_shot_boxes::ShotBox>) -> Result<(), types::Error> {
        self.v04_claim_stage("vehicle-shot-boxes", "vehicles.control")?;
        crate::phase2d::validate_key(&vehicle_key, "vehicle-key").map_err(invalid_arg)?;
        let boxes: Vec<_> = boxes.into_iter().map(|b| crate::phase2d::ShotBox {
            center: [b.center.x, b.center.y, b.center.z],
            half_extents: [b.half_extents.x, b.half_extents.y, b.half_extents.z],
        }).collect();
        crate::phase2d::validate_shot_boxes(&boxes).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetShotBoxes { vehicle_key, boxes });
        Ok(())
    }
}

impl vehicle_motion::Host for Data {
    fn define_tracked(&mut self, spec: super::v02::vehicles::VehicleSpec) -> Result<(), types::Error> {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        self.register_vehicle_spec(spec, true)
    }

    fn local_seat(&mut self, handle: super::v02::modifier_types::OwnedHandle)
        -> Result<Option<u8>, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        Ok(host.local_seat(&self.scope.owner, token))
    }

    fn set_passenger_pose(&mut self, handle: super::v02::modifier_types::OwnedHandle,
        seat: u8, offset: types::Vec3, yaw_node: String) -> Result<types::Vec3, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let offset = from_vec3(offset);
        if yaw_node.len() > 44 || !offset.iter().all(|x| x.is_finite() && x.abs() <= 1024.) {
            return Err(invalid_arg("invalid passenger pose"));
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        let local_pos = host.passenger_pose(&owner, token, seat, offset, &yaw_node)
            .map_err(super::v02::p2b_host_err)?;
        state.record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetPassengerPose {
            token, seat, local_pos,
        });
        Ok(to_vec3(local_pos))
    }

    fn remote_seat(&mut self, handle: super::v02::modifier_types::OwnedHandle, peer: u8)
        -> Result<Option<u8>, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let host = self.scope.state().phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        Ok(host.remote_seat(&self.scope.owner, token, peer))
    }

    fn get_track_speeds(&mut self, handle: super::v02::modifier_types::OwnedHandle)
        -> Result<vehicle_motion::TrackSpeeds, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        let [left, right] = host.track_speeds(&self.scope.owner, token)
            .map_err(super::v02::p2b_host_err)?;
        Ok(vehicle_motion::TrackSpeeds { left, right })
    }

    fn get_steering(&mut self, handle: super::v02::modifier_types::OwnedHandle) -> Result<f32, types::Error> {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        host.steering(&self.scope.owner, token).map_err(super::v02::p2b_host_err)
    }

    fn set_pivot_target(&mut self, handle: super::v02::modifier_types::OwnedHandle,
        node: String, spec: vehicle_motion::PivotTarget) -> Result<f32, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let vehicle_motion::PivotTarget { pitch, lower, upper, rate, target } = spec;
        if ![lower, upper, rate, target].into_iter().all(f32::is_finite)
            || lower > upper || lower < -1000.0 || upper > 1000.0 || rate <= 0.0 || rate > 500.0
            || node.len() > 44 || node.contains(char::is_control) || upper - lower > std::f32::consts::TAU + 0.00001
        {
            return Err(invalid_arg("invalid pivot limits, node or rate"));
        }
        crate::phase2d::validate_part_transform(&node, [0.0; 3], [0., 0., 0., 1.], [1.; 3])
            .map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        if host.is_guest() { return Err(invalid_arg("only the host controls pivots")); }
        let angle = host.pivot_angle(&owner, token, &node).map_err(super::v02::p2b_host_err)?;
        state.record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetPivot {
            token, node, pitch, lower, upper, rate, target: target.clamp(lower, upper),
        });
        Ok(angle)
    }

    fn set_pose(&mut self, handle: super::v02::modifier_types::OwnedHandle,
        pos: types::Vec3, rot: Option<(f32, f32, f32, f32)>, world: Option<u32>) -> Result<(), types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let pos = [pos.x, pos.y, pos.z];
        let rot = rot.map(|(x, y, z, w)| [x, y, z, w]);
        if !pos.iter().all(|v| v.is_finite() && v.abs() < 1.0e7)
            || rot.is_some_and(|q| !q.iter().all(|v| v.is_finite()) || q.iter().map(|v| v * v).sum::<f32>() < 1.0e-6)
        {
            return Err(invalid_arg("invalid pose"));
        }
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        let host = state.phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        if host.is_guest() { return Err(invalid_arg("only the host moves vehicles")); }
        state.record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetPose { token, pos, rot, world });
        Ok(())
    }

    fn hold_use(&mut self, handle: super::v02::modifier_types::OwnedHandle, hold: bool)
        -> Result<(), types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::HoldUse { token, hold });
        Ok(())
    }

    fn get_use(&mut self, handle: super::v02::modifier_types::OwnedHandle)
        -> Result<vehicle_motion::UseState, types::Error>
    {
        use crate::phase2d::UseState;
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?;
        let host = self.scope.state().phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        Ok(match host.use_state(&self.scope.owner, token) {
            UseState::Idle => vehicle_motion::UseState::Idle,
            UseState::Pressed => vehicle_motion::UseState::Pressed,
            UseState::Asked => vehicle_motion::UseState::Asked,
            UseState::Seated => vehicle_motion::UseState::Seated,
            UseState::Refused => vehicle_motion::UseState::Refused,
        })
    }

    fn seat_player(&mut self, handle: super::v02::modifier_types::OwnedHandle, seat: Option<u8>)
        -> Result<(), types::Error>
    {
        use super::v02::vehicles::Host as _;
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        if HandleKind::from(handle.kind) == HandleKind::Vehicle {
            let seat = seat.ok_or_else(|| invalid_arg("name a seat of this vehicle"))?;
            return self.mount_actor(handle, u32::from(seat), fnv_sim::FormId::PLAYER_REF.0);
        }
        let token = self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?;
        if seat.is_some_and(|s| s > 1) {
            return Err(invalid_arg("a ride mesh has seats 0 and 1"));
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SeatPlayer { token, seat });
        Ok(())
    }

    fn get_ride_place(&mut self, handle: super::v02::modifier_types::OwnedHandle)
        -> Result<Option<vehicle_motion::RidePlace>, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?;
        let host = self.scope.state().phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        Ok(host.ride_place(&self.scope.owner, token).map(|p| vehicle_motion::RidePlace {
            pos: to_vec3(p.pos),
            heading: p.heading,
            seats: p.seats.into_iter().map(to_vec3).collect(),
        }))
    }

    fn get_ride_rotation(&mut self, handle: super::v02::modifier_types::OwnedHandle)
        -> Result<Option<(f32, f32, f32, f32)>, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?;
        let host = self.scope.state().phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        Ok(host.ride_place(&self.scope.owner, token).map(|p| p.rot.into()))
    }

    fn set_ride_rise(&mut self, handle: super::v02::modifier_types::OwnedHandle, rise: Option<vehicle_motion::RideRise>)
        -> Result<(), types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?;
        let rise = rise.map(|r| crate::phase2d::RideRise { wait: r.wait, time: r.time });
        if let Some(r) = &rise {
            r.validate().map_err(invalid_arg)?;
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetRideRise { token, rise });
        Ok(())
    }

    fn set_grips(&mut self, handle: super::v02::modifier_types::OwnedHandle, hold: Option<vehicle_motion::GripHold>)
        -> Result<(), types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        let hold = hold.map(|h| crate::phase2d::GripHold { turn: h.turn, open: [h.open_left, h.open_right] });
        if let Some(h) = &hold {
            h.validate().map_err(invalid_arg)?;
        }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetGrips { token, hold });
        Ok(())
    }

    fn set_hit_material(&mut self, vehicle_key: String, material: Option<String>) -> Result<(), types::Error> {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        crate::phase2d::validate_key(&vehicle_key, "vehicle-key").map_err(invalid_arg)?;
        let material = crate::phase2d::hit_material(material.as_deref()).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetHitMaterial {
            vehicle_key, material,
        });
        Ok(())
    }

    fn set_seat_motion(&mut self, handle: super::v02::modifier_types::OwnedHandle, seat: u8, entering: bool,
        motion: Option<vehicle_motion::SeatMotion>) -> Result<(), types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let (token, seats) = if HandleKind::from(handle.kind) == HandleKind::Vehicle {
            (self.check_handle(handle, HandleKind::Vehicle)?, 8)
        } else {
            (self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?, 2)
        };
        let motion = motion.map(seat_motion);
        if let Some(m) = &motion { m.validate().map_err(invalid_arg)?; }
        if seat >= seats { return Err(invalid_arg("no such seat")); }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetSeatMotion {
            token, seat, entering, motion,
        });
        Ok(())
    }

    fn set_seat_exits(&mut self, handle: super::v02::modifier_types::OwnedHandle, seat: u8,
        exits: Vec<vehicle_motion::SeatExit>) -> Result<(), types::Error>
    {
        use crate::phase2d::{BodyKey, SeatExit, MAX_SEAT_EXITS};
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        if exits.len() > MAX_SEAT_EXITS { return Err(invalid_arg("too many seat exits")); }
        let exits: Vec<_> = exits.into_iter().map(|e| SeatExit {
            pos: from_vec3(e.pos),
            through: e.through.map(from_vec3),
            motion: e.motion.map(seat_motion),
            body: e.body.into_iter().map(|k| BodyKey {
                time: k.time, front: from_vec3(k.front), up: from_vec3(k.up),
            }).collect(),
            door: e.door,
        }).collect();
        for e in &exits { e.validate().map_err(invalid_arg)?; }
        if seat >= 8 { return Err(invalid_arg("no such seat")); }
        let owner = self.scope.owner.clone();
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::SetSeatExits {
            token, seat, exits,
        });
        Ok(())
    }

    fn throw_actor(&mut self, handle: super::v02::modifier_types::OwnedHandle, actor: u32, velocity: types::Vec3,
        spin: types::Vec3) -> Result<types::Vec3, types::Error>
    {
        self.v04_claim_stage("vehicle-motion", "vehicles.control")?;
        if actor != 0x14 { self.v02_stage("physics-movement", "physics.write", true)?; }
        let token = self.check_handle(handle, HandleKind::Vehicle)?;
        crate::phase2b::validate_ref_id(actor, "actor").map_err(invalid_arg)?;
        let capped = |v: types::Vec3, most: f32| {
            let v = from_vec3(v);
            let len = v.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
            let k = (f64::from(most) / len.max(1e-6)).min(1.0);
            v.iter().all(|x| x.is_finite()).then(|| v.map(|x| (f64::from(x) * k) as f32))
        };
        let velocity = capped(velocity, crate::phase2b::MAX_CHAR_SPEED).ok_or_else(|| invalid_arg("velocity must be finite"))?;
        let spin = capped(spin, crate::phase2d::MAX_THROW_SPIN).ok_or_else(|| invalid_arg("spin must be finite"))?;
        let owner = self.scope.owner.clone();
        let host = self.scope.state().phase2d().ok_or_else(|| invalid_arg("vehicle host unavailable"))?;
        let velocity = host.throw_way(&owner, token, actor, velocity).map_err(super::v02::p2b_host_err)?;
        self.scope.state().record_phase2d_command(&owner, crate::phase2d::Phase2dCommand::ThrowActor {
            token, actor, velocity, spin,
        });
        Ok(types::Vec3 { x: velocity[0], y: velocity[1], z: velocity[2] })
    }
}

impl ride_crash::Host for Data {
    fn get_ride_wheels(&mut self) -> Result<Vec<ride_crash::WheelContact>, types::Error> {
        self.v04_read_stage("ride-crash", "vehicles.control")?;
        let ride = self.scope.state().phase2d().and_then(|host| host.get_ride_state());
        Ok(ride.into_iter().flat_map(|r| r.wheels).map(|w| ride_crash::WheelContact {
            grounded: w.grounded,
            point: to_vec3(w.point),
            slip: w.slip,
            surface: w.surface.into(),
        }).collect())
    }

    fn get_ride_motion(&mut self) -> Result<Option<ride_crash::RideMotion>, types::Error> {
        self.v04_claim_stage("ride-crash", "vehicles.control")?;
        Ok(self.scope.state().phase2d().and_then(|host| host.get_ride_state()).map(|s| {
            let m = s.motion;
            ride_crash::RideMotion {
                signed_speed: m.signed_speed,
                vertical_speed: m.vertical_speed,
                bank: m.bank,
                pitch: m.pitch,
                compression_front: m.compression[0],
                compression_rear: m.compression[1],
                seat: to_vec3(m.seat),
                seat_rotation: to_quat(m.seat_rotation),
                eye: to_vec3(m.eye),
                first_person: m.view.map(|v| v.0),
                view_position: m.view.map(|v| to_vec3(v.1)),
                view_rotation: m.view.map(|v| to_quat(v.2)),
            }
        }))
    }

    fn add_ride_view(&mut self, offset: types::Vec3, angles: types::Vec3) -> Result<(), types::Error> {
        use crate::phase2d::{Phase2dCommand, RideViewDelta};
        self.v04_claim_stage("ride-crash", "vehicles.control")?;
        self.check_permission("input.bind")?;
        let offset = from_vec3(offset);
        let angles = from_vec3(angles);
        if !offset.iter().all(|n| n.abs() <= 12.0) || !angles.iter().all(|n| n.abs() <= 0.25) {
            return Err(invalid_arg("ride view exceeds 12 units or 0.25 radians per axis"));
        }
        let mut state = self.scope.state();
        let ride = state.phase2d().and_then(|host| host.get_ride_state())
            .ok_or_else(|| gameplay::error(ErrorCode::NotLoaded, "no mounted ride"))?;
        let delta = RideViewDelta { generation: ride.motion.generation, offset, angles };
        state.record_phase2d_command(&self.scope.owner, Phase2dCommand::AddRideView(delta));
        Ok(())
    }

    fn set_crash_tolerance(
        &mut self,
        handle: super::v02::modifier_types::OwnedHandle,
        t: ride_crash::CrashTolerance,
    ) -> Result<(), types::Error> {
        use crate::phase2d::{CrashTolerance, Phase2dCommand};
        self.v04_claim_stage("ride-crash", "vehicles.control")?;
        let token = match HandleKind::from(handle.kind) {
            HandleKind::Vehicle => self.check_handle(handle, HandleKind::Vehicle)?,
            HandleKind::MeshInstance => self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?,
            _ => return Err(gameplay::error(ErrorCode::WrongType, "expected a vehicle or ride mesh")),
        };
        if ![t.min_impact_speed, t.max_land_fall_speed, t.min_melee_damage,
             t.min_power_damage, t.min_blast_damage, t.max_blast_distance]
            .into_iter().all(|v| v.is_finite() && v >= 0.0)
            || !(0.0..=90.0).contains(&t.head_on_angle)
            || !(90.0..=180.0).contains(&t.flip_angle)
            || ![t.max_land_pitch, t.max_land_lean, t.max_land_yaw]
                .into_iter().all(|v| (0.0..=180.0).contains(&v))
        {
            return Err(invalid_arg("invalid crash speed, damage, distance or angle"));
        }
        let tolerance = CrashTolerance {
            min_impact_speed: t.min_impact_speed,
            head_on_angle: t.head_on_angle,
            max_land_fall_speed: t.max_land_fall_speed,
            max_land_pitch: t.max_land_pitch,
            max_land_lean: t.max_land_lean,
            max_land_yaw: t.max_land_yaw,
            flip_angle: t.flip_angle,
            min_melee_damage: t.min_melee_damage,
            min_power_damage: t.min_power_damage,
            min_blast_damage: t.min_blast_damage,
            max_blast_distance: t.max_blast_distance,
        };
        let mut state = self.scope.state();
        if state.phase2d().is_none() {
            return Err(gameplay::error(ErrorCode::NotLoaded, "vehicle host is not attached"));
        }
        state.record_phase2d_command(
            &self.scope.owner, Phase2dCommand::SetCrashTolerance { token, tolerance },
        );
        Ok(())
    }

    fn set_ride_feel(
        &mut self,
        handle: super::v02::modifier_types::OwnedHandle,
        t: ride_crash::RideFeel,
    ) -> Result<(), types::Error> {
        use crate::phase2d::{Phase2dCommand, RideFeel};
        self.v04_claim_stage("ride-crash", "vehicles.control")?;
        let token = match HandleKind::from(handle.kind) {
            HandleKind::Vehicle => self.check_handle(handle, HandleKind::Vehicle)?,
            HandleKind::MeshInstance => self.check_handle_with_subkind(handle, HandleKind::MeshInstance, 0)?,
            _ => return Err(gameplay::error(ErrorCode::WrongType, "expected a vehicle or ride mesh")),
        };
        let stock = RideFeel::default();
        let feel = RideFeel {
            stiffness: t.stiffness.unwrap_or(stock.stiffness),
            damping: t.damping.unwrap_or(stock.damping),
            travel: t.travel.unwrap_or(stock.travel),
            rough_absorption: t.rough_absorption.unwrap_or(stock.rough_absorption),
            steering: t.steering.unwrap_or(stock.steering),
            lean_response: t.lean_response.unwrap_or(stock.lean_response),
            terrain_slip_deg: t.terrain_slip_deg.unwrap_or(stock.terrain_slip_deg),
            air_pitch: t.air_pitch.unwrap_or(stock.air_pitch),
            air_gravity: t.air_gravity.unwrap_or(stock.air_gravity),
            landing_absorption: t.landing_absorption.unwrap_or(stock.landing_absorption),
            chase_lag: t.chase_lag.unwrap_or(stock.chase_lag),
            chase_pullback: t.chase_pullback.unwrap_or(stock.chase_pullback),
        };
        if ![feel.stiffness, feel.damping, feel.travel, feel.steering, feel.lean_response,
             feel.air_pitch, feel.air_gravity, feel.chase_pullback]
            .into_iter().all(|v| (0.5..=1.5).contains(&v))
            || !(0.5..=3.0).contains(&feel.chase_lag)
            || !(0.0..=1.0).contains(&feel.rough_absorption)
            || !(0.0..=1.0).contains(&feel.landing_absorption)
            || !(0.0..=10.0).contains(&feel.terrain_slip_deg)
        {
            return Err(invalid_arg("ride feel value outside supported range"));
        }
        let mut state = self.scope.state();
        if state.phase2d().is_none() {
            return Err(gameplay::error(ErrorCode::NotLoaded, "vehicle host is not attached"));
        }
        state.record_phase2d_command(&self.scope.owner, Phase2dCommand::SetRideFeel { token, feel });
        Ok(())
    }
}

impl events_v04::Host for Data {
    async fn effect_profile(
        &mut self,
        actor: u32,
    ) -> Result<Option<events_v04::EffectProfileInfo>, types::Error> {
        self.v04_read_stage("events-v04", "game.read")?;
        self.game("game.read", move |game| {
            Ok(game
                .effect_profile(fnv_sim::FormId(actor))
                .map(|p| events_v04::EffectProfileInfo {
                    child: p.child,
                    kind: p.kind.into(),
                    fluid: None,
                }))
        })
        .await
    }

    fn observe_effects(
        &mut self,
        kind: events_v04::Observation,
        enabled: bool,
    ) -> Result<(), types::Error> {
        use crate::phase2a::*;
        self.v04_claim_stage("events-v04", "game.read")?;
        let mask = match kind {
            events_v04::Observation::Impact => OBSERVE_IMPACT,
            events_v04::Observation::FragmentContact => OBSERVE_CONTACT,
            events_v04::Observation::FragmentMotion => OBSERVE_MOTION,
        };
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::EffectFlags {
                owner: owner.clone(),
                mask,
                enabled,
            },
        );
        Ok(())
    }

    fn subscribe_v04(&mut self, kind: events_v04::EventV04Kind) {
        if self.api < crate::ApiVersion::V04 || !self.permissions.contains("events") {
            return;
        }
        self.extensions.events_v04_mask |= from_wit_event_kind_v04(kind).bit();
    }

    fn unsubscribe_v04(&mut self, kind: events_v04::EventV04Kind) {
        if self.api < crate::ApiVersion::V04 || !self.permissions.contains("events") {
            return;
        }
        self.extensions.events_v04_mask &= !from_wit_event_kind_v04(kind).bit();
    }
}

impl Data {
    fn phase4c_procedural_host(&self) -> Result<std::sync::Arc<dyn Phase4cProceduralHost>, String> {
        self.scope
            .state()
            .phase4c_procedural()
            .ok_or_else(|| "procedural-gfx host is not attached".to_owned())
    }

    fn phase4c_bridge_host(&self) -> Result<std::sync::Arc<dyn Phase4cBridgeHost>, String> {
        self.scope
            .state()
            .phase4c_bridge()
            .ok_or_else(|| "external-bridge host is not attached".to_owned())
    }

    fn phase4c_world_host(&self) -> Result<std::sync::Arc<dyn Phase4cWorldHost>, types::Error> {
        self.scope
            .state()
            .phase4c_world()
            .ok_or_else(|| gameplay::error(ErrorCode::NotLoaded, "world-v04 host is not attached"))
    }
}

fn from_wit_rgba8(c: procedural_gfx::Rgba8) -> phase4c_procedural::Rgba8 {
    phase4c_procedural::Rgba8 {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn from_wit_canvas_op(op: procedural_gfx::CanvasOp) -> phase4c_procedural::CanvasOp {
    match op {
        procedural_gfx::CanvasOp::Clear(c) => phase4c_procedural::CanvasOp::Clear(from_wit_rgba8(c)),
        procedural_gfx::CanvasOp::FillRect(r) => {
            phase4c_procedural::CanvasOp::FillRect(phase4c_procedural::RectOp {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
                color: from_wit_rgba8(r.color),
                stroke_width: r.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::StrokeRect(r) => {
            phase4c_procedural::CanvasOp::StrokeRect(phase4c_procedural::RectOp {
                x: r.x,
                y: r.y,
                width: r.width,
                height: r.height,
                color: from_wit_rgba8(r.color),
                stroke_width: r.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::Line(l) => {
            phase4c_procedural::CanvasOp::Line(phase4c_procedural::LineOp {
                x0: l.x0,
                y0: l.y0,
                x1: l.x1,
                y1: l.y1,
                color: from_wit_rgba8(l.color),
                thickness: l.thickness,
            })
        }
        procedural_gfx::CanvasOp::FillCircle(c) => {
            phase4c_procedural::CanvasOp::FillCircle(phase4c_procedural::CircleOp {
                cx: c.cx,
                cy: c.cy,
                radius: c.radius,
                color: from_wit_rgba8(c.color),
                stroke_width: c.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::StrokeCircle(c) => {
            phase4c_procedural::CanvasOp::StrokeCircle(phase4c_procedural::CircleOp {
                cx: c.cx,
                cy: c.cy,
                radius: c.radius,
                color: from_wit_rgba8(c.color),
                stroke_width: c.stroke_width,
            })
        }
        procedural_gfx::CanvasOp::Blit(b) => {
            phase4c_procedural::CanvasOp::Blit(phase4c_procedural::BlitOp {
                dst_x: b.dst_x,
                dst_y: b.dst_y,
                src_width: b.src_width,
                src_height: b.src_height,
                pixels: b.pixels,
            })
        }
        procedural_gfx::CanvasOp::BitmapText(t) => {
            phase4c_procedural::CanvasOp::BitmapText(phase4c_procedural::TextOp {
                x: t.x,
                y: t.y,
                text: t.text,
                color: from_wit_rgba8(t.color),
                scale: t.scale,
            })
        }
    }
}

fn from_wit_proc_mesh(spec: procedural_gfx::ProceduralMeshSpec) -> phase4c_procedural::ProceduralMeshSpec {
    phase4c_procedural::ProceduralMeshSpec {
        positions: spec.positions.into_iter().map(wit_vec3).collect(),
        normals: spec.normals.into_iter().map(wit_vec3).collect(),
        uvs: spec.uvs.into_iter().map(|v| [v.x, v.y]).collect(),
        indices: spec.indices,
        world_pos: spec.world_pos.map(wit_vec3),
        double_sided: spec.double_sided,
    }
}

impl procedural_gfx::Host for Data {
    fn create_dynamic_texture(&mut self, width: u32, height: u32) -> Result<u64, String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        phase4c_procedural::validate_texture_dims(width, height)?;
        let token = self
            .alloc_phase4b_handle(
                HandleKind::DynamicTexture,
                phase4c_procedural::MAX_DYNAMIC_TEXTURES_PER_MOD,
            )
            .map_err(|e| e.message)?;
        let host = self.phase4c_procedural_host()?;
        if let Err(err) = host.execute(Phase4cProceduralCommand::CreateDynamicTexture {
            owner: self.scope.owner.clone(),
            token,
            width,
            height,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::DynamicTexture);
            return Err(err);
        }
        Ok(token.get())
    }

    fn draw_canvas_ops(
        &mut self,
        tex: u64,
        ops: Vec<procedural_gfx::CanvasOp>,
    ) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let token = self
            .check_phase4b_handle(tex, HandleKind::DynamicTexture)
            .map_err(|e| e.message)?;
        let ops: Vec<_> = ops.into_iter().map(from_wit_canvas_op).collect();
        phase4c_procedural::validate_canvas_ops(&ops)?;
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::DrawCanvasOps {
            owner: self.scope.owner.clone(),
            token,
            ops,
        })
    }

    fn bind_dynamic_texture(
        &mut self,
        target: procedural_gfx::TextureBindTarget,
        tex: u64,
    ) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let tex_tok = self
            .check_phase4b_handle(tex, HandleKind::DynamicTexture)
            .map_err(|e| e.message)?;
        let target = match target {
            procedural_gfx::TextureBindTarget::PropHandle(h) => {
                let tok = self
                    .check_phase4b_handle(h, HandleKind::MeshInstance)
                    .map_err(|e| e.message)?;
                phase4c_procedural::TextureBindTarget::PropHandle(tok)
            }
            procedural_gfx::TextureBindTarget::ProceduralMesh(h) => {
                let tok = self
                    .check_phase4b_handle(h, HandleKind::ProceduralMesh)
                    .map_err(|e| e.message)?;
                phase4c_procedural::TextureBindTarget::ProceduralMesh(tok)
            }
            procedural_gfx::TextureBindTarget::HudElement(h) => {
                let tok = self
                    .check_phase4b_handle(h, HandleKind::HudElement)
                    .map_err(|e| e.message)?;
                phase4c_procedural::TextureBindTarget::HudElement(tok)
            }
        };
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::BindDynamicTexture {
            owner: self.scope.owner.clone(),
            target,
            tex: tex_tok,
        })
    }

    fn create_procedural_mesh(
        &mut self,
        spec: procedural_gfx::ProceduralMeshSpec,
    ) -> Result<u64, String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let spec = from_wit_proc_mesh(spec);
        phase4c_procedural::validate_procedural_mesh(&spec)?;
        let token = self
            .alloc_phase4b_handle(
                HandleKind::ProceduralMesh,
                phase4c_procedural::MAX_PROCEDURAL_MESHES_PER_MOD,
            )
            .map_err(|e| e.message)?;
        let host = self.phase4c_procedural_host()?;
        if let Err(err) = host.execute(Phase4cProceduralCommand::CreateProceduralMesh {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::ProceduralMesh);
            return Err(err);
        }
        Ok(token.get())
    }

    fn update_procedural_mesh(
        &mut self,
        mesh: u64,
        spec: procedural_gfx::ProceduralMeshSpec,
    ) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let token = self
            .check_phase4b_handle(mesh, HandleKind::ProceduralMesh)
            .map_err(|e| e.message)?;
        let spec = from_wit_proc_mesh(spec);
        phase4c_procedural::validate_procedural_mesh(&spec)?;
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::UpdateProceduralMesh {
            owner: self.scope.owner.clone(),
            token,
            spec,
        })
    }

    fn destroy_dynamic_texture(&mut self, tex: u64) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let Some(token) = self
            .release_phase4b_handle(tex, HandleKind::DynamicTexture)
            .map_err(|e| e.message)?
        else {
            return Err(format!("dynamic texture handle {tex} not found"));
        };
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::DestroyDynamicTexture {
            owner: self.scope.owner.clone(),
            token,
        })
    }

    fn destroy_procedural_mesh(&mut self, mesh: u64) -> Result<(), String> {
        self.v04_api("procedural-gfx").map_err(|e| e.message)?;
        self.permit_mutation("vfx.procedural").map_err(|e| e.message)?;
        let Some(token) = self
            .release_phase4b_handle(mesh, HandleKind::ProceduralMesh)
            .map_err(|e| e.message)?
        else {
            return Err(format!("procedural mesh handle {mesh} not found"));
        };
        let host = self.phase4c_procedural_host()?;
        host.execute(Phase4cProceduralCommand::DestroyProceduralMesh {
            owner: self.scope.owner.clone(),
            token,
        })
    }
}

impl external_bridge::Host for Data {
    fn http_request(&mut self, req: external_bridge::HttpRequestSpec) -> Result<u64, String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        let has_localhost = self.permissions.contains("net.localhost");
        let has_http = self.permissions.contains("net.http");
        if !has_localhost && !has_http {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        if self.in_hook || self.in_shutdown || self.motion || self.visual_state.is_some() {
            return Err("external-bridge is only available on the gameplay tier outside hooks/shutdown".into());
        }
        let spec = phase4c_bridge::HttpRequestSpec {
            method: match req.method {
                external_bridge::HttpMethod::Get => phase4c_bridge::HttpMethod::Get,
                external_bridge::HttpMethod::Post => phase4c_bridge::HttpMethod::Post,
                external_bridge::HttpMethod::Put => phase4c_bridge::HttpMethod::Put,
                external_bridge::HttpMethod::Patch => phase4c_bridge::HttpMethod::Patch,
                external_bridge::HttpMethod::Delete => phase4c_bridge::HttpMethod::Delete,
                external_bridge::HttpMethod::Head => phase4c_bridge::HttpMethod::Head,
            },
            url: req.url,
            headers: req
                .headers
                .into_iter()
                .map(|h| phase4c_bridge::HttpHeader {
                    name: h.name,
                    value: h.value,
                })
                .collect(),
            body: req.body,
            timeout_ms: req.timeout_ms,
        };
        let host = self.phase4c_bridge_host()?;
        host.http_request(&self.scope.owner, has_localhost, has_http, spec)
    }

    fn ws_connect(&mut self, url: String) -> Result<u64, String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        let has_localhost = self.permissions.contains("net.localhost");
        let has_http = self.permissions.contains("net.http");
        if !has_localhost && !has_http {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        if self.in_hook || self.in_shutdown || self.motion || self.visual_state.is_some() {
            return Err("external-bridge is only available on the gameplay tier outside hooks/shutdown".into());
        }
        let token = self
            .alloc_phase4b_handle(HandleKind::WebSocket, phase4c_bridge::MAX_OPEN_WS_PER_MOD)
            .map_err(|e| e.message)?;
        let host = self.phase4c_bridge_host()?;
        if let Err(err) =
            host.ws_connect(&self.scope.owner, token, has_localhost, has_http, url)
        {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::WebSocket);
            return Err(err);
        }
        Ok(token.get())
    }

    fn ws_send(&mut self, ws: u64, msg: external_bridge::WsMessage) -> Result<(), String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        if !self.permissions.contains("net.localhost") && !self.permissions.contains("net.http") {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        let token = self
            .check_phase4b_handle(ws, HandleKind::WebSocket)
            .map_err(|e| e.message)?;
        let msg = match msg {
            external_bridge::WsMessage::Text(t) => phase4c_bridge::WsMessage::Text(t),
            external_bridge::WsMessage::Binary(b) => phase4c_bridge::WsMessage::Binary(b),
        };
        let host = self.phase4c_bridge_host()?;
        host.ws_send(&self.scope.owner, token, msg)
    }

    fn ws_close(&mut self, ws: u64) -> Result<(), String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        if !self.permissions.contains("net.localhost") && !self.permissions.contains("net.http") {
            return Err("external-bridge requires net.localhost or net.http permission".into());
        }
        let Some(token) = self
            .release_phase4b_handle(ws, HandleKind::WebSocket)
            .map_err(|e| e.message)?
        else {
            return Err(format!("WebSocket handle {ws} not found"));
        };
        let host = self.phase4c_bridge_host()?;
        host.ws_close(&self.scope.owner, token)
    }

    fn telemetry_broadcast(&mut self, channel: String, payload: Vec<u8>) -> Result<(), String> {
        self.v04_api("external-bridge").map_err(|e| e.message)?;
        self.permit_mutation("net.localhost").map_err(|e| e.message)?;
        let host = self.phase4c_bridge_host()?;
        host.telemetry_broadcast(&self.scope.owner, channel, payload)
    }
}

fn from_wit_rgb(c: crate::runtime::v02::nvforever::api0_2_0::weather_sky::Rgb) -> crate::phase2a::Rgb {
    crate::phase2a::Rgb {
        r: c.r,
        g: c.g,
        b: c.b,
    }
}

impl world_builder_v04::Host for Data {
    fn define_worldspace(
        &mut self,
        spec: world_builder_v04::WorldspaceSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::WorldspaceSpec {
            key: spec.key,
            name: spec.name,
            parent_world_key: spec.parent_world_key,
            climate: spec.climate,
            default_cell_key: spec.default_cell_key,
        };
        phase4c_world::validate_worldspace_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::Worldspace,
            phase4c_world::MAX_WORLDSPACES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::DefineWorldspace {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Worldspace);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn define_cell(&mut self, spec: world_builder_v04::CellDefSpec) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::CellDefSpec {
            world_key: spec.world_key,
            key: spec.key,
            aliases: spec.aliases,
            name: spec.name,
            grid_x: spec.grid_x,
            grid_y: spec.grid_y,
            is_interior: spec.is_interior,
            spawn_pos: [spec.spawn_pos.x, spec.spawn_pos.y, spec.spawn_pos.z],
            spawn_yaw_deg: spec.spawn_yaw_deg,
        };
        phase4c_world::validate_cell_def_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token =
            self.alloc_phase4b_handle(HandleKind::WorldCell, phase4c_world::MAX_CELLS_PER_MOD)?;
        if let Err(err) = host.execute(Phase4cWorldCommand::DefineCell {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::WorldCell);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_static_chunk(
        &mut self,
        spec: world_builder_v04::StaticChunkSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::StaticChunkSpec {
            world_key: spec.world_key,
            cell_key: spec.cell_key,
            chunk_key: spec.chunk_key,
            placement_key: spec.placement_key,
            visual_asset: spec.visual_asset,
            collision_asset: spec.collision_asset,
            position: [spec.position.x, spec.position.y, spec.position.z],
            rotation_deg: [
                spec.rotation_deg.x,
                spec.rotation_deg.y,
                spec.rotation_deg.z,
            ],
            scale: spec.scale,
            stream_radius: spec.stream_radius,
        };
        phase4c_world::validate_static_chunk_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::StaticChunk,
            phase4c_world::MAX_STATIC_CHUNKS_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterStaticChunk {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::StaticChunk);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_heightfield(
        &mut self,
        spec: world_builder_v04::HeightfieldSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::HeightfieldSpec {
            world_key: spec.world_key,
            cell_key: spec.cell_key,
            chunk_key: spec.chunk_key,
            tile_x: spec.tile_x,
            tile_y: spec.tile_y,
            cols: spec.cols,
            rows: spec.rows,
            cell_size: spec.cell_size,
            origin: [spec.origin.x, spec.origin.y, spec.origin.z],
            heights: spec.heights,
            register_collision: spec.register_collision,
        };
        phase4c_world::validate_heightfield_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::Heightfield,
            phase4c_world::MAX_HEIGHTFIELDS_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterHeightfield {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::Heightfield);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_lighting_volume(
        &mut self,
        spec: world_builder_v04::LightingVolumeSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("world-builder-v04", "world.build")?;
        let spec = phase4c_world::LightingVolumeSpec {
            key: spec.key,
            shape: match spec.shape {
                world_builder_v04::LightingVolumeShape::BoxVolume => {
                    phase4c_world::LightingVolumeShape::BoxVolume
                }
                world_builder_v04::LightingVolumeShape::SphereVolume => {
                    phase4c_world::LightingVolumeShape::SphereVolume
                }
            },
            center: [spec.center.x, spec.center.y, spec.center.z],
            half_extents: [
                spec.half_extents.x,
                spec.half_extents.y,
                spec.half_extents.z,
            ],
            radius: spec.radius,
            priority: spec.priority,
            feather: spec.feather,
            ambient_color: spec.ambient_color.map(from_wit_rgb),
            ambient_intensity: spec.ambient_intensity,
            fog_color: spec.fog_color.map(from_wit_rgb),
            fog_near: spec.fog_near,
            fog_far: spec.fog_far,
            probe_tint: spec.probe_tint.map(from_wit_rgb),
            probe_intensity: spec.probe_intensity,
        };
        phase4c_world::validate_lighting_volume_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::LightingVolume,
            phase4c_world::MAX_LIGHTING_VOLUMES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterLightingVolume {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::LightingVolume);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn current_place(&mut self) -> world_builder_v04::PlaceKey {
        if self.v04_api("world-builder-v04").is_err()
            || self.check_permission("world.build").is_err()
        {
            return world_builder_v04::PlaceKey {
                mod_id: String::new(),
                world_key: String::new(),
                cell_key: String::new(),
                chunk_key: None,
            };
        }
        let place = self
            .phase4c_world_host()
            .map(|h| h.current_place())
            .unwrap_or_default();
        world_builder_v04::PlaceKey {
            mod_id: place.mod_id,
            world_key: place.world_key,
            cell_key: place.cell_key,
            chunk_key: place.chunk_key,
        }
    }
}

impl vfx_render_v04::Host for Data {
    fn set_default_impacts_hidden(
        &mut self,
        kind: String,
        hidden: bool,
    ) -> Result<(), types::Error> {
        use crate::phase2a::*;
        self.v04_claim_stage("vfx-render-v04", "vfx.draw")?;
        let mask = match kind.as_str() {
            "blood" => HIDE_ALL,
            "blood_spray" => HIDE_SPRAY,
            "blood_world" => HIDE_WORLD,
            "blood_body" => HIDE_BODY,
            _ => return Err(invalid_arg("unknown impact category")),
        };
        let owner = self.scope.owner.clone();
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::EffectFlags {
                owner: owner.clone(),
                mask,
                enabled: hidden,
            },
        );
        Ok(())
    }

    fn spawn_surface_decal(
        &mut self,
        spec: super::v02::vfx_render::DecalSpec,
        options: vfx_render_v04::DecalOptions,
    ) -> Result<super::v02::modifier_types::OwnedHandle, types::Error> {
        use crate::phase2a::{DecalOptions, Phase2aCommand, MAX_SURFACE_DECALS};
        self.v04_claim_stage("vfx-render-v04", "vfx.draw")?;
        let spec = super::v02::from_wit_decal_spec(spec);
        let options = DecalOptions {
            actor: options.actor,
            bone: options.bone,
            age: options.age,
            grow_secs: options.grow_secs,
            thickness: options.thickness,
            gloss: options.gloss,
            normal_map: options.normal_map,
            orm: options.orm,
        };
        options.validate(&spec).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let (token, handle) =
            self.mint_bounded_handle(HandleKind::Decal, 0, MAX_SURFACE_DECALS, "decal")?;
        self.scope.state().record_command(
            &owner,
            Phase2aCommand::SpawnDecal {
                owner: owner.clone(),
                token,
                spec,
                options: Some(Box::new(options)),
            },
        );
        Ok(handle)
    }

    fn spawn_static_batch(
        &mut self,
        spec: vfx_render_v04::StaticBatchSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("vfx-render-v04", "vfx.draw")?;
        let spec = phase4c_world::StaticBatchSpec {
            key: spec.key,
            asset: spec.asset,
            instances: spec
                .instances
                .into_iter()
                .map(|inst| phase4c_world::BatchInstance {
                    position: [inst.position.x, inst.position.y, inst.position.z],
                    rotation_deg: [
                        inst.rotation_deg.x,
                        inst.rotation_deg.y,
                        inst.rotation_deg.z,
                    ],
                    scale: inst.scale,
                })
                .collect(),
            cast_shadows: spec.cast_shadows,
            max_draw_distance: spec.max_draw_distance,
        };
        phase4c_world::validate_static_batch_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::StaticBatch,
            phase4c_world::MAX_STATIC_BATCHES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::SpawnStaticBatch {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::StaticBatch);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn register_reflection_probe(
        &mut self,
        spec: vfx_render_v04::ReflectionProbeSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("vfx-render-v04", "render.material")?;
        let spec = phase4c_world::ReflectionProbeSpec {
            key: spec.key,
            center: [spec.center.x, spec.center.y, spec.center.z],
            half_extents: [
                spec.half_extents.x,
                spec.half_extents.y,
                spec.half_extents.z,
            ],
            priority: spec.priority,
            feather: spec.feather,
            sky_tint: from_wit_rgb(spec.sky_tint),
            ground_tint: from_wit_rgb(spec.ground_tint),
            intensity: spec.intensity,
        };
        phase4c_world::validate_reflection_probe_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::ReflectionProbe,
            phase4c_world::MAX_REFLECTION_PROBES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::RegisterReflectionProbe {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::ReflectionProbe);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn texture_capabilities(&mut self) -> vfx_render_v04::TextureCaps {
        let permitted = self.permissions.contains("assets.preload")
            || self.permissions.contains("vfx.draw")
            || self.permissions.contains("render.material");
        let caps = if self.v04_api("vfx-render-v04").is_ok() && permitted {
            self.phase4c_world_host()
                .map(|h| h.texture_capabilities())
                .unwrap_or_default()
        } else {
            phase4c_world::TextureCaps::default()
        };
        vfx_render_v04::TextureCaps {
            bc7: caps.bc7,
            astc: caps.astc,
            etc2: caps.etc2,
            ktx2: caps.ktx2,
            dds: caps.dds,
            max_texture_dim: caps.max_texture_dim,
        }
    }
}

impl anim_ik_v04::Host for Data {
    fn move_rig_to_navmesh(
        &mut self,
        rig: u64,
        goal: types::Vec3,
        speed: f32,
        max_replans: u32,
    ) -> Result<bool, types::Error> {
        self.v04_claim_stage("anim-ik-v04", "anim.rig")?;
        if !(goal.x.is_finite() && goal.y.is_finite() && goal.z.is_finite()) {
            return Err(invalid_arg("navmesh goal must have finite coordinates"));
        }
        if !speed.is_finite() || speed <= 0.0 || speed > 4096.0 {
            return Err(invalid_arg("rig locomotion speed must be finite in (0, 4096]"));
        }
        if max_replans > phase4c_world::MAX_RIG_REPLANS {
            return Err(invalid_arg(format!(
                "max-replans exceeds {}",
                phase4c_world::MAX_RIG_REPLANS
            )));
        }
        let rig_token = self.check_phase4b_handle(rig, HandleKind::SkinnedRig)?;
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::MoveRigToNavmesh {
                owner: self.scope.owner.clone(),
                rig: rig_token,
                goal: [goal.x, goal.y, goal.z],
                speed,
                max_replans,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }

    fn stop_rig_locomotion(&mut self, rig: u64) -> Result<bool, types::Error> {
        self.v04_claim_stage("anim-ik-v04", "anim.rig")?;
        let rig_token = self.check_phase4b_handle(rig, HandleKind::SkinnedRig)?;
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::StopRigLocomotion {
                owner: self.scope.owner.clone(),
                rig: rig_token,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }

    fn attach_rig_proxy(
        &mut self,
        rig: u64,
        spec: anim_ik_v04::RigProxySpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("anim-ik-v04", "anim.rig")?;
        if spec.vats_part {
            self.permit("combat.vats")?;
        }
        let rig_token = self.check_phase4b_handle(rig, HandleKind::SkinnedRig)?;
        let spec = phase4c_world::RigProxySpec {
            part_id: spec.part_id,
            display_name: spec.display_name,
            joint: spec.joint,
            shape: match spec.shape {
                anim_ik_v04::ProxyShape::BoxShape => phase4c_world::ProxyShape::BoxShape,
                anim_ik_v04::ProxyShape::CapsuleShape => phase4c_world::ProxyShape::CapsuleShape,
            },
            local_offset: [
                spec.local_offset.x,
                spec.local_offset.y,
                spec.local_offset.z,
            ],
            half_extents: [
                spec.half_extents.x,
                spec.half_extents.y,
                spec.half_extents.z,
            ],
            radius: spec.radius,
            half_height: spec.half_height,
            damage_mult: spec.damage_mult,
            hit_chance_mod: spec.hit_chance_mod,
            max_hp: spec.max_hp,
            vats_part: spec.vats_part,
        };
        phase4c_world::validate_rig_proxy_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::RigHitProxy,
            phase4c_world::MAX_RIG_PROXIES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::AttachRigProxy {
            owner: self.scope.owner.clone(),
            rig: rig_token,
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::RigHitProxy);
            return Err(failed(err));
        }
        Ok(token.get())
    }
}

fn from_wit_dialogue_stage(stage: dialogue_v04::DialogueStageSpec) -> phase4c_world::DialogueStageSpec {
    phase4c_world::DialogueStageSpec {
        speaker: stage.speaker,
        lines: stage.lines,
        layout: match stage.layout {
            dialogue_v04::DialogueLayout::ListLayout => phase4c_world::DialogueLayout::List,
            dialogue_v04::DialogueLayout::WheelLayout => phase4c_world::DialogueLayout::Wheel,
        },
        choices: stage
            .choices
            .into_iter()
            .map(|c| phase4c_world::DialogueChoiceSpec {
                id: c.id,
                label: c.label,
                enabled: c.enabled,
                closes_scene: c.closes_scene,
            })
            .collect(),
        voice_asset: stage.voice_asset,
        voice_actor: stage.voice_actor,
        voice_duration_secs: stage.voice_duration_secs,
    }
}

impl dialogue_v04::Host for Data {
    fn open_dialogue_scene(
        &mut self,
        spec: dialogue_v04::DialogueSceneSpec,
    ) -> Result<u64, types::Error> {
        self.v04_claim_stage("dialogue-v04", "dialogue.scene")?;
        let spec = phase4c_world::DialogueSceneSpec {
            key: spec.key,
            stage: from_wit_dialogue_stage(spec.stage),
            modal_input: spec.modal_input,
            allow_escape: spec.allow_escape,
        };
        phase4c_world::validate_dialogue_scene_spec(&spec).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        let token = self.alloc_phase4b_handle(
            HandleKind::DialogueScene,
            phase4c_world::MAX_DIALOGUE_SCENES_PER_MOD,
        )?;
        if let Err(err) = host.execute(Phase4cWorldCommand::OpenDialogueScene {
            owner: self.scope.owner.clone(),
            token,
            spec,
        }) {
            let _ = self.release_phase4b_handle(token.get(), HandleKind::DialogueScene);
            return Err(failed(err));
        }
        Ok(token.get())
    }

    fn set_dialogue_stage(
        &mut self,
        scene: u64,
        stage: dialogue_v04::DialogueStageSpec,
    ) -> Result<bool, types::Error> {
        self.v04_claim_stage("dialogue-v04", "dialogue.scene")?;
        let scene_token = self.check_phase4b_handle(scene, HandleKind::DialogueScene)?;
        let stage = from_wit_dialogue_stage(stage);
        phase4c_world::validate_dialogue_stage_spec(&stage).map_err(invalid_arg)?;
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::SetDialogueStage {
                owner: self.scope.owner.clone(),
                scene: scene_token,
                stage,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }

    fn close_dialogue_scene(&mut self, scene: u64) -> Result<bool, types::Error> {
        self.v04_claim_stage("dialogue-v04", "dialogue.scene")?;
        let Some(scene_token) = self.release_phase4b_handle(scene, HandleKind::DialogueScene)?
        else {
            return Ok(false);
        };
        let host = self.phase4c_world_host()?;
        match host
            .execute(Phase4cWorldCommand::CloseDialogueScene {
                owner: self.scope.owner.clone(),
                scene: scene_token,
            })
            .map_err(failed)?
        {
            Phase4cWorldResult::Bool(ok) => Ok(ok),
            Phase4cWorldResult::Unit => Ok(true),
        }
    }
}

impl Data {
    fn rig_chain_change(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        id: String,
        change: phase3e::ChainChange,
    ) -> Result<(), types::Error> {
        self.v04_claim_stage("rig-chains", "anim.rig")?;
        let token = super::v03::parse_rig_handle(handle)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state.handles().get(&owner, token, HandleKind::SkinnedRig)
            .map_err(handle_error)?;
        state.validate_rig_chain(&owner, token, &id, &change).map_err(invalid_arg)?;
        state.record_phase3e_command(&owner, phase3e::Phase3eCommand::RigChain { token, id, change });
        Ok(())
    }

    fn rig_cutout_change(
        &mut self,
        rig: super::v03::anim_ik::OwnedHandle,
        joint: String,
        volumes: Vec<rig_joints::RigCutout>,
        photo: bool,
    ) -> Result<(), types::Error> {
        self.rig_drawing_change(rig, |token| {
            let joint = phase3e::validate_name("joint", &joint)?;
            if volumes.len() > 4 {
                return Err("at most four rig cutouts".into());
            }
            let volumes: Vec<_> = volumes.into_iter().map(|v| phase3e::RigCutout {
                center: from_vec3(v.center),
                half_extents: from_vec3(v.half_extents),
            }).collect();
            phase3e::validate_cutouts(&volumes)?;
            Ok(if photo {
                phase3e::Phase3eCommand::SetRigPhotoCutouts { token, joint, volumes }
            } else {
                phase3e::Phase3eCommand::SetRigCutouts { token, joint, volumes }
            })
        })
    }

    fn rig_drawing_change(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        command: impl FnOnce(HandleToken) -> Result<phase3e::Phase3eCommand, String>,
    ) -> Result<(), types::Error> {
        self.v04_claim_stage("rig-joints", "anim.rig")?;
        let token = super::v03::parse_rig_handle(handle)?;
        let command = command(token).map_err(invalid_arg)?;
        let owner = self.scope.owner.clone();
        let mut state = self.scope.state();
        state.drain_finished_phase2a_handles();
        state.handles().get(&owner, token, HandleKind::SkinnedRig)
            .map_err(handle_error)?;
        state.record_phase3e_command(&owner, command);
        Ok(())
    }
}

impl rig_chains::Host for Data {
    fn set_rig_chain(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        spec: rig_chains::RigChainSpec,
    ) -> Result<(), types::Error> {
        let chain = phase3e::ChainSpec {
            bones: spec.bones,
            stiffness: spec.stiffness,
            damping: spec.damping,
            drag: spec.drag,
            gravity: spec.gravity,
            wind_scale: spec.wind_scale,
        };
        self.rig_chain_change(handle, spec.id, phase3e::ChainChange::Set(chain))
    }

    fn drive_rig_chain(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        id: String,
        drive: rig_chains::RigChainDrive,
    ) -> Result<(), types::Error> {
        let drive = phase3e::ChainDrive {
            accel: drive.accel.map(from_vec3).unwrap_or_default(),
            wind_scale: drive.wind_scale,
            agitation: drive.agitation.unwrap_or_default(),
        };
        self.rig_chain_change(handle, id, phase3e::ChainChange::Drive(drive))
    }

    fn clear_rig_chain(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        id: String,
    ) -> Result<(), types::Error> {
        self.rig_chain_change(handle, id, phase3e::ChainChange::Clear)
    }
}

impl rig_joints::Host for Data {
    fn spawn_nif_rig(
        &mut self,
        spec: rig_joints::NifRigSpec,
    ) -> Result<super::v03::anim_ik::OwnedHandle, types::Error> {
        self.v04_claim_stage("rig-joints", "anim.rig")?;
        let nif = phase3e::NifSelection { root_node: spec.root_node, joints: spec.joints };
        nif.validate(&spec.asset_path).map_err(invalid_arg)?;
        let rig = phase3e::validate_rig_pose(&phase3e::SkinnedRigSpec {
            asset_path: spec.asset_path,
            pos: from_vec3(spec.pos),
            rot: from_quat(spec.rot),
            scale: spec.scale,
            initial_clip: None,
            looping: false,
            speed: 1.,
        }).map_err(invalid_arg)?;
        self.queue_rig(rig, Some(nif))
    }

    fn set_rig_cutouts(
        &mut self,
        rig: super::v03::anim_ik::OwnedHandle,
        joint: String,
        volumes: Vec<rig_joints::RigCutout>,
    ) -> Result<(), types::Error> {
        self.rig_cutout_change(rig, joint, volumes, false)
    }

    fn set_rig_photo_cutouts(
        &mut self,
        rig: super::v03::anim_ik::OwnedHandle,
        joint: String,
        volumes: Vec<rig_joints::RigCutout>,
    ) -> Result<(), types::Error> {
        self.rig_cutout_change(rig, joint, volumes, true)
    }

    fn set_rig_drawing(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        drawing: rig_joints::RigDrawing,
    ) -> Result<(), types::Error> {
        let drawing = match drawing {
            rig_joints::RigDrawing::Ahead => phase3e::RigDrawing::Ahead,
            rig_joints::RigDrawing::Between => phase3e::RigDrawing::Between,
            rig_joints::RigDrawing::Written => phase3e::RigDrawing::Written,
        };
        self.rig_drawing_change(handle, |token| Ok(phase3e::Phase3eCommand::SetRigDrawing { token, drawing }))
    }

    fn tie_rig_joint(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        joint: String,
        tie: rig_joints::JointTie,
    ) -> Result<(), types::Error> {
        self.rig_drawing_change(handle, |token| {
            let joint = phase3e::validate_name("joint", &joint)?;
            let tie = phase3e::JointTie {
                actor: tie.actor,
                bone: tie.bone,
                first_person: tie.first_person,
                pos: from_vec3(tie.pos),
                rot: tie.rot.map(from_quat),
                follow: tie.follow,
                weight: tie.weight,
            }
            .checked(&joint)?;
            Ok(phase3e::Phase3eCommand::TieRigJoint { token, joint, tie: Some(tie) })
        })
    }

    fn untie_rig_joint(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        joint: String,
    ) -> Result<(), types::Error> {
        self.rig_drawing_change(handle, |token| {
            let joint = phase3e::validate_name("joint", &joint)?;
            Ok(phase3e::Phase3eCommand::TieRigJoint { token, joint, tie: None })
        })
    }

    fn set_rig_hit_material(
        &mut self,
        handle: super::v03::anim_ik::OwnedHandle,
        material: Option<String>,
    ) -> Result<(), types::Error> {
        self.rig_drawing_change(handle, |token| {
            let material = crate::phase2d::hit_material(material.as_deref())?;
            Ok(phase3e::Phase3eCommand::SetRigHitMaterial { token, material })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rig_data(api: crate::ApiVersion) -> Data {
        use crate::modifiers::{InstanceGeneration, OwnerScope, TierKind};
        use std::sync::{Arc, Mutex};
        let host = super::super::Host::new(None, 7, std::time::Duration::ZERO).unwrap();
        let initial = super::super::initial_rngs(7, "joints", crate::Runtime::ScriptHost, false);
        let rng = Arc::new(Mutex::new(initial.guest));
        let wasi_rng = initial
            .wasi
            .map_or_else(|| Arc::clone(&rng), |r| Arc::new(Mutex::new(r)));
        let wasi = super::super::wasi::State::new(
            "joints",
            host.start_time,
            wasi_rng,
            initial.wasi_seed,
            None,
        );
        Data {
            id: "joints".into(),
            fire_source: None,
            api,
            scope: super::super::ownership::TierScope::new(
                Arc::clone(&host.scope),
                OwnerScope::new(host.session, "joints", InstanceGeneration(1), TierKind::Gameplay),
            ),
            time: host.time,
            wasi,
            visual_log: None,
            visual_state: None,
            visual_share: Default::default(),
            motion: false,
            kernels: Default::default(),
            keys: None,
            rng,
            loaded: Arc::clone(&host.loaded),
            loaded_api: Arc::clone(&host.loaded_api),
            bridge: Default::default(),
            permissions: ["anim.rig".to_owned()].into_iter().collect(),
            prefix: String::new(),
            mod_index: 0,
            instance_id: 0,
            init: true,
            storage: Default::default(),
            extensions: Default::default(),
            in_hook: false,
            in_shutdown: false,
            light_tick: Default::default(),
            in_audio_decide: false,
            audio_hook_registered: false,
            audio_hook_categories: Default::default(),
            audio_clamp_warned: false,
            limits: super::super::Limits {
                used: 0,
                total: Arc::new(super::super::MemoryBudget {
                    used: std::sync::atomic::AtomicUsize::new(0),
                    cap: 1024 * 1024,
                }),
                reclaim: None,
            },
            fuel_left: None,
            fuel_reserve: 0,
        }
    }

    #[test]
    fn rig_interfaces_are_denied_below_api_04() {
        for (api, interface) in [crate::ApiVersion::V03, crate::ApiVersion::V031]
            .into_iter()
            .flat_map(|api| [(api, "rig-joints"), (api, "rig-chains")])
        {
            let data = rig_data(api);
            // The permission is held (inherited anim.rig), so only the api gate can refuse.
            assert!(data.permissions.contains("anim.rig"));
            let err = data
                .v04_claim_stage(interface, "anim.rig")
                .expect_err("a pre-0.4 api must be refused");
            assert!(matches!(err.code, ErrorCode::Denied), "wrong code for {}", api.as_str());
            assert_eq!(
                err.message,
                format!(
                    "{interface} requires api = \"0.4\" (manifest declares api = \"{}\")",
                    api.as_str()
                )
            );
        }
        let data = rig_data(crate::ApiVersion::V04);
        assert!(data.v04_claim_stage("rig-joints", "anim.rig").is_ok());
        assert!(data.v04_claim_stage("rig-chains", "anim.rig").is_ok());
    }

    #[test]
    fn flags_convert_bit_for_bit() {
        let f = to_action_flags(ActionFlags(ActionFlags::JUMP | ActionFlags::ACTIVATE));
        assert!(f.contains(motion_types::ActionFlags::JUMP));
        assert!(f.contains(motion_types::ActionFlags::ACTIVATE));
        assert!(!f.contains(motion_types::ActionFlags::FIRE));
        let f = to_frame_flags(FrameFlags(FrameFlags::DEAD));
        assert_eq!(f, motion_types::FrameFlags::DEAD);
    }

    #[test]
    fn frames_round_trip_their_values() {
        let frame = ActorFrameIn {
            actor: 0x14,
            lod: 1,
            state: vec![1, 2, 3],
            skeleton_id: 9,
            skeleton: Some(SkeletonInfo {
                skeleton_id: 9,
                names: vec!["Bip01".into()],
                parents: vec![-1],
                rest: vec![BonePose::IDENTITY],
                ..Default::default()
            }),
            ..Default::default()
        };
        let wit = to_wit_frame(frame);
        assert_eq!(wit.actor, 0x14);
        assert_eq!(wit.state, [1, 2, 3]);
        let skel = wit.skeleton.unwrap();
        assert_eq!(skel.parents, [-1]);
        assert_eq!(skel.rest[0].rot.w, 1.0);
        let (actor, pose, mask) = from_wit_pose_out(motion_types::PoseOut {
            actor: 0x14,
            pose: vec![to_pose(BonePose::IDENTITY)],
            mask: vec![1],
        });
        assert_eq!(
            (actor, pose, mask),
            (0x14, vec![BonePose::IDENTITY], vec![1])
        );
    }
}
