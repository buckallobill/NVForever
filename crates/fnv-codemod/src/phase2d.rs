//! Code-mod API 0.2 Phase 2D domain types, validation, and host-bridge traits:
//! unified rigid-body `vehicles` (`vehicles.control`).

use crate::modifiers::OwnerScope;
use crate::owned_handles::HandleToken;
use crate::phase2a::{validate_asset_path, validate_finite, validate_vec3};
use crate::ScopeEvent;

/// Dedicated synthetic FormID range for persistent vehicle trunk containers
/// (strictly below `CODEMOD_RUNTIME_FORM_BASE = 0xFE7F_8000` and above
/// `VEHICLE_PHYS_ID_BASE = 0xFE7F_6000..0xFE7F_7000`).
pub const CODEMOD_VEHICLE_TRUNK_FORM_BASE: u32 = 0xFE7F_7000;
pub const CODEMOD_VEHICLE_TRUNK_FORM_END: u32 = 0xFE7F_8000;

pub const MAX_SOLID_RIGS: usize = 8;
pub const MAX_RIG_SHAPES: usize = 16;

#[derive(Clone, Debug, PartialEq)]
pub struct RigColliders {
    pub shapes: Vec<RigShape>,
    pub ignore: Vec<u32>,
    pub actors: bool,
    pub world: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigShape {
    pub bone: Option<String>,
    pub offset: [f32; 3],
    pub rot: [f32; 4],
    pub geometry: RigGeometry,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RigGeometry {
    Sphere(f32),
    Capsule(f32, f32),
    Box([f32; 3]),
}

pub const MAX_VEHICLES_PER_MOD: usize = 16;
pub const MAX_VEHICLE_DEFS_PER_MOD: usize = 32;
pub const MAX_VEHICLE_WHEELS: usize = 8;
pub const MAX_VEHICLE_SEATS: usize = 8;
pub const MAX_VEHICLE_KEY_BYTES: usize = 128;
pub const MAX_VEHICLE_NAME_BYTES: usize = 128;
pub const MAX_PART_NAME_BYTES: usize = 128;
pub const MAX_VEHICLE_FORCE_N: f32 = 1_000_000.0;
pub const MAX_VEHICLE_TORQUE_NM: f32 = 500_000.0;
pub const MAX_TRUNK_CAPACITY: f32 = 100_000.0;
pub const MAX_AI_WAYPOINTS: usize = 64;
pub const MAX_AI_SPEED_KMH: f32 = 400.0;
pub const MAX_AI_ARRIVAL_RADIUS: f32 = 10_000.0;
pub const MAX_VEHICLE_JOINTS_PER_MOD: usize = 32;
pub const MAX_JOINT_REST_LENGTH: f32 = 20_000.0;
pub const MAX_JOINT_BREAK_FORCE: f32 = 10_000_000.0;
pub const MAX_WINCH_SPEED: f32 = 5_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DriveKind {
    Wheeled,
    Tracked,
    Bike,
    HoverBoat,
    VtolAircraft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SeatRole {
    Driver,
    Passenger,
    Gunner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WheelSpec {
    pub mount: [f32; 3],
    pub radius: f32,
    pub travel: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub steerable: bool,
    pub driven: bool,
    pub max_steer_rad: f32,
    pub grip: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatSpec {
    pub role: SeatRole,
    pub local_pos: [f32; 3],
    pub exit_offset: [f32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleTuning {
    pub engine_force: f32,
    pub brake_force: f32,
    pub max_speed_units: f32,
    pub anti_roll: f32,
    pub bike_lean_max_rad: f32,
    pub hover_height: f32,
    pub buoyancy_strength: f32,
    pub vtol_lift_force: f32,
    pub vtol_torque: f32,
    pub linear_drag: f32,
    pub angular_drag: f32,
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
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleSpec {
    pub vehicle_key: String,
    pub name: String,
    pub asset: String,
    pub drive_kind: DriveKind,
    pub mass: f32,
    pub half_extents: [f32; 3],
    pub com_offset: [f32; 3],
    pub wheels: Vec<WheelSpec>,
    pub seats: Vec<SeatSpec>,
    pub trunk_capacity: Option<f32>,
    pub tuning: Option<VehicleTuning>,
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

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelState {
    pub surface: &'static str,
    pub grounded: bool,
    pub slip: f32,
    pub travel: f32,
    pub contact_pos: [f32; 3],
    pub spin_rad: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleState {
    pub surface: &'static str,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub linear_vel: [f32; 3],
    pub angular_vel: [f32; 3],
    pub speed_kmh: f32,
    pub rpm: f32,
    pub altitude: f32,
    pub submerged: f32,
    pub wheels: Vec<WheelState>,
}

impl Default for VehicleState {
    fn default() -> Self {
        Self {
            surface: "road",
            pos: [0.0; 3],
            rot: [0.0, 0.0, 0.0, 1.0],
            linear_vel: [0.0; 3],
            angular_vel: [0.0; 3],
            speed_kmh: 0.0,
            rpm: 800.0,
            altitude: 0.0,
            submerged: 0.0,
            wheels: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AiDriveSpec {
    pub waypoints: Vec<[f32; 3]>,
    /// Target maximum speed in km/h (consistent with [`VehicleState::speed_kmh`]).
    pub max_speed: f32,
    pub loop_route: bool,
    pub arrival_radius: f32,
    pub cruise_altitude: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointKind {
    Hitch,
    TowChain,
    Winch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VehicleJointTarget {
    Vehicle(HandleToken),
    WorldRef(u32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleJointSpec {
    pub kind: VehicleJointKind,
    pub vehicle_a: HandleToken,
    pub target: VehicleJointTarget,
    pub anchor_a: [f32; 3],
    pub anchor_b: [f32; 3],
    pub rest_length: f32,
    pub break_force: f32,
    pub winch_speed: f32,
}

/// Model-space offset relative to the drawn body root or selected glTF node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropTransform {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct VehicleProp {
    pub asset: String,
    /// Vehicle part or rig bone. Mesh instances always use the root.
    pub part: Option<String>,
    pub local: PropTransform,
    pub visible: bool,
    pub tint: Option<crate::phase2a::Rgb>,
}

/// The model axis (glTF, +Y up) that points to a vehicle's front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelForward {
    PosX,
    NegX,
    PosZ,
    NegZ,
}

/// How a defined vehicle's model maps to game space (`vehicles.set-model-transform`);
/// a field left out keeps the engine's guess from the model's wheel nodes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModelTransform {
    /// Game units per model unit (70 for a metre model).
    pub scale: Option<f32>,
    pub forward: Option<ModelForward>,
}

pub fn validate_model_transform(transform: &ModelTransform) -> Result<(), String> {
    if let Some(scale) = transform.scale {
        if !(scale.is_finite() && (0.001..=1000.0).contains(&scale)) {
            return Err(format!("model_scale must be in 0.001..=1000, got {scale}"));
        }
    }
    Ok(())
}

pub enum ObjectTarget<'a> {
    Handle(HandleToken),
    Id(&'a str),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ObjectSpec {
    Rig(crate::phase3e::SkinnedRigSpec),
    Mesh(crate::phase2a::MeshInstanceSpec),
    WorldRef { alias: u32, spec: crate::phase2c::SpawnRefSpec },
}

impl ObjectSpec {
    pub fn handle_kind(&self) -> crate::owned_handles::HandleKind {
        use crate::owned_handles::HandleKind;
        match self {
            Self::Rig(_) => HandleKind::SkinnedRig,
            Self::Mesh(_) => HandleKind::MeshInstance,
            Self::WorldRef { .. } => HandleKind::WorldReference,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamAction {
    Spawn,
    Park,
    Restore,
}

/// Called between guest transactions. Parking keeps the ownership reservation.
pub trait ObjectBackend: Send + Sync {
    fn move_rig(&self, _owner: &OwnerScope, _token: HandleToken, _pos: [f32;3], _rot: [f32;4], _scale:f32) -> bool { false }
    fn stream(&self, owner: &OwnerScope, token: HandleToken, spec: &ObjectSpec, action: StreamAction) -> Option<HandleToken>;
}

pub struct ParkedObject {
    pub kind: &'static str,
    pub scale: f32,
    pub persist_id: String,
    pub definition: String,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct ObjectStreamed {
    pub kind: crate::owned_handles::HandleKind,
    pub persist_id: String,
    pub token: HandleToken,
    pub loaded: bool,
}

pub fn validate_object(id: &str, data: Option<&str>) -> Result<(), String> {
    if id.is_empty() || id.len() > 64 {
        return Err("persist_id must contain 1..=64 UTF-8 bytes".into());
    }
    if data.is_some_and(|s| s.len() > 65536) {
        return Err("object data exceeds 64 KiB".into());
    }
    Ok(())
}

/// Per-handle limits in game units, seconds and degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrashTolerance {
    pub min_impact_speed: f32,
    pub head_on_angle: f32,
    pub max_land_fall_speed: f32,
    pub max_land_pitch: f32,
    pub max_land_lean: f32,
    pub max_land_yaw: f32,
    pub flip_angle: f32,
    pub min_melee_damage: f32,
    pub min_power_damage: f32,
    pub min_blast_damage: f32,
    pub max_blast_distance: f32,
}

/// Where the local player's Activate on a mod's ride mesh stands (API 0.4 vehicle-motion).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UseState {
    #[default]
    Idle,
    Pressed,
    Asked,
    Seated,
    Refused,
}

/// Motion of a mesh driven on the host for another player.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteRideStep {
    pub generation: u32,
    pub waiting: bool,
    pub speed_kmh: f32,
    pub gas: f32,
    pub airborne: bool,
    pub pitch: f32,
    pub bank: f32,
    pub power_key: String,
}

/// Where a held ride stands: ground point, heading (radians clockwise from north), seats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RidePlace {
    pub pos: [f32; 3],
    /// How it lies: x, y, z, w.
    pub rot: [f32; 4],
    pub heading: f32,
    pub seats: Vec<[f32; 3]>,
}

/// How a ride that lies on the ground is stood up when someone gets on: after `wait` seconds,
/// over `time` seconds. Without one it is upright at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideRise {
    pub wait: f32,
    pub time: f32,
}

impl RideRise {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(0.0..=5.0).contains(&self.wait) { return Err("ride rise wait must be 0 to 5 seconds"); }
        if !(0.1..=5.0).contains(&self.time) { return Err("ride rise time must be 0.1 to 5 seconds"); }
        Ok(())
    }
}

/// How a driver's hands hold a vehicle's `grip_l` and `grip_r` nodes. Without one they hold
/// where the nodes are, palms and fingers as the engine has them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GripHold {
    /// The palms turn as far as the nodes have turned from where the model has them.
    pub turn: bool,
    /// Left and right: 0, fingers closed round the grip, to 1, straight.
    pub open: [f32; 2],
}

impl GripHold {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.open.iter().all(|o| (0.0..=1.0).contains(o)) { return Err("a hand's opening must be 0 to 1"); }
        Ok(())
    }
}

/// What a [`SeatKey`] moves (API 0.4 `vehicle-motion`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatPart { Hips, Head, LeftHand, RightHand, LeftFoot, RightFoot, Turn, Door }

/// What a [`SeatKey`]'s `pos` is measured from. `Door` is the seat's moving part: its door, or a
/// ride mesh as it is drawn, also while somebody stands it up off the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatAnchor { Standing, Seated, Vehicle, Door, Body }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeatKey {
    pub part: SeatPart,
    pub time: f32,
    pub anchor: SeatAnchor,
    pub pos: [f32; 3],
    pub lift: f32,
}

/// How a body gets into or out of a seat: timed targets, in key order for each part.
#[derive(Clone, Debug, PartialEq)]
pub struct SeatMotion {
    pub duration: f32,
    pub keys: Vec<SeatKey>,
}

pub const MAX_SEAT_KEYS: usize = 128;

impl SeatMotion {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(0.1..=10.0).contains(&self.duration) { return Err("seat motion duration must be 0.1 to 10 seconds"); }
        if self.keys.len() > MAX_SEAT_KEYS { return Err("too many seat motion keys"); }
        for (i, k) in self.keys.iter().enumerate() {
            if !(0.0..=self.duration).contains(&k.time) { return Err("seat key time outside the motion"); }
            if self.keys[..i].iter().any(|p| p.part == k.part && p.time >= k.time) {
                return Err("a part's seat keys must go forward in time");
            }
            if !k.pos.iter().all(|x| x.is_finite() && x.abs() <= 1024.0) || !k.lift.is_finite() || k.lift.abs() > 256.0 {
                return Err("seat key out of range");
            }
            if matches!(k.part, SeatPart::Turn | SeatPart::Door) && !(0.0..=1.0).contains(&k.pos[0]) {
                return Err("a turn or door key is a fraction, 0 to 1");
            }
        }
        Ok(())
    }
}

/// How the hips lie at one moment of a way out: which way they face and which way the back goes
/// up from them, along the vehicle's right, forward and up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyKey {
    pub time: f32,
    pub front: [f32; 3],
    pub up: [f32; 3],
}

/// A place to stand after leaving a seat, and the way there (API 0.4 `vehicle-motion`).
#[derive(Clone, Debug, PartialEq)]
pub struct SeatExit {
    pub pos: [f32; 3],
    /// Nothing solid may stand between this point and `pos`.
    pub through: Option<[f32; 3]>,
    pub motion: Option<SeatMotion>,
    /// In time order, for a body that does not go from the seat to its feet upright.
    pub body: Vec<BodyKey>,
    /// The seat whose door it goes through, where not its own.
    pub door: Option<u8>,
}

pub const MAX_SEAT_EXITS: usize = 8;
pub const MAX_BODY_KEYS: usize = 32;
/// The most a throw turns, radians a second [design]: about two turns.
pub const MAX_THROW_SPIN: f32 = 12.0;

impl SeatExit {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.door.is_some_and(|s| s >= 8) { return Err("no such seat"); }
        let near = |p: &[f32; 3]| p.iter().all(|x| x.is_finite() && x.abs() <= 1024.0);
        if !near(&self.pos) || self.through.is_some_and(|p| !near(&p)) { return Err("seat exit out of range"); }
        let Some(motion) = &self.motion else {
            return if self.body.is_empty() { Ok(()) } else { Err("body keys need a motion") };
        };
        motion.validate()?;
        if self.body.len() > MAX_BODY_KEYS { return Err("too many body keys"); }
        for (i, k) in self.body.iter().enumerate() {
            if !(k.time > 0.0 && k.time < motion.duration) { return Err("body key time outside the motion"); }
            if i > 0 && self.body[i - 1].time >= k.time { return Err("body keys must go forward in time"); }
            if !near(&k.front) || !near(&k.up) { return Err("body key out of range"); }
            let len = |v: [f32; 3]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
            let [a, b] = [k.front, k.up];
            let across = len([a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]);
            if across < 0.1 * len(a) * len(b) || across < 1e-3 { return Err("a body key's front and up must be two directions"); }
        }
        Ok(())
    }
}

/// Resolved per-ride settings. See API 0.4 ride-crash for units and ranges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideFeel {
    pub stiffness: f32,
    pub damping: f32,
    pub travel: f32,
    pub rough_absorption: f32,
    pub steering: f32,
    pub lean_response: f32,
    pub terrain_slip_deg: f32,
    pub air_pitch: f32,
    pub air_gravity: f32,
    pub landing_absorption: f32,
    pub chase_lag: f32,
    pub chase_pullback: f32,
}

impl Default for RideFeel {
    fn default() -> Self {
        Self {
            stiffness: 1.0,
            damping: 1.0,
            travel: 1.0,
            rough_absorption: 0.0,
            steering: 1.0,
            lean_response: 1.0,
            terrain_slip_deg: 0.0,
            air_pitch: 1.0,
            air_gravity: 1.0,
            landing_absorption: 0.0,
            chase_lag: 1.0,
            chase_pullback: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActorAnchor {
    Rig(HandleToken, Option<String>),
    Reference(u32),
    Vehicle(HandleToken, u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AttachmentPatch {
    pub local_offset: Option<[f32; 3]>,
    pub actor_offset: Option<[f32; 3]>,
    pub local_rot: Option<[f32; 4]>,
    pub exit_offset: Option<[f32; 3]>,
    pub camera_smoothing: Option<f32>,
    pub first_person: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentSpec {
    pub actor: u32,
    pub anchor: ActorAnchor,
    pub options: AttachmentPatch,
    pub carry_velocity: bool,
    pub gunner: bool,
    pub yaw_limit: f32,
    pub pitch_limit: f32,
    pub pose: Option<String>,
    pub fall_speed: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentEvent {
    pub actor: u32,
    pub attached: bool,
    pub position: [f32; 3],
    pub reason: &'static str,
    pub pose: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttachmentExit {
    pub exit_offset: Option<[f32; 3]>,
    pub safe_drop: bool,
    pub impulse: Option<[f32; 3]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpaceBox {
    pub center: [f32; 3],
    pub half: [f32; 3],
    /// 0 permanent, 1..8 bit index plus one.
    pub gate: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpaceEdit {
    Draw { peer: u8, ticket: u32, pose: Option<WalkerPose> },
    Enter(Vec<SpaceBox>, [f32; 3], f32),
    Drive([f32; 3], [f32; 3], u8),
    Leave(Option<[f32; 3]>, bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkerPose {
    pub feet: [f32; 3],
    pub yaw: f32,
    pub crouched: bool,
    pub grounded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walker {
    pub feet: [f32; 3],
    pub yaw: f32,
    pub grounded: bool,
    pub crouched: bool,
    pub closed: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2dCommand {
    Space { token: HandleToken, edit: SpaceEdit },
    /// A write to an object's surface state, checked by [`Phase2dHost::check_surface`].
    Surface { target: crate::surface::SurfaceTarget, op: crate::surface::SurfaceOp },
    /// `local`: the set that stops only this machine's own player, on a guest too.
    RigColliders { token: HandleToken, spec: Option<RigColliders>, local: bool },
    AttachActor { token: HandleToken, spec: AttachmentSpec },
    UpdateAttachment { token: HandleToken, patch: AttachmentPatch },
    DetachActor { token: HandleToken, exit: AttachmentExit },
    SetRideFeel { token: HandleToken, feel: RideFeel },
    /// The mod answers the local player's Activate on this ride mesh.
    HoldUse { token: HandleToken, hold: bool },
    /// Seat the local player on this ride mesh; `None` is the seat Activate would give.
    SeatPlayer { token: HandleToken, seat: Option<u8> },
    AddRideView(RideViewDelta),
    SetCrashTolerance { token: HandleToken, tolerance: CrashTolerance },
    SetOwner { token: HandleToken, kind: String, id: u32, reference: Option<u32> },
    SetRidePowerLimit { asset: String, limit: f32 },
    ForceMeshExit { token: HandleToken, actor: u32, generation: u32 },
    SetPowerLimit { token: HandleToken, limit: f32 },
    DoorPolicy { token: HandleToken, enabled: bool, reach: f32 },
    Rider { token: HandleToken, actor: u32, offset: Option<[f32;3]> },
    SetPassThrough { token: HandleToken, refs: Vec<u32> },
    BindObject { token: HandleToken, persist_id: String, data: Option<String>, spec: ObjectSpec },
    SetObjectDefinition { persist_id: String, asset_path: String },
    SpawnPersistentVehicle {
        token: HandleToken,
        vehicle_key: String,
        pos: [f32; 3],
        rot: [f32; 4],
        persist_id: String,
        data: Option<String>,
    },
    HoldObject { token: HandleToken, held: bool },
    SetObjectData { persist_id: String, data: String },
    AttachBodyProp {
        parent: HandleToken,
        token: HandleToken,
        prop: VehicleProp,
    },
    AttachProp {
        vehicle: HandleToken,
        token: HandleToken,
        prop: VehicleProp,
    },
    UpdateProp {
        vehicle: HandleToken,
        token: HandleToken,
        local: PropTransform,
        visible: bool,
    },
    DefineVehicle {
        spec: VehicleSpec,
    },
    /// How the mod's vehicle `vehicle_key` model maps to game space.
    SetModelTransform {
        vehicle_key: String,
        transform: ModelTransform,
    },
    /// What the mod's vehicles of `vehicle_key` are struck as ([`hit_material`]).
    SetHitMaterial {
        vehicle_key: String,
        material: Option<&'static str>,
    },
    /// What of the mod's vehicles of `vehicle_key` weapon fire meets beside their chassis.
    SetShotBoxes { vehicle_key: String, boxes: Vec<ShotBox> },
    /// Whether a vehicle's hit can take limbs off who it killed, for as long as the mod runs.
    SetHitDismember { enabled: bool },
    SpawnVehicle {
        token: HandleToken,
        vehicle_key: String,
        pos: [f32; 3],
        rot: [f32; 4],
    },
    SetControls {
        token: HandleToken,
        controls: VehicleControls,
    },
    ApplyForce {
        token: HandleToken,
        force: [f32; 3],
        local_point: [f32; 3],
    },
    ApplyTorque {
        token: HandleToken,
        torque: [f32; 3],
    },
    /// How a ride that lies on the ground is stood up when someone gets on; `None`: upright at once.
    SetRideRise {
        token: HandleToken,
        rise: Option<RideRise>,
    },
    /// How a driver's hands hold the vehicle's grips; `None`: as the engine has them.
    SetGrips {
        token: HandleToken,
        hold: Option<GripHold>,
    },
    /// How bodies get into (`entering`) or out of a seat; `None` is the built-in motion.
    SetSeatMotion {
        token: HandleToken,
        seat: u8,
        entering: bool,
        motion: Option<SeatMotion>,
    },
    /// Where bodies get out of a seat, in the order tried; none is the seat's own `exit_offset`.
    SetSeatExits {
        token: HandleToken,
        seat: u8,
        exits: Vec<SeatExit>,
    },
    /// Throw whoever sits in the vehicle out of it as a ragdoll, world space.
    ThrowActor {
        token: HandleToken,
        actor: u32,
        velocity: [f32; 3],
        spin: [f32; 3],
    },
    SetPassengerPose {
        token: HandleToken,
        seat: u8,
        local_pos: [f32; 3],
    },
    /// Move a vehicle at rest; `rot` None keeps its heading, upright. `world` is the
    /// exterior worldspace of `pos` when it is not the vehicle's own.
    SetPose {
        token: HandleToken,
        pos: [f32; 3],
        rot: Option<[f32; 4]>,
        world: Option<u32>,
    },
    SetPivot {
        token: HandleToken,
        node: String,
        pitch: bool,
        lower: f32,
        upper: f32,
        rate: f32,
        target: f32,
    },
    SetPartTransform {
        token: HandleToken,
        part_name: String,
        local_pos: [f32; 3],
        local_rot: [f32; 4],
        local_scale: [f32; 3],
    },
    MountActor {
        token: HandleToken,
        seat_index: u32,
        actor: u32,
    },
    DismountActor {
        token: HandleToken,
        actor: u32,
    },
    /// What the `[E]` prompt offers on this vehicle (validated by [`validate_use_prompt`]).
    SetUsePrompt {
        token: HandleToken,
        prompt: VehicleUsePrompt,
    },
    OpenVehicleTrunk {
        token: HandleToken,
    },
    /// Mechanic repair: clear every dent and restore the factory body.
    RepairVehicle {
        token: HandleToken,
    },
    /// How deep and wide this vehicle's body dents (validated by [`validate_dent_limits`]).
    SetDentLimits {
        token: HandleToken,
        limits: VehicleDentLimits,
    },
    AiDriveTo {
        token: HandleToken,
        spec: AiDriveSpec,
    },
    ClearAiDrive {
        token: HandleToken,
    },
    AttachVehicleJoint {
        token: HandleToken,
        spec: VehicleJointSpec,
    },
    DetachVehicleJoint {
        token: HandleToken,
    },
    SetWinchLength {
        token: HandleToken,
        rest_length: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase2dAction {
    Command {
        owner: OwnerScope,
        command: Phase2dCommand,
    },
    Scope(ScopeEvent),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshMount {
    pub actor: u32,
    pub token: HandleToken,
    pub persist_key: Option<String>,
    pub generation: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MountEvent {
    pub mount: MeshMount,
    pub mounted: bool,
    pub forced: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RideWheel {
    pub grounded: bool,
    pub point: [f32; 3],
    pub slip: f32,
    pub surface: &'static str,
}

/// Native local ride, sampled at the end of the last update.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RideMotion {
    pub generation: u32,
    pub signed_speed: f32,
    pub vertical_speed: f32,
    pub bank: f32,
    pub pitch: f32,
    pub compression: [f32; 2],
    pub seat: [f32; 3],
    pub seat_rotation: [f32; 4],
    pub eye: [f32; 3],
    pub view: Option<(bool, [f32; 3], [f32; 4])>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideViewDelta {
    pub generation: u32,
    pub offset: [f32; 3],
    pub angles: [f32; 3],
}

/// Present only while the local player is riding a mod bike.
#[derive(Clone, Debug, PartialEq)]
pub struct RideStateSnapshot {
    pub wheels: [RideWheel; 2],
    pub motion: RideMotion,
    pub power_key: String,
    pub speed_kmh: f32,
    pub throttle: f32,
    pub brake: f32,
    pub airborne: bool,
    pub asset: String,
}

/// What the `[E]` prompt offers on a mod's vehicle (`vehicles.set-use-prompt`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum VehicleUsePrompt {
    /// The nearest free seat or the trunk, named by the engine ("Drive", "Open Trunk").
    #[default]
    Default,
    /// No prompt at all.
    None,
    /// This text in place of the seat or trunk verb.
    Label(String),
}

/// Longest `label` a mod may give its vehicle's prompt.
pub const MAX_USE_PROMPT_LABEL_BYTES: usize = 160;

pub fn validate_use_prompt(prompt: &VehicleUsePrompt) -> Result<(), String> {
    if let VehicleUsePrompt::Label(text) = prompt {
        if text.trim().is_empty() || text.len() > MAX_USE_PROMPT_LABEL_BYTES {
            return Err(format!("prompt label must be 1..={MAX_USE_PROMPT_LABEL_BYTES} bytes"));
        }
        if text.chars().any(char::is_control) {
            return Err("prompt label contains control characters".into());
        }
    }
    Ok(())
}

/// Body damage a vehicle carries until repaired.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleDamageSummary {
    pub dents: u32,
    /// 0 (factory) ..= 1 (wrecked).
    pub severity: f32,
}

/// Dent limits a mod sets on one of its vehicles, in game units; `None` keeps the engine
/// default for that field.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleDentLimits {
    /// Deepest dent.
    pub max_depth: Option<f32>,
    /// Widest dent radius.
    pub max_radius: Option<f32>,
    /// Dent depth per km/h of speed change past the denting threshold.
    pub depth_per_kmh: Option<f32>,
}

/// Deepest dent a mod may allow: 1 m.
pub const MAX_DENT_DEPTH_LIMIT: f32 = 70.0;
/// Narrowest widest-dent radius a mod may set: the engine's smallest dent, 25 cm.
pub const MIN_DENT_RADIUS_LIMIT: f32 = 17.5;
/// Widest dent radius a mod may allow: 3 m.
pub const MAX_DENT_RADIUS_LIMIT: f32 = 210.0;
/// Fastest dent growth a mod may allow, game units per km/h.
pub const MAX_DENT_DEPTH_PER_KMH: f32 = 5.0;

pub fn validate_dent_limits(limits: &VehicleDentLimits) -> Result<(), String> {
    fn check(v: Option<f32>, lo: f32, hi: f32, label: &str) -> Result<(), String> {
        match v {
            Some(x) if !(x.is_finite() && x > 0.0 && x >= lo && x <= hi) => {
                Err(format!("{label} must be in {lo}..={hi} game units, got {x}"))
            }
            _ => Ok(()),
        }
    }
    check(limits.max_depth, 0.0, MAX_DENT_DEPTH_LIMIT, "max_depth")?;
    check(limits.max_radius, MIN_DENT_RADIUS_LIMIT, MAX_DENT_RADIUS_LIMIT, "max_radius")?;
    check(limits.depth_per_kmh, 0.0, MAX_DENT_DEPTH_PER_KMH, "depth_per_kmh")
}

pub trait Phase2dHost: Send + Sync {
    fn space_state(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<Walker> { None }
    fn object_owner(&self, _owner: &OwnerScope, _token: HandleToken) -> (&'static str, u32) {
        ("none", 0)
    }
    fn local_seat(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<u8> { None }
    fn passenger_pose(&self, _owner: &OwnerScope, _token: HandleToken, _seat: u8,
        _offset: [f32; 3], _yaw_node: &str) -> Result<[f32; 3], String> {
        Err("passenger pose unavailable".into())
    }
    fn remote_seat(&self, _owner: &OwnerScope, _token: HandleToken, _peer: u8) -> Option<u8> { None }
    /// The velocity `actor` can be thrown out of their seat with now, or why they cannot.
    fn throw_way(&self, _owner: &OwnerScope, _token: HandleToken, _actor: u32, _velocity: [f32; 3]) -> Result<[f32; 3], String> {
        Err("vehicle host unavailable".into())
    }
    /// Reading a waiting press tells the engine the mod still has it.
    fn use_state(&self, _owner: &OwnerScope, _token: HandleToken) -> UseState { UseState::Idle }
    fn remote_ride_step(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<RemoteRideStep> { None }
    /// Area and fire lifecycle for an owned vehicle. Only the host can change it.
    fn vehicle_area(&self, _owner: &OwnerScope, _token: HandleToken, _action: &str, _form: u32) -> Option<String> { None }
    fn remote_pedals(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<(f32, f32, bool)> { None }
    fn ride_place(&self, _owner: &OwnerScope, _token: HandleToken) -> Option<RidePlace> { None }
    fn track_speeds(&self, _owner: &OwnerScope, _token: HandleToken) -> Result<[f32; 2], String> {
        Err("tracked vehicle unavailable".into())
    }
    /// A vehicle's steering as its driver gives it, whichever player that is.
    fn steering(&self, _owner: &OwnerScope, _token: HandleToken) -> Result<f32, String> {
        Err("steering unavailable".into())
    }
    fn pivot_angle(&self, _owner: &OwnerScope, _token: HandleToken, _node: &str) -> Result<f32, String> {
        Err("pivot unavailable".into())
    }
    fn is_guest(&self) -> bool {
        false
    }
    fn is_hosting(&self) -> bool {
        false
    }
    /// Whether `op` can follow `staged`, the calls on `target` in the open transaction, which
    /// also makes the object if `spawning`. For a new mark, its id.
    fn check_surface(
        &self, _owner: &OwnerScope, _target: &crate::surface::SurfaceTarget, _spawning: bool,
        _staged: &[crate::surface::SurfaceOp], _op: &crate::surface::SurfaceOp,
    ) -> Result<Option<u32>, crate::surface::SurfaceError> {
        Err(crate::surface::SurfaceError::new(crate::surface::SurfaceErrorKind::Unavailable, "surfaces unavailable"))
    }
    fn surface_state(&self, _owner: &OwnerScope, _target: &crate::surface::SurfaceTarget)
        -> Result<Option<std::sync::Arc<crate::surface::SurfaceState>>, crate::surface::SurfaceError> {
        Err(crate::surface::SurfaceError::new(crate::surface::SurfaceErrorKind::Unavailable, "surfaces unavailable"))
    }
    fn can_limit_ride(&self, _key: &str) -> bool { true }
    fn power_limit(&self, _owner: &OwnerScope, _token: HandleToken) -> Result<f32, String> {
        Err("vehicle unavailable".into())
    }
    fn door_policy(&self, _token: HandleToken) -> (bool, f32) { (false, 4.0) }
    fn frozen(&self, _token: HandleToken) -> bool { false }
    fn pose_frozen(&self, token: HandleToken) -> bool { self.frozen(token) }
    fn rider_frozen(&self, _actor: u32) -> bool { false }
    fn forget_rig(&self, _token: HandleToken) {}
    /// Keep the reservation if a persistent asset failed to materialize.
    fn object_load_failed(&self, _owner: &OwnerScope, _token: HandleToken) -> bool { false }
    fn before_object_reload(&self, _mod_id: &str, _world: &fnv_sim::world::World<'_>) {}
    fn set_object_backend(&self, _backend: std::sync::Arc<dyn ObjectBackend>) {}
    fn capture_mesh(&self, _token: HandleToken, _transform: crate::phase2a::MeshTransform, _visible: bool) {}
    fn capture_rig(&self, _token: HandleToken, _pos: [f32;3], _rot: [f32;4], _scale: f32) {}
    fn object_kind(&self, _owner: &OwnerScope, _id: &str) -> Option<&'static str> { None }

    fn solid_rigs(&self, _owner: &OwnerScope, _local: bool) -> Vec<HandleToken> { Vec::new() }
    fn attachment_authority(&self) -> bool { false }
    fn take_attachment_events(&self, _owner: &OwnerScope) -> Vec<AttachmentEvent> { Vec::new() }
    fn attachment_exit(&self, _owner: &OwnerScope, _token: HandleToken, _exit: AttachmentExit) -> Option<[f32; 3]> { None }
    fn validate_object_spawn(&self, _owner: &OwnerScope, _id: &str) -> Result<(), String> {
        Err("persistent objects unavailable".into())
    }

    fn validate_object_write(&self, _owner: &OwnerScope, _target: ObjectTarget<'_>) -> Result<(), String> {
        Err("persistent objects unavailable".into())
    }

    fn parked_objects(&self, _owner: &OwnerScope) -> Vec<ParkedObject> {
        Vec::new()
    }

    fn object_data(&self, _owner: &OwnerScope, _id: &str) -> Option<String> {
        None
    }

    fn take_object_events(&self, _owner: &OwnerScope) -> Vec<ObjectStreamed> {
        Vec::new()
    }

    fn get_vehicle_damage(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<VehicleDamageSummary, String> {
        Ok(VehicleDamageSummary::default())
    }

    fn actor_ride(&self, _owner: &OwnerScope, _actor: u32) -> Option<MeshMount> {
        None
    }

    fn take_mount_events(&self, _owner: &OwnerScope) -> Vec<MountEvent> {
        Vec::new()
    }

    fn can_force_dismount(&self, _owner: &OwnerScope, _token: HandleToken, _actor: u32, _generation: u32) -> bool {
        false
    }

    fn get_ride_state(&self) -> Option<RideStateSnapshot> {
        None
    }

    fn apply_actions(&self, actions: &[Phase2dAction]);

    fn get_vehicle_state(
        &self,
        owner: &OwnerScope,
        token: HandleToken,
    ) -> Result<VehicleState, String>;

    fn validate_mount(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
        _seat_index: u32,
        _actor: u32,
    ) -> Result<(), String> {
        Ok(())
    }

    fn validate_open_trunk(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<(), String> {
        Ok(())
    }

    fn validate_winch_joint(
        &self,
        _owner: &OwnerScope,
        _token: HandleToken,
    ) -> Result<(), String> {
        Ok(())
    }

    fn drain_finished_handles(&self) -> Vec<(OwnerScope, HandleToken)> {
        Vec::new()
    }
}

/// The game's impact materials a mod's body may be struck as, in the order of an impact
/// data set (`fnv_combat::fx::IMPACT_MATERIALS`).
pub const HIT_MATERIALS: [&str; 12] =
    ["stone", "dirt", "grass", "glass", "metal", "wood", "organic", "cloth", "water", "hollow_metal", "organic_bug", "organic_glow"];

/// The one of [`HIT_MATERIALS`] a mod named, if it named any.
pub fn hit_material(name: Option<&str>) -> Result<Option<&'static str>, String> {
    let Some(name) = name else { return Ok(None) };
    HIT_MATERIALS.iter().find(|m| **m == name).map(|m| Some(*m)).ok_or_else(|| {
        let shown: String = name.chars().take(32).collect();
        format!("unknown hit material {shown:?}: it is one of {}", HIT_MATERIALS.join(", "))
    })
}

/// The most shot boxes a vehicle has, and how large one, or how far out, may be, game units.
pub const MAX_SHOT_BOXES: usize = 4;
pub const MAX_SHOT_BOX_EXTENT: f32 = 1000.0;

/// A box of a vehicle that only weapon fire meets, in the vehicle's own axes about its origin,
/// as its chassis' half extents are.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotBox {
    pub center: [f32; 3],
    pub half_extents: [f32; 3],
}

pub fn validate_shot_boxes(boxes: &[ShotBox]) -> Result<(), String> {
    if boxes.len() > MAX_SHOT_BOXES {
        return Err(format!("a vehicle has at most {MAX_SHOT_BOXES} shot boxes, not {}", boxes.len()));
    }
    for (i, b) in boxes.iter().enumerate() {
        if !b.center.iter().all(|c| c.abs() <= MAX_SHOT_BOX_EXTENT) {
            return Err(format!("shot box {}: center must be within {MAX_SHOT_BOX_EXTENT} units of the vehicle", i + 1));
        }
        if !b.half_extents.iter().all(|h| *h > 0.0 && *h <= MAX_SHOT_BOX_EXTENT) {
            return Err(format!("shot box {}: half_extents must be over 0 and at most {MAX_SHOT_BOX_EXTENT} units", i + 1));
        }
    }
    Ok(())
}

pub fn validate_key(key: &str, label: &str) -> Result<(), String> {
    if key.is_empty() || key.len() > MAX_VEHICLE_KEY_BYTES {
        return Err(format!("{label} must be 1..={MAX_VEHICLE_KEY_BYTES} bytes"));
    }
    if key.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err(format!("{label} contains control characters"));
    }
    Ok(())
}

pub fn validate_quat(q: [f32; 4], label: &str) -> Result<[f32; 4], String> {
    if !q.iter().all(|v| v.is_finite()) {
        return Err(format!("{label} must be finite"));
    }
    let max_abs = q.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
    if max_abs == 0.0 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let s = [q[0] / max_abs, q[1] / max_abs, q[2] / max_abs, q[3] / max_abs];
    let s_len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2] + s[3] * s[3]).sqrt();
    if max_abs < 1e-4 && max_abs * s_len < 1e-4 {
        return Ok([0.0, 0.0, 0.0, 1.0]);
    }
    let inv = s_len.recip();
    Ok([s[0] * inv, s[1] * inv, s[2] * inv, s[3] * inv])
}

pub fn validate_vehicle_spec(spec: &VehicleSpec) -> Result<(), String> {
    validate_key(&spec.vehicle_key, "vehicle_key")?;
    if spec.name.is_empty() || spec.name.len() > MAX_VEHICLE_NAME_BYTES {
        return Err(format!("vehicle name must be 1..={MAX_VEHICLE_NAME_BYTES} bytes"));
    }
    if spec.name.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("vehicle name contains control characters".into());
    }
    validate_asset_path(&spec.asset, &[".glb", ".gltf", ".nif"], true, "asset")?;
    validate_finite(spec.mass, "mass")?;
    if !(10.0..=100_000.0).contains(&spec.mass) {
        return Err("vehicle mass must be in 10..=100000 kg".into());
    }
    validate_vec3(spec.half_extents, "half_extents")?;
    if spec.half_extents.iter().any(|&v| !(2.0..=1000.0).contains(&v)) {
        return Err("vehicle half_extents must be in 2..=1000 game units".into());
    }
    validate_vec3(spec.com_offset, "com_offset")?;
    if spec.wheels.len() > MAX_VEHICLE_WHEELS {
        return Err(format!("vehicle wheel count {} exceeds {MAX_VEHICLE_WHEELS}", spec.wheels.len()));
    }
    for (idx, w) in spec.wheels.iter().enumerate() {
        validate_vec3(w.mount, "wheel.mount")?;
        validate_finite(w.radius, "wheel.radius")?;
        validate_finite(w.travel, "wheel.travel")?;
        validate_finite(w.stiffness, "wheel.stiffness")?;
        validate_finite(w.damping, "wheel.damping")?;
        validate_finite(w.max_steer_rad, "wheel.max_steer_rad")?;
        validate_finite(w.grip, "wheel.grip")?;
        if w.radius <= 0.5 || w.travel <= 0.5 || w.stiffness < 0.0 || w.damping < 0.0 || w.grip <= 0.0 {
            return Err(format!("wheel {idx} has invalid non-positive or negative parameters"));
        }
        if !(0.0..=1.2).contains(&w.max_steer_rad) {
            return Err(format!("wheel {idx} max_steer_rad must be in 0..=1.2"));
        }
    }
    // No seats is a body nobody rides (a mod's loose part or prop); it never
    // offers a seat in the [E] prompt.
    if spec.seats.len() > MAX_VEHICLE_SEATS {
        return Err(format!("vehicle seat count must be 0..={MAX_VEHICLE_SEATS}"));
    }
    for s in &spec.seats {
        validate_vec3(s.local_pos, "seat.local_pos")?;
        validate_vec3(s.exit_offset, "seat.exit_offset")?;
    }
    if let Some(cap) = spec.trunk_capacity {
        validate_finite(cap, "trunk_capacity")?;
        if cap <= 0.0 || cap > MAX_TRUNK_CAPACITY {
            return Err(format!("trunk_capacity must be in (0, {MAX_TRUNK_CAPACITY}]"));
        }
    }
    if let Some(t) = spec.tuning {
        for (v, lbl) in [
            (t.engine_force, "engine_force"),
            (t.brake_force, "brake_force"),
            (t.max_speed_units, "max_speed_units"),
            (t.anti_roll, "anti_roll"),
            (t.bike_lean_max_rad, "bike_lean_max_rad"),
            (t.hover_height, "hover_height"),
            (t.buoyancy_strength, "buoyancy_strength"),
            (t.vtol_lift_force, "vtol_lift_force"),
            (t.vtol_torque, "vtol_torque"),
            (t.linear_drag, "linear_drag"),
            (t.angular_drag, "angular_drag"),
        ] {
            validate_finite(v, lbl)?;
            if v < 0.0 {
                return Err(format!("vehicle tuning {lbl} must be >= 0"));
            }
        }
    }
    Ok(())
}

pub fn validate_controls(controls: VehicleControls) -> Result<VehicleControls, String> {
    validate_finite(controls.throttle, "throttle")?;
    validate_finite(controls.steer, "steer")?;
    validate_finite(controls.brake, "brake")?;
    validate_finite(controls.pitch, "pitch")?;
    validate_finite(controls.roll, "roll")?;
    validate_finite(controls.lift, "lift")?;
    Ok(VehicleControls {
        throttle: controls.throttle.clamp(-1.0, 1.0),
        steer: controls.steer.clamp(-1.0, 1.0),
        brake: controls.brake.clamp(0.0, 1.0),
        handbrake: controls.handbrake,
        pitch: controls.pitch.clamp(-1.0, 1.0),
        roll: controls.roll.clamp(-1.0, 1.0),
        lift: controls.lift.clamp(-1.0, 1.0),
    })
}

fn clamp_vec3_len(v: [f32; 3], max_len: f32) -> [f32; 3] {
    let max_abs = v[0].abs().max(v[1].abs()).max(v[2].abs());
    if max_abs == 0.0 {
        return v;
    }
    let s = [v[0] / max_abs, v[1] / max_abs, v[2] / max_abs];
    let s_len = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
    let len = max_abs * s_len;
    if !len.is_finite() || len > max_len {
        let scale = max_len / s_len;
        [s[0] * scale, s[1] * scale, s[2] * scale]
    } else {
        v
    }
}

pub fn validate_force(force: [f32; 3], local_point: [f32; 3]) -> Result<([f32; 3], [f32; 3]), String> {
    validate_vec3(force, "force")?;
    validate_vec3(local_point, "local_point")?;
    Ok((clamp_vec3_len(force, MAX_VEHICLE_FORCE_N), local_point))
}

pub fn validate_torque(torque: [f32; 3]) -> Result<[f32; 3], String> {
    validate_vec3(torque, "torque")?;
    Ok(clamp_vec3_len(torque, MAX_VEHICLE_TORQUE_NM))
}

pub type ValidatedPartTransform = ([f32; 3], [f32; 4], [f32; 3]);

pub fn validate_part_transform(
    part_name: &str,
    local_pos: [f32; 3],
    local_rot: [f32; 4],
    local_scale: [f32; 3],
) -> Result<ValidatedPartTransform, String> {
    if part_name.is_empty() || part_name.len() > MAX_PART_NAME_BYTES {
        return Err(format!("part_name must be 1..={MAX_PART_NAME_BYTES} bytes"));
    }
    if part_name.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("part_name contains control characters".into());
    }
    validate_vec3(local_pos, "local_pos")?;
    let rot = validate_quat(local_rot, "local_rot")?;
    validate_vec3(local_scale, "local_scale")?;
    if local_scale.iter().any(|&s| !(0.001..=100.0).contains(&s)) {
        return Err("local_scale components must be in 0.001..=100.0".into());
    }
    Ok((local_pos, rot, local_scale))
}

pub fn validate_ai_drive_spec(spec: &AiDriveSpec) -> Result<(), String> {
    if spec.waypoints.is_empty() || spec.waypoints.len() > MAX_AI_WAYPOINTS {
        return Err(format!(
            "ai_drive waypoints must contain 1..={MAX_AI_WAYPOINTS} entries"
        ));
    }
    for (idx, wp) in spec.waypoints.iter().enumerate() {
        validate_vec3(*wp, &format!("waypoint[{idx}]"))?;
    }
    validate_finite(spec.max_speed, "max_speed")?;
    if spec.max_speed <= 0.0 || spec.max_speed > MAX_AI_SPEED_KMH {
        return Err(format!("max_speed must be in (0, {MAX_AI_SPEED_KMH}] km/h"));
    }
    validate_finite(spec.arrival_radius, "arrival_radius")?;
    if spec.arrival_radius <= 0.0 || spec.arrival_radius > MAX_AI_ARRIVAL_RADIUS {
        return Err(format!(
            "arrival_radius must be in (0, {MAX_AI_ARRIVAL_RADIUS}] game units"
        ));
    }
    if let Some(alt) = spec.cruise_altitude {
        validate_finite(alt, "cruise_altitude")?;
    }
    Ok(())
}

pub fn validate_vehicle_joint_spec(spec: &VehicleJointSpec) -> Result<(), String> {
    match spec.target {
        VehicleJointTarget::Vehicle(b) => {
            if b == spec.vehicle_a {
                return Err("cannot attach a vehicle joint from a vehicle to itself".into());
            }
        }
        VehicleJointTarget::WorldRef(r) => {
            if r == 0 {
                return Err("world_ref must be non-zero".into());
            }
        }
    }
    validate_vec3(spec.anchor_a, "anchor_a")?;
    validate_vec3(spec.anchor_b, "anchor_b")?;
    validate_finite(spec.rest_length, "rest_length")?;
    match spec.kind {
        VehicleJointKind::Hitch => {
            if spec.rest_length < 0.0 || spec.rest_length > MAX_JOINT_REST_LENGTH {
                return Err(format!(
                    "hitch rest_length must be in [0, {MAX_JOINT_REST_LENGTH}]"
                ));
            }
        }
        VehicleJointKind::TowChain | VehicleJointKind::Winch => {
            if spec.rest_length <= 0.0 || spec.rest_length > MAX_JOINT_REST_LENGTH {
                return Err(format!(
                    "rest_length must be in (0, {MAX_JOINT_REST_LENGTH}]"
                ));
            }
        }
    }
    validate_finite(spec.break_force, "break_force")?;
    if spec.break_force < 0.0 || spec.break_force > MAX_JOINT_BREAK_FORCE {
        return Err(format!(
            "break_force must be in [0, {MAX_JOINT_BREAK_FORCE}]"
        ));
    }
    validate_finite(spec.winch_speed, "winch_speed")?;
    if spec.winch_speed < 0.0 || spec.winch_speed > MAX_WINCH_SPEED {
        return Err(format!("winch_speed must be in [0, {MAX_WINCH_SPEED}]"));
    }
    Ok(())
}

pub fn validate_winch_length(rest_length: f32) -> Result<f32, String> {
    validate_finite(rest_length, "rest_length")?;
    if !(0.0..=MAX_JOINT_REST_LENGTH).contains(&rest_length) {
        return Err(format!(
            "winch rest_length must be in [0, {MAX_JOINT_REST_LENGTH}]"
        ));
    }
    Ok(rest_length)
}

#[derive(Clone, Debug)]
pub struct DoorEvent {
    pub token: HandleToken,
    pub kind: crate::owned_handles::HandleKind,
    pub persist_id: Option<String>,
    pub door: u32,
    pub from_cell: u32,
    pub to_cell: u32,
    pub to_worldspace: u32,
    pub phase: &'static str,
    pub pos: [f32;3],
    pub rot: [f32;4],
    pub seat_pos: [f32;3],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_bounds_count_utf8_bytes() {
        assert!(validate_object("", None).is_err());
        assert!(validate_object(&"é".repeat(32), Some(&"x".repeat(65536))).is_ok());
        assert!(validate_object(&"é".repeat(33), None).is_err());
        assert!(validate_object("id", Some(&"x".repeat(65537))).is_err());
    }

    #[test]
    fn huge_finite_quat_force_and_torque_normalize_without_overflow() {
        let q = validate_quat([1e20, 0.0, 0.0, 0.0], "rot").expect("huge finite quat");
        assert!((q[0] - 1.0).abs() < 1e-5 && q[1] == 0.0 && q[2] == 0.0 && q[3] == 0.0, "got {q:?}");

        let (f, _) = validate_force([1e20, 0.0, 0.0], [0.0, 0.0, 0.0]).expect("huge finite force");
        assert!((f[0] - MAX_VEHICLE_FORCE_N).abs() < 1.0 && f[1] == 0.0 && f[2] == 0.0, "got {f:?}");

        let t = validate_torque([1e20, 0.0, 0.0]).expect("huge finite torque");
        assert!((t[0] - MAX_VEHICLE_TORQUE_NM).abs() < 1.0 && t[1] == 0.0 && t[2] == 0.0, "got {t:?}");
    }
}
