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
//!   pelvis and pelvis → head line lie where the ragdoll's did ([`lay_over`]), and over
//!   the clip's first moments the pose it lay in becomes the clip's ([`GetUpEase`]). When the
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
use crate::player_knockdown::{ease_get_ups, GetUpEase};
use crate::ragdoll::{Corpse, Ragdolls};
use bevy::math::Affine3A;
use bevy::prelude::*;
use nvf_assets::anim_play::{BlendPlayer, BoundClip};
use nvf_assets::data::GameData;
use nvf_play::phys::{PhysState, StandingGround};
use nvf_play::script::ScriptState;
use nvf_play::RefVisual;
use std::sync::Arc;

pub struct KnockoutsPlugin;

impl Plugin for KnockoutsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<KnockoutShows>()
            .add_systems(Update, show_knockouts.after(nvf_play::PlaySet::Activation))
            .add_systems(PostUpdate, (lay_over, ease_get_ups).chain().before(crate::nif_mirror::MirrorSystems).before(bevy::transform::TransformSystems::Propagate))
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

    /// How far over the ground its feet come to stand on its body is drawn at `now`
    /// (`Time::elapsed_secs`): getting up it goes from the height of the ground it lay on
    /// to that of the ground it stands on, which on a slope are not the same. 0 otherwise.
    pub(crate) fn lift(&self, now: f32) -> f32 {
        let Phase::Rising { clip, until, lift, .. } = &self.phase else { return 0.0 };
        let left = (until - now) / clip.clip.length().max(1e-3);
        let left = left.clamp(0.0, 1.0);
        lift * left * left * (3.0 - 2.0 * left)
    }

    /// Getting up on a co-op guest: where it was laid over its ragdoll to do so (feet and
    /// heading, game space), and how much of the way there from the host's place is left at
    /// `now` ([`gap_left`]).
    pub(crate) fn rising(&self, now: f32) -> Option<([f32; 3], f32, f32)> {
        let Phase::Rising { clip, until, at, heading, .. } = &self.phase else { return None };
        let length = clip.clip.length();
        Some((at.to_array(), *heading, gap_left(now - (until - length), length)))
    }
}

/// The share of a get-up clip after which an actor is moved from where its body lay toward
/// where another game has it, there at the clip's end [design: the lying part of the clip is
/// not slid along the ground; the rising part hides the move].
const GAP_FROM: f32 = 0.4;

/// How much of the way between the two places is left at time `t` of a get-up of `length`
/// seconds: 1 until [`GAP_FROM`] of it, then down to 0 at its end, eased.
pub(crate) fn gap_left(t: f32, length: f32) -> f32 {
    if length <= 0.0 {
        return 0.0;
    }
    let u = ((t / length - GAP_FROM) / (1.0 - GAP_FROM)).clamp(0.0, 1.0);
    1.0 - u * u * (3.0 - 2.0 * u)
}

enum Phase {
    Down,
    /// Its get-up clip starts (`until`: ends) and is to be laid over its ragdoll, whose
    /// pelvis and head were there (world space).
    Align { lay: (Vec3, Vec3), clip: Arc<BoundClip>, until: f32 },
    /// The clip plays until then (`Time::elapsed_secs`); the actor stands where it was
    /// put to start it (`at`, turned to `heading`) and must not be moved by anything until
    /// the end, but for a co-op guest's ([`KnockedOut::rising`]). Its body began `lift` over (or under) the ground its feet come to ([`KnockedOut::lift`]).
    Rising { clip: Arc<BoundClip>, until: f32, at: Vec3, heading: f32, lift: f32 },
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
    Option<&'static mut Corpse>,
    Option<&'static crate::outfits::Dressed>,
    Option<&'static mut ActorIdle>,
    Has<crate::vehicle_passengers::VehicleSeatedPose>,
);

/// `t` turned the way it faces and upright: a body thrown off a seat had the seat's lean, and
/// gets up without it.
fn upright(t: Transform) -> Transform {
    let ahead = t.rotation * Vec3::Y;
    Transform { rotation: Quat::from_rotation_z((-ahead.x).atan2(ahead.y)), ..t }
}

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

/// Which get-up clip a body plays, 0 face up or 1 face down: `told` is the game's word (a
/// co-op player's own game says it, `coop.rs`; else what was seen here), `seen` how its
/// ragdoll lies here.
fn getup_side(told: Option<bool>, seen: Option<bool>) -> usize {
    usize::from(told.or(seen) == Some(false))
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
    for (e, r, rig, lo, mut t, gt, ko, dying, mut corpse, dressed, idle, seated) in &mut actors {
        let id = fnv_sim::FormId(r.0);
        // Lying knocked out; a knockout already getting up waits for its clip here.
        let down = rt.game.knockout(id).is_some_and(|k| k.lying());
        // A new fall while rising starts in the pose on screen, without waiting
        // for the old clip to expire. The normal fall path replaces both components.
        let again = down && !rt.game.is_dead(id) && phys.as_deref().is_some_and(|p| p.world.careful_falls())
            && ko.as_deref().is_some_and(|k| !matches!(k.phase, Phase::Down));
        let ko = ko.filter(|_| !again);
        let Some(mut ko) = ko else {
            // Knocked out now (a corpse already shown is not).
            if !down || (dying && !again) || rt.game.is_dead(id) {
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
            let stood = if seated { upright(*t) } else { *t };
            if clip.is_none() && !falls {
                t.rotate_local_x(-std::f32::consts::FRAC_PI_2);
            }
            info!("knockout: {:08X} falls ({})", r.0, if falls { "ragdoll" } else if clip.is_some() { "death pose" } else { "laid down" });
            shows.fell += 1;
            shows.ragdolls += usize::from(falls);
            let mut ec = commands.entity(e);
            if again {
                ec.remove::<GetUpEase>();
            }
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
                    if let Some(c) = corpse.as_deref_mut().filter(|c| !c.live && !c.laid_out) {
                        // Its ragdoll starts yet: with this throw.
                        c.velocity = std::array::from_fn(|i| c.velocity[i] + dv[i]);
                    } else if let Some((pelvis, _)) = pelvis_head(rig, &globals) {
                        let point = nvf_play::space::to_game(pelvis);
                        // A body a mod pulls along, a push at a time: a blow at the pelvis each time wound it up.
                        let held = rt.game.extra.get(&id).is_some_and(|e| e.unconscious)
                            && rt.game.knockout(id).is_some_and(|k| k.pushed);
                        let towed = held && phys.as_deref_mut().is_some_and(|p| {
                            p.world.mod_physics && p.world.tow_ragdoll(r.0, point, dv)
                        });
                        if !towed {
                            pushes.write(nvf_play::combat::ActorPush { form_id: r.0, point, dv });
                        }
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
                if corpse.is_some() {
                    if let Some(p) = phys.as_deref_mut() {
                        p.world.remove_ragdoll(r.0);
                    }
                    ragdolls.rest.remove(&r.0);
                    commands.entity(e).remove::<Corpse>();
                }
                let side = getup_side(rt.game.knockout(id).and_then(|k| k.facing_up), ko.face_up);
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
            Phase::Rising { clip, until, at, .. } => {
                if now >= *until {
                    // How far anything moved it along the ground during the clip (0: it
                    // stayed put); its transform is in game space (z up).
                    let moved = (t.translation - *at).truncate().length();
                    info!("knockout: {:08X} is up: it may move again (moved {:.1} units while getting up)", r.0, moved);
                    rt.game.finish_getting_up(id);
                    let mut ec = commands.entity(e);
                    ec.remove::<(Dying, KnockedOut)>();
                    // The clip's last pose fades out; the game's own get-up just ends.
                    if !phys.as_deref().is_some_and(|p| p.world.careful_falls()) {
                        continue;
                    }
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

/// What [`lay_over`] puts an actor on, and whether code mods run.
type LaidOn<'w> = (
    Option<ResMut<'w, PhysState>>,
    Option<ResMut<'w, crate::residents::Residents>>,
    Option<Res<'w, nvf_play::codemod_p2d::Phase2dBridge>>,
);

/// An actor about to get up, in the frame its clip's first pose is on its bones: laid over
/// where its ragdoll lay before that frame is drawn. Until then root and bones lie as they
/// did, whichever of [`show_knockouts`] and `locomotion::drive` ran first.
fn lay_over(
    (time, mut commands): (Res<Time>, Commands),
    mut script: Option<ResMut<ScriptState>>,
    (mut phys, mut residents, mods): LaidOn<'_>,
    mut rising: Query<(Entity, &RefVisual, &ActorRig, &BlendPlayer, &mut KnockedOut)>,
    mut transforms: Query<&mut Transform>,
    globals: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
) {
    let modded = phys.as_deref().map_or(mods.is_some(), |p| p.world.careful_falls());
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
        let mut lift = 0.0;
        if let Some((there, angle, moved)) = laid {
            t = there;
            let id = fnv_sim::FormId(r.0);
            info!("knockout: {:08X} laid over its ragdoll: turned {:.0}°, moved {:.0} units", r.0, angle.to_degrees(), moved);
            // The body may lie higher or lower than where it stood when it fell: dragged
            // or thrown along a slope, or fallen to another level (#5331: Calvert
            // Mansion's last wave is knocked out above the hole in the ceiling for 3
            // seconds, to drop into the room; they stood up again in the ceiling). It
            // gets up on the ground under where it lies, and comes to stand on the ground
            // under its feet ([`get_up_ground`]). Its ragdoll has left the physics world
            // by now, so the rays meet the floor.
            let lying = nvf_play::space::to_game(lay.0);
            let stood = t.translation.z;
            let ground = if modded {
                phys.as_deref_mut().and_then(|p| get_up_ground(lying, [t.translation.x, t.translation.y], |at, down| p.standing_ground(at, down)))
            } else {
                phys.as_deref_mut().and_then(|p| p.ground_below(lying, GROUND_LOOK_UP, GROUND_LOOK_DOWN))
                    .map(|hit| hit.point[2]).filter(|&z| another_level(z, stood)).map(|z| {
                        let g = StandingGround { bare: z, feet: z, drawn: z };
                        (g, g, [t.translation.x, t.translation.y])
                    })
            };
            let mut feet = t.translation.to_array();
            let mut elsewhere = false;
            match ground {
                Some((under, stands, xy)) => {
                    t.translation.x = xy[0];
                    t.translation.y = xy[1];
                    feet[..2].copy_from_slice(&xy);
                    elsewhere = !modded || got_up_elsewhere(under.drawn, stood, moved);
                    if another_level(under.drawn, stood) {
                        info!("knockout: {:08X} fell {:.0} units while it lay: it gets up at z {:.0}, not {:.0} (pelvis at z {:.0}, its feet come to z {:.0})", r.0, stood - under.drawn, under.drawn, stood, lying[2], stands.drawn);
                    } else {
                        info!("knockout: {:08X} gets up on the ground it lies on, z {:.0} (stood at z {:.0}, pelvis at z {:.0}, its feet come to z {:.0})", r.0, under.drawn, stood, lying[2], stands.drawn);
                    }
                    lift = under.drawn - stands.drawn;
                    t.translation.z = under.drawn;
                    feet[2] = stands.feet;
                }
                None => info!("knockout: {:08X} gets up at the height it stood at, z {:.0} (pelvis at z {:.0}, no ground found under it)", r.0, stood, lying[2]),
            }
            // A resident is drawn where its walker is, or its physics character
            // when it has one: the walker comes along, and the character is made
            // again where it stands when it next walks.
            if let Some(res) = residents.as_deref_mut() {
                // Only a resident's height goes over to its feet's while it gets up.
                if !res.put_walker(id, feet, crate::nav::tr_heading(&t)) {
                    lift = 0.0;
                }
                // On another level, or far from where it stood, the way it was on is
                // gone: it takes up its package afresh from where it stands (#7421).
                if elsewhere && script.as_deref_mut().and_then(|s| s.rt.as_mut()).is_some_and(|rt| res.got_up_elsewhere(&mut rt.game, id, feet, crate::nav::tr_heading(&t))) {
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
        // The propagated transforms are still the last picture's: how it lay.
        if modded {
            commands.entity(e).insert(GetUpEase::of(e, rig, &globals, length));
        }
        ko.phase = Phase::Rising { clip, until: time.elapsed_secs() + length, at: t.translation, heading: crate::nav::tr_heading(&t), lift };
    }
}

/// A body lying this far, or further, from the height it stood at lies on another level,
/// game units [engineering choice: well over what a pose on a slope or a step differs by,
/// under a storey]: the way it was on is gone.
const ANOTHER_LEVEL: f32 = 48.0;

/// Moved this far, or further, along the ground while it lay (dragged, thrown), the way it
/// was on is gone too, game units [engineering choice: a fall where it stands and a shove
/// move it up to about 150, as the get-up clip begins some way from the actor's own place;
/// a drag moves it thousands].
const DRAGGED_AWAY: f32 = 256.0;

/// How far above and below the lying pelvis the ground under a body getting up is looked
/// for, game units [engineering choice: above, a little, as a ray started higher meets
/// what the body lies against (32 units put Chet, pushed against the General Store's
/// counter, on its top 78 units up: smoke ragdoll-killed-getting-up); below, more than
/// any drop seen to be still under way when the body gets up: knockdown-off-a-ledge's
/// push over a cliff east of Goodsprings left the pelvis several hundred units above the
/// slope].
const GROUND_LOOK_UP: f32 = 8.0;
const GROUND_LOOK_DOWN: f32 = 4096.0;

/// The ground is followed from under the pelvis to where the actor comes to stand in
/// pieces of at most this length, rising at most as much in each, game units [engineering
/// choice: a slope of 45 degrees and a stair, and not the seat of a chair, which one look
/// from high enough for the slope would take for the ground].
const GROUND_PIECE: f32 = 12.0;

/// Whether a body whose ground lies at `ground` lies on another level than the one it
/// stood on at `stood` ([`ANOTHER_LEVEL`]).
pub(crate) fn another_level(ground: f32, stood: f32) -> bool {
    (ground - stood).abs() >= ANOTHER_LEVEL
}

/// Whether the way an actor was on is gone when it gets up: it lies on another level
/// ([`another_level`]), or `moved` far along the ground ([`DRAGGED_AWAY`]).
fn got_up_elsewhere(ground: f32, stood: f32, moved: f32) -> bool {
    another_level(ground, stood) || moved >= DRAGGED_AWAY
}

/// The ground under a body whose pelvis lies at `pelvis` (game space), and the ground at
/// `feet`, where the actor stands once it is up. `ground` finds the ground under a place
/// within a distance. From the pelvis to the feet the ground is followed piece by piece
/// ([`GROUND_PIECE`]): off the edge of a table it goes down to the floor; at a wall, or at
/// a drop as deep as another level, it is not followed further and the feet come to the
/// last ground there was. Third, where that is (x, y): the actor stands there, not past the edge or in the wall.
/// `None` with no ground under the pelvis.
fn get_up_ground(pelvis: [f32; 3], feet: [f32; 2], mut ground: impl FnMut([f32; 3], f32) -> Option<StandingGround>) -> Option<(StandingGround, StandingGround, [f32; 2])> {
    let under = ground([pelvis[0], pelvis[1], pelvis[2] + GROUND_LOOK_UP], GROUND_LOOK_UP + GROUND_LOOK_DOWN)?;
    let from = Vec2::new(pelvis[0], pelvis[1]);
    let way = Vec2::from_array(feet) - from;
    let pieces = (way.length() / GROUND_PIECE).ceil() as usize;
    let mut stands = under;
    let mut supported = from;
    for i in 1..=pieces {
        let at = from + way * (i as f32 / pieces as f32);
        match ground([at.x, at.y, stands.bare + GROUND_PIECE], GROUND_PIECE + ANOTHER_LEVEL) {
            Some(next) => {
                stands = next;
                supported = at;
            }
            None => break,
        }
    }
    Some((under, stands, supported.to_array()))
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
    fn only_another_level_or_a_long_drag_is_elsewhere() {
        for moved in [0.0, 81.0, 154.0] {
            assert!(!got_up_elsewhere(100.0, 100.0, moved));
            assert!(!got_up_elsewhere(80.0, 100.0, moved));
            assert!(!got_up_elsewhere(130.0, 100.0, moved));
            assert!(got_up_elsewhere(-150.0, 100.0, moved));
            assert!(got_up_elsewhere(160.0, 100.0, moved));
        }
        assert!(got_up_elsewhere(100.0, 100.0, 256.0), "dragged along level ground");
        assert!(got_up_elsewhere(4223.0, 4269.0, 6382.0), "dragged down a slope");
    }

    /// The first surface under a place among those `at` has there, as a ray down finds it.
    fn look(at: impl Fn(f32) -> Vec<f32>) -> impl FnMut([f32; 3], f32) -> Option<StandingGround> {
        move |p, down| {
            let z = at(p[0]).into_iter().filter(|z| *z < p[2] && *z >= p[2] - down).fold(f32::NEG_INFINITY, f32::max);
            z.is_finite().then_some(StandingGround { bare: z, feet: z + 3.5, drawn: z })
        }
    }

    /// The heights of the ground under a body lying at x 0, its pelvis 9 units over
    /// `lies`, and under its feet 60 units along x.
    fn heights(lies: f32, at: impl Fn(f32) -> Vec<f32>) -> Option<(f32, f32)> {
        get_up_ground([0.0, 0.0, lies + 9.0], [60.0, 0.0], look(at)).map(|(under, stands, _)| (under.drawn, stands.drawn))
    }

    #[test]
    fn a_body_thrown_off_a_leaning_seat_gets_up_upright_and_faces_as_it_did() {
        let faces = Quat::from_rotation_z(2.1);
        let leans = Transform::from_xyz(10.0, 20.0, 30.0).with_scale(Vec3::splat(1.1))
            .with_rotation(faces * Quat::from_rotation_x(0.3) * Quat::from_rotation_y(0.5));
        let stood = upright(leans);
        assert!(stood.rotation.angle_between(faces) < 1.0e-3);
        assert_eq!((stood.translation, stood.scale), (leans.translation, leans.scale));
    }

    /// However little the ground it lies on differs from where it stood, it gets up on it.
    #[test]
    fn it_gets_up_on_the_ground_it_lies_on() {
        for (stood, lies) in [(4269.0, 4223.0), (4200.0, 4220.0), (4240.0, 4240.0), (8315.0, 7242.0)] {
            assert_eq!(heights(lies, |_| vec![lies]), Some((lies, lies)), "stood at {stood}");
        }
        assert_eq!(heights(100.0, |_| Vec::new()), None, "no ground: it keeps its height");
    }

    /// On a slope its feet come to stand higher or lower than its body lay.
    #[test]
    fn its_feet_follow_a_slope() {
        for slope in [0.5_f32, -0.5, 0.9, -0.9] {
            let (under, stands) = heights(0.0, |x| vec![x * slope]).unwrap();
            assert!(under == 0.0 && (stands - 60.0 * slope).abs() < 1e-3, "slope {slope}: {under} {stands}");
        }
    }

    #[test]
    fn a_cliff_stops_the_walker_as_well_as_the_height_probe() {
        let floor = look(|x| if x > 20.0 { vec![-1000.0] } else { vec![0.0] });
        let (_, stands, xy) = get_up_ground([0.0, 0.0, 9.0], [60.0, 0.0], floor).unwrap();
        assert_eq!(xy, [12.0, 0.0]);
        assert_eq!(stands.drawn, 0.0);
    }

    #[test]
    fn furniture_and_ledges_are_not_the_ground() {
        // Lying on a table, its feet over the edge: from the table down to the floor.
        assert_eq!(heights(36.0, |x| if x < 20.0 { vec![36.0, 0.0] } else { vec![0.0] }), Some((36.0, 0.0)));
        // Lying before a chair or a counter: not up onto it.
        for top in [30.0, 78.0] {
            assert_eq!(heights(0.0, |x| if x > 20.0 { vec![top, 0.0] } else { vec![0.0] }), Some((0.0, 0.0)));
        }
        // Lying at the edge of a cliff: its feet stay at the edge's height.
        assert_eq!(heights(0.0, |x| if x > 20.0 { vec![-1000.0] } else { vec![0.0] }), Some((0.0, 0.0)));
        // Still falling when its time is up: the ground far below.
        assert_eq!(get_up_ground([0.0, 0.0, 600.0], [0.0, 0.0], look(|_| vec![0.0])).map(|g| g.0.drawn), Some(0.0));
    }

    /// Getting up it goes from the ground it lay on to the one it stands on, without a jump.
    #[test]
    fn the_height_goes_over_while_the_clip_plays() {
        let clip = crate::ragdoll::tests::clip();
        let length = clip.clip.length();
        let ko = |phase| KnockedOut { stood: Transform::IDENTITY, face_up: None, left_up: None, phase };
        let rising = ko(Phase::Rising { clip, until: 10.0 + length, at: Vec3::ZERO, heading: 0.0, lift: 20.0 });
        assert_eq!((rising.lift(10.0), rising.lift(10.0 + length), rising.lift(11.0 + length)), (20.0, 0.0, 0.0));
        let steps: Vec<f32> = (0..=60).map(|i| rising.lift(10.0 + length * i as f32 / 60.0)).collect();
        assert!(steps.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 0.6), "{steps:?}");
        assert_eq!(ko(Phase::Down).lift(10.0), 0.0);
    }

    /// A co-op guest's copy keeps the place it was laid at while it still lies in the clip,
    /// and is at the host's when the clip ends, with no jump on the way.
    #[test]
    fn the_way_to_the_hosts_place_is_gone_when_the_clip_ends() {
        let clip = crate::ragdoll::tests::clip();
        let length = clip.clip.length();
        let ko = |phase| KnockedOut { stood: Transform::IDENTITY, face_up: None, left_up: None, phase };
        let rising = ko(Phase::Rising { clip, until: 10.0 + length, at: Vec3::new(1.0, 2.0, 3.0), heading: 0.5, lift: 0.0 });
        let left = |part: f32| {
            let (at, heading, left) = rising.rising(10.0 + length * part).unwrap();
            assert_eq!((at, heading), ([1.0, 2.0, 3.0], 0.5));
            left
        };
        assert_eq!((left(0.0), left(0.39), left(1.01), left(2.5)), (1.0, 1.0, 0.0, 0.0));
        let steps: Vec<f32> = (0..=120).map(|i| left(i as f32 / 120.0)).collect();
        assert!(steps.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 0.03), "{steps:?}");
        assert!(ko(Phase::Down).rising(10.0).is_none());
        assert_eq!(gap_left(1.0, 0.0), 0.0, "no clip");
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
        world.init_resource::<nvf_play::codemod_p2d::Phase2dBridge>();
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
        assert!(world.get::<GetUpEase>(e).is_some(), "how it lay becomes the clip's pose by degrees");
    }
}

#[cfg(test)]
mod side_tests {
    use super::*;

    /// A co-op player's own game says which side it gets up from, however its copy's ragdoll
    /// lies here; without its word, as it lies here.
    #[test]
    fn a_get_up_goes_by_what_was_told_before_what_is_seen() {
        assert_eq!(getup_side(Some(false), Some(true)), 1);
        assert_eq!(getup_side(Some(true), Some(false)), 0);
        assert_eq!(getup_side(None, Some(false)), 1);
        assert_eq!(getup_side(None, None), 0);
    }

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
