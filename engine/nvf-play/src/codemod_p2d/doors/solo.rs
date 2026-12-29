//! At most one negotiated trip, like the existing pending/outgoing gate slots.
//! Only the host chooses a solver and coordinates. A confirmation names one
//! exact script result, never a car pose or a guest-supplied landing.
use super::*;
use crate::phys::{cells::{wanted, PhysCell}, LoadCtx, StagedPhys};

struct Exit {
    marker: GateMove,
    landed: GateMove,
    world: u32,
    owner: Instance,
    rot: [f32; 4],
}

pub(crate) struct Reservation {
    pub(super) seat: GateSeat,
    pub(super) driver: GateDriver,
    source: Instance,
    exits: Vec<Exit>,
    key: Option<FormId>,
    remaining: f32,
}

impl State {
    pub(in crate::codemod_p2d) fn has_reservation(&self) -> bool { self.solo.is_some() }

    pub(in crate::codemod_p2d) fn solo_reserved(&self, token: HandleToken) -> bool {
        self.solo.as_ref().is_some_and(|r| r.seat.token == token)
    }

    pub(in crate::codemod_p2d) fn cancel_solo(&mut self) {
        self.solo = None;
        self.guest_gate = false;
    }

    pub(in crate::codemod_p2d) fn pin_landings(
        &self, main: &mut PhysState, mut stage: Option<&mut StagedPhys>, play: &crate::PlayWorld,
    ) {
        let Some(r) = &self.solo else { return };
        for e in &r.exits {
            if main.pin_car(stage.as_deref_mut(), play, e.world, e.landed.pos) == Some(main.instance) {
                main.car_arrivals.push(e.landed.pos);
            }
        }
    }
}

// A retained solver can already contain streamed cells and dynamic bodies.
// load() skips present cells and cancels duplicate loader requests.
fn ground(p: &mut PhysState, ctx: &LoadCtx, point: [f32; 3]) -> bool {
    let PhysCell::Exterior(x, y) = p.cell_at(point) else { return false };
    for (x, y) in wanted((x, y)) { p.load(ctx, PhysCell::Exterior(x, y)); }
    p.ready_around(point)
}

impl Phase2dBridge {
    pub(crate) fn guest_gate_wait(&self, waiting: bool) {
        self.lock().doors.guest_gate = waiting;
    }

    pub(crate) fn expire_solo(&self, dt: f32, peers: &[u8], resets: &std::collections::BTreeSet<u8>) -> Option<(u8, u32)> {
        let mut st = self.lock();
        let r = st.doors.solo.as_mut()?;
        r.remaining -= dt;
        let (peer, seq, seat, remaining) = (r.driver.peer, r.driver.seq, r.seat, r.remaining);
        if remaining > 0. && peers.contains(&peer) && !resets.contains(&peer)
            && st.vehicles.get(&seat.token).is_some_and(|v| driver_seat(v, seat.actor) == Some(seat.driver)
                && !v.seats.contains(&Some(PLAYER_REF)) && v.remote_riders.get(&peer) == Some(&seat.actor)) {
            return None;
        }
        st.doors.solo = None;
        Some((peer, seq))
    }

    pub(crate) fn take_solo(&self, peer: u8, seq: u32) -> Option<Reservation> {
        let mut st = self.lock();
        let r = st.doors.solo.as_ref()?;
        if (r.driver.peer, r.driver.seq) != (peer, seq) { return None }
        st.doors.solo.take()
    }

    pub(super) fn reserve_solo(
        &self, sim: &SimState, env: &mut GateWorld<'_>, driver: GateDriver, seat: GateSeat,
        trip: Trip, routes: Vec<GateMove>,
    ) -> Result<(GateSeat, PreparedGate), GateNotice> {
        use GateNotice::{Foot, Retry, Room};
        let ctx = LoadCtx { d: env.play, sim, data: Some(env.data.ok_or(Retry)?) };
        let source = self.lock().vehicles.get(&seat.token).and_then(|v| v.body).ok_or(Retry)?;
        if routes.is_empty() { return Err(Foot) }
        let mut exits = Vec::new();
        for marker in routes {
            use crate::activate::outcome::{destination, Destination};
            if !marker.pos.iter().chain(&marker.rot).all(|x| x.is_finite()) { return Err(Foot) }
            let Destination::Exterior { world } = destination(env.play.index, Some(marker.cell)) else { return Err(Foot) };
            if sim.refs.world_of(marker.cell) != Some(FormId(world)) { return Err(Foot) }
            let owner = env.phys.pin_car(env.stage.as_deref_mut(), env.play, world, marker.pos).ok_or(Retry)?;
            let p = env.phys.owner_mut(env.stage.as_deref_mut(), owner).ok_or(Retry)?;
            if !ground(p, &ctx, marker.pos) { return Err(Room) }
            let mut probe = trip.clone();
            probe.travel = gate_travel(Some(world), marker);
            probe.event.to_cell = marker.cell.0;
            probe.event.to_worldspace = world;
            let (pos, rot) = placement(p, &probe, None).ok_or(Room)?;
            if !ground(p, &ctx, pos) || placement(p, &probe, None) != Some((pos, rot)) { return Err(Room) }
            let cell = sim.refs.exterior_cell_at(marker.cell, pos).unwrap_or(marker.cell);
            exits.push(Exit { marker, landed: GateMove { cell, pos, ..marker }, world, owner, rot });
        }
        let key = sim.world.lock_of(FormId(seat.door)).filter(|l| l.locked).and_then(|l| l.key);
        let mut st = self.lock();
        if st.doors.solo.is_some() || st.doors.pending.is_some() { return Err(Retry) }
        st.doors.solo = Some(Reservation { seat, driver, source, exits, key, remaining: 30. });
        info!("solo gate {:08X} peer {} seq {} reserved", seat.door, driver.peer, driver.seq);
        Ok((seat, PreparedGate { trip, host: HostAtGate::Away, routes: Vec::new() }))
    }

    pub(crate) fn finish_solo(
        &self, rt: &mut crate::script::Runtime, sim: &mut SimState, env: &mut GateWorld<'_>,
        r: Reservation, actual: GateMove, spot: (u32, [f32; 3]),
    ) -> Result<(), GateNotice> {
        use GateNotice::{Retry, Room};
        let who = GateDriver { feet: spot.1, ..r.driver };
        if !env.solo || rt.game.loading || spot.0 != who.origin { return Err(Retry) }
        let door = FormId(who.door);
        if sim.world.lock_of(door).is_some_and(|l| l.locked && (l.key.is_none() || l.key != r.key)) {
            return Err(GateNotice::Locked);
        }
        let e = r.exits.into_iter().find(|e| e.marker == actual).ok_or(Retry)?;
        let valid = crate::script::with_world(rt, sim, |rt| {
            let g = &mut rt.game;
            g.present(door) && !g.culled(door) && !g.activation_refused(door)
                && !g.parent_activate_only(door) && !g.player_interaction_disabled(door)
                && g.mounted_routes(door).is_some_and(|routes| routes.contains(&actual))
        });
        if !valid { return Err(Retry) }
        let (seat, mut trip, host) = self.bind_gate(sim, env.phys, who, true, true)?;
        if seat != r.seat || host != HostAtGate::Away { return Err(Retry) }
        trip.travel = gate_travel(Some(e.world), e.marker);
        trip.event.to_cell = e.landed.cell.0;
        trip.event.to_worldspace = e.world;
        let pos = e.landed.pos;
        let rot = e.rot;
        let p = env.phys.owner_mut(env.stage.as_deref_mut(), e.owner).ok_or(Retry)?;
        if !p.ready_around(pos) || placement(p, &trip, None) != Some((pos, rot)) { return Err(Room) }
        {
            let mut st = self.lock();
            let m = super::super::worlds::Move { from: r.source, to: e.world, pos, rot };
            if st.doors.outgoing.is_some() || !st.commit_car_move(env.phys, env.stage.as_deref_mut(), seat.token, m, e.owner) {
                return Err(Room);
            }
            trip.event.phase = "gate-host";
            st.doors.pending = Some(trip.clone());
        }
        notify_runtime(rt, sim, &trip, "start");
        trip.event.pos = pos;
        trip.event.rot = rot;
        for (&actor, &a) in &trip.mount.riders {
            let feet = a.world(pos, rot);
            if actor == who.actor { trip.event.seat_pos = feet; }
            if let Ok(record) = sim.world.get(FormId(actor)) {
                record.cell = Some(e.landed.cell);
                record.pos = feet;
            }
        }
        self.lock().doors.begin_placement(&trip.mount, false);
        notify_runtime(rt, sim, &trip, "placed");
        {
            let mut st = self.lock();
            st.doors.landing = false;
            st.doors.replicate(&trip.mount, who.door, e.world, pos, rot);
        }
        notify_runtime(rt, sim, &trip, "done");
        self.lock().doors.pending = None;
        info!("solo gate {:08X} peer {} seq {} committed in {:08X}", who.door, who.peer, who.seq, e.world);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solo_gate_release_is_bound_to_peer_sequence_and_driver() {
        let b = Phase2dBridge::car_for_test(44);
        let t = HandleToken::new(1).unwrap();
        b.engine_mount_actor(t, 0, 99).unwrap();
        b.bind_remote_rider(t, 1, 99);
        let seat = GateSeat { token: t, actor: 99, ..GateSeat::for_test() };
        let driver = GateDriver { peer: 1, actor: 99, origin: 1, feet: [0.; 3], door: 42, ride: 7, seq: 5 };
        let source = PhysState::default().instance;
        let hold = || {
            b.lock().doors.solo = Some(Reservation { seat, driver, source, exits: vec![], key: None, remaining: 1. });
        };
        hold();
        assert!(b.remote_car_crossing());
        assert!(b.take_solo(2, 5).is_none());
        assert!(b.take_solo(1, 4).is_none());
        assert!(b.take_solo(1, 5).is_some());
        assert!(b.take_solo(1, 5).is_none());
        hold();
        assert_eq!(b.expire_solo(0.1, &[1], &default()), None);
        assert_eq!(b.expire_solo(1., &[1], &default()), Some((1, 5)));
        hold();
        b.release_guest_rider(1, [99, 100]);
        assert!(!b.remote_car_crossing());
        assert_eq!(b.lock().vehicles[&t].seats[1], Some(44));
    }
}
