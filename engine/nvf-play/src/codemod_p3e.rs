//! Code Mods 0.3 Pillar 5 (`anim-ik` / `anim.rig`) engine bridge (`nvf-play`).
//!
//! Thread-safe `Arc<Mutex<Inner>>` bridge between `fnv-codemod`'s `Phase3eHost`
//! and `engine/nvforever`'s `CodemodAnimIkPlugin`:
//! - Tracks active skinned `.glb`/`.gltf` rigs, procedural IK layers, and active
//!   physics-blended ragdoll layers per `OwnerScope`.
//! - Queues `Phase3eEngineOp`s for the Bevy main world.
//! - Supports `report_finished_handle` -> `drain_finished_handles()` reclamation
//!   when a `.glb` rig fails to load on the engine side.
//! - Retires every resource cleanly on `HandlesReleased`, `LayersCleared`, and
//!   `OwnerRetired` with zero vanilla impact when no `anim.rig` mod is active.

use bevy::prelude::Resource;
pub use fnv_codemod;
use fnv_codemod::modifiers::{LayerName, OwnerScope};
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase3e::{
    ActiveRagdollSpec, ChainChange, ChainRegistry, IkTargetSpec, JointTie, Phase3eAction, Phase3eCommand,
    Phase3eHost, RagdollBoneGroup, RigDrawing, SkinnedRigSpec, IK_LAYER_TARGET_PREFIX, RAGDOLL_LAYER_TARGET_PREFIX,
};
use fnv_codemod::ScopeEvent;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// Engine-side operation drained each frame by `engine/nvforever/src/codemod_anim_ik.rs`.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3eEngineOp {
    SpawnSkinnedRig {
        owner: OwnerScope,
        token: HandleToken,
        spec: SkinnedRigSpec,
        nif: Option<fnv_codemod::phase3e::NifSelection>,
    },
    SetRigTransform {
        owner: OwnerScope,
        token: HandleToken,
        pos: [f32; 3],
        rot: [f32; 4],
        scale: f32,
    },
    PlayRigClip {
        owner: OwnerScope,
        token: HandleToken,
        clip_name: String,
        weight: f32,
        speed: f32,
        looping: bool,
        blend_secs: f32,
    },
    StopRigClip {
        owner: OwnerScope,
        token: HandleToken,
        clip_name: String,
        blend_out_secs: f32,
    },
    SetRigJointOverride {
        owner: OwnerScope,
        token: HandleToken,
        joint_name: String,
        rot_euler_deg: [f32; 3],
        pos_offset: [f32; 3],
        weight: f32,
    },
    ClearRigJointOverride {
        owner: OwnerScope,
        token: HandleToken,
        joint_name: String,
    },
    RigChain { owner: OwnerScope, token: HandleToken, id: String, change: ChainChange },
    SetRigCutouts {
        owner: OwnerScope, token: HandleToken, joint: String, photo: bool,
        volumes: Vec<fnv_codemod::phase3e::RigCutout>,
    },
    SetRigDrawing { owner: OwnerScope, token: HandleToken, drawing: RigDrawing },
    SetRigHitMaterial { owner: OwnerScope, token: HandleToken, material: Option<&'static str> },
    TieRigJoint { owner: OwnerScope, token: HandleToken, joint: String, tie: Option<JointTie> },
    DestroySkinnedRig {
        owner: OwnerScope,
        token: HandleToken,
    },
    ImpulseActiveRagdoll {
        owner: OwnerScope,
        actor: u32,
        bone_group: RagdollBoneGroup,
        impulse: [f32; 3],
        duration_secs: f32,
    },
    RigIkWrite {
        owner: OwnerScope,
        token: HandleToken,
        layer: LayerName,
        restart: bool,
        target: [f32; 3],
        pole: Option<[f32; 3]>,
        weight: f32,
    },
    IkLayersChanged,
    RagdollLayersChanged,
    RetireOwner {
        owner: OwnerScope,
    },
}

/// Snapshot of an active IK target layer in deterministic `(mod_id, layer)` order.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveIkLayer {
    pub owner: OwnerScope,
    pub layer: LayerName,
    pub spec: IkTargetSpec,
}

/// Snapshot of an active physics-blended ragdoll layer in deterministic `(mod_id, layer)` order.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveRagdollLayer {
    pub owner: OwnerScope,
    pub layer: LayerName,
    pub spec: ActiveRagdollSpec,
}

type BoneKey = (OwnerScope, u32, String);
type BonePose = fnv_codemod::phase3e::BonePose;

type ChainValidator = dyn Fn(&str, &str, &[String]) -> Result<(), String> + Send + Sync;

#[derive(Default)]
struct Inner {
    bone_requests: std::collections::BTreeSet<BoneKey>,
    bone_samples: BTreeMap<BoneKey, BonePose>,
    rigs: BTreeMap<(OwnerScope, HandleToken), String>,
    chain_registries: BTreeMap<(OwnerScope, HandleToken), ChainRegistry>,
    validator: Option<Arc<ChainValidator>>,
    ik_layers: BTreeMap<(OwnerScope, LayerName), IkTargetSpec>,
    ragdoll_layers: BTreeMap<(OwnerScope, LayerName), ActiveRagdollSpec>,
    engine_ops: Vec<Phase3eEngineOp>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
}

impl Inner {
    fn remove_rig(&mut self, owner: &OwnerScope, token: HandleToken) -> bool {
        let key = (owner.clone(), token);
        self.chain_registries.remove(&key);
        self.rigs.remove(&key).is_some()
    }
}

/// Thread-safe engine bridge for API 0.3 Pillar 5 (`anim-ik`).
#[derive(Resource, Clone, Default)]
pub struct Phase3eBridge {
    inner: Arc<Mutex<Inner>>,
}

impl Phase3eBridge {
    /// Looks a chain's bones up in the rig's model when a mod declares it.
    pub fn set_chain_validator(&self, f: impl Fn(&str, &str, &[String]) -> Result<(), String> + Send + Sync + 'static) {
        self.lock().validator = Some(Arc::new(f));
    }

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Only sample renewed requests. Never keep the bridge locked during scene lookup.
    pub fn sample_actor_bones(&self, mut read: impl FnMut(u32, &str) -> Option<BonePose>) {
        let requests = {
            let mut inner = self.lock();
            inner.bone_samples.clear();
            if inner.bone_requests.is_empty() {
                return;
            }
            std::mem::take(&mut inner.bone_requests)
        };
        let samples = requests.into_iter().filter_map(|key| {
            read(key.1, &key.2).map(|pose| (key, pose))
        }).collect();
        self.lock().bone_samples = samples;
    }

    /// Drain pending engine operations for `CodemodAnimIkPlugin`.
    pub fn drain_engine_ops(&self) -> Vec<Phase3eEngineOp> {
        std::mem::take(&mut self.lock().engine_ops)
    }

    /// Report a skinned rig handle that failed to load on the engine side so
    /// `OwnedHandleRegistry` reclaims it cleanly.
    pub fn report_finished_handle(&self, owner: OwnerScope, token: HandleToken) {
        let mut inner = self.lock();
        inner.remove_rig(&owner, token);
        inner.finished_handles.push((owner, token));
    }

    /// Return all active IK target layers in deterministic `(mod_id, layer, generation)` order.
    pub fn active_ik_layers(&self) -> Vec<ActiveIkLayer> {
        let inner = self.lock();
        let mut out: Vec<ActiveIkLayer> = inner
            .ik_layers
            .iter()
            .map(|((owner, layer), spec)| ActiveIkLayer {
                owner: owner.clone(),
                layer: layer.clone(),
                spec: spec.clone(),
            })
            .collect();
        out.sort_by(|a, b| {
            a.owner
                .mod_id
                .cmp(&b.owner.mod_id)
                .then_with(|| a.layer.as_str().cmp(b.layer.as_str()))
                .then_with(|| a.owner.generation.cmp(&b.owner.generation))
        });
        out
    }

    /// Return all active ragdoll layers in deterministic `(mod_id, layer, generation)` order.
    pub fn active_ragdoll_layers(&self) -> Vec<ActiveRagdollLayer> {
        let inner = self.lock();
        let mut out: Vec<ActiveRagdollLayer> = inner
            .ragdoll_layers
            .iter()
            .map(|((owner, layer), spec)| ActiveRagdollLayer {
                owner: owner.clone(),
                layer: layer.clone(),
                spec: spec.clone(),
            })
            .collect();
        out.sort_by(|a, b| {
            a.owner
                .mod_id
                .cmp(&b.owner.mod_id)
                .then_with(|| a.layer.as_str().cmp(b.layer.as_str()))
                .then_with(|| a.owner.generation.cmp(&b.owner.generation))
        });
        out
    }

    /// Whether any IK or active ragdoll layer is currently active.
    pub fn has_active_layers(&self) -> bool {
        let inner = self.lock();
        !inner.ik_layers.is_empty() || !inner.ragdoll_layers.is_empty()
    }
}

#[test]
fn cutout_replacements_coalesce_only_within_one_owned_rig() {
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase3e::RigCutout;
    let bridge = Phase3eBridge::new();
    let edit = |name: &str, id: u64, clear: bool| Phase3eAction::Command {
        owner: OwnerScope::new(SessionEpoch(1), name, InstanceGeneration(1), TierKind::Gameplay),
        command: Phase3eCommand::SetRigCutouts {
            token: HandleToken::new(id).unwrap(),
            joint: "Panel".to_owned(),
            volumes: if clear { vec![] } else { vec![RigCutout { center: [0.; 3], half_extents: [1.; 3] }] },
        },
    };
    let photo = |joint: &str| Phase3eAction::Command {
        owner: OwnerScope::new(SessionEpoch(1), "a", InstanceGeneration(1), TierKind::Gameplay),
        command: Phase3eCommand::SetRigPhotoCutouts {
            token: HandleToken::new(1).unwrap(), joint: joint.to_owned(), volumes: vec![],
        },
    };
    bridge.apply_actions(&[
        edit("a", 1, false), photo("Panel"), edit("b", 1, false), edit("a", 2, false),
        photo("Door"), edit("a", 1, true),
    ]);
    let ops = bridge.drain_engine_ops();
    assert_eq!(ops.len(), 4);
    for (op, (expected, is_photo)) in ops.iter().zip([(1, false), (1, false), (0, true), (0, false)]) {
        let Phase3eEngineOp::SetRigCutouts { volumes, photo, joint, .. } = op else { panic!() };
        assert_eq!(*photo, is_photo);
        assert_eq!(joint, if is_photo { "Door" } else { "Panel" });
        assert_eq!(volumes.len(), expected);
    }
    assert!(bridge.drain_engine_ops().is_empty());
}

#[test]
fn actor_bone_samples_expire_and_stay_with_the_requesting_generation() {
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    let bridge = Phase3eBridge::new();
    let owner = OwnerScope::new(SessionEpoch(1), "sample", InstanceGeneration(1), TierKind::Gameplay);
    let mut next = owner.clone();
    next.generation = InstanceGeneration(2);
    let pose = BonePose { pos: [1.0; 3], rot: [0.0, 0.0, 0.0, 1.0] };
    assert_eq!(bridge.actor_bone(&owner, 20, "Head".into()), None);
    bridge.sample_actor_bones(|_, _| Some(pose));
    assert_eq!(bridge.actor_bone(&owner, 20, "Head".into()), Some(pose));
    assert_eq!(bridge.actor_bone(&next, 20, "Head".into()), None);
    bridge.sample_actor_bones(|_, _| None);
    assert_eq!(bridge.actor_bone(&owner, 20, "Head".into()), None);
}

impl Phase3eHost for Phase3eBridge {
    fn actor_bone(&self, owner: &OwnerScope, actor: u32, name: String) -> Option<BonePose> {
        let mut inner = self.lock();
        let key = (owner.clone(), actor, name);
        if inner.bone_requests.len() < 128
            && inner.bone_requests.iter().filter(|(scope, _, _)| scope == owner).count() < 16
        {
            inner.bone_requests.insert(key.clone());
        }
        inner.bone_samples.get(&key).copied()
    }

    fn chains(&self, owner: &OwnerScope, token: HandleToken) -> Option<ChainRegistry> {
        let inner = self.lock();
        let key = (owner.clone(), token);
        let path = inner.rigs.get(&key)?.clone();
        let ids = inner.chain_registries.get(&key).map(|r| r.ids.clone()).unwrap_or_default();
        Some(ChainRegistry { path, ids })
    }

    fn validate_chain_path(&self, owner: &OwnerScope, path: &str, bones: &[String]) -> Result<(), String> {
        let validate = self.lock().validator.clone();
        validate.map_or(Ok(()), |validate| validate(&owner.mod_id, path, bones))
    }

    fn apply_actions(&self, actions: &[Phase3eAction]) {
        let mut inner = self.lock();
        for action in actions {
            match action {
                Phase3eAction::Command { owner, command } => match command {
                    Phase3eCommand::SpawnSkinnedRig { token, spec, nif } => {
                        inner
                            .rigs
                            .insert((owner.clone(), *token), spec.asset_path.clone());
                        inner.engine_ops.push(Phase3eEngineOp::SpawnSkinnedRig {
                            owner: owner.clone(),
                            nif: nif.clone(),
                            token: *token,
                            spec: spec.clone(),
                        });
                    }
                    Phase3eCommand::SetRigTransform {
                        token,
                        pos,
                        rot,
                        scale,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::SetRigTransform {
                            owner: owner.clone(),
                            token: *token,
                            pos: *pos,
                            rot: *rot,
                            scale: *scale,
                        });
                    }
                    Phase3eCommand::PlayRigClip {
                        token,
                        clip_name,
                        weight,
                        speed,
                        looping,
                        blend_secs,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::PlayRigClip {
                            owner: owner.clone(),
                            token: *token,
                            clip_name: clip_name.clone(),
                            weight: *weight,
                            speed: *speed,
                            looping: *looping,
                            blend_secs: *blend_secs,
                        });
                    }
                    Phase3eCommand::StopRigClip {
                        token,
                        clip_name,
                        blend_out_secs,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::StopRigClip {
                            owner: owner.clone(),
                            token: *token,
                            clip_name: clip_name.clone(),
                            blend_out_secs: *blend_out_secs,
                        });
                    }
                    Phase3eCommand::SetRigJointOverride {
                        token,
                        joint_name,
                        rot_euler_deg,
                        pos_offset,
                        weight,
                    } => {
                        inner.engine_ops.push(Phase3eEngineOp::SetRigJointOverride {
                            owner: owner.clone(),
                            token: *token,
                            joint_name: joint_name.clone(),
                            rot_euler_deg: *rot_euler_deg,
                            pos_offset: *pos_offset,
                            weight: *weight,
                        });
                    }
                    Phase3eCommand::ClearRigJointOverride { token, joint_name } => {
                        inner
                            .engine_ops
                            .push(Phase3eEngineOp::ClearRigJointOverride {
                                owner: owner.clone(),
                                token: *token,
                                joint_name: joint_name.clone(),
                            });
                    }
                    Phase3eCommand::RigChain { token, id, change } => {
                        let key = (owner.clone(), *token);
                        if inner.rigs.contains_key(&key) {
                            match change {
                                ChainChange::Set(_) => inner.chain_registries.entry(key).or_default().apply(id, change),
                                ChainChange::Clear => {
                                    if let Some(registry) = inner.chain_registries.get_mut(&key) {
                                        registry.apply(id, change);
                                        if registry.ids.is_empty() {
                                            inner.chain_registries.remove(&key);
                                        }
                                    }
                                }
                                ChainChange::Drive(_) => {}
                            }
                            inner.engine_ops.push(Phase3eEngineOp::RigChain {
                                owner: owner.clone(), token: *token, id: id.clone(), change: change.clone(),
                            });
                        }
                    }
                    Phase3eCommand::SetRigDrawing { token, drawing } => {
                        inner.engine_ops.push(Phase3eEngineOp::SetRigDrawing {
                            owner: owner.clone(), token: *token, drawing: *drawing,
                        });
                    }
                    Phase3eCommand::SetRigCutouts { token, joint, volumes }
                    | Phase3eCommand::SetRigPhotoCutouts { token, joint, volumes } => {
                        // Each list has its own last write, even within one callback.
                        let photo = matches!(command, Phase3eCommand::SetRigPhotoCutouts { .. });
                        inner.engine_ops.retain(|op| !matches!(op,
                            Phase3eEngineOp::SetRigCutouts { owner: o, token: t, photo: p, .. }
                                if o == owner && t == token && *p == photo));
                        inner.engine_ops.push(Phase3eEngineOp::SetRigCutouts {
                            owner: owner.clone(), token: *token, photo, joint: joint.clone(), volumes: volumes.clone(),
                        });
                    }
                    Phase3eCommand::SetRigHitMaterial { token, material } => {
                        inner.engine_ops.push(Phase3eEngineOp::SetRigHitMaterial {
                            owner: owner.clone(), token: *token, material: *material,
                        });
                    }
                    Phase3eCommand::TieRigJoint { token, joint, tie } => {
                        inner.engine_ops.push(Phase3eEngineOp::TieRigJoint {
                            owner: owner.clone(), token: *token, joint: joint.clone(), tie: tie.clone(),
                        });
                    }
                    Phase3eCommand::DestroySkinnedRig { token } => {
                        inner.remove_rig(owner, *token);
                        inner.engine_ops.push(Phase3eEngineOp::DestroySkinnedRig {
                            owner: owner.clone(),
                            token: *token,
                        });
                    }
                    Phase3eCommand::SetIkTarget { layer, spec } => {
                        let previous = inner.ik_layers.insert((owner.clone(), layer.clone()), spec.clone());
                        // Keep intermediate writes when several movement steps drain together.
                        if let fnv_codemod::phase3e::IkSubject::Rig(token) = spec.subject {
                            let restart = previous.is_none_or(|old| {
                                old.subject != spec.subject || old.solver != spec.solver
                                    || old.limb != spec.limb || old.chain_bones != spec.chain_bones
                            });
                            inner.engine_ops.push(Phase3eEngineOp::RigIkWrite {
                                owner: owner.clone(),
                                token,
                                layer: layer.clone(),
                                restart,
                                target: spec.target_pos,
                                pole: spec.pole_vec,
                                weight: spec.weight,
                            });
                        }
                        inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                    }
                    Phase3eCommand::ClearIkTarget { layer } => {
                        if inner.ik_layers.remove(&(owner.clone(), layer.clone())).is_some() {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                    }
                    Phase3eCommand::ClearAllIkTargets => {
                        let before = inner.ik_layers.len();
                        inner.ik_layers.retain(|(o, _), _| o != owner);
                        if inner.ik_layers.len() != before {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                    }
                    Phase3eCommand::SetActiveRagdoll { layer, spec } => {
                        inner
                            .ragdoll_layers
                            .insert((owner.clone(), layer.clone()), spec.clone());
                        inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                    }
                    Phase3eCommand::ImpulseActiveRagdoll {
                        actor,
                        bone_group,
                        impulse,
                        duration_secs,
                    } => {
                        inner
                            .engine_ops
                            .push(Phase3eEngineOp::ImpulseActiveRagdoll {
                                owner: owner.clone(),
                                actor: *actor,
                                bone_group: *bone_group,
                                impulse: *impulse,
                                duration_secs: *duration_secs,
                            });
                    }
                    Phase3eCommand::ClearActiveRagdoll { layer } => {
                        if inner
                            .ragdoll_layers
                            .remove(&(owner.clone(), layer.clone()))
                            .is_some()
                        {
                            inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                        }
                    }
                },
                Phase3eAction::Scope(event) => match event {
                    ScopeEvent::HandlesReleased { owner, released } => {
                        for (token, res) in released {
                            if res.kind == HandleKind::SkinnedRig
                                && inner.remove_rig(owner, *token)
                            {
                                inner.engine_ops.push(Phase3eEngineOp::DestroySkinnedRig {
                                    owner: owner.clone(),
                                    token: *token,
                                });
                            }
                        }
                    }
                    ScopeEvent::LayersCleared {
                        owner,
                        name,
                        targets,
                    } => {
                        let mut ik_changed = false;
                        let mut ragdoll_changed = false;
                        for target in targets {
                            if target.starts_with(IK_LAYER_TARGET_PREFIX)
                                && inner.ik_layers.remove(&(owner.clone(), name.clone())).is_some()
                            {
                                ik_changed = true;
                            }
                            if target.starts_with(RAGDOLL_LAYER_TARGET_PREFIX)
                                && inner
                                    .ragdoll_layers
                                    .remove(&(owner.clone(), name.clone()))
                                    .is_some()
                            {
                                ragdoll_changed = true;
                            }
                        }
                        if ik_changed {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                        if ragdoll_changed {
                            inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                        }
                    }
                    ScopeEvent::OwnerRetired { owner, .. } => {
                        inner.bone_requests.retain(|(scope, _, _)| scope != owner);
                        inner.bone_samples.retain(|(scope, _, _), _| scope != owner);
                        let rig_tokens: Vec<HandleToken> = inner
                            .rigs
                            .keys()
                            .filter(|(o, _)| o == owner)
                            .map(|(_, t)| *t)
                            .collect();
                        for token in rig_tokens {
                            inner.remove_rig(owner, token);
                            inner.engine_ops.push(Phase3eEngineOp::DestroySkinnedRig {
                                owner: owner.clone(),
                                token,
                            });
                        }
                        let ik_before = inner.ik_layers.len();
                        inner.ik_layers.retain(|(o, _), _| o != owner);
                        if inner.ik_layers.len() != ik_before {
                            inner.engine_ops.push(Phase3eEngineOp::IkLayersChanged);
                        }
                        let rd_before = inner.ragdoll_layers.len();
                        inner.ragdoll_layers.retain(|(o, _), _| o != owner);
                        if inner.ragdoll_layers.len() != rd_before {
                            inner.engine_ops.push(Phase3eEngineOp::RagdollLayersChanged);
                        }
                        inner.engine_ops.push(Phase3eEngineOp::RetireOwner {
                            owner: owner.clone(),
                        });
                    }
                },
            }
        }
    }

    fn ik_layer_count(&self, mod_id: &str) -> usize {
        self.lock()
            .ik_layers
            .keys()
            .filter(|(o, _)| o.mod_id.as_ref() == mod_id)
            .count()
    }

    fn has_ik_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.lock()
            .ik_layers
            .keys()
            .any(|(o, l)| o.mod_id.as_ref() == mod_id && l.as_str() == layer)
    }

    fn ragdoll_layer_count(&self, mod_id: &str) -> usize {
        self.lock()
            .ragdoll_layers
            .keys()
            .filter(|(o, _)| o.mod_id.as_ref() == mod_id)
            .count()
    }

    fn has_ragdoll_layer(&self, mod_id: &str, layer: &str) -> bool {
        self.lock()
            .ragdoll_layers
            .keys()
            .any(|(o, l)| o.mod_id.as_ref() == mod_id && l.as_str() == layer)
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        std::mem::take(&mut self.lock().finished_handles)
    }
}
