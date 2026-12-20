//! Read active solver pairs and contacts near a character controller's capsule.

use rapier3d::prelude::*;

use crate::{layers, Owner, PhysWorld};

#[derive(Clone, Copy)]
pub struct ContactSide {
    pub owner: Owner,
    /// A generational collider identity for static geometry. A reference can
    /// own multiple distinct static colliders.
    pub static_collider: Option<(u32, u32)>,
}

impl PhysWorld {
    pub(crate) fn contact_side(&self, handle: ColliderHandle, owner: Owner, collider: &Collider) -> ContactSide {
        let static_geometry = match owner {
            Owner::Terrain { .. } => true,
            Owner::Ref { form_id, layer: layers::STATIC | layers::TERRAIN, .. } => {
                collider.parent().is_some_and(|body| {
                    self.w.bodies[body].is_fixed()
                        && !self.keyframed.get(&form_id).is_some_and(|bodies| bodies.contains(&body))
                })
            }
            _ => false,
        };
        ContactSide { owner, static_collider: static_geometry.then(|| handle.into_raw_parts()) }
    }

    /// Solver contacts between rigid bodies. Controller pairs are collected separately
    /// because a controller keeps its skin gap even while pressing against an obstacle.
    pub fn visit_rigid_contacts(&self, mut visit: impl FnMut(ContactSide, ContactSide)) {
        for pair in self.w.narrow_phase.contact_pairs().filter(|p| p.has_any_active_contact()) {
            let side = |handle| {
                let collider = self.w.colliders.get(handle)?;
                let owner = Owner::decode(collider.user_data)?;
                if matches!(owner, Owner::Character { .. }) {
                    return None;
                }
                let body = collider.parent()?;
                // Standalone combat hit volumes are ray targets, not physics contacts.
                if matches!(owner, Owner::Actor { .. }) && !self.ragdoll_of.contains_key(&body) {
                    return None;
                }
                Some(self.contact_side(handle, owner, collider))
            };
            if let (Some(a), Some(b)) = (side(pair.collider1), side(pair.collider2)) {
                visit(a, b);
            }
        }
    }
}
