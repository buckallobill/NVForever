//! Rig joints held at an actor's bone (`rig-chains@0.4.0`, `tie-rig-joint`).
//!
//! A mod writes its rig once a movement step, from bones it read a frame before. An arm and the
//! view it hangs from move every frame, so a joint written to a hand is beside it whenever either
//! turns. A tied joint is put at the bone after the transforms are propagated: both are then read
//! exactly as this frame draws them. The joints named in `follow` take up the shift, less with
//! every bit of the way along them, so none is torn from the next.

use super::{find_live_bone_index, resolve_actor_entity, AnimIkRuntime, LiveSkinnedRig, LivingActorRigQuery, PLAYER_REF};
use crate::player_body::PlayerBody;
use crate::ragdoll::Corpse;
use bevy::math::{Affine3A, Vec3A};
use bevy::prelude::*;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::HandleToken;
use fnv_codemod::phase3e::JointTie;
use nvf_assets::actor::LiveSkeleton;
use nvf_play::codemod_p2c::Phase2cBridge;
use nvf_play::codemod_p3e::fnv_codemod;
use std::collections::BTreeMap;

pub(super) struct Tie {
    spec: JointTie,
    follow: Vec<usize>,
}

/// Tie `joint` or let it go.
pub(super) fn change(runtime: &mut AnimIkRuntime, key: (OwnerScope, HandleToken), joint: &str, tie: Option<JointTie>) {
    let Some(rig) = runtime.rigs.get(&key) else { return };
    let Some(node) = rig.find_node_index(joint) else {
        warn!("codemod[anim-ik]: {} ties {joint:?}, which its rig does not have", key.0.mod_id);
        return;
    };
    let Some(spec) = tie else {
        if let Some(ties) = runtime.ties.get_mut(&key) {
            ties.remove(&node);
            if ties.is_empty() {
                runtime.ties.remove(&key);
            }
        }
        return;
    };
    let follow = spec.follow.iter().filter_map(|name| {
        let found = rig.find_node_index(name);
        if found.is_none() {
            warn!("codemod[anim-ik]: {name:?} cannot follow {joint:?}: {}'s rig does not have it", key.0.mod_id);
        }
        found
    }).collect();
    runtime.ties.entry(key).or_default().insert(node, Tie { spec, follow });
}

/// Where the tied joints and their followers go. `at` is where a node is drawn, `bone` where the
/// bone of a tie is; a tie without its bone moves nothing.
fn tied_places(
    ties: &BTreeMap<usize, Tie>,
    at: impl Fn(usize) -> Option<Affine3A>,
    bone: impl Fn(&JointTie) -> Option<Affine3A>,
) -> BTreeMap<usize, Affine3A> {
    let mut shifts: BTreeMap<usize, Vec3> = BTreeMap::new();
    let mut held = Vec::new();
    for (&node, tie) in ties {
        let weight = tie.spec.weight;
        let (Some(joint), Some(bone)) = (at(node), bone(&tie.spec).filter(|b| b.is_finite())) else { continue };
        if weight <= 0.0 {
            continue;
        }
        let from = Vec3::from(joint.translation);
        let shift = (bone.transform_point3(tie.spec.pos.into()) - from) * weight;
        let (mut last, mut along) = (from, 0.0);
        let mut ways = Vec::with_capacity(tie.follow.len());
        for &node in &tie.follow {
            let Some(place) = at(node) else { continue };
            let place = Vec3::from(place.translation);
            along += last.distance(place);
            last = place;
            ways.push((node, along));
        }
        let count = ways.len() as f32;
        for (i, (node, way)) in ways.into_iter().enumerate() {
            // All in one spot, as a rope wound up in the hand, there is no way to go by.
            let gone = if along > 1e-3 { way / along } else { (i + 1) as f32 / count };
            let share = 1.0 - gone;
            *shifts.entry(node).or_insert(Vec3::ZERO) += shift * share;
        }
        held.push((node, tie, joint, bone, shift));
    }
    let mut places: BTreeMap<usize, Affine3A> = shifts.iter().filter_map(|(&node, &shift)| {
        let mut place = at(node)?;
        place.translation += Vec3A::from(shift);
        Some((node, place))
    }).collect();
    for (node, tie, joint, bone, shift) in held {
        let weight = tie.spec.weight;
        // A joint that is tied and follows another tie obeys its own as far as that holds it.
        let others = shifts.get(&node).copied().unwrap_or_default() * (1.0 - weight);
        let (scale, mut turn, from) = joint.to_scale_rotation_translation();
        if let Some(q) = tie.spec.rot {
            let (_, bone_turn, _) = bone.to_scale_rotation_translation();
            turn = turn.slerp((bone_turn * Quat::from_array(q)).normalize(), weight).normalize();
        }
        places.insert(node, Affine3A::from_scale_rotation_translation(scale, turn, from + shift + others));
    }
    places
}

/// Put the nodes at `places` and carry along what hangs from them.
fn settle(
    rig: &LiveSkinnedRig,
    places: &BTreeMap<usize, Affine3A>,
    children: &Query<&Children>,
    drawn: &mut Query<(&mut Transform, &mut GlobalTransform)>,
) {
    let wanted: std::collections::HashMap<Entity, Affine3A> =
        places.iter().filter_map(|(node, &place)| Some((*rig.node_entities.get(node)?, place))).collect();
    let Ok(root) = drawn.get(rig.root).map(|(_, g)| g.affine()) else { return };
    let mut open = vec![(rig.root, root, false)];
    while let Some((parent, parent_at, parent_moved)) = open.pop() {
        let Ok(children) = children.get(parent) else { continue };
        for &child in children {
            let Ok((mut local, mut global)) = drawn.get_mut(child) else { continue };
            let (at, moved) = if let Some(&place) = wanted.get(&child) {
                // The next frame writes the rig's own pose here again.
                *local = Transform::from_matrix(Mat4::from(parent_at.inverse() * place));
                (place, true)
            } else if parent_moved {
                (parent_at * local.compute_affine(), true)
            } else {
                (global.affine(), false)
            };
            if moved {
                *global = GlobalTransform::from(at);
            }
            open.push((child, at, moved));
        }
    }
}

/// The bones of the actors a mod can name.
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct ActorBones<'w, 's> {
    p2c: Option<Res<'w, Phase2cBridge>>,
    actors: LivingActorRigQuery<'w, 's>,
    player: Option<Res<'w, PlayerBody>>,
    skeletons: Query<'w, 's, (), (With<LiveSkeleton>, Without<Corpse>)>,
    live: Query<'w, 's, &'static LiveSkeleton, Without<Corpse>>,
}

impl ActorBones<'_, '_> {
    fn find(&self, tie: &JointTie) -> Option<Entity> {
        let player = self.player.as_deref();
        let actor = self.p2c.as_deref().map_or(tie.actor, |b| b.resolve_world_ref(tie.actor));
        if let Some(body) = player.filter(|_| actor == PLAYER_REF) {
            if tie.first_person.unwrap_or_else(|| body.first_person_drawn()) {
                return body.first_person_bone(&tie.bone);
            }
        }
        let root = resolve_actor_entity(tie.actor, self.p2c.as_deref(), &self.actors, player, &self.skeletons)?;
        let skeleton = self.live.get(root).ok()?;
        Some(skeleton.get(find_live_bone_index(skeleton, &tie.bone)?)?.entity)
    }
}

pub(super) fn hold_tied_joints(
    runtime: Res<AnimIkRuntime>,
    bones: ActorBones,
    children: Query<&Children>,
    mut drawn: Query<(&mut Transform, &mut GlobalTransform)>,
) {
    for (key, ties) in &runtime.ties {
        let Some(rig) = runtime.rigs.get(key) else { continue };
        let at = |entity: Entity| drawn.get(entity).ok().map(|(_, g)| g.affine());
        let places = tied_places(ties, |node| at(*rig.node_entities.get(&node)?), |tie| at(bones.find(tie)?));
        if !places.is_empty() {
            settle(rig, &places, &children, &mut drawn);
        }
    }
}

#[cfg(test)]
mod tests;
