//! The vehicles of [`super`] shared between players (#8855): what the host's table tells the
//! guests, and how a guest's table follows it. `nvforever`'s `coop::vehicles` carries the
//! messages (`nvf_coop::vehicle_net`).
//!
//! **The host** runs every vehicle, as in single player. Each gets a network id ([`Shared::net`]).
//! A guest in the driver's seat gives the controls; the host's own mod does not while it sits
//! there. A vehicle whose ground is not loaded is held still.
//!
//! **A guest** runs none. Its mod's `spawn_vehicle` makes a handle that waits
//! ([`Shared::waiting`]) until the host has a vehicle of the same mod, key and definition, and
//! then stands for that one: there is never a second car. A host's vehicle no handle stands
//! for yet is in the table too, under a token no mod can hold ([`stand_in_token`]), so it is
//! drawn and solid. Mounts and dismounts of this player are asked of the host
//! ([`Phase2dBridge::coop_requests`]).
//!
//! **What a guest had before** (its own vehicle's place and trunk) is put aside
//! ([`Shared::own`]): a save writes that, and it is back when the session ends.

use super::*;
use nvf_coop::vehicle_net::{newer, Controls, Motion, VehicleMsg, Wheel};

/// How far from a vehicle's box a guest may stand to get in or open its trunk, as the host
/// sees it (game units) [design: the prompt's 150 with room for the guest's late position].
const COOP_USE_REACH: f32 = 400.0;
/// A guest driver not heard for this long (seconds) lets go of the wheel [design: ten of its
/// messages].
const DRIVER_SILENT: f32 = 0.5;
/// How far past its last message a vehicle is carried on (seconds) [design].
const CARRY_MAX: f32 = 0.25;
/// How fast a vehicle is drawn to where the host has it (per second) [design], and the
/// distance (game units) at which it is put there at once.
const FOLLOW_RATE: f32 = 12.0;
const FOLLOW_JUMP: f32 = 400.0;
/// The bit of the tokens the stand-ins no mod has a handle on use: a mod's count up from 1.
const STAND_IN_BIT: u64 = 1 << 63;

/// This game's part in the vehicles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoopRole {
    /// Single player, or a session whose other side does not share vehicles.
    #[default]
    Off,
    Host,
    Guest,
}

/// A guest at the wheel, on the host.
#[derive(Clone, Copy, Debug)]
struct Driver {
    actor: u32,
    seq: Option<u32>,
    heard: f32,
}

/// What a guest's own vehicle was before it stood for the host's.
#[derive(Clone, Debug)]
pub(super) struct Own {
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    trunk_base: Option<u32>,
    pub trunk_id: Option<u32>,
    trunk_world: Option<u64>,
    pub trunk_initialized: bool,
    pub restored_trunk_items: Vec<SavedVehicleTrunkItem>,
}

/// A vehicle's co-op side; nothing of it is set in single player.
#[derive(Clone, Debug, Default)]
pub(super) struct Shared {
    /// The host's id of it. On a guest: the host's vehicle this one stands for.
    pub net: Option<u32>,
    /// A guest's, with no vehicle of the host's to stand for: not drawn, not in the world.
    pub waiting: bool,
    /// A guest's stand-in no mod has a handle on.
    pub unclaimed: bool,
    /// A guest's: it is in the space this player is in, and its place is known.
    pub here: bool,
    pub own: Option<Own>,
    /// The host's: the space it was made in, and whether it is held still.
    space: Option<u32>,
    held: bool,
    /// The session ended while it was held.
    unhold: bool,
    driver: Option<Driver>,
}

/// A vehicle of the host's, as a guest heard of it.
#[derive(Clone, Debug)]
struct Remote {
    mod_id: String,
    key: String,
    spec: u64,
    seats: Vec<Option<u32>>,
    motion: Option<(Motion, f32)>,
    /// This player got off and the host has not said so yet.
    leaving: bool,
    /// The log line about a definition that is not the host's was written.
    told: bool,
}

/// The state's co-op side.
#[derive(Default)]
pub(super) struct CoopVehicles {
    pub role: CoopRole,
    next_net: u32,
    /// The host's: the guests' actors in its world.
    guests: BTreeMap<u8, u32>,
    remotes: BTreeMap<u32, Remote>,
    requests: Vec<VehicleMsg>,
    /// The space this player is in.
    here: u32,
}

/// A vehicle of the host's, for the guests' `Record`: its seats by the host's references.
#[derive(Clone, Debug, PartialEq)]
pub struct CoopRecord {
    pub net: u32,
    pub mod_id: String,
    pub key: String,
    pub spec: u64,
    pub seats: Vec<Option<u32>>,
}

impl Own {
    pub fn trunk(&self) -> Option<(u32, Option<u32>, Option<u64>)> {
        self.trunk_base.map(|b| (b, self.trunk_id, self.trunk_world))
    }
}

fn stand_in_token(net: u32) -> HandleToken {
    HandleToken::new(STAND_IN_BIT | u64::from(net)).expect("not zero")
}

/// What two games' definitions of a vehicle must agree on to share it: its model, its box,
/// its wheels, its seats and its trunk. How it drives is the host's alone. FNV-1a [design].
fn fingerprint(spec: &VehicleSpec) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |bytes: &[u8]| {
        for &b in bytes {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    eat(spec.asset.as_bytes());
    eat(&[0]);
    for v in spec.half_extents {
        eat(&v.to_bits().to_le_bytes());
    }
    for w in &spec.wheels {
        for v in w.mount.into_iter().chain([w.radius]) {
            eat(&v.to_bits().to_le_bytes());
        }
    }
    eat(&[spec.wheels.len() as u8, spec.seats.len() as u8]);
    for s in &spec.seats {
        eat(&[match s.role {
            fnv_codemod::phase2d::SeatRole::Driver => 0,
            fnv_codemod::phase2d::SeatRole::Passenger => 1,
            fnv_codemod::phase2d::SeatRole::Gunner => 2,
        }]);
        for v in s.local_pos.into_iter().chain(s.exit_offset) {
            eat(&v.to_bits().to_le_bytes());
        }
    }
    eat(&[u8::from(spec.trunk_capacity.is_some())]);
    h
}

fn to_wire(c: &VehicleControls) -> Controls {
    Controls { throttle: c.throttle, steer: c.steer, brake: c.brake, handbrake: c.handbrake, pitch: c.pitch, roll: c.roll, lift: c.lift }
}

fn from_wire(c: &Controls) -> VehicleControls {
    VehicleControls { throttle: c.throttle, steer: c.steer, brake: c.brake, handbrake: c.handbrake, pitch: c.pitch, roll: c.roll, lift: c.lift }
}

/// Nobody at the wheel any more.
fn let_go() -> VehicleControls {
    VehicleControls { brake: 1.0, handbrake: true, ..VehicleControls::default() }
}

impl LiveVehicle {
    fn driver_seat(&self) -> Option<usize> {
        self.spec.seats.iter().position(|s| s.role == fnv_codemod::phase2d::SeatRole::Driver)
    }

    /// Whether `actor` is at the wheel.
    fn driven_by(&self, actor: u32) -> bool {
        self.driver_seat().and_then(|i| self.seats.get(i)).is_some_and(|s| *s == Some(actor))
    }

    /// Whether a guest is, on the host: the host's own mod does not steer it then.
    pub(super) fn guest_drives(&self) -> bool {
        self.coop.driver.is_some()
    }

    /// Whether it is this game's own: not a guest's stand-in for the host's, nor waiting.
    pub(super) fn is_local(&self) -> bool {
        self.coop.own.is_none() && !self.coop.unclaimed
    }

    /// Whether a mod or the player can use it now: on a guest, the host has it, it is where
    /// this player is, and a mod has its handle.
    pub(super) fn usable(&self) -> bool {
        self.is_local() || (self.coop.here && !self.coop.unclaimed)
    }

    /// Whether it is drawn and solid.
    pub(super) fn in_world(&self) -> bool {
        self.is_local() || self.coop.here
    }

    /// The host's: held still while the ground under it is not loaded (the host is indoors, or
    /// far away and nobody rides), or it would fall out of the world.
    pub(super) fn hold_off_ground(&mut self, phys: &mut crate::phys::PhysState) {
        if std::mem::take(&mut self.coop.unhold) {
            phys.world.hold_vehicle(self.phys_id, false);
        }
        let Some(space) = self.coop.space else { return };
        let here = match phys.space {
            crate::phys::cells::Space::Interior(c) => c,
            crate::phys::cells::Space::Exterior => phys.worldspace,
        };
        let hold = space != here || !phys.ready_at(self.last_state.pos);
        if hold != self.coop.held && phys.world.hold_vehicle(self.phys_id, hold) {
            self.coop.held = hold;
        }
    }

    fn distance(&self, feet: [f32; 3]) -> f32 {
        let q = Quat::from_array(self.last_state.rot);
        let q = if q.length_squared() > 1e-8 { q.normalize() } else { Quat::IDENTITY };
        let p = q.inverse() * (Vec3::from_array(feet) - Vec3::from_array(self.last_state.pos));
        let he = Vec3::from_array(self.spec.half_extents).abs();
        (p - p.clamp(-he, he)).length()
    }

    /// Follow the host's vehicle: carried on by its speed, and drawn to where the host has it.
    fn follow(&mut self, m: &Motion, age: f32, dt: f32) {
        let age = age.clamp(0.0, CARRY_MAX);
        let (vel, spin) = (Vec3::from_array(m.linear_vel), Vec3::from_array(m.angular_vel));
        let to = Vec3::from_array(m.pos) + vel * age;
        let to_rot = (Quat::from_scaled_axis(spin * age) * Quat::from_array(m.rot)).normalize();
        let mut at = Vec3::from_array(self.last_state.pos);
        let mut rot = Quat::from_array(self.last_state.rot);
        if !self.coop.here || at.distance(to) > FOLLOW_JUMP || rot.length_squared() < 1e-8 {
            (at, rot) = (to, to_rot);
        } else {
            let k = 1.0 - (-FOLLOW_RATE * dt).exp();
            // Carried on only while the message is fresh, as `to` is.
            let step = if age < CARRY_MAX { dt } else { 0.0 };
            at += vel * step;
            at += (to - at) * k;
            rot = (Quat::from_scaled_axis(spin * step) * rot.normalize()).normalize().slerp(to_rot, k).normalize();
        }
        let forward = (to_rot * Vec3::Y).dot(vel);
        self.last_state = VehicleState {
            pos: at.to_array(),
            rot: rot.to_array(),
            linear_vel: m.linear_vel,
            angular_vel: m.angular_vel,
            speed_kmh: vel.length() / fnv_phys::PhysParams::default().units_per_metre * 3.6,
            rpm: m.rpm,
            altitude: m.altitude,
            submerged: m.submerged,
            wheels: self
                .spec
                .wheels
                .iter()
                .enumerate()
                .map(|(i, spec)| {
                    let w = m.wheels.get(i).copied().unwrap_or_default();
                    WheelState {
                        grounded: w.grounded,
                        slip: w.slip,
                        travel: w.travel,
                        contact_pos: transform_point(at.to_array(), rot.to_array(), [spec.mount[0], spec.mount[1], spec.mount[2] - w.travel - spec.radius]),
                        spin_rad: w.spin_rad + forward / spec.radius.max(1.0) * age,
                    }
                })
                .collect(),
        };
    }

    /// Put its place and trunk aside: from now on it stands for a vehicle of the host's.
    pub(super) fn set_aside(&mut self) {
        self.coop.own = Some(Own {
            pos: self.last_state.pos,
            rot: self.last_state.rot,
            trunk_base: self.trunk_base.take(),
            trunk_id: self.trunk_id.take(),
            trunk_world: self.trunk_world.take(),
            trunk_initialized: std::mem::take(&mut self.trunk_initialized),
            restored_trunk_items: std::mem::take(&mut self.restored_trunk_items),
        });
        self.coop.waiting = true;
        self.ai_drive = None;
        self.ai_drive_dirty = true;
        self.controls = VehicleControls::default();
        self.pending_forces.clear();
        self.pending_torques.clear();
    }
}

impl Phase2dState {
    /// Take `token`'s body out of the physics world; it is made again when it is needed.
    fn drop_body(&mut self, token: HandleToken) {
        if let Some(v) = self.vehicles.get_mut(&token).filter(|v| v.spawned_in_phys) {
            v.spawned_in_phys = false;
            // Under a new id: the old one is taken out on the next frame.
            let old = v.phys_id;
            self.pending_despawn_phys.push(old);
            let id = self.alloc_phys_id();
            self.phys_to_token.remove(&old);
            self.phys_to_token.insert(id, token);
            if let Some(v) = self.vehicles.get_mut(&token) {
                v.phys_id = id;
            }
        }
    }

    /// Every seat of `token` empty; this player gets off beside it.
    fn empty_seats(&mut self, token: HandleToken) {
        let Some(v) = self.vehicles.get_mut(&token) else { return };
        let at = v.seats.iter().position(|s| *s == Some(PLAYER_REF));
        v.seats.fill(None);
        if let Some(i) = at {
            let off = v.get_off(i, PLAYER_REF);
            self.pending_dismount_actors.push(off);
        }
    }

    fn take_role(&mut self, role: CoopRole) {
        let was = std::mem::replace(&mut self.coop.role, role);
        if was == role {
            return;
        }
        match was {
            CoopRole::Off => {}
            CoopRole::Host => {
                let guests: Vec<u32> = std::mem::take(&mut self.coop.guests).into_values().collect();
                for v in self.vehicles.values_mut() {
                    v.seats.iter_mut().filter(|s| s.is_some_and(|a| guests.contains(&a))).for_each(|s| *s = None);
                    if v.coop.driver.is_some() {
                        v.controls = let_go();
                    }
                    // Let go of on the next frame, as single player has it.
                    let unhold = v.coop.held;
                    v.coop = Shared { unhold, ..Shared::default() };
                }
            }
            CoopRole::Guest => {
                self.coop.remotes.clear();
                self.coop.requests.clear();
                for token in self.vehicles.keys().copied().collect::<Vec<_>>() {
                    self.empty_seats(token);
                    if self.vehicles[&token].coop.unclaimed {
                        self.retire_vehicle(token);
                        continue;
                    }
                    self.drop_body(token);
                    self.drop_mirror(token);
                    let Some(v) = self.vehicles.get_mut(&token) else { continue };
                    let Some(own) = std::mem::take(&mut v.coop).own else { continue };
                    v.last_state = VehicleState { pos: own.pos, rot: own.rot, wheels: vec![WheelState::default(); v.spec.wheels.len()], ..VehicleState::default() };
                    v.controls = VehicleControls::default();
                    (v.trunk_base, v.trunk_id, v.trunk_world) = (own.trunk_base, own.trunk_id, own.trunk_world);
                    (v.trunk_initialized, v.restored_trunk_items) = (own.trunk_initialized, own.restored_trunk_items);
                }
            }
        }
        if role == CoopRole::Guest {
            for token in self.vehicles.keys().copied().collect::<Vec<_>>() {
                self.empty_seats(token);
                self.drop_body(token);
                if let Some(v) = self.vehicles.get_mut(&token) {
                    v.set_aside();
                }
            }
        }
    }

    /// The copy of the host's trunk goes, its items with it: they were never this player's.
    fn drop_mirror(&mut self, token: HandleToken) {
        let Some(v) = self.vehicles.get_mut(&token) else { return };
        if let Some(base) = v.trunk_base.take() {
            self.pending_cleanup_trunks.push((base, v.trunk_id.take(), v.trunk_world.take()));
        }
        v.trunk_initialized = false;
        v.restored_trunk_items.clear();
    }

    /// The host's vehicle a guest's stands for is gone, or is not this one.
    fn unbind(&mut self, token: HandleToken) {
        self.empty_seats(token);
        if self.vehicles.get(&token).is_some_and(|v| v.coop.unclaimed) {
            self.retire_vehicle(token);
            return;
        }
        self.drop_body(token);
        self.drop_mirror(token);
        if let Some(v) = self.vehicles.get_mut(&token) {
            (v.coop.net, v.coop.waiting, v.coop.here) = (None, true, false);
        }
    }

    /// A guest's: every vehicle of the host's has one here that stands for it, a mod's handle
    /// before one of our own making.
    pub(super) fn bind(&mut self) {
        let known = |st: &Self, r: &Remote| st.defs.get(&(r.mod_id.clone(), r.key.clone())).is_some_and(|d| fingerprint(d) == r.spec);
        let stale: Vec<HandleToken> = self
            .vehicles
            .values()
            .filter(|v| v.coop.net.is_some_and(|n| self.coop.remotes.get(&n).is_none_or(|r| fingerprint(&v.spec) != r.spec || (v.coop.unclaimed && !known(self, r)))))
            .map(|v| v.token)
            .collect();
        for token in stale {
            self.unbind(token);
        }
        for net in self.coop.remotes.keys().copied().collect::<Vec<_>>() {
            let r = &self.coop.remotes[&net];
            let held = self.vehicles.values().find(|v| v.coop.net == Some(net)).map(|v| (v.token, v.coop.unclaimed));
            if held.is_some_and(|(_, unclaimed)| !unclaimed) {
                continue;
            }
            let waits = self
                .vehicles
                .values()
                .find(|v| v.coop.waiting && v.owner.mod_id.as_ref() == r.mod_id && v.vehicle_key == r.key && fingerprint(&v.spec) == r.spec)
                .map(|v| v.token);
            if let Some(token) = waits {
                if let Some((old, _)) = held {
                    self.empty_seats_quietly(old);
                    self.retire_vehicle(old);
                }
                let base = self.vehicles[&token].spec.trunk_capacity.map(|_| self.alloc_trunk_id());
                if let Some(v) = self.vehicles.get_mut(&token) {
                    (v.coop.net, v.coop.waiting, v.coop.here) = (Some(net), false, false);
                    v.trunk_base = base;
                }
            } else if held.is_none() {
                self.stand_in(net);
            } else {
                continue;
            }
            self.seat_as_host(net);
        }
    }

    /// Every seat of `token` empty with nobody put beside it: another takes its place.
    fn empty_seats_quietly(&mut self, token: HandleToken) {
        if let Some(v) = self.vehicles.get_mut(&token) {
            v.seats.fill(None);
        }
    }

    /// The host's vehicle `net` in the table, with no mod's handle on it.
    fn stand_in(&mut self, net: u32) {
        let Some(r) = self.coop.remotes.get_mut(&net) else { return };
        let Some(spec) = self.defs.get(&(r.mod_id.clone(), r.key.clone())).cloned() else { return };
        if fingerprint(&spec) != r.spec {
            if !std::mem::replace(&mut r.told, true) {
                warn!("codemod[vehicles]: the host's {}:{} is not the one this game's mod defines; it is not shown", r.mod_id, r.key);
            }
            return;
        }
        let owner = OwnerScope::new(
            fnv_codemod::modifiers::SessionEpoch(0),
            r.mod_id.clone(),
            fnv_codemod::modifiers::InstanceGeneration(0),
            fnv_codemod::modifiers::TierKind::Gameplay,
        );
        let key = r.key.clone();
        let token = stand_in_token(net);
        self.insert_vehicle(owner, token, key, spec, [0.0; 3], [0.0, 0.0, 0.0, 1.0], Vec::new());
        if let Some(v) = self.vehicles.get_mut(&token) {
            v.coop = Shared { net: Some(net), unclaimed: true, ..Shared::default() };
        }
    }

    /// The seats of the vehicle that stands for `net`, as the host said.
    fn seat_as_host(&mut self, net: u32) {
        let Some(r) = self.coop.remotes.get_mut(&net) else { return };
        let mut seats = r.seats.clone();
        if r.leaving {
            r.leaving = seats.contains(&Some(PLAYER_REF));
            seats.iter_mut().filter(|s| **s == Some(PLAYER_REF)).for_each(|s| *s = None);
        }
        let Some(token) = self.vehicles.values().find(|v| v.coop.net == Some(net)).map(|v| v.token) else { return };
        let on = seats.contains(&Some(PLAYER_REF));
        if on {
            for v in self.vehicles.values_mut().filter(|v| v.token != token) {
                v.seats.iter_mut().filter(|s| **s == Some(PLAYER_REF)).for_each(|s| *s = None);
            }
        }
        let Some(v) = self.vehicles.get_mut(&token) else { return };
        seats.resize(v.spec.seats.len(), None);
        let was = v.seats.iter().position(|s| *s == Some(PLAYER_REF));
        v.seats = seats;
        if let Some(i) = was.filter(|_| !on) {
            let off = v.get_off(i, PLAYER_REF);
            self.pending_dismount_actors.push(off);
        }
    }

    /// A guest's frame, before the physics: the vehicles follow the host's.
    pub(super) fn follow_host(&mut self, now: f32, dt: f32) {
        self.bind();
        let here = self.coop.here;
        let mut gone = Vec::new();
        for v in self.vehicles.values_mut() {
            let Some(r) = v.coop.net.and_then(|n| self.coop.remotes.get(&n)) else { continue };
            let motion = r.motion.as_ref().filter(|(m, _)| m.space == here);
            let Some((m, at)) = motion else {
                v.coop.here = false;
                gone.push(v.token);
                continue;
            };
            v.follow(m, now - at, dt);
            v.coop.here = true;
        }
        for token in gone {
            self.drop_body(token);
        }
    }

    /// This player asks for a seat of the host's vehicle; the host's `Record` answers.
    pub(super) fn ask_seat(&mut self, owner: &OwnerScope, token: HandleToken, seat: u32) {
        let Some(net) = self.vehicles.get(&token).filter(|v| v.owner == *owner && v.coop.here).and_then(|v| v.coop.net) else { return };
        if let Ok(seat) = u8::try_from(seat) {
            self.coop.requests.push(VehicleMsg::Seat { net, seat });
        }
    }

    /// This player gets off here at once, and tells the host.
    pub(super) fn tell_leave(&mut self, token: HandleToken) {
        let Some(net) = self.vehicles.get(&token).and_then(|v| v.coop.net) else { return };
        if let Some(r) = self.coop.remotes.get_mut(&net) {
            r.leaving = true;
            self.coop.requests.push(VehicleMsg::Leave { net });
        }
    }
}

impl Phase2dBridge {
    /// This game's part in the vehicles, and the space it is in: every frame.
    pub fn coop_role(&self, role: CoopRole, here: u32) {
        let mut st = self.lock();
        st.take_role(role);
        st.coop.here = here;
    }

    /// The host's frame: `guests` are the players that share its vehicles, by their id: their
    /// actor in this world. A guest that is not there any more loses its seat, and one that
    /// stopped talking lets go of the wheel.
    pub fn coop_host_frame(&self, guests: &BTreeMap<u8, u32>, now: f32) {
        let mut st = self.lock();
        let st = &mut *st;
        let gone: Vec<u32> = st.coop.guests.values().copied().filter(|a| !guests.values().any(|g| g == a)).collect();
        st.coop.guests.clone_from(guests);
        let here = st.coop.here;
        for v in st.vehicles.values_mut() {
            v.seats.iter_mut().filter(|s| s.is_some_and(|a| gone.contains(&a))).for_each(|s| *s = None);
            if v.coop.net.is_none() {
                st.coop.next_net = st.coop.next_net.wrapping_add(1).max(1);
                v.coop.net = Some(st.coop.next_net);
                // Made where the host is: a mod names no other space.
                v.coop.space = Some(here);
                // Its trunk now, so a guest's open finds one.
                if v.trunk_base.is_some() && v.trunk_id.is_none() {
                    st.pending_trunk_open.push((v.owner.clone(), v.token, false));
                }
            }
            let at_wheel = v.driver_seat().and_then(|i| v.seats[i]).filter(|a| guests.values().any(|g| g == a));
            match (at_wheel, v.coop.driver) {
                (None, None) => {}
                (None, Some(_)) => {
                    v.coop.driver = None;
                    v.controls = let_go();
                }
                (Some(actor), d) if d.is_none_or(|d| d.actor != actor) => {
                    v.coop.driver = Some(Driver { actor, seq: None, heard: now });
                    v.controls = VehicleControls::default();
                    if v.ai_drive.take().is_some() {
                        v.ai_drive_dirty = true;
                    }
                }
                (Some(_), Some(d)) if now - d.heard > DRIVER_SILENT => v.controls = let_go(),
                (Some(_), _) => {}
            }
        }
    }

    /// The host's vehicles, for the guests.
    pub fn coop_records(&self) -> Vec<CoopRecord> {
        self.lock()
            .vehicles
            .values()
            .filter_map(|v| {
                Some(CoopRecord { net: v.coop.net?, mod_id: v.owner.mod_id.to_string(), key: v.vehicle_key.clone(), spec: fingerprint(&v.spec), seats: v.seats.clone() })
            })
            .collect()
    }

    /// Where the host's vehicles are, at its clock `at`.
    pub fn coop_motions(&self, at: u32) -> Vec<Motion> {
        self.lock()
            .vehicles
            .values()
            .filter(|v| v.spawned_in_phys)
            .filter_map(|v| {
                let s = &v.last_state;
                let still = v.coop.held;
                Some(Motion {
                    net: v.coop.net?,
                    at,
                    space: v.coop.space?,
                    pos: s.pos,
                    rot: s.rot,
                    linear_vel: if still { [0.0; 3] } else { s.linear_vel },
                    angular_vel: if still { [0.0; 3] } else { s.angular_vel },
                    rpm: s.rpm,
                    altitude: s.altitude,
                    submerged: s.submerged,
                    wheels: s.wheels.iter().map(|w| Wheel { grounded: w.grounded, slip: w.slip, travel: w.travel, spin_rad: w.spin_rad }).collect(),
                })
            })
            .collect()
    }

    /// Whether the player `actor`, whose feet are at `feet` in `space`, is at the host's
    /// vehicle `net`: in it, or within reach of it.
    pub fn coop_at(&self, net: u32, actor: u32, space: u32, feet: [f32; 3]) -> bool {
        self.lock()
            .vehicles
            .values()
            .find(|v| v.coop.net == Some(net))
            .is_some_and(|v| v.seats.contains(&Some(actor)) || (v.coop.space == Some(space) && v.distance(feet) <= COOP_USE_REACH))
    }

    /// The guest whose actor is `actor` asks for a seat: whether it has it now. The caller has
    /// checked that it is [there](Self::coop_at).
    pub fn coop_seat(&self, net: u32, seat: u8, actor: u32, now: f32) -> bool {
        let mut st = self.lock();
        let Some(token) = st.vehicles.values().find(|v| v.coop.net == Some(net)).map(|v| v.token) else { return false };
        let free = st.vehicles[&token].seats.get(usize::from(seat)).is_some_and(|s| s.is_none_or(|a| a == actor));
        if !free {
            return false;
        }
        for v in st.vehicles.values_mut() {
            v.seats.iter_mut().filter(|s| **s == Some(actor)).for_each(|s| *s = None);
        }
        if let Some(v) = st.vehicles.get_mut(&token) {
            v.seats[usize::from(seat)] = Some(actor);
            if v.driven_by(actor) && v.coop.driver.is_none_or(|d| d.actor != actor) {
                v.coop.driver = Some(Driver { actor, seq: None, heard: now });
                v.controls = VehicleControls::default();
                if v.ai_drive.take().is_some() {
                    v.ai_drive_dirty = true;
                }
            }
        }
        true
    }

    /// The guest whose actor is `actor` got off `net`.
    pub fn coop_leave(&self, net: u32, actor: u32) {
        if let Some(v) = self.lock().vehicles.values_mut().find(|v| v.coop.net == Some(net)) {
            v.seats.iter_mut().filter(|s| **s == Some(actor)).for_each(|s| *s = None);
        }
    }

    /// What the guest whose actor is `actor` does at the wheel; ignored when it is not there.
    pub fn coop_drive(&self, net: u32, actor: u32, seq: u32, controls: &Controls, now: f32) {
        if let Some(v) = self.lock().vehicles.values_mut().find(|v| v.coop.net == Some(net)) {
            let driving = v.driven_by(actor);
            if let Some(d) = v.coop.driver.as_mut().filter(|d| driving && d.actor == actor && d.seq.is_none_or(|s| newer(seq, s))) {
                (d.seq, d.heard) = (Some(seq), now);
                v.controls = from_wire(controls);
            }
        }
    }

    /// A guest: the host's vehicles are these.
    pub fn coop_hear_list(&self, nets: &[u32]) {
        let mut st = self.lock();
        st.coop.remotes.retain(|n, _| nets.contains(n));
        if st.coop.role == CoopRole::Guest {
            st.bind();
        }
    }

    /// A guest: a vehicle of the host's, its seats by this game's references.
    pub fn coop_hear_record(&self, r: CoopRecord) {
        let mut st = self.lock();
        if st.coop.role != CoopRole::Guest {
            return;
        }
        let net = r.net;
        let old = st.coop.remotes.remove(&net);
        let (motion, leaving) = old.map_or((None, false), |o| (o.motion, o.leaving));
        st.coop.remotes.insert(net, Remote { mod_id: r.mod_id, key: r.key, spec: r.spec, seats: r.seats, motion, leaving, told: false });
        st.bind();
        st.seat_as_host(net);
    }

    /// A guest: where a vehicle of the host's is, heard at `now`.
    pub fn coop_hear_motion(&self, m: Motion, now: f32) {
        if let Some(r) = self.lock().coop.remotes.get_mut(&m.net) {
            if r.motion.as_ref().is_none_or(|(old, _)| newer(m.at, old.at)) {
                r.motion = Some((m, now));
            }
        }
    }

    /// A guest: the host tells everything anew; what it has not answered it never will.
    pub fn coop_host_restarted(&self) {
        for r in self.lock().coop.remotes.values_mut() {
            r.leaving = false;
            r.motion = None;
        }
    }

    /// A guest: what this player asks of the host since the last call.
    pub fn coop_requests(&self) -> Vec<VehicleMsg> {
        std::mem::take(&mut self.lock().coop.requests)
    }

    /// A guest: the host's vehicle this player drives, and what they do at the wheel.
    pub fn coop_driving(&self) -> Option<(u32, Controls)> {
        self.lock().vehicles.values().find(|v| v.coop.net.is_some() && v.driven_by(PLAYER_REF)).and_then(|v| Some((v.coop.net?, to_wire(&v.controls))))
    }

    /// Where everybody but this player sits, by their references.
    pub fn coop_riders(&self) -> Vec<(u32, [f32; 3])> {
        let st = self.lock();
        let mut out = Vec::new();
        for v in st.vehicles.values().filter(|v| v.in_world()) {
            for (spec, seat) in v.spec.seats.iter().zip(&v.seats) {
                if let Some(actor) = seat.filter(|&a| a != PLAYER_REF) {
                    out.push((actor, transform_point(v.last_state.pos, v.last_state.rot, spec.local_pos)));
                }
            }
        }
        out
    }

    /// The trunks of the shared vehicles that have been made here: the container that is the
    /// vehicle's, by the vehicle's id.
    pub fn coop_trunks(&self) -> BTreeMap<u32, FormId> {
        self.lock().vehicles.values().filter_map(|v| Some((v.coop.net?, FormId(v.trunk_id?)))).collect()
    }
}

#[cfg(test)]
mod tests;
