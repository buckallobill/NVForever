//! The stake of a game between two players, agreed over the wire [design]: the bet screen
//! of the Caravan game against a character ([`fnv_game::caravan::Bet`]) made for a game
//! between players. Caravan uses it first (`crate::caravan`).
//!
//! - Every stake starts at 0 caps, and Accept at 0 plays for nothing: nobody has to bet.
//! - Each game sends its player's caps when it opens. Accept stays dimmed until the other's
//!   are in, so no offer is more than either player holds. The most is what the poorer
//!   player holds, and Raise steps by a tenth of that.
//! - The inviter (the leader) proposes first. The other player matches its offer (Auto
//!   Match, then Accept), raises it and sends that, or leaves (declining costs nothing).
//! - The leader alone decides the stake: once its last offer and the other player's are the
//!   same, it announces that value and the other game takes it. One authority keeps both
//!   games on the same stake even when offers cross on the wire.
//!
//! Who pays what is each game's: it moves only its own player's caps, so both inventories
//! agree without one game touching the other's.

use fnv_game::caravan::Bet;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stake {
    /// This player invited: it proposes first and decides the stake.
    pub leads: bool,
    /// The stake on the screen, not yet sent.
    pub mine: u32,
    /// This player's caps.
    pub funds: u32,
    /// The other player's caps, once heard.
    pub other_funds: Option<u32>,
    /// The other player's last offer.
    pub theirs: Option<u32>,
    /// This player's last offer sent.
    pub sent: Option<u32>,
    /// Every offer this player has sent: the only stakes the leader's announcement may name.
    offered: Vec<u32>,
    pub agreed: Option<u32>,
}

impl Stake {
    pub fn new(leads: bool, funds: u32) -> Stake {
        Stake { leads, funds, ..Stake::default() }
    }

    /// The most the stake can be: what the poorer player holds (the other's, once heard).
    pub fn max(&self) -> u32 {
        self.other_funds.map_or(self.funds, |o| o.min(self.funds))
    }

    /// A tenth of the most at a time [design], as the character game's tenth of the bid.
    pub fn step(&self) -> u32 {
        (self.max() / 10).max(1)
    }

    pub fn open(&self) -> bool {
        self.agreed.is_none()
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

    /// Auto Match: the other's offer, or none yet (the leader) back to 0.
    fn matched(&self) -> u32 {
        self.theirs.unwrap_or(0).min(self.max())
    }

    pub fn can_match(&self) -> bool {
        self.open() && self.mine != self.matched()
    }

    pub fn auto_match(&mut self) -> bool {
        let before = self.mine;
        if self.open() {
            self.mine = self.matched();
        }
        self.mine != before
    }

    /// Accept sends the stake on the screen once the other's caps are in: the leader at any
    /// time, the other once an offer came, and only at or above that offer (a lower stake
    /// is matched or raised first); never the same offer twice.
    pub fn can_accept(&self) -> bool {
        self.open() && self.other_funds.is_some() && self.theirs.map_or(self.leads, |o| self.mine >= o) && self.sent != Some(self.mine) && self.mine <= self.max()
    }

    /// The offer to send, if Accept may be pressed. The leader may agree at once, when the
    /// stake it offers is the one already offered to it (see [`Stake::agreed`]).
    pub fn accept(&mut self) -> Option<u32> {
        if !self.can_accept() {
            return None;
        }
        self.sent = Some(self.mine);
        if !self.offered.contains(&self.mine) {
            self.offered.push(self.mine);
        }
        self.decide();
        Some(self.mine)
    }

    /// The other player's caps and its offer, when it made one; `agreed`: the leader's
    /// announcement of the stake (taken by the other player only).
    pub fn heard(&mut self, funds: u32, offer: Option<u32>, agreed: bool) {
        self.other_funds = Some(funds);
        if offer.is_some() {
            self.theirs = offer;
        }
        if !self.open() {
            return;
        }
        // The announcement is the leader's decision, but only a stake this player itself
        // offered and both can pay: anything else is just another offer [design: a hostile
        // leader cannot name a stake the other never put up].
        match offer.filter(|v| agreed && !self.leads && self.offered.contains(v) && *v <= self.max()) {
            Some(v) => self.take(v),
            None => {
                self.mine = self.mine.min(self.max());
                self.decide();
            }
        }
    }

    /// The leader: agreed when its last offer and the other's are the same.
    fn decide(&mut self) {
        if let Some(v) = self.sent.filter(|&v| self.leads && self.theirs == Some(v) && v <= self.max()) {
            self.take(v);
        }
    }

    fn take(&mut self, v: u32) {
        self.agreed = Some(v);
        self.mine = v;
    }

    /// The bet screen's rows (the other's offer, this player's stake, its caps) as the
    /// character game's [`Bet`].
    pub fn as_bet(&self) -> Bet {
        Bet { bid: self.theirs.unwrap_or(0), ante: self.agreed.unwrap_or(self.mine), funds: self.funds, opponent_funds: self.other_funds.unwrap_or(0) }
    }

    /// What both players put in together, once agreed.
    pub fn pot(&self) -> u32 {
        self.agreed.unwrap_or(0).saturating_mul(2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two games' stakes (the leader's first), each having heard the other's caps.
    fn pair(lead: u32, other: u32) -> [Stake; 2] {
        let mut t = [Stake::new(true, lead), Stake::new(false, other)];
        let (a, b) = (t[0].funds, t[1].funds);
        t[0].heard(b, None, false);
        t[1].heard(a, None, false);
        t
    }

    /// Player `from`'s offer to the other game, as `crate::caravan::pvp_bet` sends it (the
    /// leader's says so when its own game agreed); the leader's announcement after the
    /// other's offer it agreed with.
    fn send(t: &mut [Stake; 2], from: usize, offer: Option<u32>) {
        let Some(o) = offer else { return };
        let (f, was) = (t[from].funds, t[0].agreed);
        let agreed = from == 0 && was.is_some();
        t[1 - from].heard(f, Some(o), agreed);
        if from == 1 && was.is_none() {
            if let Some(v) = t[0].agreed {
                let f0 = t[0].funds;
                t[1].heard(f0, Some(v), true);
            }
        }
    }

    #[test]
    fn every_stake_starts_at_nothing_and_nothing_can_be_played_for() {
        let mut t = pair(300, 120);
        assert_eq!((t[0].mine, t[1].mine), (0, 0));
        assert_eq!(t[0].as_bet().ante, 0);
        assert_eq!(t[0].accept(), Some(0), "the leader accepts 0 at once");
        send(&mut t, 0, Some(0));
        assert!(t[1].can_accept() && !t[1].can_match() && t[1].can_raise(), "the other may match 0, or raise");
        let m = t[1].accept();
        send(&mut t, 1, m);
        assert_eq!((t[0].agreed, t[1].agreed), (Some(0), Some(0)));
        assert_eq!((t[0].pot(), t[1].pot()), (0, 0), "a game with no pot");
    }

    #[test]
    fn the_leader_proposes_and_the_other_matches() {
        let mut t = pair(300, 120);
        assert_eq!(t[0].max(), 120, "the poorer player's caps");
        assert_eq!(t[1].max(), 120);
        assert!(!t[1].can_accept(), "the other waits for an offer");
        while t[0].mine < 50 {
            t[0].raise();
        }
        assert_eq!(t[0].mine, 60, "steps of a tenth of 120");
        let o = t[0].accept();
        assert_eq!((o, t[0].agreed), (Some(60), None));
        assert!(!t[0].can_accept(), "the same offer is not sent twice");
        send(&mut t, 0, o);
        assert_eq!(t[1].as_bet().bid, 60);
        assert!(t[1].can_match() && !t[1].can_accept(), "below the offer: match or raise first");
        assert!(t[1].auto_match());
        let m = t[1].accept();
        send(&mut t, 1, m);
        assert_eq!((t[0].agreed, t[1].agreed), (Some(60), Some(60)), "the leader decides, the other takes it");
        assert_eq!(t[0].pot(), 120);
        assert!(!t[1].can_raise() && !t[1].can_accept() && !t[1].can_match(), "settled");
    }

    #[test]
    fn a_raise_goes_back_and_the_leader_matches_it() {
        let mut t = pair(500, 500);
        t[0].raise();
        let o = t[0].accept();
        send(&mut t, 0, o);
        t[1].auto_match();
        t[1].raise();
        let r = t[1].accept();
        send(&mut t, 1, r);
        assert_eq!((r, t[0].agreed), (Some(100), None), "a raise is a new offer");
        assert!(!t[0].can_accept(), "below the raise: match it first");
        t[0].auto_match();
        let m = t[0].accept();
        assert_eq!(t[0].agreed, Some(100), "the leader matching the last offer decides");
        send(&mut t, 0, m);
        assert_eq!(t[1].agreed, Some(100));
    }

    #[test]
    fn nobody_can_stake_more_than_the_poorer_player_holds() {
        let t = pair(0, 40);
        assert!(!t[0].can_raise() && !t[1].can_raise(), "no caps, no stake");
        assert_eq!(t[1].max(), 0);
        let mut t = pair(1_000, 25);
        for _ in 0..40 {
            t[0].raise();
        }
        assert_eq!(t[0].mine, 25, "capped at the other's caps");
        assert_eq!(t[0].step(), 2);
        // The other's caps arrive late: nothing is accepted before, and a stake already on
        // the screen comes down to what both hold.
        let mut late = Stake::new(true, 100);
        assert!(!late.can_accept(), "the other's caps are not in");
        late.mine = 100;
        late.heard(30, None, false);
        assert_eq!(late.mine, 30);
    }

    #[test]
    fn only_the_leader_decides() {
        let mut t = pair(100, 100);
        // The other's game hears an offer without the announcement: it only has an offer.
        t[1].heard(100, Some(40), false);
        assert_eq!(t[1].agreed, None);
        assert_eq!(t[1].as_bet().bid, 40);
        // An announcement of the leader's is taken by the other, and by nobody else.
        t[1].mine = 40;
        assert_eq!(t[1].accept(), Some(40));
        t[1].heard(100, Some(40), true);
        assert_eq!(t[1].agreed, Some(40));
        let mut l = Stake::new(true, 100);
        l.heard(100, Some(40), true);
        assert_eq!(l.agreed, None, "the leader decides, whatever is announced to it");
    }

    #[test]
    fn an_announced_stake_the_player_never_offered_is_refused() {
        let mut t = pair(500, 500);
        t[1].theirs = Some(0);
        t[1].mine = 40;
        assert_eq!(t[1].accept(), Some(40));
        // A hostile leader names another stake, one above both players' caps, or one the
        // player never put up: each is only an offer, and nothing is agreed.
        for v in [41, 0, 500, 100_000, u32::MAX] {
            t[1].heard(500, Some(v), true);
            assert_eq!(t[1].agreed, None, "{v} was never offered");
        }
        // An old offer of the player's own is fine, as long as both can pay it.
        t[1].theirs = Some(0);
        t[1].mine = 60;
        assert_eq!(t[1].accept(), Some(60));
        t[1].heard(500, Some(40), true);
        assert_eq!(t[1].agreed, Some(40));
    }

    #[test]
    fn a_stake_over_what_the_poorer_player_holds_is_never_agreed() {
        let mut t = pair(500, 500);
        t[1].theirs = Some(0);
        t[1].mine = 400;
        assert_eq!(t[1].accept(), Some(400));
        t[1].heard(100, Some(400), true);
        assert_eq!(t[1].agreed, None, "the leader now says it holds 100");
        // The leader's own offer that no longer fits is not agreed either.
        let mut l = Stake::new(true, 500);
        l.heard(500, None, false);
        l.mine = 300;
        assert_eq!(l.accept(), Some(300));
        l.heard(50, Some(300), false);
        assert_eq!(l.agreed, None);
    }

    #[test]
    fn the_stake_arithmetic_does_not_overflow() {
        let mut huge = Stake::new(true, u32::MAX);
        huge.heard(u32::MAX, None, false);
        huge.mine = u32::MAX - 1;
        assert!(huge.raise());
        assert_eq!(huge.mine, u32::MAX);
        huge.agreed = Some(u32::MAX);
        assert_eq!(huge.pot(), u32::MAX, "saturates, never wraps");
    }
}
