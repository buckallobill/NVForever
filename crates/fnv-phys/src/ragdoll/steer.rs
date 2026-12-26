//! Steering a falling actor's ragdoll towards where the same fall went elsewhere
//! (docs/spec-notes/ragdoll.md §4 "Steering"): two games of one co-op session each run the
//! ragdoll of a knocked-down actor, and the same throw gives them similar falls, not the
//! same one.
//!
//! Before every fixed step ([`PhysWorld::step`]) the velocities of a steered ragdoll
//! ([`PhysWorld::steer_ragdoll`]) are changed as the player's grab changes a held body's
//! (`crate::grab`): towards the speed that closes the gap, by no more than a force allows.
//! The bodies stay dynamic, so walls and floors stop them.
//!
//! - **Place**: one change of velocity, worked out from the gap of the first body (the
//!   pelvis), goes to every body alike, so no joint feels it. Level only: the height is left
//!   to gravity and the ground.
//! - **Turn**: the chest and the pelvis are turned, the chest first: until it is nearly
//!   round, the pelvis goes along with its turn rather than its own. The limbs follow by
//!   their joints.
//! - **Lying** (the pelvis or the chest touches something): only small corrections, and a
//!   body that lies far from the wanted turn, on its other side, is left as it lies.
//! - **End**: setting a velocity keeps a body awake, so steering ends by itself once the
//!   ragdoll has lain [`SteerParams::lying_time`], before it should come to rest.

use super::loose_pose;
use crate::convert::{self, vec3};
use crate::grab::towards;
use crate::world::PhysWorld;
use fnv_collide::Iso;
use rapier3d::math::Rotation;
use rapier3d::prelude::*;

/// The chest's gap (radians) from which on the pelvis only goes along with it; nearer, the
/// pelvis is turned more and more by its own [design].
const CHEST_FIRST: f32 = 1.0;

/// A ragdoll slower than this (game units a second) counts as lying for the end of the
/// steering, whatever it rests on [design: with its trunk off the ground, over a rail or on
/// its own arms, it would be steered on and never sleep].
const SLOW: f32 = 20.0;

/// Where a ragdoll is steered to: a moment of the fall it is to be like.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RagdollSteer {
    /// The place of the first body's bone (the pelvis), game units; its height is not used.
    pub at: [f32; 3],
    /// How fast that place moves, game units a second; its height is not used.
    pub velocity: [f32; 3],
    /// The first body's bone's rotation, row-major.
    pub turn: [f32; 9],
    /// The chest's body, by index in the ragdoll's bodies, and its bone's rotation. `None`
    /// for a skeleton without one: the first body alone is turned.
    pub chest: Option<(usize, [f32; 9])>,
}

/// How a ragdoll is steered. Every value is [design], to be tuned on real falls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SteerParams {
    /// Share of the gap in place closed a second (1/s).
    pub stiffness: f32,
    /// Fastest the ragdoll is moved, game units a second.
    pub max_speed: f32,
    /// Largest force on the whole ragdoll, mass (kg) × game units / s².
    pub max_force: f32,
    /// Share of the gap in turn closed a second (1/s).
    pub turn_stiffness: f32,
    /// Fastest a body is turned, radians a second.
    pub max_spin: f32,
    /// Largest torque on each turned body, N·m.
    pub max_torque: f32,
    /// Lying: the fastest a gap in place is closed, game units a second.
    pub lying_speed: f32,
    /// Lying: the share of [`SteerParams::max_torque`] left.
    pub lying_torque: f32,
    /// Lying: a body farther than this from its wanted turn (radians) is not turned.
    pub lying_turn: f32,
    /// How long it is steered once it lies, seconds.
    pub lying_time: f32,
}

impl Default for SteerParams {
    fn default() -> Self {
        SteerParams {
            stiffness: 6.0,
            max_speed: 400.0,
            max_force: 100_000.0,
            turn_stiffness: 8.0,
            max_spin: 8.0,
            max_torque: 100.0,
            lying_speed: 40.0,
            lying_torque: 0.1,
            lying_turn: 0.6,
            lying_time: 0.5,
        }
    }
}

/// A ragdoll's steering.
#[derive(Debug, Clone)]
pub(crate) struct Steering {
    to: RagdollSteer,
    params: SteerParams,
    /// The wanted rotations of the first body's bone and the chest's.
    pelvis: Rotation,
    chest: Option<(usize, Rotation)>,
    /// How long it has lain while it was steered, seconds.
    lain: f32,
}

impl Steering {
    fn over(&self) -> bool {
        self.lain >= self.params.lying_time
    }
}

/// The shortest turn from `from` to `to`, as an axis times its angle (radians).
fn turn_between(from: Rotation, to: Rotation) -> Vector {
    let q = (to * from.inverse()).normalize();
    let q = if q.w < 0.0 { -q } else { q };
    q.to_scaled_axis()
}

impl PhysWorld {
    /// Steer actor `form_id`'s falling ragdoll towards `to` from the next step on, or change
    /// where it is steered to. Returns false, changing nothing, when there is nothing to
    /// steer: no ragdoll, a placed object's, a living actor's rig, one at rest, asleep or
    /// settling, one the player holds, one whose steering is over
    /// ([`SteerParams::lying_time`]; until [`PhysWorld::stop_steering`]), or values that are
    /// not finite or no rotation. A chest that was not built is left out.
    pub fn steer_ragdoll(&mut self, form_id: u32, to: &RagdollSteer, params: SteerParams) -> bool {
        if self.ragdoll_held(form_id) || self.ragdoll_asleep(form_id) || self.ragdoll_settling(form_id) {
            return false;
        }
        if !to.at.iter().chain(&to.velocity).all(|v| v.is_finite()) {
            return false;
        }
        let Ok(pelvis) = convert::rotation(&to.turn) else { return false };
        let chest = match to.chest.map(|(i, r)| (i, convert::rotation(&r))) {
            Some((_, Err(_))) => return false,
            Some((i, Ok(r))) => Some((i, r)),
            None => None,
        };
        let Some(r) = self.ragdolls.get_mut(&form_id).filter(|r| !r.object && !r.living) else { return false };
        if r.bodies.first().copied().flatten().is_none() || r.steer.as_ref().is_some_and(Steering::over) {
            return false;
        }
        let chest = chest.filter(|&(i, _)| i != 0 && r.bodies.get(i).copied().flatten().is_some());
        let lain = r.steer.as_ref().map_or(0.0, |s| s.lain);
        r.steer = Some(Steering { to: *to, params, pelvis, chest, lain });
        true
    }

    /// Let a steered ragdoll fall on by itself; one whose steering was over can be steered
    /// anew (it was thrown again). Returns whether it was steered until now.
    pub fn stop_steering(&mut self, form_id: u32) -> bool {
        let steered = self.ragdoll_steered(form_id);
        if let Some(r) = self.ragdolls.get_mut(&form_id) {
            r.steer = None;
        }
        steered
    }

    /// Whether the ragdoll is being steered ([`PhysWorld::steer_ragdoll`]).
    pub fn ragdoll_steered(&self, form_id: u32) -> bool {
        self.ragdolls.get(&form_id).and_then(|r| r.steer.as_ref()).is_some_and(|s| !s.over())
    }

    /// Set the steered ragdolls' velocities for the next step (see the module notes).
    pub(crate) fn drive_steering(&mut self) {
        let steered: Vec<(u32, Steering)> = self.ragdolls.iter().filter_map(|(&id, r)| Some((id, r.steer.clone().filter(|s| !s.over())?))).collect();
        for (id, s) in steered {
            if self.ragdoll_held(id) || self.ragdoll_settling(id) || self.ragdoll_asleep(id) {
                continue;
            }
            let lies = self.touches_other(id, 0) || s.chest.is_some_and(|(i, _)| self.touches_other(id, i));
            self.steer_place(id, &s, lies);
            self.steer_turn(id, &s, lies);
            let slow = self.ragdoll_mass_center(id).is_some_and(|(_, v, _)| vec3(v).length() < SLOW);
            if lies || slow {
                let dt = self.params.dt;
                if let Some(s) = self.ragdolls.get_mut(&id).and_then(|r| r.steer.as_mut()) {
                    s.lain += dt;
                }
            }
        }
    }

    /// Whether body `body` of the ragdoll touches anything but the ragdoll's own bodies.
    fn touches_other(&self, form_id: u32, body: usize) -> bool {
        let handle = self.ragdolls.get(&form_id).and_then(|r| r.bodies.get(body).copied().flatten());
        let Some(b) = handle.and_then(|h| self.w.bodies.get(h)) else { return false };
        b.colliders().iter().any(|&c| {
            self.w.contact_pairs_with(c).filter(|p| p.has_any_active_contact()).any(|p| {
                let other = if p.collider1 == c { p.collider2 } else { p.collider1 };
                let parent = self.w.colliders.get(other).and_then(|o| o.parent());
                parent.and_then(|h| self.ragdoll_of.get(&h)).is_none_or(|&(f, _)| f != form_id)
            })
        })
    }

    /// One level change of velocity for every body: from the ragdoll's own (its mass
    /// centre's, which a limb swinging hardly changes) towards the wanted place's plus what
    /// closes the first body's gap.
    fn steer_place(&mut self, form_id: u32, s: &Steering, lies: bool) {
        let (k, dt, p) = (self.k, self.params.dt, &s.params);
        let level = |v: [f32; 3]| Vector::new(v[0], v[1], 0.0) * k;
        let Some((_, velocity, mass)) = self.ragdoll_mass_center(form_id) else { return };
        let Some(node) = self.bone_pose(form_id, 0) else { return };
        let mut gap = level(s.to.at) - node.translation;
        gap.z = 0.0;
        let closing = if lies { p.lying_speed.min(p.max_speed) } else { p.max_speed };
        let want = (level(s.to.velocity) + (gap * p.stiffness).clamp_length_max(closing * k)).clamp_length_max(p.max_speed * k);
        let now = level(velocity);
        let dv = towards(now, want, p.max_force / mass.max(1e-3) * dt * k) - now;
        let Some(r) = self.ragdolls.get(&form_id) else { return };
        for &h in r.bodies.iter().flatten() {
            if let Some(body) = self.w.bodies.get_mut(h).filter(|b| b.is_dynamic()) {
                body.set_linvel(body.linvel() + dv, true);
            }
        }
    }

    /// Turn the chest and the first body towards their wanted turns.
    fn steer_turn(&mut self, form_id: u32, s: &Steering, lies: bool) {
        let gap = |i: usize, to: Rotation| Some(turn_between(self.bone_pose(form_id, i)?.rotation, to));
        let Some(own) = gap(0, s.pelvis) else { return };
        let chest = s.chest.and_then(|(i, to)| Some((i, gap(i, to)?)));
        let pelvis = chest.map_or(own, |(_, c)| own.lerp(c, (c.length() / CHEST_FIRST).min(1.0)));
        let torque = s.params.max_torque * if lies { s.params.lying_torque } else { 1.0 };
        let far = |g: Vector| lies && g.length() > s.params.lying_turn;
        // Either one too far round: both are left, not one turned against the other.
        if far(own) || chest.is_some_and(|(_, c)| far(c)) {
            return;
        }
        for (i, gap) in chest.into_iter().chain([(0, pelvis)]) {
            self.steer_spin(form_id, i, gap, torque, &s.params);
        }
    }

    /// Change one body's spin towards the one that closes the turn `gap`.
    fn steer_spin(&mut self, form_id: u32, body: usize, gap: Vector, torque: f32, p: &SteerParams) {
        let dt = self.params.dt;
        let handle = self.ragdolls.get(&form_id).and_then(|r| r.bodies.get(body).copied().flatten());
        let Some(b) = handle.and_then(|h| self.w.bodies.get_mut(h)).filter(|b| b.is_dynamic()) else { return };
        // The largest moment, so that the torque is within its cap about every axis.
        let inertia = b.mass_properties().local_mprops.principal_inertia().max_element();
        if !(inertia.is_finite() && inertia > 0.0) {
            return;
        }
        let want = (gap * p.turn_stiffness).clamp_length_max(p.max_spin);
        b.set_angvel(towards(b.angvel(), want, torque / inertia * dt), true);
    }

    /// The pose of a ragdoll body's bone, in the physics engine's units.
    fn bone_pose(&self, form_id: u32, body: usize) -> Option<rapier3d::math::Pose> {
        let r = self.ragdolls.get(&form_id)?;
        let b = self.w.bodies.get(r.bodies.get(body).copied().flatten()?)?;
        let local: &Iso = r.local.get(body)?;
        Some(*b.position() * loose_pose(local, self.k)?.inverse())
    }
}
