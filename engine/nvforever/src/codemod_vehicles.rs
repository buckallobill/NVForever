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
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2d::{PartTransform, Phase2dBridge};
use nvf_play::vehicle_custom::BobbleSpring;
use std::collections::{BTreeMap, BTreeSet};

const UNITS_PER_M: f32 = 70.0;

struct LiveBobblehead {
    root: Entity,
    asset: String,
    marker: String,
    head: Option<(Entity, Transform)>,
    spring: BobbleSpring,
    prev_vel_mps: Vec3,
    has_prev_vel: bool,
}

struct RenderedVehicle {
    root: Entity,
    asset: String,
    parts: BTreeMap<String, (Entity, Transform)>,
    /// Extra local rotation mapping the `.glb`'s forward axis to engine `+Y` (Bevy `-Z`).
    /// For `+X`-forward Blender exports (`truck.glb`, `highwayman.glb`) this is `Ry(+90°)`;
    /// for legacy `-Z`-forward game-unit exports (`mojave_buggy.glb`) this is `Quat::IDENTITY`.
    model_rot: Quat,
    /// Uniform scale from `.glb` units to game units (`70.0` for metre exports, `1.0` for game units).
    model_scale: f32,
    bobble: Option<LiveBobblehead>,
}

#[derive(Resource, Default)]
pub struct CodemodVehiclesRenderState {
    vehicles: BTreeMap<HandleToken, RenderedVehicle>,
}

/// Detect `.glb` axis orientation and metre-vs-game-unit scale ONCE from wheel hub markers.
fn detect_model_convention(parts: &BTreeMap<String, (Entity, Transform)>) -> (Quat, f32) {
    if let (Some((_, fl)), Some((_, rl))) = (parts.get("wheel_fl"), parts.get("wheel_rl")) {
        let dx = fl.translation.x - rl.translation.x;
        let dz = fl.translation.z - rl.translation.z;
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

pub(crate) struct RenderedVehicleRef<'a> {
    pub root: Entity,
    pub parts: &'a BTreeMap<String, (Entity, Transform)>,
    pub model_rot: Quat,
    pub model_scale: f32,
}

impl CodemodVehiclesRenderState {
    pub(crate) fn get_rendered(&self, token: HandleToken) -> Option<RenderedVehicleRef<'_>> {
        let rv = self.vehicles.get(&token)?;
        Some(RenderedVehicleRef {
            root: rv.root,
            parts: &rv.parts,
            model_rot: rv.model_rot,
            model_scale: rv.model_scale,
        })
    }

    /// Build a seated `RidePose` when the player occupies a Phase 2D vehicle that provides
    /// seat/grip/pedal markers (`seat_driver`, `grip_l`/`grip_r`, `pedal_l`/`pedal_r`), reusing
    /// the bike's seated IK pose pipeline cleanly.
    pub fn player_ride_pose(
        &self,
        bridge: &Phase2dBridge,
        globals: &Query<&GlobalTransform>,
    ) -> Option<nvf_play::codemod_ride::RidePose> {
        let (token, seat_idx) = bridge.player_seat_info()?;
        let rv = self.vehicles.get(&token)?;
        let seat_name = match seat_idx {
            0 => "seat_driver",
            1 => "seat_passenger",
            2 => "seat_rear_l",
            3 => "seat_rear_r",
            _ => "seat_driver",
        };
        let &(seat_entity, _) = rv.parts.get(seat_name)?;
        let root_gt = globals.get(rv.root).ok()?;
        let seat_gt = globals.get(seat_entity).ok()?;
        let (_, root_rot, root_pos) = root_gt.to_scale_rotation_translation();
        let rider = Vec3::from_array(nvf_play::space::to_game(seat_gt.translation()));
        let origin = Vec3::from_array(nvf_play::space::to_game(root_pos));

        // If the `.glb` is +X forward (matching moto.glb), `bike_frame_from_rotation` maps
        // Bevy (+Z, +X, +Y) -> game (right, forward, up). Otherwise derive directly from -Z fwd.
        let bike_frame = if rv.model_rot != Quat::IDENTITY {
            nvf_play::codemod_ride::bike_frame_from_rotation(root_rot)
        } else {
            Quat::from_mat3(&Mat3::from_cols(
                Vec3::from_array(nvf_play::space::to_game(root_rot * Vec3::X)),
                Vec3::from_array(nvf_play::space::to_game(root_rot * Vec3::NEG_Z)),
                Vec3::from_array(nvf_play::space::to_game(root_rot * Vec3::Y)),
            ))
        };
        let fwd = bike_frame * Vec3::Y;
        let up = bike_frame * Vec3::Z;
        let heading = fwd.x.atan2(fwd.y).rem_euclid(std::f32::consts::TAU);
        let marker_game = |name: &str| -> Option<Vec3> {
            let &(e, _) = rv.parts.get(name)?;
            let gt = globals.get(e).ok()?;
            Some(Vec3::from_array(nvf_play::space::to_game(gt.translation())))
        };
        let grips = if seat_idx == 0 {
            [marker_game("grip_l"), marker_game("grip_r")]
        } else {
            [None, None]
        };
        let pegs = if seat_idx == 0 {
            [marker_game("pedal_l"), marker_game("pedal_r")]
        } else {
            [None, None]
        };
        Some(nvf_play::codemod_ride::RidePose {
            bike_origin: origin,
            rider,
            heading,
            lean: 0.0,
            bike_frame,
            eye: rider + up * 49.0,
            grips,
            pegs,
            ..Default::default()
        })
    }
}

#[allow(clippy::too_many_arguments)]
pub fn drive_vehicles(
    time: Res<Time>,
    bridge2d: Option<Res<Phase2dBridge>>,
    bridge2a: Option<Res<Phase2aBridge>>,
    mut state: ResMut<CodemodVehiclesRenderState>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    (mut pbr_materials, mut asset_cache, mut inverse_bindposes): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    mut transforms: Query<&mut Transform>,
) {
    let Some(bridge2d) = bridge2d else { return };
    let dt = time.delta_secs();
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
        }
    }

    // 2. Spawn new vehicles and sync chassis + articulated part transforms.
    for item in snapshot {
        let initial_tf = chassis_transform(item.pos, item.rot, Quat::IDENTITY, 1.0);
        let needs_spawn = match state.vehicles.get(&item.token) {
            Some(existing) => existing.asset != item.asset,
            None => true,
        };
        if needs_spawn {
            if let Some(old) = state.vehicles.remove(&item.token) {
                commands.entity(old.root).try_despawn();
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
                    initial_tf,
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
                        info!(
                            "mod car: spawned {} pos=({:.0},{:.0},{:.0}) mesh=missing err={e}",
                            item.vehicle_key,
                            item.pos[0],
                            item.pos[1],
                            item.pos[2],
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
                    .spawn((Mesh3d(mesh_h), MeshMaterial3d(mat_h), initial_tf, Visibility::Visible))
                    .id();
                (e, BTreeMap::new())
            };
            let (model_rot, model_scale) = detect_model_convention(&parts);
            if model_rot != Quat::IDENTITY || (model_scale - 1.0).abs() > 1e-3 {
                let adjusted_tf = chassis_transform(item.pos, item.rot, model_rot, model_scale);
                commands.entity(root).insert(adjusted_tf);
            }
            info!(
                "mod car: spawned {} pos=({:.0},{:.0},{:.0}) mesh=ok scale={:.1} parts={}",
                item.vehicle_key,
                item.pos[0],
                item.pos[1],
                item.pos[2],
                model_scale,
                parts.len(),
            );
            state.vehicles.insert(
                item.token,
                RenderedVehicle {
                    root,
                    asset: item.asset,
                    parts,
                    model_rot,
                    model_scale,
                    bobble: None,
                },
            );
        }

        if let Some(rv) = state.vehicles.get_mut(&item.token) {
            let tf = chassis_transform(item.pos, item.rot, rv.model_rot, rv.model_scale);
            if let Ok(mut root_tf) = transforms.get_mut(rv.root) {
                *root_tf = tf;
            }
            for (part_name, (entity, base_tf)) in &rv.parts {
                if let Some(ov) = item.part_transforms.get(part_name) {
                    if let Ok(mut part_tf) = transforms.get_mut(*entity) {
                        *part_tf = apply_part_override(*base_tf, *ov, rv.model_rot, rv.model_scale);
                    }
                }
            }

            // Sync optional dashboard bobblehead attachment and damped spring head physics.
            match (item.bobble_asset.as_deref(), item.bobble_marker.as_deref()) {
                (Some(b_asset), Some(b_marker)) => {
                    let needs_bobble = match rv.bobble.as_ref() {
                        Some(existing) => existing.asset != b_asset || existing.marker != b_marker,
                        None => true,
                    };
                    if needs_bobble {
                        if let Some(old) = rv.bobble.take() {
                            commands.entity(old.root).try_despawn();
                        }
                        if let (Some(&(marker_entity, _)), Some(b2a)) =
                            (rv.parts.get(b_marker), bridge2a.as_deref())
                        {
                            // Rotate 180 deg around Y so the bobblehead faces back toward the driver.
                            let mount_tf = Transform::from_rotation(Quat::from_rotation_y(
                                std::f32::consts::PI,
                            ));
                            match crate::codemod_gltf::load_and_spawn_gltf(
                                &mut commands,
                                b2a,
                                &item.mod_id,
                                b_asset,
                                None,
                                mount_tf,
                                Visibility::Visible,
                                asset_cache.as_deref_mut(),
                                &mut meshes,
                                &mut materials,
                                pbr_materials.as_deref_mut(),
                                &mut images,
                                inverse_bindposes.as_deref_mut(),
                            ) {
                                Ok((b_root, b_parts)) => {
                                    commands.entity(b_root).insert(ChildOf(marker_entity));
                                    let head = b_parts.get("bobble_head").copied();
                                    rv.bobble = Some(LiveBobblehead {
                                        root: b_root,
                                        asset: b_asset.to_owned(),
                                        marker: b_marker.to_owned(),
                                        head,
                                        spring: BobbleSpring::default(),
                                        prev_vel_mps: Vec3::from_array(item.linear_vel) / UNITS_PER_M,
                                        has_prev_vel: true,
                                    });
                                }
                                Err(e) => {
                                    warn!(
                                        "codemod[vehicles]: failed to load bobblehead {} for {}: {e}",
                                        b_asset, item.vehicle_key
                                    );
                                }
                            }
                        }
                    }
                    if let Some(bobble) = rv.bobble.as_mut() {
                        let vel_mps = Vec3::from_array(item.linear_vel) / UNITS_PER_M;
                        let local_accel = if bobble.has_prev_vel && dt > 1e-4 {
                            let world_accel = (vel_mps - bobble.prev_vel_mps) / dt;
                            let raw_q = Quat::from_xyzw(
                                item.rot[0],
                                item.rot[1],
                                item.rot[2],
                                item.rot[3],
                            );
                            let game_q = if raw_q.length_squared() > 1e-8 {
                                raw_q.normalize()
                            } else {
                                Quat::IDENTITY
                            };
                            let la = game_q.conjugate() * world_accel;
                            [la.x, la.y, la.z]
                        } else {
                            [0.0, 0.0, 0.0]
                        };
                        bobble.prev_vel_mps = vel_mps;
                        bobble.has_prev_vel = true;
                        let pose = bobble.spring.step(local_accel, dt);
                        if let Some((head_entity, base_tf)) = bobble.head {
                            if let Ok(mut htf) = transforms.get_mut(head_entity) {
                                htf.translation =
                                    base_tf.translation + Vec3::new(0.0, pose.bounce_m, 0.0);
                                let q_tilt = Quat::from_rotation_z(pose.pitch_rad)
                                    * Quat::from_rotation_x(pose.roll_rad);
                                htf.rotation = (base_tf.rotation * q_tilt).normalize();
                                htf.scale = base_tf.scale;
                            }
                        }
                    }
                }
                _ => {
                    if let Some(old) = rv.bobble.take() {
                        commands.entity(old.root).try_despawn();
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
    fn detect_model_convention_scales_metre_blender_exports_and_preserves_legacy_units() {
        // Metre-scale +X-forward Blender export (matching truck.glb wheel hubs).
        let mut blender_parts = BTreeMap::new();
        blender_parts.insert(
            "wheel_fl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(1.78, 0.41, -0.94)),
        );
        blender_parts.insert(
            "wheel_rl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(-1.29, 0.41, -0.94)),
        );
        let (rot, scale) = detect_model_convention(&blender_parts);
        assert!((scale - 70.0).abs() < 1e-4, "expected 70.0 scale, got {scale}");
        let fwd = rot * Vec3::X;
        assert!(
            (fwd - Vec3::NEG_Z).length() < 1e-4,
            "expected +X glTF forward to map to Bevy -Z (engine +Y), got {fwd:?}"
        );

        // Legacy game-unit -Z-forward export (wheelbase ~180 units).
        let mut legacy_parts = BTreeMap::new();
        legacy_parts.insert(
            "wheel_fl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(-50.0, 20.0, -90.0)),
        );
        legacy_parts.insert(
            "wheel_rl".to_owned(),
            (Entity::PLACEHOLDER, Transform::from_xyz(-50.0, 20.0, 90.0)),
        );
        let (rot_legacy, scale_legacy) = detect_model_convention(&legacy_parts);
        assert_eq!(rot_legacy, Quat::IDENTITY);
        assert!((scale_legacy - 1.0).abs() < 1e-4);
    }

    #[test]
    fn chassis_transform_and_part_override_map_yaw_and_suspension_cleanly() {
        let model_rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
        let model_scale = 70.0;
        let pos = [-73480.0, 3300.0, 8800.0];
        // yaw = +90 deg around game +Z maps engine +Y (forward) to engine -X (West).
        let yaw90 = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let tf = chassis_transform(pos, yaw90.to_array(), model_rot, model_scale);
        assert_eq!(tf.translation, Vec3::new(-73480.0, 8800.0, -3300.0));
        assert_eq!(tf.scale, Vec3::splat(70.0));
        let front_bumper_bevy = tf.transform_point(Vec3::new(2.0, 0.0, 0.0));
        let front_bumper_game = nvf_play::space::to_game(front_bumper_bevy);
        assert!(
            (front_bumper_game[0] - (-73480.0 - 140.0)).abs() < 1e-2
                && (front_bumper_game[1] - 3300.0).abs() < 1e-2,
            "expected +2m front bumper at (-73620, 3300), got {front_bumper_game:?}"
        );

        let base = Transform::from_xyz(1.78, 0.41, -0.94);
        let ov = PartTransform {
            local_pos: [0.0, 0.0, 14.0], // +0.2 m suspension compression in game +Z
            local_rot: [0.0, 0.0, 0.0, 1.0],
            local_scale: [1.0, 1.0, 1.0],
        };
        let out = apply_part_override(base, ov, model_rot, model_scale);
        assert!(
            (out.translation - Vec3::new(1.78, 0.61, -0.94)).length() < 1e-4,
            "expected +0.2m Bevy Y wheel travel, got {:?}",
            out.translation
        );
    }
}
