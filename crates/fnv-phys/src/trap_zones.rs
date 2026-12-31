//! Volumes that loose objects cross (the traps' triggers: pressure plates, bear traps,
//! tripwires; docs/spec-notes/traps.md §1.1, #10030).
//!
//! The engine asks once a frame which bodies overlap a trap's volume. Between two frames
//! several fixed steps may run, and within one step a fast body moves further than a
//! tripwire's box is thick, so a body can cross a volume, or touch a plate and bounce off
//! it, and be clear of it on every frame. So each step also tests the way each moving body
//! went in it: its colliders swept from their pose before the step (`crate::drawn` keeps
//! it) to their place after it, without the turn made meanwhile [design]. A body that
//! overlapped the volume before the step did not come from outside: it is not reported.
//!
//! Bodies on collision layer 10 are not looked at ([`layer_sets_off_traps`]).
//!
//! Nothing here acts on the simulation, and with no volumes set nothing runs.

use std::collections::BTreeSet;

use fnv_collide::{Iso, Shape};
use rapier3d::math::Pose;
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::prelude::*;

use crate::world::{probe, Filter, Owner, PhysParams, PhysWorld, RefPose};

/// What happened at the volumes since the last [`PhysWorld::take_zone_events`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZoneEvents {
    /// (volume's reference, body's reference): the body came into the volume from outside
    /// during a step, whether or not it is still in it.
    pub crossed: BTreeSet<(u32, u32)>,
    /// References whose moving bodies were added to the world (their cell was loaded, they
    /// were enabled or dropped), not built again for a move or a scale.
    pub arrived: BTreeSet<u32>,
}

/// Whether a loose body on `layer` in its own model sets off traps: on layer 10 (props: a
/// coffee mug, a tin can, a brahmin skull) it never does, on layers 4 (clutter) and 5
/// (weapons) it does every time [observed: p75a_items_on_traps_10030,
/// p75b_items_on_traps_by_layer_10030: 0 of 30 and 36 of 36]. The other layers were not
/// measured and set them off [hypothesis].
pub fn layer_sets_off_traps(layer: u8) -> bool {
    layer != crate::layers::PROPS
}

#[derive(Clone, Default)]
pub(crate) struct Zones {
    /// What the volumes were built from, so that setting the same ones is free.
    set: Vec<(u32, Shape, Iso)>,
    built: Vec<(u32, Pose, SharedShape, Aabb)>,
    pub(crate) events: ZoneEvents,
}

impl Zones {
    pub(crate) fn any(&self) -> bool {
        !self.built.is_empty()
    }
}

impl PhysWorld {
    /// Watch these volumes (reference, convex shape, place) from the next step on, in
    /// place of the ones before. One whose shape cannot be built is left out.
    pub fn set_zones(&mut self, zones: Vec<(u32, Shape, Iso)>) {
        if self.zones.set == zones {
            return;
        }
        let k = self.k;
        self.zones.built = zones
            .iter()
            .filter_map(|(r, shape, at)| {
                let (pose, shape) = probe(shape, at, k).ok()?;
                let aabb = shape.compute_aabb(&pose);
                Some((*r, pose, shape, aabb))
            })
            .collect();
        self.zones.set = zones;
        if !self.zones.any() {
            self.zones.events = ZoneEvents::default();
        }
    }

    /// What happened at the volumes since the last call.
    pub fn take_zone_events(&mut self) -> ZoneEvents {
        std::mem::take(&mut self.zones.events)
    }

    /// Reference `item` came into the volume of `trap` in another player's game (co-op, a
    /// guest's item, #10904): it crossed it here too. False when `trap` has no volume here.
    pub fn crossed_elsewhere(&mut self, trap: u32, item: u32) -> bool {
        let known = self.zones.built.iter().any(|z| z.0 == trap);
        if known {
            self.zones.events.crossed.insert((trap, item));
        }
        known
    }

    /// Whether body `object` of reference `form_id` can set off a trap, by the layer its
    /// own model gives it ([`layer_sets_off_traps`]), whatever a script has made of it
    /// since. A body this world knows no such layer of can.
    pub fn sets_off_traps(&self, form_id: u32, object: u16) -> bool {
        !self.off_traps.contains(&(form_id, object))
    }

    /// Reference `form_id` was built again in place (moved, rescaled): not an arrival.
    pub fn not_arrived(&mut self, form_id: u32) {
        self.zones.events.arrived.remove(&form_id);
    }

    /// Reference `form_id`, whose bodies are to be added next, fell where it will lie in
    /// another player's game (co-op, a guest's drop, #10031): in a volume it has come into
    /// it, so it is not an arrival. It holds for the next adding only, and only until
    /// [`Self::not_fallen`].
    pub fn will_have_fallen(&mut self, form_id: u32) {
        self.fallen.insert(form_id);
    }

    /// Reference `form_id` was to be added now and may have got no body (its cell is not
    /// loaded): one it gets later is an arrival as any other's. Whether it was told to have
    /// fallen and got none.
    pub fn not_fallen(&mut self, form_id: u32) -> bool {
        self.fallen.remove(&form_id)
    }

    /// The step just made: which moving bodies came into a volume (module notes).
    pub(crate) fn cross_zones(&mut self) {
        if !self.zones.any() {
            return;
        }
        let dispatcher = self.w.narrow_phase.query_dispatcher();
        let options = ShapeCastOptions { max_time_of_impact: 1.0, stop_at_penetration: true, ..Default::default() };
        let mut crossed = Vec::new();
        for (h, from) in self.before.poses() {
            let Some(body) = self.w.bodies.get(*h).filter(|b| b.is_enabled()) else { continue };
            let Some(Owner::Ref { form_id, object, .. }) = Owner::decode(body.user_data) else { continue };
            if !self.sets_off_traps(form_id, object) {
                continue;
            }
            let motion = body.position().translation - from.translation;
            for c in body.colliders() {
                let Some(c) = self.w.colliders.get(*c).filter(|c| c.is_enabled() && !c.is_sensor()) else { continue };
                let start = *from * c.position_wrt_parent().copied().unwrap_or(Pose::IDENTITY);
                let way = c.shape().compute_swept_aabb(&start, &Pose::from_parts(start.translation + motion, start.rotation));
                for (zone, at, shape, aabb) in &self.zones.built {
                    if *zone == form_id || !way.intersects(aabb) || crossed.contains(&(*zone, form_id)) {
                        continue;
                    }
                    let to_zone = start.inverse() * *at;
                    if dispatcher.intersection_test(&to_zone, c.shape(), shape.as_ref()).map_or(true, |i| i.intersecting) {
                        continue;
                    }
                    let vel = start.rotation.inverse() * -motion;
                    if matches!(dispatcher.cast_shapes(&to_zone, vel, c.shape(), shape.as_ref(), options), Ok(Some(_))) {
                        crossed.push((*zone, form_id));
                    }
                }
            }
        }
        self.zones.events.crossed.extend(crossed);
    }
}

/// Which of `zones` (reference, shape, place) a loose body of `objects` that sets off
/// traps is in, with their reference lying at `pose`: for an item this game's world has no
/// body of (co-op, a guest's drop far from the host, #10933). Asked in a world of its own
/// that holds nothing else, so the answer is the one the item's body would give here.
pub fn zones_around(params: PhysParams, pose: &RefPose, objects: &[fnv_collide::CollisionObject], zones: &[(u32, Shape, Iso)]) -> BTreeSet<u32> {
    let mut w = PhysWorld::new(params);
    w.add_ref(pose, objects);
    let filter = Filter { only_dynamic: true, ..Default::default() };
    let sets_off = |w: &PhysWorld, o: &Owner| matches!(*o, Owner::Ref { form_id, object, .. } if w.sets_off_traps(form_id, object));
    let mut on = BTreeSet::new();
    for (zone, shape, at) in zones {
        let found = w.queries().overlap(shape, at, &filter).unwrap_or_default();
        if found.iter().any(|o| sets_off(&w, o)) {
            on.insert(*zone);
        }
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_collide::{CollisionObject, Motion};

    const TRAP: u32 = 0x10;
    const ITEM: u32 = 0x20;
    const FLAT: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

    fn object(half: [f32; 3], motion: Motion) -> CollisionObject {
        CollisionObject {
            node: None,
            node_block: 0,
            node_transform: Iso::IDENTITY,
            body_transform: Iso::IDENTITY,
            motion,
            layer: 1,
            mass: 1.0,
            friction: 0.5,
            restitution: 0.0,
            shape: Shape::Box { half_extents: half }.into(),
            shell: 0.0,
            material: None,
            wind: false,
        }
    }

    fn pose(form_id: u32, position: [f32; 3]) -> RefPose {
        RefPose { form_id, position, rotation: FLAT, scale: 1.0 }
    }

    fn wire(half: [f32; 3], at: [f32; 3]) -> (u32, Shape, Iso) {
        (TRAP, Shape::Box { half_extents: half }, Iso { translation: at, rotation: FLAT })
    }

    fn inside(w: &mut PhysWorld, z: &(u32, Shape, Iso)) -> bool {
        !w.queries().overlap(&z.1, &z.2, &crate::world::Filter { only_dynamic: true, ..Default::default() }).unwrap().is_empty()
    }

    /// A small item thrown through a thin volume is never seen in it between steps, and is
    /// reported all the same; one flying past above is not.
    #[test]
    fn a_fast_item_crossing_a_thin_volume_between_frames_is_reported() {
        for (z, hit) in [(50.0, true), (90.0, false)] {
            let mut w = PhysWorld::new(PhysParams::default());
            let wire = wire([1.0, 40.0, 10.0], [30.0, 0.0, 50.0]);
            w.set_zones(vec![wire.clone()]);
            w.add_ref(&pose(ITEM, [0.0, 0.0, z]), &[object([2.0; 3], Motion::Dynamic)]);
            w.set_ref_velocity_vec(ITEM, [1500.0, 0.0, 0.0]);
            for _ in 0..4 {
                assert!(!inside(&mut w, &wire), "never seen in the volume between steps");
                w.step();
            }
            assert!(w.ref_center(ITEM).unwrap()[0] > 60.0, "past the wire");
            assert_eq!(w.take_zone_events().crossed.contains(&(TRAP, ITEM)), hit, "at height {z}");
            assert!(w.take_zone_events().crossed.is_empty(), "taken once");
        }
    }

    /// An item dropped on a solid plate touches the thin volume over it and bounces off
    /// before the next look, several steps later.
    #[test]
    fn an_item_bouncing_off_a_plate_between_frames_is_reported() {
        let mut w = PhysWorld::new(PhysParams::default());
        let over = wire([20.0, 20.0, 1.0], [0.0, 0.0, 5.0]);
        let mut plate = object([20.0, 20.0, 4.0], Motion::Static);
        plate.restitution = 0.9;
        w.add_ref(&pose(TRAP, [0.0; 3]), &[plate]);
        w.set_zones(vec![over.clone()]);
        let mut item = object([3.0; 3], Motion::Dynamic);
        item.restitution = 0.9;
        w.add_ref(&pose(ITEM, [0.0, 0.0, 47.0]), &[item]);
        let mut lowest = f32::MAX;
        let mut speed = -1.0;
        assert!(!inside(&mut w, &over));
        for _ in 0..120 {
            w.step();
            lowest = lowest.min(w.ref_center(ITEM).unwrap()[2]);
            speed = w.ref_velocity(ITEM).unwrap()[2];
            if speed > 0.0 && w.ref_center(ITEM).unwrap()[2] > 12.0 {
                break;
            }
        }
        assert!(speed > 0.0, "it bounced up again (lowest {lowest})");
        assert!(!inside(&mut w, &over), "clear of the volume at the next look");
        assert!(w.take_zone_events().crossed.contains(&(TRAP, ITEM)));
    }

    /// #10933: an item this world has no body of is in the volumes its body would be in: by
    /// its shape at its place, turned and all, and by its layer.
    #[test]
    fn an_item_without_a_body_is_in_the_zones_its_shape_reaches() {
        let long = object([20.0, 2.0, 2.0], Motion::Dynamic);
        let zones = [wire([5.0; 3], [18.0, 0.0, 0.0]), (0x11, Shape::Box { half_extents: [5.0; 3] }, Iso { translation: [0.0, 18.0, 0.0], rotation: FLAT })];
        let on = |pose: &RefPose, o: &CollisionObject| zones_around(PhysParams::default(), pose, std::slice::from_ref(o), &zones).into_iter().collect::<Vec<_>>();
        assert_eq!(on(&pose(ITEM, [0.0; 3]), &long), [TRAP]);
        let turned = RefPose { rotation: [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0], ..pose(ITEM, [0.0; 3]) };
        assert_eq!(on(&turned, &long), [0x11]);
        assert!(on(&pose(ITEM, [0.0, 0.0, 30.0]), &long).is_empty(), "above them");
        assert!(on(&pose(ITEM, [0.0; 3]), &CollisionObject { layer: crate::layers::PROPS, ..long.clone() }).is_empty(), "a prop sets off none");
        assert!(on(&pose(ITEM, [0.0; 3]), &CollisionObject { motion: Motion::Static, ..long }).is_empty(), "nor a thing that does not move");
    }

    /// Items of layers 4 and 5 (and one not measured) cross a volume, one of layer 10 does
    /// not. The layer is the model's: a script's later change of it counts for nothing, and
    /// a body added again goes by its new model.
    #[test]
    fn only_items_of_layer_10_cross_no_volume() {
        let thrown = |layer: u8, script: Option<u8>| {
            let mut w = PhysWorld::new(PhysParams::default());
            w.set_zones(vec![wire([1.0, 40.0, 10.0], [30.0, 0.0, 50.0])]);
            // Built before as the other kind.
            let other = if layer == 10 { 4 } else { 10 };
            w.add_ref(&pose(ITEM, [0.0, 0.0, 50.0]), &[CollisionObject { layer: other, ..object([2.0; 3], Motion::Dynamic) }]);
            w.add_ref(&pose(ITEM, [0.0, 0.0, 50.0]), &[CollisionObject { layer, ..object([2.0; 3], Motion::Dynamic) }]);
            if let Some(l) = script {
                assert!(w.set_script_layer(ITEM, 0, l));
            }
            w.set_ref_velocity_vec(ITEM, [1500.0, 0.0, 0.0]);
            for _ in 0..4 {
                w.step();
            }
            assert!(w.ref_center(ITEM).unwrap()[0] > 60.0, "past the wire");
            let crossed = w.take_zone_events().crossed.contains(&(TRAP, ITEM));
            assert_eq!(crossed, w.sets_off_traps(ITEM, 0));
            crossed
        };
        for (layer, crosses) in [(4, true), (5, true), (20, true), (10, false)] {
            assert_eq!(thrown(layer, None), crosses, "layer {layer}");
        }
        assert!(!thrown(10, Some(4)) && thrown(4, Some(10)), "the model's layer");
        assert!(PhysWorld::new(PhysParams::default()).sets_off_traps(ITEM, 0), "an unknown body");
    }

    /// An item that was in the volume as it was added did not come into it, whatever it
    /// does next; it is an arrival, unless it was only built again.
    #[test]
    fn an_item_added_in_the_volume_arrives_and_does_not_cross() {
        let mut w = PhysWorld::new(PhysParams::default());
        w.add_ref(&pose(0x30, [500.0, 0.0, 0.0]), &[object([2.0; 3], Motion::Dynamic)]);
        assert!(w.take_zone_events().arrived.is_empty(), "no volumes: nothing is kept");
        w.set_zones(vec![wire([20.0; 3], [0.0; 3])]);
        w.add_ref(&pose(ITEM, [0.0; 3]), &[object([2.0; 3], Motion::Dynamic)]);
        w.add_ref(&pose(0x31, [0.0, 90.0, 0.0]), &[object([2.0; 3], Motion::Static)]);
        w.step();
        let e = w.take_zone_events();
        assert!(e.crossed.is_empty());
        assert_eq!(e.arrived, BTreeSet::from([ITEM]), "the moving one only");
        w.add_ref(&pose(ITEM, [0.0, 0.0, 60.0]), &[object([2.0; 3], Motion::Dynamic)]);
        w.not_arrived(ITEM);
        assert!(w.take_zone_events().arrived.is_empty());
        // Another player's drop, at rest where it fell: no arrival, that once.
        w.will_have_fallen(ITEM);
        for arrived in [false, true] {
            w.add_ref(&pose(ITEM, [0.0; 3]), &[object([2.0; 3], Motion::Dynamic)]);
            assert_eq!(w.take_zone_events().arrived.contains(&ITEM), arrived);
        }
        // Another player's game saw one cross: reported once, for a volume there is.
        assert!(w.crossed_elsewhere(TRAP, 0x32) && !w.crossed_elsewhere(0x11, 0x32));
        assert_eq!(w.take_zone_events().crossed, BTreeSet::from([(TRAP, 0x32)]));
        assert!(w.take_zone_events().crossed.is_empty());
        w.set_zones(Vec::new());
        w.step();
        assert_eq!(w.take_zone_events(), ZoneEvents::default());
    }
}
