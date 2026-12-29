//! IK targets and limb impulses on everyone but the player themself: another player's copy, a
//! companion, an NPC.
//!
//! The pose such a body is drawn in is settled last of all: a seat turns and moves the body, and
//! another player at a bike's bars is posed whole, legs too, over whatever the bone overrides laid
//! (`vehicle_passengers::grips::hold`). A target solved before that was lost without a word, and one
//! on a body a mod poses was solved from the pose under the mod's. So these bend the bones as they
//! are about to be drawn, and give them back before anything reads them again.
//!
//! The player's own body keeps its place in the bone overrides (`apply_anim_ik_actor_overrides`): their
//! own seat takes the pose from there and puts the hands back on the bars after it.
use super::*;

#[derive(Resource, Default)]
struct DrawnIk {
    /// Each bone bent this frame and where it was, in the order they were bent.
    original: Vec<(Entity, Transform)>,
}

pub(crate) struct DrawnIkPlugin;

impl Plugin for DrawnIkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<AnimIkRuntime>()
            .init_resource::<DrawnIk>()
            // Last laid, first taken off.
            .add_systems(First, restore.before(crate::vehicle_passengers::grips::restore))
            .add_systems(
                PostUpdate,
                bend.after(BoneOverrideSystems::Apply)
                    .after(crate::vehicle_passengers::lock_seated_rigs)
                    .after(crate::vehicle_passengers::motion::draw)
                    .after(crate::vehicle_passengers::grips::hold)
                    .before(bevy::transform::TransformSystems::Propagate)
                    .run_if(|bridge: Option<Res<Phase3eBridge>>| bridge.is_some_and(|b| b.has_active_layers())),
            );
    }
}

fn restore(mut drawn: ResMut<DrawnIk>, mut transforms: Query<&mut Transform>) {
    for (bone, was) in drawn.original.drain(..).rev() {
        if let Ok(mut t) = transforms.get_mut(bone) {
            *t = was;
        }
    }
}

/// Where `bone` is about to be drawn, before the transforms are propagated.
fn placed(mut bone: Entity, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> Option<Transform> {
    let mut place = transforms.get(bone).ok()?.compute_affine();
    while let Ok(child) = parents.get(bone) {
        bone = child.parent();
        if let Ok(t) = transforms.get(bone) {
            place = t.compute_affine() * place;
        }
    }
    let (scale, rotation, translation) = place.to_scale_rotation_translation();
    (scale.is_finite() && rotation.is_finite() && translation.is_finite()).then_some(Transform { translation, rotation, scale })
}

fn bend(
    bridge: Option<Res<Phase3eBridge>>,
    (p2c, seats): (Option<Res<Phase2cBridge>>, Option<Res<nvf_play::codemod_p2d::Phase2dBridge>>),
    mut runtime: ResMut<AnimIkRuntime>,
    (rigs, live): (LivingActorRigQuery, Query<&LiveSkeleton, Without<Corpse>>),
    parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>,
    mut drawn: ResMut<DrawnIk>,
) {
    let Some(bridge) = bridge else { return };
    let body = |actor: u32| rigs.iter().find(|(_, rig)| rig.reference == actor).and_then(|(root, _)| live.get(root).ok());
    let mut turn = |transforms: &mut Query<&mut Transform>, bone: Entity, by: Quat, weight: f32| {
        if let Ok(mut t) = transforms.get_mut(bone) {
            drawn.original.push((bone, *t));
            t.rotation = turned(t.rotation, by, weight);
        }
    };

    for layer in bridge.active_ik_layers() {
        let IkSubject::Actor(actor) = layer.spec.subject else { continue };
        let actor = world_ref(actor, p2c.as_deref());
        let weight = layer.spec.weight.clamp(0.0, 1.0);
        if actor == PLAYER_REF || weight <= 1e-5 {
            continue;
        }
        let Some(skel) = body(actor) else {
            runtime.tell_unapplied(&layer, actor, NO_BODY);
            continue;
        };
        let Some(chain) = chain_bones(skel, &layer.spec) else {
            runtime.tell_unapplied(&layer, actor, NO_BONES);
            continue;
        };
        let chain: Vec<Entity> = chain.into_iter().filter_map(|i| Some(skel.get(i)?.entity)).collect();
        let world: Option<Vec<Transform>> = chain.iter().map(|&bone| placed(bone, &transforms, &parents)).collect();
        let locals: Option<Vec<Transform>> = chain.iter().map(|&bone| transforms.get(bone).ok().copied()).collect();
        let Some((world, locals)) = world.zip(locals) else {
            runtime.tell_unapplied(&layer, actor, NO_PLACE);
            continue;
        };
        let ride = runtime.rider_frame(seats.as_deref(), actor, &layer.owner, |e| transforms.get(e).ok().copied());
        for (&bone, by) in chain.iter().zip(chain_turns(&layer.spec, &world, &locals, ride)) {
            turn(&mut transforms, bone, by, weight);
        }
    }

    for layer in bridge.active_ragdoll_layers() {
        let actor = world_ref(layer.spec.actor, p2c.as_deref());
        if actor == PLAYER_REF {
            continue;
        }
        let Some(spring) = runtime.springs.get(&(actor, layer.spec.bone_group)).filter(|s| !s.is_at_rest()) else { continue };
        let Some(skel) = body(actor) else { continue };
        for &(name, share) in ragdoll_group_bones(layer.spec.bone_group) {
            let weight = (layer.spec.blend_weight * share).clamp(0.0, 1.0);
            let bone = find_live_bone_index(skel, name).and_then(|i| skel.get(i));
            if let Some(bone) = bone.filter(|_| weight > 1e-5) {
                turn(&mut transforms, bone.entity, spring.deflection_quat(), weight);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_codemod::modifiers::{InstanceGeneration, LayerName, SessionEpoch, TierKind};

    #[test]
    fn a_layer_that_does_nothing_is_told_of_once() {
        let mut runtime = AnimIkRuntime::default();
        let layer = ActiveIkLayer {
            owner: OwnerScope::new(SessionEpoch::FIRST, "legs", InstanceGeneration(1), TierKind::Gameplay),
            layer: LayerName::new("leg").unwrap(),
            spec: IkTargetSpec {
                subject: IkSubject::Actor(7),
                solver: IkSolver::TwoBone,
                limb: IkLimb::RightLeg,
                chain_bones: Vec::new(),
                target_pos: [0.0; 3],
                pole_vec: None,
                weight: 1.0,
                iterations: 1,
            },
        };
        for _ in 0..3 {
            runtime.tell_unapplied(&layer, 7, NO_BODY);
        }
        assert_eq!(runtime.told.len(), 1);
        runtime.tell_unapplied(&layer, 7, NO_BONES);
        assert_eq!(runtime.told.len(), 2, "another reason is news");
        for actor in 0..1000 {
            runtime.tell_unapplied(&layer, actor, NO_BODY);
        }
        assert_eq!(runtime.told.len(), MAX_TOLD);
    }
}
