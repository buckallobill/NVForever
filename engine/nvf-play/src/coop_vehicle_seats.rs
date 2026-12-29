//! Wire messages for co-op mod vehicle passenger seating and remote driving
//! (`crate::coop_tables::game::VEHICLE_SEATS`).
//!
//! - Guests send [`Msg::Enter`], [`Msg::Leave`], [`Msg::DriveInput`] and [`Msg::RiderWeight`] to the host
//!   (`table = 0`).
//! - The host sends [`EnterRefused`] only to the requesting guest (table = guest ID).
//! - The host broadcasts [`Msg::VehiclePose`] (`table = game::EVERYONE`) for occupied
//!   or moving mod vehicles so guests' local rendered vehicles track host-authoritative
//!   physics cleanly.
//! - Seat assignments themselves ride on `nvf_coop::net::PlayerState::vehicle_seats` so
//!   every client and late joiner receives them automatically.

use crate::coop_tables::{R, W};

// Keep all extensions to the seat channel in the same tag namespace.
// 1..4 vehicle messages, 5..6 doors, 7..8 launch and shove, 12 steering and wheels, 13 a
// rider's weight. A build that does not know a tag drops it.
const ATTACHMENT: u8 = 11;
pub const RIG_COLLISION: u8 = 10;
/// World coordinate bound matching `nvf_coop::guard::{WORLD_XY, WORLD_Z}`.
const WORLD_XY: f32 = 1_000_000.0;
const WORLD_Z: f32 = 100_000.0;
const MAX_SPEED_KMH: f32 = 500.0;
const PARTS: u8 = 12;
const RIDER_WEIGHT: u8 = 13;
const THROW: u8 = 14;
// Leave 15 reserved across the two vehicle lines.
const WALKER: u8 = 16;
// Host-only adjunct to ATTACHMENT. Older peers still get the complete world pose.
const RIG_SEAT: u8 = 17;
const BIKE_READY: u8 = 18;
const ENTER_REFUSED: u8 = 19;

/// Host to the requesting guest only. Like a seat binding, this never changes occupancy.
#[derive(Debug, PartialEq, Eq)]
pub struct EnterRefused<'a> {
    pub vehicle_id: u32,
    pub reason: &'a str,
}

impl<'a> EnterRefused<'a> {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        let end = self.reason.floor_char_boundary(255);
        w.u8(ENTER_REFUSED)
            .u32(self.vehicle_id)
            .str(&self.reason[..end]);
        w.0
    }

    pub fn decode(blob: &'a [u8]) -> Option<Self> {
        let mut r = R(blob);
        if r.u8()? != ENTER_REFUSED {
            return None;
        }
        let vehicle_id = r.u32()?;
        let reason = std::str::from_utf8(r.bytes()?).ok()?;
        if !r.done() || vehicle_id == 0 || reason.is_empty() || reason.chars().any(char::is_control)
        {
            return None;
        }
        Some(Self { vehicle_id, reason })
    }
}

/// Host lease only. Pose samples travel with the mod's craft snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalkerGrant {
    pub space: u32,
    pub peer: u8,
    pub ticket: u32,
    pub owner: String,
    pub active: bool,
}

impl WalkerGrant {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        if (1..=255).contains(&self.owner.len()) {
            w.u8(WALKER).u32(self.space).u8(self.peer).u32(self.ticket)
                .str(&self.owner).u8(u8::from(self.active));
        }
        w.0
    }

    pub fn decode(from: u8, here: u32, blob: &[u8]) -> Option<Self> {
        let mut r = R(blob);
        if from != 0 || r.u8()? != WALKER || r.u32()? != here { return None; }
        let peer = r.u8()?;
        let ticket = r.u32()?;
        let owner = std::str::from_utf8(r.bytes()?).ok()?;
        let active = match r.u8()? { 0 => false, 1 => true, _ => return None };
        if !r.done() || owner.is_empty() || peer == NO_PEER || ticket == 0 { return None; }
        Some(Self { space: here, peer, ticket, owner: owner.into(), active })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigSeat {
    pub owner: String,
    pub bone: Option<String>,
    pub offset: [f32; 3],
    pub turn: [f32; 4],
}

/// Reliable and ordered after the actor's ordinary attachment. Never creates a seat.
#[derive(Clone, Debug, PartialEq)]
pub struct SeatBinding {
    pub space: u32,
    pub actor: u32,
    pub peer: Option<u8>,
    pub socket: Option<RigSeat>,
}

impl SeatBinding {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        w.u8(RIG_SEAT).u32(self.space).u32(self.actor).u8(self.peer.unwrap_or(NO_PEER));
        if let Some(s) = &self.socket {
            // Never truncate an identifier into another mod's name.
            if !s.owner.is_empty() && s.owner.len() <= 255 && s.bone.as_ref().is_none_or(|b| (1..=128).contains(&b.len())) {
                w.str(&s.owner).str(s.bone.as_deref().unwrap_or_default());
                for x in s.offset.into_iter().chain(s.turn) { w.f32(x); }
                return w.0;
            }
        }
        // A release has an explicit empty owner. A truncated header is invalid.
        w.str("");
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Self> {
        let mut r = R(blob);
        if r.u8()? != RIG_SEAT { return None; }
        let space = r.u32()?;
        let actor = r.u32()?;
        let peer = r.u8()?;
        if actor == 0 { return None; }
        let owner = std::str::from_utf8(r.bytes()?).ok()?;
        let socket = if owner.is_empty() && r.done() {
            None
        } else {
            let bone = std::str::from_utf8(r.bytes()?).ok()?;
            let offset = [r.f32()?, r.f32()?, r.f32()?];
            let turn = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            if !r.done() || owner.is_empty() || bone.len() > 128
                || offset.iter().any(|x| x.abs() > 100_000.)
                || (turn.iter().map(|x| x * x).sum::<f32>() - 1.).abs() > 0.02 {
                return None;
            }
            Some(RigSeat {
                owner: owner.into(), bone: (!bone.is_empty()).then(|| bone.into()), offset, turn,
            })
        };
        Some(Self { space, actor, peer: (peer != NO_PEER).then_some(peer), socket })
    }
}

/// [`Msg::Throw`]'s `peer` for someone who is no player.
pub const NO_PEER: u8 = u8::MAX;
/// The most wheels a vehicle has.
pub const MAX_WHEELS: usize = fnv_codemod::phase2d::MAX_VEHICLE_WHEELS;
/// What a full [`VehicleParts::steer`] is on a bike's bars, radians: past the 25 degrees a
/// bike's lock allows.
pub const BARS_MOST: f32 = 30.0_f32.to_radians();
/// Wire steps of a wheel's speed (radians a second) and of its travel (game units).
const SPEED_STEP: f32 = 0.02;
/// [design] A wheel slower than this, radians a second, is sent as standing (a car wheel's rim at
/// about 0.3 km/h): a parked car's wheels never lie quite still, and one that turns is sent
/// thirty times a second.
const WHEEL_STANDS: f32 = 0.25;
const TRAVEL_STEP: f32 = 0.01;

/// How one wheel turns and stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelMotion {
    /// Radians a second, positive rolling forward.
    pub speed: f32,
    /// How far it is up from its lowest place (a car) or from where the model has it (a bike),
    /// game units.
    pub travel: f32,
    /// Skid, 0 to 1.
    pub slip: f32,
    pub grounded: bool,
}

/// A vehicle's steering and wheels, for the other players to draw.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VehicleParts {
    /// -1 to 1: a car's steering as its driver gives it (positive right), or a bike's bars as a
    /// share of [`BARS_MOST`] (positive left).
    pub steer: f32,
    pub count: usize,
    pub wheels: [WheelMotion; MAX_WHEELS],
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct WheelWire {
    speed: i16,
    travel: i16,
    /// The skid in the low seven bits, on the ground in the top one.
    slip: u8,
}

/// [`VehicleParts`] in the steps they are sent in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartsWire {
    steer: i8,
    count: u8,
    wheels: [WheelWire; MAX_WHEELS],
}

impl PartsWire {
    pub fn new(steer: f32, wheels: impl IntoIterator<Item = WheelMotion>) -> Self {
        let most = f32::from(i16::MAX);
        let mut out = Self { steer: (steer * 127.0).round().clamp(-127.0, 127.0) as i8, ..Self::default() };
        for (to, w) in out.wheels.iter_mut().zip(wheels) {
            let speed = if w.speed.abs() < WHEEL_STANDS { 0.0 } else { w.speed };
            *to = WheelWire {
                speed: (speed / SPEED_STEP).round().clamp(-most, most) as i16,
                travel: (w.travel / TRAVEL_STEP).round().clamp(-most, most) as i16,
                slip: (w.slip * 127.0).round().clamp(0.0, 127.0) as u8 | (u8::from(w.grounded) << 7),
            };
            out.count += 1;
        }
        out
    }

    pub fn open(&self) -> VehicleParts {
        VehicleParts {
            steer: f32::from(self.steer) / 127.0,
            count: usize::from(self.count),
            wheels: self.wheels.map(|w| WheelMotion {
                speed: f32::from(w.speed) * SPEED_STEP,
                travel: f32::from(w.travel) * TRAVEL_STEP,
                slip: f32::from(w.slip & 127) / 127.0,
                grounded: w.slip >> 7 == 1,
            }),
        }
    }

    /// Whether any wheel turns.
    pub fn turning(&self) -> bool {
        self.wheels.iter().any(|w| w.speed != 0)
    }

    /// Whether `now` looks different: steering, wheels on or off the ground, or a wheel a tenth
    /// of a unit from where it was. A standing car's springs never lie quite still.
    pub fn shifted(&self, now: &Self) -> bool {
        self.steer != now.steer
            || self.count != now.count
            || self.wheels.iter().zip(&now.wheels).any(|(a, b)| {
                a.speed != b.speed || a.slip >> 7 != b.slip >> 7 || a.travel.abs_diff(b.travel) >= 10
            })
    }
}

/// One host physics batch, applied by the player who owns the controller.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Launch {
    pub velocity: Option<[f32; 3]>,
    pub impulse: Option<[f32; 3]>,
    pub ragdoll: Option<bool>,
}

impl Launch {
    pub fn shove(self) -> Option<[f32; 3]> {
        use fnv_phys::movement_mod::{MAX_CHAR_SPEED, clamp_vec3_length};
        if self.ragdoll != Some(true) {
            return None;
        }
        let v = clamp_vec3_length(self.velocity.unwrap_or_default(), MAX_CHAR_SPEED)?;
        let dv = self.impulse.unwrap_or_default();
        clamp_vec3_length(std::array::from_fn(|i| v[i] + dv[i]), MAX_CHAR_SPEED)
    }

    pub fn add(&mut self, impulse: [f32; 3]) {
        use fnv_phys::movement_mod::{MAX_CHAR_SPEED, clamp_vec3_length};
        let Some(delta) = clamp_vec3_length(impulse, MAX_CHAR_SPEED) else { return };
        let prev = self.impulse.unwrap_or_default();
        self.impulse = clamp_vec3_length(std::array::from_fn(|i| prev[i] + delta[i]), MAX_CHAR_SPEED);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Msg {
    CancelMotion { peer: u8, vehicle: u32, slot: u8 },
    /// Resolved host seat. Peer IDs are portable, local rig handles are not.
    Attachment {
        space: u32,
        actor: u32,
        peer: Option<u8>,
        pos: [f32; 3],
        rot: [f32; 4],
        sit: bool,
        active: bool,
    },
    Launch { peer: u8, motion: Launch },
    /// Host -> Everyone: how the body of an NPC, of the host's player (the player's own
    /// reference) or of another player (its stand-in's) is thrown, when it lies knocked
    /// down. It knocks nobody down, and is used once. The normal pose stream owns recovery.
    /// Guest -> Host: how the guest's own body is thrown (`actor` the player's reference).
    Shove { actor: u32, velocity: [f32; 3] },
    /// Guest -> Host: throw me out of this car; `peer` and `actor` are not read.
    /// Host -> Everyone: `peer`, or with [`NO_PEER`] the host's `actor`, was thrown out of it
    /// to the side `out` (the level part of a way one long, world; the rest is upwards).
    Throw { vehicle_id: u32, peer: u8, actor: u32, velocity: [f32; 3], spin: [f32; 3], out: [f32; 2] },
    DoorIntent {vehicle_id:u32,door:u32},
    /// Sent by the driver after the replicated trip's fade, before the first new pedals.
    BikeReady {
        vehicle_id: u32,
        door: u32,
        world: u32,
    },
    DoorPlaced {
        vehicle_id: u32,
        world: u32,
        pos: [f32; 3],
        rot: [f32; 4],
    },
    /// Guest -> Host: `pos` ranks seats. The host checks reach against the guest's recent player state.
    Enter { vehicle_id: u32, pos: [f32; 3] },
    /// Guest -> Host: request to exit `vehicle_id`. A guest who travelled retries until the seat clears.
    Leave { vehicle_id: u32 },
    /// Guest -> Host: driving controls while the guest occupies the driver seat of `vehicle_id`.
    DriveInput {
        vehicle_id: u32,
        throttle: f32,
        steer: f32,
        brake: f32,
        handbrake: bool,
    },
    /// Host -> Everyone: host-authoritative chassis pose of `vehicle_id` (game space).
    VehiclePose {
        vehicle_id: u32,
        pos: [f32; 3],
        rot: [f32; 4],
        speed_kmh: f32,
        stamp_ms: u32,
        velocity: [f32; 3],
        contact: Option<(u32, f32, f32)>,
    },
    /// Host -> Everyone: a vehicle's steering and wheels at the `stamp_ms` of its pose. Sent
    /// while a wheel turns or something moved, and now and then for a player who came late.
    Parts { vehicle_id: u32, stamp_ms: u32, parts: PartsWire },
    /// Guest -> Host: current lean, forward (127) to back (-127). Refreshed even at zero.
    RiderWeight { vehicle_id: u32, shift: i8 },
}

fn valid_pos(pos: [f32; 3]) -> bool {
    pos.iter().all(|v| v.is_finite())
        && pos[0].abs() <= WORLD_XY
        && pos[1].abs() <= WORLD_XY
        && pos[2].abs() <= WORLD_Z
}

fn valid_quat(rot: [f32; 4]) -> bool {
    let n2 = rot[0] * rot[0] + rot[1] * rot[1] + rot[2] * rot[2] + rot[3] * rot[3];
    rot.iter().all(|v| v.is_finite()) && n2.is_finite() && (0.5..=1.5).contains(&n2)
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match *self {
            Msg::Parts { vehicle_id, stamp_ms, parts } => {
                w.u8(PARTS).u32(vehicle_id).u32(stamp_ms).u8(parts.steer.to_le_bytes()[0]).u8(parts.count);
                for wheel in parts.wheels.iter().take(usize::from(parts.count)) {
                    for byte in wheel.speed.to_le_bytes().into_iter().chain(wheel.travel.to_le_bytes()) {
                        w.u8(byte);
                    }
                    w.u8(wheel.slip);
                }
            }
            Msg::Throw { vehicle_id, peer, actor, velocity, spin, out } => {
                w.u8(THROW).u32(vehicle_id).u8(peer).u32(actor);
                for n in velocity.into_iter().chain(spin).chain(out) { w.f32(n); }
            }
            Msg::RiderWeight { vehicle_id, shift } => {
                w.u8(RIDER_WEIGHT).u32(vehicle_id).u8(shift.to_le_bytes()[0]);
            }
            Msg::CancelMotion { peer, vehicle, slot } => { w.u8(9).u8(peer).u32(vehicle).u8(slot); }
            Msg::Attachment {
                space,
                actor,
                peer,
                pos,
                rot,
                sit,
                active,
            } => {
                w.u8(ATTACHMENT)
                    .u32(space)
                    .u32(actor)
                    .u8(peer.unwrap_or(u8::MAX))
                    .u8(u8::from(sit))
                    .u8(u8::from(active));
                for x in pos.into_iter().chain(rot) {
                    w.f32(x);
                }
            }
            Msg::Shove { actor, velocity } => {
                w.u8(8).u32(actor);
                for n in velocity { w.f32(n); }
            }
            Msg::Launch { peer, motion } => {
                let flags = u8::from(motion.velocity.is_some())
                    | (u8::from(motion.impulse.is_some()) << 1)
                    | match motion.ragdoll { None => 0, Some(false) => 4, Some(true) => 8 };
                w.u8(7).u8(peer).u8(flags);
                for v in motion.velocity.into_iter().chain(motion.impulse) {
                    for n in v { w.f32(n); }
                }
            }
            Msg::DoorIntent { vehicle_id, door } => {
                w.u8(5).u32(vehicle_id).u32(door);
            }
            Msg::BikeReady {
                vehicle_id,
                door,
                world,
            } => {
                w.u8(BIKE_READY).u32(vehicle_id).u32(door).u32(world);
            }
            Msg::DoorPlaced{vehicle_id,world,pos,rot}=>{
                w.u8(6).u32(vehicle_id).u32(world);
                for x in pos.into_iter().chain(rot){w.f32(x);}
            }
            Msg::Enter { vehicle_id, pos } => {
                w.u8(1).u32(vehicle_id).f32(pos[0]).f32(pos[1]).f32(pos[2]);
            }
            Msg::Leave { vehicle_id } => {
                w.u8(2).u32(vehicle_id);
            }
            Msg::DriveInput {
                vehicle_id,
                throttle,
                steer,
                brake,
                handbrake,
            } => {
                w.u8(3)
                    .u32(vehicle_id)
                    .f32(throttle.clamp(-1.0, 1.0))
                    .f32(steer.clamp(-1.0, 1.0))
                    .f32(brake.clamp(0.0, 1.0))
                    .u8(u8::from(handbrake));
            }
            Msg::VehiclePose {
                vehicle_id,
                pos,
                rot,
                speed_kmh,
                stamp_ms, velocity, contact,
            } => {
                w.u8(4)
                    .u32(vehicle_id)
                    .f32(pos[0])
                    .f32(pos[1])
                    .f32(pos[2])
                    .f32(rot[0])
                    .f32(rot[1])
                    .f32(rot[2])
                    .f32(rot[3])
                    .f32(speed_kmh.clamp(0.0, MAX_SPEED_KMH));
                w.u32(stamp_ms);
                for x in velocity { w.f32(x); }
                if let Some((other, closing, dv)) = contact {
                    w.u32(other).f32(closing).f32(dv);
                } else {
                    w.u32(0);
                }
            }
        }
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Self> {
        let mut r = R(blob);
        let tag = r.u8()?;
        let msg = match tag {
            BIKE_READY => {
                let (vehicle_id, door, world) = (r.u32()?, r.u32()?, r.u32()?);
                if vehicle_id == 0 || door == 0 || world == 0 {
                    return None;
                }
                Msg::BikeReady {
                    vehicle_id,
                    door,
                    world,
                }
            }
            PARTS => {
                let (vehicle_id, stamp_ms) = (r.u32()?, r.u32()?);
                let steer = i8::from_le_bytes([r.u8()?]);
                let count = r.u8()?;
                if vehicle_id == 0 || steer == i8::MIN || usize::from(count) > MAX_WHEELS {
                    return None;
                }
                let mut parts = PartsWire { steer, count, ..PartsWire::default() };
                for wheel in parts.wheels.iter_mut().take(usize::from(count)) {
                    let speed = i16::from_le_bytes([r.u8()?, r.u8()?]);
                    let travel = i16::from_le_bytes([r.u8()?, r.u8()?]);
                    if speed == i16::MIN || travel == i16::MIN {
                        return None;
                    }
                    *wheel = WheelWire { speed, travel, slip: r.u8()? };
                }
                Msg::Parts { vehicle_id, stamp_ms, parts }
            }
            RIDER_WEIGHT => {
                let vehicle_id = r.u32()?;
                let shift = i8::from_le_bytes([r.u8()?]);
                if vehicle_id == 0 || shift == i8::MIN {
                    return None;
                }
                Msg::RiderWeight { vehicle_id, shift }
            }
            THROW => {
                use fnv_phys::movement_mod::{MAX_CHAR_SPEED, clamp_vec3_length};
                let (vehicle_id, peer, actor) = (r.u32()?, r.u8()?, r.u32()?);
                let velocity = clamp_vec3_length([r.f32()?, r.f32()?, r.f32()?], MAX_CHAR_SPEED)?;
                let spin = clamp_vec3_length([r.f32()?, r.f32()?, r.f32()?], fnv_codemod::phase2d::MAX_THROW_SPIN)?;
                let out = [r.f32()?, r.f32()?];
                if vehicle_id == 0 || !out.iter().all(|x| x.abs() <= 1.01) { return None; }
                Msg::Throw { vehicle_id, peer, actor, velocity, spin, out }
            }
            9 => {
                let (peer, vehicle, slot) = (r.u8()?, r.u32()?, r.u8()?);
                if vehicle == 0 || slot >= 16 { return None }
                Msg::CancelMotion { peer, vehicle, slot }
            }
            8 => {
                let actor = r.u32()?;
                let velocity = [r.f32()?, r.f32()?, r.f32()?];
                if actor == 0 || !velocity.iter().all(|x| x.is_finite()) {
                    return None;
                }
                Msg::Shove { actor, velocity }
            }
            7 => {
                let peer = r.u8()?;
                let flags = r.u8()?;
                if peer == 0 || !(1..=11).contains(&flags) {
                    return None;
                }
                let mut vector = || {
                    let v = [r.f32()?, r.f32()?, r.f32()?];
                    v.iter().all(|x| x.is_finite()).then_some(v)
                };
                let velocity = if flags & 1 != 0 { Some(vector()?) } else { None };
                let impulse = if flags & 2 != 0 { Some(vector()?) } else { None };
                let ragdoll = (flags & 12 != 0).then_some(flags & 8 != 0);
                Msg::Launch { peer, motion: Launch { velocity, impulse, ragdoll } }
            }
            5=>{
                let vehicle_id=r.u32()?;let door=r.u32()?;
                if vehicle_id==0||door==0{return None}
                Msg::DoorIntent{vehicle_id,door}
            }
            6=>{
                let vehicle_id=r.u32()?;let world=r.u32()?;
                let pos=[r.f32()?,r.f32()?,r.f32()?];let rot=[r.f32()?,r.f32()?,r.f32()?,r.f32()?];
                if vehicle_id==0||world==0||!valid_pos(pos)||!valid_quat(rot){return None}
                Msg::DoorPlaced{vehicle_id,world,pos,rot}
            }
            1 => {
                let vehicle_id = r.u32()?;
                let pos = [r.f32()?, r.f32()?, r.f32()?];
                if vehicle_id == 0 || !valid_pos(pos) {
                    return None;
                }
                Msg::Enter { vehicle_id, pos }
            }
            2 => {
                let vehicle_id = r.u32()?;
                if vehicle_id == 0 {
                    return None;
                }
                Msg::Leave { vehicle_id }
            }
            3 => {
                let vehicle_id = r.u32()?;
                let throttle = r.f32()?;
                let steer = r.f32()?;
                let brake = r.f32()?;
                let hb = r.u8()?;
                if vehicle_id == 0
                    || !(-1.0..=1.0).contains(&throttle)
                    || !(-1.0..=1.0).contains(&steer)
                    || !(0.0..=1.0).contains(&brake)
                    || hb > 1
                {
                    return None;
                }
                Msg::DriveInput {
                    vehicle_id,
                    throttle,
                    steer,
                    brake,
                    handbrake: hb == 1,
                }
            }
            4 => {
                let vehicle_id = r.u32()?;
                let pos = [r.f32()?, r.f32()?, r.f32()?];
                let rot = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                let speed_kmh = r.f32()?;
                let stamp_ms = r.u32()?;
                let velocity = [r.f32()?, r.f32()?, r.f32()?];
                if velocity.iter().any(|x| !x.is_finite() || x.abs() > 100_000.0) {
                    return None;
                }
                let contact = match r.u32()? {
                    0 => None,
                    other => {
                        let closing = r.f32()?;
                        let dv = r.f32()?;
                        if !(0.0..=2000.0).contains(&closing) || !(0.0..=2000.0).contains(&dv) {
                            return None;
                        }
                        Some((other, closing, dv))
                    }
                };
                if vehicle_id == 0
                    || !valid_pos(pos)
                    || !valid_quat(rot)
                    || !speed_kmh.is_finite()
                    || !(0.0..=MAX_SPEED_KMH).contains(&speed_kmh)
                {
                    return None;
                }
                Msg::VehiclePose {
                    vehicle_id,
                    pos,
                    rot,
                    speed_kmh,
                    stamp_ms, velocity, contact,
                }
            }
            ATTACHMENT => {
                let space = r.u32()?;
                let actor = r.u32()?;
                let peer = r.u8()?;
                let sit = r.u8()?;
                let active = r.u8()?;
                let pos = [r.f32()?, r.f32()?, r.f32()?];
                let rot = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                if actor == 0 || sit > 1 || active > 1 || !valid_pos(pos) || !valid_quat(rot) {
                    return None;
                }
                Msg::Attachment {
                    space,
                    actor,
                    peer: (peer != u8::MAX).then_some(peer),
                    pos,
                    rot,
                    sit: sit == 1,
                    active: active == 1,
                }
            }
            _ => return None,
        };
        r.done().then_some(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seat_refusal_truncates_at_a_utf8_boundary() {
        let reason = "é".repeat(128);
        let bytes = EnterRefused {
            vehicle_id: 7,
            reason: &reason,
        }
        .encode();
        assert_eq!(EnterRefused::decode(&bytes).unwrap().reason, &reason[..254]);
    }

    #[test]
    fn rig_seat_adds_no_local_handle_and_cannot_grant_a_seat() {
        let mut binding = SeatBinding {
            space: 3, actor: 20, peer: Some(0),
            socket: Some(RigSeat {
                owner: "mount".into(), bone: Some("Saddle".into()),
                offset: [0., -11., 26.], turn: [0., 0., 1., 0.],
            }),
        };
        let bytes = binding.encode();
        assert_eq!(bytes[0], 17);
        assert_eq!(SeatBinding::decode(&bytes), Some(binding.clone()));
        assert_eq!(Msg::decode(&bytes), None);
        for n in 0..bytes.len() {
            assert!(SeatBinding::decode(&bytes[..n]).is_none());
        }
        binding.socket.as_mut().unwrap().turn = [0., 0., 0., 1.1];
        assert!(SeatBinding::decode(&binding.encode()).is_none());
        let mut bad = bytes;
        bad.push(0);
        assert!(SeatBinding::decode(&bad).is_none());
        binding.socket.as_mut().unwrap().turn = [0.; 4];
        assert!(SeatBinding::decode(&binding.encode()).is_none());
        binding.socket.as_mut().unwrap().bone = Some(String::new());
        assert!(SeatBinding::decode(&binding.encode()).unwrap().socket.is_none());
        binding.socket = None;
        assert_eq!(SeatBinding::decode(&binding.encode()), Some(binding));
    }

    #[test]
    fn walker_requires_host_space_and_whole_unambiguous_packet() {
        let grant = WalkerGrant { space: 9, peer: 0, ticket: 42, owner: "deck".into(), active: true };
        let mut bytes = grant.encode();
        assert_eq!(bytes[0], 16);
        assert_eq!(WalkerGrant::decode(0, 9, &bytes), Some(grant));
        assert!(Msg::decode(&bytes).is_none() && SeatBinding::decode(&bytes).is_none());
        assert!(WalkerGrant::decode(1, 9, &bytes).is_none());
        assert!(WalkerGrant::decode(0, 8, &bytes).is_none());
        for n in 0..bytes.len() { assert!(WalkerGrant::decode(0, 9, &bytes[..n]).is_none()); }
        bytes.push(0);
        assert!(WalkerGrant::decode(0, 9, &bytes).is_none());
        bytes.pop();
        *bytes.last_mut().unwrap() = 2;
        assert!(WalkerGrant::decode(0, 9, &bytes).is_none());
    }

    fn car_parts() -> PartsWire {
        PartsWire::new(-1.0, (0..4).map(|i| WheelMotion {
            speed: -77.7 * i as f32, travel: 4.25 * i as f32, slip: 0.5, grounded: i != 2,
        }))
    }

    #[test]
    fn round_trip_vehicle_seat_messages() {
        let msgs = [
            Msg::CancelMotion {
                peer: 1,
                vehicle: 7,
                slot: 9,
            },
            Msg::DoorIntent {
                vehicle_id: 1,
                door: 2,
            },
            Msg::BikeReady {
                vehicle_id: 7,
                door: 42,
                world: 1,
            },
            Msg::DoorPlaced {
                vehicle_id: 1, world: 3, pos: [0.; 3], rot: [0., 0., 0., 1.],
            },
            Msg::Attachment {
                space: 37,
                actor: 42,
                peer: Some(0),
                pos: [1.; 3],
                rot: [0., 0., 0., 1.],
                sit: false,
                active: true,
            },
            Msg::Shove { actor: 42, velocity: [-50.0, 20.0, 100.0] },
            Msg::Throw {
                vehicle_id: 0x1234_5678,
                peer: NO_PEER,
                actor: 42,
                velocity: [-170.0, 1800.0, 80.0],
                spin: [0.0, -3.0, 0.5],
                out: [-1.0, 0.0],
            },
            Msg::Launch { peer: 2, motion: Launch {
                velocity: Some([-200.0, 100.0, 450.0]),
                impulse: Some([50.0, 0.0, 40.0]),
                ragdoll: Some(true),
            } },
            Msg::Enter {
                vehicle_id: 0x1234_5678,
                pos: [100.0, -250.5, 42.0],
            },
            Msg::Leave {
                vehicle_id: 0x1234_5678,
            },
            Msg::DriveInput {
                vehicle_id: 0x1234_5678,
                throttle: 0.75,
                steer: -0.5,
                brake: 0.0,
                handbrake: true,
            },
            Msg::VehiclePose {
                vehicle_id: 0xABCD_0001,
                pos: [500.0, 600.0, 80.0],
                rot: [0.0, 0.0, 0.0, 1.0],
                speed_kmh: 64.5,
                stamp_ms: 100, velocity: [0.0, -250.0, 0.0], contact: Some((2, 20.0, 10.0)),
            },
            Msg::VehiclePose {
                vehicle_id: 1,
                pos: [0.0; 3],
                rot: [0.0, 0.0, 0.0, 1.0],
                speed_kmh: 0.0,
                stamp_ms: 101,
                velocity: [0.0; 3],
                contact: None,
            },
            Msg::Parts { vehicle_id: 7, stamp_ms: 101, parts: car_parts() },
            Msg::RiderWeight { vehicle_id: 7, shift: -127 },
        ];
        // Both VehiclePose payloads use tag 4, with and without contact.
        let expected = [9, 5, 18, 6, 11, 8, THROW, 7, 1, 2, 3, 4, 4, 12, 13];
        assert_eq!(RIG_COLLISION, 10);
        assert_eq!(msgs.len(), expected.len());
        for (m, tag) in msgs.into_iter().zip(expected) {
            let enc = m.encode();
            assert_eq!(enc[0], tag, "wrong seat tag for {m:?}");
            assert_eq!(Msg::decode(&enc), Some(m), "round-trip failed for {m:?}");
        }
    }

    #[test]
    fn steering_and_wheels_go_across_within_a_step() {
        let sent = [
            WheelMotion { speed: 463.0, travel: 21.3, slip: 1.0, grounded: true },
            WheelMotion { speed: -0.5, travel: -2.52, slip: 0.31, grounded: false },
        ];
        let seen = PartsWire::new(0.337, sent).open();
        assert!((seen.steer - 0.337).abs() < 0.005 && seen.count == 2);
        for (a, b) in sent.iter().zip(&seen.wheels) {
            assert!((a.speed - b.speed).abs() <= SPEED_STEP && (a.travel - b.travel).abs() <= TRAVEL_STEP, "{b:?}");
            assert!((a.slip - b.slip).abs() < 0.005 && a.grounded == b.grounded, "{b:?}");
        }
        // Out of range and not a number: held at the ends, never a wild turn.
        let wild = PartsWire::new(9.0, [WheelMotion { speed: f32::INFINITY, travel: f32::NAN, ..Default::default() }; 12]);
        assert_eq!(wild.open().steer, 1.0);
        assert_eq!(wild.open().count, MAX_WHEELS);
        assert!(wild.open().wheels.iter().all(|w| w.speed < 656.0 && w.travel == 0.0));
        assert!(Msg::decode(&Msg::Parts { vehicle_id: 1, stamp_ms: 1, parts: wild }.encode()).is_some());
    }

    #[test]
    fn a_standing_car_is_not_sent_for_the_flutter_of_its_springs() {
        let at = |steer: f32, travel: f32, speed: f32| {
            PartsWire::new(steer, [WheelMotion { speed, travel, grounded: true, ..Default::default() }])
        };
        let last = at(0.0, 5.0, 0.0);
        assert!(!last.shifted(&at(0.0, 5.04, 0.0)) && !last.turning());
        assert!(last.shifted(&at(0.0, 5.2, 0.0)));
        assert!(last.shifted(&at(0.1, 5.0, 0.0)));
        assert!(last.shifted(&at(0.0, 5.0, 1.0)) && at(0.0, 5.0, 1.0).turning());
        // Nor for wheels that creep on the spot, either way round.
        for creep in [0.06, -0.2] {
            assert!(!last.shifted(&at(0.0, 5.0, creep)) && !at(0.0, 5.0, creep).turning());
        }
    }

    #[test]
    fn bad_steering_and_wheels_are_refused() {
        let good = Msg::Parts { vehicle_id: 7, stamp_ms: 5, parts: car_parts() }.encode();
        assert_eq!(good.len(), 11 + 4 * 5);
        assert!(Msg::decode(&good[..good.len() - 1]).is_none(), "cut short");
        assert!(Msg::decode(&[good.as_slice(), &[0]].concat()).is_none(), "too long");
        let with = |at: usize, bytes: &[u8]| {
            let mut bad = good.clone();
            bad[at..at + bytes.len()].copy_from_slice(bytes);
            Msg::decode(&bad)
        };
        assert!(with(1, &[0; 4]).is_none(), "no vehicle");
        assert!(with(9, &[128]).is_none(), "steering past its end");
        assert!(with(10, &[9]).is_none(), "more wheels than a vehicle has");
        assert!(with(11, &[0, 128]).is_none(), "wheel speed past its end");
        assert!(with(13, &[0, 128]).is_none(), "wheel travel past its end");
        assert!(Msg::decode(&Msg::RiderWeight { vehicle_id: 0, shift: 1 }.encode()).is_none());
        assert!(Msg::decode(&Msg::RiderWeight { vehicle_id: 7, shift: i8::MIN }.encode()).is_none());
        // How a build without a message takes one: the tag is not known, the message is dropped.
        let mut unknown = good;
        unknown[0] = 200;
        assert!(Msg::decode(&unknown).is_none());
    }

    #[test]
    fn rejects_invalid_vehicle_seat_messages() {
        assert_eq!(Msg::decode(&[7, 1, 12]), None);
        assert_eq!(Msg::decode(&[7, 1, 1]), None);
        assert_eq!(Msg::decode(&Msg::Launch {
            peer: 1, motion: Launch { velocity: Some([f32::NAN; 3]), ..Default::default() },
        }.encode()), None);
        assert!(Msg::decode(&[]).is_none());
        assert!(Msg::decode(&Msg::Leave { vehicle_id: 0 }.encode()).is_none());
        assert!(Msg::decode(&Msg::Enter {
            vehicle_id: 1,
            pos: [f32::NAN, 0.0, 0.0],
        }
        .encode())
        .is_none());
        let mut bad_hb = Msg::DriveInput {
            vehicle_id: 1,
            throttle: 0.0,
            steer: 0.0,
            brake: 0.0,
            handbrake: false,
        }
        .encode();
        *bad_hb.last_mut().unwrap() = 2;
        assert!(Msg::decode(&bad_hb).is_none());
        assert!(Msg::decode(&Msg::VehiclePose {
            vehicle_id: 1,
            pos: [0.0; 3],
            rot: [0.0; 4],
            speed_kmh: 10.0,
            stamp_ms: 0, velocity: [0.0; 3], contact: None,
        }
        .encode())
        .is_none());
    }
}
