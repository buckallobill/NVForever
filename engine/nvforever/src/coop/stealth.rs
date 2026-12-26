//! The host's actors' stealth fields and script shaders in co-op (#9147, the optional lane
//! [`nvf_coop::stealth`], feature 9147).
//!
//! The host's world runs its actors' scripts and the spells they add; a guest's game runs
//! neither for them. So only the host's game knows that the Chupacabra nightkin by Novac is
//! cloaked (its script adds `StealthBoyInvisibilitySpell`, whose Chameleon draws the
//! stealth field, `crate::stealth_field`) and which effect shaders scripts play on it
//! (`NightkinCloakFXShader`, `PlayMagicShaderVisuals`). Without this the guest drew every
//! such actor plain while the host saw it cloaked [observed: player report R-FQHZSPD5].
//!
//! - **Host [design].** Every [`SEND_EVERY`] it lists, for each guest, the living actors of
//!   its world in that guest's area (`replication::in_area`) whose Chameleon is 1 or more
//!   or that a script plays an effect shader on: at most
//!   [`nvf_coop::stealth::ACTORS_MAX`], the nearest to the guest. A list that differs from
//!   the last one sent that guest goes at once, `COPIES` times; an unchanged one again
//!   every [`AGAIN`], once, so a lost packet or a guest that came back catches up. The
//!   players' actors (the host's own, the guests' stand-ins) are not listed.
//! - **Guest [design].** The newest snapshot replaces the last whole
//!   ([`crate::stealth_field::HostFields`]): every actor but the players' is drawn with
//!   the host's Chameleon, 0 when not listed, in place of its own game's. The listed
//!   shaders are played on this game's copy of the actor, as a script's play with no
//!   end, and stopped when the host's list stops naming them; a shader this game's own
//!   scripts play is left alone. With no snapshot for [`STALE`] (an older host without
//!   the lane, the host lost) the guest draws its own game's values again, as before.
//!
//! Log lines: `co-op stealth: host fields on <n> actors` (a guest, when the count
//! changes), `co-op stealth: host fields stale: own values again`.
//!
//! Solo: nothing runs without a link, and the guest's view is the game's own.

use super::*;
use fnv_game::functions::misc::ScriptLooks;
use nvf_coop::stealth::{Cloaked, ACTORS_MAX, SHADERS_MAX};
use std::collections::BTreeSet;

/// How often the host looks at its actors' fields [design].
const SEND_EVERY: f32 = 0.25;
/// How often an unchanged snapshot is sent again [design].
const AGAIN: f32 = 1.0;
/// A guest with no snapshot this long draws its own game's values again [design: a few of
/// [`AGAIN`]].
const STALE: f32 = 3.5;
/// The Chameleon actor value [documented: xEdit ActorValue, `schemas/fnv/common.json`].
const CHAMELEON: u16 = 49;

/// What the system keeps between frames.
#[derive(Default)]
pub(super) struct State {
    /// The host's: per guest, the list last sent and when.
    sent: HashMap<u8, (Vec<Cloaked>, f32)>,
    /// The host's: when it last looked.
    looked: Option<f32>,
    /// A guest's: the (actor, shader) plays this put on its game, and when the last
    /// snapshot came.
    mirrored: BTreeSet<(u32, u32)>,
    heard_at: Option<f32>,
    shown: Option<usize>,
}

pub(super) fn fields(
    time: Res<Time>,
    mut coop: ResMut<Coop>,
    sim: Option<Res<nvf_play::sim::SimState>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    host_fields: Option<ResMut<crate::stealth_field::HostFields>>,
    mut state: Local<State>,
) {
    let now = time.elapsed_secs();
    let host = coop.link.as_ref().map(|l| l.is_host());
    if host == Some(false) {
        let looks = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game.script_looks);
        if let Some(f) = coop.stealth_heard.take() {
            let Some(mut h) = host_fields else { return };
            h.0 = Some(f.actors.iter().map(|a| (a.reference, f64::from(a.chameleon))).collect());
            state.heard_at = Some(now);
            if state.shown != Some(f.actors.len()) {
                info!("co-op stealth: host fields on {} actors", f.actors.len());
                state.shown = Some(f.actors.len());
            }
            let want: BTreeSet<(u32, u32)> = f.actors.iter().flat_map(|a| a.shaders.iter().map(move |s| (a.reference, *s))).collect();
            if let Some(looks) = looks {
                mirror(looks, &mut state.mirrored, &want);
            }
        } else if state.heard_at.is_some_and(|t| now - t > STALE) {
            info!("co-op stealth: host fields stale: own values again");
            forget(&mut state, looks, host_fields);
        }
        return;
    }
    // Not a guest: this game's own values, and nothing of a host's left on it.
    let heard = coop.stealth_heard.take().is_some();
    if state.heard_at.is_some() || !state.mirrored.is_empty() || heard {
        let looks = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game.script_looks);
        forget(&mut state, looks, host_fields);
    } else if let Some(mut h) = host_fields.filter(|h| h.0.is_some()) {
        h.0 = None;
    }
    if host != Some(true) {
        state.sent.clear();
        state.looked = None;
        return;
    }
    if state.looked.is_some_and(|t| now - t < SEND_EVERY) {
        return;
    }
    state.looked = Some(now);
    let _timed = super::areas::FIELDS.enter();
    let (Some(sim), Some(rt)) = (sim.as_deref(), script.as_deref().and_then(|s| s.rt.as_ref())) else { return };
    let players: Vec<FormId> = coop.peers.values().filter_map(|p| p.actor).collect();
    let guests: Vec<(u8, Place, [f32; 3])> = coop.peers.iter().filter(|(_, p)| !p.lost).filter_map(|(&id, p)| p.samples.back().map(|(_, s)| (id, s.place, s.feet))).collect();
    state.sent.retain(|id, _| guests.iter().any(|g| g.0 == *id));
    let Some(link) = coop.link.as_ref() else { return };
    if guests.is_empty() {
        return;
    }
    let fields = host_fields_now(&rt.game, &sim.world, &players);
    for (id, place, feet) in guests {
        let list = cloaked_near(&fields, &sim.world, place, feet);
        let Some(copies) = due(state.sent.get(&id), &list, now) else { continue };
        if link.send_stealth(id, list.clone(), copies) {
            state.sent.insert(id, (list, now));
        }
    }
}

/// Back to this game's own values: the host's fields dropped and its shaders stopped.
fn forget(state: &mut State, looks: Option<&mut ScriptLooks>, host_fields: Option<ResMut<crate::stealth_field::HostFields>>) {
    if let Some(looks) = looks {
        mirror(looks, &mut state.mirrored, &BTreeSet::new());
    }
    state.mirrored.clear();
    state.heard_at = None;
    state.shown = None;
    if let Some(mut h) = host_fields {
        h.0 = None;
    }
}

/// Whether the host sends `list` to a guest now, and with copies (it changed) or once (the
/// unchanged list again after [`AGAIN`]).
fn due(last: Option<&(Vec<Cloaked>, f32)>, list: &[Cloaked], now: f32) -> Option<bool> {
    match last {
        Some((sent, _)) if sent != list => Some(true),
        Some((_, at)) if now - at < AGAIN => None,
        Some(_) => Some(false),
        None => Some(true),
    }
}

/// Make the host's shader plays on this game's actors `want`: the ones this put on and the
/// host no longer names are stopped, the new ones played (unless this game's own scripts
/// already play them: those are not this one's to stop).
fn mirror(looks: &mut ScriptLooks, mirrored: &mut BTreeSet<(u32, u32)>, want: &BTreeSet<(u32, u32)>) {
    for &(on, shader) in mirrored.difference(want) {
        looks.stop(FormId(on), FormId(shader));
    }
    mirrored.retain(|k| want.contains(k));
    for &(on, shader) in want {
        if !looks.shaders.iter().any(|p| p.on.0 == on && p.shader.0 == shader) {
            looks.play(FormId(on), FormId(shader), None, |_| None);
            mirrored.insert((on, shader));
        }
    }
}

fn base_of(world: &fnv_sim::World, r: FormId) -> Option<FormId> {
    world.peek(r).map(|s| s.base).or_else(|| world.placed.get(r).map(|p| p.base))
}

fn pos_of(world: &fnv_sim::World, r: FormId) -> Option<[f32; 3]> {
    world.peek(r).map(|s| s.pos).or_else(|| world.placed.get(r).map(|p| p.pos))
}

/// The first distinct shaders on each reference, in play order.
fn by_actor(plays: impl Iterator<Item = (FormId, u32)>) -> HashMap<FormId, Vec<u32>> {
    let mut all: HashMap<FormId, Vec<u32>> = HashMap::new();
    for (actor, shader) in plays {
        let list = all.entry(actor).or_default();
        if list.len() < SHADERS_MAX && !list.contains(&shader) {
            list.push(shader);
        }
    }
    all
}

/// Read the host's living actors' fields once for all guests, in reference order
/// (also the tie break at the edge of a guest's list).
fn host_fields_now(g: &fnv_game::game::Game, world: &fnv_sim::World, players: &[FormId]) -> Vec<Cloaked> {
    let fielded = g.extra.keys().copied().chain(g.codemod_av_temporary.keys().filter(|(_, c)| *c == CHAMELEON).map(|(r, _)| *r));
    let mut shaded = by_actor(g.script_looks.shaders.iter().map(|p| (p.on, p.shader.0)));
    let candidates: BTreeSet<FormId> = fielded.chain(shaded.keys().copied()).collect();
    let mut list = Vec::new();
    for r in candidates {
        if r == FormId::PLAYER_REF || players.contains(&r) || g.is_dead(r) {
            continue;
        }
        let chameleon = fnv_game::functions::actor_value_temporary(g, r, CHAMELEON).clamp(0.0, 255.0) as u8;
        let shaders = shaded.remove(&r).unwrap_or_default();
        if chameleon == 0 && shaders.is_empty() {
            continue;
        }
        if base_of(world, r).is_some_and(|b| fnv_game::ai::is_actor_base(world.forms, b)) {
            list.push(Cloaked { reference: r.0, chameleon, shaders });
        }
    }
    list
}

/// Each guest gets its nearest [`ACTORS_MAX`], by reference.
fn cloaked_near(fields: &[Cloaked], world: &fnv_sim::World, place: Place, feet: [f32; 3]) -> Vec<Cloaked> {
    let mut list = Vec::new();
    for field in fields {
        let r = FormId(field.reference);
        if !replication::in_area(world, r, place, feet) {
            continue;
        }
        let far = pos_of(world, r).map_or(f32::MAX, |p| (p[0] - feet[0]).hypot(p[1] - feet[1]).hypot(p[2] - feet[2]));
        list.push((far, field));
    }
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept: Vec<Cloaked> = list.into_iter().take(ACTORS_MAX).map(|(_, c)| c.clone()).collect();
    kept.sort_by_key(|c| c.reference);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cloaked(reference: u32, chameleon: u8) -> Cloaked {
        Cloaked { reference, chameleon, shaders: Vec::new() }
    }

    #[test]
    fn one_shader_pass_keeps_the_same_first_unique_plays_per_actor() {
        let plays = [(3, 9), (1, 8), (3, 9), (3, 4), (1, 9), (3, 2), (3, 7), (3, 6)];
        let mut visits = 0;
        let by = by_actor(plays.iter().map(|&(a, s)| (FormId(a), s)).inspect(|_| visits += 1));
        assert_eq!(visits, plays.len());
        for actor in [1, 2, 3] {
            let mut old = Vec::new();
            for &(a, s) in &plays {
                if a == actor && old.len() < SHADERS_MAX && !old.contains(&s) {
                    old.push(s);
                }
            }
            assert_eq!(by.get(&FormId(actor)).cloned().unwrap_or_default(), old);
        }
    }

    #[test]
    fn a_changed_list_goes_at_once_and_an_unchanged_one_each_second() {
        let list = vec![cloaked(0x000B_9A2D, 75)];
        assert_eq!(due(None, &[], 0.0), Some(true), "the first, even empty");
        let sent = (list.clone(), 10.0);
        assert_eq!(due(Some(&sent), &list, 10.5), None);
        assert_eq!(due(Some(&sent), &list, 10.0 + AGAIN), Some(false), "again, once");
        assert_eq!(due(Some(&sent), &[], 10.1), Some(true), "uncloaked: at once, with copies");
        assert_eq!(due(Some(&sent), &[cloaked(0x000B_9A2D, 100)], 10.1), Some(true));
    }

    #[test]
    fn the_hosts_shaders_play_and_stop_and_the_guests_own_stay() {
        const NIGHTKIN: u32 = 0x000B_9A2D;
        const CLOAK: u32 = 0x0015_8A64;
        const OWN: u32 = 0x0001_0001;
        let mut looks = ScriptLooks::default();
        looks.play(FormId(NIGHTKIN), FormId(OWN), None, |_| None);
        let mut mirrored = BTreeSet::new();
        let playing = |l: &ScriptLooks| l.shaders.iter().map(|p| (p.on.0, p.shader.0)).collect::<BTreeSet<_>>();

        mirror(&mut looks, &mut mirrored, &BTreeSet::from([(NIGHTKIN, CLOAK), (NIGHTKIN, OWN)]));
        assert_eq!(playing(&looks), BTreeSet::from([(NIGHTKIN, CLOAK), (NIGHTKIN, OWN)]));
        assert_eq!(looks.shaders.len(), 2, "the guest's own play is not doubled");
        mirror(&mut looks, &mut mirrored, &BTreeSet::from([(NIGHTKIN, CLOAK), (NIGHTKIN, OWN)]));
        assert_eq!(looks.shaders.len(), 2, "a snapshot again plays nothing again");

        mirror(&mut looks, &mut mirrored, &BTreeSet::new());
        assert_eq!(playing(&looks), BTreeSet::from([(NIGHTKIN, OWN)]), "the host's stops, the guest's own stays");
        assert!(mirrored.is_empty());
    }
}
