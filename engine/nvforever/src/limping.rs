//! Actors other than the player limping on a crippled leg (owner's request 2026-10-16):
//! while an actor's Left or Right Mobility Condition (actor values 29 and 30) is at 0 or
//! below, its locomotion plays the clips of its skeleton's `locomotion\hurt\` folder in
//! place of the standing ones (`locomotion::Locomotion::set_limping`), and walks normally
//! again when both legs are healed.
//!
//! - **Which clips**: people use `characters\_male\locomotion\hurt\` (walk and run in four
//!   directions, the idle and the turns); 30 creature folders have their own, mostly the
//!   walk and run forward and the walk back (docs/spec-notes/actors.md §8.11) [observed].
//!   A move the folder has no clip for keeps its standing clip. Skeletons without the
//!   folder (nightstalker, bighorner, the Old World Blues and Dead Money robots and
//!   ghosts) do not limp.
//! - **Which legs**: the leg parts of the body part data name the two mobility
//!   conditions, for people and creatures alike (`NVGecko`'s hind legs) [observed:
//!   FalloutNV.esm BPTD]; forelegs name the attack conditions and do not make a creature
//!   limp. One crippled leg is enough [design: the owner's words; hypothesis for the
//!   original].
//! - **In a fight**: a creature with an alert stance limps on its alert set with the
//!   `mt` and then the `h2h` limping clips over it (the dog's `h2hfastforward_hurt.kf`,
//!   the cazador's `h2hforward.kf`; `Locomotion::hurt_alert`) [design].
//! - **Arms, head, torso**: no archive has limping or other crippled clips for them
//!   (actors.md §8.12) [observed]; a crippled arm widens an NPC's aim as the player's
//!   (`npc_combat.rs`, `fnv_combat::spread`).
//! - **How fast**: a crippled leg slows the actor to `fMoveOneCrippledLegSpeedMult`
//!   (0.85) of its speed and two to `fMoveTwoCrippledLegsSpeedMult` (0.75)
//!   (`fnv_game::Game::leg_speed_mult`, the player's rule too; docs/spec-notes/
//!   crippled-limbs.md §4), whether it has limping clips or not
//!   (`fnv_ai::Ai::set_pace`); the playback follows the ground speed as for any clip
//!   (`fnv_actor::locomotion::choose`).
//! - **Reloading**: the same pace takes `nvf_play::combat::RELOAD_PACE` (0.75) more while
//!   a fighter reloads (`npc_combat::Fighters::reloading`) with the settings page's
//!   `reload-slows` on [design: owner 2026-10-27], the player's rule too. The legs are
//!   read every [`INTERVAL`], the reload every frame (a reload can be shorter).
//! - **Not drawn**: an actor a co-op host simulates round a guest and does not draw
//!   (`coop_party`'s `undrawn`) gets the same pace [design]: the guest sees it walk.
//! - **Weapon drawn**: no limp; the weapon's own walk and run play, slowed as above
//!   [design: owner 2026-11-30]. 12 of the 16 `1hp`/`1hm` limping clips hold only the
//!   root tracks (`Bip01`, `Bip01 NonAccum`) [observed: `fnvtool nif anim`], so with
//!   them the aim clip held the legs still. The player's body follows the same rule.
//!   This departs from the original, which limps with a pistol out [observed: first
//!   person, 2.01-2.12 steps a second walking, animation.md §9.5].
//!
//! - **Co-op**: an actor another game simulates (a guest's copy of the host's NPC, another
//!   player) limps when that game says so ([`RemoteLimps`], filled by `coop/acts.rs`).
//!
//! The player limps too: `player_body.rs` plays the same folder's clips (and the
//! first-person folder's) while `nvf_play::combat::PlayerLimbs` says a leg is crippled.

use crate::limbs::ActorRig;
use crate::locomotion::Locomotion;
use crate::residents::Residents;
use bevy::prelude::*;
use std::sync::Arc;
use fnv_sim::FormId;
use nvf_play::script::{with_world, ScriptState};
use nvf_play::sim::SimState;

/// Left and Right Mobility Condition, the legs' place among the limb conditions 25–31
/// (`fnv_game::actor_values::LIMB_CONDITIONS`, the order of `nvf_play::combat::PlayerLimbs`).
pub const LEGS: [u16; 2] = [29, 30];

/// Whether each actor another game simulates limps there (module notes); one not in it limps
/// by this game's own limb conditions.
#[derive(Resource, Default)]
pub struct RemoteLimps(pub std::collections::HashMap<u32, bool>);

/// Whether actor `id` limps by this game's own rule: alive, a leg crippled, and not under
/// Ignore Crippled Limbs (72) [documented: GECK wiki Stats List, "movement animations and
/// speed are unaffected by having crippled legs"]. Whether its body has the clips for it, and
/// has no weapon out, is for the one that draws it.
pub fn limps(game: &mut fnv_game::Game, id: FormId) -> bool {
    !game.is_dead(id) && !game.ignores_crippled_limbs(id) && LEGS.iter().any(|&c| game.is_crippled(id, c))
}

/// How often the conditions are read, in seconds [design: a limb is crippled by a hit,
/// and a quarter second is quick enough to see].
const INTERVAL: f32 = 0.25;

pub struct LimpingPlugin;

impl Plugin for LimpingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LimpStats>()
            .init_resource::<RemoteLimps>()
            .add_systems(Update, limp.after(nvf_play::PlaySet::Scripts).before(crate::locomotion::walk_test))
            .add_systems(Last, report);
    }
}

#[derive(Resource, Default)]
struct LimpStats {
    since: f32,
    /// Times an actor started limping, and walked normally again; actors with a crippled
    /// leg that have no limping clips (counted once each).
    started: usize,
    stopped: usize,
    no_clips: std::collections::BTreeSet<u32>,
    /// (actor, move, alerted) whose limping clip was seen playing, logged once each.
    played: std::collections::BTreeSet<(u32, &'static str, bool)>,
    /// Actors slowed by their legs, and the share of their speed the legs leave them.
    legs: std::collections::BTreeMap<u32, f32>,
    /// The pace each slowed actor was given (legs and reload), to see a change.
    paces: std::collections::BTreeMap<u32, f32>,
    slowed: usize,
    /// Times an actor was slowed by its reload; those slowed by one now.
    reloads: usize,
    reloading: std::collections::BTreeSet<u32>,
}

impl LimpStats {
    /// Take the share of its speed `actor`'s legs leave it; given next frame.
    fn legs_leave(&mut self, actor: u32, pace: f32) {
        if self.legs.get(&actor).copied().unwrap_or(1.0) == pace {
            return;
        }
        if pace < 1.0 {
            self.legs.insert(actor, pace);
            self.slowed += 1;
        } else {
            self.legs.remove(&actor);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn limp(
    time: Res<Time>,
    script: Option<ResMut<ScriptState>>,
    sim: Option<ResMut<SimState>>,
    mut residents: Option<ResMut<Residents>>,
    fighters: Option<Res<crate::npc_combat::Fighters>>,
    mut actors: Query<(&ActorRig, &mut Locomotion)>,
    (mut stats, remote): (ResMut<LimpStats>, Res<RemoteLimps>),
) {
    let (Some(mut script), Some(mut sim)) = (script, sim) else { return };
    let Some(rt) = script.rt.as_mut() else { return };
    // The pace: the legs' share, less while reloading (module notes).
    let drawn: std::collections::BTreeSet<u32> = actors.iter().map(|(rig, _)| rig.reference).collect();
    let undrawn: Vec<u32> = rt.game.party.undrawn.keys().map(|r| r.0).filter(|r| !drawn.contains(r)).collect();
    for reference in drawn.iter().chain(&undrawn).copied() {
        let id = FormId(reference);
        let reloading = fighters.as_deref().is_some_and(|f| f.reloading(reference));
        let reload = nvf_play::combat::reload_share(reloading);
        if reload < 1.0 {
            if stats.reloading.insert(reference) {
                stats.reloads += 1;
            }
        } else {
            stats.reloading.remove(&reference);
        }
        let pace = stats.legs.get(&reference).copied().unwrap_or(1.0) * reload;
        let was = stats.paces.get(&reference).copied().unwrap_or(1.0);
        if was == pace {
            continue;
        }
        if let Some(r) = residents.as_deref_mut() {
            r.set_pace(id, pace);
        }
        if pace < 1.0 {
            stats.paces.insert(reference, pace);
        } else {
            stats.paces.remove(&reference);
        }
        let why = if reload < 1.0 { "reloading" } else { "its legs" };
        info!("limping: {} {id} moves at {:.0}% of its speed ({why})", rt.game.data.name(id), pace * 100.0);
    }
    // Which limping clip a limping actor moves on, once per move: looked at every frame,
    // as a move can be shorter than the interval (a gecko that starts within a few
    // strides of its target runs for a fifth of a second).
    for (rig, lo) in &actors {
        let mv = lo.blend.cur.mv;
        let Some(clip) = lo.limping.then(|| lo.set.clips.get(&mv)).flatten().filter(|_| mv.is_moving()) else { continue };
        let upright = [Some(&lo.stand), lo.alert.as_ref(), lo.sneak.as_ref()].into_iter().flatten().any(|s| s.clips.get(&mv).is_some_and(|c| Arc::ptr_eq(&c.bound, &clip.bound)));
        if !upright && stats.played.insert((rig.reference, mv.group(), lo.alerted)) {
            let id = FormId(rig.reference);
            let how = if lo.alerted { " (alerted)" } else { "" };
            info!("limping: {} {id} moves {} on its limping clip {}{how}", rt.game.data.name(id), mv.group(), clip.bound.clip.name);
        }
    }
    stats.since += time.delta_secs();
    if stats.since < INTERVAL {
        return;
    }
    stats.since = 0.0;
    with_world(rt, &mut sim, |rt| {
        let game = &mut rt.game;
        for r in undrawn {
            if !game.is_dead(FormId(r)) {
                stats.legs_leave(r, game.leg_speed_mult(FormId(r)) as f32);
            }
        }
        for (rig, mut lo) in &mut actors {
            let id = FormId(rig.reference);
            // A corpse does not limp (#6602: dead ghouls drawn again were set limping).
            if game.is_dead(id) {
                continue;
            }
            let want = remote.0.get(&rig.reference).copied().unwrap_or_else(|| limps(game, id));
            // Slower on crippled legs, limping clips or not.
            stats.legs_leave(rig.reference, game.leg_speed_mult(id) as f32);
            if want == lo.limping {
                continue;
            }
            if lo.set_limping(want) {
                if want {
                    stats.started += 1;
                } else {
                    stats.stopped += 1;
                }
                info!("limping: {} {id} {}", game.data.name(id), if want { "limps on a crippled leg" } else { "walks normally again" });
            } else if want && stats.no_clips.insert(rig.reference) {
                info!("limping: {} {id} has a crippled leg but no limping clips", game.data.name(id));
            }
        }
    });
}

fn report(mut exit: MessageReader<AppExit>, stats: Res<LimpStats>) {
    if exit.read().next().is_some() {
        info!(
            "limping summary: actors started limping {} times and walked normally again {} times; {} crippled without limping clips; slowed by their legs {} times, by a reload {} times",
            stats.started,
            stats.stopped,
            stats.no_clips.len(),
            stats.slowed,
            stats.reloads
        );
    }
}
