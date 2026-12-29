//! Produce exactly the node maps the common pose and socket code consumes.
use super::*;
use crate::codemod_gltf::SpawnedGltfRig;
use bevy::image::CompressedImageFormatSupport;
use fnv_codemod::phase3e::NifSelection;
use nvf_assets::{GameData, NifMaterial, TextureCache, nif_spawn::rig};

#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct RigAssets<'w> {
    data: Option<Res<'w, GameData>>,
    materials: Option<ResMut<'w, Assets<NifMaterial>>>,
    textures: Option<ResMut<'w, TextureCache>>,
    formats: Option<Res<'w, CompressedImageFormatSupport>>,
}

/// The host has committed the spawn and may have committed a seat or
/// shapes in that same callback. Retire those even if there is no ECS root.
pub(super) fn failed(
    mounts: Option<&nvf_play::codemod_p2d::Phase2dBridge>, owner: &OwnerScope, token: HandleToken,
) {
    use fnv_codemod::owned_handles::{HandleKind, OwnedResource};
    use fnv_codemod::phase2d::{Phase2dAction, Phase2dHost};
    if let Some(mounts) = mounts {
        mounts.apply_actions(&[Phase2dAction::Scope(fnv_codemod::ScopeEvent::HandlesReleased {
            owner: owner.clone(),
            released: vec![(token, OwnedResource::new(HandleKind::SkinnedRig, 0))],
        })]);
    }
}

pub(super) fn basis() -> Quat {
    Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)
}

// Conjugate every node, so the existing bone-to-game conversion works even
// with a turn at the root. Only the leaf mesh's vertices stay in NIF axes.
fn node_transform(local: Transform) -> Transform {
    let b = basis();
    Transform {
        translation: b * local.translation,
        rotation: (b * local.rotation * b.conjugate()).normalize(),
        scale: local.scale,
    }
}

pub(super) fn joint_sample(sample: JointSample) -> JointSample {
    let b = basis();
    JointSample {
        rotation: (b * sample.rotation * b.conjugate()).normalize(),
        offset: b * sample.offset,
        ..sample
    }
}

impl RigAssets<'_> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn(
        &mut self, commands: &mut Commands, bridge: &Phase2aBridge, owner: &str,
        path: &str, selection: &NifSelection, root_transform: Transform,
        meshes: &mut Assets<Mesh>, images: &mut Assets<Image>,
    ) -> Result<SpawnedGltfRig, String> {
        let model = self.prepare(bridge, owner, path, selection, images)?;
        let materials = self.materials.as_deref_mut().ok_or("NIF materials unavailable")?;
        Ok(spawn_parts(commands, root_transform, model, meshes, materials))
    }

    pub(super) fn prepare(
        &mut self, bridge: &Phase2aBridge, owner: &str, path: &str,
        selection: &NifSelection, images: &mut Assets<Image>,
    ) -> Result<rig::Prepared, String> {
        selection.validate(path)?;
        let data = self.data.as_deref().ok_or("game archives unavailable")?;
        let textures = self.textures.as_deref_mut().ok_or("texture cache unavailable")?;
        let private = path.starts_with("assets/");
        let bytes = if private {
            bridge.read_mod_asset(owner, path, &[".nif"], rig::MAX_BYTES)?
        } else {
            data.read_at_most(path, rig::MAX_BYTES, rig::MAX_BYTES)
                .ok_or_else(|| format!("no mounted NIF {path:?}"))?
                .map_err(|e| format!("bounded NIF read: {e}"))?
        };
        rig::prepare(
            &bytes, selection.root_node.as_deref(), selection.joints.as_deref(), data,
            (textures, images, self.formats.as_deref()),
            |name, limit| {
                if !private || !name.ends_with(".dds") { return Ok(None); }
                bridge.read_optional_mod_dds(owner, name, limit)
            },
        )
    }
}

fn spawn_parts(
    commands: &mut Commands, root_transform: Transform, model: rig::Prepared,
    meshes: &mut Assets<Mesh>, materials: &mut Assets<NifMaterial>,
) -> SpawnedGltfRig {
    let root = commands.spawn((root_transform, Visibility::Visible)).id();
    let mut result = SpawnedGltfRig {
        root,
        node_entities: BTreeMap::new(),
        node_base_transforms: BTreeMap::new(),
        node_parents: BTreeMap::new(),
        named_nodes: model.names,
        animations: Vec::new(),
        morphs: Vec::new(),
        bounds: Some(model.bounds),
    };
    for node in model.nodes {
        let parent = node.parent.map_or(root, |i| result.node_entities[&i]);
        let local = node_transform(node.local);
        let entity = commands.spawn((local, Visibility::Inherited, ChildOf(parent))).id();
        result.node_entities.insert(node.block, entity);
        result.node_base_transforms.insert(node.block, local);
        result.node_parents.insert(node.block, node.parent);
    }
    for part in model.parts {
        let parent = part.parent.map_or(root, |i| result.node_entities[&i]);
        let local = Transform::from_rotation(basis()) * part.local;
        commands.spawn((
            local, Visibility::Inherited, ChildOf(parent),
            Mesh3d(meshes.add(part.mesh)), MeshMaterial3d(materials.add(part.material)),
        ));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turned_socket_and_its_mesh_agree_in_game_axes() {
        let local = Transform::from_xyz(0., 10., 3.).with_rotation(Quat::from_rotation_x(0.7));
        let delta = JointSample { rotation: Quat::from_rotation_z(1.2), offset: Vec3::Y, weight: 1. };
        let pose = joint_sample(delta);
        let mut node = node_transform(local);
        node.rotation *= pose.rotation;
        node.translation += pose.offset;
        let root = game_transform_to_bevy([3., 2., 1.], Quat::from_rotation_z(0.4).to_array(), 2.);
        let mesh = root * node * Transform::from_rotation(basis());
        let game = Vec3::new(3., 2., 1.) + Quat::from_rotation_z(0.4) *
            (2. * (local.translation + delta.offset + local.rotation * (delta.rotation * Vec3::X)));
        assert!(mesh.transform_point(Vec3::X).distance(basis() * game) < 1e-4);
        let socket = basis().conjugate() * (root * node).rotation * basis();
        assert!((socket * Vec3::X).distance(Quat::from_rotation_z(0.4) * local.rotation * delta.rotation * Vec3::X) < 1e-4);
    }
}
