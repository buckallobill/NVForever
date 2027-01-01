//! Blackjack at the casinos' tables (docs/spec-notes/blackjack.md): the casino records
//! (CSNO), the shoe, the hands, a round's choices, the dealer's play and the paying out;
//! the player's earnings per casino and the winnings levels the casinos' scripts read. The
//! engine draws the table and moves the chips (nvf-minigames `blackjack`).

use crate::casino::Feel;
use crate::game::Game;
use fnv_sim::FormId;

pub use crate::casino::{add_earnings, bans_at_max, opening, winnings_level, CasinoDef, Closed};

use rand_chacha::ChaCha8Rng;
use rand_core::RngCore;

pub mod shared;

/// The help message shown the first time the menu opens (blackjack.md §5) [observed:
/// FalloutNV.esm MESG `HelpBlackjack`, flags Message Box and Auto Display].
pub const HELP_MESSAGE: FormId = FormId(0x0017_2094);
/// The menu's code to scripts (blackjack.md §1) [documented: GECK wiki MenuMode /
/// `fnv_ui::value::MENU_CLASSES`, `BlackJackMenu = 1081`].
pub const MENU_CODE: u16 = 1081;
/// The most cards a hand can hold on the table: the models have seven places
/// (`Hand1_01`–`07`, `Dealer_01`–`07`) [observed].
pub const MAX_CARDS: usize = 7;

/// How many cards Luck looks at for each card of the side it favors (casino-luck.md §6):
/// one for each level between Luck and 5. So from 4 to 6 the cards fall as they come.
pub fn luck_looks_at(luck: u8) -> usize {
    usize::from(luck.clamp(1, 10).abs_diff(crate::casino::LUCK_DEFAULT as u8)).max(1)
}

/// The hand total from which Luck looks for a better card: below it, and for a first card,
/// the cards fall as they come (casino-luck.md §6).
pub const LUCK_FROM_TOTAL: u32 = 4;

/// How good a card is for a hand, as Luck sees it (casino-luck.md §6), best last. An ace
/// counts 11 where it fits, and one already in the hand stays 11 here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Worth {
    Over,
    /// Every other total, 16 with an ace counted 11 too.
    Other,
    Sixteen,
    Seventeen,
    Ten,
    Eleven,
    /// 18 to 21.
    High(u32),
}

pub fn worth(hand: &[Card], card: Card) -> Worth {
    let (before, soft) = total(hand);
    let eleven = card.rank() == 1 && before + 11 <= 21;
    match before + if eleven { 11 } else { card.points() } {
        22.. => Worth::Over,
        t @ 18.. => Worth::High(t),
        17 => Worth::Seventeen,
        11 => Worth::Eleven,
        10 => Worth::Ten,
        16 if !(soft || eleven) => Worth::Sixteen,
        _ => Worth::Other,
    }
}

/// A card: rank 1 (ace) to 13 (king), suit 0 to 3 (clubs, diamonds, hearts, spades).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Card(pub u8);

impl Card {
    pub fn new(rank: u8, suit: u8) -> Card {
        debug_assert!((1..=13).contains(&rank) && suit < 4);
        Card(suit * 13 + rank - 1)
    }

    pub fn rank(self) -> u8 {
        self.0 % 13 + 1
    }

    pub fn suit(self) -> u8 {
        self.0 / 13
    }

    /// Its count: 2 to 10 their number, faces 10, an ace 1 (11 is the hand's choice).
    pub fn points(self) -> u32 {
        (self.rank() as u32).min(10)
    }

    /// `h01` (ace of hearts) to `s13` (king of spades), as in the card pictures' names.
    pub fn texture_code(self) -> String {
        format!("{}{:02}", ['c', 'd', 'h', 's'][self.suit() as usize], self.rank())
    }

    /// `"Ah"`, `"10s"`, `"Kd"`: for the log and the tests.
    pub fn short(self) -> String {
        let r = match self.rank() {
            1 => "A".to_string(),
            11 => "J".into(),
            12 => "Q".into(),
            13 => "K".into(),
            n => n.to_string(),
        };
        format!("{r}{}", ['c', 'd', 'h', 's'][self.suit() as usize])
    }

    pub fn parse(s: &str) -> Option<Card> {
        let (r, su) = s.split_at(s.len().checked_sub(1)?);
        let rank = match r {
            "A" | "a" => 1,
            "J" | "j" => 11,
            "Q" | "q" => 12,
            "K" | "k" => 13,
            "T" | "t" => 10,
            n => n.parse().ok().filter(|n| (2..=10).contains(n))?,
        };
        let suit = "cdhs".find(su)? as u8;
        Some(Card::new(rank, suit))
    }
}

/// A hand's total and whether an ace counts 11 in it (soft).
pub fn total(cards: &[Card]) -> (u32, bool) {
    let hard: u32 = cards.iter().map(|c| c.points()).sum();
    if cards.iter().any(|c| c.rank() == 1) && hard + 10 <= 21 {
        (hard + 10, true)
    } else {
        (hard, false)
    }
}

/// An ace and a ten-card as a hand's first two.
pub fn natural(cards: &[Card]) -> bool {
    cards.len() == 2 && total(cards).0 == 21
}

/// The cards to deal from: the casino's decks, shuffled again once the casino's share of
/// it is dealt (checked between rounds; blackjack.md §3).
#[derive(Debug, Clone)]
pub struct Shoe {
    cards: Vec<Card>,
    next: usize,
    share: f32,
    /// Cards to deal first, before the shuffled ones (the test aid).
    stacked: Vec<Card>,
    /// The last card drawn came from `stacked` (not to be drawn again for Luck).
    last_stacked: bool,
}

impl Shoe {
    pub fn new(decks: u32, share: f32, rng: &mut ChaCha8Rng) -> Shoe {
        let decks = decks.max(1);
        let mut s = Shoe { cards: (0..decks).flat_map(|_| (0..52).map(Card)).collect(), next: 0, share, stacked: Vec::new(), last_stacked: false };
        s.shuffle(rng);
        s
    }

    pub fn shuffle(&mut self, rng: &mut ChaCha8Rng) {
        for i in (1..self.cards.len()).rev() {
            let j = (rng.next_u32() as usize) % (i + 1);
            self.cards.swap(i, j);
        }
        self.next = 0;
    }

    /// Whether the casino's share has been dealt (a share of 0 or less: never; 1 or more:
    /// when the shoe is empty).
    pub fn due(&self) -> bool {
        self.share > 0.0 && self.next as f32 >= self.share.min(1.0) * self.cards.len() as f32
    }

    pub fn len(&self) -> usize {
        self.cards.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cards.is_empty()
    }

    pub fn dealt(&self) -> usize {
        self.next
    }

    /// Cards that come out next, in order (the test aid).
    pub fn stack(&mut self, cards: &[Card]) {
        self.stacked.extend(cards.iter().rev());
    }

    pub fn clear_stack(&mut self) {
        self.stacked.clear();
    }

    pub fn draw(&mut self, rng: &mut ChaCha8Rng) -> Card {
        if let Some(c) = self.stacked.pop() {
            self.last_stacked = true;
            return c;
        }
        self.last_stacked = false;
        if self.next >= self.cards.len() {
            self.shuffle(rng);
        }
        self.next += 1;
        self.cards[self.next - 1]
    }

    /// Luck looks at `looks` cards, the one just drawn and others picked at random among it
    /// and those not yet dealt, and the best of them for `hand` comes out (casino-luck.md
    /// §6): the shoe keeps its cards. The card, with what it is worth, when it is a better
    /// one than the one drawn. None too when that one came from the stack.
    pub fn best_of(&mut self, looks: usize, hand: &[Card], rng: &mut ChaCha8Rng) -> Option<(Card, Worth)> {
        if self.last_stacked || self.next == 0 {
            return None;
        }
        let at = self.next - 1;
        let mut best = (worth(hand, self.cards[at]), at);
        for _ in 1..looks {
            let i = at + rng.next_u32() as usize % (self.cards.len() - at);
            let w = worth(hand, self.cards[i]);
            if w > best.0 {
                best = (w, i);
            }
        }
        (best.1 != at).then(|| {
            self.cards.swap(at, best.1);
            (self.cards[at], best.0)
        })
    }
}

/// How a hand ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A natural, paid at the payout ratio.
    Blackjack,
    Win,
    Push,
    Lose,
    Bust,
    Surrendered,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Blackjack => "blackjack",
            Outcome::Win => "win",
            Outcome::Push => "push",
            Outcome::Lose => "lose",
            Outcome::Bust => "bust",
            Outcome::Surrendered => "surrendered",
        }
    }
}

/// One of the player's hands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hand {
    pub cards: Vec<Card>,
    pub bet: u32,
    pub doubled: bool,
    /// Made by a split (a natural in it counts as 21, not blackjack).
    pub from_split: bool,
    pub stood: bool,
    pub surrendered: bool,
    pub outcome: Option<Outcome>,
    /// Chips paid back for it, its bet included.
    pub paid: u32,
}

impl Hand {
    pub fn total(&self) -> (u32, bool) {
        total(&self.cards)
    }

    pub fn bust(&self) -> bool {
        self.total().0 > 21
    }

    /// Done: stood, bust, surrendered, or 21.
    pub fn done(&self) -> bool {
        self.stood || self.surrendered || self.total().0 >= 21
    }

    fn natural(&self) -> bool {
        !self.from_split && natural(&self.cards)
    }
}

/// Where a round is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Between rounds: the bet is set, then Deal.
    Betting,
    /// The player plays the active hand.
    Playing,
    /// The round is settled; the cards stay until the next deal.
    Over,
}

/// The player's choices in a round (the menu's play buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Hit,
    Stay,
    Double,
    Split,
    Switch,
    Surrender,
}

impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Action::Hit => "hit",
            Action::Stay => "stay",
            Action::Double => "double down",
            Action::Split => "split",
            Action::Switch => "switch hands",
            Action::Surrender => "surrender",
        }
    }
}

/// Which choices the active hand has now, and the chips each takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Legal {
    pub hit: bool,
    pub stay: bool,
    pub double: bool,
    pub split: bool,
    pub switch: bool,
    pub surrender: bool,
}

impl Legal {
    pub fn allows(&self, a: Action) -> bool {
        match a {
            Action::Hit => self.hit,
            Action::Stay => self.stay,
            Action::Double => self.double,
            Action::Split => self.split,
            Action::Switch => self.switch,
            Action::Surrender => self.surrender,
        }
    }
}

/// Whose card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seat {
    /// The player's hand (0, or 1 after a split).
    Hand(usize),
    Dealer,
}

/// What happened, in order, for the screen, the sounds and the log.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Shuffled,
    /// A card dealt: to whom, its place in that hand (0-based), face up or not.
    Card { seat: Seat, index: usize, card: Card, up: bool },
    /// A hand split: its second card moved to hand 1.
    Split,
    /// The dealer's hole card turned over.
    Reveal(Card),
    /// The player moved to another hand.
    Active(usize),
    /// A hand ended early (bust, surrendered).
    HandOver { hand: usize, outcome: Outcome },
    /// The round paid out: each hand's outcome and chips back, the dealer's total, and the
    /// player's net (chips back less chips staked).
    Settled { outcomes: Vec<(Outcome, u32)>, dealer: u32, net: i64 },
}

/// Why a choice was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotNow,
    /// Not enough chips for the bet (or for doubling or splitting it).
    Chips,
    /// The bet outside the table's limits.
    Limits,
}

/// The table's rules for a game (the casino's, with the menu call's limits).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    pub min_bet: u32,
    pub max_bet: u32,
    pub payout: f32,
    pub stay_soft17: bool,
}

/// A game at the table.
#[derive(Debug, Clone)]
pub struct Table {
    pub rules: Rules,
    pub shoe: Shoe,
    pub phase: Phase,
    pub hands: Vec<Hand>,
    pub active: usize,
    pub dealer: Vec<Card>,
    pub hole_shown: bool,
    pub rounds: u32,
    /// A seat of a shared table (`shared`): when its hands are done the round waits for
    /// the dealer's turn, which [`Table::settle`] takes once every seat is done [design].
    pub hold_dealer: bool,
    /// Every hand is done and the dealer's turn has not come (shared table only).
    pub waiting: bool,
    /// The player's Luck level (`crate::casino::luck_level`, casino-luck.md §6): from 7 the
    /// cards favor the player, up to 3 the dealer. 5 (the default, and a shared table's)
    /// plays straight, as 4 and 6 do.
    pub luck: u8,
    /// The seats Luck helped in a way it speaks of (for [`Table::feel`]).
    helped: Vec<Seat>,
    rng: ChaCha8Rng,
}

impl Table {
    pub fn new(rules: Rules, decks: u32, share: f32, mut rng: ChaCha8Rng) -> Table {
        let shoe = Shoe::new(decks, share, &mut rng);
        Table { rules, shoe, phase: Phase::Betting, hands: Vec::new(), active: 0, dealer: Vec::new(), hole_shown: false, rounds: 0, hold_dealer: false, waiting: false, luck: crate::casino::LUCK_DEFAULT as u8, helped: Vec::new(), rng }
    }

    /// The bet one step up or down from `bet` (blackjack.md §5: 1 under 10, 5 under 50, 25
    /// from there [design]), within the table's limits and `chips`.
    pub fn step_bet(&self, bet: u32, up: bool, chips: u32) -> u32 {
        let step = |b: u32| if b < 10 { 1 } else if b < 50 { 5 } else { 25 };
        let next = if up {
            let s = step(bet);
            (bet / s + 1) * s
        } else {
            let s = step(bet.saturating_sub(1));
            bet.saturating_sub(1) / s * s
        };
        self.clamp_bet(next, chips)
    }

    /// A bet held within the table's limits and the chips carried (the minimum even when
    /// fewer chips are carried; the deal is refused then).
    pub fn clamp_bet(&self, bet: u32, chips: u32) -> u32 {
        bet.min(self.rules.max_bet).min(chips).max(self.rules.min_bet)
    }

    pub fn max_bet(&self, chips: u32) -> u32 {
        self.clamp_bet(self.rules.max_bet, chips)
    }

    /// Chips staked on the table now (every hand's bet).
    pub fn staked(&self) -> u32 {
        self.hands.iter().map(|h| h.bet).sum()
    }

    /// Deal a round with this bet; `chips` the chips the player carries (the bet included).
    pub fn deal(&mut self, bet: u32, chips: u32) -> Result<Vec<Event>, Refusal> {
        if self.phase == Phase::Playing {
            return Err(Refusal::NotNow);
        }
        if bet < self.rules.min_bet || bet > self.rules.max_bet {
            return Err(Refusal::Limits);
        }
        if bet > chips {
            return Err(Refusal::Chips);
        }
        let mut ev = Vec::new();
        if self.shoe.due() {
            self.shoe.shuffle(&mut self.rng);
            ev.push(Event::Shuffled);
        }
        self.rounds += 1;
        self.hands = vec![Hand { bet, ..Default::default() }];
        self.dealer.clear();
        self.helped.clear();
        self.active = 0;
        self.hole_shown = false;
        self.waiting = false;
        self.phase = Phase::Playing;
        for (seat, up) in [(Seat::Hand(0), true), (Seat::Dealer, true), (Seat::Hand(0), true), (Seat::Dealer, false)] {
            self.give(seat, up, &mut ev);
        }
        // A natural on either side: the hole card is turned at once and the round settles, before
        // the player can take a card or double (blackjack.md §3 [observed]). At a shared table the
        // host stands for its seats instead (`Shared::deal`), which games of other builds follow.
        if self.hands[0].natural() || (!self.hold_dealer && natural(&self.dealer)) {
            self.end_hands(&mut ev);
        }
        Ok(ev)
    }

    fn give(&mut self, seat: Seat, up: bool, ev: &mut Vec<Event>) {
        let mut card = self.shoe.draw(&mut self.rng);
        if let Some(c) = self.luck_card(seat) {
            card = c;
        }
        let index = match seat {
            Seat::Hand(h) => {
                self.hands[h].cards.push(card);
                self.hands[h].cards.len() - 1
            }
            Seat::Dealer => {
                self.dealer.push(card);
                self.dealer.len() - 1
            }
        };
        ev.push(Event::Card { seat, index, card, up });
    }

    /// The card Luck deals to `seat` in the stead of the one just drawn, if it does
    /// (casino-luck.md §6): from 7 the player is favored, up to 3 the dealer.
    fn luck_card(&mut self, seat: Seat) -> Option<Card> {
        let looks = luck_looks_at(self.luck);
        let lucky = self.luck > crate::casino::LUCK_DEFAULT as u8;
        let hand = match seat {
            Seat::Hand(h) => &self.hands[h].cards,
            Seat::Dealer => &self.dealer,
        };
        let before = total(hand).0;
        if looks < 2 || lucky != matches!(seat, Seat::Hand(_)) || before < LUCK_FROM_TOTAL {
            return None;
        }
        let (card, worth) = self.shoe.best_of(looks, hand, &mut self.rng)?;
        if before < 10 && worth >= Worth::Ten {
            self.helped.push(seat);
        }
        Some(card)
    }

    /// The choices the active hand has; `chips` the chips carried beyond those staked.
    pub fn legal(&self, chips: u32) -> Legal {
        if self.phase != Phase::Playing || self.waiting {
            return Legal::default();
        }
        let Some(h) = self.hands.get(self.active) else { return Legal::default() };
        let first_two = h.cards.len() == 2 && !h.doubled;
        let other = 1 - self.active.min(1);
        Legal {
            hit: !h.done() && h.cards.len() < MAX_CARDS,
            stay: !h.done(),
            double: !h.done() && first_two && chips >= h.bet,
            split: !h.done() && first_two && self.hands.len() == 1 && h.cards[0].rank() == h.cards[1].rank() && chips >= h.bet,
            switch: self.hands.len() == 2 && !self.hands[other].done(),
            surrender: !h.done() && first_two && self.hands.len() == 1,
        }
    }

    /// The player's choice; `chips` the chips carried beyond those staked (doubling and
    /// splitting take the bet again from them).
    pub fn act(&mut self, action: Action, chips: u32) -> Result<Vec<Event>, Refusal> {
        let legal = self.legal(chips);
        if !legal.allows(action) {
            let short = matches!(action, Action::Double | Action::Split) && self.phase == Phase::Playing && self.hands.get(self.active).is_some_and(|h| chips < h.bet);
            return Err(if short { Refusal::Chips } else { Refusal::NotNow });
        }
        let mut ev = Vec::new();
        let a = self.active;
        match action {
            Action::Hit => {
                self.give(Seat::Hand(a), true, &mut ev);
                if self.hands[a].bust() {
                    self.hands[a].outcome = Some(Outcome::Bust);
                    ev.push(Event::HandOver { hand: a, outcome: Outcome::Bust });
                }
            }
            Action::Stay => self.hands[a].stood = true,
            Action::Double => {
                let h = &mut self.hands[a];
                h.bet *= 2;
                h.doubled = true;
                self.give(Seat::Hand(a), true, &mut ev);
                let h = &mut self.hands[a];
                h.stood = true;
                if h.bust() {
                    h.outcome = Some(Outcome::Bust);
                    ev.push(Event::HandOver { hand: a, outcome: Outcome::Bust });
                }
            }
            Action::Split => {
                let second = self.hands[0].cards.pop().expect("two cards");
                let bet = self.hands[0].bet;
                self.hands[0].from_split = true;
                // The dealer has both cards by now: only the hands start over (casino-luck.md §6).
                self.helped.retain(|s| *s == Seat::Dealer);
                self.hands.push(Hand { cards: vec![second], bet, from_split: true, ..Default::default() });
                ev.push(Event::Split);
                self.give(Seat::Hand(0), true, &mut ev);
                self.give(Seat::Hand(1), true, &mut ev);
            }
            Action::Switch => {
                self.active = 1 - a;
                ev.push(Event::Active(self.active));
            }
            Action::Surrender => {
                let h = &mut self.hands[a];
                h.surrendered = true;
                h.outcome = Some(Outcome::Surrendered);
                ev.push(Event::HandOver { hand: a, outcome: Outcome::Surrendered });
            }
        }
        // The active hand done: on to the other one, or the dealer's turn.
        if self.hands[self.active].done() {
            if let Some(next) = (0..self.hands.len()).find(|&i| !self.hands[i].done()) {
                self.active = next;
                ev.push(Event::Active(next));
            } else {
                self.end_hands(&mut ev);
            }
        }
        Ok(ev)
    }

    /// Every hand is done: the dealer's turn now, or at a shared table when the others'
    /// hands are done too ([`Table::settle`]).
    fn end_hands(&mut self, ev: &mut Vec<Event>) {
        if self.hold_dealer {
            self.waiting = true;
        } else {
            self.finish(ev, None);
        }
    }

    /// Whether the dealer must draw against this seat's hands: one stands (is not bust or
    /// surrendered) and the seat is not a natural alone.
    pub fn needs_dealer(&self) -> bool {
        let natural = self.hands.len() == 1 && self.hands[0].natural();
        self.hands.iter().any(|h| !h.bust() && !h.surrendered) && !natural
    }

    /// A shared table's dealer turn for this seat: the dealer draws (the cards stacked
    /// before, the same for every seat) when `dealer_plays`, then the hands are paid.
    pub fn settle(&mut self, dealer_plays: bool) -> Result<Vec<Event>, Refusal> {
        if !self.waiting {
            return Err(Refusal::NotNow);
        }
        self.waiting = false;
        let mut ev = Vec::new();
        self.finish(&mut ev, Some(dealer_plays));
        // Cards stacked for a draw that did not come must not reach the next round.
        self.shoe.clear_stack();
        Ok(ev)
    }

    /// The dealer's turn and the paying out; `draws` fixes whether the dealer draws (the
    /// shared table's), else it draws against a hand standing.
    fn finish(&mut self, ev: &mut Vec<Event>, draws: Option<bool>) {
        self.hole_shown = true;
        if let Some(&hole) = self.dealer.get(1) {
            ev.push(Event::Reveal(hole));
        }
        // The dealer draws only against a hand still standing, and not against a natural.
        if draws.unwrap_or_else(|| self.needs_dealer()) {
            while self.dealer.len() < MAX_CARDS && !dealer_stands(&self.dealer, self.rules.stay_soft17) {
                self.give(Seat::Dealer, true, ev);
            }
        }
        let (dealer, _) = total(&self.dealer);
        let dealer_natural = natural(&self.dealer);
        let payout = self.rules.payout;
        let mut outcomes = Vec::new();
        for h in &mut self.hands {
            let (t, _) = h.total();
            let outcome = if h.surrendered {
                Outcome::Surrendered
            } else if t > 21 {
                Outcome::Bust
            } else if h.natural() {
                if dealer_natural {
                    Outcome::Push
                } else {
                    Outcome::Blackjack
                }
            } else if dealer_natural || (dealer <= 21 && dealer > t) {
                Outcome::Lose
            } else if dealer > 21 || t > dealer {
                Outcome::Win
            } else {
                Outcome::Push
            };
            h.paid = match outcome {
                Outcome::Blackjack => h.bet + natural_wins(h.bet, payout),
                Outcome::Win => 2 * h.bet,
                Outcome::Push => h.bet,
                Outcome::Surrendered => h.bet.div_ceil(2),
                Outcome::Lose | Outcome::Bust => 0,
            };
            h.outcome = Some(outcome);
            outcomes.push((outcome, h.paid));
        }
        let net = self.hands.iter().map(|h| h.paid as i64 - h.bet as i64).sum();
        self.phase = Phase::Over;
        ev.push(Event::Settled { outcomes, dealer, net });
    }

    /// What opens the round's line (casino-luck.md §6): Luck made 10, 11 or 18 to 20 of a
    /// hand of 4 to 9 of the side it favors, and that side won [hypothesis]. Never with a
    /// natural on either side [observed].
    pub fn feel(&self) -> Option<Feel> {
        if self.phase != Phase::Over || natural(&self.dealer) {
            return None;
        }
        let net: i64 = self.hands.iter().map(|h| h.paid as i64 - h.bet as i64).sum();
        let helped = |seat| self.helped.contains(&seat);
        match self.luck {
            7.. if net > 0 && self.hands.iter().enumerate().any(|(i, h)| h.outcome == Some(Outcome::Win) && helped(Seat::Hand(i))) => Some(Feel::Lucky),
            0..=3 if net < 0 && helped(Seat::Dealer) => Some(Feel::Unlucky),
            _ => None,
        }
    }

    /// Cards that come out next (the test aid; a shared table's seats).
    pub fn stack(&mut self, cards: &[Card]) {
        self.shoe.stack(cards);
    }

    /// Drop the cards stacked and not drawn.
    pub fn clear_stack(&mut self) {
        self.shoe.clear_stack();
    }
}

/// What a natural wins on top of its bet: half a chip counts as a whole one (blackjack.md §3
/// [observed: at bets 1, 2, 3, 5 and 25; hypothesis: the same at every bet and payout]).
fn natural_wins(bet: u32, payout: f32) -> u32 {
    (bet as f32 * payout).round() as u32
}

/// Whether the dealer stands on these cards: over 17, or a hard 17 (a soft one too when
/// the casino stays on soft 17).
pub fn dealer_stands(cards: &[Card], stay_soft17: bool) -> bool {
    let (t, soft) = total(cards);
    t > 17 || (t == 17 && (!soft || stay_soft17))
}

/// The help message to show as the menu opens, the first time only (as lockpicking's).
pub fn first_help(g: &mut Game) -> Option<(String, String)> {
    // The player's tweak: no first-time help [design: docs/design/tweaks.md].
    if g.player.blackjack_help_shown || g.tweaks.no_tutorials {
        return None;
    }
    let m = g.data.messages.get(&HELP_MESSAGE)?;
    let text = m.text.clone()?;
    g.player.blackjack_help_shown = true;
    Some((m.title.clone().unwrap_or_default(), text))
}

/// A request from ShowBlackJackMenuParams (blackjack.md §1); the engine opens the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlackjackRequest {
    pub casino: FormId,
    pub min_bet: u32,
    pub max_bet: u32,
    /// 0: the casino's own.
    pub max_winnings: u32,
    /// The reference whose script asked (the table activated), if any.
    pub table: Option<FormId>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand_core::SeedableRng;

    fn cards(s: &str) -> Vec<Card> {
        s.split_whitespace().map(|c| Card::parse(c).unwrap()).collect()
    }

    fn table(stay_soft17: bool) -> Table {
        Table::new(Rules { min_bet: 1, max_bet: 200, payout: 1.5, stay_soft17 }, 3, 0.2, ChaCha8Rng::seed_from_u64(7))
    }

    /// A round dealt from these cards: player, dealer up, player, dealer hole, then more.
    fn dealt(t: &mut Table, s: &str, bet: u32) -> Vec<Event> {
        t.stack(&cards(s));
        t.deal(bet, 1000).unwrap()
    }

    /// A settled round: the outcomes, the dealer's total, the net.
    type Settled = (Vec<(Outcome, u32)>, u32, i64);

    fn settled(ev: &[Event]) -> Option<Settled> {
        ev.iter().find_map(|e| match e {
            Event::Settled { outcomes, dealer, net } => Some((outcomes.clone(), *dealer, *net)),
            _ => None,
        })
    }

    #[test]
    fn cards_read_and_count() {
        assert_eq!(Card::parse("Ah").unwrap().texture_code(), "h01");
        assert_eq!(Card::parse("Ks").unwrap().texture_code(), "s13");
        assert_eq!(Card::parse("10d").unwrap().short(), "10d");
        assert_eq!(total(&cards("Ah 6c")), (17, true));
        assert_eq!(total(&cards("Ah 6c 10d")), (17, false));
        assert_eq!(total(&cards("Ah Ac 9d")), (21, true));
        assert!(natural(&cards("Qs Ad")));
        assert!(!natural(&cards("7s 7d 7c")));
        assert_eq!((0..52).map(Card).filter(|c| c.points() == 10).count(), 16);
    }

    #[test]
    fn a_natural_pays_three_to_two_at_once() {
        let mut t = table(false);
        let ev = dealt(&mut t, "Ah 9c Kd 7s", 10);
        let (o, dealer, net) = settled(&ev).unwrap();
        assert_eq!(o, vec![(Outcome::Blackjack, 25)]);
        assert_eq!((dealer, net), (16, 15));
        assert!(ev.contains(&Event::Reveal(Card::parse("7s").unwrap())));
        assert_eq!(t.phase, Phase::Over);
        // Both naturals: a push.
        let ev = dealt(&mut t, "Ah Ac Kd Qs", 10);
        assert_eq!(settled(&ev).unwrap().0, vec![(Outcome::Push, 10)]);
    }

    #[test]
    fn a_natural_rounds_half_a_chip_up() {
        // As counted in the original (blackjack.md §3), bet 10 by the same rule.
        for (bet, wins) in [(1, 2), (2, 3), (3, 5), (5, 8), (10, 15), (25, 38)] {
            let ev = dealt(&mut table(false), "Ah 9c Kd 7s", bet);
            assert_eq!(settled(&ev).unwrap().2, wins, "bet {bet}");
        }
    }

    #[test]
    fn a_dealers_natural_ends_the_round_at_the_deal() {
        // An ace up and a ten-card up; the second hand is a pair of eights, which could be split.
        for (deal, hole) in [("10h Ac 9d Ks", "Ks"), ("8h Kc 8d As", "As")] {
            let mut t = table(false);
            let ev = dealt(&mut t, deal, 10);
            assert_eq!(settled(&ev).unwrap(), (vec![(Outcome::Lose, 0)], 21, -10), "{deal}");
            assert!(ev.contains(&Event::Reveal(Card::parse(hole).unwrap())));
            assert_eq!((t.phase, t.hands[0].cards.len(), t.dealer.len()), (Phase::Over, 2, 2));
            assert_eq!(t.legal(1000), Legal::default(), "nothing to choose, surrender neither");
            assert_eq!(t.act(Action::Double, 1000), Err(Refusal::NotNow), "only the bet is lost");
        }
        // 21 with a ten-card up in three cards is no natural: the player has chosen by then.
        let mut t = table(false);
        assert!(settled(&dealt(&mut t, "10h Kc 9d 6s 5h", 10)).is_none());
        assert_eq!(settled(&t.act(Action::Stay, 990).unwrap()).unwrap().1, 21);
    }

    #[test]
    fn the_dealer_hits_or_stays_on_soft_17_by_the_casino() {
        // Player 18 stands; dealer A + 6 = soft 17, then a 4 to 21.
        let mut hit = table(false);
        dealt(&mut hit, "10h Ah 8c 6d 4s", 10);
        let ev = hit.act(Action::Stay, 990).unwrap();
        let (o, dealer, net) = settled(&ev).unwrap();
        assert_eq!((o[0].0, dealer, net), (Outcome::Lose, 21, -10));
        let mut stay = table(true);
        dealt(&mut stay, "10h Ah 8c 6d 4s", 10);
        let (o, dealer, net) = settled(&stay.act(Action::Stay, 990).unwrap()).unwrap();
        assert_eq!((o[0].0, dealer, net), (Outcome::Win, 17, 10));
    }

    #[test]
    fn a_bust_loses_and_the_dealer_does_not_draw() {
        let mut t = table(false);
        dealt(&mut t, "10h 5c 6d 9s Kc", 10);
        let ev = t.act(Action::Hit, 990).unwrap();
        assert!(ev.contains(&Event::HandOver { hand: 0, outcome: Outcome::Bust }));
        let (o, dealer, net) = settled(&ev).unwrap();
        assert_eq!((o[0].0, dealer, net), (Outcome::Bust, 14, -10));
        assert_eq!(t.dealer.len(), 2);
    }

    #[test]
    fn doubling_takes_one_card_and_doubles_the_bet() {
        let mut t = table(false);
        dealt(&mut t, "6h 10c 5d 7s Ah 2c", 20);
        assert!(t.legal(980).double);
        assert!(!t.legal(10).double);
        assert_eq!(t.act(Action::Double, 10), Err(Refusal::Chips));
        let ev = t.act(Action::Double, 980).unwrap();
        // 6 + 5 + A = 12: stood; the dealer's 17 wins against 40 staked.
        let (o, dealer, net) = settled(&ev).unwrap();
        assert_eq!((o[0], dealer, net), ((Outcome::Lose, 0), 17, -40));
        assert_eq!(t.hands[0].cards.len(), 3);
    }

    #[test]
    fn a_split_makes_two_hands_played_in_turn() {
        let mut t = table(false);
        // Player 8 8, dealer 10 + 6; the split hands get 3 and 10; dealer draws a 5.
        dealt(&mut t, "8h 10c 8d 6s 3c 10d 9h 5c", 10);
        assert!(t.legal(990).split);
        assert!(!t.legal(990).switch);
        let ev = t.act(Action::Split, 990).unwrap();
        assert!(ev.contains(&Event::Split));
        assert_eq!(t.hands.len(), 2);
        assert_eq!(t.hands[0].cards, cards("8h 3c"));
        assert_eq!(t.hands[1].cards, cards("8d 10d"));
        assert_eq!(t.staked(), 20);
        assert!(t.legal(980).switch);
        assert!(!t.legal(980).split && !t.legal(980).surrender);
        // Hand 0 hits to 20 (9h) and stands; hand 1 stands on 18; dealer 16 + 5 = 21.
        t.act(Action::Hit, 980).unwrap();
        let ev = t.act(Action::Stay, 980).unwrap();
        assert_eq!(ev, vec![Event::Active(1)]);
        let ev = t.act(Action::Stay, 980).unwrap();
        let (o, dealer, net) = settled(&ev).unwrap();
        assert_eq!(dealer, 21);
        assert_eq!(o, vec![(Outcome::Lose, 0), (Outcome::Lose, 0)]);
        assert_eq!(net, -20);
    }

    #[test]
    fn switching_hands_moves_between_the_split_hands() {
        let mut t = table(false);
        dealt(&mut t, "8h 10c 8d 6s 3c 10d", 10);
        t.act(Action::Split, 990).unwrap();
        assert_eq!(t.act(Action::Switch, 980).unwrap(), vec![Event::Active(1)]);
        assert_eq!(t.active, 1);
        t.act(Action::Stay, 980).unwrap();
        assert_eq!(t.active, 0);
    }

    #[test]
    fn surrender_gives_half_back() {
        let mut t = table(false);
        dealt(&mut t, "10h 10c 6d 9s", 25);
        let ev = t.act(Action::Surrender, 975).unwrap();
        let (o, _, net) = settled(&ev).unwrap();
        assert_eq!(o, vec![(Outcome::Surrendered, 13)]);
        assert_eq!(net, -12);
        // The dealer does not draw against a surrendered hand.
        assert_eq!(t.dealer.len(), 2);
    }

    #[test]
    fn a_split_natural_is_21_not_blackjack() {
        let mut t = table(false);
        dealt(&mut t, "Ah 10c Ad 7s Kc 2d", 10);
        t.act(Action::Split, 990).unwrap();
        // Hand 0 is A K: done at 21, hand 1 (A 2) plays on.
        assert_eq!(t.active, 1);
        let ev = t.act(Action::Stay, 980).unwrap();
        let (o, dealer, _) = settled(&ev).unwrap();
        assert_eq!(dealer, 17);
        assert_eq!(o[0], (Outcome::Win, 20));
        assert_eq!(o[1], (Outcome::Lose, 0));
    }

    #[test]
    fn bets_step_within_the_limits_and_the_chips() {
        let t = table(false);
        assert_eq!(t.step_bet(1, true, 1000), 2);
        assert_eq!(t.step_bet(9, true, 1000), 10);
        assert_eq!(t.step_bet(10, true, 1000), 15);
        assert_eq!(t.step_bet(50, true, 1000), 75);
        assert_eq!(t.step_bet(200, true, 1000), 200);
        assert_eq!(t.step_bet(75, false, 1000), 50);
        assert_eq!(t.step_bet(50, false, 1000), 45);
        assert_eq!(t.step_bet(10, false, 1000), 9);
        assert_eq!(t.step_bet(1, false, 1000), 1);
        assert_eq!(t.step_bet(20, true, 22), 22);
        assert_eq!(t.max_bet(1000), 200);
        assert_eq!(t.max_bet(55), 55);
    }

    #[test]
    fn deals_are_refused_outside_the_limits() {
        let mut t = table(false);
        assert_eq!(t.deal(0, 100), Err(Refusal::Limits));
        assert_eq!(t.deal(201, 1000), Err(Refusal::Limits));
        assert_eq!(t.deal(50, 20), Err(Refusal::Chips));
        t.deal(5, 100).unwrap();
        if t.phase == Phase::Playing {
            assert_eq!(t.deal(5, 100), Err(Refusal::NotNow));
        }
    }

    /// The shares of hands won and pushed over `n` rounds at The Tops' table, doubling on
    /// every hand (or standing on the deal), with the shares of the player's and the
    /// dealer's naturals.
    fn at_luck(luck: u8, double: bool, n: u32) -> [f64; 4] {
        let mut t = Table::new(Rules { min_bet: 1, max_bet: 200, payout: 1.5, stay_soft17: true }, 4, 0.35, ChaCha8Rng::seed_from_u64(5));
        t.luck = luck;
        let mut c = [0.0; 4];
        for _ in 0..n {
            let mut ev = t.deal(1, 1000).unwrap();
            while t.phase == Phase::Playing {
                ev.extend(t.act(if double { Action::Double } else { Action::Stay }, 1000).unwrap());
            }
            let (outcomes, _, _) = settled(&ev).unwrap();
            let got = [
                matches!(outcomes[0].0, Outcome::Win | Outcome::Blackjack),
                outcomes[0].0 == Outcome::Push,
                outcomes[0].0 == Outcome::Blackjack,
                natural(&t.dealer[..2]),
            ];
            for (c, g) in c.iter_mut().zip(got) {
                *c += g as u32 as f64 / n as f64;
            }
        }
        c
    }

    #[test]
    fn luck_gives_the_originals_odds() {
        // The shares of hands won in the original, doubling on every one and standing on the
        // deal, all counted hands together (casino-luck.md §2).
        let doubling = [0.146, 0.165, 0.210, 0.311, 0.325, 0.304, 0.428, 0.500, 0.569, 0.609];
        let standing = [0.106, 0.125, 0.208, 0.391, 0.388, 0.389, 0.446, 0.464, 0.491, 0.504];
        for (double, won) in [(true, doubling), (false, standing)] {
            for (i, want) in won.iter().enumerate() {
                let got = at_luck(i as u8 + 1, double, 40_000);
                assert!((got[0] - want).abs() < 0.025, "Luck {}, doubling {double}: {got:?} against {want}", i + 1);
            }
        }
        // The naturals.
        assert!((at_luck(10, false, 40_000)[2] - 0.152).abs() < 0.01);
        assert!((at_luck(1, false, 40_000)[3] - 0.122).abs() < 0.015);
    }

    #[test]
    fn luck_says_so_when_it_helped_the_winning_side() {
        // A round that is over: the player's cards, the dealer's, and the side Luck helped.
        let over = |luck: u8, player: &str, dealer: &str, helped: Seat, outcome: Outcome| {
            let mut t = table(false);
            t.luck = luck;
            let paid = if matches!(outcome, Outcome::Win | Outcome::Blackjack) { 20 } else { 0 };
            t.hands = vec![Hand { cards: cards(player), bet: 10, paid, outcome: Some(outcome), ..Default::default() }];
            t.dealer = cards(dealer);
            t.helped = vec![helped];
            t.phase = Phase::Over;
            t.feel()
        };
        let hand = Seat::Hand(0);
        assert_eq!(over(8, "10h 9c", "10d 8s", hand, Outcome::Win), Some(Feel::Lucky));
        assert_eq!(over(8, "10h 9c", "10d 8s", Seat::Dealer, Outcome::Win), None);
        assert_eq!(over(8, "10h 7c", "10d 8s", hand, Outcome::Lose), None);
        assert_eq!(over(2, "10h 8c", "10d Ks", Seat::Dealer, Outcome::Lose), Some(Feel::Unlucky));
        assert_eq!(over(2, "10h 8c", "10d Ks", hand, Outcome::Lose), None);
        // Never with a natural.
        assert_eq!(over(2, "10h 8c", "Ad Ks", Seat::Dealer, Outcome::Lose), None);
        assert_eq!(over(8, "Ah Kc", "10d 8s", hand, Outcome::Blackjack), None);
        // At Luck 5 no round says anything.
        let mut t = table(false);
        for _ in 0..500 {
            t.deal(10, 1000).unwrap();
            while t.phase == Phase::Playing {
                t.act(Action::Stay, 990).unwrap();
            }
            assert_eq!(t.feel(), None);
        }
    }

    #[test]
    fn a_split_keeps_that_luck_helped_the_dealer() {
        let split = |luck: u8, dealt_cards: &str, helped: Seat| {
            let mut t = table(false);
            t.luck = luck;
            dealt(&mut t, dealt_cards, 10);
            t.helped = vec![helped];
            t.act(Action::Split, 990).unwrap();
            while t.phase == Phase::Playing {
                t.act(Action::Stay, 990).unwrap();
            }
            t.feel()
        };
        // Two eights, split and lost at 18 to the dealer's 19: its hole card was the helped one.
        assert_eq!(split(2, "8h 9c 8d Ks 10c 10d", Seat::Dealer), Some(Feel::Unlucky));
        // Won at 18 against 17: the help of the hand before the split says nothing.
        assert_eq!(split(8, "8h 9c 8d 8s 10c 10d", Seat::Hand(0)), None);
    }

    #[test]
    fn luck_from_four_to_six_deals_straight() {
        for luck in [4, 6] {
            let (mut a, mut b) = (table(false), table(false));
            a.luck = luck;
            for _ in 0..200 {
                assert_eq!(a.deal(1, 1000).unwrap(), b.deal(1, 1000).unwrap());
                while a.phase == Phase::Playing {
                    let act = if a.legal(1000).hit { Action::Hit } else { Action::Stay };
                    assert_eq!(a.act(act, 1000).unwrap(), b.act(act, 1000).unwrap());
                }
            }
        }
    }

    #[test]
    fn luck_leaves_the_stacked_cards() {
        for _ in 0..50 {
            let mut t = table(false);
            t.luck = 10;
            dealt(&mut t, "10h 5c 6d 9s Kc", 1);
            let ev = t.act(Action::Hit, 1000).unwrap();
            assert_eq!(t.hands[0].cards.last(), Some(&Card::parse("Kc").unwrap()));
            assert_eq!(settled(&ev).unwrap().0[0].0, Outcome::Bust);
        }
    }

    #[test]
    fn luck_ranks_the_cards_as_the_original_does() {
        // Ranks from the best to the worst for a hand; those in one group are worth the same.
        let order = |hand: &str| {
            let hand = cards(hand);
            let mut by: std::collections::BTreeMap<Worth, Vec<u8>> = Default::default();
            for rank in 1..=10 {
                by.entry(worth(&hand, Card::new(rank, 0))).or_default().push(rank);
            }
            by.into_values().rev().collect::<Vec<_>>()
        };
        assert_eq!(order("10h"), [vec![1], vec![10], vec![9], vec![8], vec![7], vec![6], vec![2, 3, 4, 5]]);
        assert_eq!(order("4h"), [vec![7], vec![6], vec![1, 2, 3, 4, 5, 8, 9, 10]]);
        // 17 with an ace counts, 16 with one does not.
        assert_eq!(order("6h"), [vec![5], vec![4], vec![1], vec![10], vec![2, 3, 6, 7, 8, 9]]);
        assert_eq!(order("5h"), [vec![6], vec![5], vec![1, 2, 3, 4, 7, 8, 9, 10]]);
        assert_eq!(order("8h"), [vec![1], vec![10], vec![3], vec![2], vec![9], vec![8], vec![4, 5, 6, 7]]);
        // An ace in the hand stays 11: a 4 is over 21 for a soft 18.
        assert_eq!(order("Ah 7d"), [vec![3], vec![2], vec![1], vec![4, 5, 6, 7, 8, 9, 10]]);
        assert_eq!(order("10h 6d"), [vec![5], vec![4], vec![3], vec![2], vec![1], vec![6, 7, 8, 9, 10]]);
    }

    #[test]
    fn luck_takes_the_best_of_the_cards_it_looks_at() {
        assert_eq!([1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(luck_looks_at), [4, 3, 2, 1, 1, 1, 2, 3, 4, 5]);
        let mut rng = ChaCha8Rng::seed_from_u64(8);
        let hand = cards("10h");
        let (mut aces, mut better) = (0, 0);
        for _ in 0..20_000 {
            let mut s = Shoe::new(4, 1.0, &mut rng);
            let drawn = s.draw(&mut rng);
            let got = s.best_of(4, &hand, &mut rng);
            better += got.is_some() as u32;
            if let Some((c, w)) = got {
                assert!(w == worth(&hand, c) && w > worth(&hand, drawn));
            }
            aces += (got.map_or(drawn, |g| g.0).rank() == 1) as u32;
            assert_eq!(s.dealt(), 1);
        }
        // 1 - (12/13)^4, and a better one than the first of the four in about half.
        assert!((aces as f64 / 20_000.0 - 0.274).abs() < 0.015, "{aces}");
        assert!(better > 9_000 && better < 14_000, "{better}");
        // The shoe still holds every card once.
        let mut s = Shoe::new(1, 1.0, &mut rng);
        for _ in 0..52 {
            s.draw(&mut rng);
            s.best_of(5, &hand, &mut rng);
        }
        let mut all: Vec<u8> = s.cards.iter().map(|c| c.0).collect();
        all.sort_unstable();
        assert_eq!(all, (0..52).collect::<Vec<u8>>());
    }

    #[test]
    fn luck_says_so_as_often_as_the_original() {
        // The shares of all hands with the line, standing on the deal (casino-luck.md §6).
        for (luck, want) in [(1, 0.222), (2, 0.172), (3, 0.094), (4, 0.0), (6, 0.0), (7, 0.043), (8, 0.078), (9, 0.078), (10, 0.108)] {
            let mut t = Table::new(Rules { min_bet: 1, max_bet: 200, payout: 1.5, stay_soft17: true }, 4, 0.35, ChaCha8Rng::seed_from_u64(9));
            t.luck = luck;
            let mut said = 0;
            for _ in 0..40_000 {
                t.deal(1, 1000).unwrap();
                while t.phase == Phase::Playing {
                    t.act(Action::Stay, 1000).unwrap();
                }
                if let Some(f) = t.feel() {
                    assert_eq!(f, if luck > 5 { Feel::Lucky } else { Feel::Unlucky });
                    said += 1;
                }
            }
            let got = said as f64 / 40_000.0;
            assert!((got - want).abs() < 0.02, "Luck {luck}: {got} against {want}");
        }
    }

    #[test]
    fn the_shoe_is_shuffled_once_its_share_is_dealt() {
        let mut rng = ChaCha8Rng::seed_from_u64(3);
        let mut s = Shoe::new(3, 0.2, &mut rng);
        assert_eq!(s.len(), 156);
        let mut seen = std::collections::HashMap::new();
        for _ in 0..31 {
            *seen.entry(s.draw(&mut rng)).or_insert(0) += 1;
        }
        assert!(!s.due());
        s.draw(&mut rng);
        assert!(s.due(), "32 of 156 is past a fifth");
        assert!(seen.values().all(|&n| n <= 3));
        let mut t = table(false);
        let mut shuffles = 0;
        for _ in 0..40 {
            let ev = t.deal(1, 1000).unwrap();
            shuffles += ev.iter().filter(|e| **e == Event::Shuffled).count();
            while t.phase == Phase::Playing {
                t.act(Action::Stay, 1000).unwrap();
            }
        }
        assert!(shuffles >= 3, "{shuffles}");
    }

    #[test]
    fn many_rounds_keep_the_chips_right() {
        let mut t = table(false);
        let mut rng = ChaCha8Rng::seed_from_u64(11);
        let mut chips: i64 = 1_000_000;
        for _ in 0..2000 {
            let bet = 10;
            let ev = t.deal(bet, chips as u32).unwrap();
            let mut net = settled(&ev).map(|s| s.2);
            while t.phase == Phase::Playing {
                let free = (chips as u32).saturating_sub(t.staked());
                let l = t.legal(free);
                let choices: Vec<Action> = [Action::Hit, Action::Stay, Action::Double, Action::Split, Action::Surrender].into_iter().filter(|a| l.allows(*a)).collect();
                let a = choices[(rng.next_u32() as usize) % choices.len()];
                let ev = t.act(a, free).unwrap();
                net = net.or(settled(&ev).map(|s| s.2));
            }
            let net = net.expect("every round settles");
            let staked: i64 = t.hands.iter().map(|h| h.bet as i64).sum();
            let paid: i64 = t.hands.iter().map(|h| h.paid as i64).sum();
            assert_eq!(net, paid - staked);
            assert!(t.hands.iter().all(|h| h.cards.len() <= MAX_CARDS && h.outcome.is_some()));
            chips += net;
        }
    }
}
