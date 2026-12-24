//! Code-mod vehicles between players (#8855): the messages, with no world in them.
//!
//! The host runs every vehicle its mods made. A guest that negotiated
//! [`VEHICLES_FEATURE`](crate::net::VEHICLES_FEATURE) is told which there are
//! ([`VehicleMsg::List`], [`VehicleMsg::Record`]) and where they are ([`VehicleMsg::Motion`]),
//! and asks for the rest: a seat, to get off, the controls while it drives, and what it takes
//! from or puts into a trunk. The host decides each.
//!
//! **Lanes.** `Motion` and `Controls` go over the code mods' unreliable datagram
//! ([`crate::net::Session::send_codemod_unreliable`]): the newest wins.
//! Everything else is an item of the reliable stream of the kind [`VEHICLE_REL`]. Both start
//! with that byte, which is no tag of a [`crate::codemod_net::CodemodWireMsg`].
//!
//! **Trunks** speak [`crate::loot`]'s messages, its reference being the vehicle's network id:
//! a trunk is a container made while playing, so the two games have no reference in common.
//!
//! Every list is bounded, every number finite, every place inside the world; a message that
//! is not, or has bytes left over, does not parse. [design]

use crate::guard::{WORLD_XY, WORLD_Z};
use crate::loot::{pack_loot, unpack_loot, Loot};

/// The reliable item kind, and the first byte of the datagrams [design: the second of the
/// code mods' range, 0x60-0x6F].
pub const VEHICLE_REL: u8 = 0x61;
/// The most vehicles a [`VehicleMsg::List`] names [design: the physics world's own limit].
pub const VEHICLES_MAX: usize = 128;
/// The most seats and wheels a vehicle has (`fnv_codemod::phase2d`'s limits).
pub const SEATS_MAX: usize = 8;
pub const WHEELS_MAX: usize = 8;
/// The longest mod id and vehicle key.
pub const KEY_MAX: usize = 128;
/// The fastest a vehicle is said to move or turn, on an axis [design: over what the physics
/// allows, 120 m/s (8,400 units a second) and 12 rad/s].
const SPEED_MAX: f32 = 20_000.0;
const TURN_MAX: f32 = 50.0;
/// A wheel's travel is sent in hundredths of a unit, its slip in thousandths.
const TRAVEL_STEP: f32 = 0.01;
const SLIP_STEP: f32 = 0.001;

const TAG_LIST: u8 = 1;
const TAG_RECORD: u8 = 2;
const TAG_MOTION: u8 = 3;
const TAG_SEAT: u8 = 4;
const TAG_LEAVE: u8 = 5;
const TAG_CONTROLS: u8 = 6;
const TAG_TRUNK: u8 = 7;

/// Who sits in a seat, as every player's game can name them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Occupant {
    #[default]
    Empty,
    /// A player, by their id in the session.
    Player(u8),
    /// One of the host's actors, by its reference.
    Actor(u32),
}

/// What a driver does, each within -1 to 1 (`brake` 0 to 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    pub throttle: f32,
    pub steer: f32,
    pub brake: f32,
    pub handbrake: bool,
    pub pitch: f32,
    pub roll: f32,
    pub lift: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wheel {
    pub grounded: bool,
    pub slip: f32,
    pub travel: f32,
    pub spin_rad: f32,
}

/// Where a vehicle is and what it does, on the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Motion {
    pub net: u32,
    /// The host's clock when it was there, milliseconds; it wraps. The newest wins.
    pub at: u32,
    /// The interior cell or worldspace it is in.
    pub space: u32,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub linear_vel: [f32; 3],
    pub angular_vel: [f32; 3],
    pub rpm: f32,
    pub altitude: f32,
    pub submerged: f32,
    pub wheels: Vec<Wheel>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VehicleMsg {
    /// Host: every vehicle there is; one a guest has that is not named here is gone.
    List { nets: Vec<u32> },
    /// Host: what a vehicle is and who sits in it. `spec` is a fingerprint of its definition:
    /// a guest whose mod defines it otherwise leaves it alone.
    Record { net: u32, mod_id: String, key: String, spec: u64, seats: Vec<Occupant> },
    /// Host, unreliable.
    Motion(Motion),
    /// Guest: may I sit there. The answer is the vehicle's `Record`.
    Seat { net: u32, seat: u8 },
    /// Guest: I get off.
    Leave { net: u32 },
    /// Guest, unreliable: what I do at the wheel.
    Controls { net: u32, seq: u32, controls: Controls },
    /// Either way: a trunk's contents ([`crate::loot`]), its reference the vehicle's `net`.
    Trunk(Loot),
}

/// Whether a reliable item or a datagram is one of these.
pub fn is_vehicle_msg(bytes: &[u8]) -> bool {
    bytes.first() == Some(&VEHICLE_REL)
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, tail) = self.0.split_first_chunk::<N>()?;
        self.0 = tail;
        Some(*head)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }
    fn i8(&mut self) -> Option<i8> {
        self.u8().map(|b| b as i8)
    }
    fn i16(&mut self) -> Option<i16> {
        self.take().map(i16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }
    /// A number of at most `max` in size.
    fn f32(&mut self, max: f32) -> Option<f32> {
        self.take().map(f32::from_le_bytes).filter(|v| v.is_finite() && v.abs() <= max)
    }
    fn vec3(&mut self, max: f32) -> Option<[f32; 3]> {
        Some([self.f32(max)?, self.f32(max)?, self.f32(max)?])
    }
    fn key(&mut self) -> Option<String> {
        let n = usize::from(self.u8()?);
        if n == 0 || n > KEY_MAX || n > self.0.len() {
            return None;
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        std::str::from_utf8(head).ok().map(str::to_owned)
    }
    fn controls(&mut self) -> Option<Controls> {
        // -128 is no value a sender writes.
        let mut axis = || self.i8().filter(|&v| v != i8::MIN).map(|v| f32::from(v) / 127.0);
        let (throttle, steer, brake, pitch, roll, lift) = (axis()?, axis()?, axis()?, axis()?, axis()?, axis()?);
        let handbrake = self.flag()?;
        (brake >= 0.0).then_some(Controls { throttle, steer, brake, handbrake, pitch, roll, lift })
    }
    fn flag(&mut self) -> Option<bool> {
        match self.u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

fn put_f32s(b: &mut Vec<u8>, vals: &[f32]) {
    for v in vals {
        b.extend_from_slice(&v.to_le_bytes());
    }
}

fn put_key(b: &mut Vec<u8>, s: &str) -> Option<()> {
    if s.is_empty() || s.len() > KEY_MAX {
        return None;
    }
    b.push(s.len() as u8);
    b.extend_from_slice(s.as_bytes());
    Some(())
}

fn put_controls(b: &mut Vec<u8>, c: &Controls) {
    for v in [c.throttle, c.steer, c.brake.max(0.0), c.pitch, c.roll, c.lift] {
        // NaN casts to 0.
        b.push((v.clamp(-1.0, 1.0) * 127.0).round() as i8 as u8);
    }
    b.push(u8::from(c.handbrake));
}

fn unit(q: [f32; 4]) -> bool {
    let n: f32 = q.iter().map(|v| v * v).sum();
    (0.98..=1.02).contains(&n)
}

fn in_world(p: [f32; 3]) -> bool {
    p[0].abs() <= WORLD_XY && p[1].abs() <= WORLD_XY && p[2].abs() <= WORLD_Z
}

impl VehicleMsg {
    /// Whether it is the host's to send, not a guest's.
    pub fn from_host(&self) -> bool {
        match self {
            Self::List { .. } | Self::Record { .. } | Self::Motion(_) => true,
            Self::Seat { .. } | Self::Leave { .. } | Self::Controls { .. } => false,
            Self::Trunk(l) => matches!(l, Loot::Stock { .. } | Loot::Result { .. } | Loot::Delta { .. } | Loot::Refused { .. }),
        }
    }

    /// Whether it goes over the datagram, not the reliable stream.
    pub fn unreliable(&self) -> bool {
        matches!(self, Self::Motion(_) | Self::Controls { .. })
    }

    /// None: a list is too long or a name does not fit. A `Motion` with a number that is not
    /// finite is written, and refused where it arrives.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut b = vec![VEHICLE_REL];
        match self {
            Self::List { nets } => {
                if nets.len() > VEHICLES_MAX {
                    return None;
                }
                b.extend([TAG_LIST, nets.len() as u8]);
                for n in nets {
                    b.extend(n.to_le_bytes());
                }
            }
            Self::Record { net, mod_id, key, spec, seats } => {
                if seats.len() > SEATS_MAX {
                    return None;
                }
                b.push(TAG_RECORD);
                b.extend(net.to_le_bytes());
                put_key(&mut b, mod_id)?;
                put_key(&mut b, key)?;
                b.extend(spec.to_le_bytes());
                b.push(seats.len() as u8);
                for s in seats {
                    let (kind, id) = match *s {
                        Occupant::Empty => (0u8, 0),
                        Occupant::Player(p) => (1, u32::from(p)),
                        Occupant::Actor(r) => (2, r),
                    };
                    b.push(kind);
                    b.extend(id.to_le_bytes());
                }
            }
            Self::Motion(m) => {
                if m.wheels.len() > WHEELS_MAX {
                    return None;
                }
                b.push(TAG_MOTION);
                b.extend(m.net.to_le_bytes());
                b.extend(m.at.to_le_bytes());
                b.extend(m.space.to_le_bytes());
                put_f32s(&mut b, &m.pos);
                put_f32s(&mut b, &m.rot);
                put_f32s(&mut b, &m.linear_vel);
                put_f32s(&mut b, &m.angular_vel);
                put_f32s(&mut b, &[m.rpm, m.altitude, m.submerged]);
                b.push(m.wheels.len() as u8);
                for w in &m.wheels {
                    b.push(u8::from(w.grounded));
                    b.extend(((w.slip / SLIP_STEP).round() as i16).to_le_bytes());
                    b.extend(((w.travel / TRAVEL_STEP).round() as i16).to_le_bytes());
                    // A whole number of turns off is the same wheel, and keeps the number small.
                    let spin = w.spin_rad % std::f32::consts::TAU;
                    put_f32s(&mut b, &[spin]);
                }
            }
            Self::Seat { net, seat } => {
                b.push(TAG_SEAT);
                b.extend(net.to_le_bytes());
                b.push(*seat);
            }
            Self::Leave { net } => {
                b.push(TAG_LEAVE);
                b.extend(net.to_le_bytes());
            }
            Self::Controls { net, seq, controls } => {
                b.push(TAG_CONTROLS);
                b.extend(net.to_le_bytes());
                b.extend(seq.to_le_bytes());
                put_controls(&mut b, controls);
            }
            Self::Trunk(l) => {
                b.push(TAG_TRUNK);
                b.extend(pack_loot(l));
            }
        }
        Some(b)
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader(bytes);
        if r.u8()? != VEHICLE_REL {
            return None;
        }
        let msg = match r.u8()? {
            TAG_LIST => {
                let n = usize::from(r.u8()?);
                if n > VEHICLES_MAX {
                    return None;
                }
                Self::List { nets: (0..n).map(|_| r.u32()).collect::<Option<_>>()? }
            }
            TAG_RECORD => {
                let (net, mod_id, key, spec) = (r.u32()?, r.key()?, r.key()?, r.u64()?);
                let n = usize::from(r.u8()?);
                if n > SEATS_MAX {
                    return None;
                }
                let mut seats = Vec::with_capacity(n);
                for _ in 0..n {
                    seats.push(match (r.u8()?, r.u32()?) {
                        (0, 0) => Occupant::Empty,
                        (1, id) => Occupant::Player(u8::try_from(id).ok()?),
                        (2, id) if id != 0 => Occupant::Actor(id),
                        _ => return None,
                    });
                }
                Self::Record { net, mod_id, key, spec, seats }
            }
            TAG_MOTION => {
                let (net, at, space) = (r.u32()?, r.u32()?, r.u32()?);
                let pos = r.vec3(WORLD_XY)?;
                let rot = [r.f32(1.1)?, r.f32(1.1)?, r.f32(1.1)?, r.f32(1.1)?];
                if !in_world(pos) || !unit(rot) {
                    return None;
                }
                let (linear_vel, angular_vel) = (r.vec3(SPEED_MAX)?, r.vec3(TURN_MAX)?);
                let (rpm, altitude, submerged) = (r.f32(1e6)?, r.f32(1e6)?, r.f32(1e6)?);
                let n = usize::from(r.u8()?);
                if n > WHEELS_MAX {
                    return None;
                }
                let mut wheels = Vec::with_capacity(n);
                for _ in 0..n {
                    wheels.push(Wheel {
                        grounded: r.flag()?,
                        slip: f32::from(r.i16()?) * SLIP_STEP,
                        travel: f32::from(r.i16()?) * TRAVEL_STEP,
                        spin_rad: r.f32(std::f32::consts::TAU).filter(|s| s.abs() < std::f32::consts::TAU)?,
                    });
                }
                Self::Motion(Motion { net, at, space, pos, rot, linear_vel, angular_vel, rpm, altitude, submerged, wheels })
            }
            TAG_SEAT => Self::Seat { net: r.u32()?, seat: r.u8().filter(|&s| usize::from(s) < SEATS_MAX)? },
            TAG_LEAVE => Self::Leave { net: r.u32()? },
            TAG_CONTROLS => Self::Controls { net: r.u32()?, seq: r.u32()?, controls: r.controls()? },
            TAG_TRUNK => return unpack_loot(r.0).map(Self::Trunk),
            _ => return None,
        };
        r.0.is_empty().then_some(msg)
    }
}

/// Whether the count or clock `new` is later than `old`, over the wrap.
pub fn newer(new: u32, old: u32) -> bool {
    new != old && new.wrapping_sub(old) < u32::MAX / 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemod_net::CodemodWireMsg;

    fn motion() -> Motion {
        Motion {
            net: 7,
            at: 41,
            space: 0xDA726,
            pos: [-68_000.0, 5_000.5, 8_500.0],
            rot: [0.0, 0.0, 0.6, 0.8],
            linear_vel: [900.0, -3.0, 0.0],
            angular_vel: [0.0, 0.0, 0.5],
            rpm: 3_200.0,
            altitude: 20.0,
            submerged: 0.0,
            wheels: vec![Wheel { grounded: true, slip: 0.25, travel: 12.5, spin_rad: 1.5 }; WHEELS_MAX],
        }
    }

    fn all() -> Vec<VehicleMsg> {
        vec![
            VehicleMsg::List { nets: (0..VEHICLES_MAX as u32).collect() },
            VehicleMsg::Record {
                net: 7,
                mod_id: "a-mod".into(),
                key: "a-car".into(),
                spec: u64::MAX - 3,
                seats: vec![Occupant::Player(2), Occupant::Empty, Occupant::Actor(0x0010_4C0C)],
            },
            VehicleMsg::Motion(motion()),
            VehicleMsg::Seat { net: 7, seat: 1 },
            VehicleMsg::Leave { net: 7 },
            VehicleMsg::Controls { net: 7, seq: 9, controls: Controls { brake: 1.0, steer: -1.0, handbrake: true, ..Controls::default() } },
            VehicleMsg::Trunk(Loot::Request { reference: 7, moves: vec![(0xF, -3)] }),
        ]
    }

    #[test]
    fn every_message_reads_back_and_fits_its_lane() {
        for msg in all() {
            let b = msg.encode().unwrap();
            assert!(is_vehicle_msg(&b));
            let max = if msg.unreliable() { crate::codemod_net::CODEMOD_UNREL_MAX } else { crate::rel::ITEM_MAX };
            assert!(b.len() <= max, "{msg:?} is {} bytes", b.len());
            match (&msg, VehicleMsg::decode(&b).unwrap()) {
                (VehicleMsg::Motion(a), VehicleMsg::Motion(b)) => {
                    assert_eq!((a.net, a.at, a.space, a.pos, a.rot), (b.net, b.at, b.space, b.pos, b.rot));
                    for (a, b) in a.wheels.iter().zip(&b.wheels) {
                        assert!((a.travel - b.travel).abs() <= TRAVEL_STEP && (a.slip - b.slip).abs() <= SLIP_STEP);
                    }
                }
                (a, b) => assert_eq!(*a, b),
            }
        }
    }

    #[test]
    fn a_message_cut_short_or_with_more_behind_it_does_not_parse() {
        for msg in all() {
            let mut b = msg.encode().unwrap();
            for end in 0..b.len() {
                assert_eq!(VehicleMsg::decode(&b[..end]), None, "{msg:?} at {end}");
            }
            b.push(0);
            assert_eq!(VehicleMsg::decode(&b), None);
        }
    }

    #[test]
    fn a_motion_outside_the_world_or_not_finite_is_refused() {
        let bad = |f: &dyn Fn(&mut Motion)| {
            let mut m = motion();
            f(&mut m);
            assert_eq!(VehicleMsg::decode(&VehicleMsg::Motion(m).encode().unwrap()), None);
        };
        bad(&|m| m.pos[0] = f32::NAN);
        bad(&|m| m.pos[2] = WORLD_Z * 2.0);
        bad(&|m| m.rot = [0.0; 4]);
        bad(&|m| m.linear_vel[1] = f32::INFINITY);
        bad(&|m| m.angular_vel[2] = TURN_MAX * 2.0);
    }

    #[test]
    fn lists_over_their_limit_are_not_written() {
        assert_eq!(VehicleMsg::List { nets: vec![0; VEHICLES_MAX + 1] }.encode(), None);
        let long = VehicleMsg::Record { net: 1, mod_id: "m".repeat(KEY_MAX + 1), key: "k".into(), spec: 0, seats: vec![] };
        assert_eq!(long.encode(), None);
        assert_eq!(VehicleMsg::Motion(Motion { wheels: vec![Wheel::default(); WHEELS_MAX + 1], ..motion() }).encode(), None);
    }

    #[test]
    fn only_the_host_says_what_there_is() {
        let host: Vec<bool> = all().iter().map(VehicleMsg::from_host).collect();
        assert_eq!(host, [true, true, true, false, false, false, false]);
        assert!(VehicleMsg::Trunk(Loot::Refused { reference: 1 }).from_host());
    }

    /// The two share the datagram: neither reads the other's.
    #[test]
    fn a_mods_own_datagram_is_not_a_vehicle_message() {
        let b = VehicleMsg::Motion(motion()).encode().unwrap();
        assert_eq!(CodemodWireMsg::decode_unreliable(&b), None);
    }

    #[test]
    fn counts_wrap() {
        assert!(newer(2, 1) && !newer(1, 2) && !newer(1, 1));
        assert!(newer(1, u32::MAX) && !newer(u32::MAX, 1));
    }
}
