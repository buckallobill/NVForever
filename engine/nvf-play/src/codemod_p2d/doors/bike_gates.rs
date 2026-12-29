//! Accompanied motorcycle trips share the mounted gate transaction. The host
//! can be behind the driver, walking nearby, or driving a second vehicle.
use super::*;
use crate::codemod_ride::BikeSeats;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Company {
    Pillion,
    Walking,
    Driving(HandleToken),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Identity {
    seats: BikeSeats,
    company: Company,
}

#[derive(Clone)]
pub(super) struct Group {
    pub(super) key: Identity,
    pub(super) other: Option<Mount>,
    pub(super) source: [f32; 3],
    lift: f32,
}

pub(super) struct Driver {
    lift: f32,
    seats: BikeSeats,
    ride: DoorRide,
    id: u32,
}

// Match the persistent key on the seat channel. The high word distinguishes
// a bike from a car cookie. No remote value indexes a host handle.
const BIKE: u64 = 0x4249_4b45_0000_0000;

pub(super) fn cookie(st: &Phase2dState, t: HandleToken) -> Option<u64> {
    let b = st.bindings.get(&t)?;
    if !b.loaded || b.replace || b.object.held || b.object.persist_id.is_empty()
        || !matches!(b.spec, ObjectSpec::Mesh(_)) { return None }
    let key = format!("object:{}/{}", b.owner.mod_id, b.object.persist_id);
    Some(BIKE | u64::from(Phase2dBridge::mount_seat_id(&key)))
}

pub(super) fn is_bike(ride: u64) -> bool { ride >> 32 == BIKE >> 32 }

impl State {
    pub(super) fn clear_bike_samples(&mut self) {
        self.bikes.clear();
        self.host_feet = None;
    }

    pub(super) fn forget_bike(&mut self, token: HandleToken) {
        self.bikes.retain(|_, d| d.ride.token != token);
        if self.bikes.is_empty() {
            self.host_feet = None;
        }
    }

    pub(super) fn sample_bikes(&mut self, bikes: &Bikes, ride: Option<&RideToggle>) {
        self.bikes.clear();
        let Some(ride) = ride else { return };
        for (seats, peer, id, token) in ride.gate_drivers() {
            let Some(r) = bikes.gate_ride(ride, seats.root, true) else { continue };
            if r.token.get() != token || !self.policy(r.token).0 { continue }
            self.bikes.insert(peer, Driver { seats, ride: r, id, lift: ride.gate_lift(seats.root) });
        }
    }
}

impl Phase2dBridge {
    /// A wide gate's hinge may be outside reach. Sample the host's own
    /// visible panel geometry only on a request, as for the mounted picker.
    pub(crate) fn bike_panel(&self, who: GateDriver, visuals: &crate::PickVisuals) -> Option<[f32; 3]> {
        if !is_bike(who.ride) { return None }
        let r = self.lock().doors.bikes.get(&who.peer)?.ride;
        let center = space::to_bevy(transform_point(r.pos, r.rot, [0., 0., r.half.z]));
        visuals.iter().filter_map(|(reference, aabb, transform, visible)| {
            if reference.0 != who.door || !visible.get() { return None }
            aim::nearest_box_point(center, &transform.affine(), aabb.center.into(), aabb.half_extents.into())
        }).min_by(|a, b| center.distance_squared(*a).total_cmp(&center.distance_squared(*b)))
            .map(space::to_game)
    }

    pub fn bike_crossing(&self, root: Entity) -> bool {
        self.lock().doors.pending.as_ref().is_some_and(|t| t.mount.mesh == Some(root)
            || t.mount.companion().is_some_and(|m| m.mesh == Some(root)))
    }

    /// Persistent IDs are case-sensitive. Both the pose channel and gate
    /// requests identify a mesh by the same mod and persistent object key.
    pub fn mount_seat_id(key: &str) -> u32 {
        key.bytes().fold(0x811c_9dc5_u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        }).max(1)
    }
}

impl Mount {
    pub(super) fn companion(&self) -> Option<&Mount> {
        self.group.as_deref()?.other.as_ref()
    }

    pub(super) fn travels_with_host(&self) -> bool {
        self.group.is_some() || self.riders.contains_key(&PLAYER_REF)
    }

    pub(super) fn has_rider(&self, actor: u32) -> bool {
        self.riders.contains_key(&actor)
            || self.companion().is_some_and(|m| m.riders.contains_key(&actor))
    }

    pub(super) fn has_token(&self, t: HandleToken) -> bool {
        self.token == t || self.companion().is_some_and(|m| m.token == t)
    }
}

fn riders(ride: DoorRide, driver: u32) -> BTreeMap<u32, Attachment> {
    let mut riders = BTreeMap::from([(driver, Attachment::Declared(ride.seat))]);
    if let Some((actor, offset)) = ride.passenger {
        riders.insert(actor, if actor == PLAYER_REF { Attachment::Seat(offset) }
            else { Attachment::Declared(offset) });
    }
    riders
}

type Party = (Company, Option<Mount>, [f32; 3]);

impl Phase2dState {
    fn reserved(&self, token: HandleToken, seats: BikeSeats) -> bool {
        let Some(p) = self.doors.policies.get(&token).filter(|p| p.enabled) else { return false };
        std::iter::once((seats.actor, seats.generation)).chain(seats.rear).all(|(actor, generation)| {
            !self.mesh.pending.contains(&(actor, generation))
                && self.mesh.live.get(&actor).is_some_and(|(owner, m)| {
                    *owner == p.owner && m.token == token && m.generation == generation
                })
        })
    }

    // Do not manufacture a rear seat. A host riding alongside needs a second
    // collision-free landing, and their own vehicle's permission to travel.
    fn company(&self, m: &Mount) -> Option<Party> {
        if let Some(rear) = m.riders.get(&PLAYER_REF) {
            return Some((Company::Pillion, None, rear.world(m.pos, m.rot)));
        }
        let mut local = self.vehicles.iter().filter(|(_, v)| v.seats.contains(&Some(PLAYER_REF)));
        let car = local.next();
        if local.next().is_some() { return None }
        let token = match (car, self.doors.ride) {
            (Some((&t, v)), None) if driver_seat(v, PLAYER_REF).is_some() => Some(t),
            (None, Some(r)) if r.driver => Some(r.token),
            (None, None) if !self.doors.policies.values().any(|p| p.riders.contains_key(&PLAYER_REF))
                && !self.mesh.live.contains_key(&PLAYER_REF) => None,
            _ => return None,
        };
        let Some(t) = token else {
            // A cached foot position cannot speak for a host now aboard a moving space.
            if self.walking.is_some() {
                return None;
            }
            let host = self.doors.host_feet?;
            return m.reaches(host).then_some((Company::Walking, None, host));
        };
        let other = self.mount_for(t, PLAYER_REF)?;
        if other.mesh.is_some() && cookie(self, t).is_none() { return None }
        if t == m.token || other.riders.keys().any(|id| m.riders.contains_key(id))
            || !(m.reaches(other.pos) || other.reaches(m.pos)) { return None }
        let source = other.riders.get(&PLAYER_REF)?.world(other.pos, other.rot);
        Some((Company::Driving(t), Some(other), source))
    }

    fn bike_mount(&self, who: GateDriver) -> Result<Mount, GateFailure> {
        use GateNotice::Retry;
        let GateDriver {
            peer,
            actor,
            ride,
            origin,
            ..
        } = who;
        let driver = self
            .doors
            .bikes
            .get(&peer)
            .ok_or(Retry.because("no confirmed bike driver sample"))?;
        let Driver {
            seats, ride: r, id, ..
        } = *driver;
        let t = r.token;
        let p = self
            .doors
            .policies
            .get(&t)
            .ok_or(Retry.because("missing bike door policy"))?;
        let b = self
            .bindings
            .get(&t)
            .ok_or(Retry.because("missing bike binding"))?;
        if peer == 0 || actor != seats.actor {
            return Err(Retry.because(format!(
                "bike driver mismatch actor={actor:08X} seats={seats:?}"
            )));
        }
        if ride != (BIKE | u64::from(id)) || cookie(self, t) != Some(ride) {
            return Err(Retry.because(format!(
                "bike identity mismatch ride={ride:016X} id={id} token={t:?}"
            )));
        }
        if !self.reserved(t, seats) {
            return Err(Retry.because(format!(
                "bike seats no longer reserved token={t:?} seats={seats:?}"
            )));
        }
        if b.owner != p.owner {
            return Err(Retry.because("bike policy belongs to another mod"));
        }
        if b.object.space != Some(SavedObjectSpace::Exterior(origin)) {
            return Err(Retry.because(format!(
                "bike space {:?} differs from origin {origin:08X}",
                b.object.space
            )));
        }
        if self.doors.worlds.get(&t).is_some_and(|&w| w != origin) {
            return Err(Retry.because("bike door world differs from origin"));
        }
        if !valid_intent(b.gameplay_owner, peer, true, true, true, false) {
            return Err(Retry.because(format!(
                "bike title owner={:?} requires Player or CoopPlayer({peer}) token={} slot={}",
                b.gameplay_owner,
                t.get(),
                b.object.persist_id
            )));
        }
        if r.passenger.map(|a| a.0) != seats.rear.map(|a| a.0) {
            return Err(Retry.because("bike rear passenger changed"));
        }
        if !Quat::from_array(r.rot).is_normalized() || !Vec3::from_array(r.pos).is_finite() {
            return Err(Retry.because("invalid bike pose"));
        }
        let mut m = Mount {
            group: None, mesh: Some(r.root), owner: p.owner.clone(), token: t, pos: r.pos, rot: r.rot,
            scale: 1., half: r.half, clearance: 0., phys: None, rig_ref: r.chassis,
            riders: riders(r, actor), reach: p.reach * M, persist_id: Some(b.object.persist_id.clone()),
        };
        let (company, other, source) = self
            .company(&m)
            .ok_or(Retry.because("host cannot accompany bike"))?;
        m.group = Some(Box::new(Group {
            key: Identity { seats, company },
            other,
            source,
            lift: driver.lift,
        }));
        Ok(m)
    }
}

impl Group {
    pub(super) fn driver(&self, st: &Phase2dState, peer: u8, token: HandleToken) -> Option<u32> {
        let d = st.doors.bikes.get(&peer)?;
        (d.seats == self.key.seats && d.ride.token == token && st.reserved(token, d.seats))
            .then_some(d.seats.actor)
    }
}

pub(super) fn bind(
    st: &Phase2dState,
    sim: &SimState,
    phys: &PhysState,
    who: GateDriver,
) -> Result<(GateSeat, Trip, HostAtGate), GateFailure> {
    use GateNotice::{Foot, Retry};
    let GateDriver { actor, origin, feet, door, ride, .. } = who;
    let here = phys.location();
    if here.interior.is_some() {
        return Err(Retry.because("host is indoors"));
    }
    if st.vehicles.values().any(|v| v.seats.contains(&Some(actor))) {
        return Err(Retry.because("bike driver also seated in a car"));
    }
    if here.world != origin || st.doors.here != Some(SavedObjectSpace::Exterior(origin)) {
        return Err(Retry.because(format!(
            "bike source world mismatch host={:08X} origin={origin:08X} sampled={:?}",
            here.world, st.doors.here
        )));
    }
    let m = st.bike_mount(who)?;
    let group = m
        .group
        .as_ref()
        .ok_or(Retry.because("missing bike group"))?;
    let key = group.key;
    let distance = Vec3::from_array(feet).distance(Vec3::from_array(m.pos));
    let limit = 2. * m.half.length() + 2. * M;
    if !distance.is_finite() || distance > limit {
        return Err(Retry.because(format!(
            "bike driver distance={distance} limit={limit} feet={feet:?} bike={:?}",
            m.pos
        )));
    }
    let seat = GateSeat {
        door,
        origin,
        actor,
        token: m.token,
        driver: 0,
        ride,
        host_seat: (key.company == Company::Pillion).then_some(1),
        bike: Some(key),
    };
    let trip =
        gate_trip(sim, seat, m).ok_or(Foot.because("no exterior bike trip for door and rider"))?;
    Ok((seat, trip, HostAtGate::Aboard))
}

pub(super) fn near(
    trip: &Trip,
    sim: &SimState,
    world: &mut GateWorld<'_>,
) -> Result<(), GateFailure> {
    use GateNotice::Retry;
    let m = &trip.mount;
    if !world.phys.ready_at(m.pos) {
        return Err(Retry.because("bike source physics not ready"));
    }
    let id = trip.event.door;
    let near = world
        .bike_panel
        .or_else(|| sim.refs.get(FormId(id)).map(|d| d.pos))
        .ok_or(Retry.because("missing gate panel and reference"))?;
    if !Vec3::from_array(near).is_finite() || !m.reaches(near) {
        return Err(Retry.because(format!(
            "gate out of reach bike={:?} panel={near:?} reach={}",
            m.pos, m.reach
        )));
    }
    if !m.clear_segment(
        world.phys,
        sim,
        &DoorBounds {
            id,
            entry: None,
            near,
        },
    ) {
        return Err(Retry.because(format!(
            "obstructed path from bike {:?} to gate {near:?}",
            m.pos
        )));
    }
    Ok(())
}

impl Trip {
    pub(super) fn alongside(&self) -> Option<Trip> {
        let m = self.mount.companion()?;
        let mut event = self.event.clone();
        event.token = m.token;
        event.kind = m.kind();
        event.persist_id.clone_from(&m.persist_id);
        event.pos = m.pos;
        event.rot = m.rot;
        event.seat_pos = m.riders[&PLAYER_REF].world(m.pos, m.rot);
        Some(Trip { mount: m.clone(), event, travel: self.travel, origin: self.origin, departed: self.departed })
    }
}

// Change heading about world Z without flattening the lean or wheelie.
fn rehead(source: Quat, heading: Quat) -> Option<Quat> {
    let f = source * Vec3::X;
    if !source.is_normalized() || f.truncate().length_squared() < 1e-6 { return None }
    Some((heading * Quat::from_rotation_z(-f.y.atan2(f.x)) * source).normalize())
}

pub(super) type Pose = ([f32; 3], [f32; 4]);

pub(super) struct Landing {
    pub(super) bike: Pose,
    pub(super) driver: [f32; 3],
    pub(super) other: Option<Pose>,
    pub(super) host: [f32; 3],
}

// Enclose the turned chassis and actual seat offsets in an upright search
// frame. Ground checks stay vertical. The same tilted offsets are replicated.
fn envelope(m: &Mount, yaw: Quat) -> Option<(Mount, Quat)> {
    let q = rehead(Quat::from_array(m.rot), yaw)?;
    let tilt = yaw.inverse() * q;
    let mut bounds = m.clone();
    let lift = m.group.as_ref().map_or(0., |g| g.lift);
    let h = m.half;
    let extents = (tilt * Vec3::X).abs() * h.x + (tilt * Vec3::Y).abs() * h.y
        + (tilt * Vec3::Z).abs() * h.z;
    let offset = tilt * Vec3::Z * h.z;
    bounds.half = Vec3::new(extents.x + offset.x.abs(), extents.y + offset.y.abs(),
        h.z.max((extents.z + offset.z + lift) * 0.5));
    for a in bounds.riders.values_mut() {
        let (Attachment::Seat(v) | Attachment::Declared(v)) = a;
        *v = (tilt * Vec3::from_array(*v) + Vec3::Z * lift).to_array();
    }
    Some((bounds, q))
}

fn radius(m: &Mount) -> f32 {
    m.riders.values().fold(m.half.truncate().length(), |radius, a| {
        let (Attachment::Seat(v) | Attachment::Declared(v)) = a;
        radius.max(Vec3::from_array(*v).truncate().length() + 24.)
    })
}

pub(super) fn landing(phys: &mut PhysState, trip: &Trip, project: Option<&Projection>) -> Option<Landing> {
    let m = &trip.mount;
    let group = m.group.as_ref()?;
    let yaw = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2 - trip.travel.heading_deg.to_radians());
    let (bounds, frame) = envelope(m, yaw)?;
    let margin = radius(&bounds) + 8.;
    let mut probe = trip.clone();
    probe.mount = bounds;
    let (mut pos, _) = single_spot(phys, &probe, project, None)?;
    pos[2] += group.lift;
    let rot = frame.to_array();
    let mut other = None;
    let host = match group.key.company {
        Company::Pillion => m.riders.get(&PLAYER_REF)?.world(pos, rot),
        Company::Driving(_) => {
            let second = trip.alongside()?;
            let gap = margin + radius(&second.mount);
            let (at, turn) = single_spot(phys, &second, project, Some((pos, gap)))?;
            other = Some((at, turn));
            second.mount.riders.get(&PLAYER_REF)?.world(at, turn)
        }
        Company::Walking => {
            // A pedestrian footprint, never installed as a mount or a seat.
            let mut foot = probe;
            foot.mount.half = Vec3::new(18., 18., 46.);
            foot.mount.riders.clear();
            foot.mount.mesh = None;
            foot.mount.rig_ref = None;
            // Keep the travel party for collision filtering and corner readiness.
            single_spot(phys, &foot, project, Some((pos, margin + 27.)))?.0
        }
    };
    let driver = m.riders.get(&group.key.seats.actor)?.world(pos, rot);
    Some(Landing {
        bike: (pos, rot),
        driver,
        other,
        host,
    })
}

impl Phase2dBridge {
    pub(super) fn put_group(&self, trip: &Trip, spot: &Landing, rides: &mut DoorPlacement,
        player: &mut Player, phys: &mut PhysState) -> bool
    {
        let m = &trip.mount;
        let Some(group) = m.group.as_deref() else { return false };
        let seats = group.key.seats;
        if !rides.gate_current(seats, m.token) { return false }
        let mut st = self.lock();
        let Some((peer, _)) = st.doors.gate_peer else {
            return false;
        };
        let Some(ride) = cookie(&st, m.token) else {
            return false;
        };
        if !st.reserved(m.token, seats)
            || !st.doors.frozen(m.token)
            || st.vehicles.contains_key(&m.token)
            || st.bindings.get(&m.token).is_none_or(|b| b.owner != m.owner
                || Some(&b.object.persist_id) != m.persist_id.as_ref()) { return false }
        let world = trip.event.to_worldspace;
        if let Some(second) = m.companion() {
            let Some((at, turn)) = spot.other else { return false };
            let Some(current) = st.mount_for(second.token, PLAYER_REF) else { return false };
            if current.mesh != second.mesh || current.phys != second.phys || current.owner != second.owner
                || current.persist_id != second.persist_id || !current.riders.keys().eq(second.riders.keys())
                || st.vehicles.get(&second.token).is_some_and(|v| driver_seat(v, PLAYER_REF).is_none()) {
                return false
            }
            if let Some(root) = second.mesh {
                if cookie(&st, second.token).is_none() { return false }
                if !rides.place(root, at, turn, player) { return false }
            }
            if !st.relocate(phys, second, world, at, turn) { return false }
            st.attachments.mount_moved(second.token, |a| {
                second.riders.get(&a).map_or(at, |seat| seat.world(at, turn))
            });
        }
        let (pos, rot) = spot.bike;
        rides.put_driver(
            seats.root,
            pos,
            rot,
            (peer, ride as u32),
            trip.event.door,
            world,
        );
        st.relocate(phys, m, world, pos, rot)
    }

    pub(super) fn place_company(
        &self,
        trip: &Trip,
        landing: &Landing,
        sim: &mut SimState,
        phys: &mut PhysState,
        script: Option<&mut crate::script::ScriptState>,
    ) -> bool {
        let (Some(mut second), Some((pos, rot))) = (trip.alongside(), landing.other) else {
            return true;
        };
        second.event.phase = "placed";
        second.event.pos = pos;
        second.event.rot = rot;
        second.event.seat_pos = second.mount.riders[&PLAYER_REF].world(pos, rot);
        for (&actor, &seat) in &second.mount.riders {
            if actor == PLAYER_REF { continue }
            let feet = seat.world(pos, rot);
            phys.codemod_set_velocity(actor, [0.; 3]);
            if let Some(n) = phys.npcs.get_mut(&actor) {
                phys.world.place_character(&mut n.ch, feet);
            }
            if let Ok(r) = sim.world.get(FormId(actor)) {
                r.pos = feet;
                r.cell = Some(FormId(second.event.to_cell));
            }
        }
        self.notify_placed(script, sim, &second, false);
        let mut st = self.lock();
        if !st.doors.frozen(second.mount.token) {
            return false;
        }
        st.doors.replicate(
            &second.mount,
            second.event.door,
            second.event.to_worldspace,
            pos,
            rot,
        );
        true
    }
}

#[cfg(test)]
pub(super) fn fixture(b: &Phase2dBridge, token: HandleToken, rear: Option<u32>) -> u64 {
    let mut st = b.lock();
    let owner = st.bindings[&token].owner.clone();
    let mut ride = super::tests::mesh_ride(token);
    ride.passenger = rear.map(|a| (a, [-20., 0., 42.]));
    let seats = BikeSeats { root: ride.root, actor: 71, generation: 5, rear: rear.map(|a| (a, 6)) };
    for (actor, generation) in std::iter::once((71, 5)).chain(seats.rear) {
        st.mesh.live.insert(actor, (owner.clone(), fnv_codemod::phase2d::MeshMount {
            actor, token, generation, persist_key: None,
        }));
    }
    let key = cookie(&st, token).unwrap();
    st.doors.host_feet = Some([60., 0., 0.]);
    st.doors.bikes.insert(1, Driver { seats, ride, id: key as u32, lift: 0. });
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bike_gate_heading_preserves_lean_wheelie_and_clearance() {
        let mut m = super::super::tests::pick_mount(true).unwrap();
        let tilt = Quat::from_rotation_y(-0.45) * Quat::from_rotation_x(0.2);
        m.rot = (Quat::from_rotation_z(0.9) * tilt).to_array();
        let yaw = Quat::from_rotation_z(-1.1);
        let (bounds, frame) = envelope(&m, yaw).unwrap();
        assert!(frame.dot(yaw * tilt).abs() > 0.9999);
        assert!(bounds.half.z > m.half.z);
        for (id, seat) in &m.riders {
            let checked = bounds.riders[id].world([0.; 3], yaw.to_array());
            let actual = seat.world([0.; 3], frame.to_array());
            assert!(Vec3::from_array(checked).distance(Vec3::from_array(actual)) < 0.001);
        }
    }

    #[test]
    fn bike_gate_arrivals_cover_front_and_rear_without_moving_an_unseated_host() {
        let mut m = super::super::tests::pick_mount(true).unwrap();
        for rear in [None, Some(PLAYER_REF), Some(99)] {
            let mut r = super::super::tests::mesh_ride(m.token);
            r.passenger = rear.map(|id| (id, [-20., 0., 42.]));
            m.riders = riders(r, 71);
            let mut state = State::default();
            state.replicate(&m, 42, 2, [100., 0., 0.], Quat::IDENTITY.to_array());
            let ids: Vec<_> = state.arrivals.iter().map(|a| a.0).collect();
            assert_eq!(ids, if rear == Some(99) { vec![71, 99] } else { vec![71] });
            assert_eq!(m.riders.contains_key(&PLAYER_REF), rear == Some(PLAYER_REF));
        }
    }
    #[test]
    fn bike_gate_checks_the_back_seat_as_well_as_the_front_and_bike() {
        let mut phys = PhysState::default();
        let marker = Vec3::new(500., 500., 0.);
        let cell = phys.cell_at(marker.to_array());
        phys.cells.insert(cell, default());
        assert!(phys.world.add_static_box(500, [500., 500., -10.], [200., 200., 10.]));
        let mut m = super::super::tests::pick_mount(true).unwrap();
        m.riders = BTreeMap::from([(71, Attachment::Declared([10., 0., 45.]))]);
        let clear = |phys: &mut PhysState, m: &Mount| {
            landing_check(phys, m, marker, Quat::IDENTITY, false)(marker).is_ok()
        };
        assert!(clear(&mut phys, &m));
        // At head height above the pillion. The chassis and front rider fit.
        assert!(phys.world.add_static_box(501, [460., 500., 110.], [8., 8., 5.]));
        assert!(clear(&mut phys, &m));
        for rear in [PLAYER_REF, 72] {
            m.riders.insert(rear, Attachment::Declared([-40., 0., 42.]));
            assert!(!clear(&mut phys, &m));
            m.riders.remove(&rear);
        }
        assert!(phys.world.add_static_box(502, [550., 500., 25.], [5., 20., 20.]));
        assert!(!clear(&mut phys, &m));
    }
}
