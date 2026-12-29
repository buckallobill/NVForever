//! Mounted XTEL activation. Never hold the bridge lock across a mod callback.
//! A trip the host is on runs the gate as the host's. A friend travelling
//! alone uses the same rules as on foot. Their own horse stays local.
//! A solo driver gets an exclusive landing reservation before local activation.
mod solo;
mod bike_gates;
use bike_gates as bike;
use super::*;
use crate::{
    activate::{outcome::Action, pick as aim, Targeted},
    bindings::{Control, ControlInput},
    codemod_ride::{Bikes, DoorPlacement, DoorRide, RideToggle},
    phys::PhysState,
    player::Player,
    sim::SimState,
    space,
    script_events::Note,
    vehicle_hits::UNITS_PER_METRE as M,
    Location, Travel,
};
use fnv_codemod::owned_handles::HandleKind;
use fnv_codemod::phase2d::DoorEvent;

/// Said on screen when a door has nowhere to put the mount [our words].
const NO_ROOM: &str = "There is no room for your ride beyond this door.";

#[derive(Clone, Copy, Debug)]
enum Attachment {
    Seat([f32; 3]),
    Declared([f32; 3]),
}
impl Attachment {
    fn world(self, p: [f32; 3], q: [f32; 4]) -> [f32; 3] {
        let (Self::Seat(o) | Self::Declared(o)) = self;
        transform_point(p, q, o)
    }
}
#[derive(Clone)]
struct Policy {
    owner: OwnerScope,
    enabled: bool,
    reach: f32,
    driver: Option<u32>,
    riders: BTreeMap<u32, Attachment>,
}
#[derive(Clone)]
struct Mount {
    group: Option<Box<bike::Group>>,
    mesh: Option<Entity>,
    owner: OwnerScope,
    token: HandleToken,
    pos: [f32; 3],
    rot: [f32; 4],
    scale: f32,
    half: Vec3,
    clearance: f32,
    phys: Option<u32>,
    rig_ref: Option<u32>,
    riders: BTreeMap<u32, Attachment>,
    reach: f32,
    persist_id: Option<String>,
}
#[derive(Clone)]
struct Trip {
    /// The travel has gone out: the riders are no longer where the mount still stands.
    departed: bool,
    mount: Mount,
    event: DoorEvent,
    travel: Travel,
    origin: u32,
}
struct Follow {
    car: Option<(HandleToken, u64, usize)>,
    travel: Travel,
    replica: Option<(Mount, RiderArrival)>,
}
use crate::coop_party::{GateFailure, GateNotice};
use fnv_game::coop_party_menu::GateMove;

/// Both ends bind their own never-reused handle. The client cookie is
/// compared only for continuity and never indexes the host's resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GateSeat {
    pub(crate) door: u32,
    origin: u32,
    token: HandleToken,
    actor: u32,
    driver: usize,
    pub(crate) ride: u64,
    host_seat: Option<usize>,
    bike: Option<bike::Identity>,
}

impl GateSeat {
    // Guest seats carry the tagged cookie, only host bindings carry a bike identity.
    pub(crate) fn is_bike(self) -> bool { bike::is_bike(self.ride) }

    #[cfg(test)]
    pub(crate) fn for_test() -> Self {
        Self { door: 42, origin: 1, actor: PLAYER_REF, token: HandleToken::new(7).unwrap(),
            driver: 0, ride: 7, host_seat: None, bike: None }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct GateDriver {
    pub peer: u8,
    pub actor: u32,
    pub origin: u32,
    pub feet: [f32; 3],
    pub door: u32,
    pub ride: u64,
    pub seq: u32,
}

pub(crate) struct GateWorld<'a> {
    pub bike_panel: Option<[f32; 3]>,
    pub phys: &'a mut PhysState,
    pub play: &'a crate::PlayWorld,
    pub data: Option<&'a nvf_assets::GameData>,
    pub stage: Option<&'a mut crate::phys::StagedPhys>,
    pub solo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostAtGate {
    Aboard,
    Waiting,
    Away,
}

/// Accompanied and legacy crossings. With no solo agreement, an unseated
/// host must already simulate the landing of a plain door.
fn host_at_gate(
    v: &LiveVehicle,
    phys: &PhysState,
    origin: u32,
    to: Travel,
    scripted: bool,
) -> Result<HostAtGate, GateFailure> {
    let here = phys.location();
    if here.interior.is_some() {
        return Err(GateNotice::Host.because("host is indoors"));
    }
    if v.seats.contains(&Some(PLAYER_REF)) {
        return if here.world == origin {
            Ok(HostAtGate::Aboard)
        } else {
            Err(GateNotice::Retry.because("aboard host in different world"))
        };
    }
    if to.world != Some(here.world) {
        return Err(GateNotice::Host.because("host absent from car and destination"));
    }
    if scripted {
        return Err(GateNotice::Foot.because("scripted car door requires host aboard"));
    }
    if !phys.ready_around(to.feet) {
        return Err(GateNotice::Retry.because("destination physics not ready"));
    }
    Ok(HostAtGate::Waiting)
}

fn driver_seat(v: &LiveVehicle, actor: u32) -> Option<usize> {
    v.seats.iter().zip(&v.spec.seats).position(|(id, s)| {
        *id == Some(actor) && s.role == fnv_codemod::phase2d::SeatRole::Driver
    })
}

fn gate_travel(world: Option<u32>, m: GateMove) -> Travel {
    Travel {
        world, interior: world.is_none().then_some(m.cell.0), feet: m.pos,
        heading_deg: crate::activate::outcome::heading_deg(m.rot), pitch_deg: None,
    }
}

fn gate_trip(sim: &SimState, s: GateSeat, mount: Mount) -> Option<Trip> {
    let (from_cell, to_cell, to_worldspace) = link(sim, s.door, s.origin)?;
    let tp = sim.refs.get(FormId(s.door))?.teleport?;
    let event = DoorEvent {
        token: s.token, kind: mount.kind(), persist_id: mount.persist_id.clone(), door: s.door,
        from_cell, to_cell, to_worldspace, phase: "request", pos: mount.pos, rot: mount.rot,
        seat_pos: mount.riders.get(&s.actor)?.world(mount.pos, mount.rot),
    };
    let travel = gate_travel(Some(to_worldspace), GateMove { cell: FormId(to_cell), pos: tp.pos, rot: tp.rot });
    Some(Trip { departed: false, mount, event, travel, origin: s.origin })
}

pub(crate) struct PreparedGate {
    trip: Trip,
    host: HostAtGate,
    routes: Vec<(GateMove, GateMove)>,
}

impl PreparedGate {
    pub(crate) fn waiting(&self) -> bool { self.host == HostAtGate::Waiting }
    pub(crate) fn private(&self) -> bool { self.host == HostAtGate::Away }

    pub(crate) fn start(
        self, bridge: &Phase2dBridge, rt: &mut crate::script::Runtime, sim: &mut SimState,
        driver: GateDriver, actual: Option<GateMove>,
    ) -> Result<(), GateFailure> {
        let mut trip = self.trip;
        if let Some(actual) = actual {
            let (_, landed) = self.routes.into_iter().find(|(expected, _)| *expected == actual)
                .ok_or(GateNotice::Retry.because("script selected an unstaged exit"))?;
            let world = sim
                .refs
                .world_of(landed.cell)
                .ok_or(GateNotice::Foot.because("landing has no world"))?
                .0;
            trip.travel = gate_travel(Some(world), landed);
            trip.event.to_cell = landed.cell.0;
            trip.event.to_worldspace = world;
            // Keep the original marker for the live line-of-sight check.
            trip.event.pos = actual.pos;
            trip.event.rot = Quat::from_rotation_z(-trip.travel.heading_deg.to_radians()).to_array();
            let m = &trip.mount;
            trip.event.seat_pos = m.group.as_ref().map_or_else(
                || m.riders[&PLAYER_REF].world(m.pos, m.rot), |g| g.source);
        }
        trip.event.phase = "gate-ready";
        {
            let mut st = bridge.lock();
            if st.doors.pending.is_some() {
                return Err(GateNotice::Retry.because("transfer already pending at start"));
            }
            st.doors.gate_peer = Some((driver.peer, driver.seq));
            st.doors.pending = Some(trip.clone());
        }
        let still_bound = |reason: &'static str| {
            let mut st = bridge.lock();
            if st.doors.frozen(trip.mount.token) {
                return Ok(());
            }
            // A removal during a callback is answered here. Don't also
            // deliver it as a later placement failure for the same request.
            if st
                .doors
                .gate_blocked
                .is_some_and(|(key, _)| key == (driver.peer, driver.seq))
            {
                st.doors.gate_blocked = None;
            }
            Err(GateNotice::Retry.because(reason))
        };
        if let Some(other) = trip.alongside() {
            notify_runtime(rt, sim, &other, "start");
            still_bound("companion start released mount")?;
        }
        notify_runtime(rt, sim, &trip, "start");
        still_bound("start released mount")
    }
}

type Projection = (u32, [f32; 3]);
#[derive(Default)]
pub(super) struct State {
    ride: Option<DoorRide>,
    bikes: BTreeMap<u8, bike::Driver>,
    host_feet: Option<[f32; 3]>,
    bike_ready: Option<(Entity, u32, u32)>,
    dismount: bool,
    policies: BTreeMap<HandleToken, Policy>,
    any_enabled: bool,
    /// The passenger can hold Activate to leave this vehicle at a load door.
    passenger_exit: Option<HandleToken>,
    /// What the passenger's door check last logged: (car found, door in reach).
    passenger_seen: Option<(bool, Option<u32>)>,
    colliders: BTreeMap<HandleToken, u32>,
    bounds: BTreeMap<HandleToken, super::rig_box::RigBounds>,
    pub(super) rigs: BTreeMap<HandleToken, ([f32; 3], [f32; 4], f32)>,
    pending: Option<Trip>,
    solo: Option<solo::Reservation>,
    // Renewed by pending accompanied requests until the car streamer catches up.
    warming: Vec<(u32, [f32; 3])>,
    guest_gate: bool,
    /// The owner is being told its mount is down.
    landing: bool,
    target: Option<(HandleToken, aim::Pick)>,
    /// Only a driver holds on a particular door. A passenger holds on their seat.
    held: Option<(HandleToken, Option<u32>, f32)>,
    tap: bool,
    mounted: bool,
    project: Option<Projection>,
    intent: Option<(HandleToken, u32)>,
    rig_intent: Option<u32>,
    gate: Option<GateSeat>,
    gate_peer: Option<(u8, u32)>,
    gate_blocked: Option<((u8, u32), &'static str)>,
    gate_placed: Option<(u8, u32)>,
    arrivals: Vec<(u32, crate::coop_vehicles::Msg, HandleToken)>,
    outgoing: Option<(HandleToken, u32, [f32; 3], [f32; 4])>,
    remote: std::collections::VecDeque<(HandleToken, u32, u8, u32)>,
    follow: Option<Follow>,
    /// Co-op guest: the last trip asked for to stay with the host's vehicle.
    followed: Option<Travel>,
    pub(super) here: Option<SavedObjectSpace>,
    pub(super) worlds: BTreeMap<HandleToken, u32>,
}
impl State {
    fn entry(&mut self, owner: OwnerScope, t: HandleToken) -> &mut Policy {
        self.policies.entry(t).or_insert_with(|| Policy {
            owner,
            enabled: false,
            reach: 4.,
            driver: None,
            riders: default(),
        })
    }
    pub(super) fn configure(
        &mut self,
        owner: OwnerScope,
        t: HandleToken,
        enabled: bool,
        reach: f32,
    ) {
        let p = self.entry(owner, t);
        p.enabled = enabled;
        p.reach = reach;
        self.any_enabled = enabled || self.policies.values().any(|p| p.enabled);
        if !enabled {
            self.forget_bike(t);
        }
    }
    pub(super) fn rider(
        &mut self,
        owner: OwnerScope,
        t: HandleToken,
        actor: u32,
        offset: Option<[f32; 3]>,
    ) {
        let p = self.entry(owner, t);
        if let Some(o) = offset {
            if p.riders.len() < 64 || p.riders.contains_key(&actor) {
                p.driver.get_or_insert(actor);
                p.riders.insert(actor, Attachment::Declared(o));
            }
        } else {
            p.riders.remove(&actor);
            if p.driver == Some(actor) {
                p.driver = None;
            }
        }
    }
    /// A local mod can name its replica with set_rider even when travel is disabled.
    /// Two declarations during a handoff are ambiguous. Never guess by distance.
    pub(super) fn declared_rig(&self, actor: u32, owner: &str) -> Option<(OwnerScope, HandleToken)> {
        let mut found = self.policies.iter().filter(|(_, p)| {
            p.owner.mod_id.as_ref() == owner && matches!(p.riders.get(&actor), Some(Attachment::Declared(_)))
        });
        let (&token, policy) = found.next()?;
        (found.next().is_none() && !self.frozen(token)).then(|| (policy.owner.clone(), token))
    }

    pub(super) fn local_rider(&self, t: HandleToken) -> bool {
        self.policies
            .get(&t)
            .is_some_and(|p| p.enabled && p.riders.contains_key(&PLAYER_REF))
    }
    pub(super) fn policy(&self, t: HandleToken) -> (bool, f32) {
        self.policies
            .get(&t)
            .map_or((false, 4.), |p| (p.enabled, p.reach))
    }
    pub(super) fn declared_hold(&self) -> Option<[f32; 3]> {
        let trip = self.pending.as_ref()?;
        if trip.event.phase != "placed" {
            return None;
        }
        match trip.mount.riders.get(&PLAYER_REF)? {
            Attachment::Declared(_) => Some(trip.event.seat_pos),
            Attachment::Seat(_) => None,
        }
    }
    /// `to` is the trip under way that takes the player's mount along.
    pub(super) fn carries_player(&self, to: &Travel) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.travel == *to && p.mount.travels_with_host())
    }
    #[cfg(test)]
    pub(super) fn follow_for_test(&mut self, to: Travel) {
        self.followed = Some(to);
    }
    /// `to` takes a co-op guest after the vehicle they sit in, through the host's door. The mark
    /// is used up: the same travel made again later is the guest's own.
    pub(super) fn take_followed(&mut self, to: &Travel) -> bool {
        let followed = self.followed.as_ref() == Some(to);
        if followed {
            self.followed = None;
        }
        followed
    }
    /// The session changed: nothing is left to follow.
    pub(super) fn forget_follow(&mut self) {
        self.clear_bike_samples();
        self.bike_ready = None;
        (self.follow, self.followed) = (None, None);
        if self.pending.as_ref().is_some_and(|p| p.event.phase == "replica") {
            self.pending = None;
        }
    }
    /// A trip under way whose travel has gone out, taking `token` to `to`.
    #[cfg(test)]
    pub(super) fn depart_for_test(&mut self, token: HandleToken, to: Travel) {
        let mount = Mount {
            group: None,
            mesh: None,
            owner: super::tests::owner("test"),
            token,
            pos: [0.; 3],
            rot: [0., 0., 0., 1.],
            scale: 1.,
            half: Vec3::ONE,
            clearance: 1.,
            phys: None,
            rig_ref: None,
            riders: BTreeMap::from([(PLAYER_REF, Attachment::Seat([0.; 3]))]),
            reach: 4.,
            persist_id: None,
        };
        let event = DoorEvent {
            token,
            kind: mount.kind(),
            persist_id: None,
            door: 0x0011_6420,
            from_cell: 0,
            to_cell: 0x0012_DA5C,
            to_worldspace: 0x0012_D94D,
            phase: "start",
            pos: mount.pos,
            rot: mount.rot,
            seat_pos: mount.pos,
        };
        self.pending = Some(Trip { departed: true, mount, event, travel: to, origin: 0x000D_A726 });
    }
    /// The trip's own travel is going out.
    pub(super) fn depart(&mut self, to: &Travel) {
        if let Some(p) = self.pending.as_mut().filter(|p| p.travel == *to) {
            p.departed = true;
        }
    }
    /// The trip that is between the two places: its travel has gone out and its mount is
    /// not put down yet.
    fn between(&self) -> Option<&Trip> {
        self.pending.as_ref().filter(|p| p.departed && p.event.phase != "placed")
    }
    /// Where the rider of `t` waits while a door trip is between the two places. Held at the
    /// mount they would be pulled back, the arrival's ground unloaded before the mount is
    /// put down on it.
    pub(super) fn arrival_hold(&self, t: HandleToken) -> Option<[f32; 3]> {
        self.between().filter(|p| p.mount.has_token(t)).map(|p| p.travel.feet)
    }
    /// The same for an `actor` a mod has seated on `mount`: a rider of the trip, or anyone
    /// on the mount it takes.
    pub(super) fn waiting(&self, actor: u32, mount: Option<HandleToken>) -> Option<[f32; 3]> {
        self.between()
            .filter(|p| p.mount.has_rider(actor) || mount.is_some_and(|t| p.mount.has_token(t)))
            .map(|p| p.travel.feet)
    }
    /// The trip's mount is down.
    #[cfg(test)]
    pub(super) fn put_down_for_test(&mut self) {
        if let Some(p) = self.pending.as_mut() {
            p.event.phase = "placed";
        }
    }
    pub(super) fn frozen(&self, t: HandleToken) -> bool {
        self.pending.as_ref().is_some_and(|p| p.mount.has_token(t))
            || self.solo.as_ref().is_some_and(|r| r.seat.token == t)
    }
    /// A trip keeps the mod from moving or turning the mount, except while the mod is told
    /// the mount is down: the engine set it to the door's heading and does not know which way
    /// a rig's model faces, so a pose written then is the one to draw.
    pub(super) fn pose_frozen(&self, t: HandleToken) -> bool {
        !self.landing && self.frozen(t)
    }
    pub(super) fn rider_frozen(&self, id: u32) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|p| p.mount.has_rider(id))
    }
    fn block_gate(&mut self, reason: &'static str) {
        if let Some(key) = self.gate_peer.take() {
            self.gate_blocked = Some((key, reason));
        }
    }

    pub(super) fn remove(&mut self, t: HandleToken) {
        self.forget_bike(t);
        if self.solo.as_ref().is_some_and(|r| r.seat.token == t) { self.solo = None; }
        if self.follow.as_ref().and_then(|f| f.replica.as_ref()).is_some_and(|(m, _)| m.token == t) {
            self.follow = None;
        }
        if self.ride.is_some_and(|r| r.token == t) {
            self.ride = None;
        }
        if self.policies.remove(&t).is_some_and(|p| p.enabled) {
            self.any_enabled = self.policies.values().any(|p| p.enabled);
        }
        if self.gate.is_some_and(|seat| seat.token == t) { self.gate = None; }
        if self.frozen(t) {
            self.block_gate("mount removed");
        }
        self.remote.retain(|&(token, ..)| token != t);
        self.rigs.remove(&t);
        self.colliders.remove(&t);
        self.bounds.remove(&t);
        self.worlds.remove(&t);
        // A deleted lead bike cannot take the accompanying vehicle with it.
        // Keep the return trip until the host is back at that vehicle.
        let returning_pair = self.pending.as_ref().is_some_and(|p| {
            p.mount.token == t
                && p.mount.companion().is_some()
                && matches!(p.event.phase, "gate-host" | "return")
        });
        if self.frozen(t) && !returning_pair {
            self.pending = None;
        }
    }
    pub(super) fn retire(&mut self, o: &OwnerScope) {
        let keys: Vec<_> = self
            .policies
            .iter()
            .filter_map(|(&t, p)| (&p.owner == o).then_some(t))
            .collect();
        for t in keys {
            self.remove(t);
        }
    }
    pub(super) fn renew(&mut self, old: HandleToken, new: HandleToken) {
        self.forget_bike(old);
        if let Some(p) = self.policies.remove(&old) {
            self.policies.insert(new, p);
        }
        self.rigs.remove(&old);
        self.colliders.remove(&old);
        self.bounds.remove(&old);
    }
    pub(super) fn blocks(&self, c: &Phase2dCommand) -> bool {
        use Phase2dCommand::*;
        match c {
            SetControls { token, .. }
            | ApplyForce { token, .. }
            | ApplyTorque { token, .. }
            | DismountActor { token, .. }
            | ThrowActor { token, .. }
            | MountActor { token, .. }
            | HoldObject { token, .. }
            | Rider { token, .. }
            | DoorPolicy { token, .. }
            | AiDriveTo { token, .. } => self.frozen(*token),
            _ => false,
        }
    }
}
impl Phase2dState {
    /// A rig the mod in this game drives with the player on it, as their own horse: a co-op
    /// guest takes it through a door in its own game, as on foot. The host has no copy of it
    /// in the world beyond. Vehicles and rides stay with the host.
    fn guest_takes_rig(&self, t: HandleToken) -> bool {
        self.doors.policies.get(&t).is_some_and(|p| p.driver == Some(PLAYER_REF))
            && !self.vehicles.contains_key(&t)
            && self.doors.ride.is_none_or(|r| r.token != t)
    }
    fn mount_for(&self, t: HandleToken, actor: u32) -> Option<Mount> {
        let p = self.doors.policies.get(&t).filter(|p| p.enabled)?;
        self.mount_under(p, t, actor)
    }
    /// Check reach even on a guest's copy without a local door policy.
    fn passenger_mount(&self) -> Option<Mount> {
        let (&t, v) = self.vehicles.iter().find(|(_, v)| someone_else_drives(v))?;
        let p = Policy {
            owner: v.owner.clone(),
            enabled: true,
            reach: self.doors.policies.get(&t).map_or(4., |p| p.reach),
            driver: None,
            riders: default(),
        };
        self.mount_under(&p, t, PLAYER_REF)
    }
    fn mount_under(&self, p: &Policy, t: HandleToken, actor: u32) -> Option<Mount> {
        if let Some(ride) = self.doors.ride.filter(|r| r.token == t) {
            // RideToggle owns the seat table. A pillion can follow, never request a trip.
            if actor != PLAYER_REF {
                return None;
            }
            let binding = self.bindings.get(&t);
            if binding.is_some_and(|b| {
                !b.loaded || b.owner != p.owner || !matches!(b.spec, ObjectSpec::Mesh(_))
            }) {
                return None;
            }
            let mut riders = BTreeMap::from([(PLAYER_REF, Attachment::Seat(ride.seat))]);
            if let Some((id, offset)) = ride.passenger.filter(|(id, _)| *id != PLAYER_REF) {
                riders.insert(id, Attachment::Declared(offset));
            }
            return Some(Mount {
                group: None,
                mesh: Some(ride.root),
                owner: p.owner.clone(),
                token: t,
                pos: ride.pos,
                rot: ride.rot,
                half: ride.half,
                scale: 1.,
                clearance: 0.,
                phys: None,
                rig_ref: ride.chassis,
                riders,
                reach: p.reach * M,
                persist_id: binding.map(|b| b.object.persist_id.clone()),
            });
        }
        let mut riders = p.riders.clone();
        let (pos, rot, scale, half, phys, object) = if let Some(v) = self.vehicles.get(&t) {
            if self.hidden(v) || v.owner != p.owner {
                return None;
            }
            for (s, occ) in v.spec.seats.iter().zip(&v.seats) {
                if let Some(a) = occ {
                    riders.insert(*a, Attachment::Seat(s.local_pos));
                }
            }
            (
                v.last_state.pos,
                v.last_state.rot,
                1.,
                Vec3::from_array(v.spec.half_extents),
                Some(v.phys_id),
                v.object.as_ref(),
            )
        } else {
            let (pos, rot, scale, object) = if let Some(b) = self.bindings.get(&t) {
                let ObjectSpec::Rig(r) = &b.spec else {
                    return None;
                };
                if !b.loaded || b.owner != p.owner {
                    return None;
                }
                (r.pos, r.rot, r.scale, Some(&b.object))
            } else {
                let &(pos, rot, scale) = self.doors.rigs.get(&t)?;
                (pos, rot, scale, None)
            };
            // The same size as the rig's collider.
            let mut half = super::rig_box::rig_box(rot, scale, self.doors.bounds.get(&t).copied()).footing();
            for a in riders.values() {
                if let Attachment::Declared(o) = a {
                    half = half.max(Vec3::from_array(*o).abs());
                }
            }
            (pos, rot, scale, half, None, object)
        };
        riders.contains_key(&actor).then(|| Mount {
            group: None,
            mesh: None,
            owner: p.owner.clone(),
            token: t,
            pos,
            rot,
            scale,
            half,
            clearance: self.vehicles.get(&t).map_or(0., |v| {
                v.spec
                    .wheels
                    .iter()
                    .map(|w| w.radius + w.travel - w.mount[2])
                    .fold(half.z, f32::max)
            }),
            phys,
            rig_ref: self.doors.colliders.get(&t).copied(),
            riders,
            reach: p.reach * M,
            persist_id: object.map(|o| o.persist_id.clone()),
        })
    }
}
fn exterior(from: Option<FormId>, to: Option<FormId>, here: u32) -> Option<u32> {
    (from?.0 == here).then_some(to?.0)
}
fn link(sim: &SimState, id: u32, here: u32) -> Option<(u32, u32, u32)> {
    let door = sim.refs.get(FormId(id))?;
    let tp = door.teleport?;
    let src = door.cell?;
    let dest = sim.refs.get(tp.door)?.cell?;
    let w = exterior(sim.refs.world_of(src), sim.refs.world_of(dest), here)?;
    Some((
        sim.refs.exterior_cell_at(src, door.pos).unwrap_or(src).0,
        sim.refs.exterior_cell_at(dest, tp.pos).unwrap_or(dest).0,
        w,
    ))
}
fn in_reach(pos: [f32; 3], rot: [f32; 4], half: Vec3, point: [f32; 3], reach: f32) -> bool {
    let local = Quat::from_array(rot).inverse() * (Vec3::from_array(point) - Vec3::from_array(pos));
    local.distance(local.clamp(-half, half)) <= reach
}
impl Mount {
    fn kind(&self) -> HandleKind {
        if self.mesh.is_some() {
            HandleKind::MeshInstance
        } else if self.phys.is_some() {
            HandleKind::Vehicle
        } else {
            HandleKind::SkinnedRig
        }
    }

    fn forward(&self, rot: [f32; 4]) -> Vec3 {
        Quat::from_array(rot) * if self.mesh.is_some() { Vec3::X } else { Vec3::Y }
    }

    fn volume(&self) -> ([f32; 3], [f32; 4]) {
        if self.phys.is_some() {
            (self.pos, self.rot)
        } else if self.mesh.is_some() {
            (transform_point(self.pos, self.rot, [0., 0., self.half.z]), self.rot)
        } else {
            (
                (Vec3::from_array(self.pos) + Vec3::Z * self.half.z).to_array(),
                Quat::from_rotation_z(super::rig_box::yaw(self.rot)).to_array(),
            )
        }
    }
    fn reaches(&self, point: [f32; 3]) -> bool {
        let (center, rot) = self.volume();
        in_reach(center, rot, self.half, point, self.reach)
    }
    fn filter(&self, phys: &PhysState) -> fnv_phys::Filter {
        let mut f = fnv_phys::Filter::default();
        f.exclude_layers.insert(fnv_phys::layers::TRIGGER);
        f.exclude.extend(self.phys.into_iter().chain(self.rig_ref).map(fnv_phys::Key::Ref));
        // A host waiting on foot at the exit is an obstacle, like any other bystander.
        if let Some(c) = phys.player.as_ref().filter(|_| self.phys.is_none() || self.riders.contains_key(&PLAYER_REF)) {
            f.exclude.push(c.key());
        }
        for &a in self.riders.keys() {
            f.exclude
                .extend([fnv_phys::Key::Character(a), fnv_phys::Key::Actor(a)]);
        }
        f
    }
}

struct DoorBounds {
    id: u32,
    entry: Option<f32>,
    near: [f32; 3],
}

// Only exempt statics explicitly associated with this panel. Proximity
// alone cannot distinguish a frame from a wall in front of the gate.
fn gate_static(sim: &SimState, door: u32, hit: u32) -> bool {
    let (Some(panel), Some(frame)) = (sim.refs.get(FormId(door)), sim.refs.get(FormId(hit))) else {
        return false;
    };
    let related = |a: &fnv_sim::refs::PlacedRef, b: FormId| {
        a.linked == Some(b)
            || a.enable_parent.is_some_and(|p| p.reference == b)
            || a.activate_parents.iter().any(|p| p.reference == b)
    };
    matches!(sim.forms.sig(frame.base), Some(sig) if sig == *b"STAT" || sig == *b"SCOL")
        && (related(panel, frame.id) || related(frame, panel.id))
}

impl Mount {
    fn clear_segment(&self, physics: &mut PhysState, sim: &SimState, b: &DoorBounds) -> bool {
        // Mesh and rig roots sit on the ground. Start at the volume centre
        // so a flat road under the mount doesn't occlude the entire gate.
        let start = self.volume().0;
        let delta = Vec3::from_array(b.near) - Vec3::from_array(start);
        let mut filter = self.filter(physics);
        filter.exclude.push(fnv_phys::Key::Ref(b.id));
        physics.world.queries().ray_all(start, delta.to_array(), delta.length(), &filter)
            .into_iter()
            .all(|hit| matches!(hit.owner, fnv_phys::Owner::Ref { form_id, .. } if gate_static(sim, b.id, form_id)))
    }

    // Keep the aimed door even if a different panel is closer. Only the
    // fallback uses heading, so the rider can still aim to either side.
    fn pick_door(
        &self,
        eye: [f32; 3],
        dir: [f32; 3],
        hit: Option<aim::RayHit>,
        bounds: impl Iterator<Item = DoorBounds>,
        eligible: impl Fn(u32) -> bool,
        mut clear: impl FnMut(&DoorBounds) -> bool,
    ) -> Option<aim::Pick> {
        let origin = Vec3::from_array(self.pos);
        // A declared rig's model may face any way in its own space, so its
        // rotation does not say what is ahead. The rider's view does.
        let ahead = if self.mesh.is_none() && self.phys.is_none() {
            Vec3::from_array(dir)
        } else {
            self.forward(self.rot)
        };
        let forward = ahead.truncate().normalize_or_zero();
        let cos_limit = 35_f32.to_radians().cos();
        let eye = Vec3::from_array(eye);
        let mut nearest: Option<(f32, aim::Pick)> = None;
        let entries = bounds.filter_map(|b| {
            let point = Vec3::from_array(b.near);
            let delta = point - origin;
            let flat = delta.truncate();
            let d2 = delta.length_squared();
            if flat.length_squared() > 0.
                && forward.dot(flat) >= cos_limit * flat.length()
                && self.reaches(b.near)
                && nearest.is_none_or(|(best, p)| (d2, b.id) < (best, p.form_id))
                && eligible(b.id)
                && clear(&b)
            {
                nearest = Some((d2, aim::Pick {
                    form_id: b.id,
                    distance: eye.distance(point),
                    source: aim::Source::Bounds,
                }));
            }
            Some((b.id, b.entry?))
        });
        let range = eye.distance(origin) + self.half.length() + self.reach;
        aim::choose(hit, entries, range, &eligible)
            .filter(|p| self.reaches((eye + Vec3::from_array(dir) * p.distance).to_array()))
            .or_else(|| nearest.map(|(_, p)| p))
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DoorPickWorld<'w> {
    bridge: Option<Res<'w, Phase2dBridge>>,
    ride: Option<Res<'w, RideToggle>>,
    seat: Option<Res<'w, crate::furniture::PlayerSeat>>,
    player: Option<Res<'w, Player>>,
    phys: Option<ResMut<'w, PhysState>>,
    sim: Option<Res<'w, SimState>>,
    play: Option<Res<'w, crate::PlayWorld>>,
    script: Option<Res<'w, crate::script::ScriptState>>,
    loc: Option<Res<'w, Location>>,
    control: Option<Res<'w, crate::control::PlayerControl>>,
}

pub(crate) fn pick(
    world: DoorPickWorld,
    bikes: Bikes,
    visuals: crate::PickVisuals,
    input: ControlInput,
    time: Res<Time<Real>>,
    state: Res<StateResource>,
) {
    let DoorPickWorld {
        bridge,
        ride,
        seat,
        player,
        mut phys,
        sim,
        play,
        script,
        loc,
        control,
    } = world;
    let Some(b) = bridge else { return };
    let mut st = b.lock();
    // Skip even the bike marker queries without an enabled policy. Let the
    // normal cleanup run once on dismount or when a policy is withdrawn.
    st.doors.passenger_exit = None;
    let aboard = st.rides_with_a_driver();
    if !aboard {
        st.doors.passenger_seen = None;
        if !st.doors.any_enabled && !st.doors.mounted && st.doors.pending.is_none() {
            st.doors.clear_bike_samples();
            return;
        }
    }
    let mesh = ride.as_deref().and_then(|r| bikes.door_ride(r));
    st.doors.sample_bikes(&bikes, ride.as_deref());
    st.doors.host_feet = player.as_deref().filter(|_| {
        !seat.as_deref().is_some_and(|s| s.seated || s.on.is_some() || s.attached)
            && !ride.as_deref().is_some_and(RideToggle::carries_player)
    }).map(|p| p.feet);
    st.doors.ride = mesh;
    // Kinematic drive writes the ECS root directly, bypassing UpdateMeshInstance.
    if let Some(r) = mesh.filter(|r| st.doors.policy(r.token).0 && !st.doors.frozen(r.token)) {
        if let Some(binding) = st.bindings.get_mut(&r.token) {
            if let ObjectSpec::Mesh(spec) = &mut binding.spec {
                spec.transform.translation = r.pos;
                spec.transform.rotation = r.rot;
            }
        }
    }
    if st
        .doors
        .pending
        .as_ref()
        .is_some_and(|p| p.event.phase == "request")
    {
        st.doors.pending = None;
    }
    let mount = if let Some(r) = mesh {
        st.mount_for(r.token, PLAYER_REF)
    } else {
        st.doors.policies.keys().find_map(|&t| st.mount_for(t, PLAYER_REF))
    };
    st.doors.mounted = mount.is_some();
    // Reserve a passenger's tap while the car is at a load door. Any door in its
    // reach counts: this game's copy of the driver is not asked where they look, and no line of
    // sight is taken past the other people aboard.
    let riding = aboard.then(|| st.passenger_mount()).flatten();
    let passenger_door = riding.as_ref().and_then(|m| {
        let sim = sim.as_deref()?;
        let here = loc.as_deref()?;
        if here.interior.is_some() {
            return None;
        }
        let origin = space::to_bevy(m.volume().0);
        visuals.iter().find_map(|(r, aabb, gt, visible)| {
            if !visible.get() || sim.refs.get(FormId(r.0))?.teleport.is_none() {
                return None;
            }
            link(sim, r.0, here.world)?;
            let (c, half) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
            let near = space::to_game(aim::nearest_box_point(origin, &gt.affine(), c, half)?);
            m.reaches(near).then_some(r.0)
        })
    });
    if passenger_door.is_some()
        && *state.get() == crate::PlayState::Playing
        && st.doors.pending.is_none()
    {
        st.doors.passenger_exit = riding.as_ref().map(|m| m.token);
        st.doors.mounted = true;
    }
    let seen = aboard.then(|| (riding.is_some(), passenger_door));
    if seen != st.doors.passenger_seen {
        if let Some((car, door)) = seen {
            info!("vehicle door: riding as a passenger, car found {car}, door in reach {door:08X?}");
        }
        st.doors.passenger_seen = seen;
    }
    st.doors.target = (|| {
        let m = mount.as_ref().filter(|_| !aboard)?;
        let p = player.as_deref()?;
        let physics = phys.as_deref_mut()?;
        let here = loc.as_deref()?;
        if here.interior.is_some()
            || mesh.is_some_and(|r| !r.driver)
            || *state.get() != crate::PlayState::Playing
            || st.doors.pending.is_some()
        {
            return None;
        }
        let crosshair = control.as_deref().and_then(|c| c.crosshair);
        let (eye, dir) = crate::control::Crosshair::ray(crosshair.as_ref(), p.eye(), p.look_dir());
        let mut filter = m.filter(physics);
        filter
            .exclude_layers
            .insert(fnv_phys::layers::INVISIBLE_WALL);
        let sim = sim.as_deref()?;
        let index = play.as_deref()?.index;
        let rt = script.as_deref().and_then(|s| s.rt.as_ref());
        let usable = |id: u32| {
            let r = FormId(id);
            !rt.is_some_and(|rt| {
                rt.game.activation_refused(r) || rt.game.culled(r) || rt.game.player_interaction_disabled(r)
            }) && crate::activate::describe(sim, index, id).is_some()
        };
        let linked = |id| {
            link(sim, id, here.world).is_some()
                && sim.base_of(id).and_then(|base| sim.forms.get(base))
                    .is_some_and(|f| matches!(f.data, BaseData::Door(_)))
        };
        let radius = m.half.length() + m.reach;
        let range = Vec3::from_array(eye).distance(Vec3::from_array(m.pos)) + radius;
        let hit = physics.world.queries().ray(eye, dir, range, &filter);
        let hit = hit.and_then(|h| {
            let (first, behind) = crate::activate::activation_hits(physics, eye, dir, &filter, h);
            // Boards across a doorway keep the door behind them, as on foot (#9056).
            let (o, d) = (space::to_bevy(eye), space::to_bevy(dir));
            let exit = first.form_id.and_then(|id| {
                let boxes = visuals.iter().filter(|(r, _, _, visible)| r.0 == id && visible.get());
                boxes
                    .filter_map(|(_, aabb, gt, _)| {
                        aim::ray_box_span(o, d, &gt.affine(), Vec3::from(aabb.center), Vec3::from(aabb.half_extents))
                    })
                    .map(|(_, exit)| exit)
                    .reduce(f32::max)
            });
            aim::door_behind(Some(first), behind.filter(|b| b.form_id.is_some_and(linked)), exit, usable)
        });
        // Only scan streamed, visible boxes for a player on a policy-enabled
        // mount. A wide gate's hinge can be far outside reach of its panel.
        let origin = space::to_bevy(m.volume().0);
        let bounds = visuals.iter().filter_map(|(r, aabb, gt, visible)| {
            if !visible.get() {
                return None;
            }
            let t = gt.affine();
            let (c, half) = (Vec3::from(aabb.center), Vec3::from(aabb.half_extents));
            let (center, size) = aim::bounding_sphere(&t, c, half);
            if center.distance_squared(origin) > (radius + size + m.half.z).powi(2)
                || sim.refs.get(FormId(r.0))?.teleport.is_none()
            {
                return None;
            }
            Some(DoorBounds {
                id: r.0,
                entry: aim::ray_box(space::to_bevy(eye), space::to_bevy(dir), &t, c, half),
                near: space::to_game(aim::nearest_box_point(origin, &t, c, half)?),
            })
        });
        let picked = m.pick_door(
            eye, dir, hit, bounds,
            |id| linked(id) && usable(id),
            |b| m.clear_segment(physics, sim, b),
        )?;
        Some((m.token, picked))
    })();
    activate_mount(
        &mut st,
        riding.or(mount),
        input.just_pressed(Control::Activate),
        input.pressed(Control::Activate),
        time.delta_secs(),
    );
}

fn activate_mount(
    st: &mut Phase2dState,
    mount: Option<Mount>,
    pressed: bool,
    down: bool,
    dt: f32,
) {
    st.doors.dismount = false;
    st.doors.tap = false;
    let target = st.doors.passenger_exit.map(|t| (t, None))
        .or_else(|| st.doors.target.map(|(t, pick)| (t, Some(pick.form_id))));
    let Some((t, id)) = target else {
        st.doors.held = None;
        return;
    };
    if pressed {
        st.doors.held = Some((t, id, 0.));
    }
    if let Some((old, door, secs)) = st.doors.held {
        if old != t || door != id {
            st.doors.held = None;
        } else if !down {
            st.doors.tap = id.is_some() && secs < crate::activate::HOLD_ACTIVATE;
            st.doors.held = None;
        } else {
            let elapsed = secs + dt;
            if secs < crate::activate::HOLD_ACTIVATE && elapsed >= crate::activate::HOLD_ACTIVATE {
                if let Some(m) = mount.filter(|m| {
                    m.token == t && matches!(m.riders.get(&PLAYER_REF), Some(Attachment::Seat(_)))
                }) {
                    if m.mesh.is_some() {
                        st.doors.dismount = true;
                    } else {
                        st.apply_command(
                            m.owner,
                            Phase2dCommand::DismountActor {
                                token: t,
                                actor: PLAYER_REF,
                            },
                        );
                    }
                }
            }
            st.doors.held = Some((t, id, elapsed));
        }
    }
}
type StateResource = bevy::prelude::State<crate::PlayState>;

fn notify(
    script: Option<&mut crate::script::ScriptState>,
    sim: &mut SimState,
    trip: &Trip,
    phase: &'static str,
) -> bool {
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else {
        return true;
    };
    notify_runtime(rt, sim, trip, phase)
}
fn notify_runtime(
    rt: &mut crate::script::Runtime,
    sim: &mut SimState,
    trip: &Trip,
    phase: &'static str,
) -> bool {
    dispatch_door(rt, sim, trip, phase, true).unwrap_or(true)
}

// A negotiated gate needs a positive mod verdict. Existing local notifications
// retain their behavior when there is no mod runtime or it is already in use.
fn dispatch_door(
    rt: &mut crate::script::Runtime, sim: &mut SimState, trip: &Trip, phase: &'static str,
    unavailable: bool,
) -> Result<bool, &'static str> {
    let Some(host) = rt.codemods.as_deref().and_then(|s| s.host.clone()) else {
        return Err("mod runtime absent");
    };
    let Ok(mut guard) = host.try_lock() else {
        return Err("mod runtime busy");
    };
    let mut event = trip.event.clone();
    event.phase = phase;
    Ok(crate::script::with_world(rt, sim, |rt| {
        guard.dispatch_door_with_fallback(&mut rt.game, &trip.mount.owner, &event, unavailable)
    }))
}
impl Phase2dBridge {
    pub fn bind_mount_collider(&self, t: HandleToken, id: u32) {
        self.lock().doors.colliders.insert(t, id);
    }
    /// The extent of a spawned rig's model, which sizes its mount.
    pub fn set_rig_bounds(&self, t: HandleToken, bounds: Option<super::rig_box::RigBounds>) {
        let mut st = self.lock();
        match bounds {
            Some(b) => st.doors.bounds.insert(t, b),
            None => st.doors.bounds.remove(&t),
        };
    }
    pub fn project_door(
        &self,
        sim: &SimState,
        project: impl FnOnce(u32, [f32; 3], f32) -> Option<[f32; 3]>,
    ) {
        let mut st = self.lock();
        let door = st
            .doors
            .pending
            .as_ref()
            .map(|t| t.event.door)
            .or_else(|| st.doors.remote.front().map(|r| r.3));
        if st.doors.project.map(|p| p.0) == door {
            return;
        }
        st.doors.project = door.and_then(|id| {
            let tp = sim.refs.get(FormId(id))?.teleport?;
            let w = sim.refs.world_of(sim.refs.teleport_cell(&tp)?)?;
            Some((id, project(w.0, tp.pos, 20. * M)?))
        });
    }
    pub fn door_prompt_active(&self) -> bool {
        self.lock().doors.target.is_some()
    }
    pub fn ride_in_transit(&self) -> bool {
        self.lock().doors.pending.as_ref().is_some_and(|t| t.mount.mesh.is_some())
    }
    pub fn take_bike_ready(&self) -> Option<(Entity, u32, u32)> {
        self.lock().doors.bike_ready.take()
    }
    pub(crate) fn ride_dismount(&self) -> bool {
        self.lock().doors.dismount
    }
    pub fn reserve_activate(&self) -> bool {
        let st = self.lock();
        st.doors.pending.is_some() || st.doors.target.is_some() || st.doors.passenger_exit.is_some()
    }
    pub(crate) fn door_target(
        &self,
        sim: &SimState,
        play: &crate::PlayWorld,
        new: &mut Option<Targeted>,
    ) {
        let st = self.lock();
        // A passenger has no door to open: the way through is the driver's.
        if st.rides_with_a_driver() {
            if st.doors.passenger_exit.is_some() {
                *new = st.passenger_exit_prompt();
            } else if st.doors.mounted || new.as_ref().is_some_and(|t| matches!(t.action, Action::Travel { .. })) {
                *new = None;
            }
            return;
        }
        if !st.doors.mounted {
            return;
        }
        // Preserve the native prompt (including renamed destinations) when
        // both picks agree. A custom action must not bypass request_door.
        if let (Some((_, p)), Some(t)) = (st.doors.target, new.as_ref()) {
            if t.form_id == p.form_id
                && matches!(t.action, Action::Travel { .. } | Action::Unlock | Action::Locked { .. })
            {
                return;
            }
        }
        *new = st.doors.target.and_then(|(_, aim::Pick { form_id, distance, source })| {
            let (name, action) = crate::activate::describe(sim, play.index, form_id)?;
            Some(Targeted {
                form_id,
                name,
                action,
                distance,
                source,
                crime: false,
                empty: false,
                through: None,
            })
        });
    }
    /// The player rides in a vehicle someone else drives.
    pub(crate) fn passenger_in_car(&self) -> bool {
        self.lock().rides_with_a_driver()
    }
    pub(crate) fn mounted_tap(&self) -> Option<bool> {
        let st = self.lock();
        st.doors.mounted.then_some(st.doors.tap)
    }
    pub(crate) fn request_door(
        &self,
        sim: &mut SimState,
        script: Option<&mut crate::script::ScriptState>,
        door: u32,
        here: Location,
    ) -> bool {
        let Some((from_cell, to_cell, to_worldspace)) = link(sim, door, here.world) else {
            return false;
        };
        if here.interior.is_some() {
            return false;
        }
        let Some(tp) = sim.refs.get(FormId(door)).and_then(|d| d.teleport) else {
            return false;
        };
        let travel = Travel {
            world: Some(to_worldspace),
            interior: None,
            feet: tp.pos,
            heading_deg: crate::activate::outcome::heading_deg(tp.rot),
            pitch_deg: None,
        };
        let trip = {
            let mut st = self.lock();
            let Some((token, aim::Pick { form_id: id, .. })) = st.doors.target else {
                return false;
            };
            let hosts = st.coop_guest_mode && !st.guest_takes_rig(token);
            if door != id || st.doors.pending.is_some() || st.doors.solo.is_some() || hosts {
                return false;
            }
            let Some(mount) = st.mount_for(token, PLAYER_REF) else {
                return false;
            };
            let event = DoorEvent {
                token,
                kind: mount.kind(),
                persist_id: mount.persist_id.clone(),
                door,
                from_cell,
                to_cell,
                to_worldspace,
                phase: "request",
                pos: mount.pos,
                rot: mount.rot,
                seat_pos: mount.riders[&PLAYER_REF].world(mount.pos, mount.rot),
            };
            let trip = Trip {
                departed: false,
                mount,
                event,
                travel,
                origin: here.world,
            };
            st.doors.pending = Some(trip.clone());
            trip
        };
        if !notify(script, sim, &trip, "request") {
            self.lock().doors.pending = None;
            return false;
        }
        self.frozen(trip.mount.token)
    }
    pub(crate) fn confirm_door(
        &self,
        sim: &mut SimState,
        rt: Option<&mut crate::script::Runtime>,
        door: u32,
        travel: Travel,
        scripted: bool,
    ) -> bool {
        let trip = {
            let mut st = self.lock();
            let Some(trip) = st.doors.pending.as_mut() else {
                return false;
            };
            if trip.event.phase != "request"
                || trip.event.door != door
                || travel.interior.is_some()
                || travel.world != Some(trip.event.to_worldspace)
            {
                return false;
            }
            trip.travel = travel;
            trip.event.phase = if scripted { "scripted" } else { "start" };
            trip.clone()
        };
        if let Some(rt) = rt {
            notify_runtime(rt, sim, &trip, "start");
        }
        self.frozen(trip.mount.token)
    }
    /// A restart cover took the trip away before placement. No fade can finish it.
    pub(crate) fn cancel_door(&self, travel: Travel) {
        let mut st = self.lock();
        if st
            .doors
            .pending
            .as_ref()
            .is_some_and(|p| p.travel == travel && p.event.phase != "placed")
        {
            st.doors.block_gate("travel cancelled before placement");
            st.doors.pending = None;
        }
    }

    pub(crate) fn finish_door(
        &self,
        sim: &mut SimState,
        mut script: Option<&mut crate::script::ScriptState>,
    ) {
        let trip = self.lock().doors.pending.clone();
        if let Some(t) = trip.filter(|t| t.event.phase == "placed") {
            if let Some(second) = t.alongside() {
                notify(script.as_deref_mut(), sim, &second, "done");
            }
            notify(script, sim, &t, "done");
            let mut st = self.lock();
            if st.coop_guest_mode && st.doors.frozen(t.mount.token) {
                st.doors.bike_ready = t
                    .mount
                    .mesh
                    .map(|root| (root, t.event.door, t.event.to_worldspace));
            }
            st.doors.gate_peer = None;
            st.doors.pending = None;
        }
    }
}

/// How far along the door's heading a mount of this size looks for room, in metres.
fn reach_m(half: Vec3) -> f32 {
    (half.x.max(half.y) / M * 12.).clamp(12., 40.)
}
/// Every half metre along `forward`, and up to 2 m to either side there.
fn search(
    marker: Vec3,
    forward: Vec3,
    reach_m: f32,
    mut clear: impl FnMut(Vec3) -> Option<Vec3>,
    fallback: impl FnOnce() -> Option<Vec3>,
) -> Option<Vec3> {
    let side = forward.cross(Vec3::Z).normalize_or_zero();
    (0..=(reach_m * 2.) as u32)
        .find_map(|i| {
            let along = marker + forward * (i as f32 * 0.5 * M);
            [0., 1., -1., 2., -2.]
                .into_iter()
                .find_map(|s| clear(along + side * (s * M)))
        })
        .or_else(|| {
            fallback()
                .filter(|p| p.distance(marker) <= 20. * M)
                .and_then(clear)
        })
}
/// Why [`placement`] passed a spot over, and what stood there.
#[derive(Clone, Copy, Debug)]
enum Miss {
    Unloaded,
    NoGround,
    Steep,
    Uneven,
    Blocked(Option<fnv_phys::Owner>),
    Hidden(fnv_phys::Owner),
    Rider(Option<fnv_phys::Owner>),
}
/// The spots a landing search passed over: how many for each reason, and the one nearest
/// the arrival.
#[derive(Default)]
struct Misses {
    count: [u32; 7],
    nearest: Option<(Vec3, Miss)>,
}
impl Misses {
    fn add(&mut self, from: Vec3, at: Vec3, why: Miss) {
        let reason = match why {
            Miss::Unloaded => 0,
            Miss::NoGround => 1,
            Miss::Steep => 2,
            Miss::Uneven => 3,
            Miss::Blocked(_) => 4,
            Miss::Hidden(_) => 5,
            Miss::Rider(_) => 6,
        };
        self.count[reason] += 1;
        if self.nearest.is_none_or(|(p, _)| at.distance_squared(from) < p.distance_squared(from)) {
            self.nearest = Some((at, why));
        }
    }
}
impl std::fmt::Display for Misses {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [unloaded, no_ground, steep, uneven, blocked, hidden, rider] = self.count;
        write!(f, "collision not loaded {unloaded}, no ground {no_ground}, steep {steep}, uneven {uneven}, box touches {blocked}, out of sight {hidden}, no room for a rider {rider}")?;
        if let Some((p, why)) = self.nearest {
            write!(f, "; nearest passed over ({:.0}, {:.0}, {:.0}): ", p.x, p.y, p.z)?;
            match why {
                Miss::Blocked(by) => write!(f, "Blocked({by:?})")?,
                Miss::Hidden(by) => write!(f, "Hidden({by:?})")?,
                Miss::Rider(by) => write!(f, "Rider({by:?})")?,
                plain => write!(f, "{plain:?}")?,
            }
        }
        Ok(())
    }
}
fn check_riders(
    queries: &fnv_phys::Queries<'_>,
    f: &fnv_phys::Filter,
    m: &Mount,
    pos: [f32; 3],
    rot: [f32; 4],
) -> Result<(), Miss> {
    let rotation = Mat3::from_quat(Quat::from_array(rot)).transpose().to_cols_array();
    for a in m.riders.values() {
        let feet = Vec3::from_array(a.world(pos, rot));
        let at = fnv_collide::Iso {
            translation: (feet + Vec3::Z * 48.).to_array(),
            rotation,
        };
        let body = fnv_collide::Shape::Box {
            half_extents: [16., 16., 46.],
        };
        match queries.overlap(&body, &at, f) {
            Ok(hits) if hits.is_empty() => {}
            hits => return Err(Miss::Rider(hits.ok().and_then(|h| h.first().copied()))),
        }
    }
    Ok(())
}

/// Searching can lift a mount onto the ground. A correction (`fixed`) keeps the height the
/// callback gave it: on a slope that is below the highest ground under the footprint, so
/// only the body box is lifted over it, as the search does.
fn landing_check<'a>(
    phys: &'a mut PhysState, m: &'a Mount, marker: Vec3, q: Quat, fixed: bool,
) -> impl FnMut(Vec3) -> Result<Vec3, Miss> + 'a {
    let f = m.filter(phys);
    let half = m.half;
    let shape = fnv_collide::Shape::Box {
        half_extents: half.to_array(),
    };
    let bounds_rotation = if fixed {
        Quat::from_rotation_z(super::rig_box::yaw(q.to_array()))
    } else {
        q
    };
    let rotation = Mat3::from_quat(bounds_rotation).transpose().to_cols_array();
    move |p: Vec3| -> Result<Vec3, Miss> {
        if !phys.ready_at(p.to_array()) {
            return Err(Miss::Unloaded);
        }
        let rays = [(0., 0.), (-1., -1.), (-1., 1.), (1., -1.), (1., 1.)]
            .map(|(x, y)| p + bounds_rotation * Vec3::new(x * half.x, y * half.y, 1.5 * M));
        if m.group.is_some() && rays.iter().any(|ray| !phys.ready_at(ray.to_array())) {
            return Err(Miss::Unloaded);
        }
        let queries = phys.world.queries_no_hitvol();
        let mut floor = f32::NEG_INFINITY;
        let mut low = f32::INFINITY;
        for ray in rays {
            let Some(h) = queries.ray(ray.to_array(), [0., 0., -1.], 4. * M, &f) else {
                return Err(Miss::NoGround);
            };
            if h.normal[2] < 0.72 {
                return Err(Miss::Steep);
            }
            floor = floor.max(h.point[2]);
            low = low.min(h.point[2]);
        }
        if floor - low > 0.65 * M {
            return Err(Miss::Uneven);
        }
        let center = if fixed {
            if (p.z - floor).abs() > 0.65 * M {
                return Err(Miss::Uneven);
            }
            Vec3::new(p.x, p.y, floor.max(p.z) + m.clearance.max(half.z) + 2.)
        } else {
            Vec3::new(p.x, p.y, floor + m.clearance.max(half.z) + 2.)
        };
        let at = fnv_collide::Iso {
            translation: center.to_array(),
            rotation,
        };
        match queries.overlap(&shape, &at, &f) {
            Ok(hits) if hits.is_empty() => {}
            hits => return Err(Miss::Blocked(hits.ok().and_then(|h| h.first().copied()))),
        }
        // Not behind a wall: the spot is in sight of the arrival, over low clutter.
        let from = marker + Vec3::Z * 1.5 * M;
        let sight = Vec3::new(p.x, p.y, floor + 1.5 * M) - from;
        if sight.length() > 1. {
            if let Some(h) = queries.ray(from.to_array(), sight.to_array(), sight.length(), &f) {
                if !matches!(h.owner, fnv_phys::Owner::Character { .. } | fnv_phys::Owner::Actor { .. }) {
                    return Err(Miss::Hidden(h.owner));
                }
            }
        }
        let root = if fixed {
            p
        } else if m.phys.is_some() {
            center
        } else {
            center - Vec3::Z * half.z
        };
        check_riders(&queries, &f, m, root.to_array(), q.to_array())?;
        Ok(root)
    }
}

fn placement(
    phys: &mut PhysState,
    trip: &Trip,
    project: Option<&Projection>,
) -> Option<([f32; 3], [f32; 4])> {
    if trip.mount.group.is_some() {
        return bike::landing(phys, trip, project).map(|spot| spot.bike);
    }
    single_spot(phys, trip, project, None)
}

fn single_spot(
    phys: &mut PhysState, trip: &Trip, project: Option<&Projection>, avoid: Option<([f32; 3], f32)>,
) -> Option<bike::Pose> {
    let m = &trip.mount;
    let marker = Vec3::from_array(trip.travel.feet);
    let heading = -trip.travel.heading_deg.to_radians();
    let q = Quat::from_rotation_z(if m.mesh.is_some() {
        heading + std::f32::consts::FRAC_PI_2
    } else {
        heading
    });
    let half = m.half;
    let mut check = landing_check(phys, m, marker, q, false);
    let mut misses = Misses::default();
    let root = search(
        marker,
        m.forward(q.to_array()),
        reach_m(half),
        |p| {
            if avoid.is_some_and(|(other, gap)| {
                (p - Vec3::from_array(other)).truncate().length_squared() < gap * gap
            }) { return None }
            check(p).map_err(|why| misses.add(marker, p, why)).ok()
        },
        || {
            project
                .filter(|p| p.0 == trip.event.door)
                .map(|p| Vec3::from_array(p.1))
        },
    );
    let Some(root) = root else {
        warn!(
            "door {:08X}: no landing spot for the mount around ({:.0}, {:.0}, {:.0}), half extents ({:.0}, {:.0}, {:.0}): {misses}",
            trip.event.door, marker.x, marker.y, marker.z, half.x, half.y, half.z
        );
        return None;
    };
    Some((root.to_array(), q.to_array()))
}
fn move_record(object: Option<&mut SavedObject>, world: u32) {
    if let Some(o) = object {
        o.space = Some(SavedObjectSpace::Exterior(world));
        o.held = false;
    }
}
impl Phase2dState {
    fn adopt_clear_pose(
        &mut self, destination: &mut PhysState, m: &Mount, event: &mut DoorEvent, rider: u32,
    ) -> bool {
        let mut candidate = event.clone();
        if !self.doors.adopt_pose(m, &mut candidate, rider) {
            return false;
        }
        let q = Quat::from_array(candidate.rot);
        let root = Vec3::from_array(candidate.pos);
        let marker = self.doors.pending.as_ref().map_or(event.pos, |t| t.travel.feet);
        let mut corrected = m.clone();
        // The callback may have changed the rig's size with its turn.
        let scale = self.doors.rigs.get(&m.token).map_or(m.scale, |r| r.2);
        let grown = scale / m.scale;
        if grown.is_finite() && grown > 1. {
            corrected.half *= grown;
            corrected.clearance *= grown;
        }
        if let Some(&bounds) = self.doors.bounds.get(&m.token) {
            let body = super::rig_box::rig_box(candidate.rot, scale, Some(bounds));
            corrected.half = corrected.half.max(body.footing());
        }
        if !q.is_normalized() || !root.is_finite()
            || landing_check(destination, &corrected, Vec3::from_array(marker), q, true)(root).is_err()
        {
            // The callback already wrote the rig. Restore the checked landing too.
            if !self.relocate(destination, m, event.to_worldspace, event.pos, event.rot) {
                warn!("door: could not restore the rig after a blocked correction");
            }
            return false;
        }
        *event = candidate;
        true
    }

    fn relocate(
        &mut self,
        phys: &mut PhysState,
        m: &Mount,
        world: u32,
        pos: [f32; 3],
        rot: [f32; 4],
    ) -> bool {
        let t = m.token;
        if self.vehicles.contains_key(&t) {
            // The landing was checked already. The car is made again there, whichever
            // solver had it, and what it towed stays behind and is told.
            if let Some(from) = self.vehicles[&t].body {
                self.part_joints(t);
                let pid = self.vehicles[&t].phys_id;
                if phys.owner_mut(None, from).is_some() {
                    self.detach_body(phys, None, t, from, pid);
                } else {
                    self.pending_despawn_phys.push((from, t, pid));
                }
            }
            let v = self.vehicles.get_mut(&t).expect("vehicle");
            v.body = None;
            v.away = None;
            if let Some(origin) = &mut v.origin { *origin = world; }
            v.teleport = None;
            v.crossing = None;
            v.contact = None;
            v.wheel_speeds.clear();
            v.last_state.pos = pos;
            v.last_state.rot = rot;
            v.last_state.speed_kmh = 0.;
            v.last_state.linear_vel = [0.; 3];
            v.last_state.angular_vel = [0.; 3];
            v.pending_forces.clear();
            v.pending_torques.clear();
            v.controls = default();
            v.remote_controls = None;
            v.remote_pose_override = None;
            move_record(v.object.as_mut(), world);
        } else if m.mesh.is_some() {
            if let Some(b) = self.bindings.get_mut(&t) {
                let ObjectSpec::Mesh(spec) = &mut b.spec else { return false };
                spec.transform.translation = pos;
                spec.transform.rotation = rot;
                move_record(Some(&mut b.object), world);
            }
        } else {
            if !self
                .backend
                .as_ref()
                .is_some_and(|b| b.move_rig(&m.owner, t, pos, rot, m.scale))
            {
                return false;
            }
            self.doors.rigs.insert(t, (pos, rot, m.scale));
            if let Some(b) = self.bindings.get_mut(&t) {
                if let ObjectSpec::Rig(r) = &mut b.spec {
                    r.pos = pos;
                    r.rot = rot;
                    r.scale = m.scale;
                }
                move_record(Some(&mut b.object), world);
            }
        }
        self.doors.worlds.insert(t, world);
        true
    }
}
impl Phase2dBridge {
    pub(crate) fn place_door(
        &self,
        travel: Travel,
        phys: &mut PhysState,
        player: &mut Player,
        sim: &mut SimState,
        mut script: Option<&mut crate::script::ScriptState>,
        rides: &mut DoorPlacement,
    ) -> Option<Travel> {
        let (mut trip, project) = {
            let st = self.lock();
            (st.doors.pending.clone()?, st.doors.project)
        };
        if trip.travel != travel {
            let mut st = self.lock();
            st.doors
                .block_gate("arrival does not match requested travel");
            st.doors.pending = None;
            return None;
        }
        let m = &trip.mount;
        if trip.event.phase == "return" {
            if let Some(s) = rides.seat.as_deref_mut().filter(|_| m.has_rider(PLAYER_REF)) {
                s.hold = Some(trip.event.seat_pos);
                s.moved_away = false;
                s.seated = true;
                s.leave = false;
            }
            let mut st = self.lock();
            // Sent back: the seats wait there too until the mount's pose is read again.
            for mount in std::iter::once(m).chain(m.companion()) {
                st.attachments.mount_moved(mount.token, |actor| {
                    if actor == PLAYER_REF {
                        trip.event.seat_pos
                    } else {
                        mount
                            .riders
                            .get(&actor)
                            .map_or(mount.pos, |r| r.world(mount.pos, mount.rot))
                    }
                });
            }
            st.doors.pending = None;
            st.doors.gate_peer = None;
            return None;
        }
        let replica = trip.event.phase == "replica";
        let gate = trip.event.phase == "gate-host";
        let group = m.group.as_ref().and_then(|_| {
            let mut live = trip.clone();
            live.travel.feet = trip.event.pos;
            bike::landing(phys, &live, project.as_ref())
        });
        let landing = if m.group.is_some() {
            group.as_ref().map(|spot| spot.bike)
        } else if replica {
            Some((trip.event.pos, trip.event.rot))
        } else if gate {
            // Recheck the exact staged footprint against the live scene, then
            // search for another safe position if a new obstacle appeared.
            let pos = Vec3::from_array(trip.travel.feet);
            let marker = Vec3::from_array(trip.event.pos);
            let q = Quat::from_array(trip.event.rot);
            let clear = landing_check(phys, m, marker, q, false)(pos).ok();
            clear.map(|p| (p.to_array(), trip.event.rot)).or_else(|| {
                let mut fallback = trip.clone();
                fallback.travel.feet = trip.event.pos;
                placement(phys, &fallback, None)
            })
        } else {
            placement(phys, &trip, project.as_ref())
        };
        let result = landing.filter(|&(pos, rot)| {
            if let Some(spot) = &group {
                return self.put_group(&trip, spot, rides, player, phys);
            }
            if let Some(root) = m.mesh {
                if !rides.place(root, pos, rot, player) {
                    return false;
                }
            }
            self.lock()
                .relocate(phys, m, trip.event.to_worldspace, pos, rot)
        });
        let Some((pos, rot)) = result else {
            if !gate {
                warn!(
                    "no safe mounted landing for door {:08X}, returning to origin",
                    trip.event.door
                );
            }
            if let Some(corner) = rides.corner.as_deref_mut() {
                corner.push(Note { text: fnv_util::words::tr(NO_ROOM).into(), ..Note::default() });
            }
            let forward = m.forward(m.rot);
            let back = Travel {
                world: Some(trip.origin),
                interior: None,
                feet: trip.event.seat_pos,
                heading_deg: forward.x.atan2(forward.y).to_degrees(),
                pitch_deg: None,
            };
            let mut st = self.lock();
            if gate {
                st.doors.block_gate(if landing.is_some() {
                    "could not place mount and riders at live landing"
                } else {
                    "no safe live landing"
                });
            }
            st.doors.pending = if m.mesh.is_some() || gate || trip.event.phase == "remote-car" {
                trip.travel = back;
                trip.event.phase = "return";
                Some(trip)
            } else {
                None
            };
            return Some(back);
        };
        if gate {
            let mut st = self.lock();
            st.doors.gate_placed = st.doors.gate_peer.take();
            let cell = FormId(trip.event.to_cell);
            trip.event.to_cell = sim.refs.exterior_cell_at(cell, pos).unwrap_or(cell).0;
        }
        trip.event.pos = pos;
        trip.event.rot = rot;
        let host = group.as_ref().map(|spot| spot.host);
        if !matches!(trip.event.phase, "scripted" | "replica") {
            let cell = Some(FormId(trip.event.to_cell));
            if let Ok(p) = sim.world.get(FormId::PLAYER_REF) {
                p.pos = host.unwrap_or_else(|| if gate {
                    m.riders[&PLAYER_REF].world(pos, rot)
                } else { pos });
                p.cell = cell;
                p.rot[2] = travel.heading_deg.to_radians();
            }
            if let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) {
                crate::script::with_world(rt, sim, |rt| {
                    rt.game.complete_door_crossing(
                        FormId(trip.event.door),
                        cell,
                        Some((Some(FormId(trip.event.from_cell)), trip.event.seat_pos)),
                    );
                });
            }
        }
        trip.event.phase = "placed";
        for (&actor, &a) in &m.riders {
            let feet = if actor == PLAYER_REF && replica {
                travel.feet
            } else {
                a.world(pos, rot)
            };
            phys.codemod_set_velocity(actor, [0.; 3]);
            if actor == PLAYER_REF {
                trip.event.seat_pos = feet;
                place_dismounted_player(phys, player, feet);
                player.heading = travel.heading_deg.to_radians();
            } else if let Some(n) = phys.npcs.get_mut(&actor) {
                phys.world.place_character(&mut n.ch, feet);
            }
            if let Ok(r) = sim.world.get(FormId(actor)) {
                r.pos = feet;
                r.cell = Some(FormId(trip.event.to_cell));
            }
        }
        if let Some(spot) = group
            .as_ref()
            .filter(|_| !m.riders.contains_key(&PLAYER_REF))
        {
            trip.event.seat_pos = spot.driver;
            phys.codemod_set_velocity(PLAYER_REF, [0.; 3]);
            place_dismounted_player(phys, player, spot.host);
            player.heading = travel.heading_deg.to_radians();
        }
        if let Some(root) = m.mesh.filter(|_| m.riders.contains_key(&PLAYER_REF)) {
            rides.align_bike(root, pos, trip.event.seat_pos, rot);
        }
        if let Some(s) = rides.seat.as_deref_mut()
            .filter(|_| matches!(m.riders.get(&PLAYER_REF), Some(Attachment::Seat(_)))
                || m.companion().is_some_and(|other| other.riders.contains_key(&PLAYER_REF)))
        {
            s.hold = Some(host.unwrap_or(trip.event.seat_pos));
            s.moved_away = false;
            s.seated = true;
            s.leave = false;
        }
        {
            let mut st = self.lock();
            st.doors.pending = Some(trip.clone());
            if let Some((at, turn)) = group.as_ref().and_then(|s| s.other) {
                if let Some(other) = st.doors.pending.as_mut()
                    .and_then(|t| t.mount.group.as_mut()).and_then(|g| g.other.as_mut()) {
                    other.pos = at;
                    other.rot = turn;
                }
            }
            st.attachments.mount_moved(m.token, |actor| {
                if actor == PLAYER_REF && replica {
                    travel.feet
                } else {
                    m.riders.get(&actor).map_or(pos, |r| r.world(pos, rot))
                }
            });
        }
        if let Some(spot) = &group {
            if !self.place_company(&trip, spot, sim, phys, script.as_deref_mut()) {
                return None;
            }
        }
        self.notify_placed(script, sim, &trip, replica);
        let mut st = self.lock();
        if !st.doors.frozen(m.token) {
            return None;
        }
        if !replica && st.adopt_clear_pose(phys, m, &mut trip.event, PLAYER_REF) {
            let (pos, rot) = (trip.event.pos, trip.event.rot);
            for (&actor, &seat) in &m.riders {
                let feet = seat.world(pos, rot);
                if actor == PLAYER_REF {
                    place_dismounted_player(phys, player, feet);
                } else if let Some(n) = phys.npcs.get_mut(&actor) {
                    phys.world.place_character(&mut n.ch, feet);
                }
                if let Ok(r) = sim.world.get(FormId(actor)) {
                    r.pos = feet;
                }
            }
            st.attachments.mount_moved(m.token, |actor| {
                m.riders.get(&actor).map_or(pos, |r| r.world(pos, rot))
            });
            st.doors.pending = Some(trip.clone());
        }
        if !st.coop_guest_mode {
            let e = &trip.event;
            st.doors.replicate(m, e.door, e.to_worldspace, e.pos, e.rot);
        }
        None
    }
    fn notify_placed(
        &self, script: Option<&mut crate::script::ScriptState>, sim: &mut SimState,
        trip: &Trip, replica: bool,
    ) {
        self.lock().doors.begin_placement(&trip.mount, replica);
        notify(script, sim, trip, "placed");
        self.lock().doors.landing = false;
    }
}

impl State {
    fn begin_placement(&mut self, mount: &Mount, replica: bool) {
        // A replicated rig and its passenger feet already share the sender's frame.
        // Still deliver the callback, but don't let it turn that rig a second time.
        self.landing = !replica || mount.mesh.is_some() || mount.phys.is_some();
    }

    /// A rig's placed callback may have changed the frame its seat offsets use.
    fn adopt_pose(&self, m: &Mount, event: &mut DoorEvent, rider: u32) -> bool {
        if m.mesh.is_some() || m.phys.is_some() {
            return false;
        }
        let Some(&(pos, rot, scale)) = self.rigs.get(&m.token) else { return false };
        if (pos, rot, scale) == (event.pos, event.rot, m.scale) {
            return false;
        }
        event.pos = pos;
        event.rot = rot;
        if let Some(a) = m.riders.get(&rider) {
            event.seat_pos = a.world(pos, rot);
        }
        true
    }

    fn replicate(&mut self, m: &Mount, door: u32, world: u32, pos: [f32; 3], rot: [f32; 4]) {
        if m.phys.is_some() {
            self.outgoing = Some((m.token, world, pos, rot));
        }
        for (&actor, &a) in &m.riders {
            if actor != PLAYER_REF && matches!(a, Attachment::Declared(_)) {
                self.arrivals.retain(|r| r.0 != actor);
                self.arrivals.push((
                    actor,
                    crate::coop_vehicles::Msg::RiderArrival {
                        mod_id: m.owner.mod_id.to_string(),
                        id: m.persist_id.clone().unwrap_or_default(),
                        door,
                        world,
                        pos,
                        rot,
                        feet: a.world(pos, rot),
                    },
                    m.token,
                ));
            }
        }
    }
}
impl Phase2dBridge {
    /// Forget a previous run before either door processing or a seat rebuild.
    pub fn release_guest_rider(&self, peer: u8, actors: [u32; 2]) {
        let mut st = self.lock();
        st.walkers.forget(peer);
        st.doors.bikes.remove(&peer);
        if st.doors.solo.as_ref().is_some_and(|r| r.driver.peer == peer) { st.doors.solo = None; }
        self.publish_activity(&st);
        st.doors.remote.retain(|r| r.2 != peer);
        if st.doors.gate_blocked.is_some_and(|((id, _), _)| id == peer) {
            st.doors.gate_blocked = None;
        }
        if st.doors.gate_peer.is_some_and(|(id, _)| id == peer) {
            st.doors.gate_peer = None;
            if st.doors.pending.as_ref().is_some_and(|t| t.event.phase == "gate-ready") {
                st.doors.pending = None;
            }
        }
        st.doors.arrivals.retain(|(actor, ..)| !actors.contains(actor));
        for policy in st.doors.policies.values_mut() {
            policy.riders.retain(|actor, _| !actors.contains(actor));
            if policy.driver.is_some_and(|id| actors.contains(&id)) {
                policy.driver = None;
            }
        }
        if let Some(trip) = &mut st.doors.pending {
            trip.mount.riders.retain(|actor, _| !actors.contains(actor));
        }
        if let Some(ride) = &mut st.doors.ride {
            if ride.passenger.is_some_and(|(actor, _)| actors.contains(&actor)) {
                ride.passenger = None;
            }
        }
        st.pending_mount.retain(|r| !actors.contains(&r.3));
        st.pending_dismount.retain(|r| !actors.contains(&r.2));
        st.pending_throws.retain(|(_, r)| !actors.contains(&r.actor));
        st.attachments.release_riders(actors);
        st.traffic.forget(actors);
        for v in st.vehicles.values_mut() {
            let bound = v.remote_riders.remove(&peer);
            for (seat, spec) in v.seats.iter_mut().zip(&v.spec.seats) {
                if seat.is_some_and(|id| actors.contains(&id) || Some(id) == bound) {
                    *seat = None;
                    if spec.role == fnv_codemod::phase2d::SeatRole::Driver {
                        v.controls = VehicleControls { brake: 1., handbrake: true, ..default() };
                        v.crossing = None;
                        v.remote_controls = None;
                    }
                }
            }
        }
    }

    pub fn still_riding(&self, token: HandleToken, actor: u32) -> bool {
        let st = self.lock();
        st.vehicles.get(&token).is_some_and(|v| v.seats.contains(&Some(actor)))
            || st.doors.policies.get(&token).is_some_and(|p| p.enabled && p.riders.contains_key(&actor))
            || st.doors.ride.is_some_and(|r| r.token == token && r.passenger.is_some_and(|p| p.0 == actor))
            || st.mesh.live.get(&actor).is_some_and(|(_, m)| m.token == token
                && !st.mesh.pending.contains(&(actor, m.generation)) && st.doors.policy(token).0)
    }

    pub(crate) fn take_declared_arrivals(&self) -> Vec<(u32, crate::coop_vehicles::Msg, HandleToken)> {
        std::mem::take(&mut self.lock().doors.arrivals)
    }
    pub(crate) fn take_rig_intent(&self) -> Option<u32> {
        self.lock().doors.rig_intent.take()
    }
    pub(crate) fn queue_rig_door(&self, actor: u32, peer: u8, door: u32) {
        let mut st = self.lock();
        if st.coop_guest_mode || st.doors.remote.iter().any(|r| r.2 == peer) {
            return;
        }
        let mut rigs =
            st.doors.policies.iter().filter(|(t, p)| {
                p.enabled && p.driver == Some(actor) && !st.vehicles.contains_key(t)
            });
        let Some((&token, _)) = rigs.next() else {
            return;
        };
        if rigs.next().is_none() {
            st.doors.remote.push_back((token, actor, peer, door));
        }
    }
    pub(crate) fn follow_declared(
        &self,
        mod_id: &str,
        id: &str,
        arrival: RiderArrival,
    ) {
        let RiderArrival { world, rot, feet, .. } = arrival;
        let mut st = self.lock();
        if !st.coop_guest_mode {
            return;
        }
        let matches_arrival = |m: &Mount| {
            m.owner.mod_id.as_ref() == mod_id && m.persist_id.as_deref().unwrap_or_default() == id
        };
        let local = if let Some(ride) = st.doors.ride {
            // A delayed arrival must not pull a different ride through the door.
            let Some(m) = st.mount_for(ride.token, PLAYER_REF).filter(matches_arrival) else {
                return;
            };
            Some(m)
        } else {
            let mut mounts = st.doors.policies.keys()
                .filter_map(|&t| st.mount_for(t, PLAYER_REF)).peekable();
            let riding = mounts.peek().is_some();
            let matched = mounts.find(matches_arrival);
            if riding && matched.is_none() {
                return;
            }
            matched
        };
        let forward = local.as_ref().map_or_else(
            || Quat::from_array(rot) * Vec3::Y,
            |m| m.forward(rot),
        );
        st.doors.follow = Some(Follow {
            travel: Travel {
                world: Some(world),
                interior: None,
                feet,
                heading_deg: forward.x.atan2(forward.y).to_degrees(),
                pitch_deg: None,
            },
            car: None,
            replica: local.filter(|m| m.phys.is_none()).map(|m| (m, arrival)),
        });
    }
}
/// The player sits in `v` and someone else is in its driver's seat.
fn someone_else_drives(v: &LiveVehicle) -> bool {
    v.seats.contains(&Some(PLAYER_REF))
        && v.spec.seats.iter().zip(&v.seats).any(|(seat, actor)| {
            seat.role == fnv_codemod::phase2d::SeatRole::Driver && actor.is_some_and(|a| a != PLAYER_REF)
        })
}
impl Phase2dState {
    fn rides_with_a_driver(&self) -> bool {
        self.vehicles.values().any(someone_else_drives)
    }
    fn passenger_exit_prompt(&self) -> Option<Targeted> {
        let v = self.vehicles.get(&self.doors.passenger_exit?)?;
        if !someone_else_drives(v) || v.use_prompt == VehicleUsePrompt::None {
            return None;
        }
        Some(Targeted {
            form_id: 0,
            name: v.spec.name.clone(),
            action: Action::Custom("Hold to Get Out".into()),
            distance: 0.,
            source: aim::Source::Bounds,
            crime: false,
            empty: false,
            through: None,
        })
    }
}
fn stage_routes(
    routes: Vec<GateMove>, mut stage: impl FnMut(GateMove) -> Option<GateMove>,
) -> Option<Vec<(GateMove, GateMove)>> {
    if routes.is_empty() { return None }
    routes.into_iter().map(|m| stage(m).map(|landing| (m, landing))).collect()
}

fn valid_intent(
    owner: crate::vehicle_custom::VehicleOwner,
    peer: u8,
    driver: bool,
    exterior: bool,
    near: bool,
    locked: bool,
) -> bool {
    driver
        && (owner == crate::vehicle_custom::VehicleOwner::Player
            || owner == crate::vehicle_custom::VehicleOwner::CoopPlayer(peer))
        && exterior
        && near
        && !locked
}

/// Scripted or unavailable doors may never use the legacy raw XTEL path.
pub(crate) fn asks_its_script(sim: &mut SimState, script: Option<&mut crate::script::ScriptState>, door: u32) -> bool {
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return true };
    let id = FormId(door);
    crate::script::with_world(rt, sim, |rt| {
        let g = &rt.game;
        g.door_has_activate_block(id) || g.activation_refused(id) || g.culled(id) || g.player_interaction_disabled(id)
    })
}

impl Phase2dBridge {
    pub(crate) fn guest_drives_bike(&self) -> bool {
        let st = self.lock();
        st.coop_guest_mode && st.doors.ride.is_some_and(|r| r.driver)
    }

    pub(crate) fn ask_gate(&self, door: u32, here: Location, agreed: bool) -> bool {
        let mut st = self.lock();
        if !st.coop_guest_mode { return false }
        let refused = |reason: &str| {
            info!("mounted gate {door:08X} guest refused locally: {reason}");
            true
        };
        let Some((token, _)) = st.doors.target.filter(|(_, p)| p.form_id == door) else {
            return st.doors.ride.is_some() && refused("bike target changed");
        };
        let busy = || {
            if here.interior.is_some() {
                Some("interior source")
            } else if st.doors.pending.is_some() {
                Some("transfer pending")
            } else if st.doors.gate.is_some() {
                Some("request queued")
            } else if st.doors.follow.is_some() {
                Some("already following a transfer")
            } else {
                None
            }
        };
        if let Some(r) = st.doors.ride {
            // Consume the tap even on an older connection. No raw or rig intent.
            if !agreed {
                return refused("host did not negotiate bike gates");
            }
            if !r.driver {
                return refused("bike passenger");
            }
            if r.token != token {
                return refused("bike token changed");
            }
            if !st.doors.policy(token).0 {
                return refused("bike door policy disabled");
            }
            if let Some(reason) = busy() {
                return refused(reason);
            }
            let Some(ride) = bike::cookie(&st, token) else {
                return refused("no persistent bike identity");
            };
            st.doors.gate = Some(GateSeat {
                door, token, actor: PLAYER_REF, origin: here.world, driver: 0, host_seat: None, ride, bike: None,
            });
            return true;
        }
        if !agreed {
            return false;
        }
        let Some(v) = st.vehicles.get(&token) else {
            return false;
        };
        if let Some(reason) = busy() {
            return refused(reason);
        }
        let Some(driver) = driver_seat(v, PLAYER_REF) else {
            return refused("not car driver");
        };
        st.doors.gate = Some(GateSeat {
            door, token, actor: PLAYER_REF, origin: here.world, driver, host_seat: None, ride: token.get(), bike: None,
        });
        true
    }

    pub(crate) fn take_gate(&self) -> Option<GateSeat> { self.lock().doors.gate.take() }

    pub(crate) fn gate_busy(&self) -> bool {
        let st = self.lock();
        st.doors.pending.is_some() || st.doors.solo.is_some() || st.doors.outgoing.is_some()
    }

    pub(crate) fn remote_car_crossing(&self) -> bool {
        let st = self.lock();
        st.doors.solo.is_some() || st.doors.guest_gate || st.doors.follow.as_ref().is_some_and(|f| f.car.is_some())
            || st.doors.pending.as_ref().is_some_and(|p| (p.mount.phys.is_some() || p.mount.group.is_some())
                && matches!(p.event.phase, "gate-ready" | "gate-host" | "remote-car" | "return"))
    }

    pub(crate) fn take_gate_placed(&self) -> Option<(u8, u32)> {
        self.lock().doors.gate_placed.take()
    }

    pub(crate) fn take_gate_blocked(&self) -> Option<(u8, u32)> {
        let ((peer, seq), reason) = self.lock().doors.gate_blocked.take()?;
        info!("mounted gate guest {peer} seq {seq} refused at placement: {reason}");
        Some((peer, seq))
    }

    pub(crate) fn clear_gate(&self) {
        let mut st = self.lock();
        st.doors.clear_bike_samples();
        st.doors.bike_ready = None;
        st.doors.gate = None;
        st.doors.solo = None;
        st.doors.warming.clear();
        st.doors.guest_gate = false;
        st.doors.gate_blocked = None;
        st.doors.gate_placed = None;
        st.doors.gate_peer = None;
        if st.doors.pending.as_ref().is_some_and(|p| p.event.phase == "gate-ready") {
            st.doors.pending = None;
        }
    }

    pub(crate) fn gate_current(&self, sim: &SimState, s: GateSeat) -> bool {
        let st = self.lock();
        if s.is_bike() {
            return st.coop_guest_mode && st.doors.pending.is_none() && st.doors.follow.is_none()
                && st.doors.here == Some(SavedObjectSpace::Exterior(s.origin))
                && st.doors.policy(s.token).0 && bike::cookie(&st, s.token) == Some(s.ride)
                && st.doors.ride.is_some_and(|r| r.token == s.token && r.driver)
                && link(sim, s.door, s.origin).is_some();
        }
        st.coop_guest_mode && st.doors.pending.is_none() && st.doors.follow.is_none()
            && st.doors.here == Some(SavedObjectSpace::Exterior(s.origin))
            && st.vehicles.get(&s.token).and_then(|v| driver_seat(v, PLAYER_REF)) == Some(s.driver)
            && link(sim, s.door, s.origin).is_some()
            && st.mount_for(s.token, PLAYER_REF).zip(sim.refs.get(FormId(s.door)))
                .is_some_and(|(m, d)| m.reaches(d.pos))
    }

    fn bind_gate(
        &self, sim: &SimState, phys: &PhysState, who: GateDriver, scripted: bool, solo: bool,
    ) -> Result<(GateSeat, Trip, HostAtGate), GateFailure> {
        use GateNotice::{Foot, Retry};
        let GateDriver { peer, actor, origin, feet, door, ride, .. } = who;
        let st = self.lock();
        if st.coop_guest_mode {
            return Err(Retry.because("cannot bind on guest"));
        }
        if st.doors.pending.is_some() {
            return Err(Retry.because("transfer pending"));
        }
        if st.doors.follow.is_some() {
            return Err(Retry.because("following another transfer"));
        }
        if !sim.present(door) {
            return Err(Retry.because("door not present"));
        }
        if actor == PLAYER_REF {
            return Err(Retry.because("peer maps to host player"));
        }
        let d = sim
            .refs
            .get(FormId(door))
            .ok_or(Foot.because("missing door reference"))?;
        if d.flags & fnv_sim::refs::INACCESSIBLE != 0
            || !sim
                .base_of(door)
                .and_then(|id| sim.forms.get(id))
                .is_some_and(|f| matches!(f.data, BaseData::Door(_)))
        {
            return Err(Foot.because("inaccessible or non-door reference"));
        }
        if bike::is_bike(ride) {
            return bike::bind(&st, sim, phys, who);
        }
        let mut cars = st
            .vehicles
            .iter()
            .filter(|(_, v)| v.seats.contains(&Some(actor)));
        let (&token, v) = cars
            .next()
            .ok_or(Retry.because("actor not seated in a car"))?;
        if cars.next().is_some() {
            return Err(Retry.because("actor seated in multiple cars"));
        }
        if v.remote_riders.get(&peer) != Some(&actor) {
            return Err(Retry.because("car rider mismatch"));
        }
        if !valid_intent(v.vehicle_owner, peer, true, true, true, false) {
            return Err(Retry.because(format!(
                "car title owner={:?} requires Player or CoopPlayer({peer})",
                v.vehicle_owner
            )));
        }
        if st
            .home_space(v)
            .is_some_and(|w| w != SavedObjectSpace::Exterior(origin))
        {
            return Err(Retry.because("car outside source world"));
        }
        let driver = driver_seat(v, actor).ok_or(Retry.because("actor is not car driver"))?;
        let host_seat = v.seats.iter().position(|a| *a == Some(PLAYER_REF));
        let mut mount = st
            .mount_for(token, actor)
            .ok_or(Retry.because("car mount unavailable"))?;
        if host_seat.is_none() {
            mount.riders.remove(&PLAYER_REF);
            if solo {
                if v.crossing.is_some()
                    || st.traffic.fires.contains_key(&token)
                    || st.joints.values().any(|j| j.touches(token))
                {
                    return Err(Retry.because("solo car crossing, on fire or joined"));
                }
                let p = v.solved_pose().ok_or(Retry.because("no solved car pose"))?;
                mount.pos = p.pos;
                mount.rot = p.rot;
            }
        }
        let distance = Vec3::from_array(feet).distance(Vec3::from_array(d.pos));
        if !distance.is_finite()
            || !mount.reaches(d.pos)
            || distance > mount.reach + 2. * mount.half.length() + 2. * M
        {
            return Err(Retry.because(format!(
                "car or driver out of gate reach distance={distance}"
            )));
        }
        let seat = GateSeat {
            door,
            origin,
            actor,
            token,
            driver,
            ride,
            host_seat,
            bike: None,
        };
        let trip = gate_trip(sim, seat, mount)
            .ok_or(Foot.because("no exterior car trip for door and rider"))?;
        let host = if solo && host_seat.is_none() {
            HostAtGate::Away
        } else {
            host_at_gate(v, phys, origin, trip.travel, scripted)?
        };
        Ok((seat, trip, host))
    }

    pub(crate) fn prepare_gate(
        &self, rt: &mut crate::script::Runtime, sim: &mut SimState, world: &mut GateWorld<'_>,
        who: GateDriver, expected: Option<GateSeat>, items: &BTreeMap<FormId, i32>,
    ) -> Result<Option<(GateSeat, PreparedGate)>, GateFailure> {
        use GateNotice::{Foot, Retry, Room};
        let door = FormId(who.door);
        let scripted = crate::script::with_world(rt, sim, |rt| rt.game.door_has_activate_block(door));
        let (seat, trip, host) = self.bind_gate(sim, world.phys, who, scripted, world.solo)?;
        if expected.is_some_and(|old| seat != old) {
            return Err(Retry.because("seat changed during choice"));
        }
        if rt.game.loading {
            return Err(Retry.because("game loading during preparation"));
        }
        let locked = |sim: &SimState| {
            sim.world.lock_of(door).is_some_and(|lock| {
                lock.locked
                    && (host == HostAtGate::Waiting
                        || lock
                            .key
                            .is_none_or(|k| items.get(&k).is_none_or(|n| *n <= 0)))
            })
        };
        if locked(sim) {
            return Err(GateNotice::Locked.because("door locked without usable key"));
        }
        let routes = crate::script::with_world(rt, sim, |rt| {
            let g = &mut rt.game;
            if g.activation_refused(door) {
                return Err(Foot.because("activation refused"));
            }
            if g.parent_activate_only(door) {
                return Err(Foot.because("activation requires parent"));
            }
            if g.culled(door) {
                return Err(Foot.because("door culled"));
            }
            if g.player_interaction_disabled(door) {
                return Err(Foot.because("interaction disabled"));
            }
            if !g.present(door) {
                return Err(Foot.because("door absent in game"));
            }
            g.mounted_routes(door)
                .ok_or(Foot.because("no supported mounted route"))
        })?;
        if trip.mount.group.is_some() {
            bike::near(&trip, sim, world)?;
        }
        // Wait before dispatching any callbacks. Rebind both seats and the
        // accompanying host each frame, then check the live destination below.
        if host == HostAtGate::Aboard {
            let mut warming = Vec::new();
            for m in &routes {
                use crate::activate::outcome::{destination, Destination};
                if !m.pos.iter().chain(&m.rot).all(|n| n.is_finite()) {
                    return Err(Foot.because("non-finite exit marker"));
                }
                let Destination::Exterior { world: dest } =
                    destination(world.play.index, Some(m.cell))
                else {
                    return Err(Foot.because("exit is not exterior"));
                };
                if sim.refs.world_of(m.cell) != Some(FormId(dest)) {
                    return Err(Foot.because("exit world mismatch"));
                }
                let id = world
                    .phys
                    .pin_car(world.stage.as_deref_mut(), world.play, dest, m.pos)
                    .ok_or(Retry.because("could not pin destination"))?;
                let p = world
                    .phys
                    .owner_mut(world.stage.as_deref_mut(), id)
                    .ok_or(Retry.because("destination physics unavailable"))?;
                if !p.ready_around(m.pos) {
                    warming.push((dest, m.pos));
                }
            }
            if !warming.is_empty() {
                self.lock().doors.warming.extend(warming);
                return Ok(None);
            }
        }
        for request in trip.alongside().iter().chain(std::iter::once(&trip)) {
            let allowed = dispatch_door(rt, sim, request, "request", false)
                .map_err(|why| Retry.because(why))?;
            if !allowed {
                return Err(Retry.because(format!(
                    "door callback did not allow token={}",
                    request.mount.token.get()
                )));
            }
        }
        let (current, trip, now) = self.bind_gate(sim, world.phys, who, scripted, world.solo)?;
        if current != seat {
            return Err(Retry.because("seat changed during callback"));
        }
        if now != host {
            return Err(Retry.because("host changed during callback"));
        }
        if locked(sim) {
            return Err(Retry.because("door locked during callback"));
        }
        if trip.mount.group.is_some() {
            bike::near(&trip, sim, world)?;
        }
        if host == HostAtGate::Away {
            // The single outstanding trip serializes competing reservations.
            return self
                .reserve_solo(sim, world, who, seat, trip, routes)
                .map(Some);
        }
        let project = self.lock().doors.project;
        let routes = stage_routes(routes, |m| {
            use crate::activate::outcome::{destination, Destination};
            if !m.pos.iter().chain(&m.rot).all(|n| n.is_finite()) { return None }
            let Destination::Exterior { world: dest } = destination(world.play.index, Some(m.cell)) else { return None };
            if sim.refs.world_of(m.cell) != Some(FormId(dest)) { return None }
            let mut probe = trip.clone();
            probe.travel = gate_travel(Some(dest), m);
            probe.event.to_cell = m.cell.0;
            probe.event.to_worldspace = dest;
            let projected = project.as_ref().filter(|_| m.pos == trip.travel.feet);
            let id = world
                .phys
                .pin_car(world.stage.as_deref_mut(), world.play, dest, m.pos)?;
            let p = world.phys.owner_mut(world.stage.as_deref_mut(), id)?;
            if !p.ready_around(m.pos) {
                return None;
            }
            let (pos, _) = placement(p, &probe, projected)?;
            let cell = sim.refs.exterior_cell_at(m.cell, pos).unwrap_or(m.cell);
            Some(GateMove { cell, pos, ..m })
        })
        .ok_or(Room.because("could not stage a safe landing for every exit"))?;
        Ok(Some((seat, PreparedGate { trip, host, routes })))
    }

    /// `on_foot`: its script has the say ([`asks_its_script`]), so the host is not asked.
    pub(crate) fn guest_door(&self, door: u32, unlocked: bool, on_foot: bool) -> bool {
        let mut st = self.lock();
        if !st.coop_guest_mode {
            return false;
        }
        if !unlocked {
            return true;
        }
        if let Some((t, p)) = st.doors.target.filter(|(_, p)| p.form_id == door) {
            if st.doors.ride.is_some() { return true }
            if st.guest_takes_rig(t) {
                return false;
            }
            if on_foot {
                return true;
            }
            let id = p.form_id;
            if st.vehicles.contains_key(&t) {
                st.doors.intent = Some((t, id));
            } else {
                st.doors.rig_intent = Some(id);
            }
        }
        true
    }
    #[cfg(feature = "test-support")]
    pub fn vehicle_step_for_test(world: &mut World) -> Option<Travel> {
        use bevy::ecs::system::RunSystemOnce;
        world.run_system_once(super::pre_physics_vehicles).unwrap();
        world.resource::<Self>().lock().doors.follow.as_ref().map(|f| f.travel)
    }

    pub fn take_door_intent(&self) -> Option<(HandleToken, u32)> {
        self.lock().doors.intent.take()
    }
    pub fn take_door_placement(&self) -> Option<(HandleToken, u32, [f32; 3], [f32; 4])> {
        self.lock().doors.outgoing.take()
    }
    pub fn queue_driver_door(&self, t: HandleToken, actor: u32, peer: u8, door: u32) {
        let mut st = self.lock();
        if !st.coop_guest_mode && !st.doors.remote.iter().any(|r| r.2 == peer) {
            st.doors.remote.push_back((t, actor, peer, door));
        }
    }
    /// The seat is from the current host table. A destination-space car can be
    /// hidden before its first local seat mirror, and an old mirror can be stale.
    pub fn follow_vehicle_door(
        &self, t: HandleToken, world: u32, pos: [f32; 3], rot: [f32; 4], seat: Option<usize>,
    ) -> bool {
        let mut st = self.lock();
        if !st.coop_guest_mode {
            return false;
        }
        st.doors.worlds.insert(t, world);
        let Some(v) = st.vehicles.get_mut(&t) else {
            return false;
        };
        v.remote_pose_override = Some((pos, rot, 0.));
        v.last_state.pos = pos;
        v.last_state.rot = rot;
        let Some(index) = seat else { return false };
        let Some(s) = v.spec.seats.get(index) else { return false };
        let Some(net) = v.coop_net else { return false };
        let feet = transform_point(pos, rot, s.local_pos);
        let forward = Quat::from_array(rot) * Vec3::Y;
        st.doors.follow = Some(Follow {
            travel: Travel {
                world: Some(world),
                interior: None,
                feet,
                heading_deg: forward.x.atan2(forward.y).to_degrees(),
                pitch_deg: None,
            },
            car: Some((t, net, index)),
            replica: None,
        });
        true
    }
}

#[derive(Clone, Copy)]
pub(crate) struct RiderArrival {
    pub(crate) door: u32,
    pub(crate) world: u32,
    pub(crate) pos: [f32; 3],
    pub(crate) rot: [f32; 4],
    pub(crate) feet: [f32; 3],
}

impl Phase2dState {
    /// The screen may have held this request across a dismount or a new ride.
    fn take_follow(&mut self, sim: &SimState, here: Location) -> Option<Travel> {
        let Follow { travel, replica, car } = self.doors.follow.take()?;
        if let Some((token, net, index)) = car {
            let v = self.vehicles.get(&token)?;
            if v.coop_net != Some(net) || v.parked || v.seats.get(index) != Some(&Some(PLAYER_REF))
                || self.home_space(v) != travel.world.map(SavedObjectSpace::Exterior) {
                return None;
            }
        }
        if let Some((old, arrival)) = replica {
            if here.interior.is_some() || self.doors.ride.is_some_and(|r| r.token != old.token)
                || self.vehicles.values().any(|v| v.seats.contains(&Some(PLAYER_REF)))
            {
                return None;
            }
            let mount = self.mount_for(old.token, PLAYER_REF)?;
            if mount.owner != old.owner || mount.persist_id != old.persist_id || mount.kind() != old.kind() {
                return None;
            }
            let (from_cell, linked_cell, linked_world) = link(sim, arrival.door, here.world)?;
            let to_worldspace = travel.world?;
            let to_cell = if mount.mesh.is_some() {
                // The host may have captured a scripted exit other than the base XTEL.
                sim.refs.world_cell_at(FormId(to_worldspace), arrival.pos).map(|c| c.0)
                    .or_else(|| (to_worldspace == linked_world).then_some(linked_cell))?
            } else if to_worldspace == linked_world {
                linked_cell
            } else {
                return None;
            };
            let event = DoorEvent {
                token: mount.token,
                kind: mount.kind(),
                persist_id: mount.persist_id.clone(),
                door: arrival.door,
                from_cell,
                to_cell,
                to_worldspace,
                phase: "replica",
                pos: arrival.pos,
                rot: arrival.rot,
                seat_pos: travel.feet,
            };
            self.doors.pending = Some(Trip { departed: false, mount, event, travel, origin: here.world });
        }
        self.doors.followed = Some(travel);
        Some(travel)
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct DoorLoading<'w> {
    loading: Option<ResMut<'w, crate::loading::Loading>>,
    requests: Option<ResMut<'w, Messages<crate::loading::TravelRequest>>>,
}

pub(crate) fn remote_doors(
    bridge: Option<Res<Phase2dBridge>>,
    mut phys: Option<ResMut<PhysState>>,
    mut sim: Option<ResMut<SimState>>,
    mut script: Option<ResMut<crate::script::ScriptState>>,
    play: Option<Res<crate::PlayWorld>>,
    data: Option<Res<nvf_assets::GameData>>,
    travel: DoorLoading,
) {
    let DoorLoading { mut loading, mut requests } = travel;
    let (Some(b), Some(phys), Some(sim), Some(play), Some(screen), Some(messages)) = (
        bridge.as_deref(),
        phys.as_deref_mut(),
        sim.as_deref_mut(),
        play.as_deref(),
        loading.as_deref_mut(),
        requests.as_deref_mut(),
    ) else {
        return;
    };
    if screen.active() {
        return;
    }
    let mut send = |travel| {
        screen.black_next = true;
        messages.write(crate::loading::TravelRequest(travel));
    };
    let here = phys.location();
    // The negotiated request already passed the callback and (when
    // aboard) ran the script. Consume it once, never via raw activation.
    let approved = {
        let mut st = b.lock();
        let owner = st.doors.gate_peer;
        let ready = st.doors.pending.as_ref().filter(|t| t.event.phase == "gate-ready");
        if let Some(t) = ready {
            let driver = owner.and_then(|(peer, _)| {
                if let Some(g) = &t.mount.group {
                    return g.driver(&st, peer, t.mount.token);
                }
                st.vehicles.get(&t.mount.token)?.remote_riders.get(&peer).copied()
            });
            let Some(actor) = driver.filter(|a| t.mount.riders.contains_key(a)) else {
                st.doors.pending = None;
                st.doors
                    .block_gate("driver reservation lost before departure");
                return;
            };
            let mut trip = t.clone();
            trip.event.phase = "gate-host";
            st.doors.pending = Some(trip.clone());
            Some((trip, st.doors.project, actor))
        } else { None }
    };
    let negotiated = approved.is_some();
    let (trip, project, driver_actor) = if let Some(ready) = approved {
        ready
    } else {
        let mut st = b.lock();
        if st.coop_guest_mode {
            if let Some(t) = st.take_follow(sim, here) {
                send(t)
            }
            return;
        }
        if st.doors.pending.is_some() || st.doors.solo.is_some() || st.doors.outgoing.is_some() {
            return;
        }
        let Some((token, actor, peer, door)) = st.doors.remote.pop_front() else {
            return;
        };
        if here.interior.is_some() {
            return;
        }
        let Some(mut mount) = st.mount_for(token, actor) else {
            return;
        };
        let (owner, driver) = if let Some(v) = st.vehicles.get(&token) {
            if !v.seats.contains(&Some(PLAYER_REF)) { mount.riders.remove(&PLAYER_REF); }
            (
                v.vehicle_owner,
                v.remote_riders.get(&peer) == Some(&actor) && driver_seat(v, actor).is_some(),
            )
        } else {
            // The host mod assigns a declared rig's driver. The peer cannot name an actor or a rig.
            (
                crate::vehicle_custom::VehicleOwner::CoopPlayer(peer),
                st.doors
                    .policies
                    .get(&token)
                    .is_some_and(|p| p.driver == Some(actor)),
            )
        };
        let Some(d) = sim.refs.get(FormId(door)) else {
            return;
        };
        let Some(tp) = d.teleport else { return };
        // The host may have walked through first. Before the car's first gate only
        // its saved object knows which side it is on. Keep the rig fallback.
        let origin = match st.vehicles.get(&token).and_then(|v| st.home_space(v)) {
            Some(SavedObjectSpace::Exterior(world)) => world,
            Some(SavedObjectSpace::Interior(_)) => return,
            None => st.doors.worlds.get(&token).copied().unwrap_or(here.world),
        };
        let dest = link(sim, door, origin);
        let near = mount.reaches(d.pos);
        let locked = !matches!(
            crate::activate::describe(sim, play.index, door),
            Some((_, Action::Travel { .. }))
        );
        if !valid_intent(owner, peer, driver, dest.is_some(), near, locked)
            || !sim.present(door)
            || !matches!(sim.world.is_enabled(FormId(door)), Ok(true))
            || asks_its_script(sim, script.as_deref_mut(), door)
        {
            return;
        }
        let Some((from_cell, to_cell, to_worldspace)) = dest else {
            return;
        };
        let travel = Travel {
            world: Some(to_worldspace),
            interior: None,
            feet: tp.pos,
            heading_deg: crate::activate::outcome::heading_deg(tp.rot),
            pitch_deg: None,
        };
        let car = st.vehicles.get(&token);
        if let Some(v) = car {
            if host_at_gate(v, phys, origin, travel, false).is_err() { return }
        }
        let rider = if car.is_some() && mount.riders.contains_key(&PLAYER_REF) { PLAYER_REF } else { actor };
        let event = DoorEvent {
            token,
            kind: mount.kind(),
            persist_id: mount.persist_id.clone(),
            door,
            from_cell,
            to_cell,
            to_worldspace,
            phase: if car.is_some() { "remote-car" } else { "start" },
            pos: mount.pos,
            rot: mount.rot,
            seat_pos: mount.riders[&rider].world(mount.pos, mount.rot),
        };
        let trip = Trip {
            departed: false,
            mount,
            event,
            travel,
            origin,
        };
        if car.is_some() && !trip.mount.riders.contains_key(&PLAYER_REF)
            && placement(phys, &trip, st.doors.project.as_ref()).is_none() { return }
        st.doors.pending = Some(trip.clone());
        (trip, st.doors.project, actor)
    };
    if !negotiated {
        if !notify(script.as_deref_mut(), sim, &trip, "request") {
            b.lock().doors.pending = None;
            return;
        }
        notify(script.as_deref_mut(), sim, &trip, "start");
    }
    if trip.mount.travels_with_host() {
        send(trip.travel);
        return;
    }
    // Waiting cars land in current physics, including the host's body.
    // The old declared-rig path still stages a separate scene.
    let mut staged = None;
    let landing = if trip.mount.phys.is_some() {
        placement(phys, &trip, project.as_ref())
    } else {
        let destination = staged.insert(phys.staged_like(play, trip.travel.destination(here)));
        destination.load_arrival(
            &crate::phys::LoadCtx { d: play, sim, data: data.as_deref() },
            trip.travel.feet,
        );
        placement(destination, &trip, project.as_ref())
    };
    let mut trip = trip;
    if let Some((pos, rot)) = landing {
        let world = trip.event.to_worldspace;
        if b.lock().relocate(phys, &trip.mount, world, pos, rot) {
            trip.event.pos = pos;
            trip.event.rot = rot;
            for (&actor, &a) in &trip.mount.riders {
                let feet = a.world(pos, rot);
                if let Ok(r) = sim.world.get(FormId(actor)) {
                    r.pos = feet;
                    r.cell = Some(FormId(trip.event.to_cell));
                }
                if actor == driver_actor {
                    trip.event.seat_pos = feet;
                }
            }
            b.notify_placed(script.as_deref_mut(), sim, &trip, false);
            {
                let mut st = b.lock();
                if !st.doors.frozen(trip.mount.token) {
                    return;
                }
                if staged.as_mut().is_some_and(|destination| {
                    st.adopt_clear_pose(destination, &trip.mount, &mut trip.event, driver_actor)
                }) {
                    for (&actor, &seat) in &trip.mount.riders {
                        if let Ok(r) = sim.world.get(FormId(actor)) {
                            r.pos = seat.world(trip.event.pos, trip.event.rot);
                        }
                    }
                }
                let e = &trip.event;
                st.doors.replicate(&trip.mount, e.door, world, e.pos, e.rot);
            }
            notify(script.as_deref_mut(), sim, &trip, "done");
        }
    } else if negotiated {
        let mut st = b.lock();
        st.doors.block_gate("no safe landing for waiting car");
    }
    let mut st = b.lock();
    st.doors.gate_peer = None;
    st.doors.pending = None;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(super) fn mesh_ride(token: HandleToken) -> DoorRide {
        DoorRide {
            root: Entity::PLACEHOLDER,
            token,
            pos: [0.; 3],
            rot: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array(),
            half: Vec3::new(60., 20., 30.),
            chassis: Some(77),
            seat: [10., 0., 45.],
            passenger: Some((99, [-20., 0., 42.])),
            driver: true,
        }
    }

    pub(super) fn pick_mount(enabled: bool) -> Option<Mount> {
        let bridge = Phase2dBridge::new();
        let token = HandleToken::new(7).unwrap();
        let mut st = bridge.lock();
        st.doors.ride = Some(mesh_ride(token));
        st.doors.configure(super::super::tests::owner("test"), token, enabled, 1.);
        st.mount_for(token, PLAYER_REF)
    }

    #[test]
    fn a_cancelled_crossing_releases_only_its_own_unplaced_mount() {
        let bridge = Phase2dBridge::new();
        let token = HandleToken::new(7).unwrap();
        let to = Travel { world: Some(2), interior: None, feet: [0.; 3], heading_deg: 0., pitch_deg: None };
        bridge.lock().doors.depart_for_test(token, to);
        bridge.lock().doors.pending.as_mut().unwrap().departed = false;
        bridge.cancel_door(Travel { world: Some(3), ..to });
        assert!(Phase2dHost::frozen(&bridge, token));
        bridge.cancel_door(to);
        assert!(!Phase2dHost::pose_frozen(&bridge, token));
        assert!(!bridge.lock().doors.rider_frozen(PLAYER_REF));
        bridge.lock().doors.depart_for_test(token, to);
        bridge.lock().doors.put_down_for_test();
        bridge.cancel_door(to);
        assert!(Phase2dHost::frozen(&bridge, token), "a placed mount waits for its fade");
    }

    #[test]
    fn only_the_trip_under_way_takes_the_mount_along() {
        let to = |x: f32| Travel { world: Some(1), interior: None, feet: [x, 0., 0.], heading_deg: 0., pitch_deg: None };
        let mount = pick_mount(true).unwrap();
        let event = DoorEvent {
            token: mount.token,
            kind: mount.kind(),
            persist_id: None,
            door: 5,
            from_cell: 1,
            to_cell: 2,
            to_worldspace: 1,
            phase: "start",
            pos: mount.pos,
            rot: mount.rot,
            seat_pos: mount.pos,
        };
        let mut state = State::default();
        assert!(!state.carries_player(&to(9000.)));
        let token = mount.token;
        state.pending = Some(Trip { departed: false, mount, event, travel: to(9000.), origin: 1 });
        assert!(state.carries_player(&to(9000.)));
        assert!(!state.carries_player(&to(5000.)), "a fast travel meanwhile leaves the mount");
        // The rider stays in the seat until the travel goes out, then waits at the arrival.
        assert_eq!(state.arrival_hold(token), None);
        state.depart(&to(5000.));
        assert_eq!(state.arrival_hold(token), None);
        state.depart(&to(9000.));
        assert_eq!(state.arrival_hold(token), Some(to(9000.).feet));
        state.pending.as_mut().unwrap().event.phase = "placed";
        assert_eq!(state.arrival_hold(token), None, "the seat holds them again once it is down");
        assert!(state.pose_frozen(token), "the mod's own ticks do not move it until the trip is done");
        state.landing = true;
        assert!(!state.pose_frozen(token), "the pose written while it is told counts");
        assert!(state.frozen(token), "and nothing else");
        let bridge = Phase2dBridge::new();
        bridge.lock().doors = state;
        assert!(Phase2dHost::frozen(&bridge, token), "no motion tickets during placement");
        assert!(!Phase2dHost::pose_frozen(&bridge, token), "direct placement is still allowed");
    }

    #[test]
    fn only_the_authority_can_correct_a_rigs_arrival() {
        let bridge = Phase2dBridge::new();
        let token = HandleToken::new(7).unwrap();
        let pos = [10., 20., 30.];
        let turn = [0., 0., 1., 0.];
        {
            let mut st = bridge.lock();
            st.doors.depart_for_test(token, Travel {
                world: Some(2), interior: None, feet: pos, heading_deg: 0., pitch_deg: None,
            });
            st.doors.rigs.insert(token, (pos, turn, 1.));
        }
        let mount = bridge.lock().doors.pending.as_ref().unwrap().mount.clone();
        bridge.lock().doors.begin_placement(&mount, true);
        Phase2dHost::capture_rig(&bridge, token, pos, Quat::IDENTITY.to_array(), 1.);
        assert_eq!(bridge.lock().doors.rigs[&token].1, turn);
        bridge.lock().doors.begin_placement(&mount, false);
        assert!(!Phase2dHost::pose_frozen(&bridge, token));
        assert!(Phase2dHost::frozen(&bridge, token));
    }

    #[test]
    fn a_placed_rigs_turn_reaches_the_rider_and_passenger() {
        let mut state = State::default();
        let token = HandleToken::new(7).unwrap();
        state.depart_for_test(token, Travel {
            world: Some(2), interior: None, feet: [0.; 3], heading_deg: 0., pitch_deg: None,
        });
        let mut trip = state.pending.take().unwrap();
        trip.mount.riders.insert(PLAYER_REF, Attachment::Declared([0., 12., 40.]));
        trip.mount.riders.insert(99, Attachment::Declared([0., -40., 40.]));
        let pos = [10., 20., 30.];
        let rot = [0., 0., 1., 0.];
        state.rigs.insert(token, (pos, rot, 1.));
        assert!(state.adopt_pose(&trip.mount, &mut trip.event, PLAYER_REF));
        let e = trip.event;
        assert_eq!(e.seat_pos, [10., 8., 70.]);
        state.replicate(&trip.mount, e.door, 2, e.pos, e.rot);
        let crate::coop_vehicles::Msg::RiderArrival { feet, rot: sent, .. } = &state.arrivals[0].1 else { panic!() };
        assert_eq!((*feet, *sent), ([10., 60., 70.], rot));
    }

    #[test]
    fn a_rig_only_made_larger_is_a_correction_to_check_too() {
        let mut state = State::default();
        let token = HandleToken::new(7).unwrap();
        state.depart_for_test(token, Travel {
            world: Some(2), interior: None, feet: [0.; 3], heading_deg: 0., pitch_deg: None,
        });
        let mut trip = state.pending.take().unwrap();
        let (pos, rot, scale) = (trip.event.pos, trip.event.rot, trip.mount.scale);
        state.rigs.insert(token, (pos, rot, scale));
        assert!(!state.adopt_pose(&trip.mount, &mut trip.event, PLAYER_REF));
        state.rigs.insert(token, (pos, rot, scale * 2.));
        assert!(state.adopt_pose(&trip.mount, &mut trip.event, PLAYER_REF));
    }

    #[test]
    fn a_placed_turn_needs_room_for_the_rig_and_ground_under_its_corners() {
        use fnv_codemod::phase3e::SkinnedRigSpec;
        struct Backend;
        impl ObjectBackend for Backend {
            fn stream(&self, _: &OwnerScope, t: HandleToken, _: &ObjectSpec, _: StreamAction) -> Option<HandleToken> {
                Some(t)
            }
            fn move_rig(&self, _: &OwnerScope, _: HandleToken, _: [f32; 3], _: [f32; 4], _: f32) -> bool {
                true
            }
        }
        // The callback stands the rig on its own idea of the ground, a little under ours.
        for (wall, cliff, sink, size, accepted) in [
            (true, false, 0., 1., false),
            (false, true, 0., 1., false),
            (false, false, 0., 1., true),
            (false, false, 12., 1., true),
            (false, false, 80., 1., false),
            // The ground is 200 to each side and the rig 90 long: three times that hangs over.
            (false, false, 0., 1.5, true),
            (false, false, 0., 3., false),
        ] {
            let mut phys = PhysState::default();
            let marker = [500., 500., 0.];
            let cell = phys.cell_at(marker);
            phys.cells.insert(cell, default());
            let width = if cliff { 50. } else { 200. };
            assert!(phys.world.add_static_box(500, [500., 500., -10.], [width, 200., 10.]));
            if wall {
                assert!(phys.world.add_static_box(501, [565., 500., 20.], [6., 6., 12.]));
            }
            let bridge = Phase2dBridge::new();
            bridge.set_object_backend(Arc::new(Backend));
            let token = HandleToken::new(7).unwrap();
            let mut st = bridge.lock();
            st.doors.depart_for_test(token, Travel {
                world: Some(2), interior: None, feet: marker, heading_deg: 0., pitch_deg: None,
            });
            let mut trip = st.doors.pending.take().unwrap();
            trip.mount.half = Vec3::new(20., 90., 40.);
            trip.mount.riders = BTreeMap::from([
                (PLAYER_REF, Attachment::Declared([0., 0., 60.])),
                (99, Attachment::Declared([0., -20., 60.])),
            ]);
            let (pos, rot) = placement(&mut phys, &trip, None).unwrap();
            let m = &trip.mount;
            st.bind(m.owner.clone(), token, "one".into(), None, ObjectSpec::Rig(SkinnedRigSpec {
                asset_path: "assets/rig.glb".into(), pos, rot, scale: 1.,
                initial_clip: None, looping: true, speed: 1.,
            }));
            assert!(st.relocate(&mut phys, m, 2, pos, rot));
            trip.event.pos = pos;
            trip.event.rot = rot;
            trip.event.to_worldspace = 2;
            trip.event.phase = "placed";
            st.doors.pending = Some(trip.clone());
            st.doors.begin_placement(m, false);
            drop(st);
            let turn = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array();
            let put = [pos[0], pos[1], pos[2] - sink];
            bridge.capture_rig(token, put, turn, size);
            let mut st = bridge.lock();
            st.doors.landing = false;
            let filter = m.filter(&phys);
            assert!(sink > 40. || check_riders(&phys.world.queries_no_hitvol(), &filter, m, put, turn).is_ok());
            assert_eq!(st.adopt_clear_pose(&mut phys, m, &mut trip.event, PLAYER_REF), accepted);
            let expected = if accepted { (put, turn) } else { (pos, rot) };
            assert_eq!((st.doors.rigs[&token].0, st.doors.rigs[&token].1), expected);
            let ObjectSpec::Rig(rig) = &st.bindings[&token].spec else { panic!() };
            assert_eq!((rig.pos, rig.rot), expected);
            let e = &trip.event;
            st.doors.replicate(m, e.door, 2, e.pos, e.rot);
            let crate::coop_vehicles::Msg::RiderArrival { rot, feet, .. } = &st.doors.arrivals[0].1 else { panic!() };
            assert_eq!((*rot, *feet), (expected.1, m.riders[&99].world(expected.0, expected.1)));
        }
    }

    #[test]
    fn turning_a_clear_seat_under_a_beam_is_refused() {
        let mut m = pick_mount(true).unwrap();
        m.mesh = None;
        m.riders = BTreeMap::from([(PLAYER_REF, Attachment::Declared([0., -40., 40.]))]);
        let mut phys = PhysState::default();
        assert!(phys.world.add_static_box(500, [0., 40., 110.], [8.; 3]));
        let filter = m.filter(&phys);
        let q = phys.world.queries_no_hitvol();
        assert!(check_riders(&q, &filter, &m, [0.; 3], Quat::IDENTITY.to_array()).is_ok());
        assert!(matches!(check_riders(&q, &filter, &m, [0.; 3], [0., 0., 1., 0.]), Err(Miss::Rider(_))));
    }

    #[test]
    fn a_failed_landing_search_says_what_stood_in_the_way() {
        // The Freeside North gate's arrival, and a spot a metre further from it.
        let marker = Vec3::new(8288., 6896., 1008.);
        let further = marker + Vec3::new(-45., -53., 0.);
        let mut misses = Misses::default();
        misses.add(marker, further, Miss::Steep);
        misses.add(marker, marker, Miss::Unloaded);
        misses.add(marker, further, Miss::Unloaded);
        assert_eq!(
            misses.to_string(),
            "collision not loaded 2, no ground 0, steep 1, uneven 0, box touches 0, out of sight 0, \
             no room for a rider 0; nearest passed over (8288, 6896, 1008): Unloaded"
        );
    }

    fn panel(id: u32, x: f32, y: f32) -> DoorBounds {
        DoorBounds { id, entry: None, near: [x, y, 30.] }
    }

    const EYE: [f32; 3] = [0., 0., 60.];
    const LOOK: [f32; 3] = [0., 1., 0.];

    pub(crate) fn mounted_target(id: u32) -> Phase2dBridge {
        let bridge = Phase2dBridge::new();
        let token = HandleToken::new(7).unwrap();
        let mut st = bridge.lock();
        st.doors.ride = Some(mesh_ride(token));
        st.doors.configure(super::super::tests::owner("test"), token, true, 4.);
        st.doors.mounted = true;
        st.doors.target = Some((token, aim::Pick {
            form_id: id,
            distance: 100.,
            source: aim::Source::Bounds,
        }));
        st.doors.tap = true;
        drop(st);
        bridge
    }

    #[test]
    fn fallback_sees_through_linked_frame_but_not_a_wall_behind_it() {
        use crate::activate::tests::{placed, scene};
        use fnv_sim::{FormStore, RefTable, SimConfig, World};

        let mut forms = FormStore::default();
        forms.sigs.insert(FormId(20), *b"STAT");
        let mut refs = RefTable::default();
        let mut door = placed(1, 10, 100);
        door.linked = Some(FormId(2));
        refs.refs.insert(door.id, door);
        for id in [2, 3] {
            refs.refs.insert(FormId(id), placed(id, 20, 100));
        }
        let forms = Box::leak(Box::new(forms));
        let refs = Box::leak(Box::new(refs));
        let sim = SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) };
        let mut m = pick_mount(true).unwrap();
        m.rot = Quat::IDENTITY.to_array();
        m.pos = [0., 0., 70.];
        let pick = |boxes: &[(u32, f32)]| {
            let mut app = scene(boxes);
            let mut phys = app.world_mut().resource_mut::<PhysState>();
            let door = DoorBounds { id: 1, entry: None, near: [100., 0., 100.] };
            m.pick_door([0., 0., 100.], LOOK, None, [door].into_iter(), |_| true,
                |b| m.clear_segment(&mut phys, &sim, b))
        };
        assert!(pick(&[(77, 20.), (2, 45.), (1, 95.)]).is_some());
        assert!(pick(&[(2, 45.), (3, 70.), (1, 95.)]).is_none());
    }

    #[test]
    fn gate_frame_between_panels_still_targets_the_gate() {
        let m = pick_mount(true).unwrap();
        let frame = aim::RayHit { form_id: Some(1), distance: 90. };
        let gate = panel(0x00116425, 14., 100.);
        let picked = m.pick_door(EYE, LOOK, Some(frame), [gate].into_iter(), |id| id == 0x00116425, |_| true);
        assert_eq!(picked.unwrap().form_id, 0x00116425);
    }

    #[test]
    fn nearest_in_cone_wins_unless_a_door_is_aimed_at() {
        let m = pick_mount(true).unwrap();
        let panels = || [panel(1, 0., 120.), panel(2, 20., 80.), panel(3, 40., 40.)].into_iter();
        let picked = m.pick_door(EYE, LOOK, None, panels(), |_| true, |_| true);
        assert_eq!(picked.unwrap().form_id, 2);
        let frame = aim::RayHit { form_id: Some(4), distance: 110. };
        let door = aim::RayHit { form_id: Some(1), distance: 120. };
        let hit = aim::door_behind(Some(frame), Some(door), None, |id| id != 4);
        let picked = m.pick_door(EYE, LOOK, hit, panels(), |id| id != 4, |_| true);
        assert_eq!(picked.unwrap().form_id, 1);
    }

    #[test]
    fn fallback_ignores_doors_behind_or_beyond_mount_reach() {
        let m = pick_mount(true).unwrap();
        let panels = [panel(1, 0., -80.), panel(2, 0., 131.)];
        assert!(m.pick_door(EYE, LOOK, None, panels.into_iter(), |_| true, |_| true).is_none());
    }

    #[test]
    fn a_rig_modelled_facing_backward_finds_the_door_ahead_of_its_rider() {
        let mut m = pick_mount(true).unwrap();
        m.mesh = None;
        for turn in [0., std::f32::consts::PI] {
            m.rot = Quat::from_rotation_z(turn).to_array();
            let pick = |y| m.pick_door(EYE, LOOK, None, [panel(1, 0., y)].into_iter(), |_| true, |_| true);
            assert!(pick(-80.).is_none());
            assert_eq!(pick(80.).unwrap().form_id, 1);
        }
    }

    #[test]
    fn an_interior_link_cannot_win_by_ray_or_proximity() {
        use crate::activate::tests::placed;
        use fnv_sim::{refs::Teleport, FormStore, RefTable, SimConfig, World};

        let mut refs = RefTable::default();
        refs.cell_world.insert(FormId(10), FormId(100));
        let mut source = placed(1, 20, 10);
        source.teleport = Some(Teleport {
            door: FormId(2),
            pos: [0.; 3],
            rot: [0.; 3],
            no_alarm: false,
        });
        refs.refs.insert(source.id, source);
        refs.refs.insert(FormId(2), placed(2, 20, 11));
        let forms: &'static FormStore = Box::leak(Box::default());
        let refs = Box::leak(Box::new(refs));
        let sim = SimState { forms, refs, world: World::new(forms, refs, SimConfig::default()) };
        let m = pick_mount(true).unwrap();
        let mut door = panel(1, 0., 80.);
        door.entry = Some(80.);
        let picked = m.pick_door(EYE, LOOK, None, [door].into_iter(), |id| link(&sim, id, 100).is_some(), |_| true);
        assert!(picked.is_none());
    }

    #[test]
    fn disabled_policy_cannot_pick_a_nearby_gate() {
        let picked = pick_mount(false).and_then(|m| {
            m.pick_door(EYE, LOOK, None, [panel(1, 0., 80.)].into_iter(), |_| true, |_| true)
        });
        assert!(picked.is_none());
    }

    #[test]
    fn mesh_requires_live_ride_and_policy_and_uses_oriented_reach() {
        let bridge = Phase2dBridge::new();
        let token = HandleToken::new(7).unwrap();
        let owner = super::super::tests::owner("test");
        let mut st = bridge.lock();
        st.doors.ride = Some(mesh_ride(token));
        assert!(st.mount_for(token, PLAYER_REF).is_none());
        st.doors.configure(owner.clone(), token, true, 1.);
        let m = st.mount_for(token, PLAYER_REF).unwrap();
        assert_eq!(m.kind(), HandleKind::MeshInstance);
        assert_eq!(m.token, token);
        assert!(m.reaches([0., 129., 30.]));
        assert!(!m.reaches([0., 131., 30.]));
        assert!(!m.reaches([91., 0., 30.]));
        assert!(m.filter(&PhysState::default()).exclude.contains(&fnv_phys::Key::Ref(77)));
        let feet = m.riders[&PLAYER_REF].world(m.pos, m.rot);
        assert!(Vec3::from_array(feet).distance(Vec3::new(0., 10., 45.)) < 0.001);
        st.doors.configure(owner.clone(), token, false, 1.);
        assert!(st.mount_for(token, PLAYER_REF).is_none());
        st.doors.configure(owner, token, true, 1.);
        st.doors.ride = None;
        assert!(st.mount_for(token, PLAYER_REF).is_none());
    }

    pub(crate) fn gate_input(bridge: &Phase2dBridge, pressed: bool, down: bool, dt: f32) {
        let mut st = bridge.lock();
        let mount = st.mount_for(HandleToken::new(7).unwrap(), PLAYER_REF);
        activate_mount(&mut st, mount, pressed, down, dt);
    }

    #[test]
    fn mesh_door_reserves_activate_for_tap_and_dismounts_once_on_hold() {
        let bridge = mounted_target(42);
        let input = |pressed, down, dt| gate_input(&bridge, pressed, down, dt);
        input(true, true, 0.01);
        assert!(bridge.reserve_activate());
        assert!(!bridge.ride_dismount());
        input(false, false, 0.01);
        assert_eq!(bridge.mounted_tap(), Some(true));
        assert!(!bridge.ride_dismount());
        input(true, true, 0.01);
        input(false, true, crate::activate::HOLD_ACTIVATE);
        assert!(bridge.reserve_activate());
        assert!(bridge.ride_dismount());
        input(false, true, 0.01);
        assert!(!bridge.ride_dismount());
        input(false, false, 0.01);
        assert_eq!(bridge.mounted_tap(), Some(false));
        bridge.lock().doors.target = None;
        assert!(!bridge.reserve_activate());
    }

    #[test]
    fn mesh_transfer_keeps_one_binding_and_sends_only_the_passenger_arrival() {
        use crate::coop_vehicles::Msg;
        use fnv_codemod::phase2a::{MeshInstanceSpec, MeshTransform};
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = SimState::new(play.lo, play.schema, play.index);
        let bridge = Phase2dBridge::new();
        let token = HandleToken::new(7).unwrap();
        let owner = super::super::tests::owner("test");
        let pos = [100., 200., 300.];
        let rot = Quat::IDENTITY.to_array();
        {
            let mut st = bridge.lock();
            st.bind(
                owner.clone(),
                token,
                "ride".into(),
                Some("state".into()),
                ObjectSpec::Mesh(MeshInstanceSpec {
                    asset: "assets/ride.glb".into(),
                    transform: MeshTransform { translation: [0.; 3], rotation: rot, scale: 70. },
                    tint: None,
                    visible: true,
                }),
            );
            st.bindings.get_mut(&token).unwrap().loaded = true;
            st.doors.configure(owner, token, true, 4.);
            st.doors.ride = Some(mesh_ride(token));
            assert!(st.mount_for(token, 99).is_none());
            let m = st.mount_for(token, PLAYER_REF).unwrap();
            assert!(st.relocate(&mut PhysState::default(), &m, 2, pos, rot));
            st.doors.replicate(&m, 42, 2, pos, rot);
        }
        bridge.queue_rig_door(99, 1, 42);
        assert!(bridge.lock().doors.remote.is_empty());
        assert!(bridge.take_door_placement().is_none());
        let arrivals = bridge.take_declared_arrivals();
        assert_eq!(arrivals.len(), 1);
        assert_eq!(arrivals[0].0, 99);
        assert!(arrivals[0].1.from_host());
        let Msg::RiderArrival { feet, id, .. } = &arrivals[0].1 else { panic!() };
        assert_eq!(*feet, [80., 200., 342.]);
        assert_eq!(id, "ride");
        let saved = bridge.build_save_section(&sim).unwrap();
        assert_eq!(saved.vehicles.len(), 1);
        let row = &saved.vehicles[0];
        assert_eq!((row.pos, row.rot), (pos, rot));
        let obj = row.object.as_ref().unwrap();
        assert_eq!(obj.space, Some(SavedObjectSpace::Exterior(2)));
        assert_eq!(obj.persist_id, "ride");
        assert_eq!(obj.data.as_deref(), Some("state"));
        let fnv_save::SavedObjectKind::Mesh { scale, .. } = &obj.kind else { panic!() };
        assert_eq!(*scale, 70.);

        bridge.set_coop_guest_mode(true);
        bridge.lock().doors.ride = Some(DoorRide {
            driver: false,
            passenger: None,
            seat: [-20., 0., 42.],
            ..mesh_ride(token)
        });
        let arrival = RiderArrival { door: 42, world: 2, pos, rot, feet: *feet };
        bridge.follow_declared("test", "other", arrival);
        assert!(bridge.lock().doors.follow.is_none());
        bridge.follow_declared("test", id, arrival);
        let st = bridge.lock();
        let follow = st.doors.follow.as_ref().unwrap().travel;
        assert_eq!(follow.feet, *feet);
        assert!((follow.heading_deg - 90.).abs() < 0.001);
        assert_eq!(st.doors.follow.as_ref().unwrap().replica.as_ref().unwrap().0.token, token);
    }

    /// Door 42 in worldspace 1 leads to door 43 in worldspace 2.
    fn gate_between_two_worlds() -> SimState {
        let mut door = crate::sim::placed_ref(42);
        door.teleport = Some(fnv_sim::refs::Teleport { door: FormId(43), pos: [500., 600., 10.], rot: [0.; 3], no_alarm: false });
        let mut other = crate::sim::placed_ref(43);
        other.cell = Some(FormId(0x201));
        let mut refs = fnv_sim::RefTable::default();
        refs.refs.extend([door, other].map(|p| (p.id, p)));
        refs.cell_world.insert(FormId(0x200), FormId(1));
        refs.cell_world.insert(FormId(0x201), FormId(2));
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::default());
        let refs: &'static fnv_sim::RefTable = Box::leak(Box::new(refs));
        SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) }
    }

    /// The gate at Canyon Wreckage warns, may refuse and starts a quest before it opens. A
    /// friend at the wheel went through with none of it.
    #[test]
    fn a_door_with_a_script_is_not_driven_through_for_a_friend() {
        use crate::script_draw::tests::{play_over, record, sub, top};
        let base = crate::sim::placed_ref(42).base.0;
        // `scn` alone as bytecode, and a `string_var`, so the build compiles the source.
        let code = [0x1Du16.to_le_bytes(), 0u16.to_le_bytes()].concat();
        let mut header = vec![0; 18];
        header[8..12].copy_from_slice(&(code.len() as u32).to_le_bytes());
        header.extend(1u16.to_le_bytes());
        let play = play_over(&[
            top(b"DOOR", &record(b"DOOR", 0, base, &[
                sub(b"EDID", b"TripGate\0".to_vec()),
                sub(b"FULL", b"Gate\0".to_vec()),
                sub(b"SCRI", 0x820u32.to_le_bytes().to_vec()),
            ])),
            top(b"SCPT", &record(b"SCPT", 0, 0x820, &[
                sub(b"EDID", b"TripGateScript\0".to_vec()),
                sub(b"SCHR", header),
                sub(b"SCDA", code),
                sub(b"SCTX", b"scn TripGateScript\nstring_var sSource\nBegin OnActivate\nreturn\nEnd\n".to_vec()),
            ])),
        ]);
        let mut sim = gate_between_two_worlds();
        let mut plain = crate::script::ScriptState::over_no_plugins();
        assert!(!asks_its_script(&mut sim, Some(&mut plain), 42));
        assert!(asks_its_script(&mut sim, None, 42), "no runtime cannot authorize a raw remote intent");
        let mut scripted = crate::script::ScriptState::over_plugins(play.lo.plugins);
        assert!(asks_its_script(&mut sim, Some(&mut scripted), 42));
    }

    /// A co-op friend on their own horse could not use a gate: E went to the host, whose
    /// game has no such horse.
    #[test]
    fn a_guest_takes_its_own_rig_through_a_door_itself() {
        let bridge = Phase2dBridge::new();
        let owner = super::super::tests::owner("test");
        let (own, behind) = (HandleToken::new(7).unwrap(), HandleToken::new(8).unwrap());
        bridge.set_coop_guest_mode(true);
        {
            let mut st = bridge.lock();
            for t in [own, behind] {
                st.doors.configure(owner.clone(), t, true, 4.);
                st.doors.rigs.insert(t, ([0.; 3], [0., 0., 0., 1.], 1.));
            }
            st.doors.rider(owner.clone(), own, PLAYER_REF, Some([0., 0., 60.]));
            // Seated behind the rider of another horse.
            st.doors.rider(owner.clone(), behind, 99, Some([0., 0., 60.]));
            st.doors.rider(owner.clone(), behind, PLAYER_REF, Some([0., -40., 60.]));
        }
        let aim_from = |t: HandleToken| {
            bridge.lock().doors.target = Some((t, aim::Pick { form_id: 42, distance: 100., source: aim::Source::Collision }));
        };
        let mut sim = gate_between_two_worlds();
        let here = Location { world: 1, interior: None };

        aim_from(behind);
        assert!(bridge.guest_door(42, true, true));
        assert_eq!(bridge.take_rig_intent(), None, "a door with a script is not the host's to go through for them");
        assert!(bridge.guest_door(42, true, false), "not the guest's to drive: the host decides, as before");
        assert_eq!(bridge.take_rig_intent(), Some(42));
        assert!(!bridge.request_door(&mut sim, None, 42, here));

        aim_from(own);
        for agreed in [false, true] {
            assert!(!bridge.ask_gate(42, here, agreed), "own horse stays local with either host");
            assert!(bridge.take_gate().is_none() && bridge.take_door_intent().is_none());
        }
        for on_foot in [false, true] {
            assert!(!bridge.guest_door(42, true, on_foot), "the door is used in this game, as on foot");
        }
        assert_eq!(bridge.take_rig_intent(), None);
        assert!(bridge.request_door(&mut sim, None, 42, here));
        let travel = Travel { world: Some(2), interior: None, feet: [500., 600., 10.], heading_deg: 0., pitch_deg: None };
        assert!(bridge.confirm_door(&mut sim, None, 42, travel, true));
        assert!(bridge.lock().doors.carries_player(&travel), "the trip takes them and the horse");
    }

    #[test]
    fn three_drivers_can_request_doors_in_one_frame() {
        let bridge = Phase2dBridge::new();
        let owner = super::super::tests::owner("test");
        let t = HandleToken::new(7).unwrap();
        {
            let mut st = bridge.lock();
            st.doors.configure(owner.clone(), t, true, 4.);
            st.doors.rider(owner, t, 99, Some([0.; 3]));
        }
        bridge.queue_rig_door(99, 1, 42);
        bridge.queue_rig_door(99, 1, 42);
        bridge.queue_driver_door(HandleToken::new(8).unwrap(), 100, 2, 43);
        bridge.queue_driver_door(HandleToken::new(9).unwrap(), 101, 3, 44);
        let mut st = bridge.lock();
        assert_eq!(st.doors.remote.pop_front(), Some((t, 99, 1, 42)));
        assert_eq!(st.doors.remote.pop_front().unwrap().2, 2);
        assert_eq!(st.doors.remote.pop_front().unwrap().2, 3);
        assert!(st.doors.remote.is_empty());
    }

    #[test]
    fn a_deferred_rig_arrival_cannot_borrow_a_cars_travel() {
        let (bridge, car) = seated_player();
        let token = HandleToken::new(7).unwrap();
        let owner = super::super::tests::owner("test");
        let rot = Quat::IDENTITY.to_array();
        let sim = gate_between_two_worlds();
        let here = Location { world: 1, interior: None };
        bridge.engine_dismount_actor(car, PLAYER_REF);
        {
            let mut st = bridge.lock();
            st.coop_guest_mode = true;
            st.doors.configure(owner.clone(), token, true, 4.);
            st.doors.rigs.insert(token, ([0.; 3], rot, 1.));
            st.doors.rider(owner.clone(), token, PLAYER_REF, Some([0.; 3]));
        }
        let arrival = RiderArrival { door: 42, world: 2, pos: [0.; 3], rot, feet: [0.; 3] };
        bridge.follow_declared("test", "", arrival);
        assert!(bridge.lock().doors.follow.as_ref().unwrap().replica.is_some());
        bridge.lock().doors.rider(owner.clone(), token, PLAYER_REF, None);
        bridge.lock().vehicles.get_mut(&car).unwrap().coop_net = Some(7);
        bridge.sync_remote_seats(car, &[None, Some(PLAYER_REF)]);
        assert!(bridge.follow_vehicle_door(car, 3, [100., 0., 0.], rot, Some(1)));
        // The reliable record can replace the door override before travel is drained.
        {
            let mut st = bridge.lock();
            st.doors.worlds.remove(&car);
            st.vehicles.get_mut(&car).unwrap().coop_space = Some(SavedObjectSpace::Exterior(3));
        }
        let travel = bridge.lock().take_follow(&sim, here).unwrap();
        assert_eq!((travel.world, travel.feet), (Some(3), [120., 0., 25.]));
        assert!(bridge.follow_vehicle_door(car, 3, [100., 0., 0.], rot, Some(1)));
        bridge.sync_remote_seats(car, &[]);
        assert!(bridge.lock().take_follow(&sim, here).is_none());
        assert!(bridge.lock().doors.pending.is_none());

        bridge.lock().doors.rider(owner.clone(), token, PLAYER_REF, Some([0.; 3]));
        bridge.follow_declared("test", "", RiderArrival { world: 3, ..arrival });
        assert!(bridge.lock().take_follow(&sim, here).is_none());
        bridge.follow_declared("test", "", arrival);
        bridge.lock().doors.rider(owner.clone(), token, PLAYER_REF, None);
        assert!(bridge.lock().take_follow(&sim, here).is_none());
        bridge.lock().doors.rider(owner, token, PLAYER_REF, Some([0.; 3]));
        bridge.follow_declared("test", "", arrival);
        assert_eq!(bridge.lock().take_follow(&sim, here).unwrap().world, Some(2));
        assert!(bridge.lock().doors.pending.is_some());
        bridge.set_coop_guest_mode(false);
        assert!(bridge.lock().doors.pending.is_none());
        bridge.set_coop_guest_mode(true);
        bridge.follow_declared("test", "", arrival);
        bridge.set_coop_guest_mode(false);
        assert!(bridge.lock().take_follow(&sim, here).is_none());
    }

    #[test]
    fn an_old_arrival_cannot_pull_the_rider_off_another_rig() {
        let bridge = Phase2dBridge::new();
        bridge.set_coop_guest_mode(true);
        let token = HandleToken::new(7).unwrap();
        let owner = super::super::tests::owner("test");
        let rot = Quat::IDENTITY.to_array();
        {
            let mut st = bridge.lock();
            st.doors.configure(owner.clone(), token, true, 4.);
            st.doors.rigs.insert(token, ([0.; 3], rot, 1.));
            st.doors.rider(owner, token, PLAYER_REF, Some([0., 0., 60.]));
        }
        let arrival = RiderArrival { door: 42, world: 2, pos: [0.; 3], rot, feet: [0., 0., 60.] };
        bridge.follow_declared("test", "previous", arrival);
        assert!(bridge.lock().doors.follow.is_none());
        bridge.follow_declared("test", "", arrival);
        assert!(bridge.lock().doors.follow.is_some());
    }

    #[test]
    fn requires_two_exteriors_in_current_world() {
        assert_eq!(exterior(Some(FormId(1)), Some(FormId(2)), 1), Some(2));
        assert_eq!(exterior(Some(FormId(1)), None, 1), None);
        assert_eq!(exterior(None, Some(FormId(2)), 1), None);
        assert_eq!(exterior(Some(FormId(2)), Some(FormId(1)), 1), None);
    }
    #[test]
    fn reach_starts_at_rotated_chassis() {
        let q = Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2).to_array();
        let test = |p| in_reach([0.; 3], q, Vec3::new(20., 90., 30.), p, 4. * M);
        assert!(test([369.9, 0., 0.]));
        assert!(!test([371., 0., 0.]));
        assert!(!test([0., 350., 0.]));
    }
    #[test]
    fn forward_first_then_bounded_navmesh() {
        let mut attempts = 0;
        let p = search(
            Vec3::ZERO,
            Vec3::Y,
            12.,
            |p| {
                attempts += 1;
                (p.y >= 69.).then_some(p)
            },
            || None,
        );
        assert_eq!(p, Some(Vec3::Y * 70.));
        assert_eq!(attempts, 11);
        let mut attempts = 0;
        let p = search(
            Vec3::ZERO,
            Vec3::Y,
            12.,
            |p| {
                attempts += 1;
                (p.x > 10. * M).then_some(p)
            },
            || Some(Vec3::X * 20. * M),
        );
        assert_eq!(p, Some(Vec3::X * 20. * M));
        assert_eq!(attempts, 126);
        assert_eq!(
            search(
                Vec3::ZERO,
                Vec3::Y,
                12.,
                |p| (p.x > 10. * M).then_some(p),
                || Some(Vec3::X * 21. * M)
            ),
            None
        );
    }

    #[test]
    fn a_larger_mount_looks_further_for_room() {
        let bike = reach_m(Vec3::new(20., 75., 40.));
        let truck = reach_m(Vec3::new(80., 190., 70.));
        assert!((12. ..14.).contains(&bike), "{bike}");
        assert!((30. ..35.).contains(&truck), "{truck}");
        assert_eq!(reach_m(Vec3::new(120., 400., 90.)), 40.);
        // Room 30 m along the street: the truck gets there, the bike's search does not.
        let room = |p: Vec3| (p.y >= 30. * M).then_some(p);
        assert!(search(Vec3::ZERO, Vec3::Y, truck, room, || None).is_some());
        assert!(search(Vec3::ZERO, Vec3::Y, bike, room, || None).is_none());
    }

    #[test]
    fn room_beside_the_line_is_taken_before_room_further_on() {
        let p = search(
            Vec3::ZERO,
            Vec3::Y,
            12.,
            |p| (p.x.abs() > 1. || p.y >= 5. * M).then_some(p),
            || None,
        );
        assert_eq!(p, Some(Vec3::new(M, 0., 0.)));
    }
    #[test]
    fn declared_and_engine_seats_follow_heading() {
        for seat in [
            Attachment::Seat([0., 12., 32.]),
            Attachment::Declared([0., 12., 32.]),
        ] {
            let q = Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2);
            let p = seat.world([1., 2., 3.], q.to_array());
            assert!(Vec3::from_array(p).distance(Vec3::new(13., 2., 35.)) < 0.001);
        }
    }
    fn seated_player() -> (Phase2dBridge, HandleToken) {
        use fnv_codemod::phase2d::{SeatRole, SeatSpec};
        let b = Phase2dBridge::new();
        let t = HandleToken::new(5).unwrap();
        let o = super::super::tests::owner("test");
        let mut spec = super::super::tests::sample_spec(false);
        spec.seats.push(SeatSpec {
            role: SeatRole::Passenger,
            local_pos: [20., 0., 25.],
            exit_offset: [90., 0., 0.],
        });
        {
            let mut st = b.lock();
            st.apply_command(o.clone(), Phase2dCommand::DefineVehicle { spec });
            st.apply_command(
                o,
                Phase2dCommand::SpawnPersistentVehicle {
                    token: t,
                    vehicle_key: "buggy".into(),
                    pos: [0.; 3],
                    rot: Quat::IDENTITY.to_array(),
                    persist_id: "one".into(),
                    data: None,
                },
            );
            st.reconcile_objects(SavedObjectSpace::Exterior(1), |_| true);
        }
        b.engine_mount_actor(t, 1, PLAYER_REF).unwrap();
        (b, t)
    }

    pub(super) fn remote_car_at_gate(aboard: bool) -> (World, Phase2dBridge, HandleToken) {
        use fnv_sim::forms::{BaseData, Door};
        let (b, t) = seated_player();
        if !aboard {
            b.engine_dismount_actor(t, PLAYER_REF).unwrap();
        }
        b.engine_mount_actor(t, 0, 99).unwrap();
        b.bind_remote_rider(t, 1, 99);
        {
            let mut st = b.lock();
            st.doors.configure(super::super::tests::owner("test"), t, true, 4.);
            st.vehicles.get_mut(&t).unwrap().vehicle_owner = crate::vehicle_custom::VehicleOwner::CoopPlayer(1);
        }
        let refs = gate_between_two_worlds().refs;
        let mut forms = fnv_sim::FormStore::default();
        let mut door = crate::activate::tests::base(0x100, Some("Gate"), BaseData::Door(Door {
            automatic: false, minimal_use: false,
        }));
        door.sig = *b"DOOR";
        forms.sigs.insert(door.id, door.sig);
        forms.bases.insert(door.id, door);
        let forms: &'static fnv_sim::FormStore = Box::leak(Box::new(forms));
        let sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, default()) };
        let mut world = World::new();
        world.insert_resource(crate::script_draw::tests::play_over(&[]));
        world.insert_resource(crate::script::ScriptState::over_no_plugins());
        world.insert_resource(sim);
        world.insert_resource(b.clone());
        world.init_resource::<crate::loading::Loading>();
        world.init_resource::<Messages<crate::loading::TravelRequest>>();
        world.init_resource::<crate::furniture::PlayerSeat>();
        world.insert_resource(Player {
            heading: 0., pitch: 0., eye_height: 0., feet: [0.; 3],
            body_eye: None, body_view: None, placed: None,
        });
        world.init_resource::<PhysState>();
        world.resource_mut::<PhysState>().worldspace = 1;
        (world, b, t)
    }

    #[test]
    fn remote_car_follows_a_host_who_walked_through_first() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::phys::cells::{wanted, PhysCell};
        let (mut world, b, t) = remote_car_at_gate(false);
        let attempt = |world: &mut World| {
            b.queue_driver_door(t, 99, 1, 42);
            world.run_system_once(remote_doors).unwrap();
            assert!(!b.lock().doors.frozen(t));
            assert!(world.resource::<Messages<crate::loading::TravelRequest>>().is_empty());
            b.take_door_placement()
        };
        // Host outside, then across but still loading, then no ground.
        assert!(attempt(&mut world).is_none());
        world.run_system_once(pre_physics_vehicles).unwrap();
        let pid = b.lock().vehicles[&t].phys_id;
        assert!(world.resource::<PhysState>().world.vehicle_state(pid).is_some());
        world.resource_mut::<PhysState>().worldspace = 2;
        world.run_system_once(pre_physics_vehicles).unwrap();
        assert!(world.resource::<PhysState>().world.vehicle_state(pid).is_none());
        assert!(attempt(&mut world).is_none());
        for (x, y) in wanted((0, 0)) {
            world.resource_mut::<PhysState>().cells.insert(PhysCell::Exterior(x, y), default());
        }
        assert!(attempt(&mut world).is_none());
        assert_eq!(b.lock().vehicles[&t].last_state.pos, [0.; 3]);
        assert!(b.still_riding(t, 99));
        assert!(world.resource_mut::<PhysState>().world.add_static_box(
            500, [500., 600., -10.], [300., 300., 10.],
        ));
        let (token, dest, pos, _) = attempt(&mut world).unwrap();
        assert_eq!((token, dest), (t, 2));
        assert!(b.still_riding(t, 99));
        world.run_system_once(pre_physics_vehicles).unwrap();
        let road = &world.resource::<PhysState>().world;
        assert!(road.vehicle_state(pid).is_some());
        assert_eq!(road.driven_vehicle_anchors().len(), 2);
        let saved = b.build_save_section(world.resource::<SimState>()).unwrap();
        assert_eq!(saved.vehicles.len(), 1);
        assert_eq!(saved.vehicles[0].pos, pos);
        assert_eq!(saved.vehicles[0].object.as_ref().unwrap().space, Some(SavedObjectSpace::Exterior(2)));
        // The old door no longer starts in the car's world.
        assert!(attempt(&mut world).is_none());
    }

    #[test]
    fn remote_car_with_host_aboard_still_requests_host_travel() {
        use bevy::ecs::system::RunSystemOnce;
        let (mut world, b, t) = remote_car_at_gate(true);
        b.queue_driver_door(t, 99, 1, 42);
        world.run_system_once(remote_doors).unwrap();
        assert_eq!(world.resource::<Messages<crate::loading::TravelRequest>>().len(), 1);
        assert!(b.lock().doors.frozen(t));
        assert!(b.take_door_placement().is_none());
    }

    #[test]
    fn mounted_gate_binds_driver_title_and_host_before_dispatch() {
        let (world, bridge, token) = remote_car_at_gate(true);
        let sim = world.resource::<SimState>();
        let phys = world.resource::<PhysState>();
        bridge.lock().vehicles.get_mut(&token).unwrap().vehicle_owner = crate::vehicle_custom::VehicleOwner::Player;
        {
            let mut st = bridge.lock();
            let v = st.vehicles.get_mut(&token).unwrap();
            let mut rear = v.spec.seats[1];
            rear.local_pos = [20., -40., 25.];
            v.spec.seats.push(rear);
            v.seats.push(Some(0xCAFE));
        }
        let bind = |peer, origin, feet, ride| bridge.bind_gate(sim, phys, GateDriver {
            peer, actor: 99, origin, feet, door: 42, ride, seq: 1,
        }, true, false);
        assert!(bind(2, 1, [0.; 3], 7).is_err());
        assert!(bind(1, 2, [0.; 3], 7).is_err());
        assert!(bind(1, 1, [9000.; 3], 7).is_err());
        let (seat, trip, host) = bind(1, 1, [0.; 3], 7).unwrap();
        assert_ne!(bind(1, 1, [0.; 3], 8).unwrap().0, seat, "another local ride");
        assert_eq!(host, HostAtGate::Aboard);
        assert_eq!(seat.host_seat, Some(1));
        assert_eq!(seat.driver, 0);
        assert_ne!(seat, GateSeat { driver: 2, ..seat });
        assert_ne!(seat, GateSeat { door: 43, ..seat });
        assert_ne!(seat, GateSeat { token: HandleToken::new(800).unwrap(), ..seat });
        assert_ne!(seat, GateSeat { actor: 100, ..seat });
        assert!(trip.mount.riders.contains_key(&PLAYER_REF));
        assert!(trip.mount.riders.contains_key(&99));
        assert!(trip.mount.riders.contains_key(&0xCAFE), "rear companion in the landing check");
        assert_ne!(trip.mount.riders[&0xCAFE].world([90.; 3], trip.mount.rot), trip.mount.pos);
        bridge.lock().vehicles.get_mut(&token).unwrap().vehicle_owner = crate::vehicle_custom::VehicleOwner::CoopPlayer(1);
        assert!(bind(1, 1, [0.; 3], 7).is_ok());
        bridge.lock().doors.pending = Some(trip);
        assert!(bind(1, 1, [0.; 3], 7).is_err(), "second use during travel");
        bridge.lock().doors.pending = None;
        bridge.engine_dismount_actor(token, PLAYER_REF).unwrap();
        assert!(matches!(
            bind(1, 1, [0.; 3], 7),
            Err(GateFailure {
                notice: GateNotice::Host,
                ..
            })
        ));
        assert!(!bridge.lock().doors.frozen(token));
        assert_eq!(bridge.lock().vehicles[&token].seats[0], Some(99));
        bridge.engine_dismount_actor(token, 99).unwrap();
        assert!(bind(1, 1, [0.; 3], 7).is_err(), "button without driver");
        bridge.release_guest_rider(1, [98, 99]);
    }

    #[test]
    fn mounted_gate_stages_every_possible_exit_or_never_dispatches() {
        let direct = GateMove { cell: FormId(0x201), pos: [3.; 3], rot: [0.; 3] };
        let marker = GateMove { pos: [90.; 3], ..direct };
        let mut calls = 0;
        let mut runs = 0;
        let routes = stage_routes(vec![direct, marker], |m| {
            calls += 1;
            (m == direct).then_some(m)
        });
        if routes.is_some() { runs += 1; }
        assert_eq!((calls, runs), (2, 0));
        assert!(stage_routes(vec![], Some).is_none());
        let mut st = State::default();
        st.depart_for_test(HandleToken::new(7).unwrap(), gate_travel(Some(2), direct));
        let trip = st.pending.take().unwrap();
        let mut physics = PhysState::default();
        let blocked = stage_routes(vec![direct], |m| {
            placement(&mut physics, &trip, None).map(|(pos, _)| GateMove { pos, ..m })
        });
        assert!(blocked.is_none(), "no ground in the staged destination");
        assert_eq!(stage_routes(vec![marker], Some), Some(vec![(marker, marker)]));
    }

    fn gate_mesh(b: &Phase2dBridge, token: HandleToken) {
        use fnv_codemod::phase2a::{MeshInstanceSpec, MeshTransform};
        let mut st = b.lock();
        let owner = super::super::tests::owner("test");
        st.bind(owner.clone(), token, format!("bike-{}", token.get()), Some("fuel 33".into()),
            ObjectSpec::Mesh(MeshInstanceSpec {
                asset: "assets/ride.glb".into(), tint: None, visible: true,
                transform: MeshTransform { translation: [0.; 3], rotation: Quat::IDENTITY.to_array(), scale: 70. },
            }));
        let bound = st.bindings.get_mut(&token).unwrap();
        bound.loaded = true;
        bound.object.space = Some(SavedObjectSpace::Exterior(1));
        bound.object.headlight_mode = 1;
        st.doors.here = Some(SavedObjectSpace::Exterior(1));
        st.doors.configure(owner, token, true, 4.);
    }

    #[test]
    fn bike_gate_driver_only_negotiated_never_raw_never_a_passenger() {
        let bridge = Phase2dBridge::new();
        let t = HandleToken::new(8).unwrap();
        gate_mesh(&bridge, t);
        bridge.set_coop_guest_mode(true);
        let here = Location { world: 1, interior: None };
        {
            let mut st = bridge.lock();
            st.doors.ride = Some(mesh_ride(t));
            st.doors.target = Some((t, aim::Pick { form_id: 42, distance: 10., source: aim::Source::Collision }));
        }
        assert!(bridge.guest_drives_bike());
        assert!(bridge.ask_gate(42, here, false));
        assert!(bridge.take_gate().is_none());
        assert!(bridge.ask_gate(42, here, true));
        let seat = bridge.take_gate().unwrap();
        assert!(seat.is_bike());
        assert!(bridge.gate_current(&gate_between_two_worlds(), seat));
        bridge.lock().doors.ride.as_mut().unwrap().driver = false;
        assert!(!bridge.guest_drives_bike());
        assert!(!bridge.gate_current(&gate_between_two_worlds(), seat));
        assert!(bridge.ask_gate(42, here, true));
        assert!(bridge.guest_door(42, true, false));
        assert!(bridge.take_gate().is_none() && bridge.take_door_intent().is_none() && bridge.take_rig_intent().is_none());
    }

    #[test]
    fn bike_ready_waits_for_the_guest_fade_and_is_consumed_once() {
        let b = Phase2dBridge::new();
        b.set_coop_guest_mode(true);
        let token = HandleToken::new(87).unwrap();
        gate_mesh(&b, token);
        let ride = mesh_ride(token);
        b.lock().doors.ride = Some(ride);
        let mut sim = gate_between_two_worlds();
        let arrival = RiderArrival {
            door: 42,
            world: 2,
            pos: [500., 600., 10.],
            rot: Quat::IDENTITY.to_array(),
            feet: [510., 600., 55.],
        };
        b.follow_declared("test", "bike-87", arrival);
        let here = Location {
            world: 1,
            interior: None,
        };
        b.lock().take_follow(&sim, here).unwrap();
        b.lock().doors.put_down_for_test();
        assert!(b.ride_in_transit());
        assert!(b.take_bike_ready().is_none());
        b.finish_door(&mut sim, None);
        assert!(!b.ride_in_transit());
        assert_eq!(b.take_bike_ready(), Some((ride.root, 42, 2)));
        assert!(b.take_bike_ready().is_none());
    }

    #[test]
    fn bike_samples_end_with_the_policy_handle_or_session() {
        let token = HandleToken::new(87).unwrap();
        for case in 0..5 {
            let b = Phase2dBridge::new();
            gate_mesh(&b, token);
            bike::fixture(&b, token, None);
            let owner = b.lock().bindings[&token].owner.clone();
            match case {
                0 => b.lock().doors.configure(owner, token, false, 4.),
                1 => b.lock().doors.remove(token),
                2 => b.lock().doors.retire(&owner),
                3 => b.clear_gate(),
                _ => b.set_coop_guest_mode(true),
            }
            let st = b.lock();
            assert!(st.doors.bikes.is_empty() && st.doors.host_feet.is_none());
        }
    }

    #[test]
    fn bike_gate_unowned_driver_with_host_pillion_needs_a_valid_title() {
        let (world, bridge, car) = remote_car_at_gate(false);
        bridge.engine_dismount_actor(car, 99).unwrap();
        let token = HandleToken::new(37).unwrap();
        gate_mesh(&bridge, token);
        let ride = bike::fixture(&bridge, token, Some(PLAYER_REF));
        let ask = GateDriver {
            peer: 1,
            actor: 71,
            origin: 1,
            feet: [0.; 3],
            door: 42,
            ride,
            seq: 1,
        };
        let bind = || {
            bridge.bind_gate(
                world.resource::<SimState>(),
                world.resource::<PhysState>(),
                ask,
                true,
                false,
            )
        };
        let title = |kind: &str, id| {
            let mut st = bridge.lock();
            let owner = st.bindings[&token].owner.clone();
            st.apply_command(
                owner,
                Phase2dCommand::SetOwner {
                    token,
                    kind: kind.into(),
                    id,
                    reference: None,
                },
            );
        };
        // Moto enables the prompt even for a bike spawned without a title.
        title("none", 0);
        let failure = bind().err().unwrap();
        assert_eq!(failure.notice, GateNotice::Retry);
        assert!(failure.reason.contains("bike title owner=None"));
        assert!(failure.reason.contains("CoopPlayer(1)"));
        title("peer", 2);
        assert!(bind().err().unwrap().reason.contains("owner=CoopPlayer(2)"));
        assert!(!bridge.gate_busy());
        for (kind, id) in [("peer", 1), ("player", 0)] {
            title(kind, id);
            let (seat, trip, host) = bind().unwrap();
            assert_eq!((seat.host_seat, host), (Some(1), HostAtGate::Aboard));
            assert!(trip.mount.has_rider(71) && trip.mount.has_rider(PLAYER_REF));
        }
    }

    #[test]
    fn bike_gate_both_titles_company_and_changed_seat_before_start() {
        use crate::vehicle_custom::VehicleOwner::{CoopPlayer, Player};
        let (world, bridge, car) = remote_car_at_gate(false);
        let sim = world.resource::<SimState>();
        let phys = world.resource::<PhysState>();
        bridge.engine_dismount_actor(car, 99).unwrap();
        let token = HandleToken::new(87).unwrap();
        gate_mesh(&bridge, token);
        let ride = bike::fixture(&bridge, token, None);
        let ask = GateDriver { peer: 1, actor: 71, origin: 1, feet: [0.; 3], door: 42, ride, seq: 1 };
        let bind = || bridge.bind_gate(sim, phys, ask, true, false);
        for owner in [Player, CoopPlayer(1)] {
            bridge.lock().bindings.get_mut(&token).unwrap().gameplay_owner = owner;
            let (foot, walk, host) = bind().unwrap();
            assert_eq!(host, HostAtGate::Aboard);
            assert!(walk.mount.travels_with_host() && !walk.mount.has_rider(PLAYER_REF));
            bridge.engine_mount_actor(car, 0, PLAYER_REF).unwrap();
            let (alongside, pair, _) = bind().unwrap();
            assert_ne!(alongside, foot);
            assert!(pair.mount.has_token(car) && pair.mount.has_rider(PLAYER_REF));
            assert!(pair.alongside().is_some());
            let mut road = PhysState::default();
            let marker = pair.travel.feet;
            let cell = road.cell_at(marker);
            road.cells.insert(cell, default());
            assert!(road.world.add_static_box(500, [500., 600., -10.], [450., 450., 10.]));
            let spot = bike::landing(&mut road, &pair, None).unwrap();
            let (second, _) = spot.other.unwrap();
            assert!(Vec3::from_array(second).distance(Vec3::from_array(spot.bike)) > 100.);
            let walking = bike::landing(&mut road, &walk, None).unwrap();
            for landing in [spot, walking] {
                let (pos, rot) = landing.bike;
                assert_eq!(landing.driver, pair.mount.riders[&71].world(pos, rot));
                assert_ne!(landing.driver, landing.host);
            }
            bridge.engine_dismount_actor(car, PLAYER_REF).unwrap();
        }
        bike::fixture(&bridge, token, Some(PLAYER_REF));
        let (rear, trip, _) = bind().unwrap();
        assert_eq!(rear.host_seat, Some(1));
        assert!(trip.mount.has_rider(PLAYER_REF) && trip.mount.companion().is_none());
        assert!(bridge.bind_gate(sim, phys, GateDriver { peer: 2, ..ask }, false, false).is_err());
        assert!(bridge.bind_gate(sim, phys, GateDriver { ride: ride ^ 1, ..ask }, false, false).is_err());
        bridge.lock().mesh.pending.insert((PLAYER_REF, 6));
        assert!(bind().is_err());
        let mut st = bridge.lock();
        st.mesh.pending.clear();
        st.bindings.get_mut(&token).unwrap().gameplay_owner = CoopPlayer(2);
        drop(st);
        assert!(bind().is_err());
        let st = bridge.lock();
        assert!(st.doors.pending.is_none() && st.doors.arrivals.is_empty());
        assert_eq!(st.bindings[&token].object.data.as_deref(), Some("fuel 33"));
        assert_eq!(st.bindings[&token].object.headlight_mode, 1);
        assert_eq!(st.mesh.live[&71].1.token, token);
        assert_eq!(st.mesh.live[&PLAYER_REF].1.token, token);
    }

    #[test]
    fn bike_gate_blocked_after_dispatch_returns_the_real_host_and_keeps_both_seats() {
        use bevy::ecs::system::RunSystemOnce;
        fn arrive(
            b: Res<Phase2dBridge>, mut phys: ResMut<PhysState>, mut player: ResMut<Player>,
            mut sim: ResMut<SimState>, mut rides: DoorPlacement,
        ) -> Option<Travel> {
            let travel = b.lock().doors.pending.as_ref().unwrap().travel;
            b.place_door(travel, &mut phys, &mut player, &mut sim, None, &mut rides)
        }
        for (rear, driving, removed) in [
            (None, false, false),
            (Some(PLAYER_REF), false, false),
            (None, true, false),
            (None, true, true),
        ] {
            let (mut world, b, car) = remote_car_at_gate(false);
            let attachment = HandleToken::new(88).unwrap();
            if driving {
                use fnv_codemod::phase2d::{ActorAnchor, AttachmentSpec};
                b.engine_dismount_actor(car, 99).unwrap();
                b.lock().attach(
                    super::super::tests::owner("test"),
                    attachment,
                    AttachmentSpec {
                        actor: PLAYER_REF,
                        anchor: ActorAnchor::Vehicle(car, 0),
                        options: default(),
                        carry_velocity: true,
                        gunner: false,
                        yaw_limit: 0.,
                        pitch_limit: 1.,
                        pose: None,
                        fall_speed: None,
                    },
                );
            }
            let token = HandleToken::new(87).unwrap();
            gate_mesh(&b, token);
            let ride = bike::fixture(&b, token, rear);
            b.lock().bindings.get_mut(&token).unwrap().gameplay_owner = crate::vehicle_custom::VehicleOwner::Player;
            let who = GateDriver { peer: 1, actor: 71, origin: 1, feet: [0.; 3], door: 42, ride, seq: 7 };
            let (_, mut trip, _) = b.bind_gate(world.resource::<SimState>(), world.resource::<PhysState>(), who, true, false).unwrap();
            let source = trip.mount.group.as_ref().unwrap().source;
            trip.event.seat_pos = source;
            trip.event.pos = trip.travel.feet;
            trip.event.phase = "gate-host";
            {
                let mut st = b.lock();
                st.doors.pending = Some(trip);
                st.doors.gate_peer = Some((1, 7));
                if removed {
                    st.doors.remove(token);
                }
            }
            assert!(b.remote_car_crossing());
            world.resource_mut::<PhysState>().worldspace = 2;
            let back = world.run_system_once(arrive).unwrap().unwrap();
            assert_eq!((back.world, back.feet), (Some(1), source));
            assert_eq!(b.take_gate_blocked(), Some((1, 7)));
            assert!(b.take_gate_placed().is_none());
            world.resource_mut::<PhysState>().worldspace = 1;
            assert!(world.run_system_once(arrive).unwrap().is_none());
            let hold = world.resource::<crate::furniture::PlayerSeat>().hold;
            assert_eq!(hold, (driving || rear.is_some()).then_some(source));
            if driving {
                let st = b.lock();
                assert_eq!(st.attachments.landing_for_test(attachment), Some(source));
                assert_eq!(st.vehicles[&car].seats[0], Some(PLAYER_REF));
                assert_eq!(
                    st.home_space(&st.vehicles[&car]),
                    Some(SavedObjectSpace::Exterior(1))
                );
            }
            assert_eq!(b.still_riding(token, 71), !removed);
            assert_eq!(b.still_riding(token, PLAYER_REF), rear.is_some());
            assert!(!b.gate_busy() && b.take_declared_arrivals().is_empty());
        }
    }

    #[test]
    fn bike_gate_distant_or_absent_host_never_starts_a_trip() {
        let (world, b, _) = remote_car_at_gate(false);
        let token = HandleToken::new(87).unwrap();
        gate_mesh(&b, token);
        let ride = bike::fixture(&b, token, None);
        b.lock().bindings.get_mut(&token).unwrap().gameplay_owner = crate::vehicle_custom::VehicleOwner::Player;
        let who = GateDriver { peer: 1, actor: 71, origin: 1, feet: [0.; 3], door: 42, ride, seq: 1 };
        for feet in [None, Some([9000.; 3])] {
            b.lock().doors.host_feet = feet;
            for scripted in [false, true] {
                assert!(b.bind_gate(world.resource::<SimState>(), world.resource::<PhysState>(), who, scripted, false).is_err());
            }
        }
        assert!(!b.gate_busy() && b.still_riding(token, 71));
        b.lock().doors.host_feet = Some([60., 0., 0.]);
        b.lock().walking = Phase2dBridge::pending_walk_for_test().lock().walking.take();
        assert!(b
            .bind_gate(
                world.resource::<SimState>(),
                world.resource::<PhysState>(),
                who,
                true,
                false
            )
            .is_err());
    }

    #[test]
    fn solo_gate_requires_a_live_driver_and_a_solved_car_even_with_host_elsewhere() {
        let (mut world, b, t) = remote_car_at_gate(false);
        let who = GateDriver { peer: 1, actor: 99, origin: 1, feet: [0.; 3], door: 42, ride: 7, seq: 1 };
        let id = world.resource::<PhysState>().instance;
        world.resource_mut::<PhysState>().worldspace = 3;
        let sim = world.resource::<SimState>();
        let phys = world.resource::<PhysState>();
        assert!(b.bind_gate(sim, phys, who, true, true).is_err());
        {
            let mut st = b.lock();
            let v = st.vehicles.get_mut(&t).unwrap();
            v.body = Some(id);
            v.solved = Some(SolvedCar { owner: id, pos: [0.; 3], rot: Quat::IDENTITY.to_array() });
            v.last_state.pos = [9000.; 3];
        }
        assert!(matches!(b.bind_gate(sim, phys, who, true, true), Ok((_, _, HostAtGate::Away))));
        assert!(b.bind_gate(sim, phys, who, true, false).is_err());
        b.release_guest_rider(1, [99, 100]);
        assert!(b.bind_gate(sim, phys, who, true, true).is_err());
    }

    #[test]
    fn mounted_gate_host_beyond_allows_only_a_plain_loaded_exit() {
        use crate::phys::cells::{wanted, PhysCell};
        let (mut world, b, _) = remote_car_at_gate(false);
        let mut phys = world.resource_mut::<PhysState>();
        phys.worldspace = 2;
        for (x, y) in wanted((0, 0)) {
            phys.cells.insert(PhysCell::Exterior(x, y), default());
        }
        let who = GateDriver { peer: 1, actor: 99, origin: 1, feet: [0.; 3], door: 42, ride: 7, seq: 1 };
        let sim = world.resource::<SimState>();
        let phys = world.resource::<PhysState>();
        assert!(matches!(
            b.bind_gate(sim, phys, who, true, false),
            Err(GateFailure {
                notice: GateNotice::Foot,
                ..
            })
        ));
        assert!(matches!(
            b.bind_gate(sim, phys, who, false, false),
            Ok((_, _, HostAtGate::Waiting))
        ));
        assert!(!b.gate_busy());
    }

    #[test]
    fn mounted_gate_blocked_after_script_returns_seated_and_cannot_save_between() {
        use bevy::ecs::system::RunSystemOnce;
        fn arrive(
            b: Res<Phase2dBridge>, mut phys: ResMut<PhysState>, mut player: ResMut<Player>,
            mut sim: ResMut<SimState>, mut rides: DoorPlacement,
        ) -> Option<Travel> {
            let travel = b.lock().doors.pending.as_ref().unwrap().travel;
            b.place_door(travel, &mut phys, &mut player, &mut sim, None, &mut rides)
        }
        let (mut world, b, token) = remote_car_at_gate(true);
        let who = GateDriver { peer: 1, actor: 99, origin: 1, feet: [0.; 3], door: 42, ride: 7, seq: 12 };
        let (_, mut trip, _) = b.bind_gate(world.resource::<SimState>(), world.resource::<PhysState>(), who, true, false).unwrap();
        trip.event.phase = "gate-host";
        trip.event.seat_pos = trip.mount.riders[&PLAYER_REF].world(trip.mount.pos, trip.mount.rot);
        let source = trip.event.seat_pos;
        {
            let mut st = b.lock();
            st.doors.pending = Some(trip);
            st.doors.gate_peer = Some((1, 12));
        }
        assert!(crate::save::not_now(&world).is_some());
        world.resource_mut::<PhysState>().worldspace = 2;
        let back = world.run_system_once(arrive).unwrap().unwrap();
        assert_eq!((back.world, back.feet), (Some(1), source));
        assert_eq!(b.take_gate_blocked(), Some((1, 12)));
        assert!(b.remote_car_crossing());
        world.resource_mut::<PhysState>().worldspace = 1;
        assert!(world.run_system_once(arrive).unwrap().is_none());
        assert!(b.still_riding(token, 99) && b.still_riding(token, PLAYER_REF));
        assert!(!b.remote_car_crossing() && b.take_door_placement().is_none());
    }

    #[test]
    fn a_restarted_driver_loses_the_car_and_queued_door_but_the_passenger_stays() {
        let (bridge, token) = seated_player();
        bridge.engine_mount_actor(token, 0, 99).unwrap();
        bridge.bind_remote_rider(token, 1, 99);
        bridge.set_remote_driver_controls(token, VehicleControls { throttle: 1., ..default() });
        bridge.queue_driver_door(token, 99, 1, 42);
        bridge.queue_driver_door(HandleToken::new(8).unwrap(), 100, 2, 43);
        bridge.release_guest_rider(1, [98, 99]);
        let st = bridge.lock();
        let car = &st.vehicles[&token];
        assert_eq!(&car.seats[..2], &[None, Some(PLAYER_REF)]);
        assert!(car.remote_controls.is_none());
        assert!(!car.remote_riders.contains_key(&1));
        assert_eq!(st.doors.remote.iter().map(|r| r.2).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn a_late_seat_follows_a_car_hidden_by_its_placement() {
        let (b, t) = seated_player();
        {
            let mut st = b.lock();
            st.coop_guest_mode = true;
            st.doors.here = Some(SavedObjectSpace::Exterior(1));
            st.vehicles.get_mut(&t).unwrap().coop_net = Some(42);
        }
        let rot = Quat::IDENTITY.to_array();
        let pos = [1000., 200., 50.];
        assert!(!b.follow_vehicle_door(t, 2, pos, rot, None));
        assert!(b.lock().doors.follow.is_none(), "ignore the previous seat mirror");
        b.sync_remote_seats(t, &[]);
        assert!(b.vehicles_snapshot().is_empty());
        let hidden = b.hidden_moving_car(|net| net == 42).unwrap();
        assert!(b.follow_vehicle_door(hidden, 2, pos, rot, Some(1)));
        let trip = b.lock().doors.follow.take().unwrap().travel;
        assert_eq!((trip.world, trip.feet), (Some(2), [1020., 200., 75.]));
        assert!(b.lock().doors.follow.is_none());
    }

    #[test]
    fn only_someone_else_at_the_wheel_makes_a_passenger() {
        let (b, t) = seated_player();
        assert!(!b.passenger_in_car(), "nobody drives");
        b.engine_mount_actor(t, 0, 99).unwrap();
        assert!(b.passenger_in_car());
        // No door policy was set here, as on a guest's copy of the car.
        assert!(b.lock().passenger_mount().is_some());
        b.engine_dismount_actor(t, 99);
        b.engine_dismount_actor(t, PLAYER_REF);
        b.engine_mount_actor(t, 0, PLAYER_REF).unwrap();
        assert!(!b.passenger_in_car(), "the driver opens doors");
        assert!(b.lock().passenger_mount().is_none());
    }

    #[test]
    fn passenger_at_gate_taps_do_nothing_and_holds_request_one_exit() {
        for guest in [false, true] {
            let (b, t) = seated_player();
            b.engine_mount_actor(t, 0, 99).unwrap();
            {
                let mut st = b.lock();
                st.coop_guest_mode = guest;
                if guest {
                    st.vehicles.get_mut(&t).unwrap().coop_net = Some(42);
                }
                st.doors.passenger_exit = Some(t);
                st.doors.mounted = true;
                let prompt = st.passenger_exit_prompt().unwrap();
                assert_eq!(prompt.form_id, 0);
                assert_eq!(prompt.action, Action::Custom("Hold to Get Out".into()));
            }
            let input = |pressed, down, dt| {
                let mut st = b.lock();
                let mount = st.passenger_mount();
                activate_mount(&mut st, mount, pressed, down, dt);
            };
            assert!(b.reserve_activate());
            input(true, true, 0.1);
            input(false, false, 0.);
            assert_eq!(b.mounted_tap(), Some(false));
            assert!(b.lock().pending_dismount.is_empty());
            assert!(b.take_guest_seat_requests().is_empty());

            input(true, true, 0.1);
            input(false, true, crate::activate::HOLD_ACTIVATE);
            input(false, true, 1.);
            input(false, false, 0.);
            assert_eq!(b.mounted_tap(), Some(false));
            assert!(b.take_door_intent().is_none());
            if guest {
                assert_eq!(b.take_guest_seat_requests(), [GuestSeatRequest::Leave { token: t }]);
                assert!(b.lock().pending_dismount.is_empty());
            } else {
                let st = b.lock();
                assert_eq!(st.pending_dismount.len(), 1);
                let (_, token, actor) = &st.pending_dismount[0];
                assert_eq!((*token, *actor), (t, PLAYER_REF));
            }
        }
    }

    #[test]
    fn leaving_gate_reach_cancels_a_passenger_hold() {
        let (b, t) = seated_player();
        b.engine_mount_actor(t, 0, 99).unwrap();
        let mut st = b.lock();
        let mount = st.passenger_mount();
        st.doors.passenger_exit = Some(t);
        activate_mount(&mut st, mount.clone(), true, true, 0.1);
        st.doors.passenger_exit = None;
        activate_mount(&mut st, mount.clone(), false, true, 0.1);
        assert!(st.passenger_exit_prompt().is_none());
        st.doors.passenger_exit = Some(t);
        activate_mount(&mut st, mount, false, true, 1.);
        assert!(st.pending_dismount.is_empty());
    }

    #[test]
    fn relocation_keeps_seats_and_one_saved_record() {
        use fnv_codemod::phase2d::{SeatRole, SeatSpec};
        let play = crate::script_draw::tests::play_over(&[]);
        let sim = SimState::new(play.lo, play.schema, play.index);
        let b = Phase2dBridge::new();
        let t = HandleToken::new(5).unwrap();
        let o = super::super::tests::owner("test");
        let mut spec = super::super::tests::sample_spec(false);
        spec.seats.push(SeatSpec {
            role: SeatRole::Passenger,
            local_pos: [20., 0., 25.],
            exit_offset: [90., 0., 0.],
        });
        {
            let mut st = b.lock();
            st.apply_command(o.clone(), Phase2dCommand::DefineVehicle { spec });
            st.apply_command(
                o.clone(),
                Phase2dCommand::SpawnPersistentVehicle {
                    token: t,
                    vehicle_key: "buggy".into(),
                    pos: [0.; 3],
                    rot: Quat::IDENTITY.to_array(),
                    persist_id: "one".into(),
                    data: Some("state".into()),
                },
            );
            st.reconcile_objects(SavedObjectSpace::Exterior(1), |_| true);
            st.doors.configure(o, t, true, 4.);
        }
        b.engine_mount_actor(t, 0, PLAYER_REF).unwrap();
        b.engine_mount_actor(t, 1, 99).unwrap();
        let m = b.lock().mount_for(t, PLAYER_REF).unwrap();
        assert!(b.lock().relocate(
            &mut PhysState::default(),
            &m,
            2,
            [22.; 3],
            Quat::IDENTITY.to_array()
        ));
        assert_eq!(
            b.lock().vehicles[&t].seats,
            vec![Some(PLAYER_REF), Some(99)]
        );
        let saved = b.build_save_section(&sim).unwrap();
        assert_eq!(saved.vehicles.len(), 1);
        let row = &saved.vehicles[0];
        let obj = row.object.as_ref().unwrap();
        assert_eq!(obj.space, Some(SavedObjectSpace::Exterior(2)));
        assert_eq!(obj.persist_id, "one");
        assert_eq!(obj.data.as_deref(), Some("state"));
        assert_eq!(row.pos, [22.; 3]);
    }
    #[test]
    fn a_trip_asks_for_no_loaded_ground_and_tells_of_the_parted_hitch() {
        for elsewhere in [false, true] {
            let b = Phase2dBridge::new();
            let o = super::super::tests::owner("test");
            let (car, trailer) = (HandleToken::new(5).unwrap(), HandleToken::new(6).unwrap());
            let hitch = HandleToken::new(7).unwrap();
            let mut phys = PhysState::default();
            // The body can still be in the place beyond an open door.
            let from = if elsewhere { PhysState::default().instance } else { phys.instance };
            let mut st = b.lock();
            st.apply_command(o.clone(), Phase2dCommand::DefineVehicle { spec: super::super::tests::sample_spec(false) });
            for token in [car, trailer] {
                st.apply_command(o.clone(), Phase2dCommand::SpawnPersistentVehicle {
                    token, vehicle_key: "buggy".into(), pos: [0.; 3], rot: Quat::IDENTITY.to_array(),
                    persist_id: token.get().to_string(), data: None,
                });
            }
            st.reconcile_objects(SavedObjectSpace::Exterior(1), |_| true);
            st.apply_command(o.clone(), Phase2dCommand::AttachVehicleJoint {
                token: hitch,
                spec: VehicleJointSpec {
                    kind: VehicleJointKind::Hitch, vehicle_a: car, target: VehicleJointTarget::Vehicle(trailer),
                    anchor_a: [0., -90., 0.], anchor_b: [0., 90., 0.],
                    rest_length: 0., break_force: 0., winch_speed: 0.,
                },
            });
            st.doors.configure(o, car, true, 4.);
            let v = st.vehicles.get_mut(&car).unwrap();
            let pid = v.phys_id;
            let spec = to_phys_spawn_spec(&v.spec, [0.; 3], Quat::IDENTITY.to_array(), v.engine_stage, v.armor_tier);
            v.body = Some(from);
            if !elsewhere { phys.world.add_vehicle(pid, spec).unwrap(); }
            st.joints.get_mut(&hitch).unwrap().body = Some(from);
            drop(st);
            b.engine_mount_actor(car, 0, PLAYER_REF).unwrap();
            let mut st = b.lock();
            let m = st.mount_for(car, PLAYER_REF).unwrap();
            assert!(st.relocate(&mut phys, &m, 2, [20.; 3], Quat::IDENTITY.to_array()));
            assert!(phys.world.vehicle_state(pid).is_none());
            assert!(st.vehicles[&car].body.is_none() && !st.joints.contains_key(&hitch));
            assert_eq!(st.pending_despawn_phys.contains(&(from, car, pid)), elsewhere);
            assert!(matches!(st.pending_joint_broken_events.pop(),
                Some((None, EventV02::VehicleJointBroken { reason, .. })) if reason == "endpoint-removed"));
        }
    }
    #[test]
    fn host_or_guest_title_still_requires_driver_and_exterior_reach() {
        use crate::vehicle_custom::VehicleOwner::CoopPlayer;
        assert!(valid_intent(CoopPlayer(1), 1, true, true, true, false));
        assert!(valid_intent(crate::vehicle_custom::VehicleOwner::Player, 1, true, true, true, false));
        assert!(!valid_intent(CoopPlayer(2), 1, true, true, true, false));
        for (driver, ext, near, locked) in [
            (false, true, true, false),
            (true, false, true, false),
            (true, true, false, false),
            (true, true, true, true),
        ] {
            assert!(!valid_intent(CoopPlayer(1), 1, driver, ext, near, locked));
        }
    }
    #[test]
    fn declared_rig_authority_and_wire_direction() {
        use crate::coop_vehicles::Msg;
        let mut state = State::default();
        let t = HandleToken::new(3).unwrap();
        let owner = super::super::tests::owner("test");
        state.rider(owner.clone(), t, 54, Some([0.; 3]));
        state.rider(owner.clone(), t, 55, Some([1.; 3]));
        assert_eq!(state.policies[&t].driver, Some(54));
        state.rider(owner, t, 54, None);
        assert_eq!(state.policies[&t].driver, None);
        let m = Msg::RiderArrival {
            mod_id: "test".into(),
            id: "one".into(),
            door: 42,
            world: 5,
            pos: [1.; 3],
            rot: Quat::IDENTITY.to_array(),
            feet: [2.; 3],
        };
        assert!(m.from_host());
        assert_eq!(Msg::decode(&m.encode()), Some(m));
        assert!(!Msg::RigDoorIntent { door: 4 }.from_host());
    }
    #[test]
    fn wire_rejects_truncated_and_invalid_placement() {
        use crate::coop_vehicle_seats::Msg;
        for msg in [
            Msg::DoorIntent {
                vehicle_id: 7,
                door: 9,
            },
            Msg::DoorPlaced {
                vehicle_id: 7,
                world: 2,
                pos: [5.; 3],
                rot: Quat::IDENTITY.to_array(),
            },
        ] {
            let mut blob = msg.encode();
            assert_eq!(Msg::decode(&blob), Some(msg));
            blob.pop();
            assert_eq!(Msg::decode(&blob), None);
        }
        let blob = Msg::DoorPlaced {
            vehicle_id: 1,
            world: 2,
            pos: [f32::NAN; 3],
            rot: Quat::IDENTITY.to_array(),
        }
        .encode();
        assert_eq!(Msg::decode(&blob), None);
    }
}
