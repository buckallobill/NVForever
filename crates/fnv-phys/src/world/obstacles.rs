//! Live solid mod bodies. Keep the compound's bounds in body space, including
//! collider offsets. Only project again after a corner could have moved two units.

use super::*;
use fnv_world::footprint::Footprint;

#[derive(Clone)]
pub(super) struct BodyBounds {
    pub(super) body: RigidBodyHandle,
    local: Vector,
    half: Vector,
    pose: Pose,
    footprint: Footprint,
    enabled: bool,
    /// No character steps up onto it ([`PhysWorld::set_ref_no_step`]).
    pub(super) no_step: bool,
}

impl BodyBounds {
    fn project(pose: Pose, local: Vector, half: Vector, k: f32) -> Footprint {
        let center = arr3((pose.translation + pose.rotation * local) / k);
        let axes = [Vector::X, Vector::Y, Vector::Z].map(|v| pose.rotation * v);
        let x = Vector::new(axes[0].x, axes[0].y, 0.0).try_normalize().unwrap_or(Vector::X);
        let y = Vector::new(-x.y, x.x, 0.0);
        let half = [x, y, Vector::Z].map(|v| {
            (axes[0].dot(v).abs() * half.x + axes[1].dot(v).abs() * half.y + axes[2].dot(v).abs() * half.z) / k
        });
        Footprint { center, x: [x.x, x.y], half }
    }
}

impl PhysWorld {
    /// Opt in only object collision, never terrain, interior shells or targeting proxies.
    pub fn track_npc_obstacle_ref(&mut self, id: u32) {
        if let Some(bodies) = self.refs.get(&id).cloned() {
            for body in bodies {
                self.track_npc_obstacle(body);
            }
        }
    }

    pub(crate) fn track_npc_obstacle(&mut self, body: RigidBodyHandle) {
        self.npc_obstacles.retain(|o| o.body != body);
        let b = &self.w.bodies[body];
        let mut lo = Vector::splat(f32::INFINITY);
        let mut hi = -lo;
        for &h in b.colliders() {
            let c = &self.w.colliders[h];
            if c.is_sensor() {
                continue;
            }
            let Some(relative) = c.position_wrt_parent() else { continue };
            let bounds = c.shape().compute_aabb(relative);
            lo = lo.min(bounds.mins);
            hi = hi.max(bounds.maxs);
        }
        if lo.is_finite() {
            let (local, half) = ((lo + hi) * 0.5, (hi - lo) * 0.5);
            let pose = *b.position();
            let footprint = BodyBounds::project(pose, local, half, self.k);
            self.npc_obstacles.push(BodyBounds { body, local, half, pose, footprint, enabled: false, no_step: false });
            self.sync_npc_solid(body);
        }
    }

    /// A script can disable the collision or move it to a layer actors ignore.
    pub(crate) fn sync_npc_solid(&mut self, body: RigidBodyHandle) {
        if let Some(o) = self.npc_obstacles.iter_mut().find(|o| o.body == body) {
            let ignored = crate::layers::character_ignores().union(crate::layers::actor_volumes());
            o.enabled = self.w.bodies[body].colliders().iter().any(|&h| {
                let c = &self.w.colliders[h];
                let owner = Owner::decode(c.user_data);
                let actor_only = matches!(owner, Some(Owner::Ref { layer, .. }) if crate::layers::actor_only().contains(layer));
                // A rig's box stops no body, but is still where NPCs should not walk.
                let rig = c.user_data & (crate::rig_collision::TARGET | crate::rig_collision::RIG_BOX) != 0;
                c.is_enabled() && !c.is_sensor() && (actor_only || rig || c.collision_groups() != crate::actors::NO_CONTACTS)
                    && crate::character::solid_owner(owner, ignored, false)
            });
        }
    }

    /// Whether a tracked reference stops every character's step up, the player's too: it is
    /// walked against and along, never up. A jump still lands on it. Off unless set.
    pub fn set_ref_no_step(&mut self, id: u32, on: bool) {
        let Some(bodies) = self.refs.get(&id) else { return };
        for o in self.npc_obstacles.iter_mut().filter(|o| bodies.contains(&o.body)) {
            o.no_step = on;
        }
    }

    /// A [`Self::set_ref_no_step`] body is within `radius` of the way `from` - `to`.
    pub(crate) fn no_step_near(&self, from: [f32; 3], to: [f32; 3], radius: f32, height: f32) -> bool {
        // Beside it already counts on the way out too: that can lead into another part of it.
        self.npc_obstacles.iter().any(|o| o.no_step && o.enabled
            && (o.footprint.blocks(from, from, radius, height) || o.footprint.blocks(from, to, radius, height)))
    }

    pub(crate) fn no_step_hit(&self, hit: ColliderHandle) -> bool {
        let body = self.w.colliders.get(hit).and_then(|c| c.parent());
        self.npc_obstacles.iter().any(|o| o.no_step && o.enabled && Some(o.body) == body)
    }

    /// The level normals of the [`Self::set_ref_no_step`] bodies' sides among `hits`.
    pub(crate) fn no_step_sides(&self, hits: &[rapier3d::control::CharacterCollision], walkable: f32) -> Vec<Vector> {
        hits.iter()
            .filter(|h| h.hit.normal1.z.abs() < walkable && self.no_step_hit(h.handle))
            .filter_map(|h| Vector::new(h.hit.normal1.x, h.hit.normal1.y, 0.0).try_normalize())
            .collect()
    }

    pub fn refresh_npc_obstacles(&mut self) {
        for o in &mut self.npc_obstacles {
            let pose = *self.w.bodies[o.body].position();
            if pose == o.pose {
                continue;
            }
            let dot = pose.rotation.dot(o.pose.rotation);
            let turn = 2.0 * (1.0 - dot * dot).max(0.0).sqrt() * (o.local.abs() + o.half).length();
            if (pose.translation - o.pose.translation).length() + turn > 2.0 * self.k {
                o.pose = pose;
                o.footprint = BodyBounds::project(pose, o.local, o.half, self.k);
            }
        }
    }

    pub(crate) fn vehicle_target(&self, owner: Option<Owner>) -> bool {
        matches!(owner, Some(Owner::Ref { form_id, .. }) if self.vehicles.values().any(|v| v.own_refs.contains(&form_id)))
    }

    pub fn npc_support_blocked(&self, owner: Owner) -> bool {
        self.vehicle_target(Some(owner)) || self.npc_obstacles.iter().any(|o| {
            o.enabled && Owner::decode(self.w.bodies[o.body].user_data) == Some(owner)
        })
    }

    pub fn npc_obstacles(&self) -> impl Iterator<Item = Footprint> + '_ {
        self.npc_obstacles.iter().filter(|o| o.enabled).map(|o| o.footprint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CharacterInput, CharacterParams};

    #[test]
    fn npc_obstacle_tracks_compound_rotation_accumulated_motion_and_removal() {
        let mut w = PhysWorld::new(PhysParams::default());
        assert!(w.add_kinematic_boxes(7, [0.0; 3], &[
            ([-30.0, 0.0, 10.0], [30.0, 8.0, 10.0]),
            ([30.0, 0.0, 10.0], [30.0, 8.0, 10.0]),
        ]));
        w.track_npc_obstacle_ref(7);
        let first = w.npc_obstacles().next().unwrap();
        let pose = |w: &mut PhysWorld, x, yaw| {
            let p = RefPose { form_id: 7, position: [x, 0.0, 0.0], rotation: fnv_world::transform::axis(2, yaw), scale: 1.0 };
            assert!(w.pose_ref_object(&p, 0, &Iso::IDENTITY, &Iso::IDENTITY));
            w.refresh_npc_obstacles();
            w.npc_obstacles().next().unwrap()
        };
        assert_eq!(pose(&mut w, 1.0, 0.0), first);
        assert!(pose(&mut w, 3.0, 0.0).center[0] > 2.9);
        let turned = pose(&mut w, 3.0, std::f32::consts::FRAC_PI_2);
        assert!(turned.x[1].abs() > 0.99 && turned.half[0] > 59.9);
        w.set_ref_keyframed_solid(7, false);
        assert_eq!(w.npc_obstacles().count(), 0);
        w.set_ref_keyframed_solid(7, true);
        assert_eq!(w.npc_obstacles().count(), 1);
        assert!(w.set_script_collision(7, false) > 0);
        assert_eq!(w.npc_obstacles().count(), 0);
        assert!(w.set_script_collision(7, true) > 0);
        assert!(w.set_script_layer(7, 0, crate::layers::TRIGGER));
        assert_eq!(w.npc_obstacles().count(), 0);
        assert!(w.set_script_layer(7, 0, crate::layers::STATIC));
        assert_eq!(w.npc_obstacles().count(), 1);
        assert!(w.remove_ref(7));
        assert_eq!(w.npc_obstacles().count(), 0);
    }

    #[test]
    fn npc_obstacle_below_step_height_is_not_a_stair() {
        let mut w = PhysWorld::new(PhysParams::default());
        assert!(w.add_static_box(1, [0.0, 0.0, -10.0], [500.0, 500.0, 10.0]));
        assert!(w.add_static_box(2, [100.0, 0.0, 8.0], [40.0, 80.0, 8.0]));
        w.track_npc_obstacle_ref(2);
        let mut c = w.add_character(3, CharacterParams::default(), [0.0, 0.0, 1.0]);
        c.avoid_mod_bodies = true;
        let walk = CharacterInput { velocity: [100.0, 0.0], ..Default::default() };
        for _ in 0..90 {
            w.move_character(&mut c, walk);
            w.step();
            assert!(c.feet[2] < 5.0);
        }
        assert!(c.feet[0] > 20.0 && c.feet[0] < 40.0);
        assert!(w.remove_ref(2));
        for _ in 0..60 {
            w.move_character(&mut c, walk);
            w.step();
        }
        assert!(c.feet[0] > 90.0);
    }

    /// A parked bike: a low narrow frame with a higher tank behind the wheel.
    fn bike(w: &mut PhysWorld) {
        assert!(w.add_static_box(1, [0.0, 0.0, -10.0], [500.0, 500.0, 10.0]));
        assert!(w.add_kinematic_boxes(2, [150.0, 0.0, 0.0], &[
            ([0.0, 0.0, 23.1], [77.0, 10.5, 23.1]),
            ([-31.5, 0.0, 51.8], [28.0, 11.2, 14.0]),
            ([-33.25, 0.0, 70.7], [8.75, 28.0, 6.3]),
        ]));
        w.track_npc_obstacle_ref(2);
        w.set_ref_no_step(2, true);
    }

    fn run(w: &mut PhysWorld, from: [f32; 3], velocity: [f32; 2]) -> (Vec<f32>, [f32; 3]) {
        let mut c = w.add_character(3, CharacterParams::default(), from);
        let mut z = Vec::new();
        for _ in 0..180 {
            w.move_character(&mut c, CharacterInput { velocity, ..Default::default() });
            w.step();
            z.push(c.feet[2]);
        }
        (z, c.feet)
    }

    #[test]
    fn leaving_the_compound_bounds_can_still_meet_a_low_part() {
        let mut w = PhysWorld::new(PhysParams::default());
        assert!(w.add_static_box(1, [0., 0., -10.], [500., 500., 10.]));
        assert!(w.add_kinematic_boxes(2, [0.; 3], &[
            ([-100., 0., 8.], [30., 200., 8.]),
            ([100., 0., 8.], [30., 200., 8.]),
        ]));
        w.track_npc_obstacle_ref(2);
        w.set_ref_no_step(2, true);
        let start = [55., 0., 1.];
        assert!(w.no_step_near(start, [57., 0., 1.], 44.5, CharacterParams::default().height));
        let (z, end) = run(&mut w, start, [120., 0.]);
        assert!(z.iter().all(|&h| h < 5.) && end[0] < 70., "{end:?}");
    }

    #[test]
    fn nobody_steps_up_a_no_step_body() {
        // Head on and beside the middle, walking and running: from the front it stays down.
        for speed in [90.0, 300.0] {
            for y in [0.0, 6.0, 14.0] {
                let mut w = PhysWorld::new(PhysParams::default());
                bike(&mut w);
                let (z, feet) = run(&mut w, [0.0, y, 1.0], [speed, 0.0]);
                assert!(z.iter().all(|&z| z < 5.0), "{speed} {y}: up to {}", z.iter().fold(0.0f32, |a, &b| a.max(b)));
                assert!(feet[0] > 40.0, "{speed} {y}: it reached the wheel, {feet:?}");
                if y == 0.0 {
                    assert!(feet[0] < 73.0, "{speed}: crossed the wheel, {feet:?}");
                }
            }
        }
        // From either side, slanting along it: it slides past its end and does not climb.
        for side in [-1.0, 1.0] {
            // It never stands still there: every step takes it on.
            let mut w = PhysWorld::new(PhysParams::default());
            bike(&mut w);
            let mut c = w.add_character(3, CharacterParams::default(), [150.0, 80.0 * side, 1.0]);
            let mut held = Vec::new();
            for step in 0..60 {
                let x = c.feet[0];
                w.move_character(&mut c, CharacterInput { velocity: [150.0, -150.0 * side], ..Default::default() });
                w.step();
                if c.feet[0] - x < 0.5 {
                    held.push((step, c.feet));
                }
            }
            assert!(held.len() < 6, "{side}: held in {} steps of 60: {held:?}", held.len());
            let mut w = PhysWorld::new(PhysParams::default());
            bike(&mut w);
            let (z, feet) = run(&mut w, [150.0, 80.0 * side, 1.0], [150.0, -150.0 * side]);
            assert!(z.iter().all(|&z| z < 5.0), "{side}: up to {}", z.iter().fold(0.0f32, |a, &b| a.max(b)));
            assert!(feet[0] > 250.0, "{side}: held at its side, {feet:?}");
        }
    }

    #[test]
    fn a_kerb_beside_a_no_step_body_is_still_a_step() {
        let mut w = PhysWorld::new(PhysParams::default());
        bike(&mut w);
        assert!(w.add_static_box(4, [300.0, -140.0, 6.0], [200.0, 100.0, 6.0]));
        // Along the bike's side, up the kerb that starts beside its middle.
        let (z, _) = run(&mut w, [-90.0, -54.0, 1.0], [120.0, 0.0]);
        assert!(z.last().is_some_and(|&z| z > 11.0), "{:?}", z.last());
    }
}
