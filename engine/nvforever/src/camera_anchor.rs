//! Where an attached code-mod camera's anchor is drawn this frame
//! ([`nvf_play::camera_attach`]): from the local transforms as they stand before propagation, so
//! the camera and what it rides are on the same frame.

use bevy::math::Affine3A;
use bevy::prelude::*;
use nvf_play::camera_attach::{Anchor, AnchorFrame, AttachedCamera};
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2d::Phase2dBridge;
use nvf_play::codemod_p4b::Phase4bBridge;
use nvf_play::codemod_ride::RideToggle;
use nvf_play::space;

use crate::codemod_anim_ik::AnimIkRuntime;
use crate::codemod_vehicles::{chassis_frame, CodemodVehiclesRenderState};
use crate::death_cam::DeathCam;
use crate::limbs::ActorRig;
use crate::player_knockdown::PlayerKnockdown;

type Nodes<'w, 's> = Query<'w, 's, (&'static Transform, Option<&'static ChildOf>)>;

/// The entity's world transform from its own and its parents' transforms as they are now.
fn drawn(entity: Entity, nodes: &Nodes) -> Option<Affine3A> {
    let (local, parent) = nodes.get(entity).ok()?;
    let mut world = local.compute_affine();
    let mut up = parent.map(ChildOf::parent);
    while let Some(entity) = up {
        let (local, parent) = nodes.get(entity).ok()?;
        world = local.compute_affine() * world;
        up = parent.map(ChildOf::parent);
    }
    Some(world)
}

fn game_pos(world: Affine3A) -> Vec3 {
    Vec3::from_array(space::to_game(Vec3::from(world.translation)))
}

fn turn_of(world: Affine3A) -> Quat {
    world.to_scale_rotation_translation().1
}

struct Anchors<'a, 'w, 's> {
    vehicles: Option<&'a CodemodVehiclesRenderState>,
    bridge: Option<&'a Phase2dBridge>,
    p4b: Option<&'a Phase4bBridge>,
    ride: Option<&'a RideToggle>,
    rigs: Option<&'a AnimIkRuntime>,
    nodes: &'a Nodes<'w, 's>,
}

impl Anchors<'_, '_, '_> {
    fn vehicle(&self, token: HandleToken, part: Option<&str>) -> Option<AnchorFrame> {
        let rv = self.vehicles?.get_rendered(token)?;
        let (root, _) = self.nodes.get(rv.root).ok()?;
        let mut frame = chassis_frame(root.rotation, rv.model_rot);
        let mut pos = game_pos(drawn(rv.root, self.nodes)?);
        if let Some(name) = part {
            // The part's place, turned as far as the part has turned from how it was built.
            let &(entity, rest) = rv.parts.get(name)?;
            let (now, _) = self.nodes.get(entity).ok()?;
            frame = chassis_frame(
                root.rotation * now.rotation * rest.rotation.inverse(),
                rv.model_rot,
            );
            pos = game_pos(drawn(entity, self.nodes)?);
        }
        let mut exclude: Vec<u32> = Vec::new();
        if let Some(bridge) = self.bridge {
            exclude.extend(
                bridge
                    .render_snapshot()
                    .iter()
                    .filter(|v| v.token == token)
                    .map(|v| v.phys_id),
            );
        }
        exclude.extend(
            self.p4b
                .and_then(|b| b.vehicle_ref_for_host_token(token.get())),
        );
        Some(AnchorFrame {
            pos,
            frame,
            exclude,
        })
    }

    fn bike(&self, root: Entity) -> Option<AnchorFrame> {
        let world = drawn(root, self.nodes)?;
        // A bike's root faces +X with +Y up; an anchor faces +Y with +Z up.
        let axes = Quat::from_mat3(&Mat3::from_cols(Vec3::Z, Vec3::X, Vec3::Y));
        let frame = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2) * turn_of(world) * axes;
        let exclude = self
            .ride
            .and_then(|r| r.chassis_ref(root))
            .into_iter()
            .collect();
        Some(AnchorFrame {
            pos: game_pos(world),
            frame: frame.normalize(),
            exclude,
        })
    }

    fn rig(&self, mod_id: &str, token: u64, bone: Option<&str>) -> Option<AnchorFrame> {
        let rig = self
            .rigs?
            .rigs
            .iter()
            .find(|((_, t), rig)| t.get() == token && rig.owner.mod_id.as_ref() == mod_id)?
            .1;
        let root = drawn(rig.root, self.nodes)?;
        let at = match bone {
            Some(name) => drawn(
                *rig.node_entities.get(rig.named_nodes.get(name)?)?,
                self.nodes,
            )?,
            None => root,
        };
        Some(AnchorFrame {
            pos: game_pos(at),
            frame: chassis_frame(turn_of(root), Quat::IDENTITY),
            exclude: rig.vats_ref_id.into_iter().collect(),
        })
    }
}

/// Write the attached camera's anchor as drawn this frame; `None` when it is gone.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve(
    mut attached: ResMut<AttachedCamera>,
    vehicles: Option<Res<CodemodVehiclesRenderState>>,
    bridge: Option<Res<Phase2dBridge>>,
    p4b: Option<Res<Phase4bBridge>>,
    ride: Option<Res<RideToggle>>,
    rigs: Option<Res<AnimIkRuntime>>,
    knockdown: Option<Res<PlayerKnockdown>>,
    death: Option<Res<DeathCam>>,
    actors: Query<(Entity, &ActorRig)>,
    nodes: Nodes,
) {
    // The engine's own knockdown and death views keep the camera.
    let engine_view = knockdown.is_some_and(|k| k.active()) || death.is_some_and(|d| d.down());
    let Some(anchor) = attached
        .spec()
        .filter(|_| !engine_view)
        .map(|s| s.anchor.clone())
    else {
        attached.anchor = None;
        return;
    };
    let anchors = Anchors {
        vehicles: vehicles.as_deref(),
        bridge: bridge.as_deref(),
        p4b: p4b.as_deref(),
        ride: ride.as_deref(),
        rigs: rigs.as_deref(),
        nodes: &nodes,
    };
    attached.anchor = match &anchor {
        Anchor::Vehicle { token, part } => {
            HandleToken::new(*token).and_then(|t| anchors.vehicle(t, part.as_deref()))
        }
        Anchor::Rig {
            mod_id,
            token,
            bone,
        } => anchors.rig(mod_id, *token, bone.as_deref()),
        Anchor::Actor { id } => actors
            .iter()
            .find(|(_, rig)| rig.reference == *id)
            .and_then(|(entity, _)| {
                let world = drawn(entity, &nodes)?;
                let frame = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2) * turn_of(world);
                Some(AnchorFrame {
                    pos: game_pos(world),
                    frame: frame.normalize(),
                    exclude: Vec::new(),
                })
            }),
        Anchor::Seated => match anchors
            .ride
            .and_then(|r| r.mounted_root().or(r.local_pillion_root()))
        {
            Some(root) => anchors.bike(root),
            None => anchors
                .bridge
                .and_then(Phase2dBridge::player_seat_info)
                .and_then(|(token, _)| anchors.vehicle(token, None)),
        },
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use nvf_play::camera_attach::{AttachSpec, Want};
    use std::sync::Arc;

    /// An actor at game (100, 200, 30), under a parent that turns game axes to Bevy's.
    fn actor(world: &mut World) -> Entity {
        let parent = world
            .spawn(Transform::from_rotation(Quat::from_rotation_x(
                -std::f32::consts::FRAC_PI_2,
            )))
            .id();
        let skel = nvf_assets::actor::PreparedSkeleton::default();
        let rig = ActorRig {
            reference: 7,
            base: 1,
            body: 1,
            skeleton: String::new(),
            skel: Arc::new(skel),
            nodes: Vec::new(),
            base_scale: 1.0,
        };
        world
            .spawn((
                rig,
                Transform::from_xyz(100.0, 200.0, 30.0),
                ChildOf(parent),
            ))
            .id()
    }

    #[test]
    fn an_actor_anchor_follows_it_and_goes_with_it() {
        let mut world = World::new();
        let e = actor(&mut world);
        world.init_resource::<AttachedCamera>();
        world
            .resource_mut::<AttachedCamera>()
            .set(Want::Attached(AttachSpec::new(Anchor::Actor { id: 7 })));
        world.run_system_once(resolve).expect("resolve runs");
        let at = world
            .resource::<AttachedCamera>()
            .anchor
            .clone()
            .expect("found");
        assert!(
            at.pos.distance(Vec3::new(100.0, 200.0, 30.0)) < 0.01,
            "{}",
            at.pos
        );
        assert!((at.frame * Vec3::Y).distance(Vec3::Y) < 1e-4);
        assert!((at.frame * Vec3::Z).distance(Vec3::Z) < 1e-4);
        world.despawn(e);
        world.run_system_once(resolve).expect("resolve runs");
        assert!(world.resource::<AttachedCamera>().anchor.is_none());
    }
}
