//! Five Finger Fillet, inspired by Luke2172's game. The knife's vertical
//! projection onto the table centres the gap row. The player supplies yaw.
//! A vanilla idle supplies the body, with both arms solved over it and the
//! vanilla knife attached under Bip01 R Hand. The same gap coordinates drive
//! contact, screen projection and the flat fallback. No external clips required.

use crate::furniture::{BodyClip, BodyOverride};
use crate::player_body::PlayerBody;
use bevy::prelude::*;
use fnv_game::fillet::{self, State as FState, Strike};
use fnv_sim::FormId;
use nvf_assets::actor::{ActorCtx, ActorParts};
use nvf_assets::anim_play::Clip;
use nvf_assets::model::{ModelCtx, PreparedModel};
use nvf_play::control::{PlayerControl, Pov};
use nvf_play::minigames::{self, FPage, FPose, FilletScreen, FilletStage};
use nvf_play::player::Player;
use nvf_play::sim::SimState;
use nvf_play::space::to_bevy;
use nvf_play::PlayerCamera;
use crate::codemod_content::StaticNifRoot;
use std::sync::Arc;

/// A warm lamp over the table for as long as the stage is up, in light-record brightness
/// [design: the saloon's own light leaves the hands near black; this one is soft, no shadows].
const LAMP: f32 = 1.4;
const LAMP_RANGE: f32 = 140.0;
/// Where it hangs, table-local: over and a little behind the hands.
const LAMP_AT: Vec3 = Vec3::new(2.0, -8.0, 38.0);

#[derive(Component)]
struct StageLamp;

pub(crate) const SERIAL: u32 = 0xF111_E700;
const CAMERA_MOVE: f32 = 0.5;
const HEAD_ARC: f32 = 14.0;
const KNIFE: &str = r"meshes\weapons\1handmelee\combatknife.nif";
/// The fist closes this share of the knife's length from the pommel (the handle's middle)
/// [design: the handle is about the first third of the knife].
const HANDLE_MID: f32 = 0.18;
/// The blade leans this far from straight down, radians [design: owner: steeper; the fist of a
/// blade leaning towards the low camera is a few units from it, and its arm fills the view]. It
/// leans away from the camera and a little to the player's right ([`LEAN_AT`]): the handle
/// tilts toward the far side of the table, and from 64 degrees up the blade runs up and down
/// on the screen, the fist far from the camera and above the top edge.
const LEAN: f32 = 32.0 * std::f32::consts::PI / 180.0;
/// The leaning's direction on the table, radians from the player's right towards away (90 is
/// straight away) [design].
const LEAN_AT: f32 = 88.0 * std::f32::consts::PI / 180.0;

// [design] In game units, +Y away from the player. Lower the standing idle
// to put the shoulders about 20 above the surface, 32 behind the gap row.
// The palm centre is seven units behind the gaps. The arm solver adds
// three units for skin depth. Leave room above the table for the full handle.
const POSE_ORIGIN: Vec3 = Vec3::new(7.0, -32.0, -85.0);
pub(crate) const PALM: Vec3 = Vec3::new(0.0, -7.0, 0.0);
// [design] Over the left wrist, 17 behind the gap row and 28 above the table, looking down about
// 64 degrees at [`FOCUS`]: the hand fills a quarter of the frame (owner: keep the hand big).
const CAMERA_TARGET: Vec3 = Vec3::new(3.0, -17.0, 28.0);
/// What the camera looks at, table-local: the palm's far side.
const FOCUS: Vec3 = Vec3::new(0.0, -5.0, 3.0);
/// Where the knife goes in each gap, table-local, left to right (x right, y away): the webs
/// between the finger bases of the posed left hand, the outer two beside the little finger and
/// between the index and the thumb [design: from the hand's own pose, `finger_angle`,
/// knuckles `KNUCKLE` apart on the line through `PALM`, a web `WEB` out along each finger; the
/// tip landed by the fingertips when the row was `minigames::GAP_AT`, which is for the flat
/// fallback].
static PROMPTS: std::sync::LazyLock<[Vec3; 5]> = std::sync::LazyLock::new(gap_points);
const KNUCKLE: f32 = 2.0;
const WEB: f32 = 5.0;

fn gap_points() -> [Vec3; 5] {
    use crate::armwrestle_free_arm::{finger_angle, THUMB_BASE};
    let finger = |i: usize| {
        let a = finger_angle(i);
        Vec2::new((1.5 - i as f32) * KNUCKLE + WEB * a.sin(), PALM.y + WEB * a.cos())
    };
    let (index, middle, ring, little) = (finger(0), finger(1), finger(2), finger(3));
    let thumb = Vec2::new(index.x - 0.2 + 3.5 * THUMB_BASE.sin(), PALM.y - 3.0 + 3.5 * THUMB_BASE.cos());
    let at = |v: Vec2| Vec3::new(v.x, v.y, 0.4);
    [
        at(little + (little - ring) / 2.0),
        at((little + ring) / 2.0),
        at((ring + middle) / 2.0),
        at((middle + index) / 2.0),
        at((index + thumb) / 2.0),
    ]
}

/// The knife's height over the table while it waits for a key, above the prompted gap [design:
/// a couple of units, a natural wait].
const HOVER: f32 = 2.0;
/// Where the knife waits before the first prompt, table-local.
const READY: Vec3 = Vec3::new(9.0, -6.0, 5.0);
/// Where the knife rests once the game is over: lifted to the ready height, beside the hand on
/// the right, past the thumb, clear of the fingers. Table-local.
const REST_OVER: Vec3 = Vec3::new(14.0, -4.0, 6.0);

/// The waiting place over gap `gap` (1 to 5).
fn hover(gap: u8) -> Vec3 {
    PROMPTS[usize::from(gap.clamp(1, 5) - 1)].with_z(HOVER)
}

pub struct FilletStagePlugin;

impl Plugin for FilletStagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Staged>()
            .add_systems(Update, stage.before(nvf_play::player::BodySet))
            .add_systems(Update, (pose_hands, camera, blend_body, lamp).chain().after(nvf_play::control::place_camera));
    }
}

struct Table {
    knife: u32,
    anchor: Vec3,
    yaw: f32,
    pov: Pov,
    weapon_out: bool,
    idle: Arc<Clip>,
    model: Arc<PreparedModel>,
    tip: Vec3,
    holder: Option<Entity>,
    progress: f32,
    /// Where the knife waits (table-local), easing to the hover over the prompted gap, and
    /// the last gap prompted (0: none yet).
    rest: Vec3,
    gap: u8,
    /// The table is being left: the body comes back with the camera's move out.
    leaving: bool,
    from: Transform,
    original: Vec<(Entity, Transform)>,
    head: Option<(Entity, Entity)>,
}

impl Table {
    fn at(&self, local: Vec3) -> Vec3 {
        self.anchor + Quat::from_rotation_z(-self.yaw) * local
    }
}

#[derive(Resource, Default)]
struct Staged {
    table: Option<Table>,
    failed: Option<u32>,
}

#[allow(clippy::too_many_arguments)]
fn stage(
    mut staged: ResMut<Staged>,
    screen: Res<FilletScreen>,
    mut out: ResMut<FilletStage>,
    mut body: ResMut<BodyOverride>,
    (mut parts, mut models): (ResMut<ActorParts>, ModelCtx),
    (sim, player, mut control): (Option<Res<SimState>>, Option<Res<Player>>, ResMut<PlayerControl>),
    mut phys: Option<ResMut<nvf_play::phys::PhysState>>,
    real: Res<Time<Real>>,
    bodies: Res<PlayerBody>,
    transforms: Query<&Transform>,
    cams: Query<&Transform, With<PlayerCamera>>,
    mut commands: Commands,
    mut visuals: Query<(&StaticNifRoot, &mut Visibility)>,
) {
    out.present = true;
    out.flat_at = staged.failed;
    let f = screen.0.as_ref().filter(|f| f.page == FPage::Play && f.game.is_some());
    if let Some(t) = staged.table.as_mut() {
        let playing = f.is_some_and(|f| f.knife == t.knife);
        t.progress = advance(t.progress, real.delta_secs(), playing);
        t.leaving = !playing;
    }
    if staged.table.as_ref().is_some_and(|t| t.progress <= 0.0 && f.is_none_or(|f| f.knife != t.knife)) {
        let t = staged.table.take().unwrap();
        if body.0.as_ref().is_some_and(|b| b.serial == SERIAL) {
            body.0 = None;
        }
        control.pov = t.pov;
        control.weapon_out = t.weapon_out;
        if let Some(e) = t.holder {
            commands.entity(e).try_despawn();
        }
        for (r, mut v) in &mut visuals {
            if r.0 == t.knife {
                *v = Visibility::Inherited;
            }
        }
        out.on = false;
        out.prompts = [None; 5];
    }
    if staged.table.is_none() {
        let Some(f) = f.filter(|f| staged.failed != Some(f.knife)) else { return };
        let (Some(sim), Some(player)) = (sim.as_deref(), player.as_deref()) else { return };
        let id = FormId(f.knife);
        let Some(pos) = sim.world.peek(id).map(|r| r.pos).or_else(|| sim.refs.get(id).map(|r| r.pos)) else { return };
        let mut ctx = ActorCtx { cache: &mut parts, models: &mut models };
        let idle = ctx.clip(r"meshes\characters\_male\locomotion\mtidle.kf");
        let model = models.model_with_cpu(KNIFE);
        let tip = model.as_deref().and_then(knife_tip);
        let (Some(idle), Some(model), Some(tip)) = (idle, model, tip) else {
            warn!("fillet: missing vanilla idle, knife or geometry, using flat hand");
            staged.failed = Some(f.knife);
            out.flat_at = staged.failed;
            return;
        };
        let top = phys.as_deref_mut().and_then(|p| minigames::knife_top(p, f.knife, pos));
        // The code mod places the reference origin 23 units above the surface.
        let anchor = Vec3::new(pos[0], pos[1], top.unwrap_or(pos[2] - 23.0));
        // Capture before BodySet replaces the pose and place_camera switches POV.
        let Ok(&from) = cams.single() else { return };
        let Some((root, rig)) = bodies.third_rig() else { return };
        let head = rig.skel.by_name.get("Bip01 Head").and_then(|&i| rig.nodes.get(i)).map(|&e| (root, e));
        let original = std::iter::once(root).chain(rig.nodes.into_iter().filter(|&e| e != root)).filter_map(|e| {
            Some((e, *transforms.get(e).ok()?))
        }).collect();
        staged.table = Some(Table {
            knife: f.knife, anchor, yaw: player.heading, pov: control.pov, weapon_out: control.weapon_out,
            idle, model, tip, holder: None, progress: 0.0, rest: READY, gap: 0, leaving: false, from, original, head,
        });
    }
    let Some(t) = staged.table.as_ref() else { return };
    for (r, mut v) in &mut visuals {
        if r.0 == t.knife {
            *v = Visibility::Hidden;
        }
    }
    control.pov = Pov::Third;
    control.weapon_out = false;
    body.0 = Some(BodyClip {
        clip: t.idle.clone(), looped: true, serial: SERIAL, pos: t.at(POSE_ORIGIN).to_array(),
        heading: t.yaw, lying: false, over: None, under: None,
    });
    out.on = true;
}

// Match the placed reference: replace the NIF root, retaining shape transforms.
// The point is the furthest +Y vertex, off the centre of the blade's bounds.
fn knife_tip(model: &PreparedModel) -> Option<Vec3> {
    model.shapes.iter().filter_map(|shape| {
        let mesh = shape.cpu.as_deref()?;
        let bevy::mesh::VertexAttributeValues::Float32x3(vertices) = mesh.attribute(Mesh::ATTRIBUTE_POSITION)? else { return None };
        vertices.iter().map(|&v| shape.transform.transform_point3(Vec3::from_array(v)))
            .max_by(|a, b| a.y.total_cmp(&b.y))
    }).max_by(|a, b| a.y.total_cmp(&b.y))
}

// The rules own contact time. Interpolate the tip to the table or, on a
// mistake, to the neighbouring finger, then return it to the ready position.
#[cfg(test)]
fn stroke(pose: FPose, relative: f32) -> Vec3 {
    stroke_from(pose, relative, READY)
}

/// [`stroke`] starting from and returning to `ready`.
fn stroke_from(pose: FPose, relative: f32, ready: Vec3) -> Vec3 {
    let (gap, strike, duration) = match pose {
        FPose::Stab(g) => (g, Strike::Hit, fillet::HIT_SECONDS),
        FPose::Miss(g) => (g, Strike::Miss, fillet::MISS_SECONDS),
        FPose::Win => return ready + Vec3::Z * 2.0,
        FPose::Ready => return ready,
    };
    let i = usize::from(gap - 1);
    let mut target = PROMPTS[i].with_z(0.0);
    if strike == Strike::Miss {
        let other = if i == 4 { 3 } else { i + 1 };
        target = target.lerp(PROMPTS[other], 0.5).with_z(2.0);
    }
    let down = fillet::Game::contact_after(strike);
    let span = if relative < 0.0 { down } else { duration - down };
    let k = smootherstep(relative.abs() / span);
    target.lerp(ready, k) + Vec3::Z * (8.0 * k * (1.0 - k))
}

/// The table's forward (away from the player) and left, level, in Bevy space.
fn table_axes(yaw: f32) -> (Vec3, Vec3) {
    let forward = Quat::from_rotation_y(-yaw) * Vec3::NEG_Z;
    (forward, Vec3::Y.cross(forward))
}

/// Where the blade points, from the fist to the tip: down, the fist leaning away from the
/// camera ([`LEAN`], [`LEAN_AT`]).
fn blade_dir(yaw: f32) -> Vec3 {
    let (forward, left) = table_axes(yaw);
    let away = -left * LEAN_AT.cos() + forward * LEAN_AT.sin();
    (Vec3::NEG_Y * LEAN.cos() - away * LEAN.sin()).normalize()
}

/// The knife's place with its tip at `point`; `tip` is the tip vertex in the model.
fn knife_pose(yaw: f32, point: Vec3, tip: Vec3) -> bevy::math::Affine3A {
    // The placed reference pitches +Y down. The blade's flat (its local x, 4.9 wide against
    // 1.6 thick) faces the player, who looks along the table's forward: local x lies across the
    // view, along the table's right (a 90 degree roll about the
    // blade axis from the placed reference, whose flat faced sideways to the view).
    // Then lean it (the tip goes to `point`, the world scale stays 1).
    let base = Quat::from_rotation_y(-yaw)
        * Quat::from_rotation_x(std::f32::consts::PI);
    let rotation = Quat::from_rotation_arc(Vec3::NEG_Y, blade_dir(yaw)) * base;
    bevy::math::Affine3A::from_rotation_translation(rotation, point - rotation * tip)
}

/// The middle of the closed fist: the handle's middle, on the knife's axis.
fn fist_point(knife: &bevy::math::Affine3A, tip: Vec3) -> Vec3 {
    knife.transform_point3(Vec3::Y * tip.y * HANDLE_MID)
}

#[allow(clippy::too_many_arguments)]
fn pose_hands(
    mut staged: ResMut<Staged>, screen: Res<FilletScreen>, time: nvf_play::pause::AidTime, real: Res<Time<Real>>,
    bodies: Res<PlayerBody>, mut commands: Commands, parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>, globals: Query<&GlobalTransform>,
) {
    let Some(t) = staged.table.as_mut() else { return };
    let Some((root, rig)) = bodies.third_rig() else { return };
    let f = screen.0.as_ref().filter(|f| f.knife == t.knife);
    // Waiting for a key, the tip hovers over the gap prompted now (eased from where it was).
    if let Some(g) = f.and_then(|f| f.game.as_ref()).filter(|g| g.state == FState::Prompt && (1..=5).contains(&g.gap)) {
        t.gap = g.gap;
    }
    let over = f.and_then(|f| f.game.as_ref()).is_some_and(|g| matches!(g.state, FState::Won | FState::Lost));
    let goal = if over { REST_OVER } else if t.gap > 0 { hover(t.gap) } else { READY };
    t.rest = t.rest.lerp(goal, 1.0 - (-10.0 * real.delta_secs()).exp());
    let point = f.map_or(t.rest, |f| stroke_from(f.pose.1, time.elapsed_secs() - f.busy_until, t.rest));
    let world = |v| to_bevy(t.at(v).to_array());
    let forward = (world(Vec3::Y) - world(Vec3::ZERO)).normalize();
    let knife = knife_pose(t.yaw, world(point), t.tip);
    // The hand's target is the fist on the handle, solved from the tip's place, not the wrist.
    let grip = fist_point(&knife, t.tip);
    let Some((hand, hand_world, _)) = crate::armwrestle_free_arm::fillet_hands(
        root, &rig, world(PALM), grip, forward, -blade_dir(t.yaw), &parents, &mut transforms, &globals,
    ) else { return };
    // Cancel inherited actor scale. The handle's middle and the hand solver
    // share one world-space grip, with the reference at unit scale.
    // The knife arm is stretched to reach (see `fillet_hands`): the knife keeps its tip on the gap.
    let local = hand_world.affine().inverse() * knife;
    let transform = Transform::from_matrix(Mat4::from(local));
    if let Some(holder) = t.holder {
        if let Ok(mut tr) = transforms.get_mut(holder) {
            *tr = transform;
            return;
        }
    }
    let holder = commands.spawn((transform, Visibility::Inherited, ChildOf(hand))).id();
    for shape in &t.model.shapes {
        commands.spawn((
            Mesh3d(shape.mesh.clone()), MeshMaterial3d(shape.material.clone()),
            Transform::from_matrix(Mat4::from(shape.transform)), Visibility::Inherited, ChildOf(holder),
        ));
    }
    t.holder = Some(holder);
}

fn head_visible(camera: Vec3, head: Vec3, forward: Vec3) -> bool {
    (camera - head).dot(forward) <= 4.0
}

/// The lamp: on with the stage blend (off at its start), gone with the table.
fn lamp(
    staged: Res<Staged>, mut commands: Commands,
    mut lamps: Query<(Entity, &mut PointLight, &mut Transform), With<StageLamp>>,
) {
    let Some(t) = staged.table.as_ref() else {
        for (e, ..) in &lamps {
            commands.entity(e).try_despawn();
        }
        return;
    };
    let intensity = crate::lights::lumens(LAMP * smootherstep(t.progress), crate::sky::light_unit());
    let at = to_bevy(t.at(LAMP_AT).to_array());
    if !at.is_finite() || !intensity.is_finite() {
        return;
    }
    if let Ok((_, mut light, mut tr)) = lamps.single_mut() {
        light.intensity = intensity;
        tr.translation = at;
        return;
    }
    // Like the drinking stage's fill light (`drink_stage.rs`): none on the layers (the engine's
    // own layer handling of lights, `place_layers`, tags it), and not before it has any light.
    if t.progress <= 0.0 {
        return;
    }
    commands.spawn((
        Name::new("Fillet lamp"),
        StageLamp,
        PointLight { color: crate::lights::display_color([1.0, 0.82, 0.58]), intensity, range: LAMP_RANGE, shadow_maps_enabled: false, ..default() },
        Transform::from_translation(at),
    ));
}

// Solve first, including the knife's hand-local attachment. Blend once in
// local space so neither the elbow nor the handle slides during the move.
#[allow(clippy::too_many_arguments)]
fn blend_body(
    staged: Res<Staged>, mut bodies: ResMut<PlayerBody>, mut commands: Commands,
    mut visibility: Query<&mut Visibility>, cams: Query<Entity, With<PlayerCamera>>,
    parents: Query<&ChildOf>, mut transforms: Query<&mut Transform>, globals: Query<&GlobalTransform>,
) {
    let Some(t) = staged.table.as_ref() else { return };
    let k = smootherstep(t.progress);
    if k < 1.0 {
        for &(e, from) in &t.original {
            if let Ok(mut tr) = transforms.get_mut(e) {
                tr.translation = from.translation.lerp(tr.translation, k);
                tr.rotation = from.rotation.slerp(tr.rotation, k);
                tr.scale = from.scale.lerp(tr.scale, k);
            }
        }
    }
    // Going in, only the forearms and hands are drawn from the first frame (the head, hat and
    // torso would pass the camera on its way to the table); going out the body returns.
    let visible = t.leaving && t.head.and_then(|(root, head)| {
        let camera = transforms.get(cams.single().ok()?).ok()?.translation;
        let neck = crate::armwrestle_free_arm::world_of(head, root, &parents, &transforms, &globals)?;
        let forward = Quat::from_rotation_y(-t.yaw) * Vec3::NEG_Z;
        Some(head_visible(camera, neck.translation(), forward))
    }).unwrap_or(true);
    bodies.fillet_visibility(visible, &mut commands, &mut visibility);
}

fn advance(progress: f32, dt: f32, playing: bool) -> f32 {
    let step = dt / CAMERA_MOVE;
    (progress + if playing { step } else { -step }).clamp(0.0, 1.0)
}

fn smootherstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    // Evaluate the nearer endpoint to avoid overshoot near one.
    let x = t.min(1.0 - t);
    let k = x * x * x * (x * (6.0 * x - 15.0) + 10.0);
    if t > 0.5 { 1.0 - k } else { k }
}

/// The camera behind and above the hand, looking down, and the prompts on the screen.
fn camera(staged: Res<Staged>, mut out: ResMut<FilletStage>, mut cams: Query<(&mut Transform, &Camera), With<PlayerCamera>>) {
    let Some(t) = staged.table.as_ref() else { return };
    let Ok((mut cam, camera)) = cams.single_mut() else { return };
    let from = t.from;
    let at = to_bevy(t.at(CAMERA_TARGET).to_array());
    let focus = to_bevy(t.at(FOCUS).to_array());
    let target = Transform::from_translation(at).looking_at(focus, Vec3::Y);
    // Reverse the camera move on exit.
    let k = smootherstep(t.progress);
    // Over the posed head, not through it (the straight line from the player's eye passes
    // inside the head and the view goes black) [engineering choice].
    let over_head = Vec3::Y * HEAD_ARC * (k * std::f32::consts::PI).sin();
    *cam = Transform { translation: from.translation.lerp(target.translation, k) + over_head, rotation: from.rotation.slerp(target.rotation, k), scale: Vec3::ONE };
    let size = camera.logical_viewport_size();
    let global = GlobalTransform::from(*cam);
    out.prompts = std::array::from_fn(|i| {
        let p = camera.world_to_viewport(&global, to_bevy(t.at(PROMPTS[i]).to_array())).ok()?;
        let s = size?;
        Some((p.x / s.x, p.y / s.y))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_and_body_reverse_without_jumping_and_keep_the_head_behind_the_plane() {
        let head = Vec3::new(3.0, 12.0, -9.0);
        let forward = Quat::from_rotation_y(1.2) * Vec3::NEG_Z;
        let mut progress = 0.0;
        for playing in [true, false] {
            for _ in 0..51 {
                let old = smootherstep(progress);
                progress = advance(progress, 0.01, playing);
                let k = smootherstep(progress);
                assert!(if playing { k >= old } else { k <= old });
                let distance = -50.0 + 70.0 * k;
                let camera = head + forward * distance + Vec3::Y * HEAD_ARC;
                let shown = head_visible(camera, head, forward);
                if distance <= 0.0 {
                    assert!(shown);
                } else if distance > 5.0 {
                    assert!(!shown);
                }
            }
            assert_eq!(progress, if playing { 1.0 } else { 0.0 });
        }
        let partial = advance(0.0, 0.2, true);
        assert!((advance(partial, 0.05, false) - 0.3).abs() < 1e-5);
    }

    #[test]
    fn stage_wrist_targets_preserve_segment_lengths_through_each_strike() {
        use crate::armwrestle_free_arm::solve;
        // Representative vanilla proportions, in Bevy space at yaw zero.
        let shoulder = to_bevy((POSE_ORIGIN + Vec3::new(16.0, 0.0, 105.0)).to_array());
        let elbow = shoulder - Vec3::Y * 26.0;
        let wrist = elbow - Vec3::Z * 24.0;
        let along = (Vec3::NEG_X + Vec3::NEG_Z * 0.45).normalize();
        let normal = Vec3::Y.cross(along);
        let tip = Vec3::Y * 23.0;
        let down = fillet::Game::contact_after(Strike::Hit);
        for gap in 1..=5 {
            let mut peak = 0.0_f32;
            for frame in 0..=20 {
                let point = stroke(FPose::Stab(gap), -down * frame as f32 / 20.0);
                peak = peak.max(point.z);
                let knife = knife_pose(0.0, to_bevy(point.to_array()), tip);
                let grip = fist_point(&knife, tip);
                let target = grip - normal * 2.0 - along * 5.0;
                let (e, h) = solve(shoulder, elbow, wrist, target, Vec3::X - Vec3::Y * 0.5 + Vec3::Z * 0.2);
                assert!(target.distance(h) < 1e-4);
                assert!((e.distance(shoulder) - 26.0).abs() < 1e-4);
                assert!((h.distance(e) - 24.0).abs() < 1e-4);
            }
            assert!((5.0..=8.0).contains(&peak));
        }
        let (_, h) = solve(shoulder, elbow, wrist, shoulder + Vec3::X * 100.0, Vec3::NEG_Y);
        assert!(shoulder.distance(h) <= 50.0);
    }

    #[test]
    fn scaled_wrist_keeps_the_blade_vertical_at_unit_scale_and_on_target() {
        let tip = Vec3::new(0.5, 25.0, -1.0);
        let hand = bevy::math::Affine3A::from_scale_rotation_translation(
            Vec3::splat(1.15), Quat::from_rotation_z(0.7), Vec3::new(12.0, 25.0, 4.0),
        );
        for point in *PROMPTS {
            let local = hand.inverse() * knife_pose(1.2, point, tip);
            let holder = Transform::from_matrix(Mat4::from(local));
            let placed = hand * holder.compute_affine();
            assert!(placed.transform_point3(tip).distance(point) < 1e-4);
            assert!(placed.transform_vector3(Vec3::Y).distance(blade_dir(1.2)) < 1e-4);
            assert!((placed.transform_vector3(Vec3::Y).length() - 1.0).abs() < 1e-4);
        }
    }

    #[test]
    fn knife_tip_is_below_a_fist_that_stays_right_of_the_left_hand() {
        let tip = Vec3::new(0.5, 23.0, -1.0);
        for yaw in [0.0_f32, 1.1, -2.0] {
            let (forward, left) = table_axes(yaw);
            for pose in (1..=5).flat_map(|g| [FPose::Stab(g), FPose::Miss(g)]).chain([FPose::Ready, FPose::Win]) {
                for frame in 0..=10 {
                    let point = stroke(pose, -0.1 * frame as f32);
                    let p = to_bevy(point.to_array());
                    let knife = knife_pose(yaw, p, tip);
                    let fist = fist_point(&knife, tip);
                    assert!(knife.transform_point3(tip).distance(p) < 1e-3);
                    // Handle inside the fist, the blade out below it and fully clear of it.
                    assert!(fist.y > p.y + 14.0);
                    assert!((fist - p).length() > 12.0);
                    // Within 32 degrees of straight down, the fist away from the player.
                    let dir = blade_dir(yaw);
                    assert!(dir.dot(Vec3::NEG_Y) >= 32.0_f32.to_radians().cos() - 1e-4, "{}", dir.dot(Vec3::NEG_Y));
                    assert!((fist - p).dot(forward) > 8.0, "{}", (fist - p).dot(forward));
                    assert!((fist - p).dot(-left) > 0.0);
                }
            }
        }
    }

    #[test]
    fn leaving_blends_back_monotonically_and_restores_the_body_before_the_head() {
        // Leaving from the menu after practice runs the same 0.5 s blend as entering.
        let head = Vec3::new(1.0, 12.0, 4.0);
        let forward = Quat::from_rotation_y(0.4) * Vec3::NEG_Z;
        let mut progress = 1.0;
        let (mut last, mut shown_at) = (1.0_f32, None);
        let mut frames = 0;
        while progress > 0.0 {
            progress = advance(progress, 1.0 / 60.0, false);
            let k = smootherstep(progress);
            assert!(k <= last + 1e-6);
            last = k;
            frames += 1;
            let camera = head + forward * (-50.0 + 70.0 * k) + Vec3::Y * HEAD_ARC;
            if shown_at.is_none() && head_visible(camera, head, forward) {
                shown_at = Some(k);
            }
        }
        assert!((29..=31).contains(&frames));
        // The body is back (arms-only off) while the camera is still short of the head.
        assert!(shown_at.is_some_and(|k| k > 0.0 && k < 1.0));
    }

    #[test]
    fn steep_knife_reads_vertical_and_its_fist_is_far_and_above_the_frame() {
        // The model's tip (the real combat knife: blade along +Y, tip at y 25).
        let tip = Vec3::new(0.0, 25.0, 0.0);
        // 75 degrees across, 16:9 (the default view), as tangents of the half angles.
        let (tan_x, tan_y) = ((75.0_f32.to_radians() / 2.0).tan(), (75.0_f32.to_radians() / 2.0).tan() * 9.0 / 16.0);
        let (half_w, half_h) = (480.0_f32, 270.0_f32);
        for yaw in [0.0_f32, 0.8, -2.3] {
            let at = |v: Vec3| to_bevy((Quat::from_rotation_z(-yaw) * v).to_array());
            let eye = Transform::from_translation(at(CAMERA_TARGET)).looking_at(at(FOCUS), Vec3::Y);
            let view = eye.compute_affine().inverse();
            let screen = |p: Vec3| {
                let v = view.transform_point3(p);
                Vec2::new(v.x / -v.z / tan_x * half_w, v.y / -v.z / tan_y * half_h)
            };
            for gap in 1..=5u8 {
                let g = PROMPTS[usize::from(gap - 1)];
                // Waiting (the hover), in contact, and the top of the stab's arc.
                for z in [HOVER, 0.0, 3.5] {
                    let local = g.with_z(z);
                    let knife = knife_pose(yaw, at(local), tip);
                    let fist = fist_point(&knife, tip);
                    let eye_to_fist = fist.distance(eye.translation);
                    assert!(eye_to_fist >= 15.0, "gap {gap} z {z}: {eye_to_fist}");
                    // The blade on the screen, tip to fist: within 20 degrees of the screen's vertical.
                    let blade = screen(fist) - screen(at(local));
                    let off = blade.x.abs().atan2(blade.y.abs()).to_degrees();
                    assert!(off <= 20.0 && blade.y > 0.0, "gap {gap} z {z} yaw {yaw}: {off} {blade}");
                    // The fist above the top edge (the arm comes in from there), inside sideways.
                    let c = screen(fist);
                    assert!(c.x.abs() / half_w <= 0.95 && c.y / half_h >= 1.0, "gap {gap} z {z}: {c}");
                }
            }
        }
    }

    #[test]
    fn rendered_tip_lands_on_each_gap_through_the_hand_and_holder_chain() {
        let tip = Vec3::new(0.0, 25.0, 0.0);
        let (tan_x, tan_y) = ((75.0_f32.to_radians() / 2.0).tan(), (75.0_f32.to_radians() / 2.0).tan() * 9.0 / 16.0);
        let (half_w, half_h) = (480.0_f32, 270.0_f32);
        // A hand bone anywhere, scaled and turned: the knife is stored in its space, then drawn.
        let hand = bevy::math::Affine3A::from_scale_rotation_translation(
            Vec3::splat(1.1), Quat::from_euler(EulerRot::XYZ, 0.4, -1.1, 0.8), Vec3::new(-4.0, 30.0, 9.0),
        );
        for yaw in [0.0_f32, 0.8, -2.3] {
            let at = |v: Vec3| to_bevy((Quat::from_rotation_z(-yaw) * v).to_array());
            let eye = Transform::from_translation(at(CAMERA_TARGET)).looking_at(at(FOCUS), Vec3::Y);
            let view = eye.compute_affine().inverse();
            let screen = |p: Vec3| {
                let v = view.transform_point3(p);
                Vec2::new(v.x / -v.z / tan_x * half_w, v.y / -v.z / tan_y * half_h)
            };
            for gap in 1..=5u8 {
                for z in [hover(gap).z, 0.0] {
                    let target = at(PROMPTS[usize::from(gap - 1)].with_z(z));
                    let holder = Transform::from_matrix(Mat4::from(hand.inverse() * knife_pose(yaw, target, tip)));
                    let drawn = (hand * holder.compute_affine()).transform_point3(tip);
                    // Within a tenth of a pixel of the gap's own point on the screen.
                    assert!(screen(drawn).distance(screen(target)) < 0.1, "gap {gap} z {z} yaw {yaw}");
                }
            }
        }
    }

    #[test]
    fn blade_flat_faces_the_camera_on_every_gap() {
        let tip = Vec3::new(0.0, 25.0, 0.0);
        for yaw in [0.0_f32, 0.8, -2.3, 3.0] {
            let at = |v: Vec3| to_bevy((Quat::from_rotation_z(-yaw) * v).to_array());
            let eye = at(CAMERA_TARGET);
            for gap in 1..=5u8 {
                for z in [hover(gap).z, 0.0, 3.5] {
                    let knife = knife_pose(yaw, at(PROMPTS[usize::from(gap - 1)].with_z(z)), tip);
                    let middle = knife.transform_point3(Vec3::Y * tip.y * 0.5);
                    let view = (middle - eye).normalize();
                    let across = knife.transform_vector3(Vec3::X).normalize();
                    // The blade's local x within 25 degrees of perpendicular to the view: the flat shows.
                    let seen = across.dot(view).abs().asin().to_degrees();
                    assert!(seen <= 25.0, "gap {gap} z {z} yaw {yaw}: {seen}");
                    // Its width (4.9) against its thickness (1.6) on the screen at the middle: 3 to 1 at best, for the
                    // blade runs nearly along the view from above (a flat cannot face that), so at least 2.5 to 1.
                    let flat = across.cross(view).length();
                    let edge = knife.transform_vector3(Vec3::Z).normalize().cross(view).length();
                    assert!(4.9 * flat >= 2.5 * 1.6 * edge, "gap {gap} z {z} yaw {yaw}: {flat} {edge}");
                }
            }
        }
    }

    #[test]
    fn knife_lifts_clear_of_the_hand_after_a_miss_and_when_the_game_is_over() {
        // Over: at least the ready height, past the thumb side of the hand.
        assert!(REST_OVER.z >= READY.z, "{}", REST_OVER.z);
        assert!(REST_OVER.x > PROMPTS[4].x + 7.0, "{}", REST_OVER.x);
        // The game over, the last stroke (any pose) ends at the rest point, not on the fingers.
        for gap in 1..=5u8 {
            for pose in [FPose::Stab(gap), FPose::Miss(gap)] {
                let end = stroke_from(pose, 1.0, REST_OVER);
                assert!(end.distance(REST_OVER) < 1e-3, "{pose:?}: {end}");
            }
            // A miss: a nick low by the finger, then up, 0.5 s on it hovers over the gap web.
            let nick = stroke_from(FPose::Miss(gap), 0.0, hover(gap));
            assert!(nick.z <= HOVER + 1e-3, "{nick}");
            let after = stroke_from(FPose::Miss(gap), 0.5, hover(gap));
            assert!(after.z >= HOVER - 1e-3 && after.truncate().distance(hover(gap).truncate()) < 1e-3, "{after}");
        }
    }

    #[test]
    fn waiting_knife_hovers_over_the_prompted_gap_and_the_gaps_clear_the_fingers() {
        for gap in 1..=5u8 {
            let h = hover(gap);
            let g = PROMPTS[usize::from(gap - 1)];
            assert!(h.truncate().distance(g.truncate()) < 1e-4);
            assert!((1.5..=3.0).contains(&h.z), "{}", h.z);
            // The waiting pose is the hover itself, and the stab starts and ends there.
            assert_eq!(stroke_from(FPose::Ready, 0.0, h), h);
            assert_eq!(stroke_from(FPose::Stab(gap), -1.0, h).truncate(), h.truncate());
        }
        // Left to right, between the finger bases: behind the fingertips (y below the palm + 6),
        // ahead of the knuckle line, and in order.
        for w in PROMPTS.windows(2) {
            assert!(w[0].x < w[1].x);
        }
        for g in PROMPTS.iter() {
            assert!(g.y > PALM.y && g.y < PALM.y + 6.0, "{}", g.y);
        }
    }

    #[test]
    fn clean_contacts_land_on_the_projected_row_and_misses_clear_the_table() {
        for (i, prompt) in PROMPTS.iter().enumerate() {
            let gap = i as u8 + 1;
            assert_eq!(stroke(FPose::Stab(gap), 0.0), prompt.with_z(0.0));
            assert!(stroke(FPose::Miss(gap), 0.0).z > 0.0);
        }
    }
}
