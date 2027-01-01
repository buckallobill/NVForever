//! The host's checks on the guests' asks at the shared roulette wheel, slot machines and
//! poker tables (`nvf_minigames::coop_tables::{roulette, slots, poker}`, docs/spec-notes/
//! coop-shared-tables.md §9-§11), on the same plan as the blackjack table's
//! (`super::tables`). The guard has parsed the action and kept its size and rate; this adds
//! what only the game knows:
//!
//! - the blob is one of the guest's asks, its numbers within the game's bounds; a table's
//!   own words (the state it tells) are the host's alone, so a guest sending one is refused;
//! - every ask but walking up names the table the guest walked up to (the host remembers
//!   one table per guest and game), so a guest cannot act at a table it is not at;
//! - walking up and getting up are always taken (the game answers: no such casino, no place).

use nvf_coop::action::GameRule;
use nvf_coop::guard::{Ctx, Rate, Reason, Verdict};
use nvf_coop::net::MAX_GUESTS;
use nvf_play::coop_tables::game;
use nvf_minigames::coop_tables::{poker, roulette, slots};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

/// What one ask of a game is to the checks.
pub(super) enum Ask {
    /// Walking up to the table (taken, and remembered).
    Arrive,
    /// Getting up (taken; forgotten when it is the table the guest is at).
    Leave,
    /// Anything else: only at the table the guest walked up to.
    Act,
}

/// A game's reading of a blob as a guest's ask: what it is, and whether its numbers are in
/// bounds. `None`: not a guest's ask.
pub(super) type Reader = fn(&[u8]) -> Option<(Ask, bool)>;

/// The words a game's refusals carry (`Reason::Rule` holds a static line).
pub(super) struct Words {
    pub unread: &'static str,
    pub not_guest: &'static str,
    pub not_at: &'static str,
}

/// The table each guest last walked up to (one each: the players are few, so the whole is
/// bounded by [`MAX_GUESTS`]).
pub(super) struct Seated {
    at: Mutex<BTreeMap<u8, u32>>,
    read: Reader,
    words: Words,
}

impl Seated {
    pub(super) fn new(read: Reader, words: Words) -> Seated {
        Seated { at: Mutex::default(), read, words }
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<u8, u32>> {
        self.at.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl GameRule for Seated {
    fn check(&self, _: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        let Some((ask, in_bounds)) = (self.read)(blob) else { return Verdict::Drop(Reason::Rule(self.words.unread)) };
        if !in_bounds {
            return Verdict::Drop(Reason::Bounds);
        }
        if usize::from(from) > MAX_GUESTS || from == 0 {
            return Verdict::Drop(Reason::Rule(self.words.not_guest));
        }
        let mut at = self.lock();
        match ask {
            Ask::Arrive => {
                at.insert(from, table);
                Verdict::Accept
            }
            Ask::Leave => {
                if at.get(&from) == Some(&table) {
                    at.remove(&from);
                }
                Verdict::Accept
            }
            Ask::Act if at.get(&from) == Some(&table) => Verdict::Accept,
            Ask::Act => Verdict::Drop(Reason::Rule(self.words.not_at)),
        }
    }
}

/// [design: a guest's roulette is a bet change or two a second at most; a burst to walk
/// up, bet and spin.]
pub(super) const ROULETTE_RATE: Rate = Rate { burst: 16.0, per_sec: 6.0 };

fn read_roulette(blob: &[u8]) -> Option<(Ask, bool)> {
    use roulette::Intent;
    let i = Intent::decode(blob)?;
    let ask = match i {
        Intent::Arrive { .. } => Ask::Arrive,
        Intent::Leave => Ask::Leave,
        Intent::Bets(..) | Intent::Spin(_) => Ask::Act,
    };
    Some((ask, i.in_bounds()))
}

/// [design: a spin takes four seconds; a burst to sit and pull, then a few a second.]
pub(super) const SLOTS_RATE: Rate = Rate { burst: 8.0, per_sec: 3.0 };

fn read_slots(blob: &[u8]) -> Option<(Ask, bool)> {
    use slots::Intent;
    let i = Intent::decode(blob)?;
    let ask = match i {
        Intent::Arrive { .. } => Ask::Arrive,
        Intent::Leave => Ask::Leave,
        Intent::Spin { .. } => Ask::Act,
    };
    Some((ask, i.in_bounds()))
}

/// [design: a hand is a few choices a minute; a burst to walk up and choose.]
pub(super) const POKER_RATE: Rate = Rate { burst: 12.0, per_sec: 6.0 };

fn read_poker(blob: &[u8]) -> Option<(Ask, bool)> {
    use poker::Intent;
    let i = Intent::decode(blob)?;
    let ask = match i {
        Intent::Arrive { .. } => Ask::Arrive,
        Intent::Leave(_) => Ask::Leave,
        Intent::Act(_) => Ask::Act,
    };
    Some((ask, i.in_bounds()))
}

/// The rules for the casino games' asks, with their rates.
pub(super) fn register(a: &mut nvf_coop::action::Actions) {
    a.register(
        game::SLOTS,
        SLOTS_RATE,
        Box::new(Seated::new(read_slots, Words { unread: "slots: not a guest's ask", not_guest: "slots: not a guest", not_at: "slots: not at that machine" })),
    );
    a.register(
        game::POKER,
        POKER_RATE,
        Box::new(Seated::new(read_poker, Words { unread: "poker: not a guest's ask", not_guest: "poker: not a guest", not_at: "poker: not at that table" })),
    );
    a.register(
        game::ROULETTE,
        ROULETTE_RATE,
        Box::new(Seated::new(read_roulette, Words { unread: "roulette: not a guest's ask", not_guest: "roulette: not a guest", not_at: "roulette: not at that wheel" })),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use nvf_coop::action::{Action, Actions, ANYONE};
    use nvf_coop::guard::{Rule, Subject};
    use std::time::{Duration, Instant};

    fn rules() -> Actions {
        let mut a = Actions::default();
        register(&mut a);
        a
    }

    fn check(acts: &Actions, g: u8, from: u8, table: u32, blob: Vec<u8>, now: Instant) -> Verdict {
        let item = Action { game: g, from: ANYONE, table, blob }.encode().unwrap();
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: None, forms: None }, &Subject::Item(&item))
    }

    const T: u32 = 0x1234;

    mod roulette_asks {
        use super::*;
        use roulette::{Intent, Tell, Why};

        fn go(acts: &Actions, from: u8, table: u32, i: Intent, now: Instant) -> Verdict {
            check(acts, game::ROULETTE, from, table, i.encode(), now)
        }

        fn arrive() -> Intent {
            Intent::Arrive { visit: 1, casino: 7, min: 1, max: 100 }
        }

        const NOT_AT: Verdict = Verdict::Drop(Reason::Rule("roulette: not at that wheel"));

        #[test]
        fn a_guest_acts_only_at_the_wheel_it_walked_up_to() {
            let acts = rules();
            let now = Instant::now();
            let bets = Intent::Bets(0, vec![(1, 5)]);
            assert_eq!(go(&acts, 1, T, bets.clone(), now), NOT_AT, "before walking up");
            assert_eq!(go(&acts, 1, T, Intent::Spin(0), now), NOT_AT);
            assert_eq!(go(&acts, 1, T, arrive(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, bets.clone(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, Intent::Spin(0), now), Verdict::Accept);
            assert_eq!(go(&acts, 2, T, bets.clone(), now), NOT_AT, "another guest has not");
            assert_eq!(go(&acts, 1, 0x9999, bets.clone(), now), NOT_AT, "another wheel");
            assert_eq!(go(&acts, 1, 0x9999, arrive(), now), Verdict::Accept, "walking up elsewhere moves it");
            assert_eq!(go(&acts, 1, T, bets.clone(), now), NOT_AT);
            assert_eq!(go(&acts, 1, T, Intent::Leave, now), Verdict::Accept, "getting up from a wheel it is not at changes nothing");
            assert_eq!(go(&acts, 1, 0x9999, bets.clone(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, 0x9999, Intent::Leave, now), Verdict::Accept);
            assert_eq!(go(&acts, 1, 0x9999, bets, now), NOT_AT);
        }

        #[test]
        fn the_numbers_and_the_words_are_a_guests_own() {
            let acts = rules();
            let now = Instant::now();
            let bounds = Verdict::Drop(Reason::Bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { visit: 1, casino: 7, min: 0, max: 5 }, now), bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { visit: 1, casino: 7, min: 5, max: 1 }, now), bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { visit: 1, casino: 7, min: 1, max: u32::MAX }, now), bounds);
            assert_eq!(go(&acts, 1, T, arrive(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, Intent::Bets(0, vec![(200, 5)]), now), bounds, "no such point");
            assert_eq!(go(&acts, 1, T, Intent::Bets(0, vec![(1, 0)]), now), bounds, "a stake of nothing");
            assert_eq!(go(&acts, 1, T, Intent::Bets(0, vec![(1, u32::MAX)]), now), bounds);
            assert_eq!(go(&acts, 1, T, Intent::Bets(0, vec![(1, 5), (1, 5)]), now), bounds, "a point twice");
            let unread = Verdict::Drop(Reason::Rule("roulette: not a guest's ask"));
            assert_eq!(go(&acts, 1, T, Intent::Bets(0, (0..30).map(|p| (p, 1)).collect()), now), unread, "more bets than a player may show do not even parse");
            let acts = rules();
            let r = |b: Vec<u8>, now| check(&acts, game::ROULETTE, 1, T, b, now);
            assert_eq!(r(vec![], now), unread);
            assert_eq!(r(vec![9, 9], now), unread);
            let told = Tell::Refused { player: 1, visit: 1, why: Why::Full }.encode().unwrap();
            assert_eq!(r(told, now), unread, "the host's words are the host's");
            assert_eq!(r([Intent::Spin(0).encode(), vec![0]].concat(), now), unread, "trailing bytes");
        }

        #[test]
        fn a_guest_is_kept_to_a_rate_and_the_host_is_not_one() {
            let acts = rules();
            let now = Instant::now();
            assert_eq!(go(&acts, 1, T, arrive(), now), Verdict::Accept);
            let mut taken = 0;
            for _ in 0..60 {
                if go(&acts, 1, T, Intent::Bets(0, vec![(1, 5)]), now) == Verdict::Accept {
                    taken += 1;
                }
            }
            assert!((14..=17).contains(&taken), "a burst of sixteen, then none: {taken}");
            assert_eq!(go(&acts, 1, T, Intent::Spin(0), now + Duration::from_secs(1)), Verdict::Accept, "refilled");
            assert_eq!(go(&acts, 2, T, arrive(), now), Verdict::Accept, "each guest has its own");
            let not_guest = Verdict::Drop(Reason::Rule("roulette: not a guest"));
            assert_eq!(go(&acts, 0, T, arrive(), now), not_guest, "the host asks of itself, not over the wire");
            assert_eq!(go(&acts, 9, T, arrive(), now), not_guest, "no such player");
        }

        #[test]
        fn the_other_games_asks_are_not_this_ones() {
            let acts = rules();
            let now = Instant::now();
            assert_eq!(check(&acts, 99, 1, T, vec![1], now), Verdict::Drop(Reason::Rule("action of no known game")));
            // A blackjack walk-up under the roulette's byte is not a roulette ask.
            let bj = nvf_minigames::coop_tables::blackjack::Intent::Arrive { casino: 7, min: 5, max: 100, chips: 5 }.encode();
            assert_eq!(check(&acts, game::ROULETTE, 1, T, bj, now), Verdict::Drop(Reason::Rule("roulette: not a guest's ask")));
        }
    }

    mod slots_asks {
        use super::*;
        use slots::{Intent, Tell, View, Why};

        fn go(acts: &Actions, from: u8, table: u32, i: Intent, now: Instant) -> Verdict {
            check(acts, game::SLOTS, from, table, i.encode(), now)
        }

        fn sit() -> Intent {
            Intent::Arrive { casino: 7, min: 1, max: 75 }
        }

        const NOT_AT: Verdict = Verdict::Drop(Reason::Rule("slots: not at that machine"));

        #[test]
        fn a_guest_pulls_only_the_lever_of_the_machine_it_sat_at() {
            let acts = rules();
            let now = Instant::now();
            let pull = Intent::Spin { bet: 5, chips: 50 };
            assert_eq!(go(&acts, 1, T, pull, now), NOT_AT, "before sitting down");
            assert_eq!(go(&acts, 1, T, sit(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, pull, now), Verdict::Accept);
            assert_eq!(go(&acts, 2, T, pull, now), NOT_AT, "another guest is not there");
            assert_eq!(go(&acts, 1, 0x7777, pull, now), NOT_AT, "another machine");
            assert_eq!(go(&acts, 1, T, Intent::Leave, now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, pull, now), NOT_AT, "after getting up");
        }

        #[test]
        fn the_numbers_the_words_and_the_rate_are_checked() {
            let acts = rules();
            let now = Instant::now();
            let bounds = Verdict::Drop(Reason::Bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { casino: 7, min: 0, max: 5 }, now), bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { casino: 7, min: 9, max: 5 }, now), bounds);
            assert_eq!(go(&acts, 1, T, sit(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, Intent::Spin { bet: 0, chips: 5 }, now), bounds, "a bet of nothing");
            assert_eq!(go(&acts, 1, T, Intent::Spin { bet: u32::MAX, chips: 5 }, now), bounds);
            assert_eq!(go(&acts, 1, T, Intent::Spin { bet: 5, chips: u32::MAX }, now), bounds);
            let acts = rules();
            let unread = Verdict::Drop(Reason::Rule("slots: not a guest's ask"));
            assert_eq!(check(&acts, game::SLOTS, 1, T, vec![], now), unread);
            let told = Tell::State(View { casino: 7, player: Some(1), spins: 1, stops: [1, 2, 3], bet: 5 }).encode().unwrap();
            assert_eq!(check(&acts, game::SLOTS, 1, T, told, now), unread, "the stops are the host's to roll and tell");
            assert_eq!(check(&acts, game::SLOTS, 1, T, Tell::Refused { player: 1, why: Why::Busy }.encode().unwrap(), now), unread);
            assert_eq!(check(&acts, game::SLOTS, 1, T, [Intent::Leave.encode(), vec![0]].concat(), now), unread);
            let acts = rules();
            assert_eq!(go(&acts, 1, T, sit(), now), Verdict::Accept);
            let mut taken = 0;
            for _ in 0..40 {
                if go(&acts, 1, T, Intent::Spin { bet: 5, chips: 50 }, now) == Verdict::Accept {
                    taken += 1;
                }
            }
            assert!((6..=8).contains(&taken), "a burst of eight, then none: {taken}");
            assert_eq!(go(&acts, 1, T, Intent::Spin { bet: 5, chips: 50 }, now + Duration::from_secs(1)), Verdict::Accept, "refilled");
            let not_guest = Verdict::Drop(Reason::Rule("slots: not a guest"));
            assert_eq!(go(&acts, 0, T, sit(), now), not_guest);
            assert_eq!(go(&acts, 9, T, sit(), now), not_guest);
        }
    }

    mod poker_asks {
        use super::*;
        use poker::{Intent, Move, Start, Tell, View, Why};

        fn go(acts: &Actions, from: u8, table: u32, i: Intent, now: Instant) -> Verdict {
            check(acts, game::POKER, from, table, i.encode(), now)
        }

        fn walk_up() -> Intent {
            Intent::Arrive { casino: 0, buy_in: 150 }
        }

        const NOT_AT: Verdict = Verdict::Drop(Reason::Rule("poker: not at that table"));

        #[test]
        fn a_guest_chooses_only_at_the_table_it_walked_up_to() {
            let acts = rules();
            let now = Instant::now();
            let call = Intent::Act(Move::Call);
            assert_eq!(go(&acts, 1, T, call, now), NOT_AT, "before walking up");
            assert_eq!(go(&acts, 1, T, walk_up(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, call, now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, Intent::Act(Move::Raise(40)), now), Verdict::Accept);
            assert_eq!(go(&acts, 2, T, call, now), NOT_AT, "another guest has not");
            assert_eq!(go(&acts, 1, 0x5555, call, now), NOT_AT, "another table");
            assert_eq!(go(&acts, 1, 0x5555, walk_up(), now), Verdict::Accept, "walking up elsewhere moves it");
            assert_eq!(go(&acts, 1, T, call, now), NOT_AT);
            assert_eq!(go(&acts, 1, 0x5555, Intent::Leave(1), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, 0x5555, call, now), NOT_AT);
        }

        #[test]
        fn the_numbers_the_words_and_the_rate_are_checked() {
            let acts = rules();
            let now = Instant::now();
            let bounds = Verdict::Drop(Reason::Bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { casino: 0, buy_in: 0 }, now), bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { casino: 0, buy_in: u32::MAX }, now), bounds);
            assert_eq!(go(&acts, 1, T, Intent::Arrive { casino: 9, buy_in: 150 }, now), bounds, "no such casino");
            assert_eq!(go(&acts, 1, T, walk_up(), now), Verdict::Accept);
            assert_eq!(go(&acts, 1, T, Intent::Act(Move::Raise(u32::MAX)), now), bounds);
            let acts = rules();
            let unread = Verdict::Drop(Reason::Rule("poker: not a guest's ask"));
            assert_eq!(check(&acts, game::POKER, 1, T, vec![], now), unread);
            assert_eq!(check(&acts, game::POKER, 1, T, vec![2, 7, 0, 0, 0, 0], now), unread, "no such choice");
            let told = Tell::State(View { round: 1, casino: 0, start: None::<Start>, log: vec![], waiting: vec![] }).encode().unwrap();
            assert_eq!(check(&acts, game::POKER, 1, T, told, now), unread, "the deal is the host's to tell");
            assert_eq!(check(&acts, game::POKER, 1, T, Tell::Refused { player: 1, why: Why::Full }.encode().unwrap(), now), unread);
            assert_eq!(check(&acts, game::POKER, 1, T, Tell::Left { player: 1, request: 1 }.encode().unwrap(), now), unread);
            let acts = rules();
            assert_eq!(go(&acts, 1, T, walk_up(), now), Verdict::Accept);
            let mut taken = 0;
            for _ in 0..60 {
                if go(&acts, 1, T, Intent::Act(Move::Call), now) == Verdict::Accept {
                    taken += 1;
                }
            }
            assert!((10..=12).contains(&taken), "a burst of a dozen, then none: {taken}");
            assert_eq!(go(&acts, 1, T, Intent::Act(Move::Fold), now + Duration::from_secs(1)), Verdict::Accept, "refilled");
            let not_guest = Verdict::Drop(Reason::Rule("poker: not a guest"));
            assert_eq!(go(&acts, 0, T, walk_up(), now), not_guest);
            assert_eq!(go(&acts, 9, T, walk_up(), now), not_guest);
        }
    }
}
