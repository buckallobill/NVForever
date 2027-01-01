//! Hits and deaths of placed actors on screen (docs/design/combat.md §5.6–5.7, step C5):
//! `nvf_play::combat` reports each hit ([`ActorHit`]); a living actor plays the hit
//! reaction for where it was hit (step C8) once over its other clips, when the hit
//! cripples a body part, or lands on a crippled one (or anywhere while its torso is
//! crippled, docs/spec-notes/crippled-limbs.md §3) and the actor's last reaction ended
//! long enough ago (`fnv_combat::damage::staggers`) [design: the owner's rule]. A hit
//! that forces the reaction ([`ForcedHitReaction`]: Khan Trick, perk-entry-points.md
//! §11.4) plays it whatever it crippled and however recent the last one was.
//!
//! A dead actor whose skeleton has a ragdoll becomes a [`crate::ragdoll::Corpse`]: killed
//! in sight on loaded ground, its pose stops where it is and the ragdoll drops it
//! (`ragdoll.rs`, docs/spec-notes/ragdoll.md §4). Until its ragdoll is in the world (the
//! ground under it is not loaded, or it was dead when drawn), and for skeletons without a
//! ragdoll, the earlier presentation holds: the death pose (played once, or straight at
//! its end for an actor that is dead when it is drawn); without a death pose the pose
//! freezes and the body is laid on its back about its feet [design]. A corpse whose
//! ragdoll then fails to build is shown the same way (`ragdoll::unbuilt`, #2347).
//!
//! A corpse laid out by a new game (`Game::starts_dead`) whose reference stores the pose
//! its designer left it in (`XRGD`, `authored_pose.rs`) is put in that pose at rest
//! instead of falling (docs/spec-notes/dead-on-spawn.md §5); on a skeleton the poses'
//! reading was not checked on (creatures) it starts in that pose awake and settles (#3408).
//!
//! A code mod that plays deaths on its physical rig (`set-death-hold`) has a killed actor
//! held ([`DeathHeld`]) that many seconds before the corpse: the rig stays the mod's, the
//! actor sent to it unsuspended (`codemod_p4a`), and the corpse's ragdoll then starts
//! from the bones as the rig left them, moving as they moved [design, code-mods-0.4 §6.5].
//! None in VATS or a kill camera (theirs is the engine's death), for a body a hit
//! dismembers, or a body a script throws; one dismembered or filmed while held is let go
//! at once.

use crate::limbs::ActorRig;
use crate::world::WorldData;
use crate::locomotion::{Dying, Flinch, Locomotion};
use crate::ragdoll::Ragdolls;
use bevy::prelude::*;
use nvf_assets::data::GameData;
use nvf_play::combat::{is_dead, ActorHit, Combat, ForcedHitReaction};
use nvf_play::phys::PhysState;
use nvf_play::script::ScriptState;
use nvf_play::RefVisual;

pub struct DeathsPlugin;

impl Plugin for DeathsPlugin {
    fn build(&self, app: &mut App) {
        // [design, #2531] Consume test kills this frame so PostUpdate can start their
        // ragdolls before the next Physics volume sync and Activation dismemberment.
        // Before the actors are posed: one killed without a hit (KillActor, the console) is
        // put at the end of its death pose, and `ragdoll::start` reads the bones there at
        // the frame's end. Unposed, its ragdoll started standing, and stayed up (#10151).
        app.add_message::<HitReacted>();
        app.add_systems(
            Update,
            (
                show_hits_and_deaths.after(nvf_play::PlaySet::Activation).after(nvf_play::knockouts::TestHitSet).before(crate::residents::drive),
                // Those the residents just drew dead lie from their first frame, not
                // standing for it (#10151).
                show_drawn_dead.after(show_hits_and_deaths).after(crate::residents::drive),
            )
                .before(crate::locomotion::walk_test)
                .before(crate::locomotion::drive),
        );
    }
}

/// Seconds that count as "the end" of any death pose (it is clamped to the clip).
pub(crate) const END: f32 = 1.0e6;

/// The death pose of an actor shown dead without a ragdoll, if its clips have one; it
/// varies by reference [design].
pub(crate) fn death_clip(lo: Option<&Locomotion>, form_id: u32) -> Option<std::sync::Arc<nvf_assets::anim_play::BoundClip>> {
    lo.filter(|lo| !lo.set.death.is_empty()).map(|lo| lo.set.death[(form_id as usize) % lo.set.death.len()].clone())
}

/// A hit reaction began on an actor: the stagger of a crippling hit, a forced one, or the
/// torso's when a power attack broke its guard. A co-op host tells its guests, whose copies of
/// the actor play it too (`coop/acts.rs`).
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct HitReacted {
    pub form_id: u32,
    /// The reaction's hit location (`GetHitLocation`'s numbering).
    pub location: i32,
}

/// An actor shown dead without a ragdoll or a death pose: its body is laid on its back
/// about its feet [design].
pub(crate) fn lay_on_back(t: &mut Transform) {
    t.rotate_local_x(-std::f32::consts::FRAC_PI_2);
}

/// A killed actor whose code mod plays its death on its rig (`set-death-hold`): its
/// corpse waits until `until` (`Time::elapsed_secs`).
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct DeathHeld {
    until: f32,
}

/// Why a held death ends now, if it does: dismembered, filmed by VATS or a kill camera,
/// let go by its mod (its rig gone, or its hold set to 0), or its time is up.
fn hold_ends(until: f32, now: f32, cut: bool, filmed: bool, still_held: bool) -> Option<&'static str> {
    if cut {
        Some("dismembered")
    } else if filmed {
        Some("a kill camera or VATS films it")
    } else if !still_held {
        Some("its mod let it go")
    } else if now >= until {
        Some("its hold ended")
    } else {
        None
    }
}

/// The mean velocity of a rig's bodies (game units a second): what the corpse's ragdoll
/// starts with when it takes a held death over, so the fall goes on.
fn rig_velocity(phys: &PhysState, id: u32) -> Option<[f32; 3]> {
    let nodes = phys.world.ragdoll_nodes(id)?;
    let v: Vec<[f32; 3]> = nodes.iter().flatten().map(|b| b.linvel).collect();
    (!v.is_empty()).then(|| {
        let n = v.len() as f32;
        [0, 1, 2].map(|i| v.iter().map(|b| b[i]).sum::<f32>() / n)
    })
}

/// How long an actor must have been drawn alive on a co-op guest for its death to count as
/// seen, seconds: one just come into view may be dead in the host's world, its state still on
/// the way, and dies here as that arrives, before this player's eyes too [design].
const SEEN_ALIVE: f32 = 1.0;

/// Since when an actor has been drawn alive, and until when, as of this frame (seconds): a dead
/// one keeps what it had until its body falls (a code mod may play its death first).
pub(crate) fn drawn_alive(before: Option<(f32, f32)>, dead: bool, now: f32) -> Option<(f32, f32)> {
    if dead { before } else { Some((before.map_or(now, |(since, _)| since), now)) }
}

/// Whether it was drawn alive long enough ([`SEEN_ALIVE`]) for its death to count as seen.
pub(crate) fn death_seen(alive: Option<(f32, f32)>) -> bool {
    alive.is_some_and(|(since, until)| until - since >= SEEN_ALIVE)
}

/// What [`show_hits_and_deaths`] reads of an actor that is not yet shown dead.
type Living = (
    Entity,
    &'static RefVisual,
    &'static ActorRig,
    Option<&'static Locomotion>,
    Option<&'static Flinch>,
    &'static mut Transform,
    &'static GlobalTransform,
    Option<&'static crate::outfits::Dressed>,
    Option<&'static DeathHeld>,
    Option<&'static crate::idles::ActorIdle>,
);

#[allow(clippy::too_many_arguments)]
fn show_hits_and_deaths(
    time: Res<Time>,
    combat: Option<Res<Combat>>,
    mut commands: Commands,
    (mut hits, mut forced, mut reacted): (MessageReader<ActorHit>, MessageReader<ForcedHitReaction>, MessageWriter<HitReacted>),
    mut script: Option<ResMut<ScriptState>>,
    data: Option<Res<GameData>>,
    phys: Option<Res<PhysState>>,
    mut ragdolls: ResMut<Ragdolls>,
    mut actors: Query<Living, Without<Dying>>,
    world: Option<Res<WorldData>>,
    actor_world: Option<Res<crate::actors::ActorWorld>>,
    mut motion: Option<ResMut<nvf_codemods::codemod_p4a::MotionFrame>>,
    (vats, kill_cam, mut dismembered): (Option<Res<nvf_play::vats_mode::VatsMode>>, Option<Res<nvf_play_photo::kill_cam::KillCam>>, MessageReader<nvf_play::dismember::Dismembered>),
    mut alive: Local<std::collections::HashMap<u32, (f32, f32)>>,
) {
    // Actors whose code mod's rig reacts to hits in place of the engine (`codemod_rig.rs`),
    // and those whose mod plays their deaths on it, for how long.
    let own_reactions = motion.as_deref().map(|m| m.own_reactions.clone()).unwrap_or_default();
    let mod_reacts = |id: u32| own_reactions.contains(&id);
    let holds = motion.as_deref().map(|m| m.death_holds.clone()).unwrap_or_default();
    let filmed = vats.as_deref().is_some_and(|v| v.active()) || kill_cam.as_deref().is_some_and(|k| k.active());
    let cut: std::collections::HashSet<u32> = dismembered.read().map(|d| d.form_id).collect();
    let mut held_now: std::collections::HashSet<u32> = std::collections::HashSet::new();
    let fresh: Vec<ActorHit> = hits.read().copied().collect();
    let forcing: Vec<ForcedHitReaction> = forced.read().copied().collect();
    let now = time.elapsed_secs();
    let guest = script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.coop_guest);
    let mut alive_now: std::collections::HashMap<u32, (f32, f32)> = std::collections::HashMap::new();
    let tuning = combat.map(|c| c.tuning.clone()).unwrap_or_default();
    for (e, r, rig, lo, flinch, mut t, gt, dressed, held, idle) in &mut actors {
        let dead = is_dead(script.as_deref(), r.0);
        // A co-op guest's: how long it has been drawn alive here.
        let drawn = drawn_alive(alive.get(&r.0).copied(), dead, now).filter(|_| guest);
        if let Some(d) = drawn {
            alive_now.insert(r.0, d);
        }
        if dead {
            // Held: the mod's until the hold ends, then a corpse falling as the rig moved.
            let mut released = None;
            if let Some(h) = held {
                match hold_ends(h.until, now, cut.contains(&r.0), filmed, holds.contains_key(&r.0)) {
                    None => {
                        held_now.insert(r.0);
                        continue;
                    }
                    Some(why) => {
                        info!("death hold: {:08X}: the corpse's ragdoll takes it ({why})", r.0);
                        commands.entity(e).remove::<DeathHeld>();
                        released = Some(phys.as_deref().and_then(|p| rig_velocity(p, r.0)).unwrap_or_default());
                    }
                }
            }
            let templates = crate::ragdoll::worn_templates(actor_world.as_deref(), dressed.map_or(&[][..], |d| &d.worn));
            let corpse = data.as_deref().and_then(|d| ragdolls.corpse(d, rig, &templates));
            if lo.is_none() && corpse.is_none() {
                continue;
            }
            // Killed by any of this frame's hits on it: a blast kill sends more than one (the
            // round's impact and its blast, or several blasts), and those after the killing
            // hit landed on the corpse (`died` false) (#2218).
            let died_now = released.is_some() || died_this_frame(&fresh, r.0);
            // Pushed and killed by the same script (`PushActorAway` then `KillActor`: the
            // Legion sniper and the Ranger on Hoover Dam's tower): it was never shown
            // knocked down, so `knockouts.rs` did not take the push's shove. The body
            // falls as a ragdoll thrown with it, though no hit killed it (#2749).
            let shove = script.as_deref_mut().and_then(|s| s.rt.as_mut()).and_then(|rt| rt.game.take_shove(fnv_sim::FormId(r.0)));
            // Killed by a script (no hit) as it plays its death package's end idle out, or
            // lies in that idle's last pose: the ragdoll takes that pose, not the death pose
            // or the back, which would stand a lying body up first (Dad at Project Purity,
            // #9506).
            let posed = idle.is_some_and(|i| i.plays_out());
            // Killed in sight on loaded ground: the ragdoll takes the pose as it is.
            let falls = falls_from_its_pose(died_now, shove.is_some(), posed) && corpse.is_some() && phys.as_deref().is_some_and(|p| p.ready_at(nvf_play::space::to_game(gt.translation())));
            // Killed with its mod playing deaths on its rig: held, its corpse waiting.
            if let Some(&secs) = holds.get(&r.0).filter(|_| falls && released.is_none() && shove.is_none() && !filmed && !cut.contains(&r.0)) {
                info!("death hold: {:08X}: killed, its code mod's rig plays the death for {secs:.1} s", r.0);
                commands.entity(e).insert(DeathHeld { until: now + secs });
                held_now.insert(r.0);
                continue;
            }
            let mut corpse = corpse;
            if let (Some(v), Some(c)) = (released, corpse.as_mut().filter(|_| falls)) {
                c.velocity = v;
            }
            if let Some(v) = shove {
                if let Some(c) = corpse.as_mut().filter(|_| falls) {
                    c.velocity = v;
                }
                info!("knockout: {:08X} thrown at ({:.0}, {:.0}, {:.0}) units/s as it dies{}", r.0, v[0], v[1], v[2], if falls { "" } else { " (no ragdoll here: the shove is lost)" });
            }
            let (clip, lies) = if falls { (None, false) } else { laid(&mut ragdolls, script.as_deref(), world.as_deref(), corpse.as_ref(), rig, lo, &mut t, gt, died_now) };
            // Thrown by a script from the pose its designer left it in.
            if let (true, false, Some(c), Some(w)) = (falls, died_now, corpse.as_ref(), world.as_deref()) {
                authored(&mut ragdolls, script.as_deref(), w, c, rig, gt);
            }
            // Killed where its ragdoll cannot start (no physics under it yet, #9144).
            if died_now && !falls && corpse.is_some() {
                info!("death: {:08X} killed where physics is not loaded: {} until its ragdoll can start", r.0, if clip.is_some() { "its death pose" } else { "laid on its back" });
            }
            let start = if died_now || (falls && (shove.is_some() || posed)) { 0.0 } else { END };
            let mut ec = commands.entity(e);
            ec.insert(Dying { clip, t: start });
            ec.remove::<Flinch>();
            if let Some(mut c) = corpse {
                // Not falling, it is shown dead without its ragdoll already: a build that
                // fails later leaves it so (`ragdoll::unbuilt`).
                c.laid_out = !falls;
                // It died before this player's eyes: a co-op guest does not move it to the
                // host's place there and then (`coop::replication::corpses_in`). That it falls
                // is not enough: so does one just come into view and dead on the host.
                c.fell_here = death_seen(drawn);
                if lies {
                    c.lies_as_it_lay();
                }
                ec.insert(c);
            }
        } else if let Some(lo) = lo.filter(|_| !mod_reacts(r.0)) {
            // Of this frame's hits (a shotgun's pellets), the crippling one comes first.
            let mine = || fresh.iter().rev().filter(|h| h.form_id == r.0);
            let since = flinch.map(|f| now - f.at - f.clip.clip.length());
            // A forced reaction (Khan Trick) plays for where it was hit, at once.
            if let Some(f) = forcing.iter().rev().find(|f| f.form_id == r.0) {
                if let Some(c) = lo.set.flinch_for(f.location) {
                    info!("hit reaction: {:08X} staggers for {:.1} s (location {}, forced: {})", r.0, c.clip.length(), f.location, f.by);
                    commands.entity(e).insert(Flinch { clip: c, at: now, forced: true });
                    reacted.write(HitReacted { form_id: r.0, location: f.location });
                }
                continue;
            }
            // A power attack that broke its block staggers it whatever was hit, with the
            // torso's reaction (combat-rules.md §12) [design].
            if mine().any(|h| h.guard_broken) {
                if let Some(c) = lo.set.flinch_for(0) {
                    info!("hit reaction: {:08X} staggers for {:.1} s (its block broken by a power attack)", r.0, c.clip.length());
                    commands.entity(e).insert(Flinch { clip: c, at: now, forced: false });
                    reacted.write(HitReacted { form_id: r.0, location: 0 });
                }
                continue;
            }
            let Some(h) = mine().find(|h| h.crippled).or_else(|| mine().find(|h| h.part_crippled)).or_else(|| mine().find(|h| h.torso_crippled)) else { continue };
            if !fnv_combat::damage::staggers(&tuning, h.crippled, h.part_crippled, h.torso_crippled, since) {
                continue;
            }
            if let Some(c) = lo.set.flinch_for(h.location) {
                let why = if h.crippled {
                    "crippled now"
                } else if h.part_crippled {
                    "crippled part hit"
                } else {
                    "torso crippled"
                };
                info!("hit reaction: {:08X} staggers for {:.1} s (location {}, {why})", r.0, c.clip.length(), h.location);
                commands.entity(e).insert(Flinch { clip: c, at: now, forced: false });
                reacted.write(HitReacted { form_id: r.0, location: h.location });
            }
        }
    }
    *alive = alive_now;
    if let Some(m) = motion.as_deref_mut() {
        m.death_held = held_now;
    }
}

/// How an actor shown dead without falling lies: the death pose it is given, if any, and
/// whether it lies in a resting pose of its own instead, put there at once
/// (`ragdoll::lie_still`, #10151) until its ragdoll is put back. With neither it is laid on
/// its back. `gt`: where it stands.
#[allow(clippy::too_many_arguments)]
fn laid(ragdolls: &mut Ragdolls, script: Option<&ScriptState>, world: Option<&WorldData>, corpse: Option<&crate::ragdoll::Corpse>, rig: &ActorRig, lo: Option<&Locomotion>, t: &mut Transform, gt: &GlobalTransform, died_now: bool) -> (Option<std::sync::Arc<nvf_assets::anim_play::BoundClip>>, bool) {
    // Laid out by a new game, with the pose its designer left it in: at rest in it.
    if let (false, Some(c), Some(w)) = (died_now, corpse, world) {
        authored(ragdolls, script, w, c, rig, gt);
    }
    let lies = !died_now && corpse.is_some_and(|c| ragdolls.lies_at(rig.reference, c.body_bones().len()).is_some());
    // The death pose varies by reference [design].
    let clip = death_clip(lo.filter(|_| !lies), rig.reference);
    if clip.is_none() && !lies {
        lay_on_back(t);
    }
    (clip, lies)
}

/// What [`show_drawn_dead`] reads of an actor.
type JustDrawn = (Entity, &'static ActorRig, Option<&'static Locomotion>, &'static mut Transform, &'static GlobalTransform, Option<&'static ChildOf>, Option<&'static crate::outfits::Dressed>);

/// Drawn this frame, not shown dead yet.
type NotShownDead = (Added<ActorRig>, Without<Dying>, Without<DeathHeld>);

/// Show the dead drawn this frame lying: those [`show_hits_and_deaths`], which ran before
/// them, would find in the next. One a hit killed or a script threw this frame is left to
/// it, as are the held.
#[allow(clippy::too_many_arguments)]
fn show_drawn_dead(
    mut commands: Commands,
    script: Option<Res<ScriptState>>,
    mut hits: MessageReader<ActorHit>,
    data: Option<Res<GameData>>,
    mut ragdolls: ResMut<Ragdolls>,
    mut actors: Query<JustDrawn, NotShownDead>,
    globals: Query<&GlobalTransform>,
    world: Option<Res<WorldData>>,
    actor_world: Option<Res<crate::actors::ActorWorld>>,
) {
    let fresh: Vec<ActorHit> = hits.read().copied().collect();
    let thrown = |r: u32| {
        let game = script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game);
        game.and_then(|g| g.extra.get(&fnv_sim::FormId(r))).and_then(|e| e.knocked_out.as_ref()).is_some_and(|k| k.shove.is_some())
    };
    for (e, rig, lo, mut t, gt, parent, dressed) in &mut actors {
        let r = rig.reference;
        if !is_dead(script.as_deref(), r) || died_this_frame(&fresh, r) || thrown(r) {
            continue;
        }
        let templates = crate::ragdoll::worn_templates(actor_world.as_deref(), dressed.map_or(&[][..], |d| &d.worn));
        let corpse = data.as_deref().and_then(|d| ragdolls.corpse(d, rig, &templates));
        if lo.is_none() && corpse.is_none() {
            continue;
        }
        // It has no place in the world of its own yet: its parent's (its cell's, the
        // residents' root) and its transform give it.
        let gt = parent.and_then(|p| globals.get(p.parent()).ok()).map_or(*gt, |p| p.mul_transform(*t));
        let (clip, lies) = laid(&mut ragdolls, script.as_deref(), world.as_deref(), corpse.as_ref(), rig, lo, &mut t, &gt, false);
        let mut ec = commands.entity(e);
        ec.insert(Dying { clip, t: END });
        if let Some(mut c) = corpse {
            c.laid_out = true;
            if lies {
                c.lies_as_it_lay();
            }
            ec.insert(c);
        }
    }
}

/// Whether an actor found dead falls from the pose it is in (its ragdoll and the ground
/// there): a hit killed it this frame, a script threw it as it killed it, or it died in a
/// package's end idle that plays out (`end_idles.rs`, #9506). Any other is shown dead at
/// once: it was dead when drawn, or a script killed it without a hit.
fn falls_from_its_pose(died_now: bool, shoved: bool, in_end_idle: bool) -> bool {
    died_now || shoved || in_end_idle
}

/// Whether one of the frame's hits killed the actor `form_id`.
fn died_this_frame(hits: &[ActorHit], form_id: u32) -> bool {
    hits.iter().any(|h| h.form_id == form_id && h.died)
}

/// Put the pose its reference stores (`XRGD`) where `ragdoll.rs` takes a corpse's resting
/// pose from, for a corpse a new game laid out that has no resting pose yet.
fn authored(ragdolls: &mut Ragdolls, script: Option<&ScriptState>, world: &WorldData, c: &crate::ragdoll::Corpse, rig: &ActorRig, gt: &GlobalTransform) {
    let r = rig.reference;
    if ragdolls.rest.contains_key(&r) {
        return;
    }
    let Some(game) = script.and_then(|s| s.rt.as_ref()).map(|rt| &rt.game) else { return };
    let id = fnv_sim::FormId(r);
    if !game.starts_dead(id) || game.extra.get(&id).is_some_and(|e| e.killer.is_some()) {
        return;
    }
    let Some(p) = game.world.placed.get(id) else { return };
    let Some(d) = world.lo.index.get(&r).and_then(|d| d.last()) else { return };
    let Ok(subs) = world.lo.records[d.plugin as usize][d.ordinal as usize].subrecords() else { return };
    let Some(x) = subs.iter().find(|s| &s.sig == b"XRGD") else { return };
    let bones = crate::authored_pose::parse(&x.data);
    let names: Vec<Option<&str>> = c.data.bodies.iter().map(|b| b.object.node.as_deref()).collect();
    let scale = gt.affine().matrix3.x_axis.length();
    match crate::authored_pose::pose(&names, &rig.skel, &bones, p.pos, p.rot, scale) {
        Ok(pose) => {
            ragdolls.rest.insert(r, pose);
            ragdolls.designed.insert(r);
            ragdolls.authored += 1;
            let fits = || ragdolls.rest.get(&r).is_some_and(|pose| crate::authored_pose::fits_joints(&c.data, pose, scale));
            if !crate::authored_pose::held_as_stored(&p.sig, names.first().copied().flatten(), fits) {
                ragdolls.settle_from_stored.insert(r);
            }
        }
        Err(e) => {
            ragdolls.authored_skipped += 1;
            debug!("ragdoll: actor {r:08X}: its stored pose is not used ({e})");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_death_ends_when_its_time_is_up_or_something_takes_the_body() {
        assert_eq!(hold_ends(2.0, 1.0, false, false, true), None);
        assert_eq!(hold_ends(2.0, 2.0, false, false, true), Some("its hold ended"));
        assert_eq!(hold_ends(2.0, 1.0, false, false, false), Some("its mod let it go"));
        assert_eq!(hold_ends(2.0, 1.0, false, true, true), Some("a kill camera or VATS films it"));
        assert_eq!(hold_ends(2.0, 1.0, true, true, true), Some("dismembered"));
    }

    #[test]
    fn test_kills_reach_death_handling_before_the_next_volume_sync_and_dismemberment() {
        use bevy::ecs::schedule::{NodeId, Schedules};
        use nvf_play::knockouts::{KnockoutsPlugin, TestHitSet};
        use nvf_play::PlaySet;

        let mut app = App::new();
        app.add_plugins((DeathsPlugin, KnockoutsPlugin, nvf_play::hitvol::HitVolumePlugin, crate::ragdoll::RagdollPlugin));
        let mut update = app.world_mut().resource_mut::<Schedules>().remove(Update).unwrap();
        // [design: nvf-play/src/lib.rs::PlayPlugin and combat.rs::CombatPlugin]
        update.configure_sets((PlaySet::Physics, PlaySet::Activation).chain());
        update.add_systems(nvf_play::dismember::resolve.in_set(PlaySet::Activation));
        update.initialize(app.world_mut()).unwrap();
        let systems: Vec<_> = update.systems().unwrap().map(|(key, s)| (key, s.name().to_string())).collect();
        let at = |suffix: &str| systems.iter().position(|(_, n)| n.ends_with(suffix)).unwrap();
        let producer = at("knockouts::test_hits");
        let death = at("deaths::show_hits_and_deaths");
        let sync = systems.iter().position(|(_, n)| n.contains("hitvol::sync_volumes")).unwrap();
        let resolve = at("dismember::resolve");
        assert!(sync < resolve && resolve < producer && producer < death, "{systems:?}");

        // [design, #2531] Require a real dependency, so a coincidental topological
        // order cannot hide the race; also verify the actual producer belongs to it.
        let graph = update.graph();
        let hits = graph.system_sets.get_key(TestHitSet.intern()).unwrap();
        assert!(graph.systems_in_set(TestHitSet.intern()).unwrap().contains(&systems[producer].0));
        assert!(graph.dependency().graph().contains_edge(NodeId::Set(hits), NodeId::System(systems[death].0)));

        // [design: ragdoll.rs::RagdollPlugin] Ragdoll creation runs after this
        // Update's death handling, before the next Update's sync then resolve.
        let mut post = app.world_mut().resource_mut::<Schedules>().remove(PostUpdate).unwrap();
        post.initialize(app.world_mut()).unwrap();
        assert!(post.systems().unwrap().any(|(_, s)| s.name().ends_with("ragdoll::start")));
    }

    /// An NPC that has just come into view and is dead in the host's world is not seen dying,
    /// though its body falls here; how long its body then waits to be drawn does not count.
    #[test]
    fn a_death_is_seen_only_after_a_second_alive_in_view() {
        let after = |alive_until: f32, dead_until: f32| {
            let mut a = None;
            for i in 0..=(dead_until * 10.0) as i32 {
                let now = i as f32 / 10.0;
                a = drawn_alive(a, now > alive_until, now);
            }
            a
        };
        assert!(!death_seen(None), "drawn dead");
        assert!(!death_seen(after(0.3, 0.4)), "just come into view");
        assert!(!death_seen(after(0.3, 5.0)), "its body made later");
        assert!(death_seen(after(1.5, 1.6)));
        assert!(death_seen(after(1.5, 4.0)), "its death played by a code mod first");
    }

    /// A kill's steps run in main's order (#10151): shown dead before the residents, posed
    /// after it, so that the ragdoll starts from the death pose; the dead the residents
    /// just drew have a step of their own between the two.
    #[test]
    fn a_kill_is_shown_before_the_residents_and_before_the_actors_are_posed() {
        use bevy::ecs::schedule::Schedules;
        let mut app = App::new();
        app.add_plugins((DeathsPlugin, crate::ragdoll::RagdollPlugin));
        let mut update = app.world_mut().resource_mut::<Schedules>().remove(Update).unwrap();
        // As main.rs adds them, but in the order that would run them first.
        update.add_systems((crate::locomotion::walk_test, crate::locomotion::drive).chain());
        update.add_systems(crate::residents::drive.after(nvf_play::PlaySet::Scripts));
        update.initialize(app.world_mut()).unwrap();
        let names: Vec<_> = update.systems().unwrap().map(|(_, s)| s.name().to_string()).collect();
        let at = |suffix: &str| names.iter().position(|n| n.ends_with(suffix)).unwrap_or_else(|| panic!("{suffix}: {names:?}"));
        let order = ["deaths::show_hits_and_deaths", "residents::drive", "deaths::show_drawn_dead", "locomotion::walk_test", "locomotion::drive", "ragdoll::lie_still"].map(at);
        assert!(order.is_sorted(), "{order:?} of {names:?}");
    }

    fn hit(form_id: u32, died: bool) -> ActorHit {
        ActorHit { form_id, died, knocked_out: false, location: 0, crippled: false, part_crippled: false, torso_crippled: false, by: None, share: 0.5, guard_broken: false, weapon: None }
    }

    /// A grenade rifle round's impact kills and its blast lands on the corpse in the same
    /// frame: the death is fresh, whichever hit came last (#2218).
    #[test]
    fn a_kill_followed_by_a_hit_on_the_corpse_is_a_fresh_death() {
        let hits = [hit(7, true), hit(7, false), hit(9, false)];
        assert!(died_this_frame(&hits, 7));
        assert!(!died_this_frame(&hits, 9));
        assert!(died_this_frame(&[hit(7, false), hit(7, true)], 7));
        assert!(!died_this_frame(&[], 7));
    }
}
