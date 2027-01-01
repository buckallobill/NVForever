//! What is seen of the player's shots (docs/spec-notes/combat-rules.md §15): the PROJ's
//! muzzle flash at the weapon's muzzle and the PROJ's model on every projectile in
//! flight. Combat (`nvf_play::combat`) says what was fired ([`ShotFired`]) and where
//! each projectile is drawn ([`ShotVisuals`]); the models and the light come from here.
//!
//! - **Muzzle flash.** A PROJ with the Muzzle Flash flag has a flash model (`NAM1`), a
//!   duration and a light (LIGH) [documented: xEdit PROJ, GECK wiki Projectile]. The
//!   model is spawned under the weapon model's `ProjectileNode` in the rig in view
//!   (`PlayerBody::muzzle_entity`), so it sits at the muzzle, points the way the node
//!   does and moves with the gun [hypothesis: that the game attaches it there, from the
//!   node's name, its place and its y axis lying along the barrel as the flash models'
//!   length does; animation.md §9.9]. It stays for the PROJ's duration and no longer
//!   (0.04 s for the bullet PROJs), but always for the frame it is made in, so a flash
//!   shorter than a frame is still seen once; the light with it. At the first-person
//!   weapon's muzzle it is drawn in front of the world as the weapon is
//!   ([`first_person_model`], docs/design/first-person-depth.md). Another actor's flash
//!   goes under its drawn weapon's muzzle marker (`weapons::Muzzle`, the same node of
//!   its weapon model, at rest) the same way; without one (a weapon model with no
//!   `ProjectileNode`) it stands where the shot left, its +y turned along the shot
//!   [design]. Creatures fire no guns yet (`npc_combat`: their attacks are blows).
//! - **Projectiles.** The PROJ's model is drawn at each [`ShotVisuals`] entry with its
//!   +y along the flight [observed: the models are built along +y; hypothesis: that it
//!   is their forward axis]. A beam's model is stretched along y from the muzzle to its
//!   end by the place of its `BeamEnd` node [hypothesis: the node's meaning, from its
//!   name and its place at the far end of the beam's geometry].
//! - **Flames.** A Flame PROJ's model stands where the shot left for one pass of its
//!   emitters' controllers ([`flame_pass`]), throwing the fire from there, and does not
//!   fly with the shot [observed: the original's puffs are born at the muzzle, for longer
//!   than the flight lasts, p120a_flame_single_shot_10206; hypothesis: one pass a shot].
//!   The shot itself (its hit, damage and sound) is combat's, unchanged.
//! - **Billboards.** A `NiBillboardNode` of these models turns to the camera each
//!   frame (`crate::world::face_camera`, with placed models' ones; the turn per mode in
//!   docs/spec-notes/billboard-nodes.md).
//! - **Add-on nodes.** A `BSValueNode` of these models becomes an emitter of its ADDN's
//!   particle effect for as long as the model is there (`crate::particles`): the sparks
//!   and smoke of a flash, a missile's trail, the flamer's flame.
//! - **Impacts.** A shot that lands ([`ImpactFx`]) shows its IPCT's model at the point
//!   for the IPCT's effect duration, its +z along the IPCT's orientation: the surface's
//!   normal, the projectile's direction or its reflection [documented: the IPCT fields;
//!   hypothesis: that +z is the axis turned, from the impact models' add-on nodes
//!   standing along +z].
//! - **Ready before the first shot** (#10406): a draw whose pipeline is still compiling is
//!   skipped (`crate::pipeline_gate`), so a weapon's first shot can lose what lasts a few
//!   frames. With an empty pipeline cache the first shot's muzzle flash and mark came late,
//!   the second's did not [observed: the issue queue's pictures of 2026-12-28, one pistol, two
//!   shots at one wall]. A weapon's flash, impact models and marks are therefore loaded in
//!   the background when it comes to hand and drawn once too small to see ([`ready_shots`]),
//!   which has their pipelines made [design]. The flash's own particles are not.
//! - **Shell casings.** [`CasingFx`]: the WEAP's casing model, falling and bouncing; a
//!   bounce from at least [`CASING_KNOCK`] units/s plays the casing's PHY sound
//!   ([`casing_sound`]) where it lands, up to [`CASING_SOUNDS`] times a casing [design].
//!   A casing is drawn only: it has no collider, and its path is traced against the
//!   still world alone ([`casing_filter`]), so it never lands on the player or anyone
//!   else and nothing (the camera, movement, shots) ever meets it (the owner,
//!   2026-10-22).
//! - **Explosions.** [`ExplosionFx`]: the EXPL's model at the point, emitting
//!   its own particle systems (flash, sparks, smoke, shrapnel: `crate::particles::
//!   ModelEmitter`) for as long as its sequence runs (else [`EXPLOSION_SECS`]), and the
//!   EXPL's light (LIGH) fading out over [`EXPLOSION_LIGHT_SECS`] [design: the LIGH's
//!   time is -1, no duration of its own]. The model stands upright when the EXPL has
//!   "Always Uses World Orientation", else its +z along the normal of the ground under
//!   the blast ([`explosion_rotation`]), and is as big as its blast ([`blast_scale`])
//!   [documented: the xEdit flag name; observed: that the size goes with the radius,
//!   p95b_explosion_size_in_the_air_10168; hypothesis: that the other
//!   orientation is the surface's, the audit's reading, and that the ground
//!   below stands for the surface hit]. One a script placed at a turned reference
//!   has that reference's rotation instead [hypothesis: explosion-effects.md §10]. The dirt thrown up is the impact of the EXPL's
//!   data set on the ground below (`nvf_play::combat`), shown as any impact. Seen from
//!   within the EXPL's image-space radius, its image space modifier plays on the screen
//!   (`crate::imagespace::ScreenModifiers::play`).
//! - **On a stump** ([`ExplosionFx::stump`], [`ImpactFx::stump`]: a limb blown off or cut,
//!   docs/spec-notes/dismemberment.md §5): the model is drawn at the point, as any other,
//!   but its particle systems and add-on nodes emit from entities on the stump's bone
//!   ([`bleed_from`]), so the wound keeps spurting where it is as the body falls; the
//!   particles given off stay in the world (#9455).
//! - **The models' own animation** (docs/spec-notes/explosion-effects.md): a flash,
//!   impact, explosion or projectile model plays its effect clip from when it appears
//!   (`nvf_assets::model::Rig::effect`): its `SpecialIdle_AreaEffect` sequence and the
//!   controllers no sequence drives, so fireballs and dust splashes grow, move, fade and
//!   show and hide as their files say ([`spawn_effect`]), and the energy beams scroll
//!   their textures along and across themselves (combat-rules.md §15).
//! - **Beam fade.** A beam is drawn at [`ShotVisual::strength`]: the alpha of every
//!   shape of its model (and with it all it adds, the beams being additive) falls from
//!   full to nothing over the PROJ's Fade Duration (`nvf_play::combat::beam_strength`),
//!   unless the model fades itself with an alpha controller (the green laser's, the
//!   pulse gun's) [hypothesis, combat-rules.md §15]. A beam model with no controllers
//!   at all (`DLC03ScatterBeam`'s) has no rig and is not faded.
//! - **Heat haze.** The refracting shapes of these models (the shells of the fireballs:
//!   the Incinerator's, the missile's, the big fire explosions') bend what lies behind
//!   them instead of being drawn (`nvf_assets::nif_material`, "Refraction"); their
//!   `BSRefractionStrengthController` keys play with the effect clip.
//! - **Impact decals.** The decal an impact leaves is drawn by `crate::decals`.

use fnv_extender::traits::*;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::math::Affine3A;
use bevy::pbr::decal::ForwardDecalMaterial;
use bevy::prelude::*;
use fnv_phys::{layers, Filter};
use nvf_assets::anim_play::MaterialTarget;
use nvf_assets::material_anim::RigMaterials;
use nvf_assets::model::{Billboard, ModelCtx, PreparedModel};
use nvf_assets::nif_material::NifMaterial;
use nvf_assets::ParticleSystemDef;
use nvf_play::combat::{CasingFx, Combat, ExplosionFx, ExplosionLook, ImpactFx, ShotFired, ShotVisual, ShotVisuals, WATER_SURFACE_EXPLOSION};
use nvf_play::phys::PhysState;
use fnv_combat::data::ProjectileStats;
use fnv_sim::FormId;
use nvf_play::sfx::{PlaySound, Sfx};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use crate::light_shadows::{ShadowSource, SourceKind};
use crate::player_body::PlayerBody;
use crate::weapons::{HeldWeapon, Muzzle};
use crate::world::{WorldData, WorldRoot};


/// A shell casing in the air or on the ground: its velocity and spin (game space) and
/// how long it has left.
#[derive(Component)]
struct Casing {
    velocity: Vec3,
    spin: Vec3,
    left: f32,
    resting: bool,
    /// Its knock (a PHYCasing SOUN) and how many times it has sounded.
    sound: Option<FormId>,
    knocks: u8,
}

/// The speed at which a casing's bounce is heard, units/s, and how many bounces of one
/// casing are [design].
pub const CASING_KNOCK: f32 = 60.0;
pub const CASING_SOUNDS: u8 = 3;

/// The PHY sound (SOUN editor ID) of a shell casing by its model's name [hypothesis: by
/// the names; FalloutNV.esm has `PHYCasingPistol`, `PHYCasingRifle` and
/// `PHYCasingShotgun` (files `fx\phy\weapon\casing_<kind>\`) and no record links them to
/// a weapon or a casing model, audio.md §14].
pub fn casing_sound(model: &str) -> &'static str {
    let m = model.to_ascii_lowercase();
    if m.contains("shotgun") {
        "PHYCasingShotgun"
    } else if ["45cal", "357", "44magnum", "10mm", "9mm", "pistol", "eccell"].iter().any(|k| m.contains(k)) {
        "PHYCasingPistol"
    } else {
        "PHYCasingRifle"
    }
}

/// The share of its speed a casing keeps when it bounces, and the speed below which it
/// stays down, units per second [design].
const CASING_BOUNCE: f32 = 0.35;
const CASING_REST: f32 = 25.0;

/// What a casing falls onto: terrain and the still collision of references, never an
/// actor (capsules, hit volumes, ragdolls), a moving body or a layer the character
/// passes through. A casing thrown from the weapon starts inside the shooter's hit
/// volume, and came to rest on it in the air where the player had stood.
pub fn casing_filter() -> Filter {
    Filter { no_actors: true, no_dynamic: true, exclude_layers: layers::object_ignores(), ..Default::default() }
}

/// A short-lived effect (a muzzle flash, a standing flame) and how long it has left.
#[derive(Component)]
struct Flash {
    left: f32,
}

/// How long a flame's model stands at the muzzle, seconds: the longest pass among the
/// `systems` it and its add-on nodes emit ([`ParticleSystemDef::pass`]; module notes,
/// "Flames"; particles.md §5.1). `None`: the model flies with the shot, as every other
/// PROJ's does, a flame's whose emitters have no end too [design].
fn flame_pass<'a>(p: &ProjectileStats, systems: impl Iterator<Item = &'a ParticleSystemDef>) -> Option<f32> {
    systems.filter(|_| p.kind.as_deref() == Some("Flame")).filter_map(ParticleSystemDef::pass).reduce(f32::max)
}

/// [`flame_pass`] of PROJ `p` drawn as `pm`, from its model's file and its add-on nodes'.
fn flame_secs(p: &ProjectileStats, pm: &PreparedModel, model: &str, sfx: Option<&Sfx>, models: &mut ModelCtx) -> Option<f32> {
    if p.kind.as_deref() != Some("Flame") {
        return None;
    }
    let addons = pm.nodes.iter().filter_map(|n| sfx?.forms.addons.get(&n.addon?)?.model.as_deref());
    let paths: Vec<String> = std::iter::once(model).chain(addons).map(fnv_actor::resolve::mesh_path).collect();
    let files: Vec<_> = paths.iter().filter_map(|path| models.particles(path)).collect();
    flame_pass(p, files.iter().flat_map(|f| &f.systems))
}

/// Where the shot `v` left: its place drawn back along the way it has flown.
fn left_from(v: &ShotVisual) -> Vec3 {
    Vec3::from_array(v.pos) - Vec3::from_array(v.dir) * v.travelled
}

/// A muzzle flash's light: its full brightness and the flash's length, lit along
/// [`flash_light_share`] as the flash ages.
#[derive(Component)]
struct FlashLight {
    full: f32,
    life: f32,
    age: f32,
}

/// The share of its full brightness a muzzle flash's light has `age` seconds into a
/// flash of `life` seconds: up over the first [`FLASH_LIGHT_RISE`] of it and down over the
/// rest, both eased [design, #3785: the light was on at full strength for the flash's
/// time and off at once; ED-E's laser (MuzzleLaserRed300, a red light of radius 300 for
/// 0.14 s) flashed the night scene once a second, hard on and off, which the player saw as
/// a strobe. The LIGH's Flicker flag is not played].
fn flash_light_share(age: f32, life: f32) -> f32 {
    if life <= 0.0 {
        return 0.0;
    }
    let x = (age / life).clamp(0.0, 1.0);
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    if x < FLASH_LIGHT_RISE {
        smooth(x / FLASH_LIGHT_RISE)
    } else {
        1.0 - smooth((x - FLASH_LIGHT_RISE) / (1.0 - FLASH_LIGHT_RISE))
    }
}

/// The share of a muzzle flash's time its light takes to come up ([`flash_light_share`]).
const FLASH_LIGHT_RISE: f32 = 0.2;

/// How long an explosion's model stays and emits when it has no sequence, and how long
/// its light takes to fade, seconds [design: about the grenade explosion's sequence,
/// 5.03 s, and its flash's emitter, on for 0.33 s]. A model with a sequence stays for its
/// length [hypothesis: the game removes the effect when its sequence has run].
pub const EXPLOSION_SECS: f32 = 5.0;
pub const EXPLOSION_LIGHT_SECS: f32 = 0.6;

/// An explosion's light: its full intensity and how long it has been fading.
#[derive(Component)]
struct FadingLight {
    full: f32,
    age: f32,
}

/// The systems that put shot effects in the world; particles are emitted after them.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ShotFxSet;

#[derive(Resource, Default)]
struct ShotFx {
    /// The model drawn for each projectile in flight (`ShotVisual::id`); `None`: it has
    /// none to draw. With the y its model's `BeamEnd` node is at, if it has one, and how
    /// far the model reaches behind its origin.
    flying: HashMap<u64, Option<(Entity, Option<f32>, f32)>>,
    /// Model paths that were reported.
    reported: HashSet<String>,
    /// PROJs whose flying model's heading was reported ([`draw_flying`]).
    headed: HashSet<FormId>,
    flashes: u32,
    lights: u32,
    /// Other actors' flashes: under their weapon's muzzle marker, and where the shot
    /// left (no marker).
    actor_flashes_muzzle: u32,
    actor_flashes_at_shot: u32,
    /// Weapons drawn on other actors whose flash and projectile models were loaded.
    actor_weapons_loaded: HashSet<fnv_sim::FormId>,
    /// What to make ready ([`ready_shots`]), what was asked for so far, and what was made
    /// ready: impact models, muzzle flashes, marks.
    to_ready: VecDeque<ToReady>,
    asked: HashSet<ToReady>,
    ready: (u32, u32, u32),
    /// What putting them in the world cost the frame, ms: the most for one, and all.
    ready_ms: (f64, f64),
    projectiles: u32,
    /// Of those, the flames that stood at the muzzle ([`flame_pass`]).
    flames: u32,
    no_model: u32,
    casings: u32,
    casing_knocks: u32,
    impacts: u32,
    /// Impacts not shown on an actor flagged No Blood Spray.
    no_spray: u32,
    explosions: u32,
    /// Explosions turned to the ground under them (no "Always Uses World Orientation").
    explosions_aligned: u32,
    /// Explosions turned as the reference a script placed them at ([`ExplosionFx::turn`]).
    explosions_placed_turned: u32,
    /// Explosions in or by water whose own model was not drawn, and the water surfaces
    /// thrown up (`WATER_SURFACE_EXPLOSION`).
    explosions_in_water: u32,
    water_surfaces: u32,
    /// Effect models spawned playing their own clip, and of those, explosions whose
    /// image space modifier went on the screen.
    animated: u32,
    screen_effects: u32,
    /// Beams that played a clip of their own, and those drawn fading.
    beams_animated: u32,
    beams_faded: u32,
    /// Flash models as drawn at the first-person weapon's muzzle ([`first_person_model`]),
    /// by model path, and the player's flashes drawn so.
    first_person_models: HashMap<String, Arc<PreparedModel>>,
    first_person_flashes: u32,
}

impl ShotFx {
    /// `pm`, the model at `model`, as drawn at the first-person weapon's muzzle
    /// ([`first_person_model`]), made once.
    fn first_person(&mut self, model: &str, pm: &PreparedModel, materials: &mut Assets<NifMaterial>) -> Arc<PreparedModel> {
        let made = self.first_person_models.entry(fnv_actor::resolve::mesh_path(model));
        made.or_insert_with(|| Arc::new(first_person_model(pm, materials))).clone()
    }
}

pub struct ShotFxPlugin;

impl Plugin for ShotFxPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ShotFx>()
            // The casings' knocks are sounds: before sfx plays them.
            .configure_sets(Update, ShotFxSet.before(nvf_play::sfx::SfxSet))
            .add_systems(Update, (preload, flash, draw_flying, casings, impacts, explosions).chain().in_set(ShotFxSet).after(nvf_play::PlaySet::Activation).run_if(resource_exists::<Combat>))
            .add_systems(Update, ready_shots.in_set(ShotFxSet).after(impacts).run_if(resource_exists::<Combat>))
            .add_systems(Update, temp_particles.in_set(ShotFxSet).after(flash).after(nvf_play::PlaySet::Scripts))
            .add_systems(Update, age_flashes.in_set(ShotFxSet).before(flash))
            .add_systems(Last, report);
    }
}

fn local(a: &Affine3A) -> Transform {
    Transform::from_matrix(Mat4::from(*a))
}

/// The emitter of add-on node `index`: a puff's when the model says how many seconds it
/// stays (`lasts`: an impact), so its squares are blended as deep as so short a puff lies
/// (particles.md §2 "A puff's depth"), else one that goes on.
fn addon_emitter(index: i32, lasts: Option<f32>) -> crate::particles::AddonEmitter {
    lasts.map_or_else(|| crate::particles::AddonEmitter::new(index), |s| crate::particles::AddonEmitter::puff(index, s))
}

/// Spawn `pm` under `parent` at `place` as its node tree, so that its billboards can
/// turn; returns the entity above it.
pub(crate) fn spawn_model(commands: &mut Commands, parent: Entity, pm: &PreparedModel, place: Transform, lasts: Option<f32>) -> Entity {
    let holder = commands.spawn((place, Visibility::Inherited, ChildOf(parent))).id();
    let nodes: Vec<Entity> = pm
        .nodes
        .iter()
        .map(|n| {
            let t = local(&n.local);
            let mut e = commands.spawn((t, Visibility::Inherited));
            if let Some(mode) = n.billboard {
                e.insert(Billboard { mode, bind: t.rotation });
            }
            if let Some(index) = n.addon {
                e.insert(addon_emitter(index, lasts));
            }
            e.id()
        })
        .collect();
    for (n, e) in pm.nodes.iter().zip(&nodes) {
        commands.entity(n.parent.map_or(holder, |p| nodes[p])).add_child(*e);
    }
    for s in &pm.shapes {
        let e = commands.spawn((Mesh3d(s.mesh.clone()), MeshMaterial3d(s.material.clone()), local(&s.own), Visibility::Inherited, NotShadowCaster)).id();
        commands.entity(s.node.map_or(holder, |n| nodes[n])).add_child(e);
    }
    holder
}

/// `pm` with each material replaced by a copy drawn as a first-person shape
/// (`NifSurface::first_person`, nvf_assets nif_material.rs "First-person depth"): the
/// flash at the first-person weapon's muzzle, which the squeezed weapon would hide
/// otherwise. A material shared by several shapes gets one copy.
fn first_person_model(pm: &PreparedModel, materials: &mut Assets<NifMaterial>) -> PreparedModel {
    let mut copies: HashMap<AssetId<NifMaterial>, Handle<NifMaterial>> = HashMap::new();
    let mut first_person = |m: &mut Handle<NifMaterial>| {
        let copy = copies.entry(m.id()).or_insert_with(|| match materials.get(&*m).cloned() {
            Some(mut c) => {
                c.extension.first_person = true;
                materials.add(c)
            }
            None => m.clone(),
        });
        *m = copy.clone();
    };
    let mut out = pm.clone();
    for s in &mut out.shapes {
        first_person(&mut s.material);
    }
    for s in out.rig.iter_mut().flat_map(|r| r.shapes.iter_mut()) {
        first_person(&mut s.material);
    }
    out
}

/// Spawn an effect model under `parent` at `place`: its rig playing its effect clip when
/// something in the file moves (`Rig::effect`), else its node tree ([`spawn_model`]).
/// Its billboards turn and its add-on nodes emit either way. Returns the entity above it
/// and the length of its clip in seconds (0: none). `beam`: a beam, which fades with its
/// [`ShotVisual::strength`] ([`Fade`]).
#[allow(clippy::too_many_arguments)]
fn spawn_effect(commands: &mut Commands, fx: &mut ShotFx, parent: Entity, pm: &PreparedModel, place: Transform, source: &str, beam: bool, lasts: Option<f32>) -> (Entity, f32) {
    let Some((rig, clip)) = pm.rig.as_ref().and_then(|r| Some((r, r.effect.as_ref()?))) else {
        return (spawn_model(commands, parent, pm, place, lasts), 0.0);
    };
    let (holder, root, drawn) = spawn_rig(commands, parent, pm, rig, clip, place, source, lasts);
    if beam {
        // Every shape gets a material of its own to fade, not only those the clip drives
        // (the laser beam's white core is not).
        let fades_itself = clip.materials.iter().any(|t| t.target == MaterialTarget::Alpha);
        if !fades_itself {
            let slots = rig.shapes.iter().zip(&drawn).map(|(s, e)| s.slot(*e)).collect();
            commands.entity(root).insert(RigMaterials { slots, idle: Arc::new(clip.materials.clone()), dark: false, fade: 1.0 });
        }
        commands.entity(holder).insert(Fade { root, own: fades_itself });
        fx.beams_animated += 1;
    }
    fx.animated += 1;
    (holder, clip_secs(pm))
}

/// The length of a model's own effect clip, in seconds: 0 without one.
fn clip_secs(pm: &PreparedModel) -> f32 {
    pm.rig.as_ref().and_then(|r| r.effect.as_ref()).map_or(0.0, |c| c.length() / c.frequency.max(1e-6))
}

/// Spawn `rig` under a holder at `place` playing `clip`, with the billboards, add-on
/// nodes and visibility tracks of [`spawn_effect`]; returns the holder, the rig's root
/// and its drawn shapes.
#[allow(clippy::too_many_arguments)]
fn spawn_rig(commands: &mut Commands, parent: Entity, pm: &PreparedModel, rig: &nvf_assets::model::Rig, clip: &nvf_assets::anim_play::Clip, place: Transform, source: &str, lasts: Option<f32>) -> (Entity, Entity, Vec<Entity>) {
    // Under a holder at the place: a track of the clip may drive the file's root node.
    let holder = commands.spawn((place, Visibility::Inherited, ChildOf(parent))).id();
    let (root, drawn, by_name) = rig.spawn_playing(commands, holder, Transform::IDENTITY, source, 0.0, Some(clip));
    for e in &drawn {
        commands.entity(*e).insert(NotShadowCaster);
    }
    for n in &pm.nodes {
        // Its billboards come with the rig (`Rig::spawn_playing`).
        let Some(&e) = n.name.as_ref().and_then(|k| by_name.get(k)) else { continue };
        if let Some(index) = n.addon {
            commands.entity(e).insert(addon_emitter(index, lasts));
        }
    }
    (holder, root, drawn)
}

/// Spawn a model another effect puts on something (an effect shader's add-on models,
/// `crate::effect_shaders`) under `parent` at `place`, as [`spawn_effect`] does: its rig
/// playing its effect clip, its billboards turning, its add-on nodes emitting. Returns
/// the entity above it and the rig root whose [`RigMaterials::fade`] fades it (`None`:
/// no rig, or its clip drives its own alpha).
pub(crate) fn spawn_attached(commands: &mut Commands, parent: Entity, pm: &PreparedModel, place: Transform, source: &str) -> (Entity, Option<Entity>) {
    let Some((rig, clip)) = pm.rig.as_ref().and_then(|r| Some((r, r.effect.as_ref()?))) else {
        return (spawn_model(commands, parent, pm, place, None), None);
    };
    let (holder, root, drawn) = spawn_rig(commands, parent, pm, rig, clip, place, source, None);
    if clip.materials.iter().any(|t| t.target == MaterialTarget::Alpha) {
        return (holder, None);
    }
    let slots = rig.shapes.iter().zip(&drawn).map(|(s, e)| s.slot(*e)).collect();
    commands.entity(root).insert(RigMaterials { slots, idle: Arc::new(clip.materials.clone()), dark: false, fade: 1.0 });
    (holder, Some(root))
}

/// Spawn a model that moves by itself, as a part of a creature (Mister Handy's jet,
/// `nvf_assets::actor::PreparedPart::plays_itself`, #2228), under `parent` at `place`: its
/// rig playing its idle clip, which holds the controllers no sequence drives, each looping
/// on its own cycle as a placed object's do (`nvf_assets::model` "free" tracks), with
/// its billboards turning and its add-on nodes emitting; else its node tree
/// ([`spawn_model`]). Returns the entity above it and the entities that carry meshes.
pub(crate) fn spawn_playing_itself(commands: &mut Commands, parent: Entity, pm: &PreparedModel, place: Transform, source: &str) -> (Entity, Vec<Entity>) {
    let Some((rig, clip)) = pm.rig.as_ref().and_then(|r| Some((r, r.idle.as_ref()?))) else {
        let holder = spawn_model(commands, parent, pm, place, None);
        return (holder, Vec::new());
    };
    let (holder, _, drawn) = spawn_rig(commands, parent, pm, rig, clip, place, source, None);
    (holder, drawn)
}

/// On a beam's holder: the root of its rig, whose materials fade with the beam's
/// strength, unless `own`: its model fades itself (an alpha track of its clip).
#[derive(Component)]
struct Fade {
    root: Entity,
    own: bool,
}

/// Draw a beam at its strength (see the module notes); the beams that faded are counted
/// once each.
fn fade_beam(fx: &mut ShotFx, m: &mut RigMaterials, v: &ShotVisual) {
    if m.fade >= 1.0 && v.strength < 1.0 {
        fx.beams_faded += 1;
    }
    if m.fade != v.strength {
        m.fade = v.strength;
    }
}

fn load(models: &mut ModelCtx, fx: &mut ShotFx, what: &str, model: &str) -> Option<Arc<PreparedModel>> {
    let path = fnv_actor::resolve::mesh_path(model);
    let pm = models.model(&path);
    if fx.reported.insert(path.clone()) {
        match &pm {
            Some(pm) => info!(
                "shot fx: {what} {path}: {} shapes, {} nodes, {} billboards, {} refracting{}",
                pm.shapes.len(),
                pm.nodes.len(),
                pm.nodes.iter().filter(|n| n.billboard.is_some()).count(),
                pm.shapes.iter().filter(|s| models.materials.get(&s.material).is_some_and(|m| m.extension.refract)).count(),
                match pm.rig.as_ref().and_then(|r| r.effect.as_ref()) {
                    Some(c) => format!(
                        "; plays {} ({:.2} s: {} node track(s), {} visibility, {} material)",
                        c.name,
                        c.length(),
                        c.tracks.len(),
                        c.visibility.len(),
                        c.materials.len()
                    ),
                    None => String::new(),
                }
            ),
            None => warn!("shot fx: {what} {path}: model not loaded"),
        }
    }
    pm
}

/// Load the flash and projectile models of the weapon in use before its first shot: a
/// model first asked for in the frame it is drawn in can miss that frame, which is the
/// whole of a 0.04 s flash. The same for each weapon drawn on another actor, once per
/// weapon: its default ammo's (a creature's body weapon too, `body_weapons.rs`).
fn preload(
    combat: Res<Combat>,
    mut models: ModelCtx,
    mut fx: ResMut<ShotFx>,
    mut last: Local<Option<fnv_sim::FormId>>,
    drawn: Query<&HeldWeapon, Added<HeldWeapon>>,
    body: Query<&crate::body_weapons::BodyWeapon, Changed<crate::body_weapons::BodyWeapon>>,
) {
    let fx = &mut *fx;
    let mut models_of = |fx: &mut ShotFx, id: fnv_sim::FormId| {
        let Some(p) = combat.forms.projectiles.get(&id) else { return };
        if let Some(m) = p.muzzle_flash_model.as_deref().filter(|_| p.has("Muzzle Flash")) {
            load(&mut models, fx, "muzzle flash", m);
        }
        if let Some(m) = p.model.as_deref() {
            load(&mut models, fx, "projectile", m);
        }
    };
    for w in drawn.iter().map(|h| h.weapon).chain(body.iter().map(|b| b.weapon)) {
        if fx.actor_weapons_loaded.insert(w) {
            if let Some(p) = combat.forms.chain(w, None).and_then(|c| c.projectile) {
                models_of(fx, p);
            }
        }
    }
    let now = combat.projectile();
    if *last == now {
        return;
    }
    *last = now;
    if let Some(p) = now {
        models_of(fx, p);
    }
}

/// The size a thing is drawn at to make its pipelines ready: under a thousandth of a unit
/// for the largest of them, where it covers no pixel [design].
const UNSEEN_SCALE: f32 = 1e-6;

/// Frames an unseen thing is drawn for: its meshes and materials reach the GPU a frame or two
/// after they are made, and its pipelines are asked for once they are there [design].
const UNSEEN_FRAMES: u32 = 10;

/// Something drawn unseen ([`ready_shots`]) and the frames it has left.
#[derive(Component)]
struct Unseen(u32);

/// What a weapon's first shot draws that nothing else has drawn before it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ToReady {
    /// An impact model.
    Impact(String),
    /// A muzzle flash's model; `true`: as drawn at the first-person weapon's muzzle, which
    /// is a pipeline of its own (`NifSurface::first_person`).
    Flash(String, bool),
    /// The mark an impact leaves on the world.
    Mark(FormId),
}

/// Test aid `NVF_SHOTS_READY=0`: nothing is made ready ahead, as before #10406.
struct ReadyOn(bool);

impl Default for ReadyOn {
    fn default() -> ReadyOn {
        ReadyOn(std::env::var("NVF_SHOTS_READY").as_deref() != Ok("0"))
    }
}

/// What the first shot of a weapon draws and has not been asked for yet: its muzzle flash
/// (`flash`: its model; `own`: the player's, drawn in first person too), then the models and
/// the marks of its impacts, one for each material it can hit.
fn first_shot(forms: &fnv_combat::fx::FxForms, weapon: FormId, flash: Option<&str>, own: bool, asked: &mut HashSet<ToReady>) -> Vec<ToReady> {
    let mut out: Vec<ToReady> = Vec::new();
    if let Some(m) = flash {
        let m = fnv_actor::resolve::mesh_path(m);
        out.extend(own.then(|| ToReady::Flash(m.clone(), true)));
        out.push(ToReady::Flash(m, false));
    }
    let set = forms.weapons.get(&weapon).and_then(|w| forms.impact_sets.get(&w.impact_dataset?));
    for (i, impact) in set.into_iter().flatten().flatten().filter_map(|i| Some((i, forms.impacts.get(i)?))) {
        out.extend(impact.model.as_deref().map(|m| ToReady::Impact(fnv_actor::resolve::mesh_path(m))));
        out.extend(forms.decal(impact).map(|_| ToReady::Mark(*i)));
    }
    out.retain(|x| asked.insert(x.clone()));
    out
}

/// Have what the weapons in use draw at their first shot ready before it (module notes): the
/// player's when it comes to hand, another actor's when it is drawn. One thing at a time, a
/// model's file read and prepared on a worker thread, so a weapon drawn in a fight costs no
/// frame a load.
#[allow(clippy::too_many_arguments)]
fn ready_shots(
    mut commands: Commands,
    combat: Res<Combat>,
    sfx: Option<Res<Sfx>>,
    mut models: ModelCtx,
    mut marks: ResMut<Assets<ForwardDecalMaterial<StandardMaterial>>>,
    mut fx: ResMut<ShotFx>,
    mut last: Local<Option<FormId>>,
    drawn: Query<&HeldWeapon, Added<HeldWeapon>>,
    root: Query<Entity, With<WorldRoot>>,
    mut unseen: Query<(Entity, &mut Unseen)>,
    children: Query<&Children>,
    culled: Query<(), (With<Mesh3d>, Without<NoFrustumCulling>)>,
    on: Local<ReadyOn>,
) {
    for (e, mut u) in &mut unseen {
        u.0 = u.0.saturating_sub(1);
        if u.0 == 0 {
            commands.entity(e).try_despawn();
            continue;
        }
        // It stands at the world's origin, wherever the camera looks.
        for shape in children.iter_descendants(e).filter(|&c| culled.contains(c)) {
            commands.entity(shape).try_insert(NoFrustumCulling);
        }
    }
    if !on.0 {
        return;
    }
    let (Some(sfx), Ok(root)) = (sfx, root.single()) else { return };
    let fx = &mut *fx;
    let own = combat.player_weapon().filter(|w| *last != Some(*w));
    if own.is_some() {
        *last = own;
    }
    for (w, own) in own.map(|w| (w, true)).into_iter().chain(drawn.iter().map(|h| (h.weapon, false))) {
        let flash = combat.forms.chain(w, None).and_then(|c| combat.forms.projectiles.get(&c.projectile?)).filter(|p| p.has("Muzzle Flash")).and_then(|p| p.muzzle_flash_model.as_deref());
        fx.to_ready.extend(first_shot(&sfx.forms, w, flash, own, &mut fx.asked));
    }
    let Some(next) = fx.to_ready.front() else { return };
    let t0 = std::time::Instant::now();
    if let ToReady::Impact(path) | ToReady::Flash(path, _) = next {
        if !models.models_ready([(path.as_str(), &[][..])]) {
            return;
        }
    }
    let Some(next) = fx.to_ready.pop_front() else { return };
    let place = Transform::from_scale(Vec3::splat(UNSEEN_SCALE));
    let holder = match &next {
        ToReady::Impact(path) => load(&mut models, fx, "impact", path).map(|pm| spawn_still(&mut commands, root, &pm, place, path)),
        ToReady::Flash(path, first) => load(&mut models, fx, "muzzle flash", path).map(|pm| {
            let pm = if *first { fx.first_person(path, &pm, &mut models.materials) } else { pm };
            spawn_still(&mut commands, root, &pm, place, path)
        }),
        ToReady::Mark(i) => sfx.forms.impacts.get(i).and_then(|i| sfx.forms.decal(i)).and_then(|of| crate::decals::unseen_mark(&mut commands, &mut models, &mut marks, of, root, place)),
    };
    let Some(holder) = holder else { return };
    commands.entity(holder).insert(Unseen(UNSEEN_FRAMES));
    let spent = t0.elapsed().as_secs_f64() * 1000.0;
    match next {
        ToReady::Impact(_) => fx.ready.0 += 1,
        ToReady::Flash(..) => fx.ready.1 += 1,
        ToReady::Mark(_) => fx.ready.2 += 1,
    }
    fx.ready_ms = (fx.ready_ms.0.max(spent), fx.ready_ms.1 + spent);
}

/// The model `pm` playing its effect clip, if it has one, and emitting nothing.
fn spawn_still(commands: &mut Commands, parent: Entity, pm: &Arc<PreparedModel>, place: Transform, source: &str) -> Entity {
    let pm = without_addons(pm);
    match pm.rig.as_ref().and_then(|r| Some((r, r.effect.as_ref()?))) {
        Some((rig, clip)) => spawn_rig(commands, parent, &pm, rig, clip, place, source, None).0,
        None => spawn_model(commands, parent, &pm, place, None),
    }
}

/// Muzzle flashes: one for each shot fired, gone after their time.
#[allow(clippy::too_many_arguments)]
fn flash(
    mut commands: Commands,
    time: Res<Time>,
    mut fired: MessageReader<ShotFired>,
    combat: Res<Combat>,
    body: Option<Res<PlayerBody>>,
    world: Option<Res<WorldData>>,
    mut models: ModelCtx,
    mut fx: ResMut<ShotFx>,
    mut flash_lights: Query<(&mut FlashLight, &mut PointLight)>,
    root: Query<Entity, With<WorldRoot>>,
    muzzles: Query<(Entity, &Muzzle, &GlobalTransform)>,
    mut told: Local<HashSet<fnv_sim::FormId>>,
    script: Option<Res<nvf_play::script::ScriptState>>,
) {
    let dt = time.delta_secs();
    for (mut f, mut l) in &mut flash_lights {
        f.age += dt;
        l.intensity = f.full * flash_light_share(f.age, f.life);
    }
    for shot in fired.read() {
        let Some(p) = combat.forms.projectiles.get(&shot.projectile) else { continue };
        let (true, Some(model)) = (p.has("Muzzle Flash"), p.muzzle_flash_model.as_deref()) else { continue };
        // The player's at the held weapon's muzzle (no body, no `ProjectileNode`: no
        // flash); another actor's at its weapon's muzzle marker, else where its shot left
        // (game space, under the world root), +y along the shot (module notes).
        let player = shot.shooter == fnv_sim::FormId::PLAYER_REF;
        let marker = (!player).then(|| muzzles.iter().find(|(_, m, _)| m.reference == shot.shooter.0)).flatten();
        let place = if player {
            body.as_deref().and_then(PlayerBody::muzzle_entity).map(|m| (m, Transform::IDENTITY))
        } else if let Some((m, _, _)) = marker {
            Some((m, Transform::IDENTITY))
        } else {
            let along = |d: [f32; 3]| Quat::from_rotation_arc(Vec3::Y, Vec3::from_array(d).normalize_or(Vec3::Y));
            shot.at.zip(root.single().ok()).map(|(at, r)| (r, Transform::from_translation(Vec3::from_array(at)).with_rotation(shot.dir.map_or(Quat::IDENTITY, along))))
        };
        let Some((parent, place)) = place else { continue };
        let Some(mut pm) = load(&mut models, &mut fx, "muzzle flash", model) else { continue };
        // At the first-person weapon's muzzle it is drawn in front of the world as the
        // weapon is (`NifSurface::first_person`), else the barrel hid it.
        if player && body.as_deref().is_some_and(PlayerBody::first_person_drawn) {
            pm = fx.first_person(model, &pm, &mut models.materials);
            fx.first_person_flashes += 1;
        }
        let (holder, _) = spawn_effect(&mut commands, &mut fx, parent, &pm, place, model, false, None);
        // Made after this frame's flashes were aged: it is drawn this frame whatever
        // its duration, and goes in the first frame its time is up.
        commands.entity(holder).insert((Flash { left: p.muzzle_flash_duration }, crate::particles::ModelEmitter::new(fnv_actor::resolve::mesh_path(model))));
        fx.flashes += 1;
        match (player, marker) {
            (true, _) => {}
            (false, Some(_)) => fx.actor_flashes_muzzle += 1,
            (false, None) => fx.actor_flashes_at_shot += 1,
        }
        // Once an actor: how near the flash is to where the shot left and how far its
        // length (the marker's +y, game space as the world root's turn alone) is turned
        // from the shot (the marker as last frame left it).
        if let (Some((_, _, g)), Some(at), Some(dir), true) = (marker, shot.at, shot.dir, told.insert(shot.shooter)) {
            let off = crate::world::bevy_to_game(g.translation()).distance(Vec3::from_array(at));
            let angle = crate::world::bevy_to_game(g.affine().matrix3.y_axis.into()).normalize_or_zero().angle_between(Vec3::from_array(dir).normalize_or(Vec3::Y)).to_degrees();
            info!("shot fx: {} muzzle flash at its weapon's muzzle, {off:.1} units from where the shot left, its length {angle:.0} degrees off the shot", shot.shooter);
        }
        // The flash's light: the LIGH's colour, brightness and radius; none while a
        // script's DisableMuzzleFlashLights turns this shooter's off (`fnv_extender::nvse_jg10`).
        let lit = script.as_deref().and_then(|s| s.rt.as_ref()).is_none_or(|rt| rt.game.muzzle_light_on(shot.shooter));
        let light = p.muzzle_flash_light.filter(|_| lit).zip(world.as_deref()).and_then(|(id, w)| fnv_world::lighting::light_data(w.lo, w.schema, id.0));
        if let Some(l) = light.filter(|l| l.radius > 0.0) {
            let color = crate::lights::display_color(l.color.map(|b| b as f32 / 255.0));
            let intensity = crate::lights::lumens(l.fade.max(0.0), crate::sky::light_unit());
            // It casts lamp shadows when the ALC shadows row is on (`crate::light_shadows`);
            // the flash's own shapes are `NotShadowCaster` (`spawn_effect`).
            commands.entity(holder).with_child((
                PointLight { color, intensity: 0.0, range: l.radius, shadow_maps_enabled: false, ..default() },
                FlashLight { full: intensity, life: p.muzzle_flash_duration, age: 0.0 },
                Transform::IDENTITY,
                ShadowSource(SourceKind::MuzzleFlash),
            ));
            fx.lights += 1;
        }
    }
}

/// The projectiles in flight: each one's PROJ model where combat says it is drawn.
#[allow(clippy::too_many_arguments)]
fn draw_flying(
    mut commands: Commands,
    visuals: Res<ShotVisuals>,
    combat: Res<Combat>,
    mut fx: ResMut<ShotFx>,
    mut models: ModelCtx,
    root: Query<Entity, With<WorldRoot>>,
    mut transforms: Query<&mut Transform>,
    fading: Query<&Fade>,
    mut materials: Query<&mut RigMaterials>,
    sfx: Option<Res<Sfx>>,
) {
    let Ok(world_root) = root.single() else { return };
    let fx = &mut *fx;
    for v in &visuals.flying {
        let dir = Vec3::from_array(v.dir);
        let known = fx.flying.get(&v.id).copied();
        let beam_end = known.flatten().and_then(|k| k.1);
        // A model is not shown until it has flown its own length behind it: a tracer's
        // streak (220 units behind the bullet) would otherwise run back through the gun
        // and the shooter in its first frame [design].
        let out = |tail: f32| if v.beam.is_some() || v.travelled >= tail { Visibility::Inherited } else { Visibility::Hidden };
        let place = |beam_end: Option<f32>| Transform {
            translation: Vec3::from_array(v.pos),
            rotation: flight_rotation(dir),
            scale: match (v.beam, beam_end) {
                (Some(len), Some(end)) if end > 0.0 => Vec3::new(1.0, len / end, 1.0),
                _ => Vec3::ONE,
            },
        };
        match known {
            Some(Some((e, _, tail))) => {
                if let Ok(mut t) = transforms.get_mut(e) {
                    *t = place(beam_end);
                }
                commands.entity(e).try_insert(out(tail));
                if let Some(mut m) = fading.get(e).ok().filter(|f| !f.own).and_then(|f| materials.get_mut(f.root).ok()) {
                    fade_beam(fx, &mut m, v);
                }
            }
            Some(None) => {}
            None => {
                let p = combat.forms.projectiles.get(&v.projectile);
                let model = p.and_then(|p| p.model.as_deref());
                let pm = model.and_then(|m| load(&mut models, fx, "projectile", m));
                let spawned = pm.map(|pm| {
                    let end = pm.nodes.iter().find(|n| n.name.as_deref().is_some_and(|x| x.eq_ignore_ascii_case("BeamEnd"))).map(|n| n.local.translation.y);
                    debug!(
                        "shot fx: {} drawn at ({:.1}, {:.1}, {:.1}){}",
                        p.and_then(|p| p.edid.as_deref()).unwrap_or("?"),
                        v.pos[0],
                        v.pos[1],
                        v.pos[2],
                        v.beam.map_or(String::new(), |l| format!(", a beam {l:.0} units long"))
                    );
                    let tail = pm.bounds.map_or(0.0, |(lo, _)| (-lo.y).max(0.0));
                    let stands = p.and_then(|p| flame_secs(p, &pm, model.unwrap_or_default(), sfx.as_deref(), &mut models)).filter(|_| v.beam.is_none());
                    let mut placed = place(end);
                    if stands.is_some() {
                        placed.translation = left_from(v);
                    }
                    // Once a PROJ: the way its model points against the shot's (smoke
                    // `missile-shot-one-model`, #2470).
                    if fx.headed.insert(v.projectile) {
                        let off = (placed.rotation * Vec3::Y).angle_between(dir.normalize_or(Vec3::Y)).to_degrees();
                        info!(
                            "shot fx: projectile {} {} drawn along its flight: its +y {off:.1} degrees off the shot's direction, its long axis {}",
                            p.and_then(|p| p.edid.as_deref()).unwrap_or("?"),
                            fnv_actor::resolve::mesh_path(model.unwrap_or_default()),
                            long_axis(pm.bounds)
                        );
                        if let Some(secs) = stands {
                            info!("shot fx: projectile {} is a flame: it stands at the muzzle for one pass of its emitters, {secs:.3} s", p.and_then(|p| p.edid.as_deref()).unwrap_or("?"));
                        }
                    }
                    let (e, _) = spawn_effect(&mut commands, fx, world_root, &pm, placed, model.unwrap_or_default(), v.beam.is_some(), None);
                    // Its own particle systems too (the flamer's flame strips, the laser's
                    // sparks; particles.md §6.2).
                    let seen = if stands.is_some() { Visibility::Inherited } else { out(tail) };
                    commands.entity(e).insert((seen, crate::particles::ModelEmitter::new(fnv_actor::resolve::mesh_path(model.unwrap_or_default()))));
                    // A flame goes when its own time is up, as a flash does.
                    if let Some(left) = stands {
                        commands.entity(e).insert(Flash { left });
                        crate::particles::emit_once(&mut commands, e);
                        fx.flames += 1;
                    }
                    (e, end, tail, stands.is_some())
                });
                match spawned {
                    Some(_) => fx.projectiles += 1,
                    None => fx.no_model += 1,
                }
                // A standing flame is no longer the shot's: neither moved nor taken with it.
                fx.flying.insert(v.id, spawned.filter(|s| !s.3).map(|(e, end, tail, _)| (e, end, tail)));
            }
        }
    }
    fx.flying.retain(|id, drawn| {
        let keep = visuals.flying.iter().any(|v| v.id == *id);
        if let (false, Some((e, _, _))) = (keep, drawn) {
            commands.entity(*e).try_despawn();
        }
        keep
    });
}

/// How a projectile's model is turned for its flight (game space): its +y along `dir`
/// [observed: of the models decoded, the missile's, the mini nuke's, the 10mm bullet's,
/// the 25 mm grenade's, the orbital nuke's and the Red Glare's are longest along y (the
/// 40 mm rounds are squat), and the missile's and the orbital nuke's exhaust flames lie
/// behind them at -y; `fnvtool nif decode`, #2470].
fn flight_rotation(dir: Vec3) -> Quat {
    Quat::from_rotation_arc(Vec3::Y, dir.normalize_or(Vec3::Y))
}

/// The axis along which a model's bounds reach farthest (`x`, `y` or `z`), for the log.
fn long_axis(bounds: Option<(Vec3, Vec3)>) -> &'static str {
    let Some((lo, hi)) = bounds else { return "unknown" };
    let e = hi - lo;
    if e.y >= e.x && e.y >= e.z {
        "y"
    } else if e.x >= e.z {
        "x"
    } else {
        "z"
    }
}

/// Shell casings: the WEAP's casing model thrown from the `ShellCasingNode`, falling
/// under the world's gravity, bouncing off what it meets and gone after its time.
#[allow(clippy::too_many_arguments)]
fn casings(
    mut commands: Commands,
    time: Res<Time>,
    mut thrown: MessageReader<CasingFx>,
    sfx: Option<Res<Sfx>>,
    mut phys: ResMut<PhysState>,
    mut models: ModelCtx,
    mut fx: ResMut<ShotFx>,
    root: Query<(Entity, &GlobalTransform), With<WorldRoot>>,
    mut live: Query<(Entity, &mut Casing, &mut Transform)>,
    mut knocks: MessageWriter<PlaySound>,
    body: Option<Res<PlayerBody>>,
    nodes: Query<&GlobalTransform>,
) {
    let dt = time.delta_secs();
    let gravity = phys.world.params.gravity;
    let world_only = casing_filter();
    for (e, mut c, mut t) in &mut live {
        c.left -= dt;
        if c.left <= 0.0 {
            commands.entity(e).try_despawn();
            continue;
        }
        if c.resting {
            continue;
        }
        c.velocity.z -= gravity * dt;
        let step = c.velocity * dt;
        let len = step.length();
        let hit = (len > 1e-4).then(|| phys.ray(t.translation.to_array(), step.to_array(), len, world_only.clone())).flatten();
        match hit {
            Some(h) => {
                let n = Vec3::from_array(h.normal);
                t.translation = Vec3::from_array(h.point) + n * 0.5;
                if let (Some(sound), true) = (c.sound, c.velocity.length() >= CASING_KNOCK && c.knocks < CASING_SOUNDS) {
                    c.knocks += 1;
                    fx.casing_knocks += 1;
                    knocks.write(PlaySound { sound, at: Some(h.point) });
                }
                c.velocity = (c.velocity - 2.0 * c.velocity.dot(n) * n) * CASING_BOUNCE;
                c.spin *= CASING_BOUNCE;
                c.resting = c.velocity.length() < CASING_REST;
            }
            None => t.translation += step,
        }
        if !c.resting {
            t.rotation = Quat::from_scaled_axis(c.spin * dt) * t.rotation;
        }
    }
    let (Some(sfx), Ok((world_root, root_at))) = (sfx, root.single()) else {
        thrown.clear();
        return;
    };
    // The held weapon's `ShellCasingNode` as drawn (last frame's place), under the world
    // root: in first person the arms are drawn through a narrower view than the world's
    // (`player_body::place_lens`), so the node as posed is not where the weapon is seen.
    let seen = body.as_deref().and_then(PlayerBody::casing_entity).and_then(|e| nodes.get(e).ok()).map(|g| root_at.affine().inverse() * g.affine());
    for c in thrown.read() {
        let Some(model) = sfx.forms.weapons.get(&c.weapon).and_then(|w| w.shell_casing_model.as_deref()) else { continue };
        let Some(pm) = load(&mut models, &mut fx, "shell casing", model) else { continue };
        let (point, velocity) = match seen {
            Some(m) => (m.translation.into(), m.transform_vector3(Vec3::Z).normalize_or_zero() * Vec3::from_array(c.velocity).length()),
            None => (Vec3::from_array(c.point), Vec3::from_array(c.velocity)),
        };
        // It tumbles about an axis across its flight [design].
        let spin = velocity.cross(Vec3::Z).normalize_or(Vec3::X) * 12.0;
        let holder = spawn_model(&mut commands, world_root, &pm, Transform::from_translation(point), None);
        let sound = sfx.forms.sounds.iter().find(|(_, s)| s.edid.as_deref() == Some(casing_sound(model))).map(|(&id, _)| id);
        commands.entity(holder).insert(Casing { velocity, spin, left: c.life.max(0.5), resting: false, sound, knocks: 0 });
        fx.casings += 1;
    }
}

/// Emit model `pm`'s particle systems (`path`) and its add-on nodes from `bone` for `left`
/// seconds: starting where the model stands (`place`, game space; `root` the world root's
/// transform) and moving with the bone from there on. In the world, not at the bone's
/// scale. Returns the emitter's entity.
#[allow(clippy::too_many_arguments)]
fn bleed_from(commands: &mut Commands, bone: Entity, bone_at: &GlobalTransform, root: &Transform, pm: &PreparedModel, path: &str, place: Transform, left: f32) -> Entity {
    let rel = bone_at.affine().inverse() * root.compute_affine() * place.compute_affine();
    let emitter = commands.spawn((local(&rel), Visibility::Inherited, Flash { left }, crate::particles::ModelEmitter::new(path), ChildOf(bone))).id();
    // Where the file puts its add-on nodes: a clip that moves one is not followed here.
    let mut at: Vec<Affine3A> = Vec::with_capacity(pm.nodes.len());
    for n in &pm.nodes {
        let m = n.parent.map_or(Affine3A::IDENTITY, |p| at[p]) * n.local;
        at.push(m);
        if let Some(index) = n.addon {
            commands.spawn((local(&m), Visibility::Inherited, crate::particles::AddonEmitter::new(index), ChildOf(emitter)));
        }
    }
    emitter
}

/// `pm` with no emitting add-on nodes: a stump's effect, whose bone emits them
/// ([`bleed_from`]).
fn without_addons(pm: &Arc<PreparedModel>) -> Arc<PreparedModel> {
    if pm.nodes.iter().all(|n| n.addon.is_none()) {
        return pm.clone();
    }
    let mut still = (**pm).clone();
    for n in &mut still.nodes {
        n.addon = None;
    }
    Arc::new(still)
}

/// How long an impact's model stays and gives off particles. One whose puff comes from its
/// add-on nodes: for its own clip's length (`clip` seconds, 0: none) [observed:
/// p97b_impact_dirt_still_10052, p97c_impact_con_still_10052, p97d_impact_wood_still_10052],
/// which the record's `duration` neither cuts nor stretches [observed:
/// p84a_sword_impact_dust_10052]. Any other: the record's duration
/// [documented: xEdit IPCT "Effect - Duration"]. docs/spec-notes/particles.md §2 (#10052).
fn impact_secs(pm: &PreparedModel, clip: f32, duration: f32) -> f32 {
    if clip > 0.0 && pm.nodes.iter().any(|n| n.addon.is_some()) { clip } else { duration }
}

/// Impact effects: the IPCT's model where a shot landed, for [`impact_secs`].
fn impacts(
    mut commands: Commands,
    mut landed: MessageReader<ImpactFx>,
    sfx: Option<Res<Sfx>>,
    mut models: ModelCtx,
    mut fx: ResMut<ShotFx>,
    root: Query<(Entity, &Transform), With<WorldRoot>>,
    bones: Query<&GlobalTransform>,
) {
    let (Some(sfx), Ok((world_root, root_place))) = (sfx, root.single()) else {
        landed.clear();
        return;
    };
    for hit in landed.read() {
        // A blood splatter on the world behind a shot actor is a decal only (`decals`).
        if hit.splatter {
            continue;
        }
        // An actor flagged No Blood Spray shows none (docs/spec-notes/actor-flags.md §2).
        if hit.no_spray {
            fx.no_spray += 1;
            continue;
        }
        let Some(i) = sfx.forms.impacts.get(&hit.impact) else { continue };
        let Some((model, pm)) = i.model.as_deref().and_then(|m| Some((m, load(&mut models, &mut fx, "impact", m)?))) else { continue };
        let (normal, dir) = (Vec3::from_array(hit.normal).normalize_or(Vec3::Z), Vec3::from_array(hit.dir).normalize_or(Vec3::NEG_Z));
        let along = match i.orientation.as_deref() {
            Some("Projectile Vector") => dir,
            Some("Projectile Reflection") => (dir - 2.0 * dir.dot(normal) * normal).normalize_or(normal),
            _ => normal,
        };
        let place = Transform { translation: Vec3::from_array(hit.point), rotation: Quat::from_rotation_arc(Vec3::Z, along), scale: Vec3::ONE };
        // Its own particle systems, if any (the debris of an explosion's dirt impact).
        let path = fnv_actor::resolve::mesh_path(model);
        let left = impact_secs(&pm, clip_secs(&pm), i.effect_duration);
        if let Some((bone, at)) = hit.stump.and_then(|b| Some((b, bones.get(b).ok()?))) {
            let (holder, _) = spawn_effect(&mut commands, &mut fx, world_root, &without_addons(&pm), place, model, false, None);
            commands.entity(holder).insert(Flash { left });
            bleed_from(&mut commands, bone, at, root_place, &pm, &path, place, left);
        } else {
            let (holder, _) = spawn_effect(&mut commands, &mut fx, world_root, &pm, place, model, false, Some(left));
            commands.entity(holder).insert((Flash { left }, crate::particles::ModelEmitter::new(path)));
        }
        fx.impacts += 1;
    }
}

/// How many times its file's size an explosion's model is drawn: its record's blast radius
/// (`radius`) over the distance of the model's `BlastRadiusNode` from its origin (`node`;
/// `nvf_assets::model::blast_radius_node`) [observed: the original,
/// p95b_explosion_size_in_the_air_10168, two models at two radii each, and
/// p121a_mini_nuke_size_10168; drawn so, a missile's and a mini nuke's blast are near the
/// widths seen there, 2026-12-27; #10168, explosion-effects.md §11].
/// A model without the node and a record without a radius stay as they are, and so does a
/// node within a unit of the origin, which measures nothing [design].
fn blast_scale(radius: f32, node: Option<f32>) -> f32 {
    match node {
        Some(at) if at >= 1.0 && radius > 0.0 && (radius / at).is_finite() => radius / at,
        _ => 1.0,
    }
}

/// How long an explosion's model whose clip is `length` seconds (0: none) stays.
fn explosion_secs(length: f32) -> f32 {
    if length > 0.0 { length } else { EXPLOSION_SECS }
}

/// Explosions: the EXPL's model playing its sequence and emitting its particle systems,
/// its light fading, and its image space modifier for an eye within its radius.
#[allow(clippy::too_many_arguments)]
fn explosions(
    mut commands: Commands,
    time: Res<Time>,
    mut boom: MessageReader<ExplosionFx>,
    (sfx, combat, mut screen): (Option<Res<Sfx>>, Res<Combat>, Option<ResMut<crate::imagespace::ScreenModifiers>>),
    tweaks: Option<Res<nvf_play::tweaks::TweakSettings>>,
    world: Option<Res<WorldData>>,
    mut models: ModelCtx,
    mut fx: ResMut<ShotFx>,
    root: Query<(Entity, &Transform), With<WorldRoot>>,
    camera: Query<&GlobalTransform, With<nvf_play::PlayerCamera>>,
    mut lights: Query<(Entity, &mut FadingLight, &mut PointLight)>,
    bones: Query<&GlobalTransform>,
) {
    let dt = time.delta_secs();
    for (e, mut f, mut l) in &mut lights {
        f.age += dt;
        let k = 1.0 - f.age / EXPLOSION_LIGHT_SECS;
        if k <= 0.0 {
            commands.entity(e).try_despawn();
        } else {
            l.intensity = f.full * k;
        }
    }
    let (Some(sfx), Ok((world_root, root_place))) = (sfx, root.single()) else {
        boom.clear();
        return;
    };
    // The eye in game space.
    let eye = camera.single().ok().map(|c| root_place.compute_affine().inverse().transform_point3(c.translation()));
    for b in boom.read() {
        let Some(x) = sfx.forms.explosions.get(&b.explosion) else { continue };
        // One that went off in or by water shows only the water thrown up (its own
        // model and light are not drawn; its screen effect still plays).
        let model = match b.look {
            ExplosionLook::Own => x.model.as_deref(),
            ExplosionLook::Hidden => None,
            ExplosionLook::WaterSurface => Some(WATER_SURFACE_EXPLOSION),
        };
        match b.look {
            ExplosionLook::Hidden => fx.explosions_in_water += 1,
            ExplosionLook::WaterSurface => fx.water_surfaces += 1,
            ExplosionLook::Own => {}
        }
        let turn = b.turn.filter(|_| b.look == ExplosionLook::Own);
        let world_up = b.look == ExplosionLook::WaterSurface || combat.forms.explosions.get(&b.explosion).is_some_and(|s| s.flags.iter().any(|f| f == WORLD_ORIENTATION));
        let place = Transform::from_translation(Vec3::from_array(b.point)).with_rotation(explosion_rotation(world_up, turn, b.normal));
        if let Some(a) = turn {
            let [x, y, z] = a.map(f32::to_degrees);
            let name = combat.forms.explosions.get(&b.explosion).and_then(|s| s.edid.as_deref()).unwrap_or("?");
            if world_up {
                info!("shot fx: explosion {name} always uses the world's orientation: upright, not turned ({x:.1}, {y:.1}, {z:.1}) deg as the reference it was placed at");
            } else {
                info!("shot fx: explosion {name} turned ({x:.1}, {y:.1}, {z:.1}) deg as the reference it was placed at");
                fx.explosions_placed_turned += 1;
            }
        } else if !world_up && b.normal.is_some() && b.look == ExplosionLook::Own {
            fx.explosions_aligned += 1;
        }
        let (holder, length) = match model.and_then(|m| load(&mut models, &mut fx, "explosion", m).map(|pm| (m, pm))) {
            Some((m, pm)) => {
                let path = fnv_actor::resolve::mesh_path(m);
                // A water surface thrown up is our own choice of model, not the record's.
                let stats = combat.forms.explosions.get(&b.explosion).filter(|_| b.look == ExplosionLook::Own);
                let scale = stats.map_or(1.0, |s| blast_scale(s.radius, nvf_assets::model::blast_radius_node(&pm.nodes)));
                let place = place.with_scale(Vec3::splat(scale));
                if scale != 1.0 && fx.reported.insert(format!("{path} as {}", b.explosion)) {
                    let name = stats.and_then(|s| s.edid.as_deref()).unwrap_or("?");
                    info!("shot fx: explosion {name} drawn at {scale:.2} times the size of {path}, by its blast radius");
                }
                if let Some((bone, at)) = b.stump.and_then(|s| Some((s, bones.get(s).ok()?))) {
                    let (h, length) = spawn_effect(&mut commands, &mut fx, world_root, &without_addons(&pm), place, m, false, None);
                    let emitter = bleed_from(&mut commands, bone, at, root_place, &pm, &path, place, explosion_secs(length));
                    crate::particles::size_emitters(&mut commands, emitter, scale);
                    (h, length)
                } else {
                    let (h, length) = spawn_effect(&mut commands, &mut fx, world_root, &pm, place, m, false, None);
                    commands.entity(h).insert(crate::particles::ModelEmitter::new(path));
                    crate::particles::size_emitters(&mut commands, h, scale);
                    (h, length)
                }
            }
            None => (commands.spawn((place, Visibility::Inherited, ChildOf(world_root))).id(), 0.0),
        };
        commands.entity(holder).insert(Flash { left: explosion_secs(length) });
        if b.look == ExplosionLook::Own {
            fx.explosions += 1;
        }
        // Its image space modifier, seen from within its image-space radius ("IS Radius:
        // Radius of the area that will see the ImageSpace effect" [documented: GECK wiki
        // Explosion]), at full strength [hypothesis: the IMAD's keys have no distance in
        // them; nothing says the effect weakens towards the edge].
        let stats = combat.forms.explosions.get(&b.explosion);
        if let (Some(s), Some(eye), Some(screen)) = (stats, eye, screen.as_deref_mut()) {
            // The player's tweak leaves out the blur of a blast in the face [design: docs/design/tweaks.md].
        let blur_off = tweaks.as_ref().is_some_and(|t| t.no_explosion_blur);
        if let Some(imod) = s.image_space_modifier.filter(|_| !blur_off && eye.distance(Vec3::from_array(b.point)) <= s.is_radius) {
                screen.play(imod.0, time.elapsed_secs());
                fx.screen_effects += 1;
            }
        }
        let light = x.light.filter(|_| b.look == ExplosionLook::Own).zip(world.as_deref()).and_then(|(id, w)| fnv_world::lighting::light_data(w.lo, w.schema, id.0));
        if let Some(l) = light.filter(|l| l.radius > 0.0) {
            let color = crate::lights::display_color(l.color.map(|b| b as f32 / 255.0));
            let intensity = crate::lights::lumens(l.fade.max(0.0), crate::sky::light_unit());
            // Above the point, so the ground it went off on is lit [design].
            commands.spawn((
                PointLight { color, intensity, range: l.radius, shadow_maps_enabled: false, ..default() },
                FadingLight { full: intensity, age: 0.0 },
                Transform::from_translation(Vec3::from_array(b.point) + Vec3::Z * 32.0),
                ChildOf(world_root),
                // ALC shadows (`crate::light_shadows`); its model's shapes cast none.
                ShadowSource(SourceKind::Explosion),
            ));
        }
    }
}

/// The maximum temporary effect lifetime on the game clock (ext-itr.md).
const MAX_TEMP_PARTICLE_SECONDS: f64 = 86_400.0;

#[derive(Component)]
struct TempParticleExpiry(f64);

/// Play the script's temporary NIF using the shot effect models and emitters.
fn temp_particles(
    mut commands: Commands,
    time: Res<Time>,
    effects: Query<(Entity, &TempParticleExpiry)>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    mut models: ModelCtx,
    mut fx: ResMut<ShotFx>,
    root: Query<Entity, With<WorldRoot>>,
) {
    let now = time.elapsed_secs_f64();
    for (entity, expiry) in &effects {
        if now >= expiry.0 {
            commands.entity(entity).try_despawn();
        }
    }
    let (Ok(root), Some(rt)) = (root.single(), script.as_deref_mut().and_then(|st| st.rt.as_mut())) else { return };
    for request in rt.game.take_temp_particle_requests() {
        let path = &request.nif_path;
        let Some(model) = load(&mut models, &mut fx, "temporary particle", path) else { continue };
        let normal = Vec3::from_array(request.normal).normalize_or(Vec3::Z);
        let place = Transform::from_translation(Vec3::from_array(request.position))
            .with_rotation(Quat::from_rotation_arc(Vec3::Z, normal))
            .with_scale(Vec3::splat(request.scale));
        let (holder, _) = spawn_effect(&mut commands, &mut fx, root, &model, place, path, false, None);
        let duration = f64::from(request.duration).clamp(0.0, MAX_TEMP_PARTICLE_SECONDS);
        commands.entity(holder).insert((TempParticleExpiry(now + duration), crate::particles::ModelEmitter::new(path.clone())));
    }
}

fn age_flashes(mut commands: Commands, time: Res<Time>, mut flashes: Query<(Entity, &mut Flash)>) {
    for (entity, mut flash) in &mut flashes {
        flash.left -= time.delta_secs();
        if flash.left <= 0.0 {
            commands.entity(entity).try_despawn();
        }
    }
}

/// EXPL DATA flag 1 [documented: schema combat.json, xEdit EXPL].
pub const WORLD_ORIENTATION: &str = "Always Uses World Orientation";

/// How an explosion's model is turned (game space): upright when it always uses the
/// world's orientation; as the reference a script placed it at when that one is turned
/// (`turn`, its angles; #10059); else its +z along the ground's normal (the shortest turn
/// from up), upright when no ground was found.
pub fn explosion_rotation(world_up: bool, turn: Option<[f32; 3]>, normal: Option<[f32; 3]>) -> Quat {
    if let Some(angles) = turn.filter(|_| !world_up) {
        // The reference's matrix is row by row.
        return Quat::from_mat3(&Mat3::from_cols_array(&fnv_world::transform::ref_rotation(angles)).transpose());
    }
    match normal.map(Vec3::from_array).filter(|n| !world_up && n.length_squared() > 1e-6) {
        Some(n) => Quat::from_rotation_arc(Vec3::Z, n.normalize()),
        None => Quat::IDENTITY,
    }
}

fn report(mut exit: MessageReader<AppExit>, fx: Res<ShotFx>) {
    if exit.read().last().is_some() && fx.flashes + fx.projectiles + fx.no_model > 0 {
        info!(
            "shot fx: {} muzzle flashes ({} with a light), {} projectile models drawn, {} projectiles without a model, {} shell casings, {} impact effects, {} explosions, {} casing knocks heard",
            fx.flashes, fx.lights, fx.projectiles, fx.no_model, fx.casings, fx.impacts, fx.explosions, fx.casing_knocks
        );
        if fx.flames > 0 {
            info!("shot fx: {} flames stood at the muzzle", fx.flames);
        }
        info!("shot fx: {} effect models played their own animation, {} explosion screen effects", fx.animated, fx.screen_effects);
        let (impacts, flashes, marks) = fx.ready;
        if impacts + flashes + marks > 0 {
            info!(
                "shot fx: {impacts} impact models made ready before a hit, {flashes} muzzle flashes, {marks} marks (model files read on worker threads; in the frame {:.2} ms at most for one, {:.2} ms in all)",
                fx.ready_ms.0, fx.ready_ms.1
            );
        }
        if fx.explosions > 0 {
            info!("shot fx: {} explosions turned to the ground under them, {} upright", fx.explosions_aligned, fx.explosions - fx.explosions_aligned - fx.explosions_placed_turned);
            if fx.explosions_placed_turned > 0 {
                info!("shot fx: {} explosions turned as the reference they were placed at", fx.explosions_placed_turned);
            }
        }
        if fx.explosions_in_water + fx.water_surfaces > 0 {
            info!("shot fx: {} explosions in water drawn as {} water surfaces thrown up", fx.explosions_in_water, fx.water_surfaces);
        }
        if fx.no_spray > 0 {
            info!("shot fx: {} impacts on actors flagged No Blood Spray not shown", fx.no_spray);
        }
        if fx.actor_flashes_muzzle + fx.actor_flashes_at_shot > 0 {
            info!("shot fx: other actors' muzzle flashes: {} at their weapon's muzzle, {} where the shot left (no muzzle node)", fx.actor_flashes_muzzle, fx.actor_flashes_at_shot);
        }
        if fx.first_person_flashes > 0 {
            info!("shot fx: {} muzzle flashes drawn in front of the world with the first-person weapon", fx.first_person_flashes);
        }
        if fx.beams_animated > 0 {
            info!("shot fx: {} beams played their own animation, {} faded out over their fade duration", fx.beams_animated, fx.beams_faded);
        }
    }
}

#[cfg(test)]
#[path = "shot_fx/temp_particle_tests.rs"]
mod temp_particle_tests;

#[cfg(test)]
#[path = "shot_fx/stump_tests.rs"]
mod stump_tests;

#[cfg(test)]
mod tests {
    use super::*;

    /// #10406: what a weapon's first shot draws is asked for once, whichever weapon names it.
    #[test]
    fn what_a_first_shot_draws_is_asked_for_once() {
        use fnv_combat::fx::{DecalData, FxForms, Impact, TextureSet, WeaponFx};
        let mut forms = FxForms::default();
        let impact = |m: Option<&str>, t: Option<u32>| Impact { model: m.map(str::to_string), texture_set: t.map(FormId), decal: Some(DecalData::default()), ..Default::default() };
        forms.texture_sets.insert(FormId(5), TextureSet { diffuse: Some("hole.dds".into()), ..Default::default() });
        forms.impacts.insert(FormId(1), impact(Some("Effects\\Stone.nif"), Some(5)));
        forms.impacts.insert(FormId(2), impact(Some("effects\\wood.nif"), None));
        forms.impacts.insert(FormId(3), impact(None, None));
        // Two materials share an impact, another names its model in other letters.
        forms.impacts.insert(FormId(4), impact(Some("effects\\stone.nif"), None));
        let mut set = [None; 12];
        set[..5].copy_from_slice(&[Some(FormId(1)), Some(FormId(1)), Some(FormId(2)), Some(FormId(3)), Some(FormId(4))]);
        forms.impact_sets.insert(FormId(10), set);
        for w in [20, 21] {
            forms.weapons.insert(FormId(w), WeaponFx { impact_dataset: Some(FormId(10)), ..Default::default() });
        }
        let path = fnv_actor::resolve::mesh_path;
        let (stone, wood, flash) = (path("effects\\stone.nif"), path("effects\\wood.nif"), path("effects\\flash.nif"));
        let mut asked = HashSet::new();
        let want = [ToReady::Flash(flash.clone(), true), ToReady::Flash(flash, false), ToReady::Impact(stone), ToReady::Mark(FormId(1)), ToReady::Impact(wood)];
        assert_eq!(first_shot(&forms, FormId(20), Some("effects\\flash.nif"), true, &mut asked), want);
        assert!(first_shot(&forms, FormId(21), Some("Effects\\Flash.nif"), false, &mut asked).is_empty());
        assert!(first_shot(&forms, FormId(99), None, true, &mut asked).is_empty());
    }

    #[test]
    fn a_muzzle_flash_light_comes_up_and_goes_down_without_a_jump() {
        // ED-E's laser: 0.14 s (#3785). Dark at the start and the end, full at the top.
        let life = 0.14;
        assert_eq!(flash_light_share(0.0, life), 0.0);
        assert!((flash_light_share(life * FLASH_LIGHT_RISE, life) - 1.0).abs() < 1e-5);
        assert!(flash_light_share(life, life) < 1e-5);
        // No step between frames at 60 frames a second larger than a fair share of it.
        let mut last = 0.0;
        for i in 1..=9 {
            let s = flash_light_share(i as f32 / 60.0, life);
            assert!((s - last).abs() <= 0.75, "frame {i}: {last} -> {s}");
            last = s;
        }
        assert_eq!(flash_light_share(0.05, 0.0), 0.0);
    }

    /// #10206, made-up numbers: a flame's model stands for the longest pass of its
    /// emitters where the shot left; every other PROJ's flies.
    #[test]
    fn a_flames_model_stands_where_the_shot_left() {
        let proj = |kind: &str| ProjectileStats { kind: Some(kind.into()), fade_duration: 9.0, ..Default::default() };
        let system = |period: f32, active: Vec<(f32, bool)>| ParticleSystemDef { period, active, ..crate::particles::tests::test_def(None) };
        let on_off = |end: f32| system(end, vec![(0.0, true), (end, false)]);
        let systems = [on_off(0.7), on_off(1.1), system(5.0, Vec::new())];
        assert_eq!(flame_pass(&proj("Flame"), systems.iter()), Some(1.1));
        assert_eq!(flame_pass(&proj("Flame"), systems[2..].iter()), None, "nothing ends it");
        assert_eq!(flame_pass(&proj("Flame"), [].iter()), None);
        assert_eq!(flame_pass(&proj("Beam"), systems.iter()), None);
        assert_eq!(flame_pass(&proj("Missile"), systems.iter()), None);
        // First drawn a frame into its flight (a co-op copy caught up): still the muzzle.
        let v = ShotVisual { id: 1, projectile: FormId(0x55), owner: FormId(0x100), pos: [10.0, 250.0, 5.0], dir: [0.0, 1.0, 0.0], beam: None, travelled: 200.0, strength: 1.0, shot: None };
        assert!(left_from(&v).distance(Vec3::new(10.0, 50.0, 5.0)) < 1e-3);
    }

    /// #10168, made-up numbers: the record's radius over the node's distance; no node, no
    /// radius or a node at the origin leaves the model as it is.
    #[test]
    fn an_explosion_is_drawn_at_the_size_of_its_blast() {
        assert_eq!(blast_scale(300.0, Some(100.0)), 3.0);
        assert_eq!(blast_scale(50.0, Some(100.0)), 0.5);
        for (radius, node) in [(300.0, None), (0.0, Some(100.0)), (-5.0, Some(100.0)), (300.0, Some(0.0)), (f32::NAN, Some(100.0)), (f32::INFINITY, Some(100.0)), (300.0, Some(f32::NAN))] {
            assert_eq!(blast_scale(radius, node), 1.0, "{radius} {node:?}");
        }
    }

    /// #10059: turned as the reference a script placed it at, clockwise seen from above as a
    /// reference's z angle is; a hit's follows the ground; world orientation stays upright.
    #[test]
    fn a_placed_explosion_is_turned_as_its_reference() {
        use std::f32::consts::FRAC_PI_2;
        let slope = Some([0.6, 0.0, 0.8]);
        let turned = explosion_rotation(false, Some([0.0, 0.0, FRAC_PI_2]), slope);
        assert!((turned * Vec3::X).abs_diff_eq(Vec3::NEG_Y, 1e-5), "{}", turned * Vec3::X);
        assert!((turned * Vec3::Y).abs_diff_eq(Vec3::X, 1e-5));
        assert!((turned * Vec3::Z).abs_diff_eq(Vec3::Z, 1e-5), "not the ground's normal");
        // All three angles: as the reference itself is drawn.
        let angles = [0.3, -0.2, 1.1];
        let m = fnv_world::transform::ref_rotation(angles);
        let v = explosion_rotation(false, Some(angles), None) * Vec3::new(1.0, 2.0, 3.0);
        let row = |i: usize| m[i * 3] + 2.0 * m[i * 3 + 1] + 3.0 * m[i * 3 + 2];
        assert!(v.abs_diff_eq(Vec3::new(row(0), row(1), row(2)), 1e-4), "{v}");
        // No reference's angles: the ground's normal, and upright without ground.
        assert!((explosion_rotation(false, None, slope) * Vec3::Z).abs_diff_eq(Vec3::new(0.6, 0.0, 0.8), 1e-5));
        assert_eq!(explosion_rotation(false, None, None), Quat::IDENTITY);
        // "Always Uses World Orientation": upright whatever it was placed at.
        assert_eq!(explosion_rotation(true, Some([0.0, 0.0, FRAC_PI_2]), slope), Quat::IDENTITY);
    }

    #[test]
    fn a_flying_model_points_its_plus_y_along_the_shot() {
        // Level, up, down, straight back and a slant: the missile's nose (+y) goes the
        // way the shot goes, never across it (#2470).
        for d in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::NEG_Z, Vec3::NEG_Y, Vec3::new(-3.0, 4.0, 1.5)] {
            let along = flight_rotation(d) * Vec3::Y;
            assert!(along.angle_between(d.normalize()) < 1e-3, "{d}: {along}");
        }
        // No direction: as built.
        assert!((flight_rotation(Vec3::ZERO) * Vec3::Y).abs_diff_eq(Vec3::Y, 1e-6));
    }

    #[test]
    fn the_long_axis_of_a_model() {
        // MLProjectile.NIF's bounds, flame included (`fnvtool nif decode`).
        assert_eq!(long_axis(Some((Vec3::new(-5.7, -55.7, -5.9), Vec3::new(5.7, 12.7, 5.9)))), "y");
        assert_eq!(long_axis(Some((Vec3::new(-9.0, -1.0, -1.0), Vec3::new(9.0, 1.0, 1.0)))), "x");
        assert_eq!(long_axis(Some((Vec3::new(-1.0, -1.0, -4.0), Vec3::new(1.0, 1.0, 4.0)))), "z");
        assert_eq!(long_axis(None), "unknown");
    }
}
