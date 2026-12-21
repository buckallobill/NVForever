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

/// World coordinate bound matching `nvf_coop::guard::{WORLD_XY, WORLD_Z}`.
const WORLD_XY: f32 = 1_000_000.0;
const WORLD_Z: f32 = 100_000.0;
const MAX_SPEED_KMH: f32 = 500.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Msg {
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
    },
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
            }
        }
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Self> {
        let mut r = R(blob);
        let tag = r.u8()?;
        let msg = match tag {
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
            },
        ];
        for m in msgs {
            let enc = m.encode();
            assert_eq!(Msg::decode(&enc), Some(m), "round-trip failed for {m:?}");
        }
    }

    #[test]
    fn rejects_invalid_vehicle_seat_messages() {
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
        }
        .encode())
        .is_none());
    }
}
