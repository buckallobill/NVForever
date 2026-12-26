//! People thrown out of a moving vehicle (`vehicles.throw-actor`, `nvf_play::codemod_p2d::Throw`).
//!
//! The seat is freed and the knockdown started before `player_knockdown::watch` sees it, so the
//! body goes from its seated pose straight into the ragdoll, and the player's camera follows as it
//! does after a bike crash. A guest off the bike the host moves for them goes the same way.
//! In co-op the host throws; a guest asks for it with [`SeatWireMsg::Throw`]
//! and falls when the host says so. A throw that can no longer be done is an ordinary way out.

use super::*;
use nvf_play::codemod_p2d::Throw;
use nvf_play::codemod_ride::{RideCrash, RidePose, ThrownGuest};
use nvf_play::coop_vehicle_seats::NO_PEER;

/// Seconds a guest's seat table may still show the seat they were thrown from.
const TABLE_LATE: f32 = 1.0;
/// Seconds a thrown body may take to become a ragdoll.
const FALLS_WITHIN: f32 = 3.0;
/// Seconds a guest's last seated pose is still good for the fall.
const POSE_KEEPS: f32 = 0.5;
/// [design] How far beside the seat the player's own place goes, clear of the vehicle.
const BESIDE_SEAT: f32 = 130.0;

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
}

impl VehiclePassengersState {
    pub(super) fn queue_throw(&mut self, message: SeatWireMsg) {
        let SeatWireMsg::Throw { vehicle_id, peer, actor, velocity, spin, out } = message else { return };
        let (who, actor) = match peer {
            NO_PEER => (VehicleOccupant::Npc(actor), actor),
            id if id == self.local_peer_id => (VehicleOccupant::Player(id), PLAYER_REF),
            id => (VehicleOccupant::Player(id), nvf_play::coop_downed::PUPPET_BASE + u32::from(id)),
        };
        let current = self.seats.iter().find_map(|(&key, &occ)| (occ == who).then_some(key));
        if current.is_some_and(|(id, _)| id != vehicle_id)
            || (actor == PLAYER_REF && self.travelled_out.is_some())
            || self.heard_throws.len() >= 32
            || self.heard_throws.iter().any(|h| h.vehicle_id == vehicle_id && h.actor == actor)
        {
            return;
        }
        self.heard_throws.push(Heard {
            vehicle_id, who, actor, velocity, spin, out, seat: current.map(|(_, seat)| seat),
            left: WAIT_FOR_VEHICLE, from: None,
        });
    }

    /// An empty seat can arrive before the throw. Any new assignment ends the old
    /// ride, including a return to the same seat after an empty snapshot.
    pub(super) fn discard_reseated_throws(&mut self, next: &BTreeMap<(u32, usize), VehicleOccupant>) {
        self.heard_throws.retain(|h| {
            !next.iter().any(|(key, who)| *who == h.who && self.seats.get(key) != Some(who))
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

    pub(super) fn locate_throws(&mut self, find: impl Fn(u32) -> Option<LiveVehicleRef>) {
        for h in &mut self.heard_throws {
            h.from = find(h.vehicle_id);
        }
    }

    fn ready_throws(
        &mut self, dt: f32, collider: impl Fn(LiveVehicleRef) -> Option<u32>,
    ) -> Vec<(Heard, LiveVehicleRef, u32)> {
        let mut ready = Vec::new();
        self.heard_throws.retain_mut(|h| {
            h.left -= dt;
            if h.left <= 0.0 {
                return false;
            }
            let Some(from) = h.from.take() else { return true };
            let Some(vehicle) = collider(from) else { return true };
            ready.push((*h, from, vehicle));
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
    player: Option<ResMut<'w, Player>>,
    seat: Option<ResMut<'w, PlayerSeat>>,
    script: Option<ResMut<'w, ScriptState>>,
    ride: Option<ResMut<'w, RideToggle>>,
    tables: Option<ResMut<'w, Tables>>,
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
    fn mark(&mut self, actor: u32, vehicle: u32, out: [f32; 2], spin: [f32; 3]) {
        self.ragdolls.thrown.insert(
            actor,
            crate::ragdoll::Thrown { vehicle, out: [out[0], out[1], 0.0], spin, left: FALLS_WITHIN },
        );
    }

    /// The player, knocked down already, leaves the seat for the ragdoll.
    fn player_falls(&mut self, seated: Option<Seated>, vehicle: u32, out: [f32; 2], (velocity, spin): ([f32; 3], [f32; 3])) {
        if let Some(seat) = self.seat.as_deref_mut() {
            seat.hold = None;
            seat.seated = false;
            seat.leave = false;
            seat.look = [0.0; 2];
        }
        let pose = seated.map(|s| (s.now(Vec3::from(velocity)), s.root));
        if let (Some(phys), Some(player)) = (self.phys.as_deref_mut(), self.player.as_deref_mut()) {
            player.body_eye = None;
            let from = pose.map_or(player.feet, |(p, _)| p.rider.to_array());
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
                chassis: Some(vehicle),
                push_dir: [out[0], out[1], 0.0],
                throw_dir: Vec2::new(velocity[0], velocity[1]).try_normalize().unwrap_or(Vec2::from(out)).to_array(),
            }),
            _ => self.mark(PLAYER_REF, vehicle, out, spin),
        }
    }

    /// Solo and on the host.
    fn throw(&mut self, bridge: &Phase2dBridge, throw: Throw) {
        let Throw { token, actor, spin, .. } = throw;
        let peer = self.state.peer_of(actor);
        let lane = self.phys.as_deref_mut().and_then(|p| bridge.open_throw_lane(&throw, p));
        let seated = (actor == PLAYER_REF).then(|| self.seated(bridge)).flatten();
        let lane = lane.filter(|l| peer.is_some() || self.knock_down(actor, l.velocity));
        let vehicle_id = crate::vehicle_lights::car_id(bridge.seat_net(token));
        if let Some(seat) = self.state.seat_in(vehicle_id, actor).filter(|_| lane.is_some()) {
            self.state.motion.flung.insert((vehicle_id, seat), 0.0);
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
            self.player_falls(seated, lane.vehicle, out, (lane.velocity, spin));
        } else {
            self.mark(actor, lane.vehicle, out, spin);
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

    /// On the host: a player whose bike it moves came off it.
    fn guest_off(&mut self, bridge: &Phase2dBridge, thrown: ThrownGuest) {
        let ThrownGuest { root, actor, velocity, spin, out } = thrown;
        let Some(peer) = self.state.peer_of(actor) else { return };
        let key = self.tokens.get(root).ok().and_then(|t| bridge.bound_ride_key(t.0));
        let seat = VehicleOccupant::Player(peer);
        let vehicle_id = key.map(|key| mount_seat_id(&key))
            .or_else(|| self.state.seats.iter().find_map(|(&(vid, sidx), &occ)| (sidx == 0 && occ == seat).then_some(vid)));
        let Some(vehicle_id) = vehicle_id else { return };
        self.state.seats.retain(|&(vid, _), occ| vid != vehicle_id || *occ != seat);
        info!("vehicle seat: {actor:08X} thrown off their bike at ({:.0}, {:.0}, {:.0}) units/s", velocity[0], velocity[1], velocity[2]);
        if let Some(chassis) = self.ride.as_deref().and_then(|r| r.chassis_ref(root)) {
            self.mark(actor, chassis, out, spin);
        }
        if let Some(t) = self.tables.as_deref_mut().filter(|t| t.on && t.host) {
            t.replica_shoves.insert(actor, (velocity, 2.0));
            let msg = SeatWireMsg::Throw { vehicle_id, peer, actor, velocity, spin, out };
            t.send(game::EVERYONE, game::VEHICLE_SEATS, msg.encode());
        }
    }

    /// On a guest, what the host threw.
    fn hear(&mut self, bridge: &Phase2dBridge, heard: Heard, from: LiveVehicleRef, vehicle: u32) {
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
        self.player_falls(seated, vehicle, out, (velocity, spin));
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
        w.state.seated = w.seated(&bridge).or(last);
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
        assert_eq!((heard.actor, heard.seat, collider), (PLAYER_REF, Some(1), 22));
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
    fn a_kept_pose_goes_on_with_the_vehicle() {
        let pose = RidePose { rider: Vec3::X, grips: [Some(Vec3::Y), None], ..default() };
        let now = Seated { pose, root: Entity::PLACEHOLDER, age: 0.1 }.now(Vec3::new(0.0, 1000.0, 0.0));
        assert_eq!(now.rider, Vec3::new(1.0, 100.0, 0.0));
        assert_eq!(now.grips, [Some(Vec3::new(0.0, 101.0, 0.0)), None]);
    }
}
