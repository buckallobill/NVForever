//! Code-mod API 0.3 Pillar 5 (Phase 3E) domain types, validation, budgets,
//! and host-bridge traits: Skinned/Animated glTF Rigs, Procedural 2-Bone &
//! FABRIK IK Constraints, and Active Physics-Blended Ragdolls (`anim-ik` / `anim.rig`).

use crate::modifiers::{LayerName, OwnerScope};
use crate::owned_handles::HandleToken;
use crate::phase2a::{validate_asset_path, validate_vec3};
use crate::ScopeEvent;

/// Hard per-mod and global quotas.
pub const MAX_SKINNED_RIGS_PER_MOD: usize = 16;
pub const MAX_GLOBAL_SKINNED_RIGS: usize = 64;
pub const MAX_ACTIVE_CLIPS_PER_RIG: usize = 4;
pub const MAX_IK_LAYERS_PER_MOD: usize = 32;
pub const MAX_RAGDOLL_LAYERS_PER_MOD: usize = 32;

pub const MIN_RIG_SCALE: f32 = 0.01;
pub const MAX_RIG_SCALE: f32 = 100.0;
pub const MIN_CLIP_SPEED: f32 = 0.0;
pub const MAX_CLIP_SPEED: f32 = 10.0;
pub const MAX_BLEND_SECS: f32 = 30.0;
pub const MAX_NAME_BYTES: usize = 96;
pub const MIN_CUSTOM_CHAIN_BONES: usize = 2;
pub const MAX_CUSTOM_CHAIN_BONES: usize = 8;
pub const MIN_IK_ITERATIONS: u32 = 1;
pub const MAX_IK_ITERATIONS: u32 = 12;

pub const MIN_RAGDOLL_STIFFNESS: f32 = 1.0;
pub const MAX_RAGDOLL_STIFFNESS: f32 = 200.0;
pub const MIN_RAGDOLL_DAMPING: f32 = 0.1;
pub const MAX_RAGDOLL_DAMPING: f32 = 40.0;
pub const MIN_RAGDOLL_MAX_ANGLE_DEG: f32 = 5.0;
pub const MAX_RAGDOLL_MAX_ANGLE_DEG: f32 = 85.0;
pub const MAX_RAGDOLL_IMPULSE_MAG: f32 = 5000.0;
pub const MIN_RAGDOLL_IMPULSE_DURATION: f32 = 0.05;
pub const MAX_RAGDOLL_IMPULSE_DURATION: f32 = 5.0;

/// Layer target prefixes in `ScopeState` so clearing an IK or active-ragdoll
/// layer never touches same-named layers in other subsystems.
pub const IK_LAYER_TARGET_PREFIX: &str = "anim_ik.ik";
pub const RAGDOLL_LAYER_TARGET_PREFIX: &str = "anim_ik.ragdoll";

/// Present only on a transient 0.4 NIF spawn. No change to the saved glTF spec.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NifSelection {
    pub root_node: Option<String>,
    pub joints: Option<Vec<String>>,
}

impl NifSelection {
    pub fn validate(&self, path: &str) -> Result<(), String> {
        // Use the package segment rules for VFS names too. Never pass this
        // synthetic path to a reader. The prefix selects exactly one source.
        if path.contains("..") {
            return Err("NIF path cannot contain '..'".into());
        }
        if let Some(rest) = path.strip_prefix("meshes/") {
            validate_asset_path(&format!("assets/{rest}"), &[".nif"], false, "mesh")?;
        } else {
            validate_asset_path(path, &[".nif"], false, "NIF asset")?;
        }
        let name = |n: &str| {
            if validate_name("NIF node", n)? != n {
                return Err("NIF node cannot have surrounding whitespace".to_string());
            }
            Ok(())
        };
        if let Some(root) = &self.root_node {
            name(root)?;
        }
        if let Some(joints) = &self.joints {
            if joints.len() > 128 {
                return Err("at most 128 NIF joints".into());
            }
            let mut seen = std::collections::BTreeSet::new();
            for joint in joints {
                name(joint)?;
                if !seen.insert(joint.to_ascii_lowercase()) {
                    return Err(format!("duplicate NIF joint {joint:?}"));
                }
            }
        }
        Ok(())
    }
}

/// Specification for spawning a skinned & animated `.glb`/`.gltf` rig.
#[derive(Clone, Debug, PartialEq)]
pub struct SkinnedRigSpec {
    pub asset_path: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub scale: f32,
    pub initial_clip: Option<String>,
    pub looping: bool,
    pub speed: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChainSpec {
    pub bones: Vec<String>,
    pub stiffness: f32,
    pub damping: f32,
    pub drag: f32,
    pub gravity: f32,
    pub wind_scale: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChainDrive {
    pub accel: [f32; 3],
    pub wind_scale: Option<f32>,
    pub agitation: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChainChange {
    Set(ChainSpec),
    Drive(ChainDrive),
    Clear,
}

#[derive(Clone, Default)]
pub struct ChainRegistry {
    pub path: String,
    pub ids: std::collections::BTreeSet<String>,
}

impl ChainRegistry {
    pub fn apply(&mut self, id: &str, change: &ChainChange) {
        match change {
            ChainChange::Set(_) => { self.ids.insert(id.to_owned()); }
            ChainChange::Clear => { self.ids.remove(id); }
            ChainChange::Drive(_) => {}
        }
    }

    pub fn validate(&self, id: &str, change: &ChainChange) -> Result<(), String> {
        if validate_name("chain id", id)? != id {
            return Err("chain id cannot have surrounding whitespace".into());
        }
        let valid = |v: f32, max| (0.0..=max).contains(&v);
        match change {
            ChainChange::Set(s) => {
                if !self.ids.contains(id) && self.ids.len() >= 8 {
                    return Err("at most 8 chains per rig".into());
                }
                if !(MIN_CUSTOM_CHAIN_BONES..=MAX_CUSTOM_CHAIN_BONES).contains(&s.bones.len())
                    || s.bones.iter().any(String::is_empty)
                    || !valid(s.stiffness, 1.) || !valid(s.damping, 15.)
                    || !valid(s.drag, 20.) || !valid(s.gravity, 1.) || !valid(s.wind_scale, 2.) {
                    return Err("invalid rig chain bones or parameters".into());
                }
            }
            ChainChange::Drive(d) => {
                if !self.ids.contains(id) || !valid(d.agitation, 1.)
                    || !valid(d.wind_scale.unwrap_or(0.), 2.)
                    || d.accel.iter().any(|a| !valid(a.abs(), 100.)) {
                    return Err("unknown rig chain or invalid drive".into());
                }
            }
            ChainChange::Clear => {}
        }
        Ok(())
    }
}

/// Followers one tied joint may name [design].
pub const MAX_TIE_FOLLOWERS: usize = 64;

/// Where a rig is drawn between the mod's writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RigDrawing {
    /// Between the writes, and on along the last movement until the next one is there.
    #[default]
    Ahead,
    /// Between the last two writes, never past the newest.
    Between,
    /// At the newest write.
    Written,
}

/// A rig joint held at an actor's bone as the bone is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct JointTie {
    pub actor: u32,
    pub bone: String,
    /// The player's own arms (true) or whole body (false); none: whichever is in view.
    pub first_person: Option<bool>,
    /// Where the joint is, on the bone's own axes.
    pub pos: [f32; 3],
    /// From the joint's axes to the bone's; none leaves the joint's turn alone.
    pub rot: Option<[f32; 4]>,
    /// The joints that give way, nearest first.
    pub follow: Vec<String>,
    pub weight: f32,
}

impl JointTie {
    /// The tie of `joint`, with its names and numbers checked.
    pub fn checked(mut self, joint: &str) -> Result<Self, String> {
        self.bone = validate_name("bone", &self.bone)?;
        crate::phase2a::validate_vec3(self.pos, "pos")?;
        self.rot = self.rot.map(|q| validate_quat("rot", q)).transpose()?;
        self.weight = validate_unit_weight("tie weight", self.weight)?;
        if self.follow.len() > MAX_TIE_FOLLOWERS {
            return Err(format!("at most {MAX_TIE_FOLLOWERS} joints can follow a tied one"));
        }
        let mut seen = std::collections::BTreeSet::from([joint.to_ascii_lowercase()]);
        for name in &mut self.follow {
            *name = validate_name("follow", name)?;
            if !seen.insert(name.to_ascii_lowercase()) {
                return Err(format!("{name:?} is named twice in a tie"));
            }
        }
        Ok(self)
    }
}

/// Procedural IK solver algorithm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IkSolver {
    TwoBone,
    Fabrik,
}

/// Target limb preset or custom bone chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IkLimb {
    LeftArm,
    RightArm,
    LeftLeg,
    RightLeg,
    HeadLook,
    CustomChain,
}

/// Subject controlled by an IK target: either a world actor ref or an owned `.glb` rig.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IkSubject {
    Actor(u32),
    Rig(HandleToken),
}

/// Specification for a procedural IK target layer.
#[derive(Clone, Debug, PartialEq)]
pub struct IkTargetSpec {
    pub subject: IkSubject,
    pub solver: IkSolver,
    pub limb: IkLimb,
    pub chain_bones: Vec<String>,
    pub target_pos: [f32; 3],
    pub pole_vec: Option<[f32; 3]>,
    pub weight: f32,
    pub iterations: u32,
}

/// Skeleton region driven by an active physics-blended ragdoll layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RagdollBoneGroup {
    UpperBody,
    Head,
    LeftArm,
    RightArm,
    Torso,
    FullBody,
}

/// Specification for an active physics-blended ragdoll layer.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveRagdollSpec {
    pub actor: u32,
    pub bone_group: RagdollBoneGroup,
    pub blend_weight: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub max_angle_deg: f32,
}

/// A box in the named joint's bind axes, before the world transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigCutout {
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
}

pub fn validate_cutouts(volumes: &[RigCutout]) -> Result<(), String> {
    if volumes.len() > 4 || volumes.iter().any(|v| {
        v.center.iter().any(|x| !x.is_finite() || x.abs() > 100_000.)
            || v.half_extents.iter().any(|x| !(0.001..=8192.).contains(x))
    }) {
        return Err("expected up to four boxes, centers within +/-100000 and half extents 0.001..8192".into());
    }
    Ok(())
}

/// Committed Phase 3E command emitted by a guest call transaction.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3eCommand {
    SpawnSkinnedRig {
        token: HandleToken,
        spec: SkinnedRigSpec,
        nif: Option<NifSelection>,
    },
    SetRigTransform {
        token: HandleToken,
        pos: [f32; 3],
        rot: [f32; 4],
        scale: f32,
    },
    PlayRigClip {
        token: HandleToken,
        clip_name: String,
        weight: f32,
        speed: f32,
        looping: bool,
        blend_secs: f32,
    },
    StopRigClip {
        token: HandleToken,
        clip_name: String,
        blend_out_secs: f32,
    },
    SetRigJointOverride {
        token: HandleToken,
        joint_name: String,
        rot_euler_deg: [f32; 3],
        pos_offset: [f32; 3],
        weight: f32,
    },
    ClearRigJointOverride {
        token: HandleToken,
        joint_name: String,
    },
    RigChain { token: HandleToken, id: String, change: ChainChange },
    SetRigCutouts { token: HandleToken, joint: String, volumes: Vec<RigCutout> },
    SetRigPhotoCutouts { token: HandleToken, joint: String, volumes: Vec<RigCutout> },
    SetRigDrawing { token: HandleToken, drawing: RigDrawing },
    /// What the rig is struck as ([`crate::phase2d::hit_material`]).
    SetRigHitMaterial { token: HandleToken, material: Option<&'static str> },
    /// None lets the joint go.
    TieRigJoint { token: HandleToken, joint: String, tie: Option<JointTie> },
    DestroySkinnedRig {
        token: HandleToken,
    },
    SetIkTarget {
        layer: LayerName,
        spec: IkTargetSpec,
    },
    ClearIkTarget {
        layer: LayerName,
    },
    ClearAllIkTargets,
    SetActiveRagdoll {
        layer: LayerName,
        spec: ActiveRagdollSpec,
    },
    ImpulseActiveRagdoll {
        actor: u32,
        bone_group: RagdollBoneGroup,
        impulse: [f32; 3],
        duration_secs: f32,
    },
    ClearActiveRagdoll {
        layer: LayerName,
    },
}

/// Action delivered to [`Phase3eHost`] in exact chronological order.
#[derive(Clone, Debug, PartialEq)]
pub enum Phase3eAction {
    Command {
        owner: OwnerScope,
        command: Phase3eCommand,
    },
    Scope(ScopeEvent),
}

/// Position in game units and orientation of the bone's local axes in game space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BonePose {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
}

/// Host bridge for Phase 3E (`anim-ik`).
pub trait Phase3eHost: Send + Sync {
    fn chains(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<ChainRegistry> {
        None
    }

    fn validate_chain_path(&self, _owner: &OwnerScope, _path: &str, _bones: &[String]) -> Result<(), String> {
        Err("rig hierarchy unavailable".into())
    }

    fn apply_actions(&self, actions: &[Phase3eAction]);

    fn actor_bone(&self, _owner: &OwnerScope, _actor: u32, _name: String) -> Option<BonePose> {
        None
    }

    /// Number of currently active IK layers owned by `mod_id`.
    fn ik_layer_count(&self, _mod_id: &str) -> usize {
        0
    }

    /// Whether `mod_id` currently owns an IK layer named `layer`.
    fn has_ik_layer(&self, _mod_id: &str, _layer: &str) -> bool {
        false
    }

    /// Number of currently active ragdoll layers owned by `mod_id`.
    fn ragdoll_layer_count(&self, _mod_id: &str) -> usize {
        0
    }

    /// Whether `mod_id` currently owns an active ragdoll layer named `layer`.
    fn has_ragdoll_layer(&self, _mod_id: &str, _layer: &str) -> bool {
        false
    }

    /// Drain handles reported as failed/finished by the engine (e.g., `.glb` load failure).
    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

pub fn validate_quat(label: &str, q: [f32; 4]) -> Result<[f32; 4], String> {
    if !q.iter().all(|v| v.is_finite()) {
        return Err(format!("{label} must have finite components"));
    }
    let len_sq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return Err(format!("{label} cannot be a zero quaternion"));
    }
    let inv = len_sq.sqrt().recip();
    Ok([q[0] * inv, q[1] * inv, q[2] * inv, q[3] * inv])
}

pub fn validate_name(label: &str, value: &str) -> Result<String, String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_NAME_BYTES {
        return Err(format!(
            "{label} must be 1..={MAX_NAME_BYTES} bytes (got {})",
            trimmed.len()
        ));
    }
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7F) {
        return Err(format!("{label} cannot contain control characters"));
    }
    Ok(trimmed.to_owned())
}

pub fn validate_rig_scale(scale: f32) -> Result<f32, String> {
    if !scale.is_finite() || !(MIN_RIG_SCALE..=MAX_RIG_SCALE).contains(&scale) {
        return Err(format!(
            "rig scale must be finite in {MIN_RIG_SCALE}..={MAX_RIG_SCALE}"
        ));
    }
    Ok(scale)
}

pub fn validate_clip_speed(speed: f32) -> Result<f32, String> {
    if !speed.is_finite() || !(MIN_CLIP_SPEED..=MAX_CLIP_SPEED).contains(&speed) {
        return Err(format!(
            "clip speed must be finite in {MIN_CLIP_SPEED}..={MAX_CLIP_SPEED}"
        ));
    }
    Ok(speed)
}

pub fn validate_unit_weight(label: &str, weight: f32) -> Result<f32, String> {
    if !weight.is_finite() || !(0.0..=1.0).contains(&weight) {
        return Err(format!("{label} must be finite in 0.0..=1.0"));
    }
    Ok(weight)
}

pub fn validate_blend_secs(label: &str, secs: f32) -> Result<f32, String> {
    if !secs.is_finite() || !(0.0..=MAX_BLEND_SECS).contains(&secs) {
        return Err(format!("{label} must be finite in 0.0..={MAX_BLEND_SECS}"));
    }
    Ok(secs)
}

pub fn validate_skinned_rig_spec(spec: &SkinnedRigSpec) -> Result<SkinnedRigSpec, String> {
    validate_asset_path(&spec.asset_path, &[".glb", ".gltf"], false, "asset-path")?;
    validate_rig_pose(spec)
}

pub(crate) fn validate_rig_pose(spec: &SkinnedRigSpec) -> Result<SkinnedRigSpec, String> {
    validate_vec3(spec.pos, "rig pos")?;
    let rot = validate_quat("rig rot", spec.rot)?;
    let scale = validate_rig_scale(spec.scale)?;
    let speed = validate_clip_speed(spec.speed)?;
    let initial_clip = match &spec.initial_clip {
        Some(name) => Some(validate_name("initial-clip", name)?),
        None => None,
    };
    Ok(SkinnedRigSpec {
        asset_path: spec.asset_path.clone(),
        pos: spec.pos,
        rot,
        scale,
        initial_clip,
        looping: spec.looping,
        speed,
    })
}

pub fn validate_ik_target_spec(spec: &IkTargetSpec) -> Result<IkTargetSpec, String> {
    if let IkSubject::Actor(actor) = spec.subject {
        if actor == 0 {
            return Err("IK subject actor ref cannot be 0".into());
        }
    }
    validate_vec3(spec.target_pos, "IK target-pos")?;
    let pole_vec = match spec.pole_vec {
        Some(v) => {
            validate_vec3(v, "IK pole-vec")?;
            Some(v)
        }
        None => None,
    };
    let weight = validate_unit_weight("IK weight", spec.weight)?;
    let iterations = spec.iterations.clamp(MIN_IK_ITERATIONS, MAX_IK_ITERATIONS);

    let mut chain_bones = Vec::with_capacity(spec.chain_bones.len());
    if spec.limb == IkLimb::CustomChain {
        if !(MIN_CUSTOM_CHAIN_BONES..=MAX_CUSTOM_CHAIN_BONES).contains(&spec.chain_bones.len()) {
            return Err(format!(
                "custom-chain requires {MIN_CUSTOM_CHAIN_BONES}..={MAX_CUSTOM_CHAIN_BONES} chain-bones (got {})",
                spec.chain_bones.len()
            ));
        }
        for bone in &spec.chain_bones {
            chain_bones.push(validate_name("chain-bone", bone)?);
        }
    } else if !spec.chain_bones.is_empty() {
        if spec.chain_bones.len() > MAX_CUSTOM_CHAIN_BONES {
            return Err(format!(
                "chain-bones exceeds max {MAX_CUSTOM_CHAIN_BONES}"
            ));
        }
        for bone in &spec.chain_bones {
            chain_bones.push(validate_name("chain-bone", bone)?);
        }
    }

    Ok(IkTargetSpec {
        subject: spec.subject,
        solver: spec.solver,
        limb: spec.limb,
        chain_bones,
        target_pos: spec.target_pos,
        pole_vec,
        weight,
        iterations,
    })
}

pub fn validate_active_ragdoll_spec(spec: &ActiveRagdollSpec) -> Result<ActiveRagdollSpec, String> {
    if spec.actor == 0 {
        return Err("active ragdoll actor ref cannot be 0".into());
    }
    let blend_weight = validate_unit_weight("blend-weight", spec.blend_weight)?;
    if !spec.stiffness.is_finite()
        || !(MIN_RAGDOLL_STIFFNESS..=MAX_RAGDOLL_STIFFNESS).contains(&spec.stiffness)
    {
        return Err(format!(
            "stiffness must be finite in {MIN_RAGDOLL_STIFFNESS}..={MAX_RAGDOLL_STIFFNESS}"
        ));
    }
    if !spec.damping.is_finite()
        || !(MIN_RAGDOLL_DAMPING..=MAX_RAGDOLL_DAMPING).contains(&spec.damping)
    {
        return Err(format!(
            "damping must be finite in {MIN_RAGDOLL_DAMPING}..={MAX_RAGDOLL_DAMPING}"
        ));
    }
    if !spec.max_angle_deg.is_finite()
        || !(MIN_RAGDOLL_MAX_ANGLE_DEG..=MAX_RAGDOLL_MAX_ANGLE_DEG).contains(&spec.max_angle_deg)
    {
        return Err(format!(
            "max-angle-deg must be finite in {MIN_RAGDOLL_MAX_ANGLE_DEG}..={MAX_RAGDOLL_MAX_ANGLE_DEG}"
        ));
    }
    Ok(ActiveRagdollSpec {
        actor: spec.actor,
        bone_group: spec.bone_group,
        blend_weight,
        stiffness: spec.stiffness,
        damping: spec.damping,
        max_angle_deg: spec.max_angle_deg,
    })
}

pub fn validate_ragdoll_impulse(
    actor: u32,
    impulse: [f32; 3],
    duration_secs: f32,
) -> Result<([f32; 3], f32), String> {
    if actor == 0 {
        return Err("ragdoll impulse actor ref cannot be 0".into());
    }
    validate_vec3(impulse, "ragdoll impulse")?;
    let mag_sq = impulse[0] * impulse[0] + impulse[1] * impulse[1] + impulse[2] * impulse[2];
    let clamped = if mag_sq > MAX_RAGDOLL_IMPULSE_MAG * MAX_RAGDOLL_IMPULSE_MAG {
        let scale = MAX_RAGDOLL_IMPULSE_MAG / mag_sq.sqrt();
        [impulse[0] * scale, impulse[1] * scale, impulse[2] * scale]
    } else {
        impulse
    };
    if !duration_secs.is_finite()
        || !(MIN_RAGDOLL_IMPULSE_DURATION..=MAX_RAGDOLL_IMPULSE_DURATION).contains(&duration_secs)
    {
        return Err(format!(
            "duration-secs must be finite in {MIN_RAGDOLL_IMPULSE_DURATION}..={MAX_RAGDOLL_IMPULSE_DURATION}"
        ));
    }
    Ok((clamped, duration_secs))
}
