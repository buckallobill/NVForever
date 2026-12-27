use super::*;
use crate::codemod_anim_ik::AnimIkRuntime;
use crate::codemod_vfx::CodemodVfxState;
use nvf_play::codemod_p2d::BodyProp;
use nvf_play::coop_vehicles::{CoopVehicles, PropReplica};

fn mount(
    body: &BodyProp,
    meshes: Option<&CodemodVfxState>,
    rigs: Option<&AnimIkRuntime>,
    missing: &mut BTreeSet<(HandleToken, Entity)>,
    token: HandleToken,
) -> Option<Entity> {
    if let Some(root) = meshes.and_then(|v| v.mesh_root_entity(&body.owner, body.parent)) {
        return Some(root);
    }
    let rig = rigs?.rigs.get(&(body.owner.clone(), body.parent))?;
    match &body.prop.part {
        None => Some(rig.root),
        Some(name) => {
            let joint = rig
                .find_node_index(name)
                .and_then(|index| rig.node_entities.get(&index));
            if joint.is_none() && missing.insert((token, rig.root)) {
                warn!("rig prop {}: missing bone {name}", body.prop.asset);
            }
            joint.copied()
        }
    }
}

#[derive(Component)]
pub(crate) struct SharedProp {
    token: u64,
    spec: PropReplica,
}

struct CachedProp {
    parent: Entity,
    spec: PropReplica,
    visible: bool,
    root: Option<Entity>,
}

#[derive(Default)]
pub(crate) struct BodyRender {
    // A failed load stays cached until its mount or asset changes.
    props: BTreeMap<(bool, u64), CachedProp>,
    remote: BTreeMap<u64, (Entity, Transform)>,
    missing: BTreeSet<(HandleToken, Entity)>,
}

type Sources<'w> = (
    Option<Res<'w, Phase2dBridge>>,
    Option<Res<'w, Phase2aBridge>>,
    Option<Res<'w, CodemodVfxState>>,
    Option<Res<'w, AnimIkRuntime>>,
    Option<Res<'w, CoopVehicles>>,
);

type Assets3d<'w> = (
    ResMut<'w, Assets<Mesh>>,
    ResMut<'w, Assets<StandardMaterial>>,
    ResMut<'w, Assets<Image>>,
);

pub(crate) fn drive(
    (bridge, loader, vfx, rigs, coop): Sources,
    (mut meshes, mut materials, mut images): Assets3d,
    (mut pbr, mut cache, mut binds): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    mut commands: Commands,
    mut state: Local<BodyRender>,
    time: Res<Time>,
) {
    let (Some(bridge), Some(loader)) = (bridge, loader) else {
        return;
    };
    let mut desired = BTreeMap::new();
    let mut mounts = BTreeMap::new();
    let local = bridge.body_props();
    state.missing.retain(|(token, root)| {
        local
            .get(token)
            .and_then(|body| {
                rigs.as_deref()?
                    .rigs
                    .get(&(body.owner.clone(), body.parent))
            })
            .is_some_and(|rig| rig.root == *root)
    });
    for (&token, body) in local.iter() {
        let Some(parent) = mount(
            body,
            vfx.as_deref(),
            rigs.as_deref(),
            &mut state.missing,
            token,
        ) else {
            continue;
        };
        let net = token.get();
        let anchor = *mounts.entry(parent).or_insert(net);
        let prop = &body.prop;
        let spec = PropReplica {
            mount: anchor,
            mod_id: body.owner.mod_id.to_string(),
            asset: prop.asset.clone(),
            tint: prop.tint,
            local: Transform {
                translation: Vec3::from_array(prop.local.translation),
                rotation: Quat::from_array(prop.local.rotation),
                scale: Vec3::from_array(prop.local.scale),
            },
        };
        desired.insert((false, net), (parent, spec, prop.visible));
    }

    let mut active = BTreeSet::new();
    if let Some(share) = coop {
        for (net, spec, target) in share.remote_props() {
            let (entity, pose) = state
                .remote
                .entry(spec.mount)
                .or_insert_with(|| {
                    let root = commands.spawn((target, Visibility::Inherited, crate::shadow_rate::ShadowMotion::default())).id();
                    (root, target)
                });
            if active.insert(spec.mount) && *pose != target {
                let t = 1. - (-30. * time.delta_secs()).exp();
                pose.translation = pose.translation.lerp(target.translation, t);
                pose.rotation = pose.rotation.slerp(target.rotation, t);
                pose.scale = pose.scale.lerp(target.scale, t);
                commands.entity(*entity).insert(*pose);
            }
            desired.insert((true, net), (*entity, spec.clone(), true));
        }
    }
    state.props.retain(|key, cached| {
        let old = &cached.spec;
        if desired.get(key).is_some_and(|(entity, spec, _)| {
            *entity == cached.parent
                && spec.mod_id == old.mod_id
                && spec.asset == old.asset
                && spec.tint == old.tint
        }) {
            return true;
        }
        if let Some(root) = cached.root {
            commands.entity(root).try_despawn();
        }
        false
    });
    state.remote.retain(|id, (entity, _)| {
        if active.contains(id) {
            return true;
        }
        commands.entity(*entity).try_despawn();
        false
    });
    for (key, (parent, spec, visible)) in desired {
        let vis = if visible {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if let Some(cached) = state.props.get_mut(&key) {
            if cached.spec != spec || cached.visible != visible {
                if let Some(root) = cached.root {
                    commands.entity(root).insert((spec.local, vis));
                    if !key.0 {
                        commands.entity(root).insert(SharedProp {
                            token: key.1,
                            spec: spec.clone(),
                        });
                    }
                }
                cached.spec = spec;
                cached.visible = visible;
            }
            continue;
        }
        {
            let root = crate::codemod_gltf::load_and_spawn_gltf(
                &mut commands,
                &loader,
                &spec.mod_id,
                &spec.asset,
                spec.tint,
                spec.local,
                vis,
                cache.as_deref_mut(),
                &mut meshes,
                &mut materials,
                pbr.as_deref_mut(),
                &mut images,
                binds.as_deref_mut(),
            )
            .map_err(|err| warn!("body prop {}: {err}", spec.asset))
            .ok()
            .map(|(root, _)| {
                commands.entity(root).insert(ChildOf(parent));
                if !key.0 {
                    commands.entity(root).insert(SharedProp {
                        token: key.1,
                        spec: spec.clone(),
                    });
                }
                root
            });
            state.props.insert(
                key,
                CachedProp {
                    parent,
                    spec,
                    root,
                    visible,
                },
            );
        }
    }
}

// Read after transform propagation so ride interpolation and animated joints
// are included. Guest machines need no matching local handle or skeleton.
pub(crate) fn capture(
    share: Option<ResMut<CoopVehicles>>,
    props: Query<(&SharedProp, &ChildOf, &InheritedVisibility)>,
    transforms: Query<&GlobalTransform>,
) {
    let Some(mut share) = share.filter(|s| s.recording_props()) else {
        return;
    };
    let mut specs = BTreeMap::new();
    let mut poses = BTreeMap::new();
    for (prop, parent, visibility) in &props {
        if !visibility.get() {
            continue;
        }
        if let Ok(tf) = transforms.get(parent.parent()) {
            poses
                .entry(prop.spec.mount)
                .or_insert_with(|| tf.compute_transform());
            specs.insert(prop.token, prop.spec.clone());
        }
    }
    share.record_props(specs, poses);
}
