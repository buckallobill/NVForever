//! [design] A terminal used on its own screen: the view eases up to the placed
//! terminal's glass, which shows the live picture (`nvf_play::terminal::TerminalImage`),
//! in place of the close-up monitor model. Off by default: the settings row Use real
//! terminal screens (experimental) turns it on ([`nvf_play::terminal::WorldScreen`]), and
//! while it is off nothing here runs ([`in_use`]).
//!
//! - The glass is a shape of the terminal's own model, known by name ([`SCREENS`]): the
//!   desk terminal's `TerminalDesk01base:1`, the wall terminals' `T01Screen01:1` and
//!   `T01Screen02:1`, all textured `terminals\TerminalScreen01.dds` [observed: `fnvtool nif
//!   decode` of terminaldesk01.nif, terminal01.nif and terminal02.nif under
//!   meshes\terminals, 2026-12-27]. The ruined desk terminal comes as two models with that
//!   same glass, corner for corner: `TerminalDesk01base:1` in terminals\terminaldeskr01.nif,
//!   and `TerminalDeskR01:1`, textured `TerminalScreenR01.dds`, in
//!   dungeons\vaultruined\clutter\terminaldeskr01.nif [observed: the same]. The rest are
//!   Dead Money's desk terminal (the same glass again), the mainframe console's
//!   `MainframeScreen01:0`, the vault control panel's `VControlPanel04base:2` (textured
//!   `VControlPanelsScreen01.dds`; Old World Blues' blue one is the same) and the
//!   overseer's desk's `VOverseerTerminal01:1`, which is two screens side by side: the one
//!   nearer to where the player looks is used ([`glass_piece`]) [observed: the same tool].
//!   These are all the models a TERM record of the game or its add-ons names [observed:
//!   `fnvtool esm decode`, MODL of every TERM, 2026-12-28]; a mod's own keeps the close-up
//!   monitor.
//! - A wall terminal slides its keyboard and screen out before it is used and back after
//!   (`nvf_play::terminal`): its picture hangs on the drawn screen's own node
//!   ([`DoorRig::node`]), and the view follows it there. The still text its model carries on
//!   cards before the glass ([`Screen::cards`]) goes as the picture comes.
//!   Their texture lies upside down on the glass, and the shape holds a lamp at the side
//!   of the case too [observed: the same]: up is the room's up, whichever way the texture
//!   runs ([`Frame::turned`]), and only a largest piece of the shape is the glass
//!   ([`glass_piece`]).
//! - The picture is drawn on a copy of that shape [`LIFT`] in front of the placed one,
//!   which is left alone. The glass is seldom as wide for its height as the canvas (1.33),
//!   so all of the canvas is fitted in and the rest is the screen's own colour ([`Fit`]).
//! - The picture on a desk terminal hangs under no place's root, so it is marked
//!   [`InCurrentPlace`]: after a seamless door the camera sees another render layer than the
//!   plain one, and the picture was not drawn there.
//! - The picture comes in over the idle screen as the view goes up to it, and goes again on
//!   the way back ([`fade`]).
//! - The mouse pointer is not shown and lights nothing before the view has come to the glass
//!   (`nvf_play::terminal::PointerWait`).
//! - The camera is put on the way to the glass after `control::place_camera` (as the darts
//!   camera is) and gives way to the player's own view again once the terminal closes.

use super::{map_cursor_to_viewport, publish_projected_scale};
use crate::doors::DoorRig;
use crate::pipboy_arm::Posed;
use crate::place_layers::InCurrentPlace;
use crate::split::view::{split_vertical_fov, HalfAspect};
use bevy::light::{NotShadowCaster, NotShadowReceiver};
use bevy::math::{Affine2, Affine3A};
use bevy::mesh::Indices;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use std::sync::Arc;
use fnv_sim::FormId;
use nvf_assets::model::ModelCtx;
use nvf_assets::NifMaterial;
use nvf_play::fade::queue_presence;
use nvf_play::script::ScriptState;
use nvf_play::sim::SimState;
use nvf_play::terminal::screen::CANVAS;
use nvf_play::terminal::{touch, ProjectedGlassScale, TerminalImage, TerminalPointer, TerminalScreen, WorldScreen, WorldScreenState, TARGET};
use nvf_play::PlayerCamera;

/// A model whose screen is known.
struct Screen {
    /// The end of the model's path.
    model: &'static str,
    /// The glass's shape.
    glass: &'static str,
    /// The glass is on a node the model's "Open" and "Close" move.
    slides: bool,
    /// The shapes of still text before the glass.
    cards: &'static [&'static str],
}

const SCREENS: &[Screen] = &[
    Screen { model: "terminals\\terminaldesk01.nif", glass: "TerminalDesk01base:1", slides: false, cards: &[] },
    Screen { model: "terminals\\terminaldeskr01.nif", glass: "TerminalDesk01base:1", slides: false, cards: &[] },
    Screen { model: "vaultruined\\clutter\\terminaldeskr01.nif", glass: "TerminalDeskR01:1", slides: false, cards: &[] },
    Screen { model: "nvdlc01_terminaldesk01.nif", glass: "TerminalDesk01base:1", slides: false, cards: &[] },
    Screen { model: "consoles\\mainframe01.nif", glass: "MainframeScreen01:0", slides: false, cards: &[] },
    Screen { model: "accessories\\vcontrolpanel04.nif", glass: "VControlPanel04base:2", slides: false, cards: &[] },
    Screen { model: "nvdlc03controlpanel04blue.nif", glass: "VControlPanel04base:2", slides: false, cards: &[] },
    Screen { model: "accessories\\voverseerterminal01.nif", glass: "VOverseerTerminal01:1", slides: false, cards: &[] },
    Screen { model: "terminals\\terminal01.nif", glass: "T01Screen01:1", slides: true, cards: &["Text01:2", "Text02:2", "Text03:2"] },
    Screen { model: "terminals\\terminal02.nif", glass: "T01Screen02:1", slides: true, cards: &["Text04:2", "Text05:2", "Text06:2"] },
];
/// How long the view takes to the glass and back, seconds [design].
const IN_SECONDS: f32 = 0.6;
const OUT_SECONDS: f32 = 0.4;
/// The view's height (or width) over the glass's, once there [design].
const MARGIN: f32 = 1.15;
/// How far in front of the placed glass the picture is drawn, game units [design].
const LIFT: f32 = 0.08;
/// How much larger the glass is than the canvas fitted in it, at least, each way [design].
const PAD: f32 = 1.12;
/// How far round the glass a player may stand and still have the view go to it: the cosine
/// of the angle from straight in front. Further round, or behind, the way there would lead
/// through the case, and the monitor is drawn [design].
const IN_FRONT: f32 = 0.2;
/// A player's view further than this from where the way in began was moved (a load, a
/// door): the glass is let go without easing back, game units [design].
const JUMP: f32 = 512.0;

pub(crate) struct WorldScreenPlugin;

impl Plugin for WorldScreenPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldScreen>()
            .init_resource::<Zoom>()
            .add_systems(
                Update,
                (
                    point.after(super::follow_pointer).before(nvf_play::PlaySet::Ui),
                    mount.after(nvf_play::PlaySet::Ui).before(super::show).before(nvf_play::PlaySet::Sync),
                )
                    .run_if(in_use),
            )
            .add_systems(PostUpdate, (drive.before(bevy::transform::TransformSystems::Propagate), fade).chain().run_if(in_use));
    }
}

/// The setting is on, or was turned off with the view still at a glass: it is let go first.
fn in_use(world: Res<WorldScreen>, zoom: Res<Zoom>) -> bool {
    world.enabled || zoom.at.is_some()
}

/// `mesh`, placed at `world`, with only the triangles of its glass: a piece is what shared
/// vertices join, and of those no less than half as large as the largest it is the one
/// nearest to where the player looks, from `eye` along `look`.
fn glass_piece(mesh: &Mesh, world: Affine3A, eye: Vec3, look: Vec3) -> Option<Mesh> {
    let whole = Posed::new(mesh, None, Mat4::from(world))?;
    let mut piece: Vec<usize> = (0..whole.points.len()).collect();
    fn root(piece: &[usize], mut i: usize) -> usize {
        while piece[i] != i {
            i = piece[i];
        }
        i
    }
    for t in &whole.triangles {
        let to = root(&piece, t[0]);
        for &i in &t[1..] {
            let from = root(&piece, i);
            piece[from] = to;
        }
    }
    // Each piece's area (twice), and its middle times that.
    let mut size = vec![(0.0_f32, Vec3::ZERO); piece.len()];
    for t in &whole.triangles {
        let [a, b, c] = t.map(|i| whole.points[i]);
        let area = (b - a).cross(c - a).length();
        let s = &mut size[root(&piece, t[0])];
        s.0 += area;
        s.1 += (a + b + c) / 3.0 * area;
    }
    let largest = size.iter().map(|s| s.0).fold(0.0, f32::max);
    let toward = |i: &usize| (size[*i].1 / size[*i].0 - eye).normalize_or_zero().dot(look);
    let main = (0..size.len()).filter(|i| size[*i].0 > 0.0 && size[*i].0 >= largest / 2.0).max_by(|a, b| toward(a).total_cmp(&toward(b)))?;
    let kept = whole.triangles.iter().filter(|t| root(&piece, t[0]) == main).flatten().map(|i| *i as u32).collect();
    let mut mesh = mesh.clone();
    mesh.insert_indices(Indices::U32(kept));
    Some(mesh)
}

/// The glass as a flat rectangle in Bevy space: its middle (as far out as its nearest
/// point to the viewer), its axes along the texture's, and half its size.
#[derive(Clone, Copy, Debug)]
struct Frame {
    middle: Vec3,
    right: Vec3,
    up: Vec3,
    half: Vec2,
    /// The texture runs from the lower right to the upper left: it is upside down.
    turned: bool,
}

impl Frame {
    /// The rectangle around `glass`, its axes the mean directions the texture's u and v
    /// run in over the triangles. `None` for a shape no picture can be fitted to.
    fn of(glass: &Posed) -> Option<Frame> {
        let (mut du, mut dv) = (Vec3::ZERO, Vec3::ZERO);
        for &[a, b, c] in &glass.triangles {
            let (e1, e2) = (glass.points[b] - glass.points[a], glass.points[c] - glass.points[a]);
            let (t1, t2) = (glass.uvs[b] - glass.uvs[a], glass.uvs[c] - glass.uvs[a]);
            let det = t1.perp_dot(t2);
            // The gradients weighted by the triangle's share of the texture.
            du += (e1 * t2.y - e2 * t1.y) * det.signum();
            dv += (e2 * t1.x - e1 * t2.x) * det.signum();
        }
        let right = du.try_normalize()?;
        let down = (dv - right * dv.dot(right)).try_normalize()?;
        let (up, out) = (-down, right.cross(-down));
        // Whichever way the texture lies, the viewer stands upright.
        let turned = up.y < 0.0;
        let (right, up) = if turned { (-right, -up) } else { (right, up) };
        let (mut min, mut max) = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        for p in glass.triangles.iter().flatten().map(|i| glass.points[*i]) {
            let at = Vec3::new(p.dot(right), p.dot(up), p.dot(out));
            (min, max) = (min.min(at), max.max(at));
        }
        let half = (max - min).truncate() / 2.0;
        if !half.is_finite() || half.min_element() <= 0.01 {
            return None;
        }
        let mid = (min + max) / 2.0;
        Some(Frame { middle: right * mid.x + up * mid.y + out * max.z, right, up, half, turned })
    }

    fn out(&self) -> Vec3 {
        self.right.cross(self.up)
    }

    /// Whether `eye` is far enough round to the front ([`IN_FRONT`]).
    fn seen_from(&self, eye: Vec3) -> bool {
        (eye - self.middle).normalize_or_zero().dot(self.out()) >= IN_FRONT
    }

    /// The camera square in front of the glass, all of it in view with [`MARGIN`].
    fn camera(&self, fov: f32, aspect: f32) -> Transform {
        let t = (fov / 2.0).tan().max(1e-3);
        let away = MARGIN * (self.half.y / t).max(self.half.x / (t * aspect.max(1e-3)));
        Transform::from_translation(self.middle + self.out() * away).looking_to(-self.out(), self.up)
    }
}

/// Where the glass's texture coordinates lie on the canvas: `uv * scale + offset`,
/// interface units, as wide a unit across as down on the glass.
#[derive(Clone, Copy, Debug)]
struct Fit {
    scale: Vec2,
    offset: Vec2,
    /// Canvas units over the glass's height.
    tall: f32,
}

impl Fit {
    fn of(glass: &Posed, frame: &Frame) -> Option<Fit> {
        let (mut min, mut max) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
        for uv in glass.triangles.iter().flatten().map(|i| glass.uvs[*i]) {
            (min, max) = (min.min(uv), max.max(uv));
        }
        let span = max - min;
        if !span.is_finite() || span.min_element() <= 1e-4 {
            return None;
        }
        // All of the canvas on the glass, whichever way it is short.
        let unit = (CANVAS * PAD / (2.0 * frame.half)).max_element();
        let shown = 2.0 * frame.half * unit;
        let scale = shown / span * if frame.turned { -1.0 } else { 1.0 };
        Some(Fit { scale, offset: CANVAS / 2.0 - (min + max) / 2.0 * scale, tall: shown.y })
    }

    fn canvas(&self, uv: Vec2) -> Option<Vec2> {
        let p = uv * self.scale + self.offset;
        (p.x >= 0.0 && p.y >= 0.0 && p.x < CANVAS.x && p.y < CANVAS.y).then_some(p)
    }

    /// The glass's texture coordinates into the picture's.
    fn uv_transform(&self) -> Affine2 {
        let size = TARGET.as_vec2();
        Affine2::from_scale_angle_translation(self.scale / size, 0.0, self.offset / size)
    }
}

struct Mounted {
    reference: u32,
    entity: Entity,
    material: Handle<NifMaterial>,
    picture: AssetId<Image>,
    /// The shape's own mesh, and where it was when `glass` and `frame` were made of it.
    cpu: Arc<Mesh>,
    world: Affine3A,
    /// The drawn node it hangs on, for a glass that slides.
    node: Option<Entity>,
    /// The cards, with what they showed as before.
    cards: Vec<(Entity, Visibility)>,
    /// How much of the picture shows over the idle screen, 0 to 1 ([`fade`]).
    shown: f32,
    glass: Posed,
    frame: Frame,
    fit: Fit,
}

impl Mounted {
    /// Take the glass to where its node has moved to.
    fn follow(&mut self, world: Affine3A) {
        if world.abs_diff_eq(self.world, 1e-4) {
            return;
        }
        let Some(glass) = Posed::new(&self.cpu, None, Mat4::from(world)) else { return };
        let Some(frame) = Frame::of(&glass) else { return };
        (self.world, self.glass, self.frame) = (world, glass, frame);
    }

    /// Take the picture down and show the cards again.
    fn take_down(self, commands: &mut Commands) {
        commands.entity(self.entity).try_despawn();
        for (e, was) in self.cards {
            queue_presence(commands, e, None);
            commands.entity(e).try_insert(was);
        }
    }
}

#[derive(Resource, Default)]
struct Zoom {
    at: Option<Mounted>,
    /// How far along the way, 0 the player's view, 1 the glass.
    k: f32,
    /// The player's own view, and what was last put on the camera over it.
    own: Option<Transform>,
    put: Option<Transform>,
    /// The player's view when the way in began.
    began: Option<Vec3>,
}

/// The screen of the model at `path`, if it is one of [`SCREENS`].
fn screen_of(path: &str) -> Option<&'static Screen> {
    let path = path.replace('/', "\\").to_ascii_lowercase();
    SCREENS.iter().find(|s| path.ends_with(s.model))
}

/// `path` under `meshes\`, as models are asked for.
fn mesh_path(path: &str) -> String {
    let path = path.replace('/', "\\");
    if path.to_ascii_lowercase().starts_with("meshes\\") { path } else { format!("meshes\\{path}") }
}

/// Where a reference stands, in game space: its state, else its placement (a reference has
/// no state until something changes it).
fn pose(world: &fnv_sim::World, r: FormId) -> Option<Affine3A> {
    let placed = world.placed.get(r);
    let (pos, rot, scale) = match world.peek(r) {
        Some(s) => (s.pos, s.rot, s.scale.or(placed.and_then(|p| p.scale))),
        None => placed.map(|p| (p.pos, p.rot, p.scale))?,
    };
    Some(nvf_play::moved::ref_affine(pos, rot, scale.filter(|s| *s > 0.0).unwrap_or(1.0)))
}

/// Smooth at both ends.
fn ease(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

fn between(own: &Transform, glass: &Transform, k: f32) -> Transform {
    Transform { translation: own.translation.lerp(glass.translation, k), rotation: own.rotation.slerp(glass.rotation, k), scale: own.scale }
}

/// Decide for a terminal that opened whether its own screen is used, and put the picture
/// on it; take the picture off again once the view is back.
#[allow(clippy::too_many_arguments)]
fn mount(
    mut commands: Commands,
    screen: Res<TerminalScreen>,
    picture: Option<Res<TerminalImage>>,
    touch: Option<Res<touch::Settings>>,
    script: Option<Res<ScriptState>>,
    sim: Option<Res<SimState>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    eyes: Query<&GlobalTransform, With<PlayerCamera>>,
    (rigs, drawn): (Query<&DoorRig>, Query<(&GlobalTransform, &Visibility)>),
    mut world: ResMut<WorldScreen>,
    mut zoom: ResMut<Zoom>,
    mut projected: Option<ResMut<ProjectedGlassScale>>,
    mut models: ModelCtx,
) {
    let Some(session) = screen.0.as_ref().filter(|_| world.enabled) else {
        if world.state != WorldScreenState::Undecided {
            world.state = WorldScreenState::Undecided;
        }
        if zoom.k <= 0.0 {
            if let Some(m) = zoom.at.take() {
                m.take_down(&mut commands);
                info!("terminal zoom: the view is the player's again");
            }
        }
        return;
    };
    let Some(picture) = picture else { return };
    if world.state == WorldScreenState::Undecided {
        // One still on its way back makes room, unless it is the same terminal again.
        if zoom.at.as_ref().is_some_and(|m| m.reference != session.reference.0) {
            if let Some(m) = zoom.at.take() {
                m.take_down(&mut commands);
            }
            zoom.k = 0.0;
        }
        if zoom.at.is_none() && !touch.is_some_and(|t| t.enabled) {
            let model = script.as_deref().and_then(|s| s.rt.as_ref()).and_then(|rt| fnv_game::nif_blocks::model_of(&rt.game, session.base));
            let mounted = model.as_deref().and_then(|path| {
                let screen = screen_of(path)?;
                let view = eyes.single().ok()?;
                let on = if screen.slides {
                    let rig = rigs.iter().find(|r| r.form_id == session.reference.0)?;
                    let node = rig.node(screen.glass)?;
                    let cards = screen.cards.iter().filter_map(|c| rig.node(c)).filter_map(|e| Some((e, *drawn.get(e).ok()?.1))).collect();
                    On::Node { node, at: drawn.get(node).ok()?.0.affine(), cards }
                } else {
                    On::Place(Affine3A::from_rotation_x(-std::f32::consts::FRAC_PI_2) * pose(&sim.as_deref()?.world, session.reference)?)
                };
                put_up(&mut commands, &mut models, (&mesh_path(path), screen.glass), session.reference.0, on, view, &picture)
            });
            match &mounted {
                Some(m) => info!("terminal zoom: {} on its own screen, {:.1} x {:.1} units", session.reference, 2.0 * m.frame.half.x, 2.0 * m.frame.half.y),
                None => info!("terminal zoom: {} has no screen to use, or not from here ({}); the monitor is drawn", session.reference, model.as_deref().unwrap_or("no model")),
            }
            zoom.at = mounted;
        }
        world.state = if zoom.at.is_some() { WorldScreenState::On } else { WorldScreenState::Off };
    }
    let Some(m) = zoom.at.as_mut() else { return };
    // The picture is a new one when the window's size asks for another raster.
    if m.picture != picture.image.id() {
        if let Some(mut mat) = models.materials.get_mut(&m.material) {
            mat.base.base_color_texture = Some(picture.image.clone());
            m.picture = picture.image.id();
        }
    }
    if let Ok(w) = windows.single() {
        let px = UVec2::new(w.physical_width().max(1), w.physical_height().max(1));
        // The glass's height in the view, pixels, over the canvas units it shows.
        let high = (px.y as f32 / MARGIN).min(px.x as f32 / MARGIN * m.frame.half.y / m.frame.half.x);
        publish_projected_scale(projected.as_deref_mut(), ProjectedGlassScale::for_viewport(px, high / m.fit.tall));
    }
}

/// What a glass stands on.
enum On {
    /// The placed reference, here: the glass is where the model has it.
    Place(Affine3A),
    /// The glass's own drawn node, now here, with the cards before it.
    Node { node: Entity, at: Affine3A, cards: Vec<(Entity, Visibility)> },
}

fn put_up(commands: &mut Commands, models: &mut ModelCtx, (path, shape): (&str, &str), reference: u32, on: On, view: &GlobalTransform, picture: &TerminalImage) -> Option<Mounted> {
    let model = models.model_with_cpu_pinned(path)?;
    let s = model.shapes.iter().find(|s| s.name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(shape)))?;
    let (world, node, cards) = match on {
        // A placed reference's transform stands for the root's (`PreparedModel::root`).
        On::Place(place) => (place * s.transform, None, Vec::new()),
        On::Node { node, at, cards } => (at, Some(node), cards),
    };
    let cpu = Arc::new(glass_piece(s.cpu.as_deref()?, world, view.translation(), *view.forward())?);
    let glass = Posed::new(&cpu, None, Mat4::from(world))?;
    let frame = Frame::of(&glass)?;
    if !frame.seen_from(view.translation()) {
        return None;
    }
    let fit = Fit::of(&glass, &frame)?;
    let idle = models.materials.get(&s.material).cloned().unwrap_or_default();
    let material = models.materials.add(picture_material(idle, picture.image.clone(), fit.uv_transform()));
    let mesh = models.meshes.add(Mesh::clone(&cpu));
    let lifted = Affine3A::from_translation(frame.out() * LIFT) * world;
    let at = if node.is_some() { world.inverse() * lifted } else { lifted };
    let entity = commands
        .spawn((Name::new("Terminal screen in the world"), Mesh3d(mesh), MeshMaterial3d(material.clone()), Transform::from_matrix(Mat4::from(at)), NotShadowCaster, NotShadowReceiver, InCurrentPlace))
        .id();
    if let Some(node) = node {
        commands.entity(entity).insert(ChildOf(node));
    }
    Some(Mounted { reference, entity, material, picture: picture.image.id(), cpu, world, node, cards, shown: 0.0, glass, frame, fit })
}

/// The material of the picture, made of the idle glass's: as the monitor's glass
/// (`super::spawn_monitor`) the picture as it is, unlit. It is blended over the idle screen,
/// at first not seen at all ([`fade`]), and stays blended at the glass: a change to an
/// opaque one there could leave it undrawn for a moment.
fn picture_material(mut m: NifMaterial, picture: Handle<Image>, uv: Affine2) -> NifMaterial {
    m.base.base_color = Color::WHITE.with_alpha(0.0);
    m.base.base_color_texture = Some(picture);
    m.base.emissive_texture = None;
    m.base.emissive = LinearRgba::BLACK;
    m.base.normal_map_texture = None;
    m.base.unlit = true;
    m.base.alpha_mode = AlphaMode::Blend;
    m.base.uv_transform = uv;
    m.extension.depth_write = false;
    m.extension.alpha_cut = 0.0;
    // It lies on the glass: not faded for being near what is behind it.
    m.extension.soft = Vec4::ZERO;
    nvf_assets::authored::clear_for_unlit_copy(&mut m);
    m
}

/// Let the picture come in over the idle screen, and the cards go, as far as the view is on
/// its way to the glass; the other way round on the way back [design].
fn fade(mut commands: Commands, mut zoom: ResMut<Zoom>, mut materials: ResMut<Assets<NifMaterial>>) {
    let shown = ease(zoom.k);
    if zoom.at.as_ref().is_none_or(|m| m.shown == shown) {
        return;
    }
    let Some(m) = zoom.at.as_mut() else { return };
    m.shown = shown;
    if let Some(mut mat) = materials.get_mut(&m.material) {
        mat.base.base_color.set_alpha(shown);
    }
    for (e, was) in &m.cards {
        queue_presence(&mut commands, *e, Some(1.0 - shown));
        commands.entity(*e).try_insert(if shown < 1.0 { *was } else { Visibility::Hidden });
    }
}

/// The window's pointer on the terminal's own glass, once the view is there.
fn point(world: Res<WorldScreen>, zoom: Res<Zoom>, cams: Query<(&Camera, &GlobalTransform), With<PlayerCamera>>, windows: Query<&Window, With<PrimaryWindow>>, mut pointer: ResMut<TerminalPointer>) {
    let Some(m) = zoom.at.as_ref().filter(|_| world.state == WorldScreenState::On) else { return };
    if !world.there {
        pointer.canvas = None;
        return;
    }
    let (Ok((cam, at)), Ok(window)) = (cams.single(), windows.single()) else { return };
    let ray = window.physical_cursor_position().and_then(|c| map_cursor_to_viewport(c, window, cam)).and_then(|c| cam.viewport_to_world(at, c).ok());
    pointer.canvas = ray.and_then(|r| m.glass.hit(r.origin, Vec3::from(r.direction))).and_then(|(_, uv)| m.fit.canvas(uv));
}

/// The vertical field of view the camera is drawn with: `fov`, or a wide split-screen
/// half's, which is put on the camera only after this module has placed it
/// (`crate::split::view`) [observed: a 2560x720 half cut the screen's first lines off].
fn drawn_fov(fov: f32, half: Option<&HalfAspect>) -> f32 {
    half.and_then(|h| h.0).map_or(fov, |aspect| split_vertical_fov(fov, aspect))
}

/// Say whether the view has come to the glass.
fn arrive(world: &mut ResMut<WorldScreen>, there: bool) {
    if world.there != there {
        world.there = there;
    }
}

/// Put the camera on its way between the player's view and the glass. A glass that is gone,
/// or that the player was moved away from ([`JUMP`]), is let go at once; if its terminal is
/// still open, the monitor is drawn for the rest of its use [design].
fn drive(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut world: ResMut<WorldScreen>,
    nodes: Query<&GlobalTransform, Without<PlayerCamera>>,
    half: Option<Res<HalfAspect>>,
    mut zoom: ResMut<Zoom>,
    mut cams: Query<(&mut Transform, &Projection), With<PlayerCamera>>,
) {
    let Zoom { at, k, own, put, began } = &mut *zoom;
    let (Some(m), Ok((mut t, projection))) = (at.as_mut(), cams.single_mut()) else {
        (*k, *own, *put, *began) = (0.0, None, None, None);
        arrive(&mut world, false);
        return;
    };
    // Where its node was drawn last: one that is gone (its cell left) lets the view go.
    let gone = m.node.is_some_and(|n| match nodes.get(n) {
        Ok(now) => {
            m.follow(now.affine());
            false
        }
        Err(_) => true,
    });
    // What is on the camera is the player's view, unless nobody placed it since.
    if *put != Some(*t) || own.is_none() {
        *own = Some(*t);
    }
    let view = own.unwrap_or(*t);
    let start = *began.get_or_insert(view.translation);
    let on = world.state == WorldScreenState::On;
    let moved = view.translation.distance(start) > JUMP;
    if on && (gone || moved) {
        info!("terminal zoom: {} let go ({}); the monitor is drawn", FormId(m.reference), if gone { "its screen is gone" } else { "the player was moved" });
        if let Some(m) = at.take() {
            m.take_down(&mut commands);
        }
        world.state = WorldScreenState::Off;
        arrive(&mut world, false);
        (*k, *own, *put, *began) = (0.0, None, None, None);
        *t = view;
        return;
    }
    let step = if on { time.delta_secs() / IN_SECONDS } else { -time.delta_secs() / OUT_SECONDS };
    let was = *k;
    *k = (*k + step).clamp(0.0, 1.0);
    if gone || moved {
        *k = 0.0;
    }
    arrive(&mut world, on && *k >= 1.0);
    if was < 1.0 && *k >= 1.0 {
        info!("terminal zoom: at the glass");
    }
    if *k <= 0.0 {
        (*own, *put, *began) = (None, None, None);
        *t = view;
        return;
    }
    let Projection::Perspective(p) = projection else { return };
    let to = between(&view, &m.frame.camera(drawn_fov(p.fov, half.as_deref()), p.aspect_ratio), ease(*k));
    if to.translation.is_finite() && to.rotation.is_finite() {
        *t = to;
        *put = Some(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up glass: 20 wide and 16 high, bulging 1 at the middle, facing Bevy's +X,
    /// its texture from (0.1, 0.2) at the top left to (0.9, 0.8).
    fn glass() -> Posed {
        let uv = |x: f32, y: f32| Vec2::new(0.1 + 0.8 * x, 0.2 + 0.6 * y);
        // Seen from +X with Y up, right is -Z.
        let at = |x: f32, y: f32, out: f32| Vec3::new(100.0 + out, 50.0 + 8.0 - 16.0 * y, 10.0 - 20.0 * x);
        let spots = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (1.0, 1.0, 0.0), (0.0, 1.0, 0.0), (0.5, 0.5, 1.0)];
        Posed {
            points: spots.iter().map(|&(x, y, o)| at(x, y, o)).collect(),
            uvs: spots.iter().map(|&(x, y, _)| uv(x, y)).collect(),
            triangles: vec![[0, 4, 1], [1, 4, 2], [2, 4, 3], [3, 4, 0]],
        }
    }

    fn mesh_of(g: &Posed) -> Mesh {
        Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::all())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, g.points.iter().map(|p| p.to_array()).collect::<Vec<_>>())
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, g.uvs.iter().map(|p| p.to_array()).collect::<Vec<_>>())
            .with_inserted_indices(Indices::U32(g.triangles.iter().flatten().map(|i| *i as u32).collect()))
    }

    /// The wall terminals' texture is upside down on the glass (seen in game: the view
    /// turned over on its way there): the view stays upright and the picture is turned.
    #[test]
    fn an_upside_down_texture_turns_the_picture_and_not_the_view() {
        let (g, mut t) = (glass(), glass());
        t.uvs.iter_mut().for_each(|uv| *uv = Vec2::ONE - *uv);
        let (f, tf) = (Frame::of(&g).unwrap(), Frame::of(&t).unwrap());
        assert!(tf.turned && !f.turned);
        assert!(tf.up.distance(f.up) < 1e-4 && tf.right.distance(f.right) < 1e-4 && tf.out().distance(f.out()) < 1e-4);
        assert!(tf.camera(0.9, 1.6).rotation.angle_between(f.camera(0.9, 1.6).rotation) < 1e-3);
        // The same spot of the glass shows the same spot of the canvas.
        let (fit, tfit) = (Fit::of(&g, &f).unwrap(), Fit::of(&t, &tf).unwrap());
        let uv = Vec2::new(0.4, 0.35);
        assert!(fit.canvas(uv).unwrap().distance(tfit.canvas(Vec2::ONE - uv).unwrap()) < 1e-2);
        assert!(fit.canvas(uv).unwrap().x < CANVAS.x / 2.0 && fit.canvas(uv).unwrap().y < CANVAS.y / 2.0);
    }

    /// The wall terminals' shape has a lamp beside the glass: it does not move the picture.
    #[test]
    fn a_small_piece_beside_the_glass_is_left_out() {
        let g = glass();
        let mut both = glass();
        both.points.extend([Vec3::new(90.0, 50.0, 14.0), Vec3::new(95.0, 50.0, 14.0), Vec3::new(95.0, 55.0, 14.0)]);
        both.uvs.extend([Vec2::new(0.0, 0.9), Vec2::new(0.1, 0.9), Vec2::new(0.1, 1.0)]);
        both.triangles.insert(0, [5, 6, 7]);
        let kept = Posed::new(&glass_piece(&mesh_of(&both), Affine3A::IDENTITY, Vec3::new(92.0, 52.0, 60.0), Vec3::NEG_Z).unwrap(), None, Mat4::IDENTITY).unwrap();
        assert_eq!(kept.triangles, g.triangles);
        let (f, want) = (Frame::of(&kept).unwrap(), Frame::of(&g).unwrap());
        assert!(f.middle.distance(want.middle) < 1e-3 && f.half.distance(want.half) < 1e-3);
        let (fit, wanted) = (Fit::of(&kept, &f).unwrap(), Fit::of(&g, &want).unwrap());
        assert!(fit.offset.distance(wanted.offset) < 1e-2);
    }

    /// The overseer's desk has two screens in one shape: the one looked at is used.
    #[test]
    fn of_two_screens_the_one_looked_at_is_the_glass() {
        let g = glass();
        // Side by side along the glass, which faces +X.
        let (mut both, n, aside) = (glass(), g.points.len(), Vec3::NEG_Z * 40.0);
        both.points.extend(g.points.iter().map(|p| *p + aside));
        both.uvs.extend(g.uvs.iter().copied());
        both.triangles.extend(g.triangles.iter().map(|t| t.map(|i| i + n)));
        let mesh = mesh_of(&both);
        let f = Frame::of(&g).unwrap();
        let eye = f.middle + aside / 2.0 + f.out() * 60.0;
        let used = |at: Vec3| {
            let kept = glass_piece(&mesh, Affine3A::IDENTITY, eye, (at - eye).normalize()).unwrap();
            Frame::of(&Posed::new(&kept, None, Mat4::IDENTITY).unwrap()).unwrap().middle
        };
        assert!(used(f.middle).distance(f.middle) < 1e-3);
        assert!(used(f.middle + aside).distance(f.middle + aside) < 1e-3);
    }

    /// Off by default, and then nothing of this module runs.
    #[test]
    fn nothing_runs_until_the_setting_is_on() {
        let mut app = App::new();
        app.init_resource::<WorldScreen>().init_resource::<Zoom>();
        let runs = |app: &mut App| app.world_mut().run_system_cached(in_use).unwrap();
        assert!(!runs(&mut app));
        assert!(!app.world().resource::<WorldScreen>().holds_back(), "the monitor is drawn");
        app.world_mut().resource_mut::<WorldScreen>().enabled = true;
        assert!(runs(&mut app));
    }

    /// A top or bottom split-screen half is drawn with a narrower angle than the camera
    /// holds while it is placed: the whole glass is in view all the same.
    #[test]
    fn the_glass_is_in_view_on_a_split_screen_half() {
        let f = Frame::of(&glass()).unwrap();
        let (fov, aspect) = (0.9_f32, 2560.0 / 720.0);
        let half = HalfAspect(Some(aspect));
        let drawn = split_vertical_fov(fov, aspect);
        assert!(drawn < fov);
        let fits = |t: Transform| f.half.y / (t.translation - f.middle).dot(f.out()) <= (drawn / 2.0).tan();
        assert!(fits(f.camera(drawn_fov(fov, Some(&half)), aspect)));
        assert!(!fits(f.camera(fov, aspect)), "placed for the wrong angle it is cut off");
        assert_eq!(drawn_fov(fov, Some(&HalfAspect(None))), fov);
        assert_eq!(drawn_fov(fov, None), fov);
    }

    #[test]
    fn the_frame_follows_the_texture_and_faces_the_viewer() {
        let f = Frame::of(&glass()).unwrap();
        assert!(f.right.distance(Vec3::NEG_Z) < 1e-4, "{f:?}");
        assert!(f.up.distance(Vec3::Y) < 1e-4, "{f:?}");
        assert!(f.out().distance(Vec3::X) < 1e-4, "{f:?}");
        assert!(f.half.distance(Vec2::new(10.0, 8.0)) < 1e-3, "{f:?}");
        assert!(f.middle.distance(Vec3::new(101.0, 50.0, 0.0)) < 1e-3, "{f:?}");
    }

    #[test]
    fn the_glass_is_not_gone_to_from_behind_or_edge_on() {
        let f = Frame::of(&glass()).unwrap();
        let at = |x: f32, z: f32| f.seen_from(f.middle + Vec3::new(x, 0.0, z));
        assert!(at(80.0, 0.0) && at(60.0, 60.0) && at(60.0, -60.0));
        assert!(!at(-80.0, 0.0) && !at(-10.0, 80.0) && !at(5.0, 80.0));
    }

    #[test]
    fn the_whole_glass_is_in_view_at_any_window_shape() {
        let (g, fov) = (glass(), 0.9_f32);
        let f = Frame::of(&g).unwrap();
        for aspect in [0.6, 1.0, 16.0 / 9.0, 32.0 / 9.0] {
            let cam = f.camera(fov, aspect);
            let view = cam.to_matrix().inverse();
            for p in &g.points {
                let v = view.transform_point3(*p);
                assert!(v.z < -5.0, "in front of the near plane: {v}");
                let t = (fov / 2.0).tan();
                assert!((v.y / -v.z).abs() <= t && (v.x / -v.z).abs() <= t * aspect, "{aspect}: {v}");
            }
        }
    }

    #[test]
    fn the_canvas_lies_whole_and_square_on_the_glass() {
        let g = glass();
        let f = Frame::of(&g).unwrap();
        let fit = Fit::of(&g, &f).unwrap();
        // The middle is the middle, and the corners of the glass are off the canvas.
        assert!(fit.canvas(Vec2::new(0.5, 0.5)).unwrap().distance(CANVAS / 2.0) < 1e-2);
        assert_eq!(fit.canvas(Vec2::new(0.1, 0.2)), None);
        // As many units to a game unit across as down.
        let per = fit.scale * Vec2::new(0.8, 0.6) / (2.0 * f.half);
        assert!((per.x - per.y).abs() < 1e-3, "{per}");
        // The material's transform says the same as the pointer.
        let uv = Vec2::new(0.42, 0.61);
        let drawn = fit.uv_transform().transform_point2(uv) * TARGET.as_vec2();
        assert!(drawn.distance(fit.canvas(uv).unwrap()) < 1e-2);
    }

    /// What the mouse is on is what is drawn there: a ray from the camera at the glass to a
    /// spot on it finds that spot of the canvas, on the bulge too.
    #[test]
    fn a_ray_from_the_zoomed_view_finds_the_spot_it_points_at() {
        let g = glass();
        let f = Frame::of(&g).unwrap();
        let fit = Fit::of(&g, &f).unwrap();
        let eye = f.camera(0.9, 16.0 / 9.0).translation;
        for t in &g.triangles {
            for w in [[0.4, 0.4, 0.2], [0.2, 0.6, 0.2], [0.3, 0.3, 0.4]] {
                let spot = (0..3).fold(Vec3::ZERO, |s, i| s + g.points[t[i]] * w[i]);
                let uv = (0..3).fold(Vec2::ZERO, |s, i| s + g.uvs[t[i]] * w[i]);
                let (_, found) = g.hit(eye, (spot - eye).normalize()).expect("on the glass");
                assert!(found.distance(uv) < 1e-3, "{found} for {uv}");
                let (a, b) = (fit.canvas(found).unwrap(), fit.canvas(uv).unwrap());
                assert!(a.distance(b) < 1.0, "{a} for {b}");
            }
        }
    }

    #[test]
    fn the_way_starts_at_the_players_view_and_ends_at_the_glass() {
        let own = Transform::from_xyz(160.0, 60.0, 5.0).looking_at(Vec3::new(100.0, 50.0, 0.0), Vec3::Y);
        let to = Frame::of(&glass()).unwrap().camera(1.0, 1.5);
        assert_eq!(between(&own, &to, ease(0.0)).translation, own.translation);
        assert!(between(&own, &to, ease(1.0)).translation.distance(to.translation) < 1e-3);
        assert!(ease(0.25) < 0.25 && ease(0.75) > 0.75);
    }

    /// A wall terminal shuts while the view is still leaving it: the glass goes along.
    #[test]
    fn the_glass_goes_where_its_node_goes() {
        let g = glass();
        let mesh = mesh_of(&g);
        let at = Posed::new(&mesh, None, Mat4::IDENTITY).unwrap();
        let frame = Frame::of(&at).unwrap();
        let fit = Fit::of(&at, &frame).unwrap();
        let mut m = Mounted { reference: 1, entity: Entity::PLACEHOLDER, material: default(), picture: default(), cpu: Arc::new(mesh), world: Affine3A::IDENTITY, node: None, cards: Vec::new(), shown: 0.0, glass: at, frame, fit };
        m.follow(Affine3A::from_translation(Vec3::new(-8.0, 1.0, 0.0)));
        assert!(m.frame.middle.distance(frame.middle + Vec3::new(-8.0, 1.0, 0.0)) < 1e-3);
        assert!(m.glass.points[0].distance(g.points[0] + Vec3::new(-8.0, 1.0, 0.0)) < 1e-3);
        assert!(m.frame.out().distance(frame.out()) < 1e-4);
    }

    /// An app with a terminal open on its own screen, the view all the way there, and what
    /// it stands on: the camera, the glass's node, the picture on it and a hidden card.
    fn at_a_glass(slides: bool) -> (App, [Entity; 4]) {
        let mut app = App::new();
        app.init_resource::<Time<Real>>();
        let own = Transform::from_xyz(160.0, 60.0, 5.0).looking_at(Vec3::new(100.0, 50.0, 0.0), Vec3::Y);
        let w = app.world_mut();
        let camera = w.spawn((PlayerCamera, own, Projection::Perspective(default()))).id();
        let node = w.spawn(GlobalTransform::IDENTITY).id();
        let entity = w.spawn_empty().id();
        let card = w.spawn(Visibility::Hidden).id();
        let cpu = mesh_of(&glass());
        let at = Posed::new(&cpu, None, Mat4::IDENTITY).unwrap();
        let frame = Frame::of(&at).unwrap();
        let fit = Fit::of(&at, &frame).unwrap();
        let m = Mounted {
            reference: 1, entity, material: default(), picture: default(), cpu: Arc::new(cpu), world: Affine3A::IDENTITY,
            node: slides.then_some(node), cards: vec![(card, Visibility::Inherited)], shown: 1.0, glass: at, frame, fit,
        };
        w.insert_resource(WorldScreen { enabled: true, state: WorldScreenState::On, there: false });
        w.insert_resource(Zoom { at: Some(m), k: 1.0, own: None, put: None, began: None });
        w.run_system_cached(drive).unwrap();
        assert!(w.get::<Transform>(camera).unwrap().translation.distance(own.translation) > 1.0, "at the glass");
        assert!(w.resource::<WorldScreen>().on() && w.resource::<WorldScreen>().there);
        (app, [camera, node, entity, card])
    }

    /// The picture starts unseen over the idle glass, and is drawn as it is.
    #[test]
    fn the_picture_starts_unseen_over_the_idle_screen() {
        let mut idle = NifMaterial::default();
        idle.base.base_color = Color::BLACK;
        idle.extension.alpha_cut = 0.5;
        idle.extension.soft = Vec4::ONE;
        let m = picture_material(idle, default(), Affine2::IDENTITY);
        assert_eq!(m.base.base_color, Color::WHITE.with_alpha(0.0));
        assert!(matches!(m.base.alpha_mode, AlphaMode::Blend) && m.base.unlit);
        assert!(!m.extension.depth_write && m.extension.alpha_cut == 0.0 && m.extension.soft == Vec4::ZERO);
    }

    /// The picture comes and the still text goes with the view, and the text is given back
    /// its own material and look in the end.
    #[test]
    fn the_picture_comes_and_the_cards_go_with_the_view() {
        let (mut app, [_, _, _, card]) = at_a_glass(true);
        let w = app.world_mut();
        let mut materials = Assets::<NifMaterial>::default();
        let picture = materials.add(picture_material(default(), default(), Affine2::IDENTITY));
        let mut text = NifMaterial::default();
        text.base.base_color.set_alpha(0.8);
        text.base.alpha_mode = AlphaMode::Add;
        let own = materials.add(text);
        w.insert_resource(materials);
        w.entity_mut(card).insert(MeshMaterial3d(own.clone()));
        w.resource_mut::<Zoom>().at.as_mut().unwrap().material = picture.clone();
        let mut at = |k: f32| {
            w.resource_mut::<Zoom>().k = k;
            w.run_system_cached(fade).unwrap();
            let materials = w.resource::<Assets<NifMaterial>>();
            let alpha = |h: &Handle<NifMaterial>| materials.get(h).unwrap().base.base_color.alpha();
            (alpha(&picture), alpha(&w.get::<MeshMaterial3d<NifMaterial>>(card).unwrap().0), *w.get::<Visibility>(card).unwrap())
        };
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        let (p, c, v) = at(0.5);
        assert!(near(p, 0.5) && near(c, 0.4) && v == Visibility::Inherited, "{p} {c}");
        let (p, c, v) = at(1.0);
        assert!(near(p, 1.0) && near(c, 0.0) && v == Visibility::Hidden, "{p} {c}");
        let (p, c, v) = at(0.25);
        assert!(near(p, ease(0.25)) && near(c, 0.8 * (1.0 - ease(0.25))) && v == Visibility::Inherited, "{p} {c}");
        let m = w.resource_mut::<Zoom>().at.take().unwrap();
        m.take_down(&mut w.commands());
        w.flush();
        assert_eq!(w.get::<MeshMaterial3d<NifMaterial>>(card).unwrap().0, own);
        assert_eq!(w.resource::<Assets<NifMaterial>>().get(&own).unwrap().base.base_color.alpha(), 0.8);
    }

    /// After a seamless door the player's camera sees another render layer than the plain one:
    /// the picture is drawn there too, on a desk terminal (under no root) and on a wall one
    /// (under its drawn node).
    #[test]
    fn the_picture_is_drawn_in_the_place_a_seamless_door_led_to() {
        use crate::place_layers::{twin, PlaceLayersPlugin, PlaceRoot, PlaceSlots, Slot};
        use bevy::camera::visibility::RenderLayers;
        use bevy::ecs::system::RunSystemOnce;
        for (slot, slides) in Slot::ALL.into_iter().flat_map(|s| [(s, false), (s, true)]) {
            let (mut app, _files) = crate::outfits::tests::asset_fixture();
            app.add_plugins(PlaceLayersPlugin).insert_resource(PlaceSlots { current: slot, staged: None });
            let w = app.world_mut();
            let root = w.spawn(PlaceRoot { slot }).id();
            let node = w.spawn(ChildOf(root)).id();
            let picture = TerminalImage { image: default(), camera: Entity::PLACEHOLDER, scale: 1.0 };
            // The fixture's square stands for the glass, which faces -Z.
            let entity = w
                .run_system_once(move |mut commands: Commands, mut models: ModelCtx| {
                    let on = if slides { On::Node { node, at: Affine3A::IDENTITY, cards: Vec::new() } } else { On::Place(Affine3A::IDENTITY) };
                    let view = GlobalTransform::from(Transform::from_xyz(0.5, 0.5, -40.0).looking_at(Vec3::ZERO, Vec3::Y));
                    put_up(&mut commands, &mut models, ("meshes\\armour.nif", "armour"), 1, on, &view, &picture).map(|m| m.entity)
                })
                .unwrap()
                .expect("the picture is up");
            app.update();
            let drawn = app.world().get::<RenderLayers>(entity).cloned().unwrap_or_default();
            assert!(drawn.intersects(&twin(slot, &RenderLayers::default())), "{slot:?}, slides {slides}: the camera does not see {drawn:?}");
        }
    }

    /// The pointer waits until the view has come to the glass, and again on the way back.
    #[test]
    fn the_pointer_waits_for_the_view() {
        use nvf_play::terminal::{Page, PointerWait, Session};
        let (mut app, _) = at_a_glass(false);
        let w = app.world_mut();
        w.insert_resource(TerminalScreen(Some(Session { reference: FormId(1), base: FormId(2), page: Page::LockedOut(default()) })));
        let waits = |w: &mut World| w.run_system_cached(|p: PointerWait| p.waits()).unwrap();
        let lit = |w: &mut World| {
            w.insert_resource(TerminalPointer { canvas: Some(Vec2::ONE) });
            w.run_system_cached(point).unwrap();
            w.resource::<TerminalPointer>().canvas.is_some()
        };
        assert!(!waits(w), "at the glass");
        // No time goes by in a test: the view stands where it is put.
        w.resource_mut::<Zoom>().k = 0.9;
        w.run_system_cached(drive).unwrap();
        assert!(waits(w) && !lit(w), "on the way");
        w.resource_mut::<Zoom>().k = 1.0;
        w.run_system_cached(drive).unwrap();
        assert!(!waits(w), "there again");
        w.resource_mut::<WorldScreen>().state = WorldScreenState::Undecided;
        w.run_system_cached(drive).unwrap();
        assert!(!w.resource::<WorldScreen>().there, "on the way back");
        // Nothing holds the pointer of any other menu, nor of the monitor.
        w.insert_resource(TerminalScreen(None));
        assert!(!waits(w), "no terminal is open");
    }

    /// The glass was let go with its terminal still open: nothing keeps the monitor away.
    fn assert_let_go(app: &App, [camera, _, entity, card]: [Entity; 4], own: Transform) {
        let w = app.world();
        assert_eq!(w.resource::<WorldScreen>().state, WorldScreenState::Off);
        assert!(!w.resource::<WorldScreen>().holds_back(), "the monitor is drawn");
        assert!(!w.resource::<WorldScreen>().there);
        assert!(w.resource::<Zoom>().at.is_none());
        assert_eq!(*w.get::<Transform>(camera).unwrap(), own, "the view is the player's");
        assert!(w.get_entity(entity).is_err(), "the picture is down");
        assert_eq!(w.get::<Visibility>(card), Some(&Visibility::Inherited));
    }

    /// A wall terminal's drawn node goes with its cell while the terminal is open.
    #[test]
    fn a_glass_that_is_gone_gives_way_to_the_monitor() {
        let (mut app, all) = at_a_glass(true);
        let own = Transform::from_xyz(161.0, 60.0, 5.0);
        let w = app.world_mut();
        w.despawn(all[1]);
        *w.get_mut::<Transform>(all[0]).unwrap() = own;
        w.run_system_cached(drive).unwrap();
        assert_let_go(&app, all, own);
    }

    /// A script moves the player away from an open terminal: the view goes along. A short
    /// way is no such move.
    #[test]
    fn a_player_moved_away_from_an_open_terminal_gets_the_monitor() {
        let (mut app, all) = at_a_glass(false);
        let w = app.world_mut();
        *w.get_mut::<Transform>(all[0]).unwrap() = Transform::from_xyz(160.0 + JUMP / 2.0, 60.0, 5.0);
        w.run_system_cached(drive).unwrap();
        assert!(w.resource::<WorldScreen>().on() && w.resource::<Zoom>().at.is_some());
        let own = Transform::from_xyz(160.0 + 2.0 * JUMP, 60.0, 5.0);
        *w.get_mut::<Transform>(all[0]).unwrap() = own;
        w.run_system_cached(drive).unwrap();
        assert_let_go(&app, all, own);
    }

    #[test]
    fn only_a_known_model_has_a_screen() {
        let glass = |p: &str| screen_of(p).map(|s| (s.glass, s.slides));
        assert_eq!(glass("Terminals\\TerminalDesk01.NIF"), Some(("TerminalDesk01base:1", false)));
        assert_eq!(glass("meshes/terminals/terminaldesk01.nif"), Some(("TerminalDesk01base:1", false)));
        assert_eq!(glass("Terminals\\Terminal01.NIF"), Some(("T01Screen01:1", true)));
        assert_eq!(glass("terminals\\terminal02.nif"), Some(("T01Screen02:1", true)));
        assert_eq!(glass("Terminals\\TerminalDeskR01.NIF"), Some(("TerminalDesk01base:1", false)));
        assert_eq!(glass("Dungeons\\VaultRuined\\Clutter\\TerminalDeskR01.NIF"), Some(("TerminalDeskR01:1", false)));
        assert_eq!(glass("NVDLC01\\Terminals\\NVDLC01_TerminalDesk01.NIF"), Some(("TerminalDesk01base:1", false)));
        assert_eq!(glass("Clutter\\Consoles\\Mainframe01.NIF"), Some(("MainframeScreen01:0", false)));
        assert_eq!(glass("Dungeons\\Vault\\Accessories\\VControlPanel04.NIF"), Some(("VControlPanel04base:2", false)));
        assert_eq!(glass("NVDLC03\\Dungeons\\NVDLC03ControlPanel04Blue.NIF"), Some(("VControlPanel04base:2", false)));
        assert_eq!(glass("Dungeons\\Vault\\Accessories\\VOverseerTerminal01.NIF"), Some(("VOverseerTerminal01:1", false)));
        assert_eq!(glass("terminals\\terminalinterface01.nif"), None);
        assert_eq!(mesh_path("Terminals\\TerminalDesk01.NIF"), "meshes\\Terminals\\TerminalDesk01.NIF");
    }
}
