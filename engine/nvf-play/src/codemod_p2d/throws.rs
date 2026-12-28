//! Someone thrown out of a moving vehicle's seat (`vehicles.throw-actor`).
//!
//! The mod is told at once whether it can be done: the bridge looks for a free side with the
//! physics lent to the mod's call. nvforever's `vehicle_passengers::throws` then frees the seat and starts the
//! fall. In co-op a guest's throw is asked of the host, which looks again.

use super::*;
use crate::phys::PhysState;

/// [design] A lane's sideways speed under this, game units a second, chooses no side.
const LEANS: f32 = 20.0;
/// [design] A crouched body on its way out: a ball of this radius, this far over the seat.
const BODY: f32 = 20.0;
const OVER_SEAT: f32 = 30.0;
/// [design] Free space asked for beside the vehicle's side.
const BESIDE: f32 = 45.0;

/// A throw taken from a mod, or heard from the other side in co-op.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Throw {
    pub token: HandleToken,
    pub actor: u32,
    pub velocity: [f32; 3],
    pub spin: [f32; 3],
}

/// The way out of one side of a vehicle, game space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThrowLane {
    instance: Option<Instance>,
    /// The vehicle's physics id.
    pub vehicle: u32,
    pub from: [f32; 3],
    pub to: [f32; 3],
    /// Level, away from the vehicle.
    pub out: [f32; 3],
    pub velocity: [f32; 3],
}

impl ThrowLane {
    /// Whether nothing solid stands between the seat and the free place beside the vehicle. The
    /// vehicle itself and people do not count.
    pub fn open(&self, phys: &mut PhysState) -> bool {
        let Some(phys) = phys.owner_mut(None, self.instance.unwrap_or(phys.instance)) else { return false };
        let mut filter = fnv_phys::Filter {
            no_actors: true,
            exclude: vec![fnv_phys::Key::Ref(self.vehicle)],
            exclude_layers: fnv_phys::layers::object_ignores().union(fnv_phys::layers::actor_volumes()),
            ..Default::default()
        };
        filter.exclude.extend(phys.world.vehicle_own_refs(self.vehicle).map(fnv_phys::Key::Ref));
        let start = fnv_collide::Iso { translation: self.from, ..fnv_collide::Iso::IDENTITY };
        let way = std::array::from_fn(|i| self.to[i] - self.from[i]);
        let ball = fnv_collide::Shape::Sphere { radius: BODY };
        matches!(phys.world.queries_no_hitvol().sweep(&ball, &start, way, &filter), Ok(None))
    }
}

impl LiveVehicle {
    /// The ways out for whoever sits in `seat`: the side `velocity` leads to, or the seat's own
    /// where it leads to none, and the other with the sideways part turned round. The other side
    /// only from a vehicle with nobody else in it: the body would go through them.
    fn throw_lanes(&self, seat: usize, velocity: [f32; 3]) -> Vec<ThrowLane> {
        let Some(spec) = self.spec.seats.get(seat) else { return Vec::new() };
        let (pos, rot) = (Vec3::from(self.last_state.pos), self.last_state.rot);
        let axis = |v: Vec3| Vec3::from(rotate_vec3_by_quat(rot, v.to_array()));
        // Level, whatever way up the vehicle is.
        let ahead = axis(Vec3::Y).with_z(0.0).try_normalize().unwrap_or(Vec3::Y);
        let right = Vec3::new(ahead.y, -ahead.x, 0.0);
        let half = Vec3::from(self.spec.half_extents);
        let wide: f32 = [Vec3::X, Vec3::Y, Vec3::Z].iter().map(|&a| axis(a).dot(right).abs() * a.dot(half)).sum();
        let from = Vec3::from(transform_point(self.last_state.pos, rot, spec.local_pos)) + Vec3::Z * OVER_SEAT;
        let velocity = Vec3::from(velocity);
        let sideways = (velocity - Vec3::from(self.last_state.linear_vel)).dot(right);
        let at = (from - pos).dot(right);
        let first = if sideways.abs() > LEANS { sideways } else { at }.signum();
        let alone = self.seats.iter().flatten().count() <= 1;
        [first, -first]
            .into_iter()
            .take(if alone { 2 } else { 1 })
            .map(|side| ThrowLane {
                instance: self.body,
                vehicle: self.phys_id,
                from: from.to_array(),
                to: (from + right * (side * (wide + BESIDE) - at)).to_array(),
                out: (right * side).to_array(),
                velocity: if sideways * side < 0.0 { velocity - right * (2.0 * sideways) } else { velocity }.to_array(),
            })
            .collect()
    }
}

impl Phase2dBridge {
    /// The ways out of `token` for `actor`, best first, or why there are none.
    fn throw_lanes(&self, token: HandleToken, actor: u32, velocity: [f32; 3]) -> Result<Vec<ThrowLane>, String> {
        let st = self.lock();
        let v = st.vehicles.get(&token).filter(|v| !st.hidden(v)).ok_or("vehicle unavailable")?;
        if st.doors.frozen(token) || st.doors.rider_frozen(actor) {
            return Err("the vehicle is going through a door".into());
        }
        let seat = v.seats.iter().position(|s| *s == Some(actor)).ok_or("not seated in that vehicle")?;
        Ok(v.throw_lanes(seat, velocity))
    }

    /// The free way out for a throw, looked for in the physics as it is now.
    pub fn open_throw_lane(&self, throw: &Throw, phys: &mut PhysState) -> Option<ThrowLane> {
        self.open_throw_lane_in(throw, phys, None)
    }

    pub fn open_throw_lane_in(&self, throw: &Throw, phys: &mut PhysState, staged: Option<&mut crate::phys::StagedPhys>) -> Option<ThrowLane> {
        let id = self.lock().vehicles.get(&throw.token)?.body?;
        let phys = phys.owner_mut(staged, id)?;
        self.throw_lanes(throw.token, throw.actor, throw.velocity).ok()?.into_iter().find(|lane| lane.open(phys))
    }

    /// Queue a throw for nvforever's `vehicle_passengers::throws`.
    pub fn ask_throw(&self, throw: Throw) {
        self.lock().ask_throw(throw);
    }

    /// Out of the seat the usual way, for a throw that cannot be done any more.
    pub fn leave_seat(&self, token: HandleToken, actor: u32) {
        let mut st = self.lock();
        if let Some(owner) = st.vehicles.get(&token).map(|v| v.owner.clone()) {
            st.pending_dismount.push((owner, token, actor));
        }
    }

    pub fn vehicle_phys_id(&self, token: HandleToken) -> Option<u32> {
        self.lock().vehicles.get(&token).filter(|v| v.body.is_some()).map(|v| v.phys_id)
    }

    pub fn take_throws(&self) -> Vec<Throw> {
        let mut st = self.lock();
        std::mem::take(&mut st.pending_throws).into_iter().filter_map(|(id, r)| {
            let v = st.vehicles.get(&r.token)?;
            (id.is_none_or(|id| v.body == Some(id)) && v.seats.contains(&Some(r.actor))).then_some(r)
        }).collect()
    }

    pub(super) fn throw_way(&self, owner: &OwnerScope, token: HandleToken, actor: u32, velocity: [f32; 3]) -> Result<[f32; 3], String> {
        {
            let st = self.lock();
            if !st.vehicles.get(&token).is_some_and(|v| &v.owner == owner) {
                return Err("vehicle unavailable".into());
            }
            if st.coop_guest_mode && actor != PLAYER_REF {
                return Err("only the host throws someone else".into());
            }
        }
        let lanes = self.throw_lanes(token, actor, velocity)?;
        lanes
            .iter()
            .find(|lane| crate::codemod_p2b::lent_throw_lane_open(lane))
            .map(|lane| lane.velocity)
            .ok_or_else(|| "blocked: no room beside the vehicle".into())
    }
}

impl Phase2dState {
    pub(super) fn ask_throw(&mut self, throw: Throw) {
        self.pending_throws.retain(|(_, t)| t.actor != throw.actor);
        if self.pending_throws.len() < MAX_PENDING_DISMOUNTS {
            let id = self.vehicles.get(&throw.token).and_then(|v| v.body);
            self.pending_throws.push((id, throw));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(seats: Vec<Option<u32>>) -> LiveVehicle {
        let mut spec = super::super::tests::sample_spec(false);
        let mut right = spec.seats[0];
        right.local_pos[0] = 16.0;
        spec.seats.truncate(1);
        spec.seats.push(right);
        let owner = super::super::tests::owner("m");
        let token = HandleToken::new(7).unwrap();
        let mut v = LiveVehicle::fresh(owner, token, 9, None, "buggy".into(), spec, ([100.0, 0.0, 50.0], [0.0, 0.0, 0.0, 1.0]));
        v.last_state.linear_vel = [0.0, 1000.0, 0.0];
        v.seats = seats;
        v
    }

    #[test]
    fn a_reserved_physics_id_is_not_a_throw_collider() {
        let b = Phase2dBridge::new();
        let v = car(vec![Some(PLAYER_REF), None]);
        let token = v.token;
        b.lock().vehicles.insert(token, v);
        assert_eq!(b.vehicle_phys_id(token), None);
        b.lock().vehicles.get_mut(&token).unwrap().body = Some(PhysState::default().instance);
        assert_eq!(b.vehicle_phys_id(token), Some(9));
    }

    #[test]
    fn a_throw_goes_to_its_side_and_turns_round_for_the_other() {
        let v = car(vec![Some(PLAYER_REF), None]);
        let lanes = v.throw_lanes(0, [-170.0, 960.0, 80.0]);
        assert_eq!(lanes.len(), 2);
        assert_eq!((lanes[0].out[0], lanes[0].velocity), (-1.0, [-170.0, 960.0, 80.0]));
        assert_eq!((lanes[1].out[0], lanes[1].velocity), (1.0, [170.0, 960.0, 80.0]));
        // Past the side of the body, whichever seat it starts from.
        assert!((lanes[0].to[0] - (100.0 - 42.0 - BESIDE)).abs() < 0.01);
        assert!((lanes[1].to[0] - (100.0 + 42.0 + BESIDE)).abs() < 0.01);
        // No sideways part: the seat's own side.
        assert_eq!(v.throw_lanes(0, [0.0, 960.0, 0.0])[0].out[0], -1.0);
        assert_eq!(v.throw_lanes(1, [0.0, 960.0, 0.0])[0].out[0], 1.0);
    }

    #[test]
    fn nobody_is_thrown_through_another_seat() {
        let v = car(vec![Some(PLAYER_REF), Some(0x99)]);
        let lanes = v.throw_lanes(0, [-170.0, 960.0, 80.0]);
        assert_eq!(lanes.len(), 1);
        assert_eq!(lanes[0].out[0], -1.0);
    }

    #[test]
    fn a_vehicle_on_its_side_still_throws_level() {
        let mut v = car(vec![Some(PLAYER_REF), None]);
        v.last_state.rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2).to_array();
        for lane in v.throw_lanes(0, [-170.0, 960.0, 80.0]) {
            assert!(lane.out[2].abs() < 1e-5 && lane.out[0].abs() > 0.99);
            assert!((lane.to[2] - lane.from[2]).abs() < 1e-3);
        }
    }
}
