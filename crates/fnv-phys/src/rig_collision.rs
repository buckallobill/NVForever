//! Pose-driven primitives. Actor contacts use the controller predicate, while
//! world contacts use Rapier's solver. No synthetic reference IDs are needed.
use crate::{convert::vec3, world::PhysWorld};
use rapier3d::{
    math::{Pose, Rotation, Vector},
    prelude::*,
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geometry {
    Sphere(f32),
    Capsule(f32, f32),
    Box([f32; 3]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Primitive {
    pub geometry: Geometry,
    pub pos: [f32; 3],
    pub rot: [f32; 4],
    pub actors: bool,
    pub world: bool,
    pub ignore: Arc<[u32]>,
}

pub(crate) struct Live {
    pub(crate) body: RigidBodyHandle,
    sample: Primitive,
}

// The low byte is outside Owner's tags. Index is local to this physics world.
pub(crate) const TARGET: u128 = 1 << 127;
const TAG: u128 = 0x524947ff;
pub(crate) fn blocks(rigs: &[Live], data: u128, actor: u32) -> Option<bool> {
    if data & TARGET != 0 {
        return Some(false);
    }
    if data & 0xffff_ffff != TAG {
        return None;
    }
    let s = &rigs.get((data >> 32) as usize)?.sample;
    Some(s.actors && !s.ignore.contains(&actor))
}

impl PhysWorld {
    /// Network stand-ins receive target feet directly, bypassing plan_move.
    /// Sweep only the rig primitives, preserving peer authority over terrain.
    pub fn sweep_rig_actor(
        &self,
        id: u32,
        from: [f32; 3],
        to: [f32; 3],
        crouched: bool,
    ) -> [f32; 3] {
        use rapier3d::parry::query::{DefaultQueryDispatcher, QueryDispatcher, ShapeCastOptions};
        let delta = vec3(to) - vec3(from);
        if self.rig_bodies.is_empty() || delta.length_squared() < 1e-8 || !delta.is_finite() {
            return to;
        }
        let p = crate::CharacterParams::default();
        let height = if crouched {
            p.height * crate::character::CROUCH_HEIGHT_SCALE
        } else {
            p.height
        };
        let center = (vec3(from) + Vector::Z * (height * 0.5)) * self.k;
        let actor = SharedShape::capsule_z((height * 0.5 - p.radius) * self.k, p.radius * self.k);
        let mut fraction = 1.0_f32;
        for live in &self.rig_bodies {
            if !live.sample.actors || live.sample.ignore.contains(&id) {
                continue;
            }
            let body = &self.w.bodies[live.body];
            let pose = body.position();
            let shape = self.w.colliders[body.colliders()[0]].shape();
            let options = ShapeCastOptions {
                max_time_of_impact: fraction,
                target_distance: p.skin * self.k,
                stop_at_penetration: false,
                compute_impact_geometry_on_penetration: false,
            };
            if let Ok(Some(hit)) = DefaultQueryDispatcher.cast_shapes(
                &pose.inv_mul(&Pose::from_translation(center)),
                pose.rotation.inverse() * (delta * self.k),
                shape,
                actor.as_ref(),
                options,
            ) {
                fraction = fraction.min(hit.time_of_impact.max(0.));
            }
        }
        crate::convert::arr3(vec3(from) + delta * fraction)
    }

    /// Reconcile one complete frame. Reuse bodies for motion and ignore edits.
    pub fn sync_rig_colliders(&mut self, samples: impl IntoIterator<Item = Primitive>) {
        let k = self.k;
        let mut len = 0;
        for (i, s) in samples.into_iter().enumerate() {
            len = i + 1;
            let [x, y, z, w] = s.rot;
            let pose = Pose::from_parts(vec3(s.pos) * k, Rotation::from_xyzw(x, y, z, w));
            if let Some(live) = self.rig_bodies.get_mut(i) {
                let body = live.body;
                if live.sample.geometry == s.geometry && live.sample.world == s.world {
                    live.sample = s;
                    if *self.w.bodies[body].position() != pose {
                        self.w.bodies[body].set_position(pose, true);
                        self.body_placed(body);
                    }
                    continue;
                }
                self.remove_body(body);
            }
            let shape = match s.geometry {
                Geometry::Sphere(r) => ColliderBuilder::ball(r * k),
                Geometry::Capsule(r, h) => ColliderBuilder::capsule_z(h * k, r * k),
                Geometry::Box([x, y, z]) => ColliderBuilder::cuboid(x * k, y * k, z * k),
            };
            let body = self.insert_body(RigidBodyBuilder::kinematic_position_based().pose(pose));
            let mask = if s.world {
                Group::ALL.difference(crate::character::CHARACTER_SOLVER)
            } else {
                Group::NONE
            };
            let groups = InteractionGroups::new(Group::ALL, mask, InteractionTestMode::And);
            self.w.insert_collider(
                shape
                    .user_data(TAG | ((i as u128) << 32))
                    .collision_groups(groups)
                    .solver_groups(groups),
                Some(body),
            );
            let live = Live { body, sample: s };
            if i == self.rig_bodies.len() {
                self.rig_bodies.push(live);
            } else {
                self.rig_bodies[i] = live;
            }
            self.mark_dirty_bodies();
        }
        while self.rig_bodies.len() > len {
            let live = self.rig_bodies.pop().unwrap();
            self.remove_body(live.body);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CharacterInput, PhysParams};

    fn wall() -> Primitive {
        Primitive {
            geometry: Geometry::Box([10., 200., 500.]),
            pos: [100., 0., 0.],
            rot: [0., 0., 0., 1.],
            actors: true,
            world: false,
            ignore: Arc::from([7]),
        }
    }

    #[test]
    fn rig_collision_blocks_only_selected_characters_and_clears() {
        for (id, actors, blocked) in [(6, true, true), (7, true, false), (6, false, false)] {
            let mut w = PhysWorld::new(PhysParams {
                gravity: 0.,
                dt: 1. / 60.,
                ..Default::default()
            });
            let mut c = w.add_character(id, Default::default(), [0.; 3]);
            w.sync_rig_colliders([Primitive {
                actors,
                world: !actors,
                ..wall()
            }]);
            w.step();
            let walk = |w: &mut PhysWorld, c: &mut crate::Character| {
                for _ in 0..60 {
                    w.move_character(
                        c,
                        CharacterInput {
                            velocity: [200., 0.],
                            ..Default::default()
                        },
                    );
                    w.step();
                }
            };
            walk(&mut w, &mut c);
            if blocked {
                assert!(c.feet[0] > 20. && c.feet[0] < 90.);
            } else {
                assert!(c.feet[0] > 120.);
            }
            let h = w.rig_bodies[0].body;
            w.sync_rig_colliders([]);
            assert!(!w.w.bodies.contains(h));
            walk(&mut w, &mut c);
            assert!(c.feet[0] > 120.);
        }
    }

    #[test]
    fn rig_collision_target_survives_for_rays_and_recovers_on_clear() {
        let mut world = PhysWorld::new(Default::default());
        let vertices = [[0., -100., -100.], [0., 100., -100.], [0., 0., 100.]];
        assert!(world.add_static_trimesh(42, &vertices, &[[0, 1, 2]]));
        let ray = |w: &mut PhysWorld, movement: bool| {
            let q = w.queries();
            let q = if movement { q.for_character(Default::default(), false) } else { q };
            q.ray([20., 0., 0.], [-1., 0., 0.], 40., &Default::default()).is_some()
        };
        assert!(ray(&mut world, true));
        world.sync_rig_colliders([wall()]);
        world.set_rig_target(42, true);
        assert!(ray(&mut world, false));
        assert!(!ray(&mut world, true));
        world.set_rig_target(42, false);
        assert!(ray(&mut world, true));
        world.sync_rig_colliders([]);
        assert!(ray(&mut world, true));
    }
    #[test]
    fn rig_collision_snapshot_has_no_orphaned_body() {
        let mut world = PhysWorld::new(Default::default());
        world.sync_rig_colliders([wall()]);
        let handle = world.rig_bodies[0].body;
        let copy = world.snapshot();
        assert!(!copy.has_rig_colliders());
        assert!(!copy.w.bodies.contains(handle));
        assert!(world.w.bodies.contains(handle));
    }
    #[test]
    fn rig_collision_world_mask_controls_dynamic_contact() {
        for world in [false, true] {
            let mut w = PhysWorld::new(Default::default());
            w.sync_rig_colliders([Primitive {
                geometry: Geometry::Box([200., 200., 10.]),
                pos: [0.; 3],
                world,
                ..wall()
            }]);
            let debris = w.spawn_debris_box([0., 0., 60.], [5.; 3], [0.; 3]).unwrap();
            for _ in 0..60 {
                w.step();
            }
            let z = w.debris_pose(debris).unwrap().0[2];
            if world {
                assert!(z > 10.);
            } else {
                assert!(z < 0.);
            }
        }
    }

    #[test]
    fn rig_collision_stand_in_sweep_respects_rider() {
        let mut w = PhysWorld::new(Default::default());
        w.sync_rig_colliders([wall()]);
        let end = [200., 0., 0.];
        let x = w.sweep_rig_actor(5, [0.; 3], end, false)[0];
        assert!((20.0..90.0).contains(&x));
        assert_eq!(w.sweep_rig_actor(7, [0.; 3], end, true), end);
    }

    #[test]
    fn rig_collision_tracks_eight_metres_per_second() {
        for hz in [30, 120] {
            let mut w = PhysWorld::new(Default::default());
            for i in 0..hz {
                let x = 8. * i as f32 / hz as f32;
                w.sync_rig_colliders([Primitive {
                    pos: [x / w.k, 0., 0.],
                    ..wall()
                }]);
                w.update_queries();
                let body = w.rig_bodies[0].body;
                assert!((w.w.bodies[body].position().translation.x - x).abs() < 0.01);
            }
        }
    }
}
