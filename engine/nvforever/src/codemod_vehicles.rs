//! Articulated multi-node `.glb` / `.gltf` & procedural vehicle renderer for
//! Code Mods 0.2 Phase 2D (`engine/nvforever`).
//!
//! Spawns each active vehicle from `Phase2dBridge::render_snapshot()`, tracks
//! named glTF child nodes (`part_name -> (Entity, base_transform)`), syncs the
//! chassis pose via similarity conjugation (`Rx(-90°) * q * Rx(+90°)`) so Y-up
//! `.glb` vehicles sit cleanly upright in Bevy space, and applies real-time
//! `set-part-transform` offsets for spinning wheels, steering wheels, rotors,
//! and aiming turrets.

use bevy::prelude::*;
use nvf_codemods::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_codemods::codemod_p2a::fnv_codemod::phase2d::{ModelForward, ModelTransform};
use nvf_codemods::codemod_p2a::Phase2aBridge;
use nvf_codemods::codemod_p2d::{PartTransform, Phase2dBridge};
use std::collections::{BTreeMap, BTreeSet};

/// Synthetic world-reference FormID base for spawned Code Mods vehicles so VATS
/// object targeting maps `FormId -> HandleToken` without aliasing raw tokens.
const VEHICLE_VATS_REF_BASE: u32 = 0x7E90_0000;

struct RenderedVehicle {
    model_rot: Quat,
    model_scale: f32,
    root: Entity,
    asset: String,
    parts: BTreeMap<String, (Entity, Transform)>,
    ref_id: u32,
    last_collider_pos: [f32; 3],
}

fn vehicle_collider_box(center: [f32; 3]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let [cx, cy, cz] = center;
    let (hx, hy, hz) = (48.0, 90.0, 28.0);
    let verts = vec![
        [cx - hx, cy - hy, cz - hz],
        [cx + hx, cy - hy, cz - hz],
        [cx + hx, cy + hy, cz - hz],
        [cx - hx, cy + hy, cz - hz],
        [cx - hx, cy - hy, cz + hz],
        [cx + hx, cy - hy, cz + hz],
        [cx + hx, cy + hy, cz + hz],
        [cx - hx, cy + hy, cz + hz],
    ];
    let indices = vec![
        [0, 1, 2], [0, 2, 3], [4, 6, 5], [4, 7, 6],
        [0, 5, 1], [0, 4, 5], [2, 7, 3], [2, 6, 7],
        [0, 3, 7], [0, 7, 4], [1, 5, 6], [1, 6, 2],
    ];
    (verts, indices)
}

#[derive(Resource, Default)]
pub struct CodemodVehiclesRenderState {
    vehicles: BTreeMap<HandleToken, RenderedVehicle>,
    next_ref_seq: u32,
}

impl CodemodVehiclesRenderState {
    #[cfg(test)]
    pub(crate) fn preview_fixture(token: HandleToken, root: Entity, node: Entity) -> Self {
        let mut state = Self::default();
        state.vehicles.insert(token, RenderedVehicle {
            model_rot: Quat::IDENTITY,
            model_scale: 1.0,
            root,
            asset: "assets/a.glb".into(),
            parts: BTreeMap::from([("hood".into(), (node, Transform::IDENTITY))]),
            ref_id: 0,
            last_collider_pos: [0.0; 3],
        });
        state
    }

    pub(crate) fn preview_target(&self, token: HandleToken, node: Option<&str>) -> Option<Entity> {
        let vehicle = self.vehicles.get(&token)?;
        match node {
            Some(name) => vehicle.parts.get(name).map(|part| part.0),
            None => Some(vehicle.root),
        }
    }
}

fn view_rotation(q: [f32; 4]) -> Quat {
    let raw = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    let game_q = if raw.length_squared() > 1e-8 {
        raw.normalize()
    } else {
        Quat::IDENTITY
    };
    let z_to_y = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    (z_to_y * game_q * z_to_y.conjugate()).normalize()
}

// The two hubs can be children of different axles. Stop before the chassis,
// whose transform places the whole model in the world.
fn wheel_delta(world: &World, root: Entity, parts: &BTreeMap<String, (Entity, Transform)>) -> Option<Vec3> {
    let position = |name: &str| -> Option<Vec3> {
        let mut node = parts.get(name)?.0;
        let mut point = Vec3::ZERO;
        while node != root {
            point = world.get::<Transform>(node)?.transform_point(point);
            node = world.get::<ChildOf>(node)?.parent();
        }
        Some(point)
    };
    Some(position("wheel_fl")? - position("wheel_rl")?)
}

/// Detect `.glb` axis orientation and metre-vs-game-unit scale ONCE from wheel hub markers.
fn detect_model_convention(delta: Option<Vec3>) -> (Quat, f32) {
    if let Some(delta) = delta {
        let (dx, dz) = (delta.x, delta.z);
        let span = dx.abs().max(dz.abs());
        let rot = if dx.abs() > dz.abs() && dx > 0.0 {
            // +X forward in glTF -> rotate +90 deg around Bevy +Y to align with Bevy -Z (engine +Y).
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)
        } else {
            Quat::IDENTITY
        };
        let scale = if span > 0.2 && span < 15.0 { 70.0 } else { 1.0 };
        return (rot, scale);
    }
    (Quat::IDENTITY, 1.0)
}

/// The model's scale and facing: what its mod set (`vehicles.set-model-transform`), and the
/// guess from its wheel nodes for whatever it left out.
fn model_convention(
    delta: Option<Vec3>,
    set: &ModelTransform,
) -> (Quat, f32) {
    let (detected_rot, detected_scale) = detect_model_convention(delta);
    // Each rotation turns the model's forward axis onto Bevy -Z (engine +Y).
    let rot = match set.forward {
        None => detected_rot,
        Some(ModelForward::NegZ) => Quat::IDENTITY,
        Some(ModelForward::PosX) => Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        Some(ModelForward::NegX) => Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2),
        Some(ModelForward::PosZ) => Quat::from_rotation_y(std::f32::consts::PI),
    };
    (rot, set.scale.unwrap_or(detected_scale))
}

fn chassis_transform(pos: [f32; 3], rot: [f32; 4], model_rot: Quat, model_scale: f32) -> Transform {
    Transform {
        translation: nvf_play::space::to_bevy(pos),
        rotation: (view_rotation(rot) * model_rot).normalize(),
        scale: Vec3::splat(model_scale),
    }
}

fn apply_part_override(
    base: Transform,
    ov: PartTransform,
    model_rot: Quat,
    model_scale: f32,
) -> Transform {
    let inv_rot = model_rot.conjugate();
    let inv_scale = if model_scale > 1e-4 { 1.0 / model_scale } else { 1.0 };
    let delta_pos = (inv_rot * nvf_play::space::to_bevy(ov.local_pos)) * inv_scale;
    let delta_rot = (inv_rot * view_rotation(ov.local_rot) * model_rot).normalize();
    let scale = Vec3::new(
        base.scale.x * ov.local_scale[0],
        base.scale.y * ov.local_scale[1],
        base.scale.z * ov.local_scale[2],
    );
    Transform {
        translation: base.translation + delta_pos,
        rotation: (base.rotation * delta_rot).normalize(),
        scale,
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn drive_vehicles(
    (bridge2d, bridge2a, p4b): (
        Option<Res<Phase2dBridge>>,
        Option<Res<Phase2aBridge>>,
        Option<Res<nvf_codemods::codemod_p4b::Phase4bBridge>>,
    ),
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    mut state: ResMut<CodemodVehiclesRenderState>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (mut pbr_materials, mut asset_cache, mut inverse_bindposes): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    mut transforms: Query<&mut Transform>,
) {
    let Some(bridge2d) = bridge2d else { return };
    let snapshot = bridge2d.render_snapshot();
    let active_tokens: BTreeSet<HandleToken> = snapshot.iter().map(|v| v.token).collect();

    // 1. Despawn retired or unloaded vehicles cleanly.
    let stale: Vec<HandleToken> = state
        .vehicles
        .keys()
        .copied()
        .filter(|t| !active_tokens.contains(t))
        .collect();
    for tok in stale {
        if let Some(rv) = state.vehicles.remove(&tok) {
            commands.entity(rv.root).try_despawn();
            if let Some(phys) = phys.as_deref_mut() {
                phys.world.remove_ref(rv.ref_id);
            }
        }
        if let Some(p4b) = p4b.as_deref() {
            p4b.unbind_vehicle_ref(tok);
        }
    }

    // 2. Spawn new vehicles and sync chassis + articulated part transforms.
    for item in snapshot {
        let tf = chassis_transform(item.pos, item.rot, Quat::IDENTITY, 1.0);
        let needs_spawn = match state.vehicles.get(&item.token) {
            Some(existing) => existing.asset != item.asset || p4b.as_deref().is_some_and(|bridge| {
                !bridge.update_vehicle_pose(item.token, item.phys_id, existing.ref_id, item.pos)
            }),
            None => true,
        };
        if needs_spawn {
            if let Some(old) = state.vehicles.remove(&item.token) {
                commands.entity(old.root).try_despawn();
                if let Some(phys) = phys.as_deref_mut() {
                    phys.world.remove_ref(old.ref_id);
                }
                if let Some(p4b) = p4b.as_deref() {
                    p4b.unbind_vehicle_ref(item.token);
                }
            }
            let lower = item.asset.to_ascii_lowercase();
            let (root, parts) = if (lower.ends_with(".glb") || lower.ends_with(".gltf"))
                && bridge2a.is_some()
            {
                let b2a = bridge2a.as_deref().unwrap();
                match crate::codemod_gltf::load_and_spawn_gltf(
                    &mut commands,
                    b2a,
                    &item.mod_id,
                    &item.asset,
                    None,
                    tf,
                    Visibility::Visible,
                    asset_cache.as_deref_mut(),
                    &mut meshes,
                    &mut materials,
                    pbr_materials.as_deref_mut(),
                    &mut images,
                    inverse_bindposes.as_deref_mut(),
                ) {
                    Ok(spawned) => spawned,
                    Err(e) => {
                        warn!(
                            "codemod[vehicles]: failed to load glTF {} for mod {}: {e}",
                            item.asset, item.mod_id
                        );
                        bridge2d.report_load_failed(item.token);
                        continue;
                    }
                }
            } else {
                let mesh_h = meshes.add(
                    crate::codemod_vfx::procedural_mesh(&item.asset)
                        .unwrap_or_else(|| Mesh::from(Cuboid::new(96.0, 48.0, 180.0))),
                );
                let mat_h = materials.add(StandardMaterial {
                    base_color: Color::srgb(0.65, 0.35, 0.18),
                    perceptual_roughness: 0.7,
                    ..default()
                });
                let e = commands
                    .spawn((
                        Mesh3d(mesh_h),
                        MeshMaterial3d(mat_h),
                        tf,
                        Visibility::Visible,
                        crate::place_layers::InCurrentPlace,
                    ))
                    .id();
                (e, BTreeMap::new())
            };
            if let Some(model) = item.model {
                // ChildOf and the node transforms exist once the spawn commands have run.
                let token = item.token;
                commands.queue(move |world: &mut World| {
                    world.resource_scope(|world, mut state: Mut<CodemodVehiclesRenderState>| {
                        let Some(rv) = state.vehicles.get_mut(&token).filter(|v| v.root == root) else { return };
                        let delta = if model.scale.is_none() || model.forward.is_none() {
                            wheel_delta(world, root, &rv.parts)
                        } else {
                            None
                        };
                        (rv.model_rot, rv.model_scale) = model_convention(delta, &model);
                        if let Some(mut chassis) = world.get_mut::<Transform>(root) {
                            chassis.rotation = (tf.rotation * rv.model_rot).normalize();
                            chassis.scale = Vec3::splat(rv.model_scale);
                        }
                    });
                });
            }
            let ref_id = VEHICLE_VATS_REF_BASE.wrapping_add(state.next_ref_seq);
            state.next_ref_seq = state.next_ref_seq.wrapping_add(1);
            if let Some(phys) = phys.as_deref_mut() {
                let (verts, indices) = vehicle_collider_box(item.pos);
                // For queries only, and not ground to the vehicle's own wheels: it would stand
                // on the box and rise with it as the box follows.
                phys.world.add_query_trimesh(ref_id, &verts, &indices);
                phys.world.set_vehicle_own_refs(item.phys_id, [ref_id]);
                phys.world.update_queries();
            }
            if let Some(p4b) = p4b.as_deref() {
                p4b.bind_vehicle_ref(item.token, ref_id);
                p4b.bind_vehicle_body(item.phys_id, ref_id);
                p4b.update_bound_object_pose(ref_id, item.pos);
            }
            state.vehicles.insert(
                item.token,
                RenderedVehicle {
                    model_rot: Quat::IDENTITY,
                    model_scale: 1.0,
                    root,
                    asset: item.asset,
                    parts,
                    ref_id,
                    last_collider_pos: item.pos,
                },
            );
        }

        if let Some(rv) = state.vehicles.get_mut(&item.token) {
            let dx = item.pos[0] - rv.last_collider_pos[0];
            let dy = item.pos[1] - rv.last_collider_pos[1];
            let dz = item.pos[2] - rv.last_collider_pos[2];
            if dx * dx + dy * dy + dz * dz > 16.0 {
                if let Some(phys) = phys.as_deref_mut() {
                    phys.world.remove_ref(rv.ref_id);
                    let (verts, indices) = vehicle_collider_box(item.pos);
                    phys.world.add_query_trimesh(rv.ref_id, &verts, &indices);
                    phys.world.set_vehicle_own_refs(item.phys_id, [rv.ref_id]);
                    phys.world.update_queries();
                }
                rv.last_collider_pos = item.pos;
            }
            if let Ok(mut root_tf) = transforms.get_mut(rv.root) {
                *root_tf = chassis_transform(item.pos, item.rot, rv.model_rot, rv.model_scale);
            }
            for (part_name, (entity, base_tf)) in &rv.parts {
                if let Some(ov) = item.part_transforms.get(part_name) {
                    if let Ok(mut part_tf) = transforms.get_mut(*entity) {
                        *part_tf = apply_part_override(*base_tf, *ov, rv.model_rot, rv.model_scale);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mod_model_transform_needs_no_wheel_nodes_and_unset_fields_keep_the_guess() {
        assert_eq!(model_convention(None, &ModelTransform::default()), (Quat::IDENTITY, 1.0));
        for (forward, axis) in [
            (ModelForward::PosX, Vec3::X),
            (ModelForward::NegX, Vec3::NEG_X),
            (ModelForward::PosZ, Vec3::Z),
            (ModelForward::NegZ, Vec3::NEG_Z),
        ] {
            let set = ModelTransform { scale: Some(70.0), forward: Some(forward) };
            let (rot, scale) = model_convention(None, &set);
            assert_eq!(scale, 70.0);
            assert!((rot * axis - Vec3::NEG_Z).length() < 1e-5, "{forward:?}");
        }
        // Metre +X wheel nodes: a scale alone keeps the detected facing, and vice versa.
        let delta = Some(Vec3::X * 3.07);
        let detected = detect_model_convention(delta);
        assert!((detected.0 * Vec3::X - Vec3::NEG_Z).length() < 1e-5);
        assert_eq!(model_convention(delta, &ModelTransform::default()), detected);
        let scaled = model_convention(delta, &ModelTransform { scale: Some(35.0), forward: None });
        assert_eq!(scaled, (detected.0, 35.0));
        let facing = ModelTransform { scale: None, forward: Some(ModelForward::NegZ) };
        assert_eq!(model_convention(delta, &facing), (Quat::IDENTITY, 70.0));
        assert_eq!(detect_model_convention(Some(Vec3::NEG_Z * 3.0)), (Quat::IDENTITY, 70.0));
    }

    use nvf_codemods::codemod_p2a::fnv_codemod::modifiers::{
        InstanceGeneration, OwnerScope, SessionEpoch, TierKind,
    };
    use nvf_codemods::codemod_p2a::fnv_codemod::owned_handles::{HandleKind, OwnedResource};
    use nvf_codemods::codemod_p2a::fnv_codemod::phase2d::{
        DriveKind, Phase2dAction, Phase2dCommand, Phase2dHost, VehicleSpec,
    };
    use nvf_codemods::codemod_p2a::fnv_codemod::phase4b::{
        Phase4bCommand, Phase4bHost, VatsPartSpec, VatsTarget,
    };
    use nvf_codemods::codemod_p2a::fnv_codemod::ScopeEvent;

    #[test]
    fn nested_wheel_markers_set_the_chassis_on_first_draw_and_stay_cached() {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        std::fs::create_dir(&assets).unwrap();
        // The hubs coincide in their own axle frames. In model space their
        // separation is +3 along X after the common parent's scale and turn.
        std::fs::write(assets.join("cart.gltf"), r#"{
            "asset":{"version":"2.0"},
            "scenes":[{"nodes":[0]}],
            "nodes":[
                {"mesh":0,"scale":[0.1,0.1,0.1],"rotation":[0,0.70710678,0,0.70710678],"children":[1,2]},
                {"translation":[0,0,15],"children":[3]},
                {"translation":[0,0,-15],"children":[4]},
                {"name":"wheel_fl"},{"name":"wheel_rl"}
            ],
            "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
            "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],
            "bufferViews":[{"buffer":0,"byteLength":36}],
            "buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}]
        }"#).unwrap();
        let assets_bridge = Phase2aBridge::default();
        assets_bridge.register_package_root("driver", dir.path().to_path_buf());
        let vehicles = Phase2dBridge::new();
        let owner = OwnerScope::new(SessionEpoch(1), "driver", InstanceGeneration(1), TierKind::Gameplay);
        let apply = |command| vehicles.apply_actions(&[Phase2dAction::Command { owner: owner.clone(), command }]);
        apply(Phase2dCommand::DefineVehicle {
            spec: VehicleSpec {
                vehicle_key: "cart".into(), name: "Cart".into(), asset: "assets/cart.gltf".into(),
                drive_kind: DriveKind::Wheeled, mass: 900.0, half_extents: [10.0; 3],
                com_offset: [0.0; 3], wheels: vec![], seats: vec![], trunk_capacity: None, tuning: None,
            },
        });
        let rot = [0.0, 0.0, 1.0, 0.0];
        let spawn = |id| {
            let token = HandleToken::new(id).unwrap();
            apply(Phase2dCommand::SpawnVehicle {
                token, vehicle_key: "cart".into(), pos: [0.0; 3], rot,
            });
            token
        };
        let untouched = spawn(1);
        apply(Phase2dCommand::SetModelTransform {
            vehicle_key: "cart".into(), transform: ModelTransform { scale: Some(35.0), forward: None },
        });
        let scaled = spawn(2);
        apply(Phase2dCommand::SetModelTransform {
            vehicle_key: "cart".into(), transform: ModelTransform { scale: None, forward: Some(ModelForward::NegZ) },
        });
        let facing = spawn(3);

        for cached in [false, true] {
            let mut app = App::new();
            app.insert_resource(assets_bridge.clone())
                .insert_resource(vehicles.clone())
                .init_resource::<CodemodVehiclesRenderState>()
                .init_resource::<Assets<Mesh>>()
                .init_resource::<Assets<StandardMaterial>>()
                .init_resource::<Assets<Image>>()
                .add_systems(Update, drive_vehicles);
            if cached {
                use crate::codemod_gltf_pbr::{CodemodAssetCache, CodemodPbrMaterial};
                use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
                app.init_resource::<CodemodAssetCache>()
                    .init_resource::<Assets<CodemodPbrMaterial>>()
                    .init_resource::<Assets<SkinnedMeshInverseBindposes>>();
            }
            for _ in 0..2 {
                app.update();
                let world = app.world();
                let state = world.resource::<CodemodVehiclesRenderState>();
                let chassis = |token: HandleToken| world.get::<Transform>(state.vehicles[&token].root).unwrap();
                assert_eq!(chassis(untouched).scale, Vec3::ONE);
                let pose = view_rotation(rot);
                assert!((chassis(untouched).rotation * Vec3::X - pose * Vec3::X).length() < 1e-5);
                assert_eq!(chassis(scaled).scale, Vec3::splat(35.0));
                assert!((chassis(scaled).rotation * Vec3::X - pose * Vec3::NEG_Z).length() < 1e-5);
                assert!((chassis(facing).rotation * Vec3::X - pose * Vec3::X).length() < 1e-5);
                assert_eq!(chassis(facing).scale, Vec3::splat(70.0));
            }
        }
    }

    #[test]
    fn spawned_vehicle_is_discovered_by_vats_and_cleaned_up_on_despawn() {
        let owner = OwnerScope::new(
            SessionEpoch(1),
            "veh-vats-e2e",
            InstanceGeneration(1),
            TierKind::Gameplay,
        );
        let veh_tok = HandleToken::new(88).unwrap();
        let wp_tok = HandleToken::new(89).unwrap();

        let p2d = Phase2dBridge::new();
        let actions = [
            Phase2dAction::Command {
                owner: owner.clone(),
                command: Phase2dCommand::DefineVehicle {
                    spec: VehicleSpec {
                        vehicle_key: "buggy".into(),
                        name: "Test Buggy".into(),
                        asset: "procedural:box".into(),
                        drive_kind: DriveKind::Wheeled,
                        mass: 900.0,
                        half_extents: [42.0, 84.0, 14.0],
                        com_offset: [0.0, 0.0, -8.0],
                        wheels: vec![],
                        seats: vec![],
                        trunk_capacity: None,
                        tuning: None,
                    },
                },
            },
            Phase2dAction::Command {
                owner: owner.clone(),
                command: Phase2dCommand::SpawnVehicle {
                    token: veh_tok,
                    vehicle_key: "buggy".into(),
                    pos: [0.0, 180.0, 40.0],
                    rot: [0.0, 0.0, 0.0, 1.0],
                },
            },
        ];
        p2d.apply_actions(&actions);

        let p4b = nvf_codemods::codemod_p4b::Phase4bBridge::new();
        p4b.execute(Phase4bCommand::RegisterVatsPart {
            owner: owner.clone(),
            token: wp_tok,
            target: VatsTarget::Vehicle(veh_tok),
            spec: VatsPartSpec {
                part_id: "engine".into(),
                display_name: "Engine Block".into(),
                bone_or_node: "Hood".into(),
                local_offset: [0.0, 0.0, 10.0],
                hit_radius: 20.0,
                hit_chance_mod: 0.0,
                damage_mult: 2.0,
                max_hp: 50.0,
                destructible: true,
            },
        })
        .unwrap();

        let mut app = App::new();
        app.insert_resource(p2d.clone());
        app.insert_resource(p4b.clone());
        app.init_resource::<nvf_play::phys::PhysState>();
        app.init_resource::<CodemodVehiclesRenderState>();
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<StandardMaterial>>();
        app.init_resource::<Assets<Image>>();
        app.add_systems(Update, drive_vehicles);

        // 1. Run production `drive_vehicles` (NO manual bind_vehicle_ref or collider setup!).
        app.update();

        // A new host can reuse the same token and asset without an intervening render tick.
        let old_body = p2d.render_snapshot()[0].phys_id;
        assert_eq!(p4b.vehicle_token_for_hit(old_body), Some(veh_tok));
        p2d.restore_from_save(None);
        p2d.apply_actions(&actions);
        let new_body = p2d.render_snapshot()[0].phys_id;
        assert_ne!(old_body, new_body);
        app.update();
        assert_eq!(p4b.vehicle_token_for_hit(old_body), None);
        assert_eq!(p4b.vehicle_token_for_hit(new_body), Some(veh_tok));

        // 2. Run production VATS candidate discovery (`classic_targets_for` via `classic_vats_discover_objects`).
        let discovered = {
            let mut phys = app.world_mut().resource_mut::<nvf_play::phys::PhysState>();
            nvf_play::vats_mode::classic_vats_discover_objects(
                1000.0,
                [0.0, 1.0, 0.0],
                Some(&nvf_codemods::hooks_impl::combat_hooks_from_p4b(p4b.clone())),
                &mut phys,
                [0.0, 0.0, 112.0],
            )
        };
        assert_eq!(discovered.len(), 1, "spawned vehicle with custom weakpoint must be discovered by VATS");
        let ref_id = discovered[0];
        assert_ne!(ref_id, veh_tok.get() as u32, "synthetic FormId must be distinct from raw HandleToken");
        assert_eq!(p4b.vehicle_token_for_ref(ref_id), Some(veh_tok));
        assert!(p4b.bound_object_pose(ref_id).is_some());

        // 3. Despawn vehicle via Phase2dBridge + production `drive_vehicles` -> binding AND PhysWorld collider removed!
        p2d.apply_actions(&[Phase2dAction::Scope(ScopeEvent::HandlesReleased {
            owner,
            released: vec![(veh_tok, OwnedResource::new(HandleKind::Vehicle, 0))],
        })]);
        app.update();

        assert_eq!(p4b.vehicle_token_for_hit(new_body), None);
        assert_eq!(p4b.vehicle_token_for_ref(ref_id), None, "despawned vehicle binding must be removed");
        assert_eq!(p4b.bound_object_pose(ref_id), None, "despawned vehicle pose must be removed");
        let removed_again = app
            .world_mut()
            .resource_mut::<nvf_play::phys::PhysState>()
            .world
            .remove_ref(ref_id);
        assert!(!removed_again, "despawned vehicle PhysWorld collider must already be removed");
    }
}
