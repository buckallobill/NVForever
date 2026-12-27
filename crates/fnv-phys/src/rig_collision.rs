//! Pose-driven primitives. Actor contacts use the controller predicate, while
//! world contacts use Rapier's solver. No synthetic reference IDs are needed.
use crate::{
    convert::{vec3, ConvertError},
    world::{probe, PhysWorld, Queries},
};
use fnv_collide::{Iso, Shape as Probe};
use rapier3d::parry::{bounding_volume::BoundingVolume, query, shape::Shape as Part};
use rapier3d::{
    math::{Pose, Rotation, Vector},
    prelude::*,
};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Geometry {
    Sphere(f32),
    Capsule(f32, f32),
    Box([f32; 3]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Primitive {
    /// The rig it is part of: the same for all of that rig's parts.
    pub rig: u32,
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

/// One part of a rig only the own player bumps into: in no body set and no broad phase.
pub(crate) struct LocalPart {
    pose: Pose,
    shape: SharedShape,
}

/// How far into such a rig, game units, the player still counts as leaning on it: an idle
/// animal sways a few. Deeper (a dismount, a rig that walked over the player), the whole rig
/// lets them out [design].
const LEAN: f32 = 6.0;
/// Such a rig's number among the rigs a sweep meets: the shared ones count from 1 too.
const LOCAL: u32 = 1 << 31;

// The low byte is outside Owner's tags. Index is local to this physics world.
pub(crate) const TARGET: u128 = 1 << 127;
/// Marks the box round a mod rig ([`PhysWorld::set_rig_box`]).
pub(crate) const RIG_BOX: u128 = 1 << 126;
/// A ray target whose shape never participates in contact pairs.
pub(crate) const QUERY_SHELL: u128 = 1 << 125;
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
    /// The box round a mod rig: what weapon fire stops on. Upright, turned `yaw` radians
    /// about +Z at `origin`, with `center` in that turned frame. Made on the first call and
    /// moved after that; NPCs walk round it.
    ///
    /// It is a target only: no body, sweep or overlap meets it, and only rays that ask to
    /// ([`crate::Queries::meeting_rig_boxes`]) do, so it hides nothing from activation,
    /// prompts, sight, the camera or a mod's probes. A mod that wants the rig solid gives
    /// it shapes of its own ([`Self::sync_rig_colliders`]). A shot from inside it does not
    /// meet it, nor does any while someone is in it (a rider), so it cannot shield them.
    pub fn set_rig_box(&mut self, id: u32, origin: [f32; 3], yaw: f32, center: [f32; 3], half: [f32; 3]) -> bool {
        if !origin.iter().chain(&center).all(|v| v.is_finite())
            || !half.iter().all(|v| v.is_finite() && *v > 0.0)
            || !yaw.is_finite()
        {
            return false;
        }
        let k = self.k;
        let pose = Pose::from_parts(vec3(origin) * k, Rotation::from_rotation_z(yaw));
        let local = Pose::from_translation(vec3(center) * k);
        let half = vec3(half) * k;
        let mut target = false;
        if let Some(&(_, handle)) = self.rig_boxes.iter().find(|(r, _)| *r == id) {
            if let Some(co) = self.w.colliders.get(handle) {
                target = co.user_data & TARGET != 0;
                let same = co.shape().as_cuboid().is_some_and(|c| (c.half_extents - half).length_squared() < 1e-8)
                    && co.position_wrt_parent().is_some_and(|p| (p.translation - local.translation).length_squared() < 1e-8);
                if let Some(body) = co.parent().filter(|_| same) {
                    if *self.w.bodies[body].position() != pose {
                        self.w.bodies[body].set_position(pose, true);
                        self.body_placed(body);
                    }
                    return true;
                }
            }
        }
        self.remove_ref(id);
        let owner = crate::world::Owner::Ref { form_id: id, object: 0, layer: crate::layers::STATIC };
        let body = self.insert_body(RigidBodyBuilder::fixed().pose(pose).user_data(owner.encode()));
        self.refs.entry(id).or_default().push(body);
        self.ref_nodes.entry(id).or_default().push(None);
        let collider = ColliderBuilder::cuboid(half.x, half.y, half.z)
            .position(local)
            .collision_groups(crate::actors::NO_CONTACTS)
            .solver_groups(crate::actors::NO_CONTACTS)
            .user_data(owner.encode_segment(0) | RIG_BOX);
        let handle = self.w.insert_collider(collider, Some(body));
        let colliders = &self.w.colliders;
        self.rig_boxes.retain(|(r, h)| *r != id && colliders.contains(*h));
        self.rig_boxes.push((id, handle));
        self.mark_dirty(crate::world::DirtyBy::Bodies);
        self.track_npc_obstacle_ref(id);
        if target {
            self.set_rig_target(id, true);
        }
        true
    }

    /// The material code rays report for body `id`, a rig's box ([`Self::set_rig_box`]) or
    /// a vehicle; `None`, as at first, for none. Kept while the body only moves: a box or
    /// vehicle made anew starts without. False when there is no such body.
    pub fn set_body_material(&mut self, id: u32, code: Option<u32>) -> bool {
        let rig = self.rig_boxes.iter().find(|(r, _)| *r == id).map(|&(_, h)| h);
        let Some(handle) = rig.or_else(|| self.vehicle_collider(id)).filter(|&h| self.w.colliders.contains(h)) else {
            return false;
        };
        match code {
            Some(code) if self.material_of(handle, 0) == Some(code) => {}
            Some(code) => {
                self.materials.insert(handle, Arc::from([code]));
            }
            None => {
                self.materials.remove(&handle);
            }
        }
        true
    }

    /// Each live rig box: handle, world pose and half extents (physics units).
    fn rig_box_shapes(&self) -> impl Iterator<Item = (ColliderHandle, Pose, Vector)> + '_ {
        self.rig_boxes.iter().filter_map(|&(_, h)| {
            let co = self.w.colliders.get(h)?;
            let body = self.w.bodies.get(co.parent()?)?;
            let pose = *body.position() * *co.position_wrt_parent()?;
            Some((h, pose, co.shape().as_cuboid()?.half_extents))
        })
    }

    /// Rig boxes a ray from `p` (physics units) does not meet: those holding `p` and
    /// those with a character in them.
    pub(crate) fn rig_boxes_holding(&self, p: Vector) -> Vec<ColliderHandle> {
        self.rig_box_shapes()
            .filter_map(|(h, pose, half)| {
                let l = pose.rotation.inverse() * (p - pose.translation);
                let holds = l.x.abs() <= half.x && l.y.abs() <= half.y && l.z.abs() <= half.z;
                (holds || self.rig_box_occupied(&pose, half)).then_some(h)
            })
            .collect()
    }

    /// Whether a character or living actor stands, sits or rides in a box: not only brushing its side.
    fn rig_box_occupied(&self, pose: &Pose, half: Vector) -> bool {
        let radius = crate::CharacterParams::default().radius * self.k;
        let core = rapier3d::parry::shape::Cuboid::new((half - Vector::splat(radius)).max(Vector::splat(1e-4)));
        let character = |_: ColliderHandle, c: &Collider| {
            use crate::world::Owner;
            // A network player on the host is an actor, not a controller.
            matches!(
                Owner::decode(c.user_data),
                Some(Owner::Character { .. } | Owner::Actor { layer: crate::layers::BIPED, .. })
            )
        };
        let filter = QueryFilter::default().predicate(&character);
        let found = self.w.intersect_shape(*pose, &core, filter).next().is_some();
        found
    }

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

    pub fn has_local_rig_colliders(&self) -> bool {
        !self.local_rigs.is_empty()
    }

    /// Replace the rigs only the own player bumps into, the parts of each together.
    pub fn sync_local_rig_colliders<'a>(&mut self, rigs: impl IntoIterator<Item = (u32, &'a [Primitive])>) {
        let k = self.k;
        self.local_rigs = rigs
            .into_iter()
            .map(|(id, rig)| {
                let parts = rig.iter()
                    .map(|part| {
                        let [x, y, z, w] = part.rot;
                        let pose = Pose::from_parts(vec3(part.pos) * k, Rotation::from_xyzw(x, y, z, w));
                        let shape = match part.geometry {
                            Geometry::Sphere(r) => SharedShape::ball(r * k),
                            Geometry::Capsule(r, h) => SharedShape::capsule_z(h * k, r * k),
                            Geometry::Box([x, y, z]) => SharedShape::cuboid(x * k, y * k, z * k),
                        };
                        LocalPart { pose, shape }
                    })
                    .collect();
                (id, parts)
            })
            .collect();
        if self.local_rigs.is_empty() {
            self.local_rig_holds.clear();
        }
    }

    /// Vehicles simulated here stop at a local rig as the own player does: what of their speed
    /// across the ground goes into it is taken away. The rig is not moved, and pushes none that
    /// stands.
    pub(crate) fn hold_vehicles_off_local_rigs(&mut self) {
        use crate::vehicles::{VehicleImpact, MAX_IMPACT_EVENTS_PER_WORLD};
        use rapier3d::parry::query::{DefaultQueryDispatcher, QueryDispatcher};
        if self.local_rigs.is_empty() || self.vehicles.is_empty() {
            return;
        }
        let k = self.k;
        let skin = crate::CharacterParams::default().skin * k;
        // Deeper in than this it was never driven into: free to leave.
        let deep = 30. * k;
        // Slower than this (m/s) it stands: an animal that walks up to it does not shove it.
        let still = 0.05;
        let dt = self.params.dt.max(1e-4);
        for (&vehicle_id, vehicle) in self.vehicles.iter().filter(|(_, v)| !v.proxy) {
            let Some(co) = self.w.colliders.get(vehicle.collider) else { continue };
            let Some(body) = self.w.bodies.get(vehicle.body).filter(|b| b.is_dynamic()) else { continue };
            let Some(local) = co.position_wrt_parent() else { continue };
            let at = *body.position() * *local;
            let mut v = body.linvel();
            let reach = v.length() * dt + skin;
            let mut held = false;
            for (id, parts) in &self.local_rigs {
                let pair = (vehicle.body, *id);
                // Keep a hold through a pause in the throttle or a small sway of any part.
                let was_held = self.local_rig_holds.contains_key(&pair);
                let prediction = if was_held { reach.max(LEAN * k) } else { reach };
                let mut keep_hold = false;
                let mut impact: Option<VehicleImpact> = None;
                for part in parts {
                    let Ok(Some(t)) = DefaultQueryDispatcher.contact(
                        &part.pose.inv_mul(&at), part.shape.as_ref(), co.shape(), prediction,
                    ) else {
                        continue;
                    };
                    keep_hold |= was_held && t.dist <= LEAN * k;
                    if t.dist > reach || t.dist <= -deep {
                        continue;
                    }
                    let n = part.pose.rotation * t.normal1;
                    let out = Vector::new(n.x, n.y, 0.);
                    // Over or under it: no wall.
                    if out.length() < 0.3 {
                        continue;
                    }
                    let out = out / out.length();
                    // Close the gap in one step, and back out when inside.
                    let allowed = ((t.dist - skin) / dt).max(-1.0);
                    let toward = -v.dot(out);
                    if !toward.is_finite() || toward <= allowed.max(still) {
                        continue;
                    }
                    v += out * (toward - allowed);
                    held = true;
                    keep_hold = true;
                    // Count the full approach on the first step, including the speed left
                    // to close the gap. Backing out of overlap adds no incoming speed.
                    let impulse = vehicle.spec.mass * toward;
                    if !was_held
                        && impulse.is_finite()
                        && impulse >= vehicle.spec.tuning.impact_threshold.max(10.0)
                        && impact.is_none_or(|hit| impulse > hit.impulse)
                    {
                        impact = Some(VehicleImpact {
                            vehicle_id,
                            hit_ref: None,
                            chassis_contact: None,
                            solver_velocities: None,
                            impulse,
                            total_impulse: impulse,
                            point: (part.pose.transform_point(t.point1) / k).to_array(),
                            normal: (-n).to_array(),
                        });
                    }
                }
                if keep_hold {
                    self.local_rig_holds.insert(pair, self.steps);
                }
                if let Some(hit) = impact.filter(|_| self.vehicle_impacts.len() < MAX_IMPACT_EVENTS_PER_WORLD) {
                    self.vehicle_impacts.push(hit);
                }
            }
            if held {
                if let Some(body) = self.w.bodies.get_mut(vehicle.body) {
                    body.set_linvel(v, true);
                }
            }
        }
        self.local_rig_holds.retain(|_, step| *step == self.steps);
    }

    /// Hold back what of the step across the ground goes into a rig of
    /// [`PhysWorld::sync_local_rig_colliders`]; along it the step goes on. It only ever takes
    /// from the step: a rig moves nobody, bears nobody and keeps nobody inside.
    pub(crate) fn limit_local_step(&self, c: &crate::Character, at: Pose, desired: &mut Vector) -> Vec<u32> {
        use rapier3d::parry::query::{DefaultQueryDispatcher, QueryDispatcher, ShapeCastOptions};
        let (actor, k) = (c.shape.as_ref(), self.k);
        let skin = c.params.skin * k;
        let flat = |n: Vector| Vector::new(n.x, n.y, 0.).try_normalize();
        // The parts ahead, and the ways into those the player leans on already.
        let (mut ahead, mut walls) = (Vec::new(), Vec::new());
        let mut leaving = Vec::new();
        for (id, rig) in &self.local_rigs {
            let (parts, leans) = (ahead.len(), walls.len());
            for part in rig {
                let touch = DefaultQueryDispatcher.contact(&part.pose.inv_mul(&at), part.shape.as_ref(), actor, skin);
                match touch {
                    Ok(None) => ahead.push(part),
                    Ok(Some(t)) if t.dist > -LEAN * k && (t.dist >= 0. || !c.leaving_local.contains(id)) => {
                        walls.extend(flat(part.pose.rotation * t.normal1));
                    }
                    _ => {
                        leaving.push(*id);
                        ahead.truncate(parts);
                        walls.truncate(leans);
                        break;
                    }
                }
            }
        }
        // `out` points out of the rig: take away the share `keep` leaves of the way in.
        let hold = |step: &mut Vector, out: Vector, keep: f32| {
            let into = step.dot(out);
            if into < 0. {
                *step -= out * (into * (1. - keep));
            }
        };
        let mut step = Vector::new(desired.x, desired.y, 0.);
        for pass in 0..3 {
            for &out in &walls {
                hold(&mut step, out, 0.);
            }
            // Between two parts: no way on.
            if walls.iter().any(|&out| step.dot(out) < -1e-3) {
                step = Vector::ZERO;
            }
            if step.length_squared() < 1e-10 {
                break;
            }
            let (mut share, mut wall) = (1.0_f32, None);
            for part in &ahead {
                let options = ShapeCastOptions {
                    max_time_of_impact: share,
                    target_distance: skin,
                    stop_at_penetration: false,
                    compute_impact_geometry_on_penetration: true,
                };
                let hit = DefaultQueryDispatcher.cast_shapes(
                    &part.pose.inv_mul(&at),
                    part.pose.rotation.inverse() * (step * k),
                    part.shape.as_ref(),
                    actor,
                    options,
                );
                if let Ok(Some(hit)) = hit {
                    if hit.time_of_impact < share {
                        share = hit.time_of_impact.max(0.);
                        wall = flat(part.pose.rotation * hit.normal1);
                    }
                }
            }
            if share >= 1. {
                break;
            }
            match wall {
                Some(out) if pass < 2 && step.dot(out) < 0. => hold(&mut step, out, share),
                // Turned from part to part: as far as the next of them.
                _ => step *= share,
            }
        }
        desired.x = step.x;
        desired.y = step.y;
        leaving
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

/// Where a sweep meets a mod's rig. It has no [`crate::world::Owner`]: a rig is no reference.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigHit {
    /// Fraction of the motion travelled before contact (0..=1).
    pub fraction: f32,
    /// Contact point on the rig, world space.
    pub point: [f32; 3],
    /// Contact normal pointing out of the rig.
    pub normal: [f32; 3],
}

/// The rigs something moving does not meet.
#[derive(Debug, Clone, Copy, Default)]
pub struct RigFilter<'a> {
    /// Who is on it: a rig that ignores one of them lets it through.
    pub actors: &'a [u32],
    /// [`Primitive::rig`] of those it is on its way out of ([`Queries::rigs_to_leave`]).
    pub leaving: &'a [u32],
}

impl PhysWorld {
    fn rig_part(&self, rig: &Live) -> Option<(&Pose, &dyn Part)> {
        let body = self.w.bodies.get(rig.body)?;
        let part = self.w.colliders.get(*body.colliders().first()?)?;
        Some((body.position(), part.shape()))
    }

    /// `c` standing with its feet at `feet` would be in a rig that stops it.
    pub fn in_a_rig(&self, c: &crate::Character, feet: [f32; 3]) -> bool {
        let k = self.k;
        let stance = Pose::from_translation((vec3(feet) + Vector::Z * (c.params.height / 2.0)) * k);
        let meets = |at: &Pose, part: &dyn Part| {
            query::intersection_test(at, part, &stance, c.shape.as_ref()).is_ok_and(|i| i.intersecting)
        };
        self.rig_bodies.iter()
            .filter(|r| r.sample.actors && !r.sample.ignore.contains(&c.id))
            .filter_map(|r| self.rig_part(r))
            .any(|(at, part)| meets(at, part))
            || c.id == 0 && self.local_rigs.iter().flat_map(|(_, rig)| rig).any(|p| meets(&p.pose, p.shape.as_ref()))
    }
}

/// The other queries leave rigs out. These are for what moves by its own sweeps: they see the
/// rigs that are solid for the world, and those only this machine meets.
impl Queries<'_> {
    fn meets_rigs(&self) -> bool {
        self.world.has_rig_colliders() || self.world.has_local_rig_colliders()
    }

    fn world_rigs(&self, but: RigFilter<'_>) -> Vec<(u32, &Pose, &dyn Part)> {
        self.world.rig_bodies.iter()
            .filter(|r| {
                let s = &r.sample;
                s.world && !but.leaving.contains(&s.rig) && !but.actors.iter().any(|a| s.ignore.contains(a))
            })
            .filter_map(|r| {
                let (at, part) = self.world.rig_part(r)?;
                Some((r.sample.rig, at, part))
            })
            .chain(self.world.local_rigs.iter().flat_map(|(id, rig)| rig.iter().map(move |p| (id | LOCAL, p)))
                .filter(|(id, _)| !but.leaving.contains(id))
                .map(|(id, p)| (id, &p.pose, p.shape.as_ref())))
            .collect()
    }

    /// The rigs `shape` is in that going along `way` (a unit vector) takes it out of: their middle
    /// is not ahead. One that moved over it can touch it on both sides, and with every part a wall
    /// there would be no way out.
    pub fn rigs_to_leave(&self, shape: &Probe, at: &Iso, way: [f32; 3], actors: &[u32]) -> Result<Vec<u32>, ConvertError> {
        if !self.meets_rigs() {
            return Ok(Vec::new());
        }
        let k = self.world.k;
        let (pose, shape) = probe(shape, at, k)?;
        // Of each rig: its parts' places added up, how many, and whether one is met.
        let mut rigs = BTreeMap::<u32, (Vector, f32, bool)>::new();
        for (rig, at, part) in self.world_rigs(RigFilter { actors, leaving: &[] }) {
            let r = rigs.entry(rig).or_insert((Vector::ZERO, 0.0, false));
            r.0 += at.translation;
            r.1 += 1.0;
            r.2 |= query::intersection_test(at, part, &pose, shape.as_ref()).is_ok_and(|i| i.intersecting);
        }
        // Right over it, either way leads out.
        Ok(rigs.into_iter()
            .filter(|(_, (sum, n, met))| *met && (*sum / *n - pose.translation).dot(vec3(way)) <= k)
            .map(|(rig, _)| rig)
            .collect())
    }

    /// [`Self::sweep_walls`] against those rigs.
    pub fn sweep_rig_walls(&self, shape: &Probe, from: &Iso, motion: [f32; 3], but: RigFilter<'_>, walkable_z: f32) -> Result<Option<RigHit>, ConvertError> {
        if !self.meets_rigs() {
            return Ok(None);
        }
        let k = self.world.k;
        let (pose, shape) = probe(shape, from, k)?;
        let vel = vec3(motion) * k;
        let opts = query::ShapeCastOptions { max_time_of_impact: 1.0, stop_at_penetration: false, compute_impact_geometry_on_penetration: true, ..Default::default() };
        let end = Pose::from_parts(pose.translation + vel, pose.rotation);
        let way = shape.compute_aabb(&pose).merged(&shape.compute_aabb(&end));
        let mut first: Option<RigHit> = None;
        for (_, at, part) in self.world_rigs(but) {
            if !way.intersects(&part.compute_aabb(at)) {
                continue;
            }
            let Ok(Some(hit)) = query::cast_shapes(at, Vector::ZERO, part, &pose, vel, shape.as_ref(), opts) else {
                continue;
            };
            let hit = hit.transform1_by(at);
            if hit.normal1.z >= walkable_z || hit.time_of_impact <= 1e-4 && hit.normal1.dot(vel) >= 0.0 {
                continue;
            }
            if first.is_none_or(|f| hit.time_of_impact < f.fraction) {
                first = Some(RigHit {
                    fraction: hit.time_of_impact,
                    point: (hit.witness1 / k).to_array(),
                    normal: hit.normal1.to_array(),
                });
            }
        }
        Ok(first)
    }

    /// [`Self::deeper_wall`] against those rigs.
    pub fn deeper_rig_wall(&self, shape: &Probe, before: &Iso, after: &Iso, but: RigFilter<'_>, walkable_z: f32) -> Result<Option<([f32; 3], f32)>, ConvertError> {
        if !self.meets_rigs() {
            return Ok(None);
        }
        let k = self.world.k;
        let (old, _) = probe(shape, before, k)?;
        let (new, shape) = probe(shape, after, k)?;
        let near = shape.compute_aabb(&new);
        Ok(self.world_rigs(but).into_iter().filter(|(_, at, part)| near.intersects(&part.compute_aabb(at))).filter_map(|(_, at, part)| {
            let contact = |pose: &Pose| {
                query::contact(at, part, pose, shape.as_ref(), 0.0)
                    .ok().flatten().filter(|c| c.normal1.z < walkable_z)
            };
            let hit = contact(&new)?;
            let extra = (contact(&old).map_or(0.0, |c| c.dist.min(0.0)) - hit.dist) / k;
            (extra > 0.01).then(|| (hit.normal1.to_array(), extra))
        }).max_by(|a, b| a.1.total_cmp(&b.1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CharacterInput, PhysParams};
    use fnv_collide::{Iso, Shape};

    #[test]
    fn a_rig_wall_is_solid_for_the_world_and_nobody_it_ignores() {
        let mut w = PhysWorld::new(PhysParams::default());
        let boxed = Shape::Box { half_extents: [50., 20., 30.] };
        let at = |x: f32| Iso { translation: [x, 0., 0.], rotation: Iso::IDENTITY.rotation };
        let hit = |w: &mut PhysWorld, x: f32, motion: f32, actors: &[u32]| {
            w.queries_no_hitvol().sweep_rig_walls(&boxed, &at(x), [motion, 0., 0.], RigFilter { actors, leaving: &[] }, 0.7).unwrap()
        };
        assert_eq!(hit(&mut w, 0., 100., &[0]), None);
        w.sync_rig_colliders([wall()]);
        assert_eq!(hit(&mut w, 0., 100., &[0]), None, "for people only");
        w.sync_rig_colliders([Primitive { world: true, ..wall() }]);
        let met = hit(&mut w, 0., 100., &[0]).unwrap();
        assert!((met.fraction - 0.4).abs() < 0.01 && met.normal[0] < -0.99, "{met:?}");
        assert!((met.point[0] - 90.).abs() < 0.5, "{met:?}");
        assert_eq!(hit(&mut w, 0., 30., &[0]), None);
        assert_eq!(hit(&mut w, 0., 100., &[0, 7]), None, "one of its own riders");
        // One only this machine meets, whatever else it says, beside a shared one of its number.
        w.sync_rig_colliders([]);
        w.sync_local_rig_colliders([(3, [wall()].as_slice())]);
        assert!((hit(&mut w, 0., 100., &[0]).unwrap().fraction - 0.4).abs() < 0.01);
        let local = w.queries_no_hitvol().rigs_to_leave(&boxed, &at(80.), [-1., 0., 0.], &[0]).unwrap();
        assert_eq!(local, [3 | LOCAL]);
        let leaving = RigFilter { actors: &[0], leaving: &local };
        assert_eq!(w.queries_no_hitvol().sweep_rig_walls(&boxed, &at(0.), [100., 0., 0.], leaving, 0.7).unwrap(), None);
        w.sync_local_rig_colliders([]);
        w.sync_rig_colliders([Primitive { world: true, ..wall() }]);
        // Already in it: out again, not deeper.
        assert_eq!(hit(&mut w, 45., -20., &[0]), None);
        assert!(hit(&mut w, 45., 20., &[0]).unwrap().fraction < 1e-3);

        let q = w.queries_no_hitvol();
        let deeper = |from, to, actors: &[u32]| q.deeper_rig_wall(&boxed, &at(from), &at(to), RigFilter { actors, leaving: &[] }, 0.7).unwrap();
        assert_eq!(deeper(0., 30., &[0]), None);
        assert!((deeper(30., 45., &[0]).unwrap().1 - 5.).abs() < 0.1);
        assert_eq!(deeper(45., 43., &[0]), None);
        assert_eq!(deeper(30., 45., &[7]), None);
        // Out of it: away from its middle only.
        let leave = |x, way| q.rigs_to_leave(&boxed, &at(x), [way, 0., 0.], &[0]).unwrap();
        assert_eq!((leave(45., -1.), leave(45., 1.), leave(30., -1.)), (vec![3], vec![], vec![]));
        assert_eq!((leave(100., -1.), leave(100., 1.)), (vec![3], vec![3]));
        let leaving = RigFilter { actors: &[0], leaving: &[3] };
        assert_eq!(q.sweep_rig_walls(&boxed, &at(0.), [100., 0., 0.], leaving, 0.7).unwrap(), None);
        // The queries for everything else do not see it.
        assert_eq!(q.sweep_walls(&boxed, &at(0.), [100., 0., 0.], &Default::default(), 0.7).unwrap(), None);
    }

    fn wall() -> Primitive {
        Primitive {
            rig: 3,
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

    // A horse at scale 70: the box `nvf_play::codemod_p2d::rig_box` gives it.
    const CENTER: [f32; 3] = [0., -4.9, 49.7];
    const HALF: [f32; 3] = [26.6, 86.1, 86.1];
    const EAST: f32 = std::f32::consts::FRAC_PI_2;

    fn still() -> PhysWorld {
        PhysWorld::new(PhysParams { gravity: 0., dt: 1. / 60., ..Default::default() })
    }
    fn walk(w: &mut PhysWorld, c: &mut crate::Character, velocity: [f32; 2], steps: u32) {
        for _ in 0..steps {
            w.move_character(c, CharacterInput { velocity, ..Default::default() });
            w.step();
        }
    }
    fn hit(w: &mut PhysWorld, from: [f32; 3], dir: [f32; 3]) -> bool {
        w.queries().meeting_rig_boxes().ray(from, dir, 1000., &Default::default()).is_some()
    }

    fn walker(w: &mut PhysWorld, id: u32) -> crate::Character {
        w.add_character(id, crate::CharacterParams { air_control: false, ..Default::default() }, [0.; 3])
    }

    #[test]
    fn changing_layers_cannot_turn_a_query_shell_solid() {
        let mut w = still();
        let vertices = [[0., 0., 0.], [100., 0., 0.], [0., 100., 0.]];
        assert!(w.add_query_trimesh(42, &vertices, &[[0, 1, 2]]));
        for layer in [crate::layers::NON_COLLIDABLE, crate::layers::STATIC] {
            assert!(w.set_script_layer(42, 0, layer));
            let body = w.refs[&42][0];
            let c = &w.w.colliders[w.w.bodies[body].colliders()[0]];
            assert_eq!(c.collision_groups(), crate::actors::NO_CONTACTS);
            assert_eq!(c.solver_groups(), crate::actors::NO_CONTACTS);
        }
    }

    #[test]
    fn a_local_rig_stops_the_own_player_and_nothing_else() {
        for id in [0, 9] {
            let mut w = still();
            w.sync_local_rig_colliders([(1, [wall()].as_slice())]);
            w.step();
            assert!(!w.has_rig_colliders());
            assert_eq!(w.npc_obstacles().count(), 0);
            assert!(!hit(&mut w, [0., 0., 50.], [1., 0., 0.]));
            assert!(w.queries().ray([0., 0., 50.], [1., 0., 0.], 200., &Default::default()).is_none());
            let end = [200., 0., 0.];
            assert_eq!(w.sweep_rig_actor(9, [0.; 3], end, false), end);
            let mut c = walker(&mut w, id);
            walk(&mut w, &mut c, [200., 0.], 60);
            if id != 0 {
                assert!(c.feet[0] > 120., "{:?}", c.feet);
                continue;
            }
            // Its radius and the gap short of the wall's face at 90.
            assert!((60.0..68.5).contains(&c.feet[0]), "{:?}", c.feet);
            // Along it, and away from it.
            walk(&mut w, &mut c, [200., 200.], 30);
            assert!(c.feet[0] < 68.5 && c.feet[1] > 80., "{:?}", c.feet);
            walk(&mut w, &mut c, [-200., 0.], 10);
            assert!(c.feet[0] < 40., "{:?}", c.feet);
            w.sync_local_rig_colliders([]);
            walk(&mut w, &mut c, [200., 0.], 60);
            assert!(c.feet[0] > 120., "{:?}", c.feet);
        }
    }

    #[test]
    fn a_swaying_local_rig_neither_moves_the_player_nor_lets_them_in() {
        let mut w = still();
        let mut c = walker(&mut w, 0);
        w.sync_local_rig_colliders([(1, [wall()].as_slice())]);
        walk(&mut w, &mut c, [200., 0.], 60);
        let rest = c.feet;
        for i in 0..240 {
            let sway = 2.5 * (i as f32 * 0.1).sin();
            w.sync_local_rig_colliders([(1, [Primitive { pos: [100. + sway, 0., 0.], ..wall() }].as_slice())]);
            // Half of the time leaning on it, half of it standing still.
            walk(&mut w, &mut c, [if i < 120 { 200. } else { 0. }, 0.], 1);
            assert!(c.feet[0] >= rest[0] - 0.01 && c.feet[0] < rest[0] + 3., "{i}: {:?}", c.feet);
        }
    }

    #[test]
    fn leaving_a_rig_across_two_shallow_contacts() {
        let mut w = still();
        let mut c = walker(&mut w, 0);
        let parts = [0., 86.].map(|x| Primitive {
            pos: [x, 0., 60.], geometry: Geometry::Sphere(24.), ..wall()
        });
        w.sync_local_rig_colliders([(1, parts.as_slice())]);
        walk(&mut w, &mut c, [60., 0.], 180);
        assert!(c.feet[0] > 150., "{:?}", c.feet);
        walk(&mut w, &mut c, [-60., 0.], 180);
        assert!(c.feet[0] > 130., "{:?}", c.feet);
    }

    #[test]
    fn a_player_inside_a_local_rig_walks_out_any_way_and_is_stopped_again() {
        for way in [[1., 0.], [-1., 0.], [0., 1.], [0., -1.]] {
            let mut w = still();
            let mut c = walker(&mut w, 0);
            // The rig walks onto somebody who stands still, a body and a neck joined to it.
            for x in (0..=100).rev() {
                let parts = [
                    Primitive { pos: [x as f32, 0., 60.], geometry: Geometry::Capsule(24., 18.), ..wall() },
                    Primitive { pos: [x as f32 + 40., 0., 60.], geometry: Geometry::Sphere(24.), ..wall() },
                ];
                w.sync_local_rig_colliders([(1, parts.as_slice())]);
                walk(&mut w, &mut c, [0.; 2], 1);
                assert!(c.feet[0].abs() + c.feet[1].abs() < 0.01, "pushed to {:?}", c.feet);
            }
            let along = |c: &crate::Character| c.feet[0] * way[0] + c.feet[1] * way[1];
            walk(&mut w, &mut c, [200. * way[0], 200. * way[1]], 60);
            assert!(along(&c) > 150., "{way:?}: {:?}", c.feet);
            walk(&mut w, &mut c, [-200. * way[0], -200. * way[1]], 90);
            assert!(along(&c) > 40., "{way:?}: {:?}", c.feet);
        }
    }

    #[test]
    fn a_rig_box_is_hit_on_the_model_and_not_past_it() {
        let mut w = still();
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        assert!(hit(&mut w, [500., 0., 50.], [-1., 0., 0.]));
        // Past its nose, its tail and over its ears.
        for from in [[500., 100., 50.], [500., -110., 50.], [500., 0., 150.]] {
            assert!(!hit(&mut w, from, [-1., 0., 0.]), "{from:?}");
        }
        // A cast that starts in the box leaves it.
        assert!(!hit(&mut w, [0., 0., 50.], [1., 0., 0.]));
        // Turned a quarter, the long side follows.
        assert!(w.set_rig_box(42, [0.; 3], EAST, CENTER, HALF));
        assert!(hit(&mut w, [60., 500., 50.], [0., -1., 0.]));
        assert!(!hit(&mut w, [500., 60., 50.], [-1., 0., 0.]));
    }

    #[test]
    fn a_rig_box_is_struck_as_the_material_it_was_given() {
        let struck = |w: &mut PhysWorld, x: f32| {
            let h = w.queries().meeting_rig_boxes().ray([x, 500., 50.], [0., -1., 0.], 1000., &Default::default());
            h.expect("the box").material
        };
        let mut w = still();
        assert!(!w.set_body_material(42, Some(6)), "no box yet");
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        assert_eq!(struck(&mut w, 0.), None);
        assert!(w.set_body_material(42, Some(6)));
        assert_eq!(struck(&mut w, 0.), Some(6));
        // It goes with the box, and changes with the next call.
        assert!(w.set_rig_box(42, [300., 0., 0.], 0., CENTER, HALF));
        assert_eq!(struck(&mut w, 300.), Some(6));
        assert!(w.set_body_material(42, Some(9)));
        assert_eq!(struck(&mut w, 300.), Some(9));
        assert!(w.set_body_material(42, None));
        assert_eq!(struck(&mut w, 300.), None);
        w.remove_ref(42);
        assert!(!w.set_body_material(42, Some(6)));
    }

    #[test]
    fn a_moved_rig_box_keeps_its_collider_and_its_npc_footprint_follows() {
        let mut w = still();
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        let handle = w.rig_boxes[0].1;
        let foot = w.npc_obstacles().next().expect("npcs walk round a rig");
        for (got, want) in foot.half.iter().zip(HALF) {
            assert!((got - want).abs() < 0.1, "{:?}", foot.half);
        }
        assert!(w.set_rig_box(42, [300., 0., 0.], 0., CENTER, HALF));
        assert_eq!(w.rig_boxes[0].1, handle);
        assert!(hit(&mut w, [300., 500., 50.], [0., -1., 0.]));
        assert!(!hit(&mut w, [0., 500., 50.], [0., -1., 0.]));
        w.refresh_npc_obstacles();
        let foot = w.npc_obstacles().next().unwrap();
        assert!((foot.center[0] - 300.).abs() < 0.1 && (foot.center[1] + 4.9).abs() < 0.1, "{:?}", foot.center);
        // A rig whose box changes size gets a new one, and still only one.
        assert!(w.set_rig_box(42, [300., 0., 0.], 0., CENTER, [40., 90., 90.]));
        assert_ne!(w.rig_boxes[0].1, handle);
        assert_eq!((w.rig_boxes.len(), w.npc_obstacles().count()), (1, 1));
        w.remove_ref(42);
        assert!(!hit(&mut w, [300., 500., 50.], [0., -1., 0.]));
    }

    #[test]
    fn a_rig_box_is_walked_round_by_npcs() {
        let mut w = still();
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        assert_eq!(w.npc_obstacles().count(), 1);
        // Marked and unmarked as a target (a mod's own shapes), and in a new size.
        for target in [true, false] {
            w.set_rig_target(42, target);
            assert_eq!(w.npc_obstacles().count(), 1);
        }
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, [40., 90., 90.]));
        assert_eq!(w.npc_obstacles().count(), 1);
    }

    #[test]
    fn a_rig_box_is_shot_but_never_in_the_way() {
        let mut w = still();
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        // Sweeps, overlaps and every ray but weapon fire pass it.
        let ball = Shape::Sphere { radius: 20. };
        let at = |translation| Iso { translation, ..Iso::IDENTITY };
        let any = Default::default();
        let q = w.queries();
        assert!(q.sweep(&ball, &at([-200., 0., 50.]), [400., 0., 0.], &any).unwrap().is_none());
        assert!(q.overlap(&ball, &at([0., 0., 50.]), &any).unwrap().is_empty());
        assert!(q.ray_all([500., 0., 50.], [-1., 0., 0.], 1000., &any).is_empty());
        let shot = w.queries().meeting_rig_boxes().ray([500., 0., 50.], [-1., 0., 0.], 1000., &any);
        assert_eq!(shot.map(|h| h.owner.key()), Some(crate::Key::Ref(42)));
        // A body walking at its middle goes straight through.
        let mut c = w.add_character(0x14, Default::default(), [-150., 0., 0.]);
        walk(&mut w, &mut c, [200., 0.], 90);
        assert!(c.feet[0] > 100. && c.feet[1].abs() < 0.1, "{:?}", c.feet);
        // Loose things do not rest on it either.
        let debris = w.spawn_debris_box([0., 0., 300.], [5.; 3], [0., 0., -600.]).unwrap();
        for _ in 0..60 {
            w.step();
        }
        assert!(w.debris_pose(debris).unwrap().0[2] < 0.);
    }

    #[test]
    fn an_eye_beside_a_rig_sees_into_it_and_a_weapon_stops_on_it() {
        let mut w = still();
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        // From beside the horse down to a point inside it, as a mod's prompt looks.
        let (eye, dir) = ([95., 0., 108.], [-95., 0., -28.]);
        let any = Default::default();
        assert!(w.queries().ray(eye, dir, 99., &any).is_none());
        let weapon = w.queries().meeting_rig_boxes().ray(eye, dir, 99., &any);
        assert_eq!(weapon.map(|h| h.owner.key()), Some(crate::Key::Ref(42)));
    }

    #[test]
    fn a_rider_and_a_pillion_are_carried_into_a_rig_box() {
        // Each body starts outside, at the stirrup, and is driven to its seat. The same path
        // with no box ends at the same place: the box holds nothing back.
        let carry = |w: &mut PhysWorld| {
            let mut rider = w.add_character(0x14, Default::default(), [-49., 0., 0.]);
            walk(w, &mut rider, [98., 0.], 30);
            let mut pillion = w.add_character(5, Default::default(), [49., -60., 0.]);
            walk(w, &mut pillion, [-98., 0.], 30);
            (rider, pillion)
        };
        let mut w = still();
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        // The mod has no shapes of its own here.
        let (rider, pillion) = carry(&mut w);
        let (free_rider, free_pillion) = carry(&mut still());
        for (boxed, free) in [(&rider, &free_rider), (&pillion, &free_pillion)] {
            assert!((0..3).all(|i| (boxed.feet[i] - free.feet[i]).abs() < 0.01), "{:?} {:?}", boxed.feet, free.feet);
        }
        // Both got there, short of a step or so.
        assert!(rider.feet[0].abs() < 6. && pillion.feet[0].abs() < 6., "{:?} {:?}", rider.feet, pillion.feet);
        // The third-person camera, behind and above them, is not pulled in.
        let camera = crate::Filter {
            exclude: vec![rider.key(), pillion.key()],
            exclude_layers: crate::layers::object_ignores().union(crate::layers::actor_volumes()),
            ..Default::default()
        };
        assert!(w.queries().ray([0., 0., 160.], [0., -1., -0.5], 400., &camera).is_none());
    }

    #[test]
    fn a_rig_box_with_someone_in_it_does_not_shield_them() {
        let mut w = still();
        assert!(w.set_rig_box(42, [0.; 3], 0., CENTER, HALF));
        // Brushing its side is not being in it.
        w.add_character(5, Default::default(), [-49., 0., 0.]);
        w.step();
        assert!(hit(&mut w, [500., 0., 50.], [-1., 0., 0.]));
        w.add_character(0x14, Default::default(), [0., 0., 60.]);
        w.step();
        let shot = w.queries().meeting_rig_boxes().ray([500., 0., 120.], [-1., 0., 0.], 1000., &Default::default());
        assert_eq!(shot.map(|h| h.owner), Some(crate::world::Owner::Character { id: 0x14 }));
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
