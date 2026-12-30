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
//!   again and plays the get-up clip for how it lies ([`crate::get_ups`])
//!   once, as a [`Dying`] clip from its first frame. In the frame the clip's first pose is
//!   on the bones, before it is drawn, the actor is turned and moved so that the clip's
//!   pelvis and pelvis → head line lie where the ragdoll's did ([`lay_over`]). When the
//!   clip is over the actor is itself again.
//! - **Knockdowns** (PushActorAway, explosions; unconscious.md §5) fall the same way,
//!   the ragdoll thrown with the knockdown's velocity (`Game::take_shove`); a body
//!   already lying that is pushed again is shoved as a hit shoves a corpse.
//! - Killed while down: it stays a corpse. Killed while getting up (a second blast): it
//!   falls again from where it is, as a fresh death does (#2218).

use crate::limbs::ActorRig;
use crate::locomotion::{Dying, Flinch, Locomotion};
use crate::ragdoll::{Corpse, Ragdolls};
use bevy::math::Affine3A;
use bevy::prelude::*;
use nvf_assets::actor::PreparedSkeleton;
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

    /// How far over the ground its feet come to stand on its body is drawn at `now`
    /// (`Time::elapsed_secs`): getting up it goes from the height of the ground it lay on
    /// to that of the ground it stands on, which on a slope are not the same. 0 otherwise.
    pub(crate) fn lift(&self, now: f32) -> f32 {
        let Phase::Rising { until, lift, length, .. } = self.phase else { return 0.0 };
        let left = (until - now) / length.max(1e-3);
        let left = left.clamp(0.0, 1.0);
        lift * left * left * (3.0 - 2.0 * left)
    }

    /// Down, not getting up: its body is its ragdoll's.
    pub(crate) fn lies(&self) -> bool {
        matches!(self.phase, Phase::Down)
    }

    /// Getting up on a co-op guest: where it was laid over its ragdoll to do so (feet and
    /// heading, game space), and how much of the way there from the host's place is left at
    /// `now` ([`gap_left`]).
    pub(crate) fn rising(&self, now: f32) -> Option<([f32; 3], f32, f32)> {
        let Phase::Rising { until, at, heading, length, .. } = self.phase else { return None };
        Some((at.to_array(), heading, gap_left(now - (until - length), length)))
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
    Align { lay: (Vec3, Vec3), clip: Arc<BoundClip>, until: f32, turn_over: bool },
    /// The clip plays until then (`Time::elapsed_secs`); the actor stands where it was
    /// put to start it (`at`, turned to `heading`) and must not be moved by anything until
    /// the end, but for a co-op guest's ([`KnockedOut::rising`]). Its body began `lift` over (or under) the ground its feet come to ([`KnockedOut::lift`]);
    /// the clip takes `length` seconds.
    Rising { until: f32, at: Vec3, heading: f32, lift: f32, length: f32, roll: Option<(Entity, Quat)> },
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
);

/// A bone's world position, by name.
pub(crate) fn bone(rig: &ActorRig, globals: &Query<&GlobalTransform>, name: &str) -> Option<Vec3> {
    let &i = rig.skel.by_name.get(name)?;
    globals.get(*rig.nodes.get(i)?).ok().map(|g| g.translation())
}

/// The two nodes that say where a body lies and which way: the pelvis and the head. A
/// skeleton that lacks one, as a robot's may, has the end of a limb for it: the bone without
/// a bone below it that stands farthest from the other in the bind pose [design, #10474: such
/// a creature got up without its clip].
pub(crate) fn lie_nodes(skel: &PreparedSkeleton) -> Option<(usize, usize)> {
    let named = |n: &str| skel.by_name.get(n).copied();
    let (pelvis, head) = (named("Bip01 Pelvis"), named("Bip01 Head"));
    if let (Some(p), Some(h)) = (pelvis, head) {
        return Some((p, h));
    }
    let mut bones: Vec<usize> = skel.by_name.iter().filter(|(n, _)| n.starts_with("Bip01 ")).map(|(_, &i)| i).collect();
    bones.sort_unstable();
    let ends: Vec<usize> = bones.iter().copied().filter(|&i| !bones.iter().any(|&b| skel.parents.get(b).copied().flatten() == Some(i))).collect();
    let far = |a: usize, b: usize| skel.bind_world.get(a).zip(skel.bind_world.get(b)).map_or(0.0, |(a, b)| a.translation.distance(b.translation));
    let one = |known: Option<usize>| known.map_or_else(|| ends.clone(), |k| vec![k]);
    let pairs = one(pelvis).into_iter().flat_map(|p| one(head).into_iter().map(move |h| (p, h)));
    pairs.filter(|&(p, h)| far(p, h) > 1.0).max_by(|a, b| far(a.0, a.1).total_cmp(&far(b.0, b.1)))
}

/// The pelvis and the head, or what stands for them ([`lie_nodes`]) (world space).
pub(crate) fn pelvis_head(rig: &ActorRig, globals: &Query<&GlobalTransform>) -> Option<(Vec3, Vec3)> {
    let (p, h) = lie_nodes(&rig.skel)?;
    let at = |i: usize| globals.get(*rig.nodes.get(i)?).ok().map(|g| g.translation());
    Some((at(p)?, at(h)?))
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

/// A second fall takes the bones back even if this get-up needed no roll.
fn restart_fall(ko: &KnockedOut, guest: bool) -> bool {
    guest && !matches!(ko.phase, Phase::Down)
}

/// Only a guest's NPC can have its sides frozen by follow_falls. The host and solo
/// games, and players, still use the sides seen on the bones.
pub(crate) fn getup_sides(game: &fnv_game::Game, id: fnv_sim::FormId, face: Option<bool>, left: Option<bool>) -> (Option<bool>, Option<bool>) {
    if game.coop_guest && !nvf_play::coop_downed::is_player_actor(id.0, game.coop_actors.contains_key(&id)) {
        if let Some(k) = game.knockout(id) {
            return (k.facing_up.or(face), k.left_up.or(left));
        }
    }
    (face, left)
}

/// [design] Ease the initial pelvis correction away before the feet move. Use one
/// fixed arc even when the turn is close to half a revolution.
fn rolling(offset: Quat, elapsed: f32, length: f32) -> Quat {
    let u = (elapsed / (length * GAP_FROM).clamp(0.001, 0.3)).clamp(0.0, 1.0);
    offset.slerp(Quat::IDENTITY, u * u * (3.0 - 2.0 * u))
}

fn roll_start(clip: &BoundClip, pelvis: usize, elapsed: f32) -> bool {
    // Resampling can only undo our correction on a bone this clip drives.
    elapsed < (clip.clip.length() * GAP_FROM).min(0.3) && clip.tracks.iter().any(|(i, ..)| *i == pelvis)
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
    mut drawn_up: Local<std::collections::HashMap<u32, (f32, f32)>>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let now = time.elapsed_secs();
    let guest = rt.game.coop_guest;
    let mut up_now = std::collections::HashMap::new();
    for (e, r, rig, lo, mut t, gt, ko, dying, corpse, dressed) in &mut actors {
        let id = fnv_sim::FormId(r.0);
        // Lying knocked out; a knockout already getting up waits for its clip here.
        let down = rt.game.knockout(id).is_some_and(|k| k.lying());
        let again = down && !rt.game.is_dead(id) && ko.as_ref().is_some_and(|k| restart_fall(k, guest));
        let (ko, dying) = if again { (None, false) } else { (ko, dying) };
        // A co-op guest's: how long it has been drawn here before it went down.
        let drawn = crate::deaths::drawn_alive(drawn_up.get(&r.0).copied(), down && ko.is_none(), now).filter(|_| guest);
        if let Some(d) = drawn {
            up_now.insert(r.0, d);
        }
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
                // The visual may be gone when it rises (ragdoll::pose).
                ragdolls.knocked.insert(r.0);
                // Not falling, it lies without its ragdoll already (`ragdoll::unbuilt`).
                c.laid_out = !falls;
                // One that lay before this player came is laid where the host's lies there and
                // then, as the dead are (`coop::lies`, `coop::replication::corpses_in`).
                c.fell_here = crate::deaths::death_seen(drawn);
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
                    c.fell_here = true;
                    ec.insert(c);
                }
            }
            continue;
        }
        match ko.phase {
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
                    commands.entity(e).remove::<Corpse>();
                }
                // However it lay: its next fall does not start in this pose.
                ragdolls.rest.remove(&r.0);
                ragdolls.falling.remove(&r.0);
                ragdolls.from_host.remove(&r.0);
                let (face, left) = getup_sides(&rt.game, id, ko.face_up, ko.left_up);
                let clip = lo.and_then(|lo| lo.set.getup.pick(face, left)).cloned();
                shows.got_up += 1;
                match (clip, lying) {
                    // Its root stays until the clip is on the bones: they still lie.
                    (Some(crate::get_ups::GetUp { bound: clip, path }), Some(lay)) => {
                        let length = clip.clip.length();
                        let side = match left {
                            Some(true) => "left side up",
                            Some(false) => "right side up",
                            None => "neither side up",
                        };
                        info!("knockout: {:08X} gets up face {} ({:.1} s clip): {side}, plays {path}", r.0, if face == Some(false) { "down" } else { "up" }, length);
                        shows.clips += 1;
                        commands.entity(e).insert(Dying { clip: Some(clip.clone()), t: 0.0 });
                        // Roll only if the host's choice changes the clip on this skeleton.
                        let local = lo.and_then(|lo| lo.set.getup.pick(ko.face_up, ko.left_up));
                        let turn_over = local.is_some_and(|c| !Arc::ptr_eq(&c.bound, &clip));
                        ko.phase = Phase::Align { lay, clip, until: now + length, turn_over };
                    }
                    (clip, _) => {
                        *t = ko.stood;
                        // The two are told apart in the log (#10474).
                        let why = if clip.is_some() { "no bones to lay its get-up clip over" } else { "no get-up clip" };
                        info!("knockout: {:08X} stands up ({why})", r.0);
                        rt.game.finish_getting_up(id);
                        commands.entity(e).remove::<(Dying, KnockedOut)>();
                    }
                }
            }
            // [`lay_over`] does it once the clip is on the bones. A body the clips do not
            // reach stands up where it stood.
            Phase::Align { until, .. } => {
                if now >= until {
                    *t = ko.stood;
                    rt.game.finish_getting_up(id);
                    commands.entity(e).remove::<(Dying, KnockedOut)>();
                }
            }
            Phase::Rising { until, at, .. } => {
                if now >= until {
                    // How far anything moved it along the ground during the clip (0: it
                    // stayed put); its transform is in game space (z up).
                    let moved = (t.translation - at).truncate().length();
                    info!("knockout: {:08X} is up: it may move again (moved {:.1} units while getting up)", r.0, moved);
                    rt.game.finish_getting_up(id);
                    commands.entity(e).remove::<(Dying, KnockedOut)>();
                }
            }
        }
    }
    *drawn_up = up_now;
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
    mut rising: Query<(Entity, &RefVisual, &ActorRig, &mut BlendPlayer, &mut KnockedOut)>,
    mut transforms: Query<&mut Transform>,
    globals: Query<&GlobalTransform>,
    parents: Query<&ChildOf>,
) {
    for (e, r, rig, mut player, mut ko) in &mut rising {
        if let Phase::Rising { roll: Some((bone, offset)), until, length, .. } = ko.phase {
            let elapsed = time.elapsed_secs() - (until - length);
            if elapsed < (length * GAP_FROM).min(0.3) {
                if let Ok(mut t) = transforms.get_mut(bone) {
                    player.forget_pose(); // Sample a clean pose even on a paused frame.
                    t.rotation = rolling(offset, elapsed, length) * t.rotation;
                }
            }
            continue;
        }
        let Phase::Align { lay, clip, turn_over, .. } = &ko.phase else { continue };
        let Some(layer) = player.layers[0].as_ref().filter(|l| Arc::ptr_eq(&l.clip, clip)) else { continue };
        let (lay, length) = (*lay, clip.clip.length());
        // drive_one already advanced the first pose, even on a very long frame.
        let elapsed = if *turn_over { layer.phase * length } else { 0.0 };
        let world = parents.get(e).ok().and_then(|c| globals.get(c.parent()).ok()).map_or(Affine3A::IDENTITY, |g| g.affine());
        let at = |i: usize| under(*rig.nodes.get(i)?, e, &transforms, &parents).map(|a| Vec3::from(a.translation));
        let laid = lie_nodes(&rig.skel).and_then(|(p, h)| at(p).zip(at(h))).and_then(|pose| laid_over(ko.stood, world, pose, lay));
        let mut t = ko.stood;
        let mut lift = 0.0;
        if let Some((there, angle, moved)) = laid {
            t = there;
            let id = fnv_sim::FormId(r.0);
            info!("knockout: {:08X} laid over its ragdoll: turned {:.0}°, moved {:.0} units", r.0, angle.to_degrees(), moved);
            // The body may lie higher or lower than where it stood when it fell: pushed
            // or thrown along a slope, or fallen to another level (#5331: Calvert
            // Mansion's last wave is knocked out above the hole in the ceiling for 3
            // seconds, to drop into the room; they stood up again in the ceiling). It
            // gets up on the ground under where it lies, and comes to stand on the ground
            // under its feet ([`get_up_ground`]). Its ragdoll has left the physics world
            // by now, so the rays meet the floor.
            let lying = nvf_play::space::to_game(lay.0);
            let stood = t.translation.z;
            let ground = phys.as_deref_mut().and_then(|p| get_up_ground(lying, [t.translation.x, t.translation.y], |at, down| p.standing_ground(at, down)));
            let mut feet = t.translation.to_array();
            let mut elsewhere = false;
            match ground {
                Some((under, stands)) => {
                    elsewhere = got_up_elsewhere(under.drawn, stood);
                    if elsewhere {
                        info!("knockout: {:08X} fell {:.0} units while it lay: it gets up at z {:.0}, not {:.0}", r.0, stood - under.drawn, under.drawn, stood);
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
                // On another level the way it was on is gone: it takes up its
                // package afresh from where it stands (#7421).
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
        // Globals still show the last ragdoll. Express its pelvis rotation under
        // the newly aligned parent, leaving the clip's pelvis position alone.
        let roll = turn_over.then(|| {
            let index = *rig.skel.by_name.get("Bip01 Pelvis")?;
            if !roll_start(clip, index, elapsed) {
                return None;
            }
            let bone = *rig.nodes.get(index)?;
            let parent = parents.get(bone).ok()?.parent();
            let base = world * t.compute_affine() * under(parent, e, &transforms, &parents)?;
            let (_, from, _) = (base.inverse() * globals.get(bone).ok()?.affine()).to_scale_rotation_translation();
            let mut pelvis = transforms.get_mut(bone).ok()?;
            let offset = (from * pelvis.rotation.inverse()).normalize();
            if !offset.is_finite() {
                return None;
            }
            player.forget_pose();
            pelvis.rotation = rolling(offset, elapsed, length) * pelvis.rotation;
            Some((bone, offset))
        }).flatten();
        ko.phase = Phase::Rising { until: time.elapsed_secs() + length - elapsed, at: t.translation, heading: crate::nav::tr_heading(&t), lift, length, roll };
    }
}

/// A body lying this far, or further, from the height it stood at lies on another level,
/// game units [engineering choice: well over what a pose on a slope or a step differs by,
/// under a storey]: the way it was on is gone.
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

/// The ground is followed from under the pelvis to where the actor comes to stand in
/// pieces of at most this length, rising at most as much in each, game units [design:
/// a slope of 45 degrees and a stair, and not the seat of a chair, which one look
/// from high enough for the slope would take for the ground].
const GROUND_PIECE: f32 = 12.0;

/// Whether a body whose ground lies at `ground` lies on another level than the one it
/// stood on at `stood` ([`GOT_UP_ELSEWHERE`]).
pub(crate) fn got_up_elsewhere(ground: f32, stood: f32) -> bool {
    (ground - stood).abs() >= GOT_UP_ELSEWHERE
}

/// The ground under a body whose pelvis lies at `pelvis` (game space), and the ground at
/// `feet`, where the actor stands once it is up. `ground` finds the ground under a place
/// within a distance. From the pelvis to the feet the ground is followed piece by piece
/// ([`GROUND_PIECE`]): off the edge of a table it goes down to the floor; at a wall, or at
/// a drop as deep as another level, it is not followed further and the feet come to the
/// last ground there was. `None` with no ground under the pelvis.
fn get_up_ground(pelvis: [f32; 3], feet: [f32; 2], mut ground: impl FnMut([f32; 3], f32) -> Option<StandingGround>) -> Option<(StandingGround, StandingGround)> {
    let under = ground([pelvis[0], pelvis[1], pelvis[2] + GROUND_LOOK_UP], GROUND_LOOK_UP + GROUND_LOOK_DOWN)?;
    let from = Vec2::new(pelvis[0], pelvis[1]);
    let way = Vec2::from_array(feet) - from;
    let pieces = (way.length() / GROUND_PIECE).ceil() as usize;
    let mut stands = under;
    for i in 1..=pieces {
        let at = from + way * (i as f32 / pieces as f32);
        match ground([at.x, at.y, stands.bare + GROUND_PIECE], GROUND_PIECE + GOT_UP_ELSEWHERE) {
            Some(next) => stands = next,
            None => break,
        }
    }
    Some((under, stands))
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
    fn only_another_level_is_elsewhere() {
        assert!(!got_up_elsewhere(100.0, 100.0));
        assert!(!got_up_elsewhere(80.0, 100.0));
        assert!(!got_up_elsewhere(130.0, 100.0));
        assert!(got_up_elsewhere(-150.0, 100.0));
        assert!(got_up_elsewhere(160.0, 100.0));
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
        get_up_ground([0.0, 0.0, lies + 9.0], [60.0, 0.0], look(at)).map(|(under, stands)| (under.drawn, stands.drawn))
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
        let length = 2.4;
        let ko = |phase| KnockedOut { stood: Transform::IDENTITY, face_up: None, left_up: None, phase };
        let rising = ko(Phase::Rising { until: 10.0 + length, at: Vec3::ZERO, heading: 0.0, lift: 20.0, length, roll: None });
        assert_eq!((rising.lift(10.0), rising.lift(10.0 + length), rising.lift(11.0 + length)), (20.0, 0.0, 0.0));
        let steps: Vec<f32> = (0..=60).map(|i| rising.lift(10.0 + length * i as f32 / 60.0)).collect();
        assert!(steps.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 0.6), "{steps:?}");
        assert_eq!(ko(Phase::Down).lift(10.0), 0.0);
    }

    /// A co-op guest's copy keeps the place it was laid at while it still lies in the clip,
    /// and is at the host's when the clip ends, with no jump on the way.
    #[test]
    fn the_way_to_the_hosts_place_is_gone_when_the_clip_ends() {
        let length = 2.0;
        let ko = KnockedOut { stood: Transform::IDENTITY, face_up: None, left_up: None, phase: Phase::Rising { until: 10.0 + length, at: Vec3::new(1.0, 2.0, 3.0), heading: 0.5, lift: 0.0, length, roll: None } };
        let left = |t: f32| ko.rising(10.0 + t).map(|(at, heading, left)| {
            assert_eq!((at, heading), ([1.0, 2.0, 3.0], 0.5));
            left
        });
        assert_eq!((left(0.0), left(0.78), left(2.0), left(5.0)), (Some(1.0), Some(1.0), Some(0.0), Some(0.0)));
        let steps: Vec<f32> = (0..=120).map(|i| left(i as f32 / 60.0).unwrap()).collect();
        assert!(steps.windows(2).all(|w| w[0] >= w[1] && w[0] - w[1] < 0.03), "{steps:?}");
        let down = KnockedOut { stood: Transform::IDENTITY, face_up: None, left_up: None, phase: Phase::Down };
        assert!(down.lies() && down.rising(10.0).is_none() && !ko.lies());
        assert_eq!(gap_left(1.0, 0.0), 0.0, "no clip");
    }
}

#[cfg(test)]
mod lay_over_tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use nvf_assets::anim_play::Layer;
    use std::collections::HashMap;

    /// The world root: game space, z up, in Bevy's.
    fn world_root() -> Transform {
        Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2))
    }

    /// Thrown 200 units off and swung round since it stood: its pelvis is put back over the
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
        let ko = KnockedOut { stood: Transform::from_xyz(100.0, 40.0, 30.0), face_up: None, left_up: None, phase: Phase::Align { lay, clip: clip.clone(), until: 1.0, turn_over: false } };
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

    /// Without a pelvis or a head, the ends of its limbs that lie farthest apart (#10474).
    #[test]
    fn a_skeleton_without_a_head_lies_along_its_limbs() {
        let skel = |names: &[(&str, Option<usize>, Vec3)]| PreparedSkeleton {
            names: names.iter().map(|n| Some(n.0.to_string())).collect(),
            parents: names.iter().map(|n| n.1).collect(),
            bind_world: names.iter().map(|n| Affine3A::from_translation(n.2)).collect(),
            by_name: names.iter().enumerate().map(|(i, n)| (n.0.to_string(), i)).collect(),
            ..Default::default()
        };
        let z = |z: f32| Vec3::Z * z;
        let limbs = [("Scene Root", None, z(0.0)), ("Bip01 Pelvis", Some(0), z(40.0)), ("Bip01 Spine", Some(1), z(60.0)), ("Bip01 L Hand", Some(2), z(90.0)), ("Bip01 L Foot", Some(1), z(5.0)), ("Weapon", Some(3), z(900.0))];
        assert_eq!(lie_nodes(&skel(&limbs)), Some((1, 3)), "from the pelvis to the hand");
        let mut whole = limbs;
        whole[2].0 = "Bip01 Head";
        assert_eq!(lie_nodes(&skel(&whole)), Some((1, 2)), "the pelvis and the head when it has both");
        let mut robot = limbs;
        robot[1].0 = "Bip01 Wheel";
        let (a, b) = lie_nodes(&skel(&robot)).unwrap();
        assert_eq!((a.min(b), a.max(b)), (3, 4), "the two ends farthest apart");
        assert_eq!(lie_nodes(&skel(&limbs[..1])), None);
    }

    #[test]
    fn another_knockdown_interrupts_a_guests_getup_with_or_without_a_roll() {
        let mut ko = KnockedOut { stood: Transform::IDENTITY, face_up: None, left_up: None, phase: Phase::Down };
        assert!(!restart_fall(&ko, true));
        ko.phase = Phase::Align { lay: (Vec3::ZERO, Vec3::X), clip: crate::ragdoll::tests::clip(), until: 2.0, turn_over: true };
        assert!(restart_fall(&ko, true));
        ko.phase = Phase::Rising { until: 2.0, at: Vec3::ZERO, heading: 0.0, lift: 0.0, length: 2.0, roll: Some((Entity::PLACEHOLDER, Quat::IDENTITY)) };
        assert!(restart_fall(&ko, true));
        assert!(!restart_fall(&ko, false));
        ko.phase = Phase::Rising { until: 2.0, at: Vec3::ZERO, heading: 0.0, lift: 0.0, length: 2.0, roll: None };
        assert!(restart_fall(&ko, true));
        assert!(!restart_fall(&ko, false));
    }

    #[test]
    fn a_turn_over_starts_as_drawn_and_ends_before_the_move() {
        let offset = Quat::from_rotation_y(3.1);
        assert!(rolling(offset, 0.0, 2.0).angle_between(offset) < 0.001);
        assert!((rolling(offset, 0.15, 2.0).angle_between(Quat::IDENTITY) - 1.55).abs() < 0.001);
        assert!(rolling(offset, 0.3, 2.0).angle_between(Quat::IDENTITY) < 0.001);
        assert!(rolling(offset, 0.1, 0.25).angle_between(Quat::IDENTITY) < 0.001);
    }

    #[test]
    fn a_roll_needs_a_driven_pelvis_and_time_left_in_the_clip() {
        use fnv_nif::anim::{Channel, TransformTrack};
        let mut clip = crate::ragdoll::tests::clip();
        assert!(!roll_start(&clip, 1, 0.0));
        let track = TransformTrack { translation: Channel::Static(None), rotation: Channel::Static(None), euler: None, scale: Channel::Static(None), per_cycle: None };
        Arc::get_mut(&mut clip).unwrap().tracks.push((1, Arc::new(track), 30));
        assert!(roll_start(&clip, 1, 0.0));
        assert!(!roll_start(&clip, 2, 0.0));
        assert!(!roll_start(&clip, 1, 0.4));
        Arc::get_mut(&mut Arc::get_mut(&mut clip).unwrap().clip).unwrap().stop = 0.5;
        assert!(!roll_start(&clip, 1, 0.25));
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
