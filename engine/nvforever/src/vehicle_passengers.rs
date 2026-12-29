//! Passengers in mod vehicles (`truck.glb`, `highwayman.glb`) and on the
//! motorcycle's rear pillion seat (`moto.glb`), for companions and co-op players.
//!
//! - **Companions**: when a driver takes a vehicle, eligible human-sized followers walk
//!   to the nearest free passenger seat, lerp into the seat over [`GET_IN_DURATION`] (0.6 s)
//!   while playing the engine's chair sitting idle (`Furnishings::vehicle_sit_clip`), stay
//!   locked to the chassis with zero lag and collision off, and exit at the door marker on
//!   their side when the driver exits. Non-human followers (super mutants, nightkin, robots
//!   like ED-E, dogs like Rex, oversized/undersized races) and overflow followers when no
//!   seat is free sprint after the vehicle, catching up by teleporting behind it only when
//!   more than [`CATCHUP_DISTANCE_M`] (60 m) behind and out of the player's view.
//! - **Co-op players**: a guest pressing the enter key near a vehicle sends a reliable
//!   request to the host. The host assigns car seats by row and distance and fills
//!   the motorcycle driver seat before the pillion. Seat
//!   assignments ride on `nvf_coop::net::PlayerState::vehicle_seats` so every client and
//!   late joiner sees who sits where.

pub(crate) mod grips;
mod rig_collision;
pub mod throws;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use fnv_actor::resolve::HUMAN_SKELETON;
use fnv_sim::FormId;
use nvf_assets::actor::{bind_clip, ActorCtx, ActorParts};
use nvf_assets::anim_play::BoundClip;
use nvf_assets::model::ModelCtx;
use nvf_coop::net::{vehicle_occupant_kind, VehicleSeatSync, MAX_VEHICLE_SEATS};
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2a::fnv_codemod::phase2d::{SeatAnchor, SeatExit, SeatPart, SeatRole, VehicleControls};
use nvf_play::codemod_p2d::{
    find_safe_dismount_spot, find_seat_exit_spot, place_dismounted_player, GuestSeatRequest, Phase2dBridge,
};
use nvf_play::codemod_ride::{
    bike_frame_from_rotation, bike_rotation_from_frame, pillion_world_pos_bevy, wheel_pose, RideMesh, RidePose, RideToggle,
    STAND_LYING_UP,
};
use nvf_play::codemod_p2b::CameraLayerState;
use nvf_play::control::{LayerPlacement, PlayerControl};
use nvf_play::PlayerCamera;
use nvf_play::coop_tables::{game, Tables};
use nvf_play::coop_vehicle_seats::{RigSeat, SeatBinding, WalkerGrant};
use nvf_play::codemod_p2a::fnv_codemod::modifiers::OwnerScope;
use nvf_play::coop_vehicle_seats::{Msg as SeatWireMsg, PartsWire, VehicleParts, BARS_MOST, MAX_WHEELS};
use nvf_play::codemod_p2d::vehicle_contact_aid as contact_aid;
use nvf_play::furniture::PlayerSeat;
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::space;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;

use crate::actors::ActorWorld;
use crate::codemod_vehicles::{chassis_frame, seat_facing_name, seat_marker_name, CodemodVehiclesRenderState};
use crate::dialogue_look::BodyHeld;
use crate::furniture::Furnishings;
use crate::limbs::{ActorRig, SKULL_SHARE};
use crate::residents::{RemotePose, Residents};
use crate::vehicle_lights::{vehicle_id_for, vehicle_label_from_asset, VehicleAssetName};

pub(crate) mod motion;

const PLAYER_REF: u32 = FormId::PLAYER_REF.0;
const UNITS_PER_M: f32 = 70.0;

/// Get-in lerp duration from door/approach point into the seat, in seconds.
pub const GET_IN_DURATION: f32 = 0.6;
/// Distance threshold (metres) before a non-seated follower may catch-up teleport.
pub const CATCHUP_DISTANCE_M: f32 = 60.0;
/// Distance threshold in game units (`60 m * 70 u/m = 4200 u`).
pub const CATCHUP_DISTANCE_U: f32 = CATCHUP_DISTANCE_M * UNITS_PER_M;
/// How far behind the vehicle (game units) a catch-up teleport places a follower (`14 m`).
pub const CATCHUP_BEHIND_U: f32 = 14.0 * UNITS_PER_M;
/// Cosine of the half-angle used to judge whether a follower is outside the player's view (`60 deg`).
pub const OUT_OF_VIEW_HALF_FOV_COS: f32 = 0.5;

/// Acceptable human-sized skeleton height bounds in game units (~1.28 m .. ~2.21 m).
pub const HUMAN_SKELETON_MIN_U: f32 = 90.0;
pub const HUMAN_SKELETON_MAX_U: f32 = 155.0;
/// Acceptable effective race * NPC * placement scale multiplier for human-sized seating.
pub const HUMAN_SIZE_MIN: f32 = 0.80;
pub const HUMAN_SIZE_MAX: f32 = 1.22;

const APPROACH_WALK_SPEED: f32 = 175.0;
const APPROACH_RUN_SPEED: f32 = 380.0;
const FOLLOWER_SPRINT_SPEED: f32 = 430.0;
const BOARD_REACH_U: f32 = 145.0;
/// [design] Seconds a companion looks for the way round to its door before it gets in from where it is.
const WALK_ROUND_FOR: f32 = 12.0;
/// [design] How far from the bodywork it goes round.
const WALK_ROUND_CLEAR: f32 = 90.0;
/// [design] How near the place a drawn way in starts from: its feet stay where they stood while the
/// hands and head go to the vehicle, so from a step farther away the body is pulled flat.
const STEP_IN_REACH: f32 = 40.0;
/// [design] A door a mod's way in never opens this far has something solid in front of it: no body
/// goes through.
const DOOR_HALF_OPEN: f32 = 0.5;
/// [design] A body this near a seat, across the ground, is on it and not beside the vehicle.
const ON_SEAT: f32 = 35.0;
/// The farthest behind (seconds) a guest draws one of the host's NPCs.
const DRAWN_BEHIND_MAX: f32 = 0.6;
/// [design] Seconds a guest waits for the place an NPC got out to, once the host says it left.
const LEFT_SEAT_WAIT: f32 = 0.25;
const FOLLOW_STOP_DIST_U: f32 = 240.0;
/// [design] Between two companions who run after a vehicle side by side: room for a super mutant.
const FOLLOW_LANE_U: f32 = 120.0;
const POSE_SYNC_INTERVAL: f32 = crate::vehicle_replica::POSE_SYNC_INTERVAL;
const DRIVE_INPUT_INTERVAL: f32 = 1.0 / 30.0;
/// Seconds a guest keeps a door placement it could not follow at once.
const PLACED_KEPT: f32 = 3.0;
/// The least time between two messages of a guest's weight shift. Each goes in place of a drive
/// input, so that both stay under the rate the host takes.
const WEIGHT_INTERVAL: f32 = 0.1;
/// Refresh even a steady lean or release in case the reliable stream refused it.
const WEIGHT_REFRESH: f32 = 0.5;
const LEAVE_RETRY: f32 = 0.5;

#[derive(Clone, Copy)]
struct TravelLeave {
    seat: (u32, usize),
    retry_in: f32,
}

struct DoorPlacement {
    world: u32,
    pos: [f32; 3],
    rot: [f32; 4],
    left: f32,
}

struct ContactTrace {
    id: u32,
    other: u32,
    stamp: u32,
    closing: f32,
    dv: f32,
    next: usize,
}

fn trace_contacts(state: &mut VehiclePassengersState, world: &PassengerWorldParams,
                  vehicles: &[LiveVehicleInfo], at: f64, side: &str) {
    if !vehicles.is_empty() && contact_aid() && (at - state.last_trace_sample).abs() >= 0.04 {
        state.last_trace_sample = at;
        for v in vehicles.iter().filter(|v| v.seats.iter().any(|s| s.occupant.is_some())) {
            info!("vehicle track {side}: t={at:.3} id={:08X} pos={:?} vel_u_s={:?} speed_kmh={:.2}",
                v.vehicle_id, v.pos_game, v.velocity, v.speed_kmh);
        }
    }
    if state.traces.is_empty() { return; }
    let Some(bridge) = world.bridge2d.as_deref() else { return };
    state.traces.retain_mut(|trace| {
        let elapsed = at - f64::from(trace.stamp) * 0.001;
        let offset = [0, 1, 3, 5][trace.next];
        if elapsed < f64::from(offset) - 0.0005 { return true; }
        let Some(v) = vehicles.iter().find(|v| v.vehicle_id == trace.id) else { return false };
        let LiveVehicleRef::Car(token) = v.kind else { return false };
        if let Some((owner, slot, dents, severity)) = bridge.contact_diagnostics(token) {
            let values = world.replication.as_deref().map(|r| r.object_state_fingerprints(&owner, &slot));
            info!("vehicle contact {side}: stamp_ms={} id={:08X} other={:08X} net={} slot={slot} +{offset}s elapsed={elapsed:.3} pos={:?} rot={:?} vel_u_s={:?} closing_m_s={:.3} dv_m_s={:.3} dents={dents} severity={severity:.4} state={values:?}",
                trace.stamp, trace.id, trace.other, bridge.seat_net(token), v.pos_game, v.rot_game, v.velocity, trace.closing, trace.dv);
        }
        trace.next += 1;
        trace.next < 4
    });
}
const DEFAULT_SIT_BIP01_Z: f32 = 36.0;

// ---- Pure rules (unit-tested) ------------------------------------------------------------

/// Anatomy facts used to decide whether an actor is human-sized and eligible for a seat.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorSeatAnatomy {
    /// True when the actor's base is a `CREA` / `LVLC` creature record rather than an `NPC_`.
    pub is_creature: bool,
    /// Optional creature type string from `CREA DATA` (e.g. `"Robot"`, `"Animal"`).
    pub creature_kind: Option<String>,
    /// Normalized or raw skeleton path (e.g. `meshes\characters\_male\skeleton.nif`).
    pub skeleton: String,
    /// Measured bind-pose standing height of the skeleton in game units, if known.
    pub skeleton_height_u: Option<f32>,
    /// Race height multiplier from `RACE DATA` for the actor's sex (`~1.0` for humans).
    pub race_height: f32,
    /// NPC own height multiplier (`NAM6`) times placement/script scale (`~1.0` for standard adults).
    pub actor_scale: f32,
    /// True when the race carries the `Child` flag.
    pub is_child: bool,
    /// Optional race Editor ID (e.g. `Caucasian`, `Ghoul`, `SuperMutant`).
    pub race_edid: Option<String>,
}

/// Classify whether an actor may sit in a vehicle seat or must follow on foot.
///
/// Rejects super mutants, nightkin, robots (e.g. ED-E), dogs/cyberdogs (e.g. Rex),
/// non-human skeletons, out-of-range skeleton heights, child races, and oversized or
/// undersized race scales. Accepts human-sized NPCs (including ghouls like Raul).
pub fn classify_seat_eligibility(a: &ActorSeatAnatomy) -> Result<(), &'static str> {
    let skel_lower = a.skeleton.replace('/', "\\").to_ascii_lowercase();
    let race_lower = a
        .race_edid
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let kind_lower = a
        .creature_kind
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();

    if a.is_creature {
        if skel_lower.contains("nightkin") || race_lower.contains("nightkin") {
            return Err("non-human creature (nightkin)");
        }
        if skel_lower.contains("supermutant")
            || skel_lower.contains("behemoth")
            || race_lower.contains("supermutant")
        {
            return Err("non-human creature (super mutant)");
        }
        if kind_lower.contains("robot")
            || skel_lower.contains("eyebot")
            || skel_lower.contains("robot")
            || skel_lower.contains("securitron")
            || skel_lower.contains("protectron")
            || skel_lower.contains("handy")
            || skel_lower.contains("gutsy")
            || skel_lower.contains("sentrybot")
        {
            return Err("non-human creature (robot)");
        }
        if skel_lower.contains("dog") || skel_lower.contains("cyberdog") || skel_lower.contains("hound") {
            return Err("non-human creature (dog)");
        }
        return Err("non-human creature");
    }

    if race_lower.contains("nightkin") {
        return Err("non-human race (nightkin)");
    }
    if race_lower.contains("supermutant") || race_lower.contains("behemoth") {
        return Err("non-human race (super mutant)");
    }
    if race_lower.contains("robot") || race_lower.contains("eyebot") || race_lower.contains("dog") {
        return Err("non-human race");
    }

    let human_skel = HUMAN_SKELETON.to_ascii_lowercase();
    let is_human_skeleton = skel_lower.is_empty()
        || skel_lower == human_skel
        || skel_lower.ends_with(r"characters\_male\skeleton.nif")
        || skel_lower.ends_with(r"characters\_female\skeleton.nif");
    if !is_human_skeleton {
        if skel_lower.contains("supermutant") || skel_lower.contains("nightkin") {
            return Err("non-human skeleton (super mutant)");
        }
        if skel_lower.contains("robot") || skel_lower.contains("eyebot") {
            return Err("non-human skeleton (robot)");
        }
        return Err("non-human skeleton");
    }

    if a.is_child {
        return Err("child race");
    }

    if let Some(h) = a.skeleton_height_u {
        if !h.is_finite() || h < HUMAN_SKELETON_MIN_U || h > HUMAN_SKELETON_MAX_U {
            return Err("skeleton height out of human range");
        }
    }

    let effective_size = a.race_height * a.actor_scale;
    if !effective_size.is_finite() || effective_size > HUMAN_SIZE_MAX {
        return Err("oversized race");
    }
    if effective_size < HUMAN_SIZE_MIN {
        return Err("undersized race");
    }

    Ok(())
}

/// Candidate seat passed to [`choose_nearest_free_seat`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatCandidate {
    pub index: usize,
    pub role: SeatRole,
    pub world_pos: [f32; 3],
    pub occupied: bool,
}

/// Choose the nearest free seat to `actor_pos`, front row first.
///
/// - When `allow_driver` is `false` (companions, or co-op guests on motorcycles), driver
///   seats (`SeatRole::Driver`) are skipped.
/// - When `allow_driver` is `true` (co-op guests on Phase 2D cars), all free seats are
///   considered, so the driver seat is taken only if it is empty and nearest (or the only
///   free seat).
pub fn choose_nearest_free_seat(
    seats: &[SeatCandidate],
    actor_pos: [f32; 3],
    allow_driver: bool,
) -> Option<usize> {
    rank_free_seats(seats, actor_pos, allow_driver, true)
}

fn rank_free_seats(
    seats: &[SeatCandidate],
    actor_pos: [f32; 3],
    allow_driver: bool,
    front_first: bool,
) -> Option<usize> {
    let mut best: Option<(usize, (bool, f32))> = None;
    for s in seats {
        if s.occupied {
            continue;
        }
        if !allow_driver && matches!(s.role, SeatRole::Driver) {
            continue;
        }
        let dx = s.world_pos[0] - actor_pos[0];
        let dy = s.world_pos[1] - actor_pos[1];
        let dz = s.world_pos[2] - actor_pos[2];
        // The front row (the first two authored seats: driver and front passenger) fills
        // before any back seat; distance only chooses within a row.
        let d2 = dx * dx + dy * dy + dz * dz;
        let rank = (front_first && s.index >= 2, d2);
        if best.is_none_or(|(_, best_rank)| rank < best_rank) {
            best = Some((s.index, rank));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Whether a guest's request point lies at a back seat, so the guest asked for the back row.
/// A mod that wants the front row filled first asks for a front seat itself.
fn asks_for_back_seat(seats: &[SeatCandidate], pos: [f32; 3]) -> bool {
    let d2 = |s: &SeatCandidate| (0..3).map(|i| (s.world_pos[i] - pos[i]).powi(2)).sum::<f32>();
    seats
        .iter()
        .min_by(|a, b| d2(a).total_cmp(&d2(b)))
        .is_some_and(|s| s.index >= 2)
}

/// Action taken each tick for a non-seated follower chasing a vehicle on foot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FollowAction {
    /// Keep sprinting toward the vehicle.
    Sprint,
    /// Catch-up teleport behind the vehicle (only when > 60 m behind and out of view).
    CatchupTeleport { target_pos: [f32; 3] },
}

/// Return true when `target_pos` lies outside the camera's forward viewing cone defined by
/// `half_fov_cos` (e.g. `cos(60°) = 0.5`).
pub fn is_out_of_view(
    cam_pos: [f32; 3],
    cam_fwd: [f32; 3],
    target_pos: [f32; 3],
    half_fov_cos: f32,
) -> bool {
    let to = Vec3::from_array(target_pos) - Vec3::from_array(cam_pos);
    let len = to.length();
    if len <= 1e-3 {
        return false;
    }
    let fwd = Vec3::from_array(cam_fwd).normalize_or(Vec3::Y);
    (to / len).dot(fwd) < half_fov_cos
}

/// Evaluate whether a non-seated follower should keep sprinting or catch-up teleport behind
/// the vehicle. Teleports ONLY when more than 60 m (`4200` game units) away AND out of the
/// player's view.
pub fn evaluate_follow_on_foot(
    follower_pos: [f32; 3],
    vehicle_pos: [f32; 3],
    vehicle_fwd: [f32; 3],
    cam_pos: [f32; 3],
    cam_fwd: [f32; 3],
    half_fov_cos: f32,
) -> FollowAction {
    let dist = (Vec3::from_array(follower_pos) - Vec3::from_array(vehicle_pos)).length();
    if dist > CATCHUP_DISTANCE_U && is_out_of_view(cam_pos, cam_fwd, follower_pos, half_fov_cos) {
        let fwd_xy = Vec3::new(vehicle_fwd[0], vehicle_fwd[1], 0.0).normalize_or(Vec3::Y);
        let behind = Vec3::from_array(vehicle_pos) - fwd_xy * CATCHUP_BEHIND_U;
        FollowAction::CatchupTeleport {
            target_pos: behind.to_array(),
        }
    } else {
        FollowAction::Sprint
    }
}

/// How far to the side of the vehicle's track each of `followers` runs, so that they do not all
/// make for one point and end up inside each other. They keep the order they are in across the
/// track, so nobody has to cross another's way. One alone runs straight behind it.
fn chase_lanes(followers: &[(u32, [f32; 3])], vehicle_pos: [f32; 3], vehicle_fwd: Vec3) -> Vec<(u32, Vec3)> {
    let fwd = vehicle_fwd.with_z(0.0).normalize_or(Vec3::Y);
    let right = Vec3::new(fwd.y, -fwd.x, 0.0);
    let mut across: Vec<(f32, u32)> = followers
        .iter()
        .map(|&(id, pos)| ((Vec3::from_array(pos) - Vec3::from_array(vehicle_pos)).dot(right), id))
        .collect();
    across.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let middle = (across.len() as f32 - 1.0) / 2.0;
    across.iter().enumerate().map(|(i, &(_, id))| (id, right * ((i as f32 - middle) * FOLLOW_LANE_U))).collect()
}

/// Smoothstep interpolation for the 0.6 s get-in lerp.
pub fn smoothstep01(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Interpolate world position and orientation during the 0.6 s get-in transition.
pub fn interpolate_get_in_pose(
    start_pos: [f32; 3],
    start_rot: Quat,
    seat_pos: [f32; 3],
    seat_rot: Quat,
    elapsed: f32,
) -> ([f32; 3], Quat) {
    let k = smoothstep01(elapsed / GET_IN_DURATION);
    let pos = Vec3::from_array(start_pos).lerp(Vec3::from_array(seat_pos), k);
    let rot = start_rot.slerp(seat_rot, k);
    (pos.to_array(), rot)
}

// ---- Sitting pose component (read by locomotion::drive) ----------------------------------

/// Attached to an actor entity while getting into or seated inside a mod vehicle or on a
/// motorcycle's pillion seat. Read by `locomotion::drive` to play the chair sitting idle.
#[derive(Component, Clone)]
pub struct VehicleSeatedPose {
    pub clip: Option<Arc<BoundClip>>,
    pub elapsed: f32,
    /// Pelvis height (`Bip01.z`) of the sitting clip in game units so the actor's hips align
    /// cleanly onto the seat marker.
    pub bip01_z: f32,
    marker: Vec3,
    frame: Quat,
    /// What the hands hold, at the wheel or the bars.
    grips: Option<grips::SeatGrips>,
}

impl VehicleSeatedPose {
    pub fn pose(&self) -> Option<(Arc<BoundClip>, f32)> {
        let clip = self.clip.clone()?;
        let len = clip.clip.length();
        let phase = if len > 1e-4 {
            (self.elapsed / len).fract()
        } else {
            0.0
        };
        Some((clip, phase))
    }
}

// ---- Runtime state -----------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleOccupant {
    Player(u8),
    Npc(u32),
}

impl VehicleOccupant {
    pub fn to_wire(self) -> (u8, u32) {
        match self {
            VehicleOccupant::Player(peer) => (vehicle_occupant_kind::PLAYER, u32::from(peer)),
            VehicleOccupant::Npc(fid) => (vehicle_occupant_kind::NPC, fid),
        }
    }

    pub fn from_wire(kind: u8, id: u32) -> Option<Self> {
        match kind {
            vehicle_occupant_kind::PLAYER => u8::try_from(id).ok().map(VehicleOccupant::Player),
            vehicle_occupant_kind::NPC if id != 0 => Some(VehicleOccupant::Npc(id)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
enum CompanionStage {
    Approaching {
        vehicle_id: u32,
        seat_index: usize,
        pos: [f32; 3],
        heading: f32,
        /// Seconds on the way.
        waited: f32,
    },
    Entering {
        vehicle_id: u32,
        seat_index: usize,
        elapsed: f32,
        start_pos: [f32; 3],
        start_rot: Quat,
    },
    Seated {
        vehicle_id: u32,
        seat_index: usize,
    },
    FollowOnFoot {
        vehicle_id: u32,
        pos: [f32; 3],
        heading: f32,
        /// Only for want of a seat: they get in once one is free. Others cannot sit in it.
        full: bool,
    },
}

#[derive(Clone, Debug)]
struct TrackedCompanion {
    name: String,
    stage: CompanionStage,
}

#[derive(Clone, Copy, Debug)]
enum LiveVehicleRef {
    Car(HandleToken),
    Bike(Entity),
}

#[derive(Clone, Debug)]
struct LiveSeatInfo {
    index: usize,
    role: SeatRole,
    seat_world_game: [f32; 3],
    door_world_game: [f32; 3],
    exit_offset: [f32; 3],
    occupant: Option<u32>,
    /// The way a body in this seat faces, when its model says so ([`seat_facing_name`]).
    facing: Option<Quat>,
    /// The driver's, on a model with grips.
    grips: Option<grips::SeatGrips>,
}

#[derive(Clone, Debug)]
struct LiveVehicleInfo {
    vehicle_id: u32,
    label: String,
    kind: LiveVehicleRef,
    half_extents: Vec3,
    pos_game: [f32; 3],
    rot_game: [f32; 4],
    frame: Quat,
    fwd_game: Vec3,
    up_game: Vec3,
    heading: f32,
    speed_kmh: f32,
    velocity: [f32; 3],
    seats: Vec<LiveSeatInfo>,
    motions: nvf_play::codemod_p2d::SeatMotions,
    exits: nvf_play::codemod_p2d::SeatExits,
    moves: nvf_play::codemod_p2d::SeatMoves,
}

impl LiveVehicleInfo {
    /// A mod gave `seat` a way in, which is drawn for whoever takes it.
    fn shows_way_in(&self, seat: usize) -> bool {
        self.motions.contains_key(&(seat as u8, true))
    }

    /// How far a mod's way into `seat` opens its door at most. `None`: it moves none.
    fn door_opens(&self, seat: usize) -> Option<f32> {
        self.motions.get(&(seat as u8, true))?.keys.iter()
            .filter(|k| k.part == SeatPart::Door).map(|k| k.pos[0]).reduce(f32::max)
    }

    /// The way into `seat` is shut for now: its mod holds the door at 0 all the way in.
    fn door_held_shut(&self, seat: usize) -> bool {
        self.door_opens(seat).is_some_and(|open| open <= 0.0)
    }

    /// Where somebody at `pos` goes to get into `seat`: where a mod's way in has the hips first, if
    /// that is beside the vehicle, else the seat's door.
    fn boards_from(&self, seat: usize, pos: [f32; 3]) -> [f32; 3] {
        let origin = Vec3::from_array(self.pos_game);
        let half = self.half_extents;
        let first = self.motions.get(&(seat as u8, true)).and_then(|m| {
            m.keys.iter().filter(|k| k.part == SeatPart::Hips).min_by(|a, b| a.time.total_cmp(&b.time))
        }).filter(|k| k.anchor == SeatAnchor::Vehicle);
        let door = self.seats.get(seat).map_or(self.pos_game, |s| s.door_world_game);
        let Some(key) = first else { return door };
        let mut at = Vec3::from_array(key.pos);
        if matches!(self.kind, LiveVehicleRef::Bike(_)) {
            // Its way in is mirrored for whoever comes from the other side.
            let side = (self.frame.inverse() * (Vec3::from_array(pos) - origin)).x;
            at.x = at.x.abs().max(half.x + STEP_IN_REACH * 0.5).copysign(side);
        } else if at.x.abs() < half.x && at.y.abs() < half.y {
            return door;
        }
        let place = origin + self.frame * at;
        [place.x, place.y, pos[2]]
    }

    /// How long a body that got out of `seat` to `feet` is drawn on the way a mod gave it there.
    fn way_out_seconds(&self, seat: usize, feet: [f32; 3]) -> Option<f32> {
        let at = self.frame.inverse() * (Vec3::from_array(feet) - Vec3::from_array(self.pos_game));
        let away = |e: &SeatExit| (Vec3::from_array(e.pos) - at).truncate().length();
        self.exits.get(&(seat as u8))
            .and_then(|exits| exits.iter().min_by(|a, b| away(a).total_cmp(&away(b)))?.motion.as_ref())
            .or_else(|| self.motions.get(&(seat as u8, false)).map(|m| &**m))
            .map(|m| m.duration)
    }

    /// Where to walk next from `pos` to get to `door` without going through the vehicle.
    fn way_round(&self, pos: [f32; 3], door: [f32; 3]) -> [f32; 3] {
        let origin = Vec3::from_array(self.pos_game);
        let local = |p: [f32; 3]| self.frame.inverse() * (Vec3::from_array(p) - origin);
        let (at, to) = (local(pos), local(door));
        let half = self.half_extents;
        let side = if to.x < 0.0 { -1.0 } else { 1.0 };
        let world = |x: f32, y: f32| (origin + self.frame * Vec3::new(x, y, to.z)).to_array();
        if to.x.abs() < half.x && to.y.abs() >= half.y {
            // The way in is at an end: out to the side first when at the other end, then along it.
            let beside = (half.x + WALK_ROUND_CLEAR).copysign(at.x);
            return if at.y * to.y.signum() >= half.y { door }
                else if at.x.abs() < half.x { world(beside, at.y) }
                else { world(beside, (half.y + WALK_ROUND_CLEAR).copysign(to.y)) };
        }
        if at.x * side >= half.x {
            return door;
        }
        let end = (half.y + WALK_ROUND_CLEAR).copysign(at.y);
        // Along the far side to the nearer end first, then across it.
        let x = if at.y.abs() < half.y + WALK_ROUND_CLEAR * 0.5 {
            (half.x + WALK_ROUND_CLEAR).copysign(at.x)
        } else {
            // Clear of the side: a walker stops a little short, and must be past it by then.
            to.x.abs().max(half.x + WALK_ROUND_CLEAR * 0.5) * side
        };
        world(x, end)
    }
}

/// One of the host's NPCs as a guest has heard it and draws it, a little behind.
pub(crate) struct NpcSeen {
    /// The time it is drawn at.
    pub drawn_at: f32,
    /// When each of its last states was, and where it stood.
    pub states: Vec<(f32, [f32; 3])>,
    /// Dead or knocked down.
    pub down: bool,
}

impl NpcSeen {
    /// When it last stood somewhere else than on the seat at `mark`, up to `heard`: it got in from there.
    fn stood_until(&self, heard: f32, mark: Option<[f32; 3]>) -> Option<f32> {
        // Until the first vehicle collection there is no evidence of a walk up.
        // Treating every sample as off-seat hides even a seated-only first snapshot.
        mark?;
        self.states.iter().rev().find(|(at, feet)| *at <= heard && !on_seat(*feet, mark)).map(|(at, _)| *at)
    }

    /// Whether it is drawn on the seat at `mark` now.
    fn drawn_on(&self, mark: Option<[f32; 3]>) -> bool {
        self.states.iter().rev().find(|(at, _)| *at <= self.drawn_at).or(self.states.first())
            .is_some_and(|(_, feet)| on_seat(*feet, mark))
    }
}

fn on_seat(feet: [f32; 3], mark: Option<[f32; 3]>) -> bool {
    mark.is_some_and(|m| (feet[0] - m[0]).hypot(feet[1] - m[1]) < ON_SEAT)
}

/// Host only: an NPC that got out, kept where it was put while the way there is drawn.
#[derive(Clone, Copy, Debug)]
struct SteppingOut {
    vehicle_id: u32,
    feet: [f32; 3],
    heading: f32,
    left: f32,
}

impl SteppingOut {
    fn finished(&mut self, dt: f32, down: bool, reseated: bool, vehicles: &[LiveVehicleInfo]) -> bool {
        self.left -= dt;
        down || reseated || self.left <= 0.0 || !vehicles.iter().any(|v| v.vehicle_id == self.vehicle_id)
    }
}

#[derive(Default)]
struct RemoteAttachment {
    history: crate::vehicle_replica::VehicleReplica,
    at: f64,
    sit: bool,
    source: (u32, Option<u8>),
    binding: Option<(RigSeat, f64)>,
}

struct DrawRider {
    actor: u32,
    rig: (OwnerScope, HandleToken),
    socket: RigSeat,
    posed: bool,
    walker: Option<Entity>,
}

/// Central resource tracking companion seating/following and co-op vehicle seat sync.
#[derive(Resource, Default)]
pub struct VehiclePassengersState {
    companion_world: Option<u64>,
    /// Host only: each bike as last sent, so one that still moves with nobody on it (going onto
    /// its stand, sliding after a crash) is sent as often as a ridden one.
    sent_bikes: HashMap<u32, SentBike>,
    /// Host only: each vehicle's steering and wheels as last sent, and heartbeats since all were.
    sent_parts: HashMap<u32, PartsWire>,
    parts_beat: u32,
    /// Guest only: the steering and wheels the host sends.
    parts: HashMap<u32, RemoteParts>,
    motion: motion::Frame,
    driver_slots: BTreeMap<u32, usize>,
    coop_connected: bool,
    coop_is_host: bool,
    local_peer_id: u8,
    /// Mapping `peer_id -> actor reference` (host stand-in FormID or guest puppet ref).
    peer_refs: HashMap<u8, u32>,
    /// The players seen in this player's own cell or worldspace.
    peers_here: std::collections::BTreeSet<u8>,
    /// Authoritative seat table `(vehicle_id, seat_index) -> occupant`.
    /// On solo/host this is owned locally; on a guest this mirrors the host's snapshot.
    seats: BTreeMap<(u32, usize), VehicleOccupant>,
    /// Guest only: where each seat is drawn.
    seat_marks: BTreeMap<(u32, usize), [f32; 3]>,
    /// Guest only: NPCs the host has in a seat, or out of one, who are not drawn there yet, and when
    /// this game heard of it ([`Self::guest_show_host_seats`]).
    boarding: BTreeMap<u32, (f32, (u32, usize))>,
    leaving: BTreeMap<u32, f32>,
    /// Active companion state machines keyed by companion FormID (solo & host only).
    companions: BTreeMap<u32, TrackedCompanion>,
    /// NPCs on their way out of a seat ([`SteppingOut`]).
    stepping_out: BTreeMap<u32, SteppingOut>,
    /// People a mod attached to something here (`attachments.attach_actor`): their AI has
    /// them where they ride, or it keeps them where they got on, out of the loaded area.
    held_riders: BTreeSet<u32>,
    /// Keep ejected followers on foot until their driver leaves.
    ejected: BTreeMap<u32, u32>,
    /// Reliable launch actions may arrive before the seat snapshot.
    pending_launches: Vec<(nvf_play::coop_vehicle_seats::Launch, f32)>,
    /// Current drawn car seat for the late third-person player correction.
    pub(crate) player_car_seat: Option<(Vec3, Quat)>,
    /// Previous local guest seat assignment `(vehicle_id, seat_index)` to detect dismount.
    guest_local_seat: Option<(u32, usize)>,
    /// Guest only: throws the host sent, for [`throws::throw_people`].
    heard_throws: Vec<throws::Heard>,
    /// The other players' stand-ins thrown off their seats, by reference, until they fall.
    thrown_stand_ins: HashMap<u32, throws::ThrownStandIn>,
    /// Guest only: how the player sits now.
    seated: Option<throws::Seated>,
    /// Guest only: the vehicle the player was just thrown from, and how long the host's seat table
    /// may still show them in it.
    thrown_out: Option<(u32, f32)>,
    /// Guest only: retry leaving this exact seat until the host no longer assigns it.
    travelled_out: Option<TravelLeave>,
    /// After disabling, even a grant still in flight must wait for a fresh Enter.
    decline_seats: bool,
    /// Guests hear every crossing. A later car must not replace ours.
    placed: BTreeMap<u32, DoorPlacement>,
    /// Guest only: where the scripts saw the local player's seat this frame, and where it is drawn.
    camera_seat: Option<([f32; 3], [f32; 3])>,
    /// Last logged local/host seat assignments so enter/leave logs fire cleanly once.
    logged_player_seats: BTreeMap<u8, (u32, usize, String)>,
    /// Throttle timers for periodic pose broadcast and guest driving input.
    pose_sync_accum: f32,
    drive_input_accum: f32,
    /// Guest only: the weight shift last sent for the bike they drive, and how long ago.
    sent_weight: (i8, f32),
    /// Guest only: the heading last frame of the bike the player sits behind.
    pillion_heading: Option<f32>,
    /// Actor FormIDs currently locked to a vehicle seat with sitting pose.
    seated_entities: BTreeSet<u32>,
    /// Guest only: smoothed pose history of host-driven vehicles, and the local clock it runs on.
    replicas: HashMap<u32, crate::vehicle_replica::VehicleReplica>,
    rig_sync: rig_collision::SyncState,
    sent_attachments: BTreeMap<u32, SeatBinding>,
    sent_walkers: BTreeMap<u8, WalkerGrant>,
    attachment_trip: Option<u64>,
    attachment_space: u32,
    remote_attachments: BTreeMap<u32, RemoteAttachment>,
    draw_riders: Vec<DrawRider>,
    held_attachment: Option<([f32; 3], [f32; 4])>,
    // Untimestamped rig and attachment samples use local arrival time. Vehicle
    // timestamps can jump on first sync or rewind to present a contact.
    attachment_clock: f64,
    replica_clock: f64,
    replica_log_accum: f32,
    /// Guest only: the host's clock by its newest pose, run on between packets.
    newest_pose: Option<f64>,
    moving: BTreeSet<u32>,
    traces: Vec<ContactTrace>,
    last_trace_sample: f64,
    contact_frame: Option<f64>,
    idle_sync_accum: f32,
}

/// A bike's place and turn as last sent.
#[derive(Clone, Copy)]
struct SentBike {
    pos: Vec3,
    rot: Quat,
}

impl SentBike {
    fn moved(&self, now: &Self) -> bool {
        self.pos.distance(now.pos) > 0.1 || self.rot.angle_between(now.rot) > 0.002
    }
}

/// One vehicle's steering and wheels as the host sent them, drawn on the same clock as its pose.
#[derive(Default)]
struct RemoteParts {
    seen: VecDeque<(f64, VehicleParts)>,
    /// How far each wheel has turned, radians, and the time it was turned to.
    spin: [f32; MAX_WHEELS],
    drawn: Option<f64>,
    /// A bike's bars, front and rear wheel, and where they are at rest.
    nodes: [Option<(Entity, Transform)>; 3],
}

impl RemoteParts {
    const KEEP: usize = 10;
    /// Wheels still turning when packets stop coming run on this long, then stop over `FADE`.
    const RUN_ON: f64 = 0.1;
    const FADE: f64 = 0.15;

    /// As they are at host time `t`. Parts that stand still are not sent, so after a gap they
    /// were as last known until just before this.
    fn push(&mut self, t: f64, parts: VehicleParts) {
        // The host's clock began again.
        if self.seen.back().is_some_and(|&(last, _)| t < last - 1.0) {
            self.seen.clear();
        }
        if let Some(&(last, was)) = self.seen.back() {
            if t <= last {
                return;
            }
            if t - last > 0.1 {
                self.seen.push_back((t - f64::from(POSE_SYNC_INTERVAL), was));
            }
        }
        self.seen.push_back((t, parts));
        while self.seen.len() > Self::KEEP {
            self.seen.pop_front();
        }
    }

    /// What to draw at `now`, as far behind as the vehicle's pose is; the newest is held.
    fn at(&self, now: f64) -> VehicleParts {
        let t = now - crate::vehicle_replica::RENDER_DELAY;
        let Some(i) = self.seen.iter().position(|&(at, _)| at > t) else {
            let Some(&(last, mut parts)) = self.seen.back() else { return VehicleParts::default() };
            let left = 1.0 - ((t - last - Self::RUN_ON) / Self::FADE).clamp(0.0, 1.0) as f32;
            for wheel in &mut parts.wheels {
                wheel.speed *= left;
            }
            return parts;
        };
        let (tb, mut parts) = self.seen[i];
        let Some(&(ta, a)) = i.checked_sub(1).and_then(|i| self.seen.get(i)) else { return parts };
        let u = ((t - ta) / (tb - ta).max(1e-6)) as f32;
        parts.steer = a.steer + (parts.steer - a.steer) * u;
        for (b, a) in parts.wheels.iter_mut().zip(&a.wheels) {
            b.speed = a.speed + (b.speed - a.speed) * u;
            b.travel = a.travel + (b.travel - a.travel) * u;
            b.slip = a.slip + (b.slip - a.slip) * u;
        }
        parts
    }

    /// What to draw at `now`, with the wheels turned on to then.
    fn turn_to(&mut self, now: f64) -> VehicleParts {
        let parts = self.at(now);
        let dt = (now - self.drawn.replace(now).unwrap_or(now)).clamp(0.0, 0.25) as f32;
        for (spin, wheel) in self.spin.iter_mut().zip(&parts.wheels) {
            *spin = (*spin + wheel.speed * dt) % std::f32::consts::TAU;
        }
        parts
    }

    /// A bike's bars and wheels as they are at rest, for when it is no longer drawn from here.
    fn put_back(&self, transforms: &mut Query<&mut Transform>) {
        for (node, rest) in self.nodes.into_iter().flatten() {
            if let Ok(mut tf) = transforms.get_mut(node) {
                *tf = rest;
            }
        }
    }

    /// Turn a bike's bars and wheels to `parts`. `nodes` are its bars, front and rear wheel.
    fn draw_bike(&mut self, parts: &VehicleParts, nodes: [Option<Entity>; 3], scale: f32, transforms: &mut Query<&mut Transform>) {
        for (i, (kept, node)) in self.nodes.iter_mut().zip(nodes).enumerate() {
            if kept.map(|k| k.0) != node {
                *kept = node.and_then(|node| Some((node, *transforms.get(node).ok()?)));
            }
            let Some((node, rest)) = *kept else { continue };
            let Ok(mut tf) = transforms.get_mut(node) else { continue };
            *tf = match i.checked_sub(1) {
                None => Transform { rotation: rest.rotation * Quat::from_rotation_y(parts.steer * BARS_MOST), ..rest },
                Some(wheel) => wheel_pose(rest, -self.spin[wheel], parts.wheels[wheel].travel, scale),
            };
        }
    }
}

/// Whether this is a live attachment pose or its accompanying rig binding for `peer`.
pub(crate) fn attachment_for(channel: u8, bytes: &[u8], peer: u8) -> bool {
    channel == game::VEHICLE_SEATS && (matches!(SeatWireMsg::decode(bytes),
        Some(SeatWireMsg::Attachment { peer: Some(id), active: true, .. }) if id == peer)
        || matches!(SeatBinding::decode(bytes),
            Some(SeatBinding { peer: Some(id), socket: Some(_), .. }) if id == peer))
}

impl VehiclePassengersState {
    /// This guest, `peer`, is summoned: the host has ended what it rode, so the last pose of
    /// that and those still waiting here go. What it gets on later starts anew.
    pub(crate) fn summoned(&mut self, peer: u8, tables: Option<&mut Tables>, seat: &mut PlayerSeat) {
        if let Some(t) = tables {
            t.actions_in.retain(|(from, _, channel, bytes)| {
                *from != 0 || !attachment_for(*channel, bytes, peer)
            });
        }
        self.remote_attachments.remove(&PLAYER_REF);
        self.draw_riders.retain(|r| r.actor != PLAYER_REF);
        if self.held_attachment.take().is_some() && seat.attached {
            seat.travelled();
            seat.attached = false;
            seat.seated = false;
            seat.leave = false;
        }
    }

    /// The seats NPCs sit in.
    fn npc_seats(&self) -> Vec<((u32, usize), u32)> {
        self.seats.iter()
            .filter_map(|(&seat, &who)| match who {
                VehicleOccupant::Npc(npc) => Some((seat, npc)),
                VehicleOccupant::Player(_) => None,
            })
            .collect()
    }

    fn note_contact(&mut self, id: u32, other: u32, stamp: u32, closing: f32, dv: f32) {
        if self.traces.len() < 64 && !self.traces.iter().any(|t| t.id == id && t.other == other
            && stamp.saturating_sub(t.stamp) < 500) {
            self.traces.push(ContactTrace { id, other, stamp, closing, dv, next: 0 });
        }
    }

    pub fn set_coop_role<const MODDED: bool>(&mut self, connected: bool, is_host: bool, local_peer_id: u8) {
        let was_guest = self.coop_connected && !self.coop_is_host;
        if self.coop_connected && (!connected || self.coop_is_host != is_host) {
            self.remote_attachments.clear();
            self.sent_attachments.clear();
            self.sent_walkers.clear();
            self.draw_riders.clear();
            self.rig_sync.reset();
        }
        let changed_peer = self.local_peer_id != local_peer_id;
        self.coop_connected = connected;
        self.coop_is_host = is_host;
        self.local_peer_id = local_peer_id;
        if is_host || local_peer_id == 0 || changed_peer {
            self.decline_seats = false;
            self.travelled_out = None;
        } else if was_guest && !connected {
            self.decline_seats = true;
        }
        if was_guest && (!connected || is_host || changed_peer) {
            self.attachment_trip = None;
            self.draw_riders.clear();
            self.clear_throws();
            self.boarding.clear();
            self.leaving.clear();
            self.sent_weight = (0, WEIGHT_INTERVAL);
            self.replicas.clear();
            self.newest_pose = None;
            self.travelled_out = None;
            self.placed.clear();
            // Their times are of the clock that starts again.
            self.remote_attachments.clear();
            self.attachment_clock = 0.0;
            self.replica_clock = 0.0;
            self.contact_frame = None;
            self.drive_input_accum = 0.0;
        }
        if !connected {
            self.sent_bikes.clear();
            self.sent_parts.clear();
            self.traces.clear();
            self.moving.clear();
        }
        if !connected || (MODDED && was_guest && is_host) {
            self.peer_refs.clear();
            self.pending_launches.clear();
            if was_guest {
                self.seats.clear();
                if MODDED {
                    self.replicas.clear();
                } else {
                    self.guest_local_seat = None;
                }
            }
        }
    }

    // A load, death or disconnect has its own placement. Forget only our hold.
    fn discard_held_attachment(&mut self, seat: Option<&mut PlayerSeat>) {
        let Some((pos, _)) = self.held_attachment.take() else { return };
        if let Some(ps) = seat.filter(|s| s.on.is_none() && s.hold == Some(pos)) {
            ps.attached = false;
            ps.hold = None;
            ps.seated = false;
            ps.leave = false;
        }
    }

    pub fn set_peer_refs(&mut self, refs: HashMap<u8, u32>) {
        self.peer_refs = refs;
        // A puppet can acquire a real actor reference mid-ride. Discard
        // the old key before the next host sample creates the new one.
        if !self.remote_attachments.is_empty() {
            let local = self.local_peer_id;
            let refs = &self.peer_refs;
            self.remote_attachments.retain(|&id, seat| match seat.source.1 {
                Some(peer) if peer != local => refs.get(&peer).copied()
                    .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(peer)) == id,
                _ => true,
            });
        }
    }

    pub(crate) fn set_peers_here(&mut self, here: std::collections::BTreeSet<u8>) {
        self.peers_here = here;
    }

    /// The vehicles the seat table puts a player in who is in this place too.
    fn ridden_here(&self) -> std::collections::BTreeSet<u32> {
        self.seats.iter().filter(|(_, rider)| match rider {
            VehicleOccupant::Player(id) => *id == self.local_peer_id || self.peers_here.contains(id),
            VehicleOccupant::Npc(_) => false,
        }).map(|(&(vehicle, _), _)| vehicle).collect()
    }

    pub(crate) fn forget_rider(&mut self, peer: u8, actors: [u32; 2]) {
        for actor in actors {
            self.remote_attachments.remove(&actor);
        }
        self.draw_riders.retain(|r| !actors.contains(&r.actor));
        self.seats.retain(|_, occ| match *occ {
            VehicleOccupant::Player(id) => id != peer,
            VehicleOccupant::Npc(actor) => !actors.contains(&actor),
        });
        self.motion.cancel.remove(&peer);
        self.logged_player_seats.remove(&peer);
        self.peer_refs.remove(&peer);
    }

    fn attachment_actor(&self, actor: u32, peer: Option<u8>) -> Option<u32> {
        match peer {
            Some(pid) if pid == self.local_peer_id => Some(PLAYER_REF),
            Some(pid) => Some(self.peer_refs.get(&pid).copied()
                .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(pid))),
            None => (actor != PLAYER_REF).then_some(actor),
        }
    }

    fn bind_replica(&mut self, binding: SeatBinding) {
        if binding.space != self.attachment_space { return; }
        let Some(id) = self.attachment_actor(binding.actor, binding.peer) else { return };
        let Some(seat) = self.remote_attachments.get_mut(&id) else { return };
        if seat.source == (binding.actor, binding.peer) {
            seat.binding = binding.socket.map(|s| (s, self.attachment_clock));
        }
    }

    /// Which seat of the vehicle `actor` has, by its name in this game.
    fn seat_in(&self, vehicle_id: u32, actor: u32) -> Option<usize> {
        self.seats.iter().find_map(|(&(vid, seat), occ)| {
            let here = match *occ {
                VehicleOccupant::Npc(id) => id == actor,
                VehicleOccupant::Player(id) if id == self.local_peer_id => actor == PLAYER_REF,
                VehicleOccupant::Player(id) => {
                    actor == nvf_play::coop_downed::PUPPET_BASE + u32::from(id) || self.peer_refs.get(&id) == Some(&actor)
                }
            };
            (vid == vehicle_id && here).then_some(seat)
        })
    }

    /// The other player whose body `actor` is here.
    fn peer_of(&self, actor: u32) -> Option<u8> {
        self.seats.values().find_map(|occ| match *occ {
            VehicleOccupant::Player(id) if id != self.local_peer_id => {
                let puppet = nvf_play::coop_downed::PUPPET_BASE + u32::from(id);
                (actor == puppet || self.peer_refs.get(&id) == Some(&actor)).then_some(id)
            }
            _ => None,
        })
    }

    pub(crate) fn remote_driver(&self, vehicle_id: u32, peer: u8) -> bool {
        self.coop_is_host
            && peer != 0
            && self.driver_slots.get(&vehicle_id).is_some_and(|&slot| {
                self.seats.get(&(vehicle_id, slot)) == Some(&VehicleOccupant::Player(peer))
            })
    }

    /// A live, present guest in front. Reserve room for both riders on the wire.
    fn pillion_driver(&self, id: u32, actor: u32) -> bool {
        let Some(&VehicleOccupant::Player(peer)) = self.seats.get(&(id, 0)) else { return false };
        let rear = self.seats.get(&(id, 1));
        self.coop_connected && self.remote_driver(id, peer)
            && self.peers_here.contains(&peer) && self.peer_refs.get(&peer) == Some(&actor)
            && actor != 0 && actor != PLAYER_REF && id != 0
            && rear.is_none_or(|who| *who == VehicleOccupant::Player(0))
            && self.seats.len() + usize::from(rear.is_none()) <= MAX_VEHICLE_SEATS
    }

    fn pillion_in_transit(&self, id: u32, actor: u32) -> bool {
        let Some(&VehicleOccupant::Player(peer)) = self.seats.get(&(id, 0)) else { return false };
        self.coop_connected && self.remote_driver(id, peer)
            && self.peer_refs.get(&peer) == Some(&actor)
            && self.seats.get(&(id, 1)) == Some(&VehicleOccupant::Player(0))
    }

    /// Build the bounded `VehicleSeatSync` slice carried on `PlayerState` by the host.
    pub fn wire_seat_entries(&self) -> Vec<VehicleSeatSync> {
        let mut out = Vec::with_capacity(self.seats.len().min(MAX_VEHICLE_SEATS));
        for (&(vehicle_id, seat_index), &occ) in &self.seats {
            if out.len() >= MAX_VEHICLE_SEATS || vehicle_id == 0 || seat_index > 7 {
                break;
            }
            let (occupant_kind, occupant_id) = occ.to_wire();
            let entry = VehicleSeatSync {
                vehicle_id,
                seat_index: seat_index as u8,
                occupant_kind,
                occupant_id,
            };
            if entry.is_valid() {
                out.push(entry);
            }
        }
        out
    }

    /// A grant can arrive after the last mod went off. Remember only the seat to refuse.
    pub(crate) fn decline_disabled_seat(&mut self, entries: &[VehicleSeatSync]) {
        if !self.decline_seats {
            return;
        }
        let mine = VehicleOccupant::Player(self.local_peer_id);
        let seat = entries.iter().find(|e| e.is_valid()
            && VehicleOccupant::from_wire(e.occupant_kind, e.occupant_id) == Some(mine))
            .map(|e| (e.vehicle_id, usize::from(e.seat_index)));
        if self.travelled_out.map(|l| l.seat) != seat {
            self.travelled_out = seat.map(|seat| TravelLeave { seat, retry_in: 0.0 });
        }
    }

    /// Replace the guest's mirrored seat table with the host's authoritative `PlayerState` snapshot.
    pub fn guest_apply_host_seats(&mut self, entries: &[VehicleSeatSync]) {
        if !self.coop_connected || self.coop_is_host {
            return;
        }
        let mut next = BTreeMap::new();
        for &e in entries {
            if !e.is_valid() {
                continue;
            }
            if let Some(occ) = VehicleOccupant::from_wire(e.occupant_kind, e.occupant_id) {
                next.insert((e.vehicle_id, usize::from(e.seat_index)), occ);
            }
        }
        self.decline_disabled_seat(entries);
        self.discard_reseated_throws(&next);
        self.boarding.retain(|npc, (_, seat)| next.get(seat) == Some(&VehicleOccupant::Npc(*npc)));
        self.seats = next;
        if let Some(left) = self.travelled_out {
            if self.seats.get(&left.seat) == Some(&VehicleOccupant::Player(self.local_peer_id)) {
                self.seats.remove(&left.seat);
            } else {
                self.travelled_out = None;
            }
        }
    }

    /// [`Self::guest_apply_host_seats`] with the host's NPCs as they are drawn here, by `seen`. An NPC is
    /// drawn behind its newest state, so a seat taken as soon as it is heard finds it still running up
    /// to the vehicle: it takes its seat where the host had it do so, and leaves it once it is drawn
    /// where it got out.
    pub(crate) fn guest_show_host_seats(&mut self, entries: &[VehicleSeatSync], now: f32, seen: impl Fn(u32) -> Option<NpcSeen>) {
        let shown: BTreeMap<u32, (u32, usize)> = self.npc_seats().into_iter().map(|(seat, npc)| (npc, seat)).collect();
        self.guest_apply_host_seats(entries);
        let told: BTreeMap<u32, (u32, usize)> = self.npc_seats().into_iter().map(|(seat, npc)| (npc, seat)).collect();
        self.boarding.retain(|npc, _| told.contains_key(npc) && !shown.contains_key(npc));
        self.leaving.retain(|npc, _| shown.contains_key(npc) && !told.contains_key(npc));
        for (npc, seat) in &told {
            if shown.contains_key(npc) { continue }
            let heard = self.boarding.get(npc).map_or(now, |&(at, _)| at);
            let mark = self.seat_marks.get(seat).copied();
            let waits = seen(*npc).is_some_and(|s| !s.down && s.stood_until(heard, mark).is_some_and(|at| s.drawn_at < at));
            if waits {
                self.boarding.insert(*npc, (heard, *seat));
                self.seats.remove(seat);
            } else {
                self.boarding.remove(npc);
            }
        }
        for (npc, seat) in &shown {
            if told.contains_key(npc) { continue }
            let heard = *self.leaving.entry(*npc).or_insert(now);
            let mark = self.seat_marks.get(seat).copied();
            let waits = now - heard < LEFT_SEAT_WAIT + DRAWN_BEHIND_MAX && !self.motion.flung.contains_key(seat)
                && seen(*npc).is_some_and(|s| !s.down && s.drawn_at < heard + LEFT_SEAT_WAIT && s.drawn_on(mark));
            if waits { self.seats.entry(*seat).or_insert(VehicleOccupant::Npc(*npc)); }
        }
    }

    /// Retain the complete crew of a visible car or one taking us through a door.
    pub fn guest_apply_away_host_seats(&mut self, entries: &[VehicleSeatSync], visible: &[u32]) {
        let me = VehicleOccupant::Player(self.local_peer_id);
        let mine = entries.iter().find(|e| e.is_valid() &&
            VehicleOccupant::from_wire(e.occupant_kind, e.occupant_id) == Some(me)).map(|e| e.vehicle_id);
        let relevant: Vec<_> = entries.iter().copied().filter(|e|
            Some(e.vehicle_id) == mine || visible.contains(&e.vehicle_id)).collect();
        self.guest_apply_host_seats(&relevant);
    }

    /// Losing sight of the host clears the mirror but cannot acknowledge a Leave.
    pub(crate) fn guest_no_host_snapshot(&mut self) {
        self.seats.clear();
        self.boarding.clear();
        self.leaving.clear();
    }

    fn enter_requested(&mut self, vehicle_id: u32) {
        self.decline_seats = false;
        self.travelled_out = self.travelled_out.filter(|left| left.seat.0 != vehicle_id);
        // This boarding started after any placements already heard for the car.
        self.placed.remove(&vehicle_id);
        self.cancel_local_throw();
    }

    fn remember_placement(&mut self, id: u32, world: u32, pos: [f32; 3], rot: [f32; 4]) {
        // The reliable stream put our ejection before this car's crossing.
        if self.thrown_before_gate(id) {
            self.placed.remove(&id);
            return;
        }
        self.placed.insert(id, DoorPlacement { world, pos, rot, left: PLACED_KEPT });
    }

    fn age_placements(&mut self, dt: f32) {
        self.placed.retain(|_, p| {
            p.left -= dt;
            p.left > 0.0
        });
    }

    fn travel_leave_due(&mut self, dt: f32) -> Option<u32> {
        let left = self.travelled_out.as_mut()?;
        left.retry_in -= dt;
        if left.retry_in > 0.0 {
            return None;
        }
        left.retry_in = LEAVE_RETRY;
        Some(left.seat.0)
    }

    /// Out of the seat the host gave this guest, and whether there was one. In a session that goes
    /// on (the last mod went off) the host is told, and an older word of the seat is not taken.
    fn release_guest_seat(&mut self, tables: Option<&mut Tables>) -> bool {
        let Some(seat) = self.guest_local_seat.take() else { return false };
        if let Some(t) = tables.filter(|t| t.on && !t.host && t.me == Some(self.local_peer_id)) {
            t.send(0, game::VEHICLE_SEATS, SeatWireMsg::Leave { vehicle_id: seat.0 }.encode());
            self.travelled_out = Some(TravelLeave { seat, retry_in: LEAVE_RETRY });
        }
        true
    }

    /// Use one ordinary input slot for a change or a periodic refresh.
    fn weight_message(&mut self, vehicle_id: u32, shift: i8) -> Option<SeatWireMsg> {
        let (last, age) = self.sent_weight;
        if age < WEIGHT_INTERVAL || (shift == last && age < WEIGHT_REFRESH) {
            return None;
        }
        self.sent_weight = (shift, 0.0);
        Some(SeatWireMsg::RiderWeight { vehicle_id, shift })
    }

    /// Guest: a travel put the player down at `feet`. The vehicle they left by it, for the host to
    /// hear; `None` when they sat in none or arrive at it. `place` is where a vehicle is.
    fn travel_out(&mut self, feet: [f32; 3], place: impl Fn(u32) -> Option<[f32; 3]>) -> Option<u32> {
        let me = VehicleOccupant::Player(self.local_peer_id);
        let seated = self.seats.iter().find_map(|(&seat, &occ)| (occ == me).then_some(seat));
        let seat = seated.or(self.guest_local_seat)?;
        let from = seat.0;
        if place(from).is_some_and(|at| Phase2dBridge::travel_arrives_at(at, feet)) {
            return None;
        }
        self.cancel_local_throw();
        if seated.is_some() {
            self.seats.remove(&seat);
        }
        self.guest_local_seat = None;
        self.travelled_out = Some(TravelLeave { seat, retry_in: 0.0 });
        self.placed.clear();
        Some(from)
    }

    /// Whether the player `peer` has a seat in any vehicle.
    pub fn has_a_seat(&self, peer: u8) -> bool {
        self.seats.values().any(|o| *o == VehicleOccupant::Player(peer))
    }

    /// Put `who` in a seat (vehicle, seat index) of the table.
    #[cfg(test)]
    pub fn put_in_seat(&mut self, seat: (u32, usize), who: VehicleOccupant) {
        self.seats.insert(seat, who);
    }

    /// Return the current seat table (for tests).
    #[cfg(test)]
    pub fn seat_assignments(&self) -> &BTreeMap<(u32, usize), VehicleOccupant> {
        &self.seats
    }
}

// ---- Geometry & anatomy helpers ----------------------------------------------------------

fn door_marker_name(seat_idx: usize) -> &'static str {
    match seat_idx {
        0 | 2 => "door_l",
        _ => "door_r",
    }
}

fn marker_world_bevy(
    root: Entity,
    marker: Entity,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Option<Vec3> {
    let local = point_in_root(root, marker, transforms, parents)?;
    Some(transforms.get(root).ok()?.transform_point(local))
}

pub(crate) fn point_in_root(
    root: Entity,
    marker: Entity,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Option<Vec3> {
    let mut local = Vec3::ZERO;
    let mut cur = marker;
    let mut hops = 0usize;
    while cur != root {
        let tf = transforms.get(cur).ok()?;
        local = tf.transform_point(local);
        cur = parents.get(cur).ok()?.parent();
        hops += 1;
        if hops > 32 {
            return None;
        }
    }
    Some(local)
}

/// How `node` is turned from `root`, by the transforms as they are now.
fn turn_in_root(
    root: Entity,
    node: Entity,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Option<Quat> {
    let mut turn = Quat::IDENTITY;
    let mut cur = node;
    for _ in 0..=32 {
        if cur == root {
            return Some(turn);
        }
        turn = transforms.get(cur).ok()?.rotation * turn;
        cur = parents.get(cur).ok()?.parent();
    }
    None
}

fn rotate_vec3_by_quat(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let raw = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    let quat = if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    };
    (quat * Vec3::from_array(v)).to_array()
}

fn transform_point_game(pos: [f32; 3], rot: [f32; 4], local: [f32; 3]) -> [f32; 3] {
    let r = rotate_vec3_by_quat(rot, local);
    [pos[0] + r[0], pos[1] + r[1], pos[2] + r[2]]
}

fn heading_from_fwd(fwd: Vec3) -> f32 {
    if fwd.x.hypot(fwd.y) > 1e-4 {
        fwd.x.atan2(fwd.y).rem_euclid(std::f32::consts::TAU)
    } else {
        0.0
    }
}

fn measure_skeleton_height(rig: &ActorRig) -> Option<f32> {
    if let Some(&head_idx) = rig.skel.by_name.get("Bip01 Head") {
        if let Some(aff) = rig.skel.bind_world.get(head_idx) {
            let z = aff.translation.z;
            if z.is_finite() && z > 1.0 {
                return Some(z * (1.0 + SKULL_SHARE));
            }
        }
    }
    let mut max_z = 0.0_f32;
    for aff in &rig.skel.bind_world {
        let z = aff.translation.z;
        if z.is_finite() && z > max_z {
            max_z = z;
        }
    }
    (max_z > 1.0).then_some(max_z)
}

fn inspect_actor_anatomy(
    actor_id: u32,
    base_id: u32,
    actor_world: Option<&ActorWorld>,
    sim: Option<&SimState>,
    rig: Option<&ActorRig>,
) -> ActorSeatAnatomy {
    let placed_scale = sim
        .and_then(|s| s.script_scale(actor_id).or_else(|| s.world.peek(FormId(actor_id)).and_then(|r| r.scale)))
        .unwrap_or(1.0)
        .max(0.1);
    let skel_height = rig.and_then(measure_skeleton_height);

    if let Some(aw) = actor_world {
        let bf = FormId(base_id);
        let is_crea = aw.actors.creatures.contains_key(&bf)
            || aw.actors.leveled_creatures.contains_key(&bf)
            || aw.actors.sigs.get(&bf).is_some_and(|sig| sig == b"CREA" || sig == b"LVLC");
        if is_crea {
            let crea = aw.actors.creatures.get(&bf);
            let skeleton = rig
                .map(|r| r.skeleton.clone())
                .or_else(|| crea.and_then(|c| c.skeleton.clone()))
                .unwrap_or_default();
            let base_scale = crea.and_then(|c| c.base_scale).unwrap_or(1.0) as f32;
            return ActorSeatAnatomy {
                is_creature: true,
                creature_kind: crea.and_then(|c| c.kind.clone()),
                skeleton,
                skeleton_height_u: skel_height,
                race_height: 1.0,
                actor_scale: base_scale * placed_scale,
                is_child: false,
                race_edid: crea.and_then(|c| c.edid.clone()),
            };
        }
        if let Some(npc) = aw.actors.npcs.get(&bf) {
            let race = npc.race.and_then(|r| aw.actors.races.get(&r));
            let race_height = race
                .map(|r| r.height[usize::from(npc.female)] as f32)
                .filter(|h| h.is_finite() && *h > 0.0)
                .unwrap_or(1.0);
            let npc_height = npc
                .height
                .map(|h| h as f32)
                .filter(|h| h.is_finite() && *h > 0.0)
                .unwrap_or(1.0);
            let skeleton = rig
                .map(|r| r.skeleton.clone())
                .or_else(|| npc.skeleton.clone())
                .unwrap_or_else(|| HUMAN_SKELETON.to_owned());
            return ActorSeatAnatomy {
                is_creature: false,
                creature_kind: None,
                skeleton,
                skeleton_height_u: skel_height,
                race_height,
                actor_scale: npc_height * placed_scale,
                is_child: race.is_some_and(|r| r.child),
                race_edid: race.and_then(|r| r.edid.clone()),
            };
        }
    }

    // Fallback when ActorWorld lacks record metadata (e.g. dynamic or test actor).
    let skeleton = rig
        .map(|r| r.skeleton.clone())
        .unwrap_or_else(|| HUMAN_SKELETON.to_owned());
    let is_crea_skel = skeleton.replace('/', "\\").to_ascii_lowercase().contains("creatures\\");
    ActorSeatAnatomy {
        is_creature: is_crea_skel,
        creature_kind: None,
        skeleton,
        skeleton_height_u: skel_height,
        race_height: 1.0,
        actor_scale: placed_scale,
        is_child: false,
        race_edid: None,
    }
}

fn actor_display_name(
    actor_id: u32,
    script: Option<&ScriptState>,
    actor_world: Option<&ActorWorld>,
    sim: Option<&SimState>,
) -> String {
    if let Some(name) = script
        .and_then(|s| s.rt.as_ref())
        .map(|rt| rt.game.data.name(FormId(actor_id)))
        .filter(|n| !n.is_empty() && !n.starts_with("0x"))
    {
        return name;
    }
    if let (Some(aw), Some(base)) = (
        actor_world,
        sim.and_then(|s| s.world.peek(FormId(actor_id)).map(|r| r.base)),
    ) {
        if let Some(name) = aw
            .actors
            .npcs
            .get(&base)
            .and_then(|n| n.name.as_deref().or(n.edid.as_deref()))
        {
            return name.to_owned();
        }
        if let Some(edid) = aw.actors.creatures.get(&base).and_then(|c| c.edid.as_deref()) {
            return edid.to_owned();
        }
    }
    format!("0x{actor_id:08X}")
}

fn snap_ground_z(phys: Option<&mut PhysState>, pos: [f32; 3]) -> f32 {
    let Some(p) = phys else {
        return pos[2];
    };
    if let Some(hit) = p.ground_below(pos, 180.0, 512.0) {
        return hit.point[2];
    }
    p.terrain_z(pos[0], pos[1]).unwrap_or(pos[2])
}

fn active_followers_for_driver(
    driver_ref: u32,
    script: &mut Option<ResMut<ScriptState>>,
    sim: &mut Option<ResMut<SimState>>,
) -> Vec<u32> {
    let (Some(rt), Some(sim)) = (
        script.as_deref_mut().and_then(|s| s.rt.as_mut()),
        sim.as_deref_mut(),
    ) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    nvf_play::script::with_world(rt, sim, |rt| {
        let driver = FormId(driver_ref);
        let mut seen = BTreeSet::new();
        if driver == FormId::PLAYER_REF {
            for t in rt.game.teammates() {
                if t != driver
                    && rt.game.present(t)
                    && !rt.game.coop_led(t)
                    && !rt.game.told_to_wait(t)
                    && !rt.game.is_dead(t)
                    && rt.game.knockout(t).is_none()
                    && seen.insert(t.0)
                {
                    out.push(t.0);
                }
            }
        }
        for f in rt.game.followers_of(driver) {
            if f != driver
                && f != FormId::PLAYER_REF
                && !rt.game.is_coop_actor(f)
                && rt.game.present(f)
                && !rt.game.told_to_wait(f)
                && !rt.game.is_dead(f)
                && rt.game.knockout(f).is_none()
                && (driver != FormId::PLAYER_REF || !rt.game.coop_led(f))
                && seen.insert(f.0)
            {
                out.push(f.0);
            }
        }
    });
    out
}

fn step_toward_target(
    from: [f32; 3],
    target: [f32; 3],
    speed: f32,
    stop_dist: f32,
    dt: f32,
    phys: Option<&mut PhysState>,
) -> ([f32; 3], f32, bool) {
    let dx = target[0] - from[0];
    let dy = target[1] - from[1];
    let dist = dx.hypot(dy);
    if dist <= stop_dist || dt <= 0.0 {
        let heading = if dist > 1e-3 {
            dx.atan2(dy).rem_euclid(std::f32::consts::TAU)
        } else {
            0.0
        };
        return (from, heading, false);
    }
    let step = (speed * dt).min((dist - stop_dist).max(0.0));
    let nx = from[0] + dx / dist * step;
    let ny = from[1] + dy / dist * step;
    let nz = snap_ground_z(phys, [nx, ny, from[2]]);
    let heading = dx.atan2(dy).rem_euclid(std::f32::consts::TAU);
    ([nx, ny, nz], heading, step > 0.5)
}

// ---- SystemParam bundles -----------------------------------------------------------------

#[derive(SystemParam)]
pub struct PassengerWorldParams<'w, 's> {
    rig_location: Option<Res<'w, nvf_play::Location>>,
    pub bridge2d: Option<Res<'w, Phase2dBridge>>,
    pub replication: Option<Res<'w, nvf_play::codemod_p3a::Phase3aBridge>>,
    pub vehicles2d: Option<Res<'w, CodemodVehiclesRenderState>>,
    pub ride: Option<ResMut<'w, RideToggle>>,
    pub ride_meshes: Query<'w, 's, (Entity, &'static RideMesh, Option<&'static VehicleAssetName>)>,
    pub phys: Option<ResMut<'w, PhysState>>,
    pub player: Option<ResMut<'w, Player>>,
    pub player_seat: Option<ResMut<'w, PlayerSeat>>,
    pub tables: Option<ResMut<'w, Tables>>,
    pub custom: Option<Res<'w, nvf_play::vehicle_custom::VehicleCustomState>>,
    pub handle_tokens: Query<'w, 's, &'static nvf_play::vehicle_custom::VehicleHandleToken>,
    vats: Option<Res<'w, nvf_play::vats_mode::VatsMode>>,
}

#[derive(SystemParam)]
pub struct PassengerActorParams<'w> {
    pub residents: Option<ResMut<'w, Residents>>,
    pub actor_world: Option<Res<'w, ActorWorld>>,
    pub sim: Option<ResMut<'w, SimState>>,
    pub script: Option<ResMut<'w, ScriptState>>,
    launch: Option<Res<'w, nvf_play::codemods::Launch>>,
    pub furnishings: Option<Res<'w, Furnishings>>,
    pub parts: ResMut<'w, ActorParts>,
    pub models: ModelCtx<'w>,
    coop: Option<Res<'w, crate::coop::Coop>>,
    play_state: Option<Res<'w, State<nvf_play::PlayState>>>,
    hold: Option<Res<'w, nvf_play::coop_hold::CoopHold>>,
}

#[derive(SystemParam)]
pub struct PassengerQueryParams<'w, 's> {
    pub commands: Commands<'w, 's>,
    pub transforms: Query<'w, 's, &'static mut Transform>,
    pub parents: Query<'w, 's, &'static ChildOf>,
    pub rigs: Query<'w, 's, (Entity, &'static ActorRig, Option<&'static mut VehicleSeatedPose>)>,
    pub corpses: Query<'w, 's, &'static crate::ragdoll::Corpse>,
    pub cameras: Query<'w, 's, Entity, With<PlayerCamera>>,
}

// ---- Live vehicle collector --------------------------------------------------------------

// Persistent IDs are case-sensitive. The asset-label helper folds ASCII case.
pub(crate) fn mount_seat_id(key: &str) -> u32 {
    Phase2dBridge::mount_seat_id(key)
}

fn collect_live_vehicles(
    world_p: &PassengerWorldParams,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Vec<LiveVehicleInfo> {
    let mut vehicles = Vec::new();
    let mut label_counts: BTreeMap<String, usize> = BTreeMap::new();

    if let (Some(bridge), Some(render)) = (world_p.bridge2d.as_deref(), world_p.vehicles2d.as_deref()) {
        for snap in bridge.vehicles_snapshot() {
            let label = vehicle_label_from_asset(&snap.asset, &snap.vehicle_key);
            let vehicle_id = crate::vehicle_lights::car_id(bridge.seat_net(snap.token));

            let rendered = render.get_rendered(snap.token);
            // A guest can already have a newer network sample in the bridge. Use the
            // drawn root for both the marker and local_pos fallback in this frame.
            let drawn = rendered.as_ref().and_then(|rv| {
                let tf = transforms.get(rv.root).ok()?;
                Some((chassis_frame(tf.rotation, rv.model_rot), space::to_game(tf.translation)))
            });
            let (frame, origin) = drawn.unwrap_or_else(|| {
                let raw = Quat::from_array(snap.rot);
                let frame = if raw.length_squared() > 1e-8 { raw.normalize() } else { Quat::IDENTITY };
                (frame, snap.pos)
            });
            let fwd_game = (frame * Vec3::Y).normalize_or(Vec3::Y);
            let up_game = (frame * Vec3::Z).normalize_or(Vec3::Z);
            let heading = heading_from_fwd(fwd_game);

            let mut seats = Vec::with_capacity(snap.seats.len());
            for s in &snap.seats {
                let seat_world_game = rendered
                    .as_ref()
                    .and_then(|rv| {
                        let &(seat_e, _) = rv.parts.get(seat_marker_name(s.index)?)?;
                        let bevy_p = marker_world_bevy(rv.root, seat_e, transforms, parents)?;
                        Some(space::to_game(bevy_p))
                    })
                    .unwrap_or_else(|| transform_point_game(origin, frame.to_array(), s.local_pos));

                let door_world_game = rendered
                    .as_ref()
                    .and_then(|rv| {
                        let &(door_e, _) = rv.parts.get(door_marker_name(s.index))?;
                        let bevy_p = marker_world_bevy(rv.root, door_e, transforms, parents)?;
                        Some(space::to_game(bevy_p))
                    })
                    .unwrap_or_else(|| transform_point_game(origin, frame.to_array(), s.exit_offset));

                let facing = rendered.as_ref().and_then(|rv| {
                    let &(node, _) = rv.parts.get(seat_facing_name(s.index)?)?;
                    let root = transforms.get(rv.root).ok()?.rotation;
                    let turn = turn_in_root(rv.root, node, transforms, parents)?;
                    Some(chassis_frame(root * turn, rv.model_rot))
                });

                let grips = rendered.as_ref().filter(|_| s.index == 0).and_then(|rv| {
                    let hands = crate::codemod_vehicles::hands_from_seat(rv.hands, frame, facing.unwrap_or(frame));
                    grips::SeatGrips::new(rv.root, ["grip_l", "grip_r"].map(|n| Some(rv.parts.get(n)?.0)), hands)
                });

                seats.push(LiveSeatInfo {
                    facing,
                    grips,
                    index: s.index,
                    role: s.role,
                    seat_world_game,
                    door_world_game,
                    exit_offset: s.exit_offset,
                    occupant: s.occupant,
                });
            }

            vehicles.push(LiveVehicleInfo {
                vehicle_id,
                label,
                kind: LiveVehicleRef::Car(snap.token),
                half_extents: Vec3::from_array(snap.half_extents),
                pos_game: snap.pos,
                rot_game: snap.rot,
                frame,
                fwd_game,
                up_game,
                heading,
                speed_kmh: snap.speed_kmh,
                velocity: snap.linear_vel,
                seats,
                motions: snap.seat_motions,
                exits: snap.seat_exits,
                moves: snap.seat_moves,
            });
        }
    }

    // Motorcycles (`RideMesh`).
    let mounted_info = world_p.ride.as_deref().and_then(RideToggle::mounted_info);
    let mut bikes: Vec<(Entity, &RideMesh, Option<&VehicleAssetName>)> =
        world_p.ride_meshes.iter().collect();
    bikes.sort_by_key(|(e, _, _)| *e);
    for (root, mesh, asset_name) in bikes {
        let Ok(root_tf) = transforms.get(root) else {
            continue;
        };
        let label = vehicle_label_from_asset(
            asset_name.map_or("moto.glb", |a| a.0.as_str()),
            "moto",
        );
        let ord = {
            let c = label_counts.entry(label.to_ascii_lowercase()).or_insert(0);
            let cur = *c;
            *c += 1;
            cur
        };
        let vehicle_id = world_p.bridge2d.as_deref()
            .and_then(|b| b.bound_ride_key(world_p.handle_tokens.get(root).ok()?.0))
            .map_or_else(|| vehicle_id_for(&label, ord), |key| mount_seat_id(&key));

        let drawn = bike_frame_from_rotation(root_tf.rotation);
        let frame = world_p.ride.as_deref().and_then(|r| r.rising_frame(root, drawn)).unwrap_or(drawn);
        let fwd_game = (frame * Vec3::Y).normalize_or(Vec3::Y);
        let up_game = (frame * Vec3::Z).normalize_or(Vec3::Z);
        let right_game = (frame * Vec3::X).normalize_or(Vec3::X);
        let heading = heading_from_fwd(fwd_game);
        let pos_game = space::to_game(root_tf.translation);
        let rot_game = drawn.to_array();

        let rider_bevy = marker_world_bevy(root, mesh.rider, transforms, parents)
            .unwrap_or(root_tf.translation + Vec3::Y * 45.0);
        let seat_rear_bevy = mesh
            .seat_rear
            .and_then(|e| marker_world_bevy(root, e, transforms, parents));
        let pillion_bevy = pillion_world_pos_bevy(root_tf, rider_bevy, seat_rear_bevy);

        let at = Vec3::from_array(pos_game);
        let [rider_game, pillion_game] =
            [rider_bevy, pillion_bevy].map(|p| carried(space::to_game(p), (at, drawn), (at, frame)));

        let is_mounted_here = mounted_info.is_some_and(|(mr, _, _, _)| mr == root);
        let speed_kmh = mounted_info
            .filter(|(mr, _, _, _)| *mr == root)
            .map(|(_, _, _, spd)| (spd.abs() / UNITS_PER_M) * 3.6)
            .or_else(|| world_p.ride.as_deref()?.remote_speed_kmh(root))
            .unwrap_or(0.0);
        let pillion_occ = world_p.ride.as_deref().and_then(|r| r.pillion(root));

        let side_door_l = (Vec3::from_array(pos_game) - right_game * 95.0 + up_game * 16.0).to_array();
        let side_door_r = (Vec3::from_array(pos_game) + right_game * 95.0 + up_game * 16.0).to_array();

        vehicles.push(LiveVehicleInfo {
            vehicle_id,
            label,
            kind: LiveVehicleRef::Bike(root),
            half_extents: nvf_play::codemod_ride::RIDE_HALF_EXTENTS,
            pos_game,
            rot_game,
            frame,
            fwd_game,
            up_game,
            heading,
            speed_kmh,
            velocity: (fwd_game * mounted_info.filter(|(r, _, _, _)| *r == root)
                .map(|(_, _, _, speed)| speed)
                .or_else(|| world_p.ride.as_deref()?.remote_forward_speed(root))
                .unwrap_or(0.0)).to_array(),
            seats: vec![
                LiveSeatInfo {
                    facing: None,
                    grips: grips::SeatGrips::new(root, [mesh.grip_l, mesh.grip_r], Default::default()),
                    index: 0,
                    role: SeatRole::Driver,
                    seat_world_game: rider_game,
                    door_world_game: side_door_l,
                    exit_offset: [-95.0, 0.0, 24.0],
                    occupant: is_mounted_here.then_some(PLAYER_REF)
                        .or_else(|| world_p.ride.as_deref()?.remote_driver(root)),
                },
                LiveSeatInfo {
                    facing: None,
                    grips: None,
                    index: 1,
                    role: SeatRole::Passenger,
                    seat_world_game: pillion_game,
                    door_world_game: side_door_r,
                    exit_offset: [95.0, 0.0, 24.0],
                    occupant: pillion_occ,
                },
            ],
            motions: world_p.bridge2d.as_deref()
                .and_then(|b| Some(b.ride_motions(world_p.handle_tokens.get(root).ok()?.0)))
                .unwrap_or_default(),
            exits: Default::default(),
            moves: Default::default(),
        });
    }

    vehicles
}

// ---- Main update system ------------------------------------------------------------------

/// Where seat `(vehicle_id, seat_index)` is, game space.
fn seat_point(seat: Option<(u32, usize)>, vehicles: &[LiveVehicleInfo]) -> Option<[f32; 3]> {
    let (id, index) = seat?;
    let v = vehicles.iter().find(|v| v.vehicle_id == id)?;
    Some(v.seats.get(index)?.seat_world_game)
}

/// Draw a mod's camera with the seat a co-op guest rides in ([`LayerPlacement::follow_seat`]).
pub fn follow_guest_seat(
    state: Res<VehiclePassengersState>,
    layers: Option<Res<CameraLayerState>>,
    placed: Option<ResMut<LayerPlacement>>,
    control: Option<ResMut<PlayerControl>>,
    player: Option<Res<Player>>,
    mut cameras: Query<&mut Transform, With<PlayerCamera>>,
) {
    // Solo, on the host and on foot the camera is not touched, not even marked changed.
    let Some(seat) = state.camera_seat else { return };
    let (Some(layers), Some(mut placed), Some(mut control), Some(player)) = (layers, placed, control, player) else { return };
    if let Ok(mut camera) = cameras.single_mut() {
        placed.follow_seat(&mut camera, &mut control, &player, &layers, seat);
    }
}

/// Drive companion boarding/following, co-op vehicle seating & remote driver input,
/// sitting idle pose attachment, and zero-lag same-frame transform locking.
pub fn drive_passengers(
    time: Res<Time>,
    mut state: ResMut<VehiclePassengersState>,
    mut world_p: PassengerWorldParams,
    mut actor_p: PassengerActorParams,
    mut q: PassengerQueryParams,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let is_guest = state.coop_connected && !state.coop_is_host;
    let is_host = state.coop_connected && state.coop_is_host;

    if state.attachment_trip.is_none() && state.held_attachment.is_some() {
        state.discard_held_attachment(world_p.player_seat.as_deref_mut());
    }
    if let Some(bridge) = world_p.bridge2d.as_deref() {
        if is_guest && bridge.colliders_active() {
            if let Some(phys) = world_p.phys.as_deref_mut() {
                phys.world.sync_rig_colliders([]);
            }
        }
        bridge.set_coop_guest_mode(is_guest);
        if !is_guest && state.release_guest_seat(world_p.tables.as_deref_mut()) {
            if let Some(ride) = world_p.ride.as_deref_mut() {
                ride.set_local_pillion(None, None);
            }
            if let Some(seat) = world_p.player_seat.as_deref_mut() {
                seat.hold = None;
                seat.seated = false;
            }
        }
        let instance = actor_p.sim.as_deref().map(|sim| sim.world.instance_id());
        state.begin_companion_frame(instance, is_guest, |npc| {
            if let Some(res) = actor_p.residents.as_deref_mut() { res.release_pose(npc); }
        });
    }
    if !is_guest {
        if let Some(t) = world_p.tables.as_deref_mut().filter(|t| {
            state.decline_seats && t.on && !t.host && t.me == Some(state.local_peer_id)
        }) {
            if let Some(vehicle_id) = state.travel_leave_due(dt) {
                t.send(0, game::VEHICLE_SEATS, SeatWireMsg::Leave { vehicle_id }.encode());
            }
        }
        // No host turns the bars and wheels any more.
        for (_, parts) in state.parts.drain() {
            parts.put_back(&mut q.transforms);
        }
    }
    if let Some(ride) = world_p.ride.as_deref_mut() {
        if !is_host && ride.host_pillion_root().is_some() {
            ride.leave_host_pillion(
                world_p.player_seat.as_deref_mut(), world_p.player.as_deref_mut(),
                world_p.phys.as_deref_mut(), world_p.bridge2d.as_deref(),
            );
        }
        if !is_guest && ride.host_pillion_root().is_none() && ride.local_pillion_root().is_some() {
            if let Some(ps) = world_p.player_seat.as_deref_mut() {
                ps.hold = None;
                ps.seated = false;
            }
        }
        ride.set_coop_guest(is_guest);
        if !is_guest {
            ride.set_stand_up_elsewhere([]);
            ride.follow_bikes_elsewhere([]);
            ride.clear_drivers_elsewhere();
        }
        if !is_host {
            ride.clear_remote_drivers();
        } else {
            // Rebuilding preserves a missing guest seat during puppet sync. Remove
            // the reservation explicitly before collecting the newly parked bike.
            for (_, peer, id) in ride.expire_gate_drivers(dt) {
                if state.seats.get(&(id, 0)) == Some(&VehicleOccupant::Player(peer)) {
                    state.seats.remove(&(id, 0));
                    if let Some(tables) = world_p.tables.as_deref_mut() {
                        tables.crossings.forget(peer);
                    }
                }
            }
        }
    }

    if !is_guest && state.rig_sync.needs_sync() {
        state.rig_sync.apply_remote(&mut world_p, 0.);
    }
    let mut vehicles = collect_live_vehicles(&world_p, &q.transforms, &q.parents);
    let boarded = state.guest_local_seat;
    let seen = seat_point(boarded, &vehicles);

    if let Some(b) = world_p.bridge2d.as_deref().filter(|b| b.walkers_active()) {
        let here = world_p.rig_location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world));
        let trip = world_p.phys.as_deref().map_or(0, |p| p.travel_serial);
        let me = state.local_peer_id;
        b.sync_walkers(state.coop_connected.then_some((me, here, trip)), time.delta_secs(), |peer| {
            if peer == me {
                !nvf_play::combat::is_dead(actor_p.script.as_deref(), PLAYER_REF)
            } else {
                state.peers_here.contains(&peer)
            }
        });
    }

    // 1. Handle co-op network messages (`game::VEHICLE_SEATS`).
    if is_host {
        // A guest may have boarded before the host created its actor. Replace
        // the temporary puppet ID so damage and seat lookup use the same ref.
        for v in &mut vehicles {
            for seat in &mut v.seats {
                let Some(VehicleOccupant::Player(peer)) = state.seats.get(&(v.vehicle_id, seat.index)) else { continue };
                if *peer == 0 { continue; }
                let puppet = nvf_play::coop_downed::PUPPET_BASE + u32::from(*peer);
                let Some(&actor) = state.peer_refs.get(peer) else { continue };
                if seat.occupant != Some(puppet) || actor == puppet { continue; }
                match v.kind {
                    LiveVehicleRef::Car(tok) => {
                        if let Some(b) = world_p.bridge2d.as_deref() {
                            b.replace_seat_actor(tok, seat.index, puppet, actor);
                        }
                    }
                    LiveVehicleRef::Bike(root) => {
                        if let Some(ride) = world_p.ride.as_deref_mut() {
                            if seat.index == 0 {
                                ride.update_driver_actor(root, actor);
                            } else {
                                ride.set_pillion(root, Some(actor));
                            }
                        }
                    }
                }
                seat.occupant = Some(actor);
            }
        }
        handle_host_coop_messages(&mut state, &mut world_p, &mut actor_p, &mut vehicles, dt, time.elapsed_secs());
    } else if is_guest {
        handle_guest_coop_sync(&mut state, &mut world_p, (&mut q.transforms, &q.parents), &mut vehicles, dt);
        if state.rig_sync.needs_sync() {
            let now = state.attachment_clock;
            state.rig_sync.apply_remote(&mut world_p, now);
        }
        state.pending_launches.retain_mut(|(_, ttl)| {
            *ttl -= dt;
            *ttl > 0.0
        });
        if state.guest_local_seat.is_none() {
            if let Some(phys) = world_p.phys.as_deref_mut().filter(|p| p.player.is_some()) {
                for (motion, _) in state.pending_launches.drain(..) {
                    if let Some(v) = motion.velocity {
                        phys.codemod_set_velocity(PLAYER_REF, v);
                    }
                    if let Some(v) = motion.impulse {
                        phys.codemod_add_impulse(PLAYER_REF, v);
                    }
                    if let (Some(enabled), Some(sim), Some(rt)) = (
                        motion.ragdoll, actor_p.sim.as_deref(),
                        actor_p.script.as_deref_mut().and_then(|s| s.rt.as_mut()),
                    ) {
                        let changed = phys.codemod_set_ragdoll(sim, &mut rt.game, FormId::PLAYER_REF, enabled);
                        // The host told the others of this launch as well.
                        if let Some(t) = world_p.tables.as_deref_mut().filter(|_| enabled && changed == Ok(true)) {
                            t.own_throw_told = true;
                        }
                    }
                }
            }
        }
    }

    // Reliable actions and pose snapshots can arrive in either order. Consume
    // exactly once, including when the replica has already started falling.
    if let Some(tables) = world_p.tables.as_deref_mut() {
        let rt = actor_p.script.as_deref_mut().and_then(|s| s.rt.as_mut());
        // In a session with every mod off too, where the seats know of no link.
        let on = tables.on;
        deliver_throws(tables, dt, on, rt.map(|rt| &mut rt.game), world_p.phys.as_deref_mut());
    }

    // Re-collect if guest applied remote vehicle poses or mounts mutated seat occupancy.
    if is_host || is_guest {
        vehicles = collect_live_vehicles(&world_p, &q.transforms, &q.parents);
    }
    state.camera_seat = seen
        .zip(seat_point(boarded, &vehicles))
        .filter(|_| is_guest && state.guest_local_seat == boarded);
    state.seat_marks.clear();
    if is_guest {
        state.seat_marks.extend(vehicles.iter()
            .flat_map(|v| v.seats.iter().map(|s| ((v.vehicle_id, s.index), s.seat_world_game))));
    }

    // 2. Solo & host: track player driver seats and run companion boarding + follow-on-foot.
    if !is_guest {
        release_mesh_passengers(&mut state, &mut world_p, &mut actor_p, &mut vehicles);
        sync_local_player_seat_logs(&mut state, &vehicles);
        drive_companions(&mut state, &mut world_p, &mut actor_p, &q, &vehicles, dt);
        vehicles = collect_live_vehicles(&world_p, &q.transforms, &q.parents);
        let before = state.npc_seats();
        rebuild_authoritative_seat_table(&mut state, &vehicles);
        keep_stepping_out(&mut state, &mut actor_p, &vehicles, &before, dt);
        if let Some(ride) = world_p.ride.as_deref_mut().filter(|_| is_host) {
            ride.confirm_gate_drivers(|root, actor| {
                let v = vehicles.iter().find(|v| matches!(v.kind, LiveVehicleRef::Bike(r) if r == root))?;
                let id = v.vehicle_id;
                let &VehicleOccupant::Player(peer) = state.seats.get(&(id, 0))? else { return None };
                let raw = world_p.handle_tokens.get(root).ok()?.0;
                let key = world_p.bridge2d.as_deref()?.bound_ride_key(raw)?;
                (state.coop_connected && state.remote_driver(id, peer) && state.peer_refs.get(&peer) == Some(&actor)
                    && mount_seat_id(&key) == id && vehicles.iter().filter(|v| v.vehicle_id == id).count() == 1)
                    .then_some((peer, id, raw))
            });
            let returning = ride.host_pillion_root().filter(|&r| ride.awaiting_gate_driver(r));
            ride.confirm_pillion_drivers(|root, actor| {
                let v = vehicles.iter().find(|v| matches!(v.kind, LiveVehicleRef::Bike(r) if r == root))?;
                let token = world_p.handle_tokens.get(root).ok()?;
                // The destination PlayerState can lag the reliable arrival. Only
                // protect a rear already held by this host and this live driver.
                let crossing = returning == Some(root)
                    || world_p.bridge2d.as_deref().is_some_and(|b| b.bike_crossing(root));
                (state.pillion_driver(v.vehicle_id, actor)
                    || crossing && state.pillion_in_transit(v.vehicle_id, actor)).then_some(token.0)
            });
        }
    }
    // A leave and re-entry can arrive together. Reconcile the reservation
    // before publishing the table, even when the driver actor is unchanged.
    if let Some(ride) = world_p.ride.as_deref_mut() {
        if let Some(root) = ride.host_pillion_root().filter(|&root| !ride.host_pillion_live() && !ride.host_pillion_thrown(root)) {
            ride.leave_host_pillion(
                world_p.player_seat.as_deref_mut(), world_p.player.as_deref_mut(),
                world_p.phys.as_deref_mut(), world_p.bridge2d.as_deref(),
            );
            for v in &mut vehicles {
                if !matches!(v.kind, LiveVehicleRef::Bike(r) if r == root) {
                    continue;
                }
                if let Some(seat) = v.seats.get_mut(1).filter(|s| s.occupant == Some(PLAYER_REF)) {
                    seat.occupant = None;
                    state.seats.remove(&(v.vehicle_id, 1));
                }
            }
        }
    }

    // 3. Lock all seated NPCs and remote co-op puppets to their exact same-frame chassis
    //    seat transform and maintain their furniture chair sitting idle pose.
    let now = time.elapsed_secs();
    apply_seated_actor_poses(&mut state, &mut world_p, &mut actor_p, &mut q, &vehicles, dt, now);
    state.motion.collect(&vehicles, world_p.vehicles2d.as_deref());
}

/// The throws the others told of, given to the bodies that lie here ([`give_told_throws`]).
pub(crate) fn deliver_throws(
    tables: &mut Tables, dt: f32, connected: bool,
    mut game: Option<&mut fnv_game::Game<'_>>, mut phys: Option<&mut PhysState>,
) {
    give_told_throws(&mut tables.replica_shoves, dt, connected, |actor, velocity| {
        let Some(k) = game.as_deref_mut()
            .and_then(|g| g.extra.get_mut(&FormId(actor)))
            .and_then(|e| e.knocked_out.as_mut()).filter(|k| k.lying())
        else {
            return false;
        };
        // The body falls already: the whole of it is thrown, as if it had started so.
        if phys.as_deref_mut().is_some_and(|p| p.world.throw_ragdoll(actor, velocity)) {
            info!("co-op: {actor:08X} thrown at ({:.0}, {:.0}, {:.0}) units/s as it falls", velocity[0], velocity[1], velocity[2]);
        } else {
            k.shove = Some(velocity);
        }
        true
    });
}

/// Hand each throw the others told of ([`Tables::replica_shoves`]) to its body, once. `give`
/// says whether the body lay to take it; one whose body does not lie in time is dropped.
fn give_told_throws(told: &mut HashMap<u32, ([f32; 3], f32)>, dt: f32, connected: bool, mut give: impl FnMut(u32, [f32; 3]) -> bool) {
    told.retain(|&actor, (velocity, ttl)| {
        *ttl -= dt;
        connected && *ttl > 0.0 && !give(actor, *velocity)
    });
}

/// The host's word to everyone of how guest `peer` says its own body is thrown: about that
/// guest's stand-in, whomever the guest named. Its own game has no such stand-in.
pub(crate) fn guests_throw(peer: u8, velocity: [f32; 3]) -> Option<([f32; 3], SeatWireMsg)> {
    use fnv_phys::movement_mod::{clamp_vec3_length, MAX_CHAR_SPEED};
    let velocity = clamp_vec3_length(velocity, MAX_CHAR_SPEED)?;
    Some((velocity, SeatWireMsg::Shove { actor: nvf_play::coop_downed::PUPPET_BASE + u32::from(peer), velocity }))
}

/// One diagnostic and one private reply per refused Enter, even if the stream
/// has to retry the reply. The seat table remains the only grant.
pub(crate) fn refuse_enter(tables: &mut Tables, peer: u8, vehicle_id: u32, reason: &str) {
    info!(
        "vehicle seat: refused Player {} vehicle={vehicle_id}: {reason}",
        peer + 1
    );
    let reply = nvf_play::coop_vehicle_seats::EnterRefused { vehicle_id, reason };
    tables.send(u32::from(peer), game::VEHICLE_SEATS, reply.encode());
}

fn handle_host_coop_messages(
    state: &mut VehiclePassengersState,
    world_p: &mut PassengerWorldParams,
    actor_p: &mut PassengerActorParams,
    vehicles: &mut [LiveVehicleInfo],
    dt: f32,
    now: f32,
) {
    // Drop any seated guest that disconnected from the lobby.
    if let Some(tables) = world_p.tables.as_deref() {
        let departed_entries: Vec<(u32, usize, u8)> = state
            .seats
            .iter()
            .filter_map(|(&(vid, sidx), occ)| match *occ {
                VehicleOccupant::Player(pid) if pid != 0 && !tables.names.contains_key(&pid) => {
                    Some((vid, sidx, pid))
                }
                _ => None,
            })
            .collect();
        for (vid, sidx, pid) in departed_entries {
            state.seats.remove(&(vid, sidx));
            if let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vid) {
                let actor_ref = v.seats.get(sidx).and_then(|seat| seat.occupant)
                    .or_else(|| state.peer_refs.get(&pid).copied())
                    .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(pid));
                match v.kind {
                    LiveVehicleRef::Car(tok) => {
                        if let Some(bridge) = world_p.bridge2d.as_deref() {
                            bridge.engine_dismount_actor(tok, actor_ref);
                            if v.seats.get(sidx).is_some_and(|s| s.role == SeatRole::Driver) {
                                bridge.clear_remote_driver_controls(tok);
                            }
                        }
                    }
                    LiveVehicleRef::Bike(root) => {
                        if let Some(ride) = world_p.ride.as_deref_mut() {
                            if sidx == 0 { ride.release_driver(root); }
                            if ride.pillion(root) == Some(actor_ref) {
                                ride.set_pillion(root, None);
                            }
                        }
                    }
                }
            }
            info!("vehicle seat: Player {} left", pid + 1);
        }
    }

    let actions = world_p
        .tables
        .as_deref_mut()
        .map(|t| t.take_actions(game::VEHICLE_SEATS))
        .unwrap_or_default();

    let running = actor_p.play_state.as_deref().is_some_and(|state| {
        nvf_play::coop_hold::world_goes_on(*state.get(), actor_p.hold.as_deref().copied().unwrap_or_default())
    });
    for (from_peer, _table, blob) in actions {
        let Some(mut msg) = SeatWireMsg::decode(&blob) else {
            continue;
        };
        let masked = running && actor_p.coop.as_deref()
            .is_some_and(|coop| coop.filter_guest_ride_input(from_peer, &mut msg));
        let guest_name = world_p
            .tables
            .as_deref()
            .map(|t| t.name(from_peer))
            .unwrap_or_else(|| format!("Player {}", from_peer + 1));
        let guest_actor = state.peer_refs.get(&from_peer).copied()
            .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(from_peer));

        match msg {
            SeatWireMsg::CancelMotion { peer, vehicle, slot } => {
                if from_peer != 0 && peer == from_peer && state.peer_refs.contains_key(&peer) {
                    state.motion.cancel.insert(peer, (vehicle, slot));
                }
            }
            SeatWireMsg::Shove { velocity, .. } => {
                if let (Some((velocity, msg)), Some(t)) = (guests_throw(from_peer, velocity).filter(|_| from_peer != 0), world_p.tables.as_deref_mut()) {
                    let actor = t.actors.get(&from_peer).copied().unwrap_or(guest_actor);
                    t.replica_shoves.insert(actor, (velocity, 2.0));
                    t.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
                }
            }
            SeatWireMsg::Enter { vehicle_id, pos } => {
                // The request came from this table. Never disturb an existing grant.
                let Some(tables) = world_p.tables.as_deref_mut() else {
                    continue;
                };
                let mut refuse = |reason: &str| refuse_enter(tables, from_peer, vehicle_id, reason);
                if state.has_a_seat(from_peer) {
                    refuse("you are already seated");
                    continue;
                }
                let Some(v) = vehicles.iter_mut().find(|v| v.vehicle_id == vehicle_id) else {
                    let reason = world_p.bridge2d.as_deref().and_then(|bridge| {
                        bridge.inactive_car_reason(|net| {
                            crate::vehicle_lights::car_id(net) == vehicle_id
                        })
                    });
                    refuse(reason.unwrap_or("vehicle is not active on the host"));
                    continue;
                };
                let (Some(coop), Some(here)) = (actor_p.coop.as_deref(), world_p.rig_location.as_deref()) else {
                    refuse("host location is not ready");
                    continue;
                };
                if let LiveVehicleRef::Bike(root) = v.kind {
                    if world_p
                        .bridge2d
                        .as_deref()
                        .is_some_and(|b| b.bike_crossing(root))
                        || world_p
                            .ride
                            .as_deref()
                            .is_some_and(|r| r.awaiting_gate_driver(root))
                    {
                        refuse("bike is crossing a gate");
                        continue;
                    }
                }
                let mut center = Vec3::from_array(v.pos_game);
                if matches!(v.kind, LiveVehicleRef::Bike(_)) {
                    center += v.up_game * v.half_extents.z;
                }
                let location = match (v.kind, world_p.bridge2d.as_deref()) {
                    (LiveVehicleRef::Car(token), Some(bridge)) => bridge.boarding_location(token, *here),
                    _ => *here,
                };
                if let Err(reason) =
                    coop.guest_can_board(from_peer, &location, now, center, v.frame, v.half_extents)
                {
                    refuse(reason);
                    continue;
                }
                let allow_driver = true;
                let candidates: Vec<SeatCandidate> = v
                    .seats
                    .iter()
                    .map(|s| SeatCandidate {
                        index: s.index,
                        role: s.role,
                        world_pos: s.seat_world_game,
                        occupied: s.occupant.is_some()
                            || state.seats.contains_key(&(vehicle_id, s.index)),
                    })
                    .collect();
                let tracked = matches!(v.kind, LiveVehicleRef::Car(tok)
                    if world_p.bridge2d.as_deref().is_some_and(|b| b.tracked_crew(tok)));
                let chosen = if matches!(v.kind, LiveVehicleRef::Bike(_))
                    && candidates.first().is_some_and(|s| !s.occupied)
                {
                    Some(0)
                } else {
                    let front_first = !tracked && !asks_for_back_seat(&candidates, pos);
                    rank_free_seats(&candidates, pos, allow_driver, front_first)
                };
                let Some(chosen) = chosen else {
                    refuse("no free seat");
                    continue;
                };
                let mounted = match v.kind {
                    LiveVehicleRef::Car(tok) => world_p
                        .bridge2d
                        .as_deref()
                        .expect("collect_live_vehicles takes cars from this bridge")
                        .mount_guest(tok, chosen, from_peer, guest_actor),
                    LiveVehicleRef::Bike(root) => {
                        let Some(ride) = world_p.ride.as_deref_mut() else {
                            refuse("bike system is unavailable");
                            continue;
                        };
                        if chosen == 0 {
                            let turned = nvf_play::codemod_ride::bike_rotation_from_frame(v.frame);
                            let rise = world_p
                                .bridge2d
                                .as_deref()
                                .and_then(|b| b.ride_rise(world_p.handle_tokens.get(root).ok()?.0));
                            (ride.reserve_driver(root, guest_actor)
                                || ride.reserve_lying(root, guest_actor, turned, rise))
                            .then_some(())
                            .ok_or_else(|| "bike driver seat is unavailable".to_owned())
                        } else {
                            ride.set_pillion(root, Some(guest_actor));
                            Ok(())
                        }
                    }
                };
                if let Err(reason) = mounted {
                    refuse(&reason);
                } else {
                    if let Some(seat) = v.seats.get_mut(chosen) {
                        seat.occupant = Some(guest_actor);
                    }
                    state
                        .seats
                        .insert((vehicle_id, chosen), VehicleOccupant::Player(from_peer));
                    info!(
                        "vehicle seat: {} took seat {} of {}",
                        guest_name, chosen, v.label
                    );
                    let owner = match v.kind {
                        LiveVehicleRef::Car(tok) => world_p
                            .bridge2d
                            .as_deref()
                            .map(|b| b.vehicle_owner(tok))
                            .unwrap_or(nvf_play::vehicle_custom::VehicleOwner::None),
                        LiveVehicleRef::Bike(root) => world_p
                            .custom
                            .as_deref()
                            .and_then(|cs| {
                                world_p
                                    .handle_tokens
                                    .get(root)
                                    .ok()
                                    .and_then(|t| cs.get_by_token(t.0))
                                    .or_else(|| cs.get_by_key("moto-bike"))
                                    .map(|r| r.owner)
                            })
                            .unwrap_or(nvf_play::vehicle_custom::VehicleOwner::None),
                    };
                    if let nvf_play::vehicle_custom::StealDecision::Steal { victim } =
                        nvf_play::vehicle_custom::decide_vehicle_entry(
                            owner,
                            Some(from_peer),
                            true,
                        )
                    {
                        let (witnesses, karma) = if let (Some(rt), Some(sim)) = (
                            actor_p.script.as_deref_mut().and_then(|s| s.rt.as_mut()),
                            actor_p.sim.as_deref_mut(),
                        ) {
                            nvf_play::script::with_world(rt, sim, |rt| {
                                rt.game.guest_vehicle_theft(FormId(guest_actor), FormId(victim))
                            })
                        } else {
                            (0, 0.0)
                        };
                        nvf_play::coop_party::send_vehicle_karma(
                            tables,
                            from_peer,
                            FormId(guest_actor),
                            karma,
                        );
                        info!(
                            "vehicle: steal vehicle={} guest={} owner=0x{:08X} witnesses={}",
                            v.label, guest_name, victim, witnesses
                        );
                    }
                }
            }
            SeatWireMsg::Throw { vehicle_id, velocity, spin, .. } => {
                let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vehicle_id) else { continue };
                let held = v.seats.iter().find(|s| {
                    state.seats.get(&(vehicle_id, s.index)) == Some(&VehicleOccupant::Player(from_peer))
                });
                if let (Some(held), LiveVehicleRef::Car(token), Some(bridge)) = (held, v.kind, world_p.bridge2d.as_deref()) {
                    let actor = held.occupant.unwrap_or(guest_actor);
                    bridge.ask_throw(nvf_play::codemod_p2d::Throw { token, actor, velocity, spin });
                }
            }
            SeatWireMsg::Leave { vehicle_id } => {
                if vehicles.iter().any(|v| v.vehicle_id == vehicle_id && matches!(v.kind,
                    LiveVehicleRef::Bike(root) if world_p.bridge2d.as_deref().is_some_and(|b| b.bike_crossing(root))))
                { continue }
                let held: Vec<usize> = state
                    .seats
                    .iter()
                    .filter_map(|(&(vid, sidx), &occ)| {
                        (vid == vehicle_id && occ == VehicleOccupant::Player(from_peer))
                            .then_some(sidx)
                    })
                    .collect();
                for sidx in held {
                    state.seats.remove(&(vehicle_id, sidx));
                    if let Some(v) = vehicles.iter_mut().find(|v| v.vehicle_id == vehicle_id) {
                        if let Some(seat) = v.seats.get_mut(sidx) {
                            seat.occupant = None;
                        }
                        match v.kind {
                            LiveVehicleRef::Car(tok) => {
                                if let Some(bridge) = world_p.bridge2d.as_deref() {
                                    bridge.engine_dismount_actor(tok, guest_actor);
                                    if v.seats.get(sidx).is_some_and(|s| s.role == SeatRole::Driver) {
                                        bridge.clear_remote_driver_controls(tok);
                                    }
                                }
                            }
                            LiveVehicleRef::Bike(root) => {
                                if let Some(ride) = world_p.ride.as_deref_mut() {
                                    if sidx == 0 { ride.release_driver(root); }
                                    if ride.pillion(root) == Some(guest_actor) {
                                        ride.set_pillion(root, None);
                                    }
                                }
                            }
                        }
                    }
                    info!("vehicle seat: {} left", guest_name);
                }
            }
            SeatWireMsg::BikeReady {
                vehicle_id,
                door,
                world,
            } => {
                if !state.remote_driver(vehicle_id, from_peer) {
                    continue;
                }
                if let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vehicle_id) {
                    if let (LiveVehicleRef::Bike(root), Some(ride)) =
                        (v.kind, world_p.ride.as_deref_mut())
                    {
                        ride.gate_driver_ready(root, from_peer, door, world);
                    }
                }
            }
            SeatWireMsg::DriveInput {
                vehicle_id,
                throttle,
                steer,
                brake,
                handbrake,
            } => {
                // Only the assigned driver can control this vehicle.
                if let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vehicle_id) {
                    if v.seats.iter().any(|s| s.role == SeatRole::Driver
                        && state.seats.get(&(vehicle_id, s.index)) == Some(&VehicleOccupant::Player(from_peer))) {
                        if let LiveVehicleRef::Bike(root) = v.kind {
                            if world_p
                                .bridge2d
                                .as_deref()
                                .is_some_and(|b| b.bike_crossing(root))
                            {
                                continue;
                            }
                            if let Some(ride) = world_p.ride.as_deref_mut() {
                                if ride.awaiting_gate_driver(root)
                                    && (!state.peers_here.contains(&from_peer)
                                        || !ride.resume_gate_driver(root, from_peer))
                                {
                                    continue;
                                }
                                ride.drive_remote(root, throttle, steer, brake, handbrake);
                                if masked {
                                    ride.release_remote_input(root);
                                }
                            }
                        }
                        if let LiveVehicleRef::Car(tok) = v.kind {
                            if let Some(bridge) = world_p.bridge2d.as_deref() {
                                let Some(here) = world_p.rig_location.as_deref() else { continue };
                                let place = bridge.boarding_location(tok, *here);
                                if !actor_p.coop.as_deref().is_some_and(|c| c.driver_here(from_peer, place, now)) {
                                    continue;
                                }
                                bridge.set_remote_driver_controls(
                                    tok,
                                    VehicleControls {
                                        throttle,
                                        steer,
                                        brake,
                                        handbrake,
                                        ..VehicleControls::default()
                                    },
                                );
                            }
                        }
                    }
                }
            }
            SeatWireMsg::RiderWeight { vehicle_id, shift } => {
                if from_peer == 0 || state.seats.get(&(vehicle_id, 0)) != Some(&VehicleOccupant::Player(from_peer)) {
                    continue;
                }
                let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vehicle_id) else { continue };
                if let (LiveVehicleRef::Bike(root), Some(ride)) = (v.kind, world_p.ride.as_deref_mut()) {
                    if ride.awaiting_gate_driver(root)
                        || world_p.bridge2d.as_deref().is_some_and(|b| b.bike_crossing(root)) { continue }
                    if masked {
                        ride.release_remote_input(root);
                    } else {
                        ride.shift_remote(root, f32::from(shift) / 127.0);
                    }
                }
            }
            SeatWireMsg::DoorIntent {vehicle_id,door} => {
                if let Some(v)=vehicles.iter().find(|v|v.vehicle_id==vehicle_id) {
                    if let (LiveVehicleRef::Car(tok),Some(bridge))=(v.kind,world_p.bridge2d.as_deref()) {
                        if v.seats.iter().enumerate().any(|(i,s)|s.role==SeatRole::Driver && state.seats.get(&(vehicle_id,i))==Some(&VehicleOccupant::Player(from_peer))) {
                            bridge.queue_driver_door(tok,guest_actor,from_peer,door);
                        }
                    }
                }
            }
            SeatWireMsg::Attachment { .. } | SeatWireMsg::VehiclePose { .. } | SeatWireMsg::Parts { .. } | SeatWireMsg::DoorPlaced {..} | SeatWireMsg::Launch { .. } => {}
        }
    }

    if let (Some(bridge), Some(tables)) = (world_p.bridge2d.as_deref(), world_p.tables.as_deref_mut()) {
        if let Some((token, world, pos, rot)) = bridge.take_door_placement() {
            let vehicle_id = crate::vehicle_lights::car_id(bridge.seat_net(token));
            let blob = SeatWireMsg::DoorPlaced { vehicle_id, world, pos, rot }.encode();
            for peer in tables.names.keys().copied().filter(|&id| id != 0).collect::<Vec<_>>() {
                let actor = state.peer_refs.get(&peer).copied()
                    .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(peer));
                if bridge.still_riding(token, actor) {
                    tables.crossings.queue(peer, token, actor, game::VEHICLE_SEATS, blob.clone());
                } else {
                    // Observers also move the proxy, but have no trip to replay.
                    tables.send(u32::from(peer), game::VEHICLE_SEATS, blob.clone());
                }
            }
        }
    }
    // Periodically broadcast host-authoritative vehicle poses for occupied or moving vehicles.
    state.pose_sync_accum += dt;
    state.replica_clock += f64::from(dt);
    let stamp_ms = (state.replica_clock * 1000.0).round() as u32;
    let due = state.pose_sync_accum >= POSE_SYNC_INTERVAL;
    if due { state.pose_sync_accum %= POSE_SYNC_INTERVAL; }
    state.idle_sync_accum += dt;
    let heartbeat = due && state.idle_sync_accum >= 0.25;
    if heartbeat {
        state.idle_sync_accum %= 0.25;
        state.parts_beat = (state.parts_beat + 1) % 8;
    }
    // Every two seconds all are sent, for a player who came late.
    let all_parts = heartbeat && state.parts_beat == 0;
    // Send rig snapshots and removals even when there are no cars or bikes.
    if due {
        if let Some(tables) = world_p.tables.as_deref_mut() {
            let bridge = world_p.bridge2d.as_deref();
            if state.rig_sync.has_sent() || bridge.is_some_and(Phase2dBridge::colliders_active) {
                state.rig_sync.set_space(world_p.rig_location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world)));
                state.rig_sync.send(bridge, tables, &state.peer_refs);
            }
            if !state.sent_walkers.is_empty() || bridge.is_some_and(Phase2dBridge::walkers_active) {
                let next = bridge.map(Phase2dBridge::walker_grants).unwrap_or_default();
                for (&peer, grant) in &state.sent_walkers {
                    if next.get(&peer) != Some(grant) {
                        let release = WalkerGrant { active: false, ..grant.clone() };
                        tables.send(game::EVERYONE, game::VEHICLE_SEATS, release.encode());
                    }
                }
                for (&peer, grant) in &next {
                    if heartbeat || state.sent_walkers.get(&peer) != Some(grant) {
                        tables.send(game::EVERYONE, game::VEHICLE_SEATS, grant.encode());
                    }
                }
                state.sent_walkers = next;
            }
            let active = bridge.filter(|b| b.attachments_active());
            if active.is_some() || !state.sent_attachments.is_empty() {
                let space = world_p.rig_location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world));
                let mut previous = std::mem::take(&mut state.sent_attachments);
                if let Some(bridge) = active {
                    for pose in bridge.attachment_poses() {
                        let actor = pose.actor;
                        let peer = if actor == PLAYER_REF { Some(0) } else {
                            state.peer_refs.iter().find_map(|(&pid, &id)| (id == actor).then_some(pid))
                        };
                        let old = previous.remove(&actor);
                        let msg = SeatWireMsg::Attachment { space, actor, peer, pos: pose.pos, rot: pose.rot, sit: pose.sit, active: true };
                        tables.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
                        let socket = bridge.rig_seat(actor).map(|(_, _, s, _)| s);
                        let binding = SeatBinding { space, actor, peer, socket };
                        // Send changes immediately. Refresh for late joiners and refused sends.
                        if (binding.socket.is_some() && (heartbeat || old.as_ref() != Some(&binding)))
                            || (binding.socket.is_none() && old.is_some_and(|b| b.socket.is_some())) {
                            tables.send(game::EVERYONE, game::VEHICLE_SEATS, binding.encode());
                        }
                        state.sent_attachments.insert(actor, binding);
                    }
                }
                for (actor, SeatBinding { peer, space, .. }) in previous {
                    let msg = SeatWireMsg::Attachment { space, actor, peer, pos: [0.; 3], rot: Quat::IDENTITY.to_array(), sit: false, active: false };
                    tables.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
                }
            }
        }
    }
    if !vehicles.is_empty() {
        state.moving.retain(|id| vehicles.iter().any(|v| v.vehicle_id == *id));
        state.sent_bikes.retain(|id, _| vehicles.iter().any(|v| v.vehicle_id == *id));
        state.sent_parts.retain(|id, _| vehicles.iter().any(|v| v.vehicle_id == *id));
        if let Some(tables) = world_p.tables.as_deref_mut() {
            for v in vehicles.iter() {
                // Poses have no world on the wire. The reliable RiderArrival
                // must place the driver before a destination pose can be drawn.
                if let LiveVehicleRef::Bike(root) = v.kind {
                    if world_p.ride.as_deref().is_some_and(|r| r.awaiting_gate_driver(root))
                        || world_p.bridge2d.as_deref().is_some_and(|b| b.bike_crossing(root)) { continue }
                }
                let occupied = v.seats.iter().any(|s| s.occupant.is_some())
                    || state.seats.keys().any(|&(vid, _)| vid == v.vehicle_id);
                let contact = match v.kind {
                    LiveVehicleRef::Car(token) => world_p.bridge2d.as_deref()
                        .and_then(|b| b.take_chassis_contact(token))
                        .map(|(net, closing, dv)| (crate::vehicle_lights::car_id(net), closing, dv)),
                    LiveVehicleRef::Bike(_) => None,
                };
                if !due && contact.is_none() { continue; }
                let moving = v.speed_kmh > 0.5;
                let settling = !moving && state.moving.remove(&v.vehicle_id);
                if moving { state.moving.insert(v.vehicle_id); }
                let bike = match v.kind {
                    LiveVehicleRef::Bike(_) => Some(SentBike {
                        pos: Vec3::from_array(v.pos_game),
                        rot: Quat::from_array(v.rot_game),
                    }),
                    LiveVehicleRef::Car(_) => None,
                };
                let shifted = bike.zip(state.sent_bikes.get(&v.vehicle_id)).is_some_and(|(now, sent)| sent.moved(&now));
                if (heartbeat && bike.is_some()) || occupied || moving || settling || shifted || contact.is_some() {
                    if let Some((other, closing, dv)) = contact.filter(|_| contact_aid()) {
                        state.note_contact(v.vehicle_id, other, stamp_ms, closing, dv);
                    }
                    state.replica_log_accum += POSE_SYNC_INTERVAL;
                    if state.replica_log_accum >= 1.0 && v.speed_kmh > 0.5 {
                        state.replica_log_accum = 0.0;
                        info!(
                            "vehicle sync host: id={:08X} pos=[{:.0},{:.0},{:.0}]",
                            v.vehicle_id, v.pos_game[0], v.pos_game[1], v.pos_game[2]
                        );
                    }
                    let blob = SeatWireMsg::VehiclePose {
                        vehicle_id: v.vehicle_id,
                        pos: v.pos_game,
                        rot: v.rot_game,
                        speed_kmh: v.speed_kmh,
                        stamp_ms, velocity: v.velocity, contact,
                    }
                    .encode();
                    tables.send(game::EVERYONE, game::VEHICLE_SEATS, blob);
                    if let Some(bike) = bike {
                        state.sent_bikes.insert(v.vehicle_id, bike);
                    }
                }
                let parts = match v.kind {
                    LiveVehicleRef::Bike(root) => world_p.ride.as_deref().map(|r| r.parts(root)),
                    LiveVehicleRef::Car(token) => world_p.bridge2d.as_deref().and_then(|b| b.vehicle_parts(token)),
                };
                if let Some(parts) = parts.filter(|_| due) {
                    let shifted = state.sent_parts.get(&v.vehicle_id).is_none_or(|sent| sent.shifted(&parts));
                    if all_parts || parts.turning() || shifted {
                        let msg = SeatWireMsg::Parts { vehicle_id: v.vehicle_id, stamp_ms, parts };
                        tables.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
                        state.sent_parts.insert(v.vehicle_id, parts);
                    }
                }
            }
        }
    }
    trace_contacts(state, world_p, vehicles, f64::from(stamp_ms) * 0.001, "host");
}

/// A point that rode a bike drawn at `from` (place and frame, game space), on it at `to`.
fn carried(point: [f32; 3], from: (Vec3, Quat), to: (Vec3, Quat)) -> [f32; 3] {
    (to.0 + to.1 * from.1.inverse() * (Vec3::from_array(point) - from.0)).to_array()
}

impl LiveVehicleInfo {
    /// A body on this bike's seat at `seat`, as the bike is drawn.
    fn rider_pose(&self, seat: [f32; 3]) -> RidePose {
        let rider = Vec3::from_array(seat);
        RidePose {
            bike_origin: Vec3::from_array(self.pos_game),
            rider,
            eye: rider + self.up_game * 49.0,
            heading: self.heading,
            bike_frame: self.frame,
            ..Default::default()
        }
    }

    /// `pose` at the bars and on the pegs of this bike, `held` the gas and brake: a co-op guest's own
    /// body on their screen, and the same one on everybody else's.
    fn driver_pose(
        &self, pose: RidePose, (root, mesh): (Entity, &RideMesh), held: (f32, f32), seconds: f32,
        (transforms, parents): (&Query<&mut Transform>, &Query<&ChildOf>),
    ) -> RidePose {
        let at = |node: Option<Entity>| {
            marker_world_bevy(root, node?, transforms, parents).map(|p| Vec3::from_array(space::to_game(p)))
        };
        let speed = self.speed_kmh / 3.6 * UNITS_PER_M;
        RidePose {
            grips: [mesh.grip_l, mesh.grip_r].map(at),
            pegs: [mesh.peg_l, mesh.peg_r].map(at),
            ..pose.at_the_bars(bike_rotation_from_frame(self.frame), speed, held, seconds)
        }
    }

    /// A bike's seats and whoever sits on them, at `pos` and turned as `frame`.
    fn turn_seats(&mut self, pos: Vec3, frame: Quat) {
        let from = (Vec3::from_array(self.pos_game), self.frame);
        for seat in &mut self.seats {
            seat.seat_world_game = carried(seat.seat_world_game, from, (pos, frame));
        }
        self.frame = frame;
        self.fwd_game = frame * Vec3::Y;
        self.up_game = frame * Vec3::Z;
        self.heading = heading_from_fwd(self.fwd_game);
    }
}

/// Whether a bike's side stand is up on a guest: somebody drives it, or it lies on the ground by
/// the host's pose (`up` is its up axis, game space).
fn stand_up(driven: bool, up: Vec3) -> bool {
    driven || up.z < STAND_LYING_UP
}

/// Draw another game's bike at its replicated pose: the whole turn, lean included, as its
/// seats and riders are placed.
fn draw_remote_bike(root: &mut Transform, pos: [f32; 3], frame: Quat) {
    root.translation = space::to_bevy(pos);
    if frame.length_squared() > 1e-8 {
        root.rotation = bike_rotation_from_frame(frame.normalize());
    }
}

fn handle_guest_coop_sync(
    state: &mut VehiclePassengersState,
    world_p: &mut PassengerWorldParams,
    (transforms, parents): (&mut Query<&mut Transform>, &Query<&ChildOf>),
    vehicles: &mut [LiveVehicleInfo],
    dt: f32,
) {
    // 1. Apply host-authoritative vehicle poses from `game::VEHICLE_SEATS`.
    let actions = world_p
        .tables
        .as_deref_mut()
        .map(|t| t.take_actions(game::VEHICLE_SEATS))
        .unwrap_or_default();
    state.attachment_clock += f64::from(dt);
    let now = state.attachment_clock;
    let here = world_p.rig_location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world));
    let trip = world_p.phys.as_deref().map_or(0, |p| p.travel_serial);
    let travelled = state.attachment_trip.replace(trip).is_some_and(|old| old != trip);
    if travelled || state.attachment_space != here {
        state.attachment_space = here;
        state.clear_throws();
        state.remote_attachments.clear();
        // Travel already placed the player. Never search for a landing in the old space.
        state.discard_held_attachment(world_p.player_seat.as_deref_mut());
    }
    // The bridge still contains the pose rendered this frame. Sample it before advancing.
    let drawn_at = state.replica_clock - crate::vehicle_replica::RENDER_DELAY;
    trace_contacts(state, world_p, vehicles, drawn_at, "guest");
    let mut latest: Option<f64> = None;
    for (from, _table, blob) in actions {
        if from != 0 {
            continue;
        }
        if blob.first() == Some(&rig_collision::TAG) {
            state.rig_sync.set_space(world_p.rig_location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world)));
            state.rig_sync.receive(&blob, now, state.local_peer_id, &state.peer_refs);
            continue;
        }
        if let Some(b) = world_p.bridge2d.as_deref().filter(|b| b.walkers_active()) {
            if let Some(grant) = WalkerGrant::decode(from, here, &blob) {
                b.grant_walker(grant);
                continue;
            }
        }
        if let Some(binding) = SeatBinding::decode(&blob) {
            state.bind_replica(binding);
            continue;
        }
        let Some(message) = SeatWireMsg::decode(&blob) else { continue };
        if let SeatWireMsg::CancelMotion { peer, vehicle, slot } = message {
            state.motion.cancel.insert(peer, (vehicle, slot));
            continue;
        }
        if let SeatWireMsg::Attachment { space, actor, peer, pos, rot, sit, active } = message {
            if space != here { continue; }
            let Some(id) = state.attachment_actor(actor, peer) else { continue };
            if !active {
                if state.remote_attachments.get(&id).is_some_and(|seat| seat.source == (actor, peer)) {
                    state.remote_attachments.remove(&id);
                }
            }
            else if state.remote_attachments.len() < 128 || state.remote_attachments.contains_key(&id) {
                let entry = state.remote_attachments.entry(id).or_default();
                if entry.source != (actor, peer) {
                    *entry = RemoteAttachment { source: (actor, peer), ..default() };
                }
                entry.history.push_arrival(now, pos, rot);
                entry.at = now;
                entry.sit = sit;
            }
            continue;
        }
        if let SeatWireMsg::Launch { peer, motion } = message {
            if peer == state.local_peer_id {
                if state.pending_launches.len() < 32 {
                    state.pending_launches.push((motion, 2.0));
                }
            } else if let (Some(v), Some(t)) = (motion.shove(), world_p.tables.as_deref_mut()) {
                let actor = nvf_play::coop_downed::PUPPET_BASE + u32::from(peer);
                t.replica_shoves.insert(actor, (v, 2.0));
            }
            continue;
        }
        if let SeatWireMsg::Shove { actor, velocity } = message {
            if let Some(t) = world_p.tables.as_deref_mut() {
                let id = if actor == PLAYER_REF { nvf_play::coop_downed::PUPPET_BASE } else { actor };
                t.replica_shoves.insert(id, (velocity, 2.0));
            }
            continue;
        }
        if matches!(message, SeatWireMsg::Throw { .. }) {
            state.queue_throw(message);
            continue;
        }
        if let SeatWireMsg::DoorPlaced { vehicle_id, world, pos, rot } = message {
            state.replicas.remove(&vehicle_id);
            if let Some(parts) = state.parts.remove(&vehicle_id) { parts.put_back(transforms); }
            state.remember_placement(vehicle_id, world, pos, rot);
            if let Some(bridge) = world_p.bridge2d.as_deref() {
                let car = vehicles.iter().find_map(|v| match v.kind {
                    LiveVehicleRef::Car(t) if v.vehicle_id == vehicle_id => Some(t),
                    _ => None,
                }).or_else(|| bridge.hidden_moving_car(|net| crate::vehicle_lights::car_id(net) == vehicle_id));
                if let Some(tok) = car {
                    if let Some(player) = world_p.player.as_deref() {
                        state.car_left_after_throw(vehicle_id, tok, player.feet);
                    }
                    // Move the car now. Decide who goes after this frame's seat mirror.
                    bridge.follow_vehicle_door(tok, world, pos, rot, None);
                }
            }
            continue;
        }
        if let SeatWireMsg::Parts { vehicle_id, stamp_ms, parts } = message {
            state.parts.entry(vehicle_id).or_default().push(f64::from(stamp_ms) * 0.001, parts.open());
            continue;
        }
        let SeatWireMsg::VehiclePose {
            vehicle_id,
            pos,
            rot,
            speed_kmh,
            stamp_ms, velocity, contact,
        } = message else {
            continue;
        };
        if let Some(bridge) = world_p.bridge2d.as_deref() {
            bridge.receive_mount_position(|key| mount_seat_id(key) == vehicle_id, pos);
            if !vehicles.iter().any(|v| v.vehicle_id == vehicle_id) {
                if let Some(token) = bridge.hidden_moving_car(|net| crate::vehicle_lights::car_id(net) == vehicle_id) {
                    bridge.set_remote_vehicle_pose(token, pos, rot, speed_kmh);
                    bridge.set_remote_velocity(token, velocity);
                }
            }
        }
        let t = f64::from(stamp_ms) * 0.001;
        latest = Some(latest.map_or(t, |last| last.max(t)));
        if contact.is_some() && (state.newest_pose.is_none() || t > drawn_at) && state.contact_frame.is_none() {
            state.contact_frame = Some(t);
        }
        if let Some((other, closing, dv)) = contact.filter(|_| contact_aid()) {
            state.note_contact(vehicle_id, other, stamp_ms, closing, dv);
        }
        state.replicas.entry(vehicle_id).or_default().push_host(t, pos, rot, speed_kmh, velocity);
    }
    if let Some(bridge) = world_p.bridge2d.as_deref() {
        let ridden = state.ridden_here();
        bridge.set_ridden_mounts(|key| ridden.contains(&mount_seat_id(key)));
    }
    // All cars share one source clock. Reliable bursts retain their original spacing.
    state.replica_clock =
        crate::vehicle_replica::advance_clock(state.replica_clock, &mut state.newest_pose, latest, f64::from(dt));
    // Present the actual contact sample once for the entire scene, even between draw ticks.
    if let Some(t) = state.contact_frame {
        let anchor = t + crate::vehicle_replica::RENDER_DELAY;
        if state.replica_clock >= anchor {
            state.replica_clock = anchor;
            state.contact_frame = None;
        }
    }
    if !state.remote_attachments.is_empty() {
        state.remote_attachments.retain(|_, seat| {
            if seat.binding.as_ref().is_some_and(|(_, at)| now - *at >= 1.0) {
                seat.binding = None;
            }
            now - seat.at < 1.0
        });
    }
    let now = state.replica_clock;
    // Draw every host-driven vehicle from its smoothed history each frame, not only on packets.
    // RiderArrival moves the local passenger with the root. Discard source-side samples
    // throughout the crossing, including any delayed packets received behind black.
    if world_p.bridge2d.as_deref().is_some_and(Phase2dBridge::ride_in_transit) {
        if let Some((id, _)) = state.guest_local_seat {
            state.replicas.remove(&id);
        }
    }
    state.replicas.retain(|id, _| vehicles.iter().any(|v| v.vehicle_id == *id));
    state.parts.retain(|id, parts| {
        let there = vehicles.iter().any(|v| v.vehicle_id == *id);
        if !there {
            parts.put_back(transforms);
        }
        there
    });
    state.replica_log_accum += dt;
    let log_now = state.replica_log_accum >= 1.0;
    if log_now {
        state.replica_log_accum = 0.0;
    }
    for (&vehicle_id, replica) in &state.replicas {
        let Some(sample) = replica.sample(now) else {
            continue;
        };
        let pos = sample.pos.to_array();
        let rot = sample.rot.to_array();
        let speed_kmh = sample.speed_kmh;
        if log_now && speed_kmh > 0.5 {
            info!(
                "vehicle sync guest: id={vehicle_id:08X} pos=[{:.0},{:.0},{:.0}] mode={}",
                pos[0],
                pos[1],
                pos[2],
                if sample.extrapolating { "extrap" } else { "interp" }
            );
        }
        if let Some(v) = vehicles.iter_mut().find(|v| v.vehicle_id == vehicle_id) {
            if matches!(v.kind, LiveVehicleRef::Bike(_)) {
                v.turn_seats(sample.pos, Quat::from_array(rot));
                v.velocity = replica.velocity_at(now);
            }
            v.pos_game = pos;
            v.rot_game = rot;
            v.speed_kmh = speed_kmh;
            match v.kind {
                LiveVehicleRef::Car(tok) => {
                    if let Some(bridge) = world_p.bridge2d.as_deref() {
                        bridge.set_remote_vehicle_pose(tok, pos, rot, speed_kmh);
                        bridge.set_remote_velocity(tok, replica.velocity_at(now));
                    }
                }
                LiveVehicleRef::Bike(root) => {
                    if let Ok(mut tf) = transforms.get_mut(root) {
                        draw_remote_bike(&mut tf, pos, sample.rot);
                    }
                }
            }
        }
    }
    // Their steering and wheels, on the poses just drawn.
    for (vehicle_id, remote) in &mut state.parts {
        let Some(v) = vehicles.iter().find(|v| v.vehicle_id == *vehicle_id) else { continue };
        if matches!(v.kind, LiveVehicleRef::Bike(root)
            if world_p.bridge2d.as_deref().is_some_and(|b| b.bike_crossing(root))) { continue }
        let parts = remote.turn_to(now);
        match v.kind {
            LiveVehicleRef::Car(token) => {
                if let Some(bridge) = world_p.bridge2d.as_deref() {
                    bridge.set_remote_parts(token, &parts, &remote.spin);
                }
            }
            LiveVehicleRef::Bike(root) => {
                let Ok((_, mesh, _)) = world_p.ride_meshes.get(root) else { continue };
                let scale = transforms.get(root).map_or(1.0, |tf| tf.scale.y);
                remote.draw_bike(&parts, [mesh.steer, mesh.wheel_f, mesh.wheel_r], scale, transforms);
                if let Some(ride) = world_p.ride.as_deref_mut() {
                    let hubs = [mesh.wheel_f, mesh.wheel_r].map(|node| {
                        marker_world_bevy(root, node?, transforms, parents).map(|p| Vec3::from_array(space::to_game(p)))
                    });
                    ride.feel_wheels(world_p.phys.as_deref_mut(), root, hubs, &parts);
                    if let Ok(tf) = transforms.get(root) {
                        ride.feel_fall(root, space::to_game(tf.translation)[2], dt);
                    }
                }
            }
        }
    }

    if let Some((token,door))=world_p.bridge2d.as_deref().and_then(Phase2dBridge::take_door_intent) {
        if let (Some(v),Some(tables))=(vehicles.iter().find(|v|matches!(v.kind,LiveVehicleRef::Car(t) if t==token)),world_p.tables.as_deref_mut()) {
            tables.send(0,game::VEHICLE_SEATS,SeatWireMsg::DoorIntent{vehicle_id:v.vehicle_id,door}.encode());
        }
    }
    state.locate_throws(|id| vehicles.iter().find(|v| v.vehicle_id == id).map(|v| v.kind));

    // 2. Forward guest local Enter / Leave requests (cars via Phase2dBridge, bikes via RideToggle).
    let player_feet = world_p
        .player
        .as_deref()
        .map(|p| p.feet)
        .unwrap_or([0.0; 3]);
    let car_reqs = world_p
        .bridge2d
        .as_deref()
        .map(Phase2dBridge::take_guest_seat_requests)
        .unwrap_or_default();
    for req in car_reqs {
        match req {
            GuestSeatRequest::Enter { token, preferred_seat } => {
                if let Some(v) = vehicles
                    .iter()
                    .find(|v| matches!(v.kind, LiveVehicleRef::Car(t) if t == token))
                {
                    if let Some(tables) = world_p.tables.as_deref_mut() {
                        let blob = SeatWireMsg::Enter {
                            vehicle_id: v.vehicle_id,
                            // Rank the requested marker first within its row.
                            pos: v.seats.get(preferred_seat as usize)
                                .map_or(player_feet, |seat| seat.seat_world_game),
                        }
                        .encode();
                        tables.send(0, game::VEHICLE_SEATS, blob);
                        state.enter_requested(v.vehicle_id);
                    }
                }
            }
            GuestSeatRequest::Leave { token } => {
                if let Some(v) = vehicles
                    .iter()
                    .find(|v| matches!(v.kind, LiveVehicleRef::Car(t) if t == token))
                {
                    if let Some(tables) = world_p.tables.as_deref_mut() {
                        let blob = SeatWireMsg::Leave {
                            vehicle_id: v.vehicle_id,
                        }
                        .encode();
                        tables.send(0, game::VEHICLE_SEATS, blob);
                    }
                }
            }
        }
    }

    if let Some(bike_root) = world_p
        .ride
        .as_deref_mut()
        .and_then(RideToggle::take_guest_bike_toggle)
    {
        if let Some(v) = vehicles
            .iter()
            .find(|v| matches!(v.kind, LiveVehicleRef::Bike(r) if r == bike_root))
        {
            let leaving = state
                .guest_local_seat
                .is_some_and(|(vid, _)| vid == v.vehicle_id);
            if let Some(tables) = world_p.tables.as_deref_mut() {
                let blob = if leaving {
                    SeatWireMsg::Leave {
                        vehicle_id: v.vehicle_id,
                    }
                    .encode()
                } else {
                    state.enter_requested(v.vehicle_id);
                    SeatWireMsg::Enter {
                        vehicle_id: v.vehicle_id,
                        pos: player_feet,
                    }
                    .encode()
                };
                tables.send(0, game::VEHICLE_SEATS, blob);
            }
        }
    }

    // A travel of the player's own ends their seat. It has put them down already: they are not
    // placed beside the vehicle, as when they get off.
    let travelled = world_p.bridge2d.as_deref().and_then(Phase2dBridge::take_guest_placement);
    let place = |id: u32| vehicles.iter().find(|v| v.vehicle_id == id).map(|v| v.pos_game);
    if travelled.and_then(|(feet, scripted)| {
        state.travel_out(feet, |id| if scripted { None } else { place(id) })
    }).is_some() {
        info!("vehicle seat: Player {} left by a travel", state.local_peer_id + 1);
        if let Some(ride) = world_p.ride.as_deref_mut() {
            ride.set_local_pillion(None, None);
        }
        if let Some(ps) = world_p.player_seat.as_deref_mut() {
            ps.hold = None;
            ps.seated = false;
        }
    }

    if let (Some(tables), Some(vehicle_id)) = (world_p.tables.as_deref_mut(), state.travel_leave_due(dt)) {
        tables.send(0, game::VEHICLE_SEATS, SeatWireMsg::Leave { vehicle_id }.encode());
    }

    // 3. Mirror host's authoritative seat table onto local vehicles (cars & bikes) so
    //    `validate_mount`, collision exclusion, and impact filtering match the host.
    let my_peer = state.local_peer_id;
    if let Some((from, _)) = state.thrown_out {
        state.seats.retain(|&(vid, _), occ| vid != from || *occ != VehicleOccupant::Player(my_peer));
    }
    let host_assigned = state.seats.iter().find_map(|(&(vid, sidx), &occ)| {
        (occ == VehicleOccupant::Player(my_peer)).then_some((vid, sidx))
    });

    if host_assigned != state.guest_local_seat {
        state.drive_input_accum = DRIVE_INPUT_INTERVAL;
        state.sent_weight = (0, WEIGHT_INTERVAL);
    }
    for v in vehicles.iter() {
        let mut seat_actors: Vec<Option<u32>> = vec![None; v.seats.len()];
        for (sidx, slot) in seat_actors.iter_mut().enumerate() {
            if let Some(&occ) = state.seats.get(&(v.vehicle_id, sidx)) {
                *slot = Some(match occ {
                    VehicleOccupant::Npc(fid) => fid,
                    VehicleOccupant::Player(pid) if pid == my_peer => PLAYER_REF,
                    VehicleOccupant::Player(pid) => state
                        .peer_refs
                        .get(&pid)
                        .copied()
                        .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(pid)),
                });
            }
        }
        match v.kind {
            LiveVehicleRef::Car(tok) => {
                if let Some(bridge) = world_p.bridge2d.as_deref() {
                    bridge.sync_remote_seats(tok, &seat_actors);
                }
            }
            LiveVehicleRef::Bike(root) => {
                if let Some(ride) = world_p.ride.as_deref_mut() {
                    let pillion = seat_actors.get(1).copied().flatten();
                    ride.set_pillion(root, pillion);
                    ride.set_driver_elsewhere(root, seat_actors.first().copied().flatten());
                }
            }
        }
    }
    if let Some((vehicle_id, index)) = host_assigned {
        let car = vehicles.iter().find(|v| v.vehicle_id == vehicle_id).and_then(|v| match v.kind {
            LiveVehicleRef::Car(tok) => Some(tok),
            _ => None,
        });
        if let (Some(p), Some(bridge)) = (state.placed.get(&vehicle_id), world_p.bridge2d.as_deref()) {
            let token = car.or_else(|| bridge.hidden_moving_car(|net| crate::vehicle_lights::car_id(net) == vehicle_id));
            if let Some(t) = token.filter(|_| car.is_none()) {
                // The host record may have changed space before the first local seat mirror.
                let mut seats = vec![None; index + 1];
                seats[index] = Some(PLAYER_REF);
                bridge.sync_remote_seats(t, &seats);
            }
            if token.is_some_and(|t| bridge.follow_vehicle_door(t, p.world, p.pos, p.rot, Some(index))) {
                state.replicas.remove(&vehicle_id);
                state.placed.remove(&vehicle_id);
            }
        }
    }
    state.age_placements(dt);
    if let Some(ride) = world_p.ride.as_deref_mut() {
        let bikes: Vec<_> = vehicles.iter().filter_map(|v| match v.kind {
            LiveVehicleRef::Bike(root) => {
                Some((root, state.seats.contains_key(&(v.vehicle_id, 0)), Quat::from_array(v.rot_game)))
            }
            LiveVehicleRef::Car(_) => None,
        }).collect();
        ride.set_stand_up_elsewhere(
            bikes.iter().filter(|(_, driven, frame)| stand_up(*driven, *frame * Vec3::Z)).map(|(root, ..)| *root),
        );
        ride.follow_bikes_elsewhere(bikes);
        for v in vehicles.iter_mut() {
            let LiveVehicleRef::Bike(root) = v.kind else { continue };
            let drawn = Quat::from_array(v.rot_game);
            v.turn_seats(Vec3::from_array(v.pos_game), ride.rising_frame(root, drawn).unwrap_or(drawn));
        }
    }

    // Do not replace the signed speed, seat or destination hold with the
    // collector's zero-speed local mesh while its pose history is empty.
    if host_assigned.is_some() && host_assigned == state.guest_local_seat
        && world_p.bridge2d.as_deref().is_some_and(Phase2dBridge::ride_in_transit)
    {
        state.pillion_heading = None;
        return;
    }
    let previous_speed = world_p.ride.as_deref().and_then(RideToggle::mirrored_driver_speed);
    if let Some(ride) = world_p.ride.as_deref_mut() {
        ride.set_guest_driver_speed(None);
    }
    if let Some((vid, sidx)) = host_assigned {
        if let Some(v) = vehicles.iter_mut().find(|v| v.vehicle_id == vid) {
            // A streamed-out bike can miss the first collection after the fade.
            let ready = if world_p.ride.is_some() && world_p.tables.is_some() {
                world_p
                    .bridge2d
                    .as_deref()
                    .and_then(Phase2dBridge::take_bike_ready)
            } else {
                None
            };
            if sidx == 0 && matches!(v.kind, LiveVehicleRef::Bike(_))
                && state.guest_local_seat == host_assigned && !state.replicas.contains_key(&vid)
            {
                if let Some(speed) = previous_speed {
                    v.speed_kmh = speed.abs();
                    v.velocity = (v.fwd_game * (speed / 3.6 * UNITS_PER_M)).to_array();
                }
            }
            if state.guest_local_seat != Some((vid, sidx)) {
                info!(
                    "vehicle seat: Player {} took seat {} of {}",
                    my_peer + 1,
                    sidx,
                    v.label
                );
            }
            match v.kind {
                LiveVehicleRef::Car(tok) => {
                    if let Some(ride) = world_p.ride.as_deref_mut() {
                        ride.set_local_pillion(None, None);
                    }
                    if v.seats.get(sidx).is_some_and(|s| s.role == SeatRole::Driver) {
                        state.drive_input_accum += dt;
                        if state.drive_input_accum >= DRIVE_INPUT_INTERVAL {
                            if let Some((_, ctrls)) = world_p.bridge2d.as_deref()
                                .and_then(Phase2dBridge::take_guest_driver_controls)
                                .filter(|(ctok, _)| *ctok == tok)
                            {
                                state.drive_input_accum %= DRIVE_INPUT_INTERVAL;
                                if let Some(tables) = world_p.tables.as_deref_mut() {
                                    let blob = SeatWireMsg::DriveInput {
                                        vehicle_id: vid,
                                        throttle: ctrls.throttle,
                                        steer: ctrls.steer,
                                        brake: ctrls.brake,
                                        handbrake: ctrls.handbrake,
                                    }
                                    .encode();
                                    tables.send(0, game::VEHICLE_SEATS, blob);
                                }
                            }
                        }
                    }
                }
                LiveVehicleRef::Bike(root) => {
                    if sidx == 0 {
                        state.drive_input_accum += dt;
                        state.sent_weight.1 += dt;
                        let arrived = ready.filter(|r| r.0 == root);
                        if arrived.is_some() || state.drive_input_accum >= DRIVE_INPUT_INTERVAL {
                            state.drive_input_accum %= DRIVE_INPUT_INTERVAL;
                            if let (Some(ride), Some(tables)) = (world_p.ride.as_deref(), world_p.tables.as_deref_mut()) {
                                let shift = (ride.rider_weight() * 127.0).round() as i8;
                                if let Some((_, door, world)) = arrived {
                                    let msg = SeatWireMsg::BikeReady {
                                        vehicle_id: vid,
                                        door,
                                        world,
                                    };
                                    tables.send(0, game::VEHICLE_SEATS, msg.encode());
                                    // The first pedal sample releases the hold. Weight must follow it.
                                    state.sent_weight = (shift, 0.0);
                                }
                                let msg = if let Some(weight) = state.weight_message(vid, shift) {
                                    weight
                                } else {
                                    let (throttle, steer, brake, handbrake) = ride.bike_input();
                                    SeatWireMsg::DriveInput { vehicle_id: vid, throttle, steer, brake, handbrake }
                                };
                                tables.send(0, game::VEHICLE_SEATS, msg.encode());
                                if arrived.is_some() {
                                    let weight = SeatWireMsg::RiderWeight {
                                        vehicle_id: vid,
                                        shift,
                                    };
                                    tables.send(0, game::VEHICLE_SEATS, weight.encode());
                                }
                            }
                        }
                    }
                    if let Some(seat_info) = v.seats.get(sidx) {
                        let pose = v.rider_pose(seat_info.seat_world_game);
                        // The driver holds the bars and stands on the pegs, on the bike as drawn now.
                        let pose = match world_p.ride_meshes.get(root) {
                            Ok((_, mesh, _)) if sidx == 0 => {
                                let held = world_p.ride.as_deref().map_or((0.0, 0.0), |r| {
                                    let (gas, _, brake, _) = r.bike_input();
                                    (gas, brake)
                                });
                                v.driver_pose(pose, (root, mesh), held, now as f32, (&*transforms, parents))
                            }
                            _ => pose,
                        };
                        if let Some(ride) = world_p.ride.as_deref_mut() {
                            let pose = if sidx == 0 {
                                let speed = v.speed_kmh / 3.6 * UNITS_PER_M;
                                ride.rest_on_foot(world_p.phys.as_deref_mut(), root, pose, speed, dt)
                            } else {
                                pose
                            };
                            ride.set_local_pillion(Some(root), Some(pose));
                            ride.set_pillion_driver(state.seats.get(&(vid, 0)).map(|&occupant| match occupant {
                                VehicleOccupant::Npc(fid) => fid,
                                VehicleOccupant::Player(pid) => state
                                    .peer_refs
                                    .get(&pid)
                                    .copied()
                                    .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(pid)),
                            }));
                            let forward = Vec3::from_array(v.velocity).dot(v.fwd_game);
                            ride.set_guest_driver_speed((sidx == 0).then_some(v.speed_kmh.copysign(forward)));
                        }
                        if let Some(ps) = world_p.player_seat.as_deref_mut() {
                            ps.hold = Some(seat_info.seat_world_game);
                            ps.seated = true;
                            // A guest passenger is in the air with its car; the host's wheels
                            // are in the car's copy here.
                            ps.aloft = match v.kind {
                                LiveVehicleRef::Car(token) => world_p.bridge2d.as_deref().is_some_and(|b| b.vehicle_aloft(token)),
                                LiveVehicleRef::Bike(_) => false,
                            };
                            ps.speed = Vec3::from_array(v.velocity).length();
                            ps.leave = false;
                        }
                        if let Some(p) = world_p.player.as_deref_mut() {
                            p.feet = seat_info.seat_world_game;
                            // Behind, the look is the rider's own to aim round with, and turns
                            // with the bike.
                            let last = state.pillion_heading.replace(v.heading);
                            p.heading = match last.filter(|_| sidx != 0 && state.guest_local_seat == Some((vid, sidx))) {
                                Some(was) => (p.heading + v.heading - was).rem_euclid(std::f32::consts::TAU),
                                None => v.heading,
                            };
                        }
                    }
                }
            }
        }
    } else if let Some((prev_vid, prev_sidx)) = state.guest_local_seat {
        if let Some(bridge) = world_p.bridge2d.as_deref() {
            let _ = bridge.take_bike_ready();
        }
        info!("vehicle seat: Player {} left", my_peer + 1);
        // Clear the local pose even if the ride streamed out before its empty seat arrived.
        if let Some(ride) = world_p.ride.as_deref_mut() {
            ride.set_local_pillion(None, None);
        }
        if let Some(ps) = world_p.player_seat.as_deref_mut() {
            ps.hold = None;
            ps.seated = false;
        }
        if let Some(v) = vehicles.iter().find(|v| v.vehicle_id == prev_vid) {
            let exit = v
                .seats
                .get(prev_sidx)
                .map(|s| s.exit_offset)
                .unwrap_or([95.0, 0.0, 24.0]);
            if let (Some(phys), Some(player)) =
                (world_p.phys.as_deref_mut(), world_p.player.as_deref_mut())
            {
                let exits = v.exits.get(&(prev_sidx as u8)).map(|e| e.as_slice());
                let spot = find_seat_exit_spot(phys, v.pos_game, v.rot_game, exit, exits);
                place_dismounted_player(phys, player, spot);
            }
        }
    }
    state.guest_local_seat = host_assigned;
}

fn sync_local_player_seat_logs(
    state: &mut VehiclePassengersState,
    vehicles: &[LiveVehicleInfo],
) {
    let mut current: Option<(u32, usize, String)> = None;
    for v in vehicles {
        for s in &v.seats {
            if s.occupant == Some(PLAYER_REF) {
                current = Some((v.vehicle_id, s.index, v.label.clone()));
                break;
            }
        }
    }
    let prev = state.logged_player_seats.get(&0).cloned();
    if prev != current {
        if prev.is_some() && current.is_none() {
            info!("vehicle seat: Player left");
        }
        if let Some((_, sidx, ref label)) = current {
            info!("vehicle seat: Player took seat {} of {}", sidx, label);
        }
        match current {
            Some(entry) => {
                state.logged_player_seats.insert(0, entry);
            }
            None => {
                state.logged_player_seats.remove(&0);
            }
        }
    }
}

fn companion_driver(v: &LiveVehicleInfo) -> Option<u32> {
    v.seats.iter().find(|s| s.role == SeatRole::Driver)?.occupant
}

fn seated_elsewhere(vehicles: &[LiveVehicleInfo], cid: u32, planned: u32) -> bool {
    vehicles.iter().any(|v| v.vehicle_id != planned && v.seats.iter().any(|s| s.occupant == Some(cid)))
}

impl VehiclePassengersState {
    // The same actor and vehicle numbers can be used again after loading. Never write
    // a previous world's exit point into the new world, or drive a guest's old walker.
    fn begin_companion_frame(&mut self, instance: Option<u64>, guest: bool, mut release: impl FnMut(u32)) {
        let changed = instance.is_some_and(|id| self.companion_world.replace(id).is_some_and(|old| old != id));
        if !changed && !guest { return }
        for &npc in self.companions.keys().chain(self.stepping_out.keys()) {
            release(npc);
        }
        self.companions.clear();
        self.stepping_out.clear();
        self.ejected.clear();
        if changed {
            if !guest { self.seats.retain(|_, who| matches!(who, VehicleOccupant::Player(_))); }
            self.boarding.clear();
            self.leaving.clear();
            self.motion.flung.clear();
        }
    }

    // A reservation is only a plan. A guest can have taken the seat, or a mod
    // can already have put the actor in a different one, since the last frame.
    fn reconcile_companions(&mut self, vehicles: &[LiveVehicleInfo], mut release: impl FnMut(u32)) {
        self.companions.retain(|&cid, tracked| {
            let (vid, planned, aboard) = match tracked.stage {
                CompanionStage::Approaching { vehicle_id, seat_index, .. } => (vehicle_id, Some(seat_index), false),
                CompanionStage::Entering { vehicle_id, seat_index, .. }
                | CompanionStage::Seated { vehicle_id, seat_index } => (vehicle_id, Some(seat_index), true),
                CompanionStage::FollowOnFoot { vehicle_id, .. } => (vehicle_id, None, false),
            };
            // A mod moved this actor. Give up the old hold without a second dismount.
            if seated_elsewhere(vehicles, cid, vid) {
                release(cid);
                return false;
            }
            let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vid) else { return true };
            if let Some(s) = v.seats.iter().find(|s| s.occupant == Some(cid)) {
                if !aboard || planned != Some(s.index) {
                    tracked.stage = CompanionStage::Seated { vehicle_id: vid, seat_index: s.index };
                }
                return true;
            }
            if aboard {
                // Round 57 owns bike throws and the ordinary exit after a refusal.
                if matches!(v.kind, LiveVehicleRef::Bike(_)) { return true }
                // A dismount already placed them, or they were thrown. Don't
                // synthesize another exit or send them straight back to that door.
                self.ejected.insert(cid, vid);
            } else if planned.is_none_or(|i| v.seats.get(i).is_some_and(|s| s.occupant.is_none())) {
                return true;
            }
            release(cid);
            false
        });
    }
}

fn can_approach(vehicle_space: u32, walker: Option<fnv_nav::Space>, reference_space: u32) -> bool {
    let space = match walker {
        Some(fnv_nav::Space::World(id) | fnv_nav::Space::Interior(id)) => id,
        None => reference_space,
    };
    space == 0 || vehicle_space == 0 || space == vehicle_space
}

// A keyed multi-row car can share one doorway between several seats.
// Keep this distinct from bikes and vehicles with plain boarding.
fn row_entry(v: &LiveVehicleInfo) -> bool {
    matches!(v.kind, LiveVehicleRef::Car(_)) && v.seats.len() > 2
        && v.motions.keys().any(|&(seat, entering)| seat >= 2 && entering)
}

// Whether the door of seat `i` opens and nothing fixed stands where somebody gets in. One its mod
// holds shut for now is waited for beside it.
fn entry_clear(v: &LiveVehicleInfo, i: usize, phys: Option<&mut PhysState>) -> bool {
    if i >= v.seats.len() { return false }
    // Without a drawn way in there is no doorway: the seat is taken from close by.
    if !v.shows_way_in(i) { return true }
    if v.door_opens(i).is_some_and(|open| open > 0.0 && open < DOOR_HALF_OPEN) { return false }
    let Some(phys) = phys else { return true };
    let at = Vec3::from_array(v.seats[i].exit_offset);
    let (axis, half) = if at.x.abs() < v.half_extents.x && at.y.abs() >= v.half_extents.y {
        (Vec3::Y * at.y.signum(), v.half_extents.y)
    } else {
        (Vec3::X * at.x.signum(), v.half_extents.x)
    };
    let span = at.dot(axis) - half;
    let origin = Vec3::from_array(v.pos_game);
    let dir = v.frame * axis;
    // Trace from the sill through the standing space. The rays start in the car, so its own
    // target box has to be left out with its body.
    let filter = fnv_phys::Filter {
        no_actors: true, no_dynamic: true,
        exclude: phys.world.vehicle_query_keys().collect(),
        exclude_layers: fnv_phys::layers::melee_ignores(), ..Default::default()
    };
    for z in [32.0, 85.0] {
        for offset in [-18.0, 0.0, 18.0] {
            let mut local = at - axis * (span + 4.0) + axis.cross(Vec3::Z) * offset;
            local.z = z;
            let start = origin + v.frame * local;
            if phys.ray(start.to_array(), dir.to_array(), span.max(34.0) + 26.0, filter.clone()).is_some() {
                return false;
            }
        }
    }
    true
}

fn reserve_entry(v: &LiveVehicleInfo, i: usize, reserved: &mut BTreeSet<(u32, usize)>) {
    reserved.insert((v.vehicle_id, i));
    if !row_entry(v) { return }
    let Some(seat) = v.seats.get(i) else { return };
    let stand = Vec3::from_array(seat.exit_offset);
    for other in &v.seats {
        if stand.distance(Vec3::from_array(other.exit_offset)) < 12.0 {
            reserved.insert((v.vehicle_id, other.index));
        }
    }
}

// Whether somebody on foot because `v` was full can look for a seat again: it stands, and one
// is neither taken nor on its way to be.
fn seat_came_free(stage: &CompanionStage, v: &LiveVehicleInfo, reserved: &BTreeSet<(u32, usize)>) -> bool {
    matches!(*stage, CompanionStage::FollowOnFoot { vehicle_id, full: true, .. } if vehicle_id == v.vehicle_id)
        && v.speed_kmh.abs() < 1.0 && v.velocity[0].hypot(v.velocity[1]) <= 12.0
        && v.seats.iter().any(|s| s.role != SeatRole::Driver && !reserved.contains(&(v.vehicle_id, s.index)))
}

fn drive_companions(
    state: &mut VehiclePassengersState,
    world_p: &mut PassengerWorldParams,
    actor_p: &mut PassengerActorParams,
    q: &PassengerQueryParams,
    vehicles: &[LiveVehicleInfo],
    dt: f32,
) {
    if vehicles.is_empty() && state.companions.is_empty() && state.ejected.is_empty() { return; }
    // Active camera pose in game space for the out-of-view catch-up teleport check.
    let (cam_pos_game, cam_fwd_game) = q
        .cameras
        .iter()
        .next()
        .and_then(|e| q.transforms.get(e).ok())
        .map(|tf| {
            (
                space::to_game(tf.translation),
                space::to_game(tf.rotation * Vec3::NEG_Z),
            )
        })
        .unwrap_or_else(|| {
            let p = world_p.player.as_deref();
            let pos = p.map_or([0.0; 3], |pl| pl.feet);
            let h = p.map_or(0.0, |pl| pl.heading);
            (pos, [h.sin(), h.cos(), 0.0])
        });

    // Map each active driven vehicle -> its driver FormID (host player or co-op guest stand-in).
    let mut driven_vehicles: Vec<(&LiveVehicleInfo, u32)> = Vec::new();
    for v in vehicles {
        if let Some(driver_ref) = companion_driver(v) {
            driven_vehicles.push((v, driver_ref));
        }
    }

    // Collect every follower that should ride in or follow one of the currently driven vehicles.
    let mut desired_followers: BTreeMap<u32, u32> = BTreeMap::new(); // companion_id -> vehicle_id
    for &(v, driver_ref) in &driven_vehicles {
        let space = world_p.rig_location.as_deref().map_or(0, |here| {
            let at = match (v.kind, world_p.bridge2d.as_deref()) {
                (LiveVehicleRef::Car(tok), Some(bridge)) => bridge.boarding_location(tok, *here),
                _ => *here,
            };
            at.interior.unwrap_or(at.world)
        });
        for follower_id in active_followers_for_driver(driver_ref, &mut actor_p.script, &mut actor_p.sim) {
            if seated_elsewhere(vehicles, follower_id, v.vehicle_id) { continue; }
            // Keep a passenger already crossing a door with the vehicle. Foot
            // positions in unrelated interiors/worldspaces cannot be compared.
            if !v.seats.iter().any(|s| s.occupant == Some(follower_id)) {
                let walker = actor_p.residents.as_deref().and_then(|r| r.walker_of(follower_id)).map(|p| p.0);
                let reference = actor_p.sim.as_deref().map_or(0, |sim| crate::coop::space_of_ref(&sim.world, FormId(follower_id)));
                if !can_approach(space, walker, reference) { continue }
            }
            desired_followers.entry(follower_id).or_insert(v.vehicle_id);
        }
    }

    if !state.companions.is_empty() {
        state.reconcile_companions(vehicles, |cid| {
            if let Some(res) = actor_p.residents.as_deref_mut() { res.release_pose(cid); }
        });
    }
    state.ejected.retain(|cid, vid| desired_followers.get(cid) == Some(&*vid));
    desired_followers.retain(|cid, _| !state.ejected.contains_key(cid));
    // Never take over a fighting walker or pull them into a departing car.
    // A seat already committed remains under the usual pose and exit rules.
    desired_followers.retain(|&cid, vid| {
        let Some(v) = vehicles.iter().find(|v| v.vehicle_id == *vid) else { return false };
        if !row_entry(v) || v.seats.iter().any(|s| s.occupant == Some(cid)) { return true }
        if actor_p.script.as_deref().and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| rt.game.awareness.state(FormId(cid)).in_combat()) {
            return false;
        }
        if matches!(state.companions.get(&cid).map(|t| &t.stage), Some(CompanionStage::FollowOnFoot { .. })) {
            return true;
        }
        if v.speed_kmh.abs() >= 1.0 || v.velocity[0].hypot(v.velocity[1]) > 12.0 {
            return false;
        }
        if let Some(CompanionStage::Approaching { vehicle_id, seat_index, .. }) = state.companions.get(&cid).map(|t| &t.stage) {
            return *vehicle_id != *vid || entry_clear(v, *seat_index, world_p.phys.as_deref_mut());
        }
        true
    });

    // Release companions whose driver exited, who stopped following, or whose vehicle disappeared.
    // Not yet one the crash of the bike throws: `throws` takes them off it.
    let thrown = |cid| world_p.ride.as_deref().is_some_and(|r| r.is_being_thrown(cid));
    let to_release: Vec<u32> = state
        .companions
        .iter()
        .filter(|(&cid, tracked)| {
            let cur_vid = match tracked.stage {
                CompanionStage::Approaching { vehicle_id, .. }
                | CompanionStage::Entering { vehicle_id, .. }
                | CompanionStage::Seated { vehicle_id, .. }
                | CompanionStage::FollowOnFoot { vehicle_id, .. } => vehicle_id,
            };
            !thrown(cid)
                && (desired_followers.get(&cid) != Some(&cur_vid)
                    || !vehicles.iter().any(|v| v.vehicle_id == cur_vid))
        })
        .map(|(&cid, _)| cid)
        .collect();

    for cid in to_release {
        let Some(tracked) = state.companions.remove(&cid) else {
            continue;
        };
        let was_seated_or_entering = matches!(
            tracked.stage,
            CompanionStage::Entering { .. } | CompanionStage::Seated { .. }
        );
        let (vid, sidx_opt) = match tracked.stage {
            CompanionStage::Approaching { vehicle_id, seat_index, .. }
            | CompanionStage::Entering { vehicle_id, seat_index, .. }
            | CompanionStage::Seated { vehicle_id, seat_index } => (vehicle_id, Some(seat_index)),
            CompanionStage::FollowOnFoot { vehicle_id, .. } => (vehicle_id, None),
        };

        let mut exit_spot: Option<([f32; 3], f32)> = None;
        if let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vid) {
            if let Some(sidx) = sidx_opt {
                match v.kind {
                    LiveVehicleRef::Car(tok) => {
                        if let Some(bridge) = world_p.bridge2d.as_deref() {
                            bridge.engine_dismount_actor(tok, cid);
                        }
                    }
                    LiveVehicleRef::Bike(root) => {
                        if let Some(ride) = world_p.ride.as_deref_mut() {
                            if ride.pillion(root) == Some(cid) {
                                ride.set_pillion(root, None);
                            }
                        }
                    }
                }
                if was_seated_or_entering {
                    let exit_offset = v
                        .seats
                        .get(sidx)
                        .map(|s| s.exit_offset)
                        .unwrap_or([90.0, 0.0, 24.0]);
                    let raw_door = v
                        .seats
                        .get(sidx)
                        .map(|s| s.door_world_game)
                        .unwrap_or(v.pos_game);
                    let spot = if let Some(phys) = world_p.phys.as_deref_mut() {
                        let exits = v.exits.get(&(sidx as u8)).map(|e| e.as_slice());
                        let safe = find_seat_exit_spot(phys, v.pos_game, v.rot_game, exit_offset, exits);
                        // Prefer door marker's horizontal position if safe spot fell back cleanly.
                        let _ = raw_door;
                        safe
                    } else {
                        raw_door
                    };
                    exit_spot = Some((spot, v.heading));
                }
            }
        }

        if let Some(res) = actor_p.residents.as_deref_mut() {
            res.release_pose(cid);
            if let Some((spot, heading)) = exit_spot {
                res.put_walker(FormId(cid), spot, heading);
            }
        }
        if let (Some(sim), Some((spot, heading))) = (actor_p.sim.as_deref_mut(), exit_spot) {
            if let Ok(r) = sim.world.get(FormId(cid)) {
                r.pos = spot;
                r.rot = [0.0, 0.0, heading];
            }
        }
        if was_seated_or_entering {
            info!("vehicle seat: {} left", tracked.name);
        }
    }

    // Track already reserved seats (occupied or currently being approached/entered by another companion).
    let mut reserved_seats: BTreeSet<(u32, usize)> = BTreeSet::new();
    for v in vehicles {
        for s in &v.seats {
            if s.occupant.is_some() {
                reserved_seats.insert((v.vehicle_id, s.index));
            }
        }
    }
    for tracked in state.companions.values() {
        match tracked.stage {
            CompanionStage::Approaching { vehicle_id, seat_index, .. }
            | CompanionStage::Entering { vehicle_id, seat_index, .. } => {
                if let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vehicle_id) {
                    reserve_entry(v, seat_index, &mut reserved_seats);
                }
            }
            CompanionStage::Seated { vehicle_id, seat_index } => {
                reserved_seats.insert((vehicle_id, seat_index));
            }
            CompanionStage::FollowOnFoot { .. } => {}
        }
    }

    // Register newly active followers for driven vehicles.
    for (&cid, &vid) in &desired_followers {
        let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vid) else {
            continue;
        };
        if state.companions.get(&cid).is_some_and(|t| !seat_came_free(&t.stage, v, &reserved_seats)) {
            continue;
        }
        let pos = actor_p
            .residents
            .as_deref()
            .and_then(|r| r.walker_of(cid).map(|(_, feet, _)| feet))
            .or_else(|| actor_p.sim.as_deref().and_then(|s| s.world.peek(FormId(cid)).map(|r| r.pos)))
            .unwrap_or(v.pos_game);
        let heading = actor_p
            .residents
            .as_deref()
            .and_then(|r| r.walker_of(cid).map(|(_, _, h)| h))
            .unwrap_or(v.heading);
        let base_id = actor_p
            .sim
            .as_deref()
            .and_then(|s| s.world.peek(FormId(cid)).map(|r| r.base.0))
            .unwrap_or(0);
        let rig = q.rigs.iter().find(|(_, r, _)| r.reference == cid).map(|(_, r, _)| r);
        let name = actor_display_name(cid, actor_p.script.as_deref(), actor_p.actor_world.as_deref(), actor_p.sim.as_deref());
        if let Some(s) = v.seats.iter().find(|s| s.occupant == Some(cid)) {
            state.companions.insert(cid, TrackedCompanion {
                name, stage: CompanionStage::Seated { vehicle_id: vid, seat_index: s.index },
            });
            continue;
        }
        let anatomy = inspect_actor_anatomy(cid, base_id, actor_p.actor_world.as_deref(), actor_p.sim.as_deref(), rig);

        match classify_seat_eligibility(&anatomy) {
            Ok(()) => {
                let candidates: Vec<SeatCandidate> = v
                    .seats
                    .iter()
                    .map(|s| SeatCandidate {
                        index: s.index,
                        role: s.role,
                        world_pos: if row_entry(v) { v.boards_from(s.index, pos) } else { s.seat_world_game },
                        occupied: reserved_seats.contains(&(vid, s.index))
                            || (row_entry(v) && s.role != SeatRole::Driver
                                && !entry_clear(v, s.index, world_p.phys.as_deref_mut())),
                    })
                    .collect();
                if let Some(seat_index) = choose_nearest_free_seat(&candidates, pos, false) {
                    reserve_entry(v, seat_index, &mut reserved_seats);
                    state.companions.insert(
                        cid,
                        TrackedCompanion {
                            name,
                            stage: CompanionStage::Approaching {
                                vehicle_id: vid,
                                seat_index,
                                pos,
                                heading,
                                waited: 0.0,
                            },
                        },
                    );
                } else {
                    // A blocked door or a shared ramp in use can clear next frame.
                    // Do not commit this walker permanently to FollowOnFoot.
                    if row_entry(v) && v.seats.iter().any(|s| s.role != SeatRole::Driver && s.occupant.is_none()) {
                        continue;
                    }
                    info!("vehicle seat: {} follows on foot (no free seat)", name);
                    state.companions.insert(
                        cid,
                        TrackedCompanion {
                            name,
                            stage: CompanionStage::FollowOnFoot {
                                vehicle_id: vid,
                                pos,
                                heading,
                                full: true,
                            },
                        },
                    );
                }
            }
            Err(reason) => {
                info!("vehicle seat: {} follows on foot ({})", name, reason);
                state.companions.insert(
                    cid,
                    TrackedCompanion {
                        name,
                        stage: CompanionStage::FollowOnFoot {
                            vehicle_id: vid,
                            pos,
                            heading,
                            full: false,
                        },
                    },
                );
            }
        }
    }

    let mut lanes: BTreeMap<u32, Vec3> = BTreeMap::new();
    for v in vehicles.iter() {
        let on_foot: Vec<(u32, [f32; 3])> = state
            .companions
            .iter()
            .filter_map(|(&cid, tracked)| match tracked.stage {
                CompanionStage::FollowOnFoot { vehicle_id, pos, .. } if vehicle_id == v.vehicle_id => Some((cid, pos)),
                _ => None,
            })
            .collect();
        lanes.extend(chase_lanes(&on_foot, v.pos_game, v.fwd_game));
    }

    // Advance each tracked companion's state machine.
    let cids: Vec<u32> = state.companions.keys().copied().collect();
    for cid in cids {
        let Some(tracked) = state.companions.get_mut(&cid) else {
            continue;
        };
        match &mut tracked.stage {
            CompanionStage::Approaching {
                vehicle_id,
                seat_index,
                pos,
                heading,
                waited,
            } => {
                let vid = *vehicle_id;
                let sidx = *seat_index;
                let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vid) else {
                    continue;
                };
                *waited += dt;
                let Some(seat_info) = v.seats.get(sidx) else {
                    continue;
                };
                // Getting in is drawn from beside the door, so they walk up to it, round the vehicle if need be.
                let rows = row_entry(v) && v.shows_way_in(sidx);
                let by_the_door = rows || (v.shows_way_in(sidx) && v.speed_kmh <= 4.0 && *waited < WALK_ROUND_FOR);
                let door = if by_the_door { v.boards_from(sidx, *pos) } else { seat_info.door_world_game };
                let to_door = Vec3::from_array(*pos) - Vec3::from_array(door);
                let dist_to_door = to_door.length();
                let target = if by_the_door { v.way_round(*pos, door) } else { door };
                let dist_to_seat =
                    (Vec3::from_array(*pos) - Vec3::from_array(seat_info.seat_world_game)).length();

                // Catch up if the driver sped far away out of view before boarding completed.
                if let FollowAction::CatchupTeleport { target_pos } = evaluate_follow_on_foot(
                    *pos,
                    v.pos_game,
                    v.fwd_game.to_array(),
                    cam_pos_game,
                    cam_fwd_game,
                    OUT_OF_VIEW_HALF_FOV_COS,
                ) {
                    let gz = snap_ground_z(world_p.phys.as_deref_mut(), target_pos);
                    *pos = [target_pos[0], target_pos[1], gz];
                }

                let there = if rows {
                    // Even on timeout, finish the detour on the correct side.
                    let reach = if *waited >= WALK_ROUND_FOR { 65.0 } else { STEP_IN_REACH };
                    target == door && to_door.truncate().length() <= reach
                } else if by_the_door { to_door.truncate().length() <= STEP_IN_REACH }
                    else { dist_to_door <= BOARD_REACH_U || dist_to_seat <= BOARD_REACH_U };
                // Beside a back row's door its mod holds shut for now they stand and wait.
                let waits = there && rows && v.door_held_shut(sidx);
                if there && !waits {
                    // Mount in vehicle physics/state now so collision turns off and seat is locked.
                    let mounted = match v.kind {
                        LiveVehicleRef::Car(tok) => world_p
                            .bridge2d
                            .as_deref()
                            .is_some_and(|b| b.engine_mount_actor(tok, sidx, cid).is_ok()),
                        LiveVehicleRef::Bike(root) => {
                            if let Some(ride) = world_p.ride.as_deref_mut() {
                                // A player may have taken the seat during the approach.
                                if ride.pillion(root).is_some() {
                                    continue;
                                }
                                ride.set_pillion(root, Some(cid));
                                true
                            } else {
                                false
                            }
                        }
                    };
                    if mounted {
                        if let Some(p) = world_p.phys.as_deref_mut() {
                            p.remove_npc(cid);
                        }
                        let start_pos = *pos;
                        let start_rot = Quat::from_rotation_z(-*heading);
                        info!(
                            "vehicle seat: {} took seat {} of {}",
                            tracked.name, sidx, v.label
                        );
                        tracked.stage = CompanionStage::Entering {
                            vehicle_id: vid,
                            seat_index: sidx,
                            elapsed: 0.0,
                            start_pos,
                            start_rot,
                        };
                    }
                } else {
                    let speed = if v.speed_kmh > 4.0 || dist_to_door > 250.0 {
                        APPROACH_RUN_SPEED
                    } else {
                        APPROACH_WALK_SPEED
                    };
                    let (next_pos, next_heading, moving) = if waits {
                        (*pos, *heading, false)
                    } else {
                        step_toward_target(*pos, target, speed, 20.0, dt, world_p.phys.as_deref_mut())
                    };
                    *pos = next_pos;
                    *heading = next_heading;
                    if let Some(res) = actor_p.residents.as_deref_mut() {
                        res.hold_pose(
                            cid,
                            RemotePose {
                                feet: next_pos,
                                heading: next_heading,
                                moving,
                                furniture: None,
                                space: 0,
                                in_air: false,
                            },
                        );
                    }
                    if let Some(sim) = actor_p.sim.as_deref_mut() {
                        if let Ok(r) = sim.world.get(FormId(cid)) {
                            r.pos = next_pos;
                            r.rot = [0.0, 0.0, next_heading];
                        }
                    }
                }
            }
            CompanionStage::Entering {
                vehicle_id,
                seat_index,
                elapsed,
                ..
            } => {
                *elapsed += dt;
                if let Some(p) = world_p.phys.as_deref_mut() {
                    p.remove_npc(cid);
                }
                let duration = vehicles.iter().find(|v| v.vehicle_id == *vehicle_id && row_entry(v))
                    .and_then(|v| v.motions.get(&(*seat_index as u8, true)))
                    .map_or(GET_IN_DURATION, |m| m.duration);
                if *elapsed >= duration {
                    let (vid, sidx) = (*vehicle_id, *seat_index);
                    tracked.stage = CompanionStage::Seated {
                        vehicle_id: vid,
                        seat_index: sidx,
                    };
                }
            }
            CompanionStage::Seated { .. } => {
                if let Some(p) = world_p.phys.as_deref_mut() {
                    p.remove_npc(cid);
                }
            }
            CompanionStage::FollowOnFoot {
                vehicle_id,
                pos,
                heading,
                ..
            } => {
                let vid = *vehicle_id;
                let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vid) else {
                    continue;
                };
                let lane = lanes.get(&cid).copied().unwrap_or_default();
                match evaluate_follow_on_foot(
                    *pos,
                    v.pos_game,
                    v.fwd_game.to_array(),
                    cam_pos_game,
                    cam_fwd_game,
                    OUT_OF_VIEW_HALF_FOV_COS,
                ) {
                    FollowAction::CatchupTeleport { target_pos } => {
                        let target_pos = (Vec3::from_array(target_pos) + lane).to_array();
                        let gz = snap_ground_z(world_p.phys.as_deref_mut(), target_pos);
                        *pos = [target_pos[0], target_pos[1], gz];
                        *heading = v.heading;
                        if let Some(p) = world_p.phys.as_deref_mut() {
                            p.remove_npc(cid);
                        }
                    }
                    FollowAction::Sprint => {
                        // Aim slightly behind the vehicle so non-seated followers don't clip the bumper.
                        let chase_target =
                            (Vec3::from_array(v.pos_game) - v.fwd_game * 180.0 + lane).to_array();
                        let (next_pos, next_heading, moving) = step_toward_target(
                            *pos,
                            chase_target,
                            FOLLOWER_SPRINT_SPEED,
                            FOLLOW_STOP_DIST_U,
                            dt,
                            world_p.phys.as_deref_mut(),
                        );
                        *pos = next_pos;
                        *heading = next_heading;
                        if let Some(res) = actor_p.residents.as_deref_mut() {
                            res.hold_pose(
                                cid,
                                RemotePose {
                                    feet: next_pos,
                                    heading: next_heading,
                                    moving,
                                    furniture: None,
                                    space: 0,
                                    in_air: false,
                                },
                            );
                        }
                        if let Some(sim) = actor_p.sim.as_deref_mut() {
                            if let Ok(r) = sim.world.get(FormId(cid)) {
                                r.pos = next_pos;
                                r.rot = [0.0, 0.0, next_heading];
                            }
                        }
                        continue;
                    }
                }
                if let Some(res) = actor_p.residents.as_deref_mut() {
                    res.hold_pose(
                        cid,
                        RemotePose {
                            feet: *pos,
                            heading: *heading,
                            moving: true,
                            furniture: None,
                            space: 0,
                            in_air: false,
                        },
                    );
                }
                if let Some(sim) = actor_p.sim.as_deref_mut() {
                    if let Ok(r) = sim.world.get(FormId(cid)) {
                        r.pos = *pos;
                        r.rot = [0.0, 0.0, *heading];
                    }
                }
            }
        }
    }
}

/// An NPC that left a seat whose way out is drawn stands where it was put until it is there: walking
/// off meanwhile, it would be drawn stretched from the seat to wherever its walk is.
fn keep_stepping_out(
    state: &mut VehiclePassengersState,
    actors: &mut PassengerActorParams,
    vehicles: &[LiveVehicleInfo],
    before: &[((u32, usize), u32)],
    dt: f32,
) {
    let now: BTreeSet<u32> = state.npc_seats().into_iter().map(|(_, npc)| npc).collect();
    for &((vehicle_id, seat), npc) in before {
        if now.contains(&npc) || state.motion.flung.contains_key(&(vehicle_id, seat)) { continue }
        let Some((feet, heading)) = actors.sim.as_deref()
            .and_then(|s| s.world.peek(FormId(npc)).map(|r| (r.pos, r.rot[2]))) else { continue };
        // Queued dismounts (also on removal) put the reference at the exit.
        // Its AI walker may still be in the cab, even when no animation remains.
        if state.companions.contains_key(&npc) || actors.script.as_deref().and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| rt.game.is_dead(FormId(npc)) || rt.game.is_out_cold(FormId(npc))) {
            continue;
        }
        if let Some(res) = actors.residents.as_deref_mut() {
            res.put_walker(FormId(npc), feet, heading);
        }
        let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vehicle_id) else { continue };
        if let Some(left) = v.way_out_seconds(seat, feet) {
            state.stepping_out.insert(npc, SteppingOut { vehicle_id, feet, heading, left });
        }
    }
    let VehiclePassengersState { stepping_out, companions, .. } = state;
    stepping_out.retain(|&npc, out| {
        let down = actors.script.as_deref().and_then(|s| s.rt.as_ref())
            .is_some_and(|rt| rt.game.is_dead(FormId(npc)) || rt.game.is_out_cold(FormId(npc)));
        let Some(res) = actors.residents.as_deref_mut() else { return false };
        if companions.contains_key(&npc) {
            return false; // Off to a seat again, which holds it itself.
        }
        let reseated = now.contains(&npc);
        if out.finished(dt, down, reseated, vehicles) {
            res.release_pose(npc);
            if out.left <= 0.0 && !down && !reseated && vehicles.iter().any(|v| v.vehicle_id == out.vehicle_id) {
                res.put_walker(FormId(npc), out.feet, out.heading);
            }
            return false;
        }
        res.hold_pose(npc, RemotePose {
            feet: out.feet, heading: out.heading, moving: false, furniture: None, space: 0, in_air: false,
        });
        if let Some(r) = actors.sim.as_deref_mut().and_then(|s| s.world.get(FormId(npc)).ok()) {
            r.pos = out.feet;
        }
        true
    });
}

fn release_mesh_passengers(
    state: &mut VehiclePassengersState,
    world: &mut PassengerWorldParams,
    actors: &mut PassengerActorParams,
    vehicles: &mut [LiveVehicleInfo],
) {
    let (Some(bridge), Some(ride)) = (world.bridge2d.as_deref(), world.ride.as_deref_mut()) else { return };
    for v in vehicles {
        let LiveVehicleRef::Bike(root) = v.kind else { continue };
        if let (Some(actor), Some(generation), Ok(token)) = (
            ride.remote_driver(root), ride.remote_generation(root), world.handle_tokens.get(root),
        ) {
            if bridge.mesh_exit_requested(actor, token.0, generation) {
                ride.release_driver(root);
                state.seats.remove(&(v.vehicle_id, 0));
                if let Some(seat) = v.seats.first_mut() {
                    seat.occupant = None;
                }
                bridge.confirm_mesh_exit(actor, generation);
            }
        }
        let (Some(actor), Some(generation), Ok(token)) = (
            ride.pillion(root), ride.passenger_generation(root), world.handle_tokens.get(root),
        ) else { continue };
        if !bridge.mesh_exit_requested(actor, token.0, generation) {
            continue;
        }
        let Some(seat) = v.seats.get_mut(1) else { continue };
        let key = (v.vehicle_id, seat.index);
        if actor != PLAYER_REF && !matches!(state.seats.get(&key), Some(VehicleOccupant::Player(_))) {
            // Seated NPCs have no character controller. Restore it before publishing
            // the unmount so next tick's physics writes have a live target.
            let Some(phys) = world.phys.as_deref_mut() else { continue };
            let spot = find_safe_dismount_spot(phys, v.pos_game, v.rot_game, seat.exit_offset);
            if !phys.npcs.contains_key(&actor) && !phys.add_npc_in_air(actor, spot) {
                continue;
            }
            state.companions.remove(&actor);
            state.ejected.insert(actor, v.vehicle_id);
            if let Some(res) = actors.residents.as_deref_mut() {
                res.release_pose(actor);
                res.put_walker(FormId(actor), spot, v.heading);
            }
            if let Some(sim) = actors.sim.as_deref_mut() {
                if let Ok(r) = sim.world.get(FormId(actor)) {
                    r.pos = spot;
                }
            }
        }
        ride.set_pillion(root, None);
        seat.occupant = None;
        state.seats.remove(&key);
        bridge.confirm_mesh_exit(actor, generation);
    }
}

fn rebuild_authoritative_seat_table(
    state: &mut VehiclePassengersState,
    vehicles: &[LiveVehicleInfo],
) {
    let mut table: BTreeMap<(u32, usize), VehicleOccupant> = BTreeMap::new();
    state.driver_slots.clear();
    for v in vehicles {
        if let Some(driver) = v.seats.iter().find(|s| s.role == SeatRole::Driver) {
            state.driver_slots.insert(v.vehicle_id, driver.index);
        }
        for s in &v.seats {
            let Some(occ_ref) = s.occupant else {
                continue;
            };
            let occ = if occ_ref == PLAYER_REF {
                VehicleOccupant::Player(0)
            } else if let Some((&pid, _)) = state.peer_refs.iter().find(|(_, &r)| r == occ_ref) {
                VehicleOccupant::Player(pid)
            } else {
                VehicleOccupant::Npc(occ_ref)
            };
            table.insert((v.vehicle_id, s.index), occ);
        }
    }
    // Preserve any active co-op player assignments whose stand-in reference was still syncing.
    for (&key, &occ) in &state.seats {
        if state.coop_connected && matches!(occ, VehicleOccupant::Player(pid) if pid != 0)
            && vehicles.iter().any(|v| v.vehicle_id == key.0)
        {
            let puppet = match occ {
                VehicleOccupant::Player(pid) => nvf_play::coop_downed::PUPPET_BASE + u32::from(pid),
                VehicleOccupant::Npc(_) => continue,
            };
            if table.get(&key) == Some(&VehicleOccupant::Npc(puppet)) {
                table.insert(key, occ);
            } else {
                table.entry(key).or_insert(occ);
            }
        }
    }
    state.seats = table;
}

fn apply_seated_actor_poses(
    state: &mut VehiclePassengersState,
    world_p: &mut PassengerWorldParams,
    actor_p: &mut PassengerActorParams,
    q: &mut PassengerQueryParams,
    vehicles: &[LiveVehicleInfo],
    dt: f32,
    now: f32,
) {
    // Build `actor_ref -> (target_seat_pos_game, target_rot_game, heading)` for
    // every seated or entering actor (companions AND remote co-op players).
    let mut targets: HashMap<u32, ([f32; 3], Quat, f32, bool)> = HashMap::new();
    let mut held: HashMap<u32, grips::SeatGrips> = HashMap::new();

    let mut driven: Vec<Entity> = Vec::new();

    state.player_car_seat = None;
    for (&(vid, sidx), &occ) in &state.seats {
        let Some(v) = vehicles.iter().find(|v| v.vehicle_id == vid) else {
            continue;
        };
        let Some(seat_info) = v.seats.get(sidx) else {
            continue;
        };
        let facing = seat_info.facing.unwrap_or(v.frame);
        let heading = seat_info.facing.map_or(v.heading, |f| heading_from_fwd(f * Vec3::Y));
        let actor_ref = match occ {
            VehicleOccupant::Npc(fid) => fid,
            VehicleOccupant::Player(pid) => {
                if pid == state.local_peer_id {
                    if matches!(v.kind, LiveVehicleRef::Car(_)) {
                        state.player_car_seat = Some((Vec3::from_array(seat_info.seat_world_game), facing));
                    }
                    continue;
                }
                state
                    .peer_refs
                    .get(&pid)
                    .copied()
                    .unwrap_or(nvf_play::coop_downed::PUPPET_BASE + u32::from(pid))
            }
        };

        let (pos, rot) = match state.companions.get(&actor_ref).map(|c| &c.stage) {
            Some(CompanionStage::Entering {
                elapsed,
                start_pos,
                start_rot,
                ..
            }) if !v.shows_way_in(sidx) => interpolate_get_in_pose(
                *start_pos,
                *start_rot,
                seat_info.seat_world_game,
                facing,
                *elapsed,
            ),
            _ => (seat_info.seat_world_game, facing),
        };
        // Direct mod mounts also need the marker and heading, even without companion AI.
        if matches!(occ, VehicleOccupant::Npc(_)) {
            if let Some(sim) = actor_p.sim.as_deref_mut() {
                if let Ok(r) = sim.world.get(FormId(actor_ref)) {
                    r.pos = pos;
                    r.rot = [0.0, 0.0, heading];
                }
            }
        }
        targets.insert(actor_ref, (pos, rot, heading, true));
        if let Some(mut grips) = seat_info.grips {
            // Another player at the bars sits there as on their own screen, not as on a chair.
            if let (LiveVehicleRef::Bike(root), VehicleOccupant::Player(_), 0) = (v.kind, occ, sidx) {
                if let (Ok((_, mesh, _)), Some(ride)) = (world_p.ride_meshes.get(root), world_p.ride.as_deref_mut()) {
                    let pose = v.driver_pose(v.rider_pose(pos), (root, mesh), ride.remote_held(root), now, (&q.transforms, &q.parents));
                    let speed = v.speed_kmh / 3.6 * UNITS_PER_M;
                    grips.ride = Some(ride.rest_driver_on_foot(world_p.phys.as_deref_mut(), root, pose, speed, dt));
                    driven.push(root);
                }
            }
            held.insert(actor_ref, grips);
        }
    }

    if let Some(ride) = world_p.ride.as_deref_mut() {
        ride.keep_driver_feet(&driven);
    }

    state.draw_riders.clear();
    let mut held_riders = BTreeSet::new();
    let local = world_p.bridge2d.as_deref().filter(|b| b.attachments_active());
    if local.is_some() || !state.remote_attachments.is_empty() || state.held_attachment.is_some() {
        let guest = state.coop_connected && !state.coop_is_host;
        // The host can keep sending while a guest turns off just the attachment provider.
        if guest && state.remote_attachments.contains_key(&PLAYER_REF)
            && actor_p.launch.as_deref().is_some_and(|l| !l.accepts_local_attachment(actor_p.script.as_deref()))
        {
            state.remote_attachments.remove(&PLAYER_REF);
        }
        if guest && nvf_play::combat::is_dead(actor_p.script.as_deref(), PLAYER_REF) {
            state.remote_attachments.remove(&PLAYER_REF);
            state.discard_held_attachment(world_p.player_seat.as_deref_mut());
        }
        let poses = if guest {
            state.remote_attachments.iter().filter_map(|(&actor, seat)| {
                let sample = seat.history.sample_arrival(state.attachment_clock)?;
                Some(nvf_play::codemod_p2d::AttachmentPose {
                    actor, pos: sample.pos.to_array(), rot: sample.rot.to_array(), sit: seat.sit,
                })
            }).collect()
        } else {
            local.map(Phase2dBridge::attachment_poses).unwrap_or_default()
        };
        let previous = state.held_attachment.take();
        // A guest's own door trip: the host's seat position is of another place until it lands.
        let wait = world_p.bridge2d.as_deref().and_then(|b| b.door_wait(PLAYER_REF));
        for pose in poses {
            // Only an accepted, live world pose can request a visual lock. Keep it out
            // of the controller, simulation, network history and dismount calculation.
            let actor = pose.actor;
            let draw = world_p.bridge2d.as_deref().and_then(|bridge| {
                if guest {
                    let (s, _) = state.remote_attachments.get(&actor)?.binding.as_ref()?;
                    let rig = bridge.replica_rig(actor, &s.owner)?;
                    Some((rig, s.clone(), false))
                } else {
                    bridge.rig_seat(actor).map(|(owner, token, s, gunner)| ((owner, token), s, gunner))
                }
            });
            if let Some((rig, socket, gunner)) = draw {
                let posed = actor == PLAYER_REF && (gunner || world_p.vats.as_deref().is_some_and(|v| v.holds_view()));
                state.draw_riders.push(DrawRider { actor, rig, socket, posed, walker: None });
            }
            let rot = Quat::from_array(pose.rot);
            let forward = rot * Vec3::Y;
            let heading = forward.x.atan2(forward.y);
            if pose.actor == PLAYER_REF {
                if guest {
                    let pos = wait.unwrap_or(pose.pos);
                    state.held_attachment = Some((pos, pose.rot));
                    if let Some(ps) = world_p.player_seat.as_deref_mut() {
                        ps.attached = true;
                        ps.hold = Some(pos);
                        ps.seated = true;
                        (ps.aloft, ps.speed) = (false, 0.0);
                        ps.leave = false;
                    }
                    if let Some(p) = world_p.player.as_deref_mut() {
                        p.feet = pos;
                        // The classic VATS turns the look onto its target, as on the host.
                        if !world_p.vats.as_deref().is_some_and(|v| v.holds_view()) {
                            p.heading = heading;
                        }
                    }
                }
                continue;
            }
            targets.insert(pose.actor, (pose.pos, rot, heading, pose.sit));
            if !guest && !state.peer_refs.values().any(|&id| id == pose.actor) {
                held_riders.insert(pose.actor);
            }
        }
        if previous.is_some() && state.held_attachment.is_none() {
            if let Some(ps) = world_p.player_seat.as_deref_mut() { ps.attached = false; }
        }
        if let Some((pos, rot)) = previous.filter(|_| wait.is_none() && state.held_attachment.is_none() && state.guest_local_seat.is_none()) {
            if let Some(ps) = world_p.player_seat.as_deref_mut().filter(|s| s.on.is_none() && s.hold == Some(pos)) {
                ps.hold = None;
                ps.seated = false;
                if let (Some(phys), Some(player)) = (world_p.phys.as_deref_mut(), world_p.player.as_deref_mut()) {
                    let spot = find_safe_dismount_spot(phys, pos, rot, [-90., 0., 24.]);
                    place_dismounted_player(phys, player, spot);
                }
            }
        }
    }

    let left = std::mem::replace(&mut state.held_riders, held_riders);
    if let Some(res) = actor_p.residents.as_deref_mut() {
        for id in left.difference(&state.held_riders).filter(|id| !state.companions.contains_key(*id)) {
            res.release_pose(*id);
        }
    }

    // Keep physics collision OFF for every seated actor (companions + remote co-op puppets)
    // and hold companion AI at its seat, and that of a person a mod attached.
    for (&actor_ref, &(pos, _, heading, _)) in &targets {
        if let Some(phys) = world_p.phys.as_deref_mut() {
            phys.remove_npc(actor_ref);
            phys.show_actor_at(actor_ref, pos);
        }
        if state.companions.contains_key(&actor_ref) || state.held_riders.contains(&actor_ref) {
            if let Some(res) = actor_p.residents.as_deref_mut() {
                res.hold_pose(
                    actor_ref,
                    RemotePose {
                        feet: pos,
                        heading,
                        moving: false,
                        furniture: None,
                        space: 0,
                        in_air: false,
                    },
                );
            }
        }
    }

    // The players `rider_pose::apply_rider_poses` lays a pose on later this frame.
    let posed: Vec<u32> = actor_p
        .coop
        .as_deref()
        .filter(|c| c.pose_linked())
        .map(|c| c.riding_poses(now).map(|(id, ..)| c.puppet_reference(*id)).collect())
        .unwrap_or_default();
    for rider in &mut state.draw_riders {
        rider.posed |= posed.contains(&rider.actor);
    }

    // Play the chair idle and retain the drawn seat for the post-animation lock.
    let mut ctx = ActorCtx {
        cache: &mut actor_p.parts,
        models: &mut actor_p.models,
    };
    let mut active_now = BTreeSet::new();
    state.age_thrown_stand_ins(dt);

    for (entity, rig, existing_pose) in &mut q.rigs {
        if let Some(&(seat_pos, seat_rot, _, sit)) = targets.get(&rig.reference) {
            if !sit {
                // The mod's pose claim owns the joints. Only lock the actor root.
                if existing_pose.is_some() {
                    q.commands.entity(entity).remove::<(VehicleSeatedPose, BodyHeld)>();
                }
                if let Ok(mut tf) = q.transforms.get_mut(entity) {
                    lock_attached_root(&mut tf, seat_pos, seat_rot, posed.contains(&rig.reference));
                }
                continue;
            }
            active_now.insert(rig.reference);
            let marker = Vec3::from_array(seat_pos);
            if let Some(mut pose) = existing_pose {
                pose.elapsed += dt;
                pose.marker = marker;
                pose.frame = seat_rot;
                pose.grips = held.get(&rig.reference).copied();
            } else {
                let female = actor_p
                    .actor_world
                    .as_deref()
                    .and_then(|w| w.actors.npcs.get(&FormId(rig.base)))
                    .is_some_and(|n| n.female);
                let (bound, z) = actor_p
                    .furnishings
                    .as_deref()
                    .and_then(|f| f.vehicle_sit_clip(&mut ctx, rig.base, female))
                    .map(|(clip, z)| (Some(Arc::new(bind_clip(&rig.skel, clip))), z))
                    .unwrap_or((None, DEFAULT_SIT_BIP01_Z));
                q.commands.entity(entity).insert((
                    VehicleSeatedPose {
                        clip: bound,
                        elapsed: 0.0,
                        bip01_z: z,
                        marker,
                        frame: seat_rot,
                        grips: held.get(&rig.reference).copied(),
                    },
                    BodyHeld,
                ));
            }
        } else if let Some(mut pose) = existing_pose {
            // Thrown off: seated in the air until its ragdoll takes over, or it stood for a frame.
            let body = q.corpses.get(entity).ok().map(|c| (c.live, c.laid_out));
            if let Some(by) = state.thrown_stand_ins.get_mut(&rig.reference).and_then(|t| t.carried(body, dt)) {
                pose.marker += by;
                active_now.insert(rig.reference);
                continue;
            }
            q.commands
                .entity(entity)
                .remove::<(VehicleSeatedPose, BodyHeld)>();
        }
    }

    state.seated_entities = active_now;
}

pub(crate) fn has_draw_riders(state: Option<Res<VehiclePassengersState>>) -> bool {
    state.is_some_and(|s| !s.draw_riders.is_empty())
}

type WalkingPuppets<'w, 's> = Query<'w, 's,
    (Entity, &'static ActorRig, &'static mut crate::locomotion::Locomotion, &'static Transform),
    (With<crate::coop::Puppet>, Without<VehicleSeatedPose>, Without<crate::ragdoll::Corpse>,
        Without<crate::locomotion::Dying>, Without<crate::furniture::OnFurniture>)>;

/// Replace world velocity before clip selection. A stationary passenger has
/// idle legs however fast the carrier travels. PostUpdate composes the root.
pub(crate) fn prepare_walkers(
    bridge: Res<Phase2dBridge>,
    mut state: ResMut<VehiclePassengersState>,
    runtime: Res<crate::codemod_anim_ik::AnimIkRuntime>,
    phys: Option<Res<PhysState>>,
    hooks: Option<Res<nvf_play::codemod_p2b::Phase2bEventQueue>>,
    mut puppets: WalkingPuppets,
) {
    let Some(phys) = phys.filter(|_| state.coop_connected) else { return };
    let clock = phys.draw_clock();
    let stamp = hooks.as_deref().map_or(clock.tick, |q| q.write_tick(clock.tick));
    bridge.visit_walkers(stamp, |peer, owner, token, samples| {
        let Some(&actor) = state.peer_refs.get(&peer) else { return };
        if actor == PLAYER_REF || !state.peers_here.contains(&peer) || state.has_a_seat(peer)
            || state.remote_attachments.contains_key(&actor) || state.draw_riders.iter().any(|r| r.actor == actor)
        { return; }
        let key = (owner.clone(), token);
        let Some(rig) = runtime.rigs.get(&key) else { return };
        if (rig.root_transform.scale - Vec3::ONE).abs().max_element() > 1e-4 { return; }
        let Some(pose) = rig.tracks.walker(samples, clock) else { return };
        let Some((entity, _, mut legs, tf)) = puppets.iter_mut().find(|(_, a, ..)| a.reference == actor) else { return };
        let step = phys.world.params.dt.max(0.001);
        let velocity = samples.sample(stamp as f64 - 1., 0.).zip(samples.newest())
            .map_or(Vec3::ZERO, |(prev, now)| (Vec3::from_array(now.0.feet) - Vec3::from_array(prev.0.feet)) / step);
        legs.velocity = crate::nav::body_velocity(velocity.truncate().clamp_length_max(1000.), pose.yaw, tf.scale.x.max(1e-3));
        legs.turn = 0.;
        legs.in_air = !pose.grounded;
        legs.set_sneaking(pose.crouched);
        legs.walker_stance = true;
        state.draw_riders.push(DrawRider {
            actor, rig: key, posed: false, walker: Some(entity),
            socket: RigSeat { owner: String::new(), bone: None, offset: pose.feet,
                turn: Quat::from_rotation_z(-pose.yaw).to_array() },
        });
    });
}

/// Joint offsets are game units, even when the model itself is scaled. Read the
/// current hierarchy before propagation. GlobalTransform is still one frame old.
fn drawn_socket(
    rig: &crate::codemod_anim_ik::LiveSkinnedRig,
    socket: &RigSeat,
    transforms: &Query<&mut Transform>,
    parents: &Query<&ChildOf>,
) -> Option<(Vec3, Quat)> {
    let node = match socket.bone.as_deref() {
        Some(name) => *rig.node_entities.get(&rig.find_node_index(name)?)?,
        None => rig.root,
    };
    // The rigid importer admits 64 levels. Walk them once, including
    // non-exported ancestors, with a bound even for a broken parent chain.
    let (mut origin, mut turn) = (Vec3::ZERO, Quat::IDENTITY);
    let mut current = node;
    for _ in 0..64 {
        if current == rig.root { break; }
        let tf = transforms.get(current).ok()?;
        origin = tf.transform_point(origin);
        turn = tf.rotation * turn;
        current = parents.get(current).ok()?.parent();
    }
    if current != rig.root { return None; }
    let root = transforms.get(rig.root).ok()?;
    let joint = root.rotation * turn;
    let offset_turn = Quat::from_array(socket.turn);
    if !joint.is_normalized() || !(0.98..=1.02).contains(&offset_turn.length_squared()) {
        return None;
    }
    let frame = chassis_frame(joint, Quat::IDENTITY);
    let pos = Vec3::from_array(space::to_game(root.transform_point(origin))) + frame * Vec3::from_array(socket.offset);
    let rot = (frame * offset_turn).normalize();
    (pos.is_finite() && rot.is_normalized()).then_some((pos, rot))
}

type RigRiderActors<'w, 's> = Query<'w, 's, (Entity, &'static ActorRig, Option<&'static mut VehicleSeatedPose>), Without<crate::ragdoll::Corpse>>;

/// After joint animation and chains, before the chair's pelvis correction.
/// Consume the list once. No retained draw transform can survive a missing sample.
pub(crate) fn lock_rig_riders(
    mut state: ResMut<VehiclePassengersState>,
    runtime: Res<crate::codemod_anim_ik::AnimIkRuntime>,
    body: Option<Res<crate::player_body::PlayerBody>>,
    claims: Option<Res<nvf_play::codemod_p4a::Phase4aBridge>>,
    mut actors: RigRiderActors,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
) {
    if state.draw_riders.is_empty() { return; }
    let guest = state.coop_connected && !state.coop_is_host;
    let claims = claims.as_deref().filter(|_| state.draw_riders.iter().any(|r| r.walker.is_none()))
        .map(|b| b.pose_claims()).unwrap_or_default();
    for rider in state.draw_riders.drain(..) {
        let Some(rig) = runtime.rigs.get(&rider.rig) else { continue };
        let Some((pos, rot)) = drawn_socket(rig, &rider.socket, &transforms, &parents) else { continue };
        if let Some(entity) = rider.walker {
            // An actor can be replaced, die or take a seat before PostUpdate.
            let Ok((_, actor, None)) = actors.get_mut(entity) else { continue };
            if actor.reference == rider.actor {
                if let Ok(mut root) = transforms.get_mut(entity) {
                    lock_attached_root(&mut root, pos.to_array(), rot, false);
                }
            }
            continue;
        }
        let claimed = claims.iter().any(|c| c.actor == rider.actor);
        let entity = if rider.actor == PLAYER_REF {
            // Keep the existing SeatTrack for a locally authored saddle pose. Its
            // changing offset is sampled with the claimed bones in codemod_anim_ik.
            if !guest && claimed { continue; }
            let Some(root) = body.as_deref().and_then(crate::player_body::PlayerBody::third_person_root) else { continue };
            root
        } else {
            let Some((entity, _, chair)) = actors.iter_mut().find(|(_, a, _)| a.reference == rider.actor) else { continue };
            if let Some(mut pose) = chair {
                pose.marker = pos;
                pose.frame = rot;
                continue;
            }
            entity
        };
        if let Ok(mut root) = transforms.get_mut(entity) {
            // A linked pose turns its own pelvis from the sender's heading.
            lock_attached_root(&mut root, pos.to_array(), rot, rider.posed || claimed);
        }
    }
}

/// Sample the actual pelvis after locomotion has written this frame's chair idle.
/// The marker and frame came from the current drawn chassis, before transform propagation.
pub fn lock_seated_rigs(
    rigs: Query<(Entity, &ActorRig, &VehicleSeatedPose)>,
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
) {
    for (entity, rig, pose) in &rigs {
        let hip = rig.skel.by_name.get("Bip01 Pelvis")
            .and_then(|&index| rig.nodes.get(index))
            .and_then(|&bone| point_in_root(entity, bone, &transforms, &parents))
            .unwrap_or(Vec3::Z * pose.bip01_z);
        if let Ok(mut root) = transforms.get_mut(entity) {
            align_seated_root(&mut root, hip, pose.marker, pose.frame);
        }
    }
}

/// The root of an actor a mod attached to a seat, its joints left to the mod. A pose another
/// player's game sent is relative to the heading it sent, which the root has already: it turns
/// the body onto the seat itself, and with the root turned to the seat too it turned twice.
fn lock_attached_root(root: &mut Transform, pos: [f32; 3], rot: Quat, posed: bool) {
    root.translation = Vec3::from_array(pos);
    if !posed {
        root.rotation = rot;
    }
}

fn align_seated_root(root: &mut Transform, hip: Vec3, marker: Vec3, frame: Quat) {
    root.rotation = frame;
    root.translation = crate::player_body::ride::seated_pelvis(marker, frame)
        - frame * (root.scale * hip);
}

// ---- Unit Tests --------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    #[test]
    fn a_told_throw_is_given_once_whichever_comes_first_and_knocks_nobody_down() {
        let v = [0.0, 224.0, 155.0];
        let (mut told, mut given) = (HashMap::from([(7, (v, 2.0))]), Vec::new());
        // The word is here before the body lies: it waits.
        super::give_told_throws(&mut told, 0.1, true, |_, _| false);
        assert_eq!(told.len(), 1);
        for _ in 0..3 {
            super::give_told_throws(&mut told, 0.1, true, |actor, v| {
                given.push((actor, v));
                true
            });
        }
        assert_eq!(given, [(7, v)], "once");
        // Its body never lies: gone after its time, or with the session.
        told.insert(7, (v, 2.0));
        for _ in 0..21 {
            super::give_told_throws(&mut told, 0.1, true, |_, _| false);
        }
        assert!(told.is_empty());
        told.insert(7, (v, 2.0));
        super::give_told_throws(&mut told, 0.1, false, |_, _| false);
        assert!(told.is_empty());
        for (connected, ttl) in [(false, 2.0), (true, 0.05)] {
            told.insert(7, (v, ttl));
            super::give_told_throws(&mut told, 0.1, connected, |_, _| panic!("stale throw reached a body"));
            assert!(told.is_empty());
        }
    }

    #[test]
    fn a_guests_throw_goes_on_as_its_own_stand_ins_and_no_faster_than_a_character() {
        let (v, msg) = super::guests_throw(2, [0.0, 0.0, 1.0e6]).unwrap();
        assert!(v[2] <= fnv_phys::movement_mod::MAX_CHAR_SPEED + 1.0);
        assert_eq!(msg, super::SeatWireMsg::Shove { actor: nvf_play::coop_downed::PUPPET_BASE + 2, velocity: v });
        assert!(super::guests_throw(2, [f32::NAN, 0.0, 0.0]).is_none());
    }

    use super::*;
    use nvf_coop::net::{Place, PlayerState};

    fn human_anatomy() -> ActorSeatAnatomy {
        ActorSeatAnatomy {
            is_creature: false,
            creature_kind: None,
            skeleton: HUMAN_SKELETON.to_owned(),
            skeleton_height_u: Some(128.0),
            race_height: 1.0,
            actor_scale: 1.0,
            is_child: false,
            race_edid: Some("Caucasian".into()),
        }
    }

    #[test]
    fn bike_pillion_keeps_the_drawn_lean_without_a_rig_seat() {
        let marker = Vec3::new(-18., 52., 0.);
        let mut bike = Transform::IDENTITY;
        let from = (Vec3::ZERO, bike_frame_from_rotation(bike.rotation));
        let rear = space::to_game(bike.transform_point(marker));
        for hz in [30, 60, 144] {
            let frame = bike_frame_from_rotation(Quat::from_rotation_x(0.45));
            let to = Vec3::Y * (4200. / hz as f32);
            draw_remote_bike(&mut bike, to.to_array(), frame);
            let seat = Vec3::from_array(carried(rear, from, (to, frame)));
            let got = Vec3::from_array(space::to_game(bike.transform_point(marker)));
            assert!(seat.distance(got) < 0.01);
        }
    }

    #[test]
    fn a_lost_guest_hold_never_repositions_or_cancels_its_replacement() {
        let mut state = VehiclePassengersState::default();
        state.set_coop_role::<true>(true, false, 2);
        let at = [1., 2., 3.];
        let held = Some((at, Quat::IDENTITY.to_array()));
        state.held_attachment = held;
        state.attachment_trip = Some(7);
        let mut seat = PlayerSeat { hold: Some(at), attached: true, seated: true, ..default() };
        state.set_coop_role::<true>(false, false, 0);
        assert!(state.attachment_trip.is_none());
        state.discard_held_attachment(Some(&mut seat));
        assert!(!seat.seated && !seat.attached && seat.hold.is_none());
        state.held_attachment = held;
        seat.hold = Some([4.; 3]);
        seat.seated = true;
        state.discard_held_attachment(Some(&mut seat));
        assert!(state.held_attachment.is_none() && seat.seated);
        assert_eq!(seat.hold, Some([4.; 3]));
    }

    #[test]
    fn a_binding_needs_a_live_host_seat_in_this_space_for_this_actor() {
        let mut state = VehiclePassengersState::default();
        state.set_coop_role::<true>(true, false, 2);
        state.attachment_space = 51;
        state.set_peer_refs(HashMap::from([(3, 73)]));
        for (peer, id) in [(Some(2), PLAYER_REF), (Some(3), 73), (None, 99)] {
            let binding = SeatBinding {
                space: 51, actor: 99, peer, socket: Some(RigSeat {
                    owner: "ride".into(), bone: None, offset: [10., 0., 22.], turn: Quat::IDENTITY.to_array(),
                }),
            };
            state.bind_replica(binding.clone());
            assert!(!state.remote_attachments.contains_key(&id));
            state.remote_attachments.insert(id, RemoteAttachment { source: (99, peer), ..default() });
            state.bind_replica(SeatBinding { space: 52, ..binding.clone() });
            state.bind_replica(SeatBinding { actor: 100, ..binding.clone() });
            assert!(state.remote_attachments[&id].binding.is_none());
            state.bind_replica(binding.clone());
            assert!(state.remote_attachments[&id].binding.is_some());
            state.bind_replica(SeatBinding { socket: None, ..binding });
            assert!(state.remote_attachments[&id].binding.is_none());
        }
        state.set_peer_refs(HashMap::from([(3, 74)]));
        assert!(!state.remote_attachments.contains_key(&73));
        assert!(state.remote_attachments.contains_key(&PLAYER_REF));
        state.set_coop_role::<true>(false, false, 0);
        assert!(state.remote_attachments.is_empty());
    }

    #[test]
    fn rider_uses_this_frames_scaled_moving_joint_even_with_a_stale_world_pose() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::codemod_anim_ik::{AnimIkRuntime, LiveSkinnedRig};
        use nvf_play::codemod_p2a::fnv_codemod::modifiers::{InstanceGeneration, SessionEpoch, TierKind};
        let mut world = World::new();
        let owner = OwnerScope::new(SessionEpoch(1), "ride", InstanceGeneration(2), TierKind::Gameplay);
        let key = (owner.clone(), HandleToken::new(41).unwrap());
        let root = world.spawn(Transform::IDENTITY).id();
        let node = world.spawn((Transform::IDENTITY, ChildOf(root))).id();
        let mut runtime = AnimIkRuntime::default();
        runtime.rigs.insert(key.clone(), LiveSkinnedRig {
            owner, root, root_transform: Transform::from_xyz(-999., 0., 0.),
            node_entities: BTreeMap::from([(1, node)]), named_nodes: BTreeMap::from([("Seat".into(), 1)]),
            node_base_transforms: default(), node_parents: default(), animations: default(), active_clips: default(),
            joint_overrides: default(), morphs: default(), tracks: default(), vats_ref_id: None,
            bounds: None, hit_material: None,
        });
        world.insert_resource(runtime);
        world.init_resource::<VehiclePassengersState>();
        let own = world.spawn(Transform::IDENTITY).id();
        let arms = world.spawn(Transform::IDENTITY).id();
        world.insert_resource(crate::player_body::PlayerBody::for_extra_camera_test(own, arms, false));
        let actor = world.spawn((ActorRig {
            reference: 7, base: 1, body: 1, skeleton: String::new(),
            skel: Arc::new(nvf_assets::actor::PreparedSkeleton::default()), nodes: Vec::new(), base_scale: 1.,
        }, Transform::IDENTITY)).id();
        let offset = Vec3::new(8., -2., 4.);
        let facing = Quat::from_rotation_z(0.7);
        for hz in [30, 60, 144] {
            for i in 0..=hz {
                let t = i as f32 / hz as f32;
                let at = Vec3::X * (4200. * t);
                let bank = Quat::from_rotation_y(0.4 * t);
                let swivel = Quat::from_rotation_z(-1.3 * t);
                let joint = Vec3::new(1., 2., t);
                *world.get_mut::<Transform>(root).unwrap() = Transform {
                    translation: space::to_bevy(at.to_array()), rotation: space::view_rotation(bank),
                    scale: Vec3::splat(2.),
                };
                *world.get_mut::<Transform>(node).unwrap() = Transform {
                    translation: space::to_bevy(joint.to_array()), rotation: space::view_rotation(swivel),
                    ..default()
                };
                world.get_mut::<Transform>(actor).unwrap().translation = at - Vec3::X * 231.;
                {
                    let mut state = world.resource_mut::<VehiclePassengersState>();
                    state.coop_connected = true;
                    state.coop_is_host = i % 2 == 0;
                    for (id, bone) in [(7, Some("Seat".into())), (PLAYER_REF, None)] {
                        state.draw_riders.push(DrawRider {
                            actor: id, rig: key.clone(), posed: false, walker: None,
                            socket: RigSeat { owner: "ride".into(), bone,
                                offset: offset.to_array(), turn: facing.to_array() },
                        });
                    }
                }
                world.run_system_once(lock_rig_riders).unwrap();
                let player = world.get::<Transform>(own).unwrap();
                assert!(player.translation.distance(at + bank * offset) < 0.01);
                assert!(player.rotation.dot(bank * facing).abs() > 0.99999);
                assert_eq!(*world.get::<Transform>(arms).unwrap(), Transform::IDENTITY);
                let got = world.get::<Transform>(actor).unwrap();
                assert!(got.translation.distance(at + bank * (joint * 2. + swivel * offset)) < 0.01);
                assert!(got.rotation.dot(bank * swivel * facing).abs() > 0.99999);
            }
        }
        world.get_mut::<Transform>(actor).unwrap().translation = Vec3::ZERO;
        world.run_system_once(lock_rig_riders).unwrap();
        assert_eq!(world.get::<Transform>(actor).unwrap().translation, Vec3::ZERO);

        // The same body now stands up. The watcher has no room or attachment.
        use nvf_play::codemod_p2a::fnv_codemod::phase2d::{
            Phase2dAction, Phase2dCommand, Phase2dHost, SpaceEdit, WalkerPose,
        };
        use crate::locomotion::{ClipSet, Locomotion};
        let mut legs = Locomotion::new(Arc::new(ClipSet::default()), 0.);
        legs.sneak = Some(Arc::new(ClipSet::default()));
        legs.velocity = [500., 0.];
        world.entity_mut(actor).insert((crate::coop::Puppet, legs));
        let bridge = Phase2dBridge::new();
        bridge.set_coop_guest_mode(true);
        let pose = WalkerPose { feet: [3., 8., 2.], yaw: 0.7, grounded: true, crouched: true };
        bridge.apply_actions(&[Phase2dAction::Command {
            owner: key.0.clone(),
            command: Phase2dCommand::Space {
                token: key.1,
                edit: SpaceEdit::Draw { peer: 1, ticket: 9, pose: Some(pose) },
            },
        }]);
        bridge.sync_walkers(Some((2, 3, 0)), 0., |_| true);
        world.insert_resource(bridge.clone());
        world.init_resource::<PhysState>();
        {
            let mut state = world.resource_mut::<VehiclePassengersState>();
            state.set_coop_role::<true>(true, false, 2);
            state.set_peer_refs(HashMap::from([(1, 7)]));
            state.set_peers_here([1].into());
        }
        world.run_system_once(prepare_walkers).unwrap();
        assert!(world.resource::<VehiclePassengersState>().draw_riders.is_empty());
        bridge.grant_walker(WalkerGrant { space: 3, peer: 1, ticket: 9, owner: "ride".into(), active: true });
        let at = Vec3::new(120., -31., 50.);
        let bank = Quat::from_rotation_y(0.35);
        *world.get_mut::<Transform>(root).unwrap() = Transform {
            translation: space::to_bevy(at.to_array()), rotation: space::view_rotation(bank), ..default()
        };
        world.run_system_once(prepare_walkers).unwrap();
        world.run_system_once(lock_rig_riders).unwrap();
        let got = world.get::<Transform>(actor).unwrap();
        assert!(got.translation.distance(at + bank * Vec3::from_array(pose.feet)) < 0.01);
        assert!(got.rotation.dot(bank * Quat::from_rotation_z(-pose.yaw)).abs() > 0.99999);
        let legs = world.get::<Locomotion>(actor).unwrap();
        assert!(legs.sneaking && legs.walker_stance && !legs.in_air);
        assert_eq!(legs.velocity, [0.; 2]);
        assert!(!bridge.walking_active());
    }

    #[test]
    fn player_and_npc_hips_match_on_a_moving_banked_seat() {
        let mut root = Transform::from_scale(Vec3::splat(1.08));
        for step in [0.0, 1.0] {
            let marker = Vec3::new(10.0 + step * 75.0, -20.0, 30.0 + step * 5.0);
            let frame = Quat::from_rotation_z(0.7 * step) * Quat::from_rotation_x(0.25 * step);
            let hip = Vec3::new(2.0, -4.0, 36.0 + step);
            align_seated_root(&mut root, hip, marker, frame);
            let player = crate::player_body::ride::seat_target(RidePose {
                rider: marker, bike_frame: frame, ..default()
            });
            let npc = root.transform_point(hip);
            assert!(npc.distance(player) < 0.01 * UNITS_PER_M);
            assert!(((npc - marker).dot(frame * Vec3::Z) / UNITS_PER_M - 0.12).abs() < 0.01);
            assert!((root.rotation * Vec3::Y).distance(frame * Vec3::Y) < 1e-5);
        }
    }

    #[test]
    fn a_guests_stand_follows_the_seat_and_the_hosts_pose() {
        assert!(!stand_up(false, Vec3::Z), "parked");
        assert!(!stand_up(false, Quat::from_rotation_y(0.157) * Vec3::Z), "leaning on it");
        assert!(stand_up(true, Vec3::Z), "driven");
        assert!(stand_up(false, Quat::from_rotation_y(1.4) * Vec3::Z), "lying there");
    }

    #[test]
    fn a_remote_bike_leans_as_sent_and_its_seat_stays_under_the_guests_eye() {
        // As the bike's own game turns its root: yaw, pitch, then lean.
        let turn = |yaw: f32, pitch: f32, lean: f32| {
            Quat::from_rotation_y(yaw) * Quat::from_rotation_z(pitch) * Quat::from_rotation_x(-lean)
        };
        let sent = |root: Quat| bike_frame_from_rotation(root).to_array();
        // Two packets either side of north, one with its quaternion's sign turned over.
        let mut replica = crate::vehicle_replica::VehicleReplica::default();
        replica.push(0.0, [0.0, 0.0, 10.0], sent(turn(1.4, 0.1, -0.2)), 30.0);
        let next = sent(turn(1.6, 0.1, 0.6)).map(|c| -c);
        replica.push(0.1, [0.0, 30.0, 10.0], next, 30.0);
        let sample = replica.sample(0.05 + crate::vehicle_replica::RENDER_DELAY).unwrap();

        let seat = Vec3::new(-20.0, 55.0, 0.0);
        let mut drawn = Transform::from_xyz(0.0, 10.0, 0.0).with_rotation(turn(1.0, 0.0, 0.0));
        let on = |root: &Transform| space::to_game(root.transform_point(seat));
        let before = (Vec3::from_array(space::to_game(drawn.translation)), bike_frame_from_rotation(drawn.rotation));
        let carried_to = carried(on(&drawn), before, (sample.pos, sample.rot));
        draw_remote_bike(&mut drawn, sample.pos.to_array(), sample.rot);

        // Halfway, the short way round.
        assert!(drawn.rotation.angle_between(turn(1.5, 0.1, 0.2)) < 0.03, "{:?}", drawn.rotation);
        // The whole frame comes back, lean included.
        let back = bike_frame_from_rotation(drawn.rotation);
        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
            assert!((back * axis).distance(sample.rot * axis) < 1e-4);
        }
        // Within 1 cm of the seat the guest's eye is set over (0.7 game units).
        let off = Vec3::from_array(carried_to).distance(Vec3::from_array(on(&drawn)));
        assert!(off < 0.7, "{off}");
    }

    #[test]
    fn a_friend_sees_the_riders_lean_in_turns_and_while_getting_off() {
        // Left and right through turns for 3 s, then got off in a lean: onto the stand in 0.6 s.
        let turns = |t: f64| 0.6 * (t * 3.0).sin() as f32;
        let ridden = |t: f64| {
            if t < 3.0 {
                return turns(t);
            }
            let k = (((t - 3.0) / 0.6) as f32).min(1.0);
            turns(3.0) + (9.0_f32.to_radians() - turns(3.0)) * k * k * (3.0 - 2.0 * k)
        };
        let root = |lean: f32| {
            Quat::from_rotation_y(0.7) * Quat::from_rotation_z(0.1) * Quat::from_rotation_x(-lean)
        };
        let delay = crate::vehicle_replica::RENDER_DELAY;
        let mut replica = crate::vehicle_replica::VehicleReplica::default();
        let mut sent = 0_u32;
        // The friend draws at 144 frames a second what came at the host's rate, a packet's time late.
        for frame in 0..600 {
            let now = f64::from(frame) / 144.0;
            while f64::from(sent) * f64::from(POSE_SYNC_INTERVAL) <= now {
                let t = f64::from(sent) * f64::from(POSE_SYNC_INTERVAL);
                let blob = SeatWireMsg::VehiclePose {
                    vehicle_id: 7, pos: [0.0, 0.0, 10.0], rot: bike_frame_from_rotation(root(ridden(t))).to_array(),
                    speed_kmh: 0.0, stamp_ms: (t * 1000.0).round() as u32, velocity: [0.0; 3], contact: None,
                }
                .encode();
                let Some(SeatWireMsg::VehiclePose { pos, rot, speed_kmh, stamp_ms, velocity, .. }) = SeatWireMsg::decode(&blob) else {
                    panic!("the pose did not come back");
                };
                replica.push_host(f64::from(stamp_ms) * 0.001, pos, rot, speed_kmh, velocity);
                sent += 1;
            }
            if now < delay + 0.1 {
                continue;
            }
            let sample = replica.sample(now).unwrap();
            let mut drawn = Transform::default();
            draw_remote_bike(&mut drawn, sample.pos.to_array(), sample.rot);
            let seen = -drawn.rotation.to_euler(EulerRot::YZX).2;
            let rider = ridden(now - delay);
            assert!((seen - rider).abs() < 0.01, "at {now:.3}: seen {seen}, the rider's {rider}");
        }
    }

    #[test]
    fn remote_steering_and_wheels_go_between_packets_without_a_jump() {
        use nvf_play::coop_vehicle_seats::WheelMotion;
        let delay = crate::vehicle_replica::RENDER_DELAY;
        let step = f64::from(POSE_SYNC_INTERVAL);
        let parts = |steer: f32| VehicleParts {
            steer,
            count: 2,
            wheels: [WheelMotion { speed: steer * 100.0, travel: steer * 10.0, ..default() }; MAX_WHEELS],
        };
        let near = |seen: VehicleParts, steer: f32| {
            let wheel = seen.wheels[1];
            assert!((seen.steer - steer).abs() < 1e-4 && (wheel.travel - steer * 10.0).abs() < 1e-3
                && (wheel.speed - steer * 100.0).abs() < 1e-2, "{seen:?}, wanted {steer}");
        };
        let mut remote = RemoteParts::default();
        assert_eq!(remote.at(1.0), VehicleParts::default(), "still before any came");
        // The first after a long straight: they turn over one packet, not over the whole gap.
        remote.push(5.0, parts(0.0));
        remote.push(9.0, parts(0.2));
        near(remote.at(9.0 - step + delay), 0.0);
        near(remote.at(9.0 - step * 0.5 + delay), 0.1);
        remote.push(9.0 + step, parts(0.4));
        near(remote.at(9.0 + step * 0.5 + delay), 0.3);
        // Late packets: all held, the wheels run on a little and then stop.
        near(remote.at(9.0 + step + delay + 0.05), 0.4);
        let late = remote.at(12.0);
        assert!(late.steer == 0.4 && late.wheels[0].speed == 0.0 && late.wheels[0].travel == 4.0, "{late:?}");
        // Old or doubled ones: ignored. A host clock begun again: taken.
        remote.push(9.0, parts(-0.4));
        assert_eq!(remote.at(12.0).steer, 0.4);
        remote.push(2.0, parts(0.1));
        assert_eq!(remote.at(12.0).steer, 0.1);
    }

    #[test]
    fn a_remote_wheel_turns_as_far_as_the_hosts_at_any_frame_rate() {
        use nvf_play::coop_vehicle_seats::WheelMotion;
        // 60 mph on a bike's wheel is about 80 radians a second: over a third of a turn a packet.
        let wheel = WheelMotion { speed: 80.0, ..default() };
        for fps in [30.0, 60.0, 144.0] {
            let mut remote = RemoteParts::default();
            let mut turned = 0.0;
            let mut last = 0.0_f32;
            let mut sent = 0;
            for frame in 0..=(fps as usize * 2) {
                let now = frame as f64 / fps;
                while f64::from(sent) * f64::from(POSE_SYNC_INTERVAL) <= now {
                    remote.push(f64::from(sent) * f64::from(POSE_SYNC_INTERVAL), VehicleParts { steer: 0.0, count: 1, wheels: [wheel; MAX_WHEELS] });
                    sent += 1;
                }
                remote.turn_to(now);
                turned += (remote.spin[0] - last).rem_euclid(std::f32::consts::TAU);
                last = remote.spin[0];
            }
            assert!((turned - 160.0).abs() < 0.1, "{fps}: {turned}");
        }
    }

    #[test]
    fn a_bike_is_sent_often_while_it_leans_with_nobody_on_it() {
        let at = |lean: f32| SentBike { pos: Vec3::ZERO, rot: Quat::from_rotation_y(lean) };
        assert!(!at(0.1).moved(&at(0.1)));
        assert!(at(0.1).moved(&at(0.11)));
    }

    #[test]
    fn a_posed_rider_faces_along_the_seat_whatever_heading_it_sent() {
        use crate::rider_pose::{locals_to_lay, pose_to_send};
        let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let rest = [
            ("Bip01", Transform { translation: Vec3::new(0.0, 0.657, 67.771), rotation: quarter, scale: Vec3::ONE }),
            ("Bip01 NonAccum", Transform::IDENTITY),
            ("Bip01 Pelvis", Transform::IDENTITY),
        ];
        let pelvis = |root: Transform, pose: &[Transform]| pose.iter().fold(root, |at, bone| at.mul_transform(*bone));
        let seat = [40.0, -20.0, 110.0];
        let along = Quat::from_rotation_z(-(15.0_f32.to_radians()));
        for (heading, frame) in [
            (105.0_f32, along),
            (15.0, along),
            (105.0, along * Quat::from_rotation_x(0.2)),
        ] {
            let sent_root = Quat::from_rotation_z(-heading.to_radians());
            // The rider's own game: the pose turns the body from the heading onto the seat.
            let mut own = rest.map(|(_, t)| t);
            let back = quarter.inverse();
            own[1] = Transform {
                translation: back * -rest[0].1.translation,
                rotation: back * sent_root.inverse() * frame * quarter,
                scale: Vec3::ONE,
            };
            let writes = rest.iter().zip(own).map(|((name, _), t)| (*name, t));
            let pose = pose_to_send(writes, |name| rest.iter().find(|(n, _)| *n == name).map(|(_, t)| *t)).unwrap();
            // The other screen: the root stands at the sent heading before it is locked.
            let mut drawn = rest.map(|(_, t)| t);
            let body = rest.iter().enumerate().map(|(i, (name, t))| (i as u32, *name, *t));
            for (bone, local) in locals_to_lay(&pose, body, |_| None) {
                drawn[bone as usize] = local;
            }
            let mut root = Transform::from_rotation(sent_root);
            lock_attached_root(&mut root, seat, frame, true);
            let got = pelvis(root, &drawn);
            assert!(got.rotation.angle_between(frame * quarter) < 0.01, "heading {heading}: turned from the seat");
            assert!(got.translation.distance(Vec3::from_array(seat)) < 0.2, "heading {heading}: {:?}", got.translation);
            // Without a pose the root alone faces along the seat, as before.
            let mut root = Transform::from_rotation(sent_root);
            lock_attached_root(&mut root, seat, frame, false);
            assert_eq!((root.translation, root.rotation), (Vec3::from_array(seat), frame));
        }
    }

    #[test]
    fn tracked_crew_can_choose_the_rear_before_a_commander_boards() {
        let seats = [
            SeatCandidate { index: 1, role: SeatRole::Gunner, world_pos: [0.; 3], occupied: false },
            SeatCandidate { index: 2, role: SeatRole::Passenger, world_pos: [0., -90., 0.], occupied: false },
        ];
        assert_eq!(rank_free_seats(&seats, [0., -100., 0.], true, false), Some(2));
        assert_eq!(choose_nearest_free_seat(&seats, [0., -100., 0.], true), Some(1));
    }

    #[test]
    fn only_a_rider_in_this_place_keeps_a_far_mount_drawn() {
        let mut s = VehiclePassengersState::default();
        s.set_coop_role::<true>(true, false, 2);
        s.put_in_seat((7, 0), VehicleOccupant::Player(1));
        s.put_in_seat((8, 0), VehicleOccupant::Player(2));
        s.put_in_seat((9, 0), VehicleOccupant::Npc(99));
        assert!(s.ridden_here().into_iter().eq([8]), "player 1 is somewhere else");
        s.set_peers_here([1].into());
        assert!(s.ridden_here().into_iter().eq([7, 8]));
    }

    #[test]
    fn a_guest_asking_for_a_back_seat_gets_it_while_the_front_is_free() {
        let seat = |index, y, occupied| SeatCandidate {
            index,
            role: if index == 0 { SeatRole::Driver } else { SeatRole::Passenger },
            world_pos: [if index % 2 == 0 { -36.0 } else { 36.0 }, y, 100.0],
            occupied,
        };
        let mut seats = vec![seat(0, 68.0, true), seat(1, 50.0, false), seat(2, -168.0, false), seat(3, -168.0, false)];
        let choose = |seats: &[SeatCandidate], pos| {
            rank_free_seats(seats, pos, true, !asks_for_back_seat(seats, pos))
        };
        assert_eq!(choose(&seats, [-36.0, -168.0, 100.0]), Some(2));
        assert_eq!(choose(&seats, [36.0, 50.0, 100.0]), Some(1));
        // A taken driver seat still leads to the front passenger seat, not the back.
        assert_eq!(choose(&seats, [-36.0, 68.0, 100.0]), Some(1));
        seats[2].occupied = true;
        assert_eq!(choose(&seats, [-36.0, -168.0, 100.0]), Some(3));
    }

    #[test]
    fn seat_choice_fills_the_front_row_first_then_the_nearest_back_seat() {
        let seats = vec![
            SeatCandidate {
                index: 0,
                role: SeatRole::Driver,
                world_pos: [-35.0, 20.0, 60.0],
                occupied: false,
            },
            SeatCandidate {
                index: 1,
                role: SeatRole::Passenger,
                world_pos: [35.0, 20.0, 60.0],
                occupied: false,
            },
            SeatCandidate {
                index: 2,
                role: SeatRole::Passenger,
                world_pos: [-35.0, -35.0, 50.0],
                occupied: false,
            },
            SeatCandidate {
                index: 3,
                role: SeatRole::Passenger,
                world_pos: [35.0, -35.0, 50.0],
                occupied: false,
            },
        ];

        // Companion standing near the left-rear door still takes the free front passenger seat (1):
        // the front row fills first.
        assert_eq!(
            choose_nearest_free_seat(&seats, [-110.0, -40.0, 0.0], false),
            Some(1)
        );
        // Companion standing near right-front door takes front-passenger (1).
        assert_eq!(
            choose_nearest_free_seat(&seats, [110.0, 30.0, 0.0], false),
            Some(1)
        );
        // Co-op guest standing near driver door takes empty driver seat (0).
        assert_eq!(
            choose_nearest_free_seat(&seats, [-110.0, 25.0, 0.0], true),
            Some(0)
        );

        // Once the driver seat (0) is occupied, a co-op guest near the driver door takes the
        // front passenger seat (1), not a back seat.
        let mut occupied_driver = seats.clone();
        occupied_driver[0].occupied = true;
        assert_eq!(
            choose_nearest_free_seat(&occupied_driver, [-110.0, 25.0, 0.0], true),
            Some(1)
        );
        // With the front row full, the nearest back seat is taken.
        let mut front_full = occupied_driver.clone();
        front_full[1].occupied = true;
        assert_eq!(
            choose_nearest_free_seat(&front_full, [-110.0, -40.0, 0.0], true),
            Some(2)
        );

        // When every seat is occupied, nobody gets a seat.
        let all_full: Vec<SeatCandidate> = seats
            .iter()
            .map(|s| SeatCandidate { occupied: true, ..*s })
            .collect();
        assert_eq!(choose_nearest_free_seat(&all_full, [0.0, 0.0, 0.0], true), None);
        assert_eq!(choose_nearest_free_seat(&all_full, [0.0, 0.0, 0.0], false), None);
    }

    #[test]
    fn non_human_rule_accepts_human_sized_npcs_and_rejects_mutants_robots_dogs_and_outliers() {
        // Human companion (Boone / Veronica / Cass / Arcade) and Ghoul companion (Raul).
        assert!(classify_seat_eligibility(&human_anatomy()).is_ok());
        let raul = ActorSeatAnatomy {
            race_edid: Some("Ghoul".into()),
            race_height: 0.98,
            ..human_anatomy()
        };
        assert!(classify_seat_eligibility(&raul).is_ok());

        // Super Mutant / Nightkin (Lily): CREA + supermutant skeleton.
        let lily = ActorSeatAnatomy {
            is_creature: true,
            creature_kind: Some("Super Mutant".into()),
            skeleton: r"meshes\creatures\supermutant\skeleton.nif".into(),
            skeleton_height_u: Some(185.0),
            race_height: 1.0,
            actor_scale: 1.25,
            is_child: false,
            race_edid: Some("Nightkin".into()),
        };
        let err_lily = classify_seat_eligibility(&lily).unwrap_err();
        assert!(err_lily.contains("nightkin") || err_lily.contains("super mutant"), "{err_lily}");

        // Robot companion (ED-E): CREA + eyebot skeleton.
        let ede = ActorSeatAnatomy {
            is_creature: true,
            creature_kind: Some("Robot".into()),
            skeleton: r"meshes\creatures\eyebot\skeleton.nif".into(),
            skeleton_height_u: Some(72.0),
            race_height: 1.0,
            actor_scale: 1.0,
            is_child: false,
            race_edid: Some("Eyebot".into()),
        };
        assert!(classify_seat_eligibility(&ede).unwrap_err().contains("robot"));

        // Cyberdog companion (Rex): CREA + dog skeleton.
        let rex = ActorSeatAnatomy {
            is_creature: true,
            creature_kind: Some("Animal".into()),
            skeleton: r"meshes\creatures\dog\skeleton.nif".into(),
            skeleton_height_u: Some(58.0),
            race_height: 1.0,
            actor_scale: 1.0,
            is_child: false,
            race_edid: Some("Cyberdog".into()),
        };
        assert!(classify_seat_eligibility(&rex).unwrap_err().contains("dog"));

        // Modded oversized NPC race or out-of-range skeleton height.
        let giant_npc = ActorSeatAnatomy {
            race_height: 1.35,
            ..human_anatomy()
        };
        assert_eq!(classify_seat_eligibility(&giant_npc), Err("oversized race"));

        let tall_skel = ActorSeatAnatomy {
            skeleton_height_u: Some(190.0),
            ..human_anatomy()
        };
        assert_eq!(
            classify_seat_eligibility(&tall_skel),
            Err("skeleton height out of human range")
        );

        let child_npc = ActorSeatAnatomy {
            is_child: true,
            race_height: 0.78,
            ..human_anatomy()
        };
        assert_eq!(classify_seat_eligibility(&child_npc), Err("child race"));
    }

    #[test]
    fn companions_who_chase_a_vehicle_do_not_end_up_in_one_spot() {
        assert_eq!(chase_lanes(&[(7, [900.0, 0.0, 0.0])], [0.0; 3], Vec3::Y), vec![(7, Vec3::ZERO)], "one alone, as before");
        // Two and three of them, one behind the other or side by side, after a car that drives off
        // north or south, turns off to the east and stops.
        for starts in [
            vec![[0.0, -300.0, 0.0], [0.0, -420.0, 0.0]],
            vec![[60.0, -300.0, 0.0], [-60.0, -300.0, 0.0]],
            vec![[-80.0, -300.0, 0.0], [0.0, -400.0, 0.0], [80.0, -300.0, 0.0]],
        ] {
            for first in [Vec3::Y, Vec3::NEG_Y] {
                let mut all: Vec<(u32, [f32; 3])> = (1..).zip(starts.iter().copied()).collect();
                let mut car = Vec3::ZERO;
                let dt = 1.0 / 60.0;
                for step in 0..1800 {
                    let fwd = if step < 400 { first } else { Vec3::X };
                    if step < 700 {
                        car += fwd * 500.0 * dt;
                    }
                    let lanes = chase_lanes(&all, car.to_array(), fwd);
                    for (id, pos) in &mut all {
                        let lane = lanes.iter().find(|l| l.0 == *id).unwrap().1;
                        let to = (car - fwd * 180.0 + lane).to_array();
                        *pos = step_toward_target(*pos, to, FOLLOWER_SPRINT_SPEED, FOLLOW_STOP_DIST_U, dt, None).0;
                    }
                }
                for (i, a) in all.iter().enumerate() {
                    let behind = car.distance(Vec3::from_array(a.1));
                    assert!(behind < 480.0, "{} keeps up: {behind}", a.0);
                    for b in &all[..i] {
                        let apart = Vec3::from_array(a.1).distance(Vec3::from_array(b.1));
                        assert!(apart > 80.0, "{} and {} stand {apart} apart", a.0, b.0);
                    }
                }
            }
        }
    }

    #[test]
    fn follow_on_foot_teleports_only_when_over_60m_behind_and_out_of_view() {
        let veh_pos = [0.0, 5000.0, 0.0];
        let veh_fwd = [0.0, 1.0, 0.0];
        let cam_pos = [0.0, 4700.0, 150.0];
        let cam_fwd = [0.0, 1.0, 0.0]; // looking north (+Y)

        // 50 m behind (< 60 m), out of view -> sprint (no teleport).
        let at_50m = [0.0, 5000.0 - 50.0 * UNITS_PER_M, 0.0];
        assert_eq!(
            evaluate_follow_on_foot(at_50m, veh_pos, veh_fwd, cam_pos, cam_fwd, OUT_OF_VIEW_HALF_FOV_COS),
            FollowAction::Sprint
        );

        // 75 m ahead (> 60 m), IN view (camera looking directly at follower) -> sprint (no teleport!).
        let ahead_75m = [0.0, 5000.0 + 75.0 * UNITS_PER_M, 0.0];
        assert_eq!(
            evaluate_follow_on_foot(ahead_75m, veh_pos, veh_fwd, cam_pos, cam_fwd, OUT_OF_VIEW_HALF_FOV_COS),
            FollowAction::Sprint
        );

        // 75 m behind (> 60 m), camera turned backward looking directly at follower -> sprint (still in view!).
        let behind_75m = [0.0, 5000.0 - 75.0 * UNITS_PER_M, 0.0];
        assert_eq!(
            evaluate_follow_on_foot(behind_75m, veh_pos, veh_fwd, cam_pos, [0.0, -1.0, 0.0], OUT_OF_VIEW_HALF_FOV_COS),
            FollowAction::Sprint
        );

        // 75 m behind (> 60 m) AND out of view (camera looking forward) -> catch-up teleport behind vehicle!
        let act = evaluate_follow_on_foot(
            behind_75m,
            veh_pos,
            veh_fwd,
            cam_pos,
            cam_fwd,
            OUT_OF_VIEW_HALF_FOV_COS,
        );
        match act {
            FollowAction::CatchupTeleport { target_pos } => {
                assert!((target_pos[0] - 0.0).abs() < 1e-3);
                assert!((target_pos[1] - (5000.0 - CATCHUP_BEHIND_U)).abs() < 1e-3);
            }
            FollowAction::Sprint => panic!("expected catch-up teleport when > 60 m behind and out of view"),
        }
    }

    #[test]
    fn bike_pillion_fallback_places_seat_028m_behind_and_004m_lower() {
        let root_tf = Transform::from_translation(Vec3::new(100.0, 0.0, 200.0))
            .with_scale(Vec3::splat(UNITS_PER_M));
        let rider_bevy = Vec3::new(100.0, 45.0, 200.0);

        // Missing seat_rear -> 0.28 m behind (-X in bike local) and 0.04 m lower (-Y in bike local).
        let fallback = pillion_world_pos_bevy(&root_tf, rider_bevy, None);
        assert!((fallback.x - (100.0 - 0.28 * UNITS_PER_M)).abs() < 1e-3);
        assert!((fallback.y - (45.0 - 0.04 * UNITS_PER_M)).abs() < 1e-3);
        assert!((fallback.z - 200.0).abs() < 1e-3);

        // Explicit seat_rear marker wins over fallback.
        let explicit = Vec3::new(80.0, 42.0, 200.0);
        assert_eq!(pillion_world_pos_bevy(&root_tf, rider_bevy, Some(explicit)), explicit);
    }

    #[test]
    fn only_the_confirmed_remote_driver_can_report_lamps() {
        let mut host = VehiclePassengersState::default();
        host.set_coop_role::<true>(true, true, 0);
        host.driver_slots.insert(7, 1);
        host.seats.insert((7, 0), VehicleOccupant::Player(3));
        host.seats.insert((7, 1), VehicleOccupant::Player(2));
        assert!(host.remote_driver(7, 2));
        assert!(!host.remote_driver(7, 3));
        assert!(!host.remote_driver(8, 2));
        assert!(!host.remote_driver(7, 0));
        host.set_coop_role::<true>(true, false, 2);
        assert!(!host.remote_driver(7, 2));
        host.set_coop_role::<true>(true, true, 0);
        assert!(host.seats.is_empty());
    }

    #[test]
    fn only_a_live_guest_at_the_bars_can_carry_the_host() {
        let mut host = VehiclePassengersState::default();
        host.set_coop_role::<true>(true, true, 0);
        host.driver_slots.insert(7, 0);
        host.set_peer_refs(HashMap::from([(2, 42)]));
        host.put_in_seat((7, 0), VehicleOccupant::Player(2));
        assert!(!host.pillion_driver(7, 42));
        host.set_peers_here(BTreeSet::from([2]));
        assert!(host.pillion_driver(7, 42));
        assert!(!host.pillion_driver(7, 43));
        host.put_in_seat((7, 1), VehicleOccupant::Npc(44));
        assert!(!host.pillion_driver(7, 42));
        let seat = |index, role, actor| LiveSeatInfo {
            index, role, occupant: Some(actor), seat_world_game: [0.0; 3],
            door_world_game: [0.0; 3], exit_offset: [0.0; 3], facing: None, grips: None,
        };
        let bike = LiveVehicleInfo {
            vehicle_id: 7, kind: LiveVehicleRef::Bike(Entity::PLACEHOLDER), label: String::new(),
            half_extents: Vec3::ONE, pos_game: [0.0; 3], rot_game: Quat::IDENTITY.to_array(),
            frame: Quat::IDENTITY, fwd_game: Vec3::Y, up_game: Vec3::Z, heading: 0.0,
            speed_kmh: 0.0, velocity: [0.0; 3], motions: Default::default(),
            exits: Default::default(), moves: Default::default(),
            seats: vec![seat(0, SeatRole::Driver, 42), seat(1, SeatRole::Passenger, PLAYER_REF)],
        };
        rebuild_authoritative_seat_table(&mut host, &[bike]);
        assert_eq!(host.seats[&(7, 1)], VehicleOccupant::Player(0));
        assert!(host.pillion_driver(7, 42));
        host.set_peers_here(BTreeSet::new());
        assert!(!host.pillion_driver(7, 42));
        assert!(host.pillion_in_transit(7, 42));
        assert!(!host.pillion_in_transit(7, 43));
        host.set_peers_here(BTreeSet::from([2]));
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 2);
        let mut packet = PlayerState::at(Place::Exterior(1), [0.0; 3], 0.0);
        packet.set_vehicle_seats(&host.wire_seat_entries());
        guest.guest_apply_host_seats(packet.vehicle_seats());
        assert_eq!(guest.seat_assignments(), host.seat_assignments());
        host.seats.remove(&(7, 1));
        guest.guest_apply_host_seats(&host.wire_seat_entries());
        assert!(!guest.has_a_seat(0));
        assert!(guest.has_a_seat(2));
        host.forget_rider(2, [42, 43]);
        assert!(!host.pillion_driver(7, 42));
    }

    fn passenger_vehicle(kind: LiveVehicleRef) -> LiveVehicleInfo {
        let seat = |index, role, occupant| LiveSeatInfo {
            index, role, occupant, seat_world_game: [0.; 3], door_world_game: [0.; 3],
            exit_offset: [0.; 3], facing: None, grips: None,
        };
        LiveVehicleInfo {
            vehicle_id: 7, kind, label: String::new(), half_extents: Vec3::ONE,
            pos_game: [0.; 3], rot_game: Quat::IDENTITY.to_array(), frame: Quat::IDENTITY,
            fwd_game: Vec3::Y, up_game: Vec3::Z, heading: 0., speed_kmh: 0., velocity: [0.; 3],
            motions: Default::default(), moves: Default::default(), exits: Default::default(),
            seats: vec![seat(0, SeatRole::Driver, Some(PLAYER_REF)), seat(1, SeatRole::Passenger, None)],
        }
    }

    /// Two back seats behind one opening are taken in turn, and only a car with a drawn way
    /// into a back seat is boarded by rows.
    #[test]
    fn a_shared_back_door_is_held_for_one_companion_at_a_time() {
        let mut car = passenger_vehicle(LiveVehicleRef::Car(HandleToken::new(1).unwrap()));
        for index in [2, 3] {
            let exit_offset = [-90., -50., 0.];
            car.seats.push(LiveSeatInfo { index, occupant: None, exit_offset, ..car.seats[1].clone() });
        }
        car.seats[1].exit_offset = [90., 0., 0.];
        let held = |car: &LiveVehicleInfo| {
            let mut reserved = BTreeSet::new();
            reserve_entry(car, 2, &mut reserved);
            reserved.into_iter().map(|(_, seat)| seat).collect::<Vec<_>>()
        };
        assert_eq!(held(&car), [2]);
        assert!(entry_clear(&car, 2, None) && !entry_clear(&car, 4, None));
        let way = nvf_play::codemod_p2a::fnv_codemod::phase2d::SeatMotion { duration: 1.0, keys: Vec::new() };
        car.motions = std::sync::Arc::new(BTreeMap::from([((2, true), std::sync::Arc::new(way))]));
        assert!(row_entry(&car));
        assert_eq!(held(&car), [2, 3]);
    }

    /// A way in whose door hits something solid is not taken. One its mod holds shut is waited for.
    #[test]
    fn a_door_that_hardly_opens_is_no_way_in_and_one_held_shut_is_waited_for() {
        use nvf_play::codemod_p2a::fnv_codemod::phase2d::{SeatKey, SeatMotion};
        let mut car = passenger_vehicle(LiveVehicleRef::Car(HandleToken::new(1).unwrap()));
        assert!(entry_clear(&car, 1, None) && !car.door_held_shut(1));
        let way = |door: &[f32]| Arc::new(SeatMotion {
            duration: 2.0,
            keys: door.iter().enumerate().map(|(i, &open)| SeatKey {
                part: SeatPart::Door, time: 0.3 * i as f32, anchor: SeatAnchor::Vehicle,
                pos: [open, 0.0, 0.0], lift: 0.0,
            }).collect(),
        });
        // (the door's keys, a way in, held shut)
        let cases: [(&[f32], bool, bool); 6] = [
            (&[], true, false),
            (&[0.0], true, true),
            (&[0.0, 0.041, 0.0], false, false),
            (&[0.0, 0.49], false, false),
            (&[0.0, 0.5], true, false),
            (&[0.0, 0.98, 0.0], true, false),
        ];
        for (door, clear, shut) in cases {
            // The way out opens wide: only the way in counts.
            car.motions = Arc::new(BTreeMap::from([((1, true), way(door)), ((1, false), way(&[1.0]))]));
            assert_eq!((entry_clear(&car, 1, None), car.door_held_shut(1)), (clear, shut), "{door:?}");
        }
    }

    #[test]
    fn who_was_left_on_foot_by_a_full_vehicle_gets_the_seat_that_comes_free() {
        for kind in [LiveVehicleRef::Bike(Entity::PLACEHOLDER), LiveVehicleRef::Car(HandleToken::new(1).unwrap())] {
            let mut v = passenger_vehicle(kind);
            let on_foot = |full| CompanionStage::FollowOnFoot { vehicle_id: 7, pos: [0.; 3], heading: 0., full };
            let none = BTreeSet::new();
            assert!(seat_came_free(&on_foot(true), &v, &none));
            // Not one who cannot sit, nor into a seat taken or promised, nor while it drives.
            assert!(!seat_came_free(&on_foot(false), &v, &none));
            assert!(!seat_came_free(&on_foot(true), &v, &BTreeSet::from([(7, 1)])));
            assert!(!seat_came_free(&approaching(1).stage, &v, &none));
            v.speed_kmh = 20.;
            assert!(!seat_came_free(&on_foot(true), &v, &none));
        }
    }

    fn approaching(index: usize) -> TrackedCompanion {
        TrackedCompanion {
            name: String::new(),
            stage: CompanionStage::Approaching {
                vehicle_id: 7, seat_index: index, pos: [0.; 3], heading: 0., waited: 1.,
            },
        }
    }

    #[test]
    fn a_guest_taking_a_reserved_seat_releases_only_that_approach() {
        for kind in [LiveVehicleRef::Bike(Entity::PLACEHOLDER), LiveVehicleRef::Car(HandleToken::new(1).unwrap())] {
            let mut v = passenger_vehicle(kind);
            let mut state = VehiclePassengersState::default();
            state.companions.insert(41, approaching(1));
            if matches!(kind, LiveVehicleRef::Car(_)) {
                let mut spare = v.seats[1].clone();
                spare.index = 2;
                v.seats.push(spare);
                state.companions.insert(42, approaching(2));
            }
            v.seats[1].occupant = Some(99);
            let mut released = Vec::new();
            state.reconcile_companions(std::slice::from_ref(&v), |id| released.push(id));
            assert_eq!(released, [41]);
            assert!(!state.companions.contains_key(&41));
            assert_eq!(state.companions.contains_key(&42), v.seats.len() == 3);
            assert!(state.ejected.is_empty(), "free to choose again");
            state.set_peer_refs(HashMap::from([(2, 99)]));
            rebuild_authoritative_seat_table(&mut state, &[v]);
            assert_eq!(state.seats[&(7, 1)], VehicleOccupant::Player(2));
        }
    }

    #[test]
    fn a_live_seat_in_another_vehicle_wins_over_an_approach() {
        let bike = passenger_vehicle(LiveVehicleRef::Bike(Entity::PLACEHOLDER));
        let mut car = passenger_vehicle(LiveVehicleRef::Car(HandleToken::new(1).unwrap()));
        car.vehicle_id = 8;
        car.seats[0].occupant = None;
        car.seats[1].occupant = Some(41);
        let vehicles = [bike, car];
        let mut state = VehiclePassengersState::default();
        state.companions.insert(41, approaching(1));
        let mut released = Vec::new();
        state.reconcile_companions(&vehicles, |id| released.push(id));
        assert_eq!(released, [41]);
        assert!(state.companions.is_empty() && state.ejected.is_empty());
        assert!(seated_elsewhere(&vehicles, 41, 7));
        assert!(!seated_elsewhere(&vehicles, 41, 8));
        rebuild_authoritative_seat_table(&mut state, &vehicles);
        assert_eq!(state.npc_seats(), [((8, 1), 41)]);
    }

    #[test]
    fn a_mod_dismount_ends_the_hold_even_while_the_driver_stays() {
        let mut v = passenger_vehicle(LiveVehicleRef::Car(HandleToken::new(1).unwrap()));
        let mut state = VehiclePassengersState::default();
        state.companions.insert(41, approaching(1));
        v.seats[1].occupant = Some(41);
        state.reconcile_companions(std::slice::from_ref(&v), |_| panic!("still aboard"));
        assert!(matches!(state.companions[&41].stage, CompanionStage::Seated { seat_index: 1, .. }));
        v.seats[1].occupant = None;
        state.reconcile_companions(&[v], |id| assert_eq!(id, 41));
        assert!(state.companions.is_empty());
        assert_eq!(state.ejected.get(&41), Some(&7));
    }

    #[test]
    fn a_passenger_is_not_the_driver_and_a_distant_cell_is_not_the_door() {
        use fnv_nav::Space;
        let mut v = passenger_vehicle(LiveVehicleRef::Car(HandleToken::new(1).unwrap()));
        v.seats[0].role = SeatRole::Passenger;
        v.seats[1].role = SeatRole::Driver;
        assert_eq!(companion_driver(&v), None);
        v.seats[1].occupant = Some(99);
        assert_eq!(companion_driver(&v), Some(99));
        assert!(!can_approach(7, Some(Space::Interior(8)), 7));
        assert!(!can_approach(7, None, 8));
        assert!(can_approach(7, Some(Space::World(7)), 8));
    }

    #[test]
    fn an_exit_cannot_hold_a_walker_after_removal_death_or_reseating() {
        let mut out = SteppingOut { vehicle_id: 7, feet: [0.; 3], heading: 0., left: 2. };
        let live = [passenger_vehicle(LiveVehicleRef::Car(HandleToken::new(1).unwrap()))];
        assert!(!out.finished(0.1, false, false, &live));
        assert!(out.finished(0.1, false, false, &[]));
        assert!(out.finished(0.1, true, false, &live));
        assert!(out.finished(0.1, false, true, &live));
        assert!(out.finished(2., false, false, &live));
    }

    #[test]
    fn joining_or_loading_forgets_the_old_walk_and_exit_without_erasing_the_host_grant() {
        for guest in [false, true] {
            let mut state = VehiclePassengersState::default();
            state.begin_companion_frame(Some(1), false, |_| unreachable!());
            state.companions.insert(41, approaching(1));
            state.stepping_out.insert(42, SteppingOut { vehicle_id: 7, feet: [10.; 3], heading: 0., left: 2. });
            state.put_in_seat((7, 1), VehicleOccupant::Npc(43));
            state.begin_companion_frame(Some(1), false, |_| panic!("same world"));
            let mut released = Vec::new();
            state.begin_companion_frame(Some(if guest { 1 } else { 2 }), guest, |id| released.push(id));
            assert_eq!(released, [41, 42]);
            assert!(state.companions.is_empty() && state.stepping_out.is_empty());
            assert_eq!(state.seats.contains_key(&(7, 1)), guest);
        }
    }

    #[test]
    fn a_companion_walks_round_the_car_to_its_door() {
        let turn = Quat::from_rotation_z(0.7);
        let origin = Vec3::new(900.0, -400.0, 50.0);
        let car = LiveVehicleInfo {
            vehicle_id: 7, kind: LiveVehicleRef::Bike(Entity::PLACEHOLDER), label: String::new(),
            half_extents: Vec3::new(60.0, 160.0, 50.0), pos_game: origin.to_array(), rot_game: turn.to_array(),
            frame: turn, fwd_game: turn * Vec3::Y, up_game: Vec3::Z, heading: 0.0,
            speed_kmh: 0.0, velocity: [0.0; 3], motions: Default::default(),
            exits: Default::default(), moves: Default::default(), seats: Vec::new(),
        };
        let world = |x: f32, y: f32| (origin + turn * Vec3::new(x, y, 0.0)).to_array();
        // The nearer door is closer to the side than a walker stops short.
        for (side, out) in [(-1.0, 110.0), (1.0, 110.0), (-1.0, 70.0), (1.0, 70.0)] {
            let door = world(side * out, 0.0);
            for start in [(200.0, 0.0), (90.0, -120.0), (0.0, 300.0), (-140.0, 60.0), (30.0, -260.0)] {
                let mut at = world(start.0 * -side, start.1);
                for _ in 0..400 {
                    (at, ..) = step_toward_target(at, car.way_round(at, door), 200.0, 20.0, 0.016, None);
                    let p = turn.inverse() * (Vec3::from_array(at) - origin);
                    assert!(p.x.abs() > 60.0 || p.y.abs() > 160.0, "through the car at {p} from {start:?}");
                }
                assert!(Vec3::from_array(at).distance(Vec3::from_array(door)) < STEP_IN_REACH, "{start:?}");
            }
        }
        // A way in at the front.
        for start in [(200.0, 0.0), (0.0, -300.0), (-90.0, 60.0), (20.0, 330.0)] {
            let (door, mut at) = (world(20.0, 200.0), world(start.0, start.1));
            for _ in 0..500 {
                (at, ..) = step_toward_target(at, car.way_round(at, door), 200.0, 20.0, 0.016, None);
                let p = turn.inverse() * (Vec3::from_array(at) - origin);
                assert!(p.x.abs() > 59.9 || p.y.abs() > 159.9, "through the car at {p} from {start:?}");
            }
            assert!(Vec3::from_array(at).distance(Vec3::from_array(door)) < STEP_IN_REACH, "{start:?}");
        }
    }

    /// The feet stay where they stood at first, so a companion walks to where the mod has the hips first.
    #[test]
    fn a_companion_gets_in_from_where_the_way_in_starts() {
        use nvf_play::codemod_p2a::fnv_codemod::phase2d::{SeatKey, SeatMotion};
        let origin = Vec3::new(900.0, -400.0, 50.0);
        let key = |time, anchor, pos| SeatKey { part: SeatPart::Hips, time, anchor, pos, lift: 0.0 };
        let vehicle = |kind, keys| LiveVehicleInfo {
            vehicle_id: 7, kind, label: String::new(),
            half_extents: Vec3::new(60.0, 160.0, 50.0), pos_game: origin.to_array(), rot_game: Quat::IDENTITY.to_array(),
            frame: Quat::IDENTITY, fwd_game: Vec3::Y, up_game: Vec3::Z, heading: 0.0, speed_kmh: 0.0, velocity: [0.0; 3],
            motions: Arc::new(BTreeMap::from([((0, true), Arc::new(SeatMotion { duration: 2.0, keys }))])),
            exits: Default::default(), moves: Default::default(),
            seats: vec![LiveSeatInfo {
                index: 0, role: SeatRole::Passenger, occupant: None, seat_world_game: origin.to_array(),
                door_world_game: [990.0, -400.0, 50.0], exit_offset: [0.0; 3], facing: None, grips: None,
            }],
        };
        let car = LiveVehicleRef::Car(HandleToken::new(1).unwrap());
        let from = [700.0, -300.0, 52.0];
        let beside = vehicle(car, vec![key(1.0, SeatAnchor::Vehicle, [20.0, 0.0, 40.0]), key(0.3, SeatAnchor::Vehicle, [85.0, 30.0, 60.0])]);
        assert_eq!(beside.boards_from(0, from), [985.0, -370.0, 52.0]);
        // Hips that are first told inside the car, or from where the body stands: the door.
        for keys in [vec![key(1.0, SeatAnchor::Vehicle, [20.0, 0.0, 40.0])], vec![key(0.3, SeatAnchor::Standing, [0.0; 3])], Vec::new()] {
            assert_eq!(vehicle(car, keys).boards_from(0, from), [990.0, -400.0, 50.0]);
        }
        // A bike is mounted from the side they come from.
        let bike = vehicle(LiveVehicleRef::Bike(Entity::PLACEHOLDER), vec![key(0.3, SeatAnchor::Vehicle, [-85.0, 0.0, 60.0])]);
        assert_eq!(bike.boards_from(0, from)[0], 815.0);
        assert_eq!(bike.boards_from(0, [1100.0, -300.0, 52.0])[0], 985.0);
    }

    #[test]
    fn coop_seat_state_round_trips_from_host_to_late_joiner() {
        let mut host = VehiclePassengersState::default();
        host.set_coop_role::<true>(true, true, 0);
        let truck_id = vehicle_id_for("truck", 0);
        let moto_id = vehicle_id_for("moto", 0);
        host.seats.insert((truck_id, 0), VehicleOccupant::Player(0));
        host.seats.insert((truck_id, 1), VehicleOccupant::Npc(0x0010_C1DB));
        host.seats.insert((truck_id, 2), VehicleOccupant::Player(1));
        host.seats.insert((moto_id, 1), VehicleOccupant::Player(2));

        let wire = host.wire_seat_entries();
        assert_eq!(wire.len(), 4);

        let mut ps = PlayerState::at(Place::Exterior(0x000D_A726), [10.0, 20.0, 30.0], 1.2);
        ps.set_vehicle_seats(&wire);
        // The wire round trip of PlayerState is nvf-coop's own test; here the state as sent.
        let decoded = ps;

        // Late joiner starts empty and receives the exact host seat state on its first host packet.
        let mut late_joiner = VehiclePassengersState::default();
        late_joiner.set_coop_role::<true>(true, false, 3);
        late_joiner.guest_apply_host_seats(decoded.vehicle_seats());
        assert_eq!(late_joiner.seat_assignments(), host.seat_assignments());
    }

    #[test]
    fn three_crossings_keep_the_first_cars_late_seat_destination() {
        let mut guest = VehiclePassengersState::default();
        for id in 7..10 {
            guest.remember_placement(id, id + 10, [0.; 3], Quat::IDENTITY.to_array());
            guest.age_placements(0.1);
        }
        assert_eq!(guest.placed.remove(&7).unwrap().world, 17);
        assert!(!guest.placed.contains_key(&7));
        assert_eq!(guest.placed.len(), 2);
        guest.age_placements(PLACED_KEPT);
        assert!(guest.placed.is_empty());
    }

    #[test]
    fn boarding_at_the_destination_does_not_replay_the_crossing() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        guest.remember_placement(7, 2, [0.; 3], Quat::IDENTITY.to_array());
        guest.age_placements(0.2);
        guest.enter_requested(7);
        guest.put_in_seat((7, 1), VehicleOccupant::Player(3));
        assert!(!guest.placed.contains_key(&7));
        guest.remember_placement(7, 1, [0.; 3], Quat::IDENTITY.to_array());
        assert_eq!(guest.placed[&7].world, 1);
    }

    #[test]
    fn a_refused_lean_and_release_are_refreshed_in_drive_slots() {
        let mut guest = VehiclePassengersState::default();
        for shift in [-95, 0] {
            let expected = SeatWireMsg::RiderWeight { vehicle_id: 7, shift };
            guest.sent_weight.1 += WEIGHT_INTERVAL;
            assert_eq!(guest.weight_message(7, shift), Some(expected)); // refused
            guest.sent_weight.1 += WEIGHT_INTERVAL;
            assert_eq!(guest.weight_message(7, shift), None, "ordinary drive slot");
            guest.sent_weight.1 += WEIGHT_REFRESH - WEIGHT_INTERVAL;
            assert_eq!(guest.weight_message(7, shift), Some(expected));
        }
    }

    #[test]
    fn disabling_before_the_grant_refuses_it_until_a_new_enter() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        guest.enter_requested(7);
        guest.set_coop_role::<true>(false, false, 3);
        let mut host = VehiclePassengersState::default();
        host.put_in_seat((7, 1), VehicleOccupant::Player(3));
        let grant = host.wire_seat_entries();
        guest.decline_disabled_seat(&grant);
        assert_eq!(guest.travel_leave_due(0.0), Some(7));
        guest.decline_disabled_seat(&grant);
        assert_eq!(guest.travel_leave_due(LEAVE_RETRY), Some(7));
        guest.set_coop_role::<true>(true, false, 3);
        guest.guest_apply_host_seats(&grant);
        assert!(!guest.has_a_seat(3));
        guest.enter_requested(7);
        guest.guest_apply_host_seats(&grant);
        assert!(guest.has_a_seat(3));
    }

    #[test]
    fn turning_off_the_last_mod_leaves_the_hosts_seat() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        guest.guest_local_seat = Some((7, 1));
        let mut t = Tables::default();
        (t.on, t.me) = (true, Some(3));
        guest.set_coop_role::<true>(false, false, 3);
        assert!(guest.release_guest_seat(Some(&mut t)));
        assert!(!guest.release_guest_seat(Some(&mut t)));
        assert_eq!(t.actions_out, vec![(0, game::VEHICLE_SEATS, SeatWireMsg::Leave { vehicle_id: 7 }.encode())]);
        let mut host = VehiclePassengersState::default();
        host.put_in_seat((7, 1), VehicleOccupant::Player(3));
        guest.set_coop_role::<true>(true, false, 3);
        guest.guest_apply_host_seats(&host.wire_seat_entries());
        assert!(!guest.has_a_seat(3));
    }

    #[test]
    fn summoned_guest_forgets_only_the_old_local_attachment() {
        let mut g = VehiclePassengersState::default();
        let mut t = Tables::default();
        let pos = [0.; 3];
        let rot = Quat::IDENTITY.to_array();
        let pose = |peer| SeatWireMsg::Attachment {
            space: 3, actor: 55, peer: Some(peer), pos, rot, sit: true, active: true,
        }.encode();
        for id in [1, 2] {
            t.actions_in.push((0, 0, game::VEHICLE_SEATS, pose(id)));
        }
        let binding = SeatBinding {
            space: 3, actor: 55, peer: Some(1),
            socket: Some(RigSeat { owner: "ride".into(), bone: None, offset: pos, turn: rot }),
        }.encode();
        t.actions_in.push((0, 0, game::VEHICLE_SEATS, binding));
        g.remote_attachments.entry(PLAYER_REF).or_default();
        g.remote_attachments.entry(55).or_default();
        g.held_attachment = Some((pos, rot));
        let mut seat = PlayerSeat { attached: true, seated: true, hold: Some(pos), ..default() };
        g.summoned(1, Some(&mut t), &mut seat);
        assert!(seat.hold.is_none() && !seat.attached && !seat.seated);
        assert!(g.held_attachment.is_none() && !g.remote_attachments.contains_key(&PLAYER_REF));
        assert!(g.remote_attachments.contains_key(&55));
        assert_eq!(t.take_actions(game::VEHICLE_SEATS), vec![(0, 0, pose(2))]);
    }

    #[test]
    fn a_refused_travel_leave_retries_only_for_the_old_seat() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        let mut host = VehiclePassengersState::default();
        host.put_in_seat((7, 1), VehicleOccupant::Player(3));
        let old = host.wire_seat_entries();
        guest.guest_apply_host_seats(&old);
        assert_eq!(guest.travel_out([0.; 3], |_| None), Some(7));
        assert_eq!(guest.travel_leave_due(0.0), Some(7)); // refused
        guest.guest_apply_host_seats(&old);
        assert_eq!(guest.travel_leave_due(0.1), None);
        guest.guest_no_host_snapshot();
        assert_eq!(guest.travel_leave_due(LEAVE_RETRY), Some(7));
        guest.guest_apply_host_seats(&[]);
        assert_eq!(guest.travel_leave_due(LEAVE_RETRY), None);

        guest.guest_apply_host_seats(&old);
        assert_eq!(guest.travel_out([0.; 3], |_| None), Some(7));
        host.seats.clear();
        host.put_in_seat((7, 0), VehicleOccupant::Player(3));
        guest.guest_apply_host_seats(&host.wire_seat_entries());
        assert!(guest.has_a_seat(3));
        assert_eq!(guest.travel_leave_due(LEAVE_RETRY), None);

        assert_eq!(guest.travel_out([0.; 3], |_| None), Some(7));
        guest.enter_requested(7);
        assert_eq!(guest.travel_leave_due(LEAVE_RETRY), None);
        guest.guest_apply_host_seats(&old);
        assert_eq!(guest.travel_out([0.; 3], |_| None), Some(7));
        guest.set_coop_role::<true>(false, false, 0);
        assert_eq!(guest.travel_leave_due(LEAVE_RETRY), None);
    }

    #[test]
    fn a_guest_who_travels_stays_out_until_the_host_has_them_out() {
        let table = |mine: Option<u8>| {
            let mut host = VehiclePassengersState::default();
            host.set_coop_role::<true>(true, true, 0);
            // The other seat is somebody else's.
            host.seats.insert((7, 2), VehicleOccupant::Player(1));
            if let Some(seat) = mine {
                host.seats.insert((7, usize::from(seat)), VehicleOccupant::Player(3));
            }
            host.wire_seat_entries()
        };
        let at = |_: u32| Some([100.0, 0.0, 0.0]);
        let far = [90_000.0, 0.0, 0.0];
        // Driving, and beside the driver.
        for seat in [0u8, 1] {
            let mine = (7, usize::from(seat));
            let mut guest = VehiclePassengersState::default();
            guest.set_coop_role::<true>(true, false, 3);
            guest.guest_apply_host_seats(&table(None));
            assert_eq!(guest.travel_out(far, at), None, "on foot");
            guest.guest_apply_host_seats(&table(Some(seat)));
            guest.guest_local_seat = Some(mine);
            assert_eq!(guest.travel_out([150.0, 0.0, 0.0], at), None, "put down at the car");
            assert!(guest.seats.contains_key(&mine));

            assert_eq!(guest.travel_out(far, at), Some(7));
            assert_eq!(guest.guest_local_seat, None);
            for _ in 0..3 {
                // Sent before the host heard of it.
                guest.guest_apply_host_seats(&table(Some(seat)));
                assert!(!guest.seats.contains_key(&mine), "seat {seat}: back in the car");
                assert_eq!(guest.seats.get(&(7, 2)), Some(&VehicleOccupant::Player(1)));
            }
            guest.guest_apply_host_seats(&table(None));
            guest.guest_apply_host_seats(&table(Some(seat)));
            assert!(guest.seats.contains_key(&mine), "seat {seat}: got in again");
        }
    }

    #[test]
    fn a_guest_keeps_their_seat_while_the_host_is_away() {
        let table = |seats: &[(usize, u8)]| {
            let mut host = VehiclePassengersState::default();
            host.set_coop_role::<true>(true, true, 0);
            for &(seat, peer) in seats {
                host.seats.insert((7, seat), VehicleOccupant::Player(peer));
            }
            host.wire_seat_entries()
        };
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        guest.guest_apply_host_seats(&table(&[(0, 0), (1, 3)]));
        guest.guest_apply_away_host_seats(&table(&[(0, 0), (1, 3)]), &[]);
        assert_eq!(guest.seats.get(&(7, 1)), Some(&VehicleOccupant::Player(3)));
        assert_eq!(guest.seats.len(), 2, "the driver is still beside them");
        // The host heard them get out.
        guest.guest_apply_away_host_seats(&table(&[(0, 0)]), &[7]);
        assert_eq!(guest.seats.get(&(7, 0)), Some(&VehicleOccupant::Player(0)));
        assert_eq!(guest.seats.len(), 1);
        guest.guest_apply_away_host_seats(&table(&[(0, 0)]), &[8]);
        assert!(guest.seats.is_empty());
    }

    #[test]
    fn a_seated_body_is_drawn_on_its_seat_on_the_other_screen() {
        use crate::rider_pose::{locals_to_lay, pose_to_send};
        let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        // skeleton.nif: the body's offset is on Bip01; pelvis and spine are siblings.
        let rest: Vec<(&str, Transform)> = (0..25u8).map(|i| {
            let name = nvf_coop::net::pose_bone_name(i).unwrap();
            (name, match name {
                "Bip01" => Transform { translation: Vec3::new(0.0, 0.657, 67.771), rotation: quarter, scale: Vec3::ONE },
                "Bip01 Spine" => Transform::from_xyz(1.608, 0.0, 6.193),
                _ => Transform::IDENTITY,
            })
        }).collect();
        let at = |pose: &[Transform], name: &str| {
            let get = |n: &str| pose[rest.iter().position(|(m, _)| *m == n).unwrap()];
            get("Bip01").mul_transform(get("Bip01 NonAccum")).mul_transform(get(name))
        };
        // The other screen's animation: Bip01 held at identity, the body on NonAccum.
        let animated = |z: f32| -> Vec<Transform> {
            rest.iter().map(|(n, t)| match *n {
                "Bip01" => Transform::IDENTITY,
                "Bip01 NonAccum" => Transform { translation: Vec3::new(0.0, -0.296, z), rotation: quarter, scale: Vec3::ONE },
                _ => *t,
            }).collect()
        };
        // (mount, posed by a mod, seat, frame)
        for (mount, posed, seat, frame) in [
            ("horse", true, Vec3::new(0.0, 6.0, 1.0), Quat::IDENTITY),
            ("bike", false, Vec3::new(40.0, -20.0, 55.0), Quat::from_rotation_x(0.2)),
            ("car", false, Vec3::new(-30.0, 10.0, 35.0), Quat::from_rotation_z(0.7)),
            ("tank", false, Vec3::new(0.0, 70.0, 120.0), Quat::from_rotation_z(-2.0) * Quat::from_rotation_y(0.1)),
        ] {
            let (pelvis, spine, want) = if posed {
                let mut sent: Vec<Transform> = rest.iter().map(|(_, t)| *t).collect();
                let up = rest.iter().find(|(n, _)| *n == "Bip01").unwrap().1;
                let carrier = rest.iter().position(|(n, _)| *n == "Bip01 NonAccum").unwrap();
                sent[carrier].translation = up.rotation.inverse() * (seat - up.translation);
                let pose = pose_to_send(
                    rest.iter().zip(&sent).map(|((n, _), t)| (*n, *t)),
                    |n| rest.iter().find(|(m, _)| *m == n).map(|(_, t)| *t),
                ).unwrap();
                let mut drawn = animated(66.33);
                let current = drawn.clone();
                for (i, t) in locals_to_lay(&pose, rest.iter().enumerate().map(|(i, (n, t))| (i as u32, *n, *t)), |i| Some(current[i as usize])) {
                    drawn[i as usize] = t;
                }
                let (got, host) = (at(&drawn, "Bip01 Pelvis"), at(&sent, "Bip01 Pelvis"));
                assert!(got.rotation.angle_between(host.rotation) < 0.01, "{mount}: turned from the seat");
                (got.translation, at(&drawn, "Bip01 Spine").translation, seat)
            } else {
                let body = animated(36.0);
                let (hip, back) = (at(&body, "Bip01 Pelvis").translation, at(&body, "Bip01 Spine").translation);
                let mut root = Transform::IDENTITY;
                align_seated_root(&mut root, hip, seat, frame);
                (root.transform_point(hip), root.transform_point(back), crate::player_body::ride::seated_pelvis(seat, frame))
            };
            assert!(pelvis.distance(want) < 0.2, "{mount}: pelvis {pelvis:?}, seat {want:?}");
            let spine_want = want + frame * (quarter * Vec3::new(1.608, 0.0, 6.193));
            assert!(spine.distance(spine_want) < 0.2, "{mount}: spine {spine:?}, wanted {spine_want:?}");
        }
    }
}
