//! The shared poker table on the players' actions (docs/spec-notes/coop-shared-tables.md
//! §11): up to five players of a co-op session at the one Texas Hold'em table of
//! `crate::poker`, the seats nobody takes played by the table's opponents. What a guest's
//! game asks of the host ([`Intent`]), what the host tells every game ([`Tell`]) and the
//! systems that carry them ([`pump`]).
//!
//! **The host's table is the table.** The host's game keeps one [`fnv_game::poker::Table`]
//! per poker table in the world ([`PokerHost`]): it shuffles (the cards of a hand are chosen
//! by the host and told to every game), decides every opponent's choice, takes a player's
//! choice only when it is that player's turn and a legal one, and stands for a player who
//! has gone or sits on its turn too long. It tells every game *the hand*: how it began
//! ([`Start`]: the seats' stacks, the button, the cards on top of the deck) and every choice
//! made since, in order ([`Rec`]). A game plays them on its own copy of the table
//! (`fnv_game::poker::Table::act` reads no random number), so its screen, sounds and
//! stacks are the single table's, a game that arrives in the middle of a hand rebuilds it
//! from the log, and a tell that is missed or repeated changes nothing (a game keeps the
//! round it has played).
//!
//! **Seats.** Five seats; a player that walks up waits for the next hand (a seat of the
//! table's opponents is given up for it), a player that leaves is replaced by an opponent
//! at the next hand and folds on its next turn, if any. Each player's caps are its own: it
//! buys in with its own caps and takes what is left of its stack when it leaves, in its
//! own game (as the single table does). [design: NVForever's own co-op addition.]
//!
//! **What a game can read.** The cards of the hand are told to everyone (the log has to
//! reproduce the hand): a modified game could read the others' hole cards [design:
//! accepted, as the blackjack table's hole card: in a session of friends a table is not a
//! stake between them, each player's caps are its own].

use super::{game, Tables, R, W};
use crate::poker::{Casino, BIG_BLIND, BUY_IN, MIN_CAPS, NEXT_HAND_SECONDS, OPPONENT_STACK, SMALL_BLIND, THINK_SECONDS};
use bevy::prelude::*;
use fnv_game::poker::{self as rules, Action, Card, Seat, Street, Style, Table};
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use std::collections::BTreeMap;

/// The longest blob an action carries (`nvf_coop::action::BLOB_MAX`).
pub const BLOB_MAX: usize = 1024;
/// The seats of the table.
pub const SEATS: usize = 5;
/// The most tables the host keeps at once [design].
pub const MAX_TABLES: usize = 16;
/// The cards the host puts on top of a hand's deck: the hole cards of five, and the
/// burn and the board [`Table::start_hand_from`] takes.
pub const TOP: usize = 20;
/// The most choices a hand's log holds [design: bounds the blob; a hand that goes on past
/// this has its raises called].
pub const MAX_LOG: usize = 110;
/// A player that does not choose within this many seconds is stood for (a fold, or a
/// check when nothing is owed) [design: a table must not wait for a player who stepped away].
pub const TURN_SECONDS: f32 = 45.0;
/// The most any amount in an ask may be [design: far past a buy-in or a stack].
pub const AMOUNT_MAX: u32 = 1_000_000;

/// A player's choice as it crosses the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Move {
    Fold,
    /// Check or call, whichever is owed.
    Call,
    /// Raise (or bet) to this total for the street.
    Raise(u32),
    AllIn,
}

impl Move {
    pub fn action(self) -> Action {
        match self {
            Move::Fold => Action::Fold,
            Move::Call => Action::Call,
            Move::Raise(to) => Action::Raise(to),
            Move::AllIn => Action::AllIn,
        }
    }

    fn code(self) -> (u8, u32) {
        match self {
            Move::Fold => (0, 0),
            Move::Call => (1, 0),
            Move::Raise(to) => (2, to),
            Move::AllIn => (3, 0),
        }
    }

    fn of(code: u8, to: u32) -> Option<Move> {
        Some(match code {
            0 => Move::Fold,
            1 => Move::Call,
            2 => Move::Raise(to),
            3 => Move::AllIn,
            _ => return None,
        })
    }
}

/// What a game asks of the host's table. The player is the sender (the host stamps it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    /// Walk up to the table (a casino's cards), to sit for the next hand with this
    /// buy-in of the caps the player carries.
    Arrive { casino: u8, buy_in: u32 },
    /// Choose, when it is this player's turn.
    Act(Move),
    /// Get up. Echo the request number after publishing the table.
    Leave(u16),
}

/// Why the host turned a player away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// No more tables in use.
    Full,
    /// Every seat is a player's.
    NoSeat,
}

/// How a hand began.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// The hand's number at the table.
    pub hand: u32,
    /// The seat of the button before this hand moved it.
    pub button: u8,
    /// Each seat: the player in it (`None`: an opponent), its stack before the hand.
    pub seats: [(Option<u8>, u32); SEATS],
    /// The cards on top of the deck, in the order they are dealt.
    pub top: Vec<Card>,
}

/// One choice of the hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rec {
    pub seat: u8,
    pub what: Move,
}

/// The table as the host tells it: the whole hand so far.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// Counts up with every change.
    pub round: u32,
    pub casino: u8,
    /// The hand under way or just over; `None` before the first.
    pub start: Option<Start>,
    pub log: Vec<Rec>,
    /// The players that walked up and wait for the next hand.
    pub waiting: Vec<u8>,
}

/// What the host tells the games.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tell {
    State(View),
    Refused { player: u8, why: Why },
    /// Sent after the state changes from this player's Leave.
    Left { player: u8, request: u16 },
}

const I_ARRIVE: u8 = 1;
const I_ACT: u8 = 2;
const I_LEAVE: u8 = 3;
const T_STATE: u8 = 16;
const T_REFUSED: u8 = 17;
const T_LEFT: u8 = 18;

impl Intent {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match *self {
            Intent::Arrive { casino, buy_in } => w.u8(I_ARRIVE).u8(casino).u32(buy_in),
            Intent::Act(m) => {
                let (c, to) = m.code();
                w.u8(I_ACT).u8(c).u32(to)
            }
            Intent::Leave(request) => w.u8(I_LEAVE).u16(request),
        };
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Intent> {
        let mut r = R(blob);
        let i = match r.u8()? {
            I_ARRIVE => Intent::Arrive { casino: r.u8()?, buy_in: r.u32()? },
            I_ACT => {
                let (c, to) = (r.u8()?, r.u32()?);
                Intent::Act(Move::of(c, to)?)
            }
            I_LEAVE => Intent::Leave(r.u16()?),
            _ => return None,
        };
        r.done().then_some(i)
    }

    /// Whether its numbers are ones a table's game makes (the host's guard drops the
    /// rest): a casino there is, a buy-in of [`MIN_CAPS`] to [`BUY_IN`], a raise within
    /// [`AMOUNT_MAX`].
    pub fn in_bounds(&self) -> bool {
        match *self {
            Intent::Arrive { casino, buy_in } => casino_of(casino).is_some() && (MIN_CAPS..=BUY_IN).contains(&buy_in),
            Intent::Act(Move::Raise(to)) => to <= AMOUNT_MAX,
            Intent::Act(_) | Intent::Leave(_) => true,
        }
    }
}

/// The casino of a wire code.
pub fn casino_of(code: u8) -> Option<Casino> {
    Some(match code {
        0 => Casino::Tops,
        1 => Casino::Gomorrah,
        2 => Casino::UltraLuxe,
        3 => Casino::Lucky38,
        4 => Casino::Plain,
        _ => return None,
    })
}

/// The wire code of a casino.
pub fn casino_code(c: Casino) -> u8 {
    match c {
        Casino::Tops => 0,
        Casino::Gomorrah => 1,
        Casino::UltraLuxe => 2,
        Casino::Lucky38 => 3,
        Casino::Plain => 4,
    }
}

impl Tell {
    /// The blob, or `None` past the action's size (a table never makes one: its log is
    /// bounded, a test holds the biggest under it).
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = W::default();
        match self {
            Tell::State(v) => {
                w.u8(T_STATE).u32(v.round).u8(v.casino);
                match &v.start {
                    None => {
                        w.u8(0);
                    }
                    Some(s) => {
                        w.u8(1).u32(s.hand).u8(s.button);
                        for (p, stack) in s.seats {
                            w.u8(p.is_some() as u8).u8(p.unwrap_or(0)).u32(stack);
                        }
                        w.u8(s.top.len().min(255) as u8);
                        for c in &s.top {
                            w.u8(c.0);
                        }
                    }
                }
                w.u8(v.log.len().min(255) as u8);
                for r in &v.log {
                    let (c, to) = r.what.code();
                    w.u8(r.seat).u8(c).u32(to);
                }
                w.u8(v.waiting.len().min(255) as u8);
                for p in &v.waiting {
                    w.u8(*p);
                }
            }
            Tell::Left { player, request } => {
                w.u8(T_LEFT).u8(*player).u16(*request);
            }
            Tell::Refused { player, why } => {
                w.u8(T_REFUSED).u8(*player).u8(match why {
                    Why::Full => 0,
                    Why::NoSeat => 1,
                });
            }
        }
        let ok = match self {
            Tell::State(v) => v.log.len() <= MAX_LOG && v.waiting.len() <= SEATS && v.start.as_ref().is_none_or(|s| s.top.len() == TOP),
            Tell::Refused { .. } | Tell::Left { .. } => true,
        };
        (ok && w.0.len() <= BLOB_MAX).then_some(w.0)
    }

    pub fn decode(blob: &[u8]) -> Option<Tell> {
        let mut r = R(blob);
        let t = match r.u8()? {
            T_STATE => {
                let round = r.u32()?;
                let casino = r.u8()?;
                casino_of(casino)?;
                let start = match r.u8()? {
                    0 => None,
                    1 => {
                        let (hand, button) = (r.u32()?, r.u8()?);
                        if button as usize >= SEATS {
                            return None;
                        }
                        let mut seats = [(None, 0u32); SEATS];
                        for s in &mut seats {
                            let (some, id, stack) = (r.u8()?, r.u8()?, r.u32()?);
                            let p = match some {
                                0 if id == 0 => None,
                                1 => Some(id),
                                _ => return None,
                            };
                            if stack > AMOUNT_MAX {
                                return None;
                            }
                            *s = (p, stack);
                        }
                        let n = r.u8()? as usize;
                        if n != TOP {
                            return None;
                        }
                        let mut top = Vec::with_capacity(n);
                        for _ in 0..n {
                            let c = r.u8().filter(|&c| c < 52)?;
                            if top.contains(&Card(c)) {
                                return None;
                            }
                            top.push(Card(c));
                        }
                        Some(Start { hand, button, seats, top })
                    }
                    _ => return None,
                };
                let n = r.u8()? as usize;
                if n > MAX_LOG {
                    return None;
                }
                let mut log = Vec::with_capacity(n);
                for _ in 0..n {
                    let (seat, c, to) = (r.u8()?, r.u8()?, r.u32()?);
                    if seat as usize >= SEATS || to > AMOUNT_MAX {
                        return None;
                    }
                    log.push(Rec { seat, what: Move::of(c, to)? });
                }
                if start.is_none() && !log.is_empty() {
                    return None;
                }
                let n = r.u8()? as usize;
                if n > SEATS {
                    return None;
                }
                let waiting = (0..n).map(|_| r.u8()).collect::<Option<Vec<_>>>()?;
                Tell::State(View { round, casino, start, log, waiting })
            }
            T_LEFT => Tell::Left { player: r.u8()?, request: r.u16()? },
            T_REFUSED => Tell::Refused {
                player: r.u8()?,
                why: match r.u8()? {
                    0 => Why::Full,
                    1 => Why::NoSeat,
                    _ => return None,
                },
            },
            _ => return None,
        };
        r.done().then_some(t)
    }
}

/// Whether a view is not older than the one held (rounds count up).
pub fn not_older(held: &View, new: &View) -> bool {
    new.round >= held.round
}

/// A game's copy of a hand, from how it began, with `me` (a seat) at the bottom: the seats
/// turned so that `me` is seat 0, as the single table's screen draws it. `name` gives a
/// seat's words: the player in it, its seat counted from the bottom.
pub fn replica(start: &Start, me: usize, name: &dyn Fn(Option<u8>, usize) -> String) -> Option<(Table, Vec<rules::Event>)> {
    let me = me % SEATS;
    let local = |seat: usize| (seat + SEATS - me) % SEATS;
    let mut seats: Vec<Seat> = Vec::with_capacity(SEATS);
    for l in 0..SEATS {
        let (p, stack) = start.seats[(l + me) % SEATS];
        seats.push(Seat::new(&name(p, l), stack, Style { tightness: 0.5, aggression: 0.5, bluff: 0.0 }));
    }
    let mut t = Table::new(seats, SMALL_BLIND, BIG_BLIND, 0);
    t.button = local(start.button as usize);
    t.hand = start.hand.saturating_sub(1);
    let ev = t.start_hand_from(&start.top)?;
    Some((t, ev))
}

/// Play one choice of the log on a copy of the hand turned for `me`; the events.
pub fn play(table: &mut Table, rec: &Rec, me: usize) -> Result<Vec<rules::Event>, String> {
    table.act((rec.seat as usize + SEATS - me % SEATS) % SEATS, rec.what.action())
}

struct PTable {
    casino: u8,
    /// The host's own table: the truth.
    table: Table,
    humans: [Option<u8>; SEATS],
    /// A human seat whose player got up: stood for until the hand is over.
    leaving: [bool; SEATS],
    waiting: Vec<(u8, u32)>,
    start: Option<Start>,
    log: Vec<Rec>,
    round: u32,
    /// When the next hand is dealt, or the seat on turn chooses (the host's real seconds).
    next_hand: Option<f32>,
    next_choice: Option<f32>,
    turn_since: f32,
    dirty: bool,
    rng: ChaCha8Rng,
}

fn seed(table: u32) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ (u64::from(table) << 17)
}

fn opponent(rng: &mut ChaCha8Rng, i: usize) -> Seat {
    let (lo, hi) = OPPONENT_STACK;
    let stack = (lo + ((hi - lo) as f32 * rules::unit(rng)) as u32) / SMALL_BLIND * SMALL_BLIND;
    Seat::new(&format!("Seat {i}"), stack, Style::random(rng))
}

impl PTable {
    fn new(table: u32, casino: u8) -> PTable {
        let mut rng = ChaCha8Rng::seed_from_u64(seed(table) ^ 0x5EA7);
        let seats = (0..SEATS).map(|i| opponent(&mut rng, i)).collect();
        PTable {
            casino,
            table: Table::new(seats, SMALL_BLIND, BIG_BLIND, seed(table)),
            humans: [None; SEATS],
            leaving: [false; SEATS],
            waiting: Vec::new(),
            start: None,
            log: Vec::new(),
            round: 0,
            next_hand: None,
            next_choice: None,
            turn_since: 0.0,
            dirty: true,
            rng,
        }
    }

    fn seat_of(&self, player: u8) -> Option<usize> {
        self.humans.iter().position(|h| *h == Some(player))
    }

    fn here(&self) -> bool {
        self.humans.iter().any(|h| h.is_some()) || !self.waiting.is_empty()
    }

    fn in_hand(&self) -> bool {
        self.start.is_some() && self.table.street != Street::Over
    }

    /// A player gets up: give up its waiting place and fold on its next turn, if any.
    fn leave(&mut self, player: u8) {
        let before = self.waiting.len();
        self.waiting.retain(|w| w.0 != player);
        let mut changed = self.waiting.len() != before;
        if let Some(i) = self.seat_of(player).filter(|&i| !self.leaving[i]) {
            // Said once: the seat is stood for at once, not after the wait a player has.
            self.leaving[i] = true;
            changed = true;
            if self.table.to_act == Some(i) {
                self.next_choice = None;
            }
        }
        self.dirty |= changed;
    }

    /// Deal the next hand: places given up, the arrivals seated, opponents with no chips
    /// replaced, the cards on top chosen. False when nobody is here to play it.
    fn deal(&mut self, now: f32) -> bool {
        for i in 0..SEATS {
            if self.leaving[i] || self.humans[i].is_some_and(|_| self.table.seats[i].out) {
                self.humans[i] = None;
                self.leaving[i] = false;
                self.table.seats[i] = opponent(&mut self.rng, i);
            }
        }
        let mut waiting = std::mem::take(&mut self.waiting);
        waiting.retain(|&(p, buy_in)| {
            // The first opponent's seat is given up (the last first, so the first stays
            // the bottom seat longest).
            match (0..SEATS).rev().find(|&i| self.humans[i].is_none()) {
                Some(i) => {
                    self.humans[i] = Some(p);
                    self.table.seats[i] = Seat::new("", buy_in, Style { tightness: 0.5, aggression: 0.5, bluff: 0.0 });
                    false
                }
                None => {
                    let _ = buy_in;
                    true
                }
            }
        });
        self.waiting = waiting;
        if !self.humans.iter().any(|h| h.is_some()) {
            return false;
        }
        for i in 0..SEATS {
            if self.humans[i].is_none() && self.table.seats[i].out {
                self.table.seats[i] = opponent(&mut self.rng, i);
            }
        }
        // The cards on top: distinct, from the host's own shuffle.
        let mut deck: Vec<u8> = (0..52).collect();
        for i in (1..deck.len()).rev() {
            let j = (self.rng.next_u32() as usize) % (i + 1);
            deck.swap(i, j);
        }
        let top: Vec<Card> = deck.into_iter().take(TOP).map(Card).collect();
        let mut seats = [(None, 0u32); SEATS];
        for (i, s) in seats.iter_mut().enumerate() {
            *s = (self.humans[i], self.table.seats[i].stack);
        }
        let button = self.table.button as u8;
        let hand_before = self.table.hand;
        if self.table.start_hand_from(&top).is_none() {
            return false;
        }
        self.start = Some(Start { hand: hand_before + 1, button, seats, top });
        self.log.clear();
        self.next_hand = None;
        self.next_choice = None;
        self.turn_since = now;
        self.round += 1;
        self.dirty = true;
        true
    }

    /// The seat on turn chooses `what`: false when it is not its turn or the choice is
    /// not one the table allows.
    fn choose(&mut self, seat: usize, what: Move, now: f32) -> bool {
        if self.table.to_act != Some(seat) || !self.in_hand() {
            return false;
        }
        // A hand that goes on very long has its raises called, so the log stays a bound.
        let what = if self.log.len() + 30 >= MAX_LOG && matches!(what, Move::Raise(_) | Move::AllIn) { Move::Call } else { what };
        if let Move::Raise(to) = what {
            let legal = self.table.legal(seat);
            if legal.raise.is_none() || to == 0 {
                return false;
            }
        }
        if self.table.act(seat, what.action()).is_err() {
            return false;
        }
        self.log.push(Rec { seat: seat as u8, what });
        self.round += 1;
        self.dirty = true;
        self.turn_since = now;
        self.next_choice = None;
        if self.table.street == Street::Over {
            self.next_hand = Some(now + NEXT_HAND_SECONDS);
        }
        true
    }

    /// Only a player still here may check when stood for.
    fn stand(&mut self, seat: usize, now: f32) {
        let fold = self.leaving[seat] || self.table.legal(seat).to_call > 0;
        self.choose(seat, if fold { Move::Fold } else { Move::Call }, now);
    }

    fn tick(&mut self, now: f32) {
        if !self.here() {
            return;
        }
        if !self.in_hand() {
            if self.next_hand.is_none() {
                self.next_hand = Some(now + if self.start.is_none() { 1.0 } else { NEXT_HAND_SECONDS });
            }
            if self.next_hand.is_some_and(|t| now >= t) && !self.deal(now) {
                self.next_hand = Some(now + NEXT_HAND_SECONDS);
            }
            return;
        }
        let Some(seat) = self.table.to_act else { return };
        let human = self.humans[seat];
        let due = match self.next_choice {
            Some(at) => at,
            None => {
                let (lo, hi) = THINK_SECONDS;
                let wait = match human {
                    Some(_) if !self.leaving[seat] => TURN_SECONDS,
                    Some(_) => 0.3,
                    None => lo + (hi - lo) * rules::unit(&mut self.rng),
                };
                self.next_choice = Some(self.turn_since.max(now) + wait);
                return;
            }
        };
        if now < due {
            return;
        }
        if human.is_some() {
            self.stand(seat, now);
        } else {
            let action = self.table.decide(seat);
            let what = match action {
                Action::Fold => Move::Fold,
                Action::Check | Action::Call => Move::Call,
                Action::Raise(to) => Move::Raise(to),
                Action::AllIn => Move::AllIn,
            };
            if !self.choose(seat, what, now) {
                self.stand(seat, now);
            }
        }
    }

    fn view(&self) -> View {
        View { round: self.round, casino: self.casino, start: self.start.clone(), log: self.log.clone(), waiting: self.waiting.iter().map(|w| w.0).collect() }
    }
}

/// The tables the host's game keeps (module notes).
#[derive(Default)]
pub struct PokerHost {
    tables: BTreeMap<u32, PTable>,
}

impl PokerHost {
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    pub fn view(&self, id: u32) -> Option<View> {
        self.tables.get(&id).map(PTable::view)
    }

    /// The host's own table (the test aid's and the tests').
    pub fn table(&self, id: u32) -> Option<&Table> {
        self.tables.get(&id).map(|t| &t.table)
    }

    /// The player in seat `seat` of table `id`.
    pub fn human(&self, id: u32, seat: usize) -> Option<u8> {
        self.tables.get(&id).and_then(|t| t.humans.get(seat).copied().flatten())
    }

    /// What `from` asked of `table`, at `now`. `Some(why)` when the player is to be told
    /// it was turned away. A player is at one table: arriving at another leaves the first.
    pub fn handle(&mut self, now: f32, from: u8, table: u32, intent: &Intent) -> Option<Why> {
        if !intent.in_bounds() {
            return None;
        }
        match *intent {
            Intent::Arrive { casino, buy_in } => {
                for (&t, p) in self.tables.iter_mut() {
                    if t != table {
                        p.leave(from);
                    }
                }
                if !self.tables.contains_key(&table) {
                    if self.tables.len() >= MAX_TABLES {
                        return Some(Why::Full);
                    }
                    self.tables.insert(table, PTable::new(table, casino));
                }
                let p = self.tables.get_mut(&table)?;
                if p.seat_of(from).is_some_and(|i| !p.leaving[i]) || p.waiting.iter().any(|w| w.0 == from) {
                    p.dirty = true;
                    return None;
                }
                // Back before its old seat was given up (a hand is on): the seat stays the hand's,
                // folded for it, and the player waits for the next deal like a new arrival.
                let held = p.leaving.iter().filter(|l| **l).count();
                let taken = p.humans.iter().filter(|h| h.is_some()).count() - held + p.waiting.len();
                if taken >= SEATS {
                    return Some(Why::NoSeat);
                }
                p.waiting.push((from, buy_in));
                p.dirty = true;
                p.next_hand.get_or_insert(now + 1.0);
                None
            }
            Intent::Act(what) => {
                if let Some(p) = self.tables.get_mut(&table) {
                    if let Some(i) = p.seat_of(from).filter(|&i| !p.leaving[i]) {
                        p.choose(i, what, now);
                    }
                }
                None
            }
            Intent::Leave(_) => {
                for p in self.tables.values_mut() {
                    p.leave(from);
                }
                None
            }
        }
    }

    /// The opponents' choices, the next hand, the players too slow.
    pub fn tick(&mut self, now: f32) {
        for p in self.tables.values_mut() {
            p.tick(now);
        }
    }

    /// Every player of a table not `present` any more is gone.
    pub fn gone(&mut self, present: impl Fn(u8) -> bool) {
        for p in self.tables.values_mut() {
            let away: Vec<u8> = p.humans.iter().flatten().copied().chain(p.waiting.iter().map(|w| w.0)).filter(|&q| !present(q)).collect();
            for q in away {
                p.leave(q);
            }
        }
    }

    /// The tables that changed, as every game at them is told; a table nobody is at is
    /// let go once its last hand is told.
    pub fn tells(&mut self) -> Vec<(u32, View)> {
        let out = self.tables.iter_mut().filter_map(|(&id, p)| std::mem::take(&mut p.dirty).then(|| (id, p.view()))).collect();
        self.tables.retain(|_, p| p.here());
        out
    }
}

/// What this game's menu holds of the table it is at, the host's tables, and what it asks
/// of the host.
#[derive(Resource, Default)]
pub struct PokerNet {
    /// The tables this game keeps, when it hosts.
    pub host: PokerHost,
    /// The table the menu is at.
    pub at: Option<u32>,
    /// The table as the host last told it.
    pub view: Option<View>,
    // Keep hearing the host during the fade, without asking for any more plays.
    closing: Option<u32>,
    // The host may already have dealt us in when we ask to leave.
    pub(crate) awaiting_deal: bool,
    // A previous close can still have a reply in flight after a forced exit.
    leave_request: u16,
    // A broadcast can still name the seat after close, before the next Arrive.
    last_deals: std::collections::VecDeque<(u32, Start)>,
    /// Told this game's player was turned away.
    pub refused: Option<Why>,
    /// Asked of the host, to be sent: table, what.
    pub out: Vec<(u32, Intent)>,
}

impl PokerNet {
    /// The menu walks up to a table.
    pub fn arrive(&mut self, table: u32, casino: Casino, buy_in: u32) {
        self.at = Some(table);
        self.closing = None;
        self.awaiting_deal = false;
        self.view = None;
        self.refused = None;
        self.out.push((table, Intent::Arrive { casino: casino_code(casino), buy_in: buy_in.clamp(MIN_CAPS, BUY_IN) }));
    }

    /// The menu asks the host for something at its table.
    pub fn ask(&mut self, intent: Intent) {
        if let Some(t) = self.at {
            self.out.push((t, intent));
        }
    }

    /// Get up before the deal, cancelling any choice the pump hasn't sent.
    pub(crate) fn begin_leave(&mut self) {
        if let Some(t) = self.at.take() {
            // Keep a previous Leave, even if the next Arrive hasn't gone out yet.
            let unsent = self.out.iter().any(|(tb, i)| *tb == t && matches!(i, Intent::Arrive { .. }));
            self.out.retain(|(tb, i)| *tb != t || matches!(i, Intent::Leave(_)));
            if !unsent {
                self.closing = Some(t);
                self.awaiting_deal = true;
                self.leave_request = self.leave_request.wrapping_add(1);
                self.out.push((t, Intent::Leave(self.leave_request)));
            }
        }
    }

    /// Close also handles a menu taken down without an Exit.
    pub fn leave(&mut self) {
        self.begin_leave();
        self.awaiting_deal = false;
        if let (Some(t), Some(start)) = (self.closing.take(), self.view.take().and_then(|v| v.start)) {
            self.last_deals.retain(|(table, _)| *table != t);
            self.last_deals.push_front((t, start));
            self.last_deals.truncate(MAX_TABLES);
        }
        self.refused = None;
    }

    fn hear(&mut self, table: u32, tell: Tell, me: u8) {
        if self.at.or(self.closing) != Some(table) {
            return;
        }
        match tell {
            Tell::State(v) => {
                // Another guest's number may be gone from the same deal.
                let seen = |(t, old): &(u32, Start)| {
                    *t == table && v.start.as_ref().is_some_and(|s| (s.hand, s.button, &s.top) == (old.hand, old.button, &old.top))
                };
                if !v.waiting.contains(&me) && self.last_deals.iter().any(seen) {
                    return;
                }
                // A later deal without us must not displace a final log in the same batch.
                if self.closing.is_some() && v.start.as_ref().is_none_or(|s| s.seats.iter().all(|p| p.0 != Some(me))) {
                    return;
                }
                // An unrelated final broadcast cannot start a visit at a reused
                // table number. Nor may a later deal hide a busted seat's last call.
                let seated = |v: &View| v.start.as_ref().is_some_and(|s| s.seats.iter().any(|p| p.0 == Some(me)));
                if !v.waiting.contains(&me) && !seated(&v) && self.view.as_ref().is_none_or(|old| !old.waiting.contains(&me) && seated(old)) {
                    return;
                }
                if self.view.as_ref().is_none_or(|held| not_older(held, &v)) {
                    self.view = Some(v);
                }
            }
            Tell::Left { player, request } if player == me && self.closing == Some(table) && request == self.leave_request => {
                self.awaiting_deal = false;
            }
            Tell::Refused { player, why } if player == me => self.refused = Some(why),
            Tell::Refused { .. } | Tell::Left { .. } => {}
        }
    }
}

/// Each frame: what the games asked and told, the host's tables, and what is to go out.
pub fn pump(real: Res<Time<Real>>, tables: Option<ResMut<Tables>>, mut net: ResMut<PokerNet>, extra: Option<Res<nvf_play::extra_games::ExtraGames>>) {
    let Some(mut tables) = tables else { return };
    // Poker is an extra game (the original has none): with the host's Extra Co-op Games off
    // the table is not shared, and a guest's message for it is not taken (`extra_games`).
    if !super::native_on(Some(&tables), extra.as_deref()) {
        if net.at.is_some() || net.closing.is_some() || !net.last_deals.is_empty() || net.view.is_some() || !net.host.is_empty() || !net.out.is_empty() {
            *net = PokerNet { leave_request: net.leave_request, ..Default::default() };
        }
        // A guest's poker message that still arrives is dropped (once per batch, for the log).
        if tables.host && !tables.take_actions(game::POKER).is_empty() {
            info!("poker: a guest's message ignored, extra games off");
        }
        return;
    }
    let now = real.elapsed_secs();
    let me = tables.me.unwrap_or(0);
    let host = tables.host;
    if let Some(reset) = tables.seat_resets.remove(&game::POKER) {
        for p in net.host.tables.values_mut() {
            for &player in &reset {
                p.leave(player);
                // Keep the old hand's stacks and automatic fold, but release the ID.
                if let Some(start) = &mut p.start {
                    for (owner, _) in &mut start.seats {
                        if *owner == Some(player) {
                            p.dirty = true;
                            *owner = None;
                        }
                    }
                }
            }
        }
    }
    let mut departures = Vec::new();
    for (from, table, blob) in tables.take_actions(game::POKER) {
        if host {
            if from != me && tables.names.contains_key(&from) {
                if let Some(intent) = Intent::decode(&blob) {
                    if let Intent::Leave(request) = intent {
                        departures.push((table, from, request));
                    }
                    if let Some(why) = net.host.handle(now, from, table, &intent) {
                        tables.send(table, game::POKER, Tell::Refused { player: from, why }.encode().unwrap_or_default());
                    }
                }
            }
        } else if from == 0 {
            if let Some(tell) = Tell::decode(&blob) {
                net.hear(table, tell, me);
            }
        }
    }
    for (table, intent) in std::mem::take(&mut net.out) {
        if host {
            if let Intent::Leave(request) = intent {
                departures.push((table, me, request));
            }
            if let Some(why) = net.host.handle(now, me, table, &intent) {
                net.hear(table, Tell::Refused { player: me, why }, me);
                tables.send(table, game::POKER, Tell::Refused { player: me, why }.encode().unwrap_or_default());
            }
        } else {
            tables.send(table, game::POKER, intent.encode());
        }
    }
    if !host {
        return;
    }
    let names: Vec<u8> = tables.names.keys().copied().collect();
    net.host.gone(|p| names.contains(&p));
    net.host.tick(now);
    for (table, view) in net.host.tells() {
        match Tell::State(view.clone()).encode() {
            Some(blob) => tables.send(table, game::POKER, blob),
            None => warn!("co-op tables: the poker table {table:08X} is too big to tell"),
        }
        net.hear(table, Tell::State(view), me);
    }
    // Queue the acknowledgement after the states on the ordered action stream.
    for (table, player, request) in departures {
        let left = Tell::Left { player, request };
        if player == me {
            net.hear(table, left, me);
        } else {
            tables.send(table, game::POKER, left.encode().unwrap_or_default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u32 = 0x3333;

    fn arrive(buy_in: u32) -> Intent {
        Intent::Arrive { casino: 0, buy_in }
    }

    #[test]
    fn every_intent_round_trips_and_nothing_else_parses() {
        for i in [arrive(150), Intent::Act(Move::Fold), Intent::Act(Move::Call), Intent::Act(Move::Raise(40)), Intent::Act(Move::AllIn), Intent::Leave(37)] {
            assert_eq!(Intent::decode(&i.encode()), Some(i), "{i:?}");
        }
        assert_eq!(Intent::decode(&[]), None);
        assert_eq!(Intent::decode(&[99]), None);
        assert_eq!(Intent::decode(&[I_ACT, 9, 0, 0, 0, 0]), None, "no such choice");
        let mut long = Intent::Leave(37).encode();
        long.push(0);
        assert_eq!(Intent::decode(&long), None, "trailing bytes");
        let mut short = arrive(150).encode();
        short.pop();
        assert_eq!(Intent::decode(&short), None);
    }

    #[test]
    fn an_intents_numbers_are_bounded() {
        assert!(arrive(MIN_CAPS).in_bounds() && arrive(BUY_IN).in_bounds());
        assert!(!arrive(MIN_CAPS - 1).in_bounds(), "under the least buy-in");
        assert!(!arrive(BUY_IN + 1).in_bounds(), "over the most");
        assert!(!Intent::Arrive { casino: 9, buy_in: 150 }.in_bounds(), "no such casino");
        assert!(Intent::Act(Move::Raise(AMOUNT_MAX)).in_bounds());
        assert!(!Intent::Act(Move::Raise(AMOUNT_MAX + 1)).in_bounds());
    }

    fn some_start() -> Start {
        Start { hand: 3, button: 2, seats: [(None, 200), (Some(1), 150), (None, 90), (Some(0), 300), (None, 5)], top: (0..TOP as u8).map(Card).collect() }
    }

    #[test]
    fn the_table_round_trips_and_a_cut_or_hostile_blob_is_not_one() {
        let v = View { round: 7, casino: 2, start: Some(some_start()), log: vec![Rec { seat: 3, what: Move::Raise(30) }, Rec { seat: 4, what: Move::Fold }, Rec { seat: 0, what: Move::Call }, Rec { seat: 1, what: Move::AllIn }], waiting: vec![2, 3] };
        let blob = Tell::State(v.clone()).encode().unwrap();
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v)));
        for n in 0..blob.len() {
            assert_eq!(Tell::decode(&blob[..n]), None, "cut at {n}");
        }
        let empty = View { round: 0, casino: 0, start: None, log: vec![], waiting: vec![] };
        assert_eq!(Tell::decode(&Tell::State(empty.clone()).encode().unwrap()), Some(Tell::State(empty)));
        for why in [Why::Full, Why::NoSeat] {
            let t = Tell::Refused { player: 3, why };
            assert_eq!(Tell::decode(&t.encode().unwrap()), Some(t));
        }
        let at = |n: usize, b: u8| {
            let mut bad = blob.clone();
            bad[n] = b;
            Tell::decode(&bad)
        };
        assert_eq!(at(5, 9), None, "no such casino");
        assert_eq!(at(6, 2), None, "a start flag of 2");
        assert_eq!(at(11, 5), None, "a button past the seats");
        let top_at = 1 + 4 + 1 + 1 + 4 + 1 + SEATS * 6 + 1;
        assert_eq!(at(top_at, 52), None, "a card past the deck");
        assert_eq!(at(top_at + 1, 0), None, "a card twice");
        // A log with no hand.
        let mut no_start = Tell::State(View { round: 1, casino: 0, start: None, log: vec![], waiting: vec![] }).encode().unwrap();
        no_start[7] = 1;
        assert_eq!(Tell::decode(&no_start), None, "a choice with no hand to make it in");
    }

    #[test]
    fn the_biggest_table_fits_the_blob() {
        let top: Vec<Card> = (0..TOP as u8).map(Card).collect();
        let start = Start { hand: u32::MAX, button: 4, seats: [(Some(255), AMOUNT_MAX); SEATS], top };
        let log: Vec<Rec> = (0..MAX_LOG).map(|i| Rec { seat: (i % SEATS) as u8, what: Move::Raise(AMOUNT_MAX) }).collect();
        let v = View { round: u32::MAX, casino: 4, start: Some(start), log, waiting: vec![1, 2, 3, 4, 5] };
        let blob = Tell::State(v.clone()).encode().expect("the longest hand fits under the blob limit");
        assert!(blob.len() <= BLOB_MAX, "{}", blob.len());
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v.clone())));
        let mut long = v;
        long.log.push(Rec { seat: 0, what: Move::Fold });
        assert_eq!(Tell::State(long).encode(), None, "a log past the bound is never sent");
    }

    /// A game's copy of the table, followed as `coop_tables::poker`'s menu follows it.
    struct Follower {
        me: u8,
        hand: u32,
        played: usize,
        rot: usize,
        table: Option<Table>,
    }

    impl Follower {
        fn new(me: u8) -> Follower {
            Follower { me, hand: 0, played: 0, rot: 0, table: None }
        }

        fn follow(&mut self, v: &View) {
            let Some(start) = &v.start else { return };
            if self.hand != start.hand {
                self.rot = start.seats.iter().position(|(p, _)| *p == Some(self.me)).unwrap_or(0);
                let (t, _) = replica(start, self.rot, &|p, l| format!("{p:?}{l}")).expect("a hand deals on the copy");
                self.table = Some(t);
                (self.hand, self.played) = (start.hand, 0);
            }
            while self.played < v.log.len() {
                let t = self.table.as_mut().unwrap();
                play(t, &v.log[self.played], self.rot).unwrap_or_else(|e| panic!("choice {} of hand {}: {e}", self.played, self.hand));
                self.played += 1;
            }
        }

        /// The copy's seats turned back to the host's order: stack, hole cards.
        fn seats(&self) -> Vec<(u32, Vec<Card>)> {
            let t = self.table.as_ref().unwrap();
            (0..SEATS).map(|host| (host + SEATS - self.rot) % SEATS).map(|l| (t.seats[l].stack, t.seats[l].hole.clone())).collect()
        }
    }

    fn truth(h: &PokerHost) -> Vec<(u32, Vec<Card>)> {
        let t = h.table(T).unwrap();
        t.seats.iter().map(|s| (s.stack, s.hole.clone())).collect()
    }

    /// The host's game with `players` at the table, run for `hands` hands: the players
    /// call (or check) on their turn; every game's copy equals the host's at every change.
    fn run(players: &[u8], hands: u32, mut raise: bool) {
        let mut h = PokerHost::default();
        let mut now = 0.0;
        for &p in players {
            assert_eq!(h.handle(now, p, T, &arrive(150)), None);
        }
        let mut followers: Vec<Follower> = players.iter().map(|&p| Follower::new(p)).collect();
        let mut done = 0;
        let mut last_hand = 0;
        for _ in 0..40_000 {
            now += 0.25;
            h.tick(now);
            let tells = h.tells();
            for (_, v) in &tells {
                let blob = Tell::State(v.clone()).encode().expect("a table fits");
                let Some(Tell::State(v)) = Tell::decode(&blob) else { panic!("a tell reads") };
                for f in &mut followers {
                    f.follow(&v);
                    if f.table.is_some() && v.start.as_ref().is_some_and(|s| s.seats.iter().any(|x| x.0 == Some(f.me))) {
                        assert_eq!(f.seats(), truth(&h), "player {}'s copy equals the host's table after round {}", f.me, v.round);
                    }
                }
            }
            let snap = h.table(T).map(|t| (t.to_act.map(|seat| (seat, t.legal(seat).raise.is_some(), t.current_bet, t.big_blind, t.legal(seat).to_call)), t.hand, t.street));
            if let Some((turn, hand, street)) = snap {
                if let Some((seat, can_raise, bet, blind, to_call)) = turn {
                    if let Some(p) = h.human(T, seat) {
                        let what = if to_call > 0 { Move::Fold } else if raise && can_raise && hand % 2 == 0 { Move::Raise(bet + blind * 2) } else { Move::Call };
                        raise = !raise || hand % 3 != 0;
                        h.handle(now, p, T, &Intent::Act(what));
                    }
                }
                if hand != last_hand && street == Street::Over {
                    last_hand = hand;
                    done += 1;
                }
                if done >= hands {
                    return;
                }
            }
        }
        panic!("{hands} hands not played: {done}");
    }

    #[test]
    fn one_player_plays_hands_and_its_copy_is_the_hosts_table() {
        run(&[0], 6, false);
        run(&[1], 6, true);
    }

    #[test]
    fn two_players_and_the_opponents_play_the_same_hands_on_two_copies() {
        run(&[0, 2], 8, true);
    }

    #[test]
    fn five_players_fill_the_table_and_a_sixth_is_turned_away() {
        let mut h = PokerHost::default();
        for p in 0..SEATS as u8 {
            assert_eq!(h.handle(0.0, p, T, &arrive(150)), None);
        }
        assert_eq!(h.handle(0.0, 9, T, &arrive(150)), Some(Why::NoSeat));
        h.tick(2.0);
        let v = h.view(T).unwrap();
        let start = v.start.expect("dealt once somebody is here");
        assert!(start.seats.iter().all(|s| s.0.is_some() && s.1 == 150), "every seat is a player's");
        let before = h.tells();
        assert_eq!(h.handle(0.0, 0, T, &arrive(150)), None, "walking up again is not a second seat");
        assert_eq!(h.tells(), before, "the new menu needs the current hand");
        assert!(v.waiting.is_empty());
    }

    #[test]
    fn a_player_walks_up_waits_for_the_next_hand_and_takes_an_opponents_seat() {
        let mut h = PokerHost::default();
        h.handle(0.0, 0, T, &arrive(150));
        h.tick(2.0);
        let first = h.view(T).unwrap();
        assert_eq!(first.start.as_ref().map(|s| s.hand), Some(1));
        h.handle(2.0, 1, T, &arrive(120));
        assert_eq!(h.view(T).unwrap().waiting, vec![1], "it waits, the hand under way is not its");
        assert_eq!(h.view(T).unwrap().start, first.start);
        // Played out by standing for the slow: the next hand seats it.
        let mut now = 2.0;
        while h.view(T).unwrap().start.as_ref().map(|s| s.hand) == Some(1) {
            now += 1.0;
            h.tick(now);
            assert!(now < 2000.0);
        }
        let second = h.view(T).unwrap();
        assert!(second.waiting.is_empty());
        let seated: Vec<_> = second.start.unwrap().seats.iter().filter_map(|s| s.0.map(|p| (p, s.1))).collect();
        assert!(seated.contains(&(1, 120)), "{seated:?}: the second player sits with its buy-in");
    }

    #[test]
    fn leaving_the_big_blind_keeps_the_other_clock_and_folds_at_a_free_check() {
        for dropped in [false, true] {
            let mut h = PokerHost::default();
            for p in 0..SEATS as u8 {
                h.handle(0.0, p, T, &arrive(150));
            }
            h.tick(1.0);
            h.tick(2.0); // Seat 3's clock starts.
            let blind = h.human(T, 2).unwrap();
            if dropped {
                h.gone(|p| p != blind);
            } else {
                h.handle(10.0, blind, T, &Intent::Leave(1));
            }
            h.tick(10.0);
            h.tick(2.0 + TURN_SECONDS);
            assert!(h.table(T).unwrap().seats[3].folded, "the original deadline still applies");
            for seat in [4, 0, 1] {
                let p = h.human(T, seat).unwrap();
                h.handle(50.0, p, T, &Intent::Act(Move::Call));
            }
            assert_eq!(h.table(T).unwrap().to_act, Some(2));
            assert_eq!(h.table(T).unwrap().legal(2).to_call, 0);
            h.tick(50.0);
            h.tick(51.0);
            assert!(h.table(T).unwrap().seats[2].folded);
        }
    }

    #[test]
    fn a_player_that_leaves_has_its_hand_folded_and_its_seat_given_to_an_opponent() {
        let mut h = PokerHost::default();
        h.handle(0.0, 0, T, &arrive(150));
        h.handle(0.0, 1, T, &arrive(150));
        h.tick(2.0);
        let hand = h.view(T).unwrap().start.unwrap();
        assert_eq!(hand.hand, 1);
        h.handle(2.0, 1, T, &Intent::Leave(1));
        let seat_of_1 = hand.seats.iter().position(|s| s.0 == Some(1)).unwrap();
        let mut now = 2.0;
        while h.table(T).unwrap().street != Street::Over {
            now += 0.25;
            h.tick(now);
            // The other player checks, or folds to a bet: it must keep its chips. The table
            // is dealt with a random shuffle, and a player that called everything could bust
            // in this hand; with no human left no next hand is dealt (the table is let go),
            // which is not what this test is about.
            if let Some(seat) = h.table(T).unwrap().to_act {
                if h.human(T, seat) == Some(0) {
                    let owed = h.table(T).unwrap().legal(seat).to_call > 0;
                    h.handle(now, 0, T, &Intent::Act(if owed { Move::Fold } else { Move::Call }));
                }
            }
            assert!(now < 3000.0);
        }
        let log = h.view(T).unwrap().log;
        if let Some(r) = log.iter().find(|r| r.seat as usize == seat_of_1) {
            assert_eq!(r.what, Move::Fold, "the leaver's first choice was a fold");
        }
        while h.view(T).unwrap().start.map(|s| s.hand) == Some(1) {
            now += 0.5;
            h.tick(now);
            assert!(now < 3100.0);
        }
        let next = h.view(T).unwrap().start.unwrap();
        assert!(next.seats.iter().all(|s| s.0 != Some(1)), "an opponent has the seat now");
    }

    #[test]
    fn a_player_that_sits_on_its_turn_is_stood_for() {
        let mut h = PokerHost::default();
        h.handle(0.0, 0, T, &arrive(150));
        h.tick(2.0);
        let mut now = 2.0;
        // Run to the human's turn without acting for it.
        let mut waited = 0.0;
        loop {
            now += 0.25;
            h.tick(now);
            if h.table(T).unwrap().to_act.is_some_and(|s| h.human(T, s).is_some()) {
                break;
            }
            assert!(now < 500.0);
        }
        let before = h.view(T).unwrap().log.len();
        while h.view(T).unwrap().log.len() == before {
            now += 0.5;
            waited += 0.5;
            h.tick(now);
            assert!(waited < TURN_SECONDS + 20.0, "the table did not wait for ever");
        }
        assert!(waited >= TURN_SECONDS - 1.0, "{waited}");
        let r = *h.view(T).unwrap().log.last().unwrap();
        assert!(matches!(r.what, Move::Fold | Move::Call), "{r:?}");
    }

    #[test]
    fn a_choice_out_of_turn_or_from_a_stranger_changes_nothing() {
        let mut h = PokerHost::default();
        h.handle(0.0, 0, T, &arrive(150));
        h.handle(0.0, 1, T, &arrive(150));
        h.tick(2.0);
        let before = h.view(T).unwrap();
        let on_turn = h.table(T).unwrap().to_act.unwrap();
        let other = (0..SEATS).find(|&s| s != on_turn && h.human(T, s).is_some());
        if let Some(other) = other {
            h.handle(2.0, h.human(T, other).unwrap(), T, &Intent::Act(Move::Fold));
        }
        h.handle(2.0, 7, T, &Intent::Act(Move::AllIn));
        h.handle(2.0, 0, 0x9999, &Intent::Act(Move::AllIn));
        assert_eq!(h.view(T).unwrap().log, before.log);
        assert_eq!(h.view(T).unwrap().round, before.round);
    }

    #[test]
    fn a_player_gone_is_stood_for_and_the_table_goes_on_and_a_return_waits_for_the_next_hand() {
        let mut h = PokerHost::default();
        h.handle(0.0, 0, T, &arrive(150));
        h.handle(0.0, 1, T, &arrive(150));
        h.tick(2.0);
        h.tells();
        let seat = (0..SEATS).find(|&s| h.human(T, s) == Some(1)).unwrap();
        // Said every frame, as the pump does: the hand still plays out.
        let hand_before = h.view(T).unwrap().start.unwrap();
        let mut now = 2.0;
        let mut told = 0;
        while h.table(T).unwrap().street != Street::Over {
            now += 0.25;
            h.gone(|p| p != 1);
            h.tick(now);
            told += h.tells().len();
            if let Some(s) = h.table(T).unwrap().to_act {
                if h.human(T, s) == Some(0) {
                    h.handle(now, 0, T, &Intent::Act(Move::Call));
                }
            }
            assert!(now < 2500.0, "the hand is played out with the player gone");
        }
        assert!(told < 400, "a change is told once, not every frame: {told}");
        // It comes back while the seat is still its hand's: the seat is not rewritten.
        let mut h2 = PokerHost::default();
        h2.handle(0.0, 0, T, &arrive(150));
        h2.handle(0.0, 1, T, &arrive(150));
        h2.tick(2.0);
        h2.handle(2.0, 1, T, &Intent::Leave(1));
        let stacks: Vec<u32> = h2.table(T).unwrap().seats.iter().map(|s| s.stack).collect();
        assert_eq!(h2.handle(2.0, 1, T, &arrive(150)), None);
        assert_eq!(h2.table(T).unwrap().seats.iter().map(|s| s.stack).collect::<Vec<_>>(), stacks, "the hand's seats are as they were");
        assert_eq!(h2.view(T).unwrap().waiting, vec![1]);
        let _ = (seat, hand_before);
    }

    #[test]
    fn a_player_gone_leaves_and_an_empty_table_is_let_go() {
        let mut h = PokerHost::default();
        h.handle(0.0, 0, T, &arrive(150));
        h.tick(2.0);
        h.tells();
        h.gone(|_| false);
        let mut now = 2.0;
        while !h.is_empty() {
            now += 0.5;
            h.tick(now);
            h.tells();
            assert!(now < 3000.0, "the hand is played out folded, then the table goes");
        }
    }

    #[test]
    fn no_more_tables_than_the_host_keeps() {
        let mut h = PokerHost::default();
        for i in 0..MAX_TABLES as u32 {
            assert_eq!(h.handle(0.0, (i % 200) as u8, 100 + i, &arrive(150)), None);
        }
        assert_eq!(h.handle(0.0, 250, 9999, &arrive(150)), Some(Why::Full));
    }

    #[test]
    fn a_deal_without_the_busted_seat_cannot_hide_its_last_call() {
        let mut n = PokerNet::default();
        n.arrive(T, Casino::Tops, 100);
        let start = Start {
            hand: 1,
            button: 4,
            seats: [(Some(0), 200), (None, 200), (None, 200), (Some(1), 100), (Some(2), 150)],
            top: "6h 8h 3c Ac Kc 6s 8s 5d Ad Kd Qs 2s 4c 7h Qh 9d Qd Jh Tc Ts"
                .split_whitespace().map(|s| Card::parse(s).unwrap()).collect(),
        };
        let log = [(3, Move::AllIn), (4, Move::AllIn), (0, Move::Call), (1, Move::Fold), (2, Move::Fold)]
            .into_iter().map(|(seat, what)| Rec { seat, what }).collect();
        let last = View { round: 6, casino: 0, start: Some(start.clone()), log, waiting: vec![] };
        let mut copy = Follower::new(1);
        copy.follow(&last);
        assert_eq!(copy.seats().iter().map(|s| s.0).collect::<Vec<_>>(), [50, 195, 190, 0, 415]);
        n.hear(T, Tell::State(last.clone()), 1);
        let mut next = Start { hand: 2, button: 0, ..start };
        next.seats[3] = (None, 200);
        n.hear(T, Tell::State(View { round: 7, casino: 0, start: Some(next), log: vec![], waiting: vec![] }), 1);
        assert_eq!(n.view, Some(last));
    }

    #[test]
    fn a_retired_tables_last_broadcast_cannot_start_a_guests_first_visit() {
        let mut h = PokerHost::default();
        let last = View { round: 7, casino: 0, start: Some(some_start()), log: vec![], waiting: vec![] };
        let mut n = PokerNet::default();
        n.arrive(T, Casino::Tops, 150);
        n.hear(T, Tell::State(last), 2);
        assert!(n.view.is_none());
        h.handle(0.0, 2, T, &n.out.pop().unwrap().1);
        n.hear(T, Tell::State(h.tells().pop().unwrap().1), 2);
        let waiting = n.view.as_ref().unwrap();
        assert_eq!(waiting.round, 0);
        assert_eq!(waiting.waiting, [2]);
        h.tick(1.0);
        n.hear(T, Tell::State(h.tells().pop().unwrap().1), 2);
        let deal = n.view.unwrap();
        assert_eq!(deal.round, 1);
        assert!(deal.start.unwrap().seats.iter().any(|s| s.0 == Some(2)));
    }

    #[test]
    fn the_game_follows_the_table_and_keeps_only_the_newest_state() {
        let mut n = PokerNet::default();
        n.arrive(T, Casino::Gomorrah, 150);
        assert_eq!(n.out, vec![(T, Intent::Arrive { casino: 1, buy_in: 150 })]);
        n.out.clear(); // the Arrive has gone out: a seat is taken
        let v = |round| View { round, casino: 1, start: None, log: vec![], waiting: vec![1] };
        n.hear(T, Tell::State(v(4)), 1);
        n.hear(T, Tell::State(v(3)), 1);
        assert_eq!(n.view.as_ref().map(|v| v.round), Some(4));
        n.hear(0x99, Tell::State(v(9)), 1);
        assert_eq!(n.view.as_ref().map(|v| v.round), Some(4), "another table's state is not this one's");
        n.hear(T, Tell::Refused { player: 2, why: Why::Full }, 1);
        assert_eq!(n.refused, None);
        n.hear(T, Tell::Refused { player: 1, why: Why::NoSeat }, 1);
        assert_eq!(n.refused, Some(Why::NoSeat));
        n.leave();
        n.leave();
        assert_eq!(n.out.iter().filter(|(_, i)| matches!(i, Intent::Leave(_))).count(), 1);
    }

    #[test]
    fn the_host_takes_no_poker_message_while_the_extra_games_are_off() {
        use nvf_play::extra_games::ExtraGames;
        let run = |on: bool| {
            let mut app = App::new();
            let mut games = ExtraGames::default();
            games.set_own(on);
            let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
            tables.names.insert(1, "Guest".into());
            tables.actions_in.push((1, T, game::POKER, arrive(150).encode()));
            app.init_resource::<Time<Real>>().insert_resource(tables).init_resource::<PokerNet>().insert_resource(games).add_systems(Update, pump);
            app.update();
            let queued = app.world().resource::<Tables>().actions_in.len();
            assert_eq!(queued, 0, "the poker message is taken off the queue either way");
            app.world().resource::<PokerNet>().host.is_empty()
        };
        assert!(run(false), "off: the host seats nobody");
        assert!(!run(true), "on: the guest is seated");
    }

    #[test]
    fn retiring_an_already_leaving_owner_still_publishes_the_change() {
        let mut games = nvf_play::extra_games::ExtraGames::default();
        games.set_own(true);
        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(1, "Replacement".into());
        tables.seat_resets.entry(game::POKER).or_default().insert(1);
        let mut net = PokerNet::default();
        net.host.handle(0.0, 1, T, &arrive(150));
        net.host.tick(1.0);
        net.host.handle(1.0, 1, T, &Intent::Leave(1));
        let before = net.host.tells().pop().unwrap().1;
        assert_eq!(before.start.as_ref().unwrap().seats[4].0, Some(1));
        let mut app = App::new();
        app.init_resource::<Time<Real>>().insert_resource(tables).insert_resource(net).insert_resource(games).add_systems(Update, pump);
        app.update();
        let sent = &app.world().resource::<Tables>().actions_out;
        assert_eq!(sent.len(), 1);
        let Some(Tell::State(after)) = Tell::decode(&sent[0].2) else { panic!() };
        assert_eq!(after.start.unwrap().seats[4].0, None);
        assert_eq!((after.round, after.log), (before.round, before.log));
    }

    #[test]
    fn the_host_acknowledges_leave_after_the_final_table_update() {
        let mut games = nvf_play::extra_games::ExtraGames::default();
        games.set_own(true);
        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(1, "Guest".into());
        for intent in [arrive(150), Intent::Leave(37)] {
            tables.actions_in.push((1, T, game::POKER, intent.encode()));
        }
        let mut app = App::new();
        app.init_resource::<Time<Real>>().insert_resource(tables).init_resource::<PokerNet>().insert_resource(games).add_systems(Update, pump);
        app.update();
        let sent = &app.world().resource::<Tables>().actions_out;
        assert_eq!(sent.len(), 2);
        assert!(matches!(Tell::decode(&sent[0].2), Some(Tell::State(v)) if v.waiting.is_empty()));
        assert_eq!(Tell::decode(&sent[1].2), Some(Tell::Left { player: 1, request: 37 }));
        assert_eq!(Intent::decode(&sent[1].2), None);
    }

    #[test]
    fn a_previous_departure_cannot_acknowledge_the_next_one() {
        let mut n = PokerNet::default();
        let leave = |net: &mut PokerNet| {
            net.arrive(T, Casino::Tops, 150);
            net.out.clear();
            net.begin_leave();
            let (_, Intent::Leave(request)) = net.out.pop().unwrap() else { panic!() };
            Tell::Left { player: 1, request }
        };
        let stale = leave(&mut n);
        n.leave();
        let current = leave(&mut n);
        n.hear(T, stale, 1);
        n.hear(T + 1, current.clone(), 1);
        n.hear(T, current.clone(), 2);
        assert!(n.awaiting_deal);
        n.hear(T, current, 1);
        assert!(!n.awaiting_deal);
    }

    #[test]
    fn visiting_a_second_table_does_not_reopen_the_first_tables_stack() {
        let mut n = PokerNet::default();
        let mut old = View { round: 7, casino: 0, start: Some(some_start()), log: vec![], waiting: vec![] };
        for table in [T, T + 1] {
            n.arrive(table, Casino::Tops, 150);
            n.out.clear();
            n.hear(table, Tell::State(old.clone()), 1);
            assert!(n.view.is_some());
            n.leave();
        }
        n.arrive(T, Casino::Tops, 150);
        n.hear(T, Tell::State(old.clone()), 1);
        assert!(n.view.is_none());
        old.start.as_mut().unwrap().seats[3].0 = None;
        n.hear(T, Tell::State(old.clone()), 1);
        assert!(n.view.is_none());
        old.waiting.push(1);
        n.hear(T, Tell::State(old), 1);
        assert_eq!(n.view.unwrap().waiting, [1]);
    }

    #[test]
    fn leaving_before_the_arrive_went_out_tells_nothing() {
        let mut n = PokerNet::default();
        n.arrive(T, Casino::Gomorrah, 150);
        n.leave();
        assert!(n.out.is_empty(), "{:?}", n.out);
    }
}
