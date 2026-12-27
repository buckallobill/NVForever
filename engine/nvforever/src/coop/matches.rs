//! The host's checks on the guests' match messages (darts, pool, Five Finger Fillet:
//! `nvf_play::coop_tables::matches`) and who is near whom for them [design]. The guard has
//! parsed the action and kept its size and rate; this adds what only the game knows:
//!
//! - **the host's Extra Co-op Games row is off: every message of these games is refused**
//!   (co-op matches are NVForever's own addition, `nvf_play::extra_games`);
//! - **pool**: a shot's way is a unit vector (within 5 %) and its speed at most the break's,
//!   a white put down stays on the cloth, an aim's power is 0 to 1, a stake is at most
//!   [`CHIPS_MAX`];
//! - **darts**: a dart lands within a board's reach and a bit past it (a miss);
//! - **fillet**: a race's bet within the table's own limits;
//! - **a table's view** ([`game::VIEW`]): empty (the player left its table) or a view that
//!   reads as its game's. A view for everyone says a player's game started again,
//!   and only the host says that (`social::pump`): a guest's own is refused.
//!
//! The table's owner, who plays the match, checks the rest by the game's rules (whose turn
//! it is, who is seated) [design: the host stays the authority of a match it owns; a
//! guest's board is judged by its own player's game].

use super::Coop;
use bevy::prelude::*;
use nvf_coop::action::{Actions, GameRule};
use nvf_coop::guard::{Ctx, Rate, Reason, Verdict};
use nvf_play::coop_mates::SocialMates;
use nvf_play::coop_tables::{game, is_beat_game, read_view, view_reads, DartsAction, FilletAction, Tables, WATCH_RANGE};
use nvf_play::extra_games::ExtraGames;
use nvf_play::pool::PoolAction;
use nvf_play::PlayState;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most caps a guest may say it carries, or offer [design: far over what a player carries].
pub const CHIPS_MAX: u32 = 10_000_000;

/// The host's own Extra Co-op Games row, for the guard's rules (which run off the game's
/// thread and cannot read the resource): set every frame by [`mirror_extra`].
static EXTRA_ON: AtomicBool = AtomicBool::new(false);

fn extra_on() -> bool {
    EXTRA_ON.load(Ordering::Relaxed)
}

/// Keeps [`EXTRA_ON`] as the host's own row says.
pub(super) fn mirror_extra(games: Option<Res<ExtraGames>>) {
    EXTRA_ON.store(nvf_play::extra_games::enabled(games.as_deref()), Ordering::Relaxed);
}

/// The fastest a guest's pool shot may be, game units a second: the break's.
pub const POOL_SPEED_MAX: f32 = fnv_game::pool::SPEED_MIN + fnv_game::pool::SPEED_RANGE * fnv_game::pool::BREAK_BOOST;
/// How far from a dartboard's centre a dart may land, board units.
pub const DART_REACH: f32 = fnv_game::darts::EDGE + fnv_game::darts::MISS_MAX + 1.0;

fn on_cloth(q: [f32; 2]) -> bool {
    (0.0..=fnv_game::pool::W).contains(&q[0]) && (0.0..=fnv_game::pool::H).contains(&q[1])
}

fn stake_ok(funds: u32, offer: Option<u32>) -> bool {
    funds <= CHIPS_MAX && offer.is_none_or(|o| o <= CHIPS_MAX)
}

const OFF: Verdict = Verdict::Drop(Reason::Rule("matches: the extra games are off"));

struct Pool;

impl GameRule for Pool {
    fn check(&self, _: &Ctx, _: u8, _: u32, blob: &[u8]) -> Verdict {
        if !extra_on() {
            return OFF;
        }
        let Some(a) = PoolAction::decode(blob) else { return Verdict::Drop(Reason::Rule("pool: unreadable")) };
        let unit = |d: [f32; 2]| (0.95..=1.05).contains(&d[0].hypot(d[1]));
        let ok = match a {
            PoolAction::Join | PoolAction::Leave | PoolAction::Answer(_) => true,
            PoolAction::Shot { place, dir, speed } => unit(dir) && (0.0..=POOL_SPEED_MAX).contains(&speed) && place.is_none_or(on_cloth),
            PoolAction::Aim { dir, power, place } => unit(dir) && (0.0..=1.0).contains(&power) && place.is_none_or(on_cloth),
            PoolAction::Hand { at } => on_cloth(at),
            PoolAction::Bet { funds, offer } => stake_ok(funds, offer),
        };
        if ok {
            Verdict::Accept
        } else {
            Verdict::Drop(Reason::Bounds)
        }
    }
}

struct Darts;

impl GameRule for Darts {
    fn check(&self, _: &Ctx, _: u8, _: u32, blob: &[u8]) -> Verdict {
        if !extra_on() {
            return OFF;
        }
        let Some(a) = DartsAction::decode(blob) else { return Verdict::Drop(Reason::Rule("darts: unreadable")) };
        let ok = match a {
            DartsAction::Join | DartsAction::Leave | DartsAction::Next | DartsAction::Answer(_) => true,
            DartsAction::Throw(x, z) => x.hypot(z) <= DART_REACH,
            DartsAction::Bet { funds, offer } => stake_ok(funds, offer),
        };
        if ok {
            Verdict::Accept
        } else {
            Verdict::Drop(Reason::Bounds)
        }
    }
}

struct Fillet;

impl GameRule for Fillet {
    fn check(&self, _: &Ctx, _: u8, _: u32, blob: &[u8]) -> Verdict {
        if !extra_on() {
            return OFF;
        }
        let Some(FilletAction::Match { bet, .. }) = FilletAction::decode(blob) else { return Verdict::Drop(Reason::Rule("fillet: unreadable")) };
        // A race at 0 is for nothing (the stake starts there).
        if bet == 0 || (fnv_game::fillet::BET_MIN..=fnv_game::fillet::BET_MAX).contains(&bet) {
            Verdict::Accept
        } else {
            Verdict::Drop(Reason::Bounds)
        }
    }
}

struct View;

impl GameRule for View {
    fn check(&self, _: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        if !extra_on() {
            return OFF;
        }
        if table == game::EVERYONE {
            return Verdict::Drop(Reason::Rule("table view: only the host says a game started again"));
        }
        match read_view(blob) {
            Some(None) => Verdict::Accept,
            Some(Some((g, v))) if view_reads(g, v) || (v.is_empty() && is_beat_game(g)) => Verdict::Accept,
            _ => Verdict::Drop(Reason::Rule("table view: not a view of a match game")),
        }
    }
}

/// The matches' games' rates and rules, added to the action rules.
pub(super) fn register(a: &mut Actions) {
    // [design: a shot's aim goes every 0.12 s while the cue moves, a throw every few seconds.]
    a.register(game::POOL, Rate { burst: 20.0, per_sec: 12.0 }, Box::new(Pool));
    a.register(game::DARTS, Rate { burst: 8.0, per_sec: 4.0 }, Box::new(Darts));
    // [design: a race is asked for once.]
    a.register(game::FILLET, Rate { burst: 4.0, per_sec: 1.0 }, Box::new(Fillet));
    // [design: a view goes every 0.25 s and on a change at most every 0.1 s.]
    a.register(game::VIEW, Rate { burst: 20.0, per_sec: 12.0 }, Box::new(View));
}

/// The players near this one (same place, within `WATCH_RANGE`, not lost), for the matches.
pub(super) fn near(coop: Res<Coop>, player: Option<Res<nvf_play::player::Player>>, mates: Option<Res<SocialMates>>, play: Option<Res<State<PlayState>>>, mut tables: ResMut<Tables>) {
    let (Some(player), Some(mates)) = (player, mates) else { return };
    if coop.link.is_none() || play.is_some_and(|s| *s.get() == PlayState::Loading) {
        if !tables.near.is_empty() {
            tables.near.clear();
        }
        if !tables.around.is_empty() {
            tables.around.clear();
        }
        if !tables.lost.is_empty() {
            tables.lost.clear();
        }
        return;
    }
    let lost: Vec<u8> = mates.mates.iter().filter(|m| m.here && m.lost).map(|m| m.id).collect();
    if tables.lost != lost {
        tables.lost = lost;
    }
    // In the session and in this place, whatever the distance or the link: a player whose
    // link dropped for a moment is still around, and its match is not over for that.
    let around: Vec<u8> = mates.mates.iter().filter(|m| m.here).map(|m| m.id).collect();
    if tables.around != around {
        tables.around = around;
    }
    let near: Vec<u8> = mates
        .mates
        .iter()
        .filter(|m| !m.lost && m.here && (0..3).map(|k| (m.feet[k] - player.feet[k]).powi(2)).sum::<f32>() < WATCH_RANGE.powi(2))
        .map(|m| m.id)
        .collect();
    if tables.near != near {
        tables.near = near;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_coop::action::{Action, ANYONE};
    use nvf_coop::guard::{Rule, Subject};
    use nvf_play::coop_tables::view_blob;
    use std::sync::Mutex;
    use std::time::Instant;

    /// The flag is global: tests that set it take turns.
    static TURN: Mutex<()> = Mutex::new(());

    fn rules() -> Actions {
        let mut a = Actions::default();
        register(&mut a);
        a
    }

    fn check(acts: &Actions, from: u8, g: u8, table: u32, blob: Vec<u8>) -> Verdict {
        let item = Action { game: g, from: ANYONE, table, blob }.encode().unwrap();
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now: Instant::now(), last: None, forms: None }, &Subject::Item(&item))
    }

    #[test]
    fn nothing_is_taken_while_the_extra_games_are_off() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        EXTRA_ON.store(false, Ordering::Relaxed);
        let a = rules();
        assert_eq!(check(&a, 1, game::DARTS, 7, DartsAction::Join.encode()), OFF);
        assert_eq!(check(&a, 1, game::POOL, 7, PoolAction::Join.encode()), OFF);
        assert_eq!(check(&a, 1, game::VIEW, 7, Vec::new()), OFF);
    }

    #[test]
    fn a_dart_lands_on_or_near_the_board_and_a_stake_stays_small() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        EXTRA_ON.store(true, Ordering::Relaxed);
        let a = rules();
        assert_eq!(check(&a, 1, game::DARTS, 7, DartsAction::Throw(3.0, -4.0).encode()), Verdict::Accept);
        assert_eq!(check(&a, 1, game::DARTS, 7, DartsAction::Throw(500.0, 0.0).encode()), Verdict::Drop(Reason::Bounds), "across the room");
        assert_eq!(check(&a, 1, game::DARTS, 7, DartsAction::Bet { funds: CHIPS_MAX + 1, offer: None }.encode()), Verdict::Drop(Reason::Bounds));
        assert_eq!(check(&a, 1, game::DARTS, 7, vec![200, 1]), Verdict::Drop(Reason::Rule("darts: unreadable")));
    }

    #[test]
    fn a_pool_shot_is_a_unit_way_at_most_the_breaks_speed_on_the_cloth() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        EXTRA_ON.store(true, Ordering::Relaxed);
        let a = rules();
        let shot = |dir, speed, place| PoolAction::Shot { place, dir, speed }.encode();
        assert_eq!(check(&a, 1, game::POOL, 7, shot([1.0, 0.0], 300.0, None)), Verdict::Accept);
        assert_eq!(check(&a, 1, game::POOL, 7, shot([3.0, 0.0], 300.0, None)), Verdict::Drop(Reason::Bounds), "not a unit way");
        assert_eq!(check(&a, 1, game::POOL, 7, shot([1.0, 0.0], POOL_SPEED_MAX + 1.0, None)), Verdict::Drop(Reason::Bounds), "faster than a break");
        assert_eq!(check(&a, 1, game::POOL, 7, shot([1.0, 0.0], 300.0, Some([-5.0, 10.0]))), Verdict::Drop(Reason::Bounds), "off the cloth");
        assert_eq!(check(&a, 1, game::POOL, 7, PoolAction::Hand { at: [500.0, 250.0] }.encode()), Verdict::Accept);
    }

    #[test]
    fn a_view_reads_as_its_game_or_says_the_player_left() {
        let _t = TURN.lock().unwrap_or_else(|e| e.into_inner());
        EXTRA_ON.store(true, Ordering::Relaxed);
        let a = rules();
        assert_eq!(check(&a, 1, game::VIEW, 7, Vec::new()), Verdict::Accept, "left");
        let own = Verdict::Drop(Reason::Rule("table view: only the host says a game started again"));
        assert_eq!(check(&a, 1, game::VIEW, game::EVERYONE, Vec::new()), own);
        assert_eq!(check(&a, 1, game::VIEW, game::EVERYONE, vec![game::DARTS]), own, "a player cannot take its stake back by saying so");
        let bad = Verdict::Drop(Reason::Rule("table view: not a view of a match game"));
        assert_eq!(check(&a, 1, game::VIEW, 7, view_blob(game::BLACKJACK, &[1, 2, 3])), bad, "blackjack rides its own messages");
        assert_eq!(check(&a, 1, game::VIEW, 7, vec![0, 1]), bad);
        assert_eq!(check(&a, 1, game::VIEW, 7, view_blob(game::DARTS, &[])), Verdict::Accept, "a joined player's heartbeat");
        assert_eq!(check(&a, 1, game::VIEW, 7, view_blob(game::FILLET, &[])), bad, "only darts and pool send one");
        assert_eq!(check(&a, 1, game::FILLET, 7, vec![9]), Verdict::Drop(Reason::Rule("fillet: unreadable")));
    }
}
