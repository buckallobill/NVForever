//! Wire messages for co-op mod vehicle passenger seating and remote driving
//! (`crate::coop_tables::game::VEHICLE_SEATS`).
//!
//! - Guests send [`Msg::Enter`], [`Msg::Leave`], and [`Msg::DriveInput`] to the host
//!   (`table = 0`).
//! - The host broadcasts [`Msg::VehiclePose`] (`table = game::EVERYONE`) for occupied
//!   or moving mod vehicles so guests' local rendered vehicles track host-authoritative
//!   physics cleanly.
//! - Seat assignments themselves ride on `nvf_coop::net::PlayerState::vehicle_seats` so
//!   every client and late joiner receives them automatically.

use crate::coop_tables::{R, W};

// Keep all extensions to the seat channel in the same tag namespace.
// 1..4 vehicle messages, 5..6 doors, 7..8 launch and shove, 12 a bike's bars.
const ATTACHMENT: u8 = 11;
pub const RIG_COLLISION: u8 = 10;
/// World coordinate bound matching `nvf_coop::guard::{WORLD_XY, WORLD_Z}`.
const WORLD_XY: f32 = 1_000_000.0;
const WORLD_Z: f32 = 100_000.0;
const MAX_SPEED_KMH: f32 = 500.0;
const BIKE_BARS: u8 = 12;
/// The farthest bars turn on the wire, radians: past the 25 degrees a bike's lock allows.
const BARS_MOST: f32 = 30.0_f32.to_radians();

/// Bars turned `angle` radians, as [`Msg::BikeBars`] carries them (steps of about 0.24 degrees).
pub fn bars_to_wire(angle: f32) -> i8 {
    (angle / BARS_MOST * 127.0).round().clamp(-127.0, 127.0) as i8
}

/// The angle in radians [`bars_to_wire`] sent.
pub fn bars_from_wire(turn: i8) -> f32 {
    f32::from(turn) / 127.0 * BARS_MOST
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
    /// Observer velocity for a host player or NPC. The normal pose stream owns recovery.
    Shove { actor: u32, velocity: [f32; 3] },
    DoorIntent {vehicle_id:u32,door:u32},
    DoorPlaced {vehicle_id:u32,world:u32,pos:[f32;3],rot:[f32;4]},
    /// Guest -> Host: request to enter the nearest free seat of `vehicle_id` from `pos`.
    Enter { vehicle_id: u32, pos: [f32; 3] },
    /// Guest -> Host: request to exit `vehicle_id`.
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
    /// Host -> Everyone: how far a bike's bars are turned ([`bars_from_wire`], positive to the
    /// left) at the `stamp_ms` of its pose. Sent only while they are turned and once when they
    /// are straight again. A build without it drops the tag and draws them straight.
    BikeBars { vehicle_id: u32, stamp_ms: u32, turn: i8 },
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
            Msg::BikeBars { vehicle_id, stamp_ms, turn } => {
                w.u8(BIKE_BARS).u32(vehicle_id).u32(stamp_ms).u8(turn.to_le_bytes()[0]);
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
            Msg::DoorIntent{vehicle_id,door}=>{w.u8(5).u32(vehicle_id).u32(door);}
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
            BIKE_BARS => {
                let (vehicle_id, stamp_ms) = (r.u32()?, r.u32()?);
                let turn = i8::from_le_bytes([r.u8()?]);
                if vehicle_id == 0 || turn == i8::MIN {
                    return None;
                }
                Msg::BikeBars { vehicle_id, stamp_ms, turn }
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
    fn round_trip_vehicle_seat_messages() {
        let msgs = [
            Msg::CancelMotion { peer: 1, vehicle: 7, slot: 9 },
            Msg::DoorIntent { vehicle_id: 1, door: 2 },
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
            Msg::BikeBars { vehicle_id: 7, stamp_ms: 101, turn: -127 },
        ];
        // Both VehiclePose payloads use tag 4, with and without contact.
        let expected = [9, 5, 6, 11, 8, 7, 1, 2, 3, 4, 4, 12];
        assert_eq!(RIG_COLLISION, 10);
        assert_eq!(msgs.len(), expected.len());
        for (m, tag) in msgs.into_iter().zip(expected) {
            let enc = m.encode();
            assert_eq!(enc[0], tag, "wrong seat tag for {m:?}");
            assert_eq!(Msg::decode(&enc), Some(m), "round-trip failed for {m:?}");
        }
    }

    #[test]
    fn bars_go_across_within_a_step_and_bad_ones_are_refused() {
        for degrees in [-25.0_f32, -4.0, 0.0, 0.3, 25.0] {
            let angle = degrees.to_radians();
            assert!((bars_from_wire(bars_to_wire(angle)) - angle).abs() <= BARS_MOST / 254.0 + 1e-6);
        }
        assert_eq!(bars_to_wire(9.0), 127);
        assert_eq!(bars_to_wire(f32::NAN), 0);
        let good = Msg::BikeBars { vehicle_id: 7, stamp_ms: 5, turn: 3 }.encode();
        assert_eq!(good.len(), 10);
        assert!(Msg::decode(&good[..9]).is_none(), "cut short");
        assert!(Msg::decode(&[good.as_slice(), &[0]].concat()).is_none(), "too long");
        assert!(Msg::decode(&Msg::BikeBars { vehicle_id: 0, stamp_ms: 5, turn: 3 }.encode()).is_none());
        assert!(Msg::decode(&Msg::BikeBars { vehicle_id: 7, stamp_ms: 5, turn: i8::MIN }.encode()).is_none());
        // How a build without a message takes one: the tag is not known, the message is dropped.
        assert!(Msg::decode(&[200, 7, 0, 0, 0, 5, 0, 0, 0, 3]).is_none());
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
