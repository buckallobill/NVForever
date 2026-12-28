//! What code mods put into a world goes with the player when the player goes on in another
//! one (`nvf-play`'s places). Its owners write to the player's world only, so anything left
//! behind would stand in the old place for good.

use super::*;
use std::ops::Range;

impl PhysWorld {
    /// Make the references `ids` here what they are in `from`. Moving bodies and boxes that
    /// only queries meet leave `from`. With `ground_stays` plain static bodies stay there as
    /// well: a mod's ramp still carries who drives on it.
    pub fn take_over_refs(&mut self, from: &mut PhysWorld, ids: Range<u32>, ground_stays: bool) {
        let here: Vec<u32> = self.refs.range(ids.clone()).map(|(&id, _)| id).collect();
        for id in here {
            self.remove_ref(id);
        }
        let there: Vec<u32> = from.refs.range(ids).map(|(&id, _)| id).collect();
        for id in there {
            self.copy_ref(from, id);
            if !(ground_stays && from.is_plain_ground(id)) {
                from.remove_ref(id);
            }
        }
        for world in [&mut *self, from] {
            let colliders = &world.w.colliders;
            world.rig_boxes.retain(|(_, h)| colliders.contains(*h));
        }
    }

    /// Take over the gravity a script gave the moving bodies of `from`.
    pub fn take_over_gravity(&mut self, from: &PhysWorld) {
        self.w.gravity = from.w.gravity;
    }

    fn is_plain_ground(&self, id: u32) -> bool {
        use crate::rig_collision::{QUERY_SHELL, RIG_BOX, TARGET};
        !self.keyframed.contains_key(&id)
            && self.refs.get(&id).into_iter().flatten().all(|&b| {
                self.w.bodies.get(b).is_some_and(|b| {
                    b.is_fixed()
                        && b.colliders().iter().all(|&h| {
                            self.w.colliders.get(h).is_some_and(|c| c.user_data & (QUERY_SHELL | RIG_BOX | TARGET) == 0)
                        })
                })
            })
    }

    fn copy_ref(&mut self, from: &PhysWorld, id: u32) {
        let Some(bodies) = from.refs.get(&id) else { return };
        for (i, &old) in bodies.iter().enumerate() {
            let Some(body) = from.w.bodies.get(old) else { continue };
            let new = self.insert_body(body.clone());
            for &h in body.colliders() {
                let Some(collider) = from.w.colliders.get(h) else { continue };
                let copy = self.w.insert_collider(collider.clone(), Some(new));
                if let Some(m) = from.materials.get(&h) {
                    self.materials.insert(copy, m.clone());
                }
                if let Some(&s) = from.shells.get(&h) {
                    self.shells.insert(copy, s);
                }
                if from.rig_boxes.contains(&(id, h)) {
                    self.rig_boxes.push((id, copy));
                }
            }
            self.refs.entry(id).or_default().push(new);
            let node = from.ref_nodes.get(&id).and_then(|n| n.get(i).cloned()).flatten();
            self.ref_nodes.entry(id).or_default().push(node);
            if from.keyframed.get(&id).is_some_and(|k| k.contains(&old)) {
                self.keyframed.entry(id).or_default().push(new);
            }
            if let Some(o) = from.npc_obstacles.iter().find(|o| o.body == old) {
                self.track_npc_obstacle(new);
                if let Some(copy) = self.npc_obstacles.iter_mut().find(|o| o.body == new) {
                    copy.no_step = o.no_step;
                }
            }
        }
        self.mark_dirty(DirtyBy::Bodies);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_shapes_leave_and_ground_stays_until_its_owner_takes_it_away() {
        const IDS: Range<u32> = 100..200;
        let (mut a, mut b) = (PhysWorld::new(PhysParams::default()), PhysWorld::new(PhysParams::default()));
        let tri = [[0., 0., 0.], [50., 0., 0.], [0., 50., 0.]];
        assert!(a.add_static_box(50, [0.; 3], [10.; 3]));
        assert!(a.add_static_box(100, [300., 0., 0.], [10.; 3]));
        assert!(a.add_kinematic_box(101, [600., 0., 0.], [10.; 3]));
        a.track_npc_obstacle_ref(101);
        a.set_ref_no_step(101, true);
        assert!(a.add_query_trimesh(102, &tri, &[[0, 1, 2]]));
        assert!(a.set_rig_box(103, [900., 0., 0.], 0., [0.; 3], [10.; 3]));
        assert!(a.set_body_material(103, Some(7)));
        assert!(b.add_static_box(150, [0.; 3], [10.; 3]));

        b.take_over_refs(&mut a, IDS, true);
        assert_eq!(a.ref_ids().collect::<Vec<_>>(), [50, 100]);
        assert_eq!(b.ref_ids().collect::<Vec<_>>(), [100, 101, 102, 103]);
        assert_eq!((a.npc_obstacles.len(), b.npc_obstacles.len()), (0, 2));
        assert!(b.npc_obstacles.iter().any(|o| o.no_step));
        assert_eq!((a.rig_boxes.len(), b.rig_boxes.len()), (0, 1));
        assert_eq!(b.material_of(b.rig_boxes[0].1, 0), Some(7));
        b.update_queries();
        let hit = b.queries().ray([600., 0., 100.], [0., 0., -1.], 200., &Filter::default()).expect("the moved box");
        assert!((hit.point[2] - 10.).abs() < 0.1, "{:?}", hit.point);
        assert!(b.ref_object_keyframed(101, 0));

        // The mod takes its ground away in the other place. Back here it is gone too.
        assert!(b.remove_ref(100));
        a.take_over_refs(&mut b, IDS, true);
        assert_eq!(a.ref_ids().collect::<Vec<_>>(), [50, 101, 102, 103]);
        assert_eq!(b.ref_ids().count(), 0);
        // Without ground to leave, everything goes.
        assert!(a.add_static_box(104, [0.; 3], [10.; 3]));
        b.take_over_refs(&mut a, IDS, false);
        assert_eq!(a.ref_ids().collect::<Vec<_>>(), [50]);
    }
}
