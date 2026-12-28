//! Draws the `surface` state of code-mod models (rigs, mesh instances, vehicles): a look on top
//! of the file's own materials, what was wiped off it, and marks.
//!
//! The state is `nvf_play::surface`'s. Here a part with a look gets a second material beside its
//! own ([`material::SurfaceMaterial`]) which the render world takes instead ([`prefer_looks`]).
//! Its own stays on it untouched: whatever else changes that one (paint, lamps, a mod's effects)
//! goes on as before and the look follows, and when the look goes the part is as it was. While a
//! look's shader is still to be compiled the part goes on being drawn as it was ([`Waiting`]). A
//! model without a state is never visited, and until a mod makes one nothing here runs but
//! [`early`], which has a new model's shaders compiled before it is looked at.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

use bevy::asset::embedded_asset;
use bevy::camera::visibility::{NoFrustumCulling, VisibilityRange};
use bevy::ecs::system::SystemParam;
use bevy::light::NotShadowCaster;
use bevy::mesh::morph::MeshMorphWeights;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::pbr::{late_sweep_material_instances, MaterialExtractionSystems, MeshPipelineViewLayouts, RenderMaterialInstance, RenderMaterialInstances};
use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::render::renderer::RenderDevice;
use bevy::render::view::{ExtractedView, RenderVisibleEntities};
use bevy::render::{Extract, ExtractSchedule, Render, RenderApp, RenderSystems};
use nvf_assets::data::GameData;
use nvf_play::codemod_p2a::fnv_codemod::owned_handles::HandleToken;
use nvf_play::codemod_p2a::fnv_codemod::surface::{Mark, Material as Look, SpaceHit, SpaceRequest, SurfaceState, GRID};
use nvf_play::codemod_p2a::Phase2aBridge;
use nvf_play::space::to_bevy;
use nvf_play::surface::SurfaceBridge;

use crate::codemod_anim_ik::AnimIkRuntime;
use crate::codemod_gltf::{is_dynamic_lens_material, CodeModAssetBudget, GltfMaterialName};
use crate::codemod_gltf_pbr::{CodemodAssetCache, CodemodPbrMaterial, CodemodPbrUniform};
use crate::codemod_vehicles::CodemodVehiclesRenderState;
use crate::codemod_vfx::CodemodVfxState;
use crate::pipeline_gate::PipelineGate;
use crate::sun_visibility::{fullest_view_key, view_counts, StageCounts};
use crate::vehicle_paint::VehicleOwnerMod;

mod cut;
mod early;
mod marks;
mod material;
mod pictures;
pub(crate) mod rest;

use marks::{Art, MarkMaterial};
use material::{SurfaceExt, SurfaceMaterial, SurfaceUniform};
use pictures::{Got, Picture, Pictures};
use rest::{ModelRoot, RestFromMesh, Vertices};

/// How far from the asked point a surface may be: 10 cm in game units.
const REACH: f32 = 7.0;
/// How far a hit on a simple collision shape may lie from the skin it stands for: 2 m in game
/// units. A box round a body with legs and a neck stands well off most of it.
const BEHIND: f32 = 140.0;
/// A mark stands this far off its surface: 1.5 mm in game units.
const LIFT: f32 = 0.105;
/// Marks are not drawn past this: 25 m in game units, where a bullet hole is two pixels. A larger
/// one is drawn as far as it is that size, this many times its own.
const MARK_RANGE: f32 = 1750.0;
const MARK_RANGE_BY_SIZE: f32 = 580.0;
/// Marks drawn at once, the nearest objects' first.
const MARKS_DRAWN: usize = 400;
/// The longest a new model's parts wait unseen for their pictures, in seconds [design].
const HOLD: f32 = 1.0;
/// The longest a part keeps what it had while its new look's shader is compiled, in seconds
/// [design: 0.8 s observed 2026-12-24].
const COMPILING: f32 = 3.0;
/// The longest a new rig is kept back until all of it can be drawn, in seconds. It can be walked
/// into and shot meanwhile, so what is there by then is shown [design].
const WHOLE: f64 = 3.0;
/// The longest a change of a look's numbers takes to show, in seconds: a guest hears of one five
/// times a second.
const EASE: f32 = 0.2;

pub(crate) struct SurfaceDrawPlugin;

impl Plugin for SurfaceDrawPlugin {
    fn build(&self, app: &mut App) {
        embed(app);
        let room = Room::default();
        app.add_plugins((material::plugin, marks::plugin, early::plugin)).init_resource::<SurfaceDraw>().insert_resource(room.clone()).add_systems(
            Update,
            (sync, limit_marks)
                .chain()
                .run_if(|bridge: Option<Res<SurfaceBridge>>, draw: Res<SurfaceDraw>| !draw.objects.is_empty() || bridge.is_some_and(|b| b.active()))
                .after(crate::vehicle_paint::sync_vehicle_paint)
                .after(crate::vehicle_dents::sync_vehicle_dents)
                .after(crate::codemod_vehicles::drive_vehicles)
                .after(crate::codemod_vfx::drive_vfx)
                .after(nvf_play::PlaySet::Sync),
        );
        app.add_systems(Last, follow_shape);
        if app.get_sub_app_mut(RenderApp).is_none() {
            return;
        }
        app.init_resource::<FirstDraw>().add_systems(
            PostUpdate,
            (first_draw, tell_loading).chain().before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
        );
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else { return };
        render_app
            .insert_resource(room)
            .init_resource::<bevy::pbr::HeldModelParts>()
            .init_resource::<DrawGroups>()
            .add_systems(ExtractSchedule, extract_groups)
            .add_systems(Render, ready_groups.in_set(RenderSystems::Cleanup).run_if(|groups: Res<DrawGroups>| !groups.rigs.is_empty()))
            .add_systems(ExtractSchedule, prefer_looks.after(MaterialExtractionSystems).before(late_sweep_material_instances))
            .add_systems(Render, measure_room.run_if(|room: Res<Room>| room.get() == Room::ASKED).in_set(RenderSystems::PrepareResources));
    }
}

/// Here and not in `marks`: a path with `..` is kept as it is written, and nothing finds it.
fn embed(app: &mut App) {
    embedded_asset!(app, "surface_mark.wesl");
}

/// Whether the look material fits this graphics card. Its shader reads up to five pictures more
/// than a part's own; a card that cannot bind them all keeps every model's own look.
#[derive(Resource, Clone, Default)]
struct Room(Arc<AtomicU8>);

impl Room {
    const ASKED: u8 = 1;
    const FITS: u8 = 2;
    const TOO_SMALL: u8 = 3;

    fn get(&self) -> u8 {
        self.0.load(Ordering::Relaxed)
    }

    fn set(&self, to: u8) {
        self.0.store(to, Ordering::Relaxed);
    }
}

/// The look material's own bindings, outside binding arrays.
fn look_counts(device: &RenderDevice) -> StageCounts {
    StageCounts::of(&SurfaceMaterial::bind_group_layout_entries(device, true))
}

fn measure_room(room: Res<Room>, device: Res<RenderDevice>, layouts: Option<Res<MeshPipelineViewLayouts>>) {
    let Some(layouts) = layouts else { return };
    let limits = device.limits();
    // One uniform buffer more is the mesh's, where it is not a storage buffer.
    let need = view_counts(&layouts, fullest_view_key()).plus(look_counts(&device)).plus(StageCounts { uniforms: 1, ..default() });
    let fits = need.textures <= limits.max_sampled_textures_per_shader_stage
        && need.samplers <= limits.max_samplers_per_shader_stage
        && need.uniforms <= limits.max_uniform_buffers_per_shader_stage;
    let line = format!(
        "surface: a look needs {} textures, {} samplers and {} uniform buffers at most, this card binds {}, {} and {}",
        need.textures, need.samplers, need.uniforms, limits.max_sampled_textures_per_shader_stage, limits.max_samplers_per_shader_stage, limits.max_uniform_buffers_per_shader_stage
    );
    if fits {
        info!("{line}");
    } else {
        warn!("{line}: models keep their own look");
    }
    room.set(if fits { Room::FITS } else { Room::TOO_SMALL });
}

/// A part with a look carries both materials; the look is the one drawn, whichever of the two
/// was extracted last.
fn prefer_looks(mut instances: ResMut<RenderMaterialInstances>, looks: Extract<Query<(Entity, &ViewVisibility, &MeshMaterial3d<SurfaceMaterial>)>>) {
    let last_change_tick = instances.current_change_tick;
    for (entity, visible, material) in &looks {
        if visible.get() {
            instances.instances.insert(entity.into(), RenderMaterialInstance { asset_id: material.id().untyped(), last_change_tick });
        }
    }
}

/// The material a part has of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Own {
    Standard(AssetId<StandardMaterial>),
    Pbr(AssetId<CodemodPbrMaterial>),
}

struct Dressed {
    entity: Entity,
    own: Own,
    material: Handle<SurfaceMaterial>,
    /// The look as drawn, without what its pictures could not give, and its mask array's pictures.
    look: Look,
    slices: Vec<String>,
    ease: Option<Ease>,
}

/// A look's numbers on their way to new ones.
struct Ease {
    from: SurfaceUniform,
    to: SurfaceUniform,
    since: f32,
    over: f32,
}

/// A part whose new look needs another shader. Put on at once, the look would show as a flat shape
/// until that is compiled [observed 2026-12-24, a horse's blanket and bags for 0.7 s], and nothing
/// is compiled that is not drawn. So a twin of the part is drawn with it in the same place: what
/// the twin cannot draw yet, the part still does.
struct Waiting {
    entity: Entity,
    twin: Entity,
    material: Handle<SurfaceMaterial>,
    since: f32,
    /// The render frame then.
    frame: u32,
}

impl Waiting {
    /// Whether the twin's shaders are compiled, or have taken too long.
    fn over(&self, gate: &PipelineGate, now: f32) -> bool {
        let asked = gate.frames().wrapping_sub(self.frame) >= early::FRAMES && gate.pending_uploads() == 0;
        now - self.since >= COMPILING || (asked && gate.busy() == 0)
    }
}

/// On the twin of a [`Waiting`].
#[derive(Component)]
struct Twin;

/// A twin has its part's shape, whatever moves that.
fn follow_shape(mut twins: Query<(&ChildOf, &mut MeshMorphWeights), With<Twin>>, parts: Query<&MeshMorphWeights, Without<Twin>>) {
    for (of, mut shape) in &mut twins {
        if let Ok(part) = parts.get(of.parent()) {
            shape.clone_from(part);
        }
    }
}

/// A painted mark is drawn with all of its part's material, so it changes when that does.
struct Inked {
    part: Entity,
    own: Own,
    picture: Handle<Image>,
    /// How many painted pictures of the part go over it.
    later: usize,
    material: Handle<SurfaceMaterial>,
}

/// What a mark is drawn with, once it is there.
#[derive(Clone)]
enum Ink {
    Material(Handle<MarkMaterial>),
    /// The picture of a painted one.
    Paint(Handle<Image>),
}

struct Object {
    state: Arc<SurfaceState>,
    root: Option<Entity>,
    look_due: bool,
    /// Only numbers of the look changed: no picture and no material is due.
    values_due: bool,
    values_at: Option<f32>,
    marks_due: bool,
    dressed: Vec<Dressed>,
    waiting: Vec<Waiting>,
    wipe: Option<Handle<Image>>,
    marks: Vec<Entity>,
    /// Those of them that are painted.
    inked: Vec<Inked>,
    /// The meshes the marks were cut from: a dent swaps one.
    marked: Vec<(Entity, AssetId<Mesh>)>,
    /// Since when a model that just appeared waits for its look, and the parts not shown until
    /// then with what they had.
    held: Option<(f32, Vec<(Entity, Visibility)>)>,
}

impl Object {
    fn new(state: Arc<SurfaceState>) -> Self {
        Self { state, root: None, look_due: true, values_due: false, values_at: None, marks_due: true, dressed: Vec::new(), waiting: Vec::new(), wipe: None, marks: Vec::new(), inked: Vec::new(), marked: Vec::new(), held: None }
    }

    fn local_wipe(&self) -> bool {
        self.state.wipe.as_ref().is_some_and(|w| w.local.is_some())
    }
}

#[derive(Resource, Default)]
struct SurfaceDraw {
    objects: BTreeMap<HandleToken, Object>,
    pictures: Pictures,
    blank: Option<Handle<Image>>,
    /// By mod and pictures.
    sheets: BTreeMap<(String, Art), Handle<MarkMaterial>>,
    reloads: BTreeMap<String, u64>,
}

/// Where the drawn models are.
#[derive(SystemParam)]
struct Models<'w, 's> {
    rigs: Option<Res<'w, AnimIkRuntime>>,
    meshes: Option<Res<'w, CodemodVfxState>>,
    vehicles: Option<Res<'w, CodemodVehiclesRenderState>>,
    owners: Query<'w, 's, &'static VehicleOwnerMod>,
    children: Query<'w, 's, (Option<&'static Children>, Has<RestFromMesh>, Has<ModelRoot>)>,
    new: Query<'w, 's, (), Added<ModelRoot>>,
    names: Query<'w, 's, (Option<&'static Name>, Option<&'static ChildOf>)>,
}

impl Models<'_, '_> {
    /// The drawn model behind a handle, and its mod.
    fn find(&self, token: HandleToken) -> Option<(Entity, String)> {
        if let Some((key, rig)) = self.rigs.as_ref().and_then(|r| r.rigs.iter().find(|((_, t), _)| *t == token)) {
            return Some((rig.root, key.0.mod_id.to_string()));
        }
        if let Some((owner, root)) = self.meshes.as_ref().and_then(|m| m.mesh_by_token(token)) {
            return Some((root, owner.mod_id.to_string()));
        }
        let root = self.vehicles.as_ref()?.get_rendered(token)?.root;
        Some((root, self.owners.get(root).ok()?.0.clone()))
    }

    /// The named nodes from a model's root to one of its parts, outermost first.
    fn path(&self, root: Entity, part: Entity) -> Vec<String> {
        let mut out = Vec::new();
        let mut at = Some(part);
        while let Some((name, parent)) = at.and_then(|e| self.names.get(e).ok()) {
            out.extend(name.map(|n| n.as_str().to_owned()));
            at = parent.map(ChildOf::parent).filter(|_| at != Some(root));
        }
        out.reverse();
        out
    }

    /// Whether a part that can be taken off is off: its own gate hides it at morph weight one
    /// (`nvfHideAtOne`). A part that only waits for its look is not off.
    fn off(&self, part: Entity, stores: &Stores) -> bool {
        let Ok(MeshMorphWeights::Value { weights }) = stores.morphs.get(part) else { return false };
        let gate = self.names.get(part).ok().and_then(|(_, parent)| parent).map(ChildOf::parent);
        crate::codemod_gltf::morph_visibility(weights) == Visibility::Hidden
            && gate.is_some_and(|gate| stores.shown.get(gate).is_ok_and(|v| *v == Visibility::Hidden))
    }

    /// The parts of a model, not those of another model on it.
    fn parts(&self, root: Entity) -> Vec<Entity> {
        let (mut open, mut out) = (vec![root], Vec::new());
        while let Some(entity) = open.pop() {
            let Ok((children, part, model)) = self.children.get(entity) else { continue };
            if model && entity != root {
                continue;
            }
            if part {
                out.push(entity);
            }
            open.extend(children.into_iter().flatten());
        }
        out
    }
}

type PartData = (
    &'static RestFromMesh,
    &'static Mesh3d,
    Option<&'static GltfMaterialName>,
    Option<&'static mut MeshMaterial3d<StandardMaterial>>,
    Option<&'static mut MeshMaterial3d<CodemodPbrMaterial>>,
    Option<&'static SkinnedMesh>,
);

fn own_of(standard: Option<&MeshMaterial3d<StandardMaterial>>, pbr: Option<&MeshMaterial3d<CodemodPbrMaterial>>) -> Option<Own> {
    pbr.map(|h| Own::Pbr(h.id())).or_else(|| standard.map(|h| Own::Standard(h.id())))
}

#[derive(SystemParam)]
struct Stores<'w, 's> {
    standard: ResMut<'w, Assets<StandardMaterial>>,
    pbr: ResMut<'w, Assets<CodemodPbrMaterial>>,
    looks: ResMut<'w, Assets<SurfaceMaterial>>,
    marks: ResMut<'w, Assets<MarkMaterial>>,
    meshes: ResMut<'w, Assets<Mesh>>,
    images: ResMut<'w, Assets<Image>>,
    binds: Res<'w, Assets<SkinnedMeshInverseBindposes>>,
    parts: Query<'w, 's, PartData>,
    far: Query<'w, 's, &'static crate::codemod_gltf::far::Part>,
    places: Query<'w, 's, &'static GlobalTransform>,
    transforms: Query<'w, 's, &'static Transform>,
    shown: Query<'w, 's, &'static Visibility>,
    morphs: Query<'w, 's, &'static MeshMorphWeights>,
    standard_events: MessageReader<'w, 's, AssetEvent<StandardMaterial>>,
    pbr_events: MessageReader<'w, 's, AssetEvent<CodemodPbrMaterial>>,
}

impl Stores<'_, '_> {
    /// The parts' own materials that something else changed since last frame.
    fn touched(&mut self) -> HashSet<Own> {
        let standard = self.standard_events.read().filter_map(|e| if let AssetEvent::Modified { id } = e { Some(Own::Standard(*id)) } else { None });
        let pbr = self.pbr_events.read().filter_map(|e| if let AssetEvent::Modified { id } = e { Some(Own::Pbr(*id)) } else { None });
        standard.chain(pbr).collect()
    }

    fn own(&self, entity: Entity) -> Option<Own> {
        let (_, _, _, standard, pbr, _) = self.parts.get(entity).ok()?;
        own_of(standard, pbr)
    }

    /// What a look is laid over.
    fn under(&self, own: Own) -> Option<(StandardMaterial, CodemodPbrUniform, Option<Handle<Image>>)> {
        Some(match own {
            Own::Standard(id) => (self.standard.get(id)?.clone(), CodemodPbrUniform::default(), None),
            Own::Pbr(id) => {
                let m = self.pbr.get(id)?;
                (m.base.clone(), m.extension.params, m.extension.paint_kw.clone())
            }
        })
    }

    /// Give a part its own material back.
    fn undress(&mut self, commands: &mut Commands, entity: Entity) {
        commands.entity(entity).try_remove::<MeshMaterial3d<SurfaceMaterial>>();
        // The render world forgot it: tell it again.
        if let Ok((_, _, _, standard, pbr, _)) = self.parts.get_mut(entity) {
            if let Some(mut m) = standard {
                m.set_changed();
            }
            if let Some(mut m) = pbr {
                m.set_changed();
            }
        }
    }
}

/// The pictures of one look, once all are there.
#[derive(Default)]
struct LookPictures {
    base: Option<Handle<Image>>,
    color_map: Option<Handle<Image>>,
    masks: Option<Handle<Image>>,
    /// The mask array's pictures, slice by slice.
    slices: Vec<String>,
    tiles: Option<Handle<Image>>,
    tile_normals: Option<Handle<Image>>,
}

/// The pictures of one mod, as a frame asks for them.
struct Shelf<'a> {
    pictures: &'a mut Pictures,
    owner: &'a str,
    files: &'a Phase2aBridge,
    game: Option<&'a GameData>,
    limits: &'a CodeModAssetBudget,
    now: f32,
}

impl Shelf<'_> {
    fn get(&mut self, what: Picture) -> Got {
        self.pictures.get(&(self.owner.to_owned(), what), self.files, self.game, self.limits, self.now)
    }
}

/// Fetches a look's pictures. `None` while one is on its way. A picture that cannot be had takes
/// what needs it out of `look`: its masks all the layers, the others only themselves. `cutoff` is
/// the part's, when its alpha cuts it out.
fn fetch(look: &mut Look, cutoff: Option<u8>, shelf: &mut Shelf) -> Option<LookPictures> {
    let mut out = LookPictures::default();
    let mut waiting = false;
    let slots = material::mask_slots(look).map(|slots| slots.into_iter().map(|(path, _)| path.to_owned()).collect::<Vec<_>>());
    out.slices = slots.as_ref().filter(|s| !s.is_empty()).map_or_else(Vec::new, |paths| shelf.pictures.mask_set(shelf.owner, paths));
    let mut ask = |what: Picture| match shelf.get(what) {
        Got::Ready(image) => Ok(Some(image)),
        Got::Waiting => {
            waiting = true;
            Ok(None)
        }
        Got::Failed => Err(()),
    };
    if let Some(path) = look.base_map.clone() {
        match ask(Picture::Base { path, cutoff }) {
            Ok(image) => out.base = image,
            Err(()) => look.base_map = None,
        }
    }
    if let Some(path) = look.color_map.clone() {
        match ask(Picture::Color(path)) {
            Ok(image) => out.color_map = image,
            Err(()) => look.color_map = None,
        }
    }
    match slots {
        Some(paths) if paths.is_empty() => {}
        Some(_) => match ask(Picture::Masks(out.slices.clone())) {
            Ok(image) => out.masks = image,
            Err(()) => look.layers.clear(),
        },
        None => {
            warn_once!("surface: a look's mask pictures on two texture layouts need more than {} slots: drawn without layers", material::SLOTS);
            look.layers.clear();
        }
    }
    let tiles: Vec<_> = look.layers.iter().filter_map(|l| l.tile.clone()).collect();
    if !tiles.is_empty() {
        let colors = ask(Picture::Tiles(tiles.iter().map(|t| (t.color.clone(), t.roughness.clone())).collect()));
        let normals = if tiles.iter().any(|t| t.normal.is_some()) { ask(Picture::TileNormals(tiles.iter().map(|t| t.normal.clone()).collect())) } else { Ok(None) };
        match (colors, normals) {
            (Ok(colors), Ok(normals)) => (out.tiles, out.tile_normals) = (colors, normals),
            _ => look.layers.iter_mut().for_each(|l| l.tile = None),
        }
    }
    (!waiting).then_some(out)
}

/// What a frame's work needs besides the models.
#[derive(SystemParam)]
struct Frame<'w> {
    bridge: Res<'w, SurfaceBridge>,
    files: Option<Res<'w, Phase2aBridge>>,
    game: Option<Res<'w, GameData>>,
    cache: Option<Res<'w, CodemodAssetCache>>,
    room: Res<'w, Room>,
    time: Res<'w, Time<Real>>,
    gate: Option<Res<'w, PipelineGate>>,
}

fn sync(
    frame: Frame,
    mut draw: ResMut<SurfaceDraw>,
    mut commands: Commands,
    models: Models,
    mut stores: Stores,
) {
    let draw = &mut *draw;
    let Frame { bridge, files: Some(files), game, cache: Some(cache), room, time, gate } = frame else { return };
    let now = time.elapsed_secs();
    if room.get() == 0 {
        room.set(Room::ASKED);
    }
    for change in bridge.take_changes() {
        let state = if change.dirty.gone { None } else { bridge.state(change.token) };
        let Some(state) = state else {
            if let Some(object) = draw.objects.remove(&change.token) {
                clear(&mut commands, &mut stores, object);
            }
            continue;
        };
        let object = draw.objects.entry(change.token).or_insert_with(|| Object::new(state.clone()));
        let was_local = object.local_wipe();
        object.state = state;
        object.look_due |= change.dirty.look;
        object.values_due |= change.dirty.strengths;
        object.marks_due |= change.dirty.marks;
        if change.dirty.wipe.is_some() {
            if was_local && object.local_wipe() && object.wipe.is_some() {
                if let (Some(image), Some(local)) = (&object.wipe, object.state.wipe.as_ref().and_then(|w| w.local.as_ref())) {
                    if let Err(e) = stores.images.insert(image.id(), pictures::grid(GRID as u32, local.bytes().to_vec())) {
                        warn!("surface: a wipe grid was not updated: {e}");
                    }
                }
            } else if was_local || object.local_wipe() {
                object.look_due = true;
            } else {
                object.values_due = true;
            }
        }
    }
    for request in bridge.take_space_requests() {
        let state = bridge.state(request.token);
        let hit = match models.find(request.token) {
            Some((root, _)) => place(&request, root, state.as_deref(), &models, &stores),
            None => Err("its model is not there".to_owned()),
        };
        bridge.answer_space(request.id, hit);
    }
    let touched = if draw.objects.is_empty() { HashSet::new() } else { stores.touched() };
    draw.pictures.advance(&mut stores.images, &cache.limits, now);
    let blank = draw.blank.get_or_insert_with(|| stores.images.add(pictures::blank())).clone();
    if room.get() != Room::FITS {
        return;
    }

    let mut marked = false;
    let mut sheets_used = BTreeSet::new();
    let mut reloaded = BTreeSet::new();
    for (&token, object) in &mut draw.objects {
        let found = models.find(token);
        let root = found.as_ref().map(|f| f.0);
        if object.root != root {
            // The old model went with all that was on it.
            *object = Object { root, ..Object::new(object.state.clone()) };
            object.held = root.filter(|&r| models.new.contains(r)).map(|_| (now, Vec::new()));
        }
        let Some((root, owner)) = found else { continue };
        let reloads = cache.reloads_of(&owner);
        if draw.reloads.insert(owner.clone(), reloads).is_some_and(|was| was != reloads) {
            draw.pictures.forget(&owner);
            draw.sheets.retain(|(of, _), _| *of != owner);
            reloaded.insert(owner.clone());
        }
        if reloaded.contains(&owner) {
            (object.look_due, object.marks_due) = (true, true);
        }
        let mut shelf = Shelf { pictures: &mut draw.pictures, owner: &owner, files: &files, game: game.as_deref(), limits: &cache.limits, now };

        // The pictures in use count as used, so they stay.
        object.look_due |= object.dressed.iter().any(|d| touched.contains(&d.own) || stores.own(d.entity) != Some(d.own));
        let mut repaint = object.look_due || object.inked.iter().any(|i| touched.contains(&i.own) || stores.own(i.part) != Some(i.own));
        if object.look_due {
            object.look_due = !dress(object, models.parts(root), &blank, &mut shelf, gate.as_deref(), &mut commands, &mut stores);
            object.values_due = false;
        } else {
            for part in &object.dressed {
                let Ok((_, _, Some(name), _, _, _)) = stores.parts.get(part.entity) else { continue };
                let Some(look) = object.state.materials.get(&name.0) else { continue };
                let cutoff = stores.looks.get(&part.material).and_then(|m| cut(&m.base));
                fetch(&mut look.clone(), cutoff, &mut shelf);
            }
        }
        if !object.look_due {
            repaint |= values(object, now, time.delta_secs(), &mut stores);
        }
        hold(object, now, &mut commands, &models, &stores);

        object.marks_due |= object.marked.iter().any(|(e, mesh)| stores.parts.get(*e).is_ok_and(|p| {
            crate::codemod_gltf::far::source(p.1, stores.far.get(*e).ok()).id() != *mesh
        }));
        let arts: BTreeSet<Art> = object.state.marks.iter().map(Art::from).collect();
        let mut ready = BTreeMap::new();
        let mut waiting = false;
        for art in arts {
            // A mark goes without a relief or roughness that cannot be had, not without its sheet.
            let more = [art.relief.clone().map(Picture::Relief), art.orm.clone().map(Picture::Orm)].map(|p| p.map(|p| shelf.get(p)));
            let sheet = shelf.get(art.cut.clone().map_or_else(|| Picture::Color(art.sheet.clone()), Picture::Cut));
            if sheet == Got::Waiting || more.contains(&Some(Got::Waiting)) {
                waiting = true;
                continue;
            }
            let Got::Ready(sheet) = sheet else { continue };
            if art.painted {
                ready.insert(art, Ink::Paint(sheet));
                continue;
            }
            let [relief, orm] = more.map(|p| if let Some(Got::Ready(image)) = p { Some(image) } else { None });
            let key = (owner.clone(), art.clone());
            let material = draw.sheets.entry(key.clone()).or_insert_with(|| stores.marks.add(marks::material(sheet, relief, orm)));
            ready.insert(art, Ink::Material(material.clone()));
            sheets_used.insert(key);
        }
        // One object a frame: a patch reads the whole model.
        if object.marks_due && !waiting && !marked {
            marked = true;
            object.marks_due = !mark(object, root, &ready, &blank, &mut commands, &models, &mut stores);
        } else if repaint {
            let mut inked = std::mem::take(&mut object.inked);
            for ink in &mut inked {
                let Some((own, material)) = ink_on(ink.part, &ink.picture, ink.later, &object.dressed, &blank, &stores) else { continue };
                ink.own = own;
                if let Err(e) = stores.looks.insert(ink.material.id(), material) {
                    warn!("surface: a painted mark was not updated: {e}");
                }
            }
            object.inked = inked;
        }
    }
    draw.sheets.retain(|key, _| sheets_used.contains(key));
}

/// Bring changed numbers of a look to its materials, evenly over the time since they last
/// changed, at most [`EASE`]: one set each frame shows at once, one heard of now and then moves.
/// Whether any was brought.
fn values(object: &mut Object, now: f32, frame: f32, stores: &mut Stores) -> bool {
    let mut moved = false;
    if std::mem::take(&mut object.values_due) {
        let over = object.values_at.replace(now).map_or(EASE, |last| (now - last).clamp(0.0, EASE));
        let state = object.state.clone();
        for part in &mut object.dressed {
            let Ok((rest, _, Some(name), _, _, _)) = stores.parts.get(part.entity) else { continue };
            let (Some(new), Some(drawn)) = (state.materials.get(&name.0), stores.looks.get(&part.material)) else { continue };
            for (layer, new) in part.look.layers.iter_mut().zip(&new.layers) {
                (layer.strength, layer.cutoff, layer.color, layer.roughness) = (new.strength, new.cutoff, new.color, new.roughness);
            }
            let to = material::pack(&part.look, rest.0, state.wipe.as_ref(), &part.slices);
            let from = drawn.extension.look;
            part.ease = (from != to).then_some(Ease { from, to, since: now, over });
        }
    }
    for part in &mut object.dressed {
        let Some(ease) = &part.ease else { continue };
        let t = if ease.over > 0.0 { ((now - ease.since + frame) / ease.over).min(1.0) } else { 1.0 };
        if let Some(mut material) = stores.looks.get_mut(&part.material) {
            material.extension.look = material::between(&ease.from, &ease.to, t);
            moved = true;
        }
        if t >= 1.0 {
            part.ease = None;
        }
    }
    moved
}

/// The material a painted mark has on a part: the part's look, or what it has of its own.
fn ink_on(part: Entity, picture: &Handle<Image>, later: usize, dressed: &[Dressed], blank: &Handle<Image>, stores: &Stores) -> Option<(Own, SurfaceMaterial)> {
    let own = stores.own(part)?;
    let look = dressed.iter().find(|d| d.entity == part).and_then(|d| Some((stores.looks.get(&d.material)?.clone(), d.look.base_map.is_some())));
    let (under, worn) = match look {
        Some(look) => look,
        None => {
            let (base, params, paint_kw) = stores.under(own)?;
            let look = material::pack(&Look::default(), stores.parts.get(part).ok()?.0 .0, None, &[]);
            (SurfaceMaterial { base, extension: SurfaceExt { params, paint_kw, look, masks: Some(blank.clone()), ..default() } }, false)
        }
    };
    Some((own, material::ink(under, picture.clone(), worn, later)))
}

/// The alpha a material is cut out at.
fn cut(material: &StandardMaterial) -> Option<u8> {
    if let AlphaMode::Mask(at) = material.alpha_mode { Some((at.clamp(0.0, 1.0) * 255.0).round() as u8) } else { None }
}

/// Keep the parts of a model that just appeared unseen until their look is on: the file's own
/// would show for the moment its pictures take.
fn hold(object: &mut Object, now: f32, commands: &mut Commands, models: &Models, stores: &Stores) {
    let Some((since, mut hidden)) = object.held.take() else { return };
    if object.look_due && now - since < HOLD {
        for entity in object.root.map_or_else(Vec::new, |root| models.parts(root)) {
            let looked = stores.parts.get(entity).is_ok_and(|p| p.2.is_some_and(|name| object.state.materials.contains_key(&name.0)));
            let Some(&own) = stores.shown.get(entity).ok().filter(|v| looked && **v != Visibility::Hidden) else { continue };
            commands.entity(entity).try_insert(Visibility::Hidden);
            hidden.push((entity, own));
        }
        object.held = Some((since, hidden));
    } else {
        show(commands, hidden);
    }
}

fn show(commands: &mut Commands, hidden: Vec<(Entity, Visibility)>) {
    for (entity, own) in hidden {
        commands.entity(entity).try_insert(own);
    }
}

/// Take everything off a model that is still there.
fn clear(commands: &mut Commands, stores: &mut Stores, object: Object) {
    show(commands, object.held.map(|h| h.1).unwrap_or_default());
    for part in object.dressed {
        stores.undress(commands, part.entity);
    }
    for waiting in object.waiting {
        commands.entity(waiting.twin).try_despawn();
    }
    for entity in object.marks {
        commands.entity(entity).try_despawn();
    }
}

/// Whether one look cannot be drawn with the other's pipeline.
fn other_shader(a: &SurfaceMaterial, b: &SurfaceMaterial) -> bool {
    a.base.alpha_mode != b.base.alpha_mode || a.bind_group_data() != b.bind_group_data()
}

/// Wait for the shader of a part's new look, with `had` what waits for it already. `None` when it
/// can be put on.
fn wait(had: Option<Waiting>, entity: Entity, material: &SurfaceMaterial, gate: &PipelineGate, now: f32, commands: &mut Commands, stores: &mut Stores) -> Option<Waiting> {
    if let Some(had) = had {
        let same = stores.looks.get(&had.material).is_some_and(|drawn| !other_shader(drawn, material));
        if same && !had.over(gate, now) {
            return Some(had);
        }
        commands.entity(had.twin).try_despawn();
        if same {
            debug!("surface: a part kept what it had for {:.0} ms, until its new look's shader was there", (now - had.since) * 1000.0);
            return None;
        }
    }
    let (_, mesh, _, _, _, skin) = stores.parts.get(entity).ok()?;
    let (mesh, skin) = (mesh.clone(), skin.cloned());
    let material = stores.looks.add(material.clone());
    let mut twin = commands.spawn((Twin, mesh, MeshMaterial3d(material.clone()), Transform::IDENTITY, Visibility::Inherited, NoFrustumCulling, ChildOf(entity)));
    if let Some(skin) = skin {
        twin.insert(skin);
    }
    if let Ok(shape) = stores.morphs.get(entity) {
        twin.insert(shape.clone());
    }
    Some(Waiting { entity, twin: twin.id(), material, since: now, frame: gate.frames() })
}

/// Put the state's looks on the model's parts. False while something is still on its way.
fn dress(object: &mut Object, parts: Vec<Entity>, blank: &Handle<Image>, shelf: &mut Shelf, gate: Option<&PipelineGate>, commands: &mut Commands, stores: &mut Stores) -> bool {
    let mut done = !parts.is_empty();
    let state = object.state.clone();
    let grid = state.wipe.as_ref();
    object.wipe = grid.and_then(|w| w.local.as_ref()).map(|local| {
        let image = pictures::grid(GRID as u32, local.bytes().to_vec());
        match &object.wipe {
            Some(had) if stores.images.contains(had.id()) => {
                if let Err(e) = stores.images.insert(had.id(), image) {
                    warn!("surface: a wipe grid was not updated: {e}");
                }
                had.clone()
            }
            _ => stores.images.add(image),
        }
    });
    let mut before = std::mem::take(&mut object.dressed);
    let mut waited = std::mem::take(&mut object.waiting);
    for entity in parts {
        let Ok((rest, _, Some(name), _, _, _)) = stores.parts.get(entity) else { continue };
        let Some(look) = state.materials.get(&name.0).filter(|_| !is_dynamic_lens_material(Some(&name.0))) else { continue };
        let rest = rest.0;
        let had = before.iter().position(|d| d.entity == entity).map(|i| before.swap_remove(i));
        let mut look = look.clone();
        let under = stores.own(entity).and_then(|own| Some((own, stores.under(own)?)));
        let made = under.and_then(|under| {
            let pictures = fetch(&mut look, cut(&under.1 .0), shelf)?;
            Some((under, pictures))
        });
        let Some(((own, (mut base, params, paint_kw)), pictures)) = made else {
            done = false;
            object.dressed.extend(had);
            continue;
        };
        let wiped = look.layers.iter().any(|l| l.wipe.is_some());
        if pictures.base.is_some() {
            base.base_color_texture = pictures.base;
        }
        let material = SurfaceMaterial {
            base,
            extension: SurfaceExt {
                params,
                paint_kw,
                look: material::pack(&look, rest, grid, &pictures.slices),
                masks: Some(pictures.masks.unwrap_or_else(|| blank.clone())),
                color_map: pictures.color_map,
                wipe: object.wipe.clone().filter(|_| wiped),
                tiles: pictures.tiles,
                tile_normals: pictures.tile_normals,
            },
        };
        let other = had.as_ref().is_none_or(|had| stores.looks.get(&had.material).is_some_and(|old| other_shader(old, &material)));
        // Not a model that is still unseen, nor what would be seen twice through itself.
        let solid = matches!(material.base.alpha_mode, AlphaMode::Opaque | AlphaMode::Mask(_));
        if let Some(gate) = gate.filter(|_| other && solid && object.held.is_none()) {
            let on = waited.iter().position(|w| w.entity == entity).map(|i| waited.swap_remove(i));
            if let Some(waiting) = wait(on, entity, &material, gate, shelf.now, commands, stores) {
                object.waiting.push(waiting);
                object.dressed.extend(had);
                done = false;
                continue;
            }
        }
        let handle = match had {
            Some(had) => {
                // The same handle, so nothing else tells that it needs another pipeline.
                if stores.looks.get(&had.material).is_some_and(|old| other_shader(old, &material)) {
                    commands.entity(entity).try_insert(early::AskEarly::default());
                }
                if let Err(e) = stores.looks.insert(had.material.id(), material) {
                    warn!("surface: a look was not updated: {e}");
                }
                had.material
            }
            None => {
                let handle = stores.looks.add(material);
                commands.entity(entity).try_insert(MeshMaterial3d(handle.clone()));
                handle
            }
        };
        object.dressed.push(Dressed { entity, own, material: handle, look, slices: pictures.slices, ease: None });
    }
    for part in before {
        stores.undress(commands, part.entity);
    }
    for waiting in waited {
        commands.entity(waiting.twin).try_despawn();
    }
    done
}

/// A part as marks need it: its mesh, the way to rest space and its named nodes.
type Marked = (Entity, Handle<Mesh>, Mat4, Vec<String>);

/// Where a mark belongs: the part whose surface is nearest to it, among those on the node it names
/// where the model has such a node.
fn nearest_part(mark: &Mark, parts: &[Marked], places: &[Vec<Vec3>], meshes: &Assets<Mesh>) -> Option<usize> {
    let on = mark.parts.last().filter(|name| parts.iter().any(|p| p.3.contains(name)));
    let (at, normal) = (Vec3::from(mark.at), Vec3::from(mark.normal));
    let mut best: Option<(f32, usize)> = None;
    for (i, ((_, mesh, _, path), places)) in parts.iter().zip(places).enumerate() {
        if on.is_some_and(|name| !path.contains(name)) {
            continue;
        }
        let Some(mesh) = meshes.get(mesh) else { continue };
        let Some(hit) = rest::nearest(places, rest::triangles(mesh, places.len()), at, Some(normal), mark.size) else { continue };
        if best.is_none_or(|(d, _)| hit.distance < d) {
            best = Some((hit.distance, i));
        }
    }
    best.map(|(_, i)| i)
}

/// Draw the state's marks anew. False when the model is not whole yet.
fn mark(object: &mut Object, root: Entity, inks: &BTreeMap<Art, Ink>, blank: &Handle<Image>, commands: &mut Commands, models: &Models, stores: &mut Stores) -> bool {
    for entity in object.marks.drain(..) {
        commands.entity(entity).try_despawn();
    }
    object.marked.clear();
    object.inked.clear();
    if object.state.marks.is_empty() {
        return true;
    }
    let parts: Vec<_> = models.parts(root).into_iter().filter_map(|e| {
        let p = stores.parts.get(e).ok()?;
        let source = crate::codemod_gltf::far::source(p.1, stores.far.get(e).ok());
        Some((e, source.clone(), p.0 .0, models.path(root, e)))
    }).collect();
    if parts.is_empty() || parts.iter().any(|(_, mesh, _, _)| !stores.meshes.contains(mesh.id())) {
        return false;
    }
    let places: Vec<Vec<Vec3>> = parts
        .iter()
        .map(|(_, mesh, rest, _)| stores.meshes.get(mesh).and_then(Vertices::of).map_or_else(Vec::new, |v| v.at.iter().map(|p| rest.transform_point3(Vec3::from(*p))).collect()))
        .collect();
    let mut groups: BTreeMap<(usize, Art), Vec<&Mark>> = BTreeMap::new();
    for mark in &object.state.marks {
        if let Some(part) = nearest_part(mark, &parts, &places, &stores.meshes) {
            groups.entry((part, Art::from(mark))).or_default().push(mark);
        }
    }
    let scale = root_scale(root, stores);
    let painted: Vec<(usize, u32)> = groups.iter().filter(|((_, art), _)| art.painted).map(|((part, _), marks)| (*part, marks[0].id)).collect();
    for ((part, art), marks) in groups {
        // Painted pictures lie over each other in the order they came.
        let later = painted.iter().filter(|(on, id)| *on == part && *id > marks[0].id).count();
        let (entity, mesh, rest, _) = &parts[part];
        object.marked.push((*entity, mesh.id()));
        let Some(ink) = inks.get(&art) else { continue };
        let range = MARK_RANGE.max(marks.iter().map(|m| m.size).fold(0.0, f32::max) * scale * MARK_RANGE_BY_SIZE);
        let Some(patch) = stores.meshes.get(mesh).and_then(|m| marks::patch(m, *rest, &art, marks.into_iter(), LIFT / scale)) else { continue };
        let mut spawned = commands.spawn((
            Mesh3d(stores.meshes.add(patch)),
            Transform::IDENTITY,
            Visibility::Inherited,
            VisibilityRange::abrupt(0.0, range),
            NotShadowCaster,
            ChildOf(*entity),
        ));
        match ink {
            Ink::Material(material) => {
                spawned.insert(MeshMaterial3d(material.clone()));
            }
            Ink::Paint(picture) => {
                if let Some((own, material)) = ink_on(*entity, picture, later, &object.dressed, blank, stores) {
                    let material = stores.looks.add(material);
                    spawned.insert(MeshMaterial3d(material.clone()));
                    object.inked.push(Inked { part: *entity, own, picture: picture.clone(), later, material });
                }
            }
        }
        if let Ok((_, _, _, _, _, Some(skin))) = stores.parts.get(*entity) {
            // The patch's box at rest says nothing of where its bones take it.
            spawned.insert((skin.clone(), NoFrustumCulling));
        }
        object.marks.push(spawned.id());
    }
    true
}

fn root_scale(root: Entity, stores: &Stores) -> f32 {
    stores.transforms.get(root).map_or(1.0, |t| t.scale.x.abs()).max(1e-6)
}

/// Where a point in the world lies on the model at rest, or why nowhere. A point off the skin
/// that has a normal is one on a collision shape: what counts is the skin on the line through
/// it, behind the shape first, then in front of it.
fn place(request: &SpaceRequest, root: Entity, state: Option<&SurfaceState>, models: &Models, stores: &Stores) -> Result<SpaceHit, String> {
    let parts = models.parts(root);
    // The grid spans what can be wiped: reins that reach out would leave it coarse on a body.
    let wiped = |entity: &Entity| {
        let name = stores.parts.get(*entity).ok()?.2?;
        state?.materials.get(&name.0)?.layers.iter().any(|l| l.wipe.is_some()).then_some(())
    };
    let chosen: Vec<Entity> = parts.iter().copied().filter(|e| wiped(e).is_some()).collect();
    let boxed = if chosen.is_empty() { &parts } else { &chosen };
    let bounds = rest::bounds(boxed.iter().filter_map(|&e| {
        let part = stores.parts.get(e).ok()?;
        let source = crate::codemod_gltf::far::source(part.1, stores.far.get(e).ok());
        Some((stores.meshes.get(source)?, part.0 .0))
    }))
    .ok_or("its model has no surface")?;
    let mut out = SpaceHit { at: [0.0; 3], normal: [0.0, 1.0, 0.0], per_unit: 1.0 / root_scale(root, stores), bounds, parts: Vec::new() };
    let Some(at) = request.at else { return Ok(out) };
    let (at, normal) = (to_bevy(at), request.normal.map(to_bevy));
    let mut drawn = Vec::new();
    for entity in parts {
        // A saddle that is off must not take the hit on the hide under it.
        if models.off(entity, stores) {
            continue;
        }
        let Ok((rest, mesh, _, _, _, skin)) = stores.parts.get(entity) else { continue };
        let source = crate::codemod_gltf::far::source(mesh, stores.far.get(entity).ok());
        let (Some(mesh), Ok(place)) = (stores.meshes.get(source), stores.places.get(entity)) else { continue };
        let Some(vertices) = Vertices::of(mesh) else { continue };
        let skin = skin.and_then(|s| Some((s, stores.binds.get(&s.inverse_bindposes)?)));
        let posed = rest::posed(&vertices, place, skin, &stores.places);
        drawn.push((entity, rest.0, mesh, vertices, posed));
    }
    // The best of all parts, each looked at no farther than the best so far.
    let search = |reach: f32, look: &PartLook<'_>| {
        let mut best: Option<(usize, rest::Nearest)> = None;
        for (i, (_, _, mesh, _, posed)) in drawn.iter().enumerate() {
            if let Some(hit) = look(posed, mesh, best.map_or(reach, |(_, b)| b.distance)) {
                best = Some((i, hit));
            }
        }
        best
    };
    let near = |normal: Option<Vec3>, reach: f32| search(reach, &move |posed, mesh, reach| rest::nearest(posed, rest::triangles(mesh, posed.len()), at, normal, reach));
    let along = |normal: Vec3, way: f32| search(BEHIND, &move |posed, mesh, reach| rest::along(posed, rest::triangles(mesh, posed.len()), at, normal, way, reach));
    let line = normal.and_then(Vec3::try_normalize);
    let found = near(normal, REACH).or_else(|| line.and_then(|n| along(n, -1.0).or_else(|| along(n, 1.0))));
    let Some((part, hit)) = found else {
        let off = near(None, f32::INFINITY).map_or_else(|| "nothing of it is drawn".to_owned(), |(_, hit)| format!("the nearest surface is {:.0} units off", hit.distance));
        let line = if line.is_some() { format!(", and none faces the point within {BEHIND:.0} units along its normal") } else { String::new() };
        return Err(format!("no place for it on the model: {off}{line}"));
    };
    let (entity, rest, _, vertices, _) = &drawn[part];
    let corners = hit.triangle.map(|i| rest.transform_point3(Vec3::from(vertices.at[i])));
    out.at = (corners[0] * hit.weights.x + corners[1] * hit.weights.y + corners[2] * hit.weights.z).to_array();
    out.normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]).normalize_or(Vec3::Y).to_array();
    out.parts = models.path(root, *entity);
    Ok(out)
}

/// How a search looks at one part: its posed vertices, its mesh and how far it may look.
type PartLook<'a> = dyn Fn(&[Vec3], &Mesh, f32) -> Option<rest::Nearest> + 'a;

/// Keeps the marks in view under [`MARKS_DRAWN`]: the farthest objects show none.
fn limit_marks(draw: Res<SurfaceDraw>, cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>, places: Query<&GlobalTransform>, mut shown: Query<&mut Visibility>) {
    let marked = || draw.objects.values().filter(|o| !o.marks.is_empty());
    let over = marked().map(|o| o.state.marks.len()).sum::<usize>() > MARKS_DRAWN;
    let Some((_, eye)) = cameras.iter().find(|(c, _)| c.is_active).filter(|_| over) else { return };
    let mut near: Vec<_> = marked().map(|o| (o.root.and_then(|r| places.get(r).ok()).map_or(f32::MAX, |p| p.translation().distance_squared(eye.translation())), o)).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut drawn = 0;
    for (_, object) in near {
        drawn += object.state.marks.len();
        let want = if drawn <= MARKS_DRAWN { Visibility::Inherited } else { Visibility::Hidden };
        for &entity in &object.marks {
            if let Ok(mut v) = shown.get_mut(entity) {
                v.set_if_neq(want);
            }
        }
    }
}

// [design] Keep specialization, uploads, simulation and the loading gate independent
// of presentation. Only new rig roots participate, once per entity generation.
#[derive(Resource, Default)]
struct FirstDraw {
    pending: BTreeMap<Entity, Arrival>,
}

struct Arrival {
    since: f64,
    ready: Arc<std::sync::atomic::AtomicBool>,
    parts: Vec<Entity>,
    dressing: bool,
}

impl Arrival {
    fn new(now: f64) -> Self {
        Self { since: now, ready: default(), parts: Vec::new(), dressing: false }
    }

    fn release(&self, now: f64, dressing: bool) -> bool {
        now - self.since >= WHOLE || (!dressing && self.ready.load(Ordering::Acquire))
    }
}

fn first_draw(
    mut first: ResMut<FirstDraw>,
    time: Res<Time<Real>>,
    models: Models,
    draw: Res<SurfaceDraw>,
    room: Res<Room>,
) {
    if first.pending.is_empty() && models.new.is_empty() {
        return;
    }
    let Some(rigs) = models.rigs.as_deref() else {
        first.pending.clear();
        return;
    };
    let now = time.elapsed_secs_f64();
    let mut next = BTreeMap::new();
    for ((_, token), rig) in &rigs.rigs {
        let root = rig.root;
        let mut arrival = match first.pending.remove(&root) {
            Some(old) => old,
            None if models.new.contains(root) => Arrival::new(now),
            None => continue,
        };
        let object = draw.objects.get(token);
        let dressing = room.get() != Room::TOO_SMALL && object.is_some_and(|o| o.root != Some(root) || o.look_due || o.marks_due);
        let mut parts = models.parts(root);
        if let Some(o) = object.filter(|o| o.root == Some(root)) {
            parts.extend(o.marks.iter().copied());
            parts.extend(o.waiting.iter().map(|w| w.twin));
        }
        // An answer for the old set (or a temporary look) cannot release its replacement.
        if arrival.dressing != dressing || parts != arrival.parts {
            arrival.dressing = dressing;
            arrival.ready = default();
            arrival.parts = parts;
        }
        if !arrival.release(now, dressing) {
            next.insert(root, arrival);
        }
    }
    first.pending = next;
}

/// Tell the picture kept over a load's first frames what the code mods put in the world and
/// what it still needs ([`nvf_play::loading::ModModels`]): every pipeline asked for by then,
/// a rig's looks still being read too.
fn tell_loading(loading: Option<ResMut<nvf_play::loading::Loading>>, new: Query<(), Added<ModelRoot>>, first: Res<FirstDraw>, gate: Option<Res<PipelineGate>>) {
    let Some(mut loading) = loading else { return };
    let now = nvf_play::loading::ModModels {
        placed: !new.is_empty(),
        pipelines: gate.map_or(0, |g| g.busy_for_travel()),
        dressing: first.pending.values().any(|a| a.dressing),
    };
    if loading.mod_models != now {
        loading.mod_models = now;
    }
}

use bevy::render::sync_world::MainEntity;

#[derive(Resource, Default)]
struct DrawGroups {
    camera: Option<MainEntity>,
    rigs: Vec<(Arc<std::sync::atomic::AtomicBool>, Vec<MainEntity>)>,
}

fn extract_groups(
    first: Extract<Res<FirstDraw>>,
    cameras: Extract<Query<Entity, With<nvf_play::PlayerCamera>>>,
    visible: Extract<Query<&InheritedVisibility>>,
    mut held: ResMut<bevy::pbr::HeldModelParts>,
    mut groups: ResMut<DrawGroups>,
) {
    held.begin_frame();
    groups.rigs.clear();
    if first.pending.is_empty() {
        return;
    }
    groups.camera = cameras.single().ok().map(MainEntity::from);
    for rig in first.pending.values() {
        let parts: Vec<_> = rig.parts.iter().copied()
            .filter(|&e| visible.get(e).is_ok_and(|v| v.get()))
            .map(MainEntity::from).collect();
        held.current.extend(parts.iter().copied());
        if rig.dressing || parts.is_empty() {
            continue;
        }
        groups.rigs.push((rig.ready.clone(), parts));
    }
}

fn whole(parts: &[MainEntity], ready: impl FnMut(&MainEntity) -> bool) -> bool {
    !parts.is_empty() && parts.iter().all(ready)
}

/// The parts of a rig the player's view has.
fn in_view(parts: &[MainEntity], seen: &BTreeSet<MainEntity>) -> Vec<MainEntity> {
    parts.iter().copied().filter(|part| seen.contains(part)).collect()
}

/// Read the actual player's per-part specializations after bind groups have been prepared.
/// A part without a prepass (e.g. blended) needs only its main pipeline. A part out of the
/// view is given none, so it is not waited for: a rig half in the view would wait for ever.
#[allow(clippy::too_many_arguments)]
fn ready_groups(
    groups: Res<DrawGroups>,
    views: Query<(&ExtractedView, &RenderVisibleEntities)>,
    main: Res<bevy::pbr::SpecializedMaterialPipelineCache>,
    depth: Res<bevy::pbr::SpecializedPrepassMaterialPipelineCache>,
    pipelines: Res<bevy::render::render_resource::PipelineCache>,
    instances: Res<RenderMaterialInstances>,
    materials: Res<bevy::render::erased_render_asset::ErasedRenderAssets<bevy::pbr::PreparedMaterial>>,
    allocators: Res<bevy::render::material_bind_groups::MaterialBindGroupAllocators>,
) {
    let Some(camera) = groups.camera else { return };
    let Some((view, colours)) = main.iter().find(|(view, _)| view.main_entity == camera) else { return };
    let Some(visible) = views.iter().find(|(v, _)| v.retained_view_entity == *view).and_then(|(_, seen)| seen.get::<Mesh3d>()) else { return };
    let seen: BTreeSet<MainEntity> = visible.iter_visible().map(|(_, part)| *part).collect();
    let prepass = depth.get(view);
    for (answer, parts) in &groups.rigs {
        let ready = whole(&in_view(parts, &seen), |part| {
            let Some(id) = colours.get(part) else { return false };
            let Some(instance) = instances.instances.get(part) else { return false };
            let Some(mat) = materials.get(instance.asset_id) else { return false };
            pipelines.get_render_pipeline(*id).is_some()
                && prepass.and_then(|p| p.get(part)).is_none_or(|(_, id, _)| pipelines.get_render_pipeline(*id).is_some())
                && allocators.get(&instance.asset_id.type_id()).and_then(|a| a.get(mat.binding.group))
                    .is_some_and(|g| g.bind_group().is_some())
        });
        answer.store(ready, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::mesh::PrimitiveTopology;
    use nvf_play::space::to_game;

    const SCALE: f32 = 70.0;

    #[test]
    fn a_rig_waits_only_for_its_own_parts_and_never_past_its_deadline() {
        let mut world = World::new();
        let a = MainEntity::from(world.spawn_empty().id());
        let b = MainEntity::from(world.spawn_empty().id());
        assert!(!whole(&[], |_| true));
        assert!(!whole(&[a, b], |part| *part == a));
        assert!(whole(&[a], |part| *part == a));
        // Half in the view: only what is there counts, and nothing there is not whole.
        let seen = BTreeSet::from([a]);
        assert!(whole(&in_view(&[a, b], &seen), |part| *part == a));
        assert!(!whole(&in_view(&[b], &seen), |_| true));
        let rig = Arrival::new(10.0);
        assert!(!rig.release(10.0 + WHOLE - 0.01, false));
        assert!(rig.release(10.0 + WHOLE, true));
        rig.ready.store(whole(&[a, b], |_| true), Ordering::Release);
        assert!(!rig.release(10.1, true));
        assert!(rig.release(10.1, false));
        assert!(!Arrival::new(10.1).release(10.2, false));
    }

    #[test]
    fn the_loading_picture_is_told_of_a_new_model_and_what_it_still_needs() {
        let mut app = App::new();
        let gate = PipelineGate::default();
        gate.set_busy_for_test(2);
        app.init_resource::<nvf_play::loading::Loading>().init_resource::<FirstDraw>().insert_resource(gate.clone()).add_systems(Update, tell_loading);
        let told = |app: &mut App| {
            app.update();
            app.world().resource::<nvf_play::loading::Loading>().mod_models
        };
        let root = app.world_mut().spawn(ModelRoot).id();
        app.world_mut().resource_mut::<FirstDraw>().pending.insert(root, Arrival { dressing: true, ..Arrival::new(0.0) });
        assert_eq!(told(&mut app), nvf_play::loading::ModModels { placed: true, pipelines: 2, dressing: true });
        app.world_mut().resource_mut::<FirstDraw>().pending.clear();
        gate.set_busy_for_test(0);
        assert_eq!(told(&mut app), nvf_play::loading::ModModels::default());
    }

    fn panel(corners: [[f32; 3]; 3]) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, corners.to_vec())
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; 3])
    }

    /// A body, and a door hinged half a metre along it that stands `open` radians out.
    fn car(open: f32) -> (World, Entity, Entity) {
        let mut world = World::new();
        world.init_resource::<Assets<StandardMaterial>>();
        world.init_resource::<Assets<CodemodPbrMaterial>>();
        world.init_resource::<Assets<SurfaceMaterial>>();
        world.init_resource::<Assets<MarkMaterial>>();
        world.init_resource::<Assets<Mesh>>();
        world.init_resource::<Assets<Image>>();
        world.init_resource::<Assets<SkinnedMeshInverseBindposes>>();
        world.init_resource::<Messages<AssetEvent<StandardMaterial>>>();
        world.init_resource::<Messages<AssetEvent<CodemodPbrMaterial>>>();
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let body = meshes.add(panel([[-1.0, 0.0, 0.0], [0.4, 0.0, 0.0], [-1.0, 1.0, 0.0]]));
        let door = meshes.add(panel([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]));
        let at = Transform::from_xyz(900.0, 50.0, -300.0).with_rotation(Quat::from_rotation_y(0.8)).with_scale(Vec3::splat(SCALE));
        let hinge = Transform::from_xyz(0.5, 0.0, 0.0);
        let root = world.spawn((ModelRoot, at, GlobalTransform::from(at))).id();
        world.spawn((RestFromMesh(Mat4::IDENTITY), Mesh3d(body), Transform::IDENTITY, GlobalTransform::from(at), ChildOf(root)));
        let turned = hinge.with_rotation(Quat::from_rotation_y(open));
        let node = world.spawn((Name::new("door"), turned, ChildOf(root))).id();
        let door = world.spawn((RestFromMesh(hinge.to_matrix()), Mesh3d(door), Transform::IDENTITY, GlobalTransform::from(at) * turned, ChildOf(node))).id();
        (world, root, door)
    }

    #[test]
    fn the_mark_shader_is_found_under_the_name_it_is_asked_by() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default())).init_asset::<Shader>().init_asset_loader::<bevy::shader::ShaderLoader>();
        embed(&mut app);
        let shader: Handle<Shader> = app.world().resource::<AssetServer>().load(marks::SHADER);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !app.world().resource::<Assets<Shader>>().contains(shader.id()) {
            assert!(std::time::Instant::now() < end, "not there");
            app.update();
        }
    }

    #[test]
    fn a_part_keeps_what_it_had_until_its_new_looks_shader_is_there() {
        let (mut world, _, door) = car(0.0);
        let gate = PipelineGate::default();
        gate.set_busy_for_test(1);
        let step = |world: &mut World, had: Option<Waiting>, material: SurfaceMaterial, now: f32| {
            let gate = gate.clone();
            let mut had = Some(had);
            world.run_system_once(move |mut commands: Commands, mut stores: Stores| wait(had.take().flatten(), door, &material, &gate, now, &mut commands, &mut stores)).expect("system")
        };
        let plain = SurfaceMaterial::default();
        let first = step(&mut world, None, plain.clone(), 0.0).expect("nothing is compiled yet");
        let twin = first.twin;
        assert_eq!(world.get::<ChildOf>(twin).map(ChildOf::parent), Some(door));
        assert!(!world.entity(door).contains::<MeshMaterial3d<SurfaceMaterial>>(), "the part is left alone");
        for _ in 0..early::FRAMES {
            gate.set_busy_for_test(1);
        }
        let first = step(&mut world, Some(first), plain.clone(), 0.5).expect("still compiling");
        assert_eq!(first.twin, twin);

        // Another shader meanwhile: from the start, with another twin.
        let mut cut_out = plain;
        cut_out.base.alpha_mode = AlphaMode::Mask(0.5);
        gate.set_busy_for_test(0);
        let second = step(&mut world, Some(first), cut_out.clone(), 0.6).expect("not asked for yet");
        assert!(world.get_entity(twin).is_err());
        for _ in 0..early::FRAMES {
            gate.set_busy_for_test(0);
        }
        let twin = second.twin;
        assert!(step(&mut world, Some(second), cut_out.clone(), 0.7).is_none());
        assert!(world.get_entity(twin).is_err());

        // One that never comes does not keep the old look for ever.
        gate.set_busy_for_test(1);
        let third = step(&mut world, None, cut_out.clone(), 1.0).expect("compiling");
        assert!(step(&mut world, Some(third), cut_out, 1.0 + COMPILING).is_none());
    }

    #[test]
    fn a_first_look_goes_on_only_once_it_can_be_drawn() {
        let (mut world, _, door) = car(0.0);
        let own = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial::default());
        // With a shape of its own, as a horse's gear has.
        let shape = |to: f32| MeshMorphWeights::Value { weights: vec![to] };
        world.entity_mut(door).insert((GltfMaterialName("cloth".into()), MeshMaterial3d(own), shape(0.25)));
        let looks = BTreeMap::from([("cloth".to_owned(), Look { roughness: Some(0.4), ..default() })]);
        let gate = PipelineGate::default();
        let step = |world: &mut World, object: Object, now: f32| {
            let gate = gate.clone();
            let mut object = Some(object);
            let system = move |mut commands: Commands, mut stores: Stores| {
                let mut object = object.take().expect("run once");
                let (mut pictures, files, limits) = (Pictures::default(), Phase2aBridge::default(), CodeModAssetBudget::default());
                let mut shelf = Shelf { pictures: &mut pictures, owner: "test", files: &files, game: None, limits: &limits, now };
                let done = dress(&mut object, vec![door], &Handle::default(), &mut shelf, Some(&gate), &mut commands, &mut stores);
                (object, done)
            };
            world.run_system_once(system).expect("system")
        };
        let worn = |world: &World| world.entity(door).contains::<MeshMaterial3d<SurfaceMaterial>>();
        let twins = |world: &World| world.get::<Children>(door).map_or(0, |c| c.len());

        gate.set_busy_for_test(1);
        let (object, done) = step(&mut world, Object::new(Arc::new(SurfaceState { materials: looks, ..default() })), 0.0);
        assert!(!done && !worn(&world), "it would be drawn as a flat shape");
        assert_eq!(twins(&world), 1, "something must ask for the shader");
        let twin = world.get::<Children>(door).expect("a twin")[0];
        let drawn = |world: &World| match world.get::<MeshMorphWeights>(twin) {
            Some(MeshMorphWeights::Value { weights }) => weights.clone(),
            _ => Vec::new(),
        };
        assert_eq!(drawn(&world), [0.25]);
        world.entity_mut(door).insert(shape(0.75));
        world.run_system_once(follow_shape).expect("system");
        assert_eq!(drawn(&world), [0.75], "in another shape it would show beside the part");
        for _ in 0..early::FRAMES {
            gate.set_busy_for_test(1);
        }
        let (object, done) = step(&mut world, object, 0.5);
        assert!(!done && !worn(&world), "still compiling");
        assert_eq!(twins(&world), 1);
        gate.set_busy_for_test(0);
        let (object, done) = step(&mut world, object, 0.6);
        assert!(done && worn(&world));
        assert_eq!(twins(&world), 0);
        assert!(object.waiting.is_empty());
    }

    /// A part that shows its shape by weights (a horse's gear, a face) and comes back into view:
    /// the renderer has its weights ready in that same frame, not from the next one on.
    #[test]
    fn a_shape_is_there_in_the_first_picture_back_in_view() {
        use bevy::asset::RenderAssetUsages;
        use bevy::mesh::morph::MorphAttributes;
        use bevy::mesh::{BaseMeshPipelineKey, MeshVertexBufferLayouts, PrimitiveTopology};
        use bevy::pbr::{extract_morphs, prepare_morph_descriptors, MorphIndices, MorphUniforms};
        use bevy::render::mesh::allocator::{allocate_and_free_meshes, MeshAllocator, MeshAllocatorSettings};
        use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
        use bevy::render::render_asset::{ExtractedAssets, RenderAssets};
        use bevy::render::renderer::{RenderAdapter, RenderQueue};
        use bevy::render::sync_world::MainEntity;
        use bevy::render::MainWorld;
        use bevy::tasks::block_on;

        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::NOOP,
            flags: default(),
            memory_budget_thresholds: default(),
            display: None,
            backend_options: wgpu::BackendOptions { noop: wgpu::NoopBackendOptions { enable: true, ..default() }, ..default() },
        });
        let adapter = block_on(instance.request_adapter(&default())).expect("adapter");
        let (device, queue) = block_on(adapter.request_device(&default())).expect("device");
        let mut render = World::new();
        render.insert_resource(RenderDevice::from(device));
        render.insert_resource(RenderQueue::new(queue));
        render.insert_resource(RenderAdapter::new(adapter));
        render.init_resource::<MeshAllocatorSettings>();
        render.init_resource::<MeshAllocator>();
        render.init_resource::<MeshVertexBufferLayouts>();
        render.init_resource::<MorphIndices>();
        render.init_resource::<MorphUniforms>();
        assert!(matches!(render.resource::<MorphIndices>(), MorphIndices::Storage { .. }));

        let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0_f32; 3]; 3])
            .with_morph_targets(vec![MorphAttributes::default(); 3]);
        let handle = Assets::<Mesh>::default().add(mesh.clone());
        let layout = mesh.get_mesh_vertex_buffer_layout(&mut render.resource_mut::<MeshVertexBufferLayouts>());
        let mut drawn = RenderAssets::<RenderMesh>::default();
        drawn.insert(handle.id(), RenderMesh { vertex_count: 3, aabb_center: Vec3::ZERO, buffer_info: RenderMeshBufferInfo::NonIndexed, key_bits: BaseMeshPipelineKey::MORPH_TARGETS, layout });
        render.insert_resource(drawn);
        let mut new = ExtractedAssets::<RenderMesh>::default();
        new.extracted.push((handle.id(), mesh));
        new.added.insert(handle.id());
        render.insert_resource(new);
        render.run_system_once(allocate_and_free_meshes).expect("system");

        let mut main = MainWorld::default();
        let part = main.spawn((Mesh3d(handle), MeshMorphWeights::Value { weights: vec![0.0] }, ViewVisibility::HIDDEN)).id();
        render.insert_resource(main);

        // What the renderer has for the part after a frame: the weight it is drawn with.
        let frame = |render: &mut World, seen: ViewVisibility, weight: f32| {
            let mut main = render.resource_mut::<MainWorld>();
            main.entity_mut(part).insert((seen, MeshMorphWeights::Value { weights: vec![weight] }));
            render.run_system_once(extract_morphs).expect("system");
            render.run_system_once(prepare_morph_descriptors).expect("system");
            let index = render.resource::<MorphIndices>().morph_descriptor_index(MainEntity::from(part))?;
            let uniforms = render.resource::<MorphUniforms>();
            let descriptor = uniforms.descriptors_buffer.as_ref()?.values()[index.0 as usize];
            assert_eq!((descriptor.weight_count, descriptor.vertex_count), (1, 3));
            Some(uniforms.current_buffer.values()[descriptor.current_weights_offset as usize])
        };
        assert_eq!(frame(&mut render, ViewVisibility::HIDDEN, 1.0), None);
        assert_eq!(frame(&mut render, ViewVisibility::VISIBLE, 1.0), Some(1.0), "the first time in view");
        assert_eq!(frame(&mut render, ViewVisibility::VISIBLE, 0.75), Some(0.75));
        assert_eq!(frame(&mut render, ViewVisibility::HIDDEN, 0.5), None);
        assert_eq!(frame(&mut render, ViewVisibility::VISIBLE, 0.25), Some(0.25), "back in view");
    }

    #[test]
    fn a_door_hit_while_open_is_marked_where_it_was_hit_and_the_mark_turns_with_it() {
        let on_door = Vec3::new(0.3, 0.3, 0.0);
        for open in [0.0, -1.2] {
            let (mut world, root, door) = car(open);
            let stands = *world.get::<GlobalTransform>(door).expect("door");
            let normal = stands.affine().transform_vector3(Vec3::Z).normalize();
            let token = HandleToken::new(7).expect("token");
            let request = SpaceRequest { id: 1, token, at: Some(to_game(stands.transform_point(on_door))), normal: Some(to_game(normal)) };
            let hit = world
                .run_system_once(move |models: Models, stores: Stores| place(&request, root, None, &models, &stores))
                .expect("system")
                .expect("a place on the door");
            assert!(Vec3::from(hit.at).distance(Vec3::new(0.8, 0.3, 0.0)) < 1e-3, "{open}: {hit:?}");
            assert!(Vec3::from(hit.normal).distance(Vec3::Z) < 1e-3, "{open}: {hit:?}");
            assert_eq!(hit.parts, ["door"]);
            assert!((hit.per_unit * SCALE - 1.0).abs() < 1e-3);

            let hole = Mark { id: 1, sheet: "holes".into(), normal_map: None, orm: None, parts: hit.parts, grid: [1, 1], cell: [0, 0], at: hit.at, normal: hit.normal, angle: 0.0, size: 0.1, strength: 1.0, area: None, background: None, tint: None, brightness: 1.0, painted: false };
            let state = Arc::new(SurfaceState { marks: vec![hole], ..default() });
            let on = world
                .run_system_once(move |mut commands: Commands, models: Models, mut stores: Stores| {
                    let mut object = Object::new(state.clone());
                    let inks = BTreeMap::from([(Art::from(&state.marks[0]), Ink::Material(Handle::default()))]);
                    assert!(mark(&mut object, root, &inks, &Handle::default(), &mut commands, &models, &mut stores));
                    object.marks
                })
                .expect("system");
            assert_eq!(on.len(), 1);
            assert_eq!(world.get::<ChildOf>(on[0]).expect("parent").parent(), door);
        }
    }

    /// Asks where `at`, with `normal`, lies on the model.
    fn ask(world: &mut World, root: Entity, at: Vec3, normal: Option<Vec3>) -> Result<SpaceHit, String> {
        let token = HandleToken::new(7).expect("token");
        let request = SpaceRequest { id: 1, token, at: Some(to_game(at)), normal: normal.map(to_game) };
        world.run_system_once(move |models: Models, stores: Stores| place(&request, root, None, &models, &stores)).expect("system")
    }

    #[test]
    fn a_hit_on_a_shape_round_a_skinned_body_finds_the_skin_behind_it() {
        use bevy::mesh::VertexAttributeValues;
        // Two sides of a body half a metre thick, on a bone that has moved and turned.
        let sides = vec![
            [-1.0, 0.0, 0.25], [1.0, 0.0, 0.25], [0.0, 2.0, 0.25],
            [1.0, 0.0, -0.25], [-1.0, 0.0, -0.25], [0.0, 2.0, -0.25],
        ];
        let body = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, sides)
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_INDEX, VertexAttributeValues::Uint16x4(vec![[0; 4]; 6]))
            .with_inserted_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, vec![[1.0, 0.0, 0.0, 0.0]; 6]);
        let (mut world, ..) = car(0.0);
        let mesh = world.resource_mut::<Assets<Mesh>>().add(body);
        let binds = world.resource_mut::<Assets<SkinnedMeshInverseBindposes>>().add(SkinnedMeshInverseBindposes::from(vec![Mat4::IDENTITY]));
        let at = Transform::from_xyz(-400.0, 20.0, 250.0).with_scale(Vec3::splat(SCALE));
        let root = world.spawn((ModelRoot, at, GlobalTransform::from(at))).id();
        let moved = Transform::from_xyz(0.3, 0.1, -0.2).with_rotation(Quat::from_rotation_y(0.6));
        let stands = GlobalTransform::from(at) * moved;
        let bone = world.spawn((Name::new("spine"), moved, stands, ChildOf(root))).id();
        world.spawn((
            RestFromMesh(Mat4::IDENTITY),
            Mesh3d(mesh),
            SkinnedMesh { inverse_bindposes: binds, joints: vec![bone] },
            Transform::IDENTITY,
            GlobalTransform::from(at),
            ChildOf(root),
        ));
        let skin = Vec3::new(0.1, 0.6, 0.25);
        let out = stands.affine().transform_vector3(Vec3::Z).normalize();
        let on = stands.transform_point(skin);

        // Off the skin by 25 units, and as far under it: the side that was hit, not the other.
        for off in [25.0, -25.0] {
            let hit = ask(&mut world, root, on + out * off, Some(out)).expect("the skin");
            assert!(Vec3::from(hit.at).distance(skin) < 1e-3, "{off}: {hit:?}");
            assert!(Vec3::from(hit.normal).distance(Vec3::Z) < 1e-3, "{off}: {hit:?}");
        }
        // From the other side, the other side.
        let hit = ask(&mut world, root, on - out * (0.5 * SCALE + 25.0), Some(-out)).expect("the far skin");
        assert!((hit.at[2] + 0.25).abs() < 1e-3 && hit.normal[2] < -0.99, "{hit:?}");

        // Without a normal there is no line to follow; past the limit or beside the body, no skin.
        let miss = ask(&mut world, root, on + out * 25.0, None).expect_err("no line");
        assert!(miss.contains("25 units off"), "{miss}");
        assert!(ask(&mut world, root, on + out * (BEHIND + 5.0), Some(out)).is_err());
        let beside = stands.transform_point(skin + Vec3::X * 2.0);
        assert!(ask(&mut world, root, beside + out * 25.0, Some(out)).is_err());
    }

    #[test]
    fn a_hit_off_an_open_door_is_the_doors() {
        let (mut world, root, door) = car(-1.2);
        let stands = *world.get::<GlobalTransform>(door).expect("door");
        let out = stands.affine().transform_vector3(Vec3::Z).normalize();
        let at = stands.transform_point(Vec3::new(0.3, 0.3, 0.0)) + out * 25.0;
        let hit = ask(&mut world, root, at, Some(out)).expect("the door");
        assert_eq!(hit.parts, ["door"]);
        assert!(Vec3::from(hit.at).distance(Vec3::new(0.8, 0.3, 0.0)) < 1e-3, "{hit:?}");
    }

    #[test]
    fn a_hit_goes_past_a_part_that_is_taken_off() {
        let (mut world, root, _) = car(0.0);
        let stands = *world.get::<GlobalTransform>(root).expect("root");
        let out = stands.affine().transform_vector3(Vec3::Z).normalize();
        // Gear a little in front of the panel, on a gate of its own.
        let gear = world.resource_mut::<Assets<Mesh>>().add(panel([[-1.0, 0.0, 0.05], [0.4, 0.0, 0.05], [-1.0, 1.0, 0.05]]));
        let gate = world.spawn((Name::new("gear"), Transform::IDENTITY, Visibility::Hidden, ChildOf(root))).id();
        let weight = |to: f32| MeshMorphWeights::Value { weights: vec![to] };
        let gear = world.spawn((RestFromMesh(Mat4::IDENTITY), Mesh3d(gear), weight(1.0), Transform::IDENTITY, stands, ChildOf(gate))).id();
        let at = stands.transform_point(Vec3::new(-0.6, 0.3, 0.05));

        let hit = ask(&mut world, root, at, Some(out)).expect("the panel");
        assert!(hit.parts.is_empty() && hit.at[2].abs() < 1e-3, "{hit:?}");
        // Put on, it takes the hit itself.
        world.entity_mut(gate).insert(Visibility::Inherited);
        world.entity_mut(gear).insert(weight(0.0));
        assert_eq!(ask(&mut world, root, at, Some(out)).expect("the gear").parts, ["gear"]);
        // A dent is a morph too, and a part that waits for its look is still there.
        world.entity_mut(gear).insert((weight(1.0), Visibility::Hidden));
        assert_eq!(ask(&mut world, root, at, Some(out)).expect("the gear").parts, ["gear"]);
    }
}
