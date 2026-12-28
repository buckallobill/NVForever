//! Unified first-class rigid-body vehicle physics for Code Mods 0.2 Phase 2D
//! (`DriveKind::{Wheeled, Tracked, Bike, HoverBoat, VtolAircraft}`).
//!
//! Runs inside [`PhysWorld::step`] once per fixed substep (across regular, seated, and
//! noclip player branches — never double-stepped). All public coordinates, extents,
//! radii, and velocities are in Fallout New Vegas game units (Z-up, +Y forward, +X right),
//! converted internally to Rapier metres via `self.k = 1.0 / params.units_per_metre`.

use crate::layers;
use crate::world::{Filter, Key, Owner, PhysWorld};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// Dedicated synthetic FormID range for vehicle physics bodies (strictly below
/// `CODEMOD_RUNTIME_FORM_BASE = 0xFE7F_8000` and above `CODEMOD_RECIPE_FORM_END = 0xFE7F_6000`).
pub const VEHICLE_PHYS_ID_BASE: u32 = 0xFE7F_6000;

pub const MAX_VEHICLES_IN_WORLD: usize = 128;
pub const MAX_VEHICLE_WHEELS: usize = 8;
pub const MAX_VEHICLE_LINVEL_MPS: f32 = 120.0;
pub const MAX_VEHICLE_ANGVEL_RAD: f32 = 12.0;
pub const MAX_VEHICLE_FORCE_N: f32 = 1_000_000.0;
pub const MAX_VEHICLE_TORQUE_NM: f32 = 500_000.0;
pub const MAX_IMPACT_EVENTS_PER_WORLD: usize = 64;
pub const DEFAULT_IMPACT_IMPULSE_NS: f32 = 350.0;
pub const MAX_AI_WAYPOINTS: usize = 64;
pub const MAX_VEHICLE_JOINTS_IN_WORLD: usize = 128;
pub const MAX_AI_EVENTS_PER_WORLD: usize = 64;
pub const MAX_JOINT_EVENTS_PER_WORLD: usize = 64;

/// [design] A loose thing lighter than this (Havok mass) is no ground for a wheel.
const ROLLED_OVER: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DriveKind {
    Wheeled,
    Tracked,
    Bike,
    HoverBoat,
    VtolAircraft,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelSpec {
    /// Wheel suspension mount in vehicle-local game units (+X right, +Y forward, +Z up).
    pub mount: [f32; 3],
    /// Wheel radius in game units (> 0).
    pub radius: f32,
    /// Maximum suspension travel in game units (> 0).
    pub travel: f32,
    /// Suspension spring stiffness (N/m).
    pub stiffness: f32,
    /// Suspension damper coefficient (N·s/m).
    pub damping: f32,
    pub steerable: bool,
    pub driven: bool,
    /// Maximum steering angle in radians (`0.0..=1.2`).
    pub max_steer_rad: f32,
    /// Tire friction coefficient (`0.1..=5.0`).
    pub grip: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleTuning {
    /// Total peak drive force across driven wheels or thrust (Newtons).
    pub engine_force: f32,
    /// Total peak braking force across all wheels (Newtons).
    pub brake_force: f32,
    /// Soft top speed in game units/s.
    pub max_speed_units: f32,
    /// Anti-roll bar stiffness (N/m across left/right wheel compression delta).
    pub anti_roll: f32,
    /// Maximum lean angle for `DriveKind::Bike` (radians).
    pub bike_lean_max_rad: f32,
    /// Target hover cushion clearance above water/ground for `DriveKind::HoverBoat` (game units).
    pub hover_height: f32,
    /// Buoyancy multiplier relative to gravity for `DriveKind::HoverBoat`.
    pub buoyancy_strength: f32,
    /// Peak collective vertical lift force for `DriveKind::VtolAircraft` (Newtons).
    /// At `lift == 0.0`, 50% of this value is applied (so `2 * mass * g` hovers cleanly at `lift == 0`).
    pub vtol_lift_force: f32,
    /// Pitch/roll/yaw control torque magnitude for `DriveKind::VtolAircraft` (N·m).
    pub vtol_torque: f32,
    /// Linear aerodynamic/rolling damping coefficient (1/s).
    pub linear_drag: f32,
    /// Angular damping coefficient (1/s).
    pub angular_drag: f32,
    /// Minimum collision impulse (N·s) required to emit a [`VehicleImpact`].
    pub impact_threshold: f32,
}

impl Default for VehicleTuning {
    fn default() -> Self {
        Self {
            engine_force: 14_000.0,
            brake_force: 22_000.0,
            max_speed_units: 1400.0,
            anti_roll: 4_000.0,
            bike_lean_max_rad: 0.45,
            hover_height: 28.0,
            buoyancy_strength: 1.8,
            vtol_lift_force: 22_000.0,
            vtol_torque: 5_000.0,
            linear_drag: 0.18,
            angular_drag: 1.6,
            impact_threshold: DEFAULT_IMPACT_IMPULSE_NS,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleSpawnSpec {
    pub drive_kind: DriveKind,
    /// Chassis mass in kg (`10.0..=100_000.0`).
    pub mass: f32,
    /// Chassis box collider half-extents in game units.
    pub half_extents: [f32; 3],
    /// Local center-of-mass offset in game units.
    pub com_offset: [f32; 3],
    pub wheels: Vec<WheelSpec>,
    pub tuning: VehicleTuning,
    /// Initial world position in game units.
    pub position: [f32; 3],
    /// Initial world orientation quaternion `[x, y, z, w]`.
    pub rotation: [f32; 4],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleControls {
    pub throttle: f32,
    pub steer: f32,
    pub brake: f32,
    pub handbrake: bool,
    pub pitch: f32,
    pub roll: f32,
    pub lift: f32,
}

impl VehicleControls {
    pub fn sanitized(self) -> Self {
        let clamp = |v: f32, lo: f32, hi: f32| if v.is_finite() { v.clamp(lo, hi) } else { 0.0 };
        Self {
            throttle: clamp(self.throttle, -1.0, 1.0),
            steer: clamp(self.steer, -1.0, 1.0),
            brake: clamp(self.brake, 0.0, 1.0),
            handbrake: self.handbrake,
            pitch: clamp(self.pitch, -1.0, 1.0),
            roll: clamp(self.roll, -1.0, 1.0),
            lift: clamp(self.lift, -1.0, 1.0),
        }
    }
}

/// Ground under a wheel. Unclassified contacts preserve the road tuning.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WheelSurface {
    #[default]
    Road,
    Dirt,
    Rock,
    Sand,
}

impl WheelSurface {
    // Fallout3HavokMaterial uses banks of 32 for platform and stair variants.
    // Solid concrete/stone (0) includes paved roads. Heavy stone and broken
    // concrete are rougher. See fnv_actor::anim_sounds::footstep_family.
    pub(crate) fn from_material(code: Option<u32>) -> Self {
        match code.filter(|&c| c < 128).map(|c| c % 32) {
            Some(2 | 4) => Self::Dirt,
            Some(10 | 19) => Self::Rock,
            Some(18) => Self::Sand,
            _ => Self::Road,
        }
    }

    // HNAM alone conflates asphalt with broken concrete and bare rock with
    // pavement. Prefer the drawn diffuse's basename, then the LTEX editor ID.
    pub(crate) fn from_land(code: Option<u32>, texture: &fnv_world::land::LandTexture) -> Self {
        for name in [texture.diffuse.as_deref(), texture.edid.as_deref()].into_iter().flatten() {
            let name = name.rsplit(['/', '\\']).next().unwrap_or_default().to_ascii_lowercase();
            if name.contains("asphalt") {
                return Self::Road;
            }
            // GravelRoadWasteland01 uses the sand material (18).
            if name.contains("sandstone") {
                return Self::Rock;
            }
            if name.contains("gravel") || name.contains("sand") {
                return Self::Sand;
            }
            if name.contains("dirt") {
                return Self::Dirt;
            }
            // RockCanyonRubble and RocksPebbles are authored as dirt.
            if name.contains("rock") && !matches!(code, Some(2 | 4 | 18)) {
                return Self::Rock;
            }
        }
        Self::from_material(code)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Road => "road",
            Self::Dirt => "dirt",
            Self::Rock => "rock",
            Self::Sand => "sand",
        }
    }

    // Grip multiplier, rolling resistance coefficient and slip-angle stretch.
    // Loose ground consumes more drive force and reaches the combined slip
    // limit sooner. Its lateral force also builds and peaks at a larger slip
    // angle (about 11 deg on paving, 22 on dirt), so the car slides sideways
    // further before the tires bite instead of only running wide.
    fn tire_coefficients(self) -> (f32, f32, f32) {
        match self {
            Self::Road => (1.0, 0.015, 1.0),
            Self::Rock => (0.82, 0.045, 1.2),
            Self::Dirt => (0.64, 0.085, 2.0),
            Self::Sand => (0.50, 0.13, 2.2),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelTelemetry {
    pub surface: WheelSurface,
    pub grounded: bool,
    /// Combined skid severity (0..=1) from lateral angle, spin/lock and excess
    /// tire force demand. Even an undriven wheel can reach 1 in a sideways slide.
    pub slip: f32,
    pub travel: f32,
    pub contact_pos: [f32; 3],
    pub spin_rad: f32,
    /// How fast it turns, radians a second, positive rolling forward.
    pub spin_speed: f32,
    /// Vertical normal load on the tire contact patch in Newtons.
    pub normal_load: f32,
    /// Tire lateral slip angle in radians (signed).
    pub slip_angle: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleTelemetry {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub linear_vel: [f32; 3],
    pub angular_vel: [f32; 3],
    pub speed_kmh: f32,
    pub rpm: f32,
    /// Current automatic gear (`-1` = R, `0` = N, `1..=5` = forward).
    pub gear: i8,
    /// Smoothed effective steering input (`-1..=1`).
    pub steer_smoothed: f32,
    pub altitude: f32,
    pub submerged: f32,
    pub wheels: Vec<WheelTelemetry>,
}

impl VehicleTelemetry {
    /// Count grounded wheels by surface, breaking ties in mount order.
    pub fn dominant_surface(&self) -> WheelSurface {
        let mut best = WheelSurface::Road;
        let mut count = 0;
        for wheel in self.wheels.iter().filter(|w| w.grounded) {
            let votes = self.wheels.iter().filter(|w| w.grounded && w.surface == wheel.surface).count();
            if votes > count {
                best = wheel.surface;
                count = votes;
            }
        }
        best
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleImpact {
    pub vehicle_id: u32,
    pub hit_ref: Option<u32>,
    /// Other chassis id, normal approach speed and this body's measured velocity change (m/s).
    pub chassis_contact: Option<(u32, f32, f32)>,
    pub solver_velocities: Option<[[f32; 3]; 2]>,
    pub impulse: f32,
    /// Sum of the contact impulses (N·s) over every point of this contact pair in the
    /// step (`impulse` is the largest single point). Damage uses this one.
    pub total_impulse: f32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
}

/// A vehicle-vs-actor hit detected during physics stepping, carrying vehicle speed and mass
/// for impact-band, knockback/ragdoll, gore, and momentum-exchange resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleActorHit {
    pub vehicle_id: u32,
    pub actor_id: u32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub vehicle_vel_mps: [f32; 3],
    pub vehicle_mass_kg: f32,
}

/// An actor hit found by [`PhysWorld::sweep_actors_box`] (used by the kinematic motorcycle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SweptActorHit {
    pub actor_id: u32,
    pub point: [f32; 3],
    pub normal: [f32; 3],
    pub t: f32,
}

/// Autonomous waypoint-following plan for a vehicle (Phase 2D.1).
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleAiDrive {
    /// World-space waypoints in game units (`1..=MAX_AI_WAYPOINTS`).
    pub waypoints: Vec<[f32; 3]>,
    /// Target maximum speed in km/h (consistent with [`VehicleTelemetry::speed_kmh`]).
    pub max_speed_kmh: f32,
    /// When true, wraps from the last waypoint back to index 0 continuously.
    pub loop_route: bool,
    /// Horizontal arrival distance threshold in game units (> 0).
    pub arrival_radius: f32,
    /// Optional cruise altitude (world Z in game units) for `DriveKind::VtolAircraft`.
    pub cruise_altitude: Option<f32>,
    pub current_waypoint: usize,
    pub completed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleAiArrived {
    pub vehicle_id: u32,
    pub waypoint_index: u32,
    pub completed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointKind {
    Hitch,
    TowChain,
    Winch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointTarget {
    Vehicle(u32),
    WorldRef(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleJointSpec {
    pub kind: VehicleJointKind,
    pub vehicle_a: u32,
    pub target: VehicleJointTarget,
    /// Local anchor on `vehicle_a` in game units.
    pub anchor_a: [f32; 3],
    /// Local anchor on `target` in game units.
    pub anchor_b: [f32; 3],
    /// Initial slack/rest length in game units (`>= 0.0`).
    pub rest_length: f32,
    /// Force threshold in Newtons at which the joint snaps (`0.0` = unbreakable).
    pub break_force: f32,
    /// Winch reel rate in game units/s (`>= 0.0`).
    pub winch_speed: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VehicleJointBreakReason {
    Overstressed,
    EndpointRemoved,
}

impl VehicleJointBreakReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Overstressed => "overstressed",
            Self::EndpointRemoved => "endpoint-removed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VehicleJointBroken {
    pub joint_id: u64,
    pub vehicle_a: u32,
    pub reason: VehicleJointBreakReason,
}

#[derive(Clone)]
pub(crate) struct ActiveVehicleJoint {
    pub spec: VehicleJointSpec,
    pub body_a: RigidBodyHandle,
    pub body_b: RigidBodyHandle,
    pub rapier_joint: Option<ImpulseJointHandle>,
    pub current_rest_length_u: f32,
    pub target_rest_length_u: f32,
}

#[derive(Clone, Copy, Debug)]
struct PendingForce {
    force_n: [f32; 3],
    local_point_units: [f32; 3],
}

/// A box of a vehicle that only weapon fire meets ([`PhysWorld::set_vehicle_shot_boxes`]): in
/// the vehicle's own axes (x right, y ahead, z up) about its origin, game units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotBox {
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
}

/// Where a ray from `o` along `d` enters the box of half extents `half` about the origin: how
/// far along, and the side's outward normal. `None` when it misses, or starts inside.
fn enters_box(o: Vector, d: Vector, half: Vector) -> Option<(f32, Vector)> {
    let (mut near, mut far, mut normal) = (f32::NEG_INFINITY, f32::INFINITY, Vector::ZERO);
    for (axis, o, d, half) in [(Vector::X, o.x, d.x, half.x), (Vector::Y, o.y, d.y, half.y), (Vector::Z, o.z, d.z, half.z)] {
        if d.abs() < 1e-9 {
            if o.abs() > half {
                return None;
            }
            continue;
        }
        let (a, b) = ((-half - o) / d, (half - o) / d);
        if a.min(b) > near {
            near = a.min(b);
            normal = axis * -d.signum();
        }
        far = far.min(a.max(b));
    }
    (near >= 0.0 && near <= far).then_some((near, normal))
}

#[derive(Clone)]
pub(crate) struct VehicleBody {
    power_limit: f32,
    pub body: RigidBodyHandle,
    pub collider: ColliderHandle,
    pub spec: VehicleSpawnSpec,
    pub controls: VehicleControls,
    pub ai_drive: Option<VehicleAiDrive>,
    pub occupants: BTreeSet<u32>,
    pub wheel_state: Vec<WheelTelemetry>,
    prev_compression_m: Vec<f32>,
    wheel_omega: Vec<f32>,
    pub rpm: f32,
    pub gear: i8,
    shift_timer: f32,
    smoothed_steer: f32,
    pub altitude: f32,
    pub submerged: f32,
    pending_forces: Vec<PendingForce>,
    pending_torques: Vec<[f32; 3]>,
    /// A co-op guest's stand-in for the host's vehicle ([`PhysWorld::set_vehicle_proxy_pose`]):
    /// kinematic, placed where the host says, never driven or dented here.
    pub proxy: bool,
    pub(crate) before_solve: Vector,
    /// The gravity scale to give back once the ground under it is loaded again.
    ground_hold: Option<f32>,
    stream_hold: bool,
    /// Reference colliders that belong to this vehicle (its VATS box): its own wheel and
    /// height rays pass through them ([`PhysWorld::set_vehicle_own_refs`]).
    pub own_refs: BTreeSet<u32>,
    shot_boxes: Vec<ShotBox>,
}

const GEAR_RATIOS: [f32; 5] = [3.40, 2.20, 1.52, 1.12, 0.86];
const GEAR_FORCE_MULT: [f32; 5] = [1.00, 0.74, 0.56, 0.44, 0.35];
const REVERSE_RATIO: f32 = 3.10;
const IDLE_RPM: f32 = 850.0;
const REDLINE_RPM: f32 = 6200.0;
// Off the throttle the box shifts up from here, so a car rolling downhill does not sit in first.
// High enough that the next gear lands above the downshift point: no hunting.
const COAST_UPSHIFT_RPM: f32 = 3600.0;

fn track_target(throttle: f32, steer: f32, x: f32, top: f32) -> f32 {
    let turn = steer * top.min(3.0);
    (throttle * (top - turn.abs()) - x.signum() * turn).clamp(-top, top)
}

#[test]
fn tracked_pivot_and_reverse() {
    assert_eq!(track_target(0.0, 1.0, -1.0, 15.0), 3.0);
    assert_eq!(track_target(0.0, 1.0, 1.0, 15.0), -3.0);
    assert_eq!(track_target(-1.0, 0.0, 1.0, 15.0), -15.0);
    assert!(track_target(1.0, 0.5, -1.0, 15.0) > track_target(1.0, 0.5, 1.0, 15.0));
}

/// Simplified Pacejka Magic Formula normalized lateral grip curve in `[-1, 1]`.
/// Peaks near `|slip_rad| ≈ 0.19 rad` (~11°), then falls off smoothly past the peak
/// so wheeled vehicles break into controllable, catchable slides instead of rails.
pub fn pacejka_lateral(slip_rad: f32) -> f32 {
    const B: f32 = 7.0;
    const C: f32 = 1.65;
    const E: f32 = -0.20;
    let s = slip_rad.clamp(-std::f32::consts::FRAC_PI_2, std::f32::consts::FRAC_PI_2);
    let bx = B * s;
    let inner = bx - E * (bx - bx.atan());
    (C * inner.atan()).sin()
}

/// Load-sensitive friction multiplier: marginal tire grip drops slightly as vertical
/// load rises above nominal static wheel load, giving authentic weight-transfer balance.
fn load_sensitive_mu(base_grip: f32, normal_load: f32, nominal_load: f32) -> f32 {
    let ratio = (normal_load / nominal_load.max(1.0)).clamp(0.0, 3.0);
    let sens = (1.0 - 0.12 * (ratio - 1.0)).clamp(0.65, 1.15);
    base_grip.clamp(0.1, 5.0) * sens
}

/// Normalized engine torque curve (`0..=1`) peaking at mid-range RPM (~4200 RPM)
/// with soft rev-limiter roll-off past `REDLINE_RPM`.
fn engine_torque_curve(rpm: f32) -> f32 {
    if rpm <= IDLE_RPM {
        0.74
    } else if rpm <= 4200.0 {
        let t = (rpm - IDLE_RPM) / (4200.0 - IDLE_RPM);
        0.74 + 0.26 * (1.0 - (1.0 - t) * (1.0 - t))
    } else if rpm <= REDLINE_RPM {
        let t = (rpm - 4200.0) / (REDLINE_RPM - 4200.0);
        1.0 - 0.20 * t * t
    } else {
        let over = ((rpm - REDLINE_RPM) / 450.0).clamp(0.0, 1.0);
        0.80 * (1.0 - over)
    }
}

fn finite3(v: [f32; 3]) -> bool {
    v.iter().all(|x| x.is_finite())
}

fn sanitize_quat(q: [f32; 4]) -> Option<Rotation> {
    if !q.iter().all(|x| x.is_finite()) {
        return None;
    }
    let max_abs = q.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    if max_abs == 0.0 {
        return Some(Rotation::IDENTITY);
    }
    let s = [q[0] / max_abs, q[1] / max_abs, q[2] / max_abs, q[3] / max_abs];
    let s_len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2] + s[3] * s[3]).sqrt();
    if max_abs < 1e-4 && max_abs * s_len < 1e-4 {
        return Some(Rotation::IDENTITY);
    }
    let inv = s_len.recip();
    Some(Rotation::from_xyzw(s[0] * inv, s[1] * inv, s[2] * inv, s[3] * inv))
}

fn clamp_vec3(v: Vector, max_len: f32) -> Vector {
    if !v.is_finite() {
        return Vector::ZERO;
    }
    let max_abs = v.x.abs().max(v.y.abs()).max(v.z.abs());
    if max_abs == 0.0 {
        return v;
    }
    let s = v / max_abs;
    let s_len = s.length();
    let len = max_abs * s_len;
    if !len.is_finite() || len > max_len {
        s * (max_len / s_len)
    } else {
        v
    }
}

/// A car's body seen from above: its middle, which ways are right and forward, and half its width and length.
#[derive(Clone, Copy, Debug)]
struct Outline {
    middle: Vector,
    right: Vector,
    forward: Vector,
    half: [f32; 2],
}

impl Outline {
    /// `None` for one that does not stand on its wheels, more or less.
    fn new(pose: &Pose, half: [f32; 2]) -> Option<Self> {
        let up = pose.rotation * Vector::new(0.0, 0.0, 1.0);
        let along = pose.rotation * Vector::new(0.0, 1.0, 0.0);
        let forward = Vector::new(along.x, along.y, 0.0).try_normalize().filter(|_| up.z > UPRIGHT)?;
        let middle = Vector::new(pose.translation.x, pose.translation.y, 0.0);
        Some(Self { middle, right: Vector::new(forward.y, -forward.x, 0.0), forward, half })
    }

    /// The level way out of each other, from this one to `other`. `None` where they are into each other
    /// by more than half a car's width: there one is on top of the other, not beside it.
    fn way_out(&self, other: &Self) -> Option<Vector> {
        let between = other.middle - self.middle;
        let reach = |o: &Self, axis: Vector| o.half[0] * o.right.dot(axis).abs() + o.half[1] * o.forward.dot(axis).abs();
        let (into, axis) = [self.right, self.forward, other.right, other.forward].into_iter()
            .map(|axis| (reach(self, axis) + reach(other, axis) - between.dot(axis).abs(), axis))
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        (into <= self.half[0].min(other.half[0]))
            .then(|| if between.dot(axis) < 0.0 { -axis } else { axis })
    }
}

/// Turns the contacts of two cars that ran into each other level. Their bodies are flat boxes, so where one
/// was a little higher (a slope, a bump, a nose dipping under the brakes) the solver's shortest way out was
/// up: the one rode over the other.
pub(crate) struct Meeting<'a> {
    pub vehicles: &'a BTreeMap<u32, VehicleBody>,
    pub k: f32,
}

impl Meeting<'_> {
    fn outline(&self, c: &ContactModificationContext, handle: ColliderHandle) -> Option<Outline> {
        let collider = c.colliders.get(handle)?;
        let Some(Owner::Ref { form_id, .. }) = Owner::decode(collider.user_data) else { return None };
        let v = self.vehicles.get(&form_id).filter(|v| v.collider == handle && v.meets_cars())?;
        Outline::new(collider.position(), [v.spec.half_extents[0] * self.k, v.spec.half_extents[1] * self.k])
    }

    pub(crate) fn keep_level(&self, c: &mut ContactModificationContext) {
        let (Some(a), Some(b)) = (self.outline(c, c.collider1), self.outline(c, c.collider2)) else { return };
        let Some(out) = a.way_out(&b) else { return };
        let velocity = |body: Option<RigidBodyHandle>| body.and_then(|h| c.bodies.get(h)).map_or(Vector::ZERO, |b| b.linvel());
        let closing = velocity(c.rigid_body1) - velocity(c.rigid_body2);
        let Some(contact) = c.rigid_mut() else { return };
        // How they came together counts for as long as they touch: one that came down on the other stays on it.
        if *contact.user_data == CAME_UNKNOWN {
            *contact.user_data = if closing.dot(out) >= closing.z.abs() { CAME_LEVEL } else { CAME_DOWN };
        }
        if *contact.user_data == CAME_LEVEL {
            *contact.normal = leveled(*contact.normal, out);
        }
    }
}

/// `normal` as it is while it is near level, else its level part, or `out` where it has next to none.
fn leveled(normal: Vector, out: Vector) -> Vector {
    if normal.z.abs() <= NEAR_LEVEL {
        return normal;
    }
    let level = Vector::new(normal.x, normal.y, 0.0);
    if level.length() < 0.7 { out } else { level.normalize() }
}

const CAME_UNKNOWN: u32 = 0;
const CAME_LEVEL: u32 = 1;
const CAME_DOWN: u32 = 2;
/// The cosine of the tilt up to which a car stands on its wheels here (45 degrees).
const UPRIGHT: f32 = 0.7;
/// The most a contact between two cars may point up or down before it is turned level: a steep road's slope.
const NEAR_LEVEL: f32 = 0.3;
/// Metres between two cars' middles within which their contacts are looked at.
const MAY_MEET_M: f32 = 30.0;

impl VehicleBody {
    fn meets_cars(&self) -> bool {
        !self.proxy && self.spec.drive_kind == DriveKind::Wheeled && !self.spec.wheels.is_empty()
    }
}

impl PhysWorld {
    /// Has the solver ask about the contacts of cars near another one ([`Meeting`]), and only of those: a
    /// body it asks about has all its contacts worked out anew in every step. Whether there are any.
    pub(crate) fn mark_cars_that_may_meet(&mut self) -> bool {
        let cars: Vec<(ColliderHandle, Vector)> = self.vehicles.values().filter(|v| v.meets_cars())
            .filter_map(|v| Some((v.collider, self.w.bodies.get(v.body)?.translation())))
            .collect();
        let mut any = false;
        for (i, &(handle, at)) in cars.iter().enumerate() {
            let near = cars.iter().enumerate().any(|(j, &(_, other))| i != j && at.distance(other) < MAY_MEET_M);
            any |= near;
            let hooks = self.w.colliders.get(handle).map(|c| c.active_hooks()).unwrap_or(ActiveHooks::empty());
            if hooks.contains(ActiveHooks::MODIFY_SOLVER_CONTACTS) != near {
                if let Some(collider) = self.w.colliders.get_mut(handle) {
                    collider.set_active_hooks(hooks ^ ActiveHooks::MODIFY_SOLVER_CONTACTS);
                }
            }
        }
        any
    }
}

impl VehicleSpawnSpec {
    fn chassis_mass_properties(&self, k: f32) -> MassProperties {
        let [hx, hy, hz] = self.half_extents.map(|e| e * k);
        // Compute box principal moments of inertia for stability, slightly widened for suspension.
        let m = self.mass;
        let ix = (m / 12.0) * ((2.0 * hy).powi(2) + (2.0 * hz).powi(2)) * 1.15;
        let iy = (m / 12.0) * ((2.0 * hx).powi(2) + (2.0 * hz).powi(2)) * 1.15;
        let iz = (m / 12.0) * ((2.0 * hx).powi(2) + (2.0 * hy).powi(2)) * 1.15;
        // [owner-feel 12-17] Ground-origin models (tyre bottom at local z = 0) carry their mass
        // lower than the spec's centre height, so cars do not tip over at speed. Only the mass
        // moves: the collision box below still sits from the spec's height.
        let ground_origin = self.wheels.iter().any(|w| w.mount[2] > 0.0);
        let com_z_share = if ground_origin { COM_HEIGHT_SHARE } else { 1.0 };
        let com = Vector::new(
            self.com_offset[0] * k,
            self.com_offset[1] * k,
            self.com_offset[2] * k * com_z_share,
        );
        MassProperties::new(com, m, Vector::new(ix.max(1.0), iy.max(1.0), iz.max(1.0)))
    }
}

impl PhysWorld {
    /// Physical material and visual surface at a suspension ray hit. LAND
    /// texture blends can report a different surface from the grip code.
    pub fn wheel_material(&self, hit: &crate::RayHit) -> (Option<u32>, WheelSurface) {
        match hit.owner {
            Owner::Terrain { x, y } => self.terrain_material((x, y), hit.point),
            _ => (hit.material, WheelSurface::from_material(hit.material)),
        }
    }

    /// Spawn a dynamic rigid-body vehicle in this physics world.
    /// Returns `Err` if the world is at capacity or the spec has non-finite/out-of-range values.
    pub fn add_vehicle(&mut self, vehicle_id: u32, mut spec: VehicleSpawnSpec) -> Result<(), String> {
        if self.vehicles.len() >= MAX_VEHICLES_IN_WORLD && !self.vehicles.contains_key(&vehicle_id) {
            return Err(format!("vehicle physics capacity ({MAX_VEHICLES_IN_WORLD}) exceeded"));
        }
        if !spec.mass.is_finite() || !(10.0..=100_000.0).contains(&spec.mass) {
            return Err("vehicle mass must be finite and in 10..=100000 kg".into());
        }
        if !finite3(spec.half_extents)
            || spec.half_extents.iter().any(|&e| !(2.0..=1000.0).contains(&e))
        {
            return Err("vehicle half_extents must be finite and in 2..=1000 game units".into());
        }
        if !finite3(spec.com_offset) || !finite3(spec.position) {
            return Err("vehicle com_offset and position must be finite".into());
        }
        let rot = sanitize_quat(spec.rotation)
            .ok_or_else(|| "vehicle rotation quaternion must be finite".to_owned())?;
        if spec.wheels.len() > MAX_VEHICLE_WHEELS {
            return Err(format!("vehicle wheel count {} exceeds {MAX_VEHICLE_WHEELS}", spec.wheels.len()));
        }
        for (idx, w) in spec.wheels.iter().enumerate() {
            if !finite3(w.mount)
                || !w.radius.is_finite()
                || w.radius <= 0.5
                || !w.travel.is_finite()
                || w.travel <= 0.5
                || !w.stiffness.is_finite()
                || w.stiffness < 0.0
                || !w.damping.is_finite()
                || w.damping < 0.0
                || !w.max_steer_rad.is_finite()
                || !w.grip.is_finite()
                || w.grip <= 0.0
            {
                return Err(format!("vehicle wheel {idx} has invalid parameters"));
            }
        }

        if spec.drive_kind == DriveKind::Tracked {
            for side in [-1., 1.] {
                let mut row = spec.wheels.iter().filter(|w| w.mount[0] * side > 0.);
                let first = row.next().ok_or("missing track contacts")?;
                if !row.any(|w| (w.mount[1] - first.mount[1]).abs() > 1.) {
                    return Err("each track needs spaced contacts".into());
                }
            }
            for w in &mut spec.wheels {
                if w.mount[0] == 0. { return Err("centre-line track contact".into()); }
                w.steerable = false;
                w.driven = true;
            }
        }

        // Replace any existing body with the same id cleanly.
        self.remove_vehicle(vehicle_id);

        let k = self.k;
        let hx = spec.half_extents[0] * k;
        let hy = spec.half_extents[1] * k;
        let hz = spec.half_extents[2] * k;

        let mass_props = spec.chassis_mass_properties(k);

        let owner = Owner::Ref {
            form_id: vehicle_id,
            object: 0,
            layer: layers::PROPS,
        };
        let pose = Pose::from_parts(
            Vector::new(spec.position[0] * k, spec.position[1] * k, spec.position[2] * k),
            rot,
        );
        let rb = RigidBodyBuilder::dynamic()
            .pose(pose)
            .additional_mass_properties(mass_props)
            .ccd_enabled(true)
            .can_sleep(false)
            .linear_damping(spec.tuning.linear_drag.clamp(0.0, 20.0))
            .angular_damping(spec.tuning.angular_drag.clamp(0.0, 20.0))
            .user_data(owner.encode())
            .build();
        let body_handle = self.insert_body(rb);

        let groups = InteractionGroups::new(
            Group::ALL,
            Group::ALL.difference(crate::character::CHARACTER_SOLVER),
            InteractionTestMode::And,
        );
        // Ground-origin models (e.g. Blender exports with tire bottom at local z = 0)
        // have positive wheel mounts and positive CoM Z: lift the chassis cuboid so its
        // underside clears flat ground while protecting the body shell.
        let collider_z_m = if spec.wheels.iter().any(|w| w.mount[2] > 0.0) {
            (spec.com_offset[2] * k).max(hz + 0.28)
        } else {
            0.0
        };
        // [owner-feel 12-18] Rounded edges and a slick shell: a body that meets the ground
        // where a slope flattens, or scrapes a rock, slides over it and keeps its momentum
        // instead of catching a sharp box edge and stopping dead ("less full stops in
        // general and more real momentum and inertia"). The outer size stays the spec's.
        let edge = CHASSIS_EDGE_RADIUS_M.min(hx.min(hy).min(hz) * 0.5);
        let collider = ColliderBuilder::round_cuboid(hx - edge, hy - edge, hz - edge, edge)
            .translation(Vector::new(0.0, 0.0, collider_z_m))
            .density(0.0)
            .friction(CHASSIS_FRICTION)
            .restitution(0.05)
            .collision_groups(groups)
            .solver_groups(groups)
            .user_data(owner.encode())
            .build();
        let collider_handle = self.w.insert_collider(collider, Some(body_handle));
        self.mark_dirty(crate::world::DirtyBy::Other);

        let wheel_count = spec.wheels.len();
        self.vehicle_bodies.insert(body_handle, vehicle_id);
        self.track_npc_obstacle(body_handle);
        self.vehicles.insert(
            vehicle_id,
            VehicleBody {
                body: body_handle,
                collider: collider_handle,
                spec,
                power_limit: 1.0,
                controls: VehicleControls::default(),
                ai_drive: None,
                occupants: BTreeSet::new(),
                wheel_state: vec![WheelTelemetry::default(); wheel_count],
                prev_compression_m: vec![0.0; wheel_count],
                wheel_omega: vec![0.0; wheel_count],
                rpm: IDLE_RPM,
                gear: 1,
                shift_timer: 0.0,
                smoothed_steer: 0.0,
                altitude: 0.0,
                submerged: 0.0,
                pending_forces: Vec::new(),
                pending_torques: Vec::new(),
                proxy: false,
                before_solve: Vector::ZERO,
                ground_hold: None,
                stream_hold: false,
                own_refs: BTreeSet::new(),
                shot_boxes: Vec::new(),
            },
        );
        Ok(())
    }

    /// Make `vehicle_id` a co-op proxy of the host's vehicle at `position` (game units) and
    /// `rotation` (quaternion xyzw): from then on its body is kinematic, solid to everything
    /// else, moved only by these calls, never driven, and it makes no impacts. The first call
    /// places it at once; later ones move it there by the next step. False when there is no
    /// such vehicle or the pose is not finite.
    pub fn set_vehicle_proxy_pose(&mut self, vehicle_id: u32, position: [f32; 3], rotation: [f32; 4]) -> bool {
        if !finite3(position) {
            return false;
        }
        let Some(rot) = sanitize_quat(rotation) else {
            return false;
        };
        let k = self.k;
        let pose = Pose::from_parts(Vector::new(position[0] * k, position[1] * k, position[2] * k), rot);
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        let Some(b) = self.w.bodies.get_mut(v.body) else {
            return false;
        };
        let first = !v.proxy;
        if first {
            v.proxy = true;
            v.controls = VehicleControls::default();
            v.ai_drive = None;
            v.pending_forces.clear();
            v.pending_torques.clear();
            b.set_body_type(RigidBodyType::KinematicPositionBased, true);
            b.set_position(pose, true);
        }
        b.set_next_kinematic_position(pose);
        if first {
            self.mark_dirty(crate::world::DirtyBy::Other);
        }
        true
    }

    /// The vehicles [`Self::set_vehicle_proxy_pose`] places. They are kinematic here, so
    /// [`crate::world::Filter::no_dynamic`] alone does not leave them out.
    pub fn vehicle_proxies(&self) -> impl Iterator<Item = crate::Key> + '_ {
        self.vehicles.iter().filter(|(_, v)| v.proxy).map(|(&id, _)| crate::Key::Ref(id))
    }

    /// What a ray meant to miss every vehicle has to leave out besides dynamic bodies: the
    /// proxies, and the fixed target boxes round the vehicles ([`Self::set_vehicle_own_refs`]).
    pub fn vehicle_query_keys(&self) -> impl Iterator<Item = crate::Key> + '_ {
        self.vehicle_proxies()
            .chain(self.vehicles.values().flat_map(|v| v.own_refs.iter().map(|&id| crate::Key::Ref(id))))
    }

    /// Put `vehicle_id` at `position` (game units) and `rotation` (quaternion xyzw) at rest,
    /// keeping its joints, occupants and tuning. False when there is no such vehicle, it is a
    /// co-op proxy or the pose is not finite.
    pub fn teleport_vehicle(&mut self, vehicle_id: u32, position: [f32; 3], rotation: [f32; 4]) -> bool {
        if !finite3(position) {
            return false;
        }
        let Some(rot) = sanitize_quat(rotation) else {
            return false;
        };
        let k = self.k;
        let pose = Pose::from_parts(Vector::new(position[0] * k, position[1] * k, position[2] * k), rot);
        let Some(v) = self.vehicles.get_mut(&vehicle_id).filter(|v| !v.proxy) else {
            return false;
        };
        let Some(b) = self.w.bodies.get_mut(v.body) else {
            return false;
        };
        v.ai_drive = None;
        v.pending_forces.clear();
        v.pending_torques.clear();
        self.local_rig_holds.retain(|(body, _), _| *body != v.body);
        b.set_position(pose, true);
        b.set_linvel(Vector::ZERO, true);
        b.set_angvel(Vector::ZERO, true);
        b.reset_forces(true);
        b.reset_torques(true);
        self.mark_dirty(crate::world::DirtyBy::Other);
        true
    }

    /// Remove a vehicle rigid body and collider from the physics world.
    pub fn remove_vehicle(&mut self, vehicle_id: u32) -> bool {
        self.break_joints_for_vehicle(vehicle_id);
        // A reused ID must not inherit undrained contacts or route completion.
        self.vehicle_impacts.retain(|e| e.vehicle_id != vehicle_id
            && !e.chassis_contact.is_some_and(|(other, _, _)| other == vehicle_id));
        self.vehicle_actor_hits.retain(|e| e.vehicle_id != vehicle_id);
        self.vehicle_ai_arrivals.retain(|e| e.vehicle_id != vehicle_id);
        let Some(v) = self.vehicles.remove(&vehicle_id) else {
            return false;
        };
        self.vehicle_bodies.remove(&v.body);
        self.local_rig_holds.retain(|(body, _), _| *body != v.body);
        self.pass_through.remove(&v.body);
        self.remove_body(v.body);
        self.mark_dirty(crate::world::DirtyBy::Other);
        true
    }

    pub(crate) fn is_vehicle_body(&self, h: RigidBodyHandle) -> bool {
        self.vehicle_bodies.contains_key(&h)
    }

    pub(crate) fn vehicle_collider(&self, id: u32) -> Option<ColliderHandle> {
        self.vehicles.get(&id).map(|v| v.collider)
    }

    /// Boxes that weapon fire meets as it does the chassis, for what of the model stands out
    /// of it (a car's roof). They are no colliders: nothing but a ray that asks for them
    /// ([`crate::Queries::meeting_shot_boxes`]) ever meets one, and they weigh nothing. Kept
    /// while the vehicle lives. False when there is no such vehicle or a box is no box.
    pub fn set_vehicle_shot_boxes(&mut self, vehicle_id: u32, boxes: &[ShotBox]) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else { return false };
        if !boxes.iter().all(|b| finite3(b.center) && b.half_extents.iter().all(|h| h.is_finite() && *h > 0.0)) {
            return false;
        }
        if v.shot_boxes != boxes {
            v.shot_boxes = boxes.to_vec();
        }
        true
    }

    pub(crate) fn has_shot_boxes(&self) -> bool {
        self.vehicles.values().any(|v| !v.shot_boxes.is_empty())
    }

    /// A short projectile segment ending at this car may need to look ahead for a rider.
    pub fn occupied_shot_boxes(&self, id: u32) -> bool {
        self.vehicles.get(&id).is_some_and(|v| !v.shot_boxes.is_empty() && !v.occupants.is_empty())
    }

    /// `found`, or the shot box `ray` (physics units, `reach` game units long) meets before it.
    /// All boxes of a vehicle are passed by the fire of who sits in it, by a ray that starts in
    /// one of them, and by one that would strike somebody sitting there: they shield nobody.
    pub(crate) fn meet_shot_boxes(&self, ray: &Ray, reach: f32, filter: &Filter, shooters: &[u32], found: Option<crate::RayHit>) -> Option<crate::RayHit> {
        let struck = found.and_then(|h| match h.owner {
            Owner::Actor { form_id, .. } => Some(form_id),
            // The player's own capsule.
            Owner::Character { id: 0 } => Some(0x14),
            Owner::Character { id } => Some(id),
            _ => None,
        });
        let mut best = found;
        for (&id, v) in self.vehicles.iter().filter(|(_, v)| !v.shot_boxes.is_empty()) {
            if !self.w.colliders.get(v.collider).is_some_and(|c| filter.accepts(c, &self.w.bodies))
                || v.occupants.iter().any(|o| shooters.contains(o) || struck == Some(*o)) {
                continue;
            }
            let Some(pose) = self.w.bodies.get(v.body).map(|b| *b.position()) else { continue };
            let back = pose.rotation.inverse();
            let (o, d) = (back * (ray.origin - pose.translation), back * ray.dir);
            let place = |b: &ShotBox| (o - crate::convert::vec3(b.center) * self.k, crate::convert::vec3(b.half_extents) * self.k);
            let inside = v.shot_boxes.iter().map(place).any(|(o, half)| o.x.abs() <= half.x && o.y.abs() <= half.y && o.z.abs() <= half.z);
            if inside {
                continue;
            }
            for (o, half) in v.shot_boxes.iter().map(place) {
                let Some((t, normal)) = enters_box(o, d, half) else { continue };
                let distance = t / self.k;
                if distance > reach || best.is_some_and(|b| b.distance <= distance) {
                    continue;
                }
                best = Some(crate::RayHit {
                    owner: Owner::Ref { form_id: id, object: 0, layer: layers::PROPS },
                    distance,
                    point: crate::convert::arr3(ray.point_at(t) / self.k),
                    normal: crate::convert::arr3(pose.rotation * normal),
                    material: self.material_of(v.collider, 0),
                    shell: self.shell_of(v.collider),
                });
            }
        }
        best
    }

    /// Scale propulsion after driver/AI input, without changing tire or brake tuning.
    pub fn set_vehicle_power_limit(&mut self, id: u32, limit: f32) {
        if let Some(v) = self.vehicles.get_mut(&id).filter(|_| (0.0..=1.0).contains(&limit)) {
            v.power_limit = limit;
        }
    }

    pub fn set_vehicle_controls(&mut self, vehicle_id: u32, controls: VehicleControls) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        v.ai_drive = None;
        v.controls = controls.sanitized();
        if let Some(b) = self.w.bodies.get_mut(v.body) {
            b.wake_up(true);
        }
        true
    }

    /// Apply absolute upgrade values without replacing the chassis, joints or wheel history.
    pub fn apply_vehicle_upgrade(&mut self, vehicle_id: u32, upgraded: &VehicleSpawnSpec) -> bool {
        let Some(v) = self.vehicles.get(&vehicle_id) else {
            return false;
        };
        if !(10.0..=100_000.0).contains(&upgraded.mass)
            || upgraded.wheels.len() != v.spec.wheels.len()
            || upgraded.wheels.iter().any(|w| {
                !w.stiffness.is_finite() || w.stiffness < 0.0
                    || !w.damping.is_finite() || w.damping < 0.0
            })
            || !self.w.bodies.contains(v.body)
            || !self.set_vehicle_tuning(vehicle_id, upgraded.tuning)
        {
            return false;
        }
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        for (wheel, source) in v.spec.wheels.iter_mut().zip(&upgraded.wheels) {
            wheel.stiffness = source.stiffness;
            wheel.damping = source.damping;
        }
        if v.spec.mass != upgraded.mass {
            v.spec.mass = upgraded.mass;
            let body = &mut self.w.bodies[v.body];
            body.set_additional_mass_properties(v.spec.chassis_mass_properties(self.k), true);
            body.recompute_mass_properties_from_colliders(&self.w.colliders);
        }
        true
    }

    /// Update a live vehicle's drive tuning (e.g. engine upgrades modifying top speed or torque).
    pub fn set_vehicle_tuning(&mut self, vehicle_id: u32, tuning: VehicleTuning) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        if !tuning.engine_force.is_finite()
            || !tuning.brake_force.is_finite()
            || !tuning.max_speed_units.is_finite()
            || !tuning.linear_drag.is_finite()
            || !tuning.angular_drag.is_finite()
        {
            return false;
        }
        v.spec.tuning = tuning;
        if let Some(b) = self.w.bodies.get_mut(v.body) {
            b.set_linear_damping(tuning.linear_drag.clamp(0.0, 20.0));
            b.set_angular_damping(tuning.angular_drag.clamp(0.0, 20.0));
            b.wake_up(true);
        }
        true
    }

    /// Assign an autonomous waypoint route to a vehicle.
    pub fn set_vehicle_ai_drive(
        &mut self,
        vehicle_id: u32,
        mut drive: VehicleAiDrive,
    ) -> Result<(), String> {
        if drive.waypoints.is_empty() || drive.waypoints.len() > MAX_AI_WAYPOINTS {
            return Err(format!("ai_drive waypoints must have 1..={MAX_AI_WAYPOINTS} entries"));
        }
        if drive.waypoints.iter().any(|wp| !finite3(*wp)) {
            return Err("ai_drive waypoints must be finite".into());
        }
        if !drive.max_speed_kmh.is_finite() || drive.max_speed_kmh <= 0.0 {
            return Err("ai_drive max_speed_kmh must be finite and > 0".into());
        }
        if !drive.arrival_radius.is_finite() || drive.arrival_radius <= 0.0 {
            return Err("ai_drive arrival_radius must be finite and > 0".into());
        }
        if let Some(alt) = drive.cruise_altitude {
            if !alt.is_finite() {
                return Err("ai_drive cruise_altitude must be finite".into());
            }
        }
        drive.current_waypoint = drive.current_waypoint.min(drive.waypoints.len() - 1);
        let v = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or_else(|| format!("unknown vehicle {vehicle_id}"))?;
        let body_h = v.body;
        v.ai_drive = Some(drive);
        if let Some(b) = self.w.bodies.get_mut(body_h) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// Clear any active AI driving route on a vehicle.
    pub fn clear_vehicle_ai_drive(&mut self, vehicle_id: u32) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        v.ai_drive = None;
        true
    }

    /// Drain collected vehicle AI arrival events since the last call.
    pub fn drain_vehicle_ai_arrivals(&mut self) -> Vec<VehicleAiArrived> {
        std::mem::take(&mut self.vehicle_ai_arrivals)
    }

    /// Attach a hitch, tow-chain, or winch joint between a vehicle and another vehicle or
    /// dynamic world reference rigid body.
    pub fn add_vehicle_joint(
        &mut self,
        joint_id: u64,
        spec: VehicleJointSpec,
    ) -> Result<(), String> {
        if self.vehicle_joints.len() >= MAX_VEHICLE_JOINTS_IN_WORLD
            && !self.vehicle_joints.contains_key(&joint_id)
        {
            return Err(format!(
                "vehicle joint capacity ({MAX_VEHICLE_JOINTS_IN_WORLD}) exceeded"
            ));
        }
        if !finite3(spec.anchor_a) || !finite3(spec.anchor_b) {
            return Err("vehicle joint anchors must be finite".into());
        }
        if !spec.rest_length.is_finite() || spec.rest_length < 0.0 {
            return Err("vehicle joint rest_length must be finite and >= 0".into());
        }
        if !spec.break_force.is_finite() || spec.break_force < 0.0 {
            return Err("vehicle joint break_force must be finite and >= 0".into());
        }
        if !spec.winch_speed.is_finite() || spec.winch_speed < 0.0 {
            return Err("vehicle joint winch_speed must be finite and >= 0".into());
        }
        let body_a = self
            .vehicles
            .get(&spec.vehicle_a)
            .map(|v| v.body)
            .ok_or_else(|| format!("unknown vehicle_a {}", spec.vehicle_a))?;
        let body_b = match spec.target {
            VehicleJointTarget::Vehicle(vid_b) => {
                if vid_b == spec.vehicle_a {
                    return Err("cannot attach a vehicle joint to the same vehicle".into());
                }
                self.vehicles
                    .get(&vid_b)
                    .map(|v| v.body)
                    .ok_or_else(|| format!("unknown target vehicle {vid_b}"))?
            }
            VehicleJointTarget::WorldRef(ref_id) => {
                if ref_id == 0 {
                    return Err("world_ref must be non-zero".into());
                }
                self.refs
                    .get(&ref_id)
                    .and_then(|bodies| {
                        bodies
                            .iter()
                            .copied()
                            .find(|&b| self.w.bodies.get(b).is_some_and(|rb| rb.is_dynamic()))
                    })
                    .ok_or_else(|| format!("world_ref {ref_id:#x} has no dynamic rigid body"))?
            }
        };

        self.remove_vehicle_joint(joint_id);

        let k = self.k;
        let rapier_joint = if matches!(spec.kind, VehicleJointKind::Hitch) {
            let pa = Vector::new(spec.anchor_a[0] * k, spec.anchor_a[1] * k, spec.anchor_a[2] * k);
            let pb = Vector::new(spec.anchor_b[0] * k, spec.anchor_b[1] * k, spec.anchor_b[2] * k);
            let j = SphericalJointBuilder::new()
                .local_anchor1(pa)
                .local_anchor2(pb)
                .contacts_enabled(false)
                .build();
            Some(self.w.impulse_joints.insert(body_a, body_b, j, true))
        } else {
            None
        };

        if let Some(b) = self.w.bodies.get_mut(body_a) {
            b.wake_up(true);
        }
        if let Some(b) = self.w.bodies.get_mut(body_b) {
            b.wake_up(true);
        }

        self.vehicle_joints.insert(
            joint_id,
            ActiveVehicleJoint {
                spec,
                body_a,
                body_b,
                rapier_joint,
                current_rest_length_u: spec.rest_length,
                target_rest_length_u: spec.rest_length,
            },
        );
        Ok(())
    }

    /// Remove a vehicle joint cleanly (including any underlying Rapier impulse joint).
    pub fn remove_vehicle_joint(&mut self, joint_id: u64) -> bool {
        self.vehicle_joints_broken.retain(|e| e.joint_id != joint_id);
        let Some(j) = self.vehicle_joints.remove(&joint_id) else {
            return false;
        };
        if let Some(h) = j.rapier_joint {
            self.w.impulse_joints.remove(h, true);
        }
        true
    }

    /// Update the target rest length (game units, `>= 0.0`) of an active winch joint.
    pub fn set_vehicle_winch_length(
        &mut self,
        joint_id: u64,
        rest_length: f32,
    ) -> Result<(), String> {
        if !rest_length.is_finite() || rest_length < 0.0 {
            return Err("winch rest_length must be finite and >= 0".into());
        }
        let j = self
            .vehicle_joints
            .get_mut(&joint_id)
            .ok_or_else(|| format!("unknown vehicle joint {joint_id}"))?;
        if !matches!(j.spec.kind, VehicleJointKind::Winch) {
            return Err("set_vehicle_winch_length requires a winch joint".into());
        }
        j.target_rest_length_u = rest_length;
        let ba = j.body_a;
        let bb = j.body_b;
        if let Some(b) = self.w.bodies.get_mut(ba) {
            b.wake_up(true);
        }
        if let Some(b) = self.w.bodies.get_mut(bb) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// Drain collected broken-joint events since the last call.
    pub fn drain_vehicle_joints_broken(&mut self) -> Vec<VehicleJointBroken> {
        std::mem::take(&mut self.vehicle_joints_broken)
    }

    pub(crate) fn break_joints_for_vehicle(&mut self, vehicle_id: u32) {
        let affected: Vec<(u64, u32)> = self
            .vehicle_joints
            .iter()
            .filter(|(_, j)| {
                j.spec.vehicle_a == vehicle_id
                    || matches!(j.spec.target, VehicleJointTarget::Vehicle(b) if b == vehicle_id)
            })
            .map(|(&id, j)| (id, j.spec.vehicle_a))
            .collect();
        for (jid, va) in affected {
            self.remove_vehicle_joint(jid);
            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                self.vehicle_joints_broken.push(VehicleJointBroken {
                    joint_id: jid,
                    vehicle_a: va,
                    reason: VehicleJointBreakReason::EndpointRemoved,
                });
            }
        }
    }

    pub(crate) fn break_joints_for_world_ref(&mut self, ref_id: u32) {
        let affected: Vec<(u64, u32)> = self
            .vehicle_joints
            .iter()
            .filter(|(_, j)| matches!(j.spec.target, VehicleJointTarget::WorldRef(r) if r == ref_id))
            .map(|(&id, j)| (id, j.spec.vehicle_a))
            .collect();
        for (jid, va) in affected {
            self.remove_vehicle_joint(jid);
            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                self.vehicle_joints_broken.push(VehicleJointBroken {
                    joint_id: jid,
                    vehicle_a: va,
                    reason: VehicleJointBreakReason::EndpointRemoved,
                });
            }
        }
    }

    /// Mark reference colliders as part of this vehicle, so its wheel and height rays skip
    /// them (a VATS box around the car would otherwise be the "ground" its wheels stand on).
    pub fn set_vehicle_own_refs(&mut self, vehicle_id: u32, refs: impl IntoIterator<Item = u32>) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        v.own_refs = refs.into_iter().collect();
        true
    }

    /// Makes a vehicle drive through these references: its body and wheel rays miss them,
    /// everything else still meets them. An empty list gives the solid world back.
    pub fn set_vehicle_pass_through(&mut self, vehicle_id: u32, refs: impl IntoIterator<Item = u32>) -> bool {
        let Some(body) = self.vehicles.get(&vehicle_id).map(|v| v.body) else {
            return false;
        };
        let refs: BTreeSet<u32> = refs.into_iter().collect();
        if refs.is_empty() {
            self.pass_through.remove(&body);
        } else if self.pass_through.get(&body) != Some(&refs) {
            let colliders = self.w.bodies.get(body).map(|b| b.colliders().to_vec()).unwrap_or_default();
            for handle in colliders {
                if let Some(collider) = self.w.colliders.get_mut(handle) {
                    collider.set_active_hooks(collider.active_hooks() | ActiveHooks::FILTER_CONTACT_PAIRS);
                }
            }
            self.pass_through.insert(body, refs);
        }
        true
    }

    /// The reference colliders marked as part of this vehicle.
    pub fn vehicle_own_refs(&self, vehicle_id: u32) -> impl Iterator<Item = u32> + '_ {
        self.vehicles.get(&vehicle_id).into_iter().flat_map(|v| v.own_refs.iter().copied())
    }

    pub fn set_vehicle_occupants(&mut self, vehicle_id: u32, occupants: impl IntoIterator<Item = u32>) -> bool {
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else {
            return false;
        };
        v.occupants = occupants.into_iter().collect();
        true
    }

    /// Queue a bounded world-space force (Newtons) at a vehicle-local point (game units),
    /// integrated on the next physics substep.
    pub fn apply_vehicle_force(
        &mut self,
        vehicle_id: u32,
        force_n: [f32; 3],
        local_point_units: [f32; 3],
    ) -> Result<(), String> {
        if !finite3(force_n) || !finite3(local_point_units) {
            return Err("force and local_point must be finite".into());
        }
        let v = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or_else(|| format!("unknown vehicle {vehicle_id}"))?;
        let clamped = clamp_vec3(Vector::new(force_n[0], force_n[1], force_n[2]), MAX_VEHICLE_FORCE_N);
        if v.pending_forces.len() < 16 {
            v.pending_forces.push(PendingForce {
                force_n: [clamped.x, clamped.y, clamped.z],
                local_point_units,
            });
        }
        if let Some(b) = self.w.bodies.get_mut(v.body) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// Queue a bounded world-space torque (N·m), integrated on the next physics substep.
    pub fn apply_vehicle_torque(&mut self, vehicle_id: u32, torque_nm: [f32; 3]) -> Result<(), String> {
        if !finite3(torque_nm) {
            return Err("torque must be finite".into());
        }
        let v = self
            .vehicles
            .get_mut(&vehicle_id)
            .ok_or_else(|| format!("unknown vehicle {vehicle_id}"))?;
        let clamped = clamp_vec3(
            Vector::new(torque_nm[0], torque_nm[1], torque_nm[2]),
            MAX_VEHICLE_TORQUE_NM,
        );
        if v.pending_torques.len() < 16 {
            v.pending_torques.push([clamped.x, clamped.y, clamped.z]);
        }
        if let Some(b) = self.w.bodies.get_mut(v.body) {
            b.wake_up(true);
        }
        Ok(())
    }

    /// The chassis pose to draw this frame (game units, quaternion xyzw): blended `alpha`
    /// of a step between its pose before the last physics step and after it, as moved
    /// clutter is drawn (`drawn.rs`). For drawing only; the simulation keeps the stepped pose.
    pub fn drawn_vehicle_pose(&self, vehicle_id: u32, alpha: f32) -> Option<([f32; 3], [f32; 4])> {
        let v = self.vehicles.get(&vehicle_id)?;
        let body = self.w.bodies.get(v.body)?;
        let pose = self.drawn_pose(v.body, body, alpha);
        let k = self.k;
        let q = pose.rotation;
        Some((
            [pose.translation.x / k, pose.translation.y / k, pose.translation.z / k],
            [q.x, q.y, q.z, q.w],
        ))
    }

    /// The mass a vehicle was spawned with, kilograms.
    pub fn vehicle_mass(&self, vehicle_id: u32) -> Option<f32> {
        self.vehicles.get(&vehicle_id).map(|v| v.spec.mass)
    }

    /// Snapshot committed vehicle telemetry (game units).
    pub fn vehicle_state(&self, vehicle_id: u32) -> Option<VehicleTelemetry> {
        let v = self.vehicles.get(&vehicle_id)?;
        let body = self.w.bodies.get(v.body)?;
        let k = self.k;
        let pose = body.position();
        let pos = [pose.translation.x / k, pose.translation.y / k, pose.translation.z / k];
        let q = pose.rotation;
        let rot = [q.x, q.y, q.z, q.w];
        let lv = body.linvel();
        let linear_vel = [lv.x / k, lv.y / k, lv.z / k];
        let av = body.angvel();
        let angular_vel = [av.x, av.y, av.z];
        let speed_mps = lv.length();
        let speed_kmh = speed_mps * 3.6;
        Some(VehicleTelemetry {
            pos,
            rot,
            linear_vel,
            angular_vel,
            speed_kmh,
            rpm: v.rpm,
            gear: v.gear,
            steer_smoothed: v.smoothed_steer,
            altitude: v.altitude,
            submerged: v.submerged,
            wheels: v.wheel_state.clone(),
        })
    }

    /// Drain collected vehicle impact events since the last call.
    pub fn drain_vehicle_impacts(&mut self) -> Vec<VehicleImpact> {
        std::mem::take(&mut self.vehicle_impacts)
    }

    /// Drain collected vehicle-vs-actor hits since the last call.
    pub fn drain_vehicle_actor_hits(&mut self) -> Vec<VehicleActorHit> {
        std::mem::take(&mut self.vehicle_actor_hits)
    }

    /// Apply momentum exchange and a small angular jolt to a dynamic vehicle body after an
    /// actor impact (no instant stop).
    pub fn apply_vehicle_hit_response(
        &mut self,
        vehicle_id: u32,
        new_linvel_mps: [f32; 3],
        jolt_angvel: [f32; 3],
    ) -> bool {
        if !finite3(new_linvel_mps) || !finite3(jolt_angvel) {
            return false;
        }
        let Some(v) = self.vehicles.get(&vehicle_id) else {
            return false;
        };
        let Some(body) = self.w.bodies.get_mut(v.body) else {
            return false;
        };
        let lv = clamp_vec3(
            Vector::new(new_linvel_mps[0], new_linvel_mps[1], new_linvel_mps[2]),
            MAX_VEHICLE_LINVEL_MPS,
        );
        let av_cur = body.angvel();
        let av = clamp_vec3(
            av_cur + Vector::new(jolt_angvel[0], jolt_angvel[1], jolt_angvel[2]),
            MAX_VEHICLE_ANGVEL_RAD,
        );
        body.set_linvel(lv, true);
        body.set_angvel(av, true);
        true
    }

    /// Sweep a horizontally oriented box from `start` to `end` (game units) against registered
    /// actor hit volumes (`self.actors`), excluding `exclude_actor` (e.g. the rider).
    ///
    /// `half_extents` is the box half size as `[forward, right, up]`.
    pub fn sweep_actors_box(
        &self,
        start: [f32; 3],
        end: [f32; 3],
        forward_xy: [f32; 2],
        half_extents: [f32; 3],
        exclude_actor: Option<u32>,
    ) -> Vec<SweptActorHit> {
        let [half_forward, half_right, half_up] = half_extents;
        if !finite3(start) || !finite3(end) || self.actors.is_empty() {
            return Vec::new();
        }
        let flen = forward_xy[0].hypot(forward_xy[1]);
        let fwd = if flen > 1e-4 {
            [forward_xy[0] / flen, forward_xy[1] / flen]
        } else {
            [0.0, 1.0]
        };
        let right = [fwd[1], -fwd[0]];
        let delta = [end[0] - start[0], end[1] - start[1], end[2] - start[2]];
        let dist = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
        let steps = ((dist / 12.0).ceil() as usize).clamp(1, 16);

        let mut hits = Vec::new();
        for (&actor_id, ab) in &self.actors {
            if exclude_actor == Some(actor_id) {
                continue;
            }
            let r = ab.volume.radius.max(1.0);
            let h = ab.volume.height.max(r * 2.0);
            let a_z0 = ab.volume.feet[2];
            let a_z1 = a_z0 + h;
            for step in 0..=steps {
                let t = step as f32 / steps as f32;
                let bx = start[0] + delta[0] * t;
                let by = start[1] + delta[1] * t;
                let bz = start[2] + delta[2] * t;
                if bz + half_up < a_z0 || bz - half_up > a_z1 {
                    continue;
                }
                let dx = ab.volume.feet[0] - bx;
                let dy = ab.volume.feet[1] - by;
                let pf = dx * fwd[0] + dy * fwd[1];
                let pr = dx * right[0] + dy * right[1];
                if pf.abs() <= half_forward + r && pr.abs() <= half_right + r {
                    let pz = bz.clamp(a_z0, a_z1);
                    let normal = if half_right - pr.abs() < half_forward - pf.abs() {
                        [-right[0] * pr.signum(), -right[1] * pr.signum(), 0.0]
                    } else {
                        [-fwd[0] * pf.signum(), -fwd[1] * pf.signum(), 0.0]
                    };
                    hits.push(SweptActorHit {
                        actor_id,
                        point: [ab.volume.feet[0], ab.volume.feet[1], pz],
                        normal,
                        t,
                    });
                    break;
                }
            }
        }
        hits.sort_by(|a, b| a.t.total_cmp(&b.t));
        hits
    }

    /// Called on exterior insertion or removal. A failed LAND build is never
    /// classified as a deliberately LAND-less cell.
    pub fn set_landless_cell_ready(&mut self, grid: (i32, i32), ready: bool) {
        let cells = self.landless_cells.get_or_insert_with(Default::default);
        if ready {
            cells.insert(grid);
        } else {
            cells.remove(&grid);
        }
    }

    /// Interior floors are references and use no exterior grid.
    pub fn leave_exterior_stream(&mut self) {
        self.landless_cells = None;
    }

    /// Additional streaming fence for an offscreen solver. Include the swept
    /// footprint through the next substep, even with the chassis turned sideways.
    pub fn fence_vehicle_stream(&mut self, mut ready: impl FnMut([f32; 3], f32) -> bool) {
        let k = self.k;
        for v in self.vehicles.values_mut().filter(|v| !v.proxy) {
            let Some(b) = self.w.bodies.get(v.body) else { continue };
            let from = b.translation() / k;
            let half = b.linvel() / k * (self.params.dt * 0.5);
            let mid = from + half;
            let [x, y, z] = v.spec.half_extents;
            let radius = x.hypot(y).hypot(z) + half.x.hypot(half.y);
            v.stream_hold = !ready([mid.x, mid.y, mid.z], radius);
        }
    }

    /// Wait for collision under the body, including during a cold exterior load.
    fn hold_over_unloaded_ground(&mut self, vehicle_id: u32) -> bool {
        let k = self.k;
        let Some(v) = self.vehicles.get_mut(&vehicle_id) else { return false };
        let Some(body) = self.w.bodies.get_mut(v.body) else { return false };
        let p = body.translation();
        let grid = fnv_world::cell_of(p.x / k, p.y / k);
        if v.stream_hold || self.landless_cells.as_ref().is_some_and(|cells| !cells.contains(&grid))
            && !self.terrain.contains_key(&grid)
        {
            // These inputs belong to this substep. Never replay a backlog on release.
            v.pending_forces.clear();
            v.pending_torques.clear();
            if v.ground_hold.is_none() {
                v.ground_hold = Some(body.gravity_scale());
            }
            body.set_gravity_scale(0.0, false);
            body.set_linvel(Vector::ZERO, false);
            body.set_angvel(Vector::ZERO, false);
            return true;
        }
        if let Some(scale) = v.ground_hold.take() {
            body.set_gravity_scale(scale, true);
        }
        false
    }

    /// Where a driven car is and where it will be in 1.5 s: the ground the host must keep
    /// loaded however far the driver (a co-op guest) is from its own player.
    pub fn driven_vehicle_anchors(&self) -> Vec<[f32; 3]> {
        let k = self.k;
        let mut out = Vec::new();
        for v in self.vehicles.values().filter(|v| !v.proxy && !v.occupants.is_empty()) {
            let Some(body) = self.w.bodies.get(v.body) else { continue };
            let p = body.translation() / k;
            let ahead = p + body.linvel() / k * 1.5;
            out.push([p.x, p.y, p.z]);
            out.push([ahead.x, ahead.y, ahead.z]);
        }
        out
    }

    /// Solve suspension, tires, bike gyro, hover/buoyancy, VTOL flight, and queued
    /// forces/torques for every active vehicle once per fixed substep.
    pub(crate) fn drive_vehicles(&mut self) {
        if self.vehicles.is_empty() {
            return;
        }
        // Ensure queries see static/terrain geometry before casting wheel/altitude rays.
        if self.dirty {
            self.update_queries_no_hitvol();
        }
        let dt = self.params.dt.max(1e-4);
        let k = self.k;
        let gravity_mps2 = self.params.gravity * k;
        let vehicle_ids: Vec<u32> = self.vehicles.keys().copied().collect();
        // Vehicles on the end of a hitch or winch roll free behind whatever tows them.
        let towed: BTreeSet<u32> = self
            .vehicle_joints
            .values()
            .filter_map(|j| match &j.spec.target {
                VehicleJointTarget::Vehicle(b) => Some(*b),
                VehicleJointTarget::WorldRef(_) => None,
            })
            .collect();

        for vid in vehicle_ids {
            // A co-op proxy follows the host's pose alone (`set_vehicle_proxy_pose`).
            if self.vehicles.get(&vid).is_some_and(|v| v.proxy) {
                continue;
            }
            if self.hold_over_unloaded_ground(vid) {
                continue;
            }
            let own_refs: Vec<u32> = self.vehicles.get(&vid).map(|v| {
                v.own_refs.iter().chain(self.pass_through.get(&v.body).into_iter().flatten()).copied().collect()
            }).unwrap_or_default();
            let Some((body_h, drive_kind, mass, half_extents, wheels, tuning, power_limit, mut controls, mut ai_drive, occupants, prev_comp, prev_spins, mut prev_omega, mut gear, mut shift_timer, mut smoothed_steer, mut rpm_cur, pending_forces, pending_torques)) =
                self.vehicles.get_mut(&vid).map(|v| {
                    let spins: Vec<f32> = v.wheel_state.iter().map(|w| w.spin_rad).collect();
                    (
                        v.body,
                        v.spec.drive_kind,
                        v.spec.mass,
                        v.spec.half_extents,
                        v.spec.wheels.clone(),
                        v.spec.tuning,
                        v.power_limit,
                        v.controls,
                        v.ai_drive.clone(),
                        v.occupants.clone(),
                        v.prev_compression_m.clone(),
                        spins,
                        v.wheel_omega.clone(),
                        v.gear,
                        v.shift_timer,
                        v.smoothed_steer,
                        v.rpm,
                        std::mem::take(&mut v.pending_forces),
                        std::mem::take(&mut v.pending_torques),
                    )
                })
            else {
                continue;
            };

            let Some((pose, com_m, linvel, angvel)) = self.w.bodies.get(body_h).map(|b| {
                (*b.position(), b.center_of_mass(), b.linvel(), b.angvel())
            }) else {
                continue;
            };

            let rot = pose.rotation;
            let pos_m = pose.translation;
            let right_w = rot * Vector::new(1.0, 0.0, 0.0);
            let fwd_w = rot * Vector::new(0.0, 1.0, 0.0);
            let up_w = rot * Vector::new(0.0, 0.0, 1.0);
            let max_speed_mps = (tuning.max_speed_units * k).clamp(1.0, MAX_VEHICLE_LINVEL_MPS);
            let fwd_speed_mps = linvel.dot(fwd_w);

            // 0. Autonomous AI waypoint autopilot (Phase 2D.1, stepped once per substep).
            if let Some(ai) = ai_drive.as_mut() {
                let pos_u = [pos_m.x / k, pos_m.y / k, pos_m.z / k];
                let flat_fwd = Vector::new(fwd_w.x, fwd_w.y, 0.0)
                    .try_normalize()
                    .unwrap_or(Vector::new(0.0, 1.0, 0.0));
                let flat_right = Vector::new(flat_fwd.y, -flat_fwd.x, 0.0);

                if !ai.completed && !ai.waypoints.is_empty() {
                    let wp = ai.waypoints[ai.current_waypoint.min(ai.waypoints.len() - 1)];
                    let dx = wp[0] - pos_u[0];
                    let dy = wp[1] - pos_u[1];
                    let horiz_dist = dx.hypot(dy);
                    let target_z = ai.cruise_altitude.unwrap_or(wp[2]);
                    let arrived = if matches!(drive_kind, DriveKind::VtolAircraft) {
                        horiz_dist <= ai.arrival_radius
                            && (target_z - pos_u[2]).abs() <= ai.arrival_radius.max(40.0)
                    } else {
                        horiz_dist <= ai.arrival_radius
                    };
                    if arrived {
                        let arrived_idx = ai.current_waypoint as u32;
                        let is_last = ai.current_waypoint + 1 >= ai.waypoints.len();
                        if ai.loop_route {
                            ai.current_waypoint = if is_last { 0 } else { ai.current_waypoint + 1 };
                            if self.vehicle_ai_arrivals.len() < MAX_AI_EVENTS_PER_WORLD {
                                self.vehicle_ai_arrivals.push(VehicleAiArrived {
                                    vehicle_id: vid,
                                    waypoint_index: arrived_idx,
                                    completed: false,
                                });
                            }
                        } else if !is_last {
                            ai.current_waypoint += 1;
                            if self.vehicle_ai_arrivals.len() < MAX_AI_EVENTS_PER_WORLD {
                                self.vehicle_ai_arrivals.push(VehicleAiArrived {
                                    vehicle_id: vid,
                                    waypoint_index: arrived_idx,
                                    completed: false,
                                });
                            }
                        } else {
                            ai.completed = true;
                            if self.vehicle_ai_arrivals.len() < MAX_AI_EVENTS_PER_WORLD {
                                self.vehicle_ai_arrivals.push(VehicleAiArrived {
                                    vehicle_id: vid,
                                    waypoint_index: arrived_idx,
                                    completed: true,
                                });
                            }
                        }
                    }
                }

                if ai.completed {
                    if matches!(drive_kind, DriveKind::VtolAircraft) {
                        let last_wp = ai.waypoints.last().copied().unwrap_or(pos_u);
                        let target_z_m = ai.cruise_altitude.unwrap_or(last_wp[2]) * k;
                        let z_err_m = target_z_m - pos_m.z;
                        let az = (z_err_m * 2.5 - linvel.z * 2.2).clamp(-6.0, 8.0);
                        let req_force = mass * (gravity_mps2 + az);
                        let collective = req_force / tuning.vtol_lift_force.max(1.0);
                        controls = VehicleControls {
                            throttle: (-fwd_speed_mps * 0.4).clamp(-0.5, 0.5),
                            steer: (angvel.z * 0.6).clamp(-1.0, 1.0),
                            brake: 0.0,
                            handbrake: false,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: ((collective - 0.5) * 2.0).clamp(-1.0, 1.0),
                        };
                    } else {
                        controls = VehicleControls {
                            throttle: 0.0,
                            steer: 0.0,
                            brake: 1.0,
                            handbrake: true,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: 0.0,
                        };
                    }
                } else if !ai.waypoints.is_empty() {
                    let wp = ai.waypoints[ai.current_waypoint.min(ai.waypoints.len() - 1)];
                    let dx = wp[0] - pos_u[0];
                    let dy = wp[1] - pos_u[1];
                    let horiz_dist = dx.hypot(dy);
                    let inv_d = if horiz_dist > 1e-4 { 1.0 / horiz_dist } else { 0.0 };
                    let dir_x = dx * inv_d;
                    let dir_y = dy * inv_d;
                    let fwd_dot = dir_x * flat_fwd.x + dir_y * flat_fwd.y;
                    let right_dot = dir_x * flat_right.x + dir_y * flat_right.y;
                    let heading_err = right_dot.atan2(fwd_dot);
                    let target_mps = (ai.max_speed_kmh / 3.6).min(max_speed_mps);

                    if matches!(drive_kind, DriveKind::VtolAircraft) {
                        let target_z_m = ai.cruise_altitude.unwrap_or(wp[2]) * k;
                        let z_err_m = target_z_m - pos_m.z;
                        let az = (z_err_m * 2.5 - linvel.z * 2.2).clamp(-6.0, 8.0);
                        let req_force = mass * (gravity_mps2 + az);
                        let collective = req_force / tuning.vtol_lift_force.max(1.0);
                        let steer = (heading_err * 1.6 + angvel.z * 0.65).clamp(-1.0, 1.0);
                        let approach_mps = (horiz_dist * k * 0.7).min(target_mps);
                        let desired_mps = if fwd_dot > 0.2 { approach_mps * fwd_dot } else { 0.0 };
                        let throttle = ((desired_mps - fwd_speed_mps) * 0.35).clamp(-0.5, 1.0);
                        controls = VehicleControls {
                            throttle,
                            steer,
                            brake: 0.0,
                            handbrake: false,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: ((collective - 0.5) * 2.0).clamp(-1.0, 1.0),
                        };
                    } else {
                        let steer = (heading_err / 0.55).clamp(-1.0, 1.0);
                        let turn_factor =
                            1.0 - 0.72 * (heading_err.abs() / std::f32::consts::FRAC_PI_2).clamp(0.0, 1.0);
                        let is_final = !ai.loop_route && ai.current_waypoint + 1 >= ai.waypoints.len();
                        let approach_factor = if is_final {
                            let brake_dist = (ai.arrival_radius * 3.0).max(200.0);
                            (horiz_dist / brake_dist).clamp(0.25, 1.0)
                        } else {
                            1.0
                        };
                        let desired_mps = target_mps * turn_factor * approach_factor;
                        let speed_err = desired_mps - fwd_speed_mps;
                        let (throttle, brake) = if speed_err >= 0.0 {
                            ((speed_err / 3.5).clamp(0.18, 1.0), 0.0)
                        } else {
                            (0.0, ((-speed_err) / 5.0).clamp(0.0, 1.0))
                        };
                        controls = VehicleControls {
                            throttle,
                            steer,
                            brake,
                            handbrake: false,
                            pitch: 0.0,
                            roll: 0.0,
                            lift: 0.0,
                        };
                    }
                }
            }

            // Filter out self and any mounted occupant actors/characters from raycasts.
            let mut filter = Filter {
                exclude: vec![Key::Ref(vid)],
                exclude_layers: layers::object_ignores(),
                no_actors: true,
                ..Filter::default()
            };
            for occ in &occupants {
                filter.exclude.push(Key::Character(*occ));
                filter.exclude.push(Key::Actor(*occ));
            }
            filter.exclude.extend(own_refs.iter().map(|r| Key::Ref(*r)));
            // Leave chassis contacts to the solver so suspension cannot climb a neighbouring car.
            if matches!(drive_kind, DriveKind::Wheeled) {
                for (&id, other) in &self.vehicles {
                    if id != vid && !other.spec.wheels.is_empty() && matches!(other.spec.drive_kind, DriveKind::Wheeled) {
                        filter.exclude.push(Key::Ref(id));
                        filter.exclude.extend(other.own_refs.iter().copied().map(Key::Ref));
                    }
                }
            }

            // Cast wheel rays (read-only borrow of self via Queries).
            let mut wheel_hits: Vec<Option<crate::world::RayHit>> = Vec::with_capacity(wheels.len());
            let chassis_altitude: f32;
            {
                let q = self.queries_no_hitvol();
                for w in &wheels {
                    let mount_m = pos_m + rot * Vector::new(w.mount[0] * k, w.mount[1] * k, w.mount[2] * k);
                    let origin_u = [mount_m.x / k, mount_m.y / k, mount_m.z / k];
                    let dir = [-up_w.x, -up_w.y, -up_w.z];
                    let mut hit = q.ray(origin_u, dir, w.travel + w.radius, &filter);
                    // A wheel rolls over a light loose thing, it does not climb it.
                    while let Some(Owner::Ref { form_id, .. }) = hit.as_ref().map(|h| h.owner) {
                        if !q.loose_mass(form_id).is_some_and(|mass| mass < ROLLED_OVER) {
                            break;
                        }
                        filter.exclude.push(Key::Ref(form_id));
                        hit = q.ray(origin_u, dir, w.travel + w.radius, &filter);
                    }
                    wheel_hits.push(hit);
                }
                let center_u = [pos_m.x / k, pos_m.y / k, pos_m.z / k];
                chassis_altitude = q
                    .ray(center_u, [0.0, 0.0, -1.0], 20_000.0, &filter)
                    .map(|h| (h.distance - half_extents[2]).max(0.0))
                    .unwrap_or(0.0);
            }

            let mut total_impulse = Vector::ZERO;
            let mut total_torque_impulse = Vector::ZERO;
            let mut new_wheel_state = Vec::with_capacity(wheels.len());
            let mut new_prev_comp = vec![0.0f32; wheels.len()];
            if prev_omega.len() != wheels.len() {
                prev_omega.resize(wheels.len(), 0.0);
            }
            let mut grounded_count = 0usize;
            let mut driven_count = 0usize;
            let mut steerable_count = 0usize;
            let mut wheel_r_sum = 0.0f32;
            for w in &wheels {
                if w.driven {
                    driven_count += 1;
                }
                if w.steerable {
                    steerable_count += 1;
                }
                wheel_r_sum += (w.radius * k).max(0.05);
            }
            let wheel_r_avg = if !wheels.is_empty() {
                wheel_r_sum / (wheels.len() as f32)
            } else {
                0.35
            };
            for h in &wheel_hits {
                if h.is_some() {
                    grounded_count += 1;
                }
            }

            // Smooth steering actuator + speed-sensitive steering lock (pure momentum, no snaps).
            let steer_target = controls.steer.clamp(-1.0, 1.0);
            let returning = steer_target.abs() < smoothed_steer.abs()
                || (steer_target * smoothed_steer < 0.0);
            let steer_rate = if ai_drive.is_some() {
                8.5
            } else if returning {
                7.5
            } else {
                4.4
            };
            smoothed_steer += (steer_target - smoothed_steer).clamp(-steer_rate * dt, steer_rate * dt);

            let speed_abs = linvel.length();
            let v_fwd_abs = fwd_speed_mps.abs();
            let base_speed_lock = if matches!(drive_kind, DriveKind::Wheeled) {
                let v_excess = (v_fwd_abs - 6.0).max(0.0);
                let mut lock = (1.0 / (1.0 + (v_excess / 16.0).powi(2))).clamp(0.24, 1.0);
                // Allow extra lock when countersteering into a slide so slides can be caught.
                let countersteering = smoothed_steer * angvel.z > 0.04;
                if countersteering && v_fwd_abs > 5.0 {
                    lock = lock.max(0.58);
                }
                lock
            } else {
                1.0
            };

            // Automatic 5-speed gearbox + Reverse for wheeled vehicles.
            let final_drive = {
                let omega_top = (max_speed_mps / wheel_r_avg).max(1.0);
                (5900.0 * std::f32::consts::TAU / 60.0) / (omega_top * GEAR_RATIOS[4])
            };
            let is_wheeled = matches!(drive_kind, DriveKind::Wheeled) && !wheels.is_empty();
            // An empty car nobody drives stands on its parking brake (all wheels, through
            // the service brake path and its friction caps): it holds on a hill and comes to
            // rest after a shove, while a hit faster than the hold speed rolls and slides it.
            // Only with every wheel down: a car hanging off a ledge on two wheels tips over
            // the edge instead of being braked in place. A seated driver who touches nothing
            // at a crawl gets the same hold (an automatic's brake hold), released the step
            // they press throttle or reverse.
            // Tracks hold the same way: the long rows may bridge a dip, so two samples may
            // hang, and a steering input counts as driving because it turns the hull in place.
            let can_hold = (is_wheeled && grounded_count == wheels.len())
                || (drive_kind == DriveKind::Tracked
                    && grounded_count + 2 >= wheels.len()
                    && controls.steer.abs() <= 1e-3
                    && smoothed_steer.abs() <= 0.05);
            let park_hold = can_hold
                && (parking_brake_holds(
                    occupants.is_empty(),
                    ai_drive.is_some(),
                    towed.contains(&vid),
                    &controls,
                    speed_abs,
                ) || idle_brake_holds(
                    !occupants.is_empty(),
                    ai_drive.is_some(),
                    towed.contains(&vid),
                    &controls,
                    speed_abs,
                ));
            let service_brake = if park_hold { 1.0 } else { controls.brake };
            if is_wheeled {
                shift_timer = (shift_timer - dt).max(0.0);
                if controls.throttle < -0.05 && fwd_speed_mps < 1.2 {
                    gear = -1;
                } else if gear <= 0 && (controls.throttle > 0.05 || fwd_speed_mps > 0.5) {
                    gear = 1;
                } else if gear >= 1 {
                    let g_idx = (gear as usize).saturating_sub(1).min(GEAR_RATIOS.len() - 1);
                    let wheel_omega_est = (fwd_speed_mps.max(0.0) / wheel_r_avg).max(0.0);
                    let implied_rpm =
                        wheel_omega_est * GEAR_RATIOS[g_idx] * final_drive * (60.0 / std::f32::consts::TAU);
                    let up_rpm = if controls.throttle > 0.1 { 5600.0 } else { COAST_UPSHIFT_RPM };
                    if shift_timer <= 0.0 {
                        if g_idx + 1 < GEAR_RATIOS.len() && implied_rpm > up_rpm {
                            gear += 1;
                            shift_timer = 0.15;
                        } else if g_idx > 0
                            && implied_rpm < if controls.throttle > 0.75 { 2900.0 } else { 2200.0 }
                        {
                            gear -= 1;
                            shift_timer = 0.11;
                        }
                    }
                }
            }
            let (gear_ratio, gear_force_mult) = if gear < 0 {
                (REVERSE_RATIO, 0.72)
            } else {
                let idx = (gear.max(1) as usize - 1).min(GEAR_RATIOS.len() - 1);
                (GEAR_RATIOS[idx], GEAR_FORCE_MULT[idx])
            };
            let wheel_omega_ref = (fwd_speed_mps.abs() / wheel_r_avg).max(0.0);
            let coupled_rpm =
                wheel_omega_ref * gear_ratio * final_drive * (60.0 / std::f32::consts::TAU);
            let target_rpm_wheeled = if is_wheeled {
                let slip_rev = if controls.throttle.abs() > 0.05 && !controls.handbrake {
                    controls.throttle.abs() * 1150.0 * (1.0 - (v_fwd_abs / 12.0).clamp(0.0, 1.0))
                } else {
                    0.0
                };
                (IDLE_RPM + slip_rev).max(coupled_rpm).clamp(IDLE_RPM, REDLINE_RPM + 350.0)
            } else {
                IDLE_RPM
                    + (controls.throttle.abs() * 2400.0)
                    + ((speed_abs / max_speed_mps).clamp(0.0, 1.2) * 3800.0)
            };
            rpm_cur += (target_rpm_wheeled - rpm_cur) * (10.0 * dt).clamp(0.0, 1.0);

            let torque_norm = engine_torque_curve(rpm_cur);
            let shift_cut = if is_wheeled && shift_timer > 0.06 { 0.25 } else { 1.0 };
            let nominal_load = (mass * gravity_mps2) / (wheels.len().max(1) as f32);

            // 1. Raycast N-wheel suspension + load-sensitive Pacejka tire solver.
            for (idx, w) in wheels.iter().enumerate() {
                let prev_c = prev_comp.get(idx).copied().unwrap_or(0.0);
                let prev_spin = prev_spins.get(idx).copied().unwrap_or(0.0);
                let wheel_r_m = (w.radius * k).max(0.05);
                let Some(hit) = wheel_hits[idx] else {
                    // Free-spinning airborne wheel decays angular speed gently.
                    prev_omega[idx] *= (-0.8 * dt).exp();
                    let spin_rad = (prev_spin + prev_omega[idx] * dt) % std::f32::consts::TAU;
                    new_wheel_state.push(WheelTelemetry {
                        grounded: false,
                        surface: WheelSurface::Road,
                        slip: 0.0,
                        travel: 0.0,
                        contact_pos: [0.0; 3],
                        spin_rad,
                        spin_speed: prev_omega[idx],
                        normal_load: 0.0,
                        slip_angle: 0.0,
                    });
                    continue;
                };

                let comp_u = (w.travel + w.radius - hit.distance).clamp(0.0, w.travel);
                let comp_m = comp_u * k;
                new_prev_comp[idx] = comp_m;
                let comp_vel = (comp_m - prev_c) / dt;

                // Asymmetric bump/rebound damping + progressive bump stop near full travel
                // for heavy GTA-style body roll/dive without harsh bottom-out flips.
                let damp_scale = if is_wheeled {
                    if comp_vel >= 0.0 { 0.90 } else { 1.18 }
                } else {
                    1.0
                };
                let travel_m = (w.travel * k).max(0.02);
                let bump_excess = (comp_m - travel_m * 0.75).max(0.0);
                let bump_stop_f = if is_wheeled {
                    3.0 * w.stiffness * bump_excess
                } else {
                    0.0
                };
                let spring_f = w.stiffness * comp_m + bump_stop_f + w.damping * damp_scale * comp_vel;
                let f_n = spring_f.clamp(0.0, mass * gravity_mps2 * 4.0);

                let contact_m = Vector::new(hit.point[0] * k, hit.point[1] * k, hit.point[2] * k);
                let r_arm = contact_m - com_m;
                let v_pt = linvel + angvel.cross(r_arm);

                // Suspension force along world hit normal / chassis up.
                let hit_n = Vector::new(hit.normal[0], hit.normal[1], hit.normal[2])
                    .try_normalize()
                    .unwrap_or(up_w);
                let susp_imp = hit_n * (f_n * dt);
                total_impulse += susp_imp;
                total_torque_impulse += r_arm.cross(susp_imp);

                // Steered wheel basis on the contact plane.
                let steer_angle = if w.steerable {
                    -smoothed_steer * w.max_steer_rad.clamp(0.0, 1.2) * base_speed_lock
                } else {
                    0.0
                };
                let steer_rot = Rotation::from_axis_angle(up_w, steer_angle);
                let mut wheel_fwd = steer_rot * fwd_w;
                wheel_fwd = (wheel_fwd - hit_n * wheel_fwd.dot(hit_n))
                    .try_normalize()
                    .unwrap_or(fwd_w);
                let wheel_right = wheel_fwd.cross(hit_n).try_normalize().unwrap_or(right_w);

                let v_long = v_pt.dot(wheel_fwd);
                let v_lat = v_pt.dot(wheel_right);
                let wheel_speed = v_long.hypot(v_lat);

                let is_rear_handbrake = controls.handbrake && !w.steerable && !park_hold;
                let (material, reported_surface) = self.wheel_material(&hit);
                let surface = WheelSurface::from_material(material);
                let (grip, rolling, slip_stretch) = surface.tire_coefficients();
                let mu_load = load_sensitive_mu(w.grip, f_n, nominal_load) * grip;
                // High-grip mods (e.g. the 2.2-grip buggy) can generate more
                // roll torque than the outside suspension can resist. Limit
                // the lateral axis of the traction ellipse before load transfer
                // and rear lockup. Preserve longitudinal drive and brake grip.
                let lateral_grip = if drive_kind == DriveKind::Wheeled {
                    w.grip.min(1.45)
                } else if drive_kind == DriveKind::Tracked {
                    // Long contact patches scrub sideways during skid steering.
                    w.grip * (1.0 - 0.88 * smoothed_steer.abs())
                } else {
                    w.grip
                };
                let lat_mu = load_sensitive_mu(lateral_grip, f_n, nominal_load) * grip
                    * if is_rear_handbrake { 0.26 } else { 1.0 };
                let long_mu = if is_rear_handbrake {
                    mu_load * 0.62
                } else {
                    mu_load
                };
                let max_lat_f = f_n * lat_mu;
                let max_long_f = f_n * long_mu;

                // Lateral force: Pacejka slip-angle curve with low-speed static blend.
                let slip_angle = if wheel_speed > 0.25 {
                    (-v_lat / v_long.abs().max(1.5)).atan()
                } else {
                    0.0
                };
                let denom = (grounded_count.max(1) as f32) * dt;
                let mut f_lat = if is_wheeled {
                    let pacejka_f = max_lat_f * pacejka_lateral(slip_angle / slip_stretch);
                    let static_f = (-v_lat * mass / denom * 0.45).clamp(-max_lat_f, max_lat_f);
                    let blend = ((wheel_speed - 0.5) / 1.5).clamp(0.0, 1.0);
                    static_f + (pacejka_f - static_f) * blend
                } else {
                    (-v_lat * mass / denom * 0.7).clamp(-max_lat_f, max_lat_f)
                };
                if park_hold {
                    // Held still sideways too: velocity damping alone leaves a car across a
                    // slope creeping downhill.
                    let slope = gravity_mps2 * wheel_right.z * mass / (grounded_count.max(1) as f32);
                    f_lat = (-v_lat * mass / denom + slope).clamp(-max_lat_f, max_lat_f);
                }

                // Longitudinal drive (torque curve + gearbox), service brake (front-biased),
                // handbrake (rear lock only), engine braking, and rolling resistance.
                let mut f_long = 0.0f32;
                let mut wheelspin_ratio = 0.0f32;
                if is_rear_handbrake {
                    // Handbrake locks only rear wheels: moderate sliding drag, zero throttle.
                    let rear_count = (wheels.len().saturating_sub(steerable_count)).max(1) as f32;
                    let hb_cap = (tuning.brake_force * 0.42 / rear_count).min(max_long_f);
                    let stop_f = (-v_long * mass / denom * 0.65).clamp(-hb_cap, hb_cap);
                    f_long += stop_f;
                    wheelspin_ratio = if v_long.abs() > 1.0 { 0.85 } else { 0.0 };
                } else {
                    if drive_kind == DriveKind::Tracked {
                        let target = track_target(controls.throttle, smoothed_steer, w.mount[0], max_speed_mps);
                        let peak = tuning.engine_force / wheels.len() as f32;
                        // Reserve steering authority even when both speed errors
                        // would saturate the drive at launch.
                        let centre = controls.throttle * (max_speed_mps - smoothed_steer.abs() * max_speed_mps.min(3.0));
                        let surge = ((centre - fwd_speed_mps) / 2.0).clamp(-1.0, 1.0);
                        let differential = ((target - centre) - (v_long - fwd_speed_mps)) / 2.0;
                        let turn = differential.clamp(-1.0, 1.0);
                        f_long += power_limit * peak * (surge * (1.0 - turn.abs()) + turn);
                    } else if w.driven && controls.throttle.abs() > 1e-3 {
                        let drive_force = power_limit * if is_wheeled {
                            let desired_dir = controls.throttle.signum();
                            let over_top = (v_long * desired_dir > max_speed_mps)
                                || (gear < 0 && v_long < -(max_speed_mps * 0.28).max(8.0));
                            if over_top {
                                0.0
                            } else {
                                let per_wheel = tuning.engine_force / (driven_count.max(1) as f32);
                                controls.throttle * per_wheel * gear_force_mult * torque_norm * shift_cut
                            }
                        } else {
                            let speed_ratio = (fwd_speed_mps.abs() / max_speed_mps).clamp(0.0, 1.0);
                            let same_dir = controls.throttle * fwd_speed_mps >= 0.0;
                            let taper = if same_dir { (1.0 - speed_ratio).max(0.05) } else { 1.0 };
                            controls.throttle * (tuning.engine_force / (driven_count.max(1) as f32)) * taper
                        };
                        if max_long_f > 1.0 && drive_force.abs() > max_long_f {
                            wheelspin_ratio =
                                ((drive_force.abs() - max_long_f) / max_long_f).clamp(0.0, 1.0);
                        }
                        f_long += drive_force;
                    } else if w.driven && is_wheeled && service_brake < 0.05 && v_long.abs() > 0.3 {
                        // Off-throttle engine braking proportional to gear ratio and RPM.
                        let eng_brake_mag = (0.045 * tuning.engine_force / (driven_count.max(1) as f32))
                            * (gear_ratio / 2.2)
                            * (rpm_cur / REDLINE_RPM).clamp(0.15, 1.0)
                            * (v_long.abs() / 2.0).clamp(0.0, 1.0);
                        f_long -= v_long.signum() * eng_brake_mag;
                    }

                    if service_brake > 1e-3 {
                        // Front-biased braking (62/38) pairs with forward weight transfer.
                        let bias = if is_wheeled && steerable_count > 0 && steerable_count < wheels.len() {
                            if w.steerable { 1.24 } else { 0.76 }
                        } else {
                            1.0
                        };
                        let brake_cap =
                            (tuning.brake_force / (wheels.len().max(1) as f32)) * bias * service_brake;
                        // The parking brake also holds against the slope's pull along the
                        // wheel, so a parked car does not creep downhill a step at a time.
                        let hold_f = if park_hold {
                            gravity_mps2 * wheel_fwd.z * mass / (grounded_count.max(1) as f32)
                        } else {
                            0.0
                        };
                        let stop_f = (-v_long * mass / denom + hold_f).clamp(-brake_cap, brake_cap);
                        f_long += stop_f;
                    } else if is_wheeled {
                        // Small spatial drag variation over rubble, repeatable at the
                        // same contact point and with no vertical kick at rest.
                        let roughness = if surface == WheelSurface::Rock {
                            1.0 + 0.15 * (contact_m.x * 7.0 + contact_m.y * 11.0).sin()
                        } else {
                            1.0
                        };
                        let c_rr = rolling * roughness * f_n * (v_long.abs() / 0.5).clamp(0.0, 1.0);
                        f_long -= v_long.signum() * c_rr;
                    } else {
                        f_long += (-v_long * 0.15 * f_n).clamp(-max_long_f * 0.25, max_long_f * 0.25);
                    }
                }

                // Combined traction ellipse & longitudinal slip coupling into lateral grip.
                if wheelspin_ratio > 0.0 && is_wheeled {
                    // RWD wheelspin / lockup reduces available lateral grip -> natural power oversteer!
                    let lat_drop = (1.0 - 0.55 * wheelspin_ratio).max(0.35);
                    f_lat *= lat_drop;
                }
                let eff_max_long = max_long_f.max(1.0);
                let eff_max_lat = max_lat_f.max(1.0);
                let ellipse = (f_long / eff_max_long).hypot(f_lat / eff_max_lat);
                let mut slip = (slip_angle.abs() / 0.35).clamp(0.0, 1.0).max(wheelspin_ratio);
                if ellipse > 1.0 && ellipse.is_finite() {
                    let scale = 1.0 / ellipse;
                    f_long *= scale;
                    f_lat *= scale;
                    slip = slip.max((ellipse - 1.0).clamp(0.0, 1.0));
                }

                let tire_imp = (wheel_fwd * f_long + wheel_right * f_lat) * dt;
                // Real weight transfer: 0.78 Z arm gives visible brake dive, throttle squat,
                // and body roll in corners while progressive bump stops + anti-roll prevent flips.
                let z_arm_scale = if is_wheeled { 0.78 } else { 0.35 };
                let tire_arm = Vector::new(r_arm.x, r_arm.y, r_arm.z * z_arm_scale);
                total_impulse += tire_imp;
                total_torque_impulse += tire_arm.cross(tire_imp);

                // Wheel angular velocity (locks to 0 on handbrake, spins faster on wheelspin).
                let target_omega = if is_rear_handbrake {
                    0.0
                } else {
                    (v_long / wheel_r_m)
                        + if wheelspin_ratio > 0.0 && controls.throttle.abs() > 0.05 {
                            controls.throttle.signum() * wheelspin_ratio * 22.0
                        } else {
                            0.0
                        }
                };
                let omega_blend = if is_rear_handbrake { 18.0 * dt } else { 14.0 * dt };
                prev_omega[idx] += (target_omega - prev_omega[idx]) * omega_blend.clamp(0.0, 1.0);
                let spin_rad = (prev_spin + prev_omega[idx] * dt) % std::f32::consts::TAU;
                new_wheel_state.push(WheelTelemetry {
                    grounded: true,
                    surface: reported_surface,
                    slip,
                    travel: comp_u,
                    contact_pos: hit.point,
                    spin_rad,
                    spin_speed: prev_omega[idx],
                    normal_load: f_n,
                    slip_angle,
                });
            }

            // Quadratic aerodynamic drag for wheeled vehicles (calibrated so top-gear power
            // balances drag cleanly near `max_speed_mps`, preserving momentum at low speed).
            if is_wheeled && speed_abs > 0.5 {
                let top_drive = tuning.engine_force * GEAR_FORCE_MULT[4] * 0.84;
                let roll_at_top = 0.015 * mass * gravity_mps2;
                let lin_at_top = tuning.linear_drag.clamp(0.0, 20.0) * mass * max_speed_mps;
                let c_aero = ((top_drive - roll_at_top - lin_at_top) / (max_speed_mps * max_speed_mps))
                    .clamp(0.35, 12.0);
                let aero_f = c_aero * speed_abs * speed_abs;
                let drag_dir = -linvel / speed_abs;
                total_impulse += drag_dir * (aero_f * dt);
            }

            // [owner-feel 12-17] Extra gravity while no wheel touches: jumps land instead of
            // floating (the "flying" feel of arcade bikes). Real gravity on the ground.
            if is_wheeled && grounded_count == 0 && !wheels.is_empty() {
                total_impulse += Vector::new(0.0, 0.0, -AIR_EXTRA_GRAVITY * mass * gravity_mps2 * dt);
            }

            // Anti-roll bar for multi-wheel vehicles.
            if matches!(drive_kind, DriveKind::Wheeled) && wheels.len() >= 2 && tuning.anti_roll > 0.0 {
                for i in 0..wheels.len() {
                    if wheels[i].mount[0] >= 0.0 {
                        continue;
                    }
                    // Find right-side partner with closest Y coordinate.
                    if let Some((j, _)) = wheels
                        .iter()
                        .enumerate()
                        .filter(|(_, w)| w.mount[0] > 0.0)
                        .min_by(|(_, a), (_, b)| {
                            (a.mount[1] - wheels[i].mount[1])
                                .abs()
                                .total_cmp(&(b.mount[1] - wheels[i].mount[1]).abs())
                        })
                    {
                        let diff = new_prev_comp[i] - new_prev_comp[j];
                        let anti_f = (diff * tuning.anti_roll).clamp(-mass * gravity_mps2, mass * gravity_mps2);
                        let arm_l = rot * Vector::new(wheels[i].mount[0] * k, wheels[i].mount[1] * k, 0.0);
                        let arm_r = rot * Vector::new(wheels[j].mount[0] * k, wheels[j].mount[1] * k, 0.0);
                        // The more compressed side is the low side: the bar lifts it and
                        // pulls the other side down, resisting the roll (it used to push the
                        // low side further down, which made cars tip easily).
                        total_torque_impulse += arm_l.cross(up_w * (anti_f * dt));
                        total_torque_impulse += arm_r.cross(-up_w * (anti_f * dt));
                    }
                }
            }

            // 2. DriveKind::Bike speed-dependent lean-banking gyro stabilization.
            if matches!(drive_kind, DriveKind::Bike) {
                let speed_factor = (linvel.length() / 10.0).clamp(0.0, 1.0);
                let target_lean = controls.steer * tuning.bike_lean_max_rad.clamp(0.0, 0.9) * speed_factor;
                // Roll angle: dot(right_w, world_up) ≈ -sin(roll).
                let current_roll = (-right_w.z).clamp(-1.0, 1.0).asin();
                let roll_rate = angvel.dot(fwd_w);
                let kp = mass * 18.0;
                let kd = mass * 4.5;
                let lean_torque = ((target_lean - current_roll) * kp - roll_rate * kd)
                    .clamp(-MAX_VEHICLE_TORQUE_NM, MAX_VEHICLE_TORQUE_NM);
                total_torque_impulse += fwd_w * (lean_torque * dt);
            }

            // 3. DriveKind::HoverBoat multi-point buoyancy / hover cushion + thrust/rudder.
            let mut submerged_frac = 0.0f32;
            if matches!(drive_kind, DriveKind::HoverBoat) {
                let corners_local = [
                    [-half_extents[0] * 0.75, half_extents[1] * 0.75, -half_extents[2]],
                    [half_extents[0] * 0.75, half_extents[1] * 0.75, -half_extents[2]],
                    [-half_extents[0] * 0.75, -half_extents[1] * 0.75, -half_extents[2]],
                    [half_extents[0] * 0.75, -half_extents[1] * 0.75, -half_extents[2]],
                ];
                let hover_h_u = tuning.hover_height.max(4.0);
                let corner_force_cap = mass * gravity_mps2 * tuning.buoyancy_strength.clamp(0.5, 6.0) * 0.5;
                let mut submerged_hits = 0u32;
                let mut corner_support: [(Vector, f32); 4] = [(Vector::ZERO, 0.0); 4];

                let mut corner_water: [Option<f32>; 4] = [None; 4];
                let mut corner_p_m: [Vector; 4] = [Vector::ZERO; 4];
                let mut corner_p_u: [[f32; 3]; 4] = [[0.0; 3]; 4];
                for (ci, cl) in corners_local.iter().enumerate() {
                    let p_m = pos_m + rot * Vector::new(cl[0] * k, cl[1] * k, cl[2] * k);
                    let p_u = [p_m.x / k, p_m.y / k, p_m.z / k];
                    corner_p_m[ci] = p_m;
                    corner_p_u[ci] = p_u;
                    corner_water[ci] = self.water_surface_for(p_u);
                }

                {
                    let q = self.queries_no_hitvol();
                    for ci in 0..4 {
                        let p_m = corner_p_m[ci];
                        let p_u = corner_p_u[ci];
                        let water_z = corner_water[ci];
                        let ground_z = q
                            .ray(p_u, [0.0, 0.0, -1.0], hover_h_u + half_extents[2] * 2.0, &filter)
                            .map(|h| p_u[2] - h.distance);
                        let support_z = match (water_z, ground_z) {
                            (Some(wz), Some(gz)) => Some(wz.max(gz)),
                            (Some(wz), None) => Some(wz),
                            (None, Some(gz)) => Some(gz),
                            (None, None) => None,
                        };
                        if let Some(wz) = water_z {
                            if p_u[2] <= wz + hover_h_u * 0.25 {
                                submerged_hits += 1;
                            }
                        }
                        if let Some(sz) = support_z {
                            let target_z = sz + hover_h_u;
                            let depth_u = (target_z - p_u[2]).clamp(0.0, hover_h_u * 2.5);
                            if depth_u > 0.0 {
                                let ratio = depth_u / hover_h_u;
                                let r_arm = p_m - com_m;
                                let v_z = (linvel + angvel.cross(r_arm)).z;
                                let f_up = (mass * gravity_mps2 * 0.25 * tuning.buoyancy_strength * ratio
                                    - v_z * mass * 0.85)
                                    .clamp(0.0, corner_force_cap);
                                corner_support[ci] = (r_arm, f_up);
                            }
                        }
                    }
                }
                submerged_frac = (submerged_hits as f32) / 4.0;
                for (r_arm, f_up) in corner_support {
                    if f_up > 0.0 {
                        let imp = Vector::new(0.0, 0.0, f_up * dt);
                        total_impulse += imp;
                        total_torque_impulse += r_arm.cross(imp);
                    }
                }
                // Horizontal thrust & rudder torque.
                let flat_fwd = Vector::new(fwd_w.x, fwd_w.y, 0.0)
                    .try_normalize()
                    .unwrap_or(Vector::new(0.0, 1.0, 0.0));
                let flat_right = Vector::new(flat_fwd.y, -flat_fwd.x, 0.0);
                let speed_ratio = (linvel.length() / max_speed_mps).clamp(0.0, 1.0);
                let thrust_f = controls.throttle * power_limit * tuning.engine_force * (1.0 - speed_ratio * 0.85);
                total_impulse += flat_fwd * (thrust_f * dt);
                // Keel lateral drag.
                let lat_v = linvel.dot(flat_right);
                total_impulse += flat_right * (-lat_v * mass * 1.4 * dt);
                // Rudder yaw.
                let yaw_t = -controls.steer * tuning.vtol_torque.max(mass * 3.5);
                total_torque_impulse += Vector::new(0.0, 0.0, yaw_t * dt);
            }

            // 4. DriveKind::VtolAircraft collective lift + cyclic pitch/roll/yaw + aero drag.
            if matches!(drive_kind, DriveKind::VtolAircraft) {
                let collective = (0.5 + 0.5 * controls.lift).clamp(0.0, 1.0);
                let lift_f = collective * tuning.vtol_lift_force.clamp(0.0, MAX_VEHICLE_FORCE_N);
                total_impulse += up_w * (lift_f * dt);
                // Forward cruise thrust.
                if controls.throttle.abs() > 1e-3 {
                    total_impulse += fwd_w * (controls.throttle * power_limit * tuning.engine_force * dt);
                }
                // Cyclic pitch (around +X right), roll (around +Y forward), yaw (around +Z up).
                let t_mag = tuning.vtol_torque.clamp(0.0, MAX_VEHICLE_TORQUE_NM);
                let ctrl_torque = right_w * (controls.pitch * t_mag)
                    + fwd_w * (controls.roll * t_mag)
                    + up_w * (-controls.steer * t_mag);
                total_torque_impulse += ctrl_torque * dt;
                // Gentle auto-leveling when cyclic pitch/roll inputs are neutral.
                if controls.pitch.abs() < 0.05 && controls.roll.abs() < 0.05 {
                    let level_axis = up_w.cross(Vector::new(0.0, 0.0, 1.0));
                    total_torque_impulse += level_axis * (mass * 6.0 * dt);
                }
                // AI lateral drift damping so VTOL air-taxi tracks waypoints and hovers crisply.
                if ai_drive.is_some() {
                    let flat_fwd = Vector::new(fwd_w.x, fwd_w.y, 0.0)
                        .try_normalize()
                        .unwrap_or(Vector::new(0.0, 1.0, 0.0));
                    let flat_right = Vector::new(flat_fwd.y, -flat_fwd.x, 0.0);
                    let lat_v = linvel.dot(flat_right);
                    let lat_damp = (-lat_v * mass * 2.2).clamp(-tuning.engine_force, tuning.engine_force);
                    total_impulse += flat_right * (lat_damp * dt);
                }
            }

            // 5. Queued external forces & torques from `apply-force` / `apply-torque`.
            for pf in pending_forces {
                let f = Vector::new(pf.force_n[0], pf.force_n[1], pf.force_n[2]);
                let p_w = pos_m + rot * Vector::new(
                    pf.local_point_units[0] * k,
                    pf.local_point_units[1] * k,
                    pf.local_point_units[2] * k,
                );
                let imp = f * dt;
                total_impulse += imp;
                total_torque_impulse += (p_w - com_m).cross(imp);
            }
            for pt in pending_torques {
                let t = Vector::new(pt[0], pt[1], pt[2]);
                total_torque_impulse += t * dt;
            }

            // Apply impulses and enforce strict finite velocity clamps.
            if let Some(body) = self.w.bodies.get_mut(body_h) {
                if total_impulse.length_squared() > 1e-12 && total_impulse.is_finite() {
                    body.apply_impulse(total_impulse, true);
                }
                if total_torque_impulse.length_squared() > 1e-12 && total_torque_impulse.is_finite() {
                    body.apply_torque_impulse(total_torque_impulse, true);
                }
                let lv = clamp_vec3(body.linvel(), MAX_VEHICLE_LINVEL_MPS);
                let av = clamp_vec3(body.angvel(), MAX_VEHICLE_ANGVEL_RAD);
                body.set_linvel(lv, false);
                body.set_angvel(av, false);
            }

            // Update telemetry (RPM, gear, smoothed steer, altitude, submerged, wheels).
            if let Some(v) = self.vehicles.get_mut(&vid) {
                v.controls = controls;
                v.ai_drive = ai_drive;
                v.wheel_state = new_wheel_state;
                v.prev_compression_m = new_prev_comp;
                v.wheel_omega = prev_omega;
                v.gear = gear;
                v.shift_timer = shift_timer;
                v.smoothed_steer = smoothed_steer;
                v.rpm = rpm_cur;
                v.altitude = chassis_altitude;
                v.submerged = submerged_frac;
            }
        }
    }

    /// Solve hitch break checks and tow-chain / winch taut-distance constraints once per substep.
    pub(crate) fn drive_vehicle_joints(&mut self) {
        if self.vehicle_joints.is_empty() {
            return;
        }
        let dt = self.params.dt.max(1e-4);
        let k = self.k;
        let joint_ids: Vec<u64> = self.vehicle_joints.keys().copied().collect();

        for jid in joint_ids {
            let Some((spec, body_a, body_b, rapier_joint, mut curr_rest_u, target_rest_u)) =
                self.vehicle_joints.get(&jid).map(|j| {
                    (
                        j.spec,
                        j.body_a,
                        j.body_b,
                        j.rapier_joint,
                        j.current_rest_length_u,
                        j.target_rest_length_u,
                    )
                })
            else {
                continue;
            };

            let alive_a = self.vehicles.contains_key(&spec.vehicle_a)
                && self.w.bodies.get(body_a).is_some();
            let alive_b = match spec.target {
                VehicleJointTarget::Vehicle(vb) => {
                    self.vehicles.contains_key(&vb) && self.w.bodies.get(body_b).is_some()
                }
                VehicleJointTarget::WorldRef(_) => self.w.bodies.get(body_b).is_some(),
            };
            if !alive_a || !alive_b {
                self.remove_vehicle_joint(jid);
                if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                    self.vehicle_joints_broken.push(VehicleJointBroken {
                        joint_id: jid,
                        vehicle_a: spec.vehicle_a,
                        reason: VehicleJointBreakReason::EndpointRemoved,
                    });
                }
                continue;
            }

            let (pose_a, com_a, lv_a, av_a, mass_a) = {
                let b = &self.w.bodies[body_a];
                (*b.position(), b.center_of_mass(), b.linvel(), b.angvel(), b.mass().max(1.0))
            };
            let (pose_b, com_b, lv_b, av_b, mass_b) = {
                let b = &self.w.bodies[body_b];
                (*b.position(), b.center_of_mass(), b.linvel(), b.angvel(), b.mass().max(1.0))
            };
            let pa_local = Vector::new(spec.anchor_a[0] * k, spec.anchor_a[1] * k, spec.anchor_a[2] * k);
            let pb_local = Vector::new(spec.anchor_b[0] * k, spec.anchor_b[1] * k, spec.anchor_b[2] * k);
            let p_a = pose_a.translation + pose_a.rotation * pa_local;
            let p_b = pose_b.translation + pose_b.rotation * pb_local;
            let delta = p_b - p_a;
            let dist_m = delta.length();
            let m_eff = (mass_a * mass_b) / (mass_a + mass_b).max(1e-3);

            match spec.kind {
                VehicleJointKind::Hitch => {
                    if spec.break_force > 0.0 {
                        // Estimate hitch tension from Rapier joint impulse and anchor separation.
                        let mut force_n = 0.0f32;
                        if let Some(jh) = rapier_joint {
                            if let Some(j) = self.w.impulse_joints.get(jh) {
                                let imp_mag = j.impulses.iter().take(3).map(|x| x * x).sum::<f32>().sqrt();
                                if imp_mag.is_finite() {
                                    force_n = force_n.max(imp_mag / dt);
                                }
                            }
                        }
                        if dist_m > 0.02 {
                            let sep_force = dist_m * m_eff * 240.0;
                            force_n = force_n.max(sep_force);
                        }
                        if force_n > spec.break_force {
                            self.remove_vehicle_joint(jid);
                            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                                self.vehicle_joints_broken.push(VehicleJointBroken {
                                    joint_id: jid,
                                    vehicle_a: spec.vehicle_a,
                                    reason: VehicleJointBreakReason::Overstressed,
                                });
                            }
                        }
                    }
                }
                VehicleJointKind::TowChain | VehicleJointKind::Winch => {
                    if matches!(spec.kind, VehicleJointKind::Winch) {
                        if spec.winch_speed > 0.0 {
                            let max_delta = spec.winch_speed * dt;
                            let diff = target_rest_u - curr_rest_u;
                            curr_rest_u = if diff.abs() <= max_delta {
                                target_rest_u
                            } else {
                                curr_rest_u + diff.signum() * max_delta
                            }
                            .max(0.0);
                        } else {
                            curr_rest_u = target_rest_u.max(0.0);
                        }
                        if let Some(j) = self.vehicle_joints.get_mut(&jid) {
                            j.current_rest_length_u = curr_rest_u;
                        }
                    }

                    let rest_m = (curr_rest_u * k).max(0.0);
                    // Pull ONLY when taut (`dist_m > rest_m`), never push when slack.
                    if dist_m > rest_m && dist_m > 1e-5 {
                        let dir = delta / dist_m;
                        let stretch_m = dist_m - rest_m;
                        let r_a = p_a - com_a;
                        let r_b = p_b - com_b;
                        let v_a = lv_a + av_a.cross(r_a);
                        let v_b = lv_b + av_b.cross(r_b);
                        let v_sep = (v_b - v_a).dot(dir);

                        let k_spring = m_eff * 180.0;
                        let c_damp = m_eff * 18.0;
                        let tension_n = (k_spring * stretch_m + c_damp * v_sep).clamp(0.0, MAX_VEHICLE_FORCE_N);

                        if spec.break_force > 0.0 && tension_n > spec.break_force {
                            self.remove_vehicle_joint(jid);
                            if self.vehicle_joints_broken.len() < MAX_JOINT_EVENTS_PER_WORLD {
                                self.vehicle_joints_broken.push(VehicleJointBroken {
                                    joint_id: jid,
                                    vehicle_a: spec.vehicle_a,
                                    reason: VehicleJointBreakReason::Overstressed,
                                });
                            }
                            continue;
                        }

                        if tension_n > 1e-4 {
                            let imp = dir * (tension_n * dt);
                            if let Some(ba) = self.w.bodies.get_mut(body_a) {
                                ba.apply_impulse(imp, true);
                                ba.apply_torque_impulse(r_a.cross(imp), true);
                            }
                            if let Some(bb) = self.w.bodies.get_mut(body_b) {
                                bb.apply_impulse(-imp, true);
                                bb.apply_torque_impulse(r_b.cross(-imp), true);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Collect significant collision impulses on vehicle bodies after `step_world()`.
    pub(crate) fn collect_vehicle_impacts(&mut self) {
        if self.vehicles.is_empty() {
            return;
        }
        let k = self.k;
        let mut events = Vec::new();
        let mut actor_hits = Vec::new();
        let mut stabilize = BTreeSet::new();
        let mut seen_actors: BTreeSet<(u32, u32)> = BTreeSet::new();
        for (&vid, v) in &self.vehicles {
            // A co-op proxy's hits are the host's to make.
            if v.proxy {
                continue;
            }
            let threshold = v.spec.tuning.impact_threshold.max(10.0);
            let linvel = self
                .w
                .bodies
                .get(v.body)
                .map(|b| b.linvel())
                .unwrap_or(Vector::ZERO);
            let speed_mps = linvel.length();

            for pair in self.w.contact_pairs_with(v.collider) {
                let other_c = if pair.collider1 == v.collider {
                    pair.collider2
                } else {
                    pair.collider1
                };
                let other_owner = self
                    .w
                    .colliders
                    .get(other_c)
                    .and_then(|co| Owner::decode(co.user_data));
                let mut actor_id_hit: Option<u32> = None;
                let hit_ref = match other_owner {
                    Some(Owner::Ref { form_id, .. }) if form_id == vid => continue,
                    Some(Owner::Ref { form_id, .. }) => Some(form_id),
                    Some(Owner::Actor { form_id, part, .. }) => {
                        if v.occupants.contains(&form_id) || part == crate::gore::GORE_PART {
                            continue;
                        }
                        actor_id_hit = Some(form_id);
                        Some(form_id)
                    }
                    Some(Owner::Character { id }) => {
                        if v.occupants.contains(&id) {
                            continue;
                        }
                        actor_id_hit = Some(id);
                        Some(id)
                    }
                    _ => None,
                };
                let mut best_imp = 0.0f32;
                let mut total_imp = 0.0f32;
                let mut best_point = [0.0f32; 3];
                let mut best_normal = [0.0f32, 0.0, 1.0];
                for manifold in pair.manifolds() {
                    let n = if pair.collider1 == v.collider {
                        manifold.data.normal
                    } else {
                        -manifold.data.normal
                    };
                    for pt in &manifold.points {
                        let imp = pt.data.impulse.abs();
                        total_imp += imp;
                        if imp > best_imp {
                            best_imp = imp;
                            let world_p = if pair.collider1 == v.collider {
                                self.w.colliders.get(v.collider).map(|c| c.position().transform_point(pt.local_p1))
                            } else {
                                self.w.colliders.get(v.collider).map(|c| c.position().transform_point(pt.local_p2))
                            };
                            if let Some(wp) = world_p {
                                best_point = [wp.x / k, wp.y / k, wp.z / k];
                            }
                            best_normal = [n.x, n.y, n.z];
                        }
                    }
                }
                // Require the actual collider: unrelated world refs can share an integer id.
                let chassis = hit_ref.and_then(|id| self.vehicles.get(&id)
                    .filter(|other| other.collider == other_c && !other.proxy
                        && !v.spec.wheels.is_empty() && !other.spec.wheels.is_empty())
                    .map(|other| (id, other)));
                let impulse = if chassis.is_some() { total_imp } else { best_imp };
                if impulse >= threshold && impulse.is_finite() {
                    let chassis_contact = chassis.map(|(id, other)| {
                        let n = Vector::new(best_normal[0], best_normal[1], best_normal[2]);
                        let closing = (v.before_solve - other.before_solve).dot(n).max(0.0);
                        if matches!(v.spec.drive_kind, DriveKind::Wheeled)
                            && matches!(other.spec.drive_kind, DriveKind::Wheeled)
                            && v.wheel_state.iter().filter(|w| w.grounded).count() >= 2
                            && best_normal[2].abs() < 0.6
                        {
                            stabilize.insert(vid);
                        }
                        (id, closing, (linvel - v.before_solve).length())
                    });
                    events.push(VehicleImpact {
                        vehicle_id: vid,
                        chassis_contact,
                        solver_velocities: chassis_contact.map(|_| [
                            [v.before_solve.x, v.before_solve.y, v.before_solve.z],
                            [linvel.x, linvel.y, linvel.z],
                        ]),
                        hit_ref,
                        impulse: best_imp,
                        total_impulse: total_imp,
                        point: best_point,
                        normal: best_normal,
                    });
                }
                if let Some(aid) = actor_id_hit {
                    // A zero-impulse manifold has no selected normal or point.
                    // Let the volume pass below find that actor instead.
                    if best_imp > 0.0 && speed_mps >= 0.75 && seen_actors.insert((vid, aid)) {
                        actor_hits.push(VehicleActorHit {
                            vehicle_id: vid,
                            actor_id: aid,
                            point: best_point,
                            // Actor-hit normals point back towards the chassis, as in the sweep.
                            normal: best_normal.map(|x| -x),
                            vehicle_vel_mps: [linvel.x, linvel.y, linvel.z],
                            vehicle_mass_kg: v.spec.mass,
                        });
                    }
                }
            }

            // Living actor hit volumes (`self.actors`) use `NO_CONTACTS` for Rapier solver
            // isolation (and characters sit in `CHARACTER_SOLVER`), so detect chassis-vs-actor
            // overlaps explicitly without creating an infinite-mass kinematic bounce.
            if speed_mps >= 0.75 && !self.actors.is_empty() {
                if let Some(col_pose) = self.w.colliders.get(v.collider).map(|c| *c.position()) {
                    let pos_m = col_pose.translation;
                    let rot = col_pose.rotation;
                    let right_w = rot * Vector::new(1.0, 0.0, 0.0);
                    let fwd_w = rot * Vector::new(0.0, 1.0, 0.0);
                    let up_w = rot * Vector::new(0.0, 0.0, 1.0);
                    let hx = v.spec.half_extents[0] * k;
                    let hy = v.spec.half_extents[1] * k;
                    let hz = v.spec.half_extents[2] * k;
                    for (&aid, ab) in &self.actors {
                        if v.occupants.contains(&aid) || seen_actors.contains(&(vid, aid)) {
                            continue;
                        }
                        let r_m = ab.volume.radius.max(1.0) * k;
                        let h_m = ab.volume.height.max(ab.volume.radius * 2.0) * k;
                        let z0 = ab.volume.feet[2] * k;
                        let z1 = z0 + h_m;
                        let p_m = Vector::new(
                            ab.volume.feet[0] * k,
                            ab.volume.feet[1] * k,
                            pos_m.z.clamp(z0, z1),
                        );
                        let d = p_m - pos_m;
                        let lx = d.dot(right_w);
                        let ly = d.dot(fwd_w);
                        let lz = d.dot(up_w);
                        if lx.abs() > hx + r_m || ly.abs() > hy + r_m || lz.abs() > hz + r_m {
                            continue;
                        }
                        let d_len = d.length();
                        if d_len > 1e-3 && linvel.dot(d / d_len) < -0.25 * speed_mps {
                            continue;
                        }
                        seen_actors.insert((vid, aid));
                        // Closest box feature, not the centre ray: a glancing side
                        // contact must not inherit the car's forward speed.
                        let offset = right_w * (lx.clamp(-hx, hx) - lx)
                            + fwd_w * (ly.clamp(-hy, hy) - ly)
                            + up_w * (lz.clamp(-hz, hz) - lz);
                        if offset.length_squared() > r_m * r_m {
                            continue;
                        }
                        let n = if offset.length_squared() > 1e-8 {
                            offset.normalize()
                        } else if hx - lx.abs() < hy - ly.abs() {
                            -right_w * lx.signum()
                        } else {
                            -fwd_w * ly.signum()
                        };
                        let point = [p_m.x / k, p_m.y / k, p_m.z / k];
                        let normal = [n.x, n.y, n.z];
                        actor_hits.push(VehicleActorHit {
                            vehicle_id: vid,
                            actor_id: aid,
                            point,
                            normal,
                            vehicle_vel_mps: [linvel.x, linvel.y, linvel.z],
                            vehicle_mass_kg: v.spec.mass,
                        });
                        // Estimate inelastic impulse against an 80 kg reference actor so
                        // `events-v02::vehicle-impact` also fires for vehicle-actor collisions.
                        let est_imp = v.spec.mass * speed_mps * (80.0 / (v.spec.mass + 80.0));
                        if est_imp >= threshold.min(80.0) && est_imp.is_finite() {
                            events.push(VehicleImpact {
                                vehicle_id: vid,
                                chassis_contact: None,
                                solver_velocities: None,
                                hit_ref: Some(aid),
                                impulse: est_imp,
                                total_impulse: est_imp,
                                point,
                                normal,
                            });
                        }
                    }
                }
            }
        }
        // Keep Rapier's horizontal momentum exchange. Limit upward kick and angular
        // speed only for grounded, predominantly horizontal wheel-vehicle contacts.
        for id in stabilize {
            let v = &self.vehicles[&id];
            if let Some(body) = self.w.bodies.get_mut(v.body) {
                let mut lv = body.linvel();
                lv.z = lv.z.min(v.before_solve.z.max(1.5));
                body.set_linvel(lv, true);
                body.set_angvel(clamp_vec3(body.angvel(), 2.0), true);
            }
        }
        for ev in events {
            if self.vehicle_impacts.len() < MAX_IMPACT_EVENTS_PER_WORLD {
                self.vehicle_impacts.push(ev);
            }
        }
        for hit in actor_hits {
            if self.vehicle_actor_hits.len() < MAX_IMPACT_EVENTS_PER_WORLD {
                self.vehicle_actor_hits.push(hit);
            }
        }
    }
}


/// Share of a ground-origin model's spec centre height its mass is placed at.
/// Radius of the chassis collider's rounded edges (metres).
const CHASSIS_EDGE_RADIUS_M: f32 = 0.18;
/// Friction of the chassis shell against the world: low, so scraping slows, never stops.
const CHASSIS_FRICTION: f32 = 0.12;
const COM_HEIGHT_SHARE: f32 = 0.6;

/// Extra gravity (times g) on a wheeled vehicle with no wheel on the ground.
const AIR_EXTRA_GRAVITY: f32 = 0.7;

/// [design 12-18] Below this speed (m/s, ~9 km/h) an empty, undriven car's parking brake
/// catches it: a parked car holds on a hill instead of rolling away, and a car shoved by a
/// hit rolls and slides at full momentum until it slows to a jog, then stops.
const PARK_HOLD_SPEED_MPS: f32 = 2.5;

/// Whether an empty car's parking brake holds it this step: nobody aboard, no autopilot,
/// not towed, no throttle, and slower than [`PARK_HOLD_SPEED_MPS`].
fn parking_brake_holds(
    empty: bool,
    ai_driven: bool,
    towed: bool,
    controls: &VehicleControls,
    speed_mps: f32,
) -> bool {
    empty
        && !ai_driven
        && !towed
        && controls.throttle.abs() <= 1e-3
        && speed_mps.is_finite()
        && speed_mps < PARK_HOLD_SPEED_MPS
}

/// [design 12-20] Below this speed (m/s) a car whose seated driver gives no input holds
/// still, like an automatic's brake hold: it does not creep down a slope with nobody
/// pressing anything. Faster than this it coasts as before.
const IDLE_HOLD_SPEED_MPS: f32 = 1.0;

/// Whether a driven car's brake hold catches it this step: someone aboard, no autopilot,
/// not towed, no throttle (or reverse), and slower than [`IDLE_HOLD_SPEED_MPS`]. A held
/// brake or handbrake at that speed is the same hold.
fn idle_brake_holds(
    occupied: bool,
    ai_driven: bool,
    towed: bool,
    controls: &VehicleControls,
    speed_mps: f32,
) -> bool {
    occupied
        && !ai_driven
        && !towed
        && controls.throttle.abs() <= 1e-3
        && speed_mps.is_finite()
        && speed_mps < IDLE_HOLD_SPEED_MPS
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::primitive::{primitive_object, BoundsMeaning, Primitive, PrimitiveKind};
    use crate::world::{PhysParams, RefPose};

    fn static_box(half_extents: [f32; 3], layer: u8) -> fnv_collide::CollisionObject {
        primitive_object(
            &Primitive {
                bounds: half_extents,
                kind: PrimitiveKind::Box,
                layer: Some(u32::from(layer)),
            },
            BoundsMeaning::HalfExtents,
        )
        .expect("static box")
    }

    #[test]
    fn away_swept_hold_discards_force_and_torque_and_restores_gravity() {
        let mut w = flat_ground_world();
        let id = VEHICLE_PHYS_ID_BASE + 44;
        w.add_vehicle(id, highwayman_spec([0., 0., 200.])).unwrap();
        w.apply_vehicle_hit_response(id, [10., 0., 0.], [0.; 3]);
        w.apply_vehicle_force(id, [10000.; 3], [1.; 3]).unwrap();
        w.apply_vehicle_torque(id, [200.; 3]).unwrap();
        w.fence_vehicle_stream(|mid, radius| {
            assert!(mid[0] > 0. && radius > mid[0]);
            false
        });
        w.step();
        let v = &w.vehicles[&id];
        assert!(v.ground_hold.is_some());
        assert!(v.pending_forces.is_empty() && v.pending_torques.is_empty());
        assert_eq!(w.vehicle_state(id).unwrap().linear_vel, [0.; 3]);
        w.fence_vehicle_stream(|_, _| true);
        w.step();
        assert!(w.vehicles[&id].ground_hold.is_none());
        assert!(w.vehicle_state(id).unwrap().linear_vel[2] < 0.);
    }

    #[test]
    fn away_retirement_purges_only_the_old_solvers_contacts_and_arrivals() {
        let mut a = flat_ground_world();
        let mut b = flat_ground_world();
        let id = VEHICLE_PHYS_ID_BASE + 42;
        for p in [&mut a, &mut b] {
            p.add_vehicle(id, highwayman_spec([0., 0., 40.])).unwrap();
            p.vehicle_impacts.push(VehicleImpact {
                vehicle_id: id + 1, hit_ref: None, chassis_contact: Some((id, 2., 1.)),
                solver_velocities: None, impulse: 1., total_impulse: 1., point: [0.; 3], normal: [0.; 3],
            });
            p.vehicle_actor_hits.push(VehicleActorHit {
                vehicle_id: id, actor_id: 17, point: [0.; 3], normal: [0.; 3],
                vehicle_vel_mps: [0.; 3], vehicle_mass_kg: 900.,
            });
            p.vehicle_ai_arrivals.push(VehicleAiArrived { vehicle_id: id, waypoint_index: 0, completed: true });
        }
        assert!(a.remove_vehicle(id));
        a.add_vehicle(id, highwayman_spec([0., 0., 40.])).unwrap();
        assert!(a.drain_vehicle_impacts().is_empty());
        assert!(a.drain_vehicle_actor_hits().is_empty());
        assert!(a.drain_vehicle_ai_arrivals().is_empty());
        assert_eq!(b.drain_vehicle_impacts().len(), 1);
        assert_eq!(b.drain_vehicle_actor_hits().len(), 1);
        assert_eq!(b.drain_vehicle_ai_arrivals().len(), 1);
    }

    fn flat_ground_world() -> PhysWorld {
        test_track(5000.0, None)
    }

    fn test_track(extent: f32, material: Option<u32>) -> PhysWorld {
        let mut w = PhysWorld::new(PhysParams::default());
        let mut floor = static_box([extent, extent, 20.0], layers::GROUND);
        floor.material = material;
        w.add_ref(
            &RefPose {
                form_id: 1,
                position: [0.0, 0.0, -20.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[floor],
        );
        w.update_queries();
        w
    }

    fn buggy_wheels() -> Vec<WheelSpec> {
        let mk = |x: f32, y: f32, steerable: bool, driven: bool| WheelSpec {
            mount: [x, y, -20.0],
            radius: 22.0,
            travel: 24.0,
            stiffness: 24_000.0,
            damping: 3_200.0,
            steerable,
            driven,
            max_steer_rad: 0.55,
            grip: 1.6,
        };
        vec![
            mk(-46.0, 72.0, true, false),
            mk(46.0, 72.0, true, false),
            mk(-46.0, -68.0, false, true),
            mk(46.0, -68.0, false, true),
        ]
    }

    #[test]
    fn a_car_drives_through_a_post_only_when_told_to() {
        for through in [false, true] {
            let mut w = test_track(20_000.0, None);
            let post = static_box([8.0, 8.0, 100.0], layers::GROUND);
            w.add_ref(
                &RefPose {
                    form_id: 77,
                    position: [30.0, 600.0, 100.0],
                    rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                    scale: 1.0,
                },
                &[post],
            );
            w.update_queries();
            let id = VEHICLE_PHYS_ID_BASE + 1;
            w.add_vehicle(id, VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled, mass: 900.,
                half_extents: [52., 96., 28.], com_offset: [0., 0., -8.],
                wheels: buggy_wheels(), tuning: VehicleTuning::default(),
                position: [0., 0., 60.], rotation: [0., 0., 0., 1.],
            }).unwrap();
            if through {
                assert!(w.set_vehicle_pass_through(id, [77]));
            }
            for _ in 0..90 { w.step(); }
            w.set_vehicle_controls(id, VehicleControls { throttle: 1., ..Default::default() });
            for _ in 0..240 { w.step(); }
            let y = w.vehicle_state(id).unwrap().pos[1];
            assert_eq!(y > 800.0, through, "through {through}: the car is at y={y}");
        }
    }

    #[test]
    fn tracked_contacts_pivot_on_the_spot() {
        let mut world = flat_ground_world();
        let id = VEHICLE_PHYS_ID_BASE + 1;
        let mut contacts = buggy_wheels();
        for w in &mut contacts {
            w.steerable = false;
            w.driven = true;
            w.max_steer_rad = 0.;
            w.mount[1] = w.mount[1].signum() * 70.;
        }
        world.add_vehicle(id, VehicleSpawnSpec {
            drive_kind: DriveKind::Tracked, mass: 900.,
            half_extents: [52., 96., 28.], com_offset: [0., 0., -8.],
            wheels: contacts, tuning: VehicleTuning::default(),
            position: [0., 0., 60.], rotation: [0., 0., 0., 1.],
        }).unwrap();
        for _ in 0..90 { world.step(); }
        world.set_vehicle_controls(id, VehicleControls { steer: 1., ..Default::default() });
        for _ in 0..60 { world.step(); }
        let state = world.vehicle_state(id).unwrap();
        assert!(state.wheels.iter().all(|w| w.grounded));
        assert!(state.angular_vel[2] < -0.1);
        assert!(state.pos[0].hypot(state.pos[1]) < 20.);
    }

    fn local_wall(y: f32) -> crate::rig_collision::Primitive {
        crate::rig_collision::Primitive {
            rig: 3,
            geometry: crate::rig_collision::Geometry::Box([200., 10., 100.]),
            pos: [0., y, 50.],
            rot: [0., 0., 0., 1.],
            actors: true,
            world: false,
            ignore: std::sync::Arc::from([7]),
        }
    }

    #[test]
    fn a_local_rig_stops_a_vehicle_and_lets_it_leave() {
        let wall = local_wall(300.);
        for rig in [false, true] {
            let mut w = flat_ground_world();
            let vid = VEHICLE_PHYS_ID_BASE + 1;
            w.add_vehicle(
                vid,
                VehicleSpawnSpec {
                    drive_kind: DriveKind::Wheeled,
                    mass: 900.0,
                    half_extents: [52.0, 96.0, 28.0],
                    com_offset: [0.0, 0.0, -8.0],
                    wheels: buggy_wheels(),
                    // Even the drive against the wall can exceed this every step.
                    tuning: VehicleTuning { impact_threshold: 50., ..Default::default() },
                    position: [0.0, 0.0, 60.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                },
            )
            .expect("spawn buggy");
            for _ in 0..90 {
                w.step();
            }
            assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
            let mut hits = 0;
            for _ in 0..240 {
                if rig {
                    w.sync_local_rig_colliders([(1, std::slice::from_ref(&wall))]);
                }
                w.step();
                hits += w.drain_vehicle_impacts().iter().filter(|hit| hit.hit_ref.is_none()).count();
            }
            assert_eq!(hits, usize::from(rig));
            let y = w.vehicle_state(vid).expect("state").pos[1];
            if !rig {
                assert!(y > 500., "{y}");
                continue;
            }
            // Its front, 96 ahead of the middle, stays at the wall's face at 290.
            assert!((150.0..215.0).contains(&y), "{y}");
            assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: -1.0, ..Default::default() }));
            for _ in 0..180 {
                w.step();
            }
            let back = w.vehicle_state(vid).expect("state").pos[1];
            assert!(back < y - 50., "{back} {y}");
            // Standing, it is not shoved by one that comes up to it.
            assert!(w.set_vehicle_controls(vid, VehicleControls { brake: 1.0, ..Default::default() }));
            for _ in 0..240 {
                w.step();
            }
            let stood = w.vehicle_state(vid).expect("state").pos[1];
            let near = crate::rig_collision::Primitive { pos: [0., stood + 101., 50.], ..wall.clone() };
            w.sync_local_rig_colliders([(1, [near].as_slice())]);
            for _ in 0..60 {
                w.step();
            }
            let y = w.vehicle_state(vid).expect("state").pos[1];
            assert!((y - stood).abs() < 3., "{stood} {y}");
        }
    }

    #[test]
    fn a_local_rig_reports_the_trucks_full_approach_on_the_first_of_two_steps() {
        // No road or gravity, so the only loss apart from drag is the hold.
        let mut w = PhysWorld::new(PhysParams { gravity: 0., ..Default::default() });
        let id = VEHICLE_PHYS_ID_BASE + 1;
        let truck = pickup_spec([0.; 3], [0., 0., 0., 1.]);
        let mass = truck.mass;
        let face = truck.half_extents[1] + 6.5;
        w.add_vehicle(id, truck).unwrap();
        w.sync_local_rig_colliders([(1, [local_wall(face + 10.)].as_slice())]);
        assert!(w.apply_vehicle_hit_response(id, [3., 10., 0.], [0.; 3]));
        w.step();
        // The first step covers six units at about 5 m/s, with the sideways speed intact.
        let vel = w.vehicle_state(id).unwrap().linear_vel;
        assert!((4.0..6.0).contains(&(vel[1] * w.k)) && vel[0] * w.k > 2.9, "{vel:?}");
        let hits = w.drain_vehicle_impacts();
        assert_eq!(hits.len(), 1, "{hits:?}");
        let hit = hits[0];
        assert_eq!(hit.vehicle_id, id);
        assert_eq!(hit.hit_ref, None);
        assert_eq!(hit.chassis_contact, None);
        assert_eq!(hit.solver_velocities, None);
        assert!(hit.normal[1] > 0.99 && (hit.point[1] - face).abs() < 0.1, "{hit:?}");
        assert!((hit.impulse / mass - 10.).abs() < 0.05, "{hit:?}");
        assert_eq!(hit.total_impulse, hit.impulse);
        w.step();
        assert!(w.vehicle_state(id).unwrap().linear_vel[1].abs() * w.k < 0.1);
        assert!(w.drain_vehicle_impacts().is_empty());

        // Back clear and strike the same rig again.
        assert!(w.apply_vehicle_hit_response(id, [0., -5., 0.], [0.; 3]));
        for _ in 0..4 { w.step(); }
        assert!(w.drain_vehicle_impacts().is_empty());
        assert!(w.apply_vehicle_hit_response(id, [0., 10., 0.], [0.; 3]));
        for _ in 0..6 { w.step(); }
        assert_eq!(w.drain_vehicle_impacts().len(), 1);
    }

    #[test]
    fn a_local_rig_makes_no_impact_on_a_creeping_or_standing_truck() {
        for speed in [0.1, 0.] {
            let mut w = PhysWorld::new(PhysParams { gravity: 0., ..Default::default() });
            let id = VEHICLE_PHYS_ID_BASE + 1;
            let truck = pickup_spec([0.; 3], [0., 0., 0., 1.]);
            let front = truck.half_extents[1];
            w.add_vehicle(id, truck).unwrap();
            assert!(w.apply_vehicle_hit_response(id, [0., speed, 0.], [0.; 3]));
            // The truck creeps to the skin, or the wall walks right up to it.
            for i in 0..30 {
                let gap = if speed == 0. { 20. - i as f32 } else { 1.5 };
                w.sync_local_rig_colliders([(1, [local_wall(front + gap + 10.)].as_slice())]);
                w.step();
            }
            assert!(w.vehicle_state(id).unwrap().linear_vel[1].abs() * w.k < 0.05);
            assert!(w.drain_vehicle_impacts().is_empty(), "speed {speed}");
        }
    }

    #[test]
    fn wheeled_buggy_suspension_accelerates_steers_and_brakes_without_nan() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 1;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 60.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");

        // Settle onto suspension.
        for _ in 0..90 {
            w.step();
        }
        let settled = w.vehicle_state(vid).expect("state");
        assert!(settled.wheels.iter().all(|wh| wh.grounded), "all 4 wheels should be grounded: {:?}", settled.wheels);
        // A shot at its side strikes the material it was given, none before.
        for code in [None, Some(5), None] {
            assert!(w.set_body_material(vid, code));
            let h = w.queries().ray([500.0, settled.pos[1], settled.pos[2]], [-1.0, 0.0, 0.0], 1000.0, &Default::default()).expect("the body");
            assert_eq!((h.owner.key(), h.material), (crate::world::Key::Ref(vid), code));
        }
        assert!(settled.pos[2] > 20.0 && settled.pos[2] < 80.0, "resting height z={}", settled.pos[2]);

        w.set_vehicle_power_limit(vid, 0.0);
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        for _ in 0..90 { w.step(); }
        assert!(w.vehicle_state(vid).unwrap().speed_kmh.abs() < 1.0);
        w.set_vehicle_power_limit(vid, 1.0);

        // Accelerate forward (+Y).
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        for _ in 0..120 {
            w.step();
        }
        let driving = w.vehicle_state(vid).expect("driving state");
        assert!(driving.pos[1] > 120.0, "buggy should accelerate along +Y, got y={}", driving.pos[1]);
        assert!(driving.speed_kmh > 10.0, "speed_kmh should exceed 10, got {}", driving.speed_kmh);
        assert!(driving.rpm > 1200.0);

        // Brake to a stop.
        w.set_vehicle_controls(vid, VehicleControls { brake: 1.0, ..Default::default() });
        for _ in 0..180 {
            w.step();
        }
        let braked = w.vehicle_state(vid).expect("braked state");
        assert!(braked.speed_kmh < driving.speed_kmh * 0.4, "braking should slow buggy: {} vs {}", braked.speed_kmh, driving.speed_kmh);
        assert!(braked.pos.iter().all(|v| v.is_finite()));
        assert!(braked.rot.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn bike_stays_upright_with_lean_gyro() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 2;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Bike,
                mass: 240.0,
                half_extents: [18.0, 65.0, 24.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: vec![
                    WheelSpec {
                        mount: [0.0, 52.0, -14.0],
                        radius: 20.0,
                        travel: 18.0,
                        stiffness: 12_000.0,
                        damping: 1_800.0,
                        steerable: true,
                        driven: false,
                        max_steer_rad: 0.5,
                        grip: 1.8,
                    },
                    WheelSpec {
                        mount: [0.0, -52.0, -14.0],
                        radius: 20.0,
                        travel: 18.0,
                        stiffness: 12_000.0,
                        damping: 1_800.0,
                        steerable: false,
                        driven: true,
                        max_steer_rad: 0.0,
                        grip: 1.8,
                    },
                ],
                tuning: VehicleTuning {
                    engine_force: 5_500.0,
                    brake_force: 8_000.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn bike");

        w.set_vehicle_controls(vid, VehicleControls { throttle: 0.7, steer: 0.3, ..Default::default() });
        for _ in 0..120 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("bike state");
        let q = Rotation::from_xyzw(st.rot[0], st.rot[1], st.rot[2], st.rot[3]);
        let up = q * Vector::new(0.0, 0.0, 1.0);
        assert!(up.z > 0.75, "bike should stay upright while banking, up.z={}", up.z);
        assert!(st.pos[1] > 40.0, "bike should advance forward, y={}", st.pos[1]);
    }

    #[test]
    fn hover_boat_floats_at_water_equilibrium_and_thrusts() {
        let mut w = PhysWorld::new(PhysParams::default());
        w.set_water(crate::water::WaterArea::Interior, Some(100.0));
        let vid = VEHICLE_PHYS_ID_BASE + 3;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::HoverBoat,
                mass: 650.0,
                half_extents: [60.0, 110.0, 24.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    engine_force: 8_000.0,
                    hover_height: 26.0,
                    buoyancy_strength: 1.8,
                    ..Default::default()
                },
                position: [0.0, 0.0, 130.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn boat");

        w.set_vehicle_controls(vid, VehicleControls { throttle: 0.8, ..Default::default() });
        for _ in 0..150 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("boat state");
        assert!(st.pos[2] > 95.0 && st.pos[2] < 185.0, "hover-boat should float near water z=100, got {}", st.pos[2]);
        assert!(st.pos[1] > 60.0, "hover-boat should thrust forward, y={}", st.pos[1]);
    }

    #[test]
    fn vtol_aircraft_climbs_and_hovers() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 4;
        let mass = 1200.0;
        let g_mps2 = w.params.gravity / w.params.units_per_metre;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::VtolAircraft,
                mass,
                half_extents: [80.0, 120.0, 40.0],
                com_offset: [0.0, 0.0, 0.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    vtol_lift_force: mass * g_mps2 * 2.0,
                    vtol_torque: mass * 4.0,
                    engine_force: 10_000.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 60.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn vtol");

        w.set_vehicle_controls(vid, VehicleControls { lift: 0.8, throttle: 0.4, ..Default::default() });
        for _ in 0..90 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("vtol state");
        assert!(st.pos[2] > 180.0, "vtol should climb with positive lift, z={}", st.pos[2]);
        assert!(st.altitude > 100.0, "vtol altitude should reflect climb, alt={}", st.altitude);
    }

    #[test]
    fn apply_force_torque_and_impact_collection_work() {
        let mut w = flat_ground_world();
        // Place a solid wall at y = 160.
        let wall = static_box([300.0, 20.0, 200.0], layers::STATIC);
        w.add_ref(
            &RefPose {
                form_id: 99,
                position: [0.0, 160.0, 100.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[wall],
        );
        w.update_queries();

        let vid = VEHICLE_PHYS_ID_BASE + 5;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 800.0,
                half_extents: [45.0, 60.0, 24.0],
                com_offset: [0.0, 0.0, 0.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    impact_threshold: 50.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 40.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn");

        // Push into the wall with apply_vehicle_force & apply_vehicle_torque.
        let mut saw_wall_hit = false;
        for _ in 0..90 {
            w.apply_vehicle_force(vid, [0.0, 40_000.0, 0.0], [0.0, 0.0, 0.0]).unwrap();
            w.apply_vehicle_torque(vid, [0.0, 0.0, 500.0]).unwrap();
            w.step();
            for imp in w.drain_vehicle_impacts() {
                if imp.vehicle_id == vid && imp.hit_ref == Some(99) && imp.impulse >= 50.0 {
                    saw_wall_hit = true;
                }
            }
        }
        assert!(saw_wall_hit, "vehicle colliding with wall ref 99 should emit VehicleImpact");
        assert!(w.remove_vehicle(vid));
        assert!(w.vehicle_state(vid).is_none());
    }

    #[test]
    fn wheeled_vehicle_accelerates_smoothly_with_character_in_seat() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 6;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");

        let mut ch = w.add_character(0x14, crate::CharacterParams::default(), [0.0, 0.0, 50.0]);
        w.set_vehicle_occupants(vid, [0x14]);
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        for _ in 0..120 {
            if let Some(st) = w.vehicle_state(vid) {
                // Place kinematic character capsule directly inside the chassis seat every substep.
                w.place_character(&mut ch, st.pos);
            }
            w.step();
        }
        let st = w.vehicle_state(vid).expect("driving state with occupant");
        assert!(st.pos[1] > 150.0, "occupant capsule must not impede forward drive, y={}", st.pos[1]);
        assert!(st.speed_kmh > 15.0, "speed_kmh should exceed 15 with occupant seated, got {}", st.speed_kmh);
        assert!(st.pos[2] > 15.0 && st.pos[2] < 80.0, "occupant capsule must not catapult vehicle, z={}", st.pos[2]);
    }

    #[test]
    fn huge_finite_quat_and_force_torque_rescale_without_overflow() {
        let q = sanitize_quat([1e20, 0.0, 0.0, 0.0]).expect("huge finite quat must normalize");
        let len = (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).sqrt();
        assert!((len - 1.0).abs() < 1e-5, "expected unit quat, got {q:?}");
        assert!((q.x - 1.0).abs() < 1e-5, "expected [1,0,0,0], got {q:?}");

        let f = clamp_vec3(Vector::new(1e20, 0.0, 0.0), MAX_VEHICLE_FORCE_N);
        assert!(f.is_finite());
        assert!((f.x - MAX_VEHICLE_FORCE_N).abs() < 1.0, "got {f:?}");

        let t = clamp_vec3(Vector::new(1e20, 0.0, 0.0), MAX_VEHICLE_TORQUE_NM);
        assert!(t.is_finite());
        assert!((t.x - MAX_VEHICLE_TORQUE_NM).abs() < 1.0, "got {t:?}");
    }

    fn trailer_wheels() -> Vec<WheelSpec> {
        let mk = |x: f32, y: f32| WheelSpec {
            mount: [x, y, -16.0],
            radius: 20.0,
            travel: 20.0,
            stiffness: 18_000.0,
            damping: 2_600.0,
            steerable: false,
            driven: false,
            max_steer_rad: 0.0,
            grip: 1.5,
        };
        vec![mk(-42.0, -18.0), mk(42.0, -18.0)]
    }

    #[test]
    fn ai_wheeled_vehicle_navigates_multi_waypoint_route_and_completes() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 10;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");

        for _ in 0..60 {
            w.step();
        }
        w.set_vehicle_ai_drive(
            vid,
            VehicleAiDrive {
                waypoints: vec![[0.0, 350.0, 40.0], [220.0, 650.0, 40.0]],
                max_speed_kmh: 35.0,
                loop_route: false,
                arrival_radius: 90.0,
                cruise_altitude: None,
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set ai drive");

        let mut arrivals = Vec::new();
        for _ in 0..720 {
            w.step();
            arrivals.extend(w.drain_vehicle_ai_arrivals());
            if arrivals.iter().any(|a| a.completed) {
                break;
            }
        }
        assert!(
            arrivals.iter().any(|a| a.vehicle_id == vid && a.waypoint_index == 0 && !a.completed),
            "expected waypoint 0 arrival, got {arrivals:?}"
        );
        assert!(
            arrivals.iter().any(|a| a.vehicle_id == vid && a.waypoint_index == 1 && a.completed),
            "expected final waypoint 1 completion, got {arrivals:?}"
        );
        // After completion, vehicle should brake to a near-stop.
        for _ in 0..120 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("state");
        assert!(st.speed_kmh < 5.0, "AI vehicle should brake on final arrival, speed={}", st.speed_kmh);
    }

    #[test]
    fn ai_wheeled_vehicle_looping_route_wraps_cleanly() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 11;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn buggy");
        for _ in 0..45 {
            w.step();
        }
        w.set_vehicle_ai_drive(
            vid,
            VehicleAiDrive {
                waypoints: vec![[0.0, 220.0, 40.0], [180.0, 320.0, 40.0]],
                max_speed_kmh: 40.0,
                loop_route: true,
                arrival_radius: 100.0,
                cruise_altitude: None,
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set looping ai drive");

        let mut arrivals = Vec::new();
        for _ in 0..900 {
            w.step();
            arrivals.extend(w.drain_vehicle_ai_arrivals());
            if arrivals.len() >= 3 {
                break;
            }
        }
        assert!(arrivals.len() >= 2, "expected multiple looping arrivals, got {arrivals:?}");
        assert!(
            arrivals.iter().all(|a| !a.completed),
            "looping route must never emit completed=true: {arrivals:?}"
        );
        assert_eq!(arrivals[0].waypoint_index, 0);
        assert_eq!(arrivals[1].waypoint_index, 1);
    }

    #[test]
    fn ai_vtol_aircraft_climbs_and_flies_to_aerial_waypoint() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 12;
        let mass = 600.0;
        let g_mps2 = w.params.gravity / w.params.units_per_metre;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::VtolAircraft,
                mass,
                half_extents: [60.0, 80.0, 30.0],
                com_offset: [0.0, 0.0, 0.0],
                wheels: vec![],
                tuning: VehicleTuning {
                    vtol_lift_force: mass * g_mps2 * 2.0,
                    vtol_torque: mass * 4.0,
                    engine_force: 9_000.0,
                    ..Default::default()
                },
                position: [0.0, 0.0, 60.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn vtol");

        w.set_vehicle_ai_drive(
            vid,
            VehicleAiDrive {
                waypoints: vec![[120.0, 360.0, 280.0]],
                max_speed_kmh: 45.0,
                loop_route: false,
                arrival_radius: 100.0,
                cruise_altitude: Some(280.0),
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set vtol ai drive");

        let mut completed = false;
        for _ in 0..720 {
            w.step();
            for ev in w.drain_vehicle_ai_arrivals() {
                if ev.vehicle_id == vid && ev.completed {
                    completed = true;
                }
            }
            if completed {
                break;
            }
        }
        let st = w.vehicle_state(vid).expect("vtol state");
        assert!(completed, "VTOL should arrive at aerial waypoint, final pos={:?}", st.pos);
        assert!(st.pos[2] > 200.0, "VTOL should climb to aerial waypoint z~280, got {}", st.pos[2]);
    }

    #[test]
    fn hitched_trailer_follows_ai_tractor_smoothly() {
        let mut w = flat_ground_world();
        let tractor = VEHICLE_PHYS_ID_BASE + 13;
        let trailer = VEHICLE_PHYS_ID_BASE + 14;
        w.add_vehicle(
            tractor,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 1100.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning {
                    engine_force: 18_000.0,
                    ..Default::default()
                },
                position: [0.0, 220.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn tractor");
        w.add_vehicle(
            trailer,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 420.0,
                half_extents: [46.0, 72.0, 22.0],
                com_offset: [0.0, -6.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 20.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn trailer");

        w.add_vehicle_joint(
            1,
            VehicleJointSpec {
                kind: VehicleJointKind::Hitch,
                vehicle_a: tractor,
                target: VehicleJointTarget::Vehicle(trailer),
                anchor_a: [0.0, -104.0, -4.0],
                anchor_b: [0.0, 96.0, -2.0],
                rest_length: 0.0,
                break_force: 0.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach hitch");

        w.set_vehicle_ai_drive(
            tractor,
            VehicleAiDrive {
                waypoints: vec![[0.0, 820.0, 40.0]],
                max_speed_kmh: 32.0,
                loop_route: false,
                arrival_radius: 90.0,
                cruise_altitude: None,
                current_waypoint: 0,
                completed: false,
            },
        )
        .expect("set tractor ai drive");

        for _ in 0..360 {
            w.step();
        }
        let st_t = w.vehicle_state(tractor).expect("tractor");
        let st_tr = w.vehicle_state(trailer).expect("trailer");
        assert!(st_t.pos[1] > 420.0, "tractor should drive forward, y={}", st_t.pos[1]);
        assert!(st_tr.pos[1] > 220.0, "hitched trailer should follow tractor, y={}", st_tr.pos[1]);
        let sep = (st_t.pos[1] - st_tr.pos[1]).abs();
        assert!(sep > 140.0 && sep < 260.0, "hitch separation should remain stable (~200u), got {sep}");
        assert!(w.drain_vehicle_joints_broken().is_empty());
    }

    #[test]
    fn winch_reels_towed_dynamic_body_toward_tractor() {
        let mut w = flat_ground_world();
        let tractor = VEHICLE_PHYS_ID_BASE + 15;
        let towed = VEHICLE_PHYS_ID_BASE + 16;
        w.add_vehicle(
            tractor,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 1500.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 400.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn tractor");
        w.add_vehicle(
            towed,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 350.0,
                half_extents: [42.0, 64.0, 22.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn towed");

        // Hold tractor with handbrake while reeling the towed body in from 400u -> 160u.
        w.set_vehicle_controls(tractor, VehicleControls { handbrake: true, brake: 1.0, ..Default::default() });
        w.add_vehicle_joint(
            2,
            VehicleJointSpec {
                kind: VehicleJointKind::Winch,
                vehicle_a: tractor,
                target: VehicleJointTarget::Vehicle(towed),
                anchor_a: [0.0, -96.0, 0.0],
                anchor_b: [0.0, 64.0, 0.0],
                rest_length: 250.0,
                break_force: 0.0,
                winch_speed: 120.0,
            },
        )
        .expect("attach winch");
        w.set_vehicle_winch_length(2, 60.0).expect("reel winch in");

        let start_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        for _ in 0..240 {
            w.step();
        }
        let end_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        assert!(
            end_dist < start_dist - 100.0,
            "winch should reel towed body closer: start={start_dist}, end={end_dist}"
        );
    }

    #[test]
    fn joint_snaps_when_break_force_exceeded_and_emits_event() {
        let mut w = flat_ground_world();
        let a = VEHICLE_PHYS_ID_BASE + 17;
        let b = VEHICLE_PHYS_ID_BASE + 18;
        w.add_vehicle(
            a,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 300.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn a");
        w.add_vehicle(
            b,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn b");

        // Attach taut tow-chain with low break_force so immediate stretch snaps it cleanly.
        w.add_vehicle_joint(
            99,
            VehicleJointSpec {
                kind: VehicleJointKind::TowChain,
                vehicle_a: a,
                target: VehicleJointTarget::Vehicle(b),
                anchor_a: [0.0, -96.0, 0.0],
                anchor_b: [0.0, 96.0, 0.0],
                rest_length: 20.0,
                break_force: 500.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach tow-chain");

        let mut broken = Vec::new();
        for _ in 0..10 {
            w.step();
            broken.extend(w.drain_vehicle_joints_broken());
        }
        assert!(
            broken.iter().any(|ev| ev.joint_id == 99
                && ev.vehicle_a == a
                && ev.reason == VehicleJointBreakReason::Overstressed),
            "expected Overstressed break event, got {broken:?}"
        );
        assert!(!w.remove_vehicle_joint(99), "snapped joint should already be removed");
    }

    #[test]
    fn despawning_coupled_vehicle_cleans_up_joint_without_dangling_handles() {
        let mut w = flat_ground_world();
        let a = VEHICLE_PHYS_ID_BASE + 19;
        let b = VEHICLE_PHYS_ID_BASE + 20;
        w.add_vehicle(
            a,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 900.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 200.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn a");
        w.add_vehicle(
            b,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 500.0,
                half_extents: [46.0, 72.0, 22.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn b");

        w.add_vehicle_joint(
            77,
            VehicleJointSpec {
                kind: VehicleJointKind::Hitch,
                vehicle_a: a,
                target: VehicleJointTarget::Vehicle(b),
                anchor_a: [0.0, -100.0, 0.0],
                anchor_b: [0.0, 100.0, 0.0],
                rest_length: 0.0,
                break_force: 0.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach hitch");
        assert_eq!(w.stats().joints, 1);

        assert!(w.remove_vehicle(b));
        assert_eq!(w.stats().joints, 0, "Rapier joint must be removed when coupled vehicle despawns");
        let broken = w.drain_vehicle_joints_broken();
        assert_eq!(broken.len(), 1);
        assert_eq!(broken[0].joint_id, 77);
        assert_eq!(broken[0].reason, VehicleJointBreakReason::EndpointRemoved);
        // Stepping after removal must stay clean with zero panics.
        for _ in 0..30 {
            w.step();
        }
        assert!(w.vehicle_state(a).is_some());
    }

    #[test]
    fn winch_with_zero_speed_snaps_rest_length_and_reels_immediately() {
        let mut w = flat_ground_world();
        let tractor = VEHICLE_PHYS_ID_BASE + 21;
        let towed = VEHICLE_PHYS_ID_BASE + 22;
        w.add_vehicle(
            tractor,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 1500.0,
                half_extents: [52.0, 96.0, 28.0],
                com_offset: [0.0, 0.0, -8.0],
                wheels: buggy_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 400.0, 50.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn tractor");
        w.add_vehicle(
            towed,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 350.0,
                half_extents: [42.0, 64.0, 22.0],
                com_offset: [0.0, 0.0, -6.0],
                wheels: trailer_wheels(),
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 48.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn towed");

        w.set_vehicle_controls(tractor, VehicleControls { handbrake: true, brake: 1.0, ..Default::default() });
        w.add_vehicle_joint(
            200,
            VehicleJointSpec {
                kind: VehicleJointKind::Winch,
                vehicle_a: tractor,
                target: VehicleJointTarget::Vehicle(towed),
                anchor_a: [0.0, -96.0, 0.0],
                anchor_b: [0.0, 64.0, 0.0],
                rest_length: 250.0,
                break_force: 0.0,
                winch_speed: 0.0,
            },
        )
        .expect("attach zero-speed winch");
        w.set_vehicle_winch_length(200, 60.0).expect("set target length");
        let start_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        for _ in 0..180 {
            w.step();
        }
        let end_dist = (w.vehicle_state(tractor).unwrap().pos[1] - w.vehicle_state(towed).unwrap().pos[1]).abs();
        assert!(
            end_dist < start_dist - 100.0,
            "winch with winch_speed==0 should snap rest length and reel body closer: start={start_dist}, end={end_dist}"
        );
    }

    #[test]
    fn live_upgrade_preserves_body_and_applies_absolute_mass_and_rates() {
        let mut world = flat_ground_world();
        let base = highwayman_spec([0.0; 3]);
        world.add_vehicle(7, base.clone()).unwrap();
        let handle = world.vehicles[&7].body;
        for factor in [1.3, 1.3, 1.0] {
            let mut spec = base.clone();
            spec.mass *= factor;
            for wheel in &mut spec.wheels {
                wheel.stiffness *= factor;
                wheel.damping *= factor;
            }
            assert!(world.apply_vehicle_upgrade(7, &spec));
            let live = &world.vehicles[&7];
            assert_eq!(live.body, handle);
            assert!((world.w.bodies[handle].mass() - spec.mass).abs() < 0.01);
            assert_eq!(live.spec.mass, spec.mass);
            for (actual, expected) in live.spec.wheels.iter().zip(&spec.wheels) {
                assert_eq!(actual.stiffness, expected.stiffness);
                assert_eq!(actual.damping, expected.damping);
            }
        }
    }

    fn highwayman_spec(position: [f32; 3]) -> VehicleSpawnSpec {
        // Highwayman: 1750 kg RWD, 70 game units per metre, ground-origin model coordinates.
        let mk_wheel = |x_m: f32, y_m: f32, steerable: bool, driven: bool, stiffness: f32, damping: f32, grip: f32| WheelSpec {
            mount: [x_m * 70.0, y_m * 70.0, (0.34293 + 0.28 - 0.130) * 70.0],
            radius: 0.34293 * 70.0,
            travel: 0.28 * 70.0,
            stiffness,
            damping,
            steerable,
            driven,
            max_steer_rad: 0.56,
            grip,
        };
        VehicleSpawnSpec {
            drive_kind: DriveKind::Wheeled,
            mass: 1750.0,
            half_extents: [1.05 * 70.0, 2.70 * 70.0, 0.42 * 70.0],
            com_offset: [0.0, 0.20 * 70.0, 0.50 * 70.0],
            wheels: vec![
                mk_wheel(-0.854, 1.924, true, false, 34_000.0, 4_200.0, 1.32),
                mk_wheel(0.853, 1.925, true, false, 34_000.0, 4_200.0, 1.32),
                mk_wheel(-0.854, -1.111, false, true, 32_000.0, 4_000.0, 1.24),
                mk_wheel(0.853, -1.111, false, true, 32_000.0, 4_000.0, 1.24),
            ],
            tuning: VehicleTuning {
                engine_force: 17_800.0,
                brake_force: 28_000.0,
                max_speed_units: 40.0 * 70.0,
                anti_roll: 11_000.0,
                linear_drag: 0.02,
                angular_drag: 0.90,
                ..VehicleTuning::default()
            },
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// Has a character make `how` at a parked Highwayman lying as `rotation` says, with the box the engine lays
    /// over a mod car for aiming (it stays level however the car lies); `wide` lays one a unit outside the chassis
    /// sides instead, a solid thing to touch right beside the car. Returns the farthest the car went, game units.
    fn car_moved_by_a_person(dt: f32, rotation: [f32; 4], wide: bool, how: &str) -> f32 {
        let mut w = test_track(5000.0, Some(0));
        w.params.dt = dt;
        w.w.integration_parameters.dt = dt;
        let vid = VEHICLE_PHYS_ID_BASE + 90;
        let mut spec = highwayman_spec([0.0, 0.0, if rotation[3] == 1.0 { 10.0 } else { 160.0 }]);
        spec.rotation = rotation;
        w.add_vehicle(vid, spec).unwrap();
        let steps = |secs: f32| (secs / dt).ceil() as usize;
        for _ in 0..steps(6.0) {
            w.step();
        }
        let at = w.vehicle_state(vid).unwrap().pos;
        let aabb = w.w.colliders[w.vehicles[&vid].collider].compute_aabb();
        let (near, far, top) = (aabb.mins.x / w.k, aabb.maxs.x / w.k, aabb.maxs.z / w.k);
        let (lo, hi) = if wide {
            ([near - 1.0, aabb.mins.y / w.k, 0.0], [far + 1.0, aabb.maxs.y / w.k, top + 20.0])
        } else {
            ([at[0] - 48.0, at[1] - 90.0, at[2] - 28.0], [at[0] + 48.0, at[1] + 90.0, at[2] + 28.0])
        };
        let verts: Vec<[f32; 3]> = (0..8)
            .map(|i| std::array::from_fn(|n| if i & (1 << n) == 0 { lo[n] } else { hi[n] }))
            .collect();
        let faces = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let tris: Vec<[u32; 3]> = faces.iter().flat_map(|f| [[f[0], f[1], f[2]], [f[0], f[2], f[3]]]).collect();
        assert!(w.add_query_trimesh(0xFF00_0090, &verts, &tris));
        assert!(w.set_vehicle_own_refs(vid, [0xFF00_0090]));
        w.update_queries();
        let start = if how == "landing on the edge" { [near, at[1], top + 100.0] } else { [near - 150.0, at[1], 1.0] };
        let mut c = w.add_character(0x14, Default::default(), start);
        let mut moved = 0.0f32;
        let mut reached = start[0];
        for step in 0..steps(5.0) {
            let t = step as f32 * dt;
            let (speed, jump) = match how {
                "walking" => (150.0, false),
                "sprinting" => (450.0, false),
                "jumping into it" => (450.0, true),
                "jumping while touching" => (150.0, t > 1.5),
                // Down onto the edge, then hopping there and on across it.
                _ => (60.0, t > 1.5),
            };
            let speed = if t < 3.5 { speed } else { 0.0 };
            w.move_character(&mut c, crate::CharacterInput { velocity: [speed, 0.0], jump: jump && t < 3.5, ..Default::default() });
            w.step();
            reached = reached.max(c.feet[0]);
            let now = w.vehicle_state(vid).unwrap().pos;
            moved = moved.max((now[0] - at[0]).hypot(now[1] - at[1]));
        }
        assert!(reached > near - 40.0, "{how}: the character never got to the car ({reached} of {near})");
        moved
    }

    #[test]
    fn a_person_cannot_push_a_parked_car() {
        let side = std::f32::consts::FRAC_1_SQRT_2;
        for dt in [0.007, 0.016, 0.033] {
            for (lying, rotation) in [("upright", [0.0, 0.0, 0.0, 1.0]), ("on its roof", [0.0, 1.0, 0.0, 0.0]), ("on its side", [0.0, side, 0.0, side])] {
                for wide in [false, true] {
                    for how in ["walking", "sprinting", "jumping into it", "jumping while touching", "landing on the edge"] {
                        let moved = car_moved_by_a_person(dt, rotation, wide, how);
                        assert!(moved < 3.0, "{how} at {dt} s, {lying}, wide box {wide}: the car moved {moved}");
                    }
                }
            }
        }
    }

    #[test]
    fn fusion_flea_launches_straight_on_flat_road_without_saturating_slip() {
        // Moto Fusion Flea, ground origin, 70 units/m. The narrow rear pair alone drives.
        let mut spec = highwayman_spec([0.0, 0.0, 10.0]);
        spec.mass = 360.0;
        spec.half_extents = [0.65 * 70.0, 1.19 * 70.0, 0.32 * 70.0];
        spec.com_offset = [0.0, -0.06 * 70.0, 0.35 * 70.0];
        for wheel in &mut spec.wheels {
            let (track_half, y, stiffness, damping) = if wheel.steerable {
                (0.56431, 0.64878, 8800.0, 940.0)
            } else {
                (0.26810, -0.92613, 7200.0, 800.0)
            };
            wheel.radius = 0.19906 * 70.0;
            wheel.travel = 0.21 * 70.0;
            wheel.mount = [
                wheel.mount[0].signum() * track_half * 70.0,
                y * 70.0,
                wheel.radius + wheel.travel - 0.11 * 70.0,
            ];
            wheel.stiffness = stiffness;
            wheel.damping = damping;
        }
        spec.tuning.engine_force = 2150.0;
        spec.tuning.brake_force = 5700.0;
        spec.tuning.max_speed_units = 22.0 * 70.0;
        spec.tuning.anti_roll = 2250.0;

        let mut w = test_track(5000.0, Some(0));
        let vid = VEHICLE_PHYS_ID_BASE + 78;
        w.add_vehicle(vid, spec).unwrap();
        assert!(w.set_vehicle_occupants(vid, [0x14]));
        for _ in 0..120 {
            w.step();
        }
        assert!(speed_mps(&w.vehicle_state(vid).unwrap()) < 0.1);
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
        for tick in 1..=36 {
            w.step();
            let state = w.vehicle_state(vid).unwrap();
            assert_eq!(state.wheels.len(), 4);
            for (i, wheel) in state.wheels.iter().enumerate() {
                assert!(wheel.grounded && wheel.surface == WheelSurface::Road);
                let limit = if i < 2 { 0.1 } else { 0.5 };
                assert!((0.0..limit).contains(&wheel.slip), "tick {tick}, wheel {i}: {wheel:?}");
            }
        }
        // Require actual forward progress even if the reported slip stays low.
        assert!(w.vehicle_state(vid).unwrap().linear_vel[1] / 70.0 > 2.0);
    }

    #[test]
    fn npc_obstacle_uses_the_live_offset_chassis_without_a_render_proxy() {
        let mut w = flat_ground_world();
        let mut spec = highwayman_spec([0.0; 3]);
        let s = std::f32::consts::FRAC_1_SQRT_2;
        spec.rotation = [0.0, 0.0, s, s];
        w.add_vehicle(17, spec).unwrap();
        let o = w.npc_obstacles().next().unwrap();
        assert!(o.center[2] > o.half[2]);
        assert!(o.blocks([150.0, -200.0, 0.0], [150.0, 200.0, 0.0], 22.0, 129.0));
        assert!(!o.blocks([-200.0, 150.0, 0.0], [200.0, 150.0, 0.0], 22.0, 129.0));
        assert!(w.remove_vehicle(17));
        assert_eq!(w.npc_obstacles().count(), 0);
    }

    fn quat_yaw(q: [f32; 4]) -> f32 {
        let siny_cosp = 2.0 * (q[3] * q[2] + q[0] * q[1]);
        let cosy_cosp = 1.0 - 2.0 * (q[1] * q[1] + q[2] * q[2]);
        siny_cosp.atan2(cosy_cosp)
    }

    /// A ramp rising `deg` degrees toward +Y, its top face starting at ground level at `y0`.
    fn add_ramp(w: &mut PhysWorld, form_id: u32, y0: f32, deg: f32) {
        let (sn, cs) = deg.to_radians().sin_cos();
        let (hy, hz) = (600.0, 20.0);
        let ramp = static_box([400.0, hy, hz], layers::GROUND);
        w.add_ref(
            &RefPose {
                form_id,
                position: [0.0, y0 + hy * cs + hz * sn, hy * sn - hz * cs],
                rotation: [1.0, 0.0, 0.0, 0.0, cs, -sn, 0.0, sn, cs],
                scale: 1.0,
            },
            &[ramp],
        );
        w.update_queries();
    }

    /// Cruises the Highwayman into a 14 degree slope with no throttle; returns the speed
    /// (km/h) going in, the lowest speed while climbing, and the highest z reached.
    fn coast_into_slope() -> (f32, f32, f32) {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 61;
        w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
        for _ in 0..90 {
            w.step();
        }
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        for _ in 0..150 {
            w.step();
        }
        let start = w.vehicle_state(vid).expect("cruise");
        add_ramp(&mut w, 900, start.pos[1] + 600.0, 14.0);
        w.set_vehicle_controls(vid, VehicleControls::default());
        let (mut entry, mut low, mut top) = (0.0_f32, f32::MAX, f32::MIN);
        for i in 0..120 {
            w.step();
            let st = w.vehicle_state(vid).expect("climb");
            if i == 0 {
                entry = st.speed_kmh;
            }
            if st.pos[1] > start.pos[1] + 600.0 {
                low = low.min(st.speed_kmh);
            }
            top = top.max(st.pos[2]);
        }
        (entry, low, top)
    }

    /// Drives the Highwayman off a plateau down a `deg` degree ramp onto flat ground, then
    /// coasts; returns the fastest horizontal speed (km/h) on the way down and the lowest in the
    /// second after reaching the bottom, where the nose meets the flat.
    fn drive_down_into_flat(deg: f32) -> (f32, f32) {
        let mut w = flat_ground_world();
        let y0 = 0.0;
        let len = 1200.0;
        let (sn, cs) = deg.to_radians().sin_cos();
        let (top_y, top_z) = (y0 + len * cs, len * sn);
        add_ramp(&mut w, 901, y0, deg);
        let plateau = static_box([400.0, 1500.0, top_z * 0.5], layers::GROUND);
        w.add_ref(
            &RefPose {
                form_id: 902,
                position: [0.0, top_y + 1500.0, top_z * 0.5],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[plateau],
        );
        w.update_queries();
        let vid = VEHICLE_PHYS_ID_BASE + 62;
        let mut spec = highwayman_spec([0.0, top_y + 2600.0, top_z + 8.0]);
        spec.rotation = [0.0, 0.0, 1.0, 0.0]; // facing -Y, toward the ramp
        w.add_vehicle(vid, spec).expect("spawn highwayman");
        for _ in 0..90 {
            w.step();
        }
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        let (mut at_top, mut low, mut bottom_steps, mut peak) = (None, f32::MAX, 0, 0.0_f32);
        for _ in 0..600 {
            w.step();
            let st = w.vehicle_state(vid).expect("drive");
            if at_top.is_none() && st.pos[1] < top_y {
                at_top = Some(st.speed_kmh);
                w.set_vehicle_controls(vid, VehicleControls::default());
            }
            // Horizontal speed: the vertical part of the run down has to go when the car
            // levels out, in any car; what the flat must not take is the forward speed.
            let flat_kmh = st.linear_vel[0].hypot(st.linear_vel[1]) / 70.0 * 3.6;
            if at_top.is_some() && st.pos[1] >= y0 + 150.0 {
                peak = peak.max(flat_kmh);
            }
            if st.pos[1] < y0 + 150.0 {
                low = low.min(flat_kmh);
                bottom_steps += 1;
                if bottom_steps >= 60 {
                    break;
                }
            }
        }
        at_top.expect("reached the ramp");
        (peak, low)
    }

    #[test]
    fn car_running_down_a_slope_onto_flat_keeps_its_momentum() {
        for deg in [10.0, 18.0] {
            let (top, low) = drive_down_into_flat(deg);
            eprintln!("down {deg} deg: peak {top:.1} km/h, lowest after the bottom {low:.1} km/h");
            assert!(low < f32::MAX, "never reached the bottom ({deg} deg)");
            // The second after the bottom includes ordinary coasting (engine braking, rolling,
            // drag: about 7% on the gentle slope); meeting the flat may add a little, never a stop.
            assert!(low > top * 0.8, "the flat stopped the car ({deg} deg): {top:.1} -> {low:.1} km/h");
        }
    }

    #[test]
    fn car_nose_meeting_a_slope_climbs_instead_of_stopping_dead() {
        let (entry, low, top) = coast_into_slope();
        eprintln!("slope: entry {entry:.1} km/h, lowest on slope {low:.1} km/h, top z {top:.1}");
        assert!(top > 60.0, "the car must climb the ramp (top z {top:.1})");
        // Coasting up 14 degrees costs speed to gravity and drag over the 2 s, never a stop.
        assert!(low > entry * 0.45, "slope stopped the car: {entry:.1} -> {low:.1} km/h");
    }

    #[test]
    fn wheeled_braking_transfers_weight_to_front_axle() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 51;
        w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
        for _ in 0..90 {
            w.step();
        }
        // Accelerate to cruising speed.
        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
        for _ in 0..180 {
            w.step();
        }
        let cruise = w.vehicle_state(vid).expect("cruise");
        assert!(cruise.speed_kmh > 50.0, "expected >50 km/h cruise, got {}", cruise.speed_kmh);

        // Apply hard braking and sample mid-dive load distribution.
        w.set_vehicle_controls(vid, VehicleControls { brake: 1.0, ..Default::default() });
        for _ in 0..18 {
            w.step();
        }
        let braking = w.vehicle_state(vid).expect("braking");
        let front_load = braking.wheels[0].normal_load + braking.wheels[1].normal_load;
        let rear_load = braking.wheels[2].normal_load + braking.wheels[3].normal_load;
        assert!(
            front_load > rear_load * 1.15,
            "braking must transfer weight onto front axle: front={front_load:.1} N, rear={rear_load:.1} N"
        );
    }

    #[test]
    fn wheeled_handbrake_turn_yaws_more_than_normal_turn() {
        let run_turn = |handbrake: bool| -> f32 {
            let mut w = flat_ground_world();
            let vid = VEHICLE_PHYS_ID_BASE + 52;
            w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
            for _ in 0..90 {
                w.step();
            }
            w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
            for _ in 0..180 {
                w.step();
            }
            let before = w.vehicle_state(vid).expect("before turn");
            let yaw0 = quat_yaw(before.rot);
            w.set_vehicle_controls(
                vid,
                VehicleControls {
                    throttle: if handbrake { 0.0 } else { 0.25 },
                    steer: 0.85,
                    brake: 0.0,
                    handbrake,
                    ..Default::default()
                },
            );
            for _ in 0..55 {
                w.step();
            }
            let after = w.vehicle_state(vid).expect("after turn");
            let mut dyaw = quat_yaw(after.rot) - yaw0;
            while dyaw > std::f32::consts::PI {
                dyaw -= std::f32::consts::TAU;
            }
            while dyaw < -std::f32::consts::PI {
                dyaw += std::f32::consts::TAU;
            }
            dyaw.abs()
        };

        let normal_yaw = run_turn(false);
        let handbrake_yaw = run_turn(true);
        assert!(
            handbrake_yaw > normal_yaw * 1.15,
            "handbrake turn must yaw more than normal turn at the same speed: handbrake={handbrake_yaw:.3} rad, normal={normal_yaw:.3} rad"
        );
    }

    #[test]
    fn wheeled_momentum_no_instant_stop_or_turn_at_30_mps() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 53;
        w.add_vehicle(vid, highwayman_spec([0.0, -3500.0, 8.0])).expect("spawn highwayman");
        for _ in 0..60 {
            w.step();
        }
        // Set vehicle body to 30 m/s along +Y directly before testing braking/turning momentum.
        if let Some(vb) = w.vehicles.get(&vid).map(|v| v.body) {
            if let Some(body) = w.w.bodies.get_mut(vb) {
                body.set_linvel(Vector::new(0.0, 30.0, 0.0), true);
            }
        }
        let start = w.vehicle_state(vid).expect("start");
        let yaw0 = quat_yaw(start.rot);

        // Slam full brake + full steer + handbrake.
        w.set_vehicle_controls(
            vid,
            VehicleControls {
                throttle: 0.0,
                steer: 1.0,
                brake: 1.0,
                handbrake: true,
                ..Default::default()
            },
        );
        w.step();
        let after_1 = w.vehicle_state(vid).expect("after 1 tick");
        let speed_1_mps = after_1.speed_kmh / 3.6;
        let dyaw_1 = (quat_yaw(after_1.rot) - yaw0).abs();
        assert!(
            speed_1_mps > 28.0,
            "car at 30 m/s must not stop instantly in 1 tick: speed={speed_1_mps:.2} m/s"
        );
        assert!(
            dyaw_1 < 0.08,
            "car at 30 m/s must not snap yaw instantly in 1 tick: dyaw={dyaw_1:.4} rad"
        );

        for _ in 0..5 {
            w.step();
        }
        let after_6 = w.vehicle_state(vid).expect("after 6 ticks");
        let speed_6_mps = after_6.speed_kmh / 3.6;
        assert!(
            speed_6_mps > 24.0 && speed_6_mps < 29.8,
            "car at 30 m/s should decelerate smoothly with momentum: speed={speed_6_mps:.2} m/s"
        );
    }

    #[test]
    fn wheeled_pacejka_slip_angle_past_peak_lowers_grip() {
        let g_small = pacejka_lateral(0.05).abs();
        let g_peak = pacejka_lateral(0.19).abs();
        let g_slide = pacejka_lateral(0.50).abs();
        let g_deep = pacejka_lateral(0.95).abs();
        assert!(
            g_peak > g_small && g_peak > 0.98,
            "Pacejka curve should rise to peak near 0.19 rad: small={g_small:.3}, peak={g_peak:.3}"
        );
        assert!(
            g_slide < g_peak * 0.90 && g_deep < g_slide,
            "slip angle past peak must lower grip progressively: peak={g_peak:.3}, slide={g_slide:.3}, deep={g_deep:.3}"
        );
        // Load sensitivity: heavier normal load lowers marginal friction coefficient.
        let mu_light = load_sensitive_mu(1.2, 2000.0, 4000.0);
        let mu_heavy = load_sensitive_mu(1.2, 7000.0, 4000.0);
        assert!(
            mu_heavy < mu_light,
            "load-sensitive mu should decrease at higher vertical load: light={mu_light:.3}, heavy={mu_heavy:.3}"
        );
    }

    #[test]
    fn vehicle_actor_hit_detected_and_momentum_response_slows_vehicle() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 90;
        let actor_id = 0x0001_0007;
        w.add_vehicle(
            vid,
            VehicleSpawnSpec {
                drive_kind: DriveKind::Wheeled,
                mass: 1900.0,
                half_extents: [60.0, 140.0, 35.0],
                com_offset: [0.0, 0.0, 20.0],
                wheels: vec![
                    WheelSpec { mount: [-50.0, 90.0, 20.0], radius: 22.0, travel: 20.0, stiffness: 35000.0, damping: 4500.0, steerable: true, driven: false, max_steer_rad: 0.5, grip: 1.2 },
                    WheelSpec { mount: [50.0, 90.0, 20.0], radius: 22.0, travel: 20.0, stiffness: 35000.0, damping: 4500.0, steerable: true, driven: false, max_steer_rad: 0.5, grip: 1.2 },
                    WheelSpec { mount: [-50.0, -90.0, 20.0], radius: 22.0, travel: 20.0, stiffness: 35000.0, damping: 4500.0, steerable: false, driven: true, max_steer_rad: 0.0, grip: 1.2 },
                    WheelSpec { mount: [50.0, -90.0, 20.0], radius: 22.0, travel: 20.0, stiffness: 35000.0, damping: 4500.0, steerable: false, driven: true, max_steer_rad: 0.0, grip: 1.2 },
                ],
                tuning: VehicleTuning::default(),
                position: [0.0, 0.0, 35.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        )
        .expect("spawn truck");

        // Place an actor directly ahead of the truck's front bumper.
        w.set_actor_volume(
            actor_id,
            crate::actors::HitVolume {
                feet: [0.0, 165.0, 0.0],
                radius: 22.0,
                height: 120.0,
                dead: false,
            },
        );

        // Give the truck 20 m/s forward velocity (+Y).
        assert!(w.apply_vehicle_hit_response(vid, [0.0, 20.0, 0.0], [0.0; 3]));

        let mut found_actor_hit = None;
        let mut found_impact = false;
        for _ in 0..8 {
            w.step();
            for h in w.drain_vehicle_actor_hits() {
                if h.actor_id == actor_id {
                    found_actor_hit = Some(h);
                }
            }
            for imp in w.drain_vehicle_impacts() {
                if imp.hit_ref == Some(actor_id) {
                    found_impact = true;
                }
            }
            if found_actor_hit.is_some() {
                break;
            }
        }
        let hit = found_actor_hit.expect("moving truck must detect actor hit");
        assert!(found_impact, "actor hit should also emit VehicleImpact");
        assert!(hit.vehicle_vel_mps[1] > 15.0);
        assert_eq!(hit.vehicle_mass_kg, 1900.0);
        assert!(hit.normal[1] < -0.5, "normal points back to the truck");

        let before = w.vehicle_state(vid).expect("before response").speed_kmh / 3.6;
        let slowed_v = [hit.vehicle_vel_mps[0], hit.vehicle_vel_mps[1] * 0.94, hit.vehicle_vel_mps[2]];
        assert!(w.apply_vehicle_hit_response(vid, slowed_v, [0.05, 0.0, 0.0]));
        let after = w.vehicle_state(vid).expect("after response").speed_kmh / 3.6;
        assert!(after < before, "momentum exchange must slow the vehicle: {before:.2} -> {after:.2}");
        assert!(after > 14.0, "momentum exchange must not instant-stop the vehicle: {after:.2}");
    }

    #[test]
    fn sweep_actors_box_finds_actor_in_motorcycle_path_and_skips_rider() {
        let mut w = flat_ground_world();
        let rider = 0x14;
        let npc = 0x0010_0001;
        w.set_actor_volume(
            rider,
            crate::actors::HitVolume { feet: [0.0, 0.0, 0.0], radius: 20.0, height: 120.0, dead: false },
        );
        w.set_actor_volume(
            npc,
            crate::actors::HitVolume { feet: [120.0, 0.0, 0.0], radius: 22.0, height: 120.0, dead: false },
        );
        let hits = w.sweep_actors_box(
            [0.0, 0.0, 30.0],
            [160.0, 0.0, 30.0],
            [1.0, 0.0],
            [45.0, 18.0, 35.0],
            Some(rider),
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].actor_id, npc);
        assert_eq!(hits[0].normal, [-1.0, 0.0, 0.0]);
        assert!(hits[0].t > 0.0 && hits[0].t < 1.0);
    }

    /// Speed (m/s) from telemetry's game units a second.
    fn speed_mps(st: &VehicleTelemetry) -> f32 {
        let [x, y, z] = st.linear_vel;
        (x * x + y * y + z * z).sqrt() / 70.0
    }

    #[test]
    fn empty_car_over_a_ledge_drops_to_the_floor_and_comes_to_rest() {
        // A 200-unit (2.9 m) shelf ending at y = -60; the car's rear wheels stand on it and
        // its centre of mass hangs past the edge.
        let mut w = flat_ground_world();
        let shelf = static_box([400.0, 400.0, 100.0], layers::STATIC);
        w.add_ref(
            &RefPose {
                form_id: 904,
                position: [0.0, -460.0, 100.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[shelf],
        );
        w.update_queries();
        let vid = VEHICLE_PHYS_ID_BASE + 63;
        let start_z = 208.0;
        w.add_vehicle(vid, highwayman_spec([0.0, 0.0, start_z])).expect("spawn highwayman");
        let mut top = f32::MIN;
        let mut last = Vec::new();
        for i in 0..900 {
            w.step();
            let st = w.vehicle_state(vid).expect("car");
            top = top.max(st.pos[2]);
            if i >= 840 {
                last.push((st.pos, speed_mps(&st)));
            }
        }
        let end = w.vehicle_state(vid).expect("car");
        eprintln!("ledge: top z {top:.1}, end {:?}, speed {:.3} m/s", end.pos, speed_mps(&end));
        assert!(top <= start_z + 10.0, "the car must never rise off the shelf (top z {top:.1})");
        assert!(end.pos[2] < 100.0, "the car must fall to the floor: z {:.1}", end.pos[2]);
        assert!(end.pos[1] > -60.0, "the car must fall off the edge side, not climb the shelf");
        // At rest over the last second: no creep, no hovering.
        let (first, _) = last[0];
        for (pos, v) in &last {
            assert!(*v < 0.2, "the car must come to rest on the floor: {v:.3} m/s");
            let d = [pos[0] - first[0], pos[1] - first[1], pos[2] - first[2]];
            let drift = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            assert!(drift < 6.0, "the resting car must not creep: {drift:.1} units");
        }
    }

    #[test]
    fn empty_car_parked_on_a_hill_holds_on_its_parking_brake() {
        let mut w = flat_ground_world();
        let deg: f32 = 12.0;
        add_ramp(&mut w, 905, -600.0, deg);
        let vid = VEHICLE_PHYS_ID_BASE + 64;
        let ground_z = 600.0 * deg.to_radians().tan();
        let mut spec = highwayman_spec([0.0, 0.0, ground_z + 10.0]);
        let half = (deg * 0.5).to_radians();
        spec.rotation = [half.sin(), 0.0, 0.0, half.cos()]; // nose up the slope
        w.add_vehicle(vid, spec).expect("spawn highwayman");
        for _ in 0..90 {
            w.step();
        }
        let settled = w.vehicle_state(vid).expect("car");
        for _ in 0..300 {
            w.step();
        }
        let end = w.vehicle_state(vid).expect("car");
        let rolled = end.pos[1] - settled.pos[1];
        eprintln!("hill: rolled {rolled:.1} units, end speed {:.3} m/s", speed_mps(&end));
        assert!(rolled.abs() < 15.0, "an empty car must hold on a {deg} deg hill: rolled {rolled:.1}");
        assert!(speed_mps(&end) < 0.2, "the parked car must be at rest");
    }

    #[test]
    fn opposing_chassis_report_the_same_contact_on_both_bodies() {
        let mut w = flat_ground_world();
        let a = VEHICLE_PHYS_ID_BASE + 66;
        let b = a + 1;
        w.add_vehicle(a, highwayman_spec([0.0, -300.0, 8.0])).unwrap();
        let mut other = highwayman_spec([0.0, 300.0, 8.0]);
        other.rotation = [0.0, 0.0, 1.0, 0.0];
        w.add_vehicle(b, other).unwrap();
        for _ in 0..90 { w.step(); }
        let _ = w.drain_vehicle_impacts();
        assert!(w.apply_vehicle_hit_response(a, [0.0, 12.0, 0.0], [0.0; 3]));
        assert!(w.apply_vehicle_hit_response(b, [0.0, -12.0, 0.0], [0.0; 3]));
        for _ in 0..90 {
            w.step();
            let hits = w.drain_vehicle_impacts();
            let hit = |id| hits.iter().find(|h| h.vehicle_id == id && h.chassis_contact.is_some());
            if let Some(left) = hit(a) {
                let right = hit(b).expect("opposing contact");
                let (peer, speed, dv) = left.chassis_contact.unwrap();
                let (back, closing, change) = right.chassis_contact.unwrap();
                assert_eq!((peer, back), (b, a));
                assert!(speed > 5.0 && dv > 1.0 && change > 1.0);
                assert!((speed - closing).abs() < 0.01);
                assert!((left.total_impulse - right.total_impulse).abs() < 1.0);
                assert!(w.vehicle_state(a).unwrap().pos[1] < w.vehicle_state(b).unwrap().pos[1]);
                return;
            }
        }
        panic!("no chassis impact");
    }

    #[test]
    fn empty_car_shoved_by_a_hard_hit_slides_then_settles() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 65;
        w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
        for _ in 0..90 {
            w.step();
        }
        let before = w.vehicle_state(vid).expect("car");
        assert!(w.apply_vehicle_hit_response(vid, [0.0, 5.0, 0.0], [0.0; 3]));
        for _ in 0..600 {
            w.step();
        }
        let end = w.vehicle_state(vid).expect("car");
        let moved = end.pos[1] - before.pos[1];
        eprintln!("shove: moved {moved:.1} units, end speed {:.3} m/s", speed_mps(&end));
        assert!(moved > 150.0, "a hard hit must push the parked car: moved {moved:.1} units");
        assert!(speed_mps(&end) < 0.1, "the shoved car must settle: {:.3} m/s", speed_mps(&end));
    }

    #[test]
    fn parking_brake_holds_only_an_empty_slow_undriven_car() {
        let idle = VehicleControls::default();
        let gas = VehicleControls { throttle: 0.5, ..Default::default() };
        assert!(parking_brake_holds(true, false, false, &idle, 0.2));
        assert!(!parking_brake_holds(false, false, false, &idle, 0.2), "someone aboard drives it");
        assert!(!parking_brake_holds(true, true, false, &idle, 0.2), "autopilot drives");
        assert!(!parking_brake_holds(true, false, true, &idle, 0.2), "towed cars roll free");
        assert!(!parking_brake_holds(true, false, false, &gas, 0.2), "scripted throttle drives");
        assert!(!parking_brake_holds(true, false, false, &idle, 3.0), "a hit car rolls on");
        assert!(!parking_brake_holds(true, false, false, &idle, f32::NAN));
    }

    /// A closed box mesh (12 triangles) centred on `c` with half sizes `h`.
    fn box_mesh(c: [f32; 3], h: [f32; 3]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let v: Vec<[f32; 3]> = (0..8)
            .map(|i| {
                let sx = if i & 1 == 0 { -1.0 } else { 1.0 };
                let sy = if i & 2 == 0 { -1.0 } else { 1.0 };
                let sz = if i & 4 == 0 { -1.0 } else { 1.0 };
                [c[0] + sx * h[0], c[1] + sy * h[1], c[2] + sz * h[2]]
            })
            .collect();
        let f = vec![
            [0, 2, 1], [1, 2, 3], [4, 5, 6], [5, 7, 6], [0, 1, 4], [1, 5, 4],
            [2, 6, 3], [3, 6, 7], [0, 4, 2], [2, 4, 6], [1, 3, 5], [3, 7, 5],
        ];
        (v, f)
    }

    #[test]
    fn a_vats_box_around_a_car_neither_lifts_it_nor_hides_from_rays() {
        // Same car twice: bare, and with a VATS-style target box around it that follows it
        // the way the renderer re-places it (every 4 units). The box must not lift the car.
        let run = |boxed: bool| {
            let mut w = flat_ground_world();
            let vid = VEHICLE_PHYS_ID_BASE + 66;
            let box_ref = 0x7E90_0001;
            w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
            let mut at = w.vehicle_state(vid).expect("car").pos;
            if boxed {
                let (v, f) = box_mesh(at, [48.0, 90.0, 28.0]);
                assert!(w.add_query_trimesh(box_ref, &v, &f));
                assert!(w.set_vehicle_own_refs(vid, [box_ref]));
                w.update_queries();
            }
            for _ in 0..600 {
                w.step();
                let pos = w.vehicle_state(vid).expect("car").pos;
                let d = [pos[0] - at[0], pos[1] - at[1], pos[2] - at[2]];
                if boxed && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > 16.0 {
                    w.remove_ref(box_ref);
                    let (v, f) = box_mesh(pos, [48.0, 90.0, 28.0]);
                    w.add_query_trimesh(box_ref, &v, &f);
                    w.update_queries();
                    at = pos;
                }
            }
            let end = w.vehicle_state(vid).expect("car").pos;
            if boxed {
                // VATS still finds it: a ray from above, past the car's own body, stops on the box.
                let past_car = Filter::excluding(Key::Ref(vid));
                let hit = w.queries().ray([end[0], end[1], end[2] + 300.0], [0.0, 0.0, -1.0], 600.0, &past_car);
                assert!(
                    matches!(hit.as_ref().map(|h| &h.owner), Some(Owner::Ref { form_id, .. }) if *form_id == box_ref),
                    "the box must still be hit by rays: hit {:?}",
                    hit.as_ref().map(|h| (&h.owner, h.point))
                );
            }
            end
        };
        let bare = run(false);
        let boxed = run(true);
        eprintln!("vats box: bare z {:.1}, boxed z {:.1}", bare[2], boxed[2]);
        assert!((boxed[2] - bare[2]).abs() < 2.0, "the box lifted the car: {:.1} vs {:.1}", boxed[2], bare[2]);
        assert!((boxed[0] - bare[0]).abs() < 2.0 && (boxed[1] - bare[1]).abs() < 2.0, "the box shoved the car");
    }

    /// A ground box tilted `deg` degrees about the x axis (the ground rises toward +y).
    fn slope_world(deg: f32) -> PhysWorld {
        let mut w = PhysWorld::new(PhysParams::default());
        let (s, c) = deg.to_radians().sin_cos();
        let floor = static_box([5000.0, 5000.0, 20.0], layers::GROUND);
        w.add_ref(
            &RefPose {
                form_id: 1,
                position: [0.0, 0.0, -20.0],
                rotation: [1.0, 0.0, 0.0, 0.0, c, -s, 0.0, s, c],
                scale: 1.0,
            },
            &[floor],
        );
        w.update_queries();
        w
    }

    /// Run a car `steps` physics steps, optionally with a VATS-style target box that follows
    /// it the way the renderer re-places it (every 4 units); returns its last telemetry.
    fn run_car(mut w: PhysWorld, vid: u32, boxed: bool, occupied: bool, steps: usize) -> VehicleTelemetry {
        let box_ref = 0x7E90_0002;
        if occupied {
            assert!(w.set_vehicle_occupants(vid, [0x14]));
        }
        let mut at = w.vehicle_state(vid).expect("car").pos;
        if boxed {
            let (v, f) = box_mesh(at, [48.0, 90.0, 28.0]);
            assert!(w.add_query_trimesh(box_ref, &v, &f));
            assert!(w.set_vehicle_own_refs(vid, [box_ref]));
            w.update_queries();
        }
        for _ in 0..steps {
            w.step();
            let pos = w.vehicle_state(vid).expect("car").pos;
            let d = [pos[0] - at[0], pos[1] - at[1], pos[2] - at[2]];
            if boxed && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > 16.0 {
                w.remove_ref(box_ref);
                let (v, f) = box_mesh(pos, [48.0, 90.0, 28.0]);
                w.add_query_trimesh(box_ref, &v, &f);
                w.update_queries();
                at = pos;
            }
        }
        w.vehicle_state(vid).expect("car")
    }

    #[test]
    fn a_vats_box_does_not_change_how_a_car_rests_or_rolls_on_a_slope() {
        // The co-op e2e run parks the Highwayman on a slope by a wall, driver aboard (so no
        // parking brake), no throttle. Its own VATS box must not change where it ends up,
        // how it sits, or how fast it rolls.
        for (deg, occupied) in [(8.0, true), (8.0, false), (14.0, true)] {
            let vid = VEHICLE_PHYS_ID_BASE + 67;
            let spawn = |deg: f32| {
                let mut w = slope_world(deg);
                w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 40.0])).expect("spawn highwayman");
                w
            };
            let bare = run_car(spawn(deg), vid, false, occupied, 600);
            let boxed = run_car(spawn(deg), vid, true, occupied, 600);
            let dpos: Vec<f32> = (0..3).map(|i| (boxed.pos[i] - bare.pos[i]).abs()).collect();
            let drot = (0..4).map(|i| (boxed.rot[i] - bare.rot[i]).abs()).fold(0.0_f32, f32::max);
            let dspeed = (speed_mps(&boxed) - speed_mps(&bare)).abs();
            eprintln!(
                "slope {deg} occupied {occupied}: bare pos {:?} {:.2} m/s, boxed pos {:?} {:.2} m/s, drot {drot:.4}",
                bare.pos,
                speed_mps(&bare),
                boxed.pos,
                speed_mps(&boxed)
            );
            assert!(dpos.iter().all(|d| *d < 4.0), "slope {deg}: the box moved the car: {dpos:?}");
            assert!(drot < 0.01, "slope {deg}: the box tilted the car: {drot}");
            assert!(dspeed < 0.05, "slope {deg}: the box changed its speed by {dspeed} m/s");
        }
    }

    /// The Highwayman parked nose-up on a `deg` slope with a driver aboard (no autopilot).
    fn driven_car_on_a_hill(deg: f32, vid: u32) -> PhysWorld {
        let mut w = flat_ground_world();
        add_ramp(&mut w, 906, -600.0, deg);
        let ground_z = 600.0 * deg.to_radians().tan();
        let mut spec = highwayman_spec([0.0, 0.0, ground_z + 10.0]);
        let half = (deg * 0.5).to_radians();
        spec.rotation = [half.sin(), 0.0, 0.0, half.cos()]; // nose up the slope
        w.add_vehicle(vid, spec).expect("spawn highwayman");
        assert!(w.set_vehicle_occupants(vid, [0x14]));
        w
    }

    #[test]
    fn idle_driver_holds_the_car_on_a_slope() {
        for deg in [8.0_f32, 14.0, 20.0] {
            let vid = VEHICLE_PHYS_ID_BASE + 68;
            let mut w = driven_car_on_a_hill(deg, vid);
            for _ in 0..90 {
                w.step();
            }
            let settled = w.vehicle_state(vid).expect("car");
            for _ in 0..300 {
                w.step();
            }
            let end = w.vehicle_state(vid).expect("car");
            let rolled = end.pos[1] - settled.pos[1];
            eprintln!("idle hold {deg} deg: rolled {rolled:.1} units, {:.3} m/s", speed_mps(&end));
            assert!(rolled.abs() < 15.0, "an idle driver's car must hold on {deg} deg: rolled {rolled:.1}");
            assert!(speed_mps(&end) < 0.2, "the held car must be at rest on {deg} deg");
        }
    }

    #[test]
    fn held_car_does_not_creep_across_a_slope() {
        let braked = VehicleControls { handbrake: true, brake: 1.0, ..Default::default() };
        for controls in [VehicleControls::default(), braked] {
            for deg in [3.0_f32, 8.0, 14.0] {
                let vid = VEHICLE_PHYS_ID_BASE + 70;
                let mut w = flat_ground_world();
                add_ramp(&mut w, 906, -600.0, deg);
                let ground_z = 600.0 * deg.to_radians().tan();
                let mut spec = highwayman_spec([0.0, 0.0, ground_z + 40.0]);
                let half = std::f32::consts::FRAC_PI_4;
                spec.rotation = [0.0, 0.0, half.sin(), half.cos()]; // nose across the slope
                w.add_vehicle(vid, spec).expect("spawn highwayman");
                assert!(w.set_vehicle_occupants(vid, [0x14]));
                assert!(w.set_vehicle_controls(vid, controls));
                for _ in 0..120 {
                    w.step();
                }
                let settled = w.vehicle_state(vid).expect("car");
                for _ in 0..600 {
                    w.step();
                }
                let end = w.vehicle_state(vid).expect("car");
                let crept = (end.pos[0] - settled.pos[0]).hypot(end.pos[1] - settled.pos[1]);
                eprintln!("across {deg} deg, handbrake {}: crept {crept:.1} units", controls.handbrake);
                assert!(crept < 15.0, "a held car must not creep across {deg} deg: {crept:.1} units");
            }
        }
    }

    #[test]
    fn throttle_from_the_idle_hold_pulls_away_up_the_slope() {
        let vid = VEHICLE_PHYS_ID_BASE + 69;
        let mut w = driven_car_on_a_hill(8.0, vid);
        for _ in 0..90 {
            w.step();
        }
        let held = w.vehicle_state(vid).expect("car");
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
        for _ in 0..90 {
            w.step();
        }
        let end = w.vehicle_state(vid).expect("car");
        let climbed = end.pos[1] - held.pos[1];
        eprintln!("pull away: climbed {climbed:.1} units, {:.2} m/s", speed_mps(&end));
        assert!(climbed > 100.0, "throttle must pull away from the hold: climbed {climbed:.1}");
        assert!(speed_mps(&end) > 3.0, "the car must be under way: {:.2} m/s", speed_mps(&end));
    }

    #[test]
    fn idle_hold_leaves_a_coasting_car_alone() {
        // Accelerate to about 10 m/s, let go, coast one second: a seated driver must coast
        // exactly like an undriven car (no hold above the crawl speed).
        let coast = |occupied: bool| {
            let mut w = flat_ground_world();
            let vid = VEHICLE_PHYS_ID_BASE + 70;
            w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
            if occupied {
                assert!(w.set_vehicle_occupants(vid, [0x14]));
            }
            for _ in 0..90 {
                w.step();
            }
            assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
            let mut n = 0;
            while speed_mps(&w.vehicle_state(vid).expect("car")) < 10.0 {
                w.step();
                n += 1;
                assert!(n < 1200, "the car never reached 10 m/s");
            }
            assert!(w.set_vehicle_controls(vid, VehicleControls::default()));
            let start = speed_mps(&w.vehicle_state(vid).expect("car"));
            for _ in 0..60 {
                w.step();
            }
            (start, speed_mps(&w.vehicle_state(vid).expect("car")))
        };
        let (s0, driven) = coast(true);
        let (_, undriven) = coast(false);
        eprintln!("coast from {s0:.2}: driven {driven:.2} m/s, undriven {undriven:.2} m/s");
        assert!((driven - undriven).abs() < 0.05, "the hold must not touch a coasting car");
        assert!(driven > s0 - 2.0, "a coasting car must keep most of its speed: {driven:.2}");
    }

    #[test]
    fn idle_brake_holds_only_a_slow_driven_car_with_no_input() {
        let idle = VehicleControls::default();
        let gas = VehicleControls { throttle: 0.5, ..Default::default() };
        let reverse = VehicleControls { throttle: -0.5, ..Default::default() };
        let brake = VehicleControls { brake: 1.0, ..Default::default() };
        assert!(idle_brake_holds(true, false, false, &idle, 0.5));
        assert!(!idle_brake_holds(false, false, false, &idle, 0.5), "empty cars use the parking brake");
        assert!(!idle_brake_holds(true, true, false, &idle, 0.5), "autopilot drives");
        assert!(!idle_brake_holds(true, false, true, &idle, 0.5), "towed cars roll free");
        assert!(!idle_brake_holds(true, false, false, &gas, 0.5), "throttle releases it");
        assert!(!idle_brake_holds(true, false, false, &reverse, 0.5), "reverse releases it");
        assert!(idle_brake_holds(true, false, false, &brake, 0.5), "a braked car is held too");
        assert!(!idle_brake_holds(true, false, false, &idle, 1.5), "coasting is left alone");
        assert!(!idle_brake_holds(true, false, false, &idle, f32::NAN));
    }

    #[test]
    fn throttle_after_the_idle_hold_engages_on_flat_ground_pulls_away() {
        // The game's order: drive, brake to a stop, let go (the idle hold engages), then
        // press throttle with the hold still active from the previous step.
        let vid = VEHICLE_PHYS_ID_BASE + 78;
        let mut w = flat_ground_world();
        w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
        assert!(w.set_vehicle_occupants(vid, [0x14]));
        for _ in 0..90 {
            w.step();
        }
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
        for _ in 0..120 {
            w.step();
        }
        assert!(w.set_vehicle_controls(vid, VehicleControls { brake: 1.0, ..Default::default() }));
        let mut n = 0;
        while speed_mps(&w.vehicle_state(vid).expect("car")) > 0.2 {
            w.step();
            n += 1;
            assert!(n < 600, "the car never stopped");
        }
        assert!(w.set_vehicle_controls(vid, VehicleControls::default()));
        for _ in 0..60 {
            w.step();
        }
        let held = w.vehicle_state(vid).expect("car");
        assert!(speed_mps(&held) < 0.2, "the idle hold must keep the stopped car still");
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
        for _ in 0..120 {
            w.step();
        }
        let end = speed_mps(&w.vehicle_state(vid).expect("car"));
        eprintln!("pull away from the idle hold on flat ground: {end:.2} m/s after 2 s");
        assert!(end > 3.0, "throttle must release the idle hold at once: {end:.2} m/s");
    }

    /// Roll (degrees, right side down positive) and total tilt from upright of a car.
    fn roll_and_tilt_deg(st: &VehicleTelemetry) -> (f32, f32) {
        let [x, y, z, w] = st.rot;
        let right_z = 2.0 * (x * z - w * y);
        let up_z = 1.0 - 2.0 * (x * x + y * y);
        (right_z.clamp(-1.0, 1.0).asin().to_degrees(), up_z.clamp(-1.0, 1.0).acos().to_degrees())
    }

    #[test]
    fn land_surface_uses_texture_identity_for_ambiguous_materials() {
        use fnv_world::land::LandTexture;

        for (name, code, expected) in [
            ("AsphaltWasteland01", 19, WheelSurface::Road),
            ("RockCanyonRubble01", 2, WheelSurface::Dirt),
            ("NV_RockFormations_02_D", 0, WheelSurface::Rock),
            ("GravelRoadWasteland01", 18, WheelSurface::Sand),
            ("WaterSandNV01", 18, WheelSurface::Sand),
        ] {
            let texture = LandTexture {
                diffuse: Some(format!(r"Landscape\Roads\{name}.dds")),
                ..Default::default()
            };
            assert_eq!(WheelSurface::from_land(Some(code), &texture), expected, "{name}");
        }
        let dirt = LandTexture { edid: Some("LDirtPathWasteland01".into()), ..Default::default() };
        assert_eq!(WheelSurface::from_land(None, &dirt), WheelSurface::Dirt);
    }

    #[test]
    fn land_surface_combines_dirt_over_asphalt_without_retuning_tires() {
        use fnv_world::grass::Coverage;
        use fnv_world::land::{Land, LandTexture, Layer, SIDE};

        let params = PhysParams::default();
        let mut world = PhysWorld::new(params);
        let grid = (5, -9);
        let mut terrain = crate::PreparedTerrain::new(&params, grid, &vec![0.0; SIDE * SIDE]);
        let vertex = 15 * 17 + 13;
        let land = Land {
            layers: vec![
                Layer { quadrant: 3, texture: Some(1), base: true, layer: -1, alpha: vec![] },
                Layer { quadrant: 3, texture: Some(2), base: false, layer: 0, alpha: vec![(vertex, 0.4284)] },
                Layer { quadrant: 3, texture: Some(3), base: false, layer: 1, alpha: vec![(vertex, 0.2575)] },
            ],
            ..Default::default()
        };
        terrain.set_land_materials(Coverage::new(&land), |id| match id {
            1 => (Some(19), Some(LandTexture { edid: Some("LAsphaltWasteland01".into()), ..Default::default() })),
            _ => (Some(2), None),
        });
        world.insert_terrain(terrain);
        // Novac NE vertex (13, 15): asphalt 42%, two dirt layers 32% and 26%.
        assert_eq!(world.terrain_material(grid, [24192.0, -32896.0, 0.0]), (None, WheelSurface::Dirt));
        assert_eq!(world.terrain_material(grid, [24320.0, -32896.0, 0.0]), (Some(19), WheelSurface::Road));
        // SW has no BTXT, so the renderer fills it with default dirt.
        assert_eq!(world.terrain_material(grid, [20500.0, -36000.0, 0.0]), (None, WheelSurface::Dirt));
    }

    #[test]
    fn wheels_sample_different_land_layers_and_forget_unloaded_materials() {
        use fnv_world::grass::Coverage;
        use fnv_world::land::{Land, Layer, SIDE};

        let params = PhysParams::default();
        let mut w = PhysWorld::new(params);
        let grid = (-1, 0);
        let heights = vec![0.0; SIDE * SIDE];
        let mut terrain = crate::PreparedTerrain::new(&params, grid, &heights);
        let land = Land {
            layers: (0..2).map(|quadrant| Layer {
                quadrant,
                texture: Some(100 + u32::from(quadrant)),
                base: true,
                layer: 0,
                alpha: Vec::new(),
            }).collect(),
            ..Default::default()
        };
        terrain.set_materials(Coverage::new(&land), |id| Some(if id == 100 { 2 } else { 18 }));
        w.insert_terrain(terrain);
        let vid = VEHICLE_PHYS_ID_BASE + 76;
        w.add_vehicle(vid, highwayman_spec([-2048.0, 1024.0, 8.0])).unwrap();
        for _ in 0..90 {
            w.step();
        }
        let state = w.vehicle_state(vid).unwrap();
        assert_eq!(state.dominant_surface(), WheelSurface::Dirt);
        assert_eq!(state.wheels[1].surface, WheelSurface::Sand);
        assert_eq!(state.wheels[3].surface, WheelSurface::Sand);
        w.add_terrain(grid, &heights);
        w.step();
        assert!(w.vehicle_state(vid).unwrap().wheels.iter().all(|wheel| wheel.surface == WheelSurface::Road));
    }

    #[test]
    fn a_car_over_an_unloaded_cell_is_held_until_its_ground_loads() {
        let heights = vec![0.0; fnv_world::land::SIDE * fnv_world::land::SIDE];
        let mut w = PhysWorld::new(PhysParams::default());
        w.add_terrain((0, 0), &heights);
        w.set_landless_cell_ready((0, 0), false);
        let vid = VEHICLE_PHYS_ID_BASE + 77;
        w.add_vehicle(vid, highwayman_spec([-2048.0, 1024.0, 100.0])).unwrap();
        for _ in 0..90 {
            w.step();
        }
        assert!((w.vehicle_state(vid).unwrap().pos[2] - 100.0).abs() < 1.0);
        w.add_terrain((-1, 0), &heights);
        for _ in 0..90 {
            w.step();
        }
        assert!(w.vehicle_state(vid).unwrap().pos[2] < 99.0);
    }

    #[test]
    fn streamed_ground_survives_empty_terrain_and_releases_on_a_static_road() {
        let mut w = flat_ground_world();
        let id = VEHICLE_PHYS_ID_BASE + 78;
        w.add_vehicle(id, highwayman_spec([-100.0, 500.0, 100.0])).unwrap();
        w.set_landless_cell_ready((-1, 0), false);
        w.apply_vehicle_force(id, [100.0; 3], [0.0; 3]).unwrap();
        w.apply_vehicle_torque(id, [100.0; 3]).unwrap();
        for _ in 0..30 { w.step(); }
        assert!(w.vehicles[&id].pending_forces.is_empty());
        assert!(w.vehicles[&id].pending_torques.is_empty());
        assert!((w.vehicle_state(id).unwrap().pos[2] - 100.0).abs() < 1.0);
        w.set_landless_cell_ready((-1, 0), true);
        for _ in 0..30 { w.step(); }
        assert!(w.vehicle_state(id).unwrap().pos[2] < 99.0);
        w.set_landless_cell_ready((-1, 0), false);
        assert!(w.hold_over_unloaded_ground(id));
        w.leave_exterior_stream();
        assert!(!w.hold_over_unloaded_ground(id));
    }

    #[test]
    fn occupied_reverse_anchors_exclude_proxies_and_empty_cars() {
        let mut w = flat_ground_world();
        let id = VEHICLE_PHYS_ID_BASE + 79;
        let pos = [100.0, 10.0, 100.0];
        w.add_vehicle(id, highwayman_spec(pos)).unwrap();
        assert!(w.driven_vehicle_anchors().is_empty());
        w.set_vehicle_occupants(id, [42]);
        w.apply_vehicle_hit_response(id, [0.0, -10.0, 0.0], [0.0; 3]);
        let anchors = w.driven_vehicle_anchors();
        assert_eq!(anchors.len(), 2);
        assert!(anchors[0][1] > 0.0 && anchors[1][1] < 0.0);
        assert!(w.set_vehicle_proxy_pose(id, pos, [0.0, 0.0, 0.0, 1.0]));
        assert!(w.driven_vehicle_anchors().is_empty());
    }

    /// A car's cabin stands out of its chassis box: with a shot box there, fire from outside
    /// stops on it as on the car, however the car lies, and nothing else ever meets it.
    #[test]
    fn a_shot_box_stops_weapon_fire_and_nothing_else() {
        let id = VEHICLE_PHYS_ID_BASE + 80;
        let any = Filter::default();
        let cabin = ShotBox { center: [0.0, -14.0, 95.0], half_extents: [50.0, 80.0, 14.0] };
        // Turned a quarter: its right side looks along +Y.
        for (rotation, from, dir) in [
            ([0.0, 0.0, 0.0, 1.0], [600.0, 0.0, 295.0], [-1.0, 0.0, 0.0]),
            ([0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2], [0.0, 600.0, 295.0], [0.0, -1.0, 0.0]),
        ] {
            let mut w = PhysWorld::new(crate::PhysParams::default());
            w.add_vehicle(id, VehicleSpawnSpec { rotation, ..highwayman_spec([0.0, 0.0, 200.0]) }).unwrap();
            let shot = |w: &mut PhysWorld, from, dir, by: &[u32]| w.queries().meeting_shot_boxes(by.iter().copied()).ray(from, dir, 2000.0, &any);
            assert!(shot(&mut w, from, dir, &[]).is_none(), "over the chassis box");
            let before = (w.vehicle_mass(id), w.w.colliders.len());
            assert!(w.set_vehicle_shot_boxes(id, &[cabin]));
            assert_eq!((w.vehicle_mass(id), w.w.colliders.len()), before, "it weighs nothing and is no body");
            let hit = shot(&mut w, from, dir, &[]).expect("the cabin");
            assert!(matches!(hit.owner, Owner::Ref { form_id, .. } if form_id == id), "the car: {:?}", hit.owner);
            assert!((hit.distance - 550.0).abs() < 0.1, "{}", hit.distance);
            assert!(hit.normal.iter().zip(dir).all(|(n, d)| (n + d).abs() < 1e-3), "{:?}", hit.normal);
            assert!(w.set_body_material(id, Some(11)));
            assert_eq!(shot(&mut w, from, dir, &[]).unwrap().material, Some(11), "struck as the car is");
            // Sight, prompts, the camera, mods' probes, and bodies.
            assert!(w.queries().ray(from, dir, 2000.0, &any).is_none());
            assert!(w.queries().meeting_rig_boxes().ray(from, dir, 2000.0, &any).is_none());
            let ball = fnv_collide::Shape::Sphere { radius: 5.0 };
            let at = fnv_collide::Iso { translation: from, ..fnv_collide::Iso::IDENTITY };
            assert!(w.queries().sweep(&ball, &at, dir.map(|d| d * 1200.0), &any).unwrap().is_none());
            // Not farther than the shot goes, nor over it, nor for a filter that leaves the car out.
            assert!(w.queries().meeting_shot_boxes([]).ray(from, dir, 500.0, &any).is_none());
            assert!(shot(&mut w, [from[0], from[1], 320.0], dir, &[]).is_none());
            assert!(w.queries().meeting_shot_boxes([]).ray(from, dir, 2000.0, &Filter::excluding(Key::Ref(id))).is_none());
            assert!(w.set_vehicle_shot_boxes(id, &[]));
            assert!(shot(&mut w, from, dir, &[]).is_none(), "taken away");
        }
        let mut w = PhysWorld::new(crate::PhysParams::default());
        assert!(!w.set_vehicle_shot_boxes(id, &[cabin]), "no such vehicle");
        w.add_vehicle(id, highwayman_spec([0.0; 3])).unwrap();
        for bad in [ShotBox { half_extents: [1.0, 0.0, 1.0], ..cabin }, ShotBox { center: [f32::NAN, 0.0, 0.0], ..cabin }] {
            assert!(!w.set_vehicle_shot_boxes(id, &[bad]));
        }
    }

    /// The boxes shield nobody: who sits in the car shoots out of it and is hit as without
    /// them, and somebody beyond it is covered.
    #[test]
    fn a_shot_box_does_not_shield_who_sits_in_the_car() {
        let (id, driver, other) = (VEHICLE_PHYS_ID_BASE + 81, 0x1234, 0x4321);
        let mut w = PhysWorld::new(crate::PhysParams::default());
        w.add_vehicle(id, highwayman_spec([0.0, 0.0, 200.0])).unwrap();
        // The cabin, and the roof over it.
        assert!(w.set_vehicle_shot_boxes(id, &[
            ShotBox { center: [0.0, 0.0, 92.0], half_extents: [50.0, 80.0, 10.0] },
            ShotBox { center: [0.0, 0.0, 110.0], half_extents: [50.0, 80.0, 5.0] },
        ]));
        for (actor, x) in [(driver, 0.0), (other, -300.0)] {
            w.set_actor_volume(actor, crate::HitVolume { feet: [x, 0.0, 200.0], radius: 10.0, height: 125.0, dead: false });
        }
        let struck = |w: &mut PhysWorld, from: [f32; 3], dir: [f32; 3], by: u32| {
            w.queries().meeting_shot_boxes([by]).ray(from, dir, 2000.0, &Filter::excluding(Key::Actor(by))).map(|h| h.owner.key())
        };
        let (from, dir) = ([600.0, 0.0, 292.0], [-1.0, 0.0, 0.0]);
        assert_eq!(struck(&mut w, from, dir, 0x99), Some(Key::Ref(id)), "nobody sits there: the car's");
        assert!(w.set_vehicle_occupants(id, [driver]));
        assert_eq!(struck(&mut w, from, dir, 0x99), Some(Key::Actor(driver)));
        // Past the driver, at the one beyond the car.
        assert_eq!(struck(&mut w, [600.0, 40.0, 292.0], dir, 0x99), Some(Key::Ref(id)));
        // The driver's own fire, from a window outside the boxes' sides and from in between.
        assert_eq!(struck(&mut w, [60.0, 0.0, 292.0], dir, driver), Some(Key::Actor(other)));
        assert_eq!(struck(&mut w, [0.0, 0.0, 292.0], [0.0, 0.0, 1.0], driver), None);
        // Another's that starts in the cabin does not meet the roof either.
        w.remove_actor_volume(driver);
        assert_eq!(struck(&mut w, [0.0, 0.0, 292.0], [0.0, 0.0, 1.0], 0x99), None);
        assert_eq!(struck(&mut w, [0.0, 0.0, 700.0], [0.0, 0.0, -1.0], 0x99), Some(Key::Ref(id)));
    }

    #[test]
    fn a_body_in_a_seat_is_moved_out_of_the_cars_side() {
        use fnv_collide::ragdoll::{Ragdoll, RagdollBody};
        use fnv_collide::{CollisionObject, Iso, Motion, Shape};
        let mut w = PhysWorld::new(crate::PhysParams::default());
        let (car, half) = (77, highwayman_spec([0.0; 3]).half_extents);
        w.add_vehicle(car, highwayman_spec([0.0, 0.0, 200.0])).expect("car");
        assert!(w.set_vehicle_own_refs(car, [5, 6]));
        assert_eq!(w.vehicle_own_refs(car).collect::<Vec<_>>(), [5, 6]);
        assert_eq!(w.vehicle_own_refs(1).count(), 0);
        let body = RagdollBody {
            object: CollisionObject {
                node: Some("Bip01 Pelvis".into()),
                node_block: 0,
                node_transform: Iso::IDENTITY,
                body_transform: Iso::IDENTITY,
                motion: Motion::Dynamic,
                layer: crate::layers::BIPED,
                mass: 15.0,
                friction: 0.5,
                restitution: 0.0,
                shape: Shape::Sphere { radius: 7.0 }.into(),
                shell: 0.0,
                material: None,
                wind: false,
            },
            linear_damping: 0.0,
            angular_damping: 0.0,
            stored: Iso::IDENTITY,
            unit: 7.0,
            inertia: None,
        };
        let ragdoll = std::sync::Arc::new(Ragdoll { bodies: vec![body], joints: vec![], problems: vec![] });
        // The middle of the shell, which stands over the wheels.
        let seat = Iso { translation: [-20.0, 0.0, 249.0], ..Iso::IDENTITY };
        w.add_ragdoll(&crate::ragdoll::RagdollStart {
            form_id: 0x14, ragdoll: &ragdoll, scale: 1.0, nodes: &[seat], velocity: [0.0; 3], parts: &[], asleep: false,
        });
        let by = w.push_ragdoll_out_of_ref(0x14, car, [-1.0, 0.0, 0.0], 0.02).expect("it was inside");
        assert!(by[1].abs() < 0.01 && by[2].abs() < 0.01, "{by:?}");
        assert!(-20.0 + by[0] <= -half[0] - 7.0, "{by:?} from a car {half:?}");
        assert_eq!(w.push_ragdoll_out_of_ref(0x14, car, [-1.0, 0.0, 0.0], 0.0), None);
    }

    fn pickup_spec(position: [f32; 3], rotation: [f32; 4]) -> VehicleSpawnSpec {
        let mut spec = highwayman_spec(position);
        spec.rotation = rotation;
        spec.mass = 1900.0;
        spec.half_extents = [1.18 * 70.0, 2.55 * 70.0, 0.50 * 70.0];
        spec.com_offset = [0.0, 0.25 * 70.0, 0.72 * 70.0];
        let z = (0.41232 + 0.34 - 0.125) * 70.0;
        for (i, w) in spec.wheels.iter_mut().enumerate() {
            let front = i < 2;
            let x = if i % 2 == 0 { -0.93967 } else { 0.93967 };
            w.mount = [x * 70.0, if front { 1.78 } else { -1.28864 } * 70.0, z];
            w.radius = 0.41232 * 70.0;
            w.travel = 0.34 * 70.0;
            w.stiffness = if front { 36_000.0 } else { 39_000.0 };
            w.damping = if front { 4_400.0 } else { 4_600.0 };
            w.grip = if front { 1.22 } else { 1.16 };
            w.max_steer_rad = 0.58;
        }
        spec.tuning.engine_force = 20_000.0;
        spec.tuning.brake_force = 26_000.0;
        spec.tuning.max_speed_units = 45.0 * 70.0;
        spec.tuning.anti_roll = 8_500.0;
        spec.tuning.angular_drag = 0.95;
        spec
    }

    #[test]
    fn pickups_meeting_head_on_stay_on_the_ground_and_gain_no_energy() {
        let (a, b) = (VEHICLE_PHYS_ID_BASE + 90, VEHICLE_PHYS_ID_BASE + 91);
        let mut failures = Vec::new();
        for (kmh_a, kmh_b, offset, throttle) in [(13.0f32, 13.0f32, 0.0f32, 1.0f32), (30.0, 30.0, 0.0, 1.0), (60.0, 60.0, 0.0, 1.0), (13.0, 32.0, 1.5, 1.0), (30.0, 30.0, 0.0, 0.0), (60.0, 60.0, 0.0, 0.0), (13.0, 32.0, 40.0, 1.0)] {
            let mut w = test_track(150_000.0, None);
            w.add_vehicle(a, pickup_spec([0.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0])).unwrap();
            w.add_vehicle(b, pickup_spec([offset, 600.0, 2.0], [0.0, 0.0, 1.0, 0.0])).unwrap();
            assert!(w.set_vehicle_occupants(a, [0x14]));
            assert!(w.set_vehicle_occupants(b, [0x15]));
            for _ in 0..90 {
                w.step();
            }
            for (id, speed) in [(a, kmh_a), (b, -kmh_b)] {
                let body = w.vehicles[&id].body;
                w.w.bodies.get_mut(body).unwrap().set_linvel(Vector::new(0.0, speed / 3.6, 0.0), true);
                w.set_vehicle_controls(id, VehicleControls { throttle, ..Default::default() });
            }
            let rest = [w.vehicle_state(a).unwrap().pos[2], w.vehicle_state(b).unwrap().pos[2]];
            let (mut rise, mut at_contact, mut after, mut touched) = (0.0f32, 0.0f32, 0.0f32, None);
            for step in 0..240 {
                w.step();
                let (sa, sb) = (w.vehicle_state(a).unwrap(), w.vehicle_state(b).unwrap());
                rise = rise.max(sa.pos[2] - rest[0]).max(sb.pos[2] - rest[1]);
                let e = speed_mps(&sa).powi(2) + speed_mps(&sb).powi(2);
                if touched.is_none() && sb.pos[1] - sa.pos[1] > 362.0 {
                    at_contact = e;
                } else {
                    let t = *touched.get_or_insert(step);
                    if step > t + 3 {
                        after = after.max(e);
                    }
                }
                if kmh_b == 32.0 && offset == 1.5 && touched.is_some() && step % 3 == 0 && step < 110 {
                    let v = |s: &VehicleTelemetry| s.linear_vel.map(|v| (v / 70.0 * 10.0).round() / 10.0);
                    eprintln!("s{step}: gap {:.0} z {:.0}/{:.0} va {:?} vb {:?} a {:?} b {:?}", sb.pos[1] - sa.pos[1], sa.pos[2], sb.pos[2], v(&sa), v(&sb), sa.wheels.iter().map(|w| w.travel.round()).collect::<Vec<_>>(), sb.wheels.iter().map(|w| w.travel.round()).collect::<Vec<_>>());
                }
            }
            let case = format!("{kmh_a}+{kmh_b} km/h offset {offset} throttle {throttle}: rise {rise:.1} u, energy {after:.1} after {at_contact:.1}");
            eprintln!("head-on {case}");
            if rise >= 70.0 || after > at_contact * 1.05 {
                failures.push(case);
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn a_car_beside_another_is_pushed_level_and_one_on_top_is_not() {
        let car = |x: f32, y: f32, yaw: f32| {
            Outline::new(&Pose::from_parts(Vector::new(x, y, 0.0), Rotation::from_rotation_z(yaw)), [1.05, 2.7]).unwrap()
        };
        let a = car(0.0, 0.0, 0.0);
        let near = |got: Option<Vector>, want: [f32; 2]| {
            let got = got.expect("beside");
            assert!(got.distance(Vector::new(want[0], want[1], 0.0)) < 1e-3, "{got} for {want:?}");
        };
        near(a.way_out(&car(2.0, 0.5, 0.0)), [1.0, 0.0]);
        near(a.way_out(&car(-2.0, 0.5, 0.0)), [-1.0, 0.0]);
        near(a.way_out(&car(0.7, 5.1, std::f32::consts::PI)), [0.0, 1.0]);
        near(a.way_out(&car(0.0, -3.6, std::f32::consts::FRAC_PI_2)), [0.0, -1.0]);
        assert!(a.way_out(&car(0.2, 0.5, 0.0)).is_none(), "on its roof");
        let on_its_side = Pose::from_parts(Vector::ZERO, Rotation::from_rotation_y(1.4));
        assert!(Outline::new(&on_its_side, [1.05, 2.7]).is_none());

        let out = Vector::new(1.0, 0.0, 0.0);
        assert_eq!(leveled(Vector::new(0.0, 0.0, 1.0), out), out);
        let slope = Vector::new(0.0, 0.98, 0.199);
        assert_eq!(leveled(slope, out), slope);
        let nose = leveled(Vector::new(0.0, 0.8, 0.6), out);
        assert!(nose.distance(Vector::new(0.0, 1.0, 0.0)) < 1e-5, "{nose}");
    }

    /// Two cars at 35 mph each that half miss, one coming in higher by most of its body, as on a slope.
    #[test]
    fn cars_that_half_miss_do_not_ride_over_each_other() {
        let (a, b) = (VEHICLE_PHYS_ID_BASE + 94, VEHICLE_PHYS_ID_BASE + 95);
        let mut failures = Vec::new();
        for higher in [0.0f32, 25.0, 45.0, 55.0] {
            for aside in [50.0f32, 110.0] {
                let mut w = test_track(150_000.0, None);
                w.add_vehicle(a, highwayman_spec([0.0, 0.0, 2.0])).unwrap();
                let mut spec = highwayman_spec([aside, 480.0, 2.0]);
                spec.rotation = [0.0, 0.0, 1.0, 0.0];
                w.add_vehicle(b, spec).unwrap();
                assert!(w.set_vehicle_occupants(a, [0x14]));
                assert!(w.set_vehicle_occupants(b, [0x15]));
                for _ in 0..90 { w.step(); }
                let rest = w.vehicle_state(a).unwrap().pos[2];
                for (id, way, lift) in [(a, 1.0f32, 0.0f32), (b, -1.0, higher)] {
                    let (body, k) = (w.vehicles[&id].body, w.k);
                    let body = w.w.bodies.get_mut(body).unwrap();
                    let at = body.translation() + Vector::new(0.0, 0.0, lift * k);
                    body.set_translation(at, true);
                    body.set_linvel(Vector::new(0.0, way * 35.0 * 0.44704, 0.0), true);
                }
                let (mut rise, mut into, mut touched) = (0.0f32, 0.0f32, false);
                for _ in 0..180 {
                    w.step();
                    touched |= w.drain_vehicle_impacts().iter().any(|h| h.chassis_contact.is_some());
                    let (sa, sb) = (w.vehicle_state(a).unwrap(), w.vehicle_state(b).unwrap());
                    rise = rise.max(sa.pos[2] - rest).max(sb.pos[2] - rest);
                    let seen = |s: &VehicleTelemetry| {
                        let turn = Rotation::from_xyzw(s.rot[0], s.rot[1], s.rot[2], s.rot[3]);
                        Outline::new(&Pose::from_parts(Vector::new(s.pos[0], s.pos[1], 0.0), turn), [73.5, 189.0])
                    };
                    let over = seen(&sa).zip(seen(&sb)).is_none_or(|(a, b)| a.way_out(&b).is_none());
                    if over { into += 1.0; }
                }
                let case = format!("{higher} higher, {aside} aside: rise {rise:.0}, {into} steps into each other or tipped, touched {touched}");
                eprintln!("half miss {case}");
                if !touched || rise > higher + 30.0 || into > 3.0 {
                    failures.push(case);
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn pickups_side_swiping_at_speed_stay_down_and_carry_on() {
        let (a, b) = (VEHICLE_PHYS_ID_BASE + 92, VEHICLE_PHYS_ID_BASE + 93);
        let mut failures = Vec::new();
        for (mph, lean) in [(40.0f32, 1.5f32), (50.0, 2.5), (60.0, 3.5)] {
            let mut w = test_track(150_000.0, None);
            w.add_vehicle(a, pickup_spec([0.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0])).unwrap();
            w.add_vehicle(b, pickup_spec([190.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0])).unwrap();
            assert!(w.set_vehicle_occupants(a, [0x14]));
            assert!(w.set_vehicle_occupants(b, [0x15]));
            for _ in 0..90 {
                w.step();
            }
            let speed = mph * 0.44704;
            for (id, side) in [(a, lean), (b, -lean)] {
                let body = w.vehicles[&id].body;
                w.w.bodies.get_mut(body).unwrap().set_linvel(Vector::new(side, speed, 0.0), true);
                w.set_vehicle_controls(id, VehicleControls::default());
            }
            let rest = [w.vehicle_state(a).unwrap().pos[2], w.vehicle_state(b).unwrap().pos[2]];
            let (mut rise, mut fastest, mut tilt, mut yaw, mut closest) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, f32::MAX);
            for _ in 0..180 {
                w.step();
                let (sa, sb) = (w.vehicle_state(a).unwrap(), w.vehicle_state(b).unwrap());
                closest = closest.min(sb.pos[0] - sa.pos[0]);
                rise = rise.max(sa.pos[2] - rest[0]).max(sb.pos[2] - rest[1]);
                for s in [&sa, &sb] {
                    fastest = fastest.max(speed_mps(s));
                    tilt = tilt.max(roll_and_tilt_deg(s).1);
                    yaw = yaw.max(quat_yaw(s.rot).to_degrees().abs());
                }
            }
            let case = format!("{mph} mph lean {lean}: closest {closest:.0} u, rise {rise:.1} u, fastest {fastest:.1} from {speed:.1}, tilt {tilt:.1}, yaw {yaw:.1}");
            eprintln!("side swipe {case}");
            if closest > 170.0 || rise >= 25.0 || fastest > speed * 1.02 || tilt > 10.0 || yaw > 25.0 {
                failures.push(case);
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Top speed after 30 s, stopping distance (m) from 15 m/s, and the mean slip of all
    /// wheels and of the rear (driven) pair over one second of full lock from 15 m/s.
    fn surface_run(material: u32, expected: WheelSurface) -> (f32, f32, f32, f32) {
        let vid = VEHICLE_PHYS_ID_BASE + 75;
        let start = || {
            let mut w = test_track(150_000.0, Some(material));
            w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).unwrap();
            assert!(w.set_vehicle_occupants(vid, [0x14]));
            for _ in 0..90 {
                w.step();
            }
            let state = w.vehicle_state(vid).unwrap();
            assert_eq!(state.dominant_surface(), expected);
            assert!(state.wheels.iter().all(|wheel| wheel.grounded && wheel.surface == expected));
            assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
            w
        };
        let mut w = start();
        for _ in 0..1800 {
            w.step();
        }
        let top = speed_mps(&w.vehicle_state(vid).unwrap());

        // Start both manoeuvres at the same speed, independent of acceleration.
        let at_speed = || {
            let mut w = start();
            for _ in 0..900 {
                w.step();
                if speed_mps(&w.vehicle_state(vid).unwrap()) >= 15.0 {
                    return w;
                }
            }
            panic!("failed to reach 15 m/s on {expected:?}");
        };
        let mut w = at_speed();
        let y = w.vehicle_state(vid).unwrap().pos[1];
        assert!(w.set_vehicle_controls(vid, VehicleControls { brake: 1.0, ..Default::default() }));
        for _ in 0..300 {
            w.step();
        }
        let stopped = w.vehicle_state(vid).unwrap();
        assert!(speed_mps(&stopped) < 0.2);
        let distance = (stopped.pos[1] - y) / 70.0;

        let mut w = at_speed();
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 0.8, steer: 1.0, ..Default::default() }));
        let (mut slip, mut rear) = (0.0, 0.0);
        for _ in 0..60 {
            w.step();
            let state = w.vehicle_state(vid).unwrap();
            slip += state.wheels.iter().map(|w| w.slip).sum::<f32>();
            rear += state.wheels[2].slip + state.wheels[3].slip;
        }
        (top, distance, slip / 240.0, rear / 120.0)
    }

    #[test]
    fn dirt_slides_clearly_more_than_road_in_a_hard_turn() {
        // At full lock from 15 m/s the steered pair is past its peak on every surface
        // (slip about 0.9), so the sliding the driver feels is the rear stepping out.
        let (_, _, road_all, road) = surface_run(0, WheelSurface::Road);
        let (_, _, dirt_all, dirt) = surface_run(2, WheelSurface::Dirt);
        eprintln!(
            "hard turn rear slip: road {road:.3}, dirt {dirt:.3} ({:+.0}%); all wheels {road_all:.3} / {dirt_all:.3}",
            (dirt / road - 1.0) * 100.0
        );
        assert!(dirt >= road * 1.15, "dirt must slide at least 15% more than road: road {road:.3}, dirt {dirt:.3}");
        assert!(dirt_all > road_all, "dirt must slide more over all four wheels too");
    }

    #[test]
    fn road_rock_and_dirt_order_speed_braking_and_cornering_slip() {
        let road = surface_run(0, WheelSurface::Road);
        let rock = surface_run(19, WheelSurface::Rock);
        let dirt = surface_run(2, WheelSurface::Dirt);
        eprintln!("(speed, stopping distance, slip): road {road:?}, rock {rock:?}, dirt {dirt:?}");
        assert!(road.0 > rock.0 && rock.0 > dirt.0);
        assert!(road.1 < rock.1 && rock.1 < dirt.1);
        assert!(road.2 < rock.2 && rock.2 < dirt.2);
    }

    // Acceleration plus three seconds of turning exceeds the usual 5000-unit
    // floor. Losing the outside wheels over its edge looks like a rollover.
    const TRACK_EXTENT: f32 = 15_000.0;

    /// Drive the Highwayman in `w` straight up to `mps`, then hold full lock `steer`
    /// at part throttle for three seconds; returns the largest roll and tilt seen, and the
    /// final tilt.
    fn hard_turn(mut w: PhysWorld, vid: u32, mps: f32, steer: f32) -> (f32, f32, f32) {
        assert!(w.set_vehicle_occupants(vid, [0x14]));
        for _ in 0..90 {
            w.step();
        }
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
        let mut n = 0;
        while speed_mps(&w.vehicle_state(vid).expect("car")) < mps {
            w.step();
            n += 1;
            assert!(n < 1500, "the car never reached {mps} m/s");
        }
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 0.4, steer, ..Default::default() }));
        let (mut max_roll, mut max_tilt) = (0.0_f32, 0.0_f32);
        for _ in 0..180 {
            w.step();
            let state = w.vehicle_state(vid).expect("car");
            assert!(state.pos[0].abs().max(state.pos[1].abs()) < TRACK_EXTENT - 300.0);
            let (roll, tilt) = roll_and_tilt_deg(&state);
            max_roll = max_roll.max(roll.abs());
            max_tilt = max_tilt.max(tilt);
        }
        let (_, end_tilt) = roll_and_tilt_deg(&w.vehicle_state(vid).expect("car"));
        (max_roll, max_tilt, end_tilt)
    }

    #[test]
    fn high_grip_buggy_slides_before_tipping_at_full_lock() {
        // Centre-origin, narrow track and high grip as in the wasteland-buggy mod.
        let mut spec = highwayman_spec([0.0, 0.0, 65.0]);
        spec.mass = 920.0;
        spec.half_extents = [42.0, 84.0, 14.0];
        spec.com_offset = [0.0, 0.0, -10.0];
        spec.wheels = buggy_wheels();
        for wheel in &mut spec.wheels {
            wheel.mount[2] = -18.0;
            wheel.travel = 26.0;
            wheel.stiffness = 38_000.0;
            wheel.damping = 4_200.0;
            wheel.driven = true;
            wheel.grip = 2.2;
        }
        spec.tuning = VehicleTuning {
            engine_force: 36_000.0,
            brake_force: 28_000.0,
            max_speed_units: 1600.0,
            anti_roll: 5200.0,
            linear_drag: 0.12,
            angular_drag: 1.8,
            ..Default::default()
        };
        for steer in [1.0, -1.0] {
            let mut w = test_track(TRACK_EXTENT, None);
            let vid = VEHICLE_PHYS_ID_BASE + 77;
            w.add_vehicle(vid, spec.clone()).unwrap();
            let (roll, tilt, end) = hard_turn(w, vid, 20.0, steer);
            eprintln!("buggy max roll {roll:.1}, max tilt {tilt:.1}, end tilt {end:.1}");
            assert!(roll < 15.0 && end < 20.0);
        }
    }

    #[test]
    fn full_lock_at_20_mps_on_flat_ground_leans_but_does_not_roll() {
        for steer in [1.0_f32, -1.0] {
            let mut w = test_track(TRACK_EXTENT, None);
            let vid = VEHICLE_PHYS_ID_BASE + 71;
            w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
            let (roll, tilt, end) = hard_turn(w, vid, 20.0, steer);
            eprintln!("flat full lock {steer}: max roll {roll:.1}, max tilt {tilt:.1}, end tilt {end:.1}");
            assert!(roll < 15.0, "a hard turn must not roll the car past 15 deg: {roll:.1}");
            assert!(end < 20.0, "the car must end on its wheels: tilt {end:.1}");
        }
    }

    #[test]
    fn full_lock_at_20_mps_on_a_10_deg_side_slope_stays_upright() {
        // Ground tilted 10 deg about the y axis (rising toward +x); the car drives along +y,
        // across the slope, then turns hard uphill and downhill.
        for steer in [1.0_f32, -1.0] {
            let mut w = PhysWorld::new(PhysParams::default());
            let (s, c) = 10.0_f32.to_radians().sin_cos();
            let floor = static_box([TRACK_EXTENT, TRACK_EXTENT, 20.0], layers::GROUND);
            w.add_ref(
                &RefPose {
                    form_id: 1,
                    position: [0.0, 0.0, -20.0],
                    rotation: [c, 0.0, s, 0.0, 1.0, 0.0, -s, 0.0, c],
                    scale: 1.0,
                },
                &[floor],
            );
            w.update_queries();
            let vid = VEHICLE_PHYS_ID_BASE + 72;
            w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 40.0])).expect("spawn highwayman");
            let (roll, tilt, end) = hard_turn(w, vid, 20.0, steer);
            eprintln!("side slope full lock {steer}: max roll {roll:.1}, max tilt {tilt:.1}, end tilt {end:.1}");
            assert!(tilt < 35.0, "the car must stay upright on a 10 deg side slope: tilt {tilt:.1}");
            assert!(end < 25.0, "the car must end on its wheels: tilt {end:.1}");
        }
    }

    #[test]
    fn one_side_riding_up_a_curb_lifts_a_little_but_does_not_flip() {
        // A 16-unit (23 cm) kerb under the right-hand wheels only, met head on at 15 m/s.
        let mut w = flat_ground_world();
        let curb = static_box([200.0, 400.0, 8.0], layers::STATIC);
        w.add_ref(
            &RefPose {
                form_id: 907,
                position: [250.0, 900.0, 8.0],
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                scale: 1.0,
            },
            &[curb],
        );
        w.update_queries();
        let vid = VEHICLE_PHYS_ID_BASE + 73;
        w.add_vehicle(vid, highwayman_spec([0.0, -600.0, 8.0])).expect("spawn highwayman");
        assert!(w.set_vehicle_occupants(vid, [0x14]));
        for _ in 0..90 {
            w.step();
        }
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
        let mut max_tilt = 0.0_f32;
        for _ in 0..240 {
            w.step();
            let st = w.vehicle_state(vid).expect("car");
            max_tilt = max_tilt.max(roll_and_tilt_deg(&st).1);
            if speed_mps(&st) > 15.0 {
                assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 0.2, ..Default::default() }));
            }
        }
        let end = w.vehicle_state(vid).expect("car");
        let (_, end_tilt) = roll_and_tilt_deg(&end);
        eprintln!("curb: max tilt {max_tilt:.1}, end tilt {end_tilt:.1}, end y {:.0}", end.pos[1]);
        assert!(max_tilt < 25.0, "a kerb under one side must not flip the car: tilt {max_tilt:.1}");
        assert!(end_tilt < 20.0, "the car must end on its wheels: tilt {end_tilt:.1}");
    }

    #[test]
    fn straight_line_acceleration_still_reaches_highway_speed() {
        let mut w = flat_ground_world();
        let vid = VEHICLE_PHYS_ID_BASE + 74;
        w.add_vehicle(vid, highwayman_spec([0.0, 0.0, 8.0])).expect("spawn highwayman");
        assert!(w.set_vehicle_occupants(vid, [0x14]));
        for _ in 0..90 {
            w.step();
        }
        assert!(w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() }));
        for _ in 0..270 {
            w.step();
        }
        let st = w.vehicle_state(vid).expect("car");
        let (_, tilt) = roll_and_tilt_deg(&st);
        eprintln!("4.5 s full throttle: {:.2} m/s, tilt {tilt:.1}", speed_mps(&st));
        assert!(speed_mps(&st) > 20.0, "full throttle must still reach highway speed: {:.2}", speed_mps(&st));
    }

    /// A main battle tank: 36 t on eight track samples, ground-origin model, 70 units per metre.
    fn tank_spec(position: [f32; 3]) -> VehicleSpawnSpec {
        let mut wheels = Vec::new();
        for y in [2.08_f32, 0.70, -0.70, -2.08] {
            for x in [-1.33_f32, 1.33] {
                wheels.push(WheelSpec {
                    mount: [x * 70.0, y * 70.0, (0.405 + 0.32 - 0.12) * 70.0],
                    radius: 0.405 * 70.0,
                    travel: 0.32 * 70.0,
                    stiffness: 367_875.0,
                    damping: 46_000.0,
                    steerable: false,
                    driven: true,
                    max_steer_rad: 0.0,
                    grip: 1.24,
                });
            }
        }
        VehicleSpawnSpec {
            drive_kind: DriveKind::Tracked,
            mass: 36_000.0,
            half_extents: [109.0, 208.0, 39.0],
            com_offset: [0.0, 0.0, 0.92 * 70.0],
            wheels,
            tuning: VehicleTuning {
                engine_force: 235_000.0,
                brake_force: 375_000.0,
                max_speed_units: 980.0,
                anti_roll: 0.0,
                linear_drag: 0.04,
                angular_drag: 0.65,
                ..VehicleTuning::default()
            },
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
        }
    }

    /// An eight-wheeled carrier: 25 t, every wheel driven, the first two axles steer.
    fn carrier_spec(position: [f32; 3]) -> VehicleSpawnSpec {
        let mut wheels = Vec::new();
        for (y, steer) in [(2.332_f32, 0.49_f32), (0.7604, 0.32), (-1.24345, 0.0), (-2.81275, 0.0)] {
            for x in [-1.255_f32, 1.255] {
                wheels.push(WheelSpec {
                    mount: [x * 70.0, y * 70.0, (0.65105 + 0.46 - 0.18) * 70.0],
                    radius: 0.66685 * 70.0,
                    travel: 0.46 * 70.0,
                    stiffness: 196_000.0 / 1.15,
                    damping: 24_860.0 / 1.13,
                    steerable: steer > 0.0,
                    driven: true,
                    max_steer_rad: steer,
                    grip: 1.28,
                });
            }
        }
        VehicleSpawnSpec {
            drive_kind: DriveKind::Wheeled,
            mass: 25_000.0,
            half_extents: [1.48 * 70.0, 3.91 * 70.0, 0.98 * 70.0],
            com_offset: [0.0, -0.24 * 70.0, 1.48 * 70.0],
            wheels,
            tuning: VehicleTuning {
                engine_force: 140_000.0,
                brake_force: 230_000.0,
                max_speed_units: 27.0 * 70.0,
                anti_roll: 64_000.0,
                linear_drag: 0.025,
                angular_drag: 1.05,
                ..VehicleTuning::default()
            },
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
        }
    }

    fn heavy_on_ramp(mut spec: VehicleSpawnSpec, deg: f32, vid: u32) -> PhysWorld {
        let mut w = flat_ground_world();
        add_ramp(&mut w, 906, -600.0, deg);
        let half = (deg * 0.5).to_radians();
        spec.position = [0.0, 0.0, 600.0 * deg.to_radians().tan() + 10.0];
        spec.rotation = [half.sin(), 0.0, 0.0, half.cos()];
        w.add_vehicle(vid, spec).expect("spawn heavy vehicle");
        w
    }

    #[test]
    fn heavy_vehicles_rest_level_and_still() {
        for (name, spec) in [("tank", tank_spec([0.0, 0.0, 30.0])), ("carrier", carrier_spec([0.0, 0.0, 30.0]))] {
            let vid = VEHICLE_PHYS_ID_BASE + 80;
            let mut w = flat_ground_world();
            w.add_vehicle(vid, spec).expect("spawn");
            for _ in 0..240 { w.step(); }
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for _ in 0..240 {
                w.step();
                let z = w.vehicle_state(vid).unwrap().pos[2];
                lo = lo.min(z);
                hi = hi.max(z);
            }
            let st = w.vehicle_state(vid).unwrap();
            let (_, tilt) = roll_and_tilt_deg(&st);
            eprintln!("{name}: z {lo:.2}..{hi:.2}, tilt {tilt:.2}, travel {:?}", st.wheels.iter().map(|w| w.travel.round()).collect::<Vec<_>>());
            assert!(st.wheels.iter().all(|w| w.grounded), "{name} must stand on every contact");
            assert!(lo.abs() < 6.0, "{name} model origin must rest at the ground: {lo:.2}");
            assert!(hi - lo < 0.2, "{name} must not jitter: {:.3}", hi - lo);
            assert!(tilt < 1.5, "{name} must stand level: {tilt:.2}");
        }
    }

    #[test]
    fn heavy_vehicles_drive_turn_and_stop() {
        for (name, spec, top) in [("tank", tank_spec([0.0, 0.0, 10.0]), 11.0), ("carrier", carrier_spec([0.0, 0.0, 10.0]), 12.0)] {
            let vid = VEHICLE_PHYS_ID_BASE + 81;
            let mut w = test_track(150_000.0, None);
            w.add_vehicle(vid, spec).expect("spawn");
            assert!(w.set_vehicle_occupants(vid, [0x14]));
            for _ in 0..90 { w.step(); }
            w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
            for _ in 0..300 { w.step(); }
            let fast = w.vehicle_state(vid).unwrap();
            w.set_vehicle_controls(vid, VehicleControls { throttle: 0.6, steer: 1.0, ..Default::default() });
            let mut worst = 0.0_f32;
            for _ in 0..120 { w.step(); worst = worst.max(roll_and_tilt_deg(&w.vehicle_state(vid).unwrap()).1); }
            let turned = (quat_yaw(w.vehicle_state(vid).unwrap().rot) - quat_yaw(fast.rot)).to_degrees();
            w.set_vehicle_controls(vid, VehicleControls { brake: 1.0, ..Default::default() });
            for _ in 0..240 { w.step(); }
            let end = w.vehicle_state(vid).unwrap();
            eprintln!("{name}: {:.1} m/s after 5 s, turned {turned:.0} deg in 2 s, worst tilt {worst:.1}, stopped at {:.2} m/s", speed_mps(&fast), speed_mps(&end));
            assert!(fast.pos[1] > 0.0 && speed_mps(&fast) > top, "{name} too slow: {:.1}", speed_mps(&fast));
            assert!(turned < -20.0, "{name} must turn right: {turned:.0}");
            assert!(worst < 15.0, "{name} must stay on its feet: {worst:.1}");
            assert!(speed_mps(&end) < 0.2, "{name} must stop: {:.2}", speed_mps(&end));
        }
    }

    #[test]
    fn tank_turns_on_the_spot_and_reverses() {
        let vid = VEHICLE_PHYS_ID_BASE + 82;
        let mut w = flat_ground_world();
        w.add_vehicle(vid, tank_spec([0.0, 0.0, 10.0])).expect("spawn");
        assert!(w.set_vehicle_occupants(vid, [0x14]));
        for _ in 0..90 { w.step(); }
        w.set_vehicle_controls(vid, VehicleControls { steer: 1.0, ..Default::default() });
        for _ in 0..120 { w.step(); }
        let st = w.vehicle_state(vid).unwrap();
        let yaw = quat_yaw(st.rot).to_degrees();
        let moved = st.pos[0].hypot(st.pos[1]);
        eprintln!("pivot: {yaw:.0} deg in 2 s, centre moved {moved:.1}");
        assert!(yaw < -30.0, "the hull must swing right: {yaw:.0}");
        assert!(moved < 40.0, "it must stay on the spot: {moved:.1}");
        w.set_vehicle_controls(vid, VehicleControls::default());
        for _ in 0..90 { w.step(); }
        assert!(w.vehicle_state(vid).unwrap().angular_vel[2].abs() < 0.05, "letting go must stop the turn");
        let before = w.vehicle_state(vid).unwrap().pos;
        w.set_vehicle_controls(vid, VehicleControls { throttle: -0.72, ..Default::default() });
        for _ in 0..180 { w.step(); }
        let back = w.vehicle_state(vid).unwrap().pos;
        assert!((back[0] - before[0]).hypot(back[1] - before[1]) > 200.0, "it must reverse");
    }

    #[test]
    fn heavy_vehicles_hold_and_climb_a_slope() {
        for deg in [10.0_f32, 20.0] {
            for (name, spec) in [("tank", tank_spec([0.0; 3])), ("carrier", carrier_spec([0.0; 3]))] {
                for occupied in [false, true] {
                    let vid = VEHICLE_PHYS_ID_BASE + 83;
                    let mut w = heavy_on_ramp(spec.clone(), deg, vid);
                    if occupied { assert!(w.set_vehicle_occupants(vid, [0x14])); }
                    for _ in 0..120 { w.step(); }
                    let start = w.vehicle_state(vid).unwrap();
                    for _ in 0..300 { w.step(); }
                    let held = w.vehicle_state(vid).unwrap();
                    let rolled = held.pos[1] - start.pos[1];
                    eprintln!("{name} {deg} deg occupied {occupied}: rolled {rolled:.1}");
                    assert!(rolled.abs() < 15.0, "{name} must hold on {deg} deg: {rolled:.1}");
                    if occupied {
                        w.set_vehicle_controls(vid, VehicleControls { throttle: 1.0, ..Default::default() });
                        for _ in 0..90 { w.step(); }
                        let end = w.vehicle_state(vid).unwrap();
                        let climbed = end.pos[1] - held.pos[1];
                        eprintln!("{name} {deg} deg climbed {climbed:.1}");
                        assert!(climbed > 80.0, "{name} must climb {deg} deg: {climbed:.1}");
                    }
                }
            }
        }
    }
}
