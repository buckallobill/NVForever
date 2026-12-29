//! Code Mods 0.3 Pillar 5 (`anim-ik` / `anim.rig`) engine subsystem:
//! - Skinned & animated `.glb`/`.gltf` rigs with multi-clip blend trees (up to 4
//!   simultaneous clips per rig, `STEP`/`LINEAR`/`CUBICSPLINE`, shortest-arc slerp)
//!   and per-joint procedural overrides.
//! - Analytical 2-bone IK (`solve_two_bone_ik`) and iterative FABRIK IK
//!   (`solve_fabrik_ik`) layered cleanly with `BoneOverrides` on vanilla/Phase-2C
//!   actor skeletons and applied in-frame on spawned `.glb` rigs.
//! - Active physics-blended ragdolls (damped angular spring-damper dynamics excited
//!   by `impulse-active-ragdoll` and combat `ActorPush` hits, blended via
//!   `BoneOverrides` without disturbing vanilla death `ragdoll.rs`).

use crate::codemod_gltf::{
    load_and_spawn_gltf_skinned, ParsedGltfAnimChannel, ParsedGltfAnimTrack,
    ParsedGltfAnimation, ParsedGltfInterpolation,
};
use crate::limbs::ActorRig;
use crate::player_body::PlayerBody;
use crate::ragdoll::Corpse;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_assets::actor::LiveSkeleton;
use nvf_assets::bone_overrides::{BoneOverridePlugin, BoneOverrideSystems, BoneOverrides};
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2c::Phase2cBridge;
use nvf_play::codemod_p2d::rig_box::{rig_box, RigBounds};
use nvf_play::codemod_p3e::{
    fnv_codemod, ActiveIkLayer, Phase3eBridge, Phase3eEngineOp,
};
use nvf_play::combat::ActorPush;
use nvf_play::tick_interp::{Blend, PoseSample, TickClock, TickTrack, MAX_EXTRAPOLATE_TICKS, TELEPORT_UNITS};
use nvf_play::DrawOnly;
use std::collections::{BTreeMap, HashMap, HashSet};

use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase3e::{
    IkLimb, IkSolver, IkSubject, IkTargetSpec, RagdollBoneGroup, RigDrawing, MAX_ACTIVE_CLIPS_PER_RIG,
};

mod chains;
pub(crate) mod drawn;
mod cutouts;
mod nif;
mod ties;

const PLAYER_REF: u32 = FormId::PLAYER_REF.0;
const RAGDOLL_MAX_SUBSTEP: f32 = 1.0 / 120.0;
const ANIM_IK_OVERRIDE_PREFIX: &str = "anim_ik:";

pub struct CodemodAnimIkPlugin;

impl Plugin for CodemodAnimIkPlugin {
    fn build(&self, app: &mut App) {
        if !app.is_plugin_added::<BoneOverridePlugin>() {
            app.add_plugins(BoneOverridePlugin);
        }
        app.add_plugins(drawn::DrawnIkPlugin)
            .init_resource::<AnimIkV04Runtime>()
            .add_systems(
                Update,
                (
                    drain_anim_ik_ops,
                    advance_skinned_rigs_and_springs,
                    drive_anim_ik_v04,
                )
                    .chain()
                    // After the scripts ran, so the rig poses they wrote answer the steps
                    // taken so far this frame (`nvf_play::tick_interp`).
                    .after(nvf_play::PlaySet::Scripts),
            )
            .add_systems(
                PostUpdate,
                // Photo mode toggles in Update, even when no mod ticks.
                cutouts::sync
                    .before(bevy::camera::visibility::VisibilitySystems::CalculateBounds)
                    .before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
            )
            .add_systems(
                PostUpdate,
                prepare_anim_ik_actors
                    .after(crate::nif_mirror::MirrorSystems)
                    .in_set(BoneOverrideSystems::BeforeRecord),
            )
            .add_systems(
                PostUpdate,
                sample_actor_bones
                    .after(bevy::transform::TransformSystems::Propagate)
                    .run_if(nvf_play::codemods::host_active),
            )
            .add_systems(
                PostUpdate,
                apply_anim_ik_actor_overrides.in_set(BoneOverrideSystems::Visual),
            )
            // Where every bone is drawn is settled only once the transforms are propagated.
            .add_systems(
                PostUpdate,
                ties::hold_tied_joints
                    .after(bevy::transform::TransformSystems::Propagate)
                    .before(bevy::camera::visibility::VisibilitySystems::CalculateBounds)
                    .run_if(|runtime: Res<AnimIkRuntime>| !runtime.ties.is_empty()),
            )
            .add_systems(
                PostUpdate,
                chains::simulate
                    .after(BoneOverrideSystems::Apply)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .run_if(|runtime: Res<AnimIkRuntime>| !runtime.chains.is_empty()),
            )
            .add_systems(
                Update,
                crate::vehicle_passengers::prepare_walkers
                    .after(advance_skinned_rigs_and_springs)
                    .after(crate::vehicle_passengers::drive_passengers)
                    .before(crate::locomotion::walk_test)
                    .run_if(resource_exists::<crate::vehicle_passengers::VehiclePassengersState>)
                    .run_if(|b: Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>| b.is_some_and(|b| b.walkers_active())),
            )
            .add_systems(
                PostUpdate,
                crate::vehicle_passengers::lock_rig_riders
                    .after(chains::simulate)
                    .after(crate::nif_mirror::MirrorSystems)
                    .before(crate::vehicle_passengers::lock_seated_rigs)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .run_if(crate::vehicle_passengers::has_draw_riders),
            );
        chains::check_new_chains(app.world());
    }
}

/// One active clip layer in a skinned rig's multi-clip blend tree.
#[derive(Clone, Debug)]
pub struct RigClipLayer {
    pub clip_index: usize,
    pub clip_name: String,
    pub time: f32,
    clock: ClipClock,
    pub speed: f32,
    pub looping: bool,
    pub current_weight: f32,
    pub target_weight: f32,
    pub blend_rate: f32,
    pub stopping: bool,
}

/// Per-joint procedural override on a spawned `.glb` rig.
#[derive(Clone, Copy, Debug)]
pub struct RigJointOverride {
    pub rot_euler_deg: [f32; 3],
    pub pos_offset: [f32; 3],
    pub weight: f32,
}

#[derive(Clone, Copy)]
struct JointSample {
    rotation: Quat,
    offset: Vec3,
    weight: f32,
}

impl From<RigJointOverride> for JointSample {
    fn from(value: RigJointOverride) -> Self {
        let [x, y, z] = value.rot_euler_deg.map(f32::to_radians);
        Self {
            rotation: Quat::from_euler(EulerRot::XYZ, x, y, z).normalize(),
            offset: value.pos_offset.into(),
            weight: value.weight,
        }
    }
}

impl Blend for JointSample {
    fn blend(&self, newer: &Self, f: f32) -> Self {
        Self {
            rotation: self.rotation.slerp(newer.rotation, f).normalize(),
            offset: self.offset.lerp(newer.offset, f),
            weight: (self.weight + (newer.weight - self.weight) * f).clamp(0.0, 1.0),
        }
    }

    fn jumped(&self, newer: &Self) -> bool {
        self.offset.distance(newer.offset) > TELEPORT_UNITS
    }
}

#[derive(Clone, Copy)]
struct IkSample {
    target: Vec3,
    pole: Option<Vec3>,
    weight: f32,
}

impl Blend for IkSample {
    fn blend(&self, newer: &Self, f: f32) -> Self {
        Self {
            target: self.target.lerp(newer.target, f),
            pole: match (self.pole, newer.pole) {
                (Some(a), Some(b)) => Some(a.lerp(b, f)),
                (_, b) => b,
            },
            weight: (self.weight + (newer.weight - self.weight) * f).clamp(0.0, 1.0),
        }
    }

    fn jumped(&self, newer: &Self) -> bool {
        self.target.distance(newer.target) > TELEPORT_UNITS
            || matches!((self.pole, newer.pole), (Some(a), Some(b)) if a.distance(b) > TELEPORT_UNITS)
    }
}

/// Evaluate a smooth turn at draw time in the plane of the last three targets.
/// Work in chord-relative coordinates to preserve precision far from world zero.
/// A plant, reversal, sudden speed change or nearly straight path uses the regular blend.
fn draw_ik(track: &TickTrack<IkSample>, time: f64) -> Option<IkSample> {
    let mut value = track.sample(time, MAX_EXTRAPOLATE_TICKS)?;
    let Some((a, b, c, f)) = track.arc_window(time) else { return Some(value) };
    let u = b.target - a.target;
    let v = c.target - b.target;
    let normal = u.cross(v);
    let dot = u.dot(v);
    let ratio = u.length_squared() / v.length_squared();
    if dot > 1e-6 && (0.64..=1.5625).contains(&ratio) && normal.length_squared() > 1e-6 * dot * dot {
        // Constant angular velocity on the osculating circle through a,b,c.
        let center = (v.length_squared() * normal.cross(u) - u.length_squared() * v.cross(normal))
            / (2.0 * normal.length_squared());
        let radius = -center;
        let end = v - center;
        let angle = radius.cross(end).length().atan2(radius.dot(end));
        if angle < 1.5 && f != 0.0 && f != 1.0 {
            let rotation = Quat::from_axis_angle(normal.normalize(), angle * f);
            value.target = b.target + (rotation * radius - radius);
        }
    }
    Some(value)
}

/// A joint at `time`. Past its newest write it goes on at no more than the pace of its last two steps
/// together: one quick step, carried on for two more, throws a head well past where it is going.
fn draw_joint(track: &TickTrack<JointSample>, time: f64) -> Option<JointSample> {
    let value = track.sample(time, MAX_EXTRAPOLATE_TICKS)?;
    let Some((a, b, c, f)) = track.arc_window(time) else { return Some(value) };
    let quick = b.rotation.angle_between(c.rotation) > 0.5 * a.rotation.angle_between(c.rotation);
    Some(if f > 1.0 && quick { a.blend(c, 1.0 + 0.5 * (f - 1.0)) } else { value })
}

/// How many steps behind the frame's own time a rig drawn between its writes has to be for the
/// newest write to be there. A mod that hears of a frame's steps in the next frame is behind by
/// the steps of one frame, a mod told at once by none.
#[derive(Default)]
struct WriteLag {
    steps: u64,
    seen: Option<u64>,
    early: u32,
}

/// Frames in a row with the write there sooner before the rig is drawn nearer again: at uneven
/// frame times the steps of a frame change all the time, and following each change would shake [design].
const EARLY_FRAMES: u32 = 30;

impl WriteLag {
    fn note(&mut self, now: u64, answered: u64) {
        // A frame without a step says nothing: its writes answer the newest step in any case.
        if self.seen.replace(now) == Some(now) {
            return;
        }
        let steps = now.saturating_sub(answered).min(MAX_EXTRAPOLATE_TICKS as u64);
        self.early = if steps < self.steps { self.early + 1 } else { 0 };
        if steps > self.steps || self.early >= EARLY_FRAMES {
            (self.steps, self.early) = (steps, 0);
        }
    }
}

#[derive(Default)]
pub(crate) struct RigTracks {
    /// Keep the original request for a first cut after render-only upload.
    nif: Option<(String, fnv_codemod::phase3e::NifSelection)>,
    drawing: RigDrawing,
    lag: WriteLag,
    root: TickTrack<PoseSample>,
    last_root: Option<PoseSample>,
    joints: BTreeMap<usize, TickTrack<JointSample>>,
    ik: BTreeMap<fnv_codemod::modifiers::LayerName, TickTrack<IkSample>>,
}

impl RigTracks {
    fn write_root(&mut self, tf: Transform) {
        let pose = PoseSample(tf);
        if self.last_root.is_some_and(|last| last.jumped(&pose)) {
            self.joints.clear();
            self.ik.clear();
        }
        self.last_root = Some(pose);
        self.root.write(pose);
    }

    fn commit(&mut self, tick: u64) {
        self.root.commit_persistent(tick);
        for track in self.joints.values_mut() {
            track.commit_persistent(tick);
        }
        for track in self.ik.values_mut() {
            track.commit_persistent(tick);
        }
    }

    /// A track as this rig is drawn ([`RigDrawing`]): `ahead` past the newest write, or between the
    /// last two; none draws the newest write.
    fn draw<T: Blend>(&self, track: Option<&TickTrack<T>>, clock: Option<TickClock>, ahead: impl FnOnce(&TickTrack<T>, f64) -> Option<T>) -> Option<T> {
        let (track, time) = (track?, clock?.render_time());
        match self.drawing {
            RigDrawing::Ahead => ahead(track, time),
            RigDrawing::Between => track.sample(time - self.lag.steps as f64, 0.0),
            RigDrawing::Written => None,
        }
    }

    pub(crate) fn walker(
        &self, samples: &TickTrack<nvf_play::codemod_p2d::WalkerSample>, clock: TickClock,
    ) -> Option<fnv_codemod::phase2d::WalkerPose> {
        self.draw(Some(samples), Some(clock), |t, time| t.sample(time, MAX_EXTRAPOLATE_TICKS))
            .or_else(|| samples.newest().copied()).map(|s| s.0)
    }

    fn joint(&self, node: usize, latest: RigJointOverride, clock: Option<TickClock>) -> JointSample {
        self.draw(self.joints.get(&node), clock, draw_joint).unwrap_or_else(|| latest.into())
    }
}

fn drawn_root(rig: &LiveSkinnedRig, clock: Option<TickClock>) -> Transform {
    rig.tracks.draw(Some(&rig.tracks.root), clock, |t, time| t.sample(time, MAX_EXTRAPOLATE_TICKS))
        .map_or(rig.root_transform, |p| p.0)
}

/// Keep the final step unwrapped until sampling, including reverse playback
/// and frames that cross the loop boundary more than once.
#[derive(Clone, Debug, Default)]
struct ClipClock {
    tick: Option<u64>,
    previous: f32,
    delta: f32,
}

impl ClipClock {
    fn advance(&mut self, clock: Option<TickClock>, step: f32, frame: f32, duration: f32, looping: bool) -> f32 {
        let wrap = |t: f32| if looping { t.rem_euclid(duration) } else { t.clamp(0.0, duration) };
        let Some(clock) = clock else {
            self.tick = None;
            self.previous = wrap(self.previous + self.delta + frame);
            self.delta = 0.0;
            return self.previous;
        };
        match self.tick.replace(clock.tick) {
            Some(last) if last == clock.tick => {}
            Some(last) if last < clock.tick => {
                self.previous = wrap(self.previous + self.delta + (clock.tick - last - 1) as f32 * step);
                self.delta = step;
            }
            _ => {
                self.previous = wrap(self.previous + self.delta);
                self.delta = 0.0;
            }
        }
        wrap(self.previous + self.delta * clock.alpha.clamp(0.0, 1.0))
    }
}


/// Live owned rig state, shared by glTF skins and rigid NIF scenes.
pub struct LiveSkinnedRig {
    #[allow(dead_code)]
    pub owner: OwnerScope,
    pub root: Entity,
    pub root_transform: Transform,
    pub node_entities: BTreeMap<usize, Entity>,
    pub node_base_transforms: BTreeMap<usize, Transform>,
    pub node_parents: BTreeMap<usize, Option<usize>>,
    pub named_nodes: BTreeMap<String, usize>,
    pub animations: Vec<ParsedGltfAnimation>,
    pub active_clips: Vec<RigClipLayer>,
    pub joint_overrides: BTreeMap<usize, RigJointOverride>,
    pub morphs: Vec<crate::codemod_gltf::RigMorph>,
    /// The root poses the mod wrote, by the step each answers: the rig is drawn between
    /// steps from these (`nvf_play::tick_interp`), `root_transform` stays the newest.
    pub(crate) tracks: RigTracks,
    /// Synthetic world-reference FormID registered in `PhysWorld` and `Phase4bBridge`
    /// so VATS object targeting can discover and hit this rig.
    pub vats_ref_id: Option<u32>,
    /// The model's extent at rest, which sizes the rig's box.
    pub bounds: Option<RigBounds>,
    /// What weapon fire strikes on that box (`fnv_combat::fx::body_material`).
    pub hit_material: Option<u32>,
}

/// Put the box round a rig where the rig is, sized from its model
/// ([`nvf_play::codemod_p2d::rig_box`]).
fn place_rig_box(
    world: &mut fnv_phys::PhysWorld,
    id: u32,
    pos: [f32; 3],
    rot: [f32; 4],
    scale: f32,
    bounds: Option<RigBounds>,
    hit_material: Option<u32>,
) {
    let b = rig_box(rot, scale, bounds);
    world.set_rig_box(id, pos, b.yaw, b.center.to_array(), b.half.to_array());
    // A box of another size is a new one.
    world.set_body_material(id, hit_material);
}

impl LiveSkinnedRig {
    fn find_clip_index(&self, name: &str) -> Option<usize> {
        self.animations
            .iter()
            .position(|a| a.name == name)
            .or_else(|| {
                self.animations
                    .iter()
                    .position(|a| a.name.eq_ignore_ascii_case(name))
            })
    }

    pub(crate) fn find_node_index(&self, name: &str) -> Option<usize> {
        self.named_nodes.get(name).copied().or_else(|| {
            self.named_nodes
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(name))
                .map(|(_, &v)| v)
        })
    }

    fn play_clip(
        &mut self,
        clip_name: &str,
        weight: f32,
        speed: f32,
        looping: bool,
        blend_secs: f32,
    ) {
        let Some(clip_index) = self.find_clip_index(clip_name) else {
            return;
        };
        let target_weight = weight.clamp(0.0, 1.0);
        let blend_rate = if blend_secs > 1e-4 {
            1.0 / blend_secs
        } else {
            f32::INFINITY
        };
        if let Some(existing) = self
            .active_clips
            .iter_mut()
            .find(|c| c.clip_index == clip_index)
        {
            existing.speed = speed;
            existing.looping = looping;
            existing.target_weight = target_weight;
            existing.blend_rate = blend_rate;
            existing.stopping = false;
            if blend_secs <= 1e-4 {
                existing.current_weight = target_weight;
            }
            return;
        }
        if self.active_clips.len() >= MAX_ACTIVE_CLIPS_PER_RIG {
            if let Some((drop_idx, _)) = self
                .active_clips
                .iter()
                .enumerate()
                .min_by(|a, b| a.1.current_weight.total_cmp(&b.1.current_weight))
            {
                self.active_clips.remove(drop_idx);
            }
        }
        self.active_clips.push(RigClipLayer {
            clip_index,
            clip_name: self.animations[clip_index].name.clone(),
            time: 0.0,
            clock: ClipClock::default(),
            speed,
            looping,
            current_weight: if blend_secs <= 1e-4 {
                target_weight
            } else {
                0.0
            },
            target_weight,
            blend_rate,
            stopping: false,
        });
    }

    fn stop_clip(&mut self, clip_name: &str, blend_out_secs: f32) {
        if blend_out_secs <= 1e-4 {
            self.active_clips
                .retain(|c| !c.clip_name.eq_ignore_ascii_case(clip_name));
            return;
        }
        for c in &mut self.active_clips {
            if c.clip_name.eq_ignore_ascii_case(clip_name) {
                c.target_weight = 0.0;
                c.blend_rate = 1.0 / blend_out_secs;
                c.stopping = true;
            }
        }
    }
}

/// Semi-implicit Euler damped angular spring for active ragdoll flinching/stumbling.
#[derive(Clone, Copy, Debug, Default)]
pub struct ActiveRagdollSpring {
    /// Angular deflection (pitch, yaw, roll) in radians.
    pub theta: Vec3,
    /// Angular velocity in rad/s.
    pub omega: Vec3,
    /// Remaining active impulse timer in seconds.
    pub active_timer: f32,
}

impl ActiveRagdollSpring {
    /// Excite the spring with a game-space impulse vector (`dv`).
    pub fn apply_impulse(&mut self, impulse: Vec3, duration_secs: f32) {
        if !impulse.is_finite() {
            return;
        }
        // Convert linear hit impulse into angular pitch/roll kick (Z-up game space ->
        // pitch around X from forward/back Y, roll around Y from lateral X, twist Z).
        let scale = 0.015;
        let kick = Vec3::new(
            (-impulse.y * scale).clamp(-12.0, 12.0),
            (impulse.x * scale).clamp(-12.0, 12.0),
            (impulse.z * 0.008).clamp(-8.0, 8.0),
        );
        self.omega += kick;
        self.active_timer = self.active_timer.max(duration_secs.clamp(0.05, 5.0));
    }

    /// Advance spring-damper physics by `dt` seconds with stable substepping.
    pub fn step(&mut self, dt: f32, stiffness: f32, damping: f32, max_angle_deg: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let max_rad = max_angle_deg.to_radians().clamp(0.05, 1.5);
        let mut rem = dt.min(0.1);
        while rem > 1e-6 {
            let h = rem.min(RAGDOLL_MAX_SUBSTEP);
            let acc = -stiffness * self.theta - damping * self.omega;
            self.omega += acc * h;
            self.theta += self.omega * h;
            let mag = self.theta.length();
            if mag > max_rad && mag.is_finite() {
                self.theta = (self.theta / mag) * max_rad;
                self.omega *= 0.5;
            }
            rem -= h;
        }
        if !self.theta.is_finite() || !self.omega.is_finite() {
            self.theta = Vec3::ZERO;
            self.omega = Vec3::ZERO;
        }
        self.active_timer = (self.active_timer - dt).max(0.0);
        if self.active_timer <= 0.0
            && self.theta.length_squared() < 1e-6
            && self.omega.length_squared() < 1e-6
        {
            self.theta = Vec3::ZERO;
            self.omega = Vec3::ZERO;
        }
    }

    pub fn is_at_rest(&self) -> bool {
        self.active_timer <= 0.0
            && self.theta.length_squared() < 1e-6
            && self.omega.length_squared() < 1e-6
    }

    pub fn deflection_quat(&self) -> Quat {
        Quat::from_euler(EulerRot::XYZ, self.theta.x, self.theta.y, self.theta.z).normalize()
    }
}

/// Synthetic world-reference FormID base for spawned Code Mods skinned rigs so VATS
/// object targeting maps `FormId -> HandleToken` without aliasing raw tokens.
const RIG_VATS_REF_BASE: u32 = 0x7EA0_0000;

#[derive(Resource, Default)]
pub struct AnimIkRuntime {
    pub rigs: BTreeMap<(OwnerScope, HandleToken), LiveSkinnedRig>,
    /// The chains that swing on each rig, by the mod's name for them.
    chains: BTreeMap<(OwnerScope, HandleToken), BTreeMap<String, chains::Chain>>,
    /// The joints each rig has at actors' bones, by the joint's node.
    ties: BTreeMap<(OwnerScope, HandleToken), BTreeMap<usize, ties::Tie>>,
    pub springs: HashMap<(u32, RagdollBoneGroup), ActiveRagdollSpring>,
    pub tracked_actors: HashSet<Entity>,
    pub active_override_mods: HashSet<String>,
    pub retired_override_mods: Vec<String>,
    next_rig_ref_seq: u32,
    /// The IK layers told of in the log: by mod, layer, actor and what was in the way.
    told: HashSet<(String, String, u32, &'static str)>,
}

/// What can keep an IK layer off an actor.
const NO_BODY: &str = "the actor has no living body here";
const NO_BONES: &str = "its body has fewer than two of the bones named";
const NO_PLACE: &str = "its bones have no place yet";

/// The most IK layers [`AnimIkRuntime::tell_unapplied`] tells of.
const MAX_TOLD: usize = 256;

impl AnimIkRuntime {
    /// The mod wrote the rider's targets against its last rig pose. Solve against the drawn one.
    fn rider_frame(
        &self, seats: Option<&nvf_play::codemod_p2d::Phase2dBridge>, actor: u32,
        owner: &OwnerScope, transform: impl FnOnce(Entity) -> Option<Transform>,
    ) -> Option<(Transform, Transform)> {
        let token = seats?.rig_under(actor, owner)?;
        let rig = self.rigs.get(&(owner.clone(), token))?;
        Some((rig.root_transform, transform(rig.root)?))
    }

    /// Say once in the log that `layer` does nothing, and why: the call itself was accepted.
    fn tell_unapplied(&mut self, layer: &ActiveIkLayer, actor: u32, why: &'static str) {
        let mod_id = layer.owner.mod_id.to_string();
        if self.told.len() < MAX_TOLD && self.told.insert((mod_id, layer.layer.as_str().to_owned(), actor, why)) {
            warn!("codemod[{}]: IK layer {} on actor {actor:08X} is not applied: {why}", layer.owner.mod_id, layer.layer.as_str());
        }
    }
}

fn game_transform_to_bevy(pos: [f32; 3], rot: [f32; 4], scale: f32) -> Transform {
    let bevy_pos = nvf_play::space::to_bevy(pos);
    let q = Quat::from_xyzw(rot[0], rot[1], rot[2], rot[3]).normalize();
    let z_to_y = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let bevy_rot = (z_to_y * q * z_to_y.conjugate()).normalize();
    Transform {
        translation: bevy_pos,
        rotation: bevy_rot,
        scale: Vec3::splat(scale),
    }
}

/// Evaluate a single glTF animation channel at time `t` (`STEP`, `LINEAR`, `CUBICSPLINE`).
pub fn evaluate_channel(
    ch: &ParsedGltfAnimChannel,
    t: f32,
) -> (Option<Vec3>, Option<Quat>, Option<Vec3>) {
    let ts = &ch.timestamps;
    if ts.is_empty() {
        return (None, None, None);
    }
    let last = ts.len() - 1;
    let (idx0, idx1, alpha, dt) = if t <= ts[0] || last == 0 {
        (0, 0, 0.0_f32, 0.0_f32)
    } else if t >= ts[last] {
        (last, last, 0.0_f32, 0.0_f32)
    } else {
        let i1 = ts.partition_point(|&x| x <= t).clamp(1, last);
        let i0 = i1 - 1;
        let span = (ts[i1] - ts[i0]).max(1e-6);
        let u = ((t - ts[i0]) / span).clamp(0.0, 1.0);
        (i0, i1, u, span)
    };

    match &ch.track {
        ParsedGltfAnimTrack::Weights { .. } => (None, None, None),
        ParsedGltfAnimTrack::Translation(vals) => {
            let v = sample_vec3_track(vals, ch.interpolation, idx0, idx1, alpha, dt);
            (Some(v), None, None)
        }
        ParsedGltfAnimTrack::Scale(vals) => {
            let v = sample_vec3_track(vals, ch.interpolation, idx0, idx1, alpha, dt);
            (None, None, Some(v))
        }
        ParsedGltfAnimTrack::Rotation(vals) => {
            let q = sample_quat_track(vals, ch.interpolation, idx0, idx1, alpha, dt);
            (None, Some(q), None)
        }
    }
}

fn blend_morph_channel(weights: &mut [f32], ch: &ParsedGltfAnimChannel, time: f32, gain: f32) {
    let ParsedGltfAnimTrack::Weights { width, values } = &ch.track else {
        return;
    };
    let ts = &ch.timestamps;
    let a = ts.partition_point(|v| *v <= time).saturating_sub(1);
    let b = (a + 1).min(ts.len() - 1);
    let u = if ch.interpolation == ParsedGltfInterpolation::Step || a == b {
        0.
    } else {
        ((time - ts[a]) / (ts[b] - ts[a])).clamp(0., 1.)
    };
    for (i, w) in weights.iter_mut().enumerate() {
        let start = values[a * width + i];
        let end = values[b * width + i];
        *w += (start + (end - start) * u - *w) * gain.clamp(0., 1.);
    }
}

fn sample_vec3_track(
    vals: &[[f32; 3]],
    interp: ParsedGltfInterpolation,
    i0: usize,
    i1: usize,
    u: f32,
    dt: f32,
) -> Vec3 {
    match interp {
        ParsedGltfInterpolation::Step => Vec3::from_array(vals[i0]),
        ParsedGltfInterpolation::Linear => {
            Vec3::from_array(vals[i0]).lerp(Vec3::from_array(vals[i1]), u)
        }
        ParsedGltfInterpolation::CubicSpline => {
            let v0 = Vec3::from_array(vals[i0 * 3 + 1]);
            if i0 == i1 {
                return v0;
            }
            let b0 = Vec3::from_array(vals[i0 * 3 + 2]);
            let a1 = Vec3::from_array(vals[i1 * 3]);
            let v1 = Vec3::from_array(vals[i1 * 3 + 1]);
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            v0 * h00 + b0 * (dt * h10) + v1 * h01 + a1 * (dt * h11)
        }
    }
}

fn sample_quat_track(
    vals: &[[f32; 4]],
    interp: ParsedGltfInterpolation,
    i0: usize,
    i1: usize,
    u: f32,
    dt: f32,
) -> Quat {
    let to_q = |a: [f32; 4]| {
        let q = Quat::from_xyzw(a[0], a[1], a[2], a[3]);
        if q.length_squared() > 1e-12 {
            q.normalize()
        } else {
            Quat::IDENTITY
        }
    };
    match interp {
        ParsedGltfInterpolation::Step => to_q(vals[i0]),
        ParsedGltfInterpolation::Linear => {
            let q0 = to_q(vals[i0]);
            let mut q1 = to_q(vals[i1]);
            if q0.dot(q1) < 0.0 {
                q1 = -q1;
            }
            q0.slerp(q1, u).normalize()
        }
        ParsedGltfInterpolation::CubicSpline => {
            let v0 = Vec4::from_array(vals[i0 * 3 + 1]);
            if i0 == i1 {
                return to_q(v0.to_array());
            }
            let b0 = Vec4::from_array(vals[i0 * 3 + 2]);
            let a1 = Vec4::from_array(vals[i1 * 3]);
            let v1 = Vec4::from_array(vals[i1 * 3 + 1]);
            let u2 = u * u;
            let u3 = u2 * u;
            let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
            let h10 = u3 - 2.0 * u2 + u;
            let h01 = -2.0 * u3 + 3.0 * u2;
            let h11 = u3 - u2;
            let res = v0 * h00 + b0 * (dt * h10) + v1 * h01 + a1 * (dt * h11);
            to_q(res.to_array())
        }
    }
}

/// Evaluate multi-clip blend tree for a rig and return per-node blended local `Transform`s.
fn evaluate_rig_blend_tree(rig: &LiveSkinnedRig, clock: Option<TickClock>, authoritative: bool) -> BTreeMap<usize, Transform> {
    let mut out = rig.node_base_transforms.clone();

    if !rig.active_clips.is_empty() {
        // Accumulate weighted translation, rotation (shortest-arc hemisphere), and scale per node.
        struct Accum {
            t_sum: Vec3,
            t_w: f32,
            r_ref: Option<Quat>,
            r_sum: Vec4,
            r_w: f32,
            s_sum: Vec3,
            s_w: f32,
        }
        let mut accums: BTreeMap<usize, Accum> = BTreeMap::new();

        for layer in &rig.active_clips {
            let w = layer.current_weight.clamp(0.0, 1.0);
            if w <= 1e-5 {
                continue;
            }
            let Some(anim) = rig.animations.get(layer.clip_index) else {
                continue;
            };
            // Draw alpha must not feed back into a physics socket.
            let time = if authoritative && layer.clock.tick.is_some() && anim.duration > 1e-5 {
                let end = layer.clock.previous + layer.clock.delta;
                if layer.looping { end.rem_euclid(anim.duration) } else { end.clamp(0.0, anim.duration) }
            } else {
                layer.time
            };
            for ch in &anim.channels {
                let (t, r, s) = evaluate_channel(ch, time);
                let entry = accums.entry(ch.target_node).or_insert(Accum {
                    t_sum: Vec3::ZERO,
                    t_w: 0.0,
                    r_ref: None,
                    r_sum: Vec4::ZERO,
                    r_w: 0.0,
                    s_sum: Vec3::ZERO,
                    s_w: 0.0,
                });
                if let Some(tv) = t {
                    entry.t_sum += tv * w;
                    entry.t_w += w;
                }
                if let Some(mut rv) = r {
                    if let Some(r_ref) = entry.r_ref {
                        if r_ref.dot(rv) < 0.0 {
                            rv = -rv;
                        }
                    } else {
                        entry.r_ref = Some(rv);
                    }
                    entry.r_sum += Vec4::new(rv.x, rv.y, rv.z, rv.w) * w;
                    entry.r_w += w;
                }
                if let Some(sv) = s {
                    entry.s_sum += sv * w;
                    entry.s_w += w;
                }
            }
        }

        for (node_idx, acc) in accums {
            let Some(base) = rig.node_base_transforms.get(&node_idx).copied() else {
                continue;
            };
            let mut tf = base;
            if acc.t_w > 1e-5 {
                let blended = acc.t_sum / acc.t_w;
                tf.translation = base.translation.lerp(blended, acc.t_w.clamp(0.0, 1.0));
            }
            if acc.r_w > 1e-5 {
                let q = Quat::from_xyzw(acc.r_sum.x, acc.r_sum.y, acc.r_sum.z, acc.r_sum.w);
                if q.length_squared() > 1e-12 {
                    let blended = q.normalize();
                    tf.rotation = base
                        .rotation
                        .slerp(blended, acc.r_w.clamp(0.0, 1.0))
                        .normalize();
                }
            }
            if acc.s_w > 1e-5 {
                let blended = acc.s_sum / acc.s_w;
                tf.scale = base.scale.lerp(blended, acc.s_w.clamp(0.0, 1.0));
            }
            out.insert(node_idx, tf);
        }
    }

    // Apply per-joint procedural overrides on top of blended (or base) poses.
    for (&node_idx, ov) in &rig.joint_overrides {
        if let Some(tf) = out.get_mut(&node_idx) {
            let mut ov = rig.tracks.joint(node_idx, *ov, clock);
            if rig.tracks.nif.is_some() {
                ov = nif::joint_sample(ov);
            }
            let w = ov.weight.clamp(0.0, 1.0);
            if w > 1e-5 {
                let target_q = (tf.rotation * ov.rotation).normalize();
                tf.rotation = tf.rotation.slerp(target_q, w).normalize();
                tf.translation += ov.offset * w;
            }
        }
    }

    out
}

/// Analytical 2-bone IK solver (law-of-cosines + pole-vector bend plane).
/// Returns `(new_mid, new_end)` in the same coordinate space as the inputs,
/// guaranteed finite and preserving exact segment lengths `|mid - root|` and `|end - mid|`.
pub fn solve_two_bone_ik(
    root: Vec3,
    mid: Vec3,
    end: Vec3,
    target: Vec3,
    pole: Option<Vec3>,
) -> (Vec3, Vec3) {
    if !root.is_finite() || !mid.is_finite() || !end.is_finite() || !target.is_finite() {
        return (mid, end);
    }
    let l1 = (mid - root).length();
    let l2 = (end - mid).length();
    if l1 <= 1e-5 || l2 <= 1e-5 {
        return (mid, end);
    }

    let to_target = target - root;
    let dist = to_target.length();
    let dir = if dist > 1e-5 {
        to_target / dist
    } else {
        (mid - root).normalize_or(Vec3::Y)
    };

    let min_reach = (l1 - l2).abs() + 1e-4;
    let max_reach = (l1 + l2 - 1e-4).max(min_reach);
    let d = dist.clamp(min_reach, max_reach);

    // Determine bend direction orthogonal to `dir`.
    let raw_bend = if let Some(p) = pole.filter(|p| p.is_finite()) {
        let to_pole = p - root;
        to_pole - dir * to_pole.dot(dir)
    } else {
        let cur = mid - root;
        cur - dir * cur.dot(dir)
    };
    let bend_dir = if raw_bend.length_squared() > 1e-8 {
        raw_bend.normalize()
    } else {
        dir.any_orthonormal_vector()
    };

    let cos_a = ((l1 * l1 + d * d - l2 * l2) / (2.0 * l1 * d)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).max(0.0).sqrt();

    let new_mid = root + dir * (l1 * cos_a) + bend_dir * (l1 * sin_a);
    let clamped_target = root + dir * d;
    let mid_to_end_dir = (clamped_target - new_mid).normalize_or(dir);
    let new_end = new_mid + mid_to_end_dir * l2;
    (new_mid, new_end)
}

/// Iterative FABRIK IK solver preserving exact segment lengths and returning
/// finite world-space joint positions from root (`[0]`) to end-effector (`[n-1]`).
pub fn solve_fabrik_ik(
    positions: &[Vec3],
    target: Vec3,
    pole: Option<Vec3>,
    iterations: u32,
) -> Vec<Vec3> {
    let n = positions.len();
    if n < 2 || !target.is_finite() || !positions.iter().all(|p| p.is_finite()) {
        return positions.to_vec();
    }
    let lengths: Vec<f32> = (0..n - 1)
        .map(|i| (positions[i + 1] - positions[i]).length())
        .collect();
    let total_len: f32 = lengths.iter().sum();
    if total_len <= 1e-5 {
        return positions.to_vec();
    }

    let root = positions[0];
    let mut pts = positions.to_vec();
    let dist = (target - root).length();

    if dist >= total_len - 1e-4 {
        let dir = if dist > 1e-5 {
            (target - root) / dist
        } else {
            (positions[n - 1] - root).normalize_or(Vec3::Y)
        };
        pts[0] = root;
        for i in 0..n - 1 {
            pts[i + 1] = pts[i] + dir * lengths[i];
        }
        return pts;
    }

    // Seed the bend plane toward `pole` once before iterating so FABRIK prefers
    // the pole hemisphere without fighting convergence on later iterations.
    if n >= 3 {
        if let Some(p) = pole.filter(|p| p.is_finite()) {
            let axis = (target - root).normalize_or(Vec3::Y);
            let to_pole = (p - root) - axis * (p - root).dot(axis);
            if to_pole.length_squared() > 1e-8 {
                let pole_dir = to_pole.normalize();
                for i in 1..n - 1 {
                    pts[i] += pole_dir * (lengths[i - 1] * 0.25);
                }
            }
        }
    }

    let iters = iterations.clamp(1, 12);
    for _ in 0..iters {
        if (pts[n - 1] - target).length() < 1e-3 {
            break;
        }
        // Backward reaching pass: pin end-effector to target.
        pts[n - 1] = target;
        for i in (0..n - 1).rev() {
            let len = lengths[i];
            if len <= 1e-6 {
                pts[i] = pts[i + 1];
                continue;
            }
            let dir = (pts[i] - pts[i + 1]).normalize_or(Vec3::Y);
            pts[i] = pts[i + 1] + dir * len;
        }
        // Forward reaching pass: pin root back to origin.
        pts[0] = root;
        for i in 0..n - 1 {
            let len = lengths[i];
            if len <= 1e-6 {
                pts[i + 1] = pts[i];
                continue;
            }
            let dir = (pts[i + 1] - pts[i]).normalize_or(Vec3::Y);
            pts[i + 1] = pts[i] + dir * len;
        }
    }
    pts
}

/// Convert a solved world-space joint chain back into world-space rotation deltas
/// applied sequentially from root (`0`) to `n-2`.
fn chain_world_deltas(orig: &[Vec3], solved: &[Vec3]) -> Vec<Quat> {
    let n = orig.len().min(solved.len());
    if n < 2 {
        return Vec::new();
    }
    let mut deltas = Vec::with_capacity(n - 1);
    let mut accum_rot = Quat::IDENTITY;
    for i in 0..n - 1 {
        let orig_seg = accum_rot * (orig[i + 1] - orig[i]);
        let new_seg = solved[i + 1] - solved[i];
        let delta = if orig_seg.length_squared() > 1e-10 && new_seg.length_squared() > 1e-10 {
            Quat::from_rotation_arc(orig_seg.normalize(), new_seg.normalize())
        } else {
            Quat::IDENTITY
        };
        deltas.push(delta);
        accum_rot = (delta * accum_rot).normalize();
    }
    deltas
}

fn default_limb_bones(limb: IkLimb) -> &'static [&'static str] {
    match limb {
        IkLimb::LeftArm => &["Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 L Hand"],
        IkLimb::RightArm => &["Bip01 R UpperArm", "Bip01 R Forearm", "Bip01 R Hand"],
        IkLimb::LeftLeg => &["Bip01 L Thigh", "Bip01 L Calf", "Bip01 L Foot"],
        IkLimb::RightLeg => &["Bip01 R Thigh", "Bip01 R Calf", "Bip01 R Foot"],
        IkLimb::HeadLook => &["Bip01 Neck1", "Bip01 Head"],
        IkLimb::CustomChain => &[],
    }
}

fn ragdoll_group_bones(group: RagdollBoneGroup) -> &'static [(&'static str, f32)] {
    match group {
        RagdollBoneGroup::UpperBody => &[
            ("Bip01 Spine", 0.35),
            ("Bip01 Spine1", 0.55),
            ("Bip01 Spine2", 0.75),
            ("Bip01 Neck1", 0.85),
            ("Bip01 Head", 1.0),
            ("Bip01 L UpperArm", 0.5),
            ("Bip01 R UpperArm", 0.5),
        ],
        RagdollBoneGroup::Head => &[("Bip01 Neck1", 0.55), ("Bip01 Head", 1.0)],
        RagdollBoneGroup::LeftArm => &[
            ("Bip01 L UpperArm", 0.7),
            ("Bip01 L Forearm", 0.9),
            ("Bip01 L Hand", 0.6),
        ],
        RagdollBoneGroup::RightArm => &[
            ("Bip01 R UpperArm", 0.7),
            ("Bip01 R Forearm", 0.9),
            ("Bip01 R Hand", 0.6),
        ],
        RagdollBoneGroup::Torso => &[
            ("Bip01 Spine", 0.4),
            ("Bip01 Spine1", 0.75),
            ("Bip01 Spine2", 1.0),
        ],
        RagdollBoneGroup::FullBody => &[
            ("Bip01 Pelvis", 0.25),
            ("Bip01 Spine", 0.45),
            ("Bip01 Spine1", 0.65),
            ("Bip01 Spine2", 0.85),
            ("Bip01 Head", 1.0),
            ("Bip01 L UpperArm", 0.5),
            ("Bip01 R UpperArm", 0.5),
            ("Bip01 L Thigh", 0.35),
            ("Bip01 R Thigh", 0.35),
        ],
    }
}

type LivingActorRigQuery<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ActorRig),
    (With<LiveSkeleton>, Without<DrawOnly>, Without<Corpse>),
>;

/// Everyone with a skeleton of their own, those who lie as a ragdoll too.
type ActorRigQuery<'w, 's> = Query<'w, 's, (Entity, &'static ActorRig), (With<LiveSkeleton>, Without<DrawOnly>)>;

fn world_ref(actor: u32, p2c: Option<&Phase2cBridge>) -> u32 {
    p2c.map_or(actor, |b| b.resolve_world_ref(actor))
}

/// The bones `spec` bends, as far as the skeleton has them. `None` for less than a chain.
fn chain_bones(skel: &LiveSkeleton, spec: &IkTargetSpec) -> Option<Vec<u32>> {
    let find = |name: &str| find_live_bone_index(skel, name);
    let bones: Vec<u32> = if spec.chain_bones.is_empty() {
        default_limb_bones(spec.limb).iter().filter_map(|name| find(name)).collect()
    } else {
        spec.chain_bones.iter().filter_map(|name| find(name)).collect()
    };
    (bones.len() >= 2).then_some(bones)
}

/// What brings a chain to its target: how each bone but the last turns, in its parent's frame.
/// `world` is where the bones are, `locals` the same places under their parents.
fn chain_turns(
    spec: &IkTargetSpec, world: &[Transform], locals: &[Transform], ride: Option<(Transform, Transform)>,
) -> Vec<Quat> {
    let orig_pos: Vec<Vec3> = world.iter().map(|t| t.translation).collect();
    let place = |p| {
        let p = nvf_play::space::to_bevy(p);
        ride.map_or(p, |(written, drawn)| carried(written, drawn, p))
    };
    let target = place(spec.target_pos);
    let pole = spec.pole_vec.map(place);
    let solved_pos: Vec<Vec3> = match spec.solver {
        IkSolver::TwoBone if orig_pos.len() >= 3 => {
            let (new_mid, new_end) = solve_two_bone_ik(orig_pos[0], orig_pos[1], orig_pos[2], target, pole);
            vec![orig_pos[0], new_mid, new_end]
        }
        _ => solve_fabrik_ik(&orig_pos, target, pole, spec.iterations),
    };
    let mut accum_world_rot = Quat::IDENTITY;
    chain_world_deltas(&orig_pos, &solved_pos)
        .into_iter()
        .zip(world.iter().zip(locals))
        .map(|(delta_world, (world, local))| {
            let base_parent_world_rot = (world.rotation * local.rotation.inverse()).normalize();
            let parent_world_rot = (accum_world_rot * base_parent_world_rot).normalize();
            accum_world_rot = (delta_world * accum_world_rot).normalize();
            (parent_world_rot.inverse() * delta_world * parent_world_rot).normalize()
        })
        .collect()
}

/// `rotation` turned `by` in its parent's frame, as far as `weight`.
fn turned(rotation: Quat, by: Quat, weight: f32) -> Quat {
    rotation.slerp((by * rotation).normalize(), weight).normalize()
}

fn resolve_actor_entity(
    actor_ref: u32,
    p2c: Option<&Phase2cBridge>,
    rigs: &LivingActorRigQuery,
    player: Option<&PlayerBody>,
    skeletons: &Query<(), (With<LiveSkeleton>, Without<Corpse>)>,
) -> Option<Entity> {
    let resolved = world_ref(actor_ref, p2c);
    if resolved == PLAYER_REF {
        return player
            .and_then(PlayerBody::third_person_root)
            .filter(|&root| skeletons.contains(root));
    }
    rigs.iter()
        .find(|(_, rig)| rig.reference == resolved)
        .map(|(e, _)| e)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn drain_anim_ik_ops(
    (mut nif_assets, cut_sources): (nif::RigAssets, Query<&cutouts::Originals>),
    mounts: Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>,
    mut commands: Commands,
    bridge: Option<Res<Phase3eBridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    (scene, p4b, mut phys): (
        Option<Res<nvf_play::codemod_p3b::Phase3bBridge>>,
        Option<Res<nvf_play::codemod_p4b::Phase4bBridge>>,
        Option<ResMut<nvf_play::phys::PhysState>>,
    ),
    mut runtime: ResMut<AnimIkRuntime>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    (mut pbr_materials, mut asset_cache): (
        Option<ResMut<Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>>,
        Option<ResMut<crate::codemod_gltf_pbr::CodemodAssetCache>>,
    ),
    mut transforms: Query<&mut Transform>,
    hooks: Option<Res<nvf_play::codemod_p2b::Phase2bEventQueue>>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    // Both lists can arrive before deferred commands install the shared source.
    let mut reloaded = HashSet::new();
    for op in bridge.drain_engine_ops() {
        match op {
            Phase3eEngineOp::SpawnSkinnedRig { owner, token, spec, nif } => {
                let Some(b2a) = p2a.as_deref() else {
                    warn!("codemod[anim-ik]: Phase2aBridge missing for {}", spec.asset_path);
                    if nif.is_some() {
                        nif::failed(mounts.as_deref(), &owner, token);
                    }
                    bridge.report_finished_handle(owner, token);
                    continue;
                };
                let root_tf = game_transform_to_bevy(spec.pos, spec.rot, spec.scale);
                let result = if let Some(selection) = &nif {
                    nif_assets.spawn(
                        &mut commands, b2a, &owner.mod_id, &spec.asset_path, selection,
                        root_tf, &mut meshes, &mut images,
                    )
                } else {
                    load_and_spawn_gltf_skinned(
                        &mut commands,
                        b2a,
                        &owner.mod_id,
                        &spec.asset_path,
                        None,
                        root_tf,
                        Visibility::Visible,
                        asset_cache.as_deref_mut(),
                        &mut meshes,
                        &mut materials,
                        pbr_materials.as_deref_mut(),
                        &mut images,
                        &mut inverse_bindposes,
                    )
                };
                match result {
                    Ok(spawned) => {
                        commands.entity(spawned.root).insert(crate::shadow_rate::ShadowMotion::default());
                        let mut live = LiveSkinnedRig {
                            owner: owner.clone(),
                            root: spawned.root,
                            root_transform: root_tf,
                            node_entities: spawned.node_entities,
                            node_base_transforms: spawned.node_base_transforms,
                            node_parents: spawned.node_parents,
                            named_nodes: spawned.named_nodes,
                            animations: spawned.animations,
                            active_clips: Vec::new(),
                            joint_overrides: BTreeMap::new(),
                            tracks: RigTracks { nif: nif.map(|n| (spec.asset_path, n)), ..default() },
                            morphs: spawned.morphs,
                            vats_ref_id: None,
                            hit_material: None,
                            bounds: spawned.bounds,
                        };
                        if let Some(clip) = &spec.initial_clip {
                            live.play_clip(clip, 1.0, spec.speed, spec.looping, 0.0);
                        }
                        if let Some(scene) = scene.as_deref() {
                            scene.rig_ready(
                                &owner,
                                token,
                                spec.pos,
                                live.morphs
                                    .iter()
                                    .flat_map(|m| m.spec.names.iter().cloned())
                                    .collect(),
                            );
                        }
                        let ref_id = RIG_VATS_REF_BASE.wrapping_add(runtime.next_rig_ref_seq);
                        runtime.next_rig_ref_seq = runtime.next_rig_ref_seq.wrapping_add(1);
                        live.vats_ref_id = Some(ref_id);
                        let key = (owner, token);
                        runtime.chains.remove(&key);
                        runtime.ties.remove(&key);
                        let bounds = live.bounds;
                        if let Some(m)=mounts.as_deref() { m.bind_mount_collider(token,ref_id); m.set_rig_bounds(token,bounds); }
                        if let Some(prev) = runtime.rigs.insert(key, live) {
                            commands.entity(prev.root).try_despawn();
                            if let (Some(old_id), Some(phys)) = (prev.vats_ref_id, phys.as_deref_mut()) {
                                phys.world.remove_ref(old_id);
                            }
                        }
                        if let Some(phys) = phys.as_deref_mut() {
                            place_rig_box(&mut phys.world, ref_id, spec.pos, spec.rot, spec.scale, bounds, None);
                            phys.world.update_queries();
                        }
                        if let Some(p4b) = p4b.as_deref() {
                            p4b.bind_rig_ref(token, ref_id);
                            p4b.update_bound_object_pose(ref_id, spec.pos);
                        }
                    }
                    Err(e) => {
                        let kind = if nif.is_some() { "rigid NIF" } else { "skinned glTF" };
                        warn!(
                            "codemod[anim-ik]: failed to load {kind} {} for mod {}: {e}",
                            spec.asset_path, owner.mod_id
                        );
                        if nif.is_some() {
                            nif::failed(mounts.as_deref(), &owner, token);
                        }
                        bridge.report_finished_handle(owner, token);
                    }
                }
            }
            Phase3eEngineOp::SetRigTransform {
                owner,
                token,
                pos,
                rot,
                scale,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    let tf = game_transform_to_bevy(pos, rot, scale);
                    rig.root_transform = tf;
                    rig.tracks.write_root(tf);
                    if let Ok(mut root_tf) = transforms.get_mut(rig.root) {
                        *root_tf = tf;
                    } else {
                        commands.entity(rig.root).insert(tf);
                    }
                    if let Some(ref_id) = rig.vats_ref_id {
                        if let Some(p4b) = p4b.as_deref() {
                            p4b.update_bound_object_pose(ref_id, pos);
                        }
                        if let Some(phys) = phys.as_deref_mut() {
                            // Moves the box; queries refresh when next asked.
                            place_rig_box(&mut phys.world, ref_id, pos, rot, scale, rig.bounds, rig.hit_material);
                        }
                    }
                }
            }
            Phase3eEngineOp::PlayRigClip {
                owner,
                token,
                clip_name,
                weight,
                speed,
                looping,
                blend_secs,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    rig.play_clip(&clip_name, weight, speed, looping, blend_secs);
                }
            }
            Phase3eEngineOp::StopRigClip {
                owner,
                token,
                clip_name,
                blend_out_secs,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    rig.stop_clip(&clip_name, blend_out_secs);
                }
            }
            Phase3eEngineOp::RigChain { owner, token, id, change } => {
                let key = (owner, token);
                if runtime.rigs.contains_key(&key) {
                    chains::change(&mut runtime, key, id, change);
                }
            }
            Phase3eEngineOp::SetRigDrawing { owner, token, drawing } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    rig.tracks.drawing = drawing;
                }
            }
            Phase3eEngineOp::SetRigCutouts { owner, token, joint, volumes, photo } => {
                let Some(rig) = runtime.rigs.get(&(owner, token)) else { continue };
                let Some(node) = rig.find_node_index(&joint) else {
                    warn!("codemod[anim-ik]: unknown cutout joint {joint:?}");
                    continue;
                };
                let cached = cut_sources.get(rig.root).ok();
                if cached.is_some_and(|c| c.matches(photo, node, &volumes)) { continue; }
                if !photo && volumes.is_empty() && cached.is_none() { continue; }
                // A cut in the spawn callback can read the fresh meshes directly.
                let mut reload = None;
                if let Some((path, selection)) = &rig.tracks.nif {
                    if !volumes.is_empty() && !cached.is_some_and(cutouts::Originals::has_source)
                        && transforms.get(rig.root).is_ok() && !reloaded.contains(&rig.root)
                    {
                        let Some(b2a) = p2a.as_deref() else { continue };
                        match nif_assets.prepare(b2a, &rig.owner.mod_id, path, selection, &mut images) {
                            Ok(model) => {
                                reload = Some(model.parts);
                                reloaded.insert(rig.root);
                            }
                            Err(e) => {
                                warn!("codemod[anim-ik]: cannot reopen {path:?} for cutouts: {e}");
                                continue;
                            }
                        }
                    }
                }
                cutouts::queue(&mut commands, rig, photo, node, volumes, reload);
            }
            Phase3eEngineOp::SetRigHitMaterial { owner, token, material } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    rig.hit_material = material.and_then(fnv_combat::fx::body_material);
                    if let (Some(ref_id), Some(phys)) = (rig.vats_ref_id, phys.as_deref_mut()) {
                        phys.world.set_body_material(ref_id, rig.hit_material);
                    }
                }
            }
            Phase3eEngineOp::TieRigJoint { owner, token, joint, tie } => ties::change(&mut runtime, (owner, token), &joint, tie),
            Phase3eEngineOp::SetRigJointOverride {
                owner,
                token,
                joint_name,
                rot_euler_deg,
                pos_offset,
                weight,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    if let Some(node_idx) = rig.find_node_index(&joint_name) {
                        let value = RigJointOverride { rot_euler_deg, pos_offset, weight };
                        rig.joint_overrides.insert(node_idx, value);
                        rig.tracks.joints.entry(node_idx).or_default().write(value.into());
                    }
                }
            }
            Phase3eEngineOp::ClearRigJointOverride {
                owner,
                token,
                joint_name,
            } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    if let Some(node_idx) = rig.find_node_index(&joint_name) {
                        rig.joint_overrides.remove(&node_idx);
                        rig.tracks.joints.remove(&node_idx);
                    }
                }
            }
            Phase3eEngineOp::DestroySkinnedRig { owner, token } => {
                let key = (owner, token);
                runtime.chains.remove(&key);
                runtime.ties.remove(&key);
                if let Some(rig) = runtime.rigs.remove(&key) {
                    commands.entity(rig.root).try_despawn();
                    if let (Some(ref_id), Some(phys)) = (rig.vats_ref_id, phys.as_deref_mut()) {
                        phys.world.remove_ref(ref_id);
                    }
                }
                if let Some(p4b) = p4b.as_deref() {
                    p4b.unbind_rig_ref(token);
                }
            }
            Phase3eEngineOp::ImpulseActiveRagdoll {
                actor,
                bone_group,
                impulse,
                duration_secs,
                ..
            } => {
                let resolved = p2c.as_deref().map_or(actor, |b| b.resolve_world_ref(actor));
                runtime
                    .springs
                    .entry((resolved, bone_group))
                    .or_default()
                    .apply_impulse(Vec3::from_array(impulse), duration_secs);
            }
            Phase3eEngineOp::RigIkWrite { owner, token, layer, restart, target, pole, weight } => {
                if let Some(rig) = runtime.rigs.get_mut(&(owner, token)) {
                    let track = rig.tracks.ik.entry(layer).or_default();
                    if restart {
                        track.reset();
                    }
                    track.write(IkSample {
                        target: target.into(),
                        pole: pole.map(Vec3::from_array),
                        weight,
                    });
                }
            }
            Phase3eEngineOp::IkLayersChanged | Phase3eEngineOp::RagdollLayersChanged => {}
            Phase3eEngineOp::RetireOwner { owner } => {
                let to_remove: Vec<(OwnerScope, HandleToken)> = runtime
                    .rigs
                    .keys()
                    .filter(|(o, _)| o == &owner)
                    .cloned()
                    .collect();
                for key in to_remove {
                    runtime.chains.remove(&key);
                    runtime.ties.remove(&key);
                    if let Some(rig) = runtime.rigs.remove(&key) {
                        commands.entity(rig.root).try_despawn();
                        if let (Some(ref_id), Some(phys)) = (rig.vats_ref_id, phys.as_deref_mut()) {
                            phys.world.remove_ref(ref_id);
                        }
                    }
                    if let Some(p4b) = p4b.as_deref() {
                        p4b.unbind_rig_ref(key.1);
                    }
                }
                runtime.told.retain(|(mod_id, ..)| mod_id.as_str() != &*owner.mod_id);
                let mod_key = format!("{ANIM_IK_OVERRIDE_PREFIX}{}", owner.mod_id);
                runtime.retired_override_mods.push(mod_key);
            }
        }
    }
    // Queued movement events answer the previous frame's steps, one told directly `now`.
    if let Some(phys) = phys.filter(|_| !runtime.rigs.is_empty()) {
        let now = phys.world.steps();
        let answered = hooks.as_deref().map_or(now, |q| q.write_tick(now));
        for rig in runtime.rigs.values_mut() {
            rig.tracks.lag.note(now, answered);
            rig.tracks.commit(answered);
        }
    }
}

fn compute_rig_node_world(
    rig: &LiveSkinnedRig,
    root: Transform,
    local_poses: &BTreeMap<usize, Transform>,
    node_idx: usize,
) -> Transform {
    let mut chain = Vec::new();
    let mut cur = Some(node_idx);
    while let Some(idx) = cur {
        chain.push(idx);
        cur = rig.node_parents.get(&idx).copied().flatten();
        if chain.len() > 64 {
            break;
        }
    }
    let mut tf = root;
    for idx in chain.into_iter().rev() {
        let local = local_poses
            .get(&idx)
            .or_else(|| rig.node_base_transforms.get(&idx))
            .copied()
            .unwrap_or(Transform::IDENTITY);
        tf = tf * local;
    }
    tf
}

fn apply_ik_to_rig(
    rig: &LiveSkinnedRig,
    root: Transform,
    clock: Option<TickClock>,
    layer: &ActiveIkLayer,
    local_poses: &mut BTreeMap<usize, Transform>,
) {
    let bone_names: Vec<&str> = if !layer.spec.chain_bones.is_empty() {
        layer.spec.chain_bones.iter().map(String::as_str).collect()
    } else {
        default_limb_bones(layer.spec.limb).to_vec()
    };
    let node_chain: Vec<usize> = bone_names
        .iter()
        .filter_map(|name| rig.find_node_index(name))
        .collect();
    if node_chain.len() < 2 {
        return;
    }
    let world_tfs: Vec<Transform> = node_chain
        .iter()
        .map(|&idx| compute_rig_node_world(rig, root, local_poses, idx))
        .collect();
    let orig_pos: Vec<Vec3> = world_tfs.iter().map(|t| t.translation).collect();
    let sample = rig.tracks
        .draw(rig.tracks.ik.get(&layer.layer), clock, draw_ik)
        .unwrap_or_else(|| IkSample {
            target: layer.spec.target_pos.into(),
            pole: layer.spec.pole_vec.map(Vec3::from_array),
            weight: layer.spec.weight,
        });
    let target_bevy = nvf_play::space::to_bevy(sample.target.to_array());
    let pole_bevy = sample.pole.map(|p| nvf_play::space::to_bevy(p.to_array()));
    let weight = sample.weight.clamp(0.0, 1.0);
    if weight <= 1e-5 {
        return;
    }

    let solved_pos: Vec<Vec3> = match layer.spec.solver {
        IkSolver::TwoBone if orig_pos.len() >= 3 => {
            let (new_mid, new_end) =
                solve_two_bone_ik(orig_pos[0], orig_pos[1], orig_pos[2], target_bevy, pole_bevy);
            vec![orig_pos[0], new_mid, new_end]
        }
        _ => solve_fabrik_ik(&orig_pos, target_bevy, pole_bevy, layer.spec.iterations),
    };

    let deltas = chain_world_deltas(&orig_pos, &solved_pos);
    let mut accum_world_rot = Quat::IDENTITY;
    for (i, &delta_world) in deltas.iter().enumerate() {
        let node_idx = node_chain[i];
        if let Some(tf) = local_poses.get_mut(&node_idx) {
            let base_local_rot = tf.rotation;
            let base_parent_world_rot =
                (world_tfs[i].rotation * base_local_rot.inverse()).normalize();
            let parent_world_rot = (accum_world_rot * base_parent_world_rot).normalize();
            let local_delta =
                (parent_world_rot.inverse() * delta_world * parent_world_rot).normalize();
            let target_rot = (local_delta * base_local_rot).normalize();
            tf.rotation = base_local_rot.slerp(target_rot, weight).normalize();
        }
        accum_world_rot = (delta_world * accum_world_rot).normalize();
    }
}

/// The seat offset the attached player's pose is laid from, drawn between the same steps
/// as the pose's bones (`codemod_motion`), so the two cannot shake against each other.
#[derive(Default)]
pub(crate) struct SeatTrack {
    at: Option<(HandleToken, Vec3)>,
    offset: TickTrack<PoseSample>,
}

impl SeatTrack {
    pub(crate) fn draw(&mut self, token: HandleToken, feet: [f32; 3], offset: Vec3, clock: Option<(TickClock, u64)>) -> Vec3 {
        let feet = Vec3::from_array(feet);
        // The bones forget their steps on the same jump.
        if self.at.replace((token, feet)).is_none_or(|(old, at)| old != token || at.distance(feet) > TELEPORT_UNITS) {
            self.offset.reset();
        }
        let Some((clock, stamp)) = clock else {
            self.offset.reset();
            return offset;
        };
        self.offset.write(PoseSample(Transform::from_translation(offset)));
        self.offset.commit(stamp);
        self.offset.sample(clock.render_time(), MAX_EXTRAPOLATE_TICKS).map_or(offset, |p| p.0.translation)
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct RigScene<'w, 's> {
    body: Option<Res<'w, crate::player_body::PlayerBody>>,
    player: Option<ResMut<'w, nvf_play::player::Player>>,
    hooks: Option<Res<'w, nvf_play::codemod_p2b::Phase2bEventQueue>>,
    seat: Local<'s, SeatTrack>,
    claims: Option<Res<'w, nvf_play::codemod_p4a::Phase4aBridge>>,
    frame: Option<Res<'w, bevy::diagnostic::FrameCount>>,
    had_colliders: Local<'s, bool>,
    scene: Option<Res<'w, nvf_play::codemod_p3b::Phase3bBridge>>,
    phys: Option<ResMut<'w, nvf_play::phys::PhysState>>,
    faces: Query<'w, 's, &'static mut bevy::mesh::morph::MeshMorphWeights>,
    morph_parents: Query<'w, 's, &'static mut Visibility>,
}

#[derive(Default)]
struct InterpTrace {
    on: Option<bool>,
    baseline: bool,
    last_tick: Option<u64>,
}

impl InterpTrace {
    fn begin_frame(&mut self, clock: Option<TickClock>) -> Option<(TickClock, u64)> {
        let clock = clock?;
        if self.on.is_none() {
            self.baseline = std::env::var_os("NVF_INTERP_BASELINE").is_some_and(|v| v == "1");
        }
        if !*self.on.get_or_insert_with(|| {
            std::env::var_os("NVF_INTERP_TRACE").is_some_and(|v| v == "1")
        }) {
            return None;
        }
        let last = self.last_tick.replace(clock.tick).unwrap_or(clock.tick);
        Some((clock, clock.tick.saturating_sub(last)))
    }
}

type JointMap = BTreeMap<usize, Transform>;

/// Use a solved chain joint in preference to a sparse procedural override.
fn trace_pose(
    rig: &LiveSkinnedRig, drawn: Transform, clock: TickClock, steps: u64, frame: u32,
    node: Option<usize>, poses: (&JointMap, &JointMap),
) {
    let n = nvf_play::space::to_game(rig.root_transform.translation);
    let d = nvf_play::space::to_game(drawn.translation);
    let mut joint = String::new();
    if let Some(node) = node.or_else(|| rig.joint_overrides.keys().next().copied()) {
        if let (Some(newest), Some(shown)) = (poses.0.get(&node), poses.1.get(&node)) {
            let angle = |q: Quat| (2.0 * Vec3::new(q.x, q.y, q.z).length().atan2(q.w.abs())).to_degrees();
            joint = format!(" joint={node} newest_deg={} drawn_deg={}", angle(newest.rotation), angle(shown.rotation));
        }
    }
    info!("interp-trace steps={steps} frame={frame} tick={} alpha={:.5} newest={} {} drawn={} {} rig={:?}{joint}",
        clock.tick, clock.alpha, n[0], n[1], d[0], d[1], rig.root);
}

#[allow(clippy::too_many_arguments)]
fn advance_skinned_rigs_and_springs(
    time: Res<Time>,
    bridge: Option<Res<Phase3eBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    mut pushes: MessageReader<ActorPush>,
    mut runtime: ResMut<AnimIkRuntime>,
    mut transforms: Query<&mut Transform>,
    seats: Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>,
    RigScene { scene, mut phys, mut faces, mut morph_parents, mut had_colliders, frame, body, mut player, hooks, mut seat, claims }: RigScene,
    mut trace: Local<InterpTrace>,
) {
    let dt = time.delta_secs();
    let Some(bridge) = bridge else {
        if let Some(phys) = phys.as_deref_mut().filter(|p| p.world.has_local_rig_colliders()) {
            phys.world.sync_local_rig_colliders([]);
        }
        return;
    };

    // 1. Advance active ragdoll springs from combat ActorPush events + configured layers.
    let ragdoll_layers = bridge.active_ragdoll_layers();
    if !ragdoll_layers.is_empty() {
        let push_events: Vec<ActorPush> = pushes.read().cloned().collect();
        for ev in &push_events {
            for layer in &ragdoll_layers {
                let resolved = p2c
                    .as_deref()
                    .map_or(layer.spec.actor, |b| b.resolve_world_ref(layer.spec.actor));
                if resolved == ev.form_id {
                    runtime
                        .springs
                        .entry((resolved, layer.spec.bone_group))
                        .or_default()
                        .apply_impulse(Vec3::from_array(ev.dv), 0.75);
                }
            }
        }
        // Step every active spring using the highest-precedence layer's stiffness/damping.
        let mut params_by_key: HashMap<(u32, RagdollBoneGroup), (f32, f32, f32)> = HashMap::new();
        for layer in &ragdoll_layers {
            let resolved = p2c
                .as_deref()
                .map_or(layer.spec.actor, |b| b.resolve_world_ref(layer.spec.actor));
            params_by_key.insert(
                (resolved, layer.spec.bone_group),
                (
                    layer.spec.stiffness,
                    layer.spec.damping,
                    layer.spec.max_angle_deg,
                ),
            );
        }
        for (key, spring) in &mut runtime.springs {
            if let Some(&(stiffness, damping, max_angle_deg)) = params_by_key.get(key) {
                spring.step(dt, stiffness, damping, max_angle_deg);
            } else {
                spring.step(dt, 40.0, 8.0, 45.0);
            }
        }
        runtime.springs.retain(|_, s| !s.is_at_rest());
    } else {
        // Drain pushes so reader stays current.
        let _ = pushes.read().count();
        runtime.springs.clear();
    }

    let seats = seats.as_deref();
    let solid = seats.is_some_and(|b| b.colliders_active());
    let reconcile = solid || *had_colliders;
    let local = seats.is_some_and(|b| b.local_colliders_active());
    let reconcile_local = local || phys.as_deref().is_some_and(|p| p.world.has_local_rig_colliders());
    if runtime.rigs.is_empty() && !reconcile && !reconcile_local { return; }
    let walking = seats.filter(|b| b.walking_active());
    let sample = seats.filter(|b| solid || local || b.attachments_active());
    if let Some(b) = seats.filter(|_| solid || local) { b.begin_rig_frame(); }

    // 2. Advance skinned rig clip blend trees and evaluate Rig-targeted IK in the same frame.
    let clock = phys.as_deref().map(|p| p.draw_clock());
    let step = phys.as_deref().map_or(dt, |p| p.world.params.dt);
    let tracing = trace.begin_frame(clock);
    let ik_layers = bridge.active_ik_layers();
    for ((owner, token), rig) in &mut runtime.rigs {
        rig.tracks.ik.retain(|name, _| ik_layers.iter().any(|layer| {
            layer.owner == *owner && layer.spec.subject == IkSubject::Rig(*token) && layer.layer == *name
        }));
        if let Some(scene) = scene.as_deref() {
            let old = nvf_play::space::to_game(rig.root_transform.translation);
            let pos = scene.advance_rig(owner, *token, old, dt, phys.as_deref_mut());
            if pos != old {
                rig.root_transform.translation = nvf_play::space::to_bevy(pos);
                rig.tracks.root.reset();
                rig.tracks.last_root = None;
            }
        }
        for layer in &mut rig.active_clips {
            let dur = rig
                .animations
                .get(layer.clip_index)
                .map_or(0.0, |a| a.duration);
            if dur > 1e-5 {
                layer.time = layer.clock.advance(clock, step * layer.speed, dt * layer.speed, dur, layer.looping);
            }
            if layer.blend_rate.is_finite() {
                let delta = layer.blend_rate * dt;
                if layer.current_weight < layer.target_weight {
                    layer.current_weight = (layer.current_weight + delta).min(layer.target_weight);
                } else if layer.current_weight > layer.target_weight {
                    layer.current_weight = (layer.current_weight - delta).max(layer.target_weight);
                }
            } else {
                layer.current_weight = layer.target_weight;
            }
        }
        rig.active_clips
            .retain(|c| !(c.stopping && c.current_weight <= 1e-4));

        for binding in &rig.morphs {
            let Ok(mut weights) = faces.get_mut(binding.entity) else {
                continue;
            };
            let bevy::mesh::morph::MeshMorphWeights::Value { weights } = &mut *weights else {
                continue;
            };
            weights.copy_from_slice(&binding.spec.defaults);
            for layer in &rig.active_clips {
                let Some(clip) = rig.animations.get(layer.clip_index) else {
                    continue;
                };
                for ch in clip
                    .channels
                    .iter()
                    .filter(|ch| ch.target_node == binding.node)
                {
                    blend_morph_channel(weights, ch, layer.time, layer.current_weight);
                }
            }
            if let Some(scene) = scene.as_deref() {
                scene.mix_face(owner, *token, &binding.spec.names, weights);
            }
            if let Some(parent) = binding.visibility_parent {
                if let Ok(mut vis) = morph_parents.get_mut(parent) {
                    vis.set_if_neq(crate::codemod_gltf::morph_visibility(weights));
                }
            }
        }
        let drawn = drawn_root(rig, clock);
        if let Some((b, p)) = walking.zip(player.as_deref_mut()) {
            let pose = |t: Transform| {
                let basis = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
                (nvf_play::space::to_game(t.translation), (basis * t.rotation * basis.conjugate()).to_array(), t.scale.x)
            };
            let old = Vec3::from_array(p.feet);
            let heading = p.heading;
            if b.draw_walk(owner, *token, pose(rig.root_transform), pose(drawn), clock.map_or(1., |c| c.alpha), p) {
                let turn = Quat::from_rotation_z(heading - p.heading);
                let feet = Vec3::from_array(p.feet);
                if let Some(eye) = p.body_eye.as_mut() { *eye = (feet + turn * (Vec3::from_array(*eye) - old)).to_array(); }
                if let Some(view) = p.body_view.as_mut() { *view = turn * *view; }
                if let Some(root) = body.as_deref().and_then(crate::player_body::PlayerBody::third_person_root) {
                    if let Ok(mut tf) = transforms.get_mut(root) {
                        tf.translation = feet + turn * (tf.translation - old);
                        tf.rotation = turn * tf.rotation;
                    }
                }
            }
        }
        // Gameplay sockets and colliders must never follow predicted visual targets.
        let evaluate = |root, at, authoritative| {
            let mut poses = evaluate_rig_blend_tree(rig, at, authoritative);
            for ik in &ik_layers {
                if ik.owner == *owner && ik.spec.subject == IkSubject::Rig(*token) {
                    apply_ik_to_rig(rig, root, at, ik, &mut poses);
                }
            }
            poses
        };
        let latest = (sample.is_some() || tracing.is_some()).then(|| evaluate(rig.root_transform, None, true));
        // Diagnostic A/B: keep root and camera identical, draw the held limb inputs.
        let local_poses = if tracing.is_some() && trace.baseline {
            evaluate(rig.root_transform, None, false)
        } else {
            evaluate(drawn, clock, false)
        };
        if let (Some((clock, steps)), Some(newest)) = (tracing, latest.as_ref()) {
            let node = ik_layers.iter()
                .filter(|ik| ik.owner == *owner && ik.spec.subject == IkSubject::Rig(*token) && ik.spec.weight > 0.0)
                .filter_map(|ik| {
                    let bones = &ik.spec.chain_bones;
                    let name = if bones.is_empty() {
                        *default_limb_bones(ik.spec.limb).first()?
                    } else {
                        bones.first()?.as_str()
                    };
                    rig.find_node_index(name)
                }).min();
            trace_pose(rig, drawn, clock, steps, frame.as_deref().map_or(0, |f| f.0), node, (newest, &local_poses));
        }
        if let Ok(mut root_tf) = transforms.get_mut(rig.root) {
            root_tf.set_if_neq(drawn);
        }

        let has_shapes = if let (Some(seats), Some(latest_poses)) = (sample, latest.as_ref()) {
            let inverted = (rig.root_transform.rotation * Vec3::Y).y < 0.;
            let socket = |bone: Option<&str>, root: Transform, poses: &BTreeMap<usize, Transform>| {
                let tf = match bone {
                    Some(name) => compute_rig_node_world(rig, root, poses, rig.find_node_index(name)?),
                    None => root,
                };
                let basis = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
                let rot = (basis * tf.rotation * basis.conjugate()).normalize();
                Some((nvf_play::space::to_game(tf.translation), rot.to_array()))
            };
            // BodySet placed the body at the controller before scripts. Apply only
            // the socket displacement to its game-space draw transform.
            if seats.attachments_active() {
                if let (Some(root), Some(player)) = (
                    body.as_deref().and_then(crate::player_body::PlayerBody::third_person_root),
                    player.as_deref(),
                ) {
                    // A pose drawn as written is laid from where the feet stand: blending the
                    // offset alone would move the whole rider on a long or short frame. No clock
                    // also forgets the steps kept, as the pose's bones do, so both start over together.
                    let as_written = claims.as_deref().is_some_and(|c| c.actor_drawn_as_written(nvf_play::codemod_p4a::PLAYER));
                    let stamp = clock.filter(|_| !as_written)
                        .map(|c| (c, hooks.as_deref().map_or(c.tick, |q| q.write_tick(c.tick))));
                    let pos = seats.drawn_player_seat(
                        owner,
                        *token,
                        player.feet,
                        |bone| socket(bone, drawn, &local_poses),
                        |offset| {
                            let drawn = seat.draw(*token, player.feet, offset, stamp);
                            if tracing.is_some() {
                                info!("interp-trace seat stood={offset} drawn={drawn} as_written={as_written}");
                            }
                            drawn
                        },
                    );
                    if let (Some(pos), Ok(mut tf)) = (pos, transforms.get_mut(root)) {
                        tf.translation += Vec3::from_array(pos) - Vec3::from_array(player.feet);
                    }
                }
            }
            seats.sample_attachment_rig(owner, *token, inverted, |bone| socket(bone, rig.root_transform, latest_poses))
        } else {
            false
        };
        if reconcile {
            if let (Some(id), Some(phys)) = (rig.vats_ref_id, phys.as_deref_mut()) {
                phys.world.set_rig_target(id, has_shapes);
            }
        }
        for (node_idx, tf) in local_poses {
            if let Some(&ent) = rig.node_entities.get(&node_idx) {
                if let Ok(mut cur) = transforms.get_mut(ent) {
                    cur.set_if_neq(tf);
                }
            }
        }
    }
    // Reconcile once more on last release, including when no rigs remain.
    if reconcile_local {
        if let Some(phys) = phys.as_deref_mut() {
            match seats.filter(|_| local) {
                Some(b) => b.sync_local_rig_colliders(&mut phys.world),
                None => phys.world.sync_local_rig_colliders([]),
            }
        }
    }
    if reconcile {
        if let Some(mut phys) = phys {
            if let Some(b) = seats {
                b.sync_rig_colliders(&mut phys.world);
            } else {
                phys.world.sync_rig_colliders([]);
            }
            *had_colliders = solid;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_anim_ik_actors(
    bridge: Option<Res<Phase3eBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    mut runtime: ResMut<AnimIkRuntime>,
    rigs: LivingActorRigQuery,
    player: Option<Res<PlayerBody>>,
    skeletons: Query<(), (With<LiveSkeleton>, Without<Corpse>)>,
    mut overrides: ResMut<BoneOverrides>,
) {
    let retired = std::mem::take(&mut runtime.retired_override_mods);
    for retired_mod in retired {
        overrides.clear_mod(&retired_mod);
        runtime.active_override_mods.remove(&retired_mod);
    }

    let Some(bridge) = bridge else {
        return;
    };
    if !bridge.has_active_layers() {
        for mod_key in runtime.active_override_mods.drain() {
            overrides.clear_mod(&mod_key);
        }
        runtime.tracked_actors.clear();
        return;
    }

    let mut needed_actors = HashSet::new();
    for layer in bridge.active_ik_layers() {
        if let IkSubject::Actor(actor_ref) = layer.spec.subject {
            if world_ref(actor_ref, p2c.as_deref()) != PLAYER_REF {
                continue;
            }
            if let Some(root) = resolve_actor_entity(
                actor_ref,
                p2c.as_deref(),
                &rigs,
                player.as_deref(),
                &skeletons,
            ) {
                needed_actors.insert(root);
            }
        }
    }
    for layer in bridge.active_ragdoll_layers() {
        if world_ref(layer.spec.actor, p2c.as_deref()) != PLAYER_REF {
            continue;
        }
        if let Some(root) = resolve_actor_entity(
            layer.spec.actor,
            p2c.as_deref(),
            &rigs,
            player.as_deref(),
            &skeletons,
        ) {
            needed_actors.insert(root);
        }
    }

    for &root in &needed_actors {
        overrides.track_actor(root);
    }
    runtime.tracked_actors = needed_actors;
}

/// A point held on a rig, moved from where the rig was written to where this frame draws it.
/// Between two steps the two differ, by another amount every frame.
fn carried(written: Transform, drawn: Transform, point: Vec3) -> Vec3 {
    drawn.translation + drawn.rotation * (written.rotation.inverse() * (point - written.translation))
}

/// The layers on the player's own body. Everyone else's are laid by [`drawn`].
#[allow(clippy::too_many_arguments)]
fn apply_anim_ik_actor_overrides(
    bridge: Option<Res<Phase3eBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    mut runtime: ResMut<AnimIkRuntime>,
    rigs: LivingActorRigQuery,
    player: Option<Res<PlayerBody>>,
    live_skels: Query<&LiveSkeleton, Without<Corpse>>,
    skeletons_flag: Query<(), (With<LiveSkeleton>, Without<Corpse>)>,
    mut overrides: ResMut<BoneOverrides>,
    seats: Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>,
    roots: Query<&Transform>,
) {
    let Some(bridge) = bridge else {
        return;
    };
    let ik_layers = bridge.active_ik_layers();
    let ragdoll_layers = bridge.active_ragdoll_layers();

    // Clear previous frame's anim_ik overrides so removed layers revert 100% cleanly.
    for mod_key in runtime.active_override_mods.drain() {
        overrides.clear_mod(&mod_key);
    }

    if ik_layers.is_empty() && ragdoll_layers.is_empty() {
        return;
    }

    // Frame-local staging map so overlapping same-mod IK and active ragdoll layers
    // compose cleanly on shared bones instead of clobbering each other.
    let mut staged: HashMap<(String, Entity, u32), Transform> = HashMap::new();

    // 1. Apply actor-targeted procedural IK layers.
    for layer in &ik_layers {
        let IkSubject::Actor(actor_ref) = layer.spec.subject else {
            continue;
        };
        let weight = layer.spec.weight.clamp(0.0, 1.0);
        if world_ref(actor_ref, p2c.as_deref()) != PLAYER_REF || weight <= 1e-5 {
            continue;
        }
        let Some(root) = resolve_actor_entity(
            actor_ref,
            p2c.as_deref(),
            &rigs,
            player.as_deref(),
            &skeletons_flag,
        ) else {
            runtime.tell_unapplied(layer, PLAYER_REF, NO_BODY);
            continue;
        };
        let Ok(skel) = live_skels.get(root) else {
            continue;
        };
        let Some(bone_indices) = chain_bones(skel, &layer.spec) else {
            runtime.tell_unapplied(layer, PLAYER_REF, NO_BONES);
            continue;
        };
        let world: Option<Vec<Transform>> = bone_indices.iter().map(|&i| overrides.world_transform(root, i)).collect();
        let locals: Option<Vec<Transform>> = bone_indices.iter().map(|&i| overrides.local_transform(root, i)).collect();
        let Some((world, locals)) = world.zip(locals) else {
            runtime.tell_unapplied(layer, PLAYER_REF, NO_PLACE);
            continue;
        };
        let mod_key = format!("{ANIM_IK_OVERRIDE_PREFIX}{}", layer.owner.mod_id);
        runtime.active_override_mods.insert(mod_key.clone());

        let ride = runtime.rider_frame(seats.as_deref(), PLAYER_REF, &layer.owner, |e| roots.get(e).ok().copied());
        let turns = chain_turns(&layer.spec, &world, &locals, ride);
        for ((&bone_idx, &base), by) in bone_indices.iter().zip(&locals).zip(turns) {
            let key = (mod_key.clone(), root, bone_idx);
            let mut local_tf = staged.get(&key).copied().unwrap_or(base);
            local_tf.rotation = turned(local_tf.rotation, by, weight);
            staged.insert(key, local_tf);
            overrides.set_local_override(&mod_key, 1000, root, bone_idx, local_tf);
        }
    }

    // 2. Apply active physics-blended ragdoll deflections on living actors.
    for layer in &ragdoll_layers {
        let resolved = p2c
            .as_deref()
            .map_or(layer.spec.actor, |b| b.resolve_world_ref(layer.spec.actor));
        if resolved != PLAYER_REF {
            continue;
        }
        let Some(spring) = runtime.springs.get(&(resolved, layer.spec.bone_group)) else {
            continue;
        };
        if spring.is_at_rest() {
            continue;
        }
        let Some(root) = resolve_actor_entity(
            layer.spec.actor,
            p2c.as_deref(),
            &rigs,
            player.as_deref(),
            &skeletons_flag,
        ) else {
            continue;
        };
        let Ok(skel) = live_skels.get(root) else {
            continue;
        };
        let deflection = spring.deflection_quat();
        let mod_key = format!("{ANIM_IK_OVERRIDE_PREFIX}{}", layer.owner.mod_id);
        runtime.active_override_mods.insert(mod_key.clone());

        for &(bone_name, bone_share) in ragdoll_group_bones(layer.spec.bone_group) {
            let Some(bone_idx) = find_live_bone_index(skel, bone_name) else {
                continue;
            };
            let key = (mod_key.clone(), root, bone_idx);
            let Some(mut local_tf) = staged
                .get(&key)
                .copied()
                .or_else(|| overrides.local_transform(root, bone_idx))
            else {
                continue;
            };
            let w = (layer.spec.blend_weight * bone_share).clamp(0.0, 1.0);
            if w <= 1e-5 {
                continue;
            }
            let target_rot = (deflection * local_tf.rotation).normalize();
            local_tf.rotation = local_tf.rotation.slerp(target_rot, w).normalize();
            staged.insert(key, local_tf);
            overrides.set_local_override(&mod_key, 1100, root, bone_idx, local_tf);
        }
    }
}

/// Bones are read off a body that lies as a ragdoll too: the physics moves the same skeleton.
fn sample_actor_bones(
    bridge: Option<Res<Phase3eBridge>>,
    p2c: Option<Res<Phase2cBridge>>,
    rigs: ActorRigQuery,
    player: Option<Res<PlayerBody>>,
    live: Query<&LiveSkeleton>,
    globals: Query<&GlobalTransform>,
) {
    let Some(bridge) = bridge else { return };
    bridge.sample_actor_bones(|actor, name| {
        let actor = p2c.as_deref().map_or(actor, |b| b.resolve_world_ref(actor));
        let root = if actor == PLAYER_REF {
            player.as_deref()?.third_person_root()?
        } else {
            rigs.iter().find(|(_, rig)| rig.reference == actor)?.0
        };
        let skel = live.get(root).ok()?;
        let bone = skel.get(find_live_bone_index(skel, name)?)?;
        let global = globals.get(bone.entity).ok()?;
        let (scale, rotation, pos) = global.to_scale_rotation_translation();
        if !scale.is_finite() || !rotation.is_finite() || !pos.is_finite() {
            return None;
        }
        // Keep the NIF bone's local axes. Only change the world basis.
        let rot = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2) * rotation;
        Some(fnv_codemod::phase3e::BonePose {
            pos: nvf_play::space::to_game(pos),
            rot: rot.to_array(),
        })
    });
}

fn find_live_bone_index(skel: &LiveSkeleton, name: &str) -> Option<u32> {
    skel.bones()
        .find(|(_, b)| b.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .map(|(idx, _)| idx)
}

/// Synthetic physics collider ID window for joint-bound `anim-ik-v04` rig hit proxies.
const RIG_PROXY_COLLIDER_BASE: u32 = 0xFE7F_FC00;
const RIG_PROXY_COLLIDER_COUNT: u32 = 512;

struct RigNavLocomotion {
    owner_mod: String,
    owner_gen: fnv_codemod::modifiers::InstanceGeneration,
    goal: [f32; 3],
    speed: f32,
    max_replans: u32,
    replans_used: u32,
    nav_generation: usize,
    waypoints: Vec<[f32; 3]>,
    waypoint_idx: usize,
}

struct LiveRigProxy {
    owner_mod: String,
    owner_gen: fnv_codemod::modifiers::InstanceGeneration,
    rig: HandleToken,
    spec: fnv_codemod::phase4c_world::RigProxySpec,
    collider_id: u32,
    vats_part_registered: bool,
}

#[derive(Resource, Default)]
struct AnimIkV04Runtime {
    locomotion: BTreeMap<HandleToken, RigNavLocomotion>,
    proxies: BTreeMap<HandleToken, LiveRigProxy>,
    next_proxy_collider: u32,
}

impl AnimIkV04Runtime {
    fn alloc_proxy_collider(&mut self) -> u32 {
        let id = RIG_PROXY_COLLIDER_BASE + (self.next_proxy_collider % RIG_PROXY_COLLIDER_COUNT);
        self.next_proxy_collider = self.next_proxy_collider.wrapping_add(1);
        id
    }
}

fn rig_proxy_collider_mesh(
    center: [f32; 3],
    spec: &fnv_codemod::phase4c_world::RigProxySpec,
) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let [cx, cy, cz] = center;
    let (hx, hy, hz) = match spec.shape {
        fnv_codemod::phase4c_world::ProxyShape::BoxShape => (
            spec.half_extents[0].max(1.0),
            spec.half_extents[1].max(1.0),
            spec.half_extents[2].max(1.0),
        ),
        fnv_codemod::phase4c_world::ProxyShape::CapsuleShape => {
            let r = spec.radius.max(1.0);
            (r, r, (spec.half_height + r).max(1.0))
        }
    };
    let verts = vec![
        [cx - hx, cy - hy, cz - hz],
        [cx + hx, cy - hy, cz - hz],
        [cx + hx, cy + hy, cz - hz],
        [cx - hx, cy + hy, cz - hz],
        [cx - hx, cy - hy, cz + hz],
        [cx + hx, cy - hy, cz + hz],
        [cx + hx, cy + hy, cz + hz],
        [cx - hx, cy + hy, cz + hz],
    ];
    let indices = vec![
        [0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6],
        [0, 5, 1], [0, 4, 5], [2, 7, 3], [2, 6, 7],
        [0, 3, 7], [0, 7, 4], [1, 5, 6], [1, 6, 2],
    ];
    (verts, indices)
}

fn plan_rig_waypoints(
    nav: Option<&crate::nav::NavState>,
    location: Option<&nvf_play::Location>,
    from: [f32; 3],
    goal: [f32; 3],
) -> Vec<[f32; 3]> {
    if let (Some(nav), Some(loc)) = (nav, location) {
        let space = match loc.interior {
            Some(cell) => fnv_nav::Space::Interior(cell),
            None => fnv_nav::Space::World(loc.world),
        };
        if let Ok(pts) = nav.find_navmesh_path(space, from, goal) {
            if !pts.is_empty() {
                return pts;
            }
        }
    }
    vec![goal]
}

fn remove_live_rig_proxy(
    token: HandleToken,
    v04: &mut AnimIkV04Runtime,
    phys: Option<&mut nvf_play::phys::PhysState>,
    p4b: Option<&nvf_play::codemod_p4b::Phase4bBridge>,
) {
    if let Some(old) = v04.proxies.remove(&token) {
        if let Some(p) = phys {
            p.world.remove_ref(old.collider_id);
        }
        if old.vats_part_registered {
            if let Some(b) = p4b {
                use fnv_codemod::phase4b::{Phase4bCommand, Phase4bHost};
                let _ = b.execute(Phase4bCommand::UnregisterVatsPart {
                    owner: OwnerScope::new(
                        fnv_codemod::modifiers::SessionEpoch::FIRST,
                        old.owner_mod,
                        old.owner_gen,
                        fnv_codemod::modifiers::TierKind::Gameplay,
                    ),
                    token,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn drive_anim_ik_v04(
    time: Res<Time>,
    p4c: Option<Res<nvf_play::codemod_p4c_world::Phase4cWorldBridge>>,
    p4b: Option<Res<nvf_play::codemod_p4b::Phase4bBridge>>,
    nav: Option<Res<crate::nav::NavState>>,
    location: Option<Res<nvf_play::Location>>,
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut runtime: ResMut<AnimIkRuntime>,
    mut v04: ResMut<AnimIkV04Runtime>,
    mut transforms: Query<&mut Transform>,
    global_transforms: Query<&GlobalTransform>,
) {
    let Some(p4c) = p4c else { return };
    let nav_gen = nav
        .as_deref()
        .map_or(0, |n| std::sync::Arc::as_ptr(&n.graph) as usize);

    // 1. Drain queued `AnimV04EngineOp`s.
    for op in p4c.drain_anim_ops() {
        match op {
            nvf_play::codemod_p4c_world::AnimV04EngineOp::MoveRigToNavmesh {
                owner,
                rig,
                goal,
                speed,
                max_replans,
            } => {
                let from = runtime
                    .rigs
                    .iter()
                    .find(|((_, t), _)| *t == rig)
                    .map(|(_, r)| nvf_play::space::to_game(r.root_transform.translation))
                    .unwrap_or(goal);
                let waypoints = plan_rig_waypoints(nav.as_deref(), location.as_deref(), from, goal);
                v04.locomotion.insert(
                    rig,
                    RigNavLocomotion {
                        owner_mod: owner.mod_id.to_string(),
                        owner_gen: owner.generation,
                        goal,
                        speed,
                        max_replans,
                        replans_used: 0,
                        nav_generation: nav_gen,
                        waypoints,
                        waypoint_idx: 0,
                    },
                );
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::StopRigLocomotion { rig, .. } => {
                v04.locomotion.remove(&rig);
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::AttachRigProxy {
                owner,
                rig,
                token,
                spec,
            } => {
                remove_live_rig_proxy(token, &mut v04, phys.as_deref_mut(), p4b.as_deref());
                let collider_id = v04.alloc_proxy_collider();
                let mut vats_part_registered = false;
                if spec.vats_part {
                    if let Some(b) = p4b.as_deref() {
                        use fnv_codemod::phase4b::{
                            Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget,
                        };
                        let hit_radius = match spec.shape {
                            fnv_codemod::phase4c_world::ProxyShape::BoxShape => spec.half_extents
                                [0]
                                .max(spec.half_extents[1])
                                .max(spec.half_extents[2])
                                .clamp(2.0, 256.0),
                            fnv_codemod::phase4c_world::ProxyShape::CapsuleShape => {
                                (spec.radius + spec.half_height).clamp(2.0, 256.0)
                            }
                        };
                        if b.execute(Phase4bCommand::RegisterVatsPart {
                            owner: owner.clone(),
                            token,
                            target: VatsTarget::Rig(rig),
                            spec: VatsPartSpec {
                                part_id: spec.part_id.clone(),
                                display_name: spec.display_name.clone(),
                                bone_or_node: spec.joint.clone(),
                                local_offset: spec.local_offset,
                                hit_radius,
                                hit_chance_mod: spec.hit_chance_mod,
                                damage_mult: spec.damage_mult,
                                max_hp: spec.max_hp,
                                destructible: true,
                            },
                        })
                        .is_ok()
                        {
                            vats_part_registered = true;
                        }
                    }
                }
                v04.proxies.insert(
                    token,
                    LiveRigProxy {
                        owner_mod: owner.mod_id.to_string(),
                        owner_gen: owner.generation,
                        rig,
                        spec,
                        collider_id,
                        vats_part_registered,
                    },
                );
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::RemoveRigProxy { token } => {
                remove_live_rig_proxy(token, &mut v04, phys.as_deref_mut(), p4b.as_deref());
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::RemoveRig { rig } => {
                v04.locomotion.remove(&rig);
                let matching: Vec<_> = v04
                    .proxies
                    .iter()
                    .filter_map(|(&t, p)| (p.rig == rig).then_some(t))
                    .collect();
                for t in matching {
                    remove_live_rig_proxy(t, &mut v04, phys.as_deref_mut(), p4b.as_deref());
                }
            }
            nvf_play::codemod_p4c_world::AnimV04EngineOp::RetireOwner { mod_id, owner_gen } => {
                v04.locomotion
                    .retain(|_, l| !(l.owner_mod == mod_id && l.owner_gen == owner_gen));
                let matching: Vec<_> = v04
                    .proxies
                    .iter()
                    .filter_map(|(&t, p)| {
                        (p.owner_mod == mod_id && p.owner_gen == owner_gen).then_some(t)
                    })
                    .collect();
                for t in matching {
                    remove_live_rig_proxy(t, &mut v04, phys.as_deref_mut(), p4b.as_deref());
                }
            }
        }
    }

    // 2. Step generation-tagged navmesh locomotion on live rigs.
    let dt = time.delta_secs().min(0.1);
    let mut finished_rigs = Vec::new();
    for (&rig_tok, loco) in &mut v04.locomotion {
        let Some((_, rig)) = runtime.rigs.iter_mut().find(|((_, t), _)| *t == rig_tok) else {
            finished_rigs.push(rig_tok);
            continue;
        };
        let cur_game = nvf_play::space::to_game(rig.root_transform.translation);
        if nav_gen != 0 && loco.nav_generation != nav_gen && loco.replans_used < loco.max_replans {
            loco.nav_generation = nav_gen;
            loco.replans_used += 1;
            loco.waypoints =
                plan_rig_waypoints(nav.as_deref(), location.as_deref(), cur_game, loco.goal);
            loco.waypoint_idx = 0;
        }
        let Some(&target_game) = loco.waypoints.get(loco.waypoint_idx) else {
            finished_rigs.push(rig_tok);
            continue;
        };
        let dx = target_game[0] - cur_game[0];
        let dy = target_game[1] - cur_game[1];
        let dz = target_game[2] - cur_game[2];
        let dist = (dx * dx + dy * dy + dz * dz).sqrt();
        let step = loco.speed * dt;
        let next_game = if dist <= step.max(4.0) {
            loco.waypoint_idx += 1;
            if loco.waypoint_idx >= loco.waypoints.len() {
                finished_rigs.push(rig_tok);
            }
            target_game
        } else {
            let inv = step / dist;
            [cur_game[0] + dx * inv, cur_game[1] + dy * inv, cur_game[2] + dz * inv]
        };
        rig.root_transform.translation = nvf_play::space::to_bevy(next_game);
        if dx * dx + dy * dy > 1e-4 {
            let yaw = dx.atan2(dy);
            rig.root_transform.rotation = Quat::from_rotation_y(-yaw);
        }
        if let Ok(mut tf) = transforms.get_mut(rig.root) {
            *tf = rig.root_transform;
        }
        if let Some(ref_id) = rig.vats_ref_id {
            if let Some(p) = phys.as_deref_mut() {
                let q = rig.root_transform.rotation;
                // The same turn about the game's axes (its z is the renderer's y).
                let rot = [q.x, -q.z, q.y, q.w];
                place_rig_box(&mut p.world, ref_id, next_game, rot, rig.root_transform.scale.x, rig.bounds, rig.hit_material);
            }
        }
    }
    for rig_tok in finished_rigs {
        v04.locomotion.remove(&rig_tok);
    }

    // 3. Sync joint-bound rig hit proxies to joint transforms + PhysWorld colliders.
    for (&tok, proxy) in &v04.proxies {
        let Some((_, rig)) = runtime.rigs.iter().find(|((_, t), _)| *t == proxy.rig) else {
            continue;
        };
        let joint_bevy = rig
            .find_node_index(&proxy.spec.joint)
            .and_then(|idx| rig.node_entities.get(&idx).copied())
            .and_then(|e| global_transforms.get(e).ok())
            .map(|gt| gt.translation())
            .unwrap_or(rig.root_transform.translation);
        let joint_game = nvf_play::space::to_game(joint_bevy);
        let world_center = [
            joint_game[0] + proxy.spec.local_offset[0],
            joint_game[1] + proxy.spec.local_offset[1],
            joint_game[2] + proxy.spec.local_offset[2],
        ];
        p4c.update_rig_proxy_world_center(tok, world_center);
        if let Some(p) = phys.as_deref_mut() {
            let (verts, tris) = rig_proxy_collider_mesh(world_center, &proxy.spec);
            p.world.remove_ref(proxy.collider_id);
            p.world.add_static_trimesh(proxy.collider_id, &verts, &tris);
            p.world.update_queries();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_riders_target_keeps_its_place_on_the_drawn_rig() {
        let written = Transform::from_xyz(100.0, 20.0, -40.0).with_rotation(Quat::from_rotation_y(0.4));
        let drawn = Transform::from_xyz(108.0, 21.0, -43.0).with_rotation(Quat::from_rotation_y(0.45));
        let grip = Vec3::new(12.0, 30.0, -7.0);
        let point = written.translation + written.rotation * grip;
        let held = drawn.rotation.inverse() * (carried(written, drawn, point) - drawn.translation);
        assert!(held.abs_diff_eq(grip, 1e-4), "{held}");
        assert!(carried(written, written, point).abs_diff_eq(point, 1e-4));
    }

    #[test]
    fn fast_circular_foot_path_preserves_radius_between_and_beyond_ticks() {
        let mut track = TickTrack::default();
        let point = |t: f32| Vec3::new(20.0, 30.0, -5.0)
            + Quat::from_rotation_y(t * 0.9) * Vec3::X * 40.0;
        for tick in 0..3 {
            track.write(IkSample { target: point(tick as f32), pole: None, weight: 1.0 });
            track.commit(tick);
        }
        // The straight chord would lose nearly ten percent at the midpoint.
        for i in 0..=24 {
            let t = 1.0 + f64::from(i) / 8.0;
            let drawn = draw_ik(&track, t).unwrap().target;
            assert!(drawn.distance(point(t as f32)) < 0.01, "{t}: {drawn:?}");
        }
    }

    #[test]
    fn a_quick_joint_step_is_not_carried_on_at_full_pace() {
        let turned = |degrees: f32| JointSample { rotation: Quat::from_rotation_y(degrees.to_radians()), offset: Vec3::ZERO, weight: 1.0 };
        let shown = |poses: [f32; 3], time: f64| {
            let mut track = TickTrack::default();
            for (i, degrees) in poses.into_iter().enumerate() {
                track.write(turned(degrees));
                track.commit(i as u64 + 1);
            }
            draw_joint(&track, time).unwrap().rotation.to_euler(EulerRot::YXZ).0.to_degrees()
        };
        // Still, then 6 degrees in one step: two steps on it is 6 further, not 12.
        assert!((shown([0.0, 0.0, 6.0], 5.0) - 12.0).abs() < 0.01);
        // A steady turn goes on at its pace, a stopped one stays, and between writes nothing changes.
        assert!((shown([0.0, 6.0, 12.0], 5.0) - 24.0).abs() < 0.01);
        assert!((shown([0.0, 6.0, 6.0], 5.0) - 6.0).abs() < 0.01);
        assert!((shown([0.0, 0.0, 6.0], 2.5) - 3.0).abs() < 0.01);
    }

    #[test]
    fn joint_samples_cross_the_short_arc_and_hold_when_writes_stop() {
        let joint = |yaw, x, weight| JointSample::from(RigJointOverride {
            rot_euler_deg: [0.0, yaw, 0.0],
            pos_offset: [x, 0.0, 0.0],
            weight,
        });
        let mut t = TickTrack::default();
        t.write(joint(170.0, 0.0, 0.5));
        t.commit_persistent(4);
        t.write(joint(-170.0, 4.0, 1.0));
        t.commit_persistent(5);
        let mid = t.sample(4.5, MAX_EXTRAPOLATE_TICKS).unwrap();
        assert!((mid.rotation * Vec3::X + Vec3::X).length() < 1e-4);
        assert_eq!(mid.offset.x, 2.0);
        assert_eq!(mid.weight, 0.75);
        t.commit_persistent(6);
        assert_eq!(t.sample(6.5, MAX_EXTRAPOLATE_TICKS).unwrap().offset.x, 4.0);
    }

    #[test]
    fn rig_ik_preserves_substeps_and_resets_on_placement() {
        let mut tracks = RigTracks::default();
        let name = fnv_codemod::modifiers::LayerName::new("reach").unwrap();
        let sample = |x: f32| IkSample {
            target: Vec3::X * x,
            pole: Some(Vec3::Y * x),
            weight: x / 10.0,
        };
        tracks.write_root(Transform::IDENTITY);
        let t = tracks.ik.entry(name.clone()).or_default();
        t.write(sample(2.0));
        t.write(sample(6.0));
        tracks.commit(10);
        let draw = |alpha| {
            let time = TickClock { tick: 10, alpha }.render_time();
            tracks.ik[&name].sample(time, MAX_EXTRAPOLATE_TICKS).unwrap()
        };
        assert_eq!(draw(0.25).target.x, 3.0);
        assert_eq!(draw(0.75).target.x, 5.0);
        assert_eq!(draw(0.5).pole, Some(Vec3::Y * 4.0));
        assert!((draw(0.5).weight - 0.4).abs() < 1e-5);
        tracks.write_root(Transform::from_xyz(2000.0, 0.0, 0.0));
        assert!(tracks.ik.is_empty());
    }

    #[test]
    fn clip_clock_interpolates_across_wrap_in_both_directions() {
        let mut clip = ClipClock::default();
        let mut at = |tick, alpha, step| {
            clip.advance(Some(TickClock { tick, alpha }), step, 0.0, 1.0, true)
        };
        assert_eq!(at(0, 0.0, 0.25), 0.0);
        assert_eq!(at(4, 0.5, 0.25), 0.875);
        assert_eq!(at(4, 0.75, 0.25), 0.9375);
        assert_eq!(at(5, 0.5, -0.25), 0.875);
        assert_eq!(at(6, 0.5, -0.25), 0.625);
    }

    pub(super) fn bare_rig(owner: OwnerScope) -> LiveSkinnedRig {
        LiveSkinnedRig {
            owner,
            root: Entity::PLACEHOLDER,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::new(),
            node_base_transforms: BTreeMap::new(),
            node_parents: BTreeMap::new(),
            named_nodes: BTreeMap::new(),
            animations: Vec::new(),
            active_clips: Vec::new(),
            joint_overrides: BTreeMap::new(),
            morphs: Vec::new(),
            vats_ref_id: None,
            hit_material: None,
            bounds: None,
            tracks: RigTracks::default(),
        }
    }

    #[test]
    fn walker_and_turning_root_share_every_draw_mode_and_write_lag() {
        use nvf_play::codemod_p2d::WalkerSample;
        use fnv_codemod::phase2d::WalkerPose;
        let mut tracks = RigTracks::default();
        let mut walkers = TickTrack::default();
        for tick in 1..=4 {
            let x = tick as f32;
            tracks.write_root(Transform::from_xyz(10. * x, 0., 0.).with_rotation(Quat::from_rotation_y(x * 0.1)));
            tracks.commit(tick);
            walkers.write(WalkerSample(WalkerPose { feet: [x, 0., 0.], yaw: x * 0.2, crouched: tick >= 3, grounded: true }));
            walkers.commit(tick);
        }
        tracks.lag.steps = 1;
        for mode in [RigDrawing::Ahead, RigDrawing::Between, RigDrawing::Written] {
            tracks.drawing = mode;
            for frame in 0..=16 {
                let clock = TickClock { tick: 4, alpha: frame as f32 / 16. };
                let root = tracks.draw(Some(&tracks.root), Some(clock), |t, time| t.sample(time, MAX_EXTRAPOLATE_TICKS))
                    .unwrap_or_else(|| *tracks.root.newest().unwrap()).0;
                let local = tracks.walker(&walkers, clock).unwrap();
                assert!((root.translation.x - local.feet[0] * 10.).abs() < 0.001);
                assert!((local.yaw - local.feet[0] * 0.2).abs() < 0.001);
                assert_eq!(local.crouched, local.feet[0] >= 2.5);
            }
        }
    }

    #[test]
    fn rig_root_is_drawn_between_the_mods_ticks() {
        let owner = OwnerScope::new(
            fnv_codemod::modifiers::SessionEpoch(1),
            "test",
            fnv_codemod::modifiers::InstanceGeneration(1),
            fnv_codemod::modifiers::TierKind::Gameplay,
        );
        let mut rig = bare_rig(owner);
        let at = |x: f32| Transform::from_translation(Vec3::new(x, 0.0, 0.0));
        // No stamped write yet, or no clock: the newest write.
        assert_eq!(drawn_root(&rig, Some(TickClock { tick: 1, alpha: 0.5 })), rig.root_transform);
        for tick in 1..=3u64 {
            rig.root_transform = at(tick as f32 * 30.0);
            rig.tracks.root.write(PoseSample(rig.root_transform));
            rig.tracks.root.commit(tick);
        }
        assert_eq!(drawn_root(&rig, None), at(90.0));
        // At tick 3 the frame draws between steps 2 and 3, as the player does.
        let x = |alpha: f32| drawn_root(&rig, Some(TickClock { tick: 3, alpha })).translation.x;
        assert!((x(0.0) - 60.0).abs() < 1e-3);
        assert!((x(0.5) - 75.0).abs() < 1e-3);
        assert!((x(1.0) - 90.0).abs() < 1e-3);
        // A placement is not smeared across the distance.
        rig.root_transform = at(9000.0);
        rig.tracks.root.write(PoseSample(rig.root_transform));
        rig.tracks.root.commit(4);
        assert_eq!(drawn_root(&rig, Some(TickClock { tick: 4, alpha: 0.3 })).translation.x, 9000.0);
    }

    #[test]
    fn seat_offset_draws_between_the_steps_its_pose_does() {
        let token = HandleToken::new(7).unwrap();
        let at = |x: f32| Vec3::new(x, 0.0, 0.0);
        let clock = |tick: u64, alpha: f32| Some((TickClock { tick, alpha }, tick));
        let mut seat = SeatTrack::default();
        // A steady offset draws as it is, whatever the share of the step.
        for (tick, alpha) in [(1, 0.2), (1, 0.8), (2, 0.4), (3, 0.0)] {
            assert!((seat.draw(token, [0.0; 3], at(5.0), clock(tick, alpha)) - at(5.0)).length() < 1e-4);
        }
        // A moving one draws as far between two steps as a bone written on the same steps.
        let mut bone = TickTrack::default();
        bone.write(PoseSample(Transform::from_translation(at(-5.0))));
        bone.commit(3);
        for (tick, x) in [(4u64, 8.0), (5, 11.0), (6, 9.0)] {
            bone.write(PoseSample(Transform::from_translation(at(-x))));
            bone.commit(tick);
            for alpha in [0.0, 0.3, 0.7, 1.0] {
                let drawn = seat.draw(token, [0.0; 3], at(x), clock(tick, alpha));
                let time = TickClock { tick, alpha }.render_time();
                let held = bone.sample(time, MAX_EXTRAPOLATE_TICKS).unwrap().0.translation;
                // The body stays where the pose puts it: offset and bone cancel out.
                assert!((drawn + held).length() < 1e-3, "tick {tick} alpha {alpha}: {drawn:?} {held:?}");
            }
        }
        // Another mount, or a jump of the feet, starts over.
        let other = HandleToken::new(8).unwrap();
        assert_eq!(seat.draw(other, [0.0; 3], at(40.0), clock(7, 0.1)), at(40.0));
        assert_eq!(seat.draw(other, [9000.0, 0.0, 0.0], at(50.0), clock(8, 0.1)), at(50.0));
        // Drawn as written (no clock): exactly what the feet stand at, however it moved.
        assert_eq!(seat.draw(token, [0.0; 3], at(2.0), None), at(2.0));
        assert_eq!(seat.draw(token, [0.0; 3], at(-7.0), None), at(-7.0));
        // And the first blended draw after has nothing from before to blend with.
        assert!((seat.draw(token, [0.0; 3], at(9.0), clock(20, 0.5)) - at(9.0)).length() < 1e-4);
    }

    #[test]
    fn two_bone_ik_converges_and_preserves_bone_lengths() {
        let root = Vec3::new(0.0, 0.0, 0.0);
        let mid = Vec3::new(0.0, 10.0, 0.0);
        let end = Vec3::new(0.0, 20.0, 0.0);
        let target = Vec3::new(10.0, 10.0, 0.0);
        let pole = Some(Vec3::new(0.0, 10.0, 10.0));

        let (new_mid, new_end) = solve_two_bone_ik(root, mid, end, target, pole);
        assert!(new_mid.is_finite() && new_end.is_finite());
        assert!((new_end - target).length() < 1e-5, "end={new_end:?} target={target:?}");
        assert!(((new_mid - root).length() - 10.0).abs() < 1e-3);
        assert!(((new_end - new_mid).length() - 10.0).abs() < 1e-3);
    }

    #[test]
    fn two_bone_ik_handles_unreachable_and_degenerate_targets_without_nan() {
        let root = Vec3::ZERO;
        let mid = Vec3::new(0.0, 5.0, 0.0);
        let end = Vec3::new(0.0, 10.0, 0.0);

        // Far unreachable target
        let (m1, e1) = solve_two_bone_ik(root, mid, end, Vec3::new(100.0, 0.0, 0.0), None);
        assert!(m1.is_finite() && e1.is_finite());
        assert!(e1.distance(Vec3::X * 10.0) < 2e-4, "end={e1:?}");
        assert!(((m1 - root).length() - 5.0).abs() < 1e-2);
        assert!(((e1 - m1).length() - 5.0).abs() < 1e-2);

        // Coincident target at root
        let (m2, e2) = solve_two_bone_ik(root, mid, end, root, None);
        assert!(m2.is_finite() && e2.is_finite());
    }

    #[test]
    fn fabrik_ik_converges_on_multi_bone_chain_and_preserves_lengths() {
        let chain = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
            Vec3::new(0.0, 15.0, 0.0),
        ];
        let target = Vec3::new(8.0, 7.0, 4.0);
        let solved = solve_fabrik_ik(&chain, target, Some(Vec3::new(0.0, 5.0, 10.0)), 12);
        assert_eq!(solved.len(), 4);
        assert!(solved.iter().all(|p| p.is_finite()));
        assert!((solved[0] - chain[0]).length() < 1e-5);
        assert!((solved[3] - target).length() < 1e-2, "end={:?}", solved[3]);
        for i in 0..3 {
            let len = (solved[i + 1] - solved[i]).length();
            assert!((len - 5.0).abs() < 1e-3, "seg {i} len={len}");
        }
    }

    #[test]
    fn multi_clip_blend_tree_normalizes_shortest_arc_quaternions() {
        let q_a = Quat::from_rotation_y(0.5);
        let q_b = -Quat::from_rotation_y(1.5); // antipodal hemisphere
        let rig = LiveSkinnedRig {
            owner: OwnerScope::new(
                fnv_codemod::modifiers::SessionEpoch(1),
                "test",
                fnv_codemod::modifiers::InstanceGeneration(1),
                fnv_codemod::modifiers::TierKind::Gameplay,
            ),
            root: Entity::PLACEHOLDER,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::new(),
            node_base_transforms: BTreeMap::from([(0, Transform::IDENTITY)]),
            node_parents: BTreeMap::from([(0, None)]),
            named_nodes: BTreeMap::new(),
            animations: vec![
                ParsedGltfAnimation {
                    name: "a".into(),
                    duration: 1.0,
                    channels: vec![ParsedGltfAnimChannel {
                        target_node: 0,
                        interpolation: ParsedGltfInterpolation::Linear,
                        timestamps: vec![0.0, 1.0],
                        track: ParsedGltfAnimTrack::Rotation(vec![
                            q_a.to_array(),
                            q_a.to_array(),
                        ]),
                    }],
                },
                ParsedGltfAnimation {
                    name: "b".into(),
                    duration: 1.0,
                    channels: vec![ParsedGltfAnimChannel {
                        target_node: 0,
                        interpolation: ParsedGltfInterpolation::Linear,
                        timestamps: vec![0.0, 1.0],
                        track: ParsedGltfAnimTrack::Rotation(vec![
                            q_b.to_array(),
                            q_b.to_array(),
                        ]),
                    }],
                },
            ],
            active_clips: vec![
                RigClipLayer {
                    clip_index: 0,
                    clip_name: "a".into(),
                    time: 0.5,
                    clock: ClipClock::default(),
                    speed: 1.0,
                    looping: true,
                    current_weight: 0.5,
                    target_weight: 0.5,
                    blend_rate: f32::INFINITY,
                    stopping: false,
                },
                RigClipLayer {
                    clip_index: 1,
                    clip_name: "b".into(),
                    time: 0.5,
                    clock: ClipClock::default(),
                    speed: 1.0,
                    looping: true,
                    current_weight: 0.5,
                    target_weight: 0.5,
                    blend_rate: f32::INFINITY,
                    stopping: false,
                },
            ],
            joint_overrides: BTreeMap::new(),
            tracks: RigTracks::default(),
            morphs: Vec::new(),
            vats_ref_id: None,
            hit_material: None,
            bounds: None,
        };

        let poses = evaluate_rig_blend_tree(&rig, None, false);
        let blended = poses[&0].rotation;
        let expected = Quat::from_rotation_y(1.0);
        assert!(
            blended.angle_between(expected) < 1e-3,
            "blended={blended:?} expected={expected:?}"
        );
    }

    #[test]
    fn active_ragdoll_spring_excites_and_decays_smoothly_to_rest() {
        let mut spring = ActiveRagdollSpring::default();
        spring.apply_impulse(Vec3::new(300.0, 200.0, 0.0), 0.5);
        assert!(!spring.is_at_rest());

        let mut peak = 0.0_f32;
        for _ in 0..30 {
            spring.step(1.0 / 60.0, 45.0, 6.0, 40.0);
            peak = peak.max(spring.theta.length());
        }
        assert!(peak > 0.05, "expected visible deflection, got peak={peak}");
        assert!(peak <= 40.0_f32.to_radians() + 1e-3);

        for _ in 0..300 {
            spring.step(1.0 / 60.0, 45.0, 6.0, 40.0);
        }
        assert!(
            spring.theta.length() < 0.01,
            "spring should decay toward rest, got {:?}",
            spring.theta
        );
    }

    #[test]
    fn ik_3d_out_of_plane_local_rotation_composition_hits_target() {
        let owner = OwnerScope::new(
            fnv_codemod::modifiers::SessionEpoch(1),
            "test",
            fnv_codemod::modifiers::InstanceGeneration(1),
            fnv_codemod::modifiers::TierKind::Gameplay,
        );
        // 3-joint chain at Bevy world positions (0,0,0) -> (0,1,0) -> (0,2,0).
        let rig = LiveSkinnedRig {
            owner: owner.clone(),
            root: Entity::PLACEHOLDER,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::new(),
            node_base_transforms: BTreeMap::from([
                (0, Transform::from_translation(Vec3::ZERO)),
                (1, Transform::from_translation(Vec3::new(0.0, 1.0, 0.0))),
                (2, Transform::from_translation(Vec3::new(0.0, 1.0, 0.0))),
            ]),
            node_parents: BTreeMap::from([(0, None), (1, Some(0)), (2, Some(1))]),
            named_nodes: BTreeMap::from([
                ("Shoulder".into(), 0),
                ("Elbow".into(), 1),
                ("Hand".into(), 2),
            ]),
            animations: Vec::new(),
            active_clips: Vec::new(),
            joint_overrides: BTreeMap::new(),
            morphs: Vec::new(),
            vats_ref_id: None,
            hit_material: None,
            bounds: None,
            tracks: RigTracks::default(),
        };

        // Target in Bevy world space: (1, 0, 1) -> in game space: to_game((1, 0, 1)) = [1, -1, 0].
        let target_bevy = Vec3::new(1.0, 0.0, 1.0);
        let target_game = nvf_play::space::to_game(target_bevy);
        let layer = ActiveIkLayer {
            owner,
            layer: fnv_codemod::modifiers::LayerName::new("reach").unwrap(),
            spec: fnv_codemod::phase3e::IkTargetSpec {
                subject: IkSubject::Rig(HandleToken::new(1).unwrap()),
                solver: IkSolver::TwoBone,
                limb: IkLimb::CustomChain,
                chain_bones: vec!["Shoulder".into(), "Elbow".into(), "Hand".into()],
                target_pos: target_game,
                pole_vec: Some(nvf_play::space::to_game(Vec3::new(0.0, 2.0, 0.5))),
                weight: 1.0,
                iterations: 6,
            },
        };

        let mut local_poses = rig.node_base_transforms.clone();
        apply_ik_to_rig(&rig, rig.root_transform, None, &layer, &mut local_poses);

        let end_world = compute_rig_node_world(&rig, rig.root_transform, &local_poses, 2).translation;
        assert!(
            (end_world - target_bevy).length() < 1e-2,
            "3D out-of-plane FK end={end_world:?} missed target={target_bevy:?}"
        );
    }

    #[test]
    fn joint_override_applies_when_active_clips_is_empty() {
        let mut rig = LiveSkinnedRig {
            owner: OwnerScope::new(
                fnv_codemod::modifiers::SessionEpoch(1),
                "test",
                fnv_codemod::modifiers::InstanceGeneration(1),
                fnv_codemod::modifiers::TierKind::Gameplay,
            ),
            root: Entity::PLACEHOLDER,
            root_transform: Transform::IDENTITY,
            node_entities: BTreeMap::new(),
            node_base_transforms: BTreeMap::from([(0, Transform::IDENTITY)]),
            node_parents: BTreeMap::from([(0, None)]),
            named_nodes: BTreeMap::from([("Head".into(), 0)]),
            animations: Vec::new(),
            active_clips: Vec::new(),
            joint_overrides: BTreeMap::new(),
            morphs: Vec::new(),
            vats_ref_id: None,
            hit_material: None,
            bounds: None,
            tracks: RigTracks::default(),
        };
        rig.joint_overrides.insert(
            0,
            RigJointOverride {
                rot_euler_deg: [0.0, 90.0, 0.0],
                pos_offset: [0.0, 2.0, 0.0],
                weight: 1.0,
            },
        );

        let poses = evaluate_rig_blend_tree(&rig, None, false);
        let tf = poses[&0];
        assert!(
            (tf.translation - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-4,
            "expected pos_offset applied, got {:?}",
            tf.translation
        );
        let expected_rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        assert!(
            tf.rotation.angle_between(expected_rot) < 1e-3,
            "expected 90deg Y rotation applied, got {:?}",
            tf.rotation
        );
    }

    #[test]
    fn a_rigs_box_goes_where_an_override_moves_a_joint() {
        use bevy::asset::{AssetApp, AssetPlugin};
        use bevy::camera::primitives::Aabb;
        use bevy::camera::visibility::VisibilityPlugin;
        use bevy::ecs::system::RunSystemOnce;
        use bevy::mesh::skinning::SkinnedMesh;

        fn box_x(app: &mut App) -> (f32, f32) {
            app.update();
            let world = app.world_mut();
            let aabb = world.query_filtered::<&Aabb, With<SkinnedMesh>>().single(world).unwrap();
            (aabb.min().x, aabb.max().x)
        }

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default(), bevy::transform::TransformPlugin))
            .init_asset::<Mesh>()
            .init_asset::<StandardMaterial>()
            .init_asset::<Image>()
            .init_asset::<SkinnedMeshInverseBindposes>()
            .add_plugins(VisibilityPlugin);
        let spawned = app
            .world_mut()
            .run_system_once(
                |mut commands: Commands,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<StandardMaterial>>,
                 mut images: ResMut<Assets<Image>>,
                 mut binds: ResMut<Assets<SkinnedMeshInverseBindposes>>| {
                    let glb = crate::codemod_gltf::tests::build_skinned_animated_glb(false, "LINEAR");
                    let parsed = crate::codemod_gltf::parse_gltf_bytes(&glb, true, "assets", None, &|_, _| Err("none".into())).unwrap();
                    crate::codemod_gltf::spawn_parsed_gltf_skinned(
                        &mut commands,
                        &mut meshes,
                        &mut materials,
                        &mut images,
                        &mut binds,
                        parsed,
                        Transform::IDENTITY,
                        Visibility::Visible,
                    )
                },
            )
            .unwrap();
        let (low, high) = box_x(&mut app);
        assert!(low.abs() < 1e-3 && (high - 1.0).abs() < 1e-3, "at rest: {low} to {high}");

        let owner = OwnerScope::new(
            fnv_codemod::modifiers::SessionEpoch(1),
            "test",
            fnv_codemod::modifiers::InstanceGeneration(1),
            fnv_codemod::modifiers::TierKind::Gameplay,
        );
        let mut rig = bare_rig(owner);
        rig.node_base_transforms = spawned.node_base_transforms;
        let tip = spawned.named_nodes["TipJoint"];
        rig.joint_overrides.insert(tip, RigJointOverride { rot_euler_deg: [0.0; 3], pos_offset: [500.0, 0.0, 0.0], weight: 1.0 });
        let moved = evaluate_rig_blend_tree(&rig, None, false)[&tip];
        *app.world_mut().get_mut::<Transform>(spawned.node_entities[&tip]).unwrap() = moved;

        // The middle corner hangs half on the moved joint: it is drawn at 251.
        let (low, high) = box_x(&mut app);
        assert!(low < 1e-3 && high > 251.0, "moved: {low} to {high}");
    }
}
