//! The stake of a game between players (night pass 2026-11-11), agreed over the wire: the
//! NPC Caravan game's bet screen ([`fnv_game::caravan::Bet`]) made for two or more
//! players [design]. Caravan uses it first (`crate::caravan`); other player games reuse it.
//!
//! - Every stake starts at 0 caps, and Accept at 0 plays for nothing [design: all bets for all player games start at 0].
//! - Every game sends its caps when it opens. Accept stays dimmed until all of them are in,
//!   so no offer is more than any player holds. The most is what the poorest player holds,
//!   and Raise steps by a tenth of that.
//! - The leader (the inviter) proposes first. The others match the highest offer (Auto
//!   Match, then Accept), raise it and send that, or leave (declining costs nothing).
//! - The leader alone decides the stake: once its own last offer and every other player's
//!   equal the same value, it announces that value and each game takes it. With one
//!   authority, all games agree on the same stake even with three or more players, where
//!   offers cross on the wire.
//!
//! Who pays what is each game's: it moves only its own player's caps, so every inventory
//! agrees without one game touching another's.
//!
//! How a staked match ended is decided once, by the game that keeps the match ([`End`]);
//! every seat's game pays its own player by that word ([`End::pays`]) and never judges for
//! itself how a player went [design] (#5457).

use fnv_game::caravan::Bet;
use std::collections::BTreeMap;

/// Another player at the stake, as heard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Seat {
    pub funds: Option<u32>,
    /// Its last offer.
    pub offer: Option<u32>,
}

/// How a staked match ended [design] (#5457).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Won by these players: the pot is theirs, in equal parts.
    Won(Vec<u8>),
    /// These players left it: they lose their stakes to the others, in equal parts.
    Left(Vec<u8>),
    /// A player is gone without a word (its game stopped or started again, its link or the
    /// session ended). Its own game never paid, or pays itself back, so nobody takes its
    /// stake: each player takes its own back.
    Back,
}

impl End {
    /// The end with only the match's `seats` in it, each once. An end that then names nobody,
    /// or has every seat gone, gives every stake back: the caps paid never come to more than
    /// the pot, whatever the owner's game sent.
    pub fn among(self, seats: &[u8]) -> End {
        let named = |mut who: Vec<u8>| {
            who.retain(|p| seats.contains(p));
            who.sort_unstable();
            who.dedup();
            who
        };
        match self {
            End::Won(who) => Some(named(who)).filter(|w| !w.is_empty()).map_or(End::Back, End::Won),
            End::Left(who) => Some(named(who)).filter(|w| !w.is_empty() && w.len() < seats.len()).map_or(End::Back, End::Left),
            End::Back => End::Back,
        }
    }

    /// What player `me`'s game pays it out of a match of `n` players at `v` caps each.
    pub fn pays(&self, me: u8, v: u32, n: u32) -> u32 {
        match self {
            End::Won(w) if w.contains(&me) => v.saturating_mul(n) / w.len() as u32,
            End::Left(gone) if !gone.contains(&me) => left_share(v, n, gone.len() as u32),
            End::Won(_) | End::Left(_) => 0,
            End::Back => v,
        }
    }
}

/// What each player still in is paid when `gone` of the `n` left the staked match: its
/// own stake and an equal part of theirs (rounded down).
pub fn left_share(v: u32, n: u32, gone: u32) -> u32 {
    if gone >= n {
        return 0;
    }
    v.saturating_mul(n) / (n - gone)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stake {
    /// This player invited: it proposes first and decides the stake.
    pub leads: bool,
    /// The stake on the screen, not yet sent.
    pub mine: u32,
    /// This player's caps.
    pub funds: u32,
    /// The other players, by id.
    pub others: BTreeMap<u8, Seat>,
    /// This player's last offer sent.
    pub sent: Option<u32>,
    /// Every offer this player sent in this stake: the leader may agree to an earlier one
    /// while a later one is on its way.
    pub offers: Vec<u32>,
    pub agreed: Option<u32>,
}

impl Stake {
    pub fn new(leads: bool, funds: u32, others: impl IntoIterator<Item = u8>) -> Stake {
        Stake { leads, funds, others: others.into_iter().map(|id| (id, Seat::default())).collect(), ..Stake::default() }
    }

    /// The most the stake can be: what the poorest player holds (of those heard).
    pub fn max(&self) -> u32 {
        self.others.values().filter_map(|s| s.funds).fold(self.funds, u32::min)
    }

    /// A tenth of the most at a time [design], as the NPC game's tenth of the bid.
    pub fn step(&self) -> u32 {
        (self.max() / 10).max(1)
    }

    pub fn open(&self) -> bool {
        self.agreed.is_none()
    }

    /// The highest offer heard from the others.
    pub fn highest(&self) -> Option<u32> {
        self.others.values().filter_map(|s| s.offer).max()
    }

    pub fn can_raise(&self) -> bool {
        self.open() && self.mine < self.max()
    }

    pub fn raise(&mut self) -> bool {
        let before = self.mine;
        if self.open() {
            self.mine = self.mine.saturating_add(self.step()).min(self.max());
        }
        self.mine != before
    }

    /// Auto Match: the highest offer, or none yet (the leader) back to 0.
    pub fn can_match(&self) -> bool {
        self.open() && self.mine != self.matched()
    }

    fn matched(&self) -> u32 {
        self.highest().unwrap_or(0).min(self.max())
    }

    pub fn auto_match(&mut self) -> bool {
        let before = self.mine;
        if self.open() {
            self.mine = self.matched();
        }
        self.mine != before
    }

    /// Accept sends the stake on the screen once every player's caps are in: the leader at
    /// any time, the others once an offer came, and only at or above the highest offer
    /// (a lower stake is matched or raised first); never the same offer twice.
    pub fn can_accept(&self) -> bool {
        self.open() && self.others.values().all(|s| s.funds.is_some()) && self.highest().map_or(self.leads, |o| self.mine >= o) && self.sent != Some(self.mine) && self.mine <= self.max()
    }

    /// The offer to send, if Accept may be pressed. The leader may agree at once (see
    /// [`Stake::agreed`]; it then announces).
    pub fn accept(&mut self) -> Option<u32> {
        if !self.can_accept() {
            return None;
        }
        self.sent = Some(self.mine);
        if !self.offers.contains(&self.mine) {
            self.offers.push(self.mine);
        }
        self.decide();
        Some(self.mine)
    }

    /// Player `from`'s caps and its offer, when it made one; `agreed`: the leader's
    /// announcement of the stake.
    pub fn heard(&mut self, from: u8, funds: u32, offer: Option<u32>, agreed: bool) {
        let seat = self.others.entry(from).or_default();
        seat.funds = Some(funds);
        if offer.is_some() {
            seat.offer = offer;
        }
        if !self.open() {
            return;
        }
        // The announcement is the leader's decision, but only a stake this player itself
        // offered and every player can pay: anything else is just another offer [design: a
        // hostile leader cannot name a stake the others never put up].
        match offer.filter(|v| agreed && !self.leads && self.offers.contains(v) && *v <= self.max()) {
            Some(v) => self.take(v),
            None => {
                self.mine = self.mine.min(self.max());
                self.decide();
            }
        }
    }

    /// A player gone before the stake was agreed (the game may go on without it).
    pub fn left(&mut self, from: u8) {
        self.others.remove(&from);
        if self.open() {
            self.decide();
        }
    }

    /// The leader: agreed when its last offer and every other player's are the same.
    fn decide(&mut self) {
        if self.leads && self.sent.is_some() && !self.others.is_empty() && self.others.values().all(|s| s.offer == self.sent) && self.sent.is_some_and(|v| v <= self.max()) {
            let v = self.sent.unwrap_or(0);
            self.take(v);
        }
    }

    fn take(&mut self, v: u32) {
        self.agreed = Some(v);
        self.mine = v;
    }

    /// The bet screen's rows (the highest offer, this player's stake, its caps) and the
    /// pot, as the NPC game's [`Bet`]; the pot of two players (each game's own stake twice).
    pub fn as_bet(&self) -> Bet {
        Bet { bid: self.highest().unwrap_or(0), ante: self.agreed.unwrap_or(self.mine), funds: self.funds, opponent_funds: self.others.values().filter_map(|s| s.funds).min().unwrap_or(0) }
    }

    /// The seats of the match as the stake is agreed: a player that left before that, or that
    /// was never there, has no part in the pot.
    pub fn keep(&mut self, seat: impl Fn(u8) -> bool) {
        self.others.retain(|p, _| seat(*p));
    }

    /// Every seat at the stake, this player's (`me`) first.
    pub fn seats(&self, me: u8) -> Vec<u8> {
        std::iter::once(me).chain(self.others.keys().copied().filter(|p| *p != me)).collect()
    }

    /// The players at the stake, this one counted.
    pub fn players(&self) -> u32 {
        (self.others.len() as u32).saturating_add(1)
    }

    /// What every player puts in together, once agreed.
    pub fn pot(&self) -> u32 {
        self.agreed.unwrap_or(0).saturating_mul(self.players())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The games of players 0 (the leader), 1, 2 ... with these caps, every caps message
    /// passed.
    fn table(caps: &[u32]) -> Vec<Stake> {
        let ids: Vec<u8> = (0..caps.len() as u8).collect();
        let mut t: Vec<Stake> = caps.iter().enumerate().map(|(i, &c)| Stake::new(i == 0, c, ids.iter().copied().filter(|&j| j != i as u8))).collect();
        for i in 0..t.len() {
            for j in 0..t.len() {
                if i != j {
                    let f = t[i].funds;
                    t[j].heard(i as u8, f, None, false);
                }
            }
        }
        t
    }

    /// Player `from`'s offer to every other game (the leader's says when it agreed with it,
    /// as `caravan::pvp_bet` sends it); the leader's announcement after another's offer.
    fn send(t: &mut [Stake], from: usize, offer: Option<u32>) {
        let Some(o) = offer else { return };
        let (f, was) = (t[from].funds, t[0].agreed);
        let agreed = from == 0 && t[0].agreed.is_some();
        for j in (0..t.len()).filter(|&j| j != from) {
            t[j].heard(from as u8, f, Some(o), agreed);
        }
        if was.is_none() {
            if let Some(v) = t[0].agreed {
                let f0 = t[0].funds;
                for s in t.iter_mut().skip(1) {
                    s.heard(0, f0, Some(v), true);
                }
            }
        }
    }

    #[test]
    fn every_offer_sent_is_remembered() {
        // The leader may agree to the first while the second is on its way.
        let mut s = Stake::new(false, 500, [0]);
        s.heard(0, 500, Some(50), false);
        s.mine = 50;
        assert_eq!(s.accept(), Some(50));
        s.mine = 55;
        assert_eq!(s.accept(), Some(55));
        assert_eq!(s.offers, vec![50, 55]);
        assert_eq!(s.sent, Some(55));
    }

    #[test]
    fn the_leader_proposes_and_the_other_matches() {
        let mut t = table(&[300, 120]);
        assert_eq!(t[0].max(), 120, "the poorer player's caps");
        assert_eq!(t[0].mine, 0, "every stake starts at 0");
        assert!(!t[1].can_accept(), "the other waits for an offer");
        while t[0].mine < 50 {
            t[0].raise();
        }
        assert_eq!(t[0].mine, 60, "steps of a tenth of 120");
        let o = t[0].accept();
        assert_eq!((o, t[0].agreed), (Some(60), None));
        send(&mut t, 0, o);
        assert_eq!(t[1].as_bet().bid, 60);
        assert!(t[1].auto_match());
        let m = t[1].accept();
        send(&mut t, 1, m);
        assert_eq!((t[0].agreed, t[1].agreed), (Some(60), Some(60)), "the leader decides, the other takes it");
        assert_eq!(t[0].pot(), 120);
    }

    #[test]
    fn a_raise_goes_back_and_the_leader_matches_it() {
        let mut t = table(&[500, 500]);
        t[0].raise();
        let o = t[0].accept();
        send(&mut t, 0, o);
        t[1].auto_match();
        t[1].raise();
        let r = t[1].accept();
        send(&mut t, 1, r);
        assert_eq!((r, t[0].agreed), (Some(100), None), "a raise is a new offer");
        t[0].auto_match();
        let m = t[0].accept();
        assert_eq!(t[0].agreed, Some(100), "the leader matching the last offer decides");
        send(&mut t, 0, m);
        assert_eq!(t[1].agreed, Some(100));
        assert!(!t[1].can_raise() && !t[1].can_accept(), "settled");
    }

    #[test]
    fn nothing_staked_plays_for_nothing() {
        let mut t = table(&[0, 40]);
        assert!(!t[0].can_raise(), "no caps, no stake");
        let o = t[0].accept();
        assert_eq!(o, Some(0), "Accept at 0");
        send(&mut t, 0, o);
        assert!(!t[1].can_raise(), "nothing to raise past the poorer player's 0");
        let m = t[1].accept();
        send(&mut t, 1, m);
        assert_eq!((t[0].agreed, t[1].agreed), (Some(0), Some(0)));
        assert_eq!(t[0].pot(), 0);
    }

    #[test]
    fn three_players_agree_only_when_all_offers_meet() {
        let mut t = table(&[400, 200, 1000]);
        assert_eq!(t[2].max(), 200, "the poorest of three");
        t[0].raise();
        let o = t[0].accept();
        send(&mut t, 0, o);
        // Player 1 matches 20; player 2 raises to 40.
        t[1].auto_match();
        let a = t[1].accept();
        send(&mut t, 1, a);
        assert_eq!(t[0].agreed, None, "player 2 has not answered");
        t[2].auto_match();
        t[2].raise();
        let b = t[2].accept();
        send(&mut t, 2, b);
        assert_eq!(t[0].agreed, None, "20, 20 and 40 differ");
        t[0].auto_match();
        let c = t[0].accept();
        send(&mut t, 0, c);
        assert_eq!(t[0].agreed, None, "player 1 is still at 20");
        t[1].auto_match();
        let d = t[1].accept();
        send(&mut t, 1, d);
        assert!(t.iter().all(|s| s.agreed == Some(40)), "{t:?}");
        assert_eq!(t[1].pot(), 120);
    }

    #[test]
    fn a_player_gone_before_the_stake_is_dropped() {
        let mut t = table(&[100, 100, 100]);
        let o = t[0].accept();
        send(&mut t, 0, o);
        let a = t[1].accept();
        send(&mut t, 1, a);
        assert_eq!(t[0].agreed, None);
        t[0].left(2);
        assert_eq!(t[0].agreed, Some(0), "the two left agree");
    }

    #[test]
    fn an_announced_stake_the_player_never_offered_is_refused() {
        let mut t = table(&[500, 500]);
        t[1].heard(0, 500, Some(50), false);
        t[1].mine = 50;
        t[1].accept();
        // The leader names a stake this player never put up.
        t[1].heard(0, 500, Some(400), true);
        assert_eq!(t[1].agreed, None);
        // And the one it did offer is taken.
        t[1].heard(0, 500, Some(50), true);
        assert_eq!(t[1].agreed, Some(50));
    }

    #[test]
    fn a_stake_over_what_the_poorest_player_holds_is_never_agreed() {
        let mut t = table(&[500, 30]);
        t[1].offers.push(100);
        t[1].heard(0, 500, Some(100), true);
        assert_eq!(t[1].agreed, None, "100 is more than the 30 the poorer player holds");
        t[0].mine = 100;
        t[0].sent = Some(100);
        t[0].heard(1, 30, Some(100), false);
        assert_eq!(t[0].agreed, None, "the leader does not agree to it either");
    }

    #[test]
    fn the_stake_arithmetic_does_not_overflow() {
        let mut s = Stake::new(true, u32::MAX, [1, 2, 3]);
        s.heard(1, u32::MAX, None, false);
        s.heard(2, u32::MAX, None, false);
        s.heard(3, u32::MAX, None, false);
        s.mine = u32::MAX - 1;
        assert!(s.raise() || s.mine == u32::MAX);
        s.agreed = Some(u32::MAX);
        assert_eq!(s.pot(), u32::MAX);
        assert_eq!(End::Won(vec![0]).pays(0, u32::MAX, 4), u32::MAX);
        assert_eq!(left_share(u32::MAX, 4, 1), u32::MAX / 3);
    }

    #[test]
    fn a_win_pays_the_pot_and_a_leaver_loses_its_stake_to_the_rest() {
        let paid = |e: &End, n: u8, v: u32| (0..n).map(|p| e.pays(p, v, u32::from(n))).collect::<Vec<_>>();
        assert_eq!(paid(&End::Won(vec![1]), 2, 60), [0, 120]);
        assert_eq!(paid(&End::Won(vec![1, 3]), 4, 60), [0, 120, 0, 120], "two teams of two");
        assert_eq!(paid(&End::Left(vec![1]), 2, 60), [120, 0]);
        assert_eq!(paid(&End::Left(vec![2]), 3, 30), [45, 45, 0]);
        assert_eq!(End::Left(vec![0, 1]).pays(0, 60, 2), 0);
    }

    #[test]
    fn an_end_counts_each_seat_once_and_nobody_else() {
        let seats = [0, 1, 2];
        // Two made-up leavers would have paid each of three seats at 50 its 150.
        assert_eq!(End::Left(vec![200, 201]).among(&seats), End::Back);
        assert_eq!(End::Left(vec![1, 1, 200]).among(&seats), End::Left(vec![1]));
        assert_eq!(End::Left(vec![0, 1, 2]).among(&seats), End::Back, "nobody is left to share");
        assert_eq!(End::Won(vec![2, 2, 9]).among(&seats), End::Won(vec![2]));
        assert_eq!(End::Won(vec![9]).among(&seats), End::Back);
        let ids = [0, 1, 2, 200, 201];
        for a in ids {
            for b in ids {
                for end in [End::Won(vec![a, b]), End::Left(vec![a, b])] {
                    let end = end.among(&seats);
                    let paid: u32 = seats.iter().map(|p| end.pays(*p, 50, 3)).sum();
                    assert!(paid <= 150, "{end:?} pays {paid} out of 150");
                }
            }
        }
    }

    #[test]
    fn a_player_gone_before_the_stake_was_agreed_is_no_part_of_the_pot() {
        let mut s = Stake::new(false, 0, [0, 2]);
        assert_eq!(s.seats(1), [1, 0, 2]);
        s.keep(|p| [0, 1].contains(&p));
        assert_eq!((s.seats(1), s.players()), (vec![1, 0], 2));
    }

    #[test]
    fn a_player_gone_without_a_word_makes_no_caps_and_loses_none() {
        // Three or four at 50 with 100 each. The last one's game stopped: back from its
        // save it still has its 100, for it never paid.
        for n in [2u8, 3, 4] {
            let held: u32 = (0..n - 1).map(|p| 100 - 50 + End::Back.pays(p, 50, u32::from(n))).sum::<u32>() + 100;
            assert_eq!(held, 100 * u32::from(n), "{n} players");
        }
    }
}
