//! Host actor samples are the same ones sent to observers. A proxy belongs to
//! one solver and never moves the actor or writes a second pose to the save.
use super::*;
use crate::phys::{PhysState, StagedPhys};
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub struct RoadActor {
    pub id: u32,
    pub world: u32,
    pub feet: [f32; 3],
    pub dead: bool,
}

#[derive(Default)]
pub(super) struct Traffic {
    samples: BTreeMap<u32, RoadActor>,
    pub(super) visitors: Vec<(u32, [f32; 3])>,
    velocity: BTreeMap<u32, [f32; 3]>,
    installed: BTreeMap<(Instance, u32), fnv_phys::HitVolume>,
    pub(super) fires: BTreeMap<HandleToken, Option<u32>>,
    blasts: Vec<Detonation>,
    flashes: Vec<(u32, u32, [f32; 3])>,
}

pub(crate) struct Detonation {
    pub owner: Instance,
    pub attacker: Option<u32>,
    pub world: u32,
    pub point: [f32; 3],
    pub victims: BTreeMap<u32, [f32; 3]>,
    pub form: u32,
}

fn relative_sample(old: RoadActor, new: RoadActor, dt: f32) -> [f32; 3] {
    let d = Vec3::from_array(new.feet) - Vec3::from_array(old.feet);
    if old.world != new.world || !(0.001..=0.5).contains(&dt) || d.length() > 2000. * dt {
        return [0.; 3];
    }
    (d / dt).to_array()
}

impl Traffic {
    // Only pre_physics has the solver borrows. Preserve its removal list across a load.
    pub(super) fn reset(&mut self) {
        *self = Self { installed: std::mem::take(&mut self.installed), ..default() };
    }
}

impl Traffic {
    pub(super) fn forget(&mut self, actors: [u32; 2]) {
        for id in actors {
            self.samples.remove(&id);
            self.velocity.remove(&id);
        }
    }

    pub(super) fn approached(&self, v: &LiveVehicle, home: SavedObjectSpace) -> bool {
        if v.object.as_ref().is_some_and(|o| o.held) {
            return false;
        }
        let SavedObjectSpace::Exterior(w) = home else {
            return false;
        };
        let radius = Vec3::from_array(v.spec.half_extents).length()
            + crate::vehicle_prompt::USE_RANGE
            + 128.;
        self.visitors.iter().any(|&(world, feet)| {
            world == w
                && Vec3::from_array(feet).distance(Vec3::from_array(v.last_state.pos)) <= radius
        })
    }
}

const HELD: &str = "vehicle is held";
const PARKED: &str = "vehicle is parked outside the simulation";

impl Phase2dBridge {
    /// The network pump also runs while gameplay and physics are suspended.
    /// Leave installed volumes on the removal list until the solver is borrowed.
    pub fn end_road_session(&self) {
        let mut st = self.lock();
        if !st.hosting {
            return;
        }
        st.hosting = false;
        st.traffic.reset();
        st.doors.cancel_solo();
        st.reset_car_worlds = true;
        for v in st.vehicles.values_mut() {
            v.away = None;
            v.crossing = None;
        }
    }

    /// Bind a guest only after both the road and the seat admit the request.
    pub fn mount_guest(
        &self,
        t: HandleToken,
        seat: usize,
        peer: u8,
        actor: u32,
    ) -> Result<(), String> {
        self.check_car_boarding(t)?;
        self.engine_mount_actor(t, seat, actor)?;
        self.bind_remote_rider(t, peer, actor);
        Ok(())
    }

    /// A mod can hide the stock prompt to draw its own. Only the car's state
    /// matters here, never which prompt the host is looking at.
    pub fn car_ready_to_board(&self, t: HandleToken) -> bool {
        self.check_car_boarding(t).is_ok()
    }

    /// Host only. Explain a missing seat candidate without waking a parked car.
    pub fn inactive_car_reason(&self, matches: impl Fn(u64) -> bool) -> Option<&'static str> {
        self.lock().vehicles.values().find_map(|v| {
            let reason = if v.object.as_ref().is_some_and(|o| o.held) {
                HELD
            } else if v.parked {
                PARKED
            } else {
                return None;
            };
            matches(v.token.get()).then_some(reason)
        })
    }

    fn check_car_boarding(&self, t: HandleToken) -> Result<(), &'static str> {
        let st = self.lock();
        let v = st.vehicles.get(&t).ok_or("vehicle not found")?;
        if v.object.as_ref().is_some_and(|o| o.held) {
            return Err(HELD);
        }
        if st.traffic.fires.contains_key(&t) {
            return Err("vehicle is on fire");
        }
        if st.doors.frozen(t) {
            return Err("vehicle is crossing a gate");
        }
        if v.parked {
            return Err(PARKED);
        }
        if v.body.is_none() {
            return Err("vehicle physics is not ready");
        }
        Ok(())
    }

    pub fn visible_car_ids(&self) -> Vec<u64> {
        let st = self.lock();
        st.vehicles.values().filter(|v| !st.hidden(v) && !v.parked).filter_map(|v| v.coop_net).collect()
    }
    pub fn road_actors(&self, actors: impl IntoIterator<Item = RoadActor>, visitors: Vec<(u32, [f32; 3])>, dt: f32) {
        let mut st = self.lock();
        let t = &mut st.traffic;
        t.visitors = visitors;
        let previous = std::mem::take(&mut t.samples);
        t.velocity.clear();
        for a in actors {
            if a.id == PLAYER_REF || !Vec3::from_array(a.feet).is_finite() { continue; }
            if let Some(old) = previous.get(&a.id) {
                t.velocity.insert(a.id, relative_sample(*old, a, dt));
            }
            t.samples.insert(a.id, a);
        }
    }

    pub(crate) fn road_velocity(&self, id: Instance, actor: u32) -> Option<[f32; 3]> {
        let st = self.lock();
        st.traffic.installed.get(&(id, actor))?;
        st.traffic.velocity.get(&actor).copied()
    }

    pub fn take_road_flashes(&self) -> Vec<(u32, u32, [f32; 3])> {
        std::mem::take(&mut self.lock().traffic.flashes)
    }

    pub(crate) fn take_detonations(&self) -> Vec<Detonation> {
        std::mem::take(&mut self.lock().traffic.blasts)
    }

    /// Host-authored position and dimensions. A guest's local synthetic ref is
    /// meaningless here and the host need never have drawn this vehicle.
    pub fn road_target(&self, net: u64, world: u32, point: [f32; 3]) -> Option<[f32; 3]> {
        let st = self.lock();
        let v = st.vehicles.get(&HandleToken::new(net)?)?;
        if st.coop_guest_mode || !v.shared() || st.home_space(v) != Some(SavedObjectSpace::Exterior(world))
            || v.object.as_ref().is_some_and(|o| o.held) { return None; }
        let pose = v.solved_pose()?;
        let local = Quat::from_array(pose.rot).inverse()
            * (Vec3::from_array(point) - Vec3::from_array(pose.pos));
        if !local.is_finite() {
            return None;
        }
        let near = |p: Vec3, half: [f32; 3]| {
            let half = Vec3::from_array(half);
            p.distance(p.clamp(-half, half)) <= 70.
        };
        (near(local, v.spec.half_extents)
            || st.shot_boxes(v).is_some_and(|boxes| {
                boxes
                    .iter()
                    .any(|b| near(local - Vec3::from_array(b.center), b.half_extents))
            }))
        .then_some(pose.pos)
    }
}

impl Phase2dState {
    pub(super) fn sync_road_actors(&mut self, main: &mut PhysState, mut stage: Option<&mut StagedPhys>, hosting: bool) {
        let t = &mut self.traffic;
        for ((id, actor), old) in std::mem::take(&mut t.installed) {
            if let Some(p) = main.owner_mut(stage.as_deref_mut(), id) {
                if p.world.actor_volume(actor) == Some(old) { p.world.remove_actor_volume(actor); }
            }
        }
        if !hosting {
            t.reset();
            return;
        }
        let seated: BTreeSet<_> = self.vehicles.values().flat_map(|v| v.seats.iter().flatten().copied()).collect();
        for a in t.samples.values() {
            if seated.contains(&a.id) || self.attachments.occupied(a.id) { continue; }
            let params = crate::phys::npc_params(main.actor_heights.get(&a.id).copied());
            let loc = crate::Location { world: a.world, interior: None };
            let p = if main.location() == loc {
                &mut *main
            } else if let Some(p) = main.other_worlds(stage.as_deref_mut()).find(|p| p.location() == loc && p.cars_active()) {
                p
            } else { continue };
            if !p.ready_at(a.feet) || p.npcs.contains_key(&a.id) || p.world.actor_volume(a.id).is_some() { continue; }
            let volume = fnv_phys::HitVolume { feet: a.feet, height: params.height, radius: params.radius, dead: a.dead };
            p.world.set_actor_volume(a.id, volume);
            t.installed.insert((p.instance, a.id), volume);
        }
    }

    pub(super) fn vehicle_area(
        &mut self,
        owner: &OwnerScope,
        token: HandleToken,
        action: &str,
        form: u32,
    ) -> Option<String> {
        if !self.hosting && !self.coop_guest_mode {
            return None;
        }
        let v = self.vehicles.get(&token).filter(|v| &v.owner == owner)?;
        let home = self.home_space(v).or(self.doors.here)?;
        let key = match home {
            SavedObjectSpace::Exterior(w) => format!("w{w}"),
            SavedObjectSpace::Interior(c) => format!("i{c}"),
        };
        let here = if form != 0 && action == "GetVehicleArea" {
            self.traffic.samples.get(&form).map_or(Some(home) == self.doors.here, |a| home == SavedObjectSpace::Exterior(a.world))
        } else { Some(home) == self.doors.here };
        let result = format!("{key}|{}", u8::from(here));
        if action == "GetVehicleArea" { return Some(result); }
        if self.coop_guest_mode || v.object.as_ref().is_some_and(|o| o.held) { return None; }
        match action {
            "BeginVehicleFire" => {
                // The shooter is scoped to the callback. A scripted fire without
                // a shooter belongs to the driver at ignition, even after ejection.
                let by = (form != 0).then_some(form).or_else(|| {
                    v.spec
                        .seats
                        .iter()
                        .zip(&v.seats)
                        .find(|(s, _)| s.role == fnv_codemod::phase2d::SeatRole::Driver)
                        .and_then(|(_, id)| *id)
                });
                self.traffic.fires.entry(token).or_insert(by);
            }
            "EndVehicleFire" => { self.traffic.fires.remove(&token); }
            "DetonateVehicle" if !here && form != 0 => {
                let SavedObjectSpace::Exterior(world) = home else { return None };
                let pose = v.solved_pose()?;
                let (owner, point) = (pose.owner, pose.pos);
                let attacker = self.traffic.fires.remove(&token)?;
                let mut victims: BTreeMap<_, _> = self.traffic.samples.values()
                    .filter(|a| a.world == world && !a.dead).map(|a| (a.id, a.feet)).collect();
                for car in self.vehicles.values().filter(|c| self.home_space(c) == Some(home)) {
                    let Some(pose) = car.solved_pose() else { continue };
                    for (seat, actor) in car.spec.seats.iter().zip(&car.seats) {
                        if let Some(id) = actor.filter(|&id| id != PLAYER_REF) {
                            victims.insert(id, transform_point(pose.pos, pose.rot, seat.local_pos));
                        }
                    }
                }
                self.traffic.flashes.push((world, form, point));
                self.traffic.blasts.push(Detonation {
                    owner,
                    attacker,
                    world,
                    point,
                    victims,
                    form,
                });
            }
            _ => return None,
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn away_relative_speed_never_spans_an_arrival() {
        let a = RoadActor { id: 10, world: 1, feet: [0.; 3], dead: false };
        let b = RoadActor { feet: [10., 0., 0.], ..a };
        assert_eq!(relative_sample(a, b, 0.125), [80., 0., 0.]);
        assert_eq!(relative_sample(a, RoadActor { world: 2, ..b }, 0.125), [0.; 3]);
        assert_eq!(relative_sample(a, b, 0.), [0.; 3]);
    }
}
