//! All handles here are process-local. Body IDs are only unique within a solver.
use super::*;
use crate::phys::{PhysState, StagedPhys};

#[derive(Clone, Copy, Debug)]
pub(super) struct Move {
    pub from: Instance,
    pub to: u32,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
}

impl LiveVehicleJoint {
    pub(super) fn touches(&self, t: HandleToken) -> bool {
        self.spec.vehicle_a == t || matches!(self.spec.target, VehicleJointTarget::Vehicle(b) if b == t)
    }
}

impl Phase2dState {
    pub(super) fn remove_retired(&mut self, main: &mut PhysState, mut stage: Option<&mut StagedPhys>) {
        for (id, t) in self.pending_despawn_joints.drain(..) {
            if self.joints.get(&t).is_some_and(|j| j.body == Some(id)) { continue; }
            if let Some(p) = main.owner_mut(stage.as_deref_mut(), id) {
                p.world.remove_vehicle_joint(t.get());
            }
        }
        for (id, t, pid) in self.pending_despawn_phys.drain(..) {
            // A slot can wrap while its old cleanup waits. Never remove its successor.
            if self.phys_to_token.get(&pid).is_some_and(|new|
                self.vehicles.get(new).is_some_and(|v| v.body == Some(id))) {
                debug!("vehicle cleanup: skipped stale body {} in {id:?}", t.get());
                continue;
            }
            if let Some(p) = main.owner_mut(stage.as_deref_mut(), id) {
                p.world.remove_vehicle(pid);
            }
        }
    }

    /// End every joint of a car that goes to another place without what it is tied to.
    /// The event is told in the player's place: the old one may be gone by then.
    pub(super) fn part_joints(&mut self, t: HandleToken) {
        let tied: Vec<HandleToken> = self.joints.values()
            .filter(|j| j.body.is_some() && j.touches(t)).map(|j| j.token).collect();
        for joint in tied {
            self.retire_joint(joint, Some(fnv_phys::VehicleJointBreakReason::EndpointRemoved.as_str()));
            if let Some((place, _)) = self.pending_joint_broken_events.last_mut() { *place = None; }
        }
    }

    /// Take the body out quietly, for a car that streams out. Its joints come back with it.
    pub(super) fn detach_body(&mut self, main: &mut PhysState, stage: Option<&mut StagedPhys>,
        token: HandleToken, id: Instance, pid: u32) {
        let mut p = main.owner_mut(stage, id);
        for j in self.joints.values_mut().filter(|j| j.body == Some(id) && j.touches(token)) {
            if let Some(p) = p.as_deref_mut() { p.world.remove_vehicle_joint(j.token.get()); }
            j.body = None;
            j.winch_dirty = true;
        }
        if let Some(p) = p { p.world.remove_vehicle(pid); }
    }

    /// Both solvers and the handle table are exclusively borrowed. No step,
    /// callback or reader can observe the provisional insertion. On any refusal
    /// the old solver still owns the untouched body, including suspension state.
    pub(super) fn commit_car_move(&mut self, main: &mut PhysState, mut stage: Option<&mut StagedPhys>,
        t: HandleToken, m: Move, to: Instance) -> bool {
        if self.joints.values().any(|j| j.touches(t)) { return false; }
        let Some(v) = self.vehicles.get_mut(&t).filter(|v| v.body == Some(m.from)) else { return false };
        let pid = v.phys_id;
        if !main.owner_mut(stage.as_deref_mut(), m.from).is_some_and(|p| p.world.vehicle_mass(pid).is_some()) {
            return false;
        }
        let Some(dest) = main.owner_mut(stage.as_deref_mut(), to) else { return false };
        if dest.location() != (crate::Location { world: m.to, interior: None })
            || !dest.ready_around(m.pos) { return false; }
        if m.from == to {
            if !dest.world.teleport_vehicle(pid, m.pos, m.rot) { return false; }
        } else {
            if dest.world.vehicle_mass(pid).is_some() { return false; }
            let spec = to_phys_spawn_spec(&v.spec, m.pos, m.rot, v.engine_stage, v.armor_tier);
            if dest.world.add_vehicle(pid, spec).is_err() { return false; }
            dest.world.set_vehicle_occupants(pid, v.seats.iter().flatten().copied());
            if !main.owner_mut(stage.as_deref_mut(), m.from).is_some_and(|p| p.world.remove_vehicle(pid)) {
                if let Some(p) = main.owner_mut(stage, to) { p.world.remove_vehicle(pid); }
                return false;
            }
        }
        v.body = Some(to);
        v.solved = Some(SolvedCar { owner: to, pos: m.pos, rot: m.rot });
        v.away = (to != main.instance).then_some(to);
        v.origin = Some(m.to);
        if let Some(o) = &mut v.object { o.space = Some(SavedObjectSpace::Exterior(m.to)); }
        self.doors.worlds.insert(t, m.to);
        v.last_state.pos = m.pos;
        v.last_state.rot = m.rot;
        v.last_state.speed_kmh = 0.;
        v.last_state.linear_vel = [0.; 3];
        v.last_state.angular_vel = [0.; 3];
        v.last_state.wheels.clear();
        v.wheel_speeds.clear();
        v.contact = None;
        v.crossing = None;
        v.teleport = None;
        v.pending_forces.clear();
        v.pending_torques.clear();
        v.remote_pose_override = None;
        v.remote_controls = None;
        v.controls = default();
        v.ai_drive = None;
        v.ai_drive_dirty = false;
        self.pending_throws.retain(|(_, r)| r.token != t);
        true
    }

    pub(super) fn route_cars(&mut self, main: &mut PhysState, mut stage: Option<&mut StagedPhys>,
        play: Option<&crate::PlayWorld>, here: SavedObjectSpace) {
        let mut transfers = Vec::new();
        for (&t, v) in &mut self.vehicles {
            v.away = None;
            if !self.hosting { v.crossing = None; continue; }
            if let Some(m) = v.crossing.take().filter(|m| Some(m.from) == v.body
                && v.seats.iter().any(Option::is_some) && !v.seats.contains(&Some(PLAYER_REF))) {
                transfers.push((t, m));
            }
            // A retained instance is also the authority for an unnamed trailer.
            if let Some(id) = v.body.filter(|id| *id != main.instance) {
                if let Some(p) = main.owner_mut(stage.as_deref_mut(), id) {
                    if v.object.is_none() { v.origin.get_or_insert(p.worldspace); }
                }
            }
        }
        let Some(d) = play.filter(|_| self.hosting) else { return };
        self.doors.pin_landings(main, stage.as_deref_mut(), d);
        for (t, m) in transfers {
            if self.joints.values().any(|j| j.touches(t)) {
                warn!("codemod[vehicles]: vehicle {} stays where it is: it is tied to something", t.get());
                continue;
            }
            let Some(to) = main.pin_car(stage.as_deref_mut(), d, m.to, m.pos) else {
                warn!("codemod[vehicles]: vehicle {} stays where it is: too many places are in use", t.get());
                continue;
            };
            if main.owner_mut(stage.as_deref_mut(), to).is_some_and(|p| !p.ready_around(m.pos)) {
                // A destination in the main world may be far beyond the player.
                if to == main.instance {
                    main.car_arrivals.push(m.pos);
                }
                self.vehicles.get_mut(&t).expect("live").crossing = Some(m);
                continue;
            }
            if !self.commit_car_move(main, stage.as_deref_mut(), t, m, to) {
                warn!("codemod[vehicles]: vehicle {} could not be put into worldspace {:08X}", t.get(), m.to);
            }
        }
        for (&t, v) in &mut self.vehicles {
            let occupied = v.seats.iter().any(Option::is_some);
            let braking = !occupied && v.body.is_some_and(|id| id != main.instance)
                && Vec3::from_array(v.last_state.linear_vel).length_squared() > 1.;
            let home = self.doors.worlds.get(&t).copied().map(SavedObjectSpace::Exterior)
                .or_else(|| v.object.as_ref().and_then(|o| o.space))
                .or_else(|| v.origin.map(SavedObjectSpace::Exterior)).unwrap_or(here);
            let approaching = !occupied && self.traffic.approached(v, home);
            if !occupied && !braking && !approaching && !self.traffic.fires.contains_key(&t) { continue; }
            let SavedObjectSpace::Exterior(world) = home else { continue };
            if v.seats.contains(&Some(PLAYER_REF)) && (self.doors.frozen(t)
                || v.seats.iter().flatten().all(|a| *a == PLAYER_REF)) {
                continue;
            }
            let Some(id) = main.pin_car(stage.as_deref_mut(), d, world, v.last_state.pos) else { continue };
            // Main-world streaming can wake the body as soon as its own
            // cell loads. Stop a parked car before even that first step.
            if braking || (approaching && (id != main.instance || v.parked || v.body != Some(id))) {
                v.controls = VehicleControls { brake: 1., handbrake: true, ..default() };
                v.remote_controls = None;
                v.ai_drive = None;
                v.ai_drive_dirty = true;
            }
            if approaching && !braking {
                if id == main.instance { main.car_arrivals.push(v.last_state.pos); }
                if !main.owner_mut(stage.as_deref_mut(), id).is_some_and(|p| p.ready_around(v.last_state.pos)) {
                    continue;
                }
            }
            if id != main.instance {
                v.away = Some(id);
            }
        }
        if main.other_worlds(stage.as_deref_mut()).next().is_none() { return; }
        // Keep the entire coupled component, including unoccupied trailers.
        // Never make a world reference or another car bridge two solvers.
        loop {
            let mut changed = false;
            for j in self.joints.values() {
                let VehicleJointTarget::Vehicle(b) = j.spec.target else { continue };
                for (a, b) in [(j.spec.vehicle_a, b), (b, j.spec.vehicle_a)] {
                    let Some(id) = self.vehicles.get(&a).and_then(|v| v.away) else { continue };
                    let Some(v) = self.vehicles.get(&b).filter(|v| v.away.is_none()) else { continue };
                    let Some(p) = main.owner_mut(stage.as_deref_mut(), id) else { continue };
                    let world = p.worldspace;
                    if self.home_space(v).is_some_and(|s| s != SavedObjectSpace::Exterior(world))
                        || v.body.is_some_and(|body| body != id) { continue; }
                    if main.pin_car(stage.as_deref_mut(), d, world, v.last_state.pos) == Some(id) {
                        self.vehicles.get_mut(&b).expect("endpoint").away = Some(id);
                        changed = true;
                    }
                }
            }
            if !changed { break; }
        }
        // Nearby parked bodies can be struck, but never renew the lease.
        for v in self.vehicles.values_mut().filter(|v| v.away.is_none() && v.seats.iter().all(Option::is_none)) {
            let Some(o) = &v.object else { continue };
            let Some(SavedObjectSpace::Exterior(w)) = o.space.filter(|_| !o.held) else { continue };
            if let Some(p) = main.other_worlds(stage.as_deref_mut()).find(|p|
                p.worldspace == w && p.cars_active() && p.ready_at(v.last_state.pos)) {
                v.away = Some(p.instance);
            }
        }
    }

    pub(super) fn drain_car_events(&mut self, phys: &mut PhysState, p2c: Option<&crate::codemod_p2c::Phase2cBridge>,
        events: &mut Vec<EventV02>) {
        // 2. Drain vehicle impacts from PhysWorld -> EventV02::VehicleImpact.
        for imp in phys.world.drain_vehicle_impacts() {
            let Some(&tok) = self.phys_to_token.get(&imp.vehicle_id) else { continue };
            let Some(v) = self.vehicles.get(&tok).filter(|v| v.body == Some(phys.instance)) else { continue };
            if let Some(raw_hit) = imp.hit_ref {
                if v.seats.iter().flatten().any(|&occ| occ == raw_hit) {
                    continue;
                }
            }
            let hit_ref = imp.hit_ref.map(|raw| {
                p2c
                    .map(|b| b.resolve_bridge_ref(raw))
                    .unwrap_or(raw)
            });
            if let Some(resolved_hit) = hit_ref {
                if v.seats.iter().flatten().any(|&occ| occ == resolved_hit) {
                    continue;
                }
            }
            let body_pose = phys.world.vehicle_state(v.phys_id).map(|t| (t.pos, t.rot));
            events.push(EventV02::VehicleImpact {
                owner_mod_id: Some(v.owner.mod_id.to_string()),
                handle_token: tok.get(),
                hit_ref,
                impulse: if imp.chassis_contact.is_some() { imp.total_impulse } else { imp.impulse },
                point: imp.point,
                normal: imp.normal,
            });
            self.record_impact_dent(tok, imp.total_impulse, imp.point, imp.normal, body_pose);
            if let Some((other, closing, dv)) = imp.chassis_contact {
                if let Some(&other_tok) = self.phys_to_token.get(&other).filter(|t| self.vehicles.get(*t).is_some_and(|v| v.body == Some(phys.instance))) {
                    if vehicle_contact_aid() {
                        if let Some([before, after]) = imp.solver_velocities {
                            let delta = std::array::from_fn::<_, 3, _>(|i| after[i] - before[i]);
                            info!("vehicle solver: net={} other={} point={:?} normal={:?} before_m_s={before:?} after_m_s={after:?} dv_m_s={delta:?} closing_m_s={closing:.3} impulse_ns={:.2}",
                                tok.get(), other_tok.get(), imp.point, imp.normal, imp.total_impulse);
                        }
                    }
                    if let Some(car) = self.vehicles.get_mut(&tok) {
                        if car.contact.is_none_or(|(_, _, prev)| dv > prev) {
                            car.contact = Some((other_tok.get(), closing, dv));
                        }
                    }
                }
            }
        }

        // 2b. Drain AI arrival events from PhysWorld -> EventV02::VehicleAiArrived.
        for arr in phys.world.drain_vehicle_ai_arrivals() {
            let Some(&tok) = self.phys_to_token.get(&arr.vehicle_id) else { continue };
            let Some(v) = self.vehicles.get(&tok).filter(|v| v.body == Some(phys.instance)) else { continue };
            events.push(EventV02::VehicleAiArrived {
                owner_mod_id: Some(v.owner.mod_id.to_string()),
                handle_token: tok.get(),
                waypoint_index: arr.waypoint_index,
                completed: arr.completed,
            });
        }

        // 2c. Drain broken-joint events from PhysWorld -> reclaim handle & dispatch.
        for brk in phys.world.drain_vehicle_joints_broken() {
            let Some(jtok) = HandleToken::new(brk.joint_id) else { continue };
            if !self.joints.get(&jtok).is_some_and(|j| j.body == Some(phys.instance)) { continue; }
            if let Some(j) = self.joints.remove(&jtok) {
                events.push(EventV02::VehicleJointBroken {
                    owner_mod_id: Some(j.owner.mod_id.to_string()),
                    handle_token: jtok.get(),
                    vehicle_a_token: j.spec.vehicle_a.get(),
                    reason: brk.reason.as_str().to_owned(),
                });
                self.finished_handles.push((j.owner, jtok));
            }
        }
    }
}
