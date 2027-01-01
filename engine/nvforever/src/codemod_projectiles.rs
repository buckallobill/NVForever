//! Code Mods 0.2 Phase 2B.1 `combat-pipeline.spawn-projectile` engine adapter (`engine/nvforever`).
//!
//! Spawns custom ballistic, arcing, bouncing, or homing projectiles using either
//! vanilla `PROJ` forms or sandboxed package-local `.glb`/`.gltf`/`procedural:*`
//! meshes, steps them against `PhysWorld` ray sweeps and loaded actors, emits
//! authoritative [`CodemodProjectileImpact`] damage + brief glowing impact VFX,
//! and reclaims handles cleanly via `report_finished_handle` on hit, expiry,
//! `release-handle`, or owner retirement.
//!
//! **Visual selection** ([`select_visual`]): a `form(id)` visual draws that `PROJ`'s own
//! model (its `MODL`), as `docs/design/code-mods-0.2.md` §9 says ("using vanilla `PROJ`
//! FormIDs or confined `.glb`/`.gltf`/`procedural:*` meshes") [documented]. The model is
//! loaded by [`attach_form_models`] the frame after the spawn and drawn as authored,
//! its +y along the flight as `shot_fx` draws the game's own projectiles; the spec's
//! colour tints only the glow light. A form that is not a loaded `PROJ`, a `PROJ` with no
//! model, or a model that does not load is drawn as the tinted default orb [design]
//! (#7551: before, every form was drawn as that orb).

use bevy::prelude::*;
use nvf_codemods::codemod_p2a::fnv_codemod;
use fnv_codemod::modifiers::OwnerScope;
use fnv_codemod::owned_handles::{HandleKind, HandleToken};
use fnv_codemod::phase2a::Rgb;
use fnv_codemod::phase2b1::{
    Phase2b1Action, Phase2b1Command, ProjectileSpec, ProjectileVisual, Rgba,
    MAX_PROJECTILES_PER_MOD,
};
use fnv_codemod::ScopeEvent;
use nvf_codemods::codemod_p2a::Phase2aBridge;
use nvf_codemods::codemod_p2b::{actors_in_radius, Phase2bEvent, Phase2bEventQueue, VehicleContact};
use nvf_codemods::codemod_p2b1::{CodemodProjectileImpact, Phase2b1Bridge};
use nvf_codemods::codemod_p4b::Phase4bBridge;
use nvf_assets::model::ModelCtx;
use nvf_play::combat::Combat;
use fnv_sim::FormId;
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
    hit_vehicle: bool,
}

impl LiveProjectile {
    fn sweep_world(
        &self,
        world: &mut fnv_phys::PhysWorld,
        dir: Vec3,
        distance: f32,
    ) -> Option<fnv_phys::RayHit> {
        // The separate torso sweep sees passengers that a shot-box ray would miss.
        let filter = fnv_phys::Filter {
            exclude_layers: fnv_phys::layers::object_ignores()
                .union(fnv_phys::layers::actor_volumes()),
            ..Default::default()
        };
        world.queries().ray(self.pos.to_array(), dir.to_array(), distance, &filter)
    }

    fn finish_step<I>(
        &mut self,
        step: Vec3,
        hit: Option<fnv_phys::RayHit>,
        vehicles: Option<&Phase4bBridge>,
        hooks: Option<&mut Phase2bEventQueue>,
        nearby: impl FnOnce(Vec3, f32) -> I,
    ) -> (bool, Option<u32>)
    where
        I: IntoIterator<Item = (u32, [f32; 3])>,
    {
        let normal = hit.map_or(Vec3::ZERO, |h| Vec3::from_array(h.normal).normalize_or_zero());
        let bounce = self.bounces_left > 0 && normal.length_squared() > 0.5;
        let contact = hit.map_or(self.pos + step, |h| Vec3::from_array(h.point));
        // [design] A solid detonation ends the step. A bounce consumes its charge
        // before the torso sweep, whose endpoint is offset from the surface.
        let end = if bounce {
            self.bounces_left -= 1;
            let reflected = self.vel - 2.0 * self.vel.dot(normal) * normal;
            self.vel = reflected * 0.85;
            contact + normal * 4.0
        } else {
            contact
        };
        if hit.is_none() || bounce {
            let radius = step.length() * 0.5 + PROJECTILE_ACTOR_HIT_RADIUS + ACTOR_TORSO_Z_OFFSET;
            let mut best: Option<(f32, u32)> = None;
            for (id, feet) in nearby((self.pos + end) * 0.5, radius) {
                if self.spec.shooter == Some(id) && self.age < SHOOTER_SELF_GRACE_SECS {
                    continue;
                }
                let Some(t) = segment_hits_actor_torso(self.pos, end, feet, PROJECTILE_ACTOR_HIT_RADIUS) else {
                    continue;
                };
                if best.is_none_or(|(prev, _)| t < prev) {
                    best = Some((t, id));
                }
            }
            if let Some((t, id)) = best {
                self.pos = self.pos.lerp(end, t);
                return (true, Some(id));
            }
        }

        self.pos = end;
        let vehicle = match (hit.map(|h| h.owner), vehicles) {
            (Some(fnv_phys::Owner::Ref { form_id, .. }), Some(bridge)) => bridge.vehicle_token_for_hit(form_id),
            _ => None,
        };
        if let (false, Some(token), Some(hit)) = (self.hit_vehicle, vehicle, hit) {
            // Count this contact even if no owner is listening yet.
            self.hit_vehicle = true;
            if let Some(queue) = hooks {
                queue.push(Phase2bEvent::VehicleHit(
                    token.get(),
                    VehicleContact {
                        point: hit.point,
                        normal: hit.normal,
                        damage: self.spec.damage,
                        weapon: 0,
                        projectile: match &self.spec.visual {
                            ProjectileVisual::Form(id) => *id,
                            ProjectileVisual::Asset(_) => 0,
                        },
                        shooter: self.spec.shooter.unwrap_or_default(),
                        hitscan: false,
                    },
                ));
            }
        }
        (hit.is_some() && !bounce, None)
    }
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

/// What a projectile's visual is drawn as, below the per-mod cap: the visual-selection
/// record of #7551.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VisualSelection {
    /// A `procedural:*` mesh (`codemod_vfx::procedural_mesh`), tinted.
    Procedural,
    /// A package-local `.glb`/`.gltf`, tinted; the orb if it fails to load.
    Gltf,
    /// The model of the `PROJ` named by a `form(id)` visual.
    FormModel { form: u32, model: String },
    /// The tinted default orb, and why.
    DefaultOrb(OrbReason),
}

/// Why a projectile is drawn as the default orb.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrbReason {
    /// The form ID names no loaded `PROJ` (or no game data is loaded).
    UnresolvedForm,
    /// The `PROJ` has no model (`MODL`).
    FormWithoutModel,
    /// An asset that is neither `procedural:*` nor a glTF the host can load (a `.nif`
    /// path, or a glTF with no Phase 2A bridge to read the package).
    UnsupportedAsset,
}

/// Choose the visual for `visual`. `gltf_host`: whether the Phase 2A bridge that reads
/// package files is there. `form_model`: the `PROJ` form's model, `None` when the form
/// is not a loaded `PROJ` and `Some(None)` when it is one without a model.
pub(crate) fn select_visual(
    visual: &ProjectileVisual,
    gltf_host: bool,
    form_model: impl FnOnce(u32) -> Option<Option<String>>,
) -> VisualSelection {
    match visual {
        ProjectileVisual::Form(form) => match form_model(*form) {
            Some(Some(model)) if !model.trim().is_empty() => VisualSelection::FormModel { form: *form, model },
            Some(_) => VisualSelection::DefaultOrb(OrbReason::FormWithoutModel),
            None => VisualSelection::DefaultOrb(OrbReason::UnresolvedForm),
        },
        ProjectileVisual::Asset(asset) => {
            let lower = asset.to_ascii_lowercase();
            if lower.starts_with("procedural:") && crate::codemod_vfx::procedural_mesh(asset).is_some() {
                VisualSelection::Procedural
            } else if gltf_host && (lower.ends_with(".glb") || lower.ends_with(".gltf")) {
                VisualSelection::Gltf
            } else {
                VisualSelection::DefaultOrb(OrbReason::UnsupportedAsset)
            }
        }
    }
}

/// The model of the loaded `PROJ` `form`: `None` when `form` is no loaded `PROJ`.
fn proj_model(combat: Option<&Combat>, form: u32) -> Option<Option<String>> {
    combat?.forms.projectiles.get(&FormId(form)).map(|p| p.model.clone())
}

/// A projectile root waiting for its game model ([`attach_form_models`]).
#[derive(Component, Debug)]
pub(crate) struct PendingFormModel {
    form: u32,
    /// The whole path under `Data` to load: `fnv_actor::resolve::mesh_path` of a `PROJ`'s
    /// `MODL`, or what a `game:/` path names, with no folder put before it (#8192).
    path: String,
    color: Rgba,
}

/// The `PROJ` model drawn on a codemod projectile ([`attach_form_models`]).
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub(crate) struct FormModelDrawn {
    pub form: u32,
    /// The path loaded ([`PendingFormModel::path`]).
    pub path: String,
}

/// Draw the `PROJ` model under each projectile root that waits for one: in game space
/// ([`crate::world::game_to_bevy`]), so the model's +y lies along the root's -Z, the
/// flight ([`orient_bevy_along_game_vel`]), and its +z up, as `shot_fx` draws the
/// game's projectiles [observed there: the models are built along +y]. A model that
/// does not load gets the default orb instead.
pub(crate) fn attach_form_models(
    mut commands: Commands,
    pending: Query<(Entity, &PendingFormModel)>,
    mut models: ModelCtx,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (root, p) in &pending {
        commands.entity(root).remove::<PendingFormModel>();
        match models.model(&p.path) {
            Some(pm) => {
                crate::shot_fx::spawn_model(&mut commands, root, &pm, crate::world::game_to_bevy(), None);
                commands.entity(root).insert(FormModelDrawn { form: p.form, path: p.path.clone() });
            }
            None => {
                warn!("codemod: projectile form {:08X}: model {} not loaded; drawn as the default orb", p.form, p.path);
                let orb = spawn_default_orb(&mut commands, &mut models.meshes, &mut materials, Transform::IDENTITY, p.color);
                commands.entity(orb).insert(ChildOf(root));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_projectile_visual(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    pbr_materials: Option<&mut Assets<crate::codemod_gltf_pbr::CodemodPbrMaterial>>,
    asset_cache: Option<&mut crate::codemod_gltf_pbr::CodemodAssetCache>,
    inverse_bindposes: Option<&mut Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>,
    images: &mut Assets<Image>,
    p2a: Option<&Phase2aBridge>,
    mod_id: &str,
    spec: &ProjectileSpec,
    form_model: impl FnOnce(u32) -> Option<Option<String>>,
) -> Entity {
    let bevy_pos = nvf_play::space::to_bevy(spec.origin);
    let vel = Vec3::from_array(spec.direction) * spec.speed;
    let rot = orient_bevy_along_game_vel(vel);
    let tf = Transform::from_translation(bevy_pos).with_rotation(rot);
    let color = spec.impact_color;
    let tint_rgb = Rgb::new(color.r, color.g, color.b);

    let selection = select_visual(&spec.visual, p2a.is_some(), form_model);
    let root = match (&spec.visual, selection) {
        (_, VisualSelection::FormModel { form, model }) => commands
            .spawn((
                tf,
                Visibility::Inherited,
                PendingFormModel { form, path: fnv_actor::resolve::mesh_path(&model), color },
                crate::place_layers::InCurrentPlace,
            ))
            .id(),
        (ProjectileVisual::Asset(asset), VisualSelection::Procedural | VisualSelection::Gltf) => {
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
                        crate::place_layers::InCurrentPlace,
                    ))
                    .id()
            } else if let Some(p2a_bridge) = p2a.filter(|_| {
                let lower = asset.to_ascii_lowercase();
                lower.ends_with(".glb") || lower.ends_with(".gltf")
            }) {
                match crate::codemod_gltf::load_and_spawn_gltf(
                    commands,
                    p2a_bridge,
                    mod_id,
                    asset,
                    Some(tint_rgb),
                    tf,
                    Visibility::Inherited,
                    asset_cache,
                    meshes,
                    materials,
                    pbr_materials,
                    images,
                    inverse_bindposes,
                ) {
                    Ok((root, _)) => root,
                    Err(e) => {
                        warn!("codemod[{mod_id}]: projectile glTF load failed ({asset:?}): {e}");
                        spawn_default_orb(commands, meshes, materials, tf, color)
                    }
                }
            } else {
                spawn_default_orb(commands, meshes, materials, tf, color)
            }
        }
        (ProjectileVisual::Asset(asset), _) => {
            // #8192: a game:/ .nif visual draws the game model through the
            // form-model path (api 0.4.1 mods only, enforced on the bridge).
            let capable = p2a.is_some_and(|b| b.is_game_capable(mod_id));
            match game_nif_model(asset, capable) {
                Some(rest) => commands
                    .spawn((
                        tf,
                        Visibility::Inherited,
                        PendingFormModel { form: 0, path: fnv_vfs::normalize(rest), color },
                    ))
                    .id(),
                None => spawn_default_orb(commands, meshes, materials, tf, color),
            }
        }
        _ => spawn_default_orb(commands, meshes, materials, tf, color),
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
            crate::place_layers::InCurrentPlace,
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
            crate::place_layers::InCurrentPlace,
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
    (mut pbr_materials, mut asset_cache, mut inverse_bindposes): crate::codemod_gltf_pbr::CodemodGltfCacheParams,
    mut transforms: Query<&mut Transform>,
    combat: Option<Res<Combat>>,
    vehicles: Option<Res<Phase4bBridge>>,
    mut hooks: Option<ResMut<Phase2bEventQueue>>,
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
                    pbr_materials.as_deref_mut(),
                    asset_cache.as_deref_mut(),
                    inverse_bindposes.as_deref_mut(),
                    &mut images,
                    p2a.as_deref(),
                    &owner.mod_id,
                    &spec,
                    |form| proj_model(combat.as_deref(), form),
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
                        hit_vehicle: false,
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
        let hit = if step_len > 1e-3 {
            phys.as_deref_mut().and_then(|p| proj.sweep_world(&mut p.world, step / step_len, step_len))
        } else {
            None
        };
        let (detonated, direct_target) = proj.finish_step(
            step,
            hit,
            vehicles.as_deref(),
            hooks.as_deref_mut(),
            |mid, radius| {
                let near = match (sim.as_deref(), phys.as_deref()) {
                    (Some(sim), Some(phys)) => actors_in_radius(
                        sim, phys, player.as_deref(), mid.to_array(), radius, 16,
                    ),
                    _ => Vec::new(),
                };
                near.into_iter().map(|actor| (actor.form_id.0, actor.pos))
            },
        );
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

/// The game-data model of a `game:/...nif` projectile visual, only for a
/// `0.4.1` mod (`capable`); anything else, or a file the game lacks, is drawn
/// as the default orb (#8192).
fn game_nif_model(asset: &str, capable: bool) -> Option<&str> {
    nvf_codemods::codemod_p2a::fnv_codemod::phase2a::game_asset_path(asset)
        .filter(|_| asset.to_ascii_lowercase().ends_with(".nif"))
        .filter(|_| capable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_phys::vehicles::{DriveKind, ShotBox, VehicleSpawnSpec, VEHICLE_PHYS_ID_BASE};
    use nvf_codemods::codemod_p2b::Phase2bHook;

    fn vehicle(world: &mut fnv_phys::PhysWorld, id: u32, x: f32) {
        world.add_vehicle(id, VehicleSpawnSpec {
            drive_kind: DriveKind::Wheeled,
            mass: 900.0,
            half_extents: [30.0, 50.0, 20.0],
            com_offset: [0.0; 3],
            wheels: vec![],
            tuning: Default::default(),
            position: [x, 0.0, 60.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
        }).unwrap();
    }

    fn projectile(z: f32) -> LiveProjectile {
        LiveProjectile {
            entity: Entity::PLACEHOLDER,
            spec: spec(ProjectileVisual::Form(FORM_A)),
            pos: Vec3::new(0.0, 0.0, z),
            vel: Vec3::X * 1200.0,
            age: 0.0,
            bounces_left: 0,
            hit_vehicle: false,
        }
    }

    #[test]
    fn late_subscription_cannot_report_a_second_vehicle() {
        let mut world = fnv_phys::PhysWorld::new(Default::default());
        let bridge = Phase4bBridge::new();
        let a = VEHICLE_PHYS_ID_BASE + 1;
        let b = a + 1;
        vehicle(&mut world, a, 150.0);
        vehicle(&mut world, b, -150.0);
        bridge.bind_vehicle_ref(HandleToken::new(1).unwrap(), a);
        bridge.bind_vehicle_ref(HandleToken::new(2).unwrap(), b);
        for listening in [false, true] {
            let mut hooks = Phase2bEventQueue::default();
            if listening {
                hooks.subscribe("observer", Phase2bHook::VehicleHit);
            }
            let mut p = projectile(60.0);
            p.bounces_left = 1;
            let step = Vec3::X * 300.0;
            let hit = p.sweep_world(&mut world, Vec3::X, 300.0);
            assert_eq!(p.finish_step(step, hit, Some(&bridge), Some(&mut hooks), |_, _| []), (false, None));
            assert_eq!(hooks.drain().len(), usize::from(listening));
            hooks.subscribe("owner", Phase2bHook::VehicleHit);
            assert_eq!(p.bounces_left, 0);
            let hit = p.sweep_world(&mut world, -Vec3::X, 300.0);
            assert_eq!(p.finish_step(-step, hit, Some(&bridge), Some(&mut hooks), |_, _| []), (true, None));
            assert!(hooks.is_empty());
        }
    }

    #[test]
    fn vehicle_binding_preserves_solid_detonation_and_bounce_torso_sweep() {
        let mut world = fnv_phys::PhysWorld::new(Default::default());
        let bridge = Phase4bBridge::new();
        let id = VEHICLE_PHYS_ID_BASE + 1;
        vehicle(&mut world, id, 150.0);
        bridge.bind_vehicle_ref(HandleToken::new(1).unwrap(), 31);
        bridge.bind_vehicle_body(id, 31);
        let step = Vec3::X * 300.0;
        let hit = projectile(60.0).sweep_world(&mut world, Vec3::X, 300.0).unwrap();
        let contact = Vec3::from_array(hit.point);
        for listening in [false, true] {
            let mut hooks = Phase2bEventQueue::default();
            if listening {
                hooks.subscribe("owner", Phase2bHook::VehicleHit);
            }
            let mut p = projectile(60.0);
            let result = p.finish_step(step, Some(hit), Some(&bridge), Some(&mut hooks), |_, _| {
                [(17, [60.0, 30.0, 12.0])]
            });
            assert_eq!(result, (true, None));
            assert_eq!(p.pos, contact);
            assert!(p.hit_vehicle);
            assert_eq!(hooks.drain().len(), usize::from(listening));

            // The sweep includes a torso within radius of its offset endpoint,
            // even when its centre projects past the face.
            for x in [60.0, hit.point[0] + 10.0] {
                let mut p = projectile(60.0);
                p.bounces_left = 1;
                let result = p.finish_step(step, Some(hit), Some(&bridge), Some(&mut hooks), |_, _| {
                    [(17, [x, 30.0, 12.0])]
                });
                assert_eq!(result, (true, Some(17)));
                assert!((p.pos.x - x.min(contact.x - 4.0)).abs() < 0.001);
                assert_eq!(p.bounces_left, 0);
                assert!(p.vel.x < 0.0);
                assert!(!p.hit_vehicle);
                assert!(hooks.is_empty());
            }
        }
    }

    #[test]
    fn scripted_sweep_leaves_the_seated_torso_reachable() {
        let mut world = fnv_phys::PhysWorld::new(Default::default());
        let id = VEHICLE_PHYS_ID_BASE + 1;
        vehicle(&mut world, id, 150.0);
        assert!(world.set_vehicle_occupants(id, [17]));
        assert!(world.set_vehicle_shot_boxes(id, &[ShotBox {
            center: [0.0, 0.0, 88.0],
            half_extents: [60.0, 30.0, 15.0],
        }]));
        let mut p = projectile(148.0);
        let step = Vec3::X * 300.0;
        assert!(world.queries().shot_ray(
            p.pos.to_array(), Vec3::X.to_array(), 300.0, &Default::default(), None,
        ).is_some());
        let hit = p.sweep_world(&mut world, Vec3::X, 300.0);
        assert!(hit.is_none());
        let result = p.finish_step(step, hit, None, None, |_, _| [(17, [150.0, 0.0, 100.0])]);
        assert_eq!(result, (true, Some(17)));
    }

    #[test]
    fn game_nif_visual_needs_the_capability_and_a_nif() {
        assert_eq!(game_nif_model("game:/meshes/weapons/bolt.NIF", true), Some("meshes/weapons/bolt.NIF"));
        // Not a 0.4.1 mod (revoked or never granted): the orb.
        assert_eq!(game_nif_model("game:/meshes/weapons/bolt.nif", false), None);
        // Other game files and package assets are not form models.
        assert_eq!(game_nif_model("game:/meshes/weapons/bolt.glb", true), None);
        assert_eq!(game_nif_model("assets/meshes/bolt.nif", true), None);
    }

    /// #8192, through the real systems: a `game:/...nif` visual from a game-capable
    /// mod waits for the game model and `attach_form_models` draws it from the game
    /// VFS, by its whole path under `Data` (no `meshes\` put before it); an incapable
    /// mod, or a file the game data lacks, gets the default orb.
    #[test]
    fn game_nif_projectiles_draw_the_game_model_or_fall_back_to_the_orb() {
        #[derive(Resource, Default)]
        struct Spawned(Vec<(&'static str, Entity)>);
        let (mut app, _files) = crate::outfits::tests::asset_fixture_with(|data| {
            std::fs::create_dir_all(data.join("other")).unwrap();
            std::fs::copy(data.join("meshes/weapon.nif"), data.join("other/bolt.nif")).unwrap();
        });
        let bridge = Phase2aBridge::default();
        bridge.register_game_capable("capable.mod");
        app.init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Spawned>()
            .insert_resource(bridge)
            .add_systems(
                Update,
                (
                    |mut commands: Commands,
                     mut spawned: ResMut<Spawned>,
                     bridge: Res<Phase2aBridge>,
                     mut meshes: ResMut<Assets<Mesh>>,
                     mut materials: ResMut<Assets<StandardMaterial>>,
                     mut images: ResMut<Assets<Image>>| {
                        let cases = [
                            ("present", "capable.mod", "game:/meshes/weapon.nif"),
                            ("incapable", "plain.mod", "game:/meshes/weapon.nif"),
                            ("absent", "capable.mod", "game:/meshes/no-such-file.nif"),
                            ("outside meshes", "capable.mod", "game:/other/Bolt.nif"),
                            ("no folder added", "capable.mod", "game:/weapon.nif"),
                        ];
                        for (name, mod_id, asset) in cases {
                            let e = spawn_projectile_visual(
                                &mut commands, &mut meshes, &mut materials,
                                None, None, None, &mut images, Some(&bridge), mod_id,
                                &spec(ProjectileVisual::Asset(asset.into())), forms,
                            );
                            spawned.0.push((name, e));
                        }
                    },
                    attach_form_models,
                )
                    .chain(),
            );
        app.update();
        let world = app.world();
        let get = |name: &str| world.resource::<Spawned>().0.iter().find(|(n, _)| *n == name).unwrap().1;
        let drawn = |name: &str| world.get::<FormModelDrawn>(get(name)).map(|d| d.path.clone());
        let orb_child = |name: &str| {
            world.get::<Children>(get(name)).is_some_and(|kids| kids.iter().any(|k| world.get::<Mesh3d>(k).is_some()))
        };
        // The capable mod's present file is drawn from the game data (no orb).
        assert_eq!(drawn("present"), Some("meshes\\weapon.nif".to_string()), "the game model is drawn");
        assert!(!orb_child("present"));
        // A mod without the capability never reaches the VFS: the orb at once.
        assert!(world.get::<PendingFormModel>(get("incapable")).is_none());
        assert!(world.get::<Mesh3d>(get("incapable")).is_some(), "incapable mod: default orb");
        assert_eq!(drawn("incapable"), None);
        // A capable mod naming a file the game data lacks: the orb, not a model.
        assert_eq!(drawn("absent"), None);
        assert!(orb_child("absent"), "missing game file: default orb");
        // The path is whole: a file outside `meshes` is found, and `game:/weapon.nif` does
        // not mean `meshes/weapon.nif`.
        assert_eq!(drawn("outside meshes"), Some("other\\bolt.nif".to_string()));
        assert!(!orb_child("outside meshes"));
        assert_eq!(drawn("no folder added"), None);
        assert!(orb_child("no folder added"), "no such file at the top of Data: default orb");
    }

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

    /// Two loaded `PROJ` forms with distinct models (#7551), every other input the same.
    const FORM_A: u32 = 0x0010_7551;
    const FORM_B: u32 = 0x0010_7552;
    const FORM_NO_MODEL: u32 = 0x0010_7553;
    const FORM_MISSING: u32 = 0x0010_7554;

    fn forms(form: u32) -> Option<Option<String>> {
        match form {
            FORM_A => Some(Some("Projectiles\\TestBoltA.NIF".into())),
            FORM_B => Some(Some("Projectiles\\TestBoltB.NIF".into())),
            FORM_NO_MODEL => Some(None),
            _ => None,
        }
    }

    fn spec(visual: ProjectileVisual) -> ProjectileSpec {
        ProjectileSpec {
            visual,
            origin: [10.0, 20.0, 30.0],
            direction: [0.0, 1.0, 0.0],
            speed: 1200.0,
            gravity_scale: 0.0,
            homing_target: None,
            homing_turn_rate: 0.0,
            max_bounces: 0,
            lifetime_secs: 3.0,
            damage: 10.0,
            shooter: None,
            impact_radius: 64.0,
            impact_color: Rgba { r: 0.2, g: 0.9, b: 0.4, a: 1.0 },
        }
    }

    /// The selection record of #7551: what each visual is drawn as below the per-mod cap.
    #[test]
    fn form_visuals_select_their_own_proj_models() {
        let a = select_visual(&ProjectileVisual::Form(FORM_A), true, forms);
        let b = select_visual(&ProjectileVisual::Form(FORM_B), true, forms);
        assert_eq!(a, VisualSelection::FormModel { form: FORM_A, model: "Projectiles\\TestBoltA.NIF".into() });
        assert_eq!(b, VisualSelection::FormModel { form: FORM_B, model: "Projectiles\\TestBoltB.NIF".into() });
        assert_ne!(a, b, "two forms with distinct models must not be drawn alike");
        // Controls: the unresolved form and a PROJ with no model fall back to the orb.
        assert_eq!(
            select_visual(&ProjectileVisual::Form(FORM_MISSING), true, forms),
            VisualSelection::DefaultOrb(OrbReason::UnresolvedForm)
        );
        assert_eq!(
            select_visual(&ProjectileVisual::Form(FORM_NO_MODEL), true, forms),
            VisualSelection::DefaultOrb(OrbReason::FormWithoutModel)
        );
        assert_eq!(
            select_visual(&ProjectileVisual::Form(FORM_A), true, |_| None),
            VisualSelection::DefaultOrb(OrbReason::UnresolvedForm),
            "no game data loaded: every form is unresolved"
        );
        // Controls: the procedural and asset paths are unchanged.
        assert_eq!(select_visual(&ProjectileVisual::Asset("procedural:sphere".into()), true, forms), VisualSelection::Procedural);
        assert_eq!(select_visual(&ProjectileVisual::Asset("assets/meshes/bolt.glb".into()), true, forms), VisualSelection::Gltf);
        assert_eq!(
            select_visual(&ProjectileVisual::Asset("assets/meshes/bolt.glb".into()), false, forms),
            VisualSelection::DefaultOrb(OrbReason::UnsupportedAsset)
        );
        assert_eq!(
            select_visual(&ProjectileVisual::Asset("assets/meshes/bolt.nif".into()), true, forms),
            VisualSelection::DefaultOrb(OrbReason::UnsupportedAsset)
        );
    }

    /// What `spawn_projectile_visual` puts in the world for each case, same colour and
    /// spec otherwise: the two forms wait for their own models, the missing form and the
    /// procedural control get a mesh (orb or procedural) at once.
    #[test]
    fn spawned_form_projectiles_wait_for_distinct_models_and_the_missing_form_is_an_orb() {
        #[derive(Resource, Default)]
        struct Spawned(Vec<(&'static str, Entity)>);
        let mut app = App::new();
        app.init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<StandardMaterial>>()
            .init_resource::<Assets<Image>>()
            .init_resource::<Spawned>()
            .add_systems(
                Update,
                |mut commands: Commands,
                 mut spawned: ResMut<Spawned>,
                 mut meshes: ResMut<Assets<Mesh>>,
                 mut materials: ResMut<Assets<StandardMaterial>>,
                 mut images: ResMut<Assets<Image>>| {
                    let cases = [
                        ("a", ProjectileVisual::Form(FORM_A)),
                        ("b", ProjectileVisual::Form(FORM_B)),
                        ("missing", ProjectileVisual::Form(FORM_MISSING)),
                        ("procedural", ProjectileVisual::Asset("procedural:sphere".into())),
                    ];
                    for (name, visual) in cases {
                        let e = spawn_projectile_visual(
                            &mut commands, &mut meshes, &mut materials,
                            None, None, None, &mut images, None, "test.mod", &spec(visual), forms,
                        );
                        spawned.0.push((name, e));
                    }
                },
            );
        app.update();
        let world = app.world();
        let get = |name: &str| world.resource::<Spawned>().0.iter().find(|(n, _)| *n == name).unwrap().1;
        let pending = |name: &str| world.get::<PendingFormModel>(get(name)).map(|p| (p.form, p.path.clone()));
        assert_eq!(pending("a"), Some((FORM_A, "meshes\\projectiles\\testbolta.nif".into())));
        assert_eq!(pending("b"), Some((FORM_B, "meshes\\projectiles\\testboltb.nif".into())));
        assert!(world.get::<Mesh3d>(get("a")).is_none() && world.get::<Mesh3d>(get("b")).is_none(), "no orb on a resolved form");
        assert_eq!(pending("missing"), None);
        assert!(world.get::<Mesh3d>(get("missing")).is_some(), "the unresolved form is the orb");
        assert_eq!(pending("procedural"), None);
        assert!(world.get::<Mesh3d>(get("procedural")).is_some());
        // The orb and the procedural sphere differ in mesh, the forms in their model.
        assert_ne!(world.get::<Mesh3d>(get("missing")).unwrap().0, world.get::<Mesh3d>(get("procedural")).unwrap().0);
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
