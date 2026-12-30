//! The players' cloaks in co-op (#10905, the optional lane [`nvf_coop::cloak`]).
//!
//! A Stealth Boy's Chameleon is an effect in the game of the player who used it. The host's
//! enemies measure a guest by its stand-in, which holds no effects, so they saw a cloaked
//! guest in plain view [observed: #10905, two games].
//!
//! - **Every game [design]** tells its own player's Chameleon and Invisibility: at once when
//!   they change, and every [`AGAIN`] while one is on. A dead or downed player tells none,
//!   as a dead actor draws no field (`crate::stealth_field`).
//! - **The host** has its actors measure a cloaked guest's stand-in as they do its own cloaked
//!   player (`Game::coop_cloaked`): from 1 point on, whatever the amount.
//! - **Everyone's** V.A.T.S. and crosshair treat a cloaked player as a cloaked enemy
//!   (`Game::is_cloaked`, #10926), under the reference this game draws them with.
//! - **Everyone** draws the others with the Chameleon told (`stealth_field::PlayerCloaks`).
//! - One not told again within [`STALE`] is over: its player left, lost touch or is loading.
//!
//! Real time, not the game's: a menu stops the game's clock, not the other players' worlds.
//!
//! Log: `co-op cloak: player <n> is cloaked (Chameleon <c>, Invisibility <i>)`,
//! `co-op cloak: player <n> is no longer cloaked`.

use super::*;
use nvf_coop::cloak::Cloak;

/// How often a cloak that is on is told again [design].
const AGAIN: f32 = 1.0;
/// A cloak not told again for this long is over [design: a few of [`AGAIN`]].
const STALE: f32 = 3.5;

/// What the system keeps between frames.
#[derive(Default)]
pub(super) struct State {
    /// This player's (Chameleon, Invisibility) last told, and when.
    told: Option<((u8, u8), f32)>,
    /// The others that are cloaked, by player, and when each was last heard.
    others: BTreeMap<u8, (Cloak, f32)>,
}

pub(super) fn cloaks(
    time: Res<Time<Real>>,
    mut coop: ResMut<Coop>,
    mut sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    drawn: Option<ResMut<crate::stealth_field::PlayerCloaks>>,
    mut state: Local<State>,
) {
    let now = time.elapsed_secs();
    let heard = std::mem::take(&mut coop.cloaks_heard);
    let was: BTreeSet<u8> = state.others.keys().copied().collect();
    if coop.link.is_none() {
        *state = State::default();
    } else {
        hear(&mut state.others, heard, now);
        state.others.retain(|id, _| coop.peers.get(id).is_some_and(|p| !p.lost));
    }
    for (id, (c, _)) in state.others.iter().filter(|(id, _)| !was.contains(id)) {
        info!("co-op cloak: player {} is cloaked (Chameleon {}, Invisibility {})", id + 1, c.chameleon, c.invisibility);
    }
    for id in was.iter().filter(|id| !state.others.contains_key(id)) {
        info!("co-op cloak: player {} is no longer cloaked", id + 1);
    }
    if let Some(mut d) = drawn {
        let want: HashMap<u32, f64> = state.others.iter().filter_map(|(id, (c, _))| Some((coop.peers.get(id)?.reference(*id), f64::from(c.chameleon)))).collect();
        if d.0 != want {
            d.0 = want;
        }
    }
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let cloaked: BTreeSet<FormId> = state.others.keys().filter_map(|&id| Some(FormId(coop.peers.get(&id)?.reference(id)))).collect();
    if rt.game.coop_cloaked != cloaked {
        rt.game.coop_cloaked = cloaked;
    }
    let (Some(link), Some(sim)) = (coop.link.as_ref(), sim.as_deref_mut()) else { return };
    // No player in the world yet.
    if at_main_menu(main_menu.as_deref()) {
        state.told = None;
        return;
    }
    let own = nvf_play::script::with_world(rt, sim, |rt| own_cloak(&mut rt.game));
    if let Some(copies) = due(state.told, own, now) {
        if link.send_cloak(own.0, own.1, copies) {
            state.told = Some((own, now));
        }
    }
}

/// The local player's Chameleon and Invisibility as detection reads them, whole points.
fn own_cloak(g: &mut fnv_game::Game) -> (u8, u8) {
    if g.is_dead(FormId::PLAYER_REF) {
        return (0, 0);
    }
    let mut av = |code: u16| fnv_game::functions::actor_value(g, FormId::PLAYER_REF, code).unwrap_or(0.0).clamp(0.0, 255.0) as u8;
    (av(fnv_game::detection::CHAMELEON), av(fnv_game::detection::INVISIBILITY))
}

/// Take what the others told: a cloak that is on is kept, one that is off or stale goes.
fn hear(others: &mut BTreeMap<u8, (Cloak, f32)>, heard: Vec<Cloak>, now: f32) {
    for c in heard {
        if c.on() {
            others.insert(c.player, (c, now));
        } else {
            others.remove(&c.player);
        }
    }
    others.retain(|_, (_, at)| now - *at <= STALE);
}

/// Whether this player's cloak is told now, and with copies (it changed) or once (still on).
/// One never told counts as off.
fn due(told: Option<((u8, u8), f32)>, own: (u8, u8), now: f32) -> Option<bool> {
    let (last, at) = told.unwrap_or(((0, 0), now));
    if last != own {
        return Some(true);
    }
    (own != (0, 0) && now - at >= AGAIN).then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cloak_is_told_on_a_change_and_again_while_on() {
        assert_eq!(due(None, (0, 0), 5.0), None, "nothing to tell without one");
        assert_eq!(due(None, (75, 0), 5.0), Some(true));
        assert_eq!(due(Some(((75, 0), 5.0)), (75, 0), 5.5), None);
        assert_eq!(due(Some(((75, 0), 5.0)), (75, 0), 6.0), Some(false), "for one who joined since");
        assert_eq!(due(Some(((75, 0), 5.0)), (0, 0), 5.1), Some(true), "it ran out");
        assert_eq!(due(Some(((0, 0), 5.0)), (0, 0), 60.0), None);
    }

    #[test]
    fn a_cloak_ends_when_told_so_or_not_told_again() {
        let cloak = |player, chameleon| Cloak { player, chameleon, ..Cloak::default() };
        let mut others = BTreeMap::new();
        hear(&mut others, vec![cloak(1, 75), cloak(2, 75), cloak(3, 0)], 10.0);
        assert_eq!(others.keys().copied().collect::<Vec<_>>(), [1, 2]);
        hear(&mut others, vec![cloak(1, 0)], 11.0);
        assert_eq!(others.keys().copied().collect::<Vec<_>>(), [2]);
        hear(&mut others, vec![cloak(2, 75)], 12.0);
        hear(&mut others, Vec::new(), 12.0 + STALE);
        assert_eq!(others.len(), 1);
        hear(&mut others, Vec::new(), 12.1 + STALE);
        assert!(others.is_empty());
    }
}
