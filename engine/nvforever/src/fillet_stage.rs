//! Five Finger Fillet, inspired by Luke2172's game. The knife's vertical
//! projection onto the table centres the gap row. The player supplies yaw.
//! A vanilla idle supplies the body, with both arms solved over it and the
//! vanilla knife attached under Bip01 R Hand. The same gap coordinates drive
//! contact, screen projection and the flat fallback. No external clips required.

use crate::furniture::{BodyClip, BodyOverride};
use crate::player_body::PlayerBody;
use bevy::prelude::*;
use fnv_game::fillet::{self, Strike};
use fnv_sim::FormId;
use nvf_assets::actor::{ActorCtx, ActorParts};
use nvf_assets::anim_play::Clip;
use nvf_assets::model::{ModelCtx, PreparedModel};
use nvf_play::control::{PlayerControl, Pov};
use nvf_play::minigames::{self, FPage, FPose, FilletScreen, FilletStage, GAP_AT};
use nvf_play::player::Player;
use nvf_play::sim::SimState;
use nvf_play::space::to_bevy;
use nvf_play::PlayerCamera;
use crate::codemod_content::StaticNifRoot;
use std::sync::Arc;

pub(crate) const SERIAL: u32 = 0xF111_E700;
const CAMERA_MOVE: f32 = 1.0;
const HEAD_ARC: f32 = 14.0;
const KNIFE: &str = r"meshes\weapons\1handmelee\combatknife.nif";

// [design] In game units, +Y away from the player. Lower the standing idle
// to put the shoulders about 20 above the surface, 30 behind the gap row.
// The palm centre is seven units behind the gaps. The arm solver adds
// three units for skin depth. Leave room above the table for the full handle.
const POSE_ORIGIN: Vec3 = Vec3::new(0.0, -30.0, -85.0);
pub(crate) const PALM: Vec3 = Vec3::new(0.0, -7.0, 0.0);
const CAMERA_TARGET: Vec3 = Vec3::new(0.0, -14.0, 52.0);
const PROMPTS: [Vec3; 5] = {
    let mut points = [Vec3::ZERO; 5];
    let mut i = 0;
    while i < 5 {
        points[i] = Vec3::new(GAP_AT[i].0, GAP_AT[i].1, 0.4);
        i += 1;
    }
    points
};

pub struct FilletStagePlugin;

impl Plugin for FilletStagePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Staged>()
            .add_systems(Update, stage.before(nvf_play::player::BodySet))
            .add_systems(Update, (pose_hands, camera).chain().after(nvf_play::control::place_camera));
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
    since: f32,
    from: Option<Transform>,
    leaving: Option<f32>,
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
    mut commands: Commands,
    mut visuals: Query<(&StaticNifRoot, &mut Visibility)>,
) {
    out.present = true;
    out.flat_at = staged.failed;
    let f = screen.0.as_ref().filter(|f| f.page == FPage::Play && f.game.is_some());
    let now = real.elapsed_secs();
    if let Some(t) = staged.table.as_mut() {
        if f.is_some_and(|f| f.knife == t.knife) {
            t.leaving = None;
        } else {
            t.leaving.get_or_insert(now + CAMERA_MOVE);
        }
    }
    if staged.table.as_ref().is_some_and(|t| t.leaving.is_some_and(|end| now >= end)) {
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
        staged.table = Some(Table {
            knife: f.knife, anchor, yaw: player.heading, pov: control.pov, weapon_out: control.weapon_out,
            idle, model, tip, holder: None, since: now, from: None, leaving: None,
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
fn stroke(pose: FPose, relative: f32) -> Vec3 {
    let ready = Vec3::new(12.0, -5.0, 4.0);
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
    target.lerp(ready, smootherstep(relative.abs() / span))
}

fn knife_pose(yaw: f32, point: Vec3, tip: Vec3) -> bevy::math::Affine3A {
    // The placed reference pitches +Y down. Turn the blade a quarter turn
    // about that vertical axis to present its broad face from the side.
    let rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2 - yaw)
        * Quat::from_rotation_x(std::f32::consts::PI);
    bevy::math::Affine3A::from_rotation_translation(rotation, point - rotation * tip)
}

#[allow(clippy::too_many_arguments)]
fn pose_hands(
    mut staged: ResMut<Staged>, screen: Res<FilletScreen>, time: nvf_play::pause::AidTime,
    bodies: Res<PlayerBody>, mut commands: Commands, parents: Query<&ChildOf>,
    mut transforms: Query<&mut Transform>, globals: Query<&GlobalTransform>,
) {
    let Some(t) = staged.table.as_mut() else { return };
    let Some((root, rig)) = bodies.third_rig() else { return };
    let f = screen.0.as_ref().filter(|f| f.knife == t.knife);
    let point = f.map_or_else(|| stroke(FPose::Ready, 0.0), |f| stroke(f.pose.1, time.elapsed_secs() - f.busy_until));
    let world = |v| to_bevy(t.at(v).to_array());
    let forward = (world(Vec3::Y) - world(Vec3::ZERO)).normalize();
    let knife = knife_pose(t.yaw, world(point), t.tip);
    let grip = knife.transform_point3(Vec3::ZERO);
    let Some((hand, hand_world)) = crate::armwrestle_free_arm::fillet_hands(
        root, &rig, world(PALM), grip, forward, &parents, &mut transforms, &globals,
    ) else { return };
    // Cancel inherited actor scale. The handle origin and the hand solver
    // share one world-space grip, with the reference at unit scale.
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

fn smootherstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t * (t * (6.0 * t - 15.0) + 10.0)
}

/// The camera behind and above the hand, looking down, and the prompts on the screen.
fn camera(mut staged: ResMut<Staged>, real: Res<Time<Real>>, mut out: ResMut<FilletStage>, mut cams: Query<(&mut Transform, &Camera), With<PlayerCamera>>) {
    let Some(t) = staged.table.as_mut() else { return };
    let Ok((mut cam, camera)) = cams.single_mut() else { return };
    let from = *t.from.get_or_insert(*cam);
    let at = to_bevy(t.at(CAMERA_TARGET).to_array());
    let focus = to_bevy(t.at(PALM * 0.5).to_array());
    let target = Transform::from_translation(at).looking_at(focus, Vec3::Y);
    // Reverse the camera move on exit.
    let k = match t.leaving {
        Some(end) => smootherstep((end - real.elapsed_secs()) / CAMERA_MOVE),
        None => smootherstep((real.elapsed_secs() - t.since) / CAMERA_MOVE),
    };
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
    fn scaled_wrist_keeps_the_blade_vertical_at_unit_scale_and_on_target() {
        let tip = Vec3::new(0.5, 25.0, -1.0);
        let hand = bevy::math::Affine3A::from_scale_rotation_translation(
            Vec3::splat(1.15), Quat::from_rotation_z(0.7), Vec3::new(12.0, 25.0, 4.0),
        );
        for point in PROMPTS {
            let local = hand.inverse() * knife_pose(1.2, point, tip);
            let holder = Transform::from_matrix(Mat4::from(local));
            let placed = hand * holder.compute_affine();
            assert!(placed.transform_point3(tip).distance(point) < 1e-4);
            assert!(placed.transform_vector3(Vec3::Y).distance(Vec3::NEG_Y) < 1e-4);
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
