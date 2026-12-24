//! Knocked-out actors on screen (docs/spec-notes/unconscious.md §4): an actor the game
//! knocks out (`fnv_game::unconscious`) goes limp as a corpse does, lies there, and when
//! the game says it is up plays its get-up clip and walks on.
//!
//! - **Falling**: as a fresh death in `deaths.rs` — [`Dying`] (which every system that
//!   moves, aims or turns an actor already leaves alone) and, when its skeleton has one,
//!   its ragdoll ([`Corpse`]) dropping it where it stands; without a ragdoll the death
//!   pose, or the body laid on its back. [`KnockedOut`] marks it as not dead.
//! - **Lying**: the side it lies on, from the pose — face up when its front (left upper
//!   arm → right upper arm, crossed with pelvis → head) points up — is told to the game
//!   (IsFacingUp).
//! - **Getting up**: the ragdoll leaves the physics world, the actor stands where it was
//!   again and plays the get-up clip of its side ([`crate::locomotion::ClipSet::getup`])
//!   once, as a [`Dying`] clip from its first frame. In the frame the clip's first pose is
//!   on the bones, before it is drawn, the actor is turned and moved so that the clip's
//!   pelvis and pelvis → head line lie where the ragdoll's did ([`lay_over`]). When the
//!   clip is over the actor is itself again, the clip's last pose fading out over what it
//!   does next as any idle's does ([`ActorIdle::fade_from`]) [hypothesis: the original's
//!   get-ups are IDLE records, unconscious.md §1].
//! - **Knockdowns** (PushActorAway, explosions; unconscious.md §5) fall the same way,
//!   the ragdoll thrown with the knockdown's velocity (`Game::take_shove`); a body
//!   already lying that is pushed again is shoved as a hit shoves a corpse.
//! - Killed while down: it stays a corpse. Killed while getting up (a second blast): it
//!   falls again from where it is, as a fresh death does (#2218).

use crate::idles::ActorIdle;
use crate::limbs::ActorRig;
use crate::locomotion::{Dying, Flinch, Locomotion};
use crate::ragdoll::{Corpse, Ragdolls};
use bevy::math::Affine3A;
use bevy::prelude::*;
use nvf_assets::anim_play::{BlendPlayer, BoundClip};
use nvf_assets::data::GameData;
use nvf_play::phys::PhysState;
use nvf_play::script::ScriptState;
use nvf_play::RefVisual;
use std::sync::Arc;

pub struct KnockoutsPlugin;

impl Plugin for KnockoutsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<KnockoutShows>()
            .add_systems(Update, show_knockouts.after(nvf_play::PlaySet::Activation))
            .add_systems(PostUpdate, lay_over.before(bevy::transform::TransformSystems::Propagate))
            .add_systems(Last, report);
    }
}

/// Counts for the exit report.
#[derive(Resource, Default)]
struct KnockoutShows {
    fell: usize,
    ragdolls: usize,
    got_up: usize,
    clips: usize,
}

/// A knocked-out actor on screen (on the actor's root, next to its [`ActorRig`]).
#[derive(Component)]
pub struct KnockedOut {
    /// Its transform when it fell (laid on its back without a ragdoll or a death pose).
    stood: Transform,
    /// The side it lies on, once seen: face up.
    face_up: Option<bool>,
    /// Its left side up, once seen (IsLeftUp).
    left_up: Option<bool>,
    phase: Phase,
}

impl KnockedOut {
    /// It lies, or is not yet laid over its ragdoll to get up: nothing but a script's move
    /// may put its root elsewhere, or turn it.
    pub(crate) fn stays_put(&self) -> bool {
        !matches!(self.phase, Phase::Rising { .. })
    }
}

enum Phase {
    Down,
    /// Its get-up clip starts (`until`: ends) and is to be laid over its ragdoll, whose
    /// pelvis and head were there (world space).
    Align { lay: (Vec3, Vec3), clip: Arc<BoundClip>, until: f32 },
    /// The clip plays until then (`Time::elapsed_secs`); the actor stands where it was
    /// put to start it (`at`) and must not be moved by anything until the end.
    Rising { clip: Arc<BoundClip>, until: f32, at: Vec3 },
}

/// What [`show_knockouts`] reads of an actor.
type Shown = (
    Entity,
    &'static RefVisual,
    &'static ActorRig,
    Option<&'static Locomotion>,
    &'static mut Transform,
    &'static GlobalTransform,
    Option<&'static mut KnockedOut>,
    Has<Dying>,
    Has<Corpse>,
    Option<&'static crate::outfits::Dressed>,
    Option<&'static mut ActorIdle>,
);

/// A bone's world position, by name.
pub(crate) fn bone(rig: &ActorRig, globals: &Query<&GlobalTransform>, name: &str) -> Option<Vec3> {
    let &i = rig.skel.by_name.get(name)?;
    globals.get(*rig.nodes.get(i)?).ok().map(|g| g.translation())
}

/// The pelvis and the head (world space).
pub(crate) fn pelvis_head(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<(Vec3, Vec3)> {
    Some((bone(rig, globals, "Bip01 Pelvis")?, bone(rig, globals, "Bip01 Head")?))
}

/// Whether the body lies face up: its front, (left upper arm − right upper arm) ×
/// (head − pelvis) in game space (z up), points up. `None` for a skeleton without those
/// bones.
pub(crate) fn face_up(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<bool> {
    let g = |n: &str| bone(rig, globals, n).map(|p| Vec3::from(nvf_play::space::to_game(p)));
    let (l, r) = (g("Bip01 L UpperArm")?, g("Bip01 R UpperArm")?);
    let (p, h) = (g("Bip01 Pelvis")?, g("Bip01 Head")?);
    let front = (l - r).cross(h - p);
    Some(front.z > 0.0)
}

/// The skeleton's bones that come in a left and right pair, named alike but for " L " and
/// " R " (`Bip01 L Thigh`, `Bip01 R Thigh`), left first [design: the creature skeletons'
/// limbs use the biped naming; which ones a skeleton has varies, so all are taken].
pub(crate) fn side_pairs<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(String, String)> {
    let names: Vec<&str> = names.collect();
    let mut pairs: Vec<(String, String)> = names
        .iter()
        .filter(|n| n.contains(" L "))
        .map(|n| (n.to_string(), n.replacen(" L ", " R ", 1)))
        .filter(|(_, right)| names.contains(&right.as_str()))
        .collect();
    pairs.sort();
    pairs
}

/// Whether the left side faces up from paired left and right points in game space (z up):
/// the sum of left − right points up [documented: GECK wiki IsLeftUp, "knocked down with
/// its left side facing up"; design: measured over all the side pairs]. `None` without
/// pairs, or when they lie level.
pub(crate) fn left_side_up(pairs: &[(Vec3, Vec3)]) -> Option<bool> {
    let lateral: Vec3 = pairs.iter().map(|(l, r)| *l - *r).sum();
    (lateral.z != 0.0).then_some(lateral.z > 0.0)
}

/// Whether the body lies with its left side up ([`side_pairs`], [`left_side_up`]): IsLeftUp,
/// the quadrupeds' side, measured for every skeleton. `None` for one without paired bones.
pub(crate) fn left_up(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<bool> {
    let g = |n: &str| bone(rig, globals, n).map(|p| Vec3::from(nvf_play::space::to_game(p)));
    let points: Vec<(Vec3, Vec3)> = side_pairs(rig.skel.by_name.keys().map(String::as_str)).iter().filter_map(|(l, r)| Some((g(l)?, g(r)?))).collect();
    left_side_up(&points)
}

#[allow(clippy::too_many_arguments)]
fn show_knockouts(
    time: Res<Time>,
    mut commands: Commands,
    mut script: Option<ResMut<ScriptState>>,
    data: Option<Res<GameData>>,
    mut phys: Option<ResMut<PhysState>>,
    mut ragdolls: ResMut<Ragdolls>,
    mut shows: ResMut<KnockoutShows>,
    mut actors: Query<Shown>,
    globals: Query<&GlobalTransform>,
    mut pushes: MessageWriter<nvf_play::combat::ActorPush>,
    actor_world: Option<Res<crate::actors::ActorWorld>>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let now = time.elapsed_secs();
    for (e, r, rig, lo, mut t, gt, ko, dying, corpse, dressed, idle) in &mut actors {
        let id = fnv_sim::FormId(r.0);
        // Lying knocked out; a knockout already getting up waits for its clip here.
        let down = rt.game.knockout(id).is_some_and(|k| k.lying());
        let Some(mut ko) = ko else {
            // Knocked out now (a corpse already shown is not).
            if !down || dying || rt.game.is_dead(id) {
                continue;
            }
            let templates = crate::ragdoll::worn_templates(actor_world.as_deref(), dressed.map_or(&[][..], |d| &d.worn));
            let mut body = data.as_deref().and_then(|d| ragdolls.corpse(d, rig, &templates));
            if let Some(v) = rt.game.take_shove(id) {
                if let Some(b) = body.as_mut() {
                    b.velocity = v;
                }
                info!("knockout: {:08X} thrown at ({:.0}, {:.0}, {:.0}) units/s", r.0, v[0], v[1], v[2]);
            }
            let falls = body.is_some() && phys.as_deref().is_some_and(|p| p.ready_at(nvf_play::space::to_game(gt.translation())));
            let clip = lo.filter(|lo| !falls && !lo.set.death.is_empty()).map(|lo| lo.set.death[(r.0 as usize) % lo.set.death.len()].clone());
            let stood = *t;
            if clip.is_none() && !falls {
                t.rotate_local_x(-std::f32::consts::FRAC_PI_2);
            }
            info!("knockout: {:08X} falls ({})", r.0, if falls { "ragdoll" } else if clip.is_some() { "death pose" } else { "laid down" });
            shows.fell += 1;
            shows.ragdolls += usize::from(falls);
            let mut ec = commands.entity(e);
            ec.insert((Dying { clip, t: 0.0 }, KnockedOut { stood, face_up: None, left_up: None, phase: Phase::Down }));
            ec.remove::<Flinch>();
            if let Some(mut c) = body {
                // Not falling, it lies without its ragdoll already (`ragdoll::unbuilt`).
                c.laid_out = !falls;
                ec.insert(c);
            }
            continue;
        };
        if rt.game.is_dead(id) {
            // Killed while down: a corpse from here on.
            let mut ec = commands.entity(e);
            ec.remove::<KnockedOut>();
            if !matches!(ko.phase, Phase::Down) {
                // Killed while getting up: its ragdoll has left the world and the get-up
                // clip holds the bones, which would play on to standing (#2218). It
                // falls again from where it is, as a fresh death in `deaths.rs` does.
                let templates = crate::ragdoll::worn_templates(actor_world.as_deref(), dressed.map_or(&[][..], |d| &d.worn));
                let body = data.as_deref().and_then(|d| ragdolls.corpse(d, rig, &templates));
                let falls = body.is_some() && phys.as_deref().is_some_and(|p| p.ready_at(nvf_play::space::to_game(gt.translation())));
                let clip = lo.filter(|lo| !falls && !lo.set.death.is_empty()).map(|lo| lo.set.death[(r.0 as usize) % lo.set.death.len()].clone());
                if clip.is_none() && !falls {
                    t.rotate_local_x(-std::f32::consts::FRAC_PI_2);
                }
                info!("knockout: {:08X} killed while getting up: falls ({})", r.0, if falls { "ragdoll" } else if clip.is_some() { "death pose" } else { "laid down" });
                ec.insert(Dying { clip, t: 0.0 });
                if let Some(mut c) = body {
                    c.laid_out = !falls;
                    ec.insert(c);
                }
            }
            continue;
        }
        match &ko.phase {
            Phase::Down if down => {
                // Pushed again while it lies: shove the body.
                if let Some(dv) = rt.game.take_shove(id) {
                    if let Some((pelvis, _)) = pelvis_head(rig, &globals) {
                        pushes.write(nvf_play::combat::ActorPush { form_id: r.0, point: nvf_play::space::to_game(pelvis), dv });
                    }
                }
                // A script moved it: it gets up there.
                ko.stood.translation = t.translation;
                // The side it lies on, for IsFacingUp.
                if let Some(up) = face_up(rig, &globals) {
                    if ko.face_up != Some(up) {
                        ko.face_up = Some(up);
                        rt.game.set_knocked_side(id, up);
                    }
                }
                // And whether its left side is up, for IsLeftUp (#7380).
                if let Some(up) = left_up(rig, &globals) {
                    if ko.left_up != Some(up) {
                        ko.left_up = Some(up);
                        rt.game.set_knocked_left_up(id, up);
                    }
                }
            }
            Phase::Down => {
                let lying = pelvis_head(rig, &globals);
                if corpse {
                    if let Some(p) = phys.as_deref_mut() {
                        p.world.remove_ragdoll(r.0);
                    }
                    ragdolls.rest.remove(&r.0);
                    commands.entity(e).remove::<Corpse>();
                }
                let side = usize::from(ko.face_up == Some(false));
                let clip: Option<Arc<_>> = lo.and_then(|lo| lo.set.getup[side].clone().or_else(|| lo.set.getup[1 - side].clone()));
                shows.got_up += 1;
                match (clip, lying) {
                    // Its root stays until the clip is on the bones: they still lie.
                    (Some(clip), Some(lay)) => {
                        let length = clip.clip.length();
                        info!("knockout: {:08X} gets up face {} ({:.1} s clip)", r.0, if side == 0 { "up" } else { "down" }, length);
                        shows.clips += 1;
                        commands.entity(e).insert(Dying { clip: Some(clip.clone()), t: 0.0 });
                        ko.phase = Phase::Align { lay, clip, until: now + length };
                    }
                    _ => {
                        *t = ko.stood;
                        info!("knockout: {:08X} stands up (no get-up clip)", r.0);
                        rt.game.finish_getting_up(id);
                        commands.entity(e).remove::<(Dying, KnockedOut)>();
                    }
                }
            }
            // [`lay_over`] does it once the clip is on the bones. A body the clips do not
            // reach stands up where it stood.
            Phase::Align { until, .. } => {
                if now >= *until {
                    *t = ko.stood;
                    rt.game.finish_getting_up(id);
                    commands.entity(e).remove::<(Dying, KnockedOut)>();
                }
            }
            Phase::Rising { clip, until, at } => {
                if now >= *until {
                    // How far anything moved it along the ground during the clip (0: it
                    // stayed put); its transform is in game space (z up).
                    let moved = (t.translation - *at).truncate().length();
                    info!("knockout: {:08X} is up: it may move again (moved {:.1} units while getting up)", r.0, moved);
                    rt.game.finish_getting_up(id);
                    let mut ec = commands.entity(e);
                    ec.remove::<(Dying, KnockedOut)>();
                    match idle {
                        Some(mut idle) => idle.fade_from(clip.clone()),
                        None => {
                            let mut idle = ActorIdle::default();
                            idle.fade_from(clip.clone());
                            ec.insert(idle);
                        }
                    }
                }
            }
        }
    }
}

/// `bone`'s place under `root`, as its transforms have it now.
fn under(bone: Entity, root: Entity, transforms: &Query<&mut Transform>, parents: &Query<&ChildOf>) -> Option<Affine3A> {
    let (mut at, mut e) = (Affine3A::IDENTITY, bone);
    while e != root {
        at = transforms.get(e).ok()?.compute_affine() * at;
        e = parents.get(e).ok()?.parent();
    }
    Some(at)
}

/// The place of an actor standing at `stood` (in its parent's space, `world` the parent's
/// place) from which its pelvis and head, `pose` in its own space, lie along the ground
/// where `lay` has them (world space), with the turn (radians) and the way there.
/// `None` when either has no direction along the ground.
fn laid_over(stood: Transform, world: Affine3A, pose: (Vec3, Vec3), lay: (Vec3, Vec3)) -> Option<(Transform, f32, f32)> {
    let flat = |v: Vec3| Vec2::new(v.x, v.z);
    let root = world * stood.compute_affine();
    let (p, h) = (root.transform_point3(pose.0), root.transform_point3(pose.1));
    let (want, got) = (flat(lay.1 - lay.0), flat(h - p));
    if want.length() <= 1.0 || got.length() <= 1.0 {
        return None;
    }
    // Bevy y is up; a turn about it by `angle` takes `got` onto `want`. Worked out in
    // world space about the actor's own origin, then brought into its parent's space (the
    // world root: game space, z up), where its transform lives.
    let angle = got.angle_to(want);
    let origin = Vec3::from(root.translation);
    let moved = origin + Quat::from_rotation_y(-angle) * (p - origin);
    let shift = Vec3::new(lay.0.x - moved.x, 0.0, lay.0.z - moved.z);
    let to_local = world.inverse();
    let axis = to_local.transform_vector3(Vec3::Y).normalize_or(Vec3::Z);
    let mut t = stood;
    t.rotation = (Quat::from_axis_angle(axis, -angle) * t.rotation).normalize();
    t.translation += to_local.transform_vector3(shift);
    Some((t, angle, shift.length()))
}

/// An actor about to get up, in the frame its clip's first pose is on its bones: laid over
/// where its ragdoll lay before that frame is drawn. Until then root and bones lie as they
/// did, whichever of [`show_knockouts`] and `locomotion::drive` ran first.
fn lay_over(
    time: Res<Time>,
    mut script: Option<ResMut<ScriptState>>,
    (mut phys, mut residents): (Option<ResMut<PhysState>>, Option<ResMut<crate::residents::Residents>>),
    mut rising: Query<(Entity, &RefVisual, &ActorRig, &BlendPlayer, &mut KnockedOut)>,
    mut transforms: Query<&mut Transform>,
    globals: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
) {
    for (e, r, rig, player, mut ko) in &mut rising {
        let Phase::Align { lay, clip, .. } = &ko.phase else { continue };
        if !player.layers[0].as_ref().is_some_and(|l| Arc::ptr_eq(&l.clip, clip)) {
            continue;
        }
        let (lay, clip) = (*lay, clip.clone());
        let length = clip.clip.length();
        let world = parents.get(e).ok().and_then(|c| globals.get(c.parent()).ok()).map_or(Affine3A::IDENTITY, |g| g.affine());
        let at = |name: &str| {
            let node = *rig.nodes.get(*rig.skel.by_name.get(name)?)?;
            under(node, e, &transforms, &parents).map(|a| Vec3::from(a.translation))
        };
        let laid = at("Bip01 Pelvis").zip(at("Bip01 Head")).and_then(|pose| laid_over(ko.stood, world, pose, lay));
        let mut t = ko.stood;
        if let Some((there, angle, moved)) = laid {
            t = there;
            let id = fnv_sim::FormId(r.0);
            info!("knockout: {:08X} laid over its ragdoll: turned {:.0}°, moved {:.0} units", r.0, angle.to_degrees(), moved);
            // The body may have fallen to another level while limp: it gets up
            // on the ground under where it lies, not at the height it stood at
            // (#5331: Calvert Mansion's last wave is knocked out above the hole
            // in the ceiling for 3 seconds, to drop into the room; they stood
            // up again in the ceiling). Its ragdoll has left the physics world
            // by now, so the ray meets the floor. A body still on its way down
            // when its time is up (pushed over a cliff, it can be hundreds of
            // units above the slope) gets up at the ground under it too
            // ([`GROUND_LOOK_DOWN`]).
            let lying = nvf_play::space::to_game(lay.0);
            let ground = phys.as_deref_mut().and_then(|p| p.ground_below(lying, GROUND_LOOK_UP, GROUND_LOOK_DOWN)).map(|h| h.point[2]);
            let mut elsewhere = false;
            match ground {
                Some(z) if got_up_elsewhere(z, t.translation.z) => {
                    info!("knockout: {:08X} fell {:.0} units while it lay: it gets up at z {:.0}, not {:.0}", r.0, t.translation.z - z, z, t.translation.z);
                    t.translation.z = z;
                    elsewhere = true;
                }
                _ => info!("knockout: {:08X} gets up at the height it stood at, z {:.0} (pelvis at z {:.0}, ground under it {})", r.0, t.translation.z, lying[2], ground.map_or("not found".to_string(), |z| format!("at z {z:.0}"))),
            }
            // A resident is drawn where its walker is, or its physics character
            // when it has one: the walker comes along, and the character is made
            // again where it stands when it next walks.
            if let Some(res) = residents.as_deref_mut() {
                res.put_walker(id, t.translation.to_array(), crate::nav::tr_heading(&t));
                // On another level the way it was on is gone: it takes up its
                // package afresh from where it stands (#7421).
                if elsewhere && script.as_deref_mut().and_then(|s| s.rt.as_mut()).is_some_and(|rt| res.got_up_elsewhere(&mut rt.game, id, t.translation.to_array(), crate::nav::tr_heading(&t))) {
                    info!("knockout: {:08X} takes up its package afresh where it gets up", r.0);
                }
            }
            if let Some(p) = phys.as_deref_mut() {
                p.remove_npc(r.0);
            }
        }
        if let Ok(mut root) = transforms.get_mut(e) {
            *root = t;
        }
        ko.phase = Phase::Rising { clip, until: time.elapsed_secs() + length, at: t.translation };
    }
}

/// A body lying this far, or further, from the height it stood at gets up at the height
/// of the ground under it, game units [engineering choice: well over what a pose on a
/// slope or a step differs by, under a storey].
const GOT_UP_ELSEWHERE: f32 = 48.0;

/// How far above and below the lying pelvis the ground under a body getting up is looked
/// for, game units [engineering choice: above, a little, as a ray started higher meets
/// what the body lies against (32 units put Chet, pushed against the General Store's
/// counter, on its top 78 units up: smoke ragdoll-killed-getting-up); below, more than
/// any drop seen to be still under way when the body gets up: knockdown-off-a-ledge's
/// push over a cliff east of Goodsprings left the pelvis several hundred units above the
/// slope].
const GROUND_LOOK_UP: f32 = 8.0;
const GROUND_LOOK_DOWN: f32 = 4096.0;

/// Whether a body whose ground lies at `ground` gets up there rather than at the height
/// it stood at, `stood`: when that is another level ([`GOT_UP_ELSEWHERE`]).
fn got_up_elsewhere(ground: f32, stood: f32) -> bool {
    (ground - stood).abs() >= GOT_UP_ELSEWHERE
}

fn report(mut exit: MessageReader<AppExit>, shows: Res<KnockoutShows>) {
    if exit.read().last().is_none() || shows.fell == 0 {
        return;
    }
    info!("knockouts shown: {} fell ({} as ragdolls), {} got up ({} with a get-up clip)", shows.fell, shows.ragdolls, shows.got_up, shows.clips);
}

#[cfg(test)]
mod got_up_tests {
    use super::*;

    #[test]
    fn only_another_level_moves_the_height() {
        assert!(!got_up_elsewhere(100.0, 100.0));
        assert!(!got_up_elsewhere(80.0, 100.0));
        assert!(!got_up_elsewhere(130.0, 100.0));
        assert!(got_up_elsewhere(-150.0, 100.0));
        assert!(got_up_elsewhere(160.0, 100.0));
    }
}

#[cfg(test)]
mod lay_over_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use nvf_assets::actor::PreparedSkeleton;
    use nvf_assets::anim_play::Layer;
    use std::collections::HashMap;

    /// The world root: game space, z up, in Bevy's.
    fn world_root() -> Transform {
        Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2))
    }

    /// Dragged 200 units off and swung round since it stood: its pelvis is put back over the
    /// ragdoll's, its head in the ragdoll's direction, its feet at the height they were.
    #[test]
    fn it_gets_up_over_its_ragdoll() {
        let world = world_root().compute_affine();
        let stood = Transform::from_xyz(-69000.0, 49000.0, 4240.0).with_rotation(Quat::from_rotation_z(2.1)).with_scale(Vec3::splat(1.1));
        let pose = (Vec3::new(3.0, -10.0, 8.0), Vec3::new(5.0, 50.0, 12.0));
        for heading in [0.3_f32, 1.9, -2.6] {
            let pelvis = world.transform_point3(Vec3::new(-69120.0, 49160.0, 4249.0));
            let along = world.transform_vector3(Vec3::new(heading.cos(), heading.sin(), 0.05));
            let (t, _, moved) = laid_over(stood, world, pose, (pelvis, pelvis + along * 55.0)).unwrap();
            let root = world * t.compute_affine();
            let (p, h) = (root.transform_point3(pose.0), root.transform_point3(pose.1));
            assert!((p - pelvis).xz().length() < 0.1, "{p} {pelvis}");
            assert!((h - p).xz().angle_to(along.xz()).abs() < 2e-3);
            assert!((t.translation.z - 4240.0).abs() < 0.01 && t.scale == stood.scale && moved > 100.0);
            assert!((t.rotation * Vec3::Z).distance(Vec3::Z) < 1e-4, "upright");
        }
        let up = (pose.0, pose.0 + Vec3::Z * 60.0);
        assert!(laid_over(stood, world, up, (Vec3::ZERO, Vec3::X * 50.0)).is_none(), "a standing pose has no direction");
    }

    /// Up again, the clip's last pose shows in full and fades out, unless an idle plays.
    #[test]
    fn the_get_up_s_last_pose_fades_out() {
        let (clip, other) = (crate::ragdoll::tests::clip(), crate::ragdoll::tests::clip());
        let mut player = BlendPlayer::new(Vec::new(), Arc::new(Vec::new()));
        let mut idle = ActorIdle::default();
        idle.fade_from(clip.clone());
        idle.layers(&mut player);
        let l = player.layers[crate::idles::IDLE_LAYER].take().expect("shown");
        assert!(Arc::ptr_eq(&l.clip, &clip) && l.weight == 1.0 && l.phase > 0.99);
        assert!(idle.0.playing().is_none(), "over: whatever follows may start");
        let keys = fnv_actor::idle_play::IdleKeys::read(0.0, 1.0, &[]);
        idle.0.start_clip(fnv_game::idles::IdleSource::Script, other.clone(), fnv_actor::idle_play::IdlePlay::new(keys, None));
        idle.fade_from(clip);
        assert!(idle.0.playing().is_some_and(|p| Arc::ptr_eq(&p.clip, &other)));
    }

    /// Its body is never drawn where it stood: root and bones lie as they did until the
    /// clip is on the bones, and in that frame the root is moved with them.
    #[test]
    fn no_frame_shows_it_where_it_stood() {
        let mut world = World::new();
        world.init_resource::<Time>();
        let place = world_root();
        let top = world.spawn((place, GlobalTransform::from(place))).id();
        let lies = Transform::from_xyz(120.0, 40.0, 30.0);
        let e = world.spawn((lies, ChildOf(top))).id();
        let hips = world.spawn((Transform::from_xyz(0.0, -200.0, 9.0), ChildOf(e))).id();
        let head = world.spawn((Transform::from_xyz(0.0, 55.0, 2.0), ChildOf(hips))).id();
        let skel = PreparedSkeleton { parents: vec![None, Some(0), Some(1)], by_name: HashMap::from([("Bip01 Pelvis".to_string(), 1), ("Bip01 Head".to_string(), 2)]), ..Default::default() };
        let rig = ActorRig { reference: 7, base: 1, body: 1, skeleton: String::new(), skel: Arc::new(skel), nodes: vec![e, hips, head], base_scale: 1.0 };
        let clip = crate::ragdoll::tests::clip();
        let to_world = |v: Vec3| place.transform_point(v);
        let lay = (to_world(Vec3::new(120.0, -160.0, 39.0)), to_world(Vec3::new(175.0, -160.0, 41.0)));
        let player = BlendPlayer::new(vec![e, hips, head], Arc::new(vec![Transform::IDENTITY; 3]));
        let ko = KnockedOut { stood: Transform::from_xyz(100.0, 40.0, 30.0), face_up: None, left_up: None, phase: Phase::Align { lay, clip: clip.clone(), until: 1.0 } };
        world.entity_mut(e).insert((RefVisual(7), rig, player, ko));

        world.run_system_once(lay_over).unwrap();
        assert_eq!(*world.get::<Transform>(e).unwrap(), lies, "the clip is not on the bones yet");
        assert!(world.get::<KnockedOut>(e).unwrap().stays_put());

        // The clip's first pose, about the actor's own place.
        world.get_mut::<Transform>(hips).unwrap().translation = Vec3::new(0.0, -6.0, 9.0);
        world.get_mut::<BlendPlayer>(e).unwrap().layers[0] = Some(Layer { clip, phase: 0.0, weight: 1.0 });
        world.run_system_once(lay_over).unwrap();
        let root = place.compute_affine() * world.get::<Transform>(e).unwrap().compute_affine();
        let drawn = root.transform_point3(Vec3::new(0.0, -6.0, 9.0));
        assert!((drawn - lay.0).xz().length() < 0.01, "{drawn} {}", lay.0);
        assert!(!world.get::<KnockedOut>(e).unwrap().stays_put(), "laid over: its walker has it");
    }
}

#[cfg(test)]
mod side_tests {
    use super::*;

    #[test]
    fn side_pairs_match_left_and_right_bones() {
        let names = ["Bip01", "Bip01 L Thigh", "Bip01 R Thigh", "Bip01 L UpperArm", "Bip01 R UpperArm", "Bip01 L Ear", "Bip01 Head"];
        assert_eq!(
            side_pairs(names.into_iter()),
            vec![("Bip01 L Thigh".into(), "Bip01 R Thigh".into()), ("Bip01 L UpperArm".into(), "Bip01 R UpperArm".into())]
        );
    }

    /// IsLeftUp's side apart from IsFacingUp's front: on its right side (left up), on its
    /// left side, and on its back (level: no answer) (#7380).
    #[test]
    fn the_left_side_is_up_when_the_left_bones_are_higher() {
        let on_right_side = [(Vec3::new(0.0, 0.0, 20.0), Vec3::ZERO), (Vec3::new(5.0, 0.0, 22.0), Vec3::new(5.0, 0.0, 1.0))];
        assert_eq!(left_side_up(&on_right_side), Some(true));
        let on_left_side: Vec<_> = on_right_side.iter().map(|&(l, r)| (r, l)).collect();
        assert_eq!(left_side_up(&on_left_side), Some(false));
        assert_eq!(left_side_up(&[(Vec3::new(-10.0, 0.0, 3.0), Vec3::new(10.0, 0.0, 3.0))]), None, "on its back: level");
        assert_eq!(left_side_up(&[]), None);
    }
}
