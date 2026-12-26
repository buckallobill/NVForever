//! The host's out-cold and compass-hidden actors in co-op (#9276, the optional lane
//! [`nvf_coop::out_cold`], feature 9276).
//!
//! The host's world runs its actors' scripts and packages; a guest's game runs neither for
//! them. So only the host's game knows that the Vault 22 Spore Carriers lie in wait set
//! unconscious (their ambush script, SCPT 0x000E60E9, runs `SetUnconscious 1` OnLoad) and
//! that its compass gives them no mark. Without this the guest drew them awake, looping
//! their calm idle `STLookleft`, and marked them on its compass, while the host saw them
//! hidden [observed: issue #9276's host and guest logs].
//!
//! - **Host [design].** Every [`SEND_EVERY`] it lists, for each guest, the living, present
//!   actors of its world in that guest's area (`replication::in_area`) that a script set
//!   unconscious ([`flag::UNCONSCIOUS`], GetUnconscious 1) or that its compass gives no mark
//!   ([`flag::OFF_COMPASS`], `fnv_game::Game::compass_shows`): at most
//!   [`ACTORS_MAX`], the nearest to the guest. A list that differs from the last one sent
//!   that guest goes at once, `COPIES` times; an unchanged one again every [`AGAIN`],
//!   once, so a lost packet or a guest that came back catches up. The players' actors (the
//!   host's own, the guests' stand-ins) are not listed.
//! - **Guest [design].** The newest snapshot replaces the last whole. Each actor listed
//!   unconscious gets SetUnconscious's flag on this game's copy (`RefExtra::unconscious`),
//!   so it does what the host's does: no fidget or calm idle (`idles.rs`), no Conscious
//!   Loop (`anim_sounds.rs`), no fight; the flag is taken off again when the host stops
//!   listing it (the Spore Carrier springs its ambush). Each actor listed off the compass
//!   gets no mark on this game's compass (`nvf_play::compass::CoopOffCompass`). With no
//!   snapshot for [`STALE`] (an older host without the lane, the host lost) the guest's
//!   own game decides again, as before this change.
//!
//! Log lines: `co-op out cold: host has <n> actors out cold, <m> off the compass` (a guest,
//! when the counts change), `co-op out cold: host snapshot stale: own values again`.
//!
//! Solo: nothing runs without a link, and the game's own state is untouched.

use super::*;
use nvf_coop::out_cold::{flag, Downed, ACTORS_MAX};
use nvf_play::compass::CoopOffCompass;
use std::collections::BTreeSet;

/// How often the host looks at its actors [design].
const SEND_EVERY: f32 = 0.25;
/// How often an unchanged snapshot is sent again [design].
const AGAIN: f32 = 1.0;
/// A guest with no snapshot this long lets its own game decide again [design: a few of
/// [`AGAIN`]].
const STALE: f32 = 3.5;

/// What the system keeps between frames.
#[derive(Default)]
pub(super) struct State {
    /// The host's: per guest, the list last sent and when.
    sent: HashMap<u8, (Vec<Downed>, f32)>,
    /// The host's: when it last looked.
    looked: Option<f32>,
    /// A guest's: the host's newest snapshot and when it came.
    heard: Option<(Vec<Downed>, f32)>,
    /// A guest's: the actors this put SetUnconscious's flag on.
    applied: BTreeSet<u32>,
    /// A guest's: the counts last logged.
    shown: Option<(usize, usize)>,
}

pub(super) fn actors(time: Res<Time>, mut coop: ResMut<Coop>, sim: Option<ResMut<nvf_play::sim::SimState>>, mut script: Option<ResMut<nvf_play::script::ScriptState>>, off_compass: Option<ResMut<CoopOffCompass>>, mut state: Local<State>) {
    let now = time.elapsed_secs();
    let host = coop.link.as_ref().map(|l| l.is_host());
    let game = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
    if host == Some(false) {
        if let Some(f) = coop.out_cold_heard.take() {
            state.heard = Some((f.actors, now));
        } else if state.heard.as_ref().is_some_and(|(_, t)| now - t > STALE) {
            info!("co-op out cold: host snapshot stale: own values again");
            state.heard = None;
            state.shown = None;
        }
        let want: &[Downed] = state.heard.as_ref().map_or(&[], |(a, _)| a);
        let hidden: HashSet<u32> = want.iter().filter(|d| d.has(flag::OFF_COMPASS)).map(|d| d.reference).collect();
        let want_cold: BTreeSet<u32> = want.iter().filter(|d| d.has(flag::UNCONSCIOUS)).map(|d| d.reference).collect();
        let counts = (want_cold.len(), hidden.len());
        if state.heard.is_some() && state.shown != Some(counts) {
            info!("co-op out cold: host has {} actors out cold, {} off the compass", counts.0, counts.1);
            state.shown = Some(counts);
        }
        if let Some(g) = game {
            follow(g, &mut state.applied, &want_cold);
        }
        set_hidden(off_compass, hidden);
        return;
    }
    // Not a guest: this game's own state, and nothing of a host's left on it.
    coop.out_cold_heard = None;
    if state.heard.is_some() || !state.applied.is_empty() {
        state.heard = None;
        state.shown = None;
        if let Some(g) = game {
            follow(g, &mut state.applied, &BTreeSet::new());
        }
        state.applied.clear();
    }
    set_hidden(off_compass, HashSet::new());
    if host != Some(true) {
        state.sent.clear();
        state.looked = None;
        return;
    }
    if state.looked.is_some_and(|t| now - t < SEND_EVERY) {
        return;
    }
    state.looked = Some(now);
    let _timed = super::areas::COLD.enter();
    let (Some(mut sim), Some(rt)) = (sim, script.as_deref_mut().and_then(|s| s.rt.as_mut())) else { return };
    let players: Vec<FormId> = coop.peers.values().filter_map(|p| p.actor).collect();
    let guests: Vec<(u8, Place, [f32; 3])> = coop.peers.iter().filter(|(_, p)| !p.lost).filter_map(|(&id, p)| p.samples.back().map(|(_, s)| (id, s.place, s.feet))).collect();
    state.sent.retain(|id, _| guests.iter().any(|g| g.0 == *id));
    if guests.is_empty() {
        return;
    }
    let lists: Vec<(u8, Vec<Downed>)> = nvf_play::script::with_world(rt, &mut sim, |rt| {
        let flagged = flagged(&rt.game, &players);
        guests.iter().map(|&(id, place, feet)| (id, near(&rt.game.world, &flagged, place, feet))).collect()
    });
    let Some(link) = coop.link.as_ref() else { return };
    for (id, list) in lists {
        let Some(copies) = due(state.sent.get(&id), &list, now) else { continue };
        if link.send_out_cold(id, list.clone(), copies) {
            state.sent.insert(id, (list, now));
        }
    }
}

/// The compass's hidden set, written only when it changes.
fn set_hidden(off_compass: Option<ResMut<CoopOffCompass>>, hidden: HashSet<u32>) {
    if let Some(mut o) = off_compass {
        if o.0 != hidden {
            o.0 = hidden;
        }
    }
}

/// Put SetUnconscious's flag on this game's copies of the host's actors `want` and take it
/// off those this put it on that the host no longer lists. One lying knocked down here (the
/// host's `npc_flag::KNOCKED`, `follow_knockdowns`) keeps it: that one gets up with the
/// host's state. The dead and the players' actors are left alone.
fn follow(g: &mut fnv_game::Game, applied: &mut BTreeSet<u32>, want: &BTreeSet<u32>) {
    for &r in applied.difference(want) {
        if let Some(e) = g.extra.get_mut(&FormId(r)) {
            if !e.knocked_out.is_some_and(|k| k.lying()) {
                e.unconscious = false;
            }
        }
    }
    applied.retain(|r| want.contains(r));
    for &r in want {
        if nvf_play::coop_downed::is_player_actor(r, false) || g.is_dead(FormId(r)) {
            continue;
        }
        let e = g.extra.entry(FormId(r)).or_default();
        if !e.unconscious {
            e.unconscious = true;
        }
        applied.insert(r);
    }
}

/// Whether the host sends `list` to a guest now, and with copies (it changed) or once (the
/// unchanged list again after [`AGAIN`]).
fn due(last: Option<&(Vec<Downed>, f32)>, list: &[Downed], now: f32) -> Option<bool> {
    match last {
        Some((sent, _)) if sent != list => Some(true),
        Some((_, at)) if now - at < AGAIN => None,
        Some(_) => Some(false),
        None => Some(true),
    }
}

/// The host's living, present actors with a [`flag`], wherever they are: those a script set
/// unconscious, and those its compass gives no mark. Candidates are the references with
/// state of their own (SetUnconscious's flag, a package, SetForceSneak) or a measured
/// motion (sneaking); the players' actors are not among them.
fn flagged(g: &fnv_game::Game, players: &[FormId]) -> Vec<Downed> {
    let candidates: BTreeSet<FormId> = g.extra.keys().copied().chain(g.senses.motion.keys().copied()).collect();
    let mut out = Vec::new();
    for r in candidates {
        if r == FormId::PLAYER_REF || players.contains(&r) || nvf_play::coop_downed::is_player_actor(r.0, false) || g.is_dead(r) || !g.present(r) {
            continue;
        }
        let mut flags = 0;
        if g.extra.get(&r).is_some_and(|e| e.unconscious) {
            flags |= flag::UNCONSCIOUS;
        }
        if !g.compass_shows(r) {
            flags |= flag::OFF_COMPASS;
        }
        if flags == 0 || !base_of(&g.world, r).is_some_and(|b| fnv_game::ai::is_actor_base(g.world.forms, b)) {
            continue;
        }
        out.push(Downed { reference: r.0, flags });
    }
    out
}

fn base_of(world: &fnv_sim::World, r: FormId) -> Option<FormId> {
    world.peek(r).map(|s| s.base).or_else(|| world.placed.get(r).map(|p| p.base))
}

fn pos_of(world: &fnv_sim::World, r: FormId) -> Option<[f32; 3]> {
    world.peek(r).map(|s| s.pos).or_else(|| world.placed.get(r).map(|p| p.pos))
}

/// Of the `flagged` actors, those in a guest's area: the nearest [`ACTORS_MAX`], by
/// reference.
fn near(world: &fnv_sim::World, flagged: &[Downed], place: Place, feet: [f32; 3]) -> Vec<Downed> {
    let mut list: Vec<(f32, Downed)> = flagged
        .iter()
        .filter(|d| replication::in_area(world, FormId(d.reference), place, feet))
        .map(|d| (pos_of(world, FormId(d.reference)).map_or(f32::MAX, |p| (p[0] - feet[0]).hypot(p[1] - feet[1]).hypot(p[2] - feet[2])), *d))
        .collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut kept: Vec<Downed> = list.into_iter().take(ACTORS_MAX).map(|(_, d)| d).collect();
    kept.sort_by_key(|d| d.reference);
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;

    fn downed(reference: u32, flags: u8) -> Downed {
        Downed { reference, flags }
    }

    #[test]
    fn a_changed_list_goes_at_once_and_an_unchanged_one_each_second() {
        let list = vec![downed(0x000F_3D6D, flag::UNCONSCIOUS)];
        assert_eq!(due(None, &[], 0.0), Some(true), "the first, even empty");
        let sent = (list.clone(), 10.0);
        assert_eq!(due(Some(&sent), &list, 10.5), None);
        assert_eq!(due(Some(&sent), &list, 10.0 + AGAIN), Some(false), "again, once");
        assert_eq!(due(Some(&sent), &[], 10.1), Some(true), "awake: at once, with copies");
        assert_eq!(due(Some(&sent), &[downed(0x000F_3D6D, flag::KNOWN)], 10.1), Some(true));
    }

    fn game() -> fnv_game::Game<'static> {
        let empty = crate::outfits::tests::empty_world_data();
        let forms = crate::outfits::tests::actor_forms(vec![]);
        let refs = fnv_sim::RefTable::default();
        let functions = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/script/functions.json");
        let table = fnv_script::FunctionTable::load(&functions).unwrap();
        let json = serde_json::from_str(&std::fs::read_to_string(functions).unwrap()).unwrap();
        let data = fnv_game::GameData::build(empty.lo, empty.schema, table, &json, &refs);
        // The data is leaked: a test game borrows it for its life.
        fnv_game::Game::new(Box::leak(Box::new(data)), fnv_sim::World::new(Box::leak(Box::new(forms)), Box::leak(Box::new(refs)), Default::default()), Default::default())
    }

    /// The issue's case: the guest's copies of the host's Spore Carriers read unconscious
    /// while the host holds them, and wake when the host's snapshot drops them; one lying
    /// knocked down here keeps the flag for `follow_knockdowns`; the players' are not
    /// touched.
    #[test]
    fn the_guests_copies_go_out_cold_and_wake_with_the_hosts() {
        const CARRIER: u32 = 0x000F_3D6D;
        const OTHER: u32 = 0x000F_3D74;
        const KNOCKED: u32 = 0x000F_3DAE;
        let mut g = game();
        let mut applied = BTreeSet::new();
        let cold = |g: &fnv_game::Game, r: u32| g.is_out_cold(FormId(r));
        assert!(!cold(&g, CARRIER), "the guest's own game runs no ambush script");

        follow(&mut g, &mut applied, &BTreeSet::from([CARRIER, OTHER, KNOCKED, FormId::PLAYER_REF.0, nvf_play::coop_downed::PUPPET_BASE]));
        assert!(cold(&g, CARRIER) && cold(&g, OTHER) && cold(&g, KNOCKED), "out cold as on the host");
        assert!(g.extra.get(&FormId(CARRIER)).is_some_and(|e| e.unconscious), "GetUnconscious 1 here too");
        assert!(!cold(&g, FormId::PLAYER_REF.0) && !cold(&g, nvf_play::coop_downed::PUPPET_BASE), "the players are their own");
        follow(&mut g, &mut applied, &BTreeSet::from([CARRIER, OTHER, KNOCKED]));
        assert_eq!(applied, BTreeSet::from([CARRIER, OTHER, KNOCKED]), "a snapshot again changes nothing");

        // One lies knocked down here as the host's state says.
        g.extra.entry(FormId(KNOCKED)).or_default().knocked_out = Some(fnv_game::unconscious::KnockOut { cause: fnv_game::unconscious::Cause::KnockedDown, at: 0.0, facing_up: None, left_up: None, held: false, rising: None, pushed: false, shove: None });
        // The host's ambush springs on one: it leaves the snapshot.
        follow(&mut g, &mut applied, &BTreeSet::from([CARRIER]));
        assert!(!cold(&g, OTHER), "awake with the host's");
        assert!(g.extra.get(&FormId(KNOCKED)).is_some_and(|e| e.unconscious), "still lying: it gets up with the host's knock-down state");
        assert!(cold(&g, CARRIER));
        // A stale or lost host: everything this put on comes off.
        follow(&mut g, &mut applied, &BTreeSet::new());
        assert!(!cold(&g, CARRIER));
        assert!(applied.is_empty());
    }

    /// The guest's compass leaves off the host's actors the host's leaves off, and only
    /// while the snapshot names them.
    #[test]
    fn the_guests_compass_follows_the_hosts_snapshot() {
        let mut app = App::new();
        app.init_resource::<CoopOffCompass>();
        let set = |app: &mut App, hidden: &[u32]| {
            let hidden: HashSet<u32> = hidden.iter().copied().collect();
            app.world_mut().run_system_once(move |o: Option<ResMut<CoopOffCompass>>| set_hidden(o, hidden.clone())).unwrap();
        };
        set(&mut app, &[0x000F_3D6D]);
        assert!(app.world().resource::<CoopOffCompass>().0.contains(&0x000F_3D6D));
        set(&mut app, &[]);
        assert!(app.world().resource::<CoopOffCompass>().0.is_empty());
    }
}
