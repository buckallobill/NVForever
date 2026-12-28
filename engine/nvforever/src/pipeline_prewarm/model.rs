//! Specialize a loaded model for the player view before culling can see it.
//! Only the asset IDs cross worlds. Eviction still releases every handle, and
//! visible meshes use the normal Bevy specialization cache whether we got
//! there first or not.

use crate::codemod_gltf_pbr::{CachedGltfNode, CodemodAssetCache};
use bevy::asset::UntypedAssetId;
use bevy::material::key::{ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::pbr::{nvf_material_mesh_key, PreparedMaterial, ViewKeyCache};
use bevy::prelude::*;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::sync_world::MainEntity;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
use std::collections::VecDeque;

const CAPACITY: usize = 256;
const PER_FRAME: usize = 8;
const MAX_ATTEMPTS: u8 = 60;

struct Request {
    mesh: AssetId<Mesh>,
    material: UntypedAssetId,
    skinned: bool,
    attempts: u8,
}

#[derive(Default)]
pub(crate) struct Requests(VecDeque<Request>);

impl Requests {
    pub(crate) fn add(&mut self, nodes: &[CachedGltfNode]) {
        for node in nodes {
            for prim in &node.primitives {
                if self.0.len() == CAPACITY {
                    return;
                }
                let material = prim.pbr_ext_handle.as_ref().map(|h| h.id().untyped())
                    .or_else(|| prim.standard_handle.as_ref().map(|h| h.id().untyped()));
                if let Some(material) = material {
                    self.0.push_back(Request {
                        mesh: prim.mesh.id(), material, skinned: node.skin.is_some(), attempts: 0,
                    });
                }
            }
            self.add(&node.children);
        }
    }

    /// Admit the complete set together. Retry next frame if ordinary models filled the queue.
    pub(crate) fn marks(&mut self, layouts: [AssetId<Mesh>; 2], materials: &[UntypedAssetId]) -> bool {
        if CAPACITY - self.0.len() < 3 * materials.len() {
            return false;
        }
        let [plain, skin] = layouts;
        for &material in materials {
            // The first frame of a skin may not yet have previous joint matrices.
            for (mesh, skinned) in [(plain, false), (skin, false), (skin, true)] {
                self.0.push_back(Request { mesh, material, skinned, attempts: 0 });
            }
        }
        true
    }

    fn discard_evicted(&mut self, meshes: &Assets<Mesh>) {
        // Code-mod meshes retain MAIN_WORLD usage while upload is pending.
        self.0.retain(|r| meshes.contains(r.mesh));
    }

    fn process(&mut self, mut specialize: impl FnMut(&Request) -> bool) {
        for _ in 0..self.0.len().min(PER_FRAME) {
            let mut request = self.0.pop_front().unwrap();
            // GPU uploads can span frames. Rotate misses behind other models
            // and eventually forget evicted or failed assets.
            request.attempts += 1;
            if !specialize(&request) && request.attempts < MAX_ATTEMPTS {
                self.0.push_back(request);
            }
        }
    }
}

#[derive(Resource, Default)]
struct Pending {
    requests: Requests,
    camera: Option<MainEntity>,
    log: bool,
}

pub(super) fn install(app: &mut App) {
    // These backends compile inline (bevy_render create_pipeline_task).
    if cfg!(any(target_os = "macos", target_arch = "wasm32")) {
        return;
    }
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render.insert_resource(Pending {
        log: std::env::var_os("NVF_PLAY_TEST_PIPELINE_LOG").is_some(),
        ..default()
    })
        .add_systems(ExtractSchedule, extract)
        .add_systems(Render, warm.in_set(RenderSystems::Prepare).run_if(has_work));
    app.init_resource::<CodemodAssetCache>();
    app.world_mut().resource_mut::<CodemodAssetCache>().prewarm = Some(default());
}

fn extract(mut main: ResMut<MainWorld>, mut pending: ResMut<Pending>) {
    if !pending.requests.0.is_empty() {
        if let Some(meshes) = main.get_resource::<Assets<Mesh>>() {
            pending.requests.discard_evicted(meshes);
        }
    }
    if let Some(mut cache) = main.get_resource_mut::<CodemodAssetCache>() {
        if let Some(new) = &mut cache.bypass_change_detection().prewarm {
            let free = CAPACITY - pending.requests.0.len();
            let take = free.min(new.0.len());
            pending.requests.0.extend(new.0.drain(..take));
        }
    }
    if !pending.requests.0.is_empty() {
        pending.camera = main.query_filtered::<Entity, With<nvf_play::PlayerCamera>>()
            .single(&main).ok().map(MainEntity::from);
    }
}

fn has_work(pending: Res<Pending>) -> bool {
    !pending.requests.0.is_empty() && pending.camera.is_some()
}

fn warm(world: &mut World) {
    let camera = world.resource::<Pending>().camera;
    let Some(&view_key) = world.resource::<ViewKeyCache>().iter()
        .find_map(|(view, key)| (Some(view.main_entity) == camera).then_some(key)) else { return };
    world.resource_scope(|world, mut pending: Mut<Pending>| {
        let log = pending.log;
        pending.requests.process(|request| {
            let Some(mesh) = world.resource::<RenderAssets<RenderMesh>>().get(request.mesh) else { return false };
            let Some(material) = world.resource::<ErasedRenderAssets<PreparedMaterial>>().get(request.material) else { return false };
            let properties = material.properties.clone();
            let Some(specialize) = properties.base_specialize else { return true };
            let key = nvf_material_mesh_key(view_key, mesh, material, request.skinned);
            let key = ErasedMaterialPipelineKey {
                type_id: request.material.type_id(),
                mesh_key: ErasedMeshPipelineKey::new(key),
                material_key: properties.material_key.clone(),
            };
            let layout = mesh.layout.clone();
            match specialize(world, key, &layout, &properties) {
                Ok(id) if log => info!("model prewarm: main pipeline {} skinned={}", id.id(), request.skinned),
                Err(err) => warn!("model prewarm: {err}"),
                _ => {}
            }
            true
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codemod_gltf_pbr::{CachedGltfPrimitive, CodemodPbrMaterial};

    fn node() -> CachedGltfNode {
        CachedGltfNode {
            node_index: 0, name: None, transform: Transform::IDENTITY, skin: None,
            primitives: vec![CachedGltfPrimitive {
                far_mesh: None,
                mesh: default(), rest: Mat4::IDENTITY, morphs: None, material_name: None,
                base_material: default(), standard_handle: Some(default()),
                pbr_ext: None, pbr_ext_handle: None,
            }],
            children: vec![],
        }
    }

    #[test]
    fn mark_requests_cover_both_skin_states_and_wait_for_room_as_a_group() {
        let mut meshes = Assets::<Mesh>::default();
        let ids = [0, 1].map(|_| meshes.add(Mesh::from(Cuboid::default())).id());
        let material = Handle::<StandardMaterial>::default().id().untyped();
        let mut queue = Requests::default();
        queue.add(&vec![node(); CAPACITY - 2]);
        assert!(!queue.marks(ids, &[material]));
        assert_eq!(queue.0.len(), CAPACITY - 2);
        queue.0.clear();
        assert!(queue.marks(ids, &[material]));
        let keys: Vec<_> = queue.0.iter().map(|r| (r.mesh, r.skinned)).collect();
        assert_eq!(keys, [(ids[0], false), (ids[1], false), (ids[1], true)]);
    }

    #[test]
    fn evicted_meshes_free_slots_before_the_next_transfer() {
        let mut meshes = Assets::<Mesh>::default();
        let mut old = node();
        old.primitives[0].mesh = meshes.add(Mesh::from(Cuboid::default()));
        let mut survivor = node();
        survivor.primitives[0].mesh = meshes.add(Mesh::from(Cuboid::default()));
        let mut queue = Requests::default();
        queue.add(&vec![old.clone(); CAPACITY - 1]);
        queue.add(std::slice::from_ref(&survivor));
        queue.process(|_| false);
        meshes.remove(old.primitives[0].mesh.id());
        queue.discard_evicted(&meshes);
        assert_eq!(queue.0.len(), 1);
        assert_eq!(queue.0[0].mesh, survivor.primitives[0].mesh.id());
    }

    #[test]
    fn a_delayed_upload_does_not_hold_up_a_skinned_child_or_repeat_a_hit() {
        let mut root = node();
        let mut child = node();
        child.skin = Some(0);
        child.primitives[0].standard_handle = None;
        child.primitives[0].pbr_ext_handle = Some(default());
        root.children.push(child);
        let mut requests = Requests::default();
        requests.add(&[root]);
        let mut seen = Vec::new();
        requests.process(|r| {
            seen.push((r.material.type_id(), r.skinned));
            r.skinned
        });
        assert_eq!(seen, [
            (std::any::TypeId::of::<StandardMaterial>(), false),
            (std::any::TypeId::of::<CodemodPbrMaterial>(), true),
        ]);
        assert_eq!(requests.0.len(), 1);
        requests.process(|r| {
            assert!(!r.skinned);
            true
        });
        assert!(requests.0.is_empty());
    }

    #[test]
    fn work_is_bounded_and_evicted_assets_age_out() {
        let mut requests = Requests::default();
        requests.add(&vec![node(); CAPACITY + 1]);
        assert_eq!(requests.0.len(), CAPACITY);
        requests.process(|_| true);
        assert_eq!(requests.0.len(), CAPACITY - PER_FRAME);
        requests.0.truncate(1);
        for _ in 0..MAX_ATTEMPTS {
            requests.process(|_| false);
        }
        assert!(requests.0.is_empty());
    }
}
