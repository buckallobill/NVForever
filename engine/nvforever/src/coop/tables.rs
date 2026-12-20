//! The host's checks on the guests' blackjack asks (`nvf_play::coop_tables::blackjack`,
//! docs/spec-notes/coop-shared-tables.md). The guard has parsed the action and kept its
//! size and rate; this adds what only the game knows, as the duels' checks do
//! (`super::social`):
//!
//! - the blob is one of the guest's asks ([`Intent`]), its numbers within the table's
//!   bounds ([`Intent::in_bounds`]); a table's own words (the state it tells) are the
//!   host's alone, so a guest sending one is refused;
//! - every ask but walking up names the table the guest walked up to (the host remembers
//!   one table for each player, [`Arrived`]), so a guest cannot act at a table it is not
//!   at;
//! - walking up and getting up are always taken (the game answers: no such casino, no
//!   place, nothing to leave).

use nvf_coop::action::GameRule;
use nvf_coop::guard::{Ctx, Rate, Reason, Verdict};
use nvf_coop::net::MAX_GUESTS;
use nvf_play::coop_tables::blackjack::Intent;
use nvf_play::coop_tables::game;
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

/// The table each guest last walked up to (one each: the players are few, so the whole is
/// bounded by [`MAX_GUESTS`]).
#[derive(Default)]
pub(super) struct Arrived(Mutex<BTreeMap<u8, u32>>);

impl Arrived {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<u8, u32>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// [design: a guest's hand is a few asks a second at most; a burst for walking up,
/// sitting and the first choice.]
pub(super) const RATE: Rate = Rate { burst: 12.0, per_sec: 6.0 };

impl GameRule for Arrived {
    fn check(&self, _: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        let Some(intent) = Intent::decode(blob) else { return Verdict::Drop(Reason::Rule("blackjack: not a guest's ask")) };
        if !intent.in_bounds() {
            return Verdict::Drop(Reason::Bounds);
        }
        if usize::from(from) > MAX_GUESTS || from == 0 {
            return Verdict::Drop(Reason::Rule("blackjack: not a guest"));
        }
        let mut at = self.lock();
        match intent {
            Intent::Arrive { .. } => {
                at.insert(from, table);
                Verdict::Accept
            }
            Intent::Leave => {
                if at.get(&from) == Some(&table) {
                    at.remove(&from);
                }
                Verdict::Accept
            }
            _ if at.get(&from) == Some(&table) => Verdict::Accept,
            _ => Verdict::Drop(Reason::Rule("blackjack: not at that table")),
        }
    }
}

/// The rule for [`game::BLACKJACK`], with its rate.
pub(super) fn register(a: &mut nvf_coop::action::Actions) {
    a.register(game::BLACKJACK, RATE, Box::new(Arrived::default()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_game::blackjack::Action as Move;
    use nvf_coop::action::{Action, Actions, ANYONE};
    use nvf_coop::guard::{Rule, Subject};
    use nvf_play::coop_tables::blackjack::{Tell, Why};
    use std::time::{Duration, Instant};

    fn rules() -> Actions {
        let mut a = Actions::default();
        register(&mut a);
        a
    }

    fn check(acts: &Actions, from: u8, table: u32, blob: Vec<u8>, now: Instant) -> Verdict {
        let item = Action { game: game::BLACKJACK, from: ANYONE, table, blob }.encode().unwrap();
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: None, forms: None }, &Subject::Item(&item))
    }

    const T: u32 = 0x1234;
    const NOT_AT: Verdict = Verdict::Drop(Reason::Rule("blackjack: not at that table"));

    fn arrive() -> Vec<u8> {
        Intent::Arrive { casino: 7, min: 5, max: 100, chips: 50 }.encode()
    }

    #[test]
    fn a_guest_acts_only_at_the_table_it_walked_up_to() {
        let acts = rules();
        let now = Instant::now();
        let deal = Intent::Deal { chips: 50 }.encode();
        assert_eq!(check(&acts, 1, T, deal.clone(), now), NOT_AT, "before walking up");
        assert_eq!(check(&acts, 1, T, arrive(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, T, deal.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 2, T, deal.clone(), now), NOT_AT, "another guest has not");
        assert_eq!(check(&acts, 1, 0x9999, deal.clone(), now), NOT_AT, "another table");
        // Walking up elsewhere moves it.
        assert_eq!(check(&acts, 1, 0x9999, arrive(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, T, deal.clone(), now), NOT_AT);
        // Getting up from a table it is not at changes nothing; getting up from the one it is at ends it.
        assert_eq!(check(&acts, 1, T, Intent::Leave.encode(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, 0x9999, deal.clone(), now), Verdict::Accept, "still at the second");
        assert_eq!(check(&acts, 1, 0x9999, Intent::Leave.encode(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, 0x9999, deal, now), NOT_AT);
    }

    #[test]
    fn the_numbers_and_the_words_are_a_guests_own() {
        let acts = rules();
        let now = Instant::now();
        let bounds = Verdict::Drop(Reason::Bounds);
        assert_eq!(check(&acts, 1, T, Intent::Arrive { casino: 7, min: 0, max: 5, chips: 1 }.encode(), now), bounds);
        assert_eq!(check(&acts, 1, T, Intent::Arrive { casino: 7, min: 5, max: 1, chips: 1 }.encode(), now), bounds);
        assert_eq!(check(&acts, 1, T, Intent::Arrive { casino: 7, min: 1, max: u32::MAX, chips: 1 }.encode(), now), bounds);
        assert_eq!(check(&acts, 1, T, arrive(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, T, Intent::Seat { bet: u32::MAX, chips: 5 }.encode(), now), bounds);
        assert_eq!(check(&acts, 1, T, Intent::Act { action: Move::Hit, chips: u32::MAX }.encode(), now), bounds);
        let unread = Verdict::Drop(Reason::Rule("blackjack: not a guest's ask"));
        assert_eq!(check(&acts, 1, T, vec![], now), unread);
        assert_eq!(check(&acts, 1, T, vec![4, 9, 0, 0, 0, 0], now), unread, "no such choice");
        let refused = Tell::Refused { player: 1, why: Why::Chips }.encode().unwrap();
        assert_eq!(check(&acts, 1, T, refused, now), unread, "the host's words are the host's");
        assert_eq!(check(&acts, 1, T, [Intent::Leave.encode(), vec![0]].concat(), now), unread, "trailing bytes");
    }

    #[test]
    fn a_guest_is_kept_to_a_rate_and_the_host_is_not_one() {
        let acts = rules();
        let now = Instant::now();
        let seat = Intent::Seat { bet: 5, chips: 50 }.encode();
        assert_eq!(check(&acts, 1, T, arrive(), now), Verdict::Accept);
        let mut taken = 0;
        for _ in 0..40 {
            if check(&acts, 1, T, seat.clone(), now) == Verdict::Accept {
                taken += 1;
            }
        }
        assert!((10..=13).contains(&taken), "a burst of a dozen, then none: {taken}");
        assert_eq!(check(&acts, 1, T, seat.clone(), now + Duration::from_secs(1)), Verdict::Accept, "refilled");
        assert_eq!(check(&acts, 2, T, arrive(), now), Verdict::Accept, "each guest has its own");
        assert_eq!(check(&acts, 0, T, arrive(), now), Verdict::Drop(Reason::Rule("blackjack: not a guest")), "the host asks of itself, not over the wire");
        assert_eq!(check(&acts, 9, T, arrive(), now), Verdict::Drop(Reason::Rule("blackjack: not a guest")), "no such player");
    }
}
