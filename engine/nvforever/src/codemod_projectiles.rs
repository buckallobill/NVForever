//! Code Mods 0.2 Phase 2B.1 `combat-pipeline.spawn-projectile` engine adapter (`engine/nvforever`).
//!
//! Spawns custom ballistic, arcing, bouncing, or homing projectiles using either
//! vanilla `PROJ` forms or sandboxed package-local `.glb`/`.gltf`/`procedural:*`
//! meshes, steps them against `PhysWorld` ray sweeps and loaded actors, emits
//! authoritative [`CodemodProjectileImpact`] damage + brief glowing impact VFX,
//! and reclaims handles cleanly via `report_finished_handle` on hit, expiry,
//! `release-handle`, or owner retirement.

use bevy::prelude::*;
use nvf_play::codemod_p2a::fnv_codemod;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase2a::Rgb;
use fnv_codemod::phase2b1::{
    Phase2b1Action, Phase2b1Command, ProjectileSpec, ProjectileVisual, Rgba,
    MAX_PROJECTILES_PER_MOD,
};
use fnv_codemod::ScopeEvent;
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::codemod_p2b::actors_in_radius;
use nvf_play::codemod_p2b1::{CodemodProjectileImpact, Phase2b1Bridge};
use nvf_play::phys::PhysState;
use nvf_play::player::Player;
use nvf_play::sim::SimState;
use std::collections::BTreeMap;

/// Fallout Z-up gravity acceleration in game units/s^2 for `gravity_scale = 1.0`.
const PROJECTILE_GRAVITY_UNITS: f32 = 600.0;
/// Actor direct-hit proximity radius in game units.
const PROJECTILE_ACTOR_HIT_RADIUS: f32 = 42.0;
/// Actor torso vertical offset above feet in game units (matches homing aim).
const ACTOR_TORSO_Z_OFFSET: f32 = 48.0;
/// Grace time during which a projectile cannot immediately hit its own shooter.
const SHOOTER_SELF_GRACE_SECS: f32 = 0.2;
/// Maximum simultaneous impact flash entities.
const MAX_IMPACT_FLASHES: usize = 64;

struct LiveProjectile {
    entity: Entity,
    spec: ProjectileSpec,
    pos: Vec3, // Fallout Z-up game coordinates
    vel: Vec3, // Fallout Z-up velocity
    age: f32,
    bounces_left: u8,
}

struct ImpactFlash {
    entity: Entity,
    age: f32,
    lifetime: f32,
}

#[derive(Resource, Default)]
pub struct CodemodProjectileState {
    projectiles: BTreeMap<(OwnerScope, HandleToken), LiveProjectile>,
    flashes: Vec<ImpactFlash>,
    pub projectiles_spawned: u32,
    pub impacts_triggered: u32,
}

fn orient_bevy_along_game_vel(vel: Vec3) -> Quat {
    let bevy_dir = nvf_play::space::to_bevy([vel.x, vel.y, vel.z]);
    if bevy_dir.length_squared() < 1e-6 {
        return Quat::IDENTITY;
    }
    let forward = bevy_dir.normalize();
    let up = if forward.y.abs() > 0.99 {
        Vec3::X
    } else {
        Vec3::Y
    };
    Transform::IDENTITY.looking_to(forward, up).rotation
}

#[allow(clippy::too_many_arguments)]
fn spawn_projectile_visual(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
    p2a: Option<&Phase2aBridge>,
    mod_id: &str,
    spec: &ProjectileSpec,
) -> Entity {
    let bevy_pos = nvf_play::space::to_bevy(spec.origin);
    let vel = Vec3::from_array(spec.direction) * spec.speed;
    let rot = orient_bevy_along_game_vel(vel);
    let tf = Transform::from_translation(bevy_pos).with_rotation(rot);
    let color = spec.impact_color;
    let tint_rgb = Rgb::new(color.r, color.g, color.b);

    let root = match &spec.visual {
        ProjectileVisual::Asset(asset) => {
            if let Some(mesh) = crate::codemod_vfx::procedural_mesh(asset) {
                let mat = materials.add(StandardMaterial {
                    base_color: Color::srgba(color.r, color.g, color.b, color.a.max(0.85)),
                    emissive: LinearRgba::new(color.r * 6.0, color.g * 6.0, color.b * 6.0, 1.0),
                    unlit: true,
                    ..default()
                });
                commands
                    .spawn((
                        Mesh3d(meshes.add(mesh)),
                        MeshMaterial3d(mat),
                        tf,
                        Visibility::Inherited,
                    ))
                    .id()
            } else if let Some(p2a_bridge) = p2a.filter(|_| {
                let lower = asset.to_ascii_lowercase();
                lower.ends_with(".glb") || lower.ends_with(".gltf")
            }) {
                match crate::codemod_gltf::load_mod_gltf(
                    p2a_bridge,
                    mod_id,
                    asset,
                    Some(tint_rgb),
                ) {
                    Ok(parsed) => crate::codemod_gltf::spawn_parsed_gltf(
                        commands,
                        meshes,
                        materials,
                        images,
                        parsed,
                        tf,
                        Visibility::Inherited,
                    ),
                    Err(e) => {
                        warn!("codemod[{mod_id}]: projectile glTF load failed ({asset:?}): {e}");
                        spawn_default_orb(commands, meshes, materials, tf, color)
                    }
                }
            } else {
                spawn_default_orb(commands, meshes, materials, tf, color)
            }
        }
        ProjectileVisual::Form(_) => spawn_default_orb(commands, meshes, materials, tf, color),
    };

    // Attach a soft emissive glow light so the projectile reads vividly in flight.
    commands.spawn((
        PointLight {
            color: Color::srgb(color.r, color.g, color.b),
            intensity: 35_000.0,
            range: 320.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::IDENTITY,
        ChildOf(root),
    ));

    root
}

fn spawn_default_orb(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    tf: Transform,
    color: Rgba,
) -> Entity {
    let mat = materials.add(StandardMaterial {
        base_color: Color::srgba(color.r, color.g, color.b, color.a.max(0.9)),
        emissive: LinearRgba::new(color.r * 8.0, color.g * 8.0, color.b * 8.0, 1.0),
        unlit: true,
        ..default()
    });
    commands
        .spawn((
            Mesh3d(meshes.add(Mesh::from(Sphere::new(14.0)))),
            MeshMaterial3d(mat),
            tf,
            Visibility::Inherited,
        ))
        .id()
}

fn spawn_impact_flash(
    commands: &mut Commands,
    state: &mut CodemodProjectileState,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    game_pos: [f32; 3],
    radius: f32,
    color: Rgba,
) {
    if state.flashes.len() >= MAX_IMPACT_FLASHES {
        return;
    }
    let flash_r = (radius * 0.25).clamp(18.0, 96.0);
    let mat = materials.add(StandardMaterial {
        base_color: Color::srgba(color.r, color.g, color.b, 0.85),
        emissive: LinearRgba::new(color.r * 10.0, color.g * 10.0, color.b * 10.0, 1.0),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    let entity = commands
        .spawn((
            Mesh3d(meshes.add(Mesh::from(Sphere::new(flash_r)))),
            MeshMaterial3d(mat),
            Transform::from_translation(nvf_play::space::to_bevy(game_pos)),
            Visibility::Inherited,
        ))
        .id();
    state.flashes.push(ImpactFlash {
        entity,
        age: 0.0,
        lifetime: 0.25,
    });
}

/// Test whether segment `[seg_start, seg_end]` intersects an actor's torso sphere
/// centered at `(feet.x, feet.y, feet.z + ACTOR_TORSO_Z_OFFSET)` with `hit_radius`.
/// Returns the closest normalized parameter `t` in `0.0..=1.0` along the segment.
fn segment_hits_actor_torso(
    seg_start: Vec3,
    seg_end: Vec3,
    actor_feet: [f32; 3],
    hit_radius: f32,
) -> Option<f32> {
    let torso = Vec3::new(
        actor_feet[0],
        actor_feet[1],
        actor_feet[2] + ACTOR_TORSO_Z_OFFSET,
    );
    let ab = seg_end - seg_start;
    let ab_len_sq = ab.length_squared();
    let t = if ab_len_sq <= 1e-6 {
        0.0
    } else {
        (torso - seg_start).dot(ab).clamp(0.0, ab_len_sq) / ab_len_sq
    };
    let closest = seg_start + ab * t;
    (closest.distance_squared(torso) <= hit_radius * hit_radius).then_some(t)
}

fn steer_toward(vel: Vec3, to_target: Vec3, max_turn_rad: f32) -> Vec3 {
    let speed = vel.length();
    if speed < 1e-4 || to_target.length_squared() < 1e-6 || max_turn_rad <= 0.0 {
        return vel;
    }
    let cur_dir = vel / speed;
    let want_dir = to_target.normalize();
    let dot = cur_dir.dot(want_dir).clamp(-1.0, 1.0);
    let angle = dot.acos();
    if angle < 1e-4 {
        return want_dir * speed;
    }
    let t = (max_turn_rad / angle).min(1.0);
    let blended = cur_dir.lerp(want_dir, t);
    if blended.length_squared() < 1e-6 {
        vel
    } else {
        blended.normalize() * speed
    }
}

#[allow(clippy::too_many_arguments)]
pub fn drive_codemod_projectiles(
    mut commands: Commands,
    bridge: Option<Res<Phase2b1Bridge>>,
    p2a: Option<Res<Phase2aBridge>>,
    mut state: ResMut<CodemodProjectileState>,
    time: Res<Time>,
    sim: Option<Res<SimState>>,
    mut phys: Option<ResMut<PhysState>>,
    player: Option<Res<Player>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut transforms: Query<&mut Transform>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.05);

    // Tick and retire brief impact flashes.
    let mut i = 0;
    while i < state.flashes.len() {
        state.flashes[i].age += dt;
        if state.flashes[i].age >= state.flashes[i].lifetime {
            let flash = state.flashes.swap_remove(i);
            commands.entity(flash.entity).try_despawn();
        } else {
            let scale = 1.0 + (state.flashes[i].age / state.flashes[i].lifetime) * 0.8;
            if let Ok(mut tf) = transforms.get_mut(state.flashes[i].entity) {
                tf.scale = Vec3::splat(scale);
            }
            i += 1;
        }
    }

    let Some(bridge) = bridge.as_deref() else {
        return;
    };

    for action in bridge.drain_projectiles() {
        match action {
            Phase2b1Action::Command(Phase2b1Command::SpawnProjectile { owner, token, spec }) => {
                let mod_count = state
                    .projectiles
                    .keys()
                    .filter(|(o, _)| o.mod_id == owner.mod_id)
                    .count();
                if mod_count >= MAX_PROJECTILES_PER_MOD {
                    bridge.report_finished_handle(owner, token);
                    continue;
                }
                let entity = spawn_projectile_visual(
                    &mut commands,
                    &mut meshes,
                    &mut materials,
                    &mut images,
                    p2a.as_deref(),
                    &owner.mod_id,
                    &spec,
                );
                let pos = Vec3::from_array(spec.origin);
                let vel = Vec3::from_array(spec.direction) * spec.speed;
                let bounces_left = spec.max_bounces;
                state.projectiles.insert(
                    (owner, token),
                    LiveProjectile {
                        entity,
                        spec,
                        pos,
                        vel,
                        age: 0.0,
                        bounces_left,
                    },
                );
                state.projectiles_spawned += 1;
            }
            Phase2b1Action::Scope(event) => match event {
                ScopeEvent::HandlesReleased { owner, released } => {
                    for (token, res) in released {
                        if res.kind == HandleKind::Projectile {
                            if let Some(proj) = state.projectiles.remove(&(owner.clone(), token)) {
                                commands.entity(proj.entity).try_despawn();
                            }
                        }
                    }
                }
                ScopeEvent::OwnerRetired { owner, .. } => {
                    let keys: Vec<_> = state
                        .projectiles
                        .keys()
                        .filter(|(o, _)| o == &owner)
                        .cloned()
                        .collect();
                    for key in keys {
                        if let Some(proj) = state.projectiles.remove(&key) {
                            commands.entity(proj.entity).try_despawn();
                        }
                    }
                }
                ScopeEvent::LayersCleared { .. } => {}
            },
            _ => {}
        }
    }

    if dt <= 0.0 || state.projectiles.is_empty() {
        return;
    }

    let ray_filter = fnv_phys::world::Filter {
        exclude_layers: fnv_phys::layers::character_ignores()
            .union(fnv_phys::layers::actor_volumes()),
        ..Default::default()
    };

    struct FinishedProjectile {
        key: (OwnerScope, HandleToken),
        impact: Option<CodemodProjectileImpact>,
        hit_pos: [f32; 3],
        radius: f32,
        color: Rgba,
    }
    let mut finished: Vec<FinishedProjectile> = Vec::new();

    for (key, proj) in &mut state.projectiles {
        proj.age += dt;
        if proj.age >= proj.spec.lifetime_secs {
            finished.push(FinishedProjectile {
                key: key.clone(),
                impact: None,
                hit_pos: proj.pos.to_array(),
                radius: proj.spec.impact_radius,
                color: proj.spec.impact_color,
            });
            continue;
        }

        // Homing steering toward live target actor if loaded.
        if let (Some(target_id), Some(sim_ref), Some(phys_ref)) =
            (proj.spec.homing_target, sim.as_deref(), phys.as_deref())
        {
            if proj.spec.homing_turn_rate > 0.0 {
                if let Some(hit) = actors_in_radius(
                    sim_ref,
                    phys_ref,
                    player.as_deref(),
                    proj.pos.to_array(),
                    8000.0,
                    64,
                )
                .into_iter()
                .find(|h| h.form_id.0 == target_id)
                {
                    let target_pos = Vec3::new(hit.pos[0], hit.pos[1], hit.pos[2] + 48.0);
                    proj.vel = steer_toward(
                        proj.vel,
                        target_pos - proj.pos,
                        proj.spec.homing_turn_rate * dt,
                    );
                }
            }
        }

        // Apply Z-up gravity.
        proj.vel.z -= proj.spec.gravity_scale * PROJECTILE_GRAVITY_UNITS * dt;
        let step = proj.vel * dt;
        let step_len = step.length();
        let mut next_pos = proj.pos + step;
        let mut detonated = false;
        let mut direct_target: Option<u32> = None;

        // Check world geometry ray sweep via PhysWorld.
        if step_len > 1e-3 {
            if let Some(phys_mut) = phys.as_deref_mut() {
                let dir = step / step_len;
                if let Some(hit) = phys_mut.world.queries().ray(
                    proj.pos.to_array(),
                    dir.to_array(),
                    step_len,
                    &ray_filter,
                ) {
                    let hit_pt = Vec3::from_array(hit.point);
                    let normal = Vec3::from_array(hit.normal).normalize_or_zero();
                    if proj.bounces_left > 0 && normal.length_squared() > 0.5 {
                        proj.bounces_left -= 1;
                        let reflected = proj.vel - 2.0 * proj.vel.dot(normal) * normal;
                        proj.vel = reflected * 0.85;
                        next_pos = hit_pt + normal * 4.0;
                    } else {
                        next_pos = hit_pt;
                        detonated = true;
                    }
                }
            }
        }

        // Check swept segment against loaded actor torsos (prevents high-speed tunneling
        // and matches homing target aim at `z + ACTOR_TORSO_Z_OFFSET`).
        if !detonated {
            if let (Some(sim_ref), Some(phys_ref)) = (sim.as_deref(), phys.as_deref()) {
                let mid = (proj.pos + next_pos) * 0.5;
                let query_radius =
                    step_len * 0.5 + PROJECTILE_ACTOR_HIT_RADIUS + ACTOR_TORSO_Z_OFFSET;
                let near = actors_in_radius(
                    sim_ref,
                    phys_ref,
                    player.as_deref(),
                    mid.to_array(),
                    query_radius,
                    16,
                );
                let mut best: Option<(f32, u32)> = None;
                for hit in near {
                    let actor_id = hit.form_id.0;
                    if proj.spec.shooter == Some(actor_id) && proj.age < SHOOTER_SELF_GRACE_SECS {
                        continue;
                    }
                    if let Some(t) = segment_hits_actor_torso(
                        proj.pos,
                        next_pos,
                        hit.pos,
                        PROJECTILE_ACTOR_HIT_RADIUS,
                    ) {
                        if best.is_none_or(|(best_t, _)| t < best_t) {
                            best = Some((t, actor_id));
                        }
                    }
                }
                if let Some((best_t, actor_id)) = best {
                    next_pos = proj.pos.lerp(next_pos, best_t);
                    direct_target = Some(actor_id);
                    detonated = true;
                }
            }
        }

        proj.pos = next_pos;
        if let Ok(mut tf) = transforms.get_mut(proj.entity) {
            tf.translation = nvf_play::space::to_bevy(proj.pos.to_array());
            tf.rotation = orient_bevy_along_game_vel(proj.vel);
        }

        if detonated {
            let impact = CodemodProjectileImpact {
                shooter: proj.spec.shooter,
                direct_target,
                game_pos: proj.pos.to_array(),
                damage: proj.spec.damage,
                impact_radius: proj.spec.impact_radius,
            };
            finished.push(FinishedProjectile {
                key: key.clone(),
                impact: Some(impact),
                hit_pos: proj.pos.to_array(),
                radius: proj.spec.impact_radius,
                color: proj.spec.impact_color,
            });
        }
    }

    for item in finished {
        if let Some(proj) = state.projectiles.remove(&item.key) {
            commands.entity(proj.entity).try_despawn();
        }
        if let Some(impact) = item.impact {
            bridge.push_projectile_impact(impact);
            spawn_impact_flash(
                &mut commands,
                &mut state,
                &mut meshes,
                &mut materials,
                item.hit_pos,
                item.radius,
                item.color,
            );
            state.impacts_triggered += 1;
        }
        bridge.report_finished_handle(item.key.0, item.key.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_vs_torso_catches_high_speed_step_and_homing_aim() {
        // High-speed 500-unit step passing through an actor's torso (z + 48) at x = 250.
        let actor_feet = [250.0, 0.0, 100.0];
        let seg_start = Vec3::new(0.0, 0.0, 100.0 + ACTOR_TORSO_Z_OFFSET);
        let seg_end = Vec3::new(500.0, 0.0, 100.0 + ACTOR_TORSO_Z_OFFSET);
        let hit_t = segment_hits_actor_torso(seg_start, seg_end, actor_feet, PROJECTILE_ACTOR_HIT_RADIUS)
            .expect("high-speed step must not tunnel through actor torso");
        assert!((hit_t - 0.5).abs() < 1e-4, "expected hit near midpoint, got {hit_t}");

        // Far-off segment misses cleanly.
        let miss = segment_hits_actor_torso(
            Vec3::new(0.0, 200.0, 148.0),
            Vec3::new(500.0, 200.0, 148.0),
            actor_feet,
            PROJECTILE_ACTOR_HIT_RADIUS,
        );
        assert!(miss.is_none());
    }

    #[test]
    fn impact_flashes_respect_cap_of_64() {
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<CodemodProjectileState>()
            .add_systems(
                Update,
                |mut commands: Commands,
                 mut state: ResMut<CodemodProjectileState>,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<StandardMaterial>>| {
                    for _ in 0..80 {
                        spawn_impact_flash(
                            &mut commands,
                            &mut state,
                            &mut meshes,
                            &mut materials,
                            [0.0, 0.0, 0.0],
                            100.0,
                            Rgba::WHITE,
                        );
                    }
                },
            );
        app.update();
        assert_eq!(
            app.world().resource::<CodemodProjectileState>().flashes.len(),
            MAX_IMPACT_FLASHES
        );
    }
}
