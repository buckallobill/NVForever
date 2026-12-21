//! Render-only cloth for worn outfits and placed references.

pub(crate) mod chains;
mod gen;
mod placed;
mod solver;

use bevy::asset::AssetId;
use bevy::camera::primitives::{Aabb, Frustum, Sphere};
use bevy::camera::visibility::{DynamicSkinnedMeshBounds, VisibilitySystems};
use bevy::ecs::batching::BatchingStrategy;
use bevy::ecs::schedule::{ScheduleCleanupPolicy, ScheduleLabel, Schedules};
use bevy::ecs::system::RunSystemOnce;
use bevy::math::Affine3A;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::mesh::{PrimitiveTopology, VertexAttributeValues};
use bevy::pbr::MAX_JOINTS;
use bevy::prelude::*;
use bevy::transform::TransformSystems;
use nvf_assets::actor::{ClothCandidate, LimbShape, PreparedSkeleton};
use nvf_assets::model::{base_mesh, PlacedCloth, PlacedClothCandidate};
use nvf_assets::{data::ClothPaths, GameData};
use nvf_play::codemods::host_api::cloth::{
    api::{Drape, Region, Sheet, Support, WindField},
    Registration, Registrations,
};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Weak};

use solver::{Bone, Capsule, Env, Link, LinkKind, Rig, State};

const GRAVITY: f32 = 9.81 * 70.0;
const MIN_MASS: f32 = 0.01;
const MIN_WIND_MASS: f32 = 0.05;
const TELEPORT: f32 = 150.0;
const TURN_RATE: f32 = 540.0;
const RESUME_TURN: f32 = 60.0;
const RANGE: f32 = 1500.0;
const RANGE_HYSTERESIS: f32 = 100.0;
const COLLISION_RANGE: f32 = 900.0;
const MAX_RIGS: usize = 16;
const MAX_COLLIDING_ROOTS: usize = 10;
const MAX_PREPARATIONS: usize = 4;
const MAX_CACHED_BINDINGS: usize = 128;
const MAX_LOGGED: usize = 128;

pub(crate) const STRENGTHS: [&str; 3] = ["Subtle", "Medium", "High"];

#[derive(Resource)]
pub(crate) struct ClothSettings {
    pub enabled: bool,
    pub strength: usize,
}

pub(crate) struct ClothPlugin {
    pub enabled: bool,
}

impl Plugin for ClothPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ClothSettings { enabled: self.enabled, strength: 0 });
        if self.enabled {
            install_systems(app.world_mut());
            crate::codemod_anim_ik::configure_chain_validation(app.world());
        }
    }
}

#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ClothSystems;

#[derive(Resource)]
struct ClothSystemsInstalled;

pub(crate) fn set_enabled(world: &mut World, enabled: bool) {
    if world.resource::<ClothSettings>().enabled == enabled {
        return;
    }
    world.resource_mut::<ClothSettings>().enabled = enabled;
    if enabled {
        install_systems(world);
    } else if world.remove_resource::<ClothSystemsInstalled>().is_some() {
        if let Err(error) = world.run_system_once(disable_draws) {
            warn!("cloth: could not restore draws on disable: {error}");
        }
        chains::reset(world);
        for schedule in [PreUpdate.intern(), PostUpdate.intern()] {
            if let Ok(Err(error)) = world.try_schedule_scope(schedule, |world, schedule| {
                schedule.remove_systems_in_set(ClothSystems, world, ScheduleCleanupPolicy::RemoveSetAndSystems)
            }) {
                warn!("cloth: could not remove disabled systems: {error:?}");
            }
        }
    }
    crate::codemod_anim_ik::configure_chain_validation(world);
}

fn install_systems(world: &mut World) {
    if world.contains_resource::<ClothSystemsInstalled>() {
        return;
    }
    world.insert_resource(ClothSystemsInstalled);
    let mut schedules = world.get_resource_or_init::<Schedules>();
    schedules.entry(PreUpdate).add_systems((
        sync_tuning.run_if(|settings: Res<ClothSettings>| settings.enabled),
        (admit_watched, refresh_outfits).run_if(|profiles: Option<Res<Profiles>>| profiles.is_some_and(|p| p.is_changed())),
    ).chain().in_set(ClothSystems));
    let post = schedules.entry(PostUpdate);
    post.add_systems((rig_candidates, simulate).chain()
        .run_if(|settings: Res<ClothSettings>, cache: Option<Res<ClothCache>>| settings.enabled && cache.is_some())
        .after(TransformSystems::Propagate)
        .before(VisibilitySystems::CalculateBounds)
        .in_set(ClothSystems));
    crate::codemod_anim_ik::schedule_chain_solver(post);
}

#[derive(Resource, Default)]
pub(crate) struct Profiles {
    wind: Option<WindField>,
    mount: Weak<fnv_vfs::Vfs>,
    watch: bool,
    added_outfits: HashSet<String>,
    layers: Vec<Arc<Registrations>>,
    outfits: HashMap<String, Outfit>,
    sheets: HashMap<String, Sheet>,
}

struct Outfit {
    rules: Region,
    drape: Drape,
}

impl Profiles {
    fn resolve(&mut self, layers: Vec<Arc<Registrations>>, base: impl Fn(&str) -> bool) -> ClothPaths {
        self.layers = layers;
        self.wind = self.layers.iter().rev().find_map(|layer| layer.wind);
        self.outfits.clear();
        self.sheets.clear();
        let mut paths = ClothPaths::default();
        for layer in &self.layers {
            for (path, registration) in &layer.paths {
                self.outfits.remove(path);
                self.sheets.remove(path);
                paths.placed.remove(path);
                match registration {
                    Registration::Outfit { base_only, rules, links } if !base_only || base(path) => {
                        self.outfits.insert(path.clone(), Outfit { rules: *rules, drape: *links });
                    }
                    Registration::Placed { base_only, kind, panel } if !base_only || base(path) => {
                        paths.placed.insert(path.clone(), match kind {
                            Support::Tent => PlacedCloth::Tent,
                            Support::Banner => PlacedCloth::Banner,
                            Support::Flag => PlacedCloth::Flag,
                        });
                        self.sheets.insert(path.clone(), *panel);
                    }
                    _ => {}
                }
            }
        }
        paths.outfits.extend(self.outfits.keys().cloned());
        paths
    }
}

/// Publish one immutable snapshot to the next frame's spawns and model workers.
/// Retry rejected candidates too, since a threshold may now admit them.
#[allow(clippy::too_many_arguments)]
fn sync_tuning(
    mut commands: Commands,
    script: Option<Res<nvf_play::script::ScriptState>>,
    data: Option<ResMut<GameData>>,
    models: Option<ResMut<nvf_assets::model::ModelCache>>,
    settings: Res<ClothSettings>,
    rigs: ActiveDraws<'_, '_>,
    rejected: Query<Entity, With<ClothNone>>,
    outfits: Query<(Entity, &ClothCandidate)>,
    mut placed: Query<(Entity, &mut PlacedClothCandidate)>,
    watches: Query<Entity, With<nvf_assets::model::ClothWatch>>,
    profiles: Option<Res<Profiles>>,
    dev: Option<Res<crate::codemod_devtools::CodemodDevToolsConfig>>,
    mut cloth_dev: Local<Option<bool>>,
    live_placed: Query<(Entity, &Mesh3d, &ChildOf), (With<nvf_play::RefVisual>, Without<nvf_play::DrawOnly>, Without<PlacedClothCandidate>)>,
    script_roots: Query<&ChildOf, With<nvf_play::script_draw::ScriptDrawnRoot>>,
    cells: Query<&nvf_play::RenderCell>,
) {
    let Some(mut data) = data else { return };
    let watch = settings.enabled && dev.is_some_and(|config| config.dev_mode)
        && *cloth_dev.get_or_insert_with(|| std::env::var_os("NVF_CLOTH_DEV").is_some_and(|v| v == "1"));
    let old_layers = profiles.as_ref().map_or(&[][..], |p| p.layers.as_slice());
    let unchanged = profiles.as_ref().is_some_and(|p| p.watch == watch && std::ptr::eq(p.mount.as_ptr(), Arc::as_ptr(&data.vfs))) && !data.is_added();
    let host = if settings.enabled { script.as_deref().and_then(nvf_play::codemods::visual_host) } else { None };
    let layers = if let Some(host) = host {
        let Ok(host) = host.try_lock() else { return };
        let current = host.cloth_layers();
        if (unchanged || old_layers.is_empty()) && current.map(Arc::as_ptr).eq(old_layers.iter().map(Arc::as_ptr)) {
            return;
        }
        host.cloth_layers().cloned().collect()
    } else if old_layers.is_empty() {
        return;
    } else {
        Vec::new()
    };
    let mut profiles = Profiles { mount: Arc::downgrade(&data.vfs), watch, ..default() };
    let mut paths = profiles.resolve(layers, |path| base_mesh(&data, path));
    paths.watch = watch;
    profiles.added_outfits = paths.outfits.iter().filter(|path| {
        data.cloth.as_deref().is_none_or(|old| !old.outfits.contains(*path))
    }).cloned().collect();
    let active = !paths.outfits.is_empty() || !paths.placed.is_empty();
    let next = active.then(|| Arc::new(paths));
    if !active || !watch {
        for entity in &watches {
            commands.entity(entity).remove::<nvf_assets::model::ClothWatch>();
        }
    }
    if let Some(mut models) = models {
        if let Some(paths) = next.as_deref() {
            let sources = models.cloth_draw_sources(paths, data.cloth.as_deref());
            if !sources.is_empty() {
                for (entity, mesh, parent) in &live_placed {
                    let Some((path, block)) = sources.get(&mesh.0.id()) else { continue };
                    let owner = parent.parent();
                    let cell = script_roots.get(owner).map_or(owner, ChildOf::parent);
                    if matches!(cells.get(cell), Ok(nvf_play::RenderCell::Exterior { .. })) {
                        commands.entity(entity).insert(nvf_assets::model::ClothWatch {
                            path: path.to_string(), block: *block, source: mesh.0.id(), cell,
                        });
                    }
                }
            }
        }
        models.invalidate_cloth(data.cloth.as_deref(), next.as_deref());
    }
    if data.cloth.is_some() || next.is_some() {
        data.cloth = next;
    }
    for (entity, rig, mesh, skin) in &rigs {
        restore(&mut commands, entity, rig, mesh, skin);
    }
    for entity in &rejected {
        commands.entity(entity).remove::<ClothNone>();
    }
    for (entity, candidate) in &outfits {
        if !active || (!watch && !profiles.outfits.contains_key(candidate.path.as_ref())) {
            commands.entity(entity).remove::<ClothCandidate>();
        }
    }
    for (entity, mut candidate) in &mut placed {
        let kind = data.cloth.as_deref().and_then(|paths| paths.placed.get(candidate.path.as_ref())).copied();
        if let Some(kind) = kind {
            candidate.kind = kind;
        } else {
            if active && watch {
                let shape = &candidate.model.shapes[candidate.shape];
                commands.entity(entity).insert(nvf_assets::model::ClothWatch {
                    path: candidate.path.to_string(), block: shape.block, source: candidate.source, cell: candidate.cell,
                });
            }
            commands.entity(entity).remove::<PlacedClothCandidate>();
        }
    }
    if profiles.layers.is_empty() {
        commands.remove_resource::<Profiles>();
    } else {
        commands.insert_resource(profiles);
    }
    if active {
        commands.insert_resource(ClothCache::default());
    } else {
        commands.remove_resource::<ClothCache>();
    }
}

/// Newly registered placed meshes may already be GPU-only. Decode just the
/// matching models again and bind by NIF block, preserving the original draw.
fn admit_watched(
    mut commands: Commands,
    mut models: nvf_assets::model::ModelCtx,
    watched: Query<(Entity, &nvf_assets::model::ClothWatch, &Mesh3d)>,
) {
    let Some(paths) = models.data.cloth.clone().filter(|paths| !paths.placed.is_empty()) else { return };
    for (entity, draw, mesh) in &watched {
        if !paths.watch {
            commands.entity(entity).remove::<nvf_assets::model::ClothWatch>();
        }
        if draw.source != mesh.0.id() || !paths.placed.contains_key(&draw.path) {
            continue;
        }
        let Some(model) = models.cloth_model(&draw.path, &[]) else { continue };
        let Some(index) = model.shapes.iter().position(|s| s.block == draw.block) else { continue };
        if let Some(mut candidate) = PlacedClothCandidate::new(Some(&paths), &draw.path, &model, index, draw.cell) {
            candidate.source = draw.source;
            commands.entity(entity).remove::<nvf_assets::model::ClothWatch>().insert(candidate);
        }
    }
}

/// Queue the existing body refresh for live actors wearing a newly registered model.
fn refresh_outfits(
    profiles: Res<Profiles>,
    script: Option<ResMut<nvf_play::script::ScriptState>>,
    actors: Query<(&crate::limbs::ActorRig, &crate::outfits::Dressed)>,
    player: Option<Res<crate::player_body::PlayerBody>>,
    world: Option<Res<crate::actors::ActorWorld>>,
) {
    if profiles.added_outfits.is_empty() {
        return;
    }
    let Some(mut script) = script else { return };
    let Some(runtime) = script.rt.as_mut() else { return };
    let mask = fnv_actor::resolve::slot::UPPER_BODY;
    for (rig, dressed) in &actors {
        if dressed.parts.iter().any(|(key, _)| {
            let mut fields = key.split('|');
            fields.next() == Some("armor")
                && fields.nth(1).is_some_and(|path| profiles.added_outfits.contains(&fnv_vfs::normalize(path)))
        }) {
            runtime.game.queue_equipped_model_reload(fnv_sim::FormId(rig.reference), mask);
        }
    }
    if let Some((player, world)) = player.zip(world) {
        if player.wears_cloth_path(&world.actors, &profiles.added_outfits) {
            runtime.game.queue_equipped_model_reload(fnv_sim::FormId::PLAYER_REF, mask);
        }
    }
}

type MeshKey = (AssetId<Mesh>, usize);
type CachedBinding = Result<Binding, (&'static str, Arc<PreparedSkeleton>)>;

struct Binding {
    // Retain the skeleton so the pointer in the key cannot be recycled.
    _skeleton: Arc<PreparedSkeleton>,
    mesh: Handle<Mesh>,
    binds: Handle<SkinnedMeshInverseBindposes>,
    generated: gen::Generated,
    nodes: Vec<usize>,
    anchor: usize,
}

#[derive(Default, Resource)]
struct ClothCache {
    meshes: HashMap<MeshKey, CachedBinding>,
    placed: HashMap<(AssetId<Mesh>, PlacedCloth), Result<placed::Binding, &'static str>>,
    rejected: HashSet<(Arc<str>, usize, &'static str)>,
    rejection_counts: HashMap<&'static str, u32>,
    logged: HashSet<(Arc<str>, usize)>,
    placed_logged: HashSet<(AssetId<Mesh>, PlacedCloth)>,
    placed_notes: HashMap<&'static str, u32>,
}

impl ClothCache {
    /// Count a placed candidate's step or skip; the first of each kind is logged, so a
    /// run shows whether placed cloth was offered and where it stopped.
    fn note_placed(&mut self, what: &'static str) {
        let count = self.placed_notes.entry(what).or_default();
        if *count == 0 {
            info!("cloth: placed candidate: {what} (first of its kind)");
        }
        *count = count.saturating_add(1);
    }

    fn reject(&mut self, candidate: &ClothCandidate, reason: &'static str) {
        let count = self.rejection_counts.entry(reason).or_default();
        *count = count.saturating_add(1);
        if self.rejected.len() < MAX_LOGGED && self.rejected.insert((candidate.path.clone(), candidate.shape, reason)) {
            let name = candidate.part.shapes[candidate.shape].name.as_deref().unwrap_or("");
            info!("cloth: rejected {} {name:?}: {reason}", candidate.path);
        }
    }
}

#[derive(Component)]
struct ClothNone;

#[derive(Debug, Clone, Copy)]
struct BodyCapsule {
    a: usize,
    a_off: Vec3,
    b: usize,
    b_off: Vec3,
    bind_axis: Vec3,
    thigh: bool,
    r: f32,
}

impl BodyCapsule {
    fn posed(&self, root: Affine3A, a: Vec3, b: Vec3, scale: f32) -> Capsule {
        // A close fit in the bind pose need not follow a limb across the panel.
        // Restore the full radius as it folds, ignoring turns of the whole actor.
        let bind = root.transform_vector3(self.bind_axis).normalize_or_zero();
        let fit = (b - a).try_normalize().map_or(1.0, |axis| axis.dot(bind).clamp(0.0, 1.0));
        Capsule { a, b, r: self.r * scale, fit, thigh: self.thigh }
    }
}

#[derive(Component)]
pub(crate) struct ClothRig {
    root: Entity,
    entities: Vec<Entity>,
    made: Vec<usize>,
    rig: Rig,
    state: State,
    nodes: Arc<Vec<Entity>>,
    capsules: Vec<BodyCapsule>,
    bone_r: Vec<f32>,
    last_root: Option<(Vec3, Vec3)>,
    held_at: Option<Affine3A>,
    source_mesh: Mesh3d,
    source_skin: Option<SkinnedMesh>,
    placed: Option<placed::Motion>,
    drawn_mesh: AssetId<Mesh>,
    drawn_binds: AssetId<SkinnedMeshInverseBindposes>,
    blowups: u32,
    label: String,
    job: Option<Job>,
}

impl ClothRig {
    pub(crate) fn placed_source(&self, current: &Mesh3d) -> Option<&Handle<Mesh>> {
        (self.placed.is_some() && current.0.id() == self.drawn_mesh).then_some(&self.source_mesh.0)
    }
}

struct Job {
    driven: Vec<Affine3A>,
    waist_drop: f32,
    capsules: Vec<Capsule>,
    ground: Option<f32>,
    scale: f32,
    iterations: u32,
}

// Fallback dimensions in rig units. Keep the two thighs adjacent for paired contact.
const BODY: &[(&str, &str, f32)] = &[
    ("bip01 pelvis", "bip01 spine1", 9.0),
    ("bip01 spine1", "bip01 spine2", 9.5),
    ("bip01 spine2", "bip01 neck1", 8.0),
    ("bip01 neck1", "bip01 head", 3.6),
    ("bip01 l thigh", "bip01 l calf", 5.6),
    ("bip01 r thigh", "bip01 r calf", 5.6),
    ("bip01 l calf", "bip01 l foot", 3.8),
    ("bip01 r calf", "bip01 r foot", 3.8),
    ("bip01 l upperarm", "bip01 l forearm", 3.4),
    ("bip01 r upperarm", "bip01 r forearm", 3.4),
    ("bip01 l forearm", "bip01 l hand", 2.6),
    ("bip01 r forearm", "bip01 r hand", 2.6),
];
const SKULL_UP: f32 = 7.0;
const SKULL_R: f32 = 8.0;

const ACTOR_MID: f32 = 64.0;
const ACTOR_REACH: f32 = 100.0;

/// Test the actor's conservative cloth bounds against the active view.
fn in_view(root: Vec3, scale: f32, eye: Option<Vec3>, view: Option<&Frustum>, range: f32) -> bool {
    let Some(eye) = eye else { return true };
    if root.distance(eye) > range {
        return false;
    }
    view.is_none_or(|f| f.intersects_sphere(&Sphere { center: (root + Vec3::Y * ACTOR_MID * scale).into(), radius: ACTOR_REACH * scale }, true))
}

fn lower_index(skel: &PreparedSkeleton) -> Option<HashMap<String, usize>> {
    let mut by = HashMap::new();
    for (i, name) in skel.names.iter().enumerate() {
        if name.as_ref().is_some_and(|name| by.insert(name.to_ascii_lowercase(), i).is_some()) {
            return None;
        }
    }
    Some(by)
}

/// A mesh's vertex attribute, or none when it has none or its data has gone to the
/// render world (where `Mesh::attribute` panics).
fn attribute(mesh: &Mesh, id: impl Into<bevy::mesh::MeshVertexAttributeId>) -> Option<&VertexAttributeValues> {
    mesh.try_attribute_option(id).ok().flatten()
}

fn mesh_positions(mesh: &Mesh) -> Option<Vec<Vec3>> {
    match attribute(mesh, Mesh::ATTRIBUTE_POSITION)? {
        VertexAttributeValues::Float32x3(v) => Some(v.iter().map(|p| Vec3::from_array(*p)).collect()),
        _ => None,
    }
}

type SkinWeights<'a> = (&'a [[u16; 4]], &'a [[f32; 4]]);

fn mesh_weights(mesh: &Mesh) -> Option<SkinWeights<'_>> {
    let (VertexAttributeValues::Uint16x4(joints), VertexAttributeValues::Float32x4(weights)) =
        (attribute(mesh, Mesh::ATTRIBUTE_JOINT_INDEX)?, attribute(mesh, Mesh::ATTRIBUTE_JOINT_WEIGHT)?)
    else {
        return None;
    };
    Some((joints, weights))
}

/// Group original skin vertices by dominant skeleton node in skeleton bind space.
/// Each draw has its own joint palette and mesh-to-skeleton transform.
fn sample_skin(
    samples: &mut [Vec<Vec3>],
    mesh: &Mesh,
    palette: &[Option<(usize, Mat4)>],
    panel: Option<&Binding>,
) {
    let Some(VertexAttributeValues::Float32x3(points)) = attribute(mesh, Mesh::ATTRIBUTE_POSITION) else { return };
    let Some((joints, weights)) = mesh_weights(mesh) else { return };
    // Partition filtering can remove triangles without compacting vertices.
    let used = mesh.indices().map(|indices| {
        let mut used = vec![false; points.len()];
        for index in indices.iter() {
            if let Some(entry) = used.get_mut(index) {
                *entry = true;
            }
        }
        used
    });
    for (i, ((p, slots), ws)) in points.iter().zip(joints).zip(weights).enumerate() {
        if used.as_ref().is_some_and(|used| !used[i]) {
            continue;
        }
        if panel.is_some_and(|binding| binding.generated.weights[i].iter()
            .any(|&(j, w)| usize::from(j) >= binding.nodes.len() && w > 0.0)) {
            continue;
        }
        let Some((&slot, _)) = slots.iter().zip(ws).filter(|(_, w)| w.is_finite() && **w > 0.0)
            .max_by(|a, b| a.1.total_cmp(b.1)) else { continue };
        let Some(Some((node, frame))) = palette.get(usize::from(slot)) else { continue };
        let point = frame.transform_point3(Vec3::from_array(*p));
        if point.is_finite() {
            samples[*node].push(point);
        }
    }
}

fn body_samples(
    cand: &ClothCandidate,
    binding: &Binding,
    children: &Query<&Children>,
    limbs: &Query<(&LimbShape, &SkinnedMesh, Option<&ClothCandidate>)>,
    binds: &Assets<SkinnedMeshInverseBindposes>,
) -> Vec<Vec<Vec3>> {
    let bind = &cand.skel.bind_world;
    let mut samples = vec![Vec::new(); bind.len()];
    let shape = &cand.part.shapes[cand.shape];
    if let Some(inverse) = shape.skin.as_ref().and_then(|(handle, _)| binds.get(handle)) {
        let palette: Vec<_> = binding.nodes.iter().zip(inverse.iter())
            .map(|(&node, &inv)| Some((node, Mat4::from(bind[node]) * inv))).collect();
        sample_skin(&mut samples, &cand.cpu, &palette, Some(binding));
    }
    // Skinned parts are children of the skeleton root, including body draws
    // that were never offered as cloth. Count material layers only once.
    let Ok(draws) = children.get(cand.nodes[0]) else { return samples };
    let nodes: HashMap<_, _> = cand.nodes.iter().copied().enumerate().map(|(i, e)| (e, i)).collect();
    let mut seen = HashSet::from([Arc::as_ptr(&shape.cpu)]);
    for entity in draws.iter() {
        let Ok((limb, skin, candidate)) = limbs.get(entity) else { continue };
        if limb.cap || limb.binds.as_ref() != Some(&skin.inverse_bindposes) || !seen.insert(Arc::as_ptr(&limb.cpu)) {
            continue;
        }
        let Some(inverse) = binds.get(&skin.inverse_bindposes) else { continue };
        let palette: Vec<_> = skin.joints.iter().zip(inverse.iter()).map(|(joint, &inv)| {
            let &node = nodes.get(joint)?;
            Some((node, Mat4::from(bind[node]) * inv))
        }).collect();
        let mesh = candidate.map_or(&limb.cpu, |c| &c.cpu);
        sample_skin(&mut samples, mesh, &palette, None);
    }
    samples
}

/// Cover most of the skin while trimming isolated protrusions.
const SKIN_PERCENTILE: usize = 95;

/// Nearest-rank perpendicular distance within the segment's axial range.
fn skin_radius(points: &[Vec3], a: Vec3, b: Vec3) -> Option<f32> {
    let axis = b - a;
    let length2 = axis.length_squared();
    if length2 == 0.0 {
        return None;
    }
    let mut distances: Vec<_> = points.iter().filter_map(|&p| {
        let t = (p - a).dot(axis) / length2;
        if !(0.0..=1.0).contains(&t) {
            return None;
        }
        let d = (p - a - axis * t).length_squared();
        d.is_finite().then_some(d)
    }).collect();
    let rank = (distances.len() * SKIN_PERCENTILE).div_ceil(100).checked_sub(1)?;
    let (_, d, _) = distances.select_nth_unstable_by(rank, f32::total_cmp);
    (*d > 0.0).then(|| d.sqrt())
}

/// Keep each link's rest clearance from a capsule without shrinking that capsule
/// for links that already hang clear of it.
fn fit_capsules(
    skel: &PreparedSkeleton, rest: &[Option<(Vec3, f32)>], by: &HashMap<String, usize>, samples: &[Vec<Vec3>],
) -> (Vec<BodyCapsule>, Vec<f32>) {
    let mut out = Vec::new();
    let mut caps = Vec::new();
    let place = |i: usize, root: Vec3| skel.bind_world[i].inverse().transform_point3(root);
    let mut add = |a: usize, pa: Vec3, b: usize, pb: Vec3, fallback: f32, thigh: bool| {
        let r = samples.get(a).and_then(|points| skin_radius(points, pa, pb)).unwrap_or(fallback);
        caps.push(Capsule { a: pa, b: pb, r, fit: 1.0, thigh });
        let bind_axis = skel.bind_world[0].inverse().transform_vector3(pb - pa);
        out.push(BodyCapsule { a, a_off: place(a, pa), b, b_off: place(b, pb), bind_axis, r, thigh });
    };
    for &(a, b, r) in BODY {
        let (Some(&ia), Some(&ib)) = (by.get(a), by.get(b)) else { continue };
        add(ia, skel.bind_world[ia].translation.into(), ib, skel.bind_world[ib].translation.into(), r, a == LEGS[0].0 || a == LEGS[1].0);
    }
    if let Some(&h) = by.get("bip01 head") {
        let c = Vec3::from(skel.bind_world[h].translation) + Vec3::Z * SKULL_UP;
        add(h, c, h, c, SKULL_R, false);
    }
    let mut bone_r = Vec::with_capacity(rest.len() * caps.len());
    for r in rest {
        for c in &caps {
            bone_r.push(match r {
                Some((p, pr)) => c.r.min(((*p - c.closest(*p)).length() - pr) * 0.98).max(0.0),
                None => c.r,
            });
        }
    }
    (out, bone_r)
}

fn mesh_cache_key(id: AssetId<Mesh>, skel: &Arc<PreparedSkeleton>) -> MeshKey {
    (id, Arc::as_ptr(skel) as usize)
}

const LEGS: [(&str, &str); 4] = [
    ("bip01 l thigh", "bip01 l calf"),
    ("bip01 r thigh", "bip01 r calf"),
    ("bip01 l calf", "bip01 l foot"),
    ("bip01 r calf", "bip01 r foot"),
];

fn leg_segments(by: &HashMap<String, usize>, bind: &[Affine3A], nodes: &[usize]) -> Option<[gen::LegSegment; 4]> {
    let segment = |(a, b): (&str, &str)| {
        let (&a, &b) = (by.get(a)?, by.get(b)?);
        Some(gen::LegSegment {
            slot: nodes.iter().position(|&n| n == a).map(|i| i as u16),
            start: bind.get(a)?.translation.into(),
            end: bind.get(b)?.translation.into(),
        })
    };
    let [a, b, c, d] = LEGS.map(segment);
    Some([a?, b?, c?, d?])
}

fn make_binding(
    cand: &ClothCandidate,
    tuning: &Outfit,
    meshes: &mut Assets<Mesh>,
    binds: &mut Assets<SkinnedMeshInverseBindposes>,
) -> Result<Binding, &'static str> {
    let shape = &cand.part.shapes[cand.shape];
    let (handle, names) = shape.skin.as_ref().ok_or("no skin")?;
    let inverse = binds.get(handle).ok_or("no inverse binds")?;
    if names.len() != inverse.len() || names.is_empty() || names.len() > MAX_JOINTS {
        return Err("invalid skin palette");
    }
    let by = lower_index(&cand.skel).ok_or("duplicate skeleton names")?;
    let bind = &cand.skel.bind_world;
    if bind.len() != cand.skel.names.len() || bind.len() != cand.nodes.len() {
        return Err("incomplete skeleton binding");
    }
    let mut nodes = names.iter().map(|n| by.get(&n.to_ascii_lowercase()).copied())
        .collect::<Option<Vec<_>>>().ok_or("missing skin bones")?;
    if nodes.iter().copied().collect::<HashSet<_>>().len() != nodes.len() {
        return Err("duplicate skin joints");
    }
    let &pelvis = by.get("bip01 pelvis").ok_or("missing pelvis")?;
    let anchor_bind = bind[pelvis];
    if !anchor_bind.to_cols_array().iter().all(|v| v.is_finite()) || anchor_bind.matrix3.determinant().abs() <= 1e-6 {
        return Err("invalid pelvis bind");
    }
    let legs = leg_segments(&by, bind, &nodes);

    // Each skin slot must agree on the mesh's bind-space frame. Keep the original
    // binds for its own weights and use this frame only for the added joints.
    let to_root = Mat4::from(bind[nodes[0]]) * inverse[0];
    if !to_root.is_finite() || !to_root.inverse().is_finite() || nodes.iter().zip(inverse.iter()).any(|(&node, &inv)| {
        let frame = Mat4::from(bind[node]) * inv;
        !frame.is_finite() || !frame.inverse().is_finite()
            || !frame.x_axis.abs_diff_eq(to_root.x_axis, 0.06)
            || !frame.y_axis.abs_diff_eq(to_root.y_axis, 0.06)
            || !frame.z_axis.abs_diff_eq(to_root.z_axis, 0.06)
            || !frame.w_axis.abs_diff_eq(to_root.w_axis, 2.0)
    }) {
        return Err("mismatched skin binds");
    }

    let mesh = &*cand.cpu;
    let mut points = mesh_positions(mesh).ok_or("missing positions")?;
    for p in &mut points {
        *p = to_root.transform_point3(*p);
    }
    if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
        return Err("unsupported topology");
    }
    let indices: Vec<usize> = mesh.indices().ok_or("missing triangle indices")?.iter().collect();
    let (joints, weights) = mesh_weights(mesh).ok_or("missing skin weights")?;
    if joints.len() != points.len() || weights.len() != points.len() || joints.iter().zip(weights).any(|(j, w)| {
        j.iter().zip(w).any(|(&j, &w)| usize::from(j) >= nodes.len() || !w.is_finite() || w < 0.0)
            || (w.iter().sum::<f32>() - 1.0).abs() > 0.01
    }) {
        return Err("invalid skin weights");
    }
    let own: Vec<Vec<(u16, f32)>> = joints.iter().zip(weights).map(|(j, w)| {
        j.iter().copied().zip(w.iter().copied()).filter(|&(_, w)| w > 0.0).collect()
    }).collect();

    let mut ibps = inverse.to_vec();
    let anchor = nodes.iter().position(|&n| n == pelvis).unwrap_or_else(|| {
        let slot = nodes.len();
        nodes.push(pelvis);
        ibps.push(Mat4::from(anchor_bind.inverse()) * to_root);
        slot
    });
    let pelvis_pos = Vec3::from(anchor_bind.translation);
    let panel = gen::classify(&points, &own, &indices, anchor as u16, pelvis_pos, legs, tuning)?;
    let generated = gen::generate(gen::Shape {
        points: &points,
        own: &own,
        own_joints: nodes.len(),
        looseness: &panel.looseness,
        blend_depth: &panel.blend_depth,
        center: pelvis_pos.truncate(),
        top: panel.top,
        anchor: anchor_bind,
    }, tuning.drape).ok_or("no loose sector long enough for a chain")?;
    if nodes.len() + generated.bones.len() > MAX_JOINTS {
        return Err("joint limit");
    }

    // Keep every slot and weight, including padding, on vertices outside the drape.
    let mut new_joints = joints.to_vec();
    let mut new_weights = weights.to_vec();
    let mut affected = 0;
    for (i, weight) in generated.weights.iter().enumerate() {
        if weight.iter().any(|&(j, w)| usize::from(j) >= nodes.len() && w > 0.0) {
            new_joints[i] = weight.map(|(j, _)| j);
            new_weights[i] = weight.map(|(_, w)| w);
            affected += 1;
        }
    }
    if affected < 8 {
        return Err("insufficient generated weights");
    }
    let mut replacement = mesh.clone();
    replacement.insert_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(new_joints));
    replacement.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, VertexAttributeValues::Float32x4(new_weights));
    let replacement = replacement.with_generated_skinned_mesh_bounds().map_err(|_| "unsupported skinned bounds")?;
    ibps.extend(generated.bones.iter().map(|b| Mat4::from(b.rest.inverse()) * to_root));
    Ok(Binding {
        _skeleton: cand.skel.clone(),
        mesh: meshes.add(replacement),
        binds: binds.add(SkinnedMeshInverseBindposes::from(ibps)),
        generated,
        nodes,
        anchor,
    })
}

#[allow(clippy::too_many_arguments)]
fn rig_generated(
    commands: &mut Commands,
    entity: Entity,
    cand: &ClothCandidate,
    source_mesh: &Mesh3d,
    source_skin: &SkinnedMesh,
    binding: &Binding,
    samples: &[Vec<Vec3>],
    params: Drape,
    root: Affine3A,
    label: String,
) -> Result<ClothRig, &'static str> {
    let own = binding.nodes.len();
    let mut entities: Vec<_> = binding.nodes.iter().map(|&j| cand.nodes[j]).collect();
    let shape_skin = cand.part.shapes[cand.shape].skin.as_ref().ok_or("no skin")?;
    if source_skin.inverse_bindposes != shape_skin.0 || source_skin.joints.as_slice() != &entities[..shape_skin.1.len()] {
        return Err("changed skin attachment");
    }
    let by = lower_index(&cand.skel).ok_or("duplicate skeleton names")?;
    let mut bones = vec![Bone::driven(); own];
    let mut rests: Vec<_> = binding.nodes.iter().map(|&j| cand.skel.bind_world[j]).collect();
    let mut made = Vec::new();
    for gb in &binding.generated.bones {
        let p = gb.parent.map_or(binding.anchor, |q| own + q);
        bones.push(Bone {
            parent: Some(p),
            rest_local: rests[p].inverse() * gb.rest,
            driven: false,
            dynamic: gb.dynamic,
            inv_mass: if gb.dynamic { 1.0 / params.mass } else { 0.0 },
            damping: params.damping,
            wind: params.wind / params.mass.max(MIN_WIND_MASS),
            radius: params.radius,
            collide_body: true,
            collide_ground: true,
        });
        rests.push(gb.rest);
        let bone = commands.spawn((
            Transform::from_matrix(Mat4::from(gb.rest)),
            GlobalTransform::from(root * gb.rest),
            Name::new("Cloth generated joint"),
            ChildOf(entity),
        )).id();
        made.push(entities.len());
        entities.push(bone);
    }
    let mut links: Vec<Link> = binding.generated.joints.iter().map(|&(c, p)| {
        let (a, b) = (own + c, own + p);
        Link { a, b, kind: LinkKind::Joint { off: (rests[b].inverse() * rests[a]).translation.into(), swing: params.swing, k: params.stiffness / params.mass.max(MIN_MASS) } }
    }).collect();
    links.extend(binding.generated.ties.iter().map(|&(a, b)| Link {
        a: own + a,
        b: own + b,
        kind: LinkKind::Spring { rest: 0.0, slack: params.tie_slack, k: params.tie_stiffness / params.mass.max(MIN_MASS) },
    }));
    let mut rig = Rig::new(bones, links, &rests);
    if !binding.generated.hem_lift.is_empty() {
        rig.hem_lift = Some(solver::HemLift {
            anchor: binding.anchor,
            rest_height: rests[binding.anchor].translation.z,
            points: binding.generated.hem_lift.iter().map(|&(i, share)| (own + i, share)).collect(),
        });
    }
    let rest_pts: Vec<_> = rig.bones.iter().zip(&rests).map(|(b, r)| b.dynamic.then(|| (Vec3::from(r.translation), b.radius))).collect();
    let (capsules, bone_r) = fit_capsules(&cand.skel, &rest_pts, &by, samples);
    commands.entity(entity).insert((
        Mesh3d(binding.mesh.clone()),
        SkinnedMesh { inverse_bindposes: binding.binds.clone(), joints: entities.clone() },
    ));
    Ok(ClothRig {
        root: cand.nodes[0], entities, made, rig, state: State::default(), nodes: cand.nodes.clone(),
        capsules, bone_r, last_root: None, held_at: None, job: None, blowups: 0, label,
        source_mesh: source_mesh.clone(), source_skin: Some(source_skin.clone()), placed: None,
        drawn_mesh: binding.mesh.id(), drawn_binds: binding.binds.id(),
    })
}

type Draws<'w, 's> = Query<'w, 's, (
    Entity, Option<&'static ClothCandidate>, Option<&'static Mesh3d>, Option<&'static SkinnedMesh>,
    Option<&'static ClothRig>, Option<&'static ChildOf>, Option<&'static Transform>,
    Option<&'static InheritedVisibility>, Has<DynamicSkinnedMeshBounds>,
    Option<&'static PlacedClothCandidate>, Option<&'static Aabb>,
    Has<crate::mesh_terrain_blend::BlendShape>,
), (Or<(With<ClothCandidate>, With<PlacedClothCandidate>, With<ClothRig>)>, Without<ClothNone>)>;

fn restore(commands: &mut Commands, entity: Entity, rig: &ClothRig, mesh: Option<&Mesh3d>, skin: Option<&SkinnedMesh>) {
    let mut draw = commands.entity(entity);
    let owns_mesh = mesh.is_some_and(|m| m.0.id() == rig.drawn_mesh);
    let owns_skin = skin.is_some_and(|s| s.inverse_bindposes.id() == rig.drawn_binds);
    if owns_mesh {
        draw.insert(rig.source_mesh.clone());
    }
    if owns_skin {
        if let Some(source) = &rig.source_skin {
            draw.insert(source.clone());
        } else {
            draw.remove::<SkinnedMesh>();
        }
    }
    draw.remove::<ClothRig>();
    if let Some(placed) = &rig.placed {
        if owns_mesh || owns_skin {
            draw.remove::<DynamicSkinnedMeshBounds>().insert(placed.source_bounds);
        }
        commands.entity(rig.root).try_despawn();
    } else {
        for &i in &rig.made {
            commands.entity(rig.entities[i]).try_despawn();
        }
    }
}

type ActiveDraws<'w, 's> = Query<'w, 's, (Entity, &'static ClothRig, Option<&'static Mesh3d>, Option<&'static SkinnedMesh>)>;

fn disable_draws(
    mut commands: Commands,
    data: Option<ResMut<GameData>>,
    models: Option<ResMut<nvf_assets::model::ModelCache>>,
    rigs: ActiveDraws<'_, '_>,
    candidates: Query<Entity, Or<(With<ClothCandidate>, With<PlacedClothCandidate>, With<ClothNone>, With<nvf_assets::model::ClothWatch>)>>,
) {
    if let Some(mut data) = data.filter(|data| data.cloth.is_some()) {
        let old = data.cloth.take();
        if let Some(mut models) = models {
            models.invalidate_cloth(old.as_deref(), None);
        }
    }
    for (entity, rig, mesh, skin) in &rigs {
        restore(&mut commands, entity, rig, mesh, skin);
    }
    for entity in &candidates {
        commands.entity(entity).remove::<(ClothCandidate, PlacedClothCandidate, ClothNone, nvf_assets::model::ClothWatch)>();
    }
    commands.remove_resource::<ClothCache>();
    commands.remove_resource::<Profiles>();
}

type ClothCamera<'w, 's> = Query<'w, 's, (&'static Camera, &'static GlobalTransform, Option<&'static Frustum>), crate::fly::WorldCamera>;

fn admission(
    candidate: &ClothCandidate,
    mesh: &Mesh3d,
    skin: Option<&SkinnedMesh>,
    base_draw: bool,
) -> Result<(), &'static str> {
    let shape = &candidate.part.shapes[candidate.shape];
    if shape.cap || shape.is_hair() || gen::excluded_shape(shape.name.as_deref().unwrap_or("")) {
        return Err("excluded shape");
    }
    if skin.is_none() || !base_draw {
        return Err("unsupported skin attachment");
    }
    if mesh.0.id() != candidate.source {
        return Err("draw mesh changed");
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn rig_candidates(
    mut commands: Commands,
    profiles: Res<Profiles>,
    mut cache: ResMut<ClothCache>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut binds: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    draws: Draws<'_, '_>,
    children: Query<&Children>,
    limbs: Query<(&LimbShape, &SkinnedMesh, Option<&ClothCandidate>)>,
    roots: Query<&GlobalTransform>,
    cells: Query<&nvf_play::RenderCell>,
    parents: Query<&ChildOf>,
    cameras: ClothCamera<'_, '_>,
    (photo, paused, play): HoldState<'_>,
) {
    let held = cloth_held(photo.is_some_and(|p| p.on), paused.is_some_and(|p| p.0), play.map(|s| *s.get()));
    let camera = cameras.iter().find(|(c, _, _)| c.is_active).map(|(_, g, f)| (g.translation(), f));
    let mut ranked = Vec::new();
    for (entity, cand, mesh, skin, rig, parent, transform, visible, bounds, placed, aabb, blended) in &draws {
        if placed.is_some_and(|p| !profiles.sheets.contains_key(p.path.as_ref())) {
            continue;
        }
        let base_draw = bounds && cand.is_some_and(|c| parent.is_some_and(|p| p.parent() == c.nodes[0]))
            && transform == Some(&Transform::IDENTITY);
        let exterior = placed.is_some_and(|p| {
            matches!(cells.get(p.cell), Ok(nvf_play::RenderCell::Exterior { .. }))
                && parent.is_some_and(|parent| {
                    let owner = parent.parent();
                    owner == p.cell || parents.get(owner).is_ok_and(|parent| parent.parent() == p.cell)
                })
        });
        if let Some(rig) = rig.filter(|rig| rig.placed.is_some() && (!exterior || blended || aabb.is_none())) {
            restore(&mut commands, entity, rig, mesh, skin);
            continue;
        }
        if let Some(rig) = rig.filter(|rig| {
            !(base_draw || rig.placed.is_some() && bounds) || mesh.is_none_or(|m| m.0.id() != rig.drawn_mesh)
                || skin.is_none_or(|s| s.inverse_bindposes.id() != rig.drawn_binds || s.joints != rig.entities)
                || rig.blowups >= 3
        }) {
            restore(&mut commands, entity, rig, mesh, skin);
            if let Some(cand) = cand {
                let reason = if rig.blowups >= 3 { "repeated invalid simulation" } else { "draw binding changed" };
                cache.reject(cand, reason);
            }
            commands.entity(entity).insert(ClothNone);
            continue;
        }
        if held {
            continue;
        }
        if placed.is_some() && rig.is_none() {
            if !exterior {
                cache.note_placed("skipped: not an ordinary exterior-cell draw");
            } else if blended {
                cache.note_placed("skipped: terrain-blend shape");
            } else if aabb.is_none() {
                cache.note_placed("waiting: no bounds yet");
            }
        }
        if let (Some(placed), Some(aabb)) = (placed.filter(|_| exterior && !blended), aabb) {
            let view = roots.get(entity).ok().map(|g| g.affine()).filter(|root| {
                root.to_cols_array().iter().all(|v| v.is_finite()) && root.matrix3.determinant().abs() > 1e-6
            });
            let source_bounds = rig.and_then(|r| r.placed.as_ref()).map_or(aabb, |motion| &motion.source_bounds);
            let distance = view.and_then(|root| placed::in_view(source_bounds, root, camera.map(|c| c.0), camera.and_then(|c| c.1)));
            if let Some((root, distance)) = view.zip(distance).filter(|_| visible.is_none_or(|v| v.get())) {
                if rig.is_none() {
                    cache.note_placed("offered for rigging");
                }
                ranked.push((distance, entity, None, Some((placed, *source_bounds)), mesh, skin, rig, false, root));
                continue;
            }
            if rig.is_none() {
                cache.note_placed(match (view, distance) {
                    (None, _) => "skipped: invalid transform",
                    (_, None) => "skipped: outside range or view",
                    _ => "skipped: hidden",
                });
            }
            if let Some(rig) = rig {
                restore(&mut commands, entity, rig, mesh, skin);
            }
            continue;
        }
        let Some(cand) = cand else { continue };
        if !profiles.outfits.contains_key(cand.path.as_ref()) {
            continue;
        }
        let root = roots.get(cand.nodes[0]).ok().map(|g| g.affine()).filter(|root| {
            root.to_cols_array().iter().all(|v| v.is_finite()) && root.matrix3.determinant().abs() > 1e-6
        });
        let visible = visible.is_none_or(|v| v.get());
        let range = if rig.is_some() { RANGE + RANGE_HYSTERESIS } else { RANGE };
        let seen = visible && root.is_some_and(|root| {
            in_view(root.translation.into(), root.matrix3.x_axis.length(), camera.map(|c| c.0), camera.and_then(|c| c.1), range)
        });
        if !seen {
            if rig.is_none() {
                cache.note_placed(if !visible { "outfit: skipped: draw hidden" } else { "outfit: skipped: outside range or view" });
            }
            if let Some(rig) = rig {
                restore(&mut commands, entity, rig, mesh, skin);
            }
            continue;
        }
        let Some(root) = root else { continue };
        let distance = camera.map_or(0.0, |c| c.0.distance(root.translation.into()));
        let priority = if rig.is_some() { distance - RANGE_HYSTERESIS } else { distance };
        if rig.is_none() {
            cache.note_placed("outfit: offered for rigging");
        }
        ranked.push((priority, entity, Some(cand), None, mesh, skin, rig, base_draw, root));
    }
    ranked.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    cache.meshes.retain(|(id, _), _| meshes.contains(*id));
    cache.placed.retain(|(id, _), _| meshes.contains(*id));

    let mut active = 0;
    let mut prepared = 0;
    for (_, entity, cand, placed, mesh, skin, rig, base_draw, root) in ranked {
        if let Some(rig) = rig {
            // If the preparation budget has been reached, fill remaining slots with live rigs.
            if active < MAX_RIGS {
                active += 1;
            } else {
                restore(&mut commands, entity, rig, mesh, skin);
            }
            continue;
        }
        if active == MAX_RIGS || prepared == MAX_PREPARATIONS {
            if cand.is_some() {
                cache.note_placed(if active == MAX_RIGS { "outfit: skipped: all rig slots in use" } else { "outfit: skipped: preparation budget" });
            }
            continue;
        }
        if let Some((candidate, bounds)) = placed {
            let shape = &candidate.model.shapes[candidate.shape];
            let Some(mesh) = mesh.filter(|m| skin.is_none() && m.0.id() == candidate.source) else {
                cache.note_placed("skipped: draw mesh is not the prepared shape mesh, or is skinned");
                continue;
            };
            prepared += 1;
            // A prepared mesh handle belongs to one shape, including its model
            // transform and any companion rod. The support kind completes the binding key.
            let key = (mesh.0.id(), candidate.kind);
            if cache.meshes.len() + cache.placed.len() >= MAX_CACHED_BINDINGS && !cache.placed.contains_key(&key) {
                cache.meshes.clear();
                cache.placed.clear();
            }
            let Some(panel) = profiles.sheets.get(candidate.path.as_ref()) else { continue };
            let entry = cache.placed.entry(key).or_insert_with(|| placed::make_binding(candidate, panel, &mut meshes, &mut binds));
            match entry {
                Ok(binding) => {
                    let label = format!("placed cloth {:?}, shape {}", candidate.kind, shape.block);
                    let rig = placed::instantiate(&mut commands, entity, binding, root, mesh, bounds, label);
                    let told = format!("cloth: {}: rigged, {} simulated bones", rig.label, rig.rig.dynamic_count());
                    commands.entity(entity).insert(rig);
                    active += 1;
                    if cache.placed_logged.len() < MAX_LOGGED && cache.placed_logged.insert(key) {
                        info!("{told}");
                    }
                }
                Err(reason) => {
                    let reason = *reason;
                    let count = cache.rejection_counts.entry(reason).or_default();
                    *count = count.saturating_add(1);
                    if cache.placed_logged.len() < MAX_LOGGED && cache.placed_logged.insert(key) {
                        info!("cloth: rejected placed {:?}, shape {}: {reason}", candidate.kind, shape.block);
                    }
                    commands.entity(entity).insert(ClothNone);
                }
            }
            continue;
        }
        let Some(cand) = cand else { continue };
        let Some(mesh) = mesh else {
            cache.reject(cand, "missing draw mesh");
            commands.entity(entity).insert(ClothNone);
            continue;
        };
        prepared += 1;
        let shape = &cand.part.shapes[cand.shape];
        let name = shape.name.as_deref().unwrap_or("");
        let result = admission(cand, mesh, skin, base_draw).and_then(|()| {
            let tuning = profiles.outfits.get(cand.path.as_ref()).ok_or("unregistered outfit")?;
            let key = mesh_cache_key(mesh.0.id(), &cand.skel);
            if cache.meshes.len() + cache.placed.len() >= MAX_CACHED_BINDINGS && !cache.meshes.contains_key(&key) {
                cache.meshes.clear();
                cache.placed.clear();
            }
            let entry = cache.meshes.entry(key).or_insert_with(|| {
                make_binding(cand, tuning, &mut meshes, &mut binds).map_err(|reason| (reason, cand.skel.clone()))
            });
            let binding = entry.as_ref().map_err(|(reason, _)| *reason)?;
            let skin = skin.ok_or("no skin")?;
            let samples = body_samples(cand, binding, &children, &limbs, &binds);
            rig_generated(&mut commands, entity, cand, mesh, skin, binding, &samples, tuning.drape, root, format!("{} {name:?}", cand.path))
        });
        match result {
            Ok(rig) => {
                if cache.logged.len() < MAX_LOGGED && cache.logged.insert((cand.path.clone(), cand.shape)) {
                    info!("cloth: {}: rigged, {} simulated bones", rig.label, rig.rig.dynamic_count());
                }
                commands.entity(entity).insert(rig);
                active += 1;
            }
            Err(reason) => {
                cache.reject(cand, reason);
                commands.entity(entity).insert(ClothNone);
            }
        }
    }
}

/// Photo mode, pause, menus and loading hold cloth. Dialogue keeps it running.
fn cloth_held(photo: bool, paused: bool, state: Option<nvf_play::PlayState>) -> bool {
    photo || paused || matches!(state, Some(nvf_play::PlayState::Menu | nvf_play::PlayState::Loading))
}

type HoldState<'w> = (
    Option<Res<'w, nvf_play::photo_mode::PhotoMode>>,
    Option<Res<'w, nvf_play::pause::Paused>>,
    Option<Res<'w, bevy::prelude::State<nvf_play::PlayState>>>,
);

type JointTransforms<'w, 's> = Query<'w, 's, (
    &'static mut Transform, &'static mut GlobalTransform,
), (Without<ClothRig>, Without<Camera3d>)>;

fn strength_gain(field: Option<WindField>, strength: usize) -> f32 {
    // Without a field, chains still respond to anchor motion.
    field.map_or(1.0, |f| [f.subtle, f.medium, f.high][strength])
}

fn wind(sky: Option<&crate::sky::SkyState>, time: f32, field: Option<WindField>) -> Vec3 {
    let Some(f) = field else { return Vec3::ZERO };
    let Some(sky) = sky.filter(|s| s.interior.is_none()) else { return Vec3::ZERO };
    let w = crate::tree::wind_vector(sky);
    if !w.is_finite() {
        return Vec3::ZERO;
    }
    let gust = f.gust_base + f.gust_amplitude * (time * f.gust_frequency).sin()
        * (time * f.mod_frequency + f.mod_phase).sin();
    w.truncate().normalize_or_zero() * w.w.clamp(f.min_breeze, 1.0) * (gust * f.acceleration)
}

fn heading(root: Affine3A) -> Vec3 {
    Vec3::from(root.matrix3.x_axis).with_y(0.0).normalize_or_zero()
}

fn jumped(root: Affine3A, pos: Vec3, facing: Vec3, angle: f32) -> bool {
    let forward = heading(root);
    Vec3::from(root.translation).distance(pos) > TELEPORT
        || (facing != Vec3::ZERO && forward != Vec3::ZERO && forward.angle_between(facing).to_degrees() > angle)
}

/// Fit the union in Weapon space, so turning the actor cannot change the long axis.
/// The rounded ends stop at the box ends. Short models collapse to a sphere.
fn weapon_capsule(node: Affine3A, shapes: impl Iterator<Item = (Affine3A, Aabb)>) -> Option<Capsule> {
    let (lo, hi) = shapes.filter_map(|(local, bounds)| {
        let h = Vec3::from(bounds.half_extents);
        if h.min_element() < 0.0 || !h.is_finite() || h == Vec3::ZERO {
            return None;
        }
        let center = local.transform_point3(bounds.center.into());
        // Project the three half-axes onto the attachment frame.
        let half = local.transform_vector3(Vec3::X * h.x).abs()
            + local.transform_vector3(Vec3::Y * h.y).abs()
            + local.transform_vector3(Vec3::Z * h.z).abs();
        let (lo, hi) = (center - half, center + half);
        (lo.is_finite() && hi.is_finite() && lo != hi).then_some((lo, hi))
    }).reduce(|(lo, hi), (a, b)| (lo.min(a), hi.max(b)))?;
    let half = (hi - lo) * 0.5;
    if !half.is_finite() {
        return None;
    }
    let axis = if half.x >= half.y && half.x >= half.z {
        Vec3::X
    } else if half.y >= half.z {
        Vec3::Y
    } else {
        Vec3::Z
    };
    // In rig units, give thin blades some clearance and limit bulky grips.
    let radius = half.min_element().clamp(1.0, 5.0);
    let offset = axis * (half.max_element() - radius).max(0.0);
    let center = lo + half;
    let a = node.transform_point3(center - offset);
    let b = node.transform_point3(center + offset);
    let r = radius * node.matrix3.x_axis.length();
    (a.is_finite() && b.is_finite() && (b - a).length_squared().is_finite() && r.is_finite() && r > 0.0)
        .then_some(Capsule { a, b, r, fit: 0.0, thigh: false })
}

type WeaponQueries<'w, 's> = (
    Query<'w, 's, &'static crate::weapons::WeaponHold>,
    Query<'w, 's, (&'static Children, Option<&'static Visibility>)>,
    Query<'w, 's, (&'static Aabb, &'static Visibility), With<crate::weapons::HeldWeapon>>,
);

fn attached_weapon(rig: &ClothRig, transforms: &JointTransforms, weapons: &WeaponQueries) -> Option<Capsule> {
    let (holds, mounts, shapes) = weapons;
    let hold = holds.get(rig.root).ok()?;
    let node = *rig.nodes.get(hold.stance.weapon_node)?;
    let (children, visibility) = mounts.get(node).ok()?;
    if hold.body || visibility == Some(&Visibility::Hidden) {
        return None;
    }
    // spawn_model parents rigid shapes directly to Weapon. It follows the hand
    // or holster, while accessories on separate bones stay out of this union.
    let world = transforms.get(node).ok()?.1.affine();
    weapon_capsule(world, children.iter().filter_map(|child| {
        let (bounds, visibility) = shapes.get(child).ok()?;
        if *visibility == Visibility::Hidden {
            return None;
        }
        Some((transforms.get(child).ok()?.0.compute_affine(), *bounds))
    }))
}

/// Gather the driven pose, solve independently, then publish before bounds extraction.
#[allow(clippy::too_many_arguments)]
fn simulate(
    time: Res<Time>,
    settings: Res<ClothSettings>,
    (photo, paused, play): HoldState<'_>,
    profiles: Res<Profiles>,
    sky: Option<Res<crate::sky::SkyState>>,
    cameras: ClothCamera<'_, '_>,
    mut rigs: Query<&mut ClothRig>,
    mut transforms: JointTransforms<'_, '_>,
    weapons: WeaponQueries<'_, '_>,
) {
    if rigs.is_empty() {
        return;
    }
    if cloth_held(photo.is_some_and(|p| p.on), paused.is_some_and(|p| p.0), play.map(|s| *s.get())) {
        for mut rig in &mut rigs {
            if rig.held_at.is_none() {
                rig.held_at = transforms.get(rig.root).ok().map(|(_, g)| g.affine());
            }
        }
        return;
    }
    let dt = time.delta_secs();
    let wind = wind(sky.as_deref(), time.elapsed_secs(), profiles.wind)
        * strength_gain(profiles.wind, settings.strength);
    let eye = cameras.iter().find(|(c, _, _)| c.is_active).map_or(Vec3::ZERO, |(_, g, _)| g.translation());
    let mut by_root = Vec::new();
    for rig in &rigs {
        if rig.placed.is_some() {
            continue;
        }
        if let Ok((_, g)) = transforms.get(rig.root) {
            let d = g.translation().distance(eye);
            if d <= COLLISION_RANGE && !by_root.iter().any(|&(root, _)| root == rig.root) {
                by_root.push((rig.root, d));
            }
        }
    }
    by_root.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    by_root.truncate(MAX_COLLIDING_ROOTS);

    for mut rig in &mut rigs {
        let rig = &mut *rig;
        rig.job = None;
        let Ok((_, root_g)) = transforms.get(rig.root) else { continue };
        let root = root_g.affine();
        let scale = root.matrix3.x_axis.length();
        let pos = Vec3::from(root.translation);
        let facing = heading(root);
        let driven: Option<Vec<_>> = rig.entities.iter().zip(&rig.rig.bones).map(|(entity, bone)| {
            if !bone.driven {
                return Some(Affine3A::IDENTITY);
            }
            let affine = transforms.get(*entity).ok()?.1.affine();
            affine.to_cols_array().iter().all(|v| v.is_finite()).then_some(affine)
        }).collect();
        let Some(driven) = driven else {
            rig.state.live = false;
            rig.blowups += 1;
            continue;
        };
        if let Some(at) = rig.held_at.take() {
            if jumped(root, at.translation.into(), heading(at), RESUME_TURN) {
                rig.state.live = false;
            } else {
                rig.state.carry(root * at.inverse(), &driven);
            }
        } else if rig.last_root.is_some_and(|(p, f)| jumped(root, p, f, (TURN_RATE * dt).clamp(10.0, RESUME_TURN))) {
            rig.state.live = false;
        }
        rig.last_root = Some((pos, facing));
        let collide = by_root.iter().any(|&(e, _)| e == rig.root);
        let capsules = if collide {
            let weapon = attached_weapon(rig, &transforms, &weapons);
            let mut posed = Vec::with_capacity(rig.capsules.len() + usize::from(weapon.is_some()));
            posed.extend(rig.capsules.iter().map(|c| {
                let ends = transforms.get(rig.nodes[c.a]).ok().zip(transforms.get(rig.nodes[c.b]).ok());
                ends.map_or(Capsule { a: Vec3::ZERO, b: Vec3::ZERO, r: 0.0, fit: 1.0, thigh: c.thigh }, |(a, b)| {
                    c.posed(root, a.1.transform_point(c.a_off), b.1.transform_point(c.b_off), scale)
                })
            }));
            posed.extend(weapon);
            posed
        } else {
            Vec::new()
        };
        rig.job = Some(Job {
            waist_drop: rig.rig.waist_drop(root, &driven),
            driven, capsules, ground: collide.then_some(pos.y), scale,
            iterations: if collide { 8 } else { 4 },
        });
    }

    rigs.par_iter_mut().batching_strategy(BatchingStrategy::fixed(1)).for_each(|mut rig| {
        let rig = &mut *rig;
        let Some(job) = rig.job.take() else { return };
        let env = Env {
            gravity: if rig.placed.is_some() { Vec3::ZERO } else { Vec3::NEG_Y * GRAVITY },
            wind, capsules: &job.capsules, body_count: rig.capsules.len(), bone_r: &rig.bone_r,
            ground: job.ground, scale: job.scale, iterations: job.iterations, min_fps: 100.0, max_substeps: 4,
        };
        if rig.state.step_with_drop(&rig.rig, &job.driven, &env, dt, job.waist_drop) {
            rig.blowups += 1;
            warn!("cloth: {}: blew up, reset to the driven pose ({})", rig.label, rig.blowups);
        }
    });

    for rig in &rigs {
        if !rig.state.live {
            continue;
        }
        let Ok((_, root_g)) = transforms.get(rig.root) else { continue };
        let root = root_g.affine();
        let inv_root = root.inverse();
        for &i in &rig.made {
            if let Ok((mut t, mut g)) = transforms.get_mut(rig.entities[i]) {
                let w = rig.state.world[i];
                let local = inv_root * w;
                if let Some(motion) = &rig.placed {
                    let pose = motion.draw_pose(i, local, root);
                    *t = Transform::from_matrix(Mat4::from(pose));
                    *g = GlobalTransform::from(root * pose);
                } else {
                    *t = Transform::from_matrix(Mat4::from(local));
                    *g = GlobalTransform::from(w);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
