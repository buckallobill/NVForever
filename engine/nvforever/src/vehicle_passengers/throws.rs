//! People thrown out of a moving vehicle (`vehicles.throw-actor`, `nvf_play::codemod_p2d::Throw`).
//!
//! The seat is freed and the knockdown started before `player_knockdown::watch` sees it, so the
//! body goes from its seated pose straight into the ragdoll, and the player's camera follows as it
//! does after a bike crash. A guest off the bike the host moves for them goes the same way, and so
//! does whoever sat behind the driver of a bike that crashed.
//! In co-op the host throws; a guest asks for it with [`SeatWireMsg::Throw`]
//! and falls when the host says so. A throw that can no longer be done is an ordinary way out.

use super::*;
use nvf_play::codemod_p2d::Throw;
use nvf_play::codemod_ride::{RideCrash, RidePose, ThrownGuest};
use nvf_play::coop_vehicle_seats::NO_PEER;
use nvf_play::falls::{Falls, Fell};

/// Seconds a guest's seat table may still show the seat they were thrown from.
const TABLE_LATE: f32 = 1.0;
/// Seconds a thrown body may take to become a ragdoll.
const FALLS_WITHIN: f32 = 3.0;
/// Seconds a guest's last seated pose is still good for the fall.
const POSE_KEEPS: f32 = 0.5;
/// [design] How far beside the seat the player's own place goes, clear of the vehicle.
const BESIDE_SEAT: f32 = 130.0;
/// Seconds after a throw in which a player's stand-in may lose its seat and still fall from it.
const STAND_IN_FALLS_WITHIN: f32 = 1.5;
/// Seconds a stand-in without its seat keeps its seated pose until its ragdoll has the bones: its
/// fall is known only when that player's own game says that its body lies.
const POSE_WITHOUT_SEAT: f32 = 0.3;

/// The way a thrown body is put clear of what it sat on, from the level part `out` that is told:
/// what `out` is short of one is upwards. Off a bike that is most of it, out of a car nothing.
fn way_clear(out: [f32; 2]) -> [f32; 3] {
    [out[0], out[1], (1.0 - out[0] * out[0] - out[1] * out[1]).max(0.0).sqrt()]
}

/// Another player's stand-in, thrown off its seat, whose ragdoll has not started.
#[derive(Clone, Copy, Debug)]
pub(super) struct ThrownStandIn {
    velocity: Vec3,
    /// Seconds since the throw, and since the seat was gone.
    age: f32,
    seatless: f32,
}

impl ThrownStandIn {
    fn new(velocity: [f32; 3]) -> Self {
        Self { velocity: Vec3::from(velocity), age: 0.0, seatless: 0.0 }
    }

    /// How far the seated body goes this frame without its seat, `None` once it is let go.
    /// `body`: its corpse's `(live, laid_out)`, when it has one.
    pub(super) fn carried(&mut self, body: Option<(bool, bool)>, dt: f32) -> Option<Vec3> {
        self.seatless += dt;
        let falls = body.is_some_and(|(live, laid_out)| live || laid_out);
        (!falls && self.seatless <= POSE_WITHOUT_SEAT).then_some(self.velocity * dt)
    }
}

/// A throw can beat both the vehicle and its collider to a guest.
const WAIT_FOR_VEHICLE: f32 = 1.0;

#[derive(Clone, Copy, Debug)]
pub(super) struct Heard {
    vehicle_id: u32,
    who: VehicleOccupant,
    actor: u32,
    velocity: [f32; 3],
    spin: [f32; 3],
    out: [f32; 2],
    seat: Option<usize>,
    left: f32,
    /// Refreshed from the live vehicles on each pass, never reused after a failed lookup.
    from: Option<LiveVehicleRef>,
    /// Our feet before the proxy crossed. No chassis remains to push clear of.
    departed: Option<(HandleToken, [f32; 3])>,
}

impl VehiclePassengersState {
    pub(super) fn queue_throw(&mut self, message: SeatWireMsg) {
        let SeatWireMsg::Throw { vehicle_id, peer, actor, velocity, spin, out } = message else { return };
        let (who, actor) = match peer {
            NO_PEER => (VehicleOccupant::Npc(actor), actor),
            id if id == self.local_peer_id => (VehicleOccupant::Player(id), PLAYER_REF),
            id => (VehicleOccupant::Player(id), nvf_play::coop_downed::PUPPET_BASE + u32::from(id)),
        };
        let current = self.seats.iter().find_map(|(&key, &occ)| (occ == who).then_some(key))
            .or_else(|| match who {
                VehicleOccupant::Npc(npc) => self.boarding.get(&npc).map(|&(_, seat)| seat),
                VehicleOccupant::Player(_) => None,
            });
        if current.is_some_and(|(id, _)| id != vehicle_id)
            || (actor == PLAYER_REF && self.travelled_out.is_some())
            || self.heard_throws.len() >= 32
            || self.heard_throws.iter().any(|h| h.vehicle_id == vehicle_id && h.actor == actor)
        {
            return;
        }
        if let VehicleOccupant::Player(id) = who {
            if actor != PLAYER_REF {
                // The seat can be empty before the throw is acted on.
                let stand_in = self.peer_refs.get(&id).copied().unwrap_or(actor);
                self.thrown_stand_ins.insert(stand_in, ThrownStandIn::new(velocity));
            }
        }
        self.heard_throws.push(Heard {
            vehicle_id, who, actor, velocity, spin, out, seat: current.map(|(_, seat)| seat),
            left: WAIT_FOR_VEHICLE, from: None, departed: None,
        });
    }

    /// Whose stand-ins still fall from their seats.
    pub(super) fn age_thrown_stand_ins(&mut self, dt: f32) {
        self.thrown_stand_ins.retain(|_, t| {
            t.age += dt;
            t.age <= STAND_IN_FALLS_WITHIN
        });
    }

    /// An empty seat can arrive before the throw. Any new assignment ends the old
    /// ride, including a return to the same seat after an empty snapshot.
    pub(super) fn discard_reseated_throws(&mut self, next: &BTreeMap<(u32, usize), VehicleOccupant>) {
        self.heard_throws.retain(|h| {
            !next.iter().any(|(key, who)| {
                if *who != h.who { return false }
                // The host may still have the NPC seated while we draw the approach,
                // or already have it off while we finish drawing the exit.
                if let VehicleOccupant::Npc(npc) = who {
                    if self.boarding.get(npc).is_some_and(|(_, seat)| seat == key) { return false }
                    if self.leaving.contains_key(npc) { return true }
                }
                self.seats.get(key) != Some(who)
            })
        });
    }

    pub(super) fn clear_throws(&mut self) {
        self.heard_throws.clear();
        self.seated = None;
        self.thrown_out = None;
    }

    pub(super) fn cancel_local_throw(&mut self) {
        self.heard_throws.retain(|h| h.actor != PLAYER_REF);
        self.seated = None;
    }

    pub(super) fn thrown_before_gate(&self, id: u32) -> bool {
        self.thrown_out.is_some_and(|(from, _)| from == id)
            || self.heard_throws.iter().any(|h| h.actor == PLAYER_REF && h.vehicle_id == id)
    }

    pub(super) fn car_left_after_throw(&mut self, id: u32, token: HandleToken, feet: [f32; 3]) {
        for h in &mut self.heard_throws {
            if h.actor == PLAYER_REF && h.vehicle_id == id {
                h.departed.get_or_insert((token, feet));
            }
        }
    }

    pub(super) fn locate_throws(&mut self, find: impl Fn(u32) -> Option<LiveVehicleRef>) {
        for h in &mut self.heard_throws {
            h.from = find(h.vehicle_id);
        }
    }

    fn ready_throws(
        &mut self, dt: f32, collider: impl Fn(LiveVehicleRef) -> Option<u32>,
    ) -> Vec<(Heard, LiveVehicleRef, Option<u32>)> {
        let mut ready = Vec::new();
        self.heard_throws.retain_mut(|h| {
            if let Some((token, _)) = h.departed {
                ready.push((*h, LiveVehicleRef::Car(token), None));
                return false;
            }
            h.left -= dt;
            if h.left <= 0.0 {
                return false;
            }
            let Some(from) = h.from.take() else { return true };
            let Some(vehicle) = collider(from) else { return true };
            ready.push((*h, from, Some(vehicle)));
            false
        });
        ready
    }
}

/// How the player sat, for a fall that starts when the seat may be gone already.
#[derive(Clone, Copy)]
pub(super) struct Seated {
    pose: RidePose,
    root: Entity,
    age: f32,
}

impl Seated {
    /// The pose carried on at `velocity` since it was seen.
    fn now(self, velocity: Vec3) -> RidePose {
        let by = velocity * self.age;
        let mut pose = self.pose;
        pose.bike_origin += by;
        pose.rider += by;
        pose.eye += by;
        for at in pose.grips.iter_mut().chain(&mut pose.pegs).flatten() {
            *at += by;
        }
        pose
    }
}

#[derive(SystemParam)]
pub struct ThrowWorld<'w, 's> {
    time: Res<'w, Time>,
    location: Option<Res<'w, nvf_play::Location>>,
    bridge: Option<Res<'w, Phase2dBridge>>,
    drawn: Option<Res<'w, CodemodVehiclesRenderState>>,
    state: ResMut<'w, VehiclePassengersState>,
    phys: Option<ResMut<'w, PhysState>>,
    staged: Option<ResMut<'w, nvf_play::phys::StagedPhys>>,
    player: Option<ResMut<'w, Player>>,
    seat: Option<ResMut<'w, PlayerSeat>>,
    script: Option<ResMut<'w, ScriptState>>,
    ride: Option<ResMut<'w, RideToggle>>,
    tables: Option<ResMut<'w, Tables>>,
    residents: Option<ResMut<'w, Residents>>,
    ragdolls: ResMut<'w, crate::ragdoll::Ragdolls>,
    globals: Query<'w, 's, &'static GlobalTransform>,
    tokens: Query<'w, 's, &'static nvf_play::vehicle_custom::VehicleHandleToken>,
}

impl ThrowWorld<'_, '_> {
    fn seated(&self, bridge: &Phase2dBridge) -> Option<Seated> {
        let drawn = self.drawn.as_deref()?;
        let (token, _) = bridge.player_seat_info()?;
        let pose = drawn.player_ride_pose(bridge, &|e| {
            let (_, rotation, at) = self.globals.get(e).ok()?.to_scale_rotation_translation();
            Some((rotation, at))
        })?;
        Some(Seated { pose, root: drawn.get_rendered(token)?.root, age: 0.0 })
    }

    fn knock_down(&mut self, actor: u32, velocity: [f32; 3]) -> bool {
        self.script
            .as_deref_mut()
            .and_then(|s| s.rt.as_mut())
            .is_some_and(|rt| rt.game.knock_down(FormId(actor), None, velocity))
    }

    /// Have the ragdoll `actor` becomes start clear of `vehicle` and turning.
    fn mark(&mut self, actor: u32, vehicle: Option<u32>, out: [f32; 2], spin: [f32; 3]) {
        self.ragdolls.thrown.insert(
            actor,
            crate::ragdoll::Thrown { vehicle, out: way_clear(out), spin, left: FALLS_WITHIN },
        );
    }

    /// A companion who is down has left the seat for good: their body says where they are, and
    /// no way out puts them beside the vehicle later.
    fn no_way_out_owed(&mut self, actor: u32) {
        if self.state.companions.remove(&actor).is_some() {
            if let Some(res) = self.residents.as_deref_mut() {
                res.release_pose(actor);
            }
        }
    }

    /// The player, knocked down already, leaves the seat for the ragdoll.
    fn player_falls(
        &mut self, seated: Option<Seated>, vehicle: Option<u32>, out: [f32; 2],
        (velocity, spin): ([f32; 3], [f32; 3]), source: Option<[f32; 3]>,
    ) {
        if let Some(seat) = self.seat.as_deref_mut() {
            seat.hold = None;
            seat.seated = false;
            seat.leave = false;
            seat.look = [0.0; 2];
        }
        let pose = seated.map(|s| (s.now(Vec3::from(velocity)), s.root));
        if let (Some(phys), Some(player)) = (self.phys.as_deref_mut(), self.player.as_deref_mut()) {
            player.body_eye = None;
            let from = pose.map_or(source.unwrap_or(player.feet), |(p, _)| p.rider.to_array());
            let beside = [from[0] + out[0] * BESIDE_SEAT, from[1] + out[1] * BESIDE_SEAT, from[2]];
            let spot = phys.player.as_ref().and_then(|c| phys.world.character_spot(c, beside).ok());
            place_dismounted_player(phys, player, spot.unwrap_or(beside));
        }
        match (pose, self.ride.as_deref_mut()) {
            (Some((pose, root)), Some(ride)) => ride.throw_rider(RideCrash {
                pose,
                root,
                pivot: pose.rider.to_array(),
                angvel: spin,
                chassis: vehicle,
                push_dir: way_clear(out),
                throw_dir: Vec2::new(velocity[0], velocity[1]).try_normalize().unwrap_or(Vec2::from(out)).to_array(),
            }),
            _ => self.mark(PLAYER_REF, vehicle, out, spin),
        }
    }

    /// Solo and on the host.
    fn throw(&mut self, bridge: &Phase2dBridge, throw: Throw) {
        let Throw { token, actor, spin, .. } = throw;
        let peer = self.state.peer_of(actor);
        let lane = self.phys.as_deref_mut().and_then(|p| bridge.open_throw_lane_in(&throw, p, self.staged.as_deref_mut()));
        let seated = (actor == PLAYER_REF).then(|| self.seated(bridge)).flatten();
        let lane = lane.filter(|l| peer.is_some() || self.knock_down(actor, l.velocity));
        let vehicle_id = crate::vehicle_lights::car_id(bridge.seat_net(token));
        if let Some(seat) = self.state.seat_in(vehicle_id, actor).filter(|_| lane.is_some()) {
            self.state.motion.flung.insert((vehicle_id, seat), 0.0);
        }
        if let (Some(_), Some(lane)) = (peer, &lane) {
            self.state.thrown_stand_ins.insert(actor, ThrownStandIn::new(lane.velocity));
        }
        if let Some(peer) = peer {
            // Their own game falls, or puts them beside the vehicle.
            bridge.engine_dismount_actor(token, actor);
            self.state.seats.retain(|&(vid, _), occ| vid != vehicle_id || *occ != VehicleOccupant::Player(peer));
        }
        let Some(lane) = lane else {
            info!("vehicle seat: {actor:08X} cannot be thrown now, leaves the usual way");
            if peer.is_none() {
                bridge.leave_seat(token, actor);
            }
            return;
        };
        let out = [lane.out[0], lane.out[1]];
        info!("vehicle seat: {actor:08X} thrown out at ({:.0}, {:.0}, {:.0}) units/s", lane.velocity[0], lane.velocity[1], lane.velocity[2]);
        if peer.is_none() {
            bridge.engine_dismount_actor(token, actor);
        }
        if actor == PLAYER_REF {
            self.player_falls(seated, Some(lane.vehicle), out, (lane.velocity, spin), None);
        } else {
            if self.state.companions.contains_key(&actor) {
                // Whoever drives on without them is followed on foot.
                self.state.ejected.insert(actor, vehicle_id);
                self.no_way_out_owed(actor);
            }
            self.mark(actor, Some(lane.vehicle), out, spin);
        }
        if let Some(t) = self.tables.as_deref_mut().filter(|t| t.on && t.host) {
            if peer.is_some() {
                t.replica_shoves.insert(actor, (lane.velocity, 2.0));
            }
            let peer = peer.unwrap_or(if actor == PLAYER_REF { 0 } else { NO_PEER });
            let msg = SeatWireMsg::Throw { vehicle_id, peer, actor, velocity: lane.velocity, spin, out };
            t.own_throw_told |= actor == PLAYER_REF;
            t.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
        }
    }

    /// Solo and on the host: another player whose bike this game moves came off it, or somebody
    /// behind the driver, a companion too.
    fn guest_off(&mut self, bridge: &Phase2dBridge, thrown: ThrownGuest) {
        let ThrownGuest { root, actor, velocity, spin, out } = thrown;
        let own = actor == PLAYER_REF;
        if own && !self.ride.as_deref().is_some_and(|r| r.host_pillion_thrown(root)) {
            return;
        }
        let peer = if own { Some(0) } else { self.state.peer_of(actor) };
        let key = self.tokens.get(root).ok().and_then(|t| bridge.bound_ride_key(t.0));
        let seat = peer.map_or(VehicleOccupant::Npc(actor), VehicleOccupant::Player);
        let vehicle_id = key.map(|key| mount_seat_id(&key))
            .or_else(|| self.state.seats.iter().find_map(|(&(vid, _), &occ)| (occ == seat).then_some(vid)));
        let Some(peer) = peer else {
            self.companion_off(vehicle_id, thrown);
            return;
        };
        // Not knocked down, they step off as from a bike that stands.
        if own && (vehicle_id.is_none() || !self.knock_down(PLAYER_REF, velocity)) {
            if let Some(ride) = self.ride.as_deref_mut() {
                ride.leave_host_pillion(self.seat.as_deref_mut(), self.player.as_deref_mut(), self.phys.as_deref_mut(), Some(bridge));
            }
            self.state.seats.retain(|_, occ| *occ != seat);
            return;
        }
        let Some(vehicle_id) = vehicle_id else { return };
        self.state.seats.retain(|&(vid, _), occ| vid != vehicle_id || *occ != seat);
        if let Some(ride) = self.ride.as_deref_mut().filter(|r| !own && r.pillion(root) == Some(actor)) {
            ride.set_pillion(root, None);
        }
        info!("vehicle seat: {actor:08X} thrown off their bike at ({:.0}, {:.0}, {:.0}) units/s", velocity[0], velocity[1], velocity[2]);
        let chassis = self.ride.as_deref().and_then(|r| r.chassis_ref(root));
        if own {
            let pose = self.ride.as_deref_mut()
                .and_then(|r| r.fall_off_host_pillion(self.seat.as_deref_mut(), self.phys.as_deref_mut(), Some(bridge)));
            self.player_falls(pose.map(|pose| Seated { pose, root, age: 0.0 }), chassis, out, (velocity, spin), None);
        } else {
            self.state.thrown_stand_ins.insert(actor, ThrownStandIn::new(velocity));
            if chassis.is_some() {
                self.mark(actor, chassis, out, spin);
            }
        }
        if let Some(t) = self.tables.as_deref_mut().filter(|t| t.on && t.host) {
            if own {
                t.own_throw_told = true;
            } else {
                t.replica_shoves.insert(actor, (velocity, 2.0));
            }
            let msg = SeatWireMsg::Throw { vehicle_id, peer, actor, velocity, spin, out };
            t.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
        }
    }

    /// An NPC behind a driver who crashed.
    fn companion_off(&mut self, vehicle_id: Option<u32>, thrown: ThrownGuest) {
        let ThrownGuest { root, actor, velocity, spin, out } = thrown;
        if let Some(ride) = self.ride.as_deref_mut().filter(|r| r.pillion(root) == Some(actor)) {
            ride.set_pillion(root, None);
        }
        let seat = self.state.seats.iter()
            .find_map(|(&key, &occ)| (occ == VehicleOccupant::Npc(actor) && Some(key.0) == vehicle_id).then_some(key));
        if let Some(seat) = seat {
            self.state.seats.remove(&seat);
        }
        // One that cannot be knocked down gets off beside the bike, as from one whose driver left.
        if !self.knock_down(actor, velocity) {
            info!("vehicle seat: {actor:08X} cannot be thrown now, leaves the usual way");
            return;
        }
        self.no_way_out_owed(actor);
        if let Some(seat) = seat {
            self.state.motion.flung.insert(seat, 0.0);
        }
        info!("vehicle seat: {actor:08X} thrown off their bike at ({:.0}, {:.0}, {:.0}) units/s", velocity[0], velocity[1], velocity[2]);
        let chassis = self.ride.as_deref().and_then(|r| r.chassis_ref(root));
        self.mark(actor, chassis, out, spin);
        let Some(vehicle_id) = vehicle_id else { return };
        if let Some(t) = self.tables.as_deref_mut().filter(|t| t.on && t.host) {
            let msg = SeatWireMsg::Throw { vehicle_id, peer: NO_PEER, actor, velocity, spin, out };
            t.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
        }
    }

    /// On a guest, what the host threw.
    fn hear(&mut self, bridge: &Phase2dBridge, heard: Heard, from: LiveVehicleRef, vehicle: Option<u32>) {
        let Heard { vehicle_id, actor, velocity, spin, out, seat, .. } = heard;
        if let Some(seat) = seat {
            self.state.motion.flung.insert((vehicle_id, seat), 0.0);
        }
        if actor != PLAYER_REF {
            if let Some(t) = self.tables.as_deref_mut() {
                t.replica_shoves.insert(actor, (velocity, 2.0));
            }
            self.mark(actor, vehicle, out, spin);
            return;
        }
        // Not knocked down, the emptied seat puts them beside the vehicle.
        if !self.knock_down(PLAYER_REF, velocity) {
            return;
        }
        if let Some(t) = self.tables.as_deref_mut() {
            t.own_throw_told = true;
        }
        let seated = match from {
            LiveVehicleRef::Car(token) => {
                bridge.engine_dismount_actor(token, PLAYER_REF);
                self.state.seated.take().filter(|s| {
                    self.drawn.as_deref().and_then(|d| d.get_rendered(token)).is_some_and(|v| v.root == s.root)
                })
            }
            LiveVehicleRef::Bike(root) => self.ride.as_deref_mut().and_then(|ride| {
                let pose = ride.pose().filter(|_| ride.local_pillion_root() == Some(root));
                ride.set_local_pillion(None, None);
                Some(Seated { pose: pose?, root, age: 0.0 })
            }),
        };
        self.state.guest_local_seat = None;
        self.state.thrown_out = Some((vehicle_id, TABLE_LATE));
        self.player_falls(seated, vehicle, out, (velocity, spin), heard.departed.map(|(_, feet)| feet));
    }
}

/// Before `player_knockdown::watch`.
pub fn throw_people(mut w: ThrowWorld) {
    let dt = w.time.delta_secs().clamp(0.0, 0.1);
    w.ragdolls.thrown.retain(|_, t| {
        t.left -= dt;
        t.left > 0.0
    });
    w.state.thrown_out = w.state.thrown_out.map(|(v, left)| (v, left - dt)).filter(|t| t.1 > 0.0);
    let guest = w.state.coop_connected && !w.state.coop_is_host;
    let here = w.location.as_deref().map_or(0, |l| l.interior.unwrap_or(l.world));
    if !guest || here != w.state.attachment_space {
        w.state.clear_throws();
    }
    let bridge = w.bridge.as_ref().map(Res::clone);
    let ready = w.state.ready_throws(w.time.delta_secs(), |from| {
        let bridge = bridge.as_deref()?;
        match from {
            LiveVehicleRef::Car(token) => bridge.vehicle_phys_id(token),
            LiveVehicleRef::Bike(root) => w.ride.as_deref()?.chassis_ref(root),
        }
    });
    let Some(bridge) = bridge else { return };
    if guest {
        let last = w.state.seated.map(|s| Seated { age: s.age + dt, ..s }).filter(|s| s.age < POSE_KEEPS);
        w.state.seated = if ready.iter().any(|(h, _, _)| h.departed.is_some()) {
            last
        } else {
            w.seated(&bridge).or(last)
        };
    }
    if w.ride.as_deref().is_some_and(RideToggle::has_thrown_guests) {
        let off = w.ride.as_deref_mut().map(RideToggle::take_thrown_guests);
        for thrown in off.into_iter().flatten() {
            w.guest_off(&bridge, thrown);
        }
    }
    for throw in bridge.take_throws() {
        if !guest {
            w.throw(&bridge, throw);
        } else if let Some(t) = w.tables.as_deref_mut() {
            let msg = SeatWireMsg::Throw {
                vehicle_id: crate::vehicle_lights::car_id(bridge.seat_net(throw.token)),
                peer: NO_PEER,
                actor: PLAYER_REF,
                velocity: throw.velocity,
                spin: throw.spin,
                out: [0.0; 2],
            };
            t.send(0, game::VEHICLE_SEATS, msg.encode());
        }
    }
    for (heard, from, vehicle) in ready {
        w.hear(&bridge, heard, from, vehicle);
    }
}

/// Those thrown off a ride whose falls this game does not decide: another player's body falls in
/// their own game, and on a guest everybody but the player in the host's.
fn falls_elsewhere(actor: u32, guest: bool, peers: &HashMap<u8, u32>) -> bool {
    let puppets = nvf_play::coop_downed::PUPPET_BASE;
    actor != PLAYER_REF
        && (guest
            || (puppets..puppets + nvf_play::coop_downed::PUPPET_COUNT).contains(&actor)
            || peers.values().any(|&r| r == actor))
}

/// The bodies thrown off a ride fall from where they came off, and pay for that (`nvf_play::falls`).
pub fn thrown_falls(
    time: Res<Time>,
    mut ragdolls: ResMut<crate::ragdoll::Ragdolls>,
    state: Res<VehiclePassengersState>,
    (phys, script): (Option<Res<PhysState>>, Option<Res<ScriptState>>),
    falls: Option<ResMut<Falls>>,
    mut fell: MessageWriter<Fell>,
) {
    let (Some(phys), Some(mut falls)) = (phys, falls) else { return };
    ragdolls.off_ride.extend(falls.lying_now(time.delta_secs(), |actor| phys.world.has_ragdoll(actor)));
    if ragdolls.off_ride.is_empty() {
        return;
    }
    let guest = state.coop_connected && !state.coop_is_host;
    ragdolls.off_ride.retain(|&actor| {
        let id = FormId(actor);
        let dead = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(id));
        let body = phys.world.ragdoll_mass_center(actor).filter(|_| !dead && !falls_elsewhere(actor, guest, &state.peer_refs));
        let Some((at, velocity, _)) = body else {
            falls.body_gone(id);
            return false;
        };
        if phys.world.water_surface_at(at[0], at[1]).is_some_and(|w| at[2] < w) {
            // Water breaks the fall; out of it again, the next starts there.
            falls.body_gone(id);
        }
        if let Some(height) = falls.body(id, at[2], velocity[2], phys.world.params.gravity) {
            info!("vehicle seat: {actor:08X}, thrown off, comes down {height:.0} units further");
            fell.write(Fell { actor: id, height, air_time: 0.0, feet: at });
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_throw_before_the_crossing_cancels_only_the_local_riders_trip() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        guest.put_in_seat((7, 1), VehicleOccupant::Player(3));
        guest.queue_throw(SeatWireMsg::Throw {
            vehicle_id: 7, peer: 3, actor: 99, velocity: [500., 0., 50.], spin: [0.; 3], out: [1., 0.],
        });
        for id in [7, 8] {
            guest.remember_placement(id, 2, [0.; 3], Quat::IDENTITY.to_array());
        }
        assert!(!guest.placed.contains_key(&7));
        assert!(guest.placed.contains_key(&8));
        assert_eq!(guest.heard_throws.len(), 1);
    }

    #[test]
    fn a_throw_then_a_gate_before_the_first_body_falls_once_at_the_source() {
        use bevy::ecs::system::RunSystemOnce;
        use nvf_play::codemod_p2a::fnv_codemod::{
            modifiers::{InstanceGeneration, OwnerScope, SessionEpoch, TierKind},
            phase2d::{DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, SeatSpec, VehicleSpec},
        };
        fn receive(mut state: ResMut<VehiclePassengersState>, mut world: PassengerWorldParams,
            mut transforms: Query<&mut Transform>, parents: Query<&ChildOf>) {
            let mut cars = collect_live_vehicles(&world, &transforms, &parents);
            handle_guest_coop_sync(&mut state, &mut world, (&mut transforms, &parents), &mut cars, 0.01);
        }
        let bridge = Phase2dBridge::new();
        let owner = OwnerScope::new(SessionEpoch(1), "test", InstanceGeneration(1), TierKind::Gameplay);
        let command = |command| Phase2dAction::Command { owner: owner.clone(), command };
        let token = HandleToken::new(7).unwrap();
        let rot = Quat::IDENTITY.to_array();
        let feet = [100., 200., 50.];
        bridge.apply_actions(&[
            command(Phase2dCommand::DefineVehicle { spec: VehicleSpec {
                vehicle_key: "car".into(), name: "Car".into(), asset: "procedural:box".into(),
                drive_kind: DriveKind::Wheeled, mass: 900., half_extents: [20.; 3],
                com_offset: [0.; 3], wheels: vec![], trunk_capacity: None, tuning: None,
                seats: vec![SeatSpec {
                    role: SeatRole::Driver, local_pos: [0.; 3], exit_offset: [-90., 0., 0.],
                }],
            }}),
            command(Phase2dCommand::SpawnVehicle { token, vehicle_key: "car".into(), pos: feet, rot }),
        ]);
        let record = bridge.coop_host_vehicles().remove(0).0;
        bridge.set_coop_guest_mode(true);
        bridge.coop_apply_host_vehicle(&record);
        bridge.sync_remote_seats(token, &[Some(PLAYER_REF)]);
        let vehicle_id = crate::vehicle_lights::car_id(record.net);
        assert_eq!(bridge.vehicle_phys_id(token), None);
        let velocity = [500., 0., 50.];
        let mut tables = Tables::default();
        for msg in [
            SeatWireMsg::Throw { vehicle_id, peer: 3, actor: 99, velocity, spin: [0., 1., 0.], out: [1., 0.] },
            SeatWireMsg::DoorPlaced { vehicle_id, world: 2, pos: [8000., 0., 0.], rot },
        ] {
            tables.actions_in.push((0, game::EVERYONE, game::VEHICLE_SEATS, msg.encode()));
        }
        let mut state = VehiclePassengersState::default();
        state.set_coop_role::<true>(true, false, 3);
        state.put_in_seat((vehicle_id, 0), VehicleOccupant::Player(3));
        state.guest_apply_host_seats(&[]);
        let mut world = World::new();
        world.insert_resource(bridge.clone());
        world.insert_resource(state);
        world.insert_resource(tables);
        world.insert_resource(ScriptState::over_plugins(&[]));
        world.insert_resource(Player { feet, heading: 0., pitch: 0., eye_height: 60.,
            body_eye: None, body_view: None, placed: None });
        world.init_resource::<Time>();
        world.init_resource::<PhysState>();
        world.init_resource::<PlayerSeat>();
        world.init_resource::<CodemodVehiclesRenderState>();
        world.init_resource::<crate::ragdoll::Ragdolls>();
        world.run_system_once(receive).unwrap();
        assert!(Phase2dBridge::vehicle_step_for_test(&mut world).is_none());
        assert!(bridge.vehicles_snapshot().is_empty());
        assert_eq!(bridge.vehicle_phys_id(token), None);
        world.run_system_once(throw_people).unwrap();
        assert_eq!(world.resource::<Player>().feet, [230., 200., 50.]);
        assert!(world.resource::<VehiclePassengersState>().placed.is_empty());
        let fall = world.resource_mut::<crate::ragdoll::Ragdolls>().thrown.remove(&PLAYER_REF).unwrap();
        assert_eq!((fall.vehicle, fall.spin), (None, [0., 1., 0.]));
        let shove = |w: &mut World| w.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.take_shove(FormId::PLAYER_REF);
        assert_eq!(shove(&mut world), Some(velocity));
        world.run_system_once(throw_people).unwrap();
        assert_eq!(shove(&mut world), None);
        assert!(world.resource::<crate::ragdoll::Ragdolls>().thrown.is_empty());
    }

    #[test]
    fn repeated_host_seats_during_boarding_keep_a_queued_throw_until_a_real_reseat() {
        let mut host = VehiclePassengersState::default();
        host.set_coop_role::<true>(true, true, 0);
        host.put_in_seat((7, 1), VehicleOccupant::Npc(77));
        let wire = host.wire_seat_entries();
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        // A known marker makes this a genuine off-seat sample during approach.
        guest.seat_marks.insert((7, 1), [200., 0., 0.]);
        let behind = |_| Some(NpcSeen { drawn_at: 0.8, states: vec![(0.9, [0.; 3])], down: false });
        guest.guest_show_host_seats(&wire, 1.0, behind);
        assert!(guest.seats.is_empty());
        guest.queue_throw(SeatWireMsg::Throw {
            vehicle_id: 7, peer: NO_PEER, actor: 77, velocity: [500., 0., 50.], spin: [0.; 3], out: [1., 0.],
        });
        guest.guest_show_host_seats(&wire, 1.01, behind);
        assert_eq!(guest.heard_throws.len(), 1);
        assert_eq!(guest.heard_throws[0].seat, Some(1));
        guest.guest_show_host_seats(&[], 1.02, behind);
        assert_eq!(guest.heard_throws.len(), 1);
        guest.guest_show_host_seats(&wire, 1.03, behind);
        assert!(guest.heard_throws.is_empty());
    }

    #[test]
    fn whoever_sat_behind_a_driver_who_crashed_comes_off_the_bike() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::authored_test_records::{group, record, sub, tes4, top, u32s};
        let cell = 0x803_u32;
        let npc = record(b"NPC_", 0, 0x801, &[
            sub(b"EDID", b"Rider\0".to_vec()),
            sub(b"DATA", [100_i32.to_le_bytes().as_slice(), &[5; 7]].concat()),
        ]);
        let placed = record(b"ACHR", 0, 0x802, &[sub(b"NAME", u32s(&[0x801])), sub(b"DATA", vec![0; 24])]);
        let cells = [
            record(b"CELL", 0, cell, &[sub(b"DATA", vec![1])]),
            group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &placed)),
        ].concat();
        let bytes = [tes4(), top(b"NPC_", &npc), top(b"CELL", &group([0; 4], 2, &group([0; 4], 3, &cells)))].concat();
        let plugin = fnv_esm::Plugin::parse(&bytes, "Rider.esm".into()).unwrap();
        for (actor, occupant) in [
            (42, VehicleOccupant::Player(2)), (77, VehicleOccupant::Npc(77)), (0x802, VehicleOccupant::Npc(0x802)),
        ] {
            let mut world = World::new();
            let root = world.spawn_empty().id();
            let mut state = VehiclePassengersState::default();
            state.set_coop_role::<true>(true, true, 0);
            state.set_peer_refs(HashMap::from([(2, 42)]));
            state.put_in_seat((7, 0), VehicleOccupant::Player(0));
            state.put_in_seat((7, 1), occupant);
            if let VehicleOccupant::Npc(id) = occupant {
                state.companions.insert(id, TrackedCompanion {
                    name: "Rider".into(), stage: CompanionStage::Seated { vehicle_id: 7, seat_index: 1 },
                });
            }
            let mut ride = RideToggle::default();
            ride.set_pillion(root, Some(actor));
            world.insert_resource(ride);
            world.insert_resource(state);
            world.init_resource::<Tables>();
            let mut tables = world.resource_mut::<Tables>();
            tables.on = true;
            tables.host = true;
            world.insert_resource(ScriptState::over_plugins(std::slice::from_ref(&plugin)));
            world.init_resource::<Time>();
            world.init_resource::<crate::ragdoll::Ragdolls>();
            let velocity = [900., 0., 200.];
            world.run_system_once(move |mut w: ThrowWorld| {
                let bridge = Phase2dBridge::new();
                w.guest_off(&bridge, ThrownGuest { root, actor, velocity, spin: [0.; 3], out: [0.4, 0.] });
            }).unwrap();
            assert_eq!(world.resource::<RideToggle>().pillion(root), None, "{actor}");
            let state = world.resource::<VehiclePassengersState>();
            assert_eq!(state.seats.keys().copied().collect::<Vec<_>>(), [(7, 0)], "{actor}: the driver's is the crash's own");
            if actor == 42 {
                assert!(state.thrown_stand_ins.contains_key(&42));
                let tables = world.resource::<Tables>();
                assert_eq!(tables.replica_shoves[&42].0, velocity);
                assert_eq!(tables.actions_out.len(), 1, "their own game falls");
            } else if actor == 0x802 {
                assert!(!state.companions.contains_key(&actor), "no second exit at the door");
                assert!(state.motion.flung.contains_key(&(7, 1)));
                assert!(world.resource::<crate::ragdoll::Ragdolls>().thrown.contains_key(&actor));
                assert_eq!(world.resource::<Tables>().actions_out.len(), 1);
                assert_eq!(world.resource_mut::<ScriptState>().rt.as_mut().unwrap().game.take_shove(FormId(actor)), Some(velocity));
            } else {
                assert!(state.companions.contains_key(&actor), "ordinary exit still owed");
                assert!(world.resource::<crate::ragdoll::Ragdolls>().thrown.is_empty());
                assert!(world.resource::<Tables>().actions_out.is_empty());
            }
        }
    }

    #[test]
    fn each_game_decides_the_falls_of_its_own_people() {
        let peers = HashMap::from([(2, 42)]);
        let puppet = nvf_play::coop_downed::PUPPET_BASE + 1;
        for (actor, guest, elsewhere) in [
            (PLAYER_REF, false, false),
            (PLAYER_REF, true, false),
            (77, false, false),
            (77, true, true),
            (42, false, true),
            (puppet, false, true),
        ] {
            assert_eq!(falls_elsewhere(actor, guest, &peers), elsewhere, "{actor:08X}, guest {guest}");
        }
    }

    #[test]
    fn a_throw_waits_for_the_live_vehicle_and_collider_once() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        let mut host = VehiclePassengersState::default();
        host.put_in_seat((7, 1), VehicleOccupant::Player(3));
        let seated = host.wire_seat_entries();
        guest.guest_apply_host_seats(&seated);
        let throw = SeatWireMsg::Throw {
            vehicle_id: 7, peer: 3, actor: 99, velocity: [500., 0., 50.], spin: [0., 1., 0.], out: [1., 0.],
        };
        guest.queue_throw(throw);
        guest.queue_throw(throw);
        guest.locate_throws(|_| None);
        assert!(guest.ready_throws(0.1, |_| Some(11)).is_empty());
        guest.guest_apply_host_seats(&[]);
        let car = |id| LiveVehicleRef::Car(HandleToken::new(id).unwrap());
        guest.locate_throws(|_| Some(car(1)));
        assert!(guest.ready_throws(0.1, |_| None).is_empty());
        guest.locate_throws(|id| (id == 7).then(|| car(2)));
        let ready = guest.ready_throws(0.1, |from| match from {
            LiveVehicleRef::Car(token) if token.get() == 2 => Some(22),
            _ => None,
        });
        assert_eq!(ready.len(), 1);
        let (heard, _, collider) = ready[0];
        assert_eq!((heard.actor, heard.seat, collider), (PLAYER_REF, Some(1), Some(22)));
        assert_eq!(heard.velocity, [500., 0., 50.]);
        guest.locate_throws(|_| Some(car(2)));
        assert!(guest.ready_throws(0.1, |_| Some(22)).is_empty());

        guest.queue_throw(throw);
        guest.guest_apply_host_seats(&seated);
        assert!(guest.heard_throws.is_empty(), "the same seat on a new ride");
        guest.queue_throw(throw);
        guest.locate_throws(|_| Some(LiveVehicleRef::Bike(Entity::PLACEHOLDER)));
        assert!(guest.ready_throws(WAIT_FOR_VEHICLE, |_| Some(33)).is_empty());
        assert!(guest.heard_throws.is_empty(), "expired");
    }

    #[test]
    fn a_body_thrown_off_a_bike_is_put_clear_mostly_upwards_and_out_of_a_car_sideways() {
        // What a bike's crash tells: the level part of half ahead and one up.
        let ahead = Vec3::new(-0.86, -0.51, 0.0).normalize();
        let way = (ahead * 0.5 + Vec3::Z).normalize();
        let told = Vec3::from(way_clear([way.x, way.y]));
        assert!(told.distance(way) < 1.0e-4, "{told}");
        assert_eq!(way_clear([-1.0, 0.0]), [-1.0, 0.0, 0.0]);
        assert_eq!(way_clear([0.0; 2]), [0.0, 0.0, 1.0]);
        assert_eq!(way_clear([1.0, 0.01])[2], 0.0, "no root of less than nothing");
    }

    #[test]
    fn a_thrown_stand_in_keeps_its_seated_pose_until_its_ragdoll_has_the_bones() {
        let dt = 1.0 / 60.0;
        let thrown = || ThrownStandIn::new([-600.0, 0.0, 60.0]);
        let mut t = thrown();
        let by = t.carried(None, dt).expect("its fall is not known yet");
        assert!(by.distance(Vec3::new(-10.0, 0.0, 1.0)) < 1.0e-3, "{by}");
        assert!(t.carried(Some((false, false)), dt).is_some(), "fallen, its ragdoll starts after this frame's pose");
        assert!(t.carried(Some((true, false)), dt).is_none());
        assert!(thrown().carried(Some((false, true)), dt).is_none(), "shown lying without one");
        let mut t = thrown();
        assert!((0..30).any(|_| t.carried(None, dt).is_none()), "one that never falls is let go");

        let mut state = VehiclePassengersState::default();
        state.thrown_stand_ins.insert(7, thrown());
        state.age_thrown_stand_ins(1.0);
        assert!(state.thrown_stand_ins.contains_key(&7), "still on its seat, it waits for the fall");
        state.age_thrown_stand_ins(1.0);
        assert!(state.thrown_stand_ins.is_empty(), "a later way off the seat is no fall");
    }

    #[test]
    fn a_guest_hears_of_another_players_throw_before_that_seat_is_emptied() {
        let mut guest = VehiclePassengersState::default();
        guest.set_coop_role::<true>(true, false, 3);
        guest.set_peer_refs(HashMap::from([(2, 42)]));
        let throw = |peer| SeatWireMsg::Throw {
            vehicle_id: 7, peer, actor: 99, velocity: [500., 0., 50.], spin: [0.; 3], out: [0.4, 0.],
        };
        guest.queue_throw(throw(3));
        assert!(guest.thrown_stand_ins.is_empty(), "the player's own body has no stand-in");
        guest.queue_throw(throw(2));
        assert_eq!(guest.thrown_stand_ins.keys().copied().collect::<Vec<_>>(), [42]);
    }

    #[test]
    fn a_kept_pose_goes_on_with_the_vehicle() {
        let pose = RidePose { rider: Vec3::X, grips: [Some(Vec3::Y), None], ..default() };
        let now = Seated { pose, root: Entity::PLACEHOLDER, age: 0.1 }.now(Vec3::new(0.0, 1000.0, 0.0));
        assert_eq!(now.rider, Vec3::new(1.0, 100.0, 0.0));
        assert_eq!(now.grips, [Some(Vec3::new(0.0, 101.0, 0.0)), None]);
    }
}
