//! Bounded procedural workloads on the engine's regular render and diagnostics paths.

use super::path::{Scene, Waypoint};
use bevy::mesh::{
    skinning::{SkinnedMesh, SkinnedMeshInverseBindposes},
    VertexAttributeValues,
};
use bevy::prelude::*;
use rapier3d::{
    math::Vector,
    prelude::{ColliderBuilder, PhysicsWorld, RigidBodyBuilder, RigidBodyHandle},
};
use serde::{Deserialize, Serialize};
use std::time::Instant;

const ORIGIN: Vec3 = Vec3::new(-70_000.0, 18_000.0, -2_000.0);
const LIGHT_ROWS: usize = 8;
const MESH_ROWS: usize = 32;
const RIG_ROWS: usize = 18;
const ALPHA_LAYERS: usize = 96;
const PHYS_ROWS: usize = 12;
const PHYS_LAYERS: usize = 8;
const PHYS_HZ: u32 = 60;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Workload {
    Lights,
    Geometry,
    Overdraw,
    Physics,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct Descriptor {
    pub workload: Workload,
    pub instances: usize,
    pub skinned_rigs: usize,
    pub point_lights: usize,
    pub shadow_lights: usize,
    pub transparent_layers: usize,
    pub dynamic_bodies: usize,
    pub physics_hz: Option<u32>,
}

impl Workload {
    const ALL: [Self; 4] = [Self::Lights, Self::Geometry, Self::Overdraw, Self::Physics];

    fn id(self) -> &'static str {
        match self {
            Self::Lights => "torture-lights",
            Self::Geometry => "torture-geometry",
            Self::Overdraw => "torture-overdraw",
            Self::Physics => "torture-physics",
        }
    }

    pub fn named(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scene| scene.id() == id)
    }

    pub fn descriptor(self) -> Descriptor {
        Descriptor {
            workload: self,
            instances: match self {
                Self::Lights => LIGHT_ROWS * LIGHT_ROWS,
                Self::Geometry => MESH_ROWS * MESH_ROWS,
                Self::Overdraw => 64,
                Self::Physics => 0,
            },
            skinned_rigs: if self == Self::Geometry {
                RIG_ROWS * RIG_ROWS
            } else {
                0
            },
            point_lights: if self == Self::Lights {
                LIGHT_ROWS * LIGHT_ROWS
            } else {
                0
            },
            shadow_lights: if self == Self::Lights { LIGHT_ROWS } else { 0 },
            transparent_layers: if self == Self::Overdraw {
                ALPHA_LAYERS
            } else {
                0
            },
            dynamic_bodies: if self == Self::Physics {
                PHYS_ROWS * PHYS_ROWS * PHYS_LAYERS
            } else {
                0
            },
            physics_hz: (self == Self::Physics).then_some(PHYS_HZ),
        }
    }
}

pub(super) fn selection(name: &str) -> bool {
    name == "torture" || Workload::named(name).is_some()
}

pub(super) fn scenes(selection: &str) -> Vec<Scene> {
    Workload::ALL
        .into_iter()
        .filter(|w| selection == "torture" || selection == w.id())
        .map(|w| {
            let key = |x, y, z, yaw, pitch, duration_secs| Waypoint {
                x: ORIGIN.x + x,
                y: -ORIGIN.z + y,
                z: ORIGIN.y + z,
                yaw,
                pitch,
                duration_secs,
            };
            Scene {
                id: w.id().into(),
                world: "WastelandNV".into(),
                cell: "Goodsprings".into(),
                hour: 14.0,
                day: 1.0,
                weather: "NVWastelandClear".into(),
                warmup_secs: 8.0,
                waypoints: vec![
                    key(-650.0, -1250.0, 620.0, 27.0, -19.0, 0.0),
                    key(0.0, -1450.0, 550.0, 0.0, -16.0, 6.0),
                    key(650.0, -1250.0, 620.0, 333.0, -19.0, 6.0),
                ],
                battle: None,
            }
        })
        .collect()
}

#[derive(Resource)]
struct Arena(Workload);

#[derive(Resource)]
pub(crate) struct Pool {
    pub center: Vec3,
    pub half_width: f32,
}

#[derive(Component)]
struct Oscillator(usize);

#[derive(Component)]
struct Body(RigidBodyHandle);

#[derive(Resource)]
pub(super) struct Simulation {
    world: PhysicsWorld,
    bodies: Vec<(RigidBodyHandle, Vector)>,
    steps: u32,
    pub step_ms: Option<f64>,
}

impl Simulation {
    fn new() -> Self {
        let mut world = PhysicsWorld::new();
        world.gravity = Vector::new(0.0, -981.0, 0.0);
        world.integration_parameters.dt = 1.0 / PHYS_HZ as f32;
        world.integration_parameters.length_unit = 100.0;
        world.insert_collider(
            ColliderBuilder::cuboid(430.0, 12.0, 430.0).translation(Vector::new(0.0, -12.0, 0.0)),
            None,
        );
        for sign in [-1.0, 1.0] {
            world.insert_collider(
                ColliderBuilder::cuboid(12.0, 280.0, 430.0).translation(Vector::new(
                    sign * 418.0,
                    268.0,
                    0.0,
                )),
                None,
            );
            world.insert_collider(
                ColliderBuilder::cuboid(430.0, 280.0, 12.0).translation(Vector::new(
                    0.0,
                    268.0,
                    sign * 418.0,
                )),
                None,
            );
        }
        Self {
            world,
            bodies: Vec::new(),
            steps: 0,
            step_ms: None,
        }
    }
}

pub(super) fn install(app: &mut App, workload: Workload) {
    app.insert_resource(Arena(workload))
        .add_systems(Startup, spawn)
        .add_systems(Update, animate.after(super::runtime::tick));
    if workload == Workload::Physics {
        app.add_systems(Update, step.after(super::runtime::tick));
    }
    if workload == Workload::Overdraw {
        app.add_systems(PostStartup, pool);
    }
}

fn spawn(
    mut commands: Commands,
    arena: Res<Arena>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut bindposes: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    let ground = meshes.add(Cuboid::new(2200.0, 24.0, 2200.0));
    let ground_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.18, 0.25),
        perceptual_roughness: 0.42,
        metallic: 0.35,
        ..default()
    });
    let floor = if arena.0 == Workload::Overdraw {
        -30.0
    } else {
        -12.0
    };
    commands.spawn((
        Mesh3d(ground),
        MeshMaterial3d(ground_material),
        Transform::from_translation(ORIGIN + Vec3::Y * floor),
    ));
    commands.spawn((
        DirectionalLight {
            illuminance: if arena.0 == Workload::Lights {
                350.0
            } else {
                12_000.0
            },
            ..default()
        },
        Transform::from_rotation(Quat::from_rotation_x(-1.05)),
    ));
    let block = meshes.add(Cuboid::new(27.0, 37.0, 27.0));
    let palette: Vec<_> = (0..64)
        .map(|i| {
            materials.add(StandardMaterial {
                base_color: Color::hsl(i as f32 * 19.0 % 360.0, 0.62, 0.55),
                perceptual_roughness: 0.16 + (i % 8) as f32 * 0.11,
                metallic: (i % 4) as f32 * 0.27,
                ..default()
            })
        })
        .collect();
    match arena.0 {
        Workload::Lights => {
            let object = meshes.add(Sphere::new(45.0).mesh().uv(36, 20));
            for (i, material) in palette.iter().take(LIGHT_ROWS * LIGHT_ROWS).enumerate() {
                let at = grid(i, LIGHT_ROWS, 158.0);
                commands.spawn((
                    Mesh3d(object.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_translation(at + Vec3::Y * 45.0),
                ));
                commands.spawn((
                    PointLight {
                        color: Color::hsl(i as f32 * 49.0 % 360.0, 0.75, 0.65),
                        intensity: 2.8e8,
                        range: 450.0,
                        radius: 18.0,
                        shadow_maps_enabled: i.is_multiple_of(9),
                        ..default()
                    },
                    Transform::from_translation(at + Vec3::Y * 140.0),
                    Oscillator(i),
                ));
            }
        }
        Workload::Geometry => {
            for i in 0..MESH_ROWS * MESH_ROWS {
                commands.spawn((
                    Mesh3d(block.clone()),
                    MeshMaterial3d(palette[i % palette.len()].clone()),
                    Transform::from_translation(grid(i, MESH_ROWS, 52.0) + Vec3::Y * 19.0),
                ));
            }
            let mut mesh = Capsule3d::new(13.0, 62.0).mesh().build();
            let Some(VertexAttributeValues::Float32x3(positions)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                unreachable!("capsule positions")
            };
            let weights: Vec<_> = positions
                .iter()
                .map(|p| {
                    let weight = ((p[1] + 31.0) / 62.0).clamp(0.0, 1.0);
                    [1.0 - weight, weight, 0.0, 0.0]
                })
                .collect();
            mesh.insert_attribute(
                Mesh::ATTRIBUTE_JOINT_INDEX,
                VertexAttributeValues::Uint16x4(vec![[0, 1, 0, 0]; weights.len()]),
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights);
            let mesh = meshes.add(mesh);
            let binds = bindposes.add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY; 2]));
            for i in 0..RIG_ROWS * RIG_ROWS {
                let root = commands
                    .spawn((
                        Transform::from_translation(grid(i, RIG_ROWS, 82.0) + Vec3::Y * 65.0),
                        Visibility::Inherited,
                    ))
                    .id();
                let tip = commands
                    .spawn((Transform::IDENTITY, ChildOf(root), Oscillator(i)))
                    .id();
                commands.spawn((
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(palette[i % palette.len()].clone()),
                    ChildOf(root),
                    SkinnedMesh {
                        inverse_bindposes: binds.clone(),
                        joints: vec![root, tip],
                    },
                ));
            }
        }
        Workload::Overdraw => {
            let panel = meshes.add(Rectangle::new(1720.0, 570.0));
            let sheets: Vec<_> = (0..8)
                .map(|i| {
                    materials.add(StandardMaterial {
                        base_color: Color::hsla(222.0 + i as f32 * 15.0, 0.8, 0.5, 0.045),
                        alpha_mode: AlphaMode::Blend,
                        cull_mode: None,
                        unlit: true,
                        ..default()
                    })
                })
                .collect();
            for i in 0..ALPHA_LAYERS {
                let z = i as f32 * 12.0 - 570.0;
                commands.spawn((
                    Mesh3d(panel.clone()),
                    MeshMaterial3d(sheets[i % sheets.len()].clone()),
                    Transform::from_translation(ORIGIN + Vec3::new(0.0, 340.0, z)),
                ));
            }
            for (i, material) in palette.iter().enumerate() {
                commands.spawn((
                    Mesh3d(block.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_translation(grid(i, 8, 176.0) + Vec3::Y * 135.0)
                        .with_scale(Vec3::new(3.0, 7.0, 3.0)),
                ));
            }
        }
        Workload::Physics => {
            let metrics = arena.0.descriptor();
            let mut sim = Simulation::new();
            let crate_mesh = meshes.add(Cuboid::new(38.0, 38.0, 38.0));
            for i in 0..metrics.dynamic_bodies {
                let layer = i / (PHYS_ROWS * PHYS_ROWS);
                let point = grid(i % (PHYS_ROWS * PHYS_ROWS), PHYS_ROWS, 48.0) - ORIGIN
                    + Vec3::new((layer % 2) as f32 * 8.0, 90.0 + layer as f32 * 49.0, 0.0);
                let at = Vector::new(point.x, point.y, point.z);
                let body = sim
                    .world
                    .insert_body(RigidBodyBuilder::dynamic().translation(at).can_sleep(false));
                sim.world.insert_collider(
                    ColliderBuilder::cuboid(19.0, 19.0, 19.0).friction(0.55),
                    Some(body),
                );
                sim.bodies.push((body, at));
                commands.spawn((
                    Mesh3d(crate_mesh.clone()),
                    MeshMaterial3d(palette[i % palette.len()].clone()),
                    Transform::from_translation(ORIGIN + point),
                    Body(body),
                ));
            }
            commands.insert_resource(sim);
        }
    }
}

fn grid(i: usize, side: usize, spacing: f32) -> Vec3 {
    let centre = (side - 1) as f32 / 2.0;
    ORIGIN + Vec3::new((i % side) as f32 - centre, 0.0, (i / side) as f32 - centre) * spacing
}

fn animate(
    run: Res<super::Runtime>,
    mut frame: Local<u32>,
    mut objects: Query<(&Oscillator, &mut Transform, Option<&mut PointLight>)>,
) {
    if !run.measuring() {
        return;
    }
    *frame = frame.wrapping_add(1);
    for (osc, mut transform, light) in &mut objects {
        let phase = (*frame % 360) as f32 * 0.042 + osc.0 as f32;
        if let Some(mut light) = light {
            transform.translation.y = ORIGIN.y + 150.0 + phase.sin() * 35.0;
            light.intensity = 2.8e8 * phase.cos().mul_add(0.22, 1.0);
        } else {
            transform.rotation = Quat::from_rotation_z(phase.sin() * 0.55);
        }
    }
}

fn step(
    run: Res<super::Runtime>,
    mut sim: ResMut<Simulation>,
    mut visuals: Query<(&Body, &mut Transform)>,
) {
    if !run.measuring() {
        return;
    }
    let sim = &mut *sim;
    if sim.steps.is_multiple_of(PHYS_HZ * 3) {
        for &(handle, initial) in &sim.bodies {
            let body = &mut sim.world.bodies[handle];
            body.set_translation(initial, true);
            body.set_rotation(rapier3d::math::Rotation::IDENTITY, true);
            body.set_linvel(Vector::ZERO, true);
            body.set_angvel(Vector::ZERO, true);
        }
    }
    let start = Instant::now();
    sim.world.step();
    sim.step_ms = Some(start.elapsed().as_secs_f64() * 1000.0);
    sim.steps = sim.steps.wrapping_add(1);
    for (handle, mut transform) in &mut visuals {
        let body = &sim.world.bodies[handle.0];
        let at = body.translation();
        let rot = body.rotation();
        transform.translation = ORIGIN + Vec3::new(at.x, at.y, at.z);
        transform.rotation = Quat::from_xyzw(rot.x, rot.y, rot.z, rot.w);
    }
}

fn pool(
    mut commands: Commands,
    world: Res<crate::world::WorldData>,
    mut models: nvf_assets::model::ModelCtx,
    mut water: crate::water::WaterCtx,
) {
    let Some(wid) = world.index.worldspaces[&world.world].water else {
        return;
    };
    let game = crate::world::bevy_to_game(ORIGIN);
    let Some(material) = crate::water::water_material(
        &world,
        wid,
        true,
        false,
        Some(game),
        &mut models,
        &mut water,
    ) else {
        return;
    };
    let mesh = water.plane(&mut models.meshes);
    let scale = 0.48;
    commands.insert_resource(Pool {
        center: ORIGIN,
        half_width: fnv_world::CELL_SIZE * scale / 2.0,
    });
    commands.spawn((
        Mesh3d(mesh),
        MeshMaterial3d(material),
        crate::world::game_to_bevy()
            .with_translation(ORIGIN)
            .with_scale(Vec3::new(scale, scale, 1.0)),
        bevy::camera::visibility::RenderLayers::layer(crate::reflection::WATER_LAYER),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_procedural_workloads_have_distinct_nonzero_stress_counts() {
        assert_eq!(scenes("torture").len(), 4);
        for w in Workload::ALL {
            assert_eq!(scenes(w.id()).len(), 1);
            assert_eq!(Workload::named(w.id()), Some(w));
        }
        let lights = Workload::Lights.descriptor();
        assert_eq!((lights.point_lights, lights.shadow_lights), (64, 8));
        let geometry = Workload::Geometry.descriptor();
        assert_eq!((geometry.instances, geometry.skinned_rigs), (1024, 324));
        assert_eq!(Workload::Overdraw.descriptor().transparent_layers, 96);
        let physics = Workload::Physics.descriptor();
        assert_eq!(
            (physics.dynamic_bodies, physics.physics_hz),
            (1152, Some(60))
        );
    }
}
