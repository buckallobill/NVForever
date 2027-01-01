//! References a script enables that render streaming never drew.
//!
//! Render streaming (`engine/nvforever/src/world.rs`) skips references that are not
//! enabled at the start of a game (initially disabled with no enable parent, or following
//! a parent in the other state), so `RefVisual` sync can hide what scripts disable but has nothing to show for
//! what they enable (VCG01's Rorschach cards in Doc Mitchell's house, enabled by Doc's
//! lines). While scripts run, this module draws those references itself when the
//! simulation says they are present, the way `dropped.rs` draws created references: the
//! base form's model at the reference's pose (the simulation's, if a script moved it),
//! as children of the cell's `RenderCell` entity, with `RefVisual` on each mesh entity
//! (crosshair bounds and visual sync see them like any other). Collision follows from
//! `RefChanged` (`phys.rs` restores a reference's collision when it becomes present).
//! One that physics then moves (the tutorial's bottles, shot off their fence) is drawn
//! where the simulation holds it ([`follow`]; `crate::moved` only moves render
//! streaming's entities, the children of a cell).
//!
//! A posable reference with a fitting `XRGD` (a clutter skeleton) is drawn in its stored
//! pose by the same rule render streaming uses (`crate::clutter_pose::drawn`, issue #2339:
//! the Wild Wasteland refrigerator skeleton, under an initially disabled enable parent,
//! stood upright). Presence comes from the simulation, so a save with the parent already
//! enabled is drawn here, posed, too.
//!
//! A placed reference that a script moved into a loaded cell from one that is not loaded is
//! drawn here too ([`moved_into`], #10949): render streaming draws a reference with the cell
//! the plugins put it in. When that cell loads, render streaming's own takes over.
//!
//! Not drawn here: actors (ACHR/ACRE; `actors.rs` builds them), SpeedTrees, markers, and
//! lights' light sources (only a light's model). The enabled-at-start rule is a copy of
//! world.rs's (`WorldData::enabled`) [coordination: one shared function would keep the
//! two from drifting; docs/design/layer5-play.md].

use crate::clutter_pose::{self, BodyNodes, Posed};
use crate::phys::PhysState;
use crate::script::ScriptState;
use crate::sim::SimState;
use crate::{PlaySet, PlayWorld, RefVisual, RenderCell};
use bevy::math::Affine3A;
use bevy::prelude::*;
use fnv_sim::FormId;
use fnv_world::placed::{base_object, placement, BaseObject, Placement};
use fnv_world::transform::ref_rotation;
use nvf_assets::model::{ModelCtx, PreparedModel};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Base types render streaming draws (world.rs `DRAWN`), without TREE (SpeedTree).
const DRAWN: [&[u8; 4]; 24] = [
    b"STAT", b"SCOL", b"MSTT", b"FURN", b"DOOR", b"CONT", b"ACTI", b"TACT", b"TERM", b"LIGH", b"MISC", b"WEAP", b"AMMO", b"ARMO",
    b"ALCH", b"BOOK", b"NOTE", b"KEYM", b"PWAT", b"IMOD", b"CHIP", b"CCRD", b"CMNY", b"PROJ",
];

/// A reference render streaming leaves out at the start but this module can draw.
#[derive(Debug, Clone)]
struct Dormant {
    placement: Placement,
    path: String,
    /// The base form's record type (whether its `XRGD` can pose it, `clutter_pose::posable`).
    sig: [u8; 4],
}

#[derive(Component, Clone, Copy, Debug)]
pub struct ScriptDrawnRoot(pub u32);

/// A shape drawn here whose colour an external emittance source drives (its shader sets
/// "External_Emittance" and its reference names an XEMI source): the renderer swaps in
/// the driven material (nvforever `emittance.rs`), as render streaming does for
/// references enabled from the start. Without it the Strip's street lamp beams, enabled
/// by script at night, drew white instead of the stripStreetLight colour.
#[derive(Component, Clone, Copy, Debug)]
pub struct WantsEmittance(pub u32);

/// A shape drawn here of a placeable water (PWAT): the renderer draws it with the base's
/// water type (nvforever `water::script_drawn_water`), as render streaming does for one
/// enabled from the start (#9483: the X-17 station's water, enabled by its script, was its
/// model's untextured white disc).
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct WantsWater {
    pub reference: u32,
    /// The PWAT.
    pub base: u32,
    /// The reference's position in game space; `None` in an interior.
    pub exterior: Option<Vec3>,
}

/// [`WantsWater`] for a reference drawn in `cell`; `None` for any other base.
fn wants_water(d: &Dormant, cell: RenderCell) -> Option<WantsWater> {
    let base = d.placement.base.filter(|_| &d.sig == b"PWAT")?;
    let exterior = matches!(cell, RenderCell::Exterior { .. }).then(|| Vec3::from_array(d.placement.position));
    Some(WantsWater { reference: d.placement.form_id, base, exterior })
}

/// The model a [`ScriptDrawnRoot`] draws (archive path): the engine puts the model's
/// particle emitters under the root (`nvforever::particles`, particles.md §7.4).
#[derive(Component, Clone, Debug)]
pub struct ScriptDrawnModel(pub String);

/// What a placed reference's own node hierarchy is posed by, beyond its idle: the one
/// rule render streaming (nvforever world.rs) and this module both draw by, so a
/// reference a script enables is rigged as one enabled from the start (#2420, #9139).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RigRole {
    /// A door that opens in place (no XTEL) and has Open/Close sequences, posed from its
    /// state in `crate::doors` (nvforever `doors::DoorRig`). A container whose model has
    /// them (a locker, a safe) is drawn and timed the same way (`crate::container_anim`),
    /// and so is a terminal whose keyboard and screen come out (`crate::terminal`, #1532).
    /// Teleport doors stay static.
    Door,
    /// An activator with Open/Close or an idle (a radio, a jukebox): its on and off looks
    /// follow its state (nvforever `activators::ActivatorRig`).
    Activator,
}

/// The [`RigRole`] of a reference of a base of record type `sig` whose model has `rig`;
/// `teleport` is whether the placement has XTEL.
pub fn rig_role(sig: &[u8; 4], rig: &nvf_assets::model::Rig, teleport: bool) -> Option<RigRole> {
    match sig {
        b"DOOR" if !teleport && rig.door.is_some() => Some(RigRole::Door),
        b"CONT" | b"TERM" if rig.door.is_some() => Some(RigRole::Door),
        b"ACTI" if rig.door.is_some() || rig.idle.is_some() => Some(RigRole::Activator),
        _ => None,
    }
}

/// On the rig root of a reference drawn here that has a [`RigRole`]: what nvforever
/// needs to attach the door or activator rig it attaches to one render streaming drew
/// (#2420: Ranger Station Charlie's door, enabled with its enable parent, stayed drawn
/// shut while it opened; #9139: the Arlington house radio, enabled by a script, never
/// lit its dial when switched on).
#[derive(Component, Clone, Debug)]
pub struct ScriptDrawnRole {
    pub role: RigRole,
    pub reference: u32,
    /// The base form (an activator's receiver is looked up by it).
    pub base: u32,
    pub path: String,
    /// The rig's node entities by name.
    pub nodes: HashMap<String, Entity>,
    /// ONAM "Open by Default" of the placement.
    pub open_by_default: bool,
}

/// On the rig root of a model drawn here whose rig has named sequences (`Forward`,
/// `Left`, …): its node entities by name, so the engine can play the groups scripts
/// ask for on it as on one render streaming drew (`nvforever::object_anims`). VMS15's
/// rising bomber is enabled by the detonator and then plays `Forward`. A reference a
/// script creates (PlaceAtMe, `crate::dropped`) whose rig has them carries it too
/// (#8293: Mothership Zeta's beam-up effect).
#[derive(Component, Clone, Debug)]
pub struct ScriptDrawnRig {
    pub reference: u32,
    pub path: String,
    pub nodes: HashMap<String, Entity>,
}

/// On the rig root of a moveable static drawn here whose model is loose parts (two or
/// more dynamic Havok bodies and no constraints, `PreparedModel::loose`): its node
/// entities by name, so the engine lets its bodies fall and moves each node with its
/// body (nvforever `wrecks.rs`), as it does a destroyed car's hulk. Calvert Mansion's
/// ceiling planks (Point Lookout, `dlc04fxceilingcrashplanks01.nif`: nine planks, nine
/// bodies) are enabled by the gas cylinder's blast and hung still under the ceiling
/// (#7224): physics holds a placed reference's several dynamic bodies
/// (`phys::prepare::hold_jointed`), and the drawing had no node for a body to move.
#[derive(Component, Clone, Debug)]
pub struct ScriptDrawnLoose {
    pub reference: u32,
    pub path: String,
    /// The rig's node entities by name.
    pub nodes: HashMap<String, Entity>,
}

/// Whether a reference drawn here gets its own nodes for its loose parts to fall
/// ([`ScriptDrawnLoose`]): a moveable static (MSTT) whose model is loose parts. Other
/// record types are left as they are [design: a static's bodies are fixed
/// (`phys::prepare::fix_static_base`), an item's are joined into one
/// (`phys::prepare::join_jointed_item`); only the moveable static was met, #7224].
pub(crate) fn falls_loose(sig: &[u8; 4], model: &PreparedModel) -> bool {
    sig == b"MSTT" && model.loose && model.rig.is_some()
}

#[derive(Resource, Default)]
pub struct ScriptDrawn {
    /// Dormant references per render cell, read when the cell first loads.
    cells: HashMap<RenderCell, Vec<Dormant>>,
    /// Placed references lying in a loaded cell that came from a cell which is not loaded
    /// ([`moved_into`]), and the loaded cells they were looked for with.
    moved_in: HashMap<RenderCell, Vec<Dormant>>,
    looked_in: Option<Vec<(RenderCell, Entity)>>,
    /// Drawn: reference → (root, the cell entity it hangs under).
    pub drawn: BTreeMap<u32, (Entity, Entity)>,
    /// References whose stored pose was logged (once per reference, however often its
    /// cell comes back).
    posed_told: HashSet<u32>,
}

/// One frame of explicit rebuilds. Each renderer considers only roots it already owns.
/// A successful swap retires the old subtree and tells the PostUpdate NIF mirror.
#[derive(Resource, Default)]
pub struct ModelRefresh {
    requests: BTreeMap<u32, Option<String>>,
    pub replaced: HashSet<u32>,
}

impl ModelRefresh {
    pub fn ids(&self) -> impl Iterator<Item = u32> + '_ {
        self.requests.keys().copied()
    }

    pub fn requested(&self, id: u32) -> bool {
        self.requests.contains_key(&id)
    }

    pub fn path(&self, id: u32) -> Option<&str> {
        self.requests.get(&id)?.as_deref()
    }

    pub(crate) fn replace(&mut self, commands: &mut Commands, id: u32, old: Entity) {
        commands.entity(old).try_despawn();
        self.replaced.insert(id);
    }
}

/// A script edit of the base model, without substituting the authored MODL
/// for a specialised ground or modded model when nothing was edited.
pub fn edited_model<'a>(game: &'a fnv_game::Game<'_>, r: FormId) -> Option<&'a str> {
    let base = fnv_game::functions::base_of(game, r)?;
    match game.field_overrides.get(&(base, "MODL/".into())) {
        Some(fnv_script::vm::XVal::Str(path)) => Some(path.as_str()),
        _ => None,
    }
}

pub fn collect_refreshes(mut batch: ResMut<ModelRefresh>, mut script: Option<ResMut<ScriptState>>, sim: Option<ResMut<SimState>>) {
    use fnv_extender::traits::*;
    batch.requests.clear();
    batch.replaced.clear();
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let Some(mut sim) = sim else { return };
    let queued = rt.game.take_rebuild_3d();
    if queued.is_empty() {
        return;
    }
    // Between script turns the game's stand-in world lacks created references and live enable states.
    crate::script::with_world(rt, &mut sim, |rt| {
        let game = &rt.game;
        for r in queued {
            if r == FormId::PLAYER_REF || !game.present(r) || game.culled(r) {
                continue;
            }
            // Leave ordinary model selection (ground models, weapon mods) to its owner.
            let path = game.ref_model(r).flatten().or_else(|| game.destruction_model(r)).or_else(|| edited_model(game, r));
            batch.requests.insert(r.0, path.and_then(fnv_world::placed::archive_path));
        }
    });
}

pub struct ScriptDrawPlugin;

impl Plugin for ScriptDrawPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ModelRefresh>()
            .add_systems(PreUpdate, collect_refreshes.before(crate::script_input::ScriptInputSet));
        app.init_resource::<ScriptDrawn>().add_systems(Update, (sync, follow).chain().in_set(PlaySet::Sync));
    }
}

/// Whether render streaming draws a reference at the start of a game (world.rs's rule):
/// not deleted, and its enable parent in the required state, or with no parent not
/// initially disabled.
fn enabled_at_start(play: &PlayWorld, p: &Placement, depth: usize) -> bool {
    if p.deleted() {
        return false;
    }
    match p.enable_parent {
        None => !p.initially_disabled(),
        Some(_) if depth > 16 => false,
        Some((parent, opposite)) => match placement(play.lo, play.schema, parent) {
            Some(pp) => enabled_at_start(play, &pp, depth + 1) != opposite,
            None => !opposite && !p.initially_disabled(),
        },
    }
}

pub(crate) fn is_marker(path: &str) -> bool {
    let file = path.rsplit('\\').next().unwrap_or(path);
    file.starts_with("marker") || path.contains("\\markers\\")
}

/// Whether a base form is of a type drawn from its model ([`DRAWN`]; not a SpeedTree).
pub(crate) fn drawn_type(b: &BaseObject) -> bool {
    DRAWN.contains(&&b.sig) && !b.is_speedtree()
}

/// The dormant references of a render cell.
fn dormant_in(play: &PlayWorld, sim: &SimState, cell: RenderCell) -> Vec<Dormant> {
    let ids: Vec<FormId> = match cell {
        RenderCell::Interior(id) => sim.refs.by_cell.get(&FormId(id)).cloned().unwrap_or_default(),
        RenderCell::Exterior { world, x, y } => sim
            .refs
            .world_grid
            .get(&FormId(world))
            .and_then(|g| g.get(&(x, y)))
            .and_then(|c| sim.refs.by_cell.get(c))
            .cloned()
            .unwrap_or_default(),
    };
    ids.into_iter().filter_map(|r| drawable(play, r).filter(|d| !enabled_at_start(play, &d.placement, 0))).collect()
}

/// Placed reference `r` as this module draws it; `None` for one that has nothing to draw
/// here (an actor, a marker, a SpeedTree).
fn drawable(play: &PlayWorld, r: FormId) -> Option<Dormant> {
    let p = play.index.placement(play.lo, play.schema, r.0)?;
    // A primitive enabled by a script still shows nothing (level-design.md §4.1).
    if &p.sig != b"REFR" || p.deleted() || !p.draws_base_model() {
        return None;
    }
    let b = base_object(play.lo, play.schema, p.base?)?;
    if !drawn_type(&b) {
        return None;
    }
    let path = b.world_model_path().filter(|m| !is_marker(m) && !m.ends_with(".spt"))?;
    Some(Dormant { placement: p, path, sig: b.sig })
}

/// The placed references lying in loaded cell `cell` that a script brought there from a
/// cell which is not loaded (#10949).
fn moved_into(play: &PlayWorld, sim: &SimState, cell: RenderCell, loaded: impl Fn(RenderCell) -> bool) -> Vec<Dormant> {
    let form = match cell {
        RenderCell::Interior(id) => Some(FormId(id)),
        RenderCell::Exterior { world, x, y } => sim.refs.world_grid.get(&FormId(world)).and_then(|g| g.get(&(x, y))).copied(),
    };
    let Some(form) = form else { return Vec::new() };
    let mut ids = Vec::new();
    sim.world.changed_in_cell(form, &mut ids);
    ids.sort_unstable();
    ids.into_iter()
        .filter(|&r| {
            let (Some(p), Some(s)) = (sim.refs.get(r), sim.world.peek(r)) else { return false };
            if &p.sig != b"REFR" || crate::dropped::render_cell(play.index, s) != Some(cell) {
                return false;
            }
            // Where the plugins put it: a loaded cell draws its own.
            let home = p.cell.and_then(|c| play.index.cells.get(&c.0)).map(|c| match c.world {
                None => RenderCell::Interior(c.form_id),
                Some(world) => {
                    let (x, y) = fnv_world::cell_of(p.pos[0], p.pos[1]);
                    RenderCell::Exterior { world, x, y }
                }
            });
            home.is_some_and(|h| h != cell && !loaded(h))
        })
        .filter_map(|r| drawable(play, r))
        .collect()
}

/// Reference pose in game space (the simulation's position and rotation once it holds
/// state for the reference).
fn pose(sim: &SimState, p: &Placement) -> Affine3A {
    let (pos, rot) = sim.world.peek(FormId(p.form_id)).map_or((p.position, p.rotation), |s| (s.pos, s.rot));
    let m = Mat3::from_cols_array(&ref_rotation(rot)).transpose(); // row-major
    let scale = sim.script_scale(p.form_id).unwrap_or(p.scale);
    Affine3A::from_mat3_translation(m * scale, Vec3::from_array(pos))
}

/// The stored pose a dormant reference is drawn in (`clutter_pose::drawn`, the rule render
/// streaming uses), or `None` for the file's own. `bodies` gives the model's body nodes
/// (`clutter_pose::body_nodes`; tests hand them in).
fn stored_pose(play: &PlayWorld, d: &Dormant, model: &PreparedModel, bodies: impl FnOnce() -> Option<BodyNodes>) -> Option<Posed> {
    clutter_pose::drawn(play.lo, &d.sig, d.placement.form_id, &d.path, &model.nodes, bodies)
}

type Cells<'w, 's> = Query<'w, 's, (Entity, &'static RenderCell, &'static Transform), Without<ScriptDrawnRoot>>;

/// Move the roots of the references physics moved this frame
/// (`PhysState::settle_placed`), a script's Rotate turned or SetScale resized
/// (`Game::turned`), or the console moved (`crate::RefRepose`, which still names what the
/// tick cleared from `turned`), to the simulation's pose and scale; a body moving under
/// physics is drawn between the last two steps instead (`crate::moved::drawn_affine`).
fn follow(sim: Res<SimState>, phys: Res<PhysState>, script: Res<ScriptState>, mut repose: MessageReader<crate::RefRepose>, state: Res<ScriptDrawn>, cells: Cells, mut roots: Query<&mut Transform, With<ScriptDrawnRoot>>) {
    let turned = script.rt.iter().flat_map(|rt| rt.game.turned.iter().map(|r| r.0));
    // Clutter drawn between physics steps too (`PhysState::between`), every frame while it
    // moves and once after.
    let moving = phys.moved_now.iter().chain(&phys.between.redraw).copied();
    for id in moving.chain(turned).chain(repose.read().map(|m| m.form_id)) {
        let Some(&(root, cell_e)) = state.drawn.get(&id) else { continue };
        let (Ok((_, _, cell)), Ok(mut t), Some(p)) = (cells.get(cell_e), roots.get_mut(root), sim.refs.get(FormId(id))) else { continue };
        *t = Transform::from_matrix(Mat4::from(Affine3A::from_translation(-cell.translation) * crate::moved::drawn_affine(&sim, &phys, id, p)));
    }
}


#[allow(clippy::too_many_arguments)]
pub(crate) fn sync(
    mut commands: Commands,
    play: Res<PlayWorld>,
    sim: Res<SimState>,
    script: Res<ScriptState>,
    cells: Cells,
    roots: Query<(), With<ScriptDrawnRoot>>,
    mut state: ResMut<ScriptDrawn>,
    mut refresh: Option<ResMut<ModelRefresh>>,
    mut models: ModelCtx,
    fades: Option<Res<crate::fade::Fades>>,
    mut repose: MessageReader<crate::RefRepose>,
) {
    if script.rt.is_none() {
        return;
    }
    let st = &mut *state;
    let loaded: HashMap<RenderCell, (Entity, Vec3)> = cells.iter().map(|(e, c, t)| (*c, (e, t.translation))).collect();
    // Drawn under a cell entity that went (render streaming, travel): gone with it.
    st.drawn.retain(|_, (root, cell_e)| roots.contains(*root) && loaded.values().any(|(e, _)| e == cell_e));
    // Placed references moved in from cells that are not loaded: looked for when a cell came
    // or went and when a script moved something.
    let mut now_in: Vec<(RenderCell, Entity)> = loaded.iter().map(|(&c, &(e, _))| (c, e)).collect();
    now_in.sort_unstable_by_key(|(_, e)| *e);
    if repose.read().count() > 0 || st.looked_in.as_ref() != Some(&now_in) {
        let was: HashSet<u32> = st.moved_in.values().flatten().map(|d| d.placement.form_id).collect();
        st.moved_in = now_in.iter().map(|&(c, _)| (c, moved_into(&play, &sim, c, |h| loaded.contains_key(&h)))).filter(|(_, d)| !d.is_empty()).collect();
        st.looked_in = Some(now_in);
        let still: HashSet<u32> = st.moved_in.values().flatten().map(|d| d.placement.form_id).collect();
        for id in was.difference(&still) {
            if let Some((root, _)) = st.drawn.remove(id) {
                commands.entity(root).try_despawn();
                info!("reference 0x{id:08X} no longer drawn where a script moved it (moved on, or its own cell is loaded)");
            }
        }
    }
    for (&cell, &(cell_e, origin)) in &loaded {
        let dormant = st.cells.entry(cell).or_insert_with(|| dormant_in(&play, &sim, cell));
        let moved_in = st.moved_in.get(&cell).into_iter().flatten().map(|d| (d, "moved here from another cell"));
        for (d, why) in dormant.iter().map(|d| (d, "enabled at run time")).chain(moved_in) {
            let id = d.placement.form_id;
            // One fading out (Disable 1, `crate::fade`) stays until its fade is over
            // [from the branch claude/script-params-engine].
            let want = sim.present(id) || fades.as_ref().is_some_and(|f| f.fading_out(id));
            match st.drawn.get(&id) {
                Some(&(root, e)) if !want || e != cell_e => {
                    commands.entity(root).try_despawn();
                    st.drawn.remove(&id);
                    info!("reference 0x{id:08X} no longer drawn by scripts (disabled or moved cell)");
                }
                Some(_) if !refresh.as_ref().is_some_and(|b| b.requested(id)) => {}
                _ if want => {
                    let mut replacement;
                    let d = if let Some(path) = refresh.as_ref().and_then(|b| b.path(id)) {
                        replacement = d.clone();
                        replacement.path = path.to_owned();
                        &replacement
                    } else {
                        d
                    };
                    let Some(model) = models.model(&d.path) else {
                        warn_once!("reference 0x{id:08X}: model {} could not be loaded", d.path);
                        continue;
                    };
                    let t = Transform::from_matrix(Mat4::from(Affine3A::from_translation(-origin) * pose(&sim, &d.placement)));
                    let root = commands.spawn((Name::new(format!("Enabled {id:08X}")), ScriptDrawnRoot(id), ScriptDrawnModel(d.path.clone()), t, Visibility::default(), ChildOf(cell_e))).id();
                    // A rig that only plays the model as an effect (`Rig::effect`, a mine's light
                    // controller) is not drawn as one: as render streaming, a reference's own node
                    // hierarchy is for an idle, a door or script groups, and the flat shapes keep a
                    // mine's light parts (`crate::mines::MineLight`).
                    // A moveable static of loose parts too: its bodies move its nodes once
                    // they fall ([`ScriptDrawnLoose`]).
                    let loose = falls_loose(&d.sig, &model);
                    // Placeable water: its flat shapes, for the renderer to draw as water.
                    let wants_water = wants_water(d, cell);
                    let shapes = match model.rig.as_ref().filter(|_| wants_water.is_none()).filter(|rig| rig.idle.is_some() || rig.door.is_some() || !rig.groups.is_empty() || loose) {
                        Some(rig) => {
                            let (r, drawn, nodes) = rig.spawn_nodes(&mut commands, root, Transform::IDENTITY, &d.path, 0.0);
                            commands.entity(r).insert(RefVisual(id));
                            if !rig.groups.is_empty() {
                                commands.entity(r).insert(ScriptDrawnRig { reference: id, path: d.path.clone(), nodes: nodes.clone() });
                            }
                            // Its nodes by name, for what follows one (`crate::RefNodes`): the
                            // map spawn_nodes made, kept rather than dropped.
                            // A door that opens in place or an activator with sequences:
                            // nvforever rigs it as it does render streaming's (#2420, #9139).
                            if let Some(role) = rig_role(&d.sig, rig, d.placement.teleport) {
                                let base = d.placement.base.unwrap_or_default();
                                commands.entity(r).insert(ScriptDrawnRole { role, reference: id, base, path: d.path.clone(), nodes: nodes.clone(), open_by_default: d.placement.open_by_default });
                            }
                            if loose {
                                commands.entity(r).insert(ScriptDrawnLoose { reference: id, path: d.path.clone(), nodes: nodes.clone() });
                            }
                            commands.entity(r).insert(crate::RefNodes { reference: id, nodes });
                            for (e, s) in drawn.iter().zip(&rig.shapes) {
                                commands.entity(*e).insert(RefVisual(id));
                                if let Some(x) = d.placement.emittance.filter(|_| s.external_emittance && !s.animated) {
                                    commands.entity(*e).insert(WantsEmittance(x));
                                }
                            }
                            drawn.len()
                        }
                        None => {
                            // A jointed object left posed by its designer (`XRGD`), as render
                            // streaming draws one enabled from the start (issue #2339).
                            let posed = stored_pose(&play, d, &model, || clutter_pose::body_nodes(&models.data, &d.path));
                            if let Some(p) = posed.as_ref().filter(|_| st.posed_told.insert(id)) {
                                info!("clutter pose: 0x{id:08X} {} drawn in its stored pose, enabled at run time ({} bodies)", d.path, p.bodies);
                            }
                            // Shapes below a billboard node under an entity for it that
                            // turns to the camera, as render streaming draws them (#2549).
                            let mut boards = nvf_assets::model::BakedBillboards::default();
                            let mut skins_posed = 0;
                            let mut shapes = 0;
                            let mut spawned = Vec::new();
                            for (_, s) in model.shapes_at_rest() {
                                shapes += 1;
                                let (mesh, shape) = clutter_pose::shape_mesh(posed.as_ref(), s, &mut models.meshes);
                                skins_posed += usize::from(mesh != s.mesh);
                                let (parent, shape) = posed.is_none().then(|| boards.place(&mut commands, root, &model, Affine3A::IDENTITY, s, ())).flatten().unwrap_or((root, shape));
                                let e = commands.spawn((Mesh3d(mesh), MeshMaterial3d(s.material.clone()), Transform::from_matrix(Mat4::from(shape)), RefVisual(id), ChildOf(parent))).id();
                                if posed.is_some() {
                                    spawned.push((e, s));
                                }
                                if let Some(x) = d.placement.emittance.filter(|_| s.external_emittance) {
                                    commands.entity(e).insert(WantsEmittance(x));
                                }
                                if let Some(w) = wants_water {
                                    commands.entity(e).insert(w);
                                }
                                if let Some(l) = crate::mines::MineLight::of(s.name.as_deref(), &s.ancestors) {
                                    commands.entity(e).insert(l);
                                }
                            }
                            // A clutter skeleton lies loose (#9288).
                            if let Some((loose, &(e, _))) = posed.as_ref().and_then(|o| clutter_pose::loose_skeleton(&d.sig, &d.placement, &d.path, &model.nodes, o, Affine3A::IDENTITY, &spawned)).zip(spawned.first()) {
                                commands.entity(e).insert(loose);
                            }
                            if skins_posed > 0 {
                                info!("clutter pose: 0x{id:08X} {}: {skins_posed} skinned shape(s) drawn from the posed bones", d.path);
                            }
                            shapes
                        }
                    };
                    info!("reference 0x{id:08X} drawn ({why}): {}, {shapes} shapes, in {cell:?}", d.path);
                    if let Some(&(old, _)) = st.drawn.get(&id) {
                        if shapes == 0 {
                            commands.entity(root).try_despawn();
                            continue;
                        }
                        if let Some(batch) = refresh.as_deref_mut() {
                            batch.replace(&mut commands, id, old);
                        }
                    }
                    st.drawn.insert(id, (root, cell_e));
                }
                _ => {}
            }
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod tests {
    use super::*;
    use fnv_esm::raw::{write_subrecords, Subrecord};
    use fnv_esm::{LoadOrder, Plugin, Schema};
    use fnv_world::WorldIndex;

    pub fn sub(sig: &[u8; 4], data: Vec<u8>) -> Subrecord {
        Subrecord { sig: *sig, data, extended: false }
    }

    pub fn record(sig: &[u8; 4], flags: u32, fid: u32, subs: &[Subrecord]) -> Vec<u8> {
        let payload = write_subrecords(subs);
        [&sig[..], &(payload.len() as u32).to_le_bytes(), &flags.to_le_bytes(), &fid.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &payload].concat()
    }

    pub(crate) fn group(label: [u8; 4], kind: i32, body: &[u8]) -> Vec<u8> {
        [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat()
    }

    pub fn top(sig: &[u8; 4], body: &[u8]) -> Vec<u8> {
        group(*sig, 0, body)
    }

    /// The plugins' side of a game over one synthetic plugin, decoded through the
    /// repository schemas (no game data; the builders follow menu/model/tests.rs).
    pub fn play_over(groups: &[Vec<u8>]) -> PlayWorld {
        let hedr = [&1.34f32.to_le_bytes()[..], &0i32.to_le_bytes(), &0x800u32.to_le_bytes()].concat();
        let mut bytes = record(b"TES4", 1, 0, &[sub(b"HEDR", hedr)]);
        bytes.extend(groups.concat());
        let plugins: &'static [Plugin] = Box::leak(vec![Plugin::parse(&bytes, "Test.esm".into()).unwrap()].into_boxed_slice());
        let lo: &'static LoadOrder<'static> = Box::leak(Box::new(LoadOrder::new(plugins).unwrap()));
        let schema: &'static Schema = Box::leak(Box::new(Schema::load_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schemas/fnv")).unwrap()));
        let index: &'static WorldIndex = Box::leak(Box::default());
        PlayWorld(crate::PlayData { lo, schema, index, world: 0x3C, interior: None, eye: [0.0; 3], heading_deg: 0.0, pitch_deg: 0.0, auto_walk: 0.0, start_at_cell_spot: false, packages: false })
    }

    #[test]
    fn update3d_drains_once_revalidates_and_prefers_the_reference_override() {
        let mut sim = SimState::over_placed([crate::sim::placed_ref(701), crate::sim::placed_ref(702), crate::sim::placed_ref(703)]);
        let mut script = ScriptState::over_plugins(&[]);
        let game = &mut script.rt.as_mut().unwrap().game;
        game.field_overrides.insert((FormId(0x100), "MODL/".into()), fnv_script::vm::XVal::Str("new.nif".into()));
        game.other.jip14.ref_models.insert(FormId(701), Some("own.nif".into()));
        game.vheyes.rebuild.extend([FormId(701), FormId(702), FormId(703), FormId(998), FormId::PLAYER_REF]);
        sim.world.set_enabled(FormId(703), false).unwrap();
        let mut app = App::new();
        app.insert_resource(sim).insert_resource(script).init_resource::<ModelRefresh>().add_systems(PreUpdate, collect_refreshes);
        app.update();
        let batch = app.world().resource::<ModelRefresh>();
        assert_eq!(batch.ids().collect::<Vec<_>>(), [701, 702]);
        assert_eq!(batch.path(701), Some(r"meshes\own.nif"));
        assert_eq!(batch.path(702), Some(r"meshes\new.nif"));
        app.update();
        assert!(app.world().resource::<ModelRefresh>().ids().next().is_none());
    }

    #[test]
    fn update3d_revalidates_created_references_in_the_played_world() {
        let base = FormId(0x812);
        let play = play_over(&[top(b"MISC", &record(b"MISC", 0, base.0, &[sub(b"EDID", b"TestPart\0".to_vec())]))]);
        let mut script = ScriptState::over_plugins(play.lo.plugins);
        let rt = script.rt.as_mut().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        let id = sim.world.place(base, None, [0.0; 3], [0.0; 3], 1).unwrap();
        crate::script::with_world(rt, &mut sim, |rt| {
            rt.game.run_query("Begin Function {}\nUpdate3D\nEnd", fnv_game::game::RunCtx { self_ref: Some(id), ..Default::default() }).unwrap();
        });
        assert_eq!(rt.game.vheyes.rebuild, [id]);
        assert!(!rt.game.present(id));
        rt.game.field_overrides.insert((base, "MODL/".into()), fnv_script::vm::XVal::Str("part.nif".into()));

        let mut app = App::new();
        app.insert_resource(sim).insert_resource(script).init_resource::<ModelRefresh>().add_systems(PreUpdate, collect_refreshes);
        app.update();
        assert_eq!(app.world().resource::<ModelRefresh>().path(id.0), Some(r"meshes\part.nif"));
        app.update();
        assert!(!app.world().resource::<ModelRefresh>().requested(id.0));
    }

    #[test]
    fn update3d_retires_only_the_replaced_tree_even_on_repeat() {
        let mut world = World::new();
        let other = world.spawn(RefVisual(72)).id();
        let mut root = world.spawn(RefVisual(71)).id();
        let mut batch = ModelRefresh::default();
        for _ in 0..3 {
            let child = world.spawn(ChildOf(root)).id();
            let leaf = world.spawn(ChildOf(child)).id();
            let next = world.spawn(RefVisual(71)).id();
            batch.replace(&mut world.commands(), 71, root);
            world.flush();
            for old in [root, child, leaf] {
                assert!(world.get_entity(old).is_err());
            }
            assert!(world.get_entity(other).is_ok());
            assert_eq!(world.query::<&RefVisual>().iter(&world).count(), 2);
            root = next;
        }
        assert_eq!(batch.replaced, HashSet::from([71]));
    }

    /// Issue #1618: what the console moved reaches a root drawn here through `RefRepose`
    /// alone (the tick has cleared `Game::turned` by then, and physics moved nothing).
    #[test]
    fn a_console_move_moves_the_root_and_stays() {
        use crate::sim::placed_ref;
        use fnv_sim::refs::PlacedRef;
        const CARD: u32 = 0x301;
        let at = [4100.0, 10.0, 20.0];
        let origin = Vec3::new(4096.0, 0.0, 0.0);
        let sim = SimState::over_placed([PlacedRef { pos: at, ..placed_ref(CARD) }]);
        let mut app = App::new();
        app.add_message::<crate::RefRepose>().insert_resource(sim).insert_resource(PhysState::default()).insert_resource(ScriptState::over_no_plugins()).init_resource::<ScriptDrawn>().add_systems(Update, follow);
        let cell = app.world_mut().spawn((RenderCell::Interior(0x200), Transform::from_translation(origin))).id();
        let drawn = Transform::from_translation(Vec3::from_array(at) - origin);
        let root = app.world_mut().spawn((ScriptDrawnRoot(CARD), drawn, ChildOf(cell))).id();
        app.world_mut().resource_mut::<ScriptDrawn>().drawn.insert(CARD, (root, cell));
        // As `SetPos z 170` from the console: the simulation holds the new height.
        app.world_mut().resource_mut::<SimState>().world.get(FormId(CARD)).unwrap().pos[2] = 170.0;
        let z = |app: &App| app.world().get::<Transform>(root).unwrap().translation.z;
        app.update();
        assert!((z(&app) - 20.0).abs() < 1e-3, "nothing named it: no sweep of the scene");
        app.world_mut().write_message(crate::RefRepose { form_id: CARD });
        app.update();
        assert!((z(&app) - 170.0).abs() < 1e-3);
        // The same again on a later frame, and when it is named again.
        app.update();
        assert!((z(&app) - 170.0).abs() < 1e-3);
        app.world_mut().write_message(crate::RefRepose { form_id: CARD });
        app.update();
        assert!((z(&app) - 170.0).abs() < 1e-3);
    }

    /// Issue #1620, as world.rs's `enabled` is tested: under an enable parent a reference's
    /// own Initially Disabled flag does not count.
    #[test]
    fn under_an_enable_parent_a_references_own_flag_does_not_count() {
        const FLAGGED: u32 = 0x800;
        const DELETED: u32 = 0x20;
        const ON: u32 = 0x301;
        const OFF: u32 = 0x302;
        const CELL: u32 = 0x200;
        let refr = |fid: u32, flags: u32, parent: Option<(u32, bool)>| {
            let mut subs = vec![sub(b"NAME", 0x100u32.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])];
            if let Some((p, opposite)) = parent {
                subs.push(sub(b"XESP", [&p.to_le_bytes()[..], &[opposite as u8, 0, 0, 0]].concat()));
            }
            record(b"REFR", flags, fid, &subs)
        };
        // (reference, its flags, its parent, enabled at the start)
        let cases = [
            (ON, 0, None, true),
            (OFF, FLAGGED, None, false),
            (0x310, FLAGGED, Some((ON, false)), true),
            (0x311, FLAGGED, Some((ON, true)), false),
            (0x312, FLAGGED, Some((OFF, false)), false),
            (0x313, FLAGGED, Some((OFF, true)), true),
            (0x314, 0, Some((ON, false)), true),
            (0x315, 0, Some((OFF, false)), false),
            (0x316, 0, Some((OFF, true)), true),
            // Two deep, flagged all the way down.
            (0x317, FLAGGED, Some((0x310, false)), true),
            // Deleted stays out; a parent that does not exist leaves the flag as it was.
            (0x318, DELETED | FLAGGED, Some((ON, false)), false),
            (0x319, FLAGGED, Some((0x999, false)), false),
            (0x31A, 0, Some((0x999, false)), true),
            (0x31B, 0, Some((0x999, true)), false),
        ];
        let refs: Vec<u8> = cases.iter().flat_map(|&(id, flags, parent, _)| refr(id, flags, parent)).collect();
        let label = CELL.to_le_bytes();
        let children = group(label, 6, &group(label, 9, &refs));
        let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", b"TestCell\0".to_vec())]);
        let cells = top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat())));
        let play = play_over(&[cells]);
        for (id, _, _, want) in cases {
            let p = placement(play.lo, play.schema, id).unwrap();
            assert_eq!(enabled_at_start(&play, &p, 0), want, "0x{id:X}");
        }
    }

    /// #10949: a placed item that a script moved into a loaded cell is drawn there as long as
    /// the cell the plugins put it in is not loaded; one that was not moved, one moved on and
    /// an actor are not.
    #[test]
    fn a_placed_item_moved_in_is_drawn_while_its_own_cell_is_not_loaded() {
        use fnv_sim::refs::PlacedRef;
        const SKULL: u32 = 0x100;
        const HERE: u32 = 0x200;
        const HOME: u32 = 0x201;
        const MOVED: u32 = 0x301;
        const STAYS: u32 = 0x302;
        const ACTOR: u32 = 0x303;
        let refr = |sig: &[u8; 4], id: u32| record(sig, 0, id, &[sub(b"NAME", SKULL.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])]);
        let refs = [refr(b"REFR", MOVED), refr(b"REFR", STAYS), refr(b"ACHR", ACTOR)].concat();
        let label = HOME.to_le_bytes();
        let children = group(label, 6, &group(label, 9, &refs));
        let cell = record(b"CELL", 0, HOME, &[sub(b"EDID", b"TestHome\0".to_vec())]);
        let cells = top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat())));
        let misc = top(b"MISC", &record(b"MISC", 0, SKULL, &[sub(b"EDID", b"TestSkull\0".to_vec()), sub(b"MODL", b"clutter\\test\\skull.nif\0".to_vec())]));
        let mut play = play_over(&[misc, cells]);
        let mut index = WorldIndex::default();
        for id in [HERE, HOME] {
            index.cells.insert(id, fnv_world::Cell { form_id: id, ..Default::default() });
        }
        play.0.index = Box::leak(Box::new(index));
        let at_home = |id: u32| PlacedRef { cell: Some(FormId(HOME)), base: FormId(SKULL), ..crate::sim::placed_ref(id) };
        let mut sim = SimState::over_placed([at_home(MOVED), at_home(STAYS), PlacedRef { sig: *b"ACHR", ..at_home(ACTOR) }]);
        let (here, home) = (RenderCell::Interior(HERE), RenderCell::Interior(HOME));
        let drawn = |sim: &SimState, cell: RenderCell, loaded: &[RenderCell]| -> Vec<u32> { moved_into(&play, sim, cell, |c| loaded.contains(&c)).iter().map(|d| d.placement.form_id).collect() };
        sim.world.get(FormId(STAYS)).unwrap().pos[2] = 5.0;
        assert!(drawn(&sim, here, &[here]).is_empty());
        for id in [MOVED, ACTOR] {
            sim.world.get(FormId(id)).unwrap().cell = Some(FormId(HERE));
        }
        assert_eq!(drawn(&sim, here, &[here]), [MOVED]);
        assert!(drawn(&sim, here, &[here, home]).is_empty(), "its own cell draws it");
        assert!(drawn(&sim, home, &[home]).is_empty());
        sim.world.get(FormId(MOVED)).unwrap().cell = Some(FormId(HOME));
        assert!(drawn(&sim, here, &[here]).is_empty(), "moved on");
    }

    /// Issue #2339: a posable MSTT with `XRGD` under an initially disabled enable parent
    /// (the Wild Wasteland refrigerator skeleton) is left to this module, and once its
    /// parent is enabled it is drawn in its stored pose, by the rule render streaming
    /// uses, not in the file's own.
    #[test]
    fn a_posed_reference_under_a_disabled_parent_is_drawn_posed_once_enabled() {
        use fnv_sim::refs::{EnableParent, PlacedRef};
        use fnv_sim::{FormStore, RefTable, SimConfig, World};
        use nvf_assets::model::{ModelNode, PreparedShape};
        use std::sync::Arc;
        const SKELETON: u32 = 0x100;
        const PLANT: u32 = 0x101;
        const CELL: u32 = 0x200;
        const PARENT: u32 = 0x300;
        const POSED: u32 = 0x301;
        const NO_XRGD: u32 = 0x302;
        const NOT_POSABLE: u32 = 0x303;
        const FLAGGED: u32 = 0x800;
        // Two entries: the torso at the reference turned 90 degrees about z (a clockwise
        // angle, as references store it), the head 45 out along it (clutter_pose's own test).
        let xrgd: Vec<u8> = [([0.0f32; 3], [0.0, 0.0, -std::f32::consts::FRAC_PI_2]), ([45.0, 0.0, 0.0], [0.0; 3])]
            .iter()
            .flat_map(|(pos, angles)| [&[0u8, 0, 0, 0][..], &pos.iter().chain(angles).flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()[..]].concat())
            .collect();
        let refr = |fid: u32, flags: u32, base: u32, parent: bool, with_xrgd: bool| {
            let mut subs = vec![sub(b"NAME", base.to_le_bytes().to_vec()), sub(b"DATA", vec![0; 24])];
            if parent {
                subs.push(sub(b"XESP", [&PARENT.to_le_bytes()[..], &[0, 0, 0, 0]].concat()));
            }
            if with_xrgd {
                subs.push(sub(b"XRGD", xrgd.clone()));
            }
            record(b"REFR", flags, fid, &subs)
        };
        // The parent's base is not a drawn type (no record): only the children are dormant.
        let refs = [refr(PARENT, FLAGGED, 0x999, false, false), refr(POSED, 0, SKELETON, true, true), refr(NO_XRGD, 0, SKELETON, true, false), refr(NOT_POSABLE, 0, PLANT, true, true)].concat();
        let label = CELL.to_le_bytes();
        let children = group(label, 6, &group(label, 9, &refs));
        let cell = record(b"CELL", 0, CELL, &[sub(b"EDID", b"TestCell\0".to_vec())]);
        let cells = top(b"CELL", &group(0i32.to_le_bytes(), 2, &group(0i32.to_le_bytes(), 3, &[cell, children].concat())));
        let base = |sig: &[u8; 4], fid: u32, edid: &[u8]| top(sig, &record(sig, 0, fid, &[sub(b"EDID", edid.to_vec()), sub(b"MODL", b"clutter\\test\\skeleton.nif\0".to_vec())]));
        let play = play_over(&[base(b"MSTT", SKELETON, b"TestSkeleton\0"), base(b"ACTI", PLANT, b"TestPlant\0"), cells]);

        // The simulation's side: the parent initially disabled, the children following it.
        let child = |id: u32, base: u32| PlacedRef {
            base: FormId(base),
            enable_parent: Some(EnableParent { reference: FormId(PARENT), opposite: false, pop_in: false }),
            ..crate::sim::placed_ref(id)
        };
        let placed = [PlacedRef { flags: FLAGGED, base: FormId(0x999), ..crate::sim::placed_ref(PARENT) }, child(POSED, SKELETON), child(NO_XRGD, SKELETON), child(NOT_POSABLE, PLANT)];
        let mut table = RefTable::default();
        for p in placed {
            table.by_cell.entry(FormId(CELL)).or_default().push(p.id);
            table.refs.insert(p.id, p);
        }
        let forms: &'static FormStore = Box::leak(Box::default());
        let table: &'static RefTable = Box::leak(Box::new(table));
        let mut sim = SimState { forms, refs: table, world: World::new(forms, table, SimConfig::default()) };

        let dormant = dormant_in(&play, &sim, RenderCell::Interior(CELL));
        let ids: Vec<u32> = dormant.iter().map(|d| d.placement.form_id).collect();
        assert_eq!(ids, [POSED, NO_XRGD, NOT_POSABLE], "render streaming leaves them out: their parent starts disabled");
        assert!(!sim.present(POSED));
        sim.world.set_enabled(FormId(PARENT), true).unwrap();
        assert!(sim.present(POSED), "the parent enabled (a script, or a save that holds it so)");

        // Its model: Torso (body 0) on the root, Head (body 1) under it; one shape on the
        // head, one on the root.
        let node = |name: &str, parent: Option<usize>, t: Vec3| ModelNode { name: Some(name.into()), parent, local: Affine3A::from_translation(t), billboard: None, addon: None, damage_stages: None };
        let shape = |node: Option<usize>, transform: Affine3A| PreparedShape {
            mesh: Handle::default(),
            material: Handle::default(),
            transform,
            name: None,
            ancestors: Vec::new(),
            node,
            own: Affine3A::IDENTITY,
            cpu: None,
            segments: Vec::new(),
            external_emittance: false,
            look: nvf_assets::material_anim::Look::stored([0.0; 3], 1.0, 1.0),
            missing_diffuse: None,
            block: 0,
            skin: None,
            hidden_at_rest: false,
        };
        let model = PreparedModel {
            nodes: vec![node("Torso", None, Vec3::new(0.0, 0.0, 69.0)), node("Head", Some(0), Vec3::new(45.0, 0.0, 0.0))],
            shapes: vec![shape(Some(1), Affine3A::from_translation(Vec3::new(45.0, 0.0, 69.0))), shape(None, Affine3A::IDENTITY)],
            ..Default::default()
        };
        let named = clutter_pose::BodyNode::named;
        let bodies = || Some(Arc::new(vec![named("Torso"), named("Head")]));
        let d = |id: u32| dormant.iter().find(|d| d.placement.form_id == id).unwrap();

        let posed = stored_pose(&play, d(POSED), &model, bodies).expect("posed from its XRGD");
        assert_eq!(posed.bodies, 2);
        let head = clutter_pose::shape_transform(Some(&posed), &model.shapes[0]);
        assert!((Vec3::from(head.translation) - Vec3::new(0.0, 45.0, 0.0)).length() < 1e-4, "the head lies where the entries put it: {head:?}");
        assert_eq!(clutter_pose::shape_transform(Some(&posed), &model.shapes[1]), Affine3A::IDENTITY, "a shape on the root keeps its place");

        // No XRGD, or a base type the clutter pose leaves alone: the file's own pose, and
        // the model's bodies are not even read.
        let unread = || -> Option<clutter_pose::BodyNodes> { panic!("the bodies are read only for a posable reference with XRGD") };
        assert!(stored_pose(&play, d(NO_XRGD), &model, unread).is_none());
        assert!(stored_pose(&play, d(NOT_POSABLE), &model, unread).is_none());
        assert_eq!(clutter_pose::shape_transform(None, &model.shapes[0]), model.shapes[0].transform);
        // Entries that do not fit the bodies: refused, the file's own pose.
        let three = || Some(Arc::new(vec![named("Torso"), named("Head"), named("Head")]));
        assert!(stored_pose(&play, d(POSED), &model, three).is_none());
        // A lone body on the model's root (issue #6068): accepted, but nothing moves, so it
        // is drawn as the file has it.
        let root = || Some(Arc::new(vec![clutter_pose::BodyNode::Root]));
        assert!(stored_pose(&play, d(POSED), &model, root).is_none());
    }

    /// #9483: a placeable water a script enables is marked for the renderer to draw as water,
    /// with its position outdoors (the current it flows by); nothing else is.
    #[test]
    fn only_a_placeable_water_asks_to_be_drawn_as_water() {
        let placement = Placement {
            form_id: 0x902,
            sig: *b"REFR",
            flags: 0,
            base: Some(0x901),
            position: [1.0, 2.0, 3.0],
            rotation: [0.0; 3],
            scale: 1.0,
            enable_parent: None,
            open_by_default: false,
            teleport: false,
            emittance: None,
            imposter: false,
            primitive: false,
        };
        let mut d = Dormant { placement, path: "water.nif".into(), sig: *b"PWAT" };
        let water = WantsWater { reference: 0x902, base: 0x901, exterior: None };
        assert_eq!(wants_water(&d, RenderCell::Interior(0x200)), Some(water));
        assert_eq!(wants_water(&d, RenderCell::Exterior { world: 0x3C, x: 0, y: 0 }), Some(WantsWater { exterior: Some(Vec3::new(1.0, 2.0, 3.0)), ..water }));
        d.sig = *b"ACTI";
        assert_eq!(wants_water(&d, RenderCell::Interior(0x200)), None);
    }

    /// Issue #7224: a moveable static whose model is loose parts (Calvert Mansion's
    /// ceiling planks: several dynamic bodies, no constraints) is drawn with its own nodes
    /// once a script enables it, for its bodies to move them; a jointed model (a hanging
    /// lamp), a model of one body, and the other record types are drawn as before.
    #[test]
    fn a_loose_moveable_static_gets_nodes_for_its_parts_to_fall() {
        use nvf_assets::model::{Rig, RigNode};
        let node = |name: &str, parent: Option<usize>| RigNode { name: Some(name.into()), parent, local: Transform::IDENTITY, hidden: false, billboard: None };
        let rig = Rig { nodes: vec![node("Planks", None), node("Plank02", Some(0)), node("Plank03", Some(0))], shapes: Vec::new(), idle: None, door: None, groups: Vec::new(), effect: None };
        let planks = PreparedModel { loose: true, rig: Some(rig.clone()), ..Default::default() };
        assert!(falls_loose(b"MSTT", &planks));
        for sig in [b"STAT", b"SCOL", b"ACTI", b"MISC", b"CONT"] {
            assert!(!falls_loose(sig, &planks), "{}: left as it was", String::from_utf8_lossy(sig));
        }
        let lamp = PreparedModel { jointed: true, rig: Some(rig), ..Default::default() };
        assert!(!falls_loose(b"MSTT", &lamp), "joined by constraints: held");
        assert!(!falls_loose(b"MSTT", &PreparedModel::default()), "one body (or none): as before");
        assert!(!falls_loose(b"MSTT", &PreparedModel { loose: true, ..Default::default() }), "no rig: nothing to move");
    }

    /// Issue #9139: one rule rigs a reference whether render streaming drew it or a script
    /// enabled it. A radio (an activator with Open/Close) and a jukebox (an activator with
    /// an idle) get the activator rig, not a door's; a door that opens in place, a
    /// container and a terminal with Open/Close get the door rig; a teleport door and
    /// other record types get neither.
    #[test]
    fn a_script_drawn_activator_with_sequences_is_rigged_as_an_activator() {
        use nvf_assets::anim_play::Clip;
        use nvf_assets::model::{DoorClips, Rig};
        let clip = |name: &str| {
            let mut c = Clip::from_controllers(Vec::new(), Vec::new(), Vec::new());
            c.name = name.into();
            c
        };
        let rig = |door: bool, idle: bool| Rig {
            nodes: Vec::new(),
            shapes: Vec::new(),
            idle: idle.then(|| clip("Idle")),
            door: door.then(|| DoorClips { open: clip("Open"), close: clip("Close") }),
            groups: Vec::new(),
            effect: None,
        };
        let (open_close, idle, none) = (rig(true, false), rig(false, true), rig(false, false));
        assert_eq!(rig_role(b"ACTI", &open_close, false), Some(RigRole::Activator), "a radio: not posed as a door");
        assert_eq!(rig_role(b"ACTI", &idle, false), Some(RigRole::Activator), "a jukebox");
        assert_eq!(rig_role(b"ACTI", &none, false), None);
        assert_eq!(rig_role(b"DOOR", &open_close, false), Some(RigRole::Door));
        assert_eq!(rig_role(b"DOOR", &open_close, true), None, "a teleport door stays static");
        assert_eq!(rig_role(b"DOOR", &idle, false), None);
        for sig in [b"CONT", b"TERM"] {
            assert_eq!(rig_role(sig, &open_close, false), Some(RigRole::Door));
            assert_eq!(rig_role(sig, &open_close, true), Some(RigRole::Door));
        }
        for sig in [b"STAT", b"MSTT", b"MISC"] {
            assert_eq!(rig_role(sig, &open_close, false), None);
        }
    }
}
