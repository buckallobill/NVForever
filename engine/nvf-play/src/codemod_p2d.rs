//! Live engine bridge for Code Mods 0.2 Phase 2D (`vehicles` / `vehicles.control`).
//!
//! Connects `fnv_codemod::Host` to `fnv_phys::PhysWorld` rigid-body vehicles,
//! reciprocal seat occupancy (`PlayerSeat` + NPC seating + `character_spot` safe dismount),
//! persistent vehicle trunk containers (`OpenContainer`), `events-v02::vehicle-impact`
//! dispatch, and bounded `.nvfsave` `codemod_vehicles_v1` persistence.

use bevy::prelude::*;
use fnv_codemod::phase2d::{ObjectStreamed, ObjectTarget, ParkedObject};
use fnv_save::{SavedObject, SavedObjectSpace};
mod worlds;
mod traffic;
pub use traffic::RoadActor;
use crate::phys::away::Instance;
mod persistence;
mod mesh_mounts;
pub(crate) mod doors;
mod objects;
mod ride_use;
use objects::Adapter;
use fnv_codemod::phase2d::{ObjectBackend, ObjectSpec, StreamAction};
mod attachments;
pub mod rig_box;
mod rig_collision;
mod moving;
mod walkers;
pub use walkers::LocalPose as WalkerSample;
mod part_draw;
mod surfaces;
pub use surfaces::SurfaceBridge;
mod throws;
pub use throws::{Throw, ThrowLane};
pub(crate) use attachments::dry_spot;
pub use attachments::{AttachmentFrame, AttachmentPose};
use fnv_codemod::phase2d::{AttachmentEvent, AttachmentExit};
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase2b::EventV02;
use fnv_codemod::phase2d::{
    AiDriveSpec, DriveKind, ModelTransform, Phase2dAction, Phase2dCommand, Phase2dHost,
    VehicleControls, VehicleJointKind, VehicleJointSpec, VehicleJointTarget, VehicleProp,
    VehicleSpec, VehicleState, VehicleUsePrompt, WheelState,
    CODEMOD_VEHICLE_TRUNK_FORM_BASE, CODEMOD_VEHICLE_TRUNK_FORM_END, MAX_VEHICLE_DEFS_PER_MOD,
};
use fnv_codemod::ScopeEvent;
use fnv_phys::{
    DriveKind as PhysDriveKind, VehicleAiDrive as PhysVehicleAiDrive,
    VehicleControls as PhysVehicleControls, VehicleJointKind as PhysVehicleJointKind,
    VehicleJointSpec as PhysVehicleJointSpec, VehicleJointTarget as PhysVehicleJointTarget,
    VehicleSpawnSpec, VehicleTuning as PhysVehicleTuning, WheelSpec as PhysWheelSpec,
    VEHICLE_PHYS_ID_BASE,
};
use crate::coop_vehicle_seats::{PartsWire, VehicleParts, WheelMotion};
use crate::vehicle_damage::{Dent, DentLimits, VehicleDamage};
use fnv_save::{CodemodVehiclesSection, SavedCodemodVehicle, SavedVehicleDent, SavedVehicleTrunkItem};
use fnv_sim::forms::{BaseData, BaseForm};
use fnv_sim::FormId;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

const PLAYER_REF: u32 = 0x14;
const MAX_PHYS_SLOTS: u32 = 0x0FFF;
const MAX_PENDING_MOUNTS: usize = 64;
const MAX_PENDING_DISMOUNTS: usize = 64;
const MAX_PENDING_TRUNK_OPENS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartTransform {
    pub local_pos: [f32; 3],
    pub local_rot: [f32; 4],
    pub local_scale: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuestSeatRequest {
    Enter {
        token: HandleToken,
        preferred_seat: u32,
    },
    Leave {
        token: HandleToken,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatSnapshot {
    pub index: usize,
    pub role: fnv_codemod::phase2d::SeatRole,
    pub local_pos: [f32; 3],
    pub exit_offset: [f32; 3],
    pub occupant: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct VehicleSeatSnapshot {
    pub token: HandleToken,
    pub mod_id: String,
    pub vehicle_key: String,
    pub asset: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub linear_vel: [f32; 3],
    pub speed_kmh: f32,
    pub seats: Vec<SeatSnapshot>,
    /// The name the mod gave the vehicle (`define-vehicle`'s `name`).
    pub name: String,
    /// Chassis half extents, vehicle-local game units (`+Y` forward).
    pub half_extents: [f32; 3],
    /// Whether the vehicle has a trunk to open.
    pub has_trunk: bool,
    /// A guest can open the trunk while the host has no body to drive.
    pub parked: bool,
    /// What the `[E]` prompt offers on it (`vehicles.set-use-prompt`).
    pub use_prompt: VehicleUsePrompt,
    pub seat_motions: SeatMotions,
    pub seat_exits: SeatExits,
    pub seat_moves: SeatMoves,
}

/// How a mod has bodies get into (`true`) and out of each seat (`vehicles.set-seat-motion`).
pub type SeatMotions = Arc<BTreeMap<(u8, bool), Arc<fnv_codemod::phase2d::SeatMotion>>>;

/// Where a mod has bodies get out of each seat, in the order tried (`vehicles.set-seat-exits`).
pub type SeatExits = Arc<BTreeMap<u8, Arc<Vec<fnv_codemod::phase2d::SeatExit>>>>;

/// How often a mod has put each seat somewhere else at one stroke (`vehicles.set-passenger-pose`).
pub type SeatMoves = Arc<BTreeMap<u8, u32>>;

/// A seat set at least this far from where it was (game units) has moved, not followed.
const SEAT_MOVE: f32 = 21.0;

#[derive(Clone, Debug)]
pub struct VehicleRenderItem {
    pub token: HandleToken,
    /// Host identity, also for a locally rebound car or a guest proxy.
    pub net: u64,
    /// The vehicle's body in `PhysState` (to tie its VATS box to it).
    pub phys_id: u32,
    pub mod_id: String,
    pub vehicle_key: String,
    pub asset: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub linear_vel: [f32; 3],
    /// Ground speed of the left and right track in units a second; `None` for other drives.
    pub track_speeds: Option<[f32; 2]>,
    pub part_transforms: BTreeMap<String, PartTransform>,
    /// How the driver's hands hold it, where its mod says (`vehicles.set-grips`).
    pub grips: Option<fnv_codemod::phase2d::GripHold>,
    pub props: Arc<BTreeMap<HandleToken, VehicleProp>>,
    pub driver_is_player: bool,
    pub has_driver: bool,
    pub braking: bool,
    pub reversing: bool,
    pub bobble_asset: Option<String>,
    pub bobble_marker: Option<String>,
    pub armor_tier: u8,
    pub storage_tier: u8,
    pub paint: Option<crate::vehicle_custom::VehiclePaintSpec>,
    /// The model's scale and facing as its mod set them (`vehicles.set-model-transform`).
    pub model: ModelTransform,
}

#[derive(Clone, Debug)]
struct Pivot {
    pitch: bool,
    angle: f32,
    lower: f32,
    upper: f32,
    target: f32,
    rate: f32,
}

impl Pivot {
    fn advance(&mut self, dt: f32) -> PartTransform {
        let step = self.rate * dt;
        let mut delta = self.target - self.angle;
        let wrap = self.upper - self.lower >= std::f32::consts::TAU;
        if wrap {
            delta = delta.sin().atan2(delta.cos());
        }
        self.angle += delta.clamp(-step, step);
        if wrap {
            self.angle = self.lower + (self.angle - self.lower).rem_euclid(std::f32::consts::TAU);
        }
        self.angle = self.angle.clamp(self.lower, self.upper);
        let q = if self.pitch { Quat::from_rotation_x(self.angle) } else { Quat::from_rotation_z(self.angle) };
        PartTransform { local_pos: [0.; 3], local_rot: q.to_array(), local_scale: [1.; 3] }
    }
}

#[test]
fn pivot_rate_limits_and_wrap() {
    let mut p = Pivot { pitch: true, angle: 0., lower: -0.1, upper: 0.4, target: 0.4, rate: 1. };
    p.advance(0.1);
    assert_eq!(p.angle, 0.1);
    p.advance(1.);
    assert_eq!(p.angle, 0.4);
    p.lower = -std::f32::consts::PI;
    p.upper = -p.lower;
    p.angle = 3.1;
    p.target = -3.1;
    p.advance(0.1);
    assert!((p.angle + 3.1).abs() < 0.001);
}

/// A co-op guest's: a part the host turns, on its way from one of the host's records to the
/// next, and what the guest's own copy had there.
#[derive(Clone, Debug)]
struct RemotePivot {
    original: Option<PartTransform>,
    shown: Quat,
    target: Quat,
    remaining: f32,
}

impl RemotePivot {
    fn part(&self) -> PartTransform {
        PartTransform { local_pos: [0.; 3], local_rot: self.shown.to_array(), local_scale: [1.; 3] }
    }

    fn angle(&self) -> f32 {
        // Pivot::advance uses only X (pitch) or Z (yaw). q and -q mean the same turn.
        let q = self.shown;
        let s = if q.x.abs() > q.z.abs() { q.x } else { q.z };
        (2. * s * q.w).atan2(q.w * q.w - s * s)
    }
}

#[derive(Clone, Debug)]
struct LiveVehicle {
    remote_riders: BTreeMap<u8, u32>,
    pivots: Option<BTreeMap<String, Pivot>>,
    remote_pivots: BTreeMap<String, RemotePivot>,
    power_limit: f32,
    object: Option<SavedObject>,
    parked: bool,
    host_object: Option<(String, Option<String>)>,
    owner: OwnerScope,
    token: HandleToken,
    phys_id: u32,
    trunk_base: Option<u32>,
    trunk_id: Option<u32>,
    trunk_world: Option<u64>,
    vehicle_key: String,
    spec: VehicleSpec,
    // Rest triangles of glass only, in vehicle axes. Never collision geometry.
    glass: Arc<[[Vec3; 3]]>,
    body: Option<Instance>,
    // Session-only origin for a car without a saved object.
    origin: Option<u32>,
    away: Option<Instance>,
    crossing: Option<worlds::Move>,
    /// Made from a car in the save, which holds its place, paint and tuning.
    claimed_save: bool,
    trunk_initialized: bool,
    restored_trunk_items: Vec<SavedVehicleTrunkItem>,
    /// Of an opened trunk: what a mod that is off defined, kept for the save.
    trunk_aside: Vec<SavedVehicleTrunkItem>,
    controls: VehicleControls,
    remote_controls: Option<VehicleControls>,
    remote_age: f32,
    contact: Option<(u64, f32, f32)>,
    remote_pose_override: Option<([f32; 3], [f32; 4], f32)>,
    /// A pose a mod set that the physics body has yet to take.
    teleport: Option<([f32; 3], [f32; 4])>,
    ai_drive: Option<AiDriveSpec>,
    ai_drive_dirty: bool,
    pending_forces: Vec<([f32; 3], [f32; 3])>,
    pending_torques: Vec<[f32; 3]>,
    seats: Vec<Option<u32>>,
    seat_motions: SeatMotions,
    seat_exits: SeatExits,
    seat_moves: SeatMoves,
    grips: Option<fnv_codemod::phase2d::GripHold>,
    part_transforms: BTreeMap<String, PartTransform>,
    /// The last writes of the parts a mod writes, for drawing them between movement ticks.
    part_tracks: BTreeMap<String, crate::tick_interp::TickTrack<PartTransform>>,
    props: Arc<BTreeMap<HandleToken, VehicleProp>>,
    // Authoritative chassis pose before render interpolation, tied to its solver.
    solved: Option<SolvedCar>,
    last_state: VehicleState,
    /// How fast each wheel turns, radians a second.
    wheel_speeds: Vec<f32>,
    /// Co-op guest: the steering the host sent, -1 to 1.
    remote_steer: f32,
    last_gear: i8,
    pass_through: Vec<u32>,
    vehicle_owner: crate::vehicle_custom::VehicleOwner,
    engine_stage: u8,
    armor_tier: u8,
    storage_tier: u8,
    tuning_dirty: bool,
    bobble_asset: Option<String>,
    bobble_marker: Option<String>,
    /// What the `[E]` prompt offers on it; the mod sets it (`vehicles.set-use-prompt`).
    use_prompt: VehicleUsePrompt,
    paint: Option<crate::vehicle_custom::VehiclePaintSpec>,
    /// Dents from hard impacts, kept until a mechanic repairs them (host-authoritative).
    damage: VehicleDamage,
    /// How deep and wide new dents get (`vehicles.set-dent-limits`; engine default until the
    /// mod sets them).
    dent_limits: DentLimits,
    /// Co-op guest: the host's vehicle this one stands for (its handle token there). A
    /// guest draws, seats and collides with bound vehicles only; one of its own mod's
    /// vehicles the host has no counterpart for stays hidden and unsimulated.
    coop_net: Option<u64>,
    /// A guest follows the host's space even before a mod adopts the proxy.
    coop_space: Option<SavedObjectSpace>,
    local_drive: Option<(f32, crate::vehicle_custom::VehicleOwner)>,
    /// Co-op guest: made by the engine for a host vehicle the guest's own mod did not
    /// spawn (no mod holds its token); gone when the host's is, or when co-op ends.
    coop_proxy: bool,
}

/// First handle token of the engine's co-op proxies ([`LiveVehicle::coop_proxy`]), far
/// above any token a mod's handle table hands out.
const COOP_PROXY_TOKEN_BASE: u64 = 1 << 62;

/// A host vehicle as co-op carries it to the guests (`crate::coop_vehicles`): which it is
/// (`net`, the host's handle token; the mod and key that define it), where, and how it looks.
#[derive(Clone, Debug, PartialEq)]
pub struct CoopVehicle {
    pub pivots: Vec<(String, [f32; 4])>,
    pub power_limit: f32,
    pub object: Option<(String, Option<String>)>,
    pub space: Option<SavedObjectSpace>,
    pub parked: bool,
    pub net: u64,
    pub mod_id: String,
    pub vehicle_key: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub owner: crate::vehicle_custom::VehicleOwner,
    pub engine_stage: u8,
    pub armor_tier: u8,
    pub storage_tier: u8,
    pub bobble_asset: Option<String>,
    pub bobble_marker: Option<String>,
    pub paint: Option<crate::vehicle_custom::VehiclePaintSpec>,
}

impl CoopVehicle {
    /// Moving vehicles have a pose stream. A parked one's record is its only pose.
    pub fn same_look(&self, other: &CoopVehicle) -> bool {
        if self.parked {
            return self == other;
        }
        CoopVehicle { pos: other.pos, rot: other.rot, ..self.clone() } == *other
    }
}

/// What a vehicle's owner has done to it: who owns it, its upgrade tiers and its dashboard
/// bobblehead. Paint is separate ([`Phase2dBridge::set_vehicle_paint`]).
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleCustomization {
    pub owner: crate::vehicle_custom::VehicleOwner,
    pub engine_stage: u8,
    pub armor_tier: u8,
    pub storage_tier: u8,
    pub bobble_asset: Option<String>,
    pub bobble_marker: Option<String>,
}

/// What a co-op guest did with a host vehicle ([`Phase2dBridge::coop_apply_host_vehicle`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoopBind {
    /// Not a guest: nothing.
    NotGuest,
    /// Already bound: its look updated.
    Updated,
    /// The guest's own mod's copy now stands for it.
    Bound(HandleToken),
    /// The engine made a proxy for it.
    Proxy(HandleToken),
    /// The guest has no definition of it (its mod is missing or older): not shown.
    NoDefinition,
}

// A guest proxy receives pose and speed magnitude, not signed wheel telemetry.
// Resolve an opposing pedal against host motion before the gearbox sees it.
fn wheel_pedals(mut input: VehicleControls, forward_units: f32) -> VehicleControls {
    // Ignore stationary jitter within 0.05 m/s.
    if (forward_units > 3.5 && input.throttle < 0.0)
        || (forward_units < -3.5 && input.throttle > 0.0)
    {
        input.brake = input.brake.max(input.throttle.abs());
        input.throttle = 0.0;
    }
    input
}

fn rear_signals(occupied: bool, pedals: VehicleControls, gear: i8) -> (bool, bool) {
    (
        occupied && (pedals.brake > 0.0 || pedals.handbrake),
        occupied && gear < 0,
    )
}

#[test]
fn vehicle_rear_signals_follow_pedals_and_engaged_gear() {
    let idle = VehicleControls::default();
    let back = VehicleControls { throttle: -0.72, ..idle };
    let hand = VehicleControls { handbrake: true, ..idle };
    let foot = VehicleControls { brake: 0.03, ..idle };
    // Coasting and in-gear engine braking, including the last roll to rest.
    for (speed, gear) in [(700., 4), (420., 2), (0., 1), (0., 0)] {
        assert_eq!(rear_signals(true, wheel_pedals(idle, speed), gear), (false, false));
    }
    for speed in [700., 35., 4.] {
        let stopping = wheel_pedals(back, speed);
        assert_eq!(stopping.throttle, 0.);
        assert_eq!(rear_signals(true, stopping, 1), (true, false));
    }
    assert_eq!(rear_signals(true, foot, 1), (true, false));
    assert_eq!(rear_signals(true, hand, 1), (true, false));
    assert_eq!(rear_signals(true, wheel_pedals(back, 0.), 1), (false, false));
    assert_eq!(rear_signals(true, back, -1), (false, true));
    assert_eq!(rear_signals(true, idle, -1), (false, true));
    assert_eq!(rear_signals(true, hand, -1), (true, true));
    assert_eq!(rear_signals(false, hand, -1), (false, false));
}

#[derive(Clone, Copy, Debug)]
struct SolvedCar {
    owner: Instance,
    pos: [f32; 3],
    rot: [f32; 4],
}

impl LiveVehicle {
    fn solved_pose(&self) -> Option<SolvedCar> {
        self.solved.filter(|p| Some(p.owner) == self.body && self.teleport.is_none())
    }

    /// Off the ground, and its riders with it: every wheel is. A hover boat rides what is
    /// under it and never is; an aircraft without wheels is, a metre up.
    fn aloft(&self) -> bool {
        match self.spec.drive_kind {
            DriveKind::HoverBoat => false,
            DriveKind::VtolAircraft if self.last_state.wheels.is_empty() => self.last_state.altitude > 70.0,
            _ => !self.last_state.wheels.is_empty() && !self.last_state.wheels.iter().any(|w| w.grounded),
        }
    }

    fn local_driver(&self) -> bool {
        self.spec.seats.iter().zip(&self.seats).any(|(seat, actor)| {
            seat.role == fnv_codemod::phase2d::SeatRole::Driver && *actor == Some(PLAYER_REF)
        })
    }

    fn driving_controls(&self) -> VehicleControls {
        let controls = self.remote_controls.unwrap_or(self.controls);
        if self.spec.drive_kind != DriveKind::Wheeled {
            return controls;
        }
        let forward = Quat::from_array(self.last_state.rot) * Vec3::Y;
        wheel_pedals(controls, forward.dot(Vec3::from_array(self.last_state.linear_vel)))
    }

    /// The driver's steering, -1 to 1, positive right; 0 with nobody at the wheel.
    fn steering(&self, guest: bool) -> f32 {
        let driven = self.spec.seats.iter().zip(&self.seats)
            .any(|(seat, actor)| seat.role == fnv_codemod::phase2d::SeatRole::Driver && actor.is_some());
        match (driven, guest) {
            (false, _) => 0.0,
            (true, true) => self.remote_steer,
            (true, false) => self.driving_controls().steer,
        }
    }

    /// Ground speed of the left and right track, from the hull's motion.
    fn track_speeds(&self) -> Option<[f32; 2]> {
        if self.spec.drive_kind != DriveKind::Tracked {
            return None;
        }
        let state = &self.last_state;
        let inv = Quat::from_array(state.rot).conjugate();
        let velocity = inv * Vec3::from_array(state.linear_vel);
        let omega = inv * Vec3::from_array(state.angular_vel);
        let mut sum = [0.; 2];
        let mut count = [0u32; 2];
        for w in &self.spec.wheels {
            let side = usize::from(w.mount[0] > 0.);
            sum[side] += velocity.y + omega.z * (w.mount[0] - self.spec.com_offset[0]);
            count[side] += 1;
        }
        Some([sum[0] / count[0].max(1) as f32, sum[1] / count[1].max(1) as f32])
    }

    /// A vehicle as a spawn makes it, nothing restored.
    fn fresh(
        owner: OwnerScope,
        token: HandleToken,
        phys_id: u32,
        trunk_base: Option<u32>,
        vehicle_key: String,
        spec: VehicleSpec,
        (pos, rot): ([f32; 3], [f32; 4]),
    ) -> Self {
        let seat_count = spec.seats.len();
        let wheel_count = spec.wheels.len();
        LiveVehicle {
            object: None,
            parked: false,
            host_object: None,
            owner,
            token,
            phys_id,
            trunk_base,
            trunk_id: None,
            trunk_world: None,
            vehicle_key,
            spec,
            glass: Arc::default(),
            solved: None,
            body: None,
            origin: None,
            away: None,
            crossing: None,
            claimed_save: false,
            trunk_initialized: false,
            restored_trunk_items: Vec::new(),
            trunk_aside: Vec::new(),
            controls: VehicleControls::default(),
            remote_controls: None,
            remote_age: 0.0,
            contact: None,
            remote_pose_override: None,
            teleport: None,
            ai_drive: None,
            ai_drive_dirty: false,
            pending_forces: Vec::new(),
            power_limit: 1.0,
            pending_torques: Vec::new(),
            seats: vec![None; seat_count],
            seat_motions: SeatMotions::default(),
            seat_exits: SeatExits::default(),
            seat_moves: SeatMoves::default(),
            grips: None,
            remote_riders: BTreeMap::new(),
            pivots: None,
            remote_pivots: BTreeMap::new(),
            part_transforms: BTreeMap::new(),
            part_tracks: BTreeMap::new(),
            props: Arc::default(),
            last_state: VehicleState {
                pos,
                rot,
                wheels: vec![WheelState::default(); wheel_count],
                ..VehicleState::default()
            },
            wheel_speeds: Vec::new(),
            remote_steer: 0.0,
            last_gear: 1,
            pass_through: Vec::new(),
            vehicle_owner: crate::vehicle_custom::VehicleOwner::None,
            engine_stage: 0,
            armor_tier: 0,
            storage_tier: 0,
            tuning_dirty: false,
            bobble_asset: None,
            bobble_marker: None,
            use_prompt: VehicleUsePrompt::Default,
            paint: None,
            damage: VehicleDamage::default(),
            dent_limits: DentLimits::DEFAULT,
            coop_net: None,
            coop_space: None,
            local_drive: None,
            coop_proxy: false,
        }
    }

    /// A mod's explicit park takes the object out of play. Streaming only retires its body.
    fn shared(&self) -> bool {
        !self.parked || self.object.as_ref().is_some_and(|o| !o.held && o.space.is_some())
    }

    fn clear_remote_pivots(&mut self) {
        for (name, pivot) in std::mem::take(&mut self.remote_pivots) {
            if let Some(part) = pivot.original {
                self.part_transforms.insert(name, part);
            } else {
                self.part_transforms.remove(&name);
            }
        }
    }

    fn advance_remote_pivots(&mut self, dt: f32) {
        for (name, pivot) in &mut self.remote_pivots {
            if pivot.remaining <= 0. { continue; }
            let step = dt.clamp(0., pivot.remaining);
            pivot.shown = if step == pivot.remaining {
                pivot.target
            } else {
                pivot.shown.slerp(pivot.target, step / pivot.remaining).normalize()
            };
            pivot.remaining -= step;
            if let Some(part) = self.part_transforms.get_mut(name) {
                *part = pivot.part();
            }
        }
    }

    fn apply_host_look(&mut self, rec: &CoopVehicle) {
        // Stop at the host's final pose. A later repaint or periodic resend of a moving
        // vehicle must never rewind the guest's interpolated pose.
        if rec.parked || self.parked || self.coop_space != rec.space {
            self.clear_remote_pivots();
            self.remote_pose_override = None;
            self.last_state.pos = rec.pos;
            self.last_state.rot = rec.rot;
            self.last_state.linear_vel = [0.; 3];
            self.last_state.angular_vel = [0.; 3];
            self.last_state.speed_kmh = 0.;
        }
        if rec.parked {
            // Only empty vehicles park. There are no seat updates while parked.
            self.seats.fill(None);
        }
        self.coop_space = rec.space;
        self.parked = rec.parked;
        for (name, rot) in &rec.pivots {
            if self.part_transforms.len() >= 64 && !self.part_transforms.contains_key(name) {
                continue;
            }
            if self.remote_pivots.len() >= 16 && !self.remote_pivots.contains_key(name) {
                continue;
            }
            let target = Quat::from_array(*rot).normalize();
            let original = self.part_transforms.get(name).copied();
            // First sight snaps. Rebinds, resends and the empty half of a split record
            // must not restart a turn. Retarget from what is currently visible.
            let pivot = self.remote_pivots.entry(name.clone()).or_insert(RemotePivot {
                original, shown: target, target, remaining: 0.,
            });
            if pivot.target != target {
                pivot.target = target;
                pivot.remaining = crate::coop_vehicles::RECORD_EVERY;
            }
            self.part_transforms.insert(name.clone(), pivot.part());
        }
        self.power_limit = rec.power_limit;
        self.host_object.clone_from(&rec.object);
        let engine = rec.engine_stage.min(crate::vehicle_custom::ENGINE_STAGE_MAX);
        let armor = rec.armor_tier.min(crate::vehicle_custom::ARMOR_TIER_MAX);
        if self.engine_stage != engine || self.armor_tier != armor {
            self.engine_stage = engine;
            self.armor_tier = armor;
            self.tuning_dirty = true;
        }
        self.storage_tier = rec.storage_tier.min(crate::vehicle_custom::STORAGE_TIER_MAX);
        self.vehicle_owner = rec.owner;
        self.bobble_asset.clone_from(&rec.bobble_asset);
        self.bobble_marker.clone_from(&rec.bobble_marker);
        self.paint.clone_from(&rec.paint);
    }
}

#[derive(Clone, Debug)]
struct LiveVehicleJoint {
    owner: OwnerScope,
    token: HandleToken,
    spec: VehicleJointSpec,
    body: Option<Instance>,
    target_rest_length: f32,
    winch_dirty: bool,
}

struct PendingDismount {
    body: Option<Instance>,
    actor: u32,
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
    exit_offset: [f32; 3],
    exits: Option<Arc<Vec<fnv_codemod::phase2d::SeatExit>>>,
}

type NativeRideView = (bool, [f32; 3], [f32; 4]);

#[derive(Default)]
struct Phase2dState {
    attachments: attachments::Seats,
    rig_collision: rig_collision::Registry,
    /// The rigs only this machine's own player bumps into, on the host and on a guest.
    local_rig_collision: rig_collision::Registry,
    walking: Option<Box<moving::Space>>,
    walkers: walkers::Registry,
    native_view: Option<(u32, NativeRideView)>,
    remote_steps: BTreeMap<HandleToken, fnv_codemod::phase2d::RemoteRideStep>,
    mesh: mesh_mounts::Seats,
    doors: doors::State,
    crash_limits: BTreeMap<HandleToken, (OwnerScope, fnv_codemod::phase2d::CrashTolerance)>,
    ride_feel: BTreeMap<HandleToken, (OwnerScope, fnv_codemod::phase2d::RideFeel)>,
    /// Ride meshes whose Activate a mod answers, and the seat a mod asked for.
    uses: BTreeMap<HandleToken, ride_use::HeldUse>,
    /// Ride meshes whose mod set what Activate offers on them.
    ride_prompts: BTreeMap<HandleToken, (OwnerScope, fnv_codemod::phase2d::VehicleUsePrompt)>,
    ride_rises: BTreeMap<HandleToken, (OwnerScope, fnv_codemod::phase2d::RideRise)>,
    /// Mods' own ways onto and off their ride meshes.
    ride_motions: BTreeMap<HandleToken, (OwnerScope, SeatMotions)>,
    seat_player: Option<(HandleToken, Option<u8>)>,
    surfaces: fnv_codemod::surface::store::SurfaceStore,
    ride_power: BTreeMap<String, f32>,
    remote_ride_power: BTreeMap<String, f32>,
    ride: Option<fnv_codemod::phase2d::RideStateSnapshot>,
    ride_views: BTreeMap<OwnerScope, fnv_codemod::phase2d::RideViewDelta>,
    defs: BTreeMap<(String, String), VehicleSpec>,
    vehicles: BTreeMap<HandleToken, LiveVehicle>,
    joints: BTreeMap<HandleToken, LiveVehicleJoint>,
    phys_to_token: BTreeMap<u32, HandleToken>,
    pending_mount: Vec<(OwnerScope, HandleToken, u32, u32)>,
    pending_dismount: Vec<(OwnerScope, HandleToken, u32)>,
    pending_trunk_open: Vec<(OwnerScope, HandleToken)>,
    pending_despawn_phys: Vec<(Instance, HandleToken, u32)>,
    pending_despawn_joints: Vec<(Instance, HandleToken)>,
    hosting: bool,
    traffic: traffic::Traffic,
    pending_joint_broken_events: Vec<(Option<Instance>, EventV02)>,
    pending_cleanup_trunks: Vec<(u32, Option<u32>, Option<u64>)>,
    pending_dismount_actors: Vec<PendingDismount>,
    /// Taken by nvforever's `vehicle_passengers::throws`.
    pending_throws: Vec<(Option<Instance>, Throw)>,
    pending_npc_dismount_poses: Vec<(u32, [f32; 3])>,
    saved_vehicles: Vec<SavedCodemodVehicle>,
    /// A trunk could not be read as its vehicle was put among the saved ones: every save says so.
    lost_trunk: bool,
    body_props: Arc<BTreeMap<HandleToken, BodyProp>>,
    bindings: BTreeMap<HandleToken, objects::Binding>,
    transient_owners: BTreeMap<HandleToken, (OwnerScope, crate::vehicle_custom::VehicleOwner)>,
    pending_ref_owners: BTreeMap<HandleToken, u32>,
    guest_owners: BTreeMap<(String, String), crate::vehicle_custom::VehicleOwner>,
    backend: Option<Arc<dyn ObjectBackend>>,
    guest_data: BTreeMap<(String, String), String>,
    /// Co-op guest: this game's own objects as they were before the host's, for its saves.
    own_at_join: Option<persistence::OwnObjects>,
    /// Co-op guest: its own vehicles as they come back when it leaves.
    local_objects: BTreeMap<HandleToken, LiveVehicle>,
    /// Those a mod let go of meanwhile, on their way into `saved_vehicles` once their trunks
    /// are read ([`Phase2dBridge::keep_own_trunks`]).
    returning: Vec<LiveVehicle>,
    /// Co-op guest: where the host last had each of its mounts, and whether a player rides it
    /// in this guest's own place.
    guest_positions: BTreeMap<HandleToken, ([f32; 3], bool)>,
    /// Co-op guest: the objects its mods hold that are the host's. Any other is its own.
    guest_copies: std::collections::BTreeSet<HandleToken>,
    object_events: std::collections::VecDeque<(OwnerScope, ObjectStreamed)>,
    finished_handles: Vec<(OwnerScope, HandleToken)>,
    next_phys_offset: u32,
    next_trunk_offset: u32,
    holding_player_seat: bool,
    reset_car_worlds: bool,
    coop_guest_mode: bool,
    guest_seat_requests: Vec<GuestSeatRequest>,
    guest_driver_controls: Option<(HandleToken, VehicleControls)>,
    driver_menu: bool,
    /// Co-op guest: where a travel of their own put the player ([`Phase2dBridge::take_guest_travel`]).
    guest_travel: Option<([f32; 3], bool)>,
    /// The owner that defined each mod's vehicles, for the guest's co-op proxies.
    def_owners: BTreeMap<String, OwnerScope>,
    /// How each `(mod_id, vehicle_key)` model maps to game space, as its mod set it.
    model_transforms: BTreeMap<(String, String), ModelTransform>,
    /// What each `(mod_id, vehicle_key)` is struck as (`fnv_combat::fx::body_material`).
    hit_materials: BTreeMap<(String, String), u32>,
    /// What of each `(mod_id, vehicle_key)` weapon fire meets beside its chassis.
    shot_boxes: BTreeMap<(String, String), std::sync::Arc<[fnv_phys::ShotBox]>>,
    /// The mods that let a vehicle's hit take limbs off who it killed.
    hit_dismember: std::collections::BTreeSet<OwnerScope>,
    /// Co-op guest: the host vehicles (`coop_net`) whose trunk the local mod opened.
    guest_trunk_requests: Vec<u64>,
    /// Co-op guest: the host vehicles (`coop_net`) the local mod repaired.
    guest_repair_requests: Vec<u64>,
    next_proxy_token: u64,
}

fn reference_owner(who: crate::vehicle_custom::VehicleOwner) -> (Option<FormId>, Option<u8>) {
    use crate::vehicle_custom::VehicleOwner;
    match who {
        VehicleOwner::None => (None, None),
        VehicleOwner::Player => (Some(FormId::PLAYER_BASE), None),
        VehicleOwner::CoopPlayer(p) => (Some(FormId::PLAYER_BASE), Some(p)),
        VehicleOwner::Npc(n) | VehicleOwner::Faction(n) => (Some(FormId(n)), None),
    }
}

impl Phase2dState {
    // Physics consumes the last command before the next movement callback.
    // Release it here even if the mod sends nothing. A guest must also
    // replace its unsent sample and keep sending neutral while in the menu.
    fn set_driver_menu(&mut self, active: bool) {
        self.driver_menu = active;
        if active {
            self.guest_driver_controls = None;
            for v in self.vehicles.values_mut().filter(|v| v.local_driver()) {
                if self.coop_guest_mode {
                    self.guest_driver_controls = Some((v.token, VehicleControls::default()));
                } else if v.ai_drive.is_none() && v.remote_controls.is_none() {
                    v.controls = VehicleControls::default();
                }
            }
        }
    }

    fn alloc_phys_id(&mut self) -> u32 {
        for _ in 0..MAX_PHYS_SLOTS {
            let id = VEHICLE_PHYS_ID_BASE + (self.next_phys_offset % MAX_PHYS_SLOTS);
            self.next_phys_offset = self.next_phys_offset.wrapping_add(1);
            if !self.phys_to_token.contains_key(&id) {
                return id;
            }
        }
        VEHICLE_PHYS_ID_BASE
    }

    fn alloc_trunk_id(&mut self) -> u32 {
        let span = CODEMOD_VEHICLE_TRUNK_FORM_END - CODEMOD_VEHICLE_TRUNK_FORM_BASE;
        for _ in 0..span {
            let id = CODEMOD_VEHICLE_TRUNK_FORM_BASE + (self.next_trunk_offset % span);
            self.next_trunk_offset = self.next_trunk_offset.wrapping_add(1);
            if !self.vehicles.values().any(|v| v.trunk_base == Some(id))
                && !self.pending_cleanup_trunks.iter().any(|(base, _, _)| *base == id) {
                return id;
            }
        }
        CODEMOD_VEHICLE_TRUNK_FORM_BASE
    }

    fn alloc_proxy_token(&mut self) -> HandleToken {
        loop {
            let raw = COOP_PROXY_TOKEN_BASE.wrapping_add(self.next_proxy_token);
            self.next_proxy_token = self.next_proxy_token.wrapping_add(1);
            if let Some(token) = HandleToken::new(raw).filter(|t| !self.vehicles.contains_key(t)) {
                return token;
            }
        }
    }

    /// Streaming on the host does not hide a guest's copy in the vehicle's own space.
    fn hidden(&self, v: &LiveVehicle) -> bool {
        if self.coop_guest_mode {
            v.coop_net.is_none() || self.home_space(v).is_some_and(|home| self.doors.here != Some(home))
        } else {
            v.parked
        }
    }

    fn hit_material(&self, v: &LiveVehicle) -> Option<u32> {
        if self.hit_materials.is_empty() {
            return None;
        }
        self.hit_materials.get(&(v.owner.mod_id.to_string(), v.vehicle_key.clone())).copied()
    }

    fn shot_boxes(&self, v: &LiveVehicle) -> Option<std::sync::Arc<[fnv_phys::ShotBox]>> {
        if self.shot_boxes.is_empty() {
            return None;
        }
        self.shot_boxes.get(&(v.owner.mod_id.to_string(), v.vehicle_key.clone())).cloned()
    }

    /// The space a vehicle is simulated and drawn in: its registered door world,
    /// else the space the host sent or the saved object belongs to.
    fn home_space(&self, v: &LiveVehicle) -> Option<SavedObjectSpace> {
        let saved = if self.coop_guest_mode { v.coop_space } else { v.object.as_ref().and_then(|o| o.space) };
        self.doors.worlds.get(&v.token).map(|&w| SavedObjectSpace::Exterior(w)).or(saved)
            .or_else(|| (!self.coop_guest_mode).then_some(v.origin).flatten().map(SavedObjectSpace::Exterior))
    }

    fn retire_joint(&mut self, token: HandleToken, reason: Option<&str>) {
        let Some(j) = self.joints.remove(&token) else {
            return;
        };
        if let Some(id) = j.body {
            self.pending_despawn_joints.push((id, token));
        }
        if let Some(reason_str) = reason {
            self.pending_joint_broken_events.push((j.body, EventV02::VehicleJointBroken {
                owner_mod_id: Some(j.owner.mod_id.to_string()),
                handle_token: token.get(),
                vehicle_a_token: j.spec.vehicle_a.get(),
                reason: reason_str.to_owned(),
            }));
            self.finished_handles.push((j.owner, token));
        }
    }

    /// `token`, which cannot be drawn or has no room in the physics world, goes; its mod did
    /// not give it up, so it is saved with its cargo, and is there for the mod's next try.
    fn failed_vehicle(&mut self, token: HandleToken) {
        if !self.coop_guest_mode {
            if let Some(v) = self.vehicles.get(&token).filter(|v| !v.coop_proxy) {
                if v.trunk_initialized {
                    self.returning.push(v.clone());
                } else if v.claimed_save || v.object.is_some() || !v.restored_trunk_items.is_empty() {
                    self.saved_vehicles.push(objects::vehicle_snapshot(v, v.restored_trunk_items.clone()));
                }
            }
        }
        self.retire_vehicle(token);
    }

    fn retire_vehicle(&mut self, token: HandleToken) {
        self.traffic.fires.remove(&token);
        self.doors.remove(token);
        self.pending_throws.retain(|(_, r)| r.token != token);
        let coupled_joints: Vec<HandleToken> = self
            .joints
            .iter()
            .filter(|(_, j)| {
                j.spec.vehicle_a == token
                    || matches!(j.spec.target, VehicleJointTarget::Vehicle(b) if b == token)
            })
            .map(|(&jt, _)| jt)
            .collect();
        for jt in coupled_joints {
            self.retire_joint(jt, Some("endpoint-removed"));
        }
        let Some(v) = self.vehicles.remove(&token) else {
            return;
        };
        if let Some(own) = self.local_objects.remove(&token) {
            self.returning.push(own);
        }
        self.guest_copies.remove(&token);
        self.object_events.retain(|(_, e)| e.token != token);
        self.phys_to_token.remove(&v.phys_id);
        if let Some(id) = v.body {
            self.pending_despawn_phys.push((id, token, v.phys_id));
        }
        if let Some(base) = v.trunk_base {
            self.pending_cleanup_trunks.push((base, v.trunk_id, v.trunk_world));
        }
        for (idx, occ) in v.seats.iter().enumerate() {
            if let Some(actor) = occ {
                let exit = v
                    .spec
                    .seats
                    .get(idx)
                    .map(|s| s.exit_offset)
                    .unwrap_or([-90.0, 0.0, 24.0]);
                self.pending_dismount_actors.push(PendingDismount {
                    body: v.body,
                    actor: *actor,
                    veh_pos: v.last_state.pos,
                    veh_rot: v.last_state.rot,
                    exit_offset: exit,
                    exits: v.seat_exits.get(&(idx as u8)).cloned(),
                });
            }
        }
    }

    /// Dent `token`'s body from one physics impact (world point and outward normal, total
    /// impulse in N·s). `body_pose` is the physics body pose the contact was taken in (the
    /// drawn pose lags up to a step behind); `None` uses the last drawn pose. Guests never
    /// dent locally: the host's dents are synced to them.
    fn record_impact_dent(
        &mut self,
        token: HandleToken,
        total_impulse: f32,
        point: [f32; 3],
        normal: [f32; 3],
        body_pose: Option<([f32; 3], [f32; 4])>,
    ) -> bool {
        if self.coop_guest_mode {
            return false;
        }
        let Some(v) = self.vehicles.get_mut(&token) else {
            return false;
        };
        let mass = v.spec.mass
            * crate::vehicle_custom::armor_tier_stats(v.armor_tier).mass_mult;
        let (pos, rot) = body_pose.unwrap_or((v.last_state.pos, v.last_state.rot));
        let limits = v.dent_limits;
        let Some(dent) = crate::vehicle_damage::dent_from_impact(
            total_impulse,
            mass,
            point,
            normal,
            pos,
            rot,
            &limits,
        ) else {
            return false;
        };
        v.damage.add_dent(dent, &limits)
    }

    fn can_exit_mesh(&self, owner: &OwnerScope, token: HandleToken, actor: u32, generation: u32) -> bool {
        !self.coop_guest_mode && !self.doors.frozen(token) && !self.doors.rider_frozen(actor)
            && !self.mesh.pending.contains(&(actor, generation))
            && self.mesh.live.get(&actor).is_some_and(|(scope, m)| {
                scope == owner && m.token == token && m.generation == generation
            })
    }

    fn apply_command(&mut self, owner: OwnerScope, cmd: Phase2dCommand) {
        if self.doors.blocks(&cmd) { return; }
        match cmd {
            Phase2dCommand::SetOwner { token, kind, id, reference } => {
                if self.coop_guest_mode { return; }
                let who = crate::vehicle_custom::VehicleOwner::parse(&kind, id);
                if let Some(v) = self.vehicles.get_mut(&token) {
                    if v.owner == owner { v.vehicle_owner = who; }
                } else if let Some(b) = self.bindings.get_mut(&token) {
                    if b.owner == owner { b.gameplay_owner = who; }
                } else {
                    self.transient_owners.insert(token, (owner, who));
                    if let Some(alias) = reference { self.pending_ref_owners.insert(token, alias); }
                }
            }
            Phase2dCommand::ForceMeshExit { token, actor, generation } => {
                if self.can_exit_mesh(&owner, token, actor, generation) {
                    self.mesh.pending.insert((actor, generation));
                }
            }
            Phase2dCommand::AddRideView(delta) => {
                self.ride_views.insert(owner, delta);
            }
            Phase2dCommand::SetCrashTolerance { token, tolerance } => {
                info!("mod ride: crash tolerance token={} impact={:.0} angle={:.1} fall={:.0} flip={:.1}",
                    token.get(), tolerance.min_impact_speed, tolerance.head_on_angle,
                    tolerance.max_land_fall_speed, tolerance.flip_angle);
                self.crash_limits.insert(token, (owner, tolerance));
            }
            Phase2dCommand::SetRideFeel { token, feel } => {
                info!("mod ride: feel token={} {feel:?}", token.get());
                self.ride_feel.insert(token, (owner, feel));
            }
            Phase2dCommand::HoldUse { token, hold } => self.hold_use(owner, token, hold),
            Phase2dCommand::SeatPlayer { token, seat } => self.ask_seat(owner, token, seat),
            Phase2dCommand::SetRidePowerLimit { asset, limit } => {
                if !self.coop_guest_mode && (0.0..=1.0).contains(&limit)
                    && !asset.is_empty() && asset.len() <= 256
                {
                    if limit == 1.0 {
                        self.ride_power.remove(&asset);
                    } else if self.ride_power.len() < 64 || self.ride_power.contains_key(&asset) {
                        self.ride_power.insert(asset, limit);
                    }
                }
            }
            Phase2dCommand::SetPowerLimit { token, limit } => {
                if !self.coop_guest_mode && (0.0..=1.0).contains(&limit) {
                    if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                        v.power_limit = limit;
                    }
                }
            }
            Phase2dCommand::DoorPolicy {token,enabled,reach} => self.doors.configure(owner,token,enabled,reach),
            Phase2dCommand::Rider {token,actor,offset} => self.doors.rider(owner,token,actor,offset),
            Phase2dCommand::SetPassThrough { token, refs } => {
                let host = !self.coop_guest_mode;
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| host && v.owner == owner) {
                    v.pass_through = refs;
                }
            }
            Phase2dCommand::BindObject {token, persist_id, data, spec} => self.bind(owner, token, persist_id, data, spec),
            Phase2dCommand::SetObjectDefinition {persist_id, asset_path} => {
                if self.coop_guest_mode { return; }
                if let Some(b) = self.bindings.values_mut().find(|b| b.owner == owner && b.object.persist_id == persist_id) {
                    if let ObjectSpec::Rig(r) = &mut b.spec {
                        if r.asset_path != asset_path {
                            r.asset_path = asset_path;
                            b.replace = true;
                        }
                    }
                }
            }
            Phase2dCommand::Space { token, edit: fnv_codemod::phase2d::SpaceEdit::Draw { peer, ticket, pose } } =>
                self.walkers.edit(owner, token, peer, ticket, pose),
            Phase2dCommand::Space { token, edit } => moving::edit(&mut self.walking, owner, token, edit),
            Phase2dCommand::RigColliders { token, spec, local } => {
                if local {
                    self.local_rig_collision.edit(owner, token, spec);
                } else if !self.coop_guest_mode {
                    self.rig_collision.edit(owner, token, spec);
                }
            }
            Phase2dCommand::Surface { target, op } => self.apply_surface(&owner, &target, op),
            Phase2dCommand::AttachActor { token, spec } => self.attach(owner, token, spec),
            Phase2dCommand::UpdateAttachment { token, patch } => self.attachments.update(&owner, token, patch),
            Phase2dCommand::DetachActor { token, exit } => self.attachments.detach(&owner, token, exit),
            Phase2dCommand::SpawnPersistentVehicle { token, vehicle_key, pos, rot, persist_id, data } => {
                if self.check_spawn(&owner, &persist_id).is_err()
                    || !self.coop_guest_mode && self.saved_vehicles.iter().any(|s| s.mod_id == owner.mod_id.as_ref()
                        && s.object.as_ref().is_some_and(|o| o.persist_id == persist_id
                            && !matches!(o.kind, fnv_save::SavedObjectKind::Vehicle)))
                    || fnv_codemod::phase2d::validate_object(&persist_id, data.as_deref()).is_err()
                {
                    self.finished_handles.push((owner, token));
                    return;
                }
                let object = SavedObject { kind: fnv_save::SavedObjectKind::Vehicle, actor_values: BTreeMap::new(), persist_id, data, headlight_mode: 0, held: false, space: None };
                self.spawn_vehicle(owner, token, vehicle_key, (pos, rot), Some(object));
            }
            Phase2dCommand::HoldObject { token, held } => {
                if !self.coop_guest_mode {
                    if let Some(o) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner).and_then(|v| v.object.as_mut()) {
                        o.held = held;
                    } else if let Some(b) = self.bindings.get_mut(&token).filter(|b| b.owner == owner) {
                        b.object.held = held;
                    }
                }
            }
            Phase2dCommand::SetObjectData { persist_id, data } => {
                if !self.coop_guest_mode && fnv_codemod::phase2d::validate_object(&persist_id, Some(&data)).is_ok() {
                    if let Some(o) = self.vehicles.values_mut().filter(|v| v.owner == owner)
                        .filter_map(|v| v.object.as_mut()).find(|o| o.persist_id == persist_id) {
                        o.data = Some(data);
                    } else if let Some(b) = self.bindings.values_mut().find(|b| b.owner == owner && b.object.persist_id == persist_id) {
                        b.object.data = Some(data);
                    }
                }
            }
            Phase2dCommand::DefineVehicle { spec } => {
                let mod_id = owner.mod_id.to_string();
                let mod_count = self
                    .defs
                    .keys()
                    .filter(|(m, _)| m == &mod_id)
                    .count();
                let key = (mod_id.clone(), spec.vehicle_key.clone());
                if mod_count < MAX_VEHICLE_DEFS_PER_MOD || self.defs.contains_key(&key) {
                    self.defs.insert(key, spec);
                    self.def_owners.insert(mod_id, owner);
                }
            }
            Phase2dCommand::SetModelTransform { vehicle_key, transform } => {
                let key = (owner.mod_id.to_string(), vehicle_key);
                let count = self.model_transforms.keys().filter(|(m, _)| *m == key.0).count();
                if count < MAX_VEHICLE_DEFS_PER_MOD || self.model_transforms.contains_key(&key) {
                    self.model_transforms.insert(key, transform);
                }
            }
            // Of the definition, so the co-op proxies a guest makes from its own have it too.
            Phase2dCommand::SetHitMaterial { vehicle_key, material } => {
                let key = (owner.mod_id.to_string(), vehicle_key);
                match material.and_then(fnv_combat::fx::body_material) {
                    Some(code) if self.defs.contains_key(&key) => {
                        self.hit_materials.insert(key, code);
                    }
                    Some(_) => warn!("codemod[vehicles]: hit material for {}, which {} has not defined", key.1, key.0),
                    None => {
                        self.hit_materials.remove(&key);
                    }
                }
            }
            // Of the definition too.
            Phase2dCommand::SetShotBoxes { vehicle_key, boxes } => {
                let key = (owner.mod_id.to_string(), vehicle_key);
                if boxes.is_empty() {
                    self.shot_boxes.remove(&key);
                } else if self.defs.contains_key(&key) {
                    let boxes = boxes.iter().map(|b| fnv_phys::ShotBox { center: b.center, half_extents: b.half_extents });
                    self.shot_boxes.insert(key, boxes.collect());
                } else {
                    warn!("codemod[vehicles]: shot boxes for {}, which {} has not defined", key.1, key.0);
                }
            }
            Phase2dCommand::SetHitDismember { enabled } => {
                if enabled {
                    self.hit_dismember.insert(owner);
                } else {
                    self.hit_dismember.remove(&owner);
                }
            }
            Phase2dCommand::SpawnVehicle { token, vehicle_key, pos, rot } => {
                self.spawn_vehicle(owner, token, vehicle_key, (pos, rot), None);
            }
            Phase2dCommand::SetControls { token, controls } => {
                let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) else { return };
                if self.coop_guest_mode {
                    if v.local_driver() {
                        let sample = if self.driver_menu { VehicleControls::default() } else { controls };
                        self.guest_driver_controls = Some((token, sample));
                    }
                } else if !self.driver_menu || !v.local_driver() {
                    // Eased pedals written after the input pass must not restart the vehicle.
                    v.controls = controls;
                    if v.ai_drive.is_some() {
                        v.ai_drive = None;
                        v.ai_drive_dirty = true;
                    }
                }
            }
            Phase2dCommand::ApplyForce {
                token,
                force,
                local_point,
            } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    if v.pending_forces.len() < 16 {
                        v.pending_forces.push((force, local_point));
                    }
                }
            }
            Phase2dCommand::ApplyTorque { token, torque } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    if v.pending_torques.len() < 16 {
                        v.pending_torques.push(torque);
                    }
                }
            }
            Phase2dCommand::AttachBodyProp { parent, token, prop } => {
                Arc::make_mut(&mut self.body_props).insert(token, BodyProp { owner, parent, prop });
            }
            Phase2dCommand::AttachProp { vehicle, token, prop } => {
                if let Some(v) = self.vehicles.get_mut(&vehicle).filter(|v| v.owner == owner) {
                    Arc::make_mut(&mut v.props).insert(token, prop);
                }
            }
            Phase2dCommand::UpdateProp { vehicle, token, local, visible } => {
                if let Some(prop) = self.vehicles.get_mut(&vehicle)
                    .filter(|v| v.owner == owner)
                    .and_then(|v| Arc::make_mut(&mut v.props).get_mut(&token))
                {
                    prop.local = local;
                    prop.visible = visible;
                } else if let Some(body) = Arc::make_mut(&mut self.body_props).get_mut(&token)
                    .filter(|body| body.owner == owner && body.parent == vehicle)
                {
                    let prop = &mut body.prop;
                    prop.local = local;
                    prop.visible = visible;
                }
            }
            Phase2dCommand::SetRideRise { token, rise } => self.set_ride_rise(owner, token, rise),
            // Drawing only, so each side keeps its own.
            Phase2dCommand::SetGrips { token, hold } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    v.grips = hold;
                }
            }
            Phase2dCommand::SetSeatMotion { token, seat, entering, motion } => {
                self.set_seat_motion(owner, token, (seat, entering), motion);
            }
            Phase2dCommand::SetSeatExits { token, seat, exits } => {
                if let Some(v) = self.vehicles.get_mut(&token)
                    .filter(|v| v.owner == owner && usize::from(seat) < v.spec.seats.len())
                {
                    if !exits.is_empty() {
                        Arc::make_mut(&mut v.seat_exits).insert(seat, Arc::new(exits));
                    } else if v.seat_exits.contains_key(&seat) {
                        Arc::make_mut(&mut v.seat_exits).remove(&seat);
                    }
                }
            }
            Phase2dCommand::SetPassengerPose { token, seat, local_pos } => {
                // Instance-only. Keep the original occupancy and dismount point.
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    if let Some(s) = v.spec.seats.get_mut(usize::from(seat))
                        .filter(|s| matches!(s.role, fnv_codemod::phase2d::SeatRole::Passenger))
                    {
                        let far = (0..3).map(|i| (local_pos[i] - s.local_pos[i]).powi(2)).sum::<f32>();
                        s.local_pos = local_pos;
                        if far >= SEAT_MOVE * SEAT_MOVE {
                            *Arc::make_mut(&mut v.seat_moves).entry(seat).or_default() += 1;
                        }
                    }
                }
            }
            Phase2dCommand::SetPivot { token, node, pitch, lower, upper, rate, target } => {
                if !self.coop_guest_mode {
                    if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                        let pivots = v.pivots.get_or_insert_with(Default::default);
                        if (pivots.len() < 16 || pivots.contains_key(&node))
                            && (v.part_transforms.len() < 64 || v.part_transforms.contains_key(&node))
                        {
                            let angle = pivots.get(&node).map_or(0., |p| p.angle);
                            v.part_transforms.entry(node.clone()).or_insert(PartTransform {
                                local_pos: [0.; 3], local_rot: [0., 0., 0., 1.], local_scale: [1.; 3],
                            });
                            pivots.insert(node, Pivot { pitch, angle, lower, upper, rate, target });
                        }
                    }
                }
            }
            Phase2dCommand::SetPartTransform {
                token,
                part_name,
                local_pos,
                local_rot,
                local_scale,
            } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    // The host turns this part ([`RemotePivot`]): a guest's own copy leaves it.
                    if !v.remote_pivots.contains_key(&part_name)
                        && (v.part_transforms.len() < 64 || v.part_transforms.contains_key(&part_name))
                    {
                        let part = PartTransform { local_pos, local_rot, local_scale };
                        v.part_tracks.entry(part_name.clone()).or_default().write(part);
                        v.part_transforms.insert(part_name, part);
                    }
                }
            }
            Phase2dCommand::MountActor {
                token,
                seat_index,
                actor,
            } => {
                if self.coop_guest_mode && actor == PLAYER_REF {
                    if self.guest_seat_requests.len() < MAX_PENDING_MOUNTS {
                        self.guest_seat_requests.push(GuestSeatRequest::Enter {
                            token,
                            preferred_seat: seat_index,
                        });
                    }
                    return;
                }
                if self.pending_mount.len() < MAX_PENDING_MOUNTS {
                    self.pending_mount.push((owner, token, seat_index, actor));
                }
            }
            Phase2dCommand::DismountActor { token, actor } => {
                if self.coop_guest_mode && actor == PLAYER_REF {
                    if self.guest_seat_requests.len() < MAX_PENDING_DISMOUNTS {
                        self.guest_seat_requests.push(GuestSeatRequest::Leave { token });
                    }
                    return;
                }
                if self.pending_dismount.len() < MAX_PENDING_DISMOUNTS {
                    self.pending_dismount.push((owner, token, actor));
                }
            }
            Phase2dCommand::ThrowActor { token, actor, velocity, spin } => {
                if self.vehicles.get(&token).is_some_and(|v| v.owner == owner) {
                    self.ask_throw(Throw { token, actor, velocity, spin });
                }
            }
            Phase2dCommand::SetUsePrompt { token, prompt } => self.set_use_prompt(owner, token, prompt),
            Phase2dCommand::OpenVehicleTrunk { token } => {
                // A guest's trunk is the host's (`crate::coop_vehicles`): it never places its own.
                if self.coop_guest_mode {
                    let net = self.vehicles.get(&token).filter(|v| v.owner == owner).and_then(|v| v.coop_net);
                    if let Some(net) = net {
                        if self.guest_trunk_requests.len() < MAX_PENDING_TRUNK_OPENS {
                            self.guest_trunk_requests.push(net);
                        }
                    }
                    return;
                }
                if self.pending_trunk_open.len() < MAX_PENDING_TRUNK_OPENS {
                    self.pending_trunk_open.push((owner, token));
                }
            }
            Phase2dCommand::SetPose { token, pos, rot, world } => {
                if self.coop_guest_mode {
                    return;
                }
                let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) else { return };
                let rot = rot.map_or_else(|| upright(v.last_state.rot), unit_quat);
                v.crossing = None;
                // With the host aboard the host's own trip loads the other side.
                if let Some(to) = world.filter(|_| self.hosting && v.body.is_some()
                    && v.seats.iter().any(Option::is_some) && !v.seats.contains(&Some(PLAYER_REF))) {
                    let old = self.doors.worlds.get(&token).copied().map(SavedObjectSpace::Exterior)
                        .or_else(|| v.object.as_ref().and_then(|o| o.space))
                        .or_else(|| v.origin.map(SavedObjectSpace::Exterior)).or(self.doors.here);
                    if old != Some(SavedObjectSpace::Exterior(to)) {
                        v.crossing = v.body.map(|from| worlds::Move { from, to, pos, rot });
                        return;
                    }
                }
                v.last_state.pos = pos;
                v.last_state.rot = rot;
                v.last_state.linear_vel = [0.0; 3];
                v.last_state.angular_vel = [0.0; 3];
                v.last_state.speed_kmh = 0.0;
                v.pending_forces.clear();
                v.pending_torques.clear();
                v.teleport = Some((pos, rot));
                if let Some(world) = world {
                    if self.hosting && v.object.is_none() { v.origin = Some(world); }
                    if let Some(o) = v.object.as_mut() {
                        o.space = Some(SavedObjectSpace::Exterior(world));
                    }
                    if self.doors.worlds.contains_key(&token) {
                        self.doors.worlds.insert(token, world);
                    }
                }
            }
            Phase2dCommand::RepairVehicle { token } => {
                // Host-authoritative: a guest's repair goes to the host
                // (`crate::coop_vehicles`), and its dents come back from there.
                if self.coop_guest_mode {
                    let net = self.vehicles.get(&token).filter(|v| v.owner == owner).and_then(|v| v.coop_net);
                    if let Some(net) = net {
                        if self.guest_repair_requests.len() < MAX_PENDING_TRUNK_OPENS {
                            self.guest_repair_requests.push(net);
                        }
                    }
                    return;
                }
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    v.damage.clear();
                }
            }
            Phase2dCommand::SetDentLimits { token, limits } => {
                // Validated by the host call; a value out of range keeps the old limits.
                let Ok(limits) = DentLimits::from_spec(&limits) else { return };
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    v.dent_limits = limits;
                }
            }
            Phase2dCommand::AiDriveTo { token, spec } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner && v.remote_controls.is_none()) {
                    v.ai_drive = Some(spec);
                    v.ai_drive_dirty = true;
                }
            }
            Phase2dCommand::ClearAiDrive { token } => {
                if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.owner == owner) {
                    v.ai_drive = None;
                    v.ai_drive_dirty = true;
                }
            }
            Phase2dCommand::AttachVehicleJoint { token, spec } => {
                let target_rest_length = spec.rest_length;
                self.joints.insert(
                    token,
                    LiveVehicleJoint {
                        owner,
                        token,
                        spec,
                        body: None,
                        target_rest_length,
                        winch_dirty: false,
                    },
                );
            }
            Phase2dCommand::DetachVehicleJoint { token } => {
                self.retire_joint(token, None);
            }
            Phase2dCommand::SetWinchLength { token, rest_length } => {
                if let Some(j) = self.joints.get_mut(&token).filter(|j| j.owner == owner) {
                    if matches!(j.spec.kind, VehicleJointKind::Winch) {
                        j.target_rest_length = rest_length;
                        j.winch_dirty = true;
                    }
                }
            }
        }
    }

    fn apply_scope(&mut self, event: ScopeEvent) {
        match event {
            ScopeEvent::HandlesReleased { released, .. } => {
                for (tok, resource) in released {
                    use fnv_codemod::owned_handles::HandleKind;
                    if matches!(resource.kind, HandleKind::MeshInstance | HandleKind::SkinnedRig) {
                        let props = Arc::make_mut(&mut self.body_props);
                        if resource.backend == 0 {
                            props.retain(|_, body| body.parent != tok);
                        } else {
                            props.remove(&tok);
                        }
                    }
                    self.guest_positions.remove(&tok);
                    let copy = self.guest_copies.remove(&tok);
                    self.crash_limits.remove(&tok);
                    self.ride_feel.remove(&tok);
                    self.uses.remove(&tok);
                    self.ride_prompts.remove(&tok);
                    self.ride_rises.remove(&tok);
                    self.ride_motions.remove(&tok);
                    self.transient_owners.remove(&tok);
                    self.pending_ref_owners.remove(&tok);
                    self.doors.remove(tok);
                    if self.attachments.active() { self.attachments.release(tok); }
                    if self.rig_collision.active() { self.rig_collision.release(tok); }
                    if self.local_rig_collision.active() { self.local_rig_collision.release(tok); }
                    self.walkers.release(tok);
                    if let Some(w) = self.walking.as_mut().filter(|w| w.token == tok) { w.abort(); }
                    if self.surfaces.active() { self.surfaces.release(tok); }
                    self.mesh.release(tok);
                    if let Some(b) = self.bindings.remove(&tok) {
                        if self.coop_guest_mode && !copy {
                            self.put_back(&b);
                        }
                        self.object_events.retain(|(_, event)| event.token != tok);
                        continue;
                    }
                    if resource.kind == fnv_codemod::owned_handles::HandleKind::MeshInstance {
                        if let Some(v) = HandleToken::new(resource.backend)
                            .and_then(|parent| self.vehicles.get_mut(&parent))
                        {
                            Arc::make_mut(&mut v.props).remove(&tok);
                        }
                        continue;
                    }
                    self.retire_joint(tok, None);
                    self.retire_vehicle(tok);
                }
            }
            ScopeEvent::OwnerRetired { owner, reason, .. } => {
                self.ride_views.remove(&owner);
                self.crash_limits.retain(|_, (scope, _)| scope != &owner);
                self.ride_feel.retain(|_, (scope, _)| scope != &owner);
                self.uses.retain(|_, held| held.owner != owner);
                self.ride_prompts.retain(|_, (scope, _)| scope != &owner);
                self.ride_rises.retain(|_, (scope, _)| scope != &owner);
                self.ride_motions.retain(|_, (scope, _)| scope != &owner);
                self.attachments.retire(&owner);
                self.rig_collision.retire(&owner);
                self.local_rig_collision.retire(&owner);
                self.walkers.retire(&owner);
                if let Some(w) = self.walking.as_mut().filter(|w| w.owner == owner) { w.abort(); }
                self.surfaces.retire(&owner);
                self.mesh.retire(&owner);
                Arc::make_mut(&mut self.body_props).retain(|_, body| body.owner != owner);
                self.transient_owners.retain(|_, (scope, _)| scope != &owner);
                self.doors.retire(&owner);
                self.retire_bindings(&owner, matches!(reason,
                    fnv_codemod::RetireReason::Reload | fnv_codemod::RetireReason::Unload));
                let joints_to_retire: Vec<HandleToken> = self
                    .joints
                    .values()
                    .filter(|j| j.owner == owner)
                    .map(|j| j.token)
                    .collect();
                for jtok in joints_to_retire {
                    self.retire_joint(jtok, None);
                }
                let to_retire: Vec<HandleToken> = self
                    .vehicles
                    .values()
                    .filter(|v| v.owner == owner)
                    .map(|v| v.token)
                    .collect();
                for tok in to_retire {
                    self.retire_vehicle(tok);
                }
                self.defs.retain(|(m, _), _| m.as_str() != owner.mod_id.as_ref());
                self.model_transforms.retain(|(m, _), _| m.as_str() != owner.mod_id.as_ref());
                self.hit_materials.retain(|(m, _), _| m.as_str() != owner.mod_id.as_ref());
                self.shot_boxes.retain(|(m, _), _| m.as_str() != owner.mod_id.as_ref());
                self.hit_dismember.remove(&owner);
                if self.def_owners.get(owner.mod_id.as_ref()) == Some(&owner) {
                    self.def_owners.remove(owner.mod_id.as_ref());
                }
                self.pending_mount.retain(|(o, _, _, _)| o != &owner);
                self.pending_dismount.retain(|(o, _, _)| o != &owner);
                self.pending_trunk_open.retain(|(o, _)| o != &owner);
            }
            _ => {}
        }
    }
}

/// `(seat_index, veh_pos, veh_rot, exit_offset)` from [`Phase2dBridge::engine_dismount_actor`].
pub type EngineDismount = (usize, [f32; 3], [f32; 4], [f32; 3]);

/// One 2 Hz driving telemetry sample: `(speed_mps, gear, rpm, slip_f, slip_r, roll_deg,
/// pitch_deg, handbrake, surface)`.
type CarLogSample = (f32, i8, f32, f32, f32, f32, f32, bool, &'static str);

#[derive(Clone)]
pub struct BodyProp {
    pub owner: OwnerScope,
    pub parent: HandleToken,
    pub prop: VehicleProp,
}

#[derive(Resource, Clone, Default)]
pub struct Phase2dBridge {
    inner: Arc<BridgeState>,
}

// A contact can be on the simple box just in front of (or behind) a lens.
fn strikes_glass(p: Vec3, n: Vec3, [a, b, c]: [Vec3; 3]) -> bool {
    let face = (b - a).cross(c - a);
    let den = n.dot(face);
    if den.abs() <= 1e-5 { return false; }
    let distance = (a - p).dot(face) / den;
    if distance.abs() > 14.0 { return false; }
    let q = p + distance * n;
    [(a, b), (b, c), (c, a)].iter().all(|&(u, v)| (v - u).cross(q - u).dot(face) >= 0.0)
}

fn tyre_band(p: Vec3, centre: Vec3, radius: f32) -> bool {
    let d = p - centre;
    let r = d.y.hypot(d.z);
    d.x.abs() <= radius && (0.55 * radius..=radius).contains(&r)
}

#[derive(Default)]
struct BridgeState {
    state: Mutex<Phase2dState>,
    active: std::sync::atomic::AtomicU8,
}

impl Phase2dBridge {
    // Publish under the registry lock so clones can skip dormant features without locking.
    fn publish_activity(&self, st: &Phase2dState) {
        let flags = u8::from(st.attachments.active())
            | (u8::from(!st.coop_guest_mode && st.rig_collision.active()) << 1)
            | (u8::from(st.attachments.smoothing()) << 2)
            | (u8::from(st.surfaces.active()) << 3)
            | (u8::from(st.local_rig_collision.active()) << 4)
            | (u8::from(!st.hit_materials.is_empty()) << 5)
            | (u8::from(st.walkers.active()) << 6)
            | (u8::from(st.walking.is_some()) << 7);
        if self.inner.active.load(std::sync::atomic::Ordering::Relaxed) != flags {
            self.inner.active.store(flags, std::sync::atomic::Ordering::Release);
        }
    }

    /// Whether a mod lets a vehicle's hit take limbs off who it killed (`vehicle_hits`).
    pub fn hit_dismember(&self) -> bool {
        !self.lock().hit_dismember.is_empty()
    }

    pub fn attachments_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 1 != 0
    }

    pub fn colliders_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 2 != 0
    }

    pub fn local_colliders_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 16 != 0
    }

    pub(crate) fn smoothing_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 4 != 0
    }
}

pub fn vehicle_contact_aid() -> bool {
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(||
        std::env::var("NVF_PLAY_TEST_COOP").is_ok_and(|s| s.eq_ignore_ascii_case("on")));
    *ENABLED
}

impl Phase2dBridge {
    pub fn body_props(&self) -> Arc<BTreeMap<HandleToken, BodyProp>> {
        let st = self.lock();
        if st.coop_guest_mode {
            return Arc::default();
        }
        Arc::clone(&st.body_props)
    }

    /// Every live vehicle's dents, for the renderer (and the host's co-op sync).
    pub fn vehicle_damage_snapshot(&self) -> Vec<(HandleToken, VehicleDamage)> {
        self.lock()
            .vehicles
            .values()
            .map(|v| (v.token, v.damage.clone()))
            .collect()
    }

    /// Guest side: replace `token`'s dents with the host's (`crate::coop_vehicles` sends
    /// them, keyed by the host's vehicle; see [`Phase2dBridge::coop_set_dents`]).
    pub fn set_vehicle_dents_from_host(&self, token: HandleToken, dents: &[Dent]) {
        let mut st = self.lock();
        if let Some(v) = st.vehicles.get_mut(&token) {
            // The host's dents were made under its mod's limits: hold them to the API maximums.
            let next = VehicleDamage::from_dents(dents.iter().copied(), &DentLimits::CEILING);
            if next.dents != v.damage.dents {
                let revision = v.damage.revision.wrapping_add(1);
                v.damage = VehicleDamage {
                    dents: next.dents,
                    revision,
                };
            }
        }
    }

    /// Host: include streamed-out vehicles with their space and dents, even for a new guest.
    pub fn coop_host_vehicles(&self) -> Vec<(CoopVehicle, VehicleDamage)> {
        let st = self.lock();
        if st.coop_guest_mode {
            return Vec::new();
        }
        st.vehicles
            .values()
            .filter(|v| v.shared())
            .map(|v| {
                (
                    CoopVehicle {
                        space: st.home_space(v),
                        parked: v.parked,
                        pivots: v.pivots.as_ref().map(|p| p.keys().filter_map(|name| {
                            Some((name.clone(), v.part_transforms.get(name)?.local_rot))
                        }).collect()).unwrap_or_default(),
                        power_limit: v.power_limit,
                        object: v.object.as_ref().map(|o| (
                            o.persist_id.clone(), o.data.as_ref().filter(|s| s.len() <= 256).cloned(),
                        )),
                        net: v.token.get(),
                        mod_id: v.owner.mod_id.to_string(),
                        vehicle_key: v.vehicle_key.clone(),
                        pos: v.last_state.pos,
                        rot: v.last_state.rot,
                        owner: v.vehicle_owner,
                        engine_stage: v.engine_stage,
                        armor_tier: v.armor_tier,
                        storage_tier: v.storage_tier,
                        bobble_asset: v.bobble_asset.clone(),
                        bobble_marker: v.bobble_marker.clone(),
                        paint: v.paint.clone(),
                    },
                    v.damage.clone(),
                )
            })
            .collect()
    }

    /// Co-op guest: the host's vehicle `rec` is live. Already bound: its owner, upgrades,
    /// bobblehead and paint take the host's, and a parked one takes its resting pose. Else
    /// what the guest's mod holds for it unbound (its copy of the host's object of that ID, or
    /// the lowest of its own nameless ones of that key) stands for it from now on, at the
    /// host's pose. Otherwise the engine makes a proxy from the guest's own definition of it,
    /// also when the guest has an object of that ID itself: that one stays out of the host's
    /// world. A guest never simulates a bound vehicle: it is a kinematic proxy
    /// (`pre_physics_vehicles`).
    pub fn coop_apply_host_vehicle(&self, rec: &CoopVehicle) -> CoopBind {
        let mut st = self.lock();
        if !st.coop_guest_mode {
            return CoopBind::NotGuest;
        }
        if let Some(v) = st.vehicles.values_mut().find(|v| v.coop_net == Some(rec.net)) {
            let changed_space = v.coop_space != rec.space;
            let token = v.token;
            v.apply_host_look(rec);
            if changed_space {
                // A guest in another space may have missed a later DoorPlaced.
                st.doors.worlds.remove(&token);
            }
            return CoopBind::Updated;
        }
        let local = st
            .vehicles
            .values()
            .find(|v| {
                v.coop_net.is_none()
                    && !v.coop_proxy
                    && v.owner.mod_id.as_ref() == rec.mod_id.as_str()
                    && match (&v.object, &rec.object) {
                        (Some(a), Some((id, _))) => st.guest_copies.contains(&v.token)
                            && a.persist_id == *id && v.vehicle_key == rec.vehicle_key,
                        (None, None) => v.vehicle_key == rec.vehicle_key,
                        _ => false,
                    }
            })
            .map(|v| v.token);
        if let Some(tok) = local {
            if let Some(v) = st.vehicles.get_mut(&tok) {
                v.local_drive = Some((v.power_limit, v.vehicle_owner));
                v.coop_net = Some(rec.net);
                v.last_state.pos = rec.pos;
                v.last_state.rot = rec.rot;
                v.apply_host_look(rec);
            }
            return CoopBind::Bound(tok);
        }
        let key = (rec.mod_id.clone(), rec.vehicle_key.clone());
        let (Some(spec), Some(owner)) = (st.defs.get(&key).cloned(), st.def_owners.get(&rec.mod_id).cloned()) else {
            return CoopBind::NoDefinition;
        };
        let token = st.alloc_proxy_token();
        let phys_id = st.alloc_phys_id();
        let trunk_base = spec.trunk_capacity.map(|_| st.alloc_trunk_id());
        let mut v = LiveVehicle::fresh(owner, token, phys_id, trunk_base, rec.vehicle_key.clone(), spec, (rec.pos, rec.rot));
        v.coop_net = Some(rec.net);
        v.coop_proxy = true;
        v.apply_host_look(rec);
        st.phys_to_token.insert(phys_id, token);
        st.vehicles.insert(token, v);
        CoopBind::Proxy(token)
    }

    /// Co-op guest: the host's vehicle `net` is gone. An engine proxy goes; the guest's own
    /// mod's copy is hidden again (its mod still holds it). False when none stood for it.
    pub fn coop_remove_host_vehicle(&self, net: u64) -> bool {
        let mut st = self.lock();
        let Some((tok, proxy)) = st.vehicles.values().find(|v| v.coop_net == Some(net)).map(|v| (v.token, v.coop_proxy)) else {
            return false;
        };
        if proxy {
            st.retire_vehicle(tok);
        } else if let Some(v) = st.vehicles.get_mut(&tok) {
            v.clear_remote_pivots();
            v.coop_net = None;
            v.coop_space = None;
            v.parked = false;
            if let Some((limit, owner)) = v.local_drive.take() {
                v.power_limit = limit;
                v.vehicle_owner = owner;
            }
            v.remote_pose_override = None;
            v.seats.fill(None);
            st.doors.worlds.remove(&tok);
        }
        true
    }

    /// Co-op guest: replace the dents of the vehicle standing for the host's `net`.
    pub fn coop_set_dents(&self, net: u64, dents: &[Dent]) -> bool {
        let Some(tok) = self.coop_token(net) else { return false };
        self.set_vehicle_dents_from_host(tok, dents);
        true
    }

    /// Host: a guest's mechanic repaired the host's vehicle `net` (its dents are gone).
    pub fn coop_repair(&self, net: u64) -> bool {
        let mut st = self.lock();
        if st.coop_guest_mode {
            return false;
        }
        let Some(tok) = HandleToken::new(net) else { return false };
        let Some(v) = st.vehicles.get_mut(&tok).filter(|v| !v.parked) else { return false };
        v.damage.clear();
        true
    }

    /// The local vehicle for the host's `net`: on the host its own token, on a guest the
    /// one bound to it.
    pub fn coop_token(&self, net: u64) -> Option<HandleToken> {
        let st = self.lock();
        if st.coop_guest_mode {
            st.vehicles.values().find(|v| v.coop_net == Some(net)).map(|v| v.token)
        } else {
            HandleToken::new(net).filter(|t| st.vehicles.get(t).is_some_and(LiveVehicle::shared))
        }
    }

    pub(crate) fn trunk_identity(&self, net: u64) -> Option<String> {
        let st = self.lock();
        let v = st.vehicles.get(&HandleToken::new(net)?)?;
        Some(crate::coop_vehicles::trunk_key(&v.owner.mod_id, v.object.as_ref().map(|o| o.persist_id.as_str()), &v.vehicle_key))
    }

    /// Settle an accepted transfer even if the mod has since withdrawn the car.
    /// Never open a view or allocate a new container for a withdrawn vehicle.
    pub(crate) fn settlement_trunk(&self, net: u64, sim: &crate::sim::SimState) -> Option<FormId> {
        let st = self.lock();
        if st.coop_guest_mode {
            return None;
        }
        let v = st.vehicles.get(&HandleToken::new(net)?)?;
        existing_trunk(v, sim)
    }

    /// A parked trunk can be far outside the host's loaded cells. Check the guest's
    /// last reported space and distance to the chassis before letting it use one.
    pub(crate) fn can_view_trunk(&self, net: u64, spot: Option<(u32, [f32; 3])>) -> bool {
        let st = self.lock();
        let Some(v) = HandleToken::new(net).and_then(|t| st.vehicles.get(&t)) else { return false };
        // Keep checking the same view when the host returns and drives away.
        let Some(home) = st.home_space(v) else { return !v.parked };
        let Some((space, feet)) = spot else { return false };
        let (SavedObjectSpace::Exterior(id) | SavedObjectSpace::Interior(id)) = home;
        let delta = Vec3::from_array(feet) - Vec3::from_array(v.last_state.pos);
        let local = Quat::from_array(v.last_state.rot).normalize().inverse() * delta;
        let half = Vec3::from_array(v.spec.half_extents);
        v.shared() && id == space && local.distance(local.clamp(-half, half)) <= crate::vehicle_prompt::USE_RANGE
    }

    /// Co-op guest: what its view of the host's trunk of `net` is made of: the trunk's form
    /// number (never placed as the guest's own trunk), the vehicle's name and where it is.
    pub fn coop_trunk_view(&self, net: u64) -> Option<(u32, String, [f32; 3])> {
        let st = self.lock();
        let v = st.vehicles.values().find(|v| st.coop_guest_mode && v.coop_net == Some(net) && !st.hidden(v))?;
        Some((v.trunk_base?, v.spec.name.clone(), v.last_state.pos))
    }

    /// Co-op guest: the host vehicles whose trunk the local mod opened since the last call.
    pub fn take_guest_trunk_requests(&self) -> Vec<u64> {
        std::mem::take(&mut self.lock().guest_trunk_requests)
    }

    /// Co-op guest: the host vehicles the local mod repaired since the last call.
    pub fn take_guest_repair_requests(&self) -> Vec<u64> {
        std::mem::take(&mut self.lock().guest_repair_requests)
    }

    /// A remote driver can take an occupied car out of the host's world.
    pub fn boarding_location(&self, token: HandleToken, here: crate::Location) -> crate::Location {
        let st = self.lock();
        match st.vehicles.get(&token).and_then(|v| st.home_space(v)) {
            Some(SavedObjectSpace::Exterior(world)) => crate::Location { world, interior: None },
            Some(SavedObjectSpace::Interior(cell)) => crate::Location { interior: Some(cell), ..here },
            None => here,
        }
    }

    pub fn seat_net(&self, token: HandleToken) -> u64 {
        self.lock().vehicles.get(&token).and_then(|v| v.coop_net).unwrap_or(token.get())
    }

    pub fn bound_ride_key(&self, raw: u64) -> Option<String> {
        let token = HandleToken::new(raw)?;
        let st = self.lock();
        let binding = st.bindings.get(&token)?;
        Some(format!("object:{}/{}", binding.owner.mod_id, binding.object.persist_id))
    }

    pub(crate) fn crash_tolerance(&self, token: u64) -> Option<fnv_codemod::phase2d::CrashTolerance> {
        self.lock().crash_limits.get(&HandleToken::new(token)?).map(|(_, limits)| *limits)
    }

    pub(crate) fn ride_feel(&self, token: u64) -> Option<fnv_codemod::phase2d::RideFeel> {
        self.lock().ride_feel.get(&HandleToken::new(token)?).map(|(_, feel)| *feel)
    }

    pub fn receive_mount_position(&self, matches: impl Fn(&str) -> bool, pos: [f32; 3]) {
        let mut st = self.lock();
        if !st.coop_guest_mode { return; }
        let token = st.bindings.iter().find_map(|(&token, b)| {
            (st.guest_copies.contains(&token) && matches!(&b.spec, ObjectSpec::Mesh(_)) && st.doors.policy(token).0
                && matches(&format!("object:{}/{}", b.owner.mod_id, b.object.persist_id)))
                .then_some(token)
        });
        if let Some(token) = token {
            st.guest_positions.entry(token).or_default().0 = pos;
        }
    }

    /// Co-op guest: which of the host's mounts a player in this guest's place rides, by the
    /// key of [`Self::receive_mount_position`].
    pub fn set_ridden_mounts(&self, ridden: impl Fn(&str) -> bool) {
        let st = &mut *self.lock();
        for (token, mount) in &mut st.guest_positions {
            mount.1 = st.bindings.get(token)
                .is_some_and(|b| ridden(&format!("object:{}/{}", b.owner.mod_id, b.object.persist_id)));
        }
    }

    pub fn ride_power_snapshot(&self) -> Vec<(String, f32)> {
        self.lock().ride_power.iter().map(|(s, n)| (s.clone(), *n)).collect()
    }

    pub fn receive_ride_power(&self, limits: Vec<(String, f32)>) {
        self.lock().remote_ride_power = limits.into_iter().collect();
    }

    pub(crate) fn ride_power(&self, asset: &str) -> f32 {
        let st = self.lock();
        let limits = if st.coop_guest_mode { &st.remote_ride_power } else { &st.ride_power };
        limits.get(asset).copied().unwrap_or(1.0)
    }

    pub(crate) fn record_ride_view(
        &self,
        generation: u32,
        view: NativeRideView,
    ) -> BTreeMap<OwnerScope, fnv_codemod::phase2d::RideViewDelta> {
        let mut st = self.lock();
        st.native_view = Some((generation, view));
        std::mem::take(&mut st.ride_views)
    }

    pub(crate) fn set_remote_steps(&self, steps: BTreeMap<HandleToken, fnv_codemod::phase2d::RemoteRideStep>) {
        self.lock().remote_steps = steps;
    }

    pub(crate) fn set_ride_state(&self, mut ride: Option<fnv_codemod::phase2d::RideStateSnapshot>) {
        let mut st = self.lock();
        // PostUpdate closes the frame even when a portrait or camera override skipped placement.
        st.ride_views.clear();
        if let (Some(snapshot), Some((generation, view))) = (&mut ride, st.native_view.take()) {
            if generation == snapshot.motion.generation {
                snapshot.motion.view = Some(view);
            }
        }
        st.ride = ride;
    }

    #[cfg(test)]
    pub(crate) fn test_trunk_id(&self, token: HandleToken) -> Option<u32> {
        self.lock().vehicles.get(&token).and_then(|v| v.trunk_id)
    }

    #[cfg(test)]
    pub(crate) fn test_set_vehicle_pose(&self, token: HandleToken, pos: [f32; 3], rot: [f32; 4]) {
        if let Some(v) = self.lock().vehicles.get_mut(&token) {
            v.last_state.pos = pos;
            v.last_state.rot = rot;
        }
    }

    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Phase2dState> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn holds_player(&self) -> bool {
        let st = self.lock();
        st.holding_player_seat || st.attachments.occupied(PLAYER_REF)
    }

    /// Enable or disable co-op guest mode: while true, local mod mount/dismount/control
    /// commands for the local player are routed to the host via `vehicle_passengers`.
    ///
    /// The guest's own objects are out of its world meanwhile: by ID its mods find, make and
    /// list the host's only. On leaving, or when the link is lost, the host's go and its own
    /// are as they were, those its mods let go of among the saved ones.
    pub fn set_coop_guest_mode(&self, guest: bool) {
        let mut st = self.lock();
        if st.coop_guest_mode != guest {
            let next = guest.then(|| st.own_objects());
            let own = std::mem::replace(&mut st.own_at_join, next);
            st.coop_guest_mode = guest;
            st.remote_steps.clear();
            st.surfaces.set_guest(guest);
            st.walkers = default();
            if let Some(w) = st.walking.as_mut() { w.abort(); }
            self.publish_activity(&st);
            st.mesh = default();
            st.cancel_rear_request();
            st.doors.worlds.clear();
            st.doors.forget_follow();
            st.traffic.reset();
            st.doors.cancel_solo();
            if !guest {
                st.remote_ride_power.clear();
            }
            st.guest_data.clear();
            st.guest_owners.clear();
            st.guest_seat_requests.clear();
            st.driver_menu = false;
            st.guest_driver_controls = None;
            st.guest_travel = None;
            st.guest_trunk_requests.clear();
            st.guest_repair_requests.clear();
            if !guest {
                // Co-op is over: the host's vehicles go, the guest's own come back as they were.
                st.guest_positions.clear();
                for tok in std::mem::take(&mut st.guest_copies) {
                    if let Some(b) = st.bindings.remove(&tok) {
                        st.object_events.retain(|(_, event)| event.token != tok);
                        st.doors.remove(tok);
                        st.mesh.release(tok);
                        st.finished_handles.push((b.owner, tok));
                    } else if let Some(owner) = st.vehicles.get(&tok).map(|v| v.owner.clone()) {
                        st.retire_vehicle(tok);
                        st.finished_handles.push((owner, tok));
                    }
                }
                let proxies: Vec<HandleToken> =
                    st.vehicles.values().filter(|v| v.coop_proxy).map(|v| v.token).collect();
                for tok in proxies {
                    st.retire_vehicle(tok);
                }
                for v in st.vehicles.values_mut() {
                    v.remote_pose_override = None;
                    v.clear_remote_pivots();
                    v.coop_net = None;
                    v.coop_space = None;
                    if let Some((limit, owner)) = v.local_drive.take() {
                        v.power_limit = limit;
                        v.vehicle_owner = owner;
                    }
                }
            }
            // Every body is made again: dynamic alone, a kinematic proxy as a guest.
            let mut despawn = Vec::new();
            for v in st.vehicles.values_mut() {
                v.away = None;
                v.crossing = None;
                if let Some(id) = v.body.take() {
                    despawn.push((id, v.token, v.phys_id));
                }
            }
            let joints: Vec<_> = st.joints.values_mut()
                .filter_map(|j| j.body.take().map(|id| (id, j.token))).collect();
            st.pending_despawn_joints.extend(joints);
            st.pending_despawn_phys.extend(despawn);
            if guest {
                // Nobody rides in what is not in the host's world.
                for v in st.vehicles.values_mut() {
                    v.seats.fill(None);
                    v.remote_riders.clear();
                }
                st.local_objects = st.vehicles.clone();
            } else {
                st.bring_back(own);
            }
        }
    }

    /// Drain pending local-player mount/dismount requests captured in co-op guest mode.
    pub fn take_guest_seat_requests(&self) -> Vec<GuestSeatRequest> {
        std::mem::take(&mut self.lock().guest_seat_requests)
    }

    /// Take the latest driving controls emitted by the local mod while in co-op guest mode.
    pub fn take_guest_driver_controls(&self) -> Option<(HandleToken, VehicleControls)> {
        self.lock().guest_driver_controls.take()
    }

    /// The passenger system drops its interpolation history for vehicles absent here.
    /// Leave parked proxies out so an old motion sample cannot move them on return.
    pub fn vehicles_snapshot(&self) -> Vec<VehicleSeatSnapshot> {
        self.vehicle_snapshots(false)
    }

    /// A buggy at the origin with a free driver's seat, and `passenger` beside it.
    #[cfg(test)]
    pub(crate) fn car_for_test(passenger: u32) -> Self {
        let bridge = Self::new();
        let (own, token) = (tests::owner("cars"), HandleToken::new(1).unwrap());
        let mut spec = tests::sample_spec(false);
        spec.seats.push(fnv_codemod::phase2d::SeatSpec {
            role: fnv_codemod::phase2d::SeatRole::Passenger,
            local_pos: [16.0, -6.0, 16.0],
            exit_offset: [98.0, 0.0, 28.0],
        });
        bridge.apply_actions(&[
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::DefineVehicle { spec } },
            Phase2dAction::Command {
                owner: own,
                command: Phase2dCommand::SpawnVehicle { token, vehicle_key: "buggy".into(), pos: [0.0, 0.0, 14.0], rot: [0.0, 0.0, 0.0, 1.0] },
            },
        ]);
        bridge.engine_mount_actor(token, 1, passenger).unwrap();
        bridge
    }

    pub(crate) fn vehicle_snapshots(&self, for_prompt: bool) -> Vec<VehicleSeatSnapshot> {
        let st = self.lock();
        // Keep an on-board guest connected through DoorPlaced even if the destination
        // space arrives first. The renderer and collision still wait for that space.
        let mut live: Vec<_> = st.vehicles.values().filter(|v| {
            (!st.hidden(v) && (for_prompt || !v.parked))
                || (!for_prompt && v.coop_net.is_some() && !v.parked && v.seats.contains(&Some(PLAYER_REF)))
        }).collect();
        live.sort_by_key(|v| v.coop_net.unwrap_or_else(|| v.token.get()));
        live.into_iter()
            .map(|v| VehicleSeatSnapshot {
                token: v.token,
                mod_id: v.owner.mod_id.to_string(),
                vehicle_key: v.vehicle_key.clone(),
                asset: v.spec.asset.clone(),
                pos: v.last_state.pos,
                rot: v.last_state.rot,
                linear_vel: v.last_state.linear_vel,
                speed_kmh: v.last_state.speed_kmh,
                name: v.spec.name.clone(),
                half_extents: v.spec.half_extents,
                has_trunk: v.spec.trunk_capacity.is_some(),
                parked: v.parked,
                use_prompt: v.use_prompt.clone(),
                seat_motions: v.seat_motions.clone(),
                seat_exits: v.seat_exits.clone(),
                seat_moves: v.seat_moves.clone(),
                seats: v
                    .spec
                    .seats
                    .iter()
                    .enumerate()
                    .map(|(index, s)| SeatSnapshot {
                        index,
                        role: s.role,
                        local_pos: s.local_pos,
                        exit_offset: s.exit_offset,
                        occupant: v.seats.get(index).copied().flatten(),
                    })
                    .collect(),
            })
            .collect()
    }

    pub fn replace_seat_actor(&self, token: HandleToken, index: usize, old: u32, actor: u32) {
        let mut st = self.lock();
        let Some(v) = st.vehicles.get_mut(&token) else { return };
        let Some(slot) = v.seats.get_mut(index).filter(|s| **s == Some(old)) else { return };
        *slot = Some(actor);
        for id in v.remote_riders.values_mut().filter(|id| **id == old) {
            *id = actor;
        }
    }

    /// Engine-internal mount for companions and co-op players (bypasses Lua owner-scope
    /// transaction while preserving exclusive seat occupancy and `PhysWorld` occupant sync).
    pub fn engine_mount_actor(
        &self,
        token: HandleToken,
        seat_index: usize,
        actor: u32,
    ) -> Result<(), String> {
        let mut st = self.lock();
        if st.doors.solo_reserved(token) { return Err("car at gate".into()); }
        if st.attachments.occupied(actor) { return Err("actor already attached".into()); }
        let Some(v) = st.vehicles.get(&token) else {
            return Err("vehicle not found".into());
        };
        if v.parked || st.hidden(v) {
            return Err("vehicle unavailable".into());
        }
        let Some(slot) = v.seats.get(seat_index) else {
            return Err(format!("seat {seat_index} out of range"));
        };
        if let Some(existing) = *slot {
            if existing != actor {
                return Err(format!("seat {seat_index} already occupied"));
            }
        }
        // Remove actor from any other seat across all vehicles first.
        for other in st.vehicles.values_mut() {
            for s in &mut other.seats {
                if *s == Some(actor) {
                    *s = None;
                }
            }
        }
        if let Some(v) = st.vehicles.get_mut(&token) {
            if let Some(slot) = v.seats.get_mut(seat_index) {
                *slot = Some(actor);
                if actor == PLAYER_REF {
                    st.holding_player_seat = true;
                }
            }
        }
        Ok(())
    }

    /// Engine-internal dismount returning `(seat_index, veh_pos, veh_rot, exit_offset)` if
    /// `actor` was seated in `token`.
    pub fn engine_dismount_actor(&self, token: HandleToken, actor: u32) -> Option<EngineDismount> {
        let mut st = self.lock();
        let v = st.vehicles.get_mut(&token)?;
        let mut found = None;
        for (idx, slot) in v.seats.iter_mut().enumerate() {
            if *slot == Some(actor) {
                *slot = None;
                let exit = v
                    .spec
                    .seats
                    .get(idx)
                    .map(|s| s.exit_offset)
                    .unwrap_or([-90.0, 0.0, 24.0]);
                found = Some((idx, v.last_state.pos, v.last_state.rot, exit));
                break;
            }
        }
        if let Some((idx, _, _, _)) = found {
            v.remote_riders.retain(|_, id| *id != actor);
            let is_driver = v.spec.seats.get(idx).map_or(idx == 0, |s| {
                matches!(s.role, fnv_codemod::phase2d::SeatRole::Driver)
            });
            if is_driver {
                v.crossing = None;
                if v.remote_controls.is_some() {
                    v.controls = VehicleControls { brake: 1., handbrake: true, ..default() };
                }
                v.remote_controls = None;
            }
        }
        found
    }

    /// The vehicle's wheels are all off the ground ([`LiveVehicle::aloft`]); false for one
    /// that is not there.
    pub fn vehicle_aloft(&self, token: HandleToken) -> bool {
        self.lock().vehicles.get(&token).is_some_and(|v| v.aloft())
    }

    /// A travel puts the player down at `to`: the mod seat holding them ends, and nothing
    /// moves them back to it. Kept for a door trip that takes the mount along, and when the
    /// player arrives where the seat is (a load of a save made in it) [design]. Whether a
    /// seat ended.
    pub(crate) fn player_travels(&self, to: &crate::Travel) -> bool {
        self.place_player_for_travel(to, false)
    }

    /// A scripted placement in a loaded cell is never a saved-seat restoration.
    pub(crate) fn place_player_for_travel(&self, to: &crate::Travel, scripted: bool) -> bool {
        let left = {
            let mut st = self.lock();
            let at_seat = |v: &LiveVehicle| {
                v.seats.contains(&Some(PLAYER_REF)) && attachments::arrives_at(v.last_state.pos, to.feet)
            };
            let followed = st.doors.take_followed(to);
            let trip = st.doors.carries_player(to);
            if trip || (!scripted && st.vehicles.values().any(at_seat)) {
                if trip {
                    st.doors.depart(to);
                }
                return false;
            }
            if st.coop_guest_mode && !followed {
                st.guest_travel = Some((to.feet, scripted));
            }
            st.attachments.player_travels(to.feet, scripted)
        };
        self.leave_seat_for_travel() || left
    }

    /// Where a co-op guest's own travel put them since the last call. The host has the seats, so
    /// it must hear that they left theirs. Not for a trip with the vehicle, or back to its seat.
    pub fn take_guest_travel(&self) -> Option<[f32; 3]> {
        self.take_guest_placement().map(|(feet, _)| feet)
    }

    /// Destination and whether a script or scene placed the guest in loaded space.
    pub fn take_guest_placement(&self) -> Option<([f32; 3], bool)> {
        self.lock().guest_travel.take()
    }

    /// Whether somebody a travel puts down at `feet` arrives at the vehicle at `vehicle`.
    pub fn travel_arrives_at(vehicle: [f32; 3], feet: [f32; 3]) -> bool {
        attachments::arrives_at(vehicle, feet)
    }

    /// Take the player out of a vehicle's seat without putting it beside the vehicle: a fast
    /// travel leaves the vehicle where it is. Whether the player sat in one.
    pub fn leave_seat_for_travel(&self) -> bool {
        let mut st = self.lock();
        let mut sat = false;
        for v in st.vehicles.values_mut() {
            for slot in &mut v.seats {
                if *slot == Some(PLAYER_REF) {
                    *slot = None;
                    sat = true;
                    info!("mod car: the player travels out of {}; it stays where it is", v.vehicle_key);
                }
            }
        }
        if sat {
            st.holding_player_seat = false;
        }
        sat
    }

    /// Tracked crew stations are selected by proximity, including the rear row.
    pub fn tracked_crew(&self, token: HandleToken) -> bool {
        self.lock().vehicles.get(&token).is_some_and(|v| v.spec.drive_kind == DriveKind::Tracked)
    }

    /// Remember the sender only after the host accepted its seat request.
    pub fn bind_remote_rider(&self, token: HandleToken, peer: u8, actor: u32) {
        if let Some(v) = self.lock().vehicles.get_mut(&token) {
            v.remote_riders.retain(|_, id| *id != actor);
            v.remote_riders.insert(peer, actor);
        }
    }

    /// Apply driving controls sent by a remote co-op guest occupying the driver seat on host.
    pub fn set_remote_driver_controls(&self, token: HandleToken, controls: VehicleControls) {
        if let Some(v) = self.lock().vehicles.get_mut(&token) {
            v.remote_controls = Some(controls);
            v.remote_age = 0.0;
            if v.ai_drive.take().is_some() {
                v.ai_drive_dirty = true;
            }
        }
    }

    /// Clear remote driver controls on `token` (e.g. when the remote guest exits or disconnects).
    pub fn clear_remote_driver_controls(&self, token: HandleToken) {
        if let Some(v) = self.lock().vehicles.get_mut(&token) {
            v.remote_controls = None;
        }
    }

    /// Co-op motion and strongest chassis contact since the last draw update.
    pub fn take_chassis_contact(&self, token: HandleToken) -> Option<(u64, f32, f32)> {
        self.lock().vehicles.get_mut(&token)?.contact.take()
    }

    pub fn contact_diagnostics(&self, token: HandleToken) -> Option<(String, String, usize, f32)> {
        let st = self.lock();
        let v = st.vehicles.get(&token)?;
        let id = v.host_object.as_ref().map(|o| o.0.clone())
            .or_else(|| v.object.as_ref().map(|o| o.persist_id.clone())).unwrap_or_default();
        Some((v.owner.mod_id.to_string(), id, v.damage.dents.len(), v.damage.severity(&v.dent_limits)))
    }

    /// A vehicle's steering and wheels, for the other players to draw.
    pub fn vehicle_parts(&self, token: HandleToken) -> Option<PartsWire> {
        let st = self.lock();
        let v = st.vehicles.get(&token)?;
        let speeds = v.wheel_speeds.iter().copied().chain(std::iter::repeat(0.0));
        Some(PartsWire::new(v.steering(st.coop_guest_mode), v.last_state.wheels.iter().zip(speeds).map(|(w, speed)| {
            WheelMotion { speed, travel: w.travel, slip: w.slip, grounded: w.grounded }
        })))
    }

    /// On a co-op guest: the steering and wheels the host sent, each wheel turned to `spin`
    /// radians. What the mod reads of a wheel is then as on the host, but for its ground.
    pub fn set_remote_parts(&self, token: HandleToken, parts: &VehicleParts, spin: &[f32]) {
        let mut st = self.lock();
        let Some(v) = st.vehicles.get_mut(&token) else { return };
        v.remote_steer = parts.steer;
        let (pos, rot) = (v.last_state.pos, v.last_state.rot);
        let sent = parts.wheels.iter().take(parts.count).zip(spin);
        for ((state, spec), (wheel, &spin_rad)) in v.last_state.wheels.iter_mut().zip(&v.spec.wheels).zip(sent) {
            let [x, y, z] = spec.mount;
            let travel = wheel.travel.clamp(0.0, spec.travel);
            *state = WheelState {
                surface: "road",
                grounded: wheel.grounded,
                slip: wheel.slip,
                travel,
                contact_pos: transform_point(pos, rot, [x, y, z - (spec.travel + spec.radius - travel)]),
                spin_rad,
            };
        }
    }

    /// Hidden cars have no interpolation history. Keep the last sample for
    /// re-entry, since an empty car at rest stops sending motion altogether.
    pub fn hidden_moving_car(&self, matches: impl Fn(u64) -> bool) -> Option<HandleToken> {
        let st = self.lock();
        st.vehicles.values().find_map(|v| {
            (!v.parked && st.hidden(v) && matches(v.coop_net?)).then_some(v.token)
        })
    }

    pub fn set_remote_velocity(&self, token: HandleToken, velocity: [f32; 3]) {
        if let Some(v) = self.lock().vehicles.get_mut(&token).filter(|v| !v.parked) {
            v.last_state.linear_vel = velocity;
        }
    }

    /// On a co-op guest, override a vehicle's rendered/seat pose with the host-authoritative pose.
    pub fn set_remote_vehicle_pose(
        &self,
        token: HandleToken,
        pos: [f32; 3],
        rot: [f32; 4],
        speed_kmh: f32,
    ) {
        if let Some(v) = self.lock().vehicles.get_mut(&token).filter(|v| !v.parked) {
            v.remote_pose_override = Some((pos, rot, speed_kmh));
            v.last_state.pos = pos;
            v.last_state.rot = rot;
            v.last_state.speed_kmh = speed_kmh;
        }
    }

    /// On a co-op guest, mirror host-authoritative seat occupancy onto `token` so local
    /// `validate_mount`, collision exclusion, and impact filtering match the host exactly.
    pub fn sync_remote_seats(&self, token: HandleToken, occupants: &[Option<u32>]) {
        let mut st = self.lock();
        if let Some(v) = st.vehicles.get_mut(&token) {
            for (idx, slot) in v.seats.iter_mut().enumerate() {
                *slot = occupants.get(idx).copied().flatten();
            }
        }
        if st.guest_driver_controls.is_some_and(|(t, _)| t == token)
            && st.vehicles.get(&token).is_none_or(|v| !v.local_driver())
        {
            st.guest_driver_controls = None;
        }
        st.holding_player_seat = st
            .vehicles
            .values()
            .any(|v| v.seats.contains(&Some(PLAYER_REF)));
    }

    /// Whether `actor` is currently seated in any live Phase 2D vehicle.
    pub fn is_actor_seated(&self, actor: u32) -> bool {
        let st = self.lock();
        st.attachments.occupied(actor) || st.vehicles.values().any(|v| v.seats.contains(&Some(actor)))
    }

    /// The role of the player's seat and the others seated in the same vehicle.
    pub fn player_seat_company(&self) -> Option<(fnv_codemod::phase2d::SeatRole, Vec<u32>)> {
        let st = self.lock();
        st.vehicles.values().find_map(|v| {
            let seat = v.seats.iter().position(|s| *s == Some(PLAYER_REF))?;
            let others = v.seats.iter().flatten().copied().filter(|&a| a != PLAYER_REF).collect();
            Some((v.spec.seats.get(seat)?.role, others))
        })
    }

    /// Return `(vehicle_token, seat_index)` if the player is currently seated in a live vehicle.
    pub fn player_seat_info(&self) -> Option<(HandleToken, usize)> {
        let st = self.lock();
        for (&token, v) in &st.vehicles {
            for (idx, occ) in v.seats.iter().enumerate() {
                if *occ == Some(PLAYER_REF) {
                    return Some((token, idx));
                }
            }
        }
        None
    }

    /// Whether the local player is currently seated in the driver's seat of a live vehicle.
    pub fn player_is_driver(&self) -> bool {
        let st = self.lock();
        for v in st.vehicles.values() {
            for (idx, occ) in v.seats.iter().enumerate() {
                if *occ == Some(PLAYER_REF) {
                    let is_driver = v.spec.seats.get(idx).map_or(idx == 0, |s| {
                        matches!(s.role, fnv_codemod::phase2d::SeatRole::Driver)
                    });
                    if is_driver {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub(crate) fn body_owner(&self, pid: u32) -> Option<(HandleToken, Instance)> {
        let st = self.lock();
        let t = *st.phys_to_token.get(&pid)?;
        Some((t, st.vehicles.get(&t)?.body?))
    }

    pub(crate) fn impact_owner(&self, phys_id: u32) -> Option<(String, u64)> {
        let st = self.lock();
        let tok = *st.phys_to_token.get(&phys_id)?;
        Some((st.vehicles.get(&tok)?.owner.mod_id.to_string(), tok.get()))
    }

    pub(crate) fn vehicle_materials_active(&self) -> bool {
        self.inner.active.load(std::sync::atomic::Ordering::Acquire) & 32 != 0
    }

    pub fn set_vehicle_glass(&self, token: HandleToken, triangles: Vec<[Vec3; 3]>) {
        if let Some(v) = self.lock().vehicles.get_mut(&token) {
            v.glass = triangles.into();
        }
    }

    /// The same answer for the physical body, a shot box and the query-only target.
    pub(crate) fn shot_material(&self, token: HandleToken, point: [f32; 3], normal: [f32; 3]) -> Option<u32> {
        let st = self.lock();
        let v = st.vehicles.get(&token)?;
        let base = st.hit_material(v)?;
        if Some(base) != fnv_combat::fx::body_material("metal") { return Some(base); }
        let state = &v.last_state;
        let raw = Quat::from_array(state.rot);
        let inv = if raw.length_squared() > 1e-8 { raw.normalize().conjugate() } else { Quat::IDENTITY };
        let p = inv * (Vec3::from_array(point) - Vec3::from_array(state.pos));
        let n = inv * Vec3::from_array(normal).normalize_or_zero();
        if v.spec.drive_kind == DriveKind::Wheeled && v.spec.wheels.iter().enumerate().any(|(i, w)| {
            let mut centre = Vec3::from_array(w.mount);
            // Compression is measured up from full extension, even on proxies.
            let compression = state.wheels.get(i).map_or(0., |c| c.travel.clamp(0., w.travel));
            centre.z += compression - w.travel;
            tyre_band(p, centre, w.radius)
        }) {
            // No rubber IPDS slot. Use the muted, non-sparking soft impact.
            return fnv_combat::fx::body_material("cloth");
        }
        if v.glass.is_empty() { return Some(base); }
        let glass = Arc::clone(&v.glass);
        drop(st);
        if glass.iter().any(|&tri| strikes_glass(p, n, tri)) {
            return fnv_combat::fx::body_material("glass");
        }
        Some(base)
    }

    /// Return `(vehicle_name, mass_kg, driver_actor_id)` for a live `PhysWorld` vehicle.
    pub(crate) fn vehicle_hit_info(&self, phys_id: u32) -> Option<(String, f32, Option<u32>)> {
        let st = self.lock();
        let tok = *st.phys_to_token.get(&phys_id)?;
        let v = st.vehicles.get(&tok)?;
        let driver = v
            .spec
            .seats
            .iter()
            .position(|s| matches!(s.role, fnv_codemod::phase2d::SeatRole::Driver))
            .and_then(|idx| v.seats.get(idx).copied().flatten());
        let name = if v.spec.name.trim().is_empty() {
            v.vehicle_key.clone()
        } else {
            v.spec.name.clone()
        };
        Some((name, v.spec.mass, driver))
    }

    /// Update ownership, engine/armor/storage tiers, and dashboard bobblehead attachment for one live vehicle.
    pub fn set_vehicle_customization(&self, token: HandleToken, custom: VehicleCustomization) {
        let VehicleCustomization { owner, engine_stage, armor_tier, storage_tier, bobble_asset, bobble_marker } = custom;
        let mut st = self.lock();
        if let Some(v) = st.vehicles.get_mut(&token) {
            let clamped_eng = engine_stage.min(crate::vehicle_custom::ENGINE_STAGE_MAX);
            let clamped_arm = armor_tier.min(crate::vehicle_custom::ARMOR_TIER_MAX);
            let clamped_sto = storage_tier.min(crate::vehicle_custom::STORAGE_TIER_MAX);
            if v.engine_stage != clamped_eng || v.armor_tier != clamped_arm {
                v.engine_stage = clamped_eng;
                v.armor_tier = clamped_arm;
                v.tuning_dirty = true;
            }
            v.storage_tier = clamped_sto;
            v.vehicle_owner = owner;
            v.bobble_asset = bobble_asset;
            v.bobble_marker = bobble_marker;
        }
    }

    /// Update ownership, engine/armor/storage tiers, and bobblehead attachment for live vehicles matching `vehicle_key`.
    pub fn set_vehicle_customization_by_key(&self, vehicle_key: &str, custom: VehicleCustomization) {
        let VehicleCustomization { owner, engine_stage, armor_tier, storage_tier, bobble_asset, bobble_marker } = custom;
        let mut st = self.lock();
        let clamped_eng = engine_stage.min(crate::vehicle_custom::ENGINE_STAGE_MAX);
        let clamped_arm = armor_tier.min(crate::vehicle_custom::ARMOR_TIER_MAX);
        let clamped_sto = storage_tier.min(crate::vehicle_custom::STORAGE_TIER_MAX);
        for v in st.vehicles.values_mut() {
            if v.vehicle_key == vehicle_key {
                if v.engine_stage != clamped_eng || v.armor_tier != clamped_arm {
                    v.engine_stage = clamped_eng;
                    v.armor_tier = clamped_arm;
                    v.tuning_dirty = true;
                }
                v.storage_tier = clamped_sto;
                v.vehicle_owner = owner;
                v.bobble_asset = bobble_asset.clone();
                v.bobble_marker = bobble_marker.clone();
            }
        }
    }

    /// Update paint (color + wear stage) on one live Phase 2D vehicle. A guest's copy of a
    /// host's vehicle keeps the host's paint.
    pub fn set_vehicle_paint(
        &self,
        token: HandleToken,
        paint: Option<crate::vehicle_custom::VehiclePaintSpec>,
    ) {
        if let Some(v) = self.lock().vehicles.get_mut(&token).filter(|v| v.coop_net.is_none()) {
            v.paint = paint;
        }
    }

    /// Update paint (color + wear stage) on all live Phase 2D vehicles matching `vehicle_key`.
    pub fn set_vehicle_paint_by_key(
        &self,
        vehicle_key: &str,
        paint: Option<crate::vehicle_custom::VehiclePaintSpec>,
    ) {
        let mut st = self.lock();
        for v in st.vehicles.values_mut() {
            if v.vehicle_key == vehicle_key && v.coop_net.is_none() {
                v.paint = paint.clone();
            }
        }
    }

    /// The effective limit for a vehicle handle.
    pub fn vehicle_trunk_capacity(&self, token: HandleToken) -> Option<f32> {
        let st = self.lock();
        let v = st.vehicles.get(&token)?;
        Some(crate::vehicle_custom::effective_trunk_capacity(v.spec.trunk_capacity?, v.storage_tier))
    }

    /// What the trunk whose container is made from `base` holds at most, the bought storage
    /// tier included. A co-op guest's view of the host's trunk has its vehicle's base too.
    pub(crate) fn trunk_limit(&self, base: u32) -> Option<f32> {
        self.trunk_terms(base).map(|(_, cap)| cap)
    }

    pub(crate) fn trunk_terms(&self, base: u32) -> Option<(u64, f32)> {
        if !(CODEMOD_VEHICLE_TRUNK_FORM_BASE..CODEMOD_VEHICLE_TRUNK_FORM_END).contains(&base) {
            return None;
        }
        let st = self.lock();
        let v = st.vehicles.values().chain(&st.returning).find(|v| v.trunk_base == Some(base))?;
        let cap = crate::vehicle_custom::effective_trunk_capacity(v.spec.trunk_capacity?, v.storage_tier);
        Some((v.coop_net.unwrap_or(v.token.get()), cap))
    }

    /// Return the current ownership of `token` (defaults to `VehicleOwner::None`).
    pub fn vehicle_owner(&self, token: HandleToken) -> crate::vehicle_custom::VehicleOwner {
        self.lock()
            .vehicles
            .get(&token)
            .map(|v| v.vehicle_owner)
            .unwrap_or(crate::vehicle_custom::VehicleOwner::None)
    }

    pub fn render_snapshot(&self) -> Vec<VehicleRenderItem> {
        let st = self.lock();
        st.vehicles
            .values()
            .filter(|v| !st.hidden(v) && st.home_space(v).is_none_or(|home| {
                st.doors.here == Some(home) || (st.doors.here.is_none() && !st.doors.worlds.contains_key(&v.token))
            }))
            .map(|v| {
                let driver_actor = v.spec.seats.iter()
                    .position(|s| matches!(s.role, fnv_codemod::phase2d::SeatRole::Driver))
                    .and_then(|idx| v.seats.get(idx).copied().flatten());
                let has_driver = driver_actor.is_some();
                let driver_is_player = driver_actor == Some(PLAYER_REF);
                let (braking, reversing) = rear_signals(has_driver, v.driving_controls(), v.last_gear);
                VehicleRenderItem {
                    token: v.token,
                    net: v.coop_net.unwrap_or_else(|| v.token.get()),
                    phys_id: v.phys_id,
                    mod_id: v.owner.mod_id.to_string(),
                    vehicle_key: v.vehicle_key.clone(),
                    asset: v.spec.asset.clone(),
                    pos: v.last_state.pos,
                    rot: v.last_state.rot,
                    linear_vel: v.last_state.linear_vel,
                    track_speeds: v.track_speeds(),
                    part_transforms: v.part_transforms.clone(),
                    grips: v.grips,
                    props: Arc::clone(&v.props),
                    driver_is_player,
                    has_driver,
                    braking,
                    reversing,
                    bobble_asset: v.bobble_asset.clone(),
                    bobble_marker: v.bobble_marker.clone(),
                    armor_tier: v.armor_tier,
                    storage_tier: v.storage_tier,
                    paint: v.paint.clone(),
                    model: st
                        .model_transforms
                        .get(&(v.owner.mod_id.to_string(), v.vehicle_key.clone()))
                        .copied()
                        .unwrap_or_default(),
                }
            })
            .collect()
    }

    /// Snapshot live 2D.1 vehicle joint endpoint segments `(anchor_a_world, anchor_b_world)`
    /// for Pillar 7 (`3G`) DevTools wireframe gizmos.
    pub fn snapshot_joint_segments(&self) -> Vec<([f32; 3], [f32; 3])> {
        let st = self.lock();
        let mut out = Vec::new();
        for joint in st.joints.values() {
            let Some(va) = st.vehicles.get(&joint.spec.vehicle_a).filter(|v| !st.hidden(v)) else {
                continue;
            };
            if st.home_space(va).is_some_and(|space| Some(space) != st.doors.here) { continue; }
            let pa = [
                va.last_state.pos[0] + joint.spec.anchor_a[0],
                va.last_state.pos[1] + joint.spec.anchor_a[1],
                va.last_state.pos[2] + joint.spec.anchor_a[2],
            ];
            let pb = match joint.spec.target {
                fnv_codemod::phase2d::VehicleJointTarget::Vehicle(tok_b) => {
                    let Some(vb) = st.vehicles.get(&tok_b).filter(|v| !st.hidden(v)) else {
                        continue;
                    };
                    [
                        vb.last_state.pos[0] + joint.spec.anchor_b[0],
                        vb.last_state.pos[1] + joint.spec.anchor_b[1],
                        vb.last_state.pos[2] + joint.spec.anchor_b[2],
                    ]
                }
                fnv_codemod::phase2d::VehicleJointTarget::WorldRef(_) => joint.spec.anchor_b,
            };
            out.push((pa, pb));
        }
        out
    }

    pub fn report_load_failed(&self, token: HandleToken) {
        let mut st = self.lock();
        if let Some(owner) = st.vehicles.get(&token).map(|v| v.owner.clone()) {
            st.finished_handles.push((owner, token));
            st.failed_vehicle(token);
        }
    }

    /// Before a save: a trunk with more stacks than a save keeps (a mod's script filled it)
    /// gives the rest to the player, `owed` as in [`Self::save_section_with`]. A line for the
    /// player for each such trunk.
    pub(crate) fn spill_trunks(&self, sim: &mut crate::sim::SimState, owed: &[(u64, u32, i32)]) -> Vec<String> {
        let st = self.lock();
        let mut lines = Vec::new();
        if st.coop_guest_mode {
            return lines;
        }
        for v in st.vehicles.values().chain(&st.returning).filter(|v| v.trunk_initialized) {
            let Some(id) = existing_trunk(v, sim) else { continue };
            let Ok(inv) = sim.world.inspect_inventory(id) else { continue };
            let held: std::collections::BTreeSet<u32> = owed.iter().filter(|o| o.0 == v.token.get()).map(|o| o.1).collect();
            let over = (trunk_stacks(inv, &held) + v.trunk_aside.len()).saturating_sub(fnv_save::MAX_CODEMOD_TRUNK_ITEMS);
            // Plain units a guest may give more of back stay: their stack is saved either way.
            let mut free: Vec<_> = inv.groups()
                .filter(|(item, extra, _)| !(extra.live || extra.is_plain() && held.contains(&item.0)))
                .collect();
            let rest = free.split_off(free.len().saturating_sub(over));
            let mut moved = 0;
            for (item, extra, _) in rest {
                moved += sim.world.transfer_group(id, FormId(PLAYER_REF), item, extra).unwrap_or(0);
            }
            if moved > 0 {
                lines.push(format!("The {} trunk was too full to save: you now carry {moved} of its items.", v.spec.name));
            }
        }
        lines
    }

    /// This game's own objects. A co-op guest's are those it had when it joined, never the
    /// host's.
    pub fn build_save_section(&self, sim: &crate::sim::SimState) -> Option<CodemodVehiclesSection> {
        self.save_section_with(sim, &[])
    }

    /// As [`Self::build_save_section`], with the units guests took and never said they had
    /// still in their trunks (`CoopVehicles::unanswered_takes`).
    pub(crate) fn save_section_with(&self, sim: &crate::sim::SimState, owed: &[(u64, u32, i32)]) -> Option<CodemodVehiclesSection> {
        self.save_with_omissions(sim, owed, |_, _| {})
    }

    pub(crate) fn save_with_omissions(
        &self, sim: &crate::sim::SimState, owed: &[(u64, u32, i32)],
        mut skipped: impl FnMut(u64, &fnv_sim::Inventory),
    ) -> Option<CodemodVehiclesSection> {
        self.collect_save_section(sim, owed, |net, inv| {
            if let Some(net) = net { skipped(net, inv); }
        }, &mut None)
    }

    /// As [`Self::save_with_omissions`]. `lost` gets a line for the player when the section
    /// cannot hold everything: the save is written all the same, never refused for it.
    /// `skipped` hears of all cargo left out: a whole trunk of this game with its vehicle, even
    /// an empty one, so that no sibling proves it to the journal; the rest without.
    pub(crate) fn collect_save_section(
        &self, sim: &crate::sim::SimState, owed: &[(u64, u32, i32)],
        mut skipped: impl FnMut(Option<u64>, &fnv_sim::Inventory),
        lost: &mut Option<&'static str>,
    ) -> Option<CodemodVehiclesSection> {
        let st = self.lock();
        if st.lost_trunk { *lost = Some(SAVE_NOT_WHOLE); }
        // Consume each host grant once, even when its whole trunk has to be rescued.
        let mut takes = BTreeMap::<u64, Vec<(u32, u32)>>::new();
        if !st.coop_guest_mode {
            for &(net, item, count) in owed {
                if net != 0 && item != 0 && count > 0 {
                    takes.entry(net).or_default().push((item, count as u32));
                }
            }
        }
        let mut rescue = |net, items: &[SavedVehicleTrunkItem]| {
            let mut cargo = fnv_sim::Inventory::new();
            for it in items {
                cargo.add_extra(FormId(it.item), i32::try_from(it.count).unwrap_or(i32::MAX), persistence::trunk_extra(it));
            }
            skipped(net, &cargo);
        };
        let (saved_records, bound, mut live): (_, _, Vec<&LiveVehicle>) = if st.coop_guest_mode {
            let own = st.own_at_join.as_ref()?;
            (&own.saved, own.bound.clone(), own.live.iter().collect())
        } else {
            (&st.saved_vehicles, st.bindings.values().map(objects::Binding::save).collect(),
                st.vehicles.values().chain(&st.returning).collect())
        };
        // Reserve space for identified records before applying the legacy save cap.
        let mut vehicles = Vec::new();
        for saved in saved_records.iter().filter(|s| s.object.is_some()).cloned().chain(bound) {
            if vehicles.len() >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES
                || !is_valid_saved_vehicle_pose(saved.pos, saved.rot)
            {
                *lost = Some(SAVE_NOT_WHOLE);
                rescue(None, &saved.trunk_items);
            } else {
                vehicles.push(saved);
            }
        }
        live.sort_by_key(|v| v.object.is_none());
        for v in live {
            // The host's vehicle, kept in the host's save.
            if v.coop_proxy {
                continue;
            }
            // A reloaded trunk may still be unopened. Use the same saved stacks
            // and outstanding legacy takes whether the vehicle fits or not.
            let mut items = persistence::trunk_items(v, sim).unwrap_or_else(|| {
                *lost = Some(SAVE_NOT_WHOLE);
                v.trunk_aside.clone()
            });
            for (item, count) in takes.remove(&v.token.get()).into_iter().flatten() {
                persistence::put_back(&mut items, item, count);
            }
            if vehicles.len() >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES
                || !is_valid_saved_vehicle_pose(v.last_state.pos, v.last_state.rot)
            {
                *lost = Some(SAVE_NOT_WHOLE);
                // Even an empty skipped trunk must not be proved by a sibling.
                let net = (!st.coop_guest_mode && v.trunk_base.is_some()).then_some(v.token.get());
                rescue(net, &items);
                if vehicles.len() >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES {
                    continue;
                }
                warn!(
                    "codemod[vehicles]: omitting vehicle {}:{} from save due to non-finite or overflowing pose (pos={:?}, rot={:?})",
                    v.owner.mod_id, v.vehicle_key, v.last_state.pos, v.last_state.rot
                );
                continue;
            }
            vehicles.push(objects::vehicle_snapshot(v, items));
        }
        // After keep_own_trunks a failed car's record has no handle. Never guess
        // by definition or pose. Send just the unanswered units to the saved
        // pack. The rest of the trunk still belongs to its vehicle record.
        for (net, units) in takes {
            if lost.is_none() {
                *lost = Some("A trunk is gone. Check your pack for unconfirmed withdrawals and keep an older save.");
            }
            warn!("codemod[vehicles]: saving unanswered takes from retired trunk {net} in the player's pack");
            let mut items = Vec::new();
            for (item, count) in units {
                persistence::put_back(&mut items, item, count);
            }
            rescue(None, &items);
        }
        // Preserve inert tombstones for uninstalled mods within remaining budget.
        for saved in saved_records.iter().filter(|s| s.object.is_none()) {
            if vehicles.len() >= fnv_save::MAX_CODEMOD_SAVED_VEHICLES {
                *lost = Some(SAVE_NOT_WHOLE);
                rescue(None, &saved.trunk_items);
                continue;
            }
            if !is_valid_saved_vehicle_pose(saved.pos, saved.rot) {
                *lost = Some(SAVE_NOT_WHOLE);
                rescue(None, &saved.trunk_items);
                continue;
            }
            // A spawn consumes one record. Even without a registered definition,
            // each remaining instance can own a different trunk.
            vehicles.push(saved.clone());
        }
        // A save holds no more than this; [`Self::spill_trunks`] has made it so before.
        for v in &mut vehicles {
            let over = v.trunk_items.len().saturating_sub(fnv_save::MAX_CODEMOD_TRUNK_ITEMS);
            if over > 0 {
                *lost = Some(SAVE_NOT_WHOLE);
                warn!("codemod[vehicles]: the trunk of {}:{} has {over} stacks more than a save keeps", v.mod_id, v.vehicle_key);
                rescue(None, &v.trunk_items[fnv_save::MAX_CODEMOD_TRUNK_ITEMS..]);
                v.trunk_items.truncate(fnv_save::MAX_CODEMOD_TRUNK_ITEMS);
            }
        }
        if vehicles.is_empty() && st.ride_power.is_empty() {
            return None;
        }
        Some(CodemodVehiclesSection {
            ride_power: st.ride_power.iter().map(|(s, n)| (s.clone(), *n)).collect(),
            version: CodemodVehiclesSection::CURRENT_VERSION,
            vehicles,
        })
    }

    pub fn restore_from_save(&self, section: Option<CodemodVehiclesSection>) {
        let mut st = self.lock();
        st.traffic.reset();
        st.reset_car_worlds = true;
        st.driver_menu = false;
        st.guest_driver_controls = None;
        st.attachments.reset();
        st.rig_collision = Default::default();
        st.local_rig_collision = Default::default();
        st.walking = None;
        st.walkers = default();
        let active_joints: Vec<HandleToken> = st.joints.keys().copied().collect();
        for jtok in active_joints {
            st.retire_joint(jtok, None);
        }
        let active: Vec<HandleToken> = st.vehicles.keys().copied().collect();
        for tok in active {
            st.retire_vehicle(tok);
        }
        // They were the last save's.
        st.returning.clear();
        st.lost_trunk = false;
        st.ride_views.clear();
        st.uses.clear();
        st.ride_prompts.clear();
        st.ride_rises.clear();
        st.ride_motions.clear();
        st.seat_player = None;
        st.native_view = None;
        st.ride = None;
        st.defs.clear();
        st.hit_materials.clear();
        self.publish_activity(&st);
        st.shot_boxes.clear();
        st.hit_dismember.clear();
        st.def_owners.clear();
        st.mesh = default();
        st.pending_mount.clear();
        st.pending_dismount.clear();
        st.pending_trunk_open.clear();
        st.pending_joint_broken_events.clear();
        st.pending_dismount_actors.clear();
        st.pending_throws.clear();
        st.pending_npc_dismount_poses.clear();
        st.holding_player_seat = false;
        st.object_events.clear();
        st.bindings.clear();
        st.guest_positions.clear();
        st.guest_copies.clear();
        st.local_objects.clear();
        st.body_props = Arc::default();
        st.transient_owners.clear();
        st.pending_ref_owners.clear();
        st.doors=default();
        st.guest_data.clear();
        st.guest_owners.clear();
        st.ride_power = section.as_ref().map_or_else(BTreeMap::new, |s| s.ride_power.iter().cloned().collect());
        st.saved_vehicles = section.map(|s| s.vehicles).unwrap_or_default();
        // The link to a host can be there before the save is: these are the guest's own.
        st.own_at_join = st.coop_guest_mode.then(|| st.own_objects());
    }
}

impl Phase2dHost for Phase2dBridge {
    fn object_owner(&self, owner: &OwnerScope, token: HandleToken) -> (&'static str, u32) {
        let st = self.lock();
        if let Some(v) = st.vehicles.get(&token).filter(|v| &v.owner == owner) {
            return v.vehicle_owner.as_parts();
        }
        if let Some(b) = st.bindings.get(&token).filter(|b| &b.owner == owner) {
            return if st.guest_copies.contains(&token) {
                st.guest_owners.get(&(owner.mod_id.to_string(), b.object.persist_id.clone()))
                    .copied().map_or(("none", 0), |who| who.as_parts())
            } else { b.gameplay_owner.as_parts() };
        }
        st.transient_owners.get(&token).filter(|(scope, _)| scope == owner)
            .map_or(("none", 0), |(_, who)| who.as_parts())
    }

    fn pivot_angle(&self, owner: &OwnerScope, token: HandleToken, node: &str) -> Result<f32, String> {
        let st = self.lock();
        let v = st.vehicles.get(&token).filter(|v| &v.owner == owner).ok_or("vehicle unavailable")?;
        if st.coop_guest_mode {
            return v.remote_pivots.get(node).map(RemotePivot::angle).ok_or_else(|| "no host pivot".into());
        }
        if let Some(p) = v.pivots.as_ref() {
            if let Some(value) = p.get(node) { return Ok(value.angle); }
            if p.len() >= 16 { return Err("pivot limit reached".into()); }
        }
        if v.part_transforms.len() >= 64 && !v.part_transforms.contains_key(node) {
            return Err("part limit reached".into());
        }
        Ok(0.)
    }

    fn local_seat(&self, owner: &OwnerScope, token: HandleToken) -> Option<u8> {
        let st = self.lock();
        let v = st.vehicles.get(&token).filter(|v| &v.owner == owner)?;
        v.seats.iter().position(|s| *s == Some(PLAYER_REF)).map(|i| i as u8)
    }

    fn passenger_pose(&self, owner: &OwnerScope, token: HandleToken, seat: u8,
        offset: [f32; 3], yaw_node: &str) -> Result<[f32; 3], String> {
        let st = self.lock();
        let v = st.vehicles.get(&token).filter(|v| &v.owner == owner).ok_or("vehicle unavailable")?;
        if !v.spec.seats.get(usize::from(seat))
            .is_some_and(|s| matches!(s.role, fnv_codemod::phase2d::SeatRole::Passenger))
        {
            return Err("expected a passenger seat".into());
        }
        // Guests already have the host rotations in part_transforms.
        Ok(if let Some(part) = v.part_transforms.get(yaw_node) {
            rotate_vec3_by_quat(part.local_rot, offset)
        } else {
            offset
        })
    }

    fn use_state(&self, owner: &OwnerScope, token: HandleToken) -> fnv_codemod::phase2d::UseState {
        self.lock().read_use(owner, token)
    }

    fn remote_ride_step(&self, owner: &OwnerScope, token: HandleToken) -> Option<fnv_codemod::phase2d::RemoteRideStep> {
        let st = self.lock();
        if st.coop_guest_mode { return None; }
        let step = st.remote_steps.get(&token)?;
        st.mesh.live.values().any(|(o, m)| o == owner && m.token == token && m.generation == step.generation)
            .then(|| {
                let mut snapshot = step.clone();
                snapshot.waiting |= st.doors.frozen(token);
                snapshot
            })
    }

    fn remote_pedals(&self, owner: &OwnerScope, token: HandleToken) -> Option<(f32, f32, bool)> {
        let st = self.lock();
        if st.coop_guest_mode { return None; }
        let v = st.vehicles.get(&token).filter(|v| !v.parked && &v.owner == owner)?;
        let c = v.remote_controls?;
        let driver = v.spec.seats.iter().zip(&v.seats)
            .find(|(s, _)| s.role == fnv_codemod::phase2d::SeatRole::Driver)?.1.as_ref()?;
        v.remote_riders.values().any(|id| id == driver).then_some((c.throttle, c.brake, c.handbrake))
    }

    fn vehicle_area(&self, owner: &OwnerScope, token: HandleToken, action: &str, form: u32) -> Option<String> {
        self.lock().vehicle_area(owner, token, action, form)
    }

    fn ride_place(&self, owner: &OwnerScope, token: HandleToken) -> Option<fnv_codemod::phase2d::RidePlace> {
        self.lock().uses.get(&token).filter(|u| &u.owner == owner)?.place.clone()
    }

    fn throw_way(&self, owner: &OwnerScope, token: HandleToken, actor: u32, velocity: [f32; 3]) -> Result<[f32; 3], String> {
        Phase2dBridge::throw_way(self, owner, token, actor, velocity)
    }

    fn remote_seat(&self, owner: &OwnerScope, token: HandleToken, peer: u8) -> Option<u8> {
        let st = self.lock();
        let v = st.vehicles.get(&token).filter(|v| &v.owner == owner)?;
        let actor = if st.coop_guest_mode {
            if st.hidden(v) { return None; }
            crate::coop_downed::PUPPET_BASE + u32::from(peer)
        } else {
            *v.remote_riders.get(&peer)?
        };
        v.seats.iter().position(|s| *s == Some(actor)).map(|i| i as u8)
    }

    fn track_speeds(&self, owner: &OwnerScope, token: HandleToken) -> Result<[f32; 2], String> {
        self.lock().vehicles.get(&token).filter(|v| &v.owner == owner)
            .and_then(|v| v.track_speeds())
            .ok_or_else(|| "expected a tracked vehicle".into())
    }

    fn steering(&self, owner: &OwnerScope, token: HandleToken) -> Result<f32, String> {
        let st = self.lock();
        st.vehicles.get(&token).filter(|v| &v.owner == owner && !(st.coop_guest_mode && st.hidden(v)))
            .map(|v| v.steering(st.coop_guest_mode)).ok_or_else(|| "vehicle unavailable".into())
    }

    fn is_guest(&self) -> bool {
        self.lock().coop_guest_mode
    }
    fn is_hosting(&self) -> bool {
        self.lock().hosting
    }

    fn check_surface(
        &self, owner: &OwnerScope, target: &fnv_codemod::surface::SurfaceTarget, spawning: bool,
        staged: &[fnv_codemod::surface::SurfaceOp], op: &fnv_codemod::surface::SurfaceOp,
    ) -> Result<Option<u32>, fnv_codemod::surface::SurfaceError> {
        self.check_surface_op(owner, target, spawning, staged, op)
    }

    fn surface_state(&self, owner: &OwnerScope, target: &fnv_codemod::surface::SurfaceTarget)
        -> Result<Option<Arc<fnv_codemod::surface::SurfaceState>>, fnv_codemod::surface::SurfaceError> {
        self.read_surface(owner, target)
    }

    fn power_limit(&self, owner: &OwnerScope, token: HandleToken) -> Result<f32, String> {
        self.lock().vehicles.get(&token).filter(|v| &v.owner == owner)
            .map(|v| v.power_limit).ok_or_else(|| "unknown vehicle".into())
    }

    fn door_policy(&self, token: HandleToken) -> (bool,f32) { self.lock().doors.policy(token) }
    fn frozen(&self,token:HandleToken) -> bool { self.lock().doors.frozen(token) }
    fn pose_frozen(&self,token:HandleToken) -> bool { self.lock().doors.pose_frozen(token) }
    fn rider_frozen(&self,actor:u32) -> bool { self.lock().doors.rider_frozen(actor) }
    fn forget_rig(&self,token:HandleToken) { self.lock().doors.remove(token); }
    fn object_load_failed(&self, owner: &OwnerScope, token: HandleToken) -> bool {
        let mut st = self.lock();
        let Some(b) = st.bindings.get_mut(&token).filter(|b| &b.owner == owner) else { return false };
        b.object.held = true;
        st.object_events.retain(|(_, event)| event.token != token || !event.loaded);
        true
    }
    fn before_object_reload(&self, mod_id: &str, world: &fnv_sim::world::World<'_>) {
        let mut st = self.lock();
        let host = !st.coop_guest_mode;
        // One without an id of its own too: `retire_bindings` keeps its cargo.
        for v in st.vehicles.values_mut().filter(|v| {
            v.owner.mod_id.as_ref() == mod_id && (v.object.is_some() || host && !v.coop_proxy)
        }) {
            if v.trunk_initialized && v.trunk_world == Some(world.instance_id()) {
                if let Some(Ok(inv)) = v.trunk_id.map(|id| world.inspect_inventory(FormId(id))) {
                    v.restored_trunk_items = v.trunk_aside.iter().cloned().chain(persistence::saved_stacks(inv)).collect();
                }
            }
        }
    }
    fn set_object_backend(&self, backend: Arc<dyn ObjectBackend>) {
        self.lock().backend = Some(backend);
    }
    fn capture_mesh(&self, token: HandleToken, transform: fnv_codemod::phase2a::MeshTransform, visible: bool) {
        let mut st = self.lock();
        if st.coop_guest_mode || st.doors.frozen(token) { return; }
        if let Some(ObjectSpec::Mesh(mesh)) = st.bindings.get_mut(&token).map(|b| &mut b.spec) {
            mesh.transform = transform;
            mesh.visible = visible;
        }
    }
    fn capture_rig(&self, token: HandleToken, pos: [f32;3], rot: [f32;4], scale: f32) {
        let mut st = self.lock();
        if st.doors.pose_frozen(token) { return; }
        st.doors.rigs.insert(token,(pos,rot,scale));
        if st.coop_guest_mode && !st.doors.local_rider(token) {return;}
        if let Some(ObjectSpec::Rig(rig)) = st.bindings.get_mut(&token).map(|b| &mut b.spec) {
            rig.pos = pos;
            rig.rot = rot;
            rig.scale = scale;
        }
    }
    fn object_kind(&self, owner: &OwnerScope, id: &str) -> Option<&'static str> {
        let st = self.lock();
        if st.coop_guest_mode {
            if st.host_vehicle(owner, id) {
                return Some("vehicle");
            }
            return st.guest_copies.iter().filter_map(|t| st.bindings.get(t))
                .find(|b| &b.owner == owner && b.object.persist_id == id).map(|b| objects::kind_name(&b.object.kind));
        }
        st.bindings.values().filter(|b| &b.owner == owner).map(|b| &b.object)
            .chain(st.vehicles.values().filter(|v| &v.owner == owner).filter_map(|v| v.object.as_ref()))
            .chain(st.saved_vehicles.iter().filter(|s| s.mod_id == owner.mod_id.as_ref()).filter_map(|s| s.object.as_ref()))
            .find(|o| o.persist_id == id).map(|o| objects::kind_name(&o.kind))
    }

    fn solid_rigs(&self, owner: &OwnerScope, local: bool) -> Vec<HandleToken> {
        let st = self.lock();
        if local { st.local_rig_collision.tokens(owner) } else { st.rig_collision.tokens(owner) }
    }

    fn space_state(&self, owner: &OwnerScope, token: HandleToken) -> Option<fnv_codemod::phase2d::Walker> {
        self.lock().walking.as_ref().filter(|w| &w.owner == owner && w.token == token)?.snapshot()
    }

    fn attachment_authority(&self) -> bool { !self.lock().coop_guest_mode }

    fn take_attachment_events(&self, owner: &OwnerScope) -> Vec<AttachmentEvent> {
        self.lock().attachments.events.remove(owner).unwrap_or_default()
    }

    fn attachment_exit(&self, owner: &OwnerScope, token: HandleToken, exit: AttachmentExit) -> Option<[f32; 3]> {
        self.lock().attachments.landing(owner, token, exit)
    }

    fn validate_object_spawn(&self, owner: &OwnerScope, id: &str) -> Result<(), String> {
        self.lock().check_spawn(owner, id)
    }

    fn validate_object_write(
        &self,
        owner: &OwnerScope,
        target: ObjectTarget<'_>,
    ) -> Result<(), String> {
        let st = self.lock();
        if st.coop_guest_mode {
            return Err("persistent objects are host-only".into());
        }
        if st.bindings.iter().any(|(token,b)| &b.owner == owner && match target {
            ObjectTarget::Handle(t) => *token == t,
            ObjectTarget::Id(id) => b.object.persist_id == id,
        }) || st.vehicles.values().any(|v| {
            &v.owner == owner
                && v.object.as_ref().is_some_and(|o| match target {
                    ObjectTarget::Handle(t) => v.token == t,
                    ObjectTarget::Id(id) => o.persist_id == id,
                })
        }) {
            return Ok(());
        }
        Err("unknown persistent object".into())
    }

    fn object_data(&self, owner: &OwnerScope, id: &str) -> Option<String> {
        let st = self.lock();
        if st.coop_guest_mode {
            if let Some(data) = st.guest_data.get(&(owner.mod_id.to_string(), id.to_owned())) {
                return Some(data.clone());
            }
            return st
                .vehicles
                .values()
                .filter(|v| &v.owner == owner && v.coop_net.is_some())
                .filter_map(|v| v.host_object.as_ref())
                .find(|(key, _)| key == id)?
                .1
                .clone();
        }
        st.vehicles
            .values()
            .filter(|v| &v.owner == owner)
            .filter_map(|v| v.object.as_ref())
            .chain(st.bindings.values().filter(|b| &b.owner == owner).map(|b| &b.object))
            .chain(
                st.saved_vehicles
                    .iter()
                    .filter(|s| s.mod_id == owner.mod_id.as_ref())
                    .filter_map(|s| s.object.as_ref()),
            )
            .find(|o| o.persist_id == id)?
            .data
            .clone()
    }

    fn parked_objects(&self, owner: &OwnerScope) -> Vec<ParkedObject> {
        let st = self.lock();
        if st.coop_guest_mode {
            return Vec::new();
        }
        st.vehicles
            .values()
            .filter(|v| &v.owner == owner && v.parked)
            .filter_map(|v| {
                Some(ParkedObject {
                    kind: "vehicle", scale: 1.0,
                    persist_id: v.object.as_ref()?.persist_id.clone(),
                    definition: v.vehicle_key.clone(),
                    pos: v.last_state.pos,
                    rot: v.last_state.rot,
                })
            })
            .chain(
                st.saved_vehicles
                    .iter()
                    .filter(|s| s.mod_id == owner.mod_id.as_ref())
                    .filter_map(objects::parked),
            )
            .chain(st.bindings.values().filter(|b| &b.owner == owner && !b.loaded)
                .filter_map(|b| objects::parked(&b.save()))
            )
            .collect()
    }

    fn take_object_events(&self, owner: &OwnerScope) -> Vec<ObjectStreamed> {
        let mut out = Vec::new();
        self.lock().object_events.retain(|(scope, event)| {
            if scope == owner {
                out.push(event.clone());
            }
            scope != owner
        });
        out
    }

    fn can_limit_ride(&self, key: &str) -> bool {
        let st = self.lock();
        st.ride_power.len() < 64 || st.ride_power.contains_key(key)
    }

    fn actor_ride(&self, owner: &OwnerScope, actor: u32) -> Option<fnv_codemod::phase2d::MeshMount> {
        let st = self.lock();
        let (scope, mount) = st.mesh.live.get(&actor)?;
        (scope == owner && !st.coop_guest_mode).then(|| mount.clone())
    }

    fn take_mount_events(&self, owner: &OwnerScope) -> Vec<fnv_codemod::phase2d::MountEvent> {
        self.lock().mesh.events.remove(owner).unwrap_or_default().into_iter().collect()
    }

    fn can_force_dismount(&self, owner: &OwnerScope, token: HandleToken, actor: u32, generation: u32) -> bool {
        self.lock().can_exit_mesh(owner, token, actor, generation)
    }

    fn get_ride_state(&self) -> Option<fnv_codemod::phase2d::RideStateSnapshot> {
        self.lock().ride.clone()
    }

    fn apply_actions(&self, actions: &[Phase2dAction]) {
        let mut st = self.lock();
        for action in actions {
            match action {
                Phase2dAction::Command { owner, command } => {
                    st.apply_command(owner.clone(), command.clone());
                    if matches!(command, Phase2dCommand::AttachActor { .. }
                        | Phase2dCommand::RigColliders { .. } | Phase2dCommand::Surface { .. }
                        | Phase2dCommand::Space { .. } | Phase2dCommand::SetHitMaterial { .. })
                    {
                        self.publish_activity(&st);
                    }
                }
                Phase2dAction::Scope(ev) => {
                    st.apply_scope(ev.clone());
                    if self.colliders_active() || self.local_colliders_active() || self.surfaces_active() || self.vehicle_materials_active() || self.walkers_active() {
                        self.publish_activity(&st);
                    }
                }
            }
        }
    }

    fn get_vehicle_state(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
    ) -> Result<VehicleState, String> {
        let st = self.lock();
        let v = st
            .vehicles
            .get(&token)
            .filter(|v| &v.owner == owner)
            .ok_or_else(|| format!("vehicle handle {} not found", token.get()))?;
        if st.coop_guest_mode && st.hidden(v) {
            return Err("vehicle unavailable".into());
        }
        Ok(v.last_state.clone())
    }

    fn get_vehicle_damage(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
    ) -> Result<fnv_codemod::phase2d::VehicleDamageSummary, String> {
        let st = self.lock();
        let v = st
            .vehicles
            .get(&token)
            .filter(|v| &v.owner == owner)
            .ok_or_else(|| format!("vehicle handle {} not found", token.get()))?;
        Ok(fnv_codemod::phase2d::VehicleDamageSummary {
            dents: v.damage.dents.len() as u32,
            severity: v.damage.severity(&v.dent_limits),
        })
    }

    fn validate_mount(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
        seat_index: u32,
        actor: u32,
    ) -> Result<(), String> {
        let st = self.lock();
        let Some(v) = st.vehicles.get(&token).filter(|v| &v.owner == owner) else {
            // Vehicle may have been spawned in the same still-open transaction.
            return Ok(());
        };
        if v.parked || st.hidden(v) {
            return Err("vehicle unavailable".into());
        }
        let Some(slot) = v.seats.get(seat_index as usize) else {
            return Err(format!(
                "seat_index {seat_index} out of range for vehicle '{}' ({} seats)",
                v.vehicle_key,
                v.seats.len()
            ));
        };
        if let Some(existing) = *slot {
            if existing != actor {
                return Err(format!("seat {seat_index} is already occupied"));
            }
        }
        Ok(())
    }

    fn validate_open_trunk(&self, owner: &OwnerScope, token: HandleToken) -> Result<(), String> {
        let st = self.lock();
        let Some(v) = st.vehicles.get(&token).filter(|v| &v.owner == owner) else {
            return Ok(());
        };
        if st.hidden(v) {
            return Err("vehicle unavailable".into());
        }
        if v.trunk_base.is_none() {
            return Err(format!("vehicle '{}' has no trunk configured", v.vehicle_key));
        }
        Ok(())
    }

    fn validate_winch_joint(&self, owner: &OwnerScope, token: HandleToken) -> Result<(), String> {
        let st = self.lock();
        let Some(j) = st.joints.get(&token).filter(|j| &j.owner == owner) else {
            return Ok(());
        };
        if !matches!(j.spec.kind, VehicleJointKind::Winch) {
            return Err("set_winch_length requires a winch joint".into());
        }
        Ok(())
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        let mut st = self.lock();
        std::mem::take(&mut st.finished_handles)
    }
}


fn saved_dents(damage: &VehicleDamage) -> Vec<SavedVehicleDent> {
    damage
        .dents
        .iter()
        .take(fnv_save::MAX_CODEMOD_VEHICLE_DENTS)
        .map(|d| SavedVehicleDent {
            pos: d.local_pos,
            normal: d.normal_local,
            radius: d.radius,
            depth: d.depth,
        })
        .collect()
}

/// Saved dents were made under the limits the mod had set then (it sets them again after the
/// vehicle spawns), so they are held only to the API maximums.
fn damage_from_saved(dents: &[SavedVehicleDent]) -> VehicleDamage {
    VehicleDamage::from_dents(
        dents.iter().map(|d| Dent {
            local_pos: d.pos,
            normal_local: d.normal,
            radius: d.radius,
            depth: d.depth,
        }),
        &DentLimits::CEILING,
    )
}

fn is_valid_saved_vehicle_pose(pos: [f32; 3], rot: [f32; 4]) -> bool {
    let rot_len_sq =
        rot[0] * rot[0] + rot[1] * rot[1] + rot[2] * rot[2] + rot[3] * rot[3];
    pos.iter().all(|x| x.is_finite())
        && rot.iter().all(|x| x.is_finite())
        && rot_len_sq.is_finite()
}

fn rotate_vec3_by_quat(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let raw = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    let quat = if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    };
    let r = quat * Vec3::from_array(v);
    [r.x, r.y, r.z]
}

fn transform_point(pos: [f32; 3], rot: [f32; 4], local: [f32; 3]) -> [f32; 3] {
    let r = rotate_vec3_by_quat(rot, local);
    [pos[0] + r[0], pos[1] + r[1], pos[2] + r[2]]
}

fn phys_tuning_for(spec: &VehicleSpec, engine_stage: u8, armor_tier: u8) -> PhysVehicleTuning {
    let t = spec.tuning.unwrap_or_default();
    let base = PhysVehicleTuning {
        engine_force: t.engine_force,
        brake_force: t.brake_force,
        max_speed_units: t.max_speed_units,
        anti_roll: t.anti_roll,
        bike_lean_max_rad: t.bike_lean_max_rad,
        hover_height: t.hover_height,
        buoyancy_strength: t.buoyancy_strength,
        vtol_lift_force: t.vtol_lift_force,
        vtol_torque: t.vtol_torque,
        linear_drag: t.linear_drag,
        angular_drag: t.angular_drag,
        impact_threshold: fnv_phys::vehicles::DEFAULT_IMPACT_IMPULSE_NS,
    };
    crate::vehicle_custom::apply_vehicle_upgrade_tuning(base, engine_stage, armor_tier)
}

fn to_phys_spawn_spec(
    spec: &VehicleSpec,
    pos: [f32; 3],
    rot: [f32; 4],
    engine_stage: u8,
    armor_tier: u8,
) -> VehicleSpawnSpec {
    let armor_mass_mult = crate::vehicle_custom::armor_tier_stats(armor_tier).mass_mult;
    VehicleSpawnSpec {
        drive_kind: match spec.drive_kind {
            DriveKind::Wheeled => PhysDriveKind::Wheeled,
            DriveKind::Tracked => PhysDriveKind::Tracked,
            DriveKind::Bike => PhysDriveKind::Bike,
            DriveKind::HoverBoat => PhysDriveKind::HoverBoat,
            DriveKind::VtolAircraft => PhysDriveKind::VtolAircraft,
        },
        mass: spec.mass * armor_mass_mult,
        half_extents: spec.half_extents,
        com_offset: spec.com_offset,
        wheels: spec
            .wheels
            .iter()
            .map(|w| PhysWheelSpec {
                mount: w.mount,
                radius: w.radius,
                travel: w.travel,
                // Preserve static sag, natural frequency and damping ratio as mass changes.
                stiffness: w.stiffness * armor_mass_mult,
                damping: w.damping * armor_mass_mult,
                steerable: w.steerable,
                driven: w.driven,
                max_steer_rad: w.max_steer_rad,
                grip: w.grip,
            })
            .collect(),
        tuning: phys_tuning_for(spec, engine_stage, armor_tier),
        position: pos,
        rotation: rot,
    }
}

fn dismount_candidates(
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
    exit_offset: [f32; 3],
) -> [[f32; 3]; 4] {
    [
        transform_point(veh_pos, veh_rot, exit_offset),
        transform_point(veh_pos, veh_rot, [-exit_offset[0], exit_offset[1], exit_offset[2]]),
        transform_point(veh_pos, veh_rot, [0.0, -140.0, 24.0]),
        transform_point(veh_pos, veh_rot, [0.0, 0.0, 96.0]),
    ]
}

pub fn find_safe_dismount_spot(
    phys: &mut crate::phys::PhysState,
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
    exit_offset: [f32; 3],
) -> [f32; 3] {
    first_exit_spot(phys, veh_pos, veh_rot, exit_offset)
        .unwrap_or_else(|| transform_point(veh_pos, veh_rot, exit_offset))
}

/// The first usual spot with ground and room, and no mod's rig in it unless they all have one.
fn first_exit_spot(
    phys: &mut crate::phys::PhysState,
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
    exit_offset: [f32; 3],
) -> Option<[f32; 3]> {
    let ch = phys.player.as_ref()?;
    let mut in_rig = None;
    for cand in dismount_candidates(veh_pos, veh_rot, exit_offset) {
        let Ok(spot) = phys.world.character_spot(ch, cand) else { continue };
        if !phys.world.in_a_rig(ch, spot) {
            return Some(spot);
        }
        in_rig = in_rig.or(Some(spot));
    }
    in_rig
}

/// [`find_safe_dismount_spot`] for a seat a mod gave its own `exits`: the first with ground, room
/// and nothing solid on the way. With none, the usual spots, and at last on top of the vehicle:
/// a tipped one has its usual spots inside it or under the ground.
pub fn find_seat_exit_spot(
    phys: &mut crate::phys::PhysState,
    veh_pos: [f32; 3],
    veh_rot: [f32; 4],
    exit_offset: [f32; 3],
    exits: Option<&[fnv_codemod::phase2d::SeatExit]>,
) -> [f32; 3] {
    const CHEST: f32 = 60.0;
    const ON_TOP: f32 = 100.0;
    let Some(exits) = exits.filter(|e| !e.is_empty()) else {
        return find_safe_dismount_spot(phys, veh_pos, veh_rot, exit_offset);
    };
    let Some(ch) = phys.player.as_ref() else { return transform_point(veh_pos, veh_rot, exits[0].pos) };
    let solid = fnv_phys::world::Filter { no_dynamic: true, no_actors: true, ..Default::default() };
    for exit in exits {
        let Ok(spot) = phys.world.character_spot(ch, transform_point(veh_pos, veh_rot, exit.pos)) else { continue };
        if phys.world.in_a_rig(ch, spot) {
            continue;
        }
        let open = exit.through.is_none_or(|p| {
            let (a, b) = (transform_point(veh_pos, veh_rot, p), [spot[0], spot[1], spot[2] + CHEST]);
            let d: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let far = d.iter().map(|x| x * x).sum::<f32>().sqrt();
            let q = phys.world.queries();
            // Both ways: a wall the first point is inside of shows only its far side.
            q.ray(a, d, far, &solid).is_none() && q.ray(b, d.map(|x| -x), far, &solid).is_none()
        });
        if open {
            return spot;
        }
    }
    first_exit_spot(phys, veh_pos, veh_rot, exit_offset)
        .unwrap_or([veh_pos[0], veh_pos[1], veh_pos[2] + ON_TOP])
}

pub fn place_dismounted_player(
    phys: &mut crate::phys::PhysState,
    player: &mut crate::player::Player,
    spot: [f32; 3],
) {
    player.feet = spot;
    if let Some(c) = phys.player.as_mut() {
        phys.world.place_character(c, spot);
        c.grounded = true;
        c.ground_gap = Some(0.0);
    }
    phys.prev_feet = spot;
}

/// The stacks of a trunk once the items in `held`, on their way into it, are there too.
pub(crate) fn trunk_stacks(inv: &fnv_sim::Inventory, held: &std::collections::BTreeSet<u32>) -> usize {
    let plain = |item: u32| inv.groups().any(|(id, e, _)| id.0 == item && e == fnv_sim::inventory::Extra::default());
    inv.groups().count() + held.iter().filter(|&&item| !plain(item)).count()
}

/// Why the player's units of `item` that `pick` names do not go into the trunk `to`: it
/// would hold more stacks than a save keeps. `None` when they do, or `to` is no trunk.
pub(crate) fn trunk_refuses(
    world: &fnv_sim::World<'_>, to: FormId, item: FormId, pick: fnv_sim::inventory::Pick,
    reserved: &[(u32, i32)],
) -> Option<String> {
    use fnv_sim::inventory::Extra;
    let trunk = CODEMOD_VEHICLE_TRUNK_FORM_BASE..CODEMOD_VEHICLE_TRUNK_FORM_END;
    if !world.peek(to).is_some_and(|r| trunk.contains(&r.base.0)) {
        return None;
    }
    let inv = world.inspect_inventory(to).ok()?;
    let held: std::collections::BTreeSet<_> = reserved.iter().map(|&(base, _)| base).collect();
    let new = world.inspect_inventory(FormId(PLAYER_REF)).ok()?.groups()
        .filter(|g| g.0 == item && g.1.picked(pick))
        .map(|g| Extra { equipped: false, ..g.1 })
        .filter(|e| *e != Extra::default() || !held.contains(&item.0))
        .filter(|e| !inv.groups().any(|h| h.0 == item && h.1 == *e))
        .count();
    let most = fnv_save::MAX_CODEMOD_TRUNK_ITEMS;
    (new > 0 && trunk_stacks(inv, &held) + new > most).then(|| format!("This trunk holds {most} different stacks at most."))
}

/// How many of `count` of `item` go into `trunk` under `limit` beside what it holds and
/// `held`, the (item, count) on their way into it. Weightless units still need count space.
pub(crate) fn trunk_fits(
    world: &fnv_sim::World<'_>, trunk: FormId, limit: f32, held: &[(u32, i32)], item: u32, mods: u8, count: i32,
) -> i32 {
    use crate::menu::model::{item_unit_weight, weight_fits};
    // A later legacy Ack or cancelled take must still fit in this stack.
    let Ok(inv) = world.inspect_inventory(trunk) else { return 0 };
    let room = i32::MAX.saturating_sub(inv.count(FormId(item)));
    let room = held.iter().filter(|h| h.0 == item).fold(room, |n, h| n.saturating_sub(h.1));
    let count = count.min(room.max(0));
    let unit = item_unit_weight(world, trunk, FormId(item), mods);
    if unit <= 0.0 {
        return count;
    }
    let coming: f64 = held.iter().map(|&(i, n)| f64::from(item_unit_weight(world, trunk, FormId(i), 0)) * f64::from(n)).sum();
    weight_fits(limit, world.inspect_carried_weight(trunk).unwrap_or(0.0) + coming, unit, count)
}

/// For the player, when a save cannot hold every vehicle and all they carry.
const SAVE_NOT_WHOLE: &str = "Some vehicles or their cargo did not fit in this save. Keep an older one too.";

fn existing_trunk(v: &LiveVehicle, sim: &crate::sim::SimState) -> Option<FormId> {
    let fid = FormId(v.trunk_id?);
    let base = FormId(v.trunk_base?);
    if v.trunk_world != Some(sim.world.instance_id())
        || !sim.world.is_transient_reference(fid)
        || !sim.world.peek(fid).is_some_and(|r| r.base == base)
        || sim.world.inspect_inventory(fid).is_err()
    {
        warn!("codemod vehicle trunk reference is unavailable");
        return None;
    }
    Some(fid)
}

/// The trunk container of `token` in `sim`, placed with its saved contents the first time
/// it is needed. With `owner`, only for that owner's vehicle. `None` when the vehicle is
/// gone or has no trunk, its trunk cannot be placed, or this game is a co-op guest: a
/// guest's trunk is the host's (`crate::coop_vehicles`), so it never places its own.
pub fn ensure_vehicle_trunk(
    bridge: &Phase2dBridge,
    sim: &mut crate::sim::SimState,
    token: HandleToken,
    owner: Option<&OwnerScope>,
) -> Option<FormId> {
    let vehicle = {
        let st = bridge.lock();
        if st.coop_guest_mode {
            return None;
        }
        // Only the host's shared inventory service (no local owner) can open a
        // streamed-out trunk. Its transient container does not require a physics body.
        st.vehicles.get(&token).filter(|v| match owner {
            Some(o) => !v.parked && v.owner == *o,
            None => v.shared(),
        }).cloned()
    }?;
    let base = vehicle.trunk_base?;
    if vehicle.trunk_id.is_some() {
        let fid = existing_trunk(&vehicle, sim)?;
        if !vehicle.trunk_aside.is_empty() {
            // Its mod may be on again.
            let mut aside = vehicle.trunk_aside;
            aside.retain(|it| persistence::fill(sim, fid, it).is_err());
            if let Some(v) = bridge.lock().vehicles.get_mut(&token) {
                v.trunk_aside = aside;
            }
        }
        return Some(fid);
    }
    let base_id = FormId(base);
    sim.forms.upsert_runtime_base(BaseForm {
        id: base_id,
        sig: *b"CONT",
        edid: Some(format!("CodemodVehicleTrunk_{base:08X}")),
        name: Some(format!("{} Trunk", vehicle.spec.name)),
        script: None,
        prompt: None,
        voice_filter: false,
        data: BaseData::Container(fnv_sim::forms::Container {
            respawns: false,
            entries: Vec::new(),
        }),
    });
    let fid = match sim.world.place(base_id, None, vehicle.last_state.pos, [0.0; 3], 1) {
        Ok(fid) => fid,
        Err(error) => {
            warn!("codemod vehicle trunk placement failed: {error}");
            sim.forms.remove_runtime_base(base_id);
            return None;
        }
    };
    sim.world.mark_transient_reference(fid).expect("newly created trunk reference");
    let mut success = true;
    let mut aside = Vec::new();
    for it in &vehicle.restored_trunk_items {
        match persistence::fill(sim, fid, it) {
            Ok(()) => {}
            // Its mod or plugin is off: the rest of the trunk opens without it.
            Err(fnv_sim::world::SimError::UnknownForm(id)) if id.0 == it.item => aside.push(it.clone()),
            Err(error) => {
                warn!("codemod vehicle trunk restore failed: {error}");
                success = false;
                break;
            }
        }
    }
    if !success {
        let _ = sim.world.remove_all_items(fid);
        let _ = sim.world.set_deleted(fid, true);
        sim.forms.remove_runtime_base(base_id);
        return None;
    }
    let mut st = bridge.lock();
    let Some(v) = st.vehicles.get_mut(&token).filter(|v| owner.is_none_or(|o| v.owner == *o)) else {
        let _ = sim.world.remove_all_items(fid);
        let _ = sim.world.set_deleted(fid, true);
        sim.forms.remove_runtime_base(base_id);
        return None;
    };
    v.trunk_id = Some(fid.0);
    v.trunk_world = Some(sim.world.instance_id());
    v.trunk_initialized = true;
    v.restored_trunk_items.clear();
    if !aside.is_empty() {
        info!("codemod vehicle trunk of {}: {} stacks of a mod that is off are kept aside", v.vehicle_key, aside.len());
    }
    v.trunk_aside = aside;
    Some(fid)
}

/// The player's physics, the place beyond an open door, and what tells a host's game.
type CarWorlds<'w> = (
    Option<ResMut<'w, crate::phys::PhysState>>,
    Option<ResMut<'w, crate::phys::StagedPhys>>,
    Option<Res<'w, crate::PlayWorld>>,
    Option<Res<'w, crate::coop_tables::Tables>>,
);

/// Pre-physics sync: spawn/despawn vehicle bodies in `PhysWorld`, push controls/forces/torques,
/// and apply pending mount/dismount transitions (updating `PlayerSeat`).
pub(crate) fn pre_physics_vehicles(
    bridge: Option<Res<Phase2dBridge>>,
    p2c: Option<Res<crate::codemod_p2c::Phase2cBridge>>,
    (phys, mut staged, play, tables): CarWorlds,
    mut seat: ResMut<crate::furniture::PlayerSeat>,
    mut player: ResMut<crate::player::Player>,
    state: Option<Res<State<crate::PlayState>>>,
    hold: Option<Res<crate::coop_hold::CoopHold>>,
) {
    let Some(bridge) = bridge else { return };
    let mut st = bridge.lock();
    let hold = hold.as_deref().copied().unwrap_or_default();
    st.set_driver_menu(state.is_some_and(|s| {
        *s.get() != crate::PlayState::Playing && crate::coop_hold::world_goes_on(*s.get(), hold)
    }));
    let Some(mut phys) = phys else { return };

    let resolve_actor = |raw: u32| -> u32 {
        if raw == PLAYER_REF {
            return PLAYER_REF;
        }
        p2c.as_deref()
            .map(|b| b.resolve_world_ref(raw))
            .unwrap_or(raw)
    };

    if std::mem::take(&mut st.reset_car_worlds) {
        phys.discard_cars(staged.as_deref_mut());
    }
    let space = match phys.space {
        crate::phys::cells::Space::Exterior => SavedObjectSpace::Exterior(phys.worldspace),
        crate::phys::cells::Space::Interior(id) => SavedObjectSpace::Interior(id),
    };
    st.doors.here=Some(space);
    let hosting = !st.coop_guest_mode && tables.is_some_and(|t| t.on && t.host);
    let mut split = (st.hosting && !hosting)
        || !st.traffic.fires.is_empty()
        || st.doors.has_reservation()
        || (hosting
            && st
                .vehicles
                .values()
                .any(|v| st.traffic.approached(v, st.home_space(v).unwrap_or(space))));
    let mut occupied_here = false;
    let tokens: Vec<_> = st.vehicles.iter().map(|(&t, v)| {
        if hosting {
            split |= v.away.is_some() || v.crossing.is_some() || v.body.is_some_and(|id| id != phys.instance);
            if v.seats.iter().flatten().any(|a| *a != PLAYER_REF) {
                if st.home_space(v).is_some_and(|home| home != space) {
                    split = true;
                } else if !st.doors.frozen(t) {
                    occupied_here = true;
                }
            }
        }
        t
    }).collect();
    if hosting || st.hosting {
        phys.begin_cars(staged.as_deref_mut());
        st.hosting = hosting;
        if split || phys.other_worlds(staged.as_deref_mut()).next().is_some() {
            st.route_cars(&mut phys, staged.as_deref_mut(), play.as_deref(), space);
        } else if occupied_here {
            if let (Some(d), SavedObjectSpace::Exterior(w)) = (play.as_deref(), space) {
                let _ = phys.pin_car(staged.as_deref_mut(), d, w, [0.; 3]);
            }
        }
    }
    st.sync_road_actors(&mut phys, staged.as_deref_mut(), hosting);
    let transitions = st.reconcile_objects(space, |pos| phys.ready_at(pos));

    // 1. Remove retired vehicle joints and rigid bodies from PhysWorld.
    st.remove_retired(&mut phys, staged.as_deref_mut());

    // 2. Spawn new vehicles into PhysWorld and push controls/AI/forces/torques.
    let guest = st.coop_guest_mode;
    for tok in tokens {
        // An occupied persistent car stays network-visible when the host
        // walks indoors. Its saved exterior still owns the simulation.
        let reserved = st.doors.solo_reserved(tok);
        let home = st.vehicles.get(&tok).and_then(|v| st.home_space(v));
        let away = st.vehicles.get(&tok).and_then(|v| v.away);
        let outside = away.is_none() && home.is_some_and(|home| home != space);
        let hit_material = st.vehicles.get(&tok).and_then(|v| st.hit_material(v));
        let shot_boxes = st.vehicles.get(&tok).and_then(|v| st.shot_boxes(v));
        let Some(v) = st.vehicles.get_mut(&tok) else { continue };
        let target = away.unwrap_or(phys.instance);
        let hidden = outside || (guest && v.coop_net.is_none()) || (!guest && v.parked);
        if hidden || v.body.is_some_and(|id| id != target) {
            v.pending_forces.clear();
            v.pending_torques.clear();
            if let Some(id) = v.body.take() {
                let pid = v.phys_id;
                st.detach_body(&mut phys, staged.as_deref_mut(), tok, id, pid);
            }
            if hidden { continue; }
        }
        let Some(v) = st.vehicles.get_mut(&tok) else { continue };
        let Some(phys) = phys.owner_mut(staged.as_deref_mut(), target) else { continue };
        if away.is_some() && v.body.is_none() && !phys.ready_around(v.last_state.pos) {
            v.pending_forces.clear();
            v.pending_torques.clear();
            continue;
        }
        if let Some((pos, rot)) = v.teleport.take() {
            if v.body.is_some() {
                // Taking the request must not make the old solver pose valid again.
                v.solved = if phys.world.teleport_vehicle(v.phys_id, pos, rot) {
                    phys.world.vehicle_state(v.phys_id).map(|p| SolvedCar {
                        owner: phys.instance, pos: p.pos, rot: p.rot,
                    })
                } else { None };
            }
        }
        let mut just_spawned = false;
        if v.body.is_none() || v.tuning_dirty {
            // Always rebuild from the mod definition, including restores and host tier changes.
            let spawn_spec = to_phys_spawn_spec(
                &v.spec,
                v.last_state.pos,
                v.last_state.rot,
                v.engine_stage,
                v.armor_tier,
            );
            if v.body.is_some() {
                if !phys.world.apply_vehicle_upgrade(v.phys_id, &spawn_spec) {
                    warn!("codemod[vehicles]: rejected physics upgrade for {}", v.vehicle_key);
                }
            } else {
                if let Err(e) = phys.world.add_vehicle(v.phys_id, spawn_spec) {
                    warn!("codemod[vehicles]: failed to spawn physics body for {}: {e}", v.vehicle_key);
                    if away.is_some() {
                        v.pending_forces.clear();
                        v.pending_torques.clear();
                        continue;
                    }
                    if v.object.is_some() && !guest {
                        // A full physics world must not destroy a saved object. Retry next step.
                        v.parked = true;
                        continue;
                    }
                    let owner = v.owner.clone();
                    st.finished_handles.push((owner, tok));
                    st.failed_vehicle(tok);
                    continue;
                }
                v.body = Some(phys.instance);
                v.solved = Some(SolvedCar { owner: phys.instance, pos: v.last_state.pos, rot: v.last_state.rot });
                just_spawned = true;
            }
            v.tuning_dirty = false;
        }
        phys.world.set_body_material(v.phys_id, hit_material);
        phys.world.set_vehicle_shot_boxes(v.phys_id, shot_boxes.as_deref().unwrap_or_default());
        if guest {
            // The host's vehicle: a kinematic proxy where the host says it is, never driven here.
            phys.world.set_vehicle_proxy_pose(v.phys_id, v.last_state.pos, v.last_state.rot);
            let occ: Vec<u32> = v.seats.iter().flatten().copied().collect();
            phys.world.set_vehicle_occupants(v.phys_id, occ);
            v.pending_forces.clear();
            v.pending_torques.clear();
            v.ai_drive_dirty = false;
            continue;
        }
        phys.world.set_vehicle_pass_through(v.phys_id, v.pass_through.iter().copied());
        phys.world.set_vehicle_power_limit(v.phys_id, v.power_limit);
        if just_spawned || v.ai_drive_dirty {
            v.ai_drive_dirty = false;
            if let Some(ref ai) = v.ai_drive {
                let _ = phys.world.set_vehicle_ai_drive(
                    v.phys_id,
                    PhysVehicleAiDrive {
                        waypoints: ai.waypoints.clone(),
                        max_speed_kmh: ai.max_speed,
                        loop_route: ai.loop_route,
                        arrival_radius: ai.arrival_radius,
                        cruise_altitude: ai.cruise_altitude,
                        current_waypoint: 0,
                        completed: false,
                    },
                );
            } else {
                phys.world.clear_vehicle_ai_drive(v.phys_id);
            }
        }
        if v.ai_drive.is_none() {
            let src = if reserved {
                VehicleControls { brake: 1., handbrake: true, ..default() }
            } else { v.driving_controls() };
            let controls = PhysVehicleControls {
                throttle: src.throttle,
                steer: src.steer,
                brake: src.brake,
                handbrake: src.handbrake,
                pitch: src.pitch,
                roll: src.roll,
                lift: src.lift,
            };
            phys.world.set_vehicle_controls(v.phys_id, controls);
        }
        let occ: Vec<u32> = v.seats.iter().flatten().copied().collect();
        for &actor_id in &occ {
            if actor_id != PLAYER_REF {
                phys.remove_npc(actor_id);
            }
        }
        phys.world.set_vehicle_occupants(v.phys_id, occ);
        for (f, lp) in v.pending_forces.drain(..) {
            let _ = phys.world.apply_vehicle_force(v.phys_id, f, lp);
        }
        for t in v.pending_torques.drain(..) {
            let _ = phys.world.apply_vehicle_torque(v.phys_id, t);
        }
    }

    // Only announce a stream-in after the body was successfully created.
    for (owner, event) in transitions {
        if st.vehicles.get(&event.token).is_some_and(|v| v.body.is_some() == event.loaded) {
            if st.object_events.len() >= 512 {
                st.object_events.pop_front();
            }
            st.object_events.push_back((owner, event));
        }
    }

    // 2b. Spawn new vehicle joints & apply winch length updates into PhysWorld.
    let joint_tokens: Vec<HandleToken> = st.joints.keys().copied().collect();
    for jtok in joint_tokens {
        let Some((spec, spawned, target_len, winch_dirty)) = st
            .joints
            .get(&jtok)
            .map(|j| (j.spec, j.body, j.target_rest_length, j.winch_dirty))
        else {
            continue;
        };
        let a = st.vehicles.get(&spec.vehicle_a).and_then(|v| v.body);
        let endpoint = match spec.target {
            VehicleJointTarget::Vehicle(b) => st.vehicles.get(&b).and_then(|v| v.body),
            VehicleJointTarget::WorldRef(_) => a,
        };
        if spawned.is_some() && (spawned != a || a != endpoint) {
            if let Some(p) = spawned.and_then(|id| phys.owner_mut(staged.as_deref_mut(), id)) {
                p.world.remove_vehicle_joint(jtok.get());
            }
            if let Some(j) = st.joints.get_mut(&jtok) { j.body = None; }
            continue;
        }
        if a != endpoint { continue; }
        let target = a.unwrap_or(phys.instance);
        let Some(phys) = phys.owner_mut(staged.as_deref_mut(), target) else { continue };
        if spawned.is_none() {
            if st.vehicles.get(&spec.vehicle_a).is_some_and(|v| st.hidden(v))
                || matches!(spec.target, VehicleJointTarget::Vehicle(t) if st.vehicles.get(&t).is_some_and(|v| st.hidden(v)))
            {
                continue;
            }
            let phys_a = st
                .vehicles
                .get(&spec.vehicle_a)
                .filter(|v| v.body == Some(phys.instance))
                .map(|v| v.phys_id);
            let phys_target = match spec.target {
                VehicleJointTarget::Vehicle(vb) => st
                    .vehicles
                    .get(&vb)
                    .filter(|v| v.body == Some(phys.instance))
                    .map(|v| PhysVehicleJointTarget::Vehicle(v.phys_id)),
                VehicleJointTarget::WorldRef(raw) => {
                    let resolved = p2c.as_deref().map(|b| b.resolve_world_ref(raw)).unwrap_or(raw);
                    Some(PhysVehicleJointTarget::WorldRef(resolved))
                }
            };
            let (Some(va_phys), Some(target_phys)) = (phys_a, phys_target) else {
                // An end that exists but has no body yet (away, parked) is waited for.
                if st.vehicles.contains_key(&spec.vehicle_a)
                    && !matches!(spec.target, VehicleJointTarget::Vehicle(t) if !st.vehicles.contains_key(&t))
                {
                    continue;
                }
                warn!("codemod[vehicles]: retiring joint {} because endpoint is missing", jtok.get());
                st.retire_joint(jtok, Some("endpoint-removed"));
                continue;
            };
            let phys_spec = PhysVehicleJointSpec {
                kind: match spec.kind {
                    VehicleJointKind::Hitch => PhysVehicleJointKind::Hitch,
                    VehicleJointKind::TowChain => PhysVehicleJointKind::TowChain,
                    VehicleJointKind::Winch => PhysVehicleJointKind::Winch,
                },
                vehicle_a: va_phys,
                target: target_phys,
                anchor_a: spec.anchor_a,
                anchor_b: spec.anchor_b,
                rest_length: spec.rest_length,
                break_force: spec.break_force,
                winch_speed: spec.winch_speed,
            };
            match phys.world.add_vehicle_joint(jtok.get(), phys_spec) {
                Ok(()) => {
                    if let Some(j) = st.joints.get_mut(&jtok) {
                        j.body = Some(phys.instance);
                        if j.winch_dirty {
                            let _ = phys.world.set_vehicle_winch_length(jtok.get(), target_len);
                            j.winch_dirty = false;
                        }
                    }
                }
                Err(e) => {
                    warn!("codemod[vehicles]: failed to attach joint {}: {e}", jtok.get());
                    st.retire_joint(jtok, Some("invalid-target"));
                }
            }
        } else if winch_dirty {
            let _ = phys.world.set_vehicle_winch_length(jtok.get(), target_len);
            if let Some(j) = st.joints.get_mut(&jtok) {
                j.winch_dirty = false;
            }
        }
    }

    // 3. Process pending mounts (refuse overwriting an already-occupied seat).
    let driver_menu = st.driver_menu && !guest;
    let pending_mounts = std::mem::take(&mut st.pending_mount);
    for (owner, tok, seat_idx, raw_actor) in pending_mounts {
        let actor = resolve_actor(raw_actor);
        if st.attachments.occupied(actor) { continue; }
        let seat_available = st
            .vehicles
            .get(&tok)
            .filter(|v| v.owner == owner && !v.parked && !st.hidden(v))
            .filter(|v| actor != PLAYER_REF || st.home_space(v).is_none_or(|home| home == space))
            .and_then(|v| v.seats.get(seat_idx as usize))
            .is_some_and(|slot| slot.is_none() || *slot == Some(actor));
        if !seat_available {
            continue;
        }
        // Remove actor from any other vehicle seat first.
        for other in st.vehicles.values_mut() {
            for slot in &mut other.seats {
                if *slot == Some(actor) {
                    *slot = None;
                }
            }
        }
        if let Some(v) = st.vehicles.get_mut(&tok).filter(|v| v.owner == owner) {
            if let Some(slot) = v.seats.get_mut(seat_idx as usize) {
                *slot = Some(actor);
                if actor == PLAYER_REF {
                    // Boarding can finish after the normal control pass above, in
                    // the same frame the menu opens. Replace both stored samples.
                    if driver_menu && v.local_driver() && v.ai_drive.is_none() && v.remote_controls.is_none() {
                        v.controls = VehicleControls::default();
                        if let Some(p) = v.body.and_then(|id| phys.owner_mut(staged.as_deref_mut(), id)) {
                            p.world.set_vehicle_controls(v.phys_id, PhysVehicleControls::default());
                        }
                    }
                    let seat_local = v
                        .spec
                        .seats
                        .get(seat_idx as usize)
                        .map(|s| s.local_pos)
                        .unwrap_or([0.0, 0.0, 20.0]);
                    let world_seat = transform_point(v.last_state.pos, v.last_state.rot, seat_local);
                    seat.hold = Some(world_seat);
                    seat.seated = true;
                    seat.leave = false;
                    player.feet = world_seat;
                    info!(
                        "mod car: enter vehicle={} seat={} pos=({:.0},{:.0},{:.0})",
                        v.vehicle_key,
                        seat_idx,
                        v.last_state.pos[0],
                        v.last_state.pos[1],
                        v.last_state.pos[2]
                    );
                    st.holding_player_seat = true;
                }
            }
        }
    }

    // 4. Process explicit dismounts.
    let pending_dismounts = std::mem::take(&mut st.pending_dismount);
    for (owner, tok, raw_actor) in pending_dismounts {
        let actor = resolve_actor(raw_actor);
        if let Some(v) = st.vehicles.get_mut(&tok).filter(|v| v.owner == owner) {
            let mut found_exit = None;
            let key_for_log = v.vehicle_key.clone();
            for (idx, slot) in v.seats.iter_mut().enumerate() {
                if *slot == Some(actor) {
                    *slot = None;
                    if actor == PLAYER_REF {
                        info!(
                            "mod car: exit vehicle={} seat={} pos=({:.0},{:.0},{:.0})",
                            key_for_log,
                            idx,
                            v.last_state.pos[0],
                            v.last_state.pos[1],
                            v.last_state.pos[2]
                        );
                    }
                    found_exit = Some((
                        v.last_state.pos,
                        v.last_state.rot,
                        v.spec
                            .seats
                            .get(idx)
                            .map(|s| s.exit_offset)
                            .unwrap_or([-90.0, 0.0, 24.0]),
                        v.seat_exits.get(&(idx as u8)).cloned(),
                    ));
                }
            }
            if let Some((vp, vr, exit, exits)) = found_exit {
                let body = v.body;
                st.pending_dismount_actors.push(PendingDismount {
                    body,
                    actor,
                    veh_pos: vp,
                    veh_rot: vr,
                    exit_offset: exit,
                    exits,
                });
            }
        }
    }

    // 5. Execute all queued dismounts (player AND companion/NPCs, including on despawn/unload/reload!).
    let dismounts = std::mem::take(&mut st.pending_dismount_actors);
    for d in dismounts {
        let id = d.body.unwrap_or(phys.instance);
        if d.actor == PLAYER_REF && id != phys.instance { continue; }
        let Some(phys) = phys.owner_mut(staged.as_deref_mut(), id) else { continue };
        let spot = find_seat_exit_spot(phys, d.veh_pos, d.veh_rot, d.exit_offset, d.exits.as_deref().map(Vec::as_slice));
        if d.actor == PLAYER_REF {
            seat.hold = None;
            seat.seated = false;
            seat.leave = false;
            st.holding_player_seat = false;
            place_dismounted_player(phys, &mut player, spot);
        } else {
            let p = phys;
            if let Some(npc_ch) = p.npcs.get_mut(&d.actor) {
                p.world.place_character(&mut npc_ch.ch, spot);
                npc_ch.ch.grounded = true;
                npc_ch.ch.ground_gap = Some(0.0);
            }
            st.pending_npc_dismount_poses.push((d.actor, spot));
        }
    }

    // 6. Keep PlayerSeat held if player is currently seated in any live vehicle.
    let mut player_seat_pos = None;
    for (&token, v) in st.vehicles.iter() {
        if v.away.is_some() && st.doors.arrival_hold(token).is_none() { continue; }
        for (idx, occ) in v.seats.iter().enumerate() {
            if *occ == Some(PLAYER_REF) {
                let local = v
                    .spec
                    .seats
                    .get(idx)
                    .map(|s| s.local_pos)
                    .unwrap_or([0.0, 0.0, 20.0]);
                let at_wheel = transform_point(v.last_state.pos, v.last_state.rot, local);
                player_seat_pos = Some(st.doors.arrival_hold(token).unwrap_or(at_wheel));
            }
        }
    }
    if let Some(pos) = player_seat_pos {
        seat.hold = Some(pos);
        seat.seated = true;
        seat.leave = false;
        st.holding_player_seat = true;
    } else if st.holding_player_seat {
        seat.hold = None;
        seat.seated = false;
        st.holding_player_seat = false;
    }
}

/// Post-physics sync: pull committed vehicle telemetry from `PhysWorld`, update mounted
/// actor poses, dispatch `events-v02::vehicle-impact`, and service trunk open/cleanup.
#[allow(clippy::too_many_arguments)]
pub(crate) fn post_physics_vehicles(
    mut hooks: Option<ResMut<crate::codemod_p2b::Phase2bEventQueue>>,
    time: Res<Time>,
    bridge: Option<Res<Phase2dBridge>>,
    p2c: Option<Res<crate::codemod_p2c::Phase2cBridge>>,
    (mut phys, mut staged): (Option<ResMut<crate::phys::PhysState>>, Option<ResMut<crate::phys::StagedPhys>>),
    mut seat: ResMut<crate::furniture::PlayerSeat>,
    mut player: ResMut<crate::player::Player>,
    mut sim: Option<ResMut<crate::sim::SimState>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    mut open_container: MessageWriter<crate::OpenContainer>,
    mut active_menu: Option<ResMut<crate::menu::ActiveMenu>>,
    (state, hold): (Res<State<crate::PlayState>>, Option<Res<crate::coop_hold::CoopHold>>),
    mut next_state: ResMut<NextState<crate::PlayState>>,
    mut car_log_timer: Local<f32>,
    place: crate::script::ScriptPlace,
) {
    let Some(bridge) = bridge else { return };
    let running = crate::coop_hold::world_goes_on(*state.get(), hold.as_deref().copied().unwrap_or_default());
    let mut impacts_to_dispatch: Vec<EventV02> = Vec::new();
    let mut away_events = Vec::new();
    let mut rider_cells = Vec::new();
    let mut seated_player_tick: Option<([f32; 3], [f32; 3], bool)> = None;
    let mut car_log_sample: Option<CarLogSample> = None;
    let mut trunks_to_open: Vec<(OwnerScope, HandleToken)> = Vec::new();
    let trunks_to_cleanup: Vec<(u32, Option<u32>, Option<u64>)>;
    let mut npc_seat_updates: Vec<(u32, [f32; 3])> = Vec::new();
    let npc_dismount_updates: Vec<(u32, [f32; 3])>;

    {
        let mut st = bridge.lock();
        if let (Some(sim), Some(content)) = (sim.as_deref_mut(), p2c.as_deref()) {
            let pending = std::mem::take(&mut st.pending_ref_owners);
            for (token, alias) in pending {
                if let Some(&(_, who)) = st.transient_owners.get(&token) {
                    let id = content.resolve_world_ref(alias);
                    if id == alias {
                        st.pending_ref_owners.insert(token, alias);
                    } else if let Ok(s) = sim.world.get(FormId(id)) {
                        (s.extra.owner, s.owner_peer) = reference_owner(who);
                    }
                }
            }
            for b in st.bindings.values_mut().filter(|b| b.loaded) {
                if let ObjectSpec::WorldRef {alias, spec} = &mut b.spec {
                    let id = content.resolve_world_ref(*alias);
                    if id != *alias {
                        let (owner, peer) = reference_owner(b.gameplay_owner);
                        if sim.world.peek(FormId(id)).is_some_and(|s| (s.extra.owner, s.owner_peer) != (owner, peer)) {
                            if let Ok(s) = sim.world.get(FormId(id)) {
                                s.extra.owner = owner;
                                s.owner_peer = peer;
                            }
                        }
                        if b.restore_values {
                            if let Ok(reference) = sim.world.get(FormId(id)) {
                                reference.actor_values.extend(b.object.actor_values.clone());
                                b.restore_values = false;
                            }
                        }
                        if let Some(reference) = sim.world.peek(FormId(id)) {
                            if !b.restore_values && reference.actor_values != b.object.actor_values {
                                b.object.actor_values = reference.actor_values.iter()
                                    .filter(|(name,value)| name.len() <= 64 && value.is_finite())
                                    .take(128).map(|(name,value)| (name.clone(), *value)).collect();
                            }
                            spec.position = reference.pos;
                            spec.rotation = reference.rot;
                            spec.scale = reference.scale.unwrap_or(1.0);
                            spec.cell = reference.cell.map(|c| c.0);
                        }
                    }
                }
            }
        }
        if let Some(phys) = phys.as_deref_mut() {
            let guest = st.coop_guest_mode;
            let main_id = phys.instance;
            if st.hosting {
                st.doors.here = Some(match phys.space {
                    crate::phys::cells::Space::Exterior => SavedObjectSpace::Exterior(phys.worldspace),
                    crate::phys::cells::Space::Interior(id) => SavedObjectSpace::Interior(id),
                });
            }
            if let Some(feet)=st.doors.declared_hold(){
                place_dismounted_player(phys,&mut player,feet);
                phys.codemod_set_velocity(PLAYER_REF,[0.;3]);
            }
            let Phase2dState { vehicles, attachments, doors, .. } = &mut *st;
            let seats = attachments.active().then_some(&*attachments);
            if let Some(a) = seats {
                // Nonvehicle seats bypass the player's normal movement loop. Queue
                // the same fixed steps for next Input, including zero on a redraw.
                use crate::codemod_p2b::{Phase2bEvent, Phase2bHook};
                let tick = a.post_physics(phys, &mut npc_seat_updates, doors);
                if let (Some((feet, velocity, grounded)), Some(hooks)) = (
                    tick, hooks.as_mut().filter(|q| running
                        && q.wants(Phase2bHook::MovementTick)),
                ) {
                    let now = phys.world.steps();
                    let steps = (now - hooks.answered_tick(now)).min(u64::from(phys.world.params.max_substeps));
                    for _ in 0..steps {
                        hooks.push(Phase2bEvent::MovementTick {
                            actor: FormId::PLAYER_REF, dt: phys.world.params.dt, feet, velocity,
                            grounded: grounded && !seat.off_ground(), swimming: false, sliding: false, wall_normal: None,
                        });
                    }
                }
            }
            // 1. Read committed telemetry from PhysWorld.
            for v in vehicles.values_mut() {
                v.contact = None;
                if guest {
                    v.advance_remote_pivots(time.delta_secs());
                }
                if v.remote_controls.is_some() {
                    v.remote_age += time.delta_secs();
                    if v.remote_age > 0.4 {
                        v.remote_controls = Some(VehicleControls {
                            brake: 1.0, handbrake: true, ..VehicleControls::default()
                        });
                    }
                }
                let Some(id) = v.body else { continue };
                let Some(phys) = phys.owner_mut(staged.as_deref_mut(), id) else { continue };
                let offscreen = id != main_id;
                if offscreen && v.object.is_none() { v.origin.get_or_insert(phys.worldspace); }
                if let Some((rpos, rrot, rspeed)) = v.remote_pose_override {
                    v.last_state.pos = rpos;
                    v.last_state.rot = rrot;
                    v.last_state.speed_kmh = rspeed;
                } else if guest || v.teleport.is_some() {
                    // A co-op proxy stays at the host's last pose, a moved vehicle at its new one.
                } else if let Some(tel) = phys.world.vehicle_state(v.phys_id) {
                    v.solved = Some(SolvedCar { owner: id, pos: tel.pos, rot: tel.rot });
                    if let Some(pivots) = v.pivots.as_mut() {
                        for (node, pivot) in pivots {
                            if let Some(part) = v.part_transforms.get_mut(node) {
                                *part = pivot.advance(time.delta_secs().clamp(0., 0.25));
                            }
                        }
                    }
                    v.last_gear = tel.gear;
                    v.wheel_speeds.clear();
                    v.wheel_speeds.extend(tel.wheels.iter().map(|w| w.spin_speed));
                    v.last_state = VehicleState {
                        pos: tel.pos,
                        rot: tel.rot,
                        linear_vel: tel.linear_vel,
                        angular_vel: tel.angular_vel,
                        speed_kmh: tel.speed_kmh,
                        rpm: tel.rpm,
                        altitude: tel.altitude,
                        submerged: tel.submerged,
                        surface: tel.dominant_surface().as_str(),
                        wheels: tel
                            .wheels
                            .into_iter()
                            .map(|w| WheelState {
                                grounded: w.grounded,
                                slip: w.slip,
                                surface: w.surface.as_str(),
                                travel: w.travel,
                                contact_pos: w.contact_pos,
                                spin_rad: w.spin_rad,
                            })
                            .collect(),
                    };
                    // Draw the chassis between its poses before and after the last physics
                    // step (the engine's own per-body record), so frames with zero or two
                    // steps do not jump.
                    // An extra solver keeps the same clock: its driver sees this pose too.
                    if let Some((pos, rot)) =
                        phys.world.drawn_vehicle_pose(v.phys_id, phys.draw_alpha())
                    {
                        v.last_state.pos = pos;
                        v.last_state.rot = rot;
                    }
                }
                // Keep mounted player & NPCs locked to authoritative seat pose.
                for (idx, occ) in v.seats.iter().enumerate() {
                    let Some(actor) = occ else { continue };
                    let local = v
                        .spec
                        .seats
                        .get(idx)
                        .map(|s| s.local_pos)
                        .unwrap_or([0.0, 0.0, 20.0]);
                    let attached = seats.and_then(|a| a.vehicle_pose(*actor, (v.last_state.pos, v.last_state.rot)));
                    let world_pos = attached.map_or_else(
                        || transform_point(v.last_state.pos, v.last_state.rot, local), |p| p.pos);
                    if *actor == PLAYER_REF {
                        if offscreen { continue; }
                        // Between the two places of a door trip the seat is still at the
                        // place left: the rider waits at the arrival, as in
                        // `pre_physics_vehicles`, or the arrival's cells unload again.
                        let world_pos = doors.arrival_hold(v.token).unwrap_or(world_pos);
                        seat.seated = true;
                        seat.aloft = v.aloft();
                        seat.speed = Vec3::from_array(v.last_state.linear_vel).length();
                        attachments::lock_player(phys, &mut player, &mut seat, world_pos);
                        let fwd = rotate_vec3_by_quat(v.last_state.rot, [0.0, 1.0, 0.0]);
                        let right = rotate_vec3_by_quat(v.last_state.rot, [1.0, 0.0, 0.0]);
                        if attached.is_none() && fwd[0].hypot(fwd[1]) > 1e-4 {
                            player.heading = fwd[0].atan2(fwd[1]).rem_euclid(std::f32::consts::TAU);
                        }
                        let grounded = !v.aloft();
                        seated_player_tick = Some((world_pos, v.last_state.linear_vel, grounded));
                        if matches!(v.spec.drive_kind, DriveKind::Wheeled) {
                            let mut f_sum = 0.0f32;
                            let mut f_cnt = 0u32;
                            let mut r_sum = 0.0f32;
                            let mut r_cnt = 0u32;
                            for (wi, ws) in v.last_state.wheels.iter().enumerate() {
                                let is_front = v
                                    .spec
                                    .wheels
                                    .get(wi)
                                    .map(|w| w.steerable)
                                    .unwrap_or(wi < 2);
                                if is_front {
                                    f_sum += ws.slip;
                                    f_cnt += 1;
                                } else {
                                    r_sum += ws.slip;
                                    r_cnt += 1;
                                }
                            }
                            let slip_f = if f_cnt > 0 { f_sum / f_cnt as f32 } else { 0.0 };
                            let slip_r = if r_cnt > 0 { r_sum / r_cnt as f32 } else { 0.0 };
                            let pitch_deg = fwd[2].clamp(-1.0, 1.0).asin().to_degrees();
                            let roll_deg = (-right[2]).clamp(-1.0, 1.0).asin().to_degrees();
                            car_log_sample = Some((
                                v.last_state.speed_kmh / 3.6,
                                v.last_gear,
                                v.last_state.rpm,
                                slip_f,
                                slip_r,
                                roll_deg,
                                pitch_deg,
                                v.controls.handbrake,
                                v.last_state.surface,
                            ));
                        }
                    } else if doors.arrival_hold(v.token).is_none() {
                        // Between the two places the door writes where they are.
                        npc_seat_updates.push((*actor, world_pos));
                        if offscreen {
                            let grid = fnv_world::cell_of(world_pos[0], world_pos[1]);
                            if let Some(cell) = place.get()
                                .and_then(|p| p.play.index.worldspaces.get(&phys.worldspace))
                                .and_then(|w| w.grid.get(&grid)).copied() {
                                rider_cells.push((*actor, FormId(cell)));
                            }
                        }
                    }
                }
            }

            st.drain_car_events(phys, p2c.as_deref(), &mut impacts_to_dispatch);
            for p in phys.other_worlds(staged.as_deref_mut()) {
                let mut events = Vec::new();
                st.drain_car_events(p, p2c.as_deref(), &mut events);
                if !events.is_empty() { away_events.push((p.instance, events)); }
            }
        }
        for (owner, event) in st.pending_joint_broken_events.drain(..) {
            let known = |id: Instance| {
                let (main, staged) = (phys.as_deref_mut()?, staged.as_deref_mut());
                (id != main.instance && main.owner_mut(staged, id).is_some()).then_some(id)
            };
            if let Some(id) = owner.and_then(known) {
                away_events.push((id, vec![event]));
            } else {
                impacts_to_dispatch.push(event);
            }
        }

        // 3. Collect pending trunk opens & cleanups.
        let pending_trunks = std::mem::take(&mut st.pending_trunk_open);
        trunks_to_open.extend(pending_trunks.into_iter().filter(|(_, t)| {
            st.vehicles.get(t).is_some_and(|v| !v.parked)
        }));
        trunks_to_cleanup = std::mem::take(&mut st.pending_cleanup_trunks);
        npc_dismount_updates = std::mem::take(&mut st.pending_npc_dismount_poses);
    }

    // 3b. Emit 2 Hz telemetry log while the player drives a wheeled car.
    if let Some((speed_mps, gear, rpm, slip_f, slip_r, roll_deg, pitch_deg, handbrake, surface)) =
        car_log_sample
    {
        *car_log_timer += time.delta_secs();
        if *car_log_timer >= 0.5 {
            *car_log_timer -= 0.5;
            info!(
                "mod car: speed={:.2} gear={} rpm={:.0} slip_f={:.3} slip_r={:.3} roll={:.1} pitch={:.1} handbrake={} surface={surface}",
                speed_mps,
                gear,
                rpm,
                slip_f,
                slip_r,
                roll_deg,
                pitch_deg,
                if handbrake { 1 } else { 0 }
            );
        }
    } else {
        *car_log_timer = 0.5;
    }

    // 4. Apply NPC seat/dismount positions, trunk creation/opening, and trunk cleanup in SimState.
    if let Some(sim) = sim.as_deref_mut() {
        for (npc, pos) in npc_seat_updates.into_iter().chain(npc_dismount_updates) {
            if let Ok(r) = sim.world.get(FormId(npc)) {
                r.pos = pos;
            }
        }
        for (npc, cell) in rider_cells {
            if let Ok(r) = sim.world.get(FormId(npc)) { r.cell = Some(cell); }
        }
        for (owner, token) in trunks_to_open {
            let Some(fid) = ensure_vehicle_trunk(&bridge, sim, token, Some(&owner)) else { continue };
            if *state.get() == crate::PlayState::Playing {
                open_container.write(crate::OpenContainer { container: fid.0 });
            }
        }
        bridge.keep_own_trunks(sim);
        for (base, tid, world_id) in trunks_to_cleanup {
            if let Some(fid) = tid.map(FormId) {
                let owned_here = world_id == Some(sim.world.instance_id())
                    && sim.world.is_transient_reference(fid)
                    && sim.world.peek(fid).is_some_and(|reference| reference.base == FormId(base));
                if owned_here {
                    if let Some(am) = active_menu.as_deref_mut() {
                        if am.0.as_ref().is_some_and(|m| {
                            matches!(m.mode, crate::menu::Mode::Container(id) if id == fid)
                        }) {
                            am.0 = None;
                            if *state.get() == crate::PlayState::Menu {
                                next_state.set(crate::PlayState::Playing);
                            }
                        }
                    }
                    let _ = sim.world.remove_all_items(fid);
                    let _ = sim.world.set_deleted(fid, true);
                }
            }
            if !bridge.lock().vehicles.values().any(|v| v.trunk_base == Some(base)) {
                sim.forms.remove_runtime_base(FormId(base));
            }
        }
    }

    // No bridge lock across callbacks. A ray must see the contact's road.
    for (id, events) in away_events {
        let (Some(rt), Some(sim), Some(main)) = (
            script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim.as_deref_mut(), phys.as_deref_mut(),
        ) else { continue };
        let Some(p) = main.owner_mut(staged.as_deref_mut(), id) else { continue };
        let at = place.get().map(|mut at| { at.worldspace = p.worldspace; at });
        let reach = crate::script::WorldReach::new(Some(p), at);
        crate::codemods::dispatch_events_v02(rt, sim, reach, events);
    }

    // A running world still owes seated controllers their steps, just as on foot.
    // The input snapshot is neutral in Menu and Dialogue.
    let dt = time.delta_secs().clamp(0.0, 0.25);
    if !impacts_to_dispatch.is_empty() || (running && seated_player_tick.is_some()) {
        if let (Some(rt), Some(sim)) = (
            script.as_deref_mut().and_then(|s| s.rt.as_mut()),
            sim.as_deref_mut(),
        ) {
            let mut events = impacts_to_dispatch;
            if running {
                if let Some((feet, velocity, grounded)) = seated_player_tick {
                    if let Some(hooks) = hooks.as_mut() {
                        hooks.answer_directly();
                    }
                    events.push(EventV02::MovementTick {
                        actor: PLAYER_REF,
                        dt,
                        feet,
                        velocity,
                        grounded,
                        swimming: false,
                        sliding: false,
                        wall_normal: None,
                    });
                }
            }
            // The mods' rays and searches answer here as in the tick on foot.
            let reach = phys.as_deref_mut().and_then(|phys| place.reach(phys));
            crate::codemods::dispatch_events_v02(rt, sim, reach, events);
        }
    }
}

pub struct CodemodPhase2dPlugin;

impl Plugin for CodemodPhase2dPlugin {
    fn build(&self, app: &mut App) {
        crate::ScriptStep::CodeModVehicles.configure(app);
        app.init_resource::<crate::coop_vehicles::CoopVehicles>();

        app.add_systems(
            Update,
            (
                attachments::follow.in_set(AttachmentFrame)
                    .after(crate::PlaySet::Input).after(crate::player::MoveStep::Scripts).before(crate::PlaySet::Physics)
                    .run_if(|bridge: Option<Res<Phase2dBridge>>| {
                        bridge.as_deref().is_some_and(Phase2dBridge::attachments_active)
                    }),
                pre_physics_vehicles
                    .in_set(crate::PlaySet::Input),
                post_physics_vehicles
                    .in_set(crate::ScriptStep::CodeModVehicles)
                    .after(crate::PlaySet::Physics),
                // The host's vehicles and trunks shared in co-op (after this frame's trunk opens).
                crate::coop_vehicles::sync
                    .in_set(crate::ScriptStep::CodeModVehicles)
                    .after(post_physics_vehicles),
                (surfaces::link, crate::coop_surfaces::sync)
                    .chain()
                    .in_set(crate::ScriptStep::CodeModVehicles)
                    .after(post_physics_vehicles)
                    .after(crate::coop_vehicles::sync),
            )
                .run_if(crate::codemods::host_active_or_standalone),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod persistent_objects;
    mod general_objects;
    mod actor_anchors;
    mod rig_collision_tests;
    mod surfaces;
    use bevy::ecs::system::RunSystemOnce;
    use fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
    use fnv_codemod::phase2d::{SeatRole, SeatSpec};

    pub(super) fn owner(mod_id: &str) -> OwnerScope {
        OwnerScope::new(SessionEpoch(1), mod_id, InstanceGeneration(1), TierKind::Gameplay)
    }

    pub(super) fn sample_spec(with_trunk: bool) -> VehicleSpec {
        VehicleSpec {
            vehicle_key: "buggy".into(),
            name: "Buggy".into(),
            asset: "assets/buggy.glb".into(),
            drive_kind: DriveKind::Wheeled,
            mass: 900.0,
            half_extents: [42.0, 84.0, 14.0],
            com_offset: [0.0, 0.0, -8.0],
            wheels: vec![],
            seats: vec![SeatSpec {
                role: SeatRole::Driver,
                local_pos: [-16.0, -6.0, 16.0],
                exit_offset: [-98.0, 0.0, 28.0],
            }],
            trunk_capacity: with_trunk.then_some(250.0),
            tuning: None,
        }
    }

    fn suspension_spec() -> VehicleSpec {
        let mut spec = sample_spec(false);
        spec.wheels = vec![fnv_codemod::phase2d::WheelSpec {
            mount: [20.0, 30.0, -10.0],
            radius: 22.0,
            travel: 24.0,
            stiffness: 24_000.0,
            damping: 3_200.0,
            steerable: true,
            driven: true,
            max_steer_rad: 0.5,
            grip: 1.0,
        }; 4];
        spec
    }

    #[test]
    fn armor_preserves_rest_compression_and_damping_ratio() {
        let spec = suspension_spec();
        let spawn = |tier| to_phys_spawn_spec(&spec, [0.0; 3], [0.0, 0.0, 0.0, 1.0], 0, tier);
        let base = spawn(0);
        let armored = spawn(3);
        assert_eq!(base.mass, spec.mass);
        assert_eq!(base.wheels[0].stiffness, spec.wheels[0].stiffness);
        assert_eq!(base.wheels[0].damping, spec.wheels[0].damping);
        assert_eq!(armored.mass, spec.mass * 1.3);
        let ride = |s: &VehicleSpawnSpec, w: &PhysWheelSpec| {
            let m = s.mass / s.wheels.len() as f32;
            (m * 9.81 / w.stiffness, w.damping / (2.0 * (w.stiffness * m).sqrt()))
        };
        for (a, b) in base.wheels.iter().zip(&armored.wheels) {
            let (sag, ratio) = ride(&base, a);
            let (new_sag, new_ratio) = ride(&armored, b);
            assert!((sag - new_sag).abs() < 1e-6);
            assert!((ratio - new_ratio).abs() < 1e-6);
        }
    }

    #[test]
    fn restored_armor_scales_the_original_definition_once_per_spawn() {
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let bridge = Phase2dBridge::new();
        let own = owner("ride-mod");
        let token = HandleToken::new(1).unwrap();
        let spec = suspension_spec();
        let spawn = || bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec.clone() },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token, vehicle_key: spec.vehicle_key.clone(),
                    pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        spawn();
        bridge.set_vehicle_customization(token, VehicleCustomization {
            owner: crate::vehicle_custom::VehicleOwner::None,
            engine_stage: 2, armor_tier: 3, storage_tier: 0,
            bobble_asset: None, bobble_marker: None,
        });
        for _ in 0..2 {
            let section = bridge.build_save_section(&sim).unwrap();
            bridge.restore_from_save(Some(section));
            spawn();
            let state = bridge.lock();
            let v = &state.vehicles[&token];
            let s = to_phys_spawn_spec(&v.spec, v.last_state.pos, v.last_state.rot, v.engine_stage, v.armor_tier);
            assert_eq!(s.mass, spec.mass * 1.3);
            assert_eq!(s.wheels[0].stiffness, spec.wheels[0].stiffness * 1.3);
            assert_eq!(s.wheels[0].damping, spec.wheels[0].damping * 1.3);
        }
    }

    #[test]
    fn stale_trunk_cleanup_does_not_touch_replacement_world_references() {
        use crate::codemods::m3b_tests::{discover, installed, script_app, sim};
        use crate::script::ScriptState;
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        installed(&home, "trunk-fixture", &["ui"], &[]);
        let bridge = Phase2dBridge::new();
        let own = owner("vehicle-a");
        let token = HandleToken::new(1).unwrap();
        let commands = || [
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::DefineVehicle { spec: sample_spec(true) } },
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::SpawnVehicle {
                token, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
            }},
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::OpenVehicleTrunk { token } },
        ];
        let mut app = script_app(discover(&home), ScriptState::over_no_plugins());
        app.init_resource::<crate::furniture::PlayerSeat>()
            .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(State::new(crate::PlayState::Playing))
            .init_resource::<NextState<crate::PlayState>>()
            .insert_resource(bridge.clone());
        let world = app.world_mut();
        // Capture an incoming save with an ordinary container before starting the
        // outgoing world; both worlds allocate their first dynamic reference alike.
        let mut incoming = sim();
        let ordinary_base = FormId(0x1235);
        incoming.forms.upsert_runtime_base(BaseForm {
            id: ordinary_base, sig: *b"CONT", edid: None, name: None, script: None, prompt: None,
            voice_filter: false, data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
        });
        let incoming_id = incoming.world.place(ordinary_base, None, [0.0; 3], [0.0; 3], 1).unwrap();
        incoming.world.inventory_mut(incoming_id).unwrap().add(FormId(0x1234), 7);
        let incoming_save = {
            let mut script = world.resource_mut::<ScriptState>();
            crate::script::with_world(script.rt.as_mut().unwrap(), &mut incoming, |rt| rt.game.snapshot())
        };
        bridge.apply_actions(&commands());
        world.run_system_once(post_physics_vehicles).unwrap();
        let old = FormId(bridge.test_trunk_id(token).unwrap());
        let old_base = FormId(bridge.lock().vehicles[&token].trunk_base.unwrap());
        assert_eq!(old, incoming_id);
        bridge.restore_from_save(None);
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            sim.forms.upsert_runtime_base(BaseForm {
                id: ordinary_base, sig: *b"CONT", edid: None, name: None, script: None, prompt: None,
                voice_filter: false, data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
            });
            let mut script = world.resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().restore_save(&mut sim, incoming_save).unwrap();
        });
        world.insert_resource(State::new(crate::PlayState::Menu));
        world.insert_resource(crate::menu::ActiveMenu(Some(crate::menu::model::MenuModel::test_empty(crate::menu::Mode::Container(old)))));
        world.run_system_once(post_physics_vehicles).unwrap();
        assert!(matches!(world.resource::<crate::menu::ActiveMenu>().0.as_ref().map(|m| &m.mode), Some(crate::menu::Mode::Container(id)) if *id == old));
        assert_eq!(world.resource::<crate::sim::SimState>().world.inspect_inventory(old).unwrap().iter().collect::<Vec<_>>(), vec![(FormId(0x1234), 7)]);
        assert!(world.resource::<crate::sim::SimState>().forms.get(old_base).is_none());
        {
            let mut sim = world.resource_mut::<crate::sim::SimState>();
            sim.world.number_created_from(old.0 + 1);
        }
        world.insert_resource(State::new(crate::PlayState::Playing));
        // A newly opened trunk in another restored world may reuse the old numeric ID.
        bridge.apply_actions(&commands());
        world.run_system_once(post_physics_vehicles).unwrap();
        let old = FormId(bridge.test_trunk_id(token).unwrap());
        let old_base = FormId(bridge.lock().vehicles[&token].trunk_base.unwrap());
        let mut older_world = sim();
        let mut older_save = {
            let mut script = world.resource_mut::<ScriptState>();
            crate::script::with_world(script.rt.as_mut().unwrap(), &mut older_world, |rt| rt.game.snapshot())
        };
        older_save.sim.next_dynamic = old.0;
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            ride_power: Vec::new(),
            version: 1, vehicles: vec![SavedCodemodVehicle {
                object: None,
                mod_id: "vehicle-a".into(), vehicle_key: "buggy".into(), pos: [0.0; 3],
                rot: [0.0, 0.0, 0.0, 1.0], trunk_items: vec![SavedVehicleTrunkItem { item: 0x1234, count: 9, ..Default::default() }],
                owner_kind: None, owner_id: None, power_limit: None, engine_stage: 0, bobblehead: false,
                armor_tier: 0, storage_tier: 0, paint_rgb: None, paint_stage: 0,
                paint_material: None, paint_dir: None, dents: Vec::new(),
            }],
        }));
        world.resource_scope(|world, mut sim: Mut<crate::sim::SimState>| {
            use fnv_sim::forms::{Item, ItemKind};
            sim.forms.upsert_runtime_base(BaseForm {
                id: FormId(0x1234), sig: *b"MISC", edid: None, name: None, script: None, prompt: None, voice_filter: false,
                data: BaseData::Item(Item { kind: ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5),
                    slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
                    armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None,
                    weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false,
                    thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None,
                    cant_be_taken: false, modulates_voice: false, weapon_traits: None }),
            });
            let mut script = world.resource_mut::<ScriptState>();
            script.rt.as_mut().unwrap().restore_save(&mut sim, older_save).unwrap();
        });
        world.insert_resource(crate::menu::ActiveMenu(Some(crate::menu::model::MenuModel::test_empty(crate::menu::Mode::Container(old)))));
        bridge.apply_actions(&commands());
        world.run_system_once(post_physics_vehicles).unwrap();
        assert_eq!(bridge.test_trunk_id(token), Some(old.0));
        assert_eq!(world.resource::<crate::sim::SimState>().world.inspect_inventory(old).unwrap().iter().collect::<Vec<_>>(), vec![(FormId(0x1234), 9)]);
        assert!(matches!(world.resource::<crate::menu::ActiveMenu>().0.as_ref().map(|m| &m.mode), Some(crate::menu::Mode::Container(id)) if *id == old));
        let new_base = FormId(bridge.lock().vehicles[&token].trunk_base.unwrap());
        assert_ne!(new_base, old_base);
        assert!(world.resource::<crate::sim::SimState>().forms.get(old_base).is_none());
        assert!(world.resource::<crate::sim::SimState>().forms.get(new_base).is_some());
    }

    #[test]
    fn trunk_open_retry_snapshot_and_restore_keep_only_vehicle_section() {
        use crate::codemods::m3b_tests::{discover, installed, script_app};
        use crate::script::ScriptState;
        use fnv_sim::forms::{Item, ItemKind};
        let tmp = tempfile::tempdir().unwrap();
        let home = fnv_install::EngineHome::new(tmp.path());
        installed(&home, "trunk-fixture", &["ui"], &[]);
        let bridge = Phase2dBridge::new();
        let own = owner("vehicle-a");
        let other = owner("vehicle-b");
        let token = HandleToken::new(1).unwrap();
        let other_token = HandleToken::new(2).unwrap();
        let item_id = FormId(0x1234);
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            ride_power: Vec::new(),
            version: 1,
            vehicles: vec![SavedCodemodVehicle {
                object: None,
                mod_id: "vehicle-a".into(), vehicle_key: "buggy".into(),
                pos: [1.0, 2.0, 3.0], rot: [0.0, 0.0, 0.0, 1.0],
                trunk_items: vec![SavedVehicleTrunkItem { item: item_id.0, count: 7, ..Default::default() }],
                owner_kind: None, owner_id: None, power_limit: None, engine_stage: 0, bobblehead: false,
                armor_tier: 0, storage_tier: 0, paint_rgb: None, paint_stage: 0,
                paint_material: None, paint_dir: None, dents: Vec::new(),
            }],
        }));
        for (scope, tok) in [(own.clone(), token), (other.clone(), other_token)] {
            bridge.apply_actions(&[
                Phase2dAction::Command { owner: scope.clone(), command: Phase2dCommand::DefineVehicle { spec: sample_spec(true) } },
                Phase2dAction::Command { owner: scope, command: Phase2dCommand::SpawnVehicle {
                    token: tok, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
                }},
            ]);
        }
        let mut app = script_app(discover(&home), ScriptState::over_no_plugins());
        app.init_resource::<crate::furniture::PlayerSeat>()
            .insert_resource(crate::player::Player { heading: 0.0, pitch: 0.0, eye_height: 0.0, feet: [0.0; 3], body_eye: None, body_view: None, placed: None })
            .insert_resource(State::new(crate::PlayState::Playing))
            .init_resource::<NextState<crate::PlayState>>()
            .insert_resource(bridge.clone());
        let world = app.world_mut();
        let open = |owner: OwnerScope, token| Phase2dAction::Command {
            owner, command: Phase2dCommand::OpenVehicleTrunk { token },
        };
        let base = bridge.lock().vehicles[&token].trunk_base.unwrap();
        // The saved item's base is there but is no item: the trunk stays shut.
        world.resource_mut::<crate::sim::SimState>().forms.upsert_runtime_base(BaseForm {
            id: item_id, sig: *b"CONT", edid: None, name: None, script: None, prompt: None,
            voice_filter: false, data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
        });
        bridge.apply_actions(&[open(own.clone(), token)]);
        world.run_system_once(post_physics_vehicles).unwrap();
        assert!(bridge.test_trunk_id(token).is_none());
        assert!(!bridge.lock().vehicles[&token].trunk_initialized);
        assert_eq!(bridge.build_save_section(world.resource::<crate::sim::SimState>()).unwrap().vehicles[0].trunk_items[0].count, 7);
        assert!(world.resource::<crate::sim::SimState>().forms.get(FormId(base)).is_none());
        assert_eq!(world.resource::<Messages<crate::OpenContainer>>().len(), 0);

        let ordinary = {
        let mut sim = world.resource_mut::<crate::sim::SimState>();
        sim.forms.upsert_runtime_base(BaseForm {
            id: item_id, sig: *b"MISC", edid: None, name: None, script: None, prompt: None, voice_filter: false,
            data: BaseData::Item(Item { kind: ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5),
                slots: None, projectile: None, health: None, non_playable: false, cant_drop: false,
                armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None,
                weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false,
                thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None,
                cant_be_taken: false, modulates_voice: false, weapon_traits: None }),
        });
        // An ordinary dynamic container must remain in generic snapshots.
        let ordinary_base = FormId(0x1235);
        sim.forms.upsert_runtime_base(BaseForm {
            id: ordinary_base, sig: *b"CONT", edid: None, name: None, script: None, prompt: None,
            voice_filter: false, data: BaseData::Container(fnv_sim::forms::Container { respawns: false, entries: vec![] }),
        });
        sim.world.place(ordinary_base, None, [0.0; 3], [0.0; 3], 1).unwrap()
        };
        bridge.apply_actions(&[open(own.clone(), token), open(other.clone(), other_token)]);
        world.run_system_once(post_physics_vehicles).unwrap();
        let first = FormId(bridge.test_trunk_id(token).unwrap());
        let second = FormId(bridge.test_trunk_id(other_token).unwrap());
        assert_ne!(first, second);
        {
            let mut sim = world.resource_mut::<crate::sim::SimState>();
            sim.world.set_carry_bonus(first, 4.0);
            sim.world.set_carry_bonus(ordinary, 5.0);
        }
        let sim = world.resource::<crate::sim::SimState>();
        assert_eq!(sim.world.inspect_inventory(first).unwrap().iter().collect::<Vec<_>>(), vec![(item_id, 7)]);
        let snapshot = sim.world.snapshot();
        assert!(snapshot.refs.contains_key(&ordinary));
        assert!(!snapshot.refs.contains_key(&first) && !snapshot.refs.contains_key(&second));
        assert_eq!(snapshot.carry_bonus.get(&ordinary), Some(&5.0));
        assert!(!snapshot.carry_bonus.contains_key(&first));
        let saved = bridge.build_save_section(sim).unwrap();
        assert_eq!(saved.version, 1);
        assert_eq!(saved.vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().trunk_items[0].count, 7);
        assert_eq!(saved.vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().pos, [1.0, 2.0, 3.0]);
        bridge.apply_actions(&[Phase2dAction::Scope(fnv_codemod::ScopeEvent::OwnerRetired {
            owner: own.clone(), reason: fnv_codemod::RetireReason::Unload, targets: vec![], released: vec![],
        })]);
        world.run_system_once(post_physics_vehicles).unwrap();
        let sim = world.resource::<crate::sim::SimState>();
        assert!(sim.world.snapshot().refs.contains_key(&ordinary));
        assert!(!sim.world.snapshot().deleted_created.contains_key(&first));
        assert!(sim.world.inspect_inventory(second).is_ok());
        let encoded = serde_json::to_vec(&saved).unwrap();
        let decoded: CodemodVehiclesSection = serde_json::from_slice(&encoded).unwrap();
        bridge.restore_from_save(Some(decoded));
        assert_eq!(bridge.lock().saved_vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().trunk_items[0].count, 7);
        world.run_system_once(post_physics_vehicles).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::DefineVehicle { spec: sample_spec(true) } },
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::SpawnVehicle {
                token, vehicle_key: "buggy".into(), pos: [0.0; 3], rot: [0.0, 0.0, 0.0, 1.0],
            }},
            open(own, token),
        ]);
        world.run_system_once(post_physics_vehicles).unwrap();
        let restored = FormId(bridge.test_trunk_id(token).unwrap());
        assert_ne!(restored, first);
        let sim = world.resource::<crate::sim::SimState>();
        assert_eq!(sim.world.inspect_inventory(restored).unwrap().iter().collect::<Vec<_>>(), vec![(item_id, 7)]);
        let section = bridge.build_save_section(sim).unwrap();
        assert_eq!(section.vehicles.iter().find(|v| v.mod_id == "vehicle-a").unwrap().trunk_items[0].count, 7);
    }

    #[test]
    fn passenger_pose_keeps_back_seat_exclusive_and_rejects_driver() {
        let bridge = Phase2dBridge::new();
        let own = owner("crew");
        let tok = HandleToken::new(1).unwrap();
        let mut spec = sample_spec(false);
        spec.seats.push(SeatSpec {
            role: SeatRole::Passenger,
            local_pos: [0., -60., 45.],
            exit_offset: [90., -60., 0.],
        });
        bridge.apply_actions(&[
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::DefineVehicle { spec } },
            Phase2dAction::Command { owner: own.clone(), command: Phase2dCommand::SpawnVehicle {
                token: tok, vehicle_key: "buggy".into(), pos: [0.; 3], rot: [0., 0., 0., 1.],
            }},
        ]);
        bridge.engine_mount_actor(tok, 0, PLAYER_REF).unwrap();
        bridge.engine_mount_actor(tok, 1, 99).unwrap();
        bridge.bind_remote_rider(tok, 2, 99);
        assert_eq!(bridge.local_seat(&own, tok), Some(0));
        assert!(bridge.passenger_pose(&own, tok, 0, [0.; 3], "").is_err());
        assert!(bridge.passenger_pose(&owner("other"), tok, 1, [0.; 3], "").is_err());
        let mut moves = 0;
        for pos in [[0., 20., 150.], [0., -60., 45.]] {
            let local_pos = bridge.passenger_pose(&own, tok, 1, pos, "").unwrap();
            bridge.apply_actions(&[Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SetPassengerPose { token: tok, seat: 1, local_pos },
            }]);
            assert_eq!(bridge.vehicles_snapshot()[0].seats[1].local_pos, pos);
            moves += 1;
            assert_eq!(bridge.vehicles_snapshot()[0].seat_moves.get(&1), Some(&moves));
            assert_eq!(bridge.remote_seat(&own, tok, 2), Some(1));
            assert!(bridge.engine_mount_actor(tok, 1, 100).is_err());
        }
        // A seat that follows a turning part a little at a time has not moved.
        for y in [-55., -50., -45., -40., -35.] {
            bridge.apply_actions(&[Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SetPassengerPose { token: tok, seat: 1, local_pos: [0., y, 45.] },
            }]);
        }
        assert_eq!(bridge.vehicles_snapshot()[0].seat_moves.get(&1), Some(&moves));
        bridge.engine_dismount_actor(tok, 99);
        assert_eq!(bridge.remote_seat(&own, tok, 2), None);
    }

    #[test]
    fn mount_validation_rejects_occupied_seat_oob_and_missing_trunk() {
        let bridge = Phase2dBridge::new();
        let own = owner("test-mod");
        let tok = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(false),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tok,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 0.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        // Out-of-bounds seat index rejected.
        assert!(bridge.validate_mount(&own, tok, 1, 0x14).is_err());
        // Missing trunk rejected.
        assert!(bridge.validate_open_trunk(&own, tok).is_err());
        // Seat 0 valid initially, then occupied by 0x14 -> another actor 0x99 rejected.
        assert!(bridge.validate_mount(&own, tok, 0, 0x14).is_ok());
        bridge.lock().vehicles.get_mut(&tok).unwrap().seats[0] = Some(0x14);
        assert!(bridge.validate_mount(&own, tok, 0, 0x99).is_err());
        assert!(bridge.validate_mount(&own, tok, 0, 0x14).is_ok());
    }

    #[test]
    fn save_reload_resave_without_opening_trunk_preserves_items_and_clears_prior_session() {
        let bridge = Phase2dBridge::new();
        let own = owner("wasteland-buggy");
        let tok1 = HandleToken::new(1).unwrap();
        // Restore saved vehicle with trunk items.
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            ride_power: Vec::new(),
            version: 1,
            vehicles: vec![SavedCodemodVehicle {
                object: None,
                mod_id: "wasteland-buggy".into(),
                vehicle_key: "buggy".into(),
                pos: [10.0, 20.0, 30.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                trunk_items: vec![SavedVehicleTrunkItem { item: 0x00015169, count: 7, ..Default::default() }],
                owner_kind: None,
                owner_id: None, power_limit: None,
                engine_stage: 0,
                bobblehead: false,
                armor_tier: 0,
                storage_tier: 0,
                paint_rgb: None,
                paint_stage: 0,
                paint_material: None,
                paint_dir: None,
                dents: Vec::new(),
            }],
        }));
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(true),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tok1,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        // Trunk was NEVER opened (`trunk_initialized == false`), yet restored_trunk_items must survive!
        let st = bridge.lock();
        let v = st.vehicles.get(&tok1).unwrap();
        assert_eq!(v.last_state.pos, [10.0, 20.0, 30.0]);
        assert!(!v.trunk_initialized);
        assert_eq!(v.restored_trunk_items.len(), 1);
        assert_eq!(v.restored_trunk_items[0].count, 7);
        drop(st);

        // Restoring a new save retires prior-session vehicles cleanly.
        bridge.restore_from_save(None);
        assert!(bridge.lock().vehicles.is_empty());
    }

    #[test]
    fn retire_vehicle_queues_npc_dismount_and_load_failure_reclaims_handle() {
        let bridge = Phase2dBridge::new();
        let own = owner("test-mod");
        let tok = HandleToken::new(42).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(true),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tok,
                    vehicle_key: "buggy".into(),
                    pos: [5.0, 6.0, 7.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        // Seat an NPC (non-player actor 0x104E83).
        bridge.lock().vehicles.get_mut(&tok).unwrap().seats[0] = Some(0x0010_4E83);
        bridge.report_load_failed(tok);
        let finished = bridge.drain_finished_handles();
        assert_eq!(finished, vec![(own, tok)]);
        let st = bridge.lock();
        assert!(st.vehicles.is_empty());
        assert_eq!(st.pending_dismount_actors.len(), 1);
        assert_eq!(st.pending_dismount_actors[0].actor, 0x0010_4E83);
    }

    #[test]
    fn build_save_section_bounds_vehicles_and_trunk_items_for_save_roundtrip() {
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let bridge = Phase2dBridge::new();

        // Pre-load 100 tombstones (some with >256 trunk items) plus 80 live vehicles => 180 > 128.
        let mut tombstones = Vec::new();
        for i in 0..100u32 {
            tombstones.push(SavedCodemodVehicle {
                object: None,
                mod_id: "uninstalled-mod".into(),
                vehicle_key: format!("tomb-{i}"),
                pos: [0.0, 0.0, 0.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                trunk_items: (1..=300u32)
                    .map(|item| SavedVehicleTrunkItem { item, count: 1, ..Default::default() })
                    .collect(),
                owner_kind: None,
                owner_id: None, power_limit: None,
                engine_stage: 0,
                bobblehead: false,
                armor_tier: 0,
                storage_tier: 0,
                paint_rgb: None,
                paint_stage: 0,
                paint_material: None,
                paint_dir: None,
                dents: Vec::new(),
            });
        }
        bridge.restore_from_save(Some(CodemodVehiclesSection {
            ride_power: Vec::new(),
            version: 1,
            vehicles: tombstones,
        }));

        let mut actions = Vec::new();
        for i in 0..80u32 {
            let mod_owner = owner(&format!("overflow-mod-{}", i / 8));
            let mut spec = sample_spec(true);
            spec.vehicle_key = format!("live-{i}");
            actions.push(Phase2dAction::Command {
                owner: mod_owner.clone(),
                command: Phase2dCommand::DefineVehicle { spec },
            });
            actions.push(Phase2dAction::Command {
                owner: mod_owner,
                command: Phase2dCommand::SpawnVehicle {
                    token: HandleToken::new(i as u64 + 1).unwrap(),
                    vehicle_key: format!("live-{i}"),
                    pos: [i as f32, 0.0, 10.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            });
        }
        bridge.apply_actions(&actions);
        // Give the first live vehicle >256 restored trunk items.
        {
            let mut st = bridge.lock();
            let first = st.vehicles.get_mut(&HandleToken::new(1).unwrap()).unwrap();
            first.restored_trunk_items = (1..=300u32)
                .map(|item| SavedVehicleTrunkItem { item, count: 2, ..Default::default() })
                .collect();
        }

        let section = bridge.build_save_section(&sim).expect("save section");
        assert_eq!(section.vehicles.len(), fnv_save::MAX_CODEMOD_SAVED_VEHICLES);
        // All 80 live vehicles must be emitted before tombstones.
        let live_count = section
            .vehicles
            .iter()
            .filter(|v| v.mod_id.starts_with("overflow-mod-"))
            .count();
        assert_eq!(live_count, 80);
        for v in &section.vehicles {
            assert!(v.trunk_items.len() <= fnv_save::MAX_CODEMOD_TRUNK_ITEMS);
        }

        let mut body = fnv_save::SaveBody::new((), fnv_save::EngineSnapshot::default());
        body.codemod_vehicles_v1 = Some(section);
        let bytes = serde_json::to_vec(&body).expect("serialize SaveBody");
        let parsed: fnv_save::SaveBody<()> =
            serde_json::from_slice(&bytes).expect("round-trip SaveBody must succeed within bounds");
        let rt = parsed.codemod_vehicles_v1.expect("vehicles section present");
        assert_eq!(rt.vehicles.len(), fnv_save::MAX_CODEMOD_SAVED_VEHICLES);
    }

    #[test]
    fn per_tick_command_queues_are_bounded() {
        let bridge = Phase2dBridge::new();
        let own = owner("spam-mod");
        let tok = HandleToken::new(1).unwrap();
        let mut actions = Vec::new();
        for i in 0..200u32 {
            actions.push(Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::MountActor {
                    token: tok,
                    seat_index: 0,
                    actor: i + 1,
                },
            });
            actions.push(Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DismountActor {
                    token: tok,
                    actor: i + 1,
                },
            });
            actions.push(Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::OpenVehicleTrunk { token: tok },
            });
        }
        bridge.apply_actions(&actions);
        let st = bridge.lock();
        assert_eq!(st.pending_mount.len(), MAX_PENDING_MOUNTS);
        assert_eq!(st.pending_dismount.len(), MAX_PENDING_DISMOUNTS);
        assert_eq!(st.pending_trunk_open.len(), MAX_PENDING_TRUNK_OPENS);
    }

    #[test]
    fn retire_vehicle_tears_down_coupled_joints_and_validates_winch_kind() {
        let bridge = Phase2dBridge::new();
        let own = owner("convoy-mod");
        let tractor = HandleToken::new(10).unwrap();
        let trailer = HandleToken::new(11).unwrap();
        let hitch = HandleToken::new(12).unwrap();
        let winch = HandleToken::new(13).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: sample_spec(false),
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: tractor,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 200.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: trailer,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 0.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::AttachVehicleJoint {
                    token: hitch,
                    spec: VehicleJointSpec {
                        kind: VehicleJointKind::Hitch,
                        vehicle_a: tractor,
                        target: VehicleJointTarget::Vehicle(trailer),
                        anchor_a: [0.0, -90.0, 0.0],
                        anchor_b: [0.0, 90.0, 0.0],
                        rest_length: 0.0,
                        break_force: 0.0,
                        winch_speed: 0.0,
                    },
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::AttachVehicleJoint {
                    token: winch,
                    spec: VehicleJointSpec {
                        kind: VehicleJointKind::Winch,
                        vehicle_a: tractor,
                        target: VehicleJointTarget::Vehicle(trailer),
                        anchor_a: [0.0, -90.0, 0.0],
                        anchor_b: [0.0, 90.0, 0.0],
                        rest_length: 120.0,
                        break_force: 50_000.0,
                        winch_speed: 60.0,
                    },
                },
            },
        ]);
        // Hitch rejects set_winch_length; winch accepts it.
        assert!(bridge.validate_winch_joint(&own, hitch).is_err());
        assert!(bridge.validate_winch_joint(&own, winch).is_ok());

        // Retiring the trailer tears down both coupled joints, emits broken events, and reclaims both handles.
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner: own.clone(),
            released: vec![(
                trailer,
                fnv_codemod::owned_handles::OwnedResource::new(
                    fnv_codemod::owned_handles::HandleKind::Vehicle,
                    0,
                ),
            )],
        })]);
        let finished = bridge.drain_finished_handles();
        assert_eq!(finished, vec![(own.clone(), hitch), (own, winch)]);
        let st = bridge.lock();
        assert!(st.joints.is_empty());
        assert_eq!(st.pending_joint_broken_events.len(), 2);
    }

    #[test]
    fn build_save_section_omits_non_finite_poses_and_preserves_valid_vehicles() {
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let bridge = Phase2dBridge::new();
        let own = owner("pose-mod");
        let bad_lin = HandleToken::new(1).unwrap();
        let bad_ang = HandleToken::new(2).unwrap();
        let overflow_ang = HandleToken::new(3).unwrap();
        let good = HandleToken::new(4).unwrap();

        let mut spec_bad_lin = sample_spec(false);
        spec_bad_lin.vehicle_key = "bad-lin".into();
        let mut spec_bad_ang = sample_spec(false);
        spec_bad_ang.vehicle_key = "bad-ang".into();
        let mut spec_overflow_ang = sample_spec(false);
        spec_overflow_ang.vehicle_key = "overflow-ang".into();
        let mut spec_good = sample_spec(false);
        spec_good.vehicle_key = "good".into();

        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_bad_lin },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: bad_lin,
                    vehicle_key: "bad-lin".into(),
                    pos: [f32::NAN, 0.0, 0.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_bad_ang },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: bad_ang,
                    vehicle_key: "bad-ang".into(),
                    pos: [10.0, 20.0, 30.0],
                    rot: [0.0, f32::INFINITY, 0.0, 1.0],
                },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_overflow_ang },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: overflow_ang,
                    vehicle_key: "overflow-ang".into(),
                    pos: [10.0, 20.0, 30.0],
                    rot: [1e20_f32, 0.0, 0.0, 0.0],
                },
            },
        ]);

        // When only invalid-pose vehicles exist, the entire section is cleanly omitted.
        assert!(bridge.build_save_section(&sim).is_none());

        // Add one valid sibling vehicle: only the valid vehicle is serialized and round-trips cleanly.
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: spec_good },
            },
            Phase2dAction::Command {
                owner: own,
                command: Phase2dCommand::SpawnVehicle {
                    token: good,
                    vehicle_key: "good".into(),
                    pos: [100.0, 200.0, 50.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);

        let section = bridge
            .build_save_section(&sim)
            .expect("valid sibling vehicle must survive omission of invalid poses");
        assert_eq!(section.vehicles.len(), 1);
        assert_eq!(section.vehicles[0].vehicle_key, "good");
        assert_eq!(section.vehicles[0].pos, [100.0, 200.0, 50.0]);

        let mut body = fnv_save::SaveBody::new((), fnv_save::EngineSnapshot::default());
        body.codemod_vehicles_v1 = Some(section);
        let bytes = serde_json::to_vec(&body).expect("serialize SaveBody");
        // Only the emitted vehicle poses are inspected: `game` and the default
        // engine snapshot legitimately serialize `null` elsewhere in the body.
        let doc: serde_json::Value = serde_json::from_slice(&bytes).expect("serialize SaveBody shape");
        assert!(doc["game"].is_null(), "control: base nulls stay outside the vehicle check");
        let vehicles = doc["codemod_vehicles_v1"]["vehicles"]
            .as_array()
            .expect("vehicle entries present");
        assert_eq!(vehicles.len(), 1);
        for vehicle in vehicles {
            let pos = vehicle["pos"].as_array().expect("vehicle pos array");
            let rot = vehicle["rot"].as_array().expect("vehicle rot array");
            assert_eq!(pos.len(), 3, "vehicle pos must have 3 components: {pos:?}");
            assert_eq!(rot.len(), 4, "vehicle rot must have 4 components: {rot:?}");
            assert!(
                pos.iter().all(|c| c.is_number()) && rot.iter().all(|c| c.is_number()),
                "serialized vehicle poses must not emit null floats: pos={pos:?} rot={rot:?}"
            );
        }
        let parsed: fnv_save::SaveBody<()> =
            serde_json::from_slice(&bytes).expect("round-trip SaveBody must succeed");
        let rt = parsed.codemod_vehicles_v1.expect("valid vehicle preserved");
        assert_eq!(rt.vehicles.len(), 1);
        assert_eq!(rt.vehicles[0].vehicle_key, "good");
    }

    fn spawn_dent_test_vehicle(bridge: &Phase2dBridge, own: &OwnerScope) -> HandleToken {
        let token = HandleToken::new(1).unwrap();
        bridge.apply_actions(&[
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::DefineVehicle { spec: sample_spec(false) },
            },
            Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token,
                    vehicle_key: "buggy".into(),
                    pos: [100.0, 200.0, 50.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ]);
        token
    }

    #[test]
    fn a_written_part_is_drawn_between_steps_and_kept_as_written() {
        let bridge = Phase2dBridge::new();
        let own = owner("wheels");
        let token = spawn_dent_test_vehicle(&bridge, &own);
        let write = |x: f32, tick: u64, alpha: f32| {
            bridge.apply_actions(&[Phase2dAction::Command {
                owner: own.clone(),
                command: Phase2dCommand::SetPartTransform {
                    token,
                    part_name: "wheel_fl".into(),
                    local_pos: [x, 0.0, 0.0],
                    local_rot: [0.0, 0.0, 0.0, 1.0],
                    local_scale: [1.0; 3],
                },
            }]);
            let mut snapshot = bridge.render_snapshot();
            let clock = crate::tick_interp::TickClock { tick, alpha };
            bridge.draw_parts(&mut snapshot, tick, clock, true, &mut |_, _, _, _| {});
            snapshot[0].part_transforms["wheel_fl"].local_pos[0]
        };
        assert_eq!(write(0.0, 1, 0.5), 0.0);
        assert!((write(10.0, 2, 0.5) - 5.0).abs() < 1e-4);
        assert_eq!(bridge.render_snapshot()[0].part_transforms["wheel_fl"].local_pos[0], 10.0);
    }

    #[test]
    fn model_transform_follows_the_defining_mod_and_its_key() {
        let bridge = Phase2dBridge::new();
        let own = owner("plates");
        spawn_dent_test_vehicle(&bridge, &own);
        assert_eq!(bridge.render_snapshot()[0].model, ModelTransform::default());
        let set = |who: &OwnerScope, key: &str| {
            bridge.apply_actions(&[Phase2dAction::Command {
                owner: who.clone(),
                command: Phase2dCommand::SetModelTransform {
                    vehicle_key: key.into(),
                    transform: ModelTransform {
                        scale: Some(70.0),
                        forward: Some(fnv_codemod::phase2d::ModelForward::PosX),
                    },
                },
            }]);
        };
        // Another mod's key of the same name, and another key, change nothing.
        set(&owner("other-mod"), "buggy");
        set(&own, "truck");
        assert_eq!(bridge.render_snapshot()[0].model, ModelTransform::default());
        set(&own, "buggy");
        assert_eq!(bridge.render_snapshot()[0].model.scale, Some(70.0));
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
            owner: own, reason: fnv_codemod::RetireReason::Unload, targets: vec![], released: vec![],
        })]);
        assert!(bridge.lock().model_transforms.keys().all(|(m, _)| m != "plates"));
    }

    #[test]
    fn ride_feel_is_per_handle_and_expires_with_owner() {
        use fnv_codemod::phase2d::RideFeel;
        let bridge = Phase2dBridge::new();
        let feel = RideFeel { damping: 1.2, ..default() };
        let set = |id, scope| Phase2dAction::Command {
            owner: scope,
            command: Phase2dCommand::SetRideFeel { token: HandleToken::new(id).unwrap(), feel },
        };
        bridge.apply_actions(&[set(1, owner("first")), set(2, owner("second"))]);
        assert_eq!(bridge.ride_feel(1), Some(feel));
        assert_eq!(bridge.ride_feel(3), None);
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
            owner: owner("first"), reason: fnv_codemod::RetireReason::Unload,
            targets: vec![], released: vec![],
        })]);
        assert_eq!(bridge.ride_feel(1), None);
        assert_eq!(bridge.ride_feel(2), Some(feel));
    }

    #[test]
    fn guest_props_follow_local_vehicle_binding_and_owner_retirement() {
        let bridge = Phase2dBridge::new();
        let own = owner("prop-mod");
        let vehicle = spawn_dent_test_vehicle(&bridge, &own);
        let token = HandleToken::new(2).unwrap();
        let (host, _) = bridge.coop_host_vehicles().pop().unwrap();
        bridge.set_coop_guest_mode(true);
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::AttachProp {
                vehicle,
                token,
                prop: VehicleProp {
                    asset: "assets/plate.glb".into(),
                    part: None,
                    local: fnv_codemod::phase2d::PropTransform {
                        translation: [0.; 3],
                        rotation: [0., 0., 0., 1.],
                        scale: [1.; 3],
                    },
                    visible: true,
                    tint: None,
                },
            },
        }]);
        assert!(bridge.render_snapshot().is_empty());
        assert_eq!(bridge.coop_apply_host_vehicle(&host), CoopBind::Bound(vehicle));
        assert!(bridge.render_snapshot()[0].props.contains_key(&token));
        assert!(bridge.coop_remove_host_vehicle(host.net));
        assert!(bridge.render_snapshot().is_empty());
        bridge.set_coop_guest_mode(false);
        assert!(bridge.render_snapshot()[0].props.contains_key(&token));
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
            owner: own, reason: fnv_codemod::RetireReason::Unload, targets: vec![], released: vec![],
        })]);
        assert!(bridge.render_snapshot().is_empty());
    }

    #[test]
    fn use_prompt_is_set_by_the_owning_mod_only() {
        let bridge = Phase2dBridge::new();
        let own = owner("plates");
        let token = spawn_dent_test_vehicle(&bridge, &own);
        assert_eq!(bridge.vehicles_snapshot()[0].use_prompt, VehicleUsePrompt::Default);
        let set = |who: &OwnerScope, prompt: VehicleUsePrompt| {
            bridge.apply_actions(&[Phase2dAction::Command {
                owner: who.clone(),
                command: Phase2dCommand::SetUsePrompt { token, prompt },
            }]);
        };
        set(&owner("other-mod"), VehicleUsePrompt::None);
        assert_eq!(bridge.vehicles_snapshot()[0].use_prompt, VehicleUsePrompt::Default);
        set(&own, VehicleUsePrompt::None);
        assert_eq!(bridge.vehicles_snapshot()[0].use_prompt, VehicleUsePrompt::None);
        set(&own, VehicleUsePrompt::Label("Pick Up".into()));
        assert_eq!(bridge.vehicles_snapshot()[0].use_prompt, VehicleUsePrompt::Label("Pick Up".into()));
    }

    #[test]
    fn impact_attribution_never_promotes_a_passenger_to_driver() {
        let bridge = Phase2dBridge::new();
        let token = spawn_dent_test_vehicle(&bridge, &owner("traffic"));
        let id = {
            let mut st = bridge.lock();
            let v = st.vehicles.get_mut(&token).unwrap();
            v.seats.push(Some(42));
            v.phys_id
        };
        assert_eq!(bridge.vehicle_hit_info(id).unwrap().2, None);
        bridge.lock().vehicles.get_mut(&token).unwrap().seats[0] = Some(PLAYER_REF);
        assert_eq!(bridge.vehicle_hit_info(id).unwrap().2, Some(PLAYER_REF));
    }

    #[test]
    fn hard_impact_dents_soft_bump_does_not_and_guests_never_dent() {
        let bridge = Phase2dBridge::new();
        let own = owner("dent-mod");
        let token = spawn_dent_test_vehicle(&bridge, &own);
        let mass = 900.0;
        let nose = [100.0, 284.0, 50.0];
        let out = [0.0, 1.0, 0.0];
        // 5 km/h bump: nothing.
        assert!(!bridge.lock().record_impact_dent(token, mass * 5.0 / 3.6, nose, out, None));
        // 25 km/h wall hit: one dent at the nose, stored vehicle-local.
        assert!(bridge.lock().record_impact_dent(token, mass * 25.0 / 3.6, nose, out, None));
        let dmg = bridge.vehicle_damage_snapshot()[0].1.clone();
        assert_eq!(dmg.dents.len(), 1);
        assert!((dmg.dents[0].local_pos[1] - 84.0).abs() < 1e-3);
        let summary = bridge.get_vehicle_damage(&own, token).unwrap();
        assert_eq!(summary.dents, 1);
        assert!(summary.severity > 0.0);
        // Another owner can't read it.
        assert!(bridge.get_vehicle_damage(&owner("other-mod"), token).is_err());
        // A co-op guest never makes its own dents.
        bridge.lock().coop_guest_mode = true;
        assert!(!bridge.lock().record_impact_dent(token, mass * 40.0 / 3.6, [100.0, 116.0, 50.0], [0.0, -1.0, 0.0], None));
        assert_eq!(bridge.vehicle_damage_snapshot()[0].1.dents.len(), 1);
    }

    #[test]
    fn mod_dent_limits_shape_new_dents_and_other_mods_keep_the_default() {
        let bridge = Phase2dBridge::new();
        let own = owner("dent-mod");
        let token = spawn_dent_test_vehicle(&bridge, &own);
        let mass = 900.0;
        let hit = mass * 200.0 / 3.6;
        let out = [0.0, 1.0, 0.0];
        // Default limits: capped at 9 cm.
        assert!(bridge.lock().record_impact_dent(token, hit, [100.0, 284.0, 50.0], out, None));
        let first = bridge.vehicle_damage_snapshot()[0].1.dents[0];
        assert!((first.depth - DentLimits::DEFAULT.max_depth).abs() < 1e-4);
        assert!((first.radius - DentLimits::DEFAULT.max_radius).abs() < 1e-4);
        let limits = fnv_codemod::phase2d::VehicleDentLimits {
            max_depth: Some(14.0),
            max_radius: Some(52.5),
            depth_per_kmh: None,
        };
        // Another mod can't change this vehicle's limits.
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: owner("other-mod"),
            command: Phase2dCommand::SetDentLimits { token, limits },
        }]);
        assert_eq!(bridge.lock().vehicles[&token].dent_limits, DentLimits::DEFAULT);
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::SetDentLimits { token, limits },
        }]);
        assert!(bridge.lock().record_impact_dent(token, hit, [100.0, 116.0, 50.0], [0.0, -1.0, 0.0], None));
        let second = bridge.vehicle_damage_snapshot()[0].1.dents[1];
        assert!((second.depth - 14.0).abs() < 1e-4, "{second:?}");
        assert!((second.radius - 52.5).abs() < 1e-4, "{second:?}");
        // Out-of-range limits are ignored.
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own,
            command: Phase2dCommand::SetDentLimits {
                token,
                limits: fnv_codemod::phase2d::VehicleDentLimits { max_depth: Some(1.0e6), ..Default::default() },
            },
        }]);
        assert_eq!(bridge.lock().vehicles[&token].dent_limits.max_depth, 14.0);
        // A guest keeps the host's deep dents as they are.
        bridge.set_vehicle_dents_from_host(token, &[second]);
        assert_eq!(bridge.vehicle_damage_snapshot()[0].1.dents, vec![second]);
    }

    #[test]
    fn repair_vehicle_clears_dents_for_the_owner_only() {
        let bridge = Phase2dBridge::new();
        let own = owner("dent-mod");
        let token = spawn_dent_test_vehicle(&bridge, &own);
        assert!(bridge.lock().record_impact_dent(token, 900.0 * 30.0 / 3.6, [100.0, 284.0, 50.0], [0.0, 1.0, 0.0], None));
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: owner("other-mod"),
            command: Phase2dCommand::RepairVehicle { token },
        }]);
        assert_eq!(bridge.vehicle_damage_snapshot()[0].1.dents.len(), 1);
        let rev = bridge.vehicle_damage_snapshot()[0].1.revision;
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::RepairVehicle { token },
        }]);
        let dmg = bridge.vehicle_damage_snapshot()[0].1.clone();
        assert!(dmg.dents.is_empty());
        assert_ne!(dmg.revision, rev, "renderer must see the repair");
        assert_eq!(bridge.get_vehicle_damage(&own, token).unwrap().dents, 0);
    }

    #[test]
    fn dents_round_trip_through_the_save_and_old_saves_load_clean() {
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let bridge = Phase2dBridge::new();
        let own = owner("dent-mod");
        let token = spawn_dent_test_vehicle(&bridge, &own);
        assert!(bridge.lock().record_impact_dent(token, 900.0 * 30.0 / 3.6, [100.0, 284.0, 50.0], [0.0, 1.0, 0.0], None));
        assert!(bridge.lock().record_impact_dent(token, 900.0 * 20.0 / 3.6, [142.0, 200.0, 50.0], [1.0, 0.0, 0.0], None));
        let before = bridge.vehicle_damage_snapshot()[0].1.dents.clone();
        assert_eq!(before.len(), 2);

        let section = bridge.build_save_section(&sim).expect("save section");
        assert_eq!(section.vehicles[0].dents.len(), 2);
        let mut body = fnv_save::SaveBody::new((), fnv_save::EngineSnapshot::default());
        body.codemod_vehicles_v1 = Some(section);
        let bytes = serde_json::to_vec(&body).unwrap();
        let parsed: fnv_save::SaveBody<()> = serde_json::from_slice(&bytes).unwrap();

        bridge.restore_from_save(parsed.codemod_vehicles_v1);
        spawn_dent_test_vehicle(&bridge, &own);
        let after = bridge.vehicle_damage_snapshot()[0].1.clone();
        assert_eq!(after.dents, before);
        assert_ne!(after.revision, 0, "restored dents must reach the renderer");

        // An old save written before dents existed has no `dents` key.
        let old = serde_json::json!({
            "version": 1,
            "vehicles": [{
                "mod_id": "dent-mod",
                "vehicle_key": "buggy",
                "pos": [1.0, 2.0, 3.0],
                "rot": [0.0, 0.0, 0.0, 1.0]
            }]
        });
        let old: CodemodVehiclesSection = serde_json::from_value(old).expect("old save loads");
        assert!(old.vehicles[0].dents.is_empty());
        bridge.restore_from_save(Some(old));
        spawn_dent_test_vehicle(&bridge, &own);
        let clean = bridge.vehicle_damage_snapshot()[0].1.clone();
        assert!(clean.dents.is_empty());
        assert_eq!(clean.revision, 0);
        // An undented vehicle writes no `dents` key at all.
        let section = bridge.build_save_section(&sim).unwrap();
        let doc = serde_json::to_value(&section).unwrap();
        assert!(doc["vehicles"][0].get("dents").is_none());
    }

    #[test]
    fn guest_takes_the_hosts_dents() {
        let bridge = Phase2dBridge::new();
        let own = owner("dent-mod");
        let token = spawn_dent_test_vehicle(&bridge, &own);
        bridge.lock().coop_guest_mode = true;
        let host_dent = Dent {
            local_pos: [0.0, 84.0, 0.0],
            normal_local: [0.0, 1.0, 0.0],
            radius: 30.0,
            depth: 3.0,
        };
        bridge.set_vehicle_dents_from_host(token, &[host_dent]);
        let dmg = bridge.vehicle_damage_snapshot()[0].1.clone();
        assert_eq!(dmg.dents, vec![host_dent]);
        let rev = dmg.revision;
        bridge.set_vehicle_dents_from_host(token, &[host_dent]);
        assert_eq!(bridge.vehicle_damage_snapshot()[0].1.revision, rev, "no rebuild for the same dents");
        bridge.set_vehicle_dents_from_host(token, &[]);
        assert!(bridge.vehicle_damage_snapshot()[0].1.dents.is_empty());
    }

    fn define(bridge: &Phase2dBridge, own: &OwnerScope, with_trunk: bool) {
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::DefineVehicle { spec: sample_spec(with_trunk) },
        }]);
    }

    fn spawn(bridge: &Phase2dBridge, own: &OwnerScope, raw: u64) -> HandleToken {
        let token = HandleToken::new(raw).unwrap();
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::SpawnVehicle {
                token,
                vehicle_key: "buggy".into(),
                pos: [100.0, 200.0, 50.0],
                rot: [0.0, 0.0, 0.0, 1.0],
            },
        }]);
        token
    }

    #[test]
    fn vehicle_hits_take_limbs_while_any_mod_has_it_on() {
        let bridge = Phase2dBridge::new();
        let (a, b) = (owner("cars"), owner("gore"));
        let set = |own: &OwnerScope, enabled| {
            bridge.lock().apply_command(own.clone(), Phase2dCommand::SetHitDismember { enabled });
        };
        assert!(!bridge.hit_dismember());
        set(&a, false);
        assert!(!bridge.hit_dismember());
        set(&a, true);
        set(&a, true);
        set(&b, true);
        set(&b, false);
        assert!(bridge.hit_dismember());
        set(&a, false);
        assert!(!bridge.hit_dismember());
        set(&b, true);
        bridge.apply_actions(&[Phase2dAction::Scope(ScopeEvent::OwnerRetired {
            owner: b, reason: fnv_codemod::RetireReason::Unload, targets: vec![], released: vec![],
        })]);
        assert!(!bridge.hit_dismember(), "gone with the mod");
    }

    #[test]
    fn shot_boxes_are_the_definitions_on_a_guests_proxy_too() {
        let own = owner("sample");
        let cabin = fnv_codemod::phase2d::ShotBox { center: [0.0, 5.0, 60.0], half_extents: [40.0, 50.0, 15.0] };
        let set = |bridge: &Phase2dBridge, boxes| {
            bridge.lock().apply_command(own.clone(), Phase2dCommand::SetShotBoxes { vehicle_key: "buggy".into(), boxes });
        };
        let has = |bridge: &Phase2dBridge| {
            let st = bridge.lock();
            st.vehicles.values().map(|v| st.shot_boxes(v).map(|b| (b.len(), b[0].center))).collect::<Vec<_>>()
        };
        let one = Some((1, cabin.center));
        let host = Phase2dBridge::new();
        set(&host, vec![cabin]);
        define(&host, &own, false);
        spawn(&host, &own, 1);
        assert_eq!(has(&host), [None], "set before there was such a vehicle");
        set(&host, vec![cabin]);
        assert_eq!(has(&host), [one]);

        let guest = Phase2dBridge::new();
        define(&guest, &own, false);
        set(&guest, vec![cabin]);
        guest.set_coop_guest_mode(true);
        guest.coop_apply_host_vehicle(&host.coop_host_vehicles()[0].0);
        assert_eq!(has(&guest), [one]);

        set(&host, vec![]);
        assert_eq!(has(&host), [None]);
    }

    #[test]
    fn vehicle_shot_material_respects_glass_tread_and_body() {
        let bridge = Phase2dBridge::new();
        let own = owner("sample");
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::DefineVehicle { spec: suspension_spec() },
        }]);
        let token = spawn(&bridge, &own, 1);
        let at = |y| bridge.shot_material(token, [100.0, y, 155.0], Vec3::Y.to_array());
        bridge.set_vehicle_glass(token, vec![[
            Vec3::new(-6., 20., 100.), Vec3::new(6., 20., 100.), Vec3::new(0., 20., 110.),
        ]]);
        assert_eq!(at(222.), None);
        assert!(!bridge.vehicle_materials_active());
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: own,
            command: Phase2dCommand::SetHitMaterial { vehicle_key: "buggy".into(), material: Some("metal") },
        }]);
        assert!(bridge.vehicle_materials_active());
        assert!(!bridge.walking_active() && !bridge.walkers_active());
        // Mount z = -10, full extension 24, origin z = 50. The hub is at 16.
        let tread = |z| bridge.shot_material(token, [120., 230., z], Vec3::X.to_array());
        assert_eq!(tread(16.), fnv_combat::fx::body_material("metal"));
        assert_eq!(tread(34.), fnv_combat::fx::body_material("cloth"));
        assert_eq!(tread(90.), fnv_combat::fx::body_material("metal"));
        assert_eq!(at(222.), fnv_combat::fx::body_material("glass"));
        assert_eq!(at(250.), fnv_combat::fx::body_material("metal"));
        assert!(tyre_band(Vec3::new(6., 18., 0.), Vec3::ZERO, 22.));
        assert!(!tyre_band(Vec3::ZERO, Vec3::ZERO, 22.)); // hub
        assert!(!tyre_band(Vec3::Z * 24., Vec3::ZERO, 22.)); // arch
    }

    #[test]
    fn a_hit_material_is_the_definitions_on_a_guests_proxy_too() {
        assert_eq!(fnv_codemod::phase2d::HIT_MATERIALS, fnv_combat::fx::IMPACT_MATERIALS);
        let own = owner("sample");
        let set = |bridge: &Phase2dBridge, material| {
            bridge.lock().apply_command(own.clone(), Phase2dCommand::SetHitMaterial { vehicle_key: "buggy".into(), material });
        };
        let struck = |bridge: &Phase2dBridge| {
            let st = bridge.lock();
            st.vehicles.values().map(|v| st.hit_material(v)).collect::<Vec<_>>()
        };
        let metal = fnv_combat::fx::body_material("metal");
        let host = Phase2dBridge::new();
        set(&host, Some("metal"));
        define(&host, &own, false);
        spawn(&host, &own, 1);
        assert_eq!(struck(&host), [None], "set before there was such a vehicle");
        set(&host, Some("metal"));
        assert_eq!(struck(&host), [metal]);

        let guest = Phase2dBridge::new();
        define(&guest, &own, false);
        set(&guest, Some("metal"));
        guest.set_coop_guest_mode(true);
        guest.coop_apply_host_vehicle(&host.coop_host_vehicles()[0].0);
        assert_eq!(struck(&guest), [metal]);

        set(&host, None);
        assert_eq!(struck(&host), [None]);
    }

    #[test]
    fn ride_power_round_trip_and_guest_override() {
        let bridge = Phase2dBridge::new();
        let set = |limit| bridge.lock().apply_command(owner("test"),
            Phase2dCommand::SetRidePowerLimit { asset: "ride.glb".into(), limit });
        set(0.0);
        set(f32::NAN);
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let saved = bridge.build_save_section(&sim).unwrap();
        let bytes = serde_json::to_vec(&saved).unwrap();
        bridge.restore_from_save(Some(serde_json::from_slice(&bytes).unwrap()));
        assert_eq!(bridge.ride_power("ride.glb"), 0.0);
        assert_eq!(bridge.ride_power("other.glb"), 1.0);
        bridge.set_coop_guest_mode(true);
        bridge.receive_ride_power(vec![("ride.glb".into(), 0.4)]);
        set(1.0);
        assert_eq!(bridge.ride_power("ride.glb"), 0.4);
        bridge.set_coop_guest_mode(false);
        assert_eq!(bridge.ride_power("ride.glb"), 0.0);
        set(1.0);
        assert!(bridge.build_save_section(&sim).is_none());
        let legacy = serde_json::from_str(r#"{"version":1,"vehicles":[]}"#).unwrap();
        bridge.restore_from_save(Some(legacy));
        assert_eq!(bridge.ride_power("ride.glb"), 1.0);
    }

    #[test]
    fn power_limit_survives_save_and_rejects_guest_and_invalid_writes() {
        let own = owner("sample");
        let host = Phase2dBridge::new();
        define(&host, &own, false);
        let token = spawn(&host, &own, 1);
        let set = |bridge: &Phase2dBridge, token, limit| {
            bridge.lock().apply_command(own.clone(), Phase2dCommand::SetPowerLimit { token, limit });
        };
        assert_eq!(host.power_limit(&own, token), Ok(1.0));
        set(&host, token, 0.0);
        set(&host, token, f32::NAN);
        assert_eq!(heard_from(&host)[0].power_limit, 0.0);
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        host.restore_from_save(host.build_save_section(&sim));
        define(&host, &own, false);
        let restored = spawn(&host, &own, 2);
        assert_eq!(host.power_limit(&own, restored), Ok(0.0));
        let guest = Phase2dBridge::new();
        define(&guest, &own, false);
        let copy = spawn(&guest, &own, 3);
        guest.set_coop_guest_mode(true);
        guest.coop_apply_host_vehicle(&heard_from(&host)[0]);
        set(&guest, copy, 1.0);
        assert_eq!(guest.power_limit(&own, copy), Ok(0.0));
        guest.set_coop_guest_mode(false);
        assert_eq!(guest.power_limit(&own, copy), Ok(1.0));
    }

    #[test]
    fn pedals_require_a_bound_driver_on_the_host() {
        let b = Phase2dBridge::new();
        let own = owner("car");
        b.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(), command: Phase2dCommand::DefineVehicle { spec: sample_spec(false) },
        }]);
        let t = spawn(&b, &own, 77);
        b.engine_mount_actor(t, 0, 42).unwrap();
        b.set_remote_driver_controls(t, VehicleControls { throttle: -0.5, brake: 0.25, handbrake: true, ..default() });
        assert_eq!(b.remote_pedals(&own, t), None);
        b.bind_remote_rider(t, 2, 42);
        assert_eq!(b.remote_pedals(&owner("other"), t), None);
        assert_eq!(b.remote_pedals(&own, t), Some((-0.5, 0.25, true)));
        b.replace_seat_actor(t, 0, 42, 99);
        assert_eq!(b.remote_seat(&own, t, 2), Some(0));
        assert_eq!(b.remote_pedals(&own, t), Some((-0.5, 0.25, true)));
        b.engine_dismount_actor(t, 99).unwrap();
        assert_eq!(b.remote_pedals(&own, t), None);
        b.set_coop_guest_mode(true);
        // Joining clears seats and bindings. Supply all the other prerequisites
        // again so that guest mode is the only reason for refusal.
        {
            let mut st = b.lock();
            let v = st.vehicles.get_mut(&t).unwrap();
            v.seats[0] = Some(99);
            v.remote_riders.insert(2, 99);
            v.remote_controls = Some(VehicleControls::default());
        }
        assert_eq!(b.remote_pedals(&own, t), None);
    }

    #[test]
    fn a_guest_has_the_wheels_and_steering_of_the_hosts_car() {
        use crate::coop_vehicle_seats::Msg;
        let own = owner("veh-mod");
        let host = Phase2dBridge::new();
        let define = |bridge: &Phase2dBridge| bridge.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::DefineVehicle { spec: suspension_spec() },
        }]);
        define(&host);
        let car = spawn(&host, &own, 40);
        host.engine_mount_actor(car, 0, 0x99).unwrap();
        host.set_remote_driver_controls(car, VehicleControls { steer: -0.5, throttle: 1.0, ..Default::default() });
        let wheels = {
            let mut st = host.lock();
            let v = st.vehicles.get_mut(&car).unwrap();
            let count = v.spec.wheels.len();
            assert!(count > 0);
            v.last_state.wheels = vec![WheelState { grounded: true, slip: 0.5, travel: 1.5, ..Default::default() }; count];
            v.wheel_speeds = vec![40.0; count];
            count
        };
        assert_eq!(host.steering(&own, car), Ok(-0.5));
        let sent = Msg::Parts { vehicle_id: 1, stamp_ms: 1, parts: host.vehicle_parts(car).unwrap() }.encode();
        let Some(Msg::Parts { parts, .. }) = Msg::decode(&sent) else { panic!("the wheels did not come back") };

        let guest = Phase2dBridge::new();
        define(&guest);
        let copy = spawn(&guest, &own, 3);
        guest.set_coop_guest_mode(true);
        assert_eq!(guest.coop_apply_host_vehicle(&heard_from(&host)[0]), CoopBind::Bound(copy));
        guest.sync_remote_seats(copy, &[Some(0x99)]);
        guest.set_remote_parts(copy, &parts.open(), &[0.7; crate::coop_vehicle_seats::MAX_WHEELS]);
        assert!((guest.steering(&own, copy).unwrap() + 0.5).abs() < 0.01);
        let state = guest.get_vehicle_state(&own, copy).unwrap();
        assert_eq!(state.wheels.len(), wheels);
        let spec = guest.lock().vehicles[&copy].spec.wheels[0];
        let wheel = &state.wheels[0];
        assert!(wheel.grounded && wheel.spin_rad == 0.7 && (wheel.travel - 1.5_f32.min(spec.travel)).abs() < 0.02, "{wheel:?}");
        // On the ground under its mount, by as much as the spring lets the wheel down.
        let under = transform_point(state.pos, state.rot, spec.mount);
        let below = Vec3::from_array(under).distance(Vec3::from_array(wheel.contact_pos));
        assert!((below - (spec.travel + spec.radius - wheel.travel)).abs() < 0.05, "{below}");
        guest.sync_remote_seats(copy, &[Some(crate::coop_downed::PUPPET_BASE + 2)]);
        assert_eq!(guest.remote_seat(&own, copy, 2), Some(0));
        assert_eq!(guest.remote_seat(&own, copy, 1), None);
        // Nobody at the wheel: straight.
        guest.sync_remote_seats(copy, &[None]);
        assert_eq!(guest.remote_seat(&own, copy, 2), None);
        assert_eq!(guest.steering(&own, copy), Ok(0.0));
    }

    /// The host's records of its vehicles, over the wire as a guest hears them.
    fn heard_from(host: &Phase2dBridge) -> Vec<CoopVehicle> {
        host.coop_host_vehicles()
            .into_iter()
            .map(|(rec, _)| match crate::coop_vehicles::Msg::decode(&crate::coop_vehicles::Msg::Vehicle(rec.clone()).encode()) {
                Some(crate::coop_vehicles::Msg::Vehicle(heard)) => {
                    assert_eq!(heard, rec, "a vehicle crosses the wire whole");
                    heard
                }
                other => panic!("not a vehicle: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn guest_pivots_follow_the_short_arc_and_forget_the_previous_binding() {
        let own = owner("veh-mod");
        let host = Phase2dBridge::new();
        define(&host, &own, false);
        let car = spawn(&host, &own, 40);
        let guest = Phase2dBridge::new();
        define(&guest, &own, false);
        let copy = spawn(&guest, &own, 3);
        guest.set_coop_guest_mode(true);
        let sample = |yaw: f32, pitch: f32| {
            let mut st = host.lock();
            for (node, tilt, target) in [("turret", false, yaw), ("gun", true, pitch)] {
                st.apply_command(own.clone(), Phase2dCommand::SetPivot {
                    token: car, node: node.into(), pitch: tilt, lower: -std::f32::consts::PI, upper: std::f32::consts::PI, rate: 10., target,
                });
                let v = st.vehicles.get_mut(&car).unwrap();
                let p = v.pivots.as_mut().unwrap().get_mut(node).unwrap();
                *v.part_transforms.get_mut(node).unwrap() = p.advance(1.);
            }
            drop(st);
            heard_from(&host).remove(0)
        };
        let first = sample(3.1, -0.1);
        assert_eq!(guest.coop_apply_host_vehicle(&first), CoopBind::Bound(copy));
        let read = |node| guest.pivot_angle(&own, copy, node).unwrap();
        assert!((read("turret") - 3.1).abs() < 1e-5);
        assert!(guest.pivot_angle(&owner("other"), copy, "gun").is_err());
        assert!(guest.pivot_angle(&own, copy, "missing").is_err());
        guest.lock().apply_command(own.clone(), Phase2dCommand::SetPartTransform {
            token: copy, part_name: "gun".into(), local_pos: [0.; 3],
            local_rot: Quat::IDENTITY.to_array(), local_scale: [1.; 3],
        });
        let q = Quat::from_array(guest.render_snapshot()[0].part_transforms["gun"].local_rot);
        assert!(q.dot(Quat::from_rotation_x(read("gun"))).abs() > 0.99999);

        let second = sample(-3.1, 0.3);
        assert!(!first.same_look(&second));
        guest.coop_apply_host_vehicle(&second);
        let advance = |dt| guest.lock().vehicles.get_mut(&copy).unwrap().advance_remote_pivots(dt);
        advance(0.05);
        assert!(read("turret") > 3.1);
        guest.coop_apply_host_vehicle(&second); // Duplicate during the turn.
        advance(0.05);
        assert!((read("turret").abs() - std::f32::consts::PI).abs() < 1e-4);
        assert!((read("gun") - 0.1).abs() < 1e-4);
        let drawn = guest.render_snapshot();
        let q = Quat::from_array(drawn[0].part_transforms["gun"].local_rot);
        assert!(q.dot(Quat::from_rotation_x(read("gun"))).abs() > 0.99999);
        advance(1.);
        assert!((read("turret") + 3.1).abs() < 1e-5);
        assert!((read("gun") - 0.3).abs() < 1e-5);
        assert!(guest.coop_remove_host_vehicle(first.net));
        assert!(guest.pivot_angle(&own, copy, "turret").is_err());
        let mut legacy = first.clone();
        legacy.pivots.clear();
        guest.coop_apply_host_vehicle(&legacy);
        assert!(!guest.render_snapshot()[0].part_transforms.contains_key("turret"));
        guest.coop_apply_host_vehicle(&first);
        assert!((read("turret") - 3.1).abs() < 1e-5);
        guest.set_coop_guest_mode(false);
        assert_eq!(guest.pivot_angle(&own, copy, "turret"), Ok(0.));
    }

    #[test]
    fn guest_claims_named_proxy_once_without_replacing_its_pose() {
        let own = owner("veh-mod");
        let host = Phase2dBridge::new();
        define(&host, &own, false);
        spawn(&host, &own, 40);
        let mut rec = heard_from(&host).remove(0);
        rec.object = Some(("slot".into(), Some("data".into())));
        let guest = Phase2dBridge::new();
        define(&guest, &own, false);
        guest.set_coop_guest_mode(true);
        assert!(guest.validate_object_spawn(&own, "slot").is_err());
        assert!(matches!(guest.coop_apply_host_vehicle(&rec), CoopBind::Proxy(_)));
        let token = HandleToken::new(42).unwrap();
        guest.lock().apply_command(own.clone(), Phase2dCommand::SpawnPersistentVehicle {
            token, vehicle_key: rec.vehicle_key.clone(), persist_id: "slot".into(),
            data: None, pos: [123.0; 3], rot: rec.rot,
        });
        assert_eq!(guest.coop_token(rec.net), Some(token));
        assert_eq!(guest.coop_apply_host_vehicle(&rec), CoopBind::Updated);
        assert_eq!(guest.vehicles_snapshot().len(), 1);
        assert_eq!(guest.get_vehicle_state(&own, token).unwrap().pos, rec.pos);
        assert!(guest.validate_object_spawn(&own, "slot").is_err());
        assert!(guest.validate_mount(&own, token, 0, PLAYER_REF).is_ok());
        guest.set_coop_guest_mode(false);
        assert!(guest.vehicles_snapshot().is_empty());
    }

    #[test]
    fn a_hosts_vehicle_stands_on_a_guest_as_a_proxy_follows_the_host_and_goes_with_it() {
        let own = owner("veh-mod");
        let host = Phase2dBridge::new();
        define(&host, &own, false);
        let htok = spawn(&host, &own, 15);
        host.test_set_vehicle_pose(htok, [500.0, 600.0, 70.0], [0.0, 0.0, 0.0, 1.0]);
        host.set_vehicle_paint(htok, Some(crate::vehicle_custom::VehiclePaintSpec::new([10, 200, 10], 1, None, None)));
        let heard = heard_from(&host);
        assert_eq!(heard.len(), 1);
        assert_eq!(heard[0].net, htok.get());

        // The guest has the mod (its definition) but its mod spawned no such vehicle.
        let guest = Phase2dBridge::new();
        define(&guest, &own, false);
        guest.set_coop_guest_mode(true);
        assert!(guest.coop_host_vehicles().is_empty(), "a guest sends none of its own");
        let CoopBind::Proxy(ptok) = guest.coop_apply_host_vehicle(&heard[0]) else { panic!("a proxy is made") };
        let snap = guest.vehicles_snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!((snap[0].token, snap[0].pos), (ptok, [500.0, 600.0, 70.0]));
        assert_eq!(guest.render_snapshot()[0].paint, heard[0].paint);
        guest.set_vehicle_paint(ptok, None);
        guest.set_vehicle_paint_by_key(&heard[0].vehicle_key, None);
        assert_eq!(guest.render_snapshot()[0].paint, heard[0].paint);
        assert_eq!(guest.coop_token(heard[0].net), Some(ptok));

        // The host's pose stream moves it; a later record (a repaint) does not snap it back.
        guest.set_remote_vehicle_pose(ptok, [540.0, 600.0, 70.0], [0.0, 0.0, 0.0, 1.0], 20.0);
        let repainted = CoopVehicle { paint: Some(crate::vehicle_custom::VehiclePaintSpec::new([200, 10, 10], 2, None, None)), ..heard[0].clone() };
        assert_eq!(guest.coop_apply_host_vehicle(&repainted), CoopBind::Updated);
        assert_eq!(guest.vehicles_snapshot()[0].pos, [540.0, 600.0, 70.0]);
        assert_eq!(guest.render_snapshot()[0].paint, repainted.paint);
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        assert!(guest.build_save_section(&sim).is_none(), "the host's vehicle is the host's to save");

        // Despawned on the host: gone here too.
        assert!(guest.coop_remove_host_vehicle(heard[0].net));
        assert!(guest.vehicles_snapshot().is_empty());
        assert!(guest.lock().vehicles.is_empty());
        assert_eq!(guest.coop_token(heard[0].net), None);
    }

    #[test]
    fn a_guests_own_vehicle_is_hidden_until_the_host_has_it_then_stands_for_it() {
        let own = owner("veh-mod");
        let host = Phase2dBridge::new();
        define(&host, &own, false);
        let htok = spawn(&host, &own, 40);
        host.test_set_vehicle_pose(htok, [900.0, 100.0, 60.0], [0.0, 0.0, 0.0, 1.0]);
        let guest = Phase2dBridge::new();
        define(&guest, &own, false);
        let first = spawn(&guest, &own, 12);
        let second = spawn(&guest, &own, 13);
        assert_eq!(guest.vehicles_snapshot().len(), 2, "alone, its own vehicles are there");
        guest.set_coop_guest_mode(true);
        assert!(guest.vehicles_snapshot().is_empty(), "in co-op, none the host does not have");
        assert!(guest.render_snapshot().is_empty());
        let heard = heard_from(&host);
        assert_eq!(guest.coop_apply_host_vehicle(&heard[0]), CoopBind::Bound(first), "the lowest token binds first");
        let snap = guest.vehicles_snapshot();
        assert_eq!(snap.len(), 1);
        assert_eq!((snap[0].token, snap[0].pos), (first, [900.0, 100.0, 60.0]));
        assert_eq!(guest.render_snapshot()[0].net, htok.get(), "shot relays name the host car");
        // The host's vehicle goes: the guest's mod keeps its handle, hidden.
        assert!(guest.coop_remove_host_vehicle(heard[0].net));
        assert!(guest.vehicles_snapshot().is_empty());
        assert_eq!(guest.lock().vehicles.len(), 2);
        // Co-op over: its own vehicles come back.
        guest.set_coop_guest_mode(false);
        let back: Vec<HandleToken> = guest.vehicles_snapshot().iter().map(|v| v.token).collect();
        assert_eq!(back, vec![first, second]);
    }

    #[test]
    fn a_guest_never_places_its_own_trunk_for_a_host_vehicle() {
        let play = crate::script_draw::tests::play_over(&[]);
        let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
        let own = owner("veh-mod");
        let guest = Phase2dBridge::new();
        define(&guest, &own, true);
        let token = spawn(&guest, &own, 7);
        guest.set_coop_guest_mode(true);
        let rec = CoopVehicle {
            space: None,
            parked: false,
            pivots: Vec::new(),
            power_limit: 0.5,
            object: None,
            net: 42,
            mod_id: "veh-mod".into(),
            vehicle_key: "buggy".into(),
            pos: [1.0, 2.0, 3.0],
            rot: [0.0, 0.0, 0.0, 1.0],
            owner: crate::vehicle_custom::VehicleOwner::None,
            engine_stage: 0,
            armor_tier: 0,
            storage_tier: 0,
            bobble_asset: None,
            bobble_marker: None,
            paint: None,
        };
        assert_eq!(guest.coop_apply_host_vehicle(&rec), CoopBind::Bound(token));
        // The guest's menu goes by the storage tier the host says was bought.
        let base = guest.lock().vehicles[&token].trunk_base.unwrap();
        assert_eq!(guest.trunk_limit(base), Some(250.0));
        guest.coop_apply_host_vehicle(&CoopVehicle { storage_tier: 2, ..rec.clone() });
        assert_eq!(guest.trunk_limit(base), Some(500.0));
        assert_eq!(guest.trunk_limit(base + 100), None, "no vehicle's trunk");
        guest.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::OpenVehicleTrunk { token },
        }]);
        assert!(guest.lock().pending_trunk_open.is_empty(), "no trunk of its own is opened");
        assert_eq!(guest.take_guest_trunk_requests(), vec![42], "the host's trunk is asked for");
        assert_eq!(ensure_vehicle_trunk(&guest, &mut sim, token, None), None);
        assert_eq!(ensure_vehicle_trunk(&guest, &mut sim, token, Some(&own)), None);
        assert!(guest.test_trunk_id(token).is_none());
        let (base, name, _) = guest.coop_trunk_view(42).expect("a view of the host's trunk");
        assert_eq!(Some(base), guest.lock().vehicles[&token].trunk_base);
        assert_eq!(name, "Buggy");
        // A repair is the host's too.
        guest.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::RepairVehicle { token },
        }]);
        assert_eq!(guest.take_guest_repair_requests(), vec![42]);
        // An unbound vehicle of its own opens nothing at all.
        let other = spawn(&guest, &own, 8);
        guest.apply_actions(&[Phase2dAction::Command {
            owner: own.clone(),
            command: Phase2dCommand::OpenVehicleTrunk { token: other },
        }]);
        assert!(guest.take_guest_trunk_requests().is_empty());
        assert!(guest.lock().pending_trunk_open.is_empty());
    }
}/// The heading of `q` alone: the same way round, wheels down.
fn upright(q: [f32; 4]) -> [f32; 4] {
    let [x, y, z, w] = q;
    let yaw = (2.0 * (w * z + x * y)).atan2(1.0 - 2.0 * (y * y + z * z));
    let (sin, cos) = (yaw * 0.5).sin_cos();
    [0.0, 0.0, sin, cos]
}

fn unit_quat(q: [f32; 4]) -> [f32; 4] {
    let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    q.map(|v| v / len)
}

#[cfg(test)]
#[test]
fn a_moved_vehicle_keeps_its_heading_wheels_down() {
    let q = upright(unit_quat([0.3, 0.0, 1.0, 1.0]));
    assert!(q[0] == 0.0 && q[1] == 0.0);
    assert!((q.iter().map(|v| v * v).sum::<f32>() - 1.0).abs() < 1.0e-5);
    let flat = upright([0.0, 0.0, 0.5f32.sqrt(), 0.5f32.sqrt()]);
    assert!((flat[2] - 0.5f32.sqrt()).abs() < 1.0e-5);
}


