//! At most one negotiated trip, like the existing pending/outgoing gate slots.
//! Only the host chooses a solver and coordinates. A confirmation names one
//! exact script result, never a car pose or a guest-supplied landing.
use super::*;
use crate::phys::StagedPhys;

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
    granted: bool,
}

impl State {
    pub(in crate::codemod_p2d) fn has_reservation(&self) -> bool {
        self.solo.is_some() || !self.warming.is_empty()
    }

    pub(in crate::codemod_p2d) fn solo_reserved(&self, token: HandleToken) -> bool {
        self.solo.as_ref().is_some_and(|r| r.seat.token == token)
    }

    pub(in crate::codemod_p2d) fn cancel_solo(&mut self) {
        self.solo = None;
        self.warming.clear();
        self.guest_gate = false;
    }

    pub(in crate::codemod_p2d) fn pin_landings(
        &mut self,
        main: &mut PhysState,
        mut stage: Option<&mut StagedPhys>,
        play: &crate::PlayWorld,
    ) {
        for (world, point) in self.warming.drain(..) {
            if main.pin_car(stage.as_deref_mut(), play, world, point) == Some(main.instance) {
                main.car_arrivals.push(point);
            }
        }
        let Some(r) = &self.solo else { return };
        for e in &r.exits {
            for point in [e.marker.pos, e.landed.pos] {
                if main.pin_car(stage.as_deref_mut(), play, e.world, point) == Some(main.instance) {
                    main.car_arrivals.push(point);
                }
            }
        }
    }
}

impl Phase2dState {
    fn solo_current(&self, seat: GateSeat, peer: u8, trip: &Trip) -> bool {
        self.doors.frozen(seat.token)
            && self.vehicles.get(&seat.token).is_some_and(|v| {
                driver_seat(v, seat.actor) == Some(seat.driver)
                    && v.remote_riders.get(&peer) == Some(&seat.actor)
            })
            && self.mount_for(seat.token, seat.actor).is_some_and(|m| {
                m.riders
                    .keys()
                    .filter(|&&id| id != PLAYER_REF)
                    .eq(trip.mount.riders.keys())
            })
    }
}

impl Phase2dBridge {
    pub(crate) fn guest_gate_wait(&self, waiting: bool) {
        self.lock().doors.guest_gate = waiting;
    }

    pub(crate) fn expire_solo(&self, dt: f32, peers: &[u8], resets: &std::collections::BTreeSet<u8>) -> Option<(u8, u32)> {
        let mut st = self.lock();
        let r = st.doors.solo.as_mut()?;
        // After the grant only a cancellation, lost driver or session reset
        // can release this slot. A prompt or a commit in transit has no clock.
        if !r.granted {
            r.remaining -= dt;
        }
        let (peer, seq, seat, remaining) = (r.driver.peer, r.driver.seq, r.seat, r.remaining);
        if remaining > 0. && peers.contains(&peer) && !resets.contains(&peer)
            && st.vehicles.get(&seat.token).is_some_and(|v| driver_seat(v, seat.actor) == Some(seat.driver)
                && !v.seats.contains(&Some(PLAYER_REF)) && v.remote_riders.get(&peer) == Some(&seat.actor)) {
            return None;
        }
        st.doors.solo = None;
        if peers.contains(&peer) && !resets.contains(&peer) {
            let why = if remaining <= 0. {
                "reservation timed out"
            } else {
                "driver or seat changed"
            };
            info!(
                "solo gate {:08X} guest {peer} seq {seq} refused: {why}",
                seat.door
            );
        }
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
    ) -> Result<(GateSeat, PreparedGate), GateFailure> {
        use GateNotice::{Foot, Retry};
        env.data.ok_or(Retry.because("missing solo game data"))?;
        let source = self
            .lock()
            .vehicles
            .get(&seat.token)
            .and_then(|v| v.body)
            .ok_or(Retry.because("missing solo car body"))?;
        if routes.is_empty() {
            return Err(Foot.because("no solo routes"));
        }
        let mut exits = Vec::new();
        for marker in routes {
            use crate::activate::outcome::{destination, Destination};
            if !marker.pos.iter().chain(&marker.rot).all(|x| x.is_finite()) {
                return Err(Foot.because("non-finite solo marker"));
            }
            let Destination::Exterior { world } = destination(env.play.index, Some(marker.cell))
            else {
                return Err(Foot.because("solo exit is not exterior"));
            };
            if sim.refs.world_of(marker.cell) != Some(FormId(world)) {
                return Err(Foot.because("solo exit world mismatch"));
            }
            let owner = env
                .phys
                .pin_car(env.stage.as_deref_mut(), env.play, world, marker.pos)
                .ok_or(Retry.because("could not pin solo destination"))?;
            exits.push(Exit {
                marker,
                landed: marker,
                world,
                owner,
                rot: Quat::IDENTITY.to_array(),
            });
        }
        let key = sim.world.lock_of(FormId(seat.door)).filter(|l| l.locked).and_then(|l| l.key);
        let mut st = self.lock();
        if st.doors.solo.is_some() || st.doors.pending.is_some() {
            return Err(Retry.because("another transfer during reservation"));
        }
        st.doors.solo = Some(Reservation {
            seat,
            driver,
            source,
            exits,
            key,
            remaining: 30.,
            granted: false,
        });
        info!(
            "solo gate {:08X} peer {} seq {} reserved",
            seat.door, driver.peer, driver.seq
        );
        Ok((
            seat,
            PreparedGate {
                trip,
                host: HostAtGate::Away,
                routes: Vec::new(),
            },
        ))
    }

    pub(crate) fn preparing_solo(&self) -> Option<GateDriver> {
        self.lock()
            .doors
            .solo
            .as_ref()
            .filter(|r| !r.granted)
            .map(|r| r.driver)
    }

    /// The existing car streamer loads all pinned markers and candidate footprints.
    /// No guest activation until every possible route passes in the same frame.
    pub(crate) fn ready_solo(
        &self,
        sim: &SimState,
        main: &mut PhysState,
        mut stage: Option<&mut StagedPhys>,
        who: GateDriver,
    ) -> Result<bool, GateFailure> {
        use GateNotice::{Retry, Room};
        let (seat, mut probe, host) = self.bind_gate(sim, main, who, true, true)?;
        let mut st = self.lock();
        let source = st
            .vehicles
            .get(&seat.token)
            .and_then(|v| v.body)
            .ok_or(Retry.because("solo car body lost"))?;
        let r = st
            .doors
            .solo
            .as_mut()
            .ok_or(Retry.because("solo reservation lost"))?;
        if host != HostAtGate::Away
            || r.seat != seat
            || r.granted
            || source != r.source
            || (who.peer, who.seq) != (r.driver.peer, r.driver.seq)
        {
            return Err(Retry.because("solo reservation no longer matches driver or source"));
        }
        if sim
            .world
            .lock_of(FormId(seat.door))
            .is_some_and(|l| l.locked && (l.key.is_none() || l.key != r.key))
        {
            return Err(GateNotice::Locked.because("solo lock changed before grant"));
        }
        for e in &mut r.exits {
            let p = main
                .owner_mut(stage.as_deref_mut(), e.owner)
                .ok_or(Retry.because("solo destination physics lost"))?;
            if !p.ready_around(e.marker.pos) {
                return Ok(false);
            }
            probe.travel = gate_travel(Some(e.world), e.marker);
            probe.event.to_cell = e.marker.cell.0;
            probe.event.to_worldspace = e.world;
            let (pos, rot) =
                placement(p, &probe, None).ok_or(Room.because("no safe solo landing"))?;
            let cell = sim
                .refs
                .exterior_cell_at(e.marker.cell, pos)
                .unwrap_or(e.marker.cell);
            e.landed = GateMove {
                cell,
                pos,
                ..e.marker
            };
            e.rot = rot;
            if !p.ready_around(pos) {
                return Ok(false);
            }
        }
        r.granted = true;
        Ok(true)
    }

    pub(crate) fn finish_solo(
        &self, rt: &mut crate::script::Runtime, sim: &mut SimState, env: &mut GateWorld<'_>,
        r: Reservation, actual: GateMove, spot: (u32, [f32; 3]),
    ) -> Result<(), GateFailure> {
        use GateNotice::{Retry, Room};
        let who = GateDriver {
            feet: spot.1,
            ..r.driver
        };
        if !r.granted || !env.solo || rt.game.loading || spot.0 != who.origin {
            return Err(Retry.because("solo grant or origin no longer valid"));
        }
        let door = FormId(who.door);
        if sim.world.lock_of(door).is_some_and(|l| l.locked && (l.key.is_none() || l.key != r.key)) {
            return Err(GateNotice::Locked.because("solo lock changed before commit"));
        }
        let e = r
            .exits
            .into_iter()
            .find(|e| e.marker == actual)
            .ok_or(Retry.because("solo exit not reserved"))?;
        let valid = crate::script::with_world(rt, sim, |rt| {
            let g = &mut rt.game;
            g.present(door) && !g.culled(door) && !g.activation_refused(door)
                && !g.parent_activate_only(door) && !g.player_interaction_disabled(door)
                && g.mounted_routes(door).is_some_and(|routes| routes.contains(&actual))
        });
        if !valid {
            return Err(Retry.because("solo door or route no longer usable"));
        }
        let (seat, mut trip, host) = self.bind_gate(sim, env.phys, who, true, true)?;
        if seat != r.seat || host != HostAtGate::Away {
            return Err(Retry.because("solo seat or host changed"));
        }
        trip.travel = gate_travel(Some(e.world), e.marker);
        trip.event.to_cell = e.landed.cell.0;
        trip.event.to_worldspace = e.world;
        let pos = e.landed.pos;
        let rot = e.rot;
        let p = env
            .phys
            .owner_mut(env.stage.as_deref_mut(), e.owner)
            .ok_or(Retry.because("solo landing physics lost"))?;
        if !p.ready_around(pos) || placement(p, &trip, None) != Some((pos, rot)) {
            return Err(Room.because("solo landing no longer clear"));
        }
        trip.event.phase = "gate-host";
        self.lock().doors.pending = Some(trip.clone());
        notify_runtime(rt, sim, &trip, "start");
        {
            let mut st = self.lock();
            if !st.solo_current(seat, who.peer, &trip) {
                st.doors.pending = None;
                return Err(Retry.because("solo reservation changed during start"));
            }
            let m = super::super::worlds::Move { from: r.source, to: e.world, pos, rot };
            if st.doors.outgoing.is_some() || !st.commit_car_move(env.phys, env.stage.as_deref_mut(), seat.token, m, e.owner) {
                st.doors.pending = None;
                return Err(Room.because("solo car move failed"));
            }
        }
        if r.key.is_some()
            && sim
                .world
                .lock_of(door)
                .is_some_and(|l| l.locked && l.key == r.key)
        {
            let _ = sim.world.unlock(door);
        }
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
            // The transfer is already committed. Never charge for a second
            // crossing or publish a deleted mount after the placed callback.
            if !st.solo_current(seat, who.peer, &trip) {
                st.doors.pending = None;
                return Ok(());
            }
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
    fn cold_exit_waits_and_a_callback_cannot_keep_a_removed_car_alive() {
        let (world, b, token) = super::super::tests::remote_car_at_gate(false);
        let sim = world.resource::<SimState>();
        let mut dest = PhysState::default();
        dest.worldspace = 2;
        let source = world.resource::<PhysState>().instance;
        {
            let mut st = b.lock();
            let v = st.vehicles.get_mut(&token).unwrap();
            v.body = Some(source);
            v.solved = Some(SolvedCar {
                owner: source,
                pos: [0.; 3],
                rot: Quat::IDENTITY.to_array(),
            });
        }
        let driver = GateDriver {
            peer: 1,
            actor: 99,
            origin: 1,
            feet: [0.; 3],
            door: 42,
            ride: 7,
            seq: 3,
        };
        let (seat, trip, _) = b.bind_gate(sim, &dest, driver, true, true).unwrap();
        let marker = GateMove {
            cell: FormId(0x201),
            pos: trip.travel.feet,
            rot: [0.; 3],
        };
        let exit = Exit {
            marker,
            landed: marker,
            world: 2,
            owner: dest.instance,
            rot: Quat::IDENTITY.to_array(),
        };
        b.lock().doors.solo = Some(Reservation {
            seat,
            driver,
            source,
            exits: vec![exit],
            key: None,
            remaining: 30.,
            granted: false,
        });
        assert_eq!(b.ready_solo(sim, &mut dest, None, driver), Ok(false));
        assert!(b.preparing_solo().is_some());
        let mut st = b.lock();
        st.doors.solo = None;
        st.doors.pending = Some(trip.clone());
        assert!(st.solo_current(seat, 1, &trip));
        st.vehicles.get_mut(&token).unwrap().seats[seat.driver] = None;
        assert!(!st.solo_current(seat, 1, &trip));
        st.retire_vehicle(token);
        assert!(!st.solo_current(seat, 1, &trip));
        assert!(st.doors.outgoing.is_none());
    }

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
            b.lock().doors.solo = Some(Reservation {
                seat,
                driver,
                source,
                exits: vec![],
                key: None,
                remaining: 1.,
                granted: false,
            });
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
        b.lock().doors.solo.as_mut().unwrap().granted = true;
        assert_eq!(b.expire_solo(60., &[1], &default()), None);
        b.release_guest_rider(1, [99, 100]);
        assert!(!b.remote_car_crossing());
        assert_eq!(b.lock().vehicles[&t].seats[1], Some(44));
    }
}
