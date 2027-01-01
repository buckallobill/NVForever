//! Pure engine-side Phase 2B state, hook capture queue, spatial queries, time-scale/camera/control
//! layers, and ragdoll helper (zero `fnv-codemod` / `wasmtime` dependency; #9334).

use crate::bindings::Control;
use crate::phys::PhysState;
use crate::player::Player;
use crate::sim::SimState;
use crate::{PlayState, PlayerCamera};
use bevy::prelude::*;
use fnv_phys::{BlendOp, ModLayer, ModLayerKey, ScalarLayers};
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

/// Opt-in player body visibility mask while a camera layer is active (`A2` v0.3.1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BodyVisibility {
    #[default]
    Inherit,
    HideThirdPerson,
    HideAll,
}

// ---------------------------------------------------------------------------
// 2. Scoped Layered Camera Modifiers (`input-camera`)
// ---------------------------------------------------------------------------

/// Maximum cosmetic camera roll angle (radians; 45 degrees) [design].
pub const MAX_CAMERA_ROLL_RAD: f32 = std::f32::consts::FRAC_PI_4;
/// Maximum cosmetic FOV offset (degrees) [design].
pub const MAX_FOV_OFFSET_DEG: f32 = 45.0;
/// Min/max vertical FOV clamp after cosmetic folding (degrees) [design].
pub const MIN_EFFECTIVE_VFOV_DEG: f32 = 15.0;
pub const MAX_EFFECTIVE_VFOV_DEG: f32 = 135.0;
/// Maximum angular trauma shake amplitude (radians; ~2.5 degrees) [design].
pub const MAX_TRAUMA_TURN_RAD: f32 = 0.044;
/// Maximum queued camera trauma entries to bound memory while paused/loading [design].
pub const MAX_TRAUMA_ENTRIES: usize = 64;

/// Pose-solver camera override entry (folded inside `control::place_camera`).
#[derive(Debug, Clone, PartialEq)]
pub struct CameraPoseLayer {
    pub priority: i32,
    pub load_ordinal: u32,
    pub weight: f32,
    pub mode: BlendOp,
    pub orbit_distance: Option<f32>,
    pub orbit_distance_min: Option<f32>,
    pub orbit_distance_max: Option<f32>,
    pub pitch_min_rad: Option<f32>,
    pub pitch_max_rad: Option<f32>,
    /// Local offset `[right, forward, up]` in game units (collision-swept in `place_camera`).
    pub local_offset: Option<[f32; 3]>,
    /// Optional world-space target override (game space, collision-swept).
    pub world_target: Option<[f32; 3]>,
    /// Optional full camera position takeover (game space) — photo mode, bullet-cam, CCTV.
    pub override_pos: Option<[f32; 3]>,
    /// Optional full camera look-at target (game space).
    pub look_at: Option<[f32; 3]>,
    /// Lock player locomotion input while this camera layer is active (weight > 0).
    pub lock_player_movement: bool,
    /// Opt-in player body visibility override while this layer is active (`A2` v0.3.1).
    pub body_visibility: BodyVisibility,
}

impl Default for CameraPoseLayer {
    fn default() -> Self {
        Self {
            priority: 0,
            load_ordinal: 0,
            weight: 1.0,
            mode: BlendOp::Override,
            orbit_distance: None,
            orbit_distance_min: None,
            orbit_distance_max: None,
            pitch_min_rad: None,
            pitch_max_rad: None,
            local_offset: None,
            world_target: None,
            override_pos: None,
            look_at: None,
            lock_player_movement: false,
            body_visibility: BodyVisibility::Inherit,
        }
    }
}

/// Resolved pose-solver camera overrides for one frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ResolvedCameraPose {
    pub orbit_distance: Option<f32>,
    pub orbit_distance_min: Option<f32>,
    pub orbit_distance_max: Option<f32>,
    pub pitch_min_rad: Option<f32>,
    pub pitch_max_rad: Option<f32>,
    pub local_offset: [f32; 3],
    pub world_target: Option<[f32; 3]>,
    pub override_pos: Option<[f32; 3]>,
    pub look_at: Option<[f32; 3]>,
    pub lock_player_movement: bool,
    pub body_visibility: BodyVisibility,
}

/// Owner-keyed trauma camera shake entry (`trauma` decays linearly by `decay_rate * dt`).
#[derive(Debug, Clone, PartialEq)]
pub struct TraumaShake {
    pub owner: String,
    pub trauma: f32,
    pub decay_rate: f32,
    pub max_roll_rad: f32,
}

/// Full specification for setting or updating one named camera modifier layer.
#[derive(Debug, Clone, PartialEq)]
pub struct CameraLayerSpec {
    pub priority: i32,
    pub load_ordinal: u32,
    pub weight: f32,
    pub mode: BlendOp,
    pub orbit_distance: Option<f32>,
    pub orbit_distance_min: Option<f32>,
    pub orbit_distance_max: Option<f32>,
    pub pitch_min_rad: Option<f32>,
    pub pitch_max_rad: Option<f32>,
    pub local_offset: Option<[f32; 3]>,
    pub world_target: Option<[f32; 3]>,
    /// Full world-space camera position takeover (game units).
    pub override_pos: Option<[f32; 3]>,
    /// Full world-space camera look-at point (game units).
    pub look_at: Option<[f32; 3]>,
    /// Lock player movement input while this layer is active.
    pub lock_player_movement: bool,
    /// Cosmetic camera roll/bank angle in radians.
    pub roll_rad: Option<f32>,
    /// Cosmetic vertical FOV additive offset in degrees.
    pub fov_offset_deg: Option<f32>,
    /// Cosmetic vertical FOV multiplier (`1.0` = neutral).
    pub fov_multiplier: Option<f32>,
    /// Opt-in player body visibility mask while this layer is active (`A2` v0.3.1).
    pub body_visibility: BodyVisibility,
}

impl Default for CameraLayerSpec {
    fn default() -> Self {
        Self {
            priority: 0,
            load_ordinal: 0,
            weight: 1.0,
            mode: BlendOp::Override,
            orbit_distance: None,
            orbit_distance_min: None,
            orbit_distance_max: None,
            pitch_min_rad: None,
            pitch_max_rad: None,
            local_offset: None,
            world_target: None,
            override_pos: None,
            look_at: None,
            lock_player_movement: false,
            roll_rad: None,
            fov_offset_deg: None,
            fov_multiplier: None,
            body_visibility: BodyVisibility::Inherit,
        }
    }
}

/// Scoped layered camera modifiers (`place_camera` pose overrides + cosmetic roll/FOV/trauma).
#[derive(Resource, Debug, Default)]
pub struct CameraLayerState {
    pub pose_layers: BTreeMap<ModLayerKey, CameraPoseLayer>,
    roll_rad: ScalarLayers,
    fov_offset_deg: ScalarLayers,
    fov_multiplier: ScalarLayers,
    pub trauma: Vec<TraumaShake>,
    /// Previously written cosmetic FOV and the base FOV underneath it so `AimZoom` &
    /// `DialogueZoom` never mistake cosmetic mod FOV for a permanent user FOV change.
    applied_fov: Option<f32>,
    underlying_fov: Option<f32>,
    /// Absolute lens requested for this frame by the modal vehicle preview.
    preview_fov: Option<f32>,
    underlying_near: Option<f32>,
    /// Previously applied cosmetic rotation delta so non-placed frames never accumulate roll.
    applied_rot_delta: Option<Quat>,
}

impl CameraLayerState {
    /// Absolute vertical angle in radians for the engine's live menu shot, including easing.
    pub fn set_preview_fov(&mut self, fov: Option<f32>) {
        self.preview_fov = fov;
    }

    pub fn is_empty(&self) -> bool {
        self.pose_layers.is_empty()
            && self.roll_rad.is_empty()
            && self.fov_offset_deg.is_empty()
            && self.fov_multiplier.is_empty()
            && self.preview_fov.is_none()
            && self.trauma.is_empty()
    }

    pub fn has_pose_overrides(&self) -> bool {
        !self.pose_layers.is_empty()
    }

    /// True when any active camera layer (weight > 0) locks player locomotion input.
    pub fn locks_player_movement(&self) -> bool {
        self.pose_layers
            .values()
            .any(|l| l.lock_player_movement && l.weight > 0.0)
    }

    pub fn has_cosmetic_overrides(&self) -> bool {
        !self.roll_rad.is_empty()
            || !self.fov_offset_deg.is_empty()
            || !self.fov_multiplier.is_empty()
            || self.preview_fov.is_some()
            || !self.trauma.is_empty()
    }

    /// Insert or replace a named camera layer owned by `owner`. Rejects non-finite values.
    pub fn set_layer(&mut self, owner: &str, name: &str, spec: CameraLayerSpec) -> bool {
        if owner.is_empty()
            || name.is_empty()
            || !spec.weight.is_finite()
            || !(0.0..=1.0).contains(&spec.weight)
        {
            return false;
        }
        let finite_opt = |o: Option<f32>| o.is_none_or(f32::is_finite);
        let finite_v3 = |o: Option<[f32; 3]>| o.is_none_or(|v| v.iter().all(|x| x.is_finite()));
        if !finite_opt(spec.orbit_distance)
            || !finite_opt(spec.orbit_distance_min)
            || !finite_opt(spec.orbit_distance_max)
            || !finite_opt(spec.pitch_min_rad)
            || !finite_opt(spec.pitch_max_rad)
            || !finite_v3(spec.local_offset)
            || !finite_v3(spec.world_target)
            || !finite_v3(spec.override_pos)
            || !finite_v3(spec.look_at)
            || !finite_opt(spec.roll_rad)
            || !finite_opt(spec.fov_offset_deg)
            || !finite_opt(spec.fov_multiplier)
        {
            return false;
        }
        let key = ModLayerKey::new(owner, name);
        let has_pose = spec.orbit_distance.is_some()
            || spec.orbit_distance_min.is_some()
            || spec.orbit_distance_max.is_some()
            || spec.pitch_min_rad.is_some()
            || spec.pitch_max_rad.is_some()
            || spec.local_offset.is_some()
            || spec.world_target.is_some()
            || spec.override_pos.is_some()
            || spec.look_at.is_some()
            || spec.lock_player_movement
            || spec.body_visibility != BodyVisibility::Inherit;
        if has_pose {
            self.pose_layers.insert(
                key.clone(),
                CameraPoseLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    orbit_distance: spec.orbit_distance,
                    orbit_distance_min: spec.orbit_distance_min,
                    orbit_distance_max: spec.orbit_distance_max,
                    pitch_min_rad: spec.pitch_min_rad,
                    pitch_max_rad: spec.pitch_max_rad,
                    local_offset: spec.local_offset,
                    world_target: spec.world_target,
                    override_pos: spec.override_pos,
                    look_at: spec.look_at,
                    lock_player_movement: spec.lock_player_movement,
                    body_visibility: spec.body_visibility,
                },
            );
        } else {
            self.pose_layers.remove(&key);
        }

        if let Some(roll) = spec.roll_rad {
            self.roll_rad.set(
                key.clone(),
                ModLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    value: roll,
                },
            );
        } else {
            self.roll_rad.clear_layer(owner, name);
        }

        if let Some(fov_off) = spec.fov_offset_deg {
            self.fov_offset_deg.set(
                key.clone(),
                ModLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    value: fov_off,
                },
            );
        } else {
            self.fov_offset_deg.clear_layer(owner, name);
        }

        if let Some(fov_mul) = spec.fov_multiplier {
            self.fov_multiplier.set(
                key,
                ModLayer {
                    priority: spec.priority,
                    load_ordinal: spec.load_ordinal,
                    weight: spec.weight,
                    mode: spec.mode,
                    value: fov_mul,
                },
            );
        } else {
            self.fov_multiplier.clear_layer(owner, name);
        }
        true
    }

    /// Add a decaying trauma camera shake impulse owned by `owner`.
    pub fn add_trauma(&mut self, owner: &str, trauma: f32, decay_rate: f32, max_roll_rad: f32) -> bool {
        if owner.is_empty()
            || !trauma.is_finite()
            || !decay_rate.is_finite()
            || !max_roll_rad.is_finite()
            || trauma <= 0.0
            || decay_rate <= 0.0
            || max_roll_rad < 0.0
        {
            return false;
        }
        let clamped = trauma.clamp(0.0, 1.0);
        let entry = TraumaShake {
            owner: owner.to_string(),
            trauma: clamped,
            decay_rate,
            max_roll_rad: max_roll_rad.min(MAX_CAMERA_ROLL_RAD),
        };
        if self.trauma.len() >= MAX_TRAUMA_ENTRIES {
            // Keep memory strictly bounded while paused/loading by replacing the
            // weakest remaining trauma entry (tie-break oldest) when full.
            if let Some((idx, _)) = self.trauma.iter().enumerate().min_by(|(ia, a), (ib, b)| {
                a.trauma.total_cmp(&b.trauma).then_with(|| ia.cmp(ib))
            }) {
                if clamped >= self.trauma[idx].trauma {
                    self.trauma[idx] = entry;
                }
            }
        } else {
            self.trauma.push(entry);
        }
        true
    }

    pub fn clear_layer(&mut self, owner: &str, name: &str) -> bool {
        let mut removed = false;
        removed |= self.pose_layers.remove(&ModLayerKey::new(owner, name)).is_some();
        removed |= self.roll_rad.clear_layer(owner, name);
        removed |= self.fov_offset_deg.clear_layer(owner, name);
        removed |= self.fov_multiplier.clear_layer(owner, name);
        removed
    }

    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let before_pose = self.pose_layers.len();
        self.pose_layers.retain(|k, _| k.owner != owner);
        let mut removed = before_pose - self.pose_layers.len();
        removed += self.roll_rad.retire_owner(owner);
        removed += self.fov_offset_deg.retire_owner(owner);
        removed += self.fov_multiplier.retire_owner(owner);
        let before_trauma = self.trauma.len();
        self.trauma.retain(|t| t.owner != owner);
        removed += before_trauma - self.trauma.len();
        removed
    }

    /// Resolve pose-solver overrides deterministically in ascending `(priority, load_ordinal, owner, name)`.
    pub fn resolve_pose(&self, base_distance: f32) -> ResolvedCameraPose {
        if self.pose_layers.is_empty() {
            return ResolvedCameraPose::default();
        }
        let mut ordered: Vec<(&ModLayerKey, &CameraPoseLayer)> = self.pose_layers.iter().collect();
        ordered.sort_by(|(ka, la), (kb, lb)| {
            la.priority
                .cmp(&lb.priority)
                .then(la.load_ordinal.cmp(&lb.load_ordinal))
                .then_with(|| ka.owner.cmp(&kb.owner))
                .then_with(|| ka.name.cmp(&kb.name))
        });

        let mut out = ResolvedCameraPose::default();
        let mut dist_acc = f64::from(base_distance);
        let mut dist_touched = false;
        let mut offset = [0.0f64; 3];
        for (_, l) in ordered {
            let w = f64::from(l.weight);
            if let Some(d) = l.orbit_distance {
                let next = l.mode.apply(dist_acc, w, f64::from(d));
                if next.is_finite() {
                    dist_acc = next;
                    dist_touched = true;
                }
            }
            if let Some(dmin) = l.orbit_distance_min {
                out.orbit_distance_min = Some(out.orbit_distance_min.map_or(dmin, |prev| prev.max(dmin)));
            }
            if let Some(dmax) = l.orbit_distance_max {
                out.orbit_distance_max = Some(out.orbit_distance_max.map_or(dmax, |prev| prev.min(dmax)));
            }
            if let Some(pmin) = l.pitch_min_rad {
                out.pitch_min_rad = Some(out.pitch_min_rad.map_or(pmin, |prev| prev.max(pmin)));
            }
            if let Some(pmax) = l.pitch_max_rad {
                out.pitch_max_rad = Some(out.pitch_max_rad.map_or(pmax, |prev| prev.min(pmax)));
            }
            if let Some(off) = l.local_offset {
                for i in 0..3 {
                    let next = l.mode.apply(offset[i], w, f64::from(off[i]));
                    if next.is_finite() {
                        offset[i] = next;
                    }
                }
            }
            if let Some(wt) = l.world_target {
                if l.weight > 0.0 {
                    out.world_target = Some(match out.world_target {
                        Some(prev) => [
                            prev[0] + (wt[0] - prev[0]) * l.weight,
                            prev[1] + (wt[1] - prev[1]) * l.weight,
                            prev[2] + (wt[2] - prev[2]) * l.weight,
                        ],
                        None => wt,
                    });
                }
            }
            if let Some(op) = l.override_pos {
                if l.weight > 0.0 {
                    out.override_pos = Some(match out.override_pos {
                        Some(prev) => [
                            prev[0] + (op[0] - prev[0]) * l.weight,
                            prev[1] + (op[1] - prev[1]) * l.weight,
                            prev[2] + (op[2] - prev[2]) * l.weight,
                        ],
                        None => op,
                    });
                }
            }
            if let Some(la) = l.look_at {
                if l.weight > 0.0 {
                    out.look_at = Some(match out.look_at {
                        Some(prev) => [
                            prev[0] + (la[0] - prev[0]) * l.weight,
                            prev[1] + (la[1] - prev[1]) * l.weight,
                            prev[2] + (la[2] - prev[2]) * l.weight,
                        ],
                        None => la,
                    });
                }
            }
            if l.lock_player_movement && l.weight > 0.0 {
                out.lock_player_movement = true;
            }
            if l.weight > 0.0 && l.body_visibility != BodyVisibility::Inherit {
                out.body_visibility = l.body_visibility;
            }
        }
        if dist_touched {
            out.orbit_distance = Some(dist_acc as f32);
        }
        out.local_offset = [offset[0] as f32, offset[1] as f32, offset[2] as f32];
        out
    }

    /// Resolve effective opt-in player body visibility override across active camera layers.
    pub fn resolved_body_visibility(&self) -> BodyVisibility {
        if self.pose_layers.is_empty() {
            return BodyVisibility::Inherit;
        }
        let mut ordered: Vec<(&ModLayerKey, &CameraPoseLayer)> = self.pose_layers.iter().collect();
        ordered.sort_by(|(ka, la), (kb, lb)| {
            la.priority
                .cmp(&lb.priority)
                .then(la.load_ordinal.cmp(&lb.load_ordinal))
                .then_with(|| ka.owner.cmp(&kb.owner))
                .then_with(|| ka.name.cmp(&kb.name))
        });
        let mut out = BodyVisibility::Inherit;
        for (_, l) in ordered {
            if l.weight > 0.0 && l.body_visibility != BodyVisibility::Inherit {
                out = l.body_visibility;
            }
        }
        out
    }

    /// Clear all explicit body-visibility masks across active camera layers (on travel/exit).
    pub fn clear_body_visibility_overrides(&mut self) {
        self.pose_layers.retain(|_, layer| {
            layer.body_visibility = BodyVisibility::Inherit;
            layer.orbit_distance.is_some()
                || layer.orbit_distance_min.is_some()
                || layer.orbit_distance_max.is_some()
                || layer.pitch_min_rad.is_some()
                || layer.pitch_max_rad.is_some()
                || layer.local_offset.is_some()
                || layer.world_target.is_some()
                || layer.override_pos.is_some()
                || layer.look_at.is_some()
                || layer.lock_player_movement
        });
    }

    /// Fold cosmetic camera roll (radians).
    pub fn effective_roll_rad(&self) -> f32 {
        self.roll_rad.fold(0.0, -MAX_CAMERA_ROLL_RAD, MAX_CAMERA_ROLL_RAD)
    }

    /// Fold cosmetic FOV offset (degrees) and multiplier onto a base vertical FOV (radians).
    pub fn effective_fov_rad(&self, base_fov_rad: f32) -> f32 {
        if self.fov_offset_deg.is_empty() && self.fov_multiplier.is_empty() {
            return base_fov_rad;
        }
        let offset_deg = self
            .fov_offset_deg
            .fold(0.0, -MAX_FOV_OFFSET_DEG, MAX_FOV_OFFSET_DEG);
        let mult = self.fov_multiplier.fold(1.0, 0.25, 2.5);
        let base_deg = base_fov_rad.to_degrees();
        let final_deg = (base_deg * mult + offset_deg).clamp(MIN_EFFECTIVE_VFOV_DEG, MAX_EFFECTIVE_VFOV_DEG);
        final_deg.to_radians()
    }

    /// Advance trauma decay by `dt` seconds and compute deterministic `(yaw, pitch, roll)` shake radians.
    pub fn step_trauma(&mut self, dt: f32, elapsed_secs: f32) -> (f32, f32, f32) {
        if self.trauma.is_empty() {
            return (0.0, 0.0, 0.0);
        }
        let dt = dt.max(0.0);
        let mut total_sq = 0.0f32;
        let mut max_roll = 0.0f32;
        for t in &mut self.trauma {
            let sq = t.trauma * t.trauma;
            total_sq += sq;
            max_roll = max_roll.max(t.max_roll_rad * sq);
            t.trauma = (t.trauma - t.decay_rate * dt).max(0.0);
        }
        self.trauma.retain(|t| t.trauma > 1e-4);
        let amp = total_sq.clamp(0.0, 1.5);
        if amp <= 1e-5 {
            return (0.0, 0.0, 0.0);
        }
        let yaw = amp * MAX_TRAUMA_TURN_RAD * (std::f32::consts::TAU * 19.0 * elapsed_secs).sin();
        let pitch = amp * MAX_TRAUMA_TURN_RAD * (std::f32::consts::TAU * 23.0 * elapsed_secs + 1.1).sin();
        let roll = max_roll.min(MAX_CAMERA_ROLL_RAD) * (std::f32::consts::TAU * 13.0 * elapsed_secs + 2.3).sin();
        (yaw, pitch, roll)
    }

    /// Restore pre-cosmetic FOV and rotation in `PreUpdate` so vanilla systems (`aim_zoom`,
    /// `dialogue_zoom`, `place_camera`) always see the true unmodded camera baseline.
    pub fn restore_pre_cosmetic(&mut self, transform: &mut Transform, projection: &mut Projection) {
        if let Some(delta) = self.applied_rot_delta.take() {
            transform.rotation = (transform.rotation * delta.inverse()).normalize();
        }
        if let (Some(near), Projection::Perspective(p)) = (self.underlying_near.take(), &mut *projection) {
            if p.near == 0.1 {
                p.near = near;
            }
        }
        if let (Some(applied), Some(base)) = (self.applied_fov.take(), self.underlying_fov.take()) {
            if let Projection::Perspective(p) = projection {
                if (p.fov - applied).abs() < 1e-6 {
                    p.fov = base;
                }
            }
        }
    }

    /// Apply final cosmetic roll, trauma shake, and FOV at the end of `PlaySet::Sync`.
    pub fn apply_cosmetics(
        &mut self,
        dt: f32,
        elapsed_secs: f32,
        playing: bool,
        transform: &mut Transform,
        projection: &mut Projection,
    ) {
        if !playing || !self.has_cosmetic_overrides() {
            return;
        }
        let base_roll = self.effective_roll_rad();
        let (syaw, spitch, sroll) = self.step_trauma(dt, elapsed_secs);
        let total_roll = (base_roll + sroll).clamp(-MAX_CAMERA_ROLL_RAD, MAX_CAMERA_ROLL_RAD);
        if syaw.abs() > 1e-6 || spitch.abs() > 1e-6 || total_roll.abs() > 1e-6 {
            let delta = Quat::from_euler(EulerRot::YXZ, syaw, spitch, total_roll);
            transform.rotation = (transform.rotation * delta).normalize();
            self.applied_rot_delta = Some(delta);
        }
        if self.preview_fov.is_some() || !self.fov_offset_deg.is_empty() || !self.fov_multiplier.is_empty() {
            if let Projection::Perspective(p) = projection {
                let base = p.fov;
                // The preview's screen offset uses this exact vertical angle. Apply it
                // after zoom and leave the normal layer limits unchanged for gameplay.
                let target = if let Some(fov) = self.preview_fov.take() {
                    if p.near > 0.1 {
                        self.underlying_near = Some(p.near);
                        p.near = 0.1;
                    }
                    fov
                } else {
                    self.effective_fov_rad(base)
                };
                if (target - base).abs() > 1e-6 {
                    self.underlying_fov = Some(base);
                    self.applied_fov = Some(target);
                    p.fov = target;
                }
            }
        }
    }
}

// The camera can still need restoration after the mod host shuts down.
pub fn camera_needs_restore(state: Res<CameraLayerState>) -> bool {
    state.applied_fov.is_some() || state.applied_rot_delta.is_some() || state.underlying_near.is_some()
}

pub fn restore_camera_cosmetics(
    mut state: ResMut<CameraLayerState>,
    mut cams: Query<(&mut Transform, &mut Projection), With<PlayerCamera>>,
) {
    if let Ok((mut t, mut p)) = cams.single_mut() {
        state.restore_pre_cosmetic(&mut t, &mut p);
    }
}

pub fn apply_camera_cosmetics(
    time: Res<Time>,
    play_state: Res<State<PlayState>>,
    mut cam_layers: ResMut<CameraLayerState>,
    mut cams: Query<(&mut Transform, &mut Projection), With<PlayerCamera>>,
) {
    if !cam_layers.has_cosmetic_overrides() {
        return;
    }
    let playing = *play_state.get() == PlayState::Playing;
    if let Ok((mut t, mut p)) = cams.single_mut() {
        cam_layers.apply_cosmetics(time.delta_secs(), time.elapsed_secs(), playing, &mut t, &mut p);
    }
}

// ---------------------------------------------------------------------------
// 3. Expanded Gameplay Hook Capture Queue (`hooks`)
// ---------------------------------------------------------------------------

/// Maximum buffered Phase 2B hook events before dropping oldest.
pub const MAX_HOOK_EVENTS: usize = 4096;

/// A Phase 2B gameplay hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Phase2bHook {
    WeaponFire = 1 << 0,
    ProjectileHit = 1 << 1,
    Jump = 1 << 2,
    Reload = 1 << 3,
    Footstep = 1 << 4,
    Craft = 1 << 5,
    Lockpick = 1 << 6,
    Hack = 1 << 7,
    CrosshairTarget = 1 << 8,
    WeatherTick = 1 << 9,
    MovementTick = 1 << 10,
    VehicleHit = 1 << 11,
    Explosion = 1 << 12,
}

/// One explosion as a mod is told of it, in world game units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlastContact {
    pub point: [f32; 3],
    pub radius: f32,
    pub damage: f32,
    pub force: f32,
    pub weapon: u32,
    pub explosion: u32,
    pub shooter: u32,
}

/// A world-space contact before resolving the collider to its live vehicle.
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleContact {
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub damage: f32,
    pub weapon: u32,
    pub projectile: u32,
    pub shooter: u32,
    pub hitscan: bool,
}

/// Typed payload captured at a gameplay hook.
#[derive(Debug, Clone, PartialEq)]
pub enum Phase2bEvent {
    WeaponFire {
        shooter: FormId,
        weapon: FormId,
        projectile: FormId,
        mods: u32,
        origin: Option<[f32; 3]>,
        dir: Option<[f32; 3]>,
    },
    Explosion(BlastContact),
    VehicleHit(u64, VehicleContact),
    ProjectileHit {
        shooter: FormId,
        weapon: FormId,
        projectile: Option<FormId>,
        hit_actor: Option<FormId>,
        hit_object: Option<FormId>,
        point: [f32; 3],
        normal: [f32; 3],
        material: Option<u32>,
        melee_ray: bool,
    },
    Jump {
        actor: FormId,
        feet: [f32; 3],
    },
    Reload {
        actor: FormId,
        weapon: FormId,
        is_jam: bool,
    },
    Footstep {
        actor: FormId,
        feet: [f32; 3],
        left: bool,
        surface_material: Option<u32>,
        running: bool,
    },
    Craft {
        recipe: FormId,
        outputs: Vec<(FormId, u32)>,
        times: u32,
    },
    Lockpick {
        reference: FormId,
        owner: Option<FormId>,
        forced: bool,
        success: bool,
        pin_broke: bool,
    },
    Hack {
        reference: FormId,
        granted: bool,
        locked_out: bool,
        guesses: u32,
    },
    CrosshairTarget {
        previous: Option<FormId>,
        current: Option<FormId>,
    },
    WeatherTick {
        worldspace: u32,
        weather: u32,
        outgoing_weather: Option<u32>,
        fade: f32,
        game_hour: f32,
        quantized_step: u64,
    },
    MovementTick {
        actor: FormId,
        dt: f32,
        feet: [f32; 3],
        velocity: [f32; 3],
        grounded: bool,
        swimming: bool,
        sliding: bool,
        wall_normal: Option<[f32; 3]>,
    },
}

impl Phase2bEvent {
    pub fn hook(&self) -> Phase2bHook {
        match self {
            Self::WeaponFire { .. } => Phase2bHook::WeaponFire,
            Self::Explosion(..) => Phase2bHook::Explosion,
            Self::VehicleHit(..) => Phase2bHook::VehicleHit,
            Self::ProjectileHit { .. } => Phase2bHook::ProjectileHit,
            Self::Jump { .. } => Phase2bHook::Jump,
            Self::Reload { .. } => Phase2bHook::Reload,
            Self::Footstep { .. } => Phase2bHook::Footstep,
            Self::Craft { .. } => Phase2bHook::Craft,
            Self::Lockpick { .. } => Phase2bHook::Lockpick,
            Self::Hack { .. } => Phase2bHook::Hack,
            Self::CrosshairTarget { .. } => Phase2bHook::CrosshairTarget,
            Self::WeatherTick { .. } => Phase2bHook::WeatherTick,
            Self::MovementTick { .. } => Phase2bHook::MovementTick,
        }
    }
}

/// Deterministic bounded hook event queue with zero overhead when no mod subscribes.
#[derive(Resource, Debug, Default)]
pub struct Phase2bEventQueue {
    /// Owner -> subscribed hook bitmask.
    subscribers: BTreeMap<String, u16>,
    /// Union of all subscriber masks for O(1) gate checks at commit points.
    active_mask: u16,
    /// Queued events in deterministic capture order.
    events: VecDeque<Phase2bEvent>,
    /// Last quantized weather tick step emitted (prevents duplicate emission within one quantum).
    last_weather_quantum: Option<u64>,
    /// Last crosshair ref emitted (prevents per-frame duplicate emissions).
    last_crosshair: Option<FormId>,
    /// Count of dropped events if queue hit `MAX_HOOK_EVENTS`.
    pub dropped: u64,
}

impl Phase2bEventQueue {
    pub fn vehicle_hit(
        &mut self,
        combat: &super::CodemodCombatHooks,
        object: u32,
        hit: VehicleContact,
    ) -> bool {
        if !self.wants(Phase2bHook::VehicleHit) {
            return false;
        }
        let Some((_, token)) = combat.0.vehicle_binding_for_hit(object) else {
            return false;
        };
        self.push(Phase2bEvent::VehicleHit(token.get(), hit));
        true
    }

    /// Drop only contacts whose vehicle handles belong to the outgoing session.
    pub(super) fn discard_vehicle_hits(&mut self) {
        self.events.retain(|ev| !matches!(ev, Phase2bEvent::VehicleHit(..)));
    }

    /// Subscribe `owner` to one hook.
    pub fn subscribe(&mut self, owner: &str, hook: Phase2bHook) {
        if owner.is_empty() {
            return;
        }
        let mask = self.subscribers.entry(owner.to_string()).or_insert(0);
        *mask |= hook as u16;
        self.recompute_mask();
    }

    /// Unsubscribe `owner` from one hook.
    pub fn unsubscribe(&mut self, owner: &str, hook: Phase2bHook) {
        if let Some(mask) = self.subscribers.get_mut(owner) {
            *mask &= !(hook as u16);
            if *mask == 0 {
                self.subscribers.remove(owner);
            }
            self.recompute_mask();
        }
    }

    /// Retire all hook subscriptions belonging to `owner`.
    pub fn retire_owner(&mut self, owner: &str) -> bool {
        let removed = self.subscribers.remove(owner).is_some();
        if removed {
            self.recompute_mask();
        }
        removed
    }

    fn recompute_mask(&mut self) {
        self.active_mask = self.subscribers.values().copied().fold(0u16, |acc, m| acc | m);
    }

    /// O(1) fast-path check: true only when at least one mod subscribes to `hook`.
    #[inline]
    pub fn wants(&self, hook: Phase2bHook) -> bool {
        (self.active_mask & (hook as u16)) != 0
    }

    /// Owners subscribed to `hook` in deterministic sorted order.
    pub fn owners_for(&self, hook: Phase2bHook) -> Vec<&str> {
        let bit = hook as u16;
        self.subscribers
            .iter()
            .filter(|(_, m)| (**m & bit) != 0)
            .map(|(k, _)| k.as_str())
            .collect()
    }

    /// Push a captured event if any mod subscribes to its hook.
    pub fn push(&mut self, event: Phase2bEvent) {
        if !self.wants(event.hook()) {
            return;
        }
        if self.events.len() >= MAX_HOOK_EVENTS {
            self.events.pop_front();
            self.dropped += 1;
        }
        self.events.push_back(event);
    }

    /// Record a crosshair target change only when `current != last_crosshair`.
    pub fn record_crosshair_change(&mut self, current: Option<FormId>) {
        if current == self.last_crosshair {
            return;
        }
        let previous = self.last_crosshair;
        self.last_crosshair = current;
        self.push(Phase2bEvent::CrosshairTarget { previous, current });
    }

    /// Record a weather tick only when the quantized game-clock step advances.
    pub fn record_weather_quantum(
        &mut self,
        worldspace: u32,
        weather: u32,
        outgoing_weather: Option<u32>,
        fade: f32,
        game_hour: f32,
        quantized_step: u64,
    ) {
        if !self.wants(Phase2bHook::WeatherTick) {
            return;
        }
        if self.last_weather_quantum == Some(quantized_step) {
            return;
        }
        self.last_weather_quantum = Some(quantized_step);
        self.push(Phase2bEvent::WeatherTick {
            worldspace,
            weather,
            outgoing_weather,
            fade,
            game_hour,
            quantized_step,
        });
    }

    pub fn drain(&mut self) -> Vec<Phase2bEvent> {
        self.events.drain(..).collect()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

/// Drain `ShotFired` messages (player `combat.rs:4390` + NPC `combat.rs:6076`) into [`Phase2bEventQueue`].
pub fn observe_weapon_fire(
    mut fired: MessageReader<crate::combat::ShotFired>,
    mut queue: ResMut<Phase2bEventQueue>,
) {
    if !queue.wants(Phase2bHook::WeaponFire) {
        fired.clear();
        return;
    }
    for s in fired.read() {
        queue.push(Phase2bEvent::WeaponFire {
            shooter: s.shooter,
            weapon: s.weapon,
            projectile: s.projectile,
            mods: u32::from(s.mods),
            origin: s.at,
            dir: s.dir,
        });
    }
}

/// Drain reload events recorded in `fnv_game::Game::set_anim_state` into [`Phase2bEventQueue`].
pub fn drain_reload_hooks(
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut queue: ResMut<Phase2bEventQueue>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
        return;
    };
    let events = rt.game.take_codemod_reload_events();
    if !queue.wants(Phase2bHook::Reload) {
        return;
    }
    for (actor, weapon, is_jam) in events {
        queue.push(Phase2bEvent::Reload { actor, weapon, is_jam });
    }
}

// ---------------------------------------------------------------------------
// 4. Fast Deterministic Spatial Batch Queries (`world-query`)
// ---------------------------------------------------------------------------

/// One reference returned by [`actors_in_radius`] or [`refs_in_radius`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialRefHit {
    pub form_id: FormId,
    pub base_id: Option<FormId>,
    pub form_type: Option<[u8; 4]>,
    pub pos: [f32; 3],
    pub distance: f32,
    pub is_actor: bool,
}

/// Candidate input for the pure deterministic spatial sorter/filter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialCandidate {
    pub placed: bool,
    pub form_id: FormId,
    pub base_id: Option<FormId>,
    pub form_type: Option<[u8; 4]>,
    pub pos: [f32; 3],
    pub is_actor: bool,
    pub enabled: bool,
}

/// Pure deterministic spatial query over a candidate list: dedupes by `FormId`, filters
/// disabled / non-finite / radius / optional `form_types`, sorts deterministically by
/// `(distance, FormId)`, and truncates to `max_count`.
pub fn filter_and_sort_spatial(
    candidates: impl IntoIterator<Item = SpatialCandidate>,
    origin: [f32; 3],
    radius: f32,
    actors_only: bool,
    form_types: Option<&[[u8; 4]]>,
    max_count: usize,
) -> Vec<SpatialRefHit> {
    if !origin.iter().all(|v| v.is_finite()) || !radius.is_finite() || radius < 0.0 || max_count == 0 {
        return Vec::new();
    }
    let r2 = f64::from(radius) * f64::from(radius);
    let mut seen: BTreeSet<FormId> = BTreeSet::new();
    let mut hits: Vec<(f64, SpatialRefHit)> = Vec::new();

    for c in candidates {
        if !c.enabled || !c.pos.iter().all(|v| v.is_finite()) {
            continue;
        }
        if actors_only && !c.is_actor {
            continue;
        }
        if let Some(allowed) = form_types {
            if !c.form_type.is_some_and(|ft| allowed.contains(&ft)) {
                continue;
            }
        }
        if !seen.insert(c.form_id) {
            continue;
        }
        let dx = f64::from(c.pos[0]) - f64::from(origin[0]);
        let dy = f64::from(c.pos[1]) - f64::from(origin[1]);
        let dz = f64::from(c.pos[2]) - f64::from(origin[2]);
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 <= r2 {
            hits.push((
                d2,
                SpatialRefHit {
                    form_id: c.form_id,
                    base_id: c.base_id,
                    form_type: c.form_type,
                    pos: c.pos,
                    distance: d2.sqrt() as f32,
                    is_actor: c.is_actor,
                },
            ));
        }
    }

    hits.sort_by(|(da, ha), (db, hb)| da.total_cmp(db).then(ha.form_id.cmp(&hb.form_id)));
    hits.truncate(max_count);
    hits.into_iter().map(|(_, h)| h).collect()
}

fn ref_live_pos(sim: &SimState, phys: &PhysState, player: Option<&Player>, id: FormId) -> Option<[f32; 3]> {
    if id == FormId::PLAYER_REF {
        return phys
            .player
            .as_ref()
            .map(|c| c.feet)
            .or_else(|| player.map(|p| p.feet));
    }
    if let Some(npc) = phys.npcs.get(&id.0) {
        return Some(npc.ch.feet);
    }
    if let Some(st) = sim.world.peek(id) {
        return Some(st.pos);
    }
    sim.refs.get(id).map(|p| p.pos)
}

pub fn collect_loaded_candidates(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
) -> Vec<SpatialCandidate> {
    let mut ids: BTreeSet<u32> = BTreeSet::new();
    ids.insert(FormId::PLAYER_REF.0);
    ids.extend(phys.npcs.keys().copied());
    ids.extend(phys.created.keys().copied());
    ids.extend(phys.ref_cell.keys().copied());

    let mut out = Vec::with_capacity(ids.len());
    for raw in ids {
        let id = FormId(raw);
        let enabled = id == FormId::PLAYER_REF || sim.present(raw);
        if !enabled {
            continue;
        }
        let Some(pos) = ref_live_pos(sim, phys, player, id) else {
            continue;
        };
        let base_id = if id == FormId::PLAYER_REF {
            Some(FormId(0x0000_0007))
        } else {
            sim.base_of(raw)
        };
        let form_type = if id == FormId::PLAYER_REF {
            Some(*b"NPC_")
        } else {
            base_id.and_then(|b| sim.forms.sig(b))
        };
        let is_actor = id == FormId::PLAYER_REF || sim.is_actor(raw);
        out.push(SpatialCandidate {
            placed: sim.refs.get(id).is_some() && id != FormId::PLAYER_REF,
            form_id: id,
            base_id,
            form_type,
            pos,
            is_actor,
            enabled,
        });
    }
    out
}

/// Upper bound on placements examined before filtering and sorting.
pub const MAX_FIND_REFS_CANDIDATES: usize = 65_536;

pub struct SpatialQuery<'a> {
    pub origin: [f32; 3],
    pub radius: f32,
    pub actors_only: bool,
    pub form_types: Option<&'a [[u8; 4]]>,
    /// When set, only loaded placements matching these sorted base IDs qualify.
    pub placed_bases: Option<&'a [u32]>,
    pub max_count: usize,
}

pub fn query_loaded_spatial_on_world(
    world: &fnv_sim::World<'_>,
    phys: &PhysState,
    player: Option<&Player>,
    query: SpatialQuery<'_>,
) -> Vec<SpatialRefHit> {
    if query.placed_bases.is_some() {
        // Apply the scan limit in stable order, before filtering and sorting hits.
        let ids = phys.npcs.keys().copied()
            .chain(phys.cells.values().flat_map(|cell| cell.refs.iter().copied()))
            .take(MAX_FIND_REFS_CANDIDATES);
        return query_spatial_ids(world, phys, player, query, ids);
    }
    let ids = std::iter::once(FormId::PLAYER_REF.0)
        .chain(phys.npcs.keys().copied())
        .chain(phys.created.keys().copied())
        .chain(phys.ref_cell.keys().copied());
    query_spatial_ids(world, phys, player, query, ids)
}

fn query_spatial_ids(
    world: &fnv_sim::World<'_>,
    phys: &PhysState,
    player: Option<&Player>,
    query: SpatialQuery<'_>,
    raw_ids: impl Iterator<Item = u32>,
) -> Vec<SpatialRefHit> {
    let SpatialQuery {
        origin,
        radius,
        actors_only,
        form_types,
        placed_bases,
        max_count,
    } = query;
    if !origin.iter().all(|v| v.is_finite())
        || !radius.is_finite()
        || radius < 0.0
        || max_count == 0
    {
        return Vec::new();
    }
    let r2 = f64::from(radius) * f64::from(radius);
    let mut seen: BTreeSet<FormId> = BTreeSet::new();
    let mut hits: Vec<(f64, SpatialRefHit)> = Vec::new();

    for raw in raw_ids {
        let id = FormId(raw);
        if let Some(bases) = placed_bases {
            let Some(placed) = world.placed.get(id) else {
                continue;
            };
            let base = world.peek(id).map_or(placed.base, |s| s.base);
            if id == FormId::PLAYER_REF || bases.binary_search(&base.0).is_err() {
                continue;
            }
        }
        let (is_actor, pos, base_id, form_type) = if id == FormId::PLAYER_REF {
            if let Some(allowed) = form_types {
                if !allowed.contains(b"NPC_") {
                    continue;
                }
            }
            let Some(pos) = phys
                .player
                .as_ref()
                .map(|c| c.feet)
                .or_else(|| player.map(|p| p.feet))
            else {
                continue;
            };
            (true, pos, Some(FormId(0x0000_0007)), Some(*b"NPC_"))
        } else {
            let placed = world.placed.get(id);
            let peek = world.peek(id);
            let is_actor = nvf_base::sim::actor_ref(
                placed.map(|p| p.sig),
                id.is_dynamic()
                    .then(|| peek.and_then(|s| world.forms.sig(s.base)))
                    .flatten(),
            );
            if actors_only && !is_actor {
                continue;
            }
            if peek.is_some_and(|s| s.deleted()) {
                continue;
            }
            let Some(pos) = phys
                .npcs
                .get(&raw)
                .map(|npc| npc.ch.feet)
                .or_else(|| peek.map(|s| s.pos))
                .or_else(|| placed.map(|p| p.pos))
            else {
                continue;
            };
            if !pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            let dx = f64::from(pos[0]) - f64::from(origin[0]);
            let dy = f64::from(pos[1]) - f64::from(origin[1]);
            let dz = f64::from(pos[2]) - f64::from(origin[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 > r2 {
                continue;
            }
            let base_id = peek.map(|s| s.base).or_else(|| placed.map(|p| p.base));
            let form_type = base_id.and_then(|b| world.forms.sig(b));
            if let Some(allowed) = form_types {
                if !form_type.is_some_and(|ft| allowed.contains(&ft)) {
                    continue;
                }
            }
            if !world.is_enabled(id).unwrap_or(true) {
                continue;
            }
            if !seen.insert(id) {
                continue;
            }
            hits.push((
                d2,
                SpatialRefHit {
                    form_id: id,
                    base_id,
                    form_type,
                    pos,
                    distance: d2.sqrt() as f32,
                    is_actor,
                },
            ));
            continue;
        };

        if !pos.iter().all(|v| v.is_finite()) {
            continue;
        }
        let dx = f64::from(pos[0]) - f64::from(origin[0]);
        let dy = f64::from(pos[1]) - f64::from(origin[1]);
        let dz = f64::from(pos[2]) - f64::from(origin[2]);
        let d2 = dx * dx + dy * dy + dz * dz;
        if d2 > r2 || !seen.insert(id) {
            continue;
        }
        hits.push((
            d2,
            SpatialRefHit {
                form_id: id,
                base_id,
                form_type,
                pos,
                distance: d2.sqrt() as f32,
                is_actor,
            },
        ));
    }

    hits.sort_by(|(da, ha), (db, hb)| da.total_cmp(db).then(ha.form_id.cmp(&hb.form_id)));
    hits.truncate(max_count);
    hits.into_iter().map(|(_, h)| h).collect()
}

/// Fast deterministic spatial query returning loaded actors within `radius` sorted by `(distance, FormId)`.
pub fn actors_in_radius(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
    origin: [f32; 3],
    radius: f32,
    max_count: usize,
) -> Vec<SpatialRefHit> {
    query_loaded_spatial_on_world(
        &sim.world,
        phys,
        player,
        SpatialQuery {
            origin,
            radius,
            actors_only: true,
            form_types: None,
            placed_bases: None,
            max_count,
        },
    )
}

/// Fast deterministic spatial query returning loaded refs (placed, dynamic, moved, NPC, player)
/// within `radius` optionally filtered by 4-byte record signature, sorted by `(distance, FormId)`.
pub fn refs_in_radius(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
    origin: [f32; 3],
    radius: f32,
    form_types: Option<&[[u8; 4]]>,
    max_count: usize,
) -> Vec<SpatialRefHit> {
    query_loaded_spatial_on_world(
        &sim.world,
        phys,
        player,
        SpatialQuery {
            origin,
            radius,
            actors_only: false,
            form_types,
            placed_bases: None,
            max_count,
        },
    )
}

/// Sample the prepared LAND terrain triangle surface height at world `(x, y)` via
/// `fnv_world::land_surface::Surface::height_at`. Returns `None` indoors or on unloaded cells.
pub fn sample_terrain_height(phys: &PhysState, x: f32, y: f32) -> Option<f32> {
    if !x.is_finite() || !y.is_finite() {
        return None;
    }
    phys.terrain_z(x, y)
}

/// Authored region/biome metadata resolved at `(worldspace, x, y)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BiomeInfo {
    pub region_id: FormId,
    pub edid: Option<String>,
    pub map_name: Option<String>,
    pub priority: u8,
    pub is_border: bool,
}

/// Resolve the winning region/biome metadata at `(worldspace, pos)` using `fnv_world::sky::region_at`
/// paired with `fnv_game::data::RegionDef`.
pub fn get_biome(
    worldspace: u32,
    pos: [f32; 3],
    weather_regions: &[fnv_world::sky::RegionWeather],
    region_defs: Option<&HashMap<FormId, fnv_game::data::RegionDef>>,
    edid_of: Option<&HashMap<FormId, String>>,
) -> Option<BiomeInfo> {
    if !pos.iter().all(|v| v.is_finite()) {
        return None;
    }
    if let Some(rw) = fnv_world::sky::region_at(weather_regions, worldspace, pos[0], pos[1]) {
        let fid = FormId(rw.form_id);
        let def = region_defs.and_then(|m| m.get(&fid));
        return Some(BiomeInfo {
            region_id: fid,
            edid: edid_of.and_then(|m| m.get(&fid).cloned()),
            map_name: def.and_then(|d| d.map.as_ref().map(|(n, _)| n.clone())),
            priority: rw.priority,
            is_border: def.is_some_and(|d| d.border),
        });
    }
    // Fallback to map-named RegionDefs when no weather-overriding region covers the point.
    let defs = region_defs?;
    let ws = FormId(worldspace);
    let mut best: Option<(u8, FormId, &fnv_game::data::RegionDef)> = None;
    for (&fid, def) in defs {
        if def.world != Some(ws) || !def.contains(pos[0], pos[1]) {
            continue;
        }
        let prio = def.map.as_ref().map_or(0, |(_, p)| *p);
        let better = match best {
            None => true,
            Some((bp, bf, _)) => prio > bp || (prio == bp && fid < bf),
        };
        if better {
            best = Some((prio, fid, def));
        }
    }
    best.map(|(priority, region_id, def)| BiomeInfo {
        region_id,
        edid: edid_of.and_then(|m| m.get(&region_id).cloned()),
        map_name: def.map.as_ref().map(|(n, _)| n.clone()),
        priority,
        is_border: def.border,
    })
}

// ---------------------------------------------------------------------------
// 5. Layered Time-Scale (Bullet-Time / Time-Dilation / Freeze-Frame), Per-Frame
//    Vanilla Control Intercept (`consume_control`) & Safe Actor Ragdoll
// ---------------------------------------------------------------------------

/// Positive finite bounds for layered time-scale overrides [design].
pub const MIN_TIME_SCALE: f32 = 0.05;
pub const MAX_TIME_SCALE: f32 = 4.0;

/// Owner-keyed layered world & player time-scale modifiers (Code Mods 0.2 Phase 2B).
/// Empty-layer fast path preserves vanilla `sgtm` / Turbo / VATS untouched!
#[derive(Resource, Debug, Default, Clone)]
pub struct TimeScaleLayerState {
    pub ramps: BTreeMap<(String, String), (f32, f32, f32)>,
    pub world_scale: ScalarLayers,
    pub player_scale: ScalarLayers,
}

impl TimeScaleLayerState {
    pub fn is_empty(&self) -> bool {
        self.world_scale.is_empty() && self.player_scale.is_empty()
    }

    /// Set a layered world and/or player time-scale override (`0.05..=4.0`).
    /// Rejects non-finite values or values outside `(0.0, +inf)` (clamped to `[0.05, 4.0]` on fold).
    #[allow(clippy::too_many_arguments)]
    pub fn set_time_scale(
        &mut self,
        owner: &str,
        layer_name: &str,
        priority: i32,
        load_ordinal: u32,
        weight: f32,
        mode: BlendOp,
        world_scale: Option<f32>,
        player_scale: Option<f32>,
    ) -> bool {
        if owner.is_empty()
            || layer_name.is_empty()
            || !weight.is_finite()
            || !(0.0..=1.0).contains(&weight)
            || (world_scale.is_none() && player_scale.is_none())
        {
            return false;
        }
        let valid_scale = |o: Option<f32>| {
            o.is_none_or(|v| v.is_finite() && (mode == BlendOp::Add || v > 0.0))
        };
        if !valid_scale(world_scale) || !valid_scale(player_scale) {
            return false;
        }
        self.ramps.remove(&(owner.to_owned(), layer_name.to_owned()));
        let key = ModLayerKey::new(owner, layer_name);
        if let Some(ws) = world_scale {
            self.world_scale.set(
                key.clone(),
                ModLayer { priority, load_ordinal, weight, mode, value: ws },
            );
        } else {
            self.world_scale.clear_layer(owner, layer_name);
        }
        if let Some(ps) = player_scale {
            self.player_scale.set(
                key,
                ModLayer { priority, load_ordinal, weight, mode, value: ps },
            );
        } else {
            self.player_scale.clear_layer(owner, layer_name);
        }
        true
    }

    pub fn advance_blends(&mut self, dt: f32) {
        for ((owner, name), (value, target, remaining)) in &mut self.ramps {
            let t = if *remaining > 0.0 { (dt / *remaining).clamp(0.0, 1.0) } else { 1.0 };
            *value += (*target - *value) * t;
            *remaining = (*remaining - dt).max(0.0);
            if *remaining == 0.0 && *target == 1.0 {
                self.world_scale.clear_layer(owner, name);
                self.player_scale.clear_layer(owner, name);
                continue;
            }
            let layer = ModLayer { priority: 0, load_ordinal: 0, weight: 1.0, mode: BlendOp::Multiply, value: *value };
            self.world_scale.set(ModLayerKey::new(owner, name), layer);
            self.player_scale.set(ModLayerKey::new(owner, name), layer);
        }
        self.ramps.retain(|_, (_, target, remaining)| *target != 1.0 || *remaining > 0.0);
    }

    pub fn effective_world_scale(&self) -> f32 {
        self.world_scale.fold(1.0, MIN_TIME_SCALE, MAX_TIME_SCALE)
    }

    pub fn effective_player_scale(&self) -> f32 {
        self.player_scale.fold(1.0, MIN_TIME_SCALE, MAX_TIME_SCALE)
    }

    /// Compensation multiplier applied to `PlayerTimeScale` so the player runs at
    /// `effective_player_scale` while the world virtual clock runs at `effective_world_scale`
    /// (e.g. time-dilation: world 0.15, player 0.85 -> compensation = 5.667x).
    pub fn player_compensation(&self) -> f32 {
        if self.is_empty() {
            return 1.0;
        }
        let ws = self.effective_world_scale();
        let ps = if self.player_scale.is_empty() {
            ws
        } else {
            self.effective_player_scale()
        };
        (ps / ws).clamp(MIN_TIME_SCALE / MAX_TIME_SCALE, MAX_TIME_SCALE / MIN_TIME_SCALE)
    }

    pub fn clear_layer(&mut self, owner: &str, layer_name: &str) -> bool {
        self.ramps.remove(&(owner.to_owned(), layer_name.to_owned()));
        let mut removed = false;
        removed |= self.world_scale.clear_layer(owner, layer_name);
        removed |= self.player_scale.clear_layer(owner, layer_name);
        removed
    }

    pub fn retire_owner(&mut self, owner: &str) -> usize {
        self.ramps.retain(|(o, _), _| o != owner);
        self.world_scale.retire_owner(owner) + self.player_scale.retire_owner(owner)
    }
}

/// Parse a user/mod-facing vanilla control name into [`Control`] for `consume_control`.
pub fn parse_control_name(name: &str) -> Option<Control> {
    let norm = name.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
    Some(match norm.as_str() {
        "forward" => Control::Forward,
        "back" | "backward" => Control::Back,
        "left" | "slideleft" | "strafeleft" => Control::SlideLeft,
        "right" | "slideright" | "straferight" => Control::SlideRight,
        "attack" | "use" | "fire" => Control::Use,
        "activate" | "interact" => Control::Activate,
        "block" | "aim" | "ironsights" => Control::Block,
        "readyitem" | "reload" | "ready" => Control::ReadyItem,
        "sneak" | "crouch" | "crouchsneak" => Control::CrouchSneak,
        "run" | "walk" => Control::Run,
        "alwaysrun" => Control::AlwaysRun,
        "automove" => Control::AutoMove,
        "jump" => Control::Jump,
        "togglepov" | "pov" | "camera" => Control::TogglePov,
        "menumode" | "pipboy" => Control::MenuMode,
        "rest" | "wait" => Control::Rest,
        "vats" => Control::Vats,
        "hotkey1" => Control::Hotkey1,
        "ammoswap" | "hotkey2" => Control::AmmoSwap,
        "hotkey3" => Control::Hotkey3,
        "hotkey4" => Control::Hotkey4,
        "hotkey5" => Control::Hotkey5,
        "hotkey6" => Control::Hotkey6,
        "hotkey7" => Control::Hotkey7,
        "hotkey8" => Control::Hotkey8,
        "quicksave" => Control::QuickSave,
        "quickload" => Control::QuickLoad,
        "grab" => Control::Grab,
        "sprint" => Control::Sprint,
        "lowerweapon" => Control::LowerWeapon,
        "pipboyglance" => Control::PipBoyGlance,
        "photomode" => Control::PhotoMode,
        _ => return None,
    })
}

/// Per-frame vanilla control intercept state (`consume_control(owner, control_name)`).
/// Scripts run after input and before the HUD and pause menu. A prompt request
/// applies to this draw. A pause request applies to the next input sample.
/// Persistent control blocks last until explicitly released or their owner retires.
#[derive(Resource, Debug, Default, Clone)]
pub struct ControlConsumeState {
    pub wheel: [bool; 2],
    entries: Vec<(String, Control)>,
    gunfire: Vec<String>,
    crosshair: Vec<String>,
    prompts: BTreeMap<(u32, String), crate::reticle::Prompt>,
    /// Persistent game-controls.set-blocked requests survive frame and menu changes.
    blocked: Vec<(String, Control)>,
    prompt: Vec<String>,
    pause: PauseHold,
}

#[derive(Debug, Default, Clone)]
struct PauseHold {
    asked: Vec<String>,
    held: Vec<String>,
    presses: u8,
    last: f64,
}

impl ControlConsumeState {
    /// Whether there are no frame requests to advance. Persistent blocks are separate.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
            && !self.wheel.contains(&true)
            && self.gunfire.is_empty()
            && self.crosshair.is_empty()
            && self.prompts.is_empty()
            && self.prompt.is_empty()
            && self.pause.asked.is_empty()
            && self.pause.held.is_empty()
    }

    pub fn request_prompt(
        &mut self,
        order: u32,
        owner: String,
        prompt: crate::reticle::Prompt,
    ) {
        self.prompts.insert((order, owner), prompt);
    }

    pub fn requested_prompt(&self) -> Option<&crate::reticle::Prompt> {
        self.prompts.first_key_value().map(|(_, prompt)| prompt)
    }

    pub fn wheel_consumed(&self, delta: f32) -> bool {
        delta != 0.0 && self.wheel[usize::from(delta > 0.0)]
    }

    pub fn holds_gunfire(&self) -> bool {
        !self.gunfire.is_empty()
    }

    pub fn holds_crosshair_off(&self) -> bool {
        !self.crosshair.is_empty()
    }

    pub fn holds_prompt_off(&self) -> bool {
        !self.prompt.is_empty()
    }

    /// Release the previous draw's prompt before the next tile snapshot.
    pub fn clear_prompt(&mut self) {
        self.prompt.clear();
    }

    /// Travel and leaving play end both requests, including the pause press count.
    pub fn clear_menu_requests(&mut self) {
        self.clear_prompt();
        self.pause = PauseHold::default();
    }

    /// Count only presses that would otherwise open pause. The third gets through
    /// if consecutive presses are at most three real seconds apart [design].
    pub fn takes_pause_press(&mut self, now: f64) -> bool {
        let pause = &mut self.pause;
        if pause.held.is_empty() {
            return false;
        }
        if now - pause.last > 3.0 {
            pause.presses = 0;
        }
        pause.last = now;
        if pause.presses >= 2 {
            pause.presses = 0;
            return false;
        }
        pause.presses += 1;
        true
    }

    /// Request a one-shot control, gunfire, crosshair, prompt or pause suppression.
    pub fn consume_control(&mut self, owner: &str, control_name: &str) -> bool {
        if owner.is_empty() {
            return false;
        }
        let name = control_name.trim();
        let holders = if name.eq_ignore_ascii_case("gunfire") {
            &mut self.gunfire
        } else if name.eq_ignore_ascii_case("crosshair") {
            &mut self.crosshair
        } else if name.eq_ignore_ascii_case("prompt") {
            &mut self.prompt
        } else if name.eq_ignore_ascii_case("pause") {
            &mut self.pause.asked
        } else {
            return parse_control_name(name).is_some_and(|control| self.consume(owner, control));
        };
        if !holders.iter().any(|o| o == owner) {
            holders.push(owner.to_owned());
        }
        true
    }

    /// Suppress `control` for the current frame only.
    pub fn consume(&mut self, owner: &str, control: Control) -> bool {
        if owner.is_empty() {
            return false;
        }
        if !self.entries.iter().any(|(o, c)| o == owner && *c == control) {
            self.entries.push((owner.to_string(), control));
        }
        true
    }

    #[inline]
    pub fn is_consumed(&self, control: Control) -> bool {
        self.entries.iter().any(|(_, c)| *c == control) || self.is_blocked(control)
    }

    /// Whether a mod holds `control` shut (#8669).
    #[inline]
    pub fn is_blocked(&self, control: Control) -> bool {
        self.blocked.iter().any(|(_, c)| *c == control)
    }

    /// Hold `control` shut for `owner` (`on`) or let it go (#8669).
    pub fn set_blocked(&mut self, owner: &str, control: Control, on: bool) {
        self.blocked.retain(|(o, c)| !(o == owner && *c == control));
        if on && !owner.is_empty() {
            self.blocked.push((owner.to_string(), control));
        }
    }

    /// After activation, keep last frame's pause request through the UI pass,
    /// even when the mod closes its menu on this press and stops asking.
    pub fn clear_frame(&mut self) {
        self.wheel = [false; 2];
        self.prompts.clear();
        self.entries.clear();
        self.gunfire.clear();
        self.crosshair.clear();
        self.prompt.clear();
        std::mem::swap(&mut self.pause.held, &mut self.pause.asked);
        self.pause.asked.clear();
    }

    /// Retire all requests and blocks owned by `owner`.
    pub fn retire_owner(&mut self, owner: &str) -> usize {
        let before = self.entries.len() + self.blocked.len() + self.prompts.len();
        self.entries.retain(|(o, _)| o != owner);
        self.prompts.retain(|(_, o), _| o != owner);
        self.blocked.retain(|(o, _)| o != owner);
        let mut removed = before - self.entries.len() - self.blocked.len() - self.prompts.len();
        for holders in [
            &mut self.gunfire,
            &mut self.crosshair,
            &mut self.prompt,
            &mut self.pause.asked,
            &mut self.pause.held,
        ] {
            let before = holders.len();
            holders.retain(|o| o != owner);
            removed += before - holders.len();
        }
        removed
    }
}

pub fn clear_consumed_controls(
    mut consumed: ResMut<ControlConsumeState>,
    script: Option<Res<crate::script::ScriptState>>,
) {
    if consumed.is_empty() && consumed.blocked.is_empty() {
        return;
    }
    if !super::host_active_or_standalone(script) {
        // The last host went away before it could publish owner retirements.
        *consumed = ControlConsumeState::default();
    } else if !consumed.is_empty() {
        consumed.clear_frame();
    }
}

/// Why [`set_ragdoll`] refused a target reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RagdollError {
    InvalidOrUnloaded,
    NotAnActor,
    PlayerUnsupported,
    ActorDead,
    CannotKnockDown,
}

/// Safely toggle live actor ragdoll state via `fnv_game::unconscious` with strict guardrails
/// requiring a loaded live NPC body in [`PhysState::npcs`] and rejecting invalid, unloaded,
/// non-actor, player, or dead references.
pub fn set_ragdoll(
    sim: &SimState,
    phys: &PhysState,
    game: &mut fnv_game::Game<'_>,
    target_ref: FormId,
    enabled: bool,
) -> Result<bool, RagdollError> {
    if target_ref == FormId::PLAYER_REF {
        return Err(RagdollError::PlayerUnsupported);
    }
    if target_ref.0 == 0 || !sim.present(target_ref.0) || !phys.npcs.contains_key(&target_ref.0) {
        return Err(RagdollError::InvalidOrUnloaded);
    }
    if !sim.is_actor(target_ref.0) {
        return Err(RagdollError::NotAnActor);
    }
    if game.is_dead(target_ref) {
        return Err(RagdollError::ActorDead);
    }
    if enabled {
        if !game.can_knock_down(target_ref) {
            return Err(RagdollError::CannotKnockDown);
        }
        Ok(game.knock_down(target_ref, None, [0.0; 3]))
    } else if game.knockout(target_ref).is_some() {
        game.end_knockout(target_ref);
        Ok(true)
    } else {
        Ok(false)
    }
}


/// Collect loaded spatial candidates before entering `with_world` in `run_scripts`.
pub fn collect_spatial_candidates(
    sim: &SimState,
    phys: &PhysState,
    player: Option<&Player>,
) -> Vec<SpatialCandidate> {
    collect_loaded_candidates(sim, phys, player)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_refs_applies_the_cutoff_in_cell_order() {
        use crate::phys::cells::PhysCell;

        let sim = SimState::over_placed([crate::sim::placed_ref(0x300), crate::sim::placed_ref(0x301)]);
        let mut phys = PhysState::default();
        // Insert the later cell first. Its lower ID would win a distance tie.
        for (cell, id) in [(PhysCell::Exterior(2, 0), 0x300), (PhysCell::Exterior(1, 0), 0x301)] {
            phys.insert_ref_cell_for_test(id, cell);
            phys.cells.entry(cell).or_default().refs.push(id);
        }
        // Missing records still count against the scan budget.
        let first = PhysCell::Exterior(0, 0);
        phys.cells.entry(first).or_default().refs.extend(0x1000..0x1000 + 65_535);
        let rows = query_loaded_spatial_on_world(
            &sim.world,
            &phys,
            None,
            SpatialQuery {
                origin: [0.0; 3],
                radius: 1.0,
                actors_only: false,
                form_types: None,
                placed_bases: Some(&[0x100]),
                max_count: 2,
            },
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].form_id, FormId(0x301));
    }

    #[test]
    fn lazy_spatial_query_matches_precollected_candidates() {
        use crate::phys::cells::PhysCell;
        use crate::phys::NpcBody;
        use fnv_sim::refs::{PlacedRef, FLAG_INITIALLY_DISABLED};

        let mk = |id: u32, sig: [u8; 4], base: u32, pos: [f32; 3], flags: u32| PlacedRef {
            sig,
            base: FormId(base),
            cell: Some(FormId(1)),
            stored_in: Some(FormId(1)),
            flags,
            pos,
            ..crate::sim::placed_ref(id)
        };

        let placed = [
            mk(0x100, *b"ACHR", 0x10, [100.0, 0.0, 0.0], 0),
            mk(0x101, *b"ACHR", 0x10, [100.0, 0.0, 0.0], 0),
            mk(0x102, *b"ACHR", 0x10, [20.0, 0.0, 0.0], FLAG_INITIALLY_DISABLED),
            mk(0x103, *b"ACHR", 0x10, [500.0, 0.0, 0.0], 0),
            mk(0x200, *b"REFR", 0x20, [50.0, 0.0, 0.0], 0),
        ];
        let sim = SimState::over_placed(placed);
        let mut phys = PhysState::default();
        let cell = PhysCell::Interior(1);
        for id in [0x100, 0x101, 0x102, 0x103, 0x200] {
            phys.insert_ref_cell_for_test(id, cell);
            phys.cells.entry(cell).or_default().refs.push(id);
        }
        // Actor 0x101 also exists in phys.npcs at a moved position (closer than 0x100) to verify
        // live NPC feet override placed pos and deduplicate across phys.npcs + phys.ref_cell.
        let ch = phys.world.add_character(0x101, fnv_phys::CharacterParams::default(), [40.0, 0.0, 0.0]);
        phys.npcs.insert(
            0x101,
            NpcBody {
                prev_feet: ch.feet,
                ch,
                velocity: [0.0; 2],
                script_vel: Default::default(),
                jump: false,
                sink: 0.0,
                lift: Default::default(),
                standing_height: 128.0,
                sneak_crouch: false,
            },
        );
        let player = Player {
            heading: 0.0,
            pitch: 0.0,
            eye_height: 100.0,
            feet: [0.0, 0.0, 0.0],
            body_eye: None,
            body_view: None,
            placed: None,
        };

        let precollected = collect_spatial_candidates(&sim, &phys, Some(&player));
        let expected_actors = filter_and_sort_spatial(precollected.clone(), [0.0; 3], 200.0, true, None, 10);
        let actual_actors = actors_in_radius(&sim, &phys, Some(&player), [0.0; 3], 200.0, 10);
        assert_eq!(actual_actors, expected_actors);
        assert_eq!(
            actual_actors.iter().map(|h| h.form_id).collect::<Vec<_>>(),
            vec![FormId::PLAYER_REF, FormId(0x101), FormId(0x100)]
        );

        let rows = query_loaded_spatial_on_world(
            &sim.world,
            &phys,
            Some(&player),
            SpatialQuery {
                origin: [0.0; 3],
                radius: 200.0,
                actors_only: false,
                form_types: None,
                placed_bases: Some(&[0x10]),
                max_count: 1,
            },
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].form_id, FormId(0x101));
        let expected_refs = filter_and_sort_spatial(precollected, [0.0; 3], 200.0, false, None, 10);
        let actual_refs = refs_in_radius(&sim, &phys, Some(&player), [0.0; 3], 200.0, None, 10);
        assert_eq!(actual_refs, expected_refs);
        assert_eq!(
            actual_refs.iter().map(|h| h.form_id).collect::<Vec<_>>(),
            vec![FormId::PLAYER_REF, FormId(0x101), FormId(0x200), FormId(0x100)]
        );
    }
}
