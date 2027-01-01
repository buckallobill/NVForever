//! The shared roulette wheel on the players' actions (docs/spec-notes/coop-shared-tables.md
//! §9): what a guest's game asks of the host ([`Intent`]), what the host tells every game
//! ([`Tell`]), and the systems that carry them ([`pump`]). The host's game owns the wheel:
//! it keeps one [`RouletteHost`] table per wheel in the world, picks the pocket of every
//! spin and tells it to every game at the table; each game then pays **its own player's**
//! bets against that pocket (each player's chips are its own, as at the blackjack table).
//! A guest only asks: bets as it places them, a spin, getting up.
//!
//! A wheel is named by its reference in the world (`table` of the action), or by its
//! casino when its script gives none. Every blob is under [`BLOB_MAX`]; one that does not
//! parse, or names something out of bounds, is ignored here and refused by the host's
//! guard first (nvforever `coop/tables.rs`, which reads the same [`Intent::in_bounds`]).
//! [design: NVForever's own co-op addition.]

use super::{game, Tables, R, W};
use nvf_play::script::ScriptState;
use bevy::prelude::*;
use fnv_game::roulette as rules;
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use std::collections::BTreeMap;

/// The longest blob an action carries (`nvf_coop::action::BLOB_MAX`).
pub const BLOB_MAX: usize = 1024;
/// The largest stake a bet may be [design: far past any casino's].
pub const BET_MAX: u32 = 1_000_000;
/// A shared spin pays the host's list, so all the player's bets must fit [design].
pub const MAX_BETS: usize = 24;
/// The most bet points: the grid and the outside places (`fnv_game::roulette::points`).
pub const POINTS: usize = rules::GRID_ROWS.len() * rules::GRID_COLUMNS as usize + rules::OUTSIDE_SPOTS as usize;
/// The most players at a wheel (the host and its guests, as at the blackjack table).
pub const MAX_SEATS: usize = fnv_game::blackjack::shared::MAX_SEATS;
/// The most wheels the host keeps at once [design: the players are few].
pub const MAX_TABLES: usize = 16;
/// How long a spin keeps the wheel from betting: the spin, then the result [design].
pub const ROUND_SECONDS: f32 = crate::roulette::SPIN_SECONDS + crate::roulette::RESULT_SECONDS;
/// [design] Bound the backlog even if a broken peer sends a new result every frame.
const MAX_PENDING_SPINS: usize = 16;
/// A player's bets together may not pass this many chips [design: a game's chips].
pub const TOTAL_MAX: u64 = 1_000_000_000;
/// The longest a player that has finished betting waits for the others' bets before the
/// ball is thrown anyway (seconds) [design: a table must not wait for a player who stepped away].
pub const BET_WAIT: f32 = 60.0;

/// One bet as it crosses the wire: the point's index in [`rules::points`], the stake.
pub type Bet = (u8, u32);

/// What a game asks of the host's wheel. The player is the sender (the host stamps it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// Walk up to the wheel with the rules of the table's script.
    Arrive { visit: u16, casino: u32, min: u32, max: u32 },
    /// The betting round seen and the player's whole slip for that round.
    Bets(u32, Vec<Bet>),
    /// Finish betting: the ball is thrown when every player with bets down has finished
    /// (or one has waited [`BET_WAIT`]).
    Spin(u32),
    /// Get up.
    Leave,
}

/// Why the host turned a player away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The host's game has no such casino.
    Closed,
    /// No place at the wheel (or no more wheels).
    Full,
}

/// One player at the wheel as everyone sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatView {
    pub player: u8,
    /// The Arrive this seat belongs to. A recreated wheel can reuse a round.
    pub visit: u16,
    /// Its bets, as it told them (before the spin) or as they stood when the ball was
    /// thrown (the spin it is in).
    pub bets: Vec<Bet>,
    /// In the spin under way (it had bets down when the ball was thrown).
    pub in_spin: bool,
    /// Pressed Finish Bet: done betting for this spin (any change of its bets takes it back).
    pub done: bool,
}

/// What the wheel is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Betting,
    /// The ball is thrown: [`View::pocket`] it will stop in, [`View::clip`] the spin
    /// sequence the wheel plays.
    Spinning,
}

/// The wheel as the host tells it: the whole of it, so one that is missed, repeated or
/// late changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub casino: u32,
    pub min: u32,
    pub max: u32,
    /// Counts up at the start of a spin and again at its end.
    pub round: u32,
    pub phase: Phase,
    pub pocket: u8,
    pub clip: u8,
    pub seats: Vec<SeatView>,
}

/// What the host tells the games.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tell {
    State(View),
    Refused { player: u8, visit: u16, why: Why },
}

const I_ARRIVE: u8 = 1;
const I_BETS: u8 = 2;
const I_SPIN: u8 = 3;
const I_LEAVE: u8 = 4;
const T_STATE: u8 = 16;
const T_REFUSED: u8 = 17;

/// Whether the bets are ones a wheel's game makes: no more than [`MAX_BETS`], each at a
/// point there is, a point once, each stake 1 to [`BET_MAX`], all together under
/// [`TOTAL_MAX`].
pub fn bets_in_bounds(bets: &[Bet]) -> bool {
    if bets.len() > MAX_BETS {
        return false;
    }
    let mut seen = [false; POINTS];
    let mut total = 0u64;
    for &(p, a) in bets {
        let Some(slot) = seen.get_mut(p as usize) else { return false };
        if *slot || a == 0 || a > BET_MAX {
            return false;
        }
        *slot = true;
        total += u64::from(a);
    }
    total <= TOTAL_MAX
}

/// The index of a bet point (`D12`) in [`rules::points`].
pub fn point_index(point: &str) -> Option<u8> {
    rules::points().iter().position(|p| p.eq_ignore_ascii_case(point)).map(|i| i as u8)
}

/// The bet point of an index.
pub fn point_of(index: u8) -> Option<String> {
    rules::points().into_iter().nth(index as usize)
}

impl Intent {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Intent::Arrive { visit, casino, min, max } => w.u8(I_ARRIVE).u16(*visit).u32(*casino).u32(*min).u32(*max),
            Intent::Bets(round, bets) => {
                put_bets(w.u8(I_BETS).u32(*round), bets);
                &mut w
            }
            Intent::Spin(round) => w.u8(I_SPIN).u32(*round),
            Intent::Leave => w.u8(I_LEAVE),
        };
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Intent> {
        let mut r = R(blob);
        let i = match r.u8()? {
            I_ARRIVE => Intent::Arrive { visit: r.u16()?, casino: r.u32()?, min: r.u32()?, max: r.u32()? },
            I_BETS => {
                let round = r.u32()?;
                let n = r.u8()? as usize;
                if n > MAX_BETS {
                    return None;
                }
                Intent::Bets(round, (0..n).map(|_| Some((r.u8()?, r.u32()?))).collect::<Option<Vec<_>>>()?)
            }
            I_SPIN => Intent::Spin(r.u32()?),
            I_LEAVE => Intent::Leave,
            _ => return None,
        };
        r.done().then_some(i)
    }

    /// Whether its numbers are ones a wheel's game makes (the host's guard drops the
    /// rest): limits 1 to [`BET_MAX`] with the least no more than the most, bets within
    /// [`bets_in_bounds`].
    pub fn in_bounds(&self) -> bool {
        match self {
            Intent::Arrive { min, max, .. } => (1..=BET_MAX).contains(min) && (*min..=BET_MAX).contains(max),
            Intent::Bets(_, bets) => bets_in_bounds(bets),
            Intent::Spin(_) | Intent::Leave => true,
        }
    }
}

fn put_bets(w: &mut W, bets: &[Bet]) {
    w.u8(bets.len().min(255) as u8);
    for &(p, a) in bets {
        w.u8(p).u32(a);
    }
}

fn get_bets(r: &mut R) -> Option<Vec<Bet>> {
    let n = r.u8()? as usize;
    if n > MAX_BETS {
        return None;
    }
    let bets = (0..n).map(|_| Some((r.u8()?, r.u32()?))).collect::<Option<Vec<_>>>()?;
    bets_in_bounds(&bets).then_some(bets)
}

impl Tell {
    /// The blob, or `None` past the action's size (a wheel never makes one: its bets are
    /// bounded, a test holds the biggest under it).
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = W::default();
        match self {
            Tell::State(v) => {
                w.u8(T_STATE).u32(v.casino).u32(v.min).u32(v.max).u32(v.round).u8(matches!(v.phase, Phase::Spinning) as u8).u8(v.pocket).u8(v.clip);
                w.u8(v.seats.len().min(255) as u8);
                for s in &v.seats {
                    w.u8(s.player).u16(s.visit).u8(s.in_spin as u8 | (s.done as u8) << 1);
                    put_bets(&mut w, &s.bets);
                }
            }
            Tell::Refused { player, visit, why } => {
                w.u8(T_REFUSED).u8(*player).u16(*visit).u8(match why {
                    Why::Closed => 0,
                    Why::Full => 1,
                });
            }
        }
        let ok = match self {
            Tell::State(v) => v.seats.len() <= MAX_SEATS && v.seats.iter().all(|s| s.bets.len() <= MAX_BETS),
            Tell::Refused { .. } => true,
        };
        (ok && w.0.len() <= BLOB_MAX).then_some(w.0)
    }

    pub fn decode(blob: &[u8]) -> Option<Tell> {
        let mut r = R(blob);
        let t = match r.u8()? {
            T_STATE => {
                let (casino, min, max, round) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
                let phase = match r.u8()? {
                    0 => Phase::Betting,
                    1 => Phase::Spinning,
                    _ => return None,
                };
                let (pocket, clip) = (r.u8()?, r.u8()?);
                if min == 0 || max < min || max > BET_MAX || pocket as usize >= rules::POCKETS || !(1..=3).contains(&clip) {
                    return None;
                }
                let n = r.u8()? as usize;
                if n > MAX_SEATS {
                    return None;
                }
                let mut seats = Vec::with_capacity(n);
                for _ in 0..n {
                    let player = r.u8()?;
                    let visit = r.u16()?;
                    let flags = r.u8()?;
                    if flags > 3 {
                        return None;
                    }
                    seats.push(SeatView { player, visit, in_spin: flags & 1 != 0, done: flags & 2 != 0, bets: get_bets(&mut r)? });
                }
                Tell::State(View { casino, min, max, round, phase, pocket, clip, seats })
            }
            T_REFUSED => Tell::Refused {
                player: r.u8()?,
                visit: r.u16()?,
                why: match r.u8()? {
                    0 => Why::Closed,
                    1 => Why::Full,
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

struct Seat {
    player: u8,
    visit: u16,
    bets: Vec<Bet>,
    in_spin: bool,
    done: bool,
    // Leave cannot remove the locked slip before the spin has been told.
    leaving: bool,
}

struct Wheel {
    casino: u32,
    min: u32,
    max: u32,
    round: u32,
    phase: Phase,
    pocket: u8,
    clip: u8,
    /// When the ball was thrown (the host's real seconds).
    thrown: f32,
    /// When the first player finished betting this round.
    first_done: Option<f32>,
    /// The pocket of the next spin, set by the host's test aid.
    forced: Option<u8>,
    seats: Vec<Seat>,
    dirty: bool,
    rng: ChaCha8Rng,
}

/// A seed for a wheel: different every time.
fn seed(table: u32) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ (u64::from(table) << 17)
}

impl Wheel {
    fn view(&self) -> View {
        View {
            casino: self.casino,
            min: self.min,
            max: self.max,
            round: self.round,
            phase: self.phase,
            pocket: self.pocket,
            clip: self.clip,
            seats: self.seats.iter().map(|s| SeatView { player: s.player, visit: s.visit, bets: s.bets.clone(), in_spin: s.in_spin, done: s.done }).collect(),
        }
    }

    fn seat(&mut self, player: u8) -> Option<&mut Seat> {
        self.seats.iter_mut().find(|s| s.player == player)
    }

    /// The ball is thrown when everyone with bets down has finished (`force`: the pocket
    /// the host's test aid chose), or the first to finish has waited long enough.
    fn throw(&mut self, now: f32) {
        if self.phase != Phase::Betting {
            return;
        }
        let ready = self.seats.iter().any(|s| s.done && !s.bets.is_empty());
        let all = self.seats.iter().filter(|s| !s.bets.is_empty()).all(|s| s.done);
        let late = self.first_done.is_some_and(|t| now - t >= BET_WAIT);
        if !ready || !(all || late) {
            return;
        }
        self.pocket = self.forced.take().filter(|&p| (p as usize) < rules::POCKETS).unwrap_or_else(|| rules::spin(&mut self.rng));
        self.clip = (self.rng.next_u32() % 3 + 1) as u8;
        self.phase = Phase::Spinning;
        self.thrown = now;
        self.first_done = None;
        self.round += 1;
        for s in &mut self.seats {
            s.in_spin = !s.bets.is_empty();
            s.done = false;
        }
        self.dirty = true;
    }
}

/// The wheels the host's game keeps (module notes).
#[derive(Default)]
pub struct RouletteHost {
    tables: BTreeMap<u32, Wheel>,
}

impl RouletteHost {
    pub fn is_empty(&self) -> bool {
        self.tables.is_empty()
    }

    pub fn view(&self, id: u32) -> Option<View> {
        self.tables.get(&id).map(Wheel::view)
    }

    /// What `from` asked of `table`, at `now`; `casino` says whether the host's data has
    /// the casino. `Some(why)` when the player is to be told it was turned away. A player
    /// is at one wheel: arriving at another leaves the first. `force` is the pocket the
    /// next spin lands in (the host's own test aid, never a guest's).
    pub fn handle(&mut self, now: f32, from: u8, table: u32, intent: &Intent, casino: &dyn Fn(u32) -> bool, force: Option<u8>) -> Option<Why> {
        if !intent.in_bounds() {
            return None;
        }
        match intent {
            Intent::Arrive { visit, casino: id, min, max } => {
                for (&t, w) in self.tables.iter_mut() {
                    if t != table && w.seats.iter().any(|s| s.player == from) {
                        w.seats.retain(|s| s.player != from);
                        w.dirty = true;
                        if !w.seats.iter().any(|s| s.done) {
                            w.first_done = None;
                        }
                    }
                }
                if !self.tables.contains_key(&table) {
                    if self.tables.len() >= MAX_TABLES {
                        return Some(Why::Full);
                    }
                    if !casino(*id) {
                        return Some(Why::Closed);
                    }
                    self.tables.insert(
                        table,
                        Wheel { casino: *id, min: *min, max: *max, round: 0, phase: Phase::Betting, pocket: 0, clip: 1, thrown: now, first_done: None, forced: None, seats: Vec::new(), dirty: true, rng: ChaCha8Rng::seed_from_u64(seed(table)) },
                    );
                }
                let w = self.tables.get_mut(&table)?;
                // A repeated Arrive is idempotent. A new visit cannot inherit
                // the old slip even if the previous Leave never reached us.
                if let Some(seat) = w.seat(from) {
                    if seat.visit == *visit {
                        w.dirty = true;
                        return None;
                    }
                    w.seats.retain(|s| s.player != from);
                    if !w.seats.iter().any(|s| s.done) {
                        w.first_done = None;
                    }
                }
                if w.seats.len() >= MAX_SEATS {
                    return Some(Why::Full);
                }
                w.seats.push(Seat { player: from, visit: *visit, bets: Vec::new(), in_spin: false, done: false, leaving: false });
                w.dirty = true;
                None
            }
            Intent::Bets(round, bets) => {
                if let Some(w) = self.tables.get_mut(&table).filter(|w| w.round == *round) {
                    let max = w.max;
                    let within = bets.iter().all(|&(_, a)| a <= max);
                    if w.phase == Phase::Betting && !within {
                        info!("roulette: player {from}'s bets over the wheel's limits {} to {} dropped", w.min, w.max);
                    }
                    if w.phase == Phase::Betting && within {
                        if let Some(s) = w.seat(from) {
                            s.bets = bets.clone();
                            s.done = false;
                            w.dirty = true;
                        }
                        if !w.seats.iter().any(|s| s.done) {
                            w.first_done = None;
                        }
                    }
                }
                None
            }
            Intent::Spin(round) => {
                if let Some(w) = self.tables.get_mut(&table).filter(|w| w.round == *round) {
                    if w.phase == Phase::Betting {
                        if force.is_some() {
                            w.forced = force;
                        }
                        let finished = w.seat(from).filter(|s| !s.bets.is_empty() && !s.done).map(|s| s.done = true).is_some();
                        if finished {
                            w.first_done.get_or_insert(now);
                            w.dirty = true;
                        }
                        w.throw(now);
                    }
                }
                None
            }
            Intent::Leave => {
                if let Some(w) = self.tables.get_mut(&table) {
                    if let Some(seat) = w.seat(from) {
                        if seat.in_spin {
                            seat.leaving = true;
                            return None;
                        }
                        w.seats.retain(|s| s.player != from);
                        w.dirty = true;
                        if !w.seats.iter().any(|s| s.done) {
                            w.first_done = None;
                        }
                        w.throw(now);
                    }
                }
                None
            }
        }
    }

    /// The host's own game walked up with the limits its script gives the table: they are the
    /// wheel's, whichever guest made the wheel first (a guest's own limits stand only until
    /// the host is at it). Bets already down above the new most keep the old limits.
    /// Whether the wheel's limits changed.
    pub fn host_limits(&mut self, table: u32, min: u32, max: u32) -> bool {
        let Some(w) = self.tables.get_mut(&table) else { return false };
        if min == 0 || min > max || max > BET_MAX || w.seats.iter().any(|s| s.bets.iter().any(|&(_, a)| a > max)) {
            return false;
        }
        if (w.min, w.max) != (min, max) {
            (w.min, w.max) = (min, max);
            w.dirty = true;
            return true;
        }
        false
    }

    /// A spin that has run its course gives the wheel back to the bets.
    pub fn tick(&mut self, now: f32) {
        for w in self.tables.values_mut() {
            w.throw(now);
            if w.phase == Phase::Spinning && now - w.thrown >= ROUND_SECONDS {
                w.phase = Phase::Betting;
                w.round += 1;
                w.seats.retain(|s| !s.leaving);
                for s in &mut w.seats {
                    if s.in_spin {
                        s.bets.clear();
                    }
                    s.in_spin = false;
                    s.done = false;
                }
                w.dirty = true;
            }
        }
    }

    /// Every player of a wheel not `present` any more is gone.
    pub fn gone(&mut self, present: impl Fn(u8) -> bool) {
        for w in self.tables.values_mut() {
            let before = w.seats.len();
            w.seats.retain(|s| present(s.player));
            w.dirty |= w.seats.len() != before;
            if !w.seats.iter().any(|s| s.done) {
                w.first_done = None;
            }
        }
    }

    /// The wheels that changed, as every game at them is told; an empty one is let go.
    pub fn tells(&mut self) -> Vec<(u32, View)> {
        let out = self.tables.iter_mut().filter_map(|(&id, w)| std::mem::take(&mut w.dirty).then(|| (id, w.view()))).collect();
        self.tables.retain(|_, w| !w.seats.is_empty());
        out
    }
}

/// What this game's menu holds of the wheel it is at, the host's wheels, and what it asks
/// of the host.
#[derive(Resource, Default)]
pub struct RouletteNet {
    /// The wheels this game keeps, when it hosts.
    pub host: RouletteHost,
    /// The wheel the menu is at.
    pub at: Option<u32>,
    visit: u16,
    // An edit that clears the slip can still cross a throw in transit.
    sent_round: Option<u32>,
    // Time of the last Leave while waiting for the host to release our seat.
    pub(crate) closing: Option<f32>,
    // A repeat of an excess result must not become payable after the queue drains.
    ignored_through: Option<u32>,
    /// The wheel as the host last told it.
    pub view: Option<View>,
    /// Spins with our chips in them, waiting for the menu to catch up.
    spins: std::collections::VecDeque<View>,
    /// Told this game's player was turned away.
    pub refused: Option<Why>,
    /// Asked of the host, to be sent: table, what.
    pub out: Vec<(u32, Intent)>,
    /// The pocket the host's next spin lands in (the test aid).
    pub force: Option<u8>,
}

impl RouletteNet {
    /// The menu walks up to a wheel.
    pub fn arrive(&mut self, table: u32, casino: u32, min: u32, max: u32) {
        self.at = Some(table);
        self.visit = self.visit.wrapping_add(1);
        self.sent_round = None;
        self.closing = None;
        self.ignored_through = None;
        self.view = None;
        self.spins.clear();
        self.refused = None;
        self.out.push((table, Intent::Arrive { visit: self.visit, casino, min, max }));
    }

    /// Only send changes for a betting view the menu has caught up with.
    pub(crate) fn betting_round(&self, seen: Option<u32>) -> Option<u32> {
        let v = self.view.as_ref()?;
        (self.closing.is_none() && v.phase == Phase::Betting && seen == Some(v.round)).then_some(v.round)
    }

    /// The menu asks the host for something at its wheel.
    pub fn ask(&mut self, intent: Intent) {
        if let Some(t) = self.at {
            // Only the last bets matter: a run of bets is one ask.
            if matches!(intent, Intent::Bets(..)) {
                self.out.retain(|(tb, i)| !(*tb == t && matches!(i, Intent::Bets(..))));
            }
            self.out.push((t, intent));
        }
    }

    pub(crate) fn take_out(&mut self) -> Vec<(u32, Intent)> {
        let out = std::mem::take(&mut self.out);
        for (_, intent) in &out {
            if let Intent::Bets(round, bets) = intent {
                if !bets.is_empty() {
                    self.sent_round = Some(*round);
                }
            }
        }
        out
    }

    fn request_leave(&mut self) {
        if let Some(t) = self.at {
            let unsent = self.out.iter().any(|(tb, i)| *tb == t && matches!(i, Intent::Arrive { .. }));
            self.out.retain(|(tb, i)| *tb != t || matches!(i, Intent::Leave));
            if !unsent && self.refused.is_none() {
                self.out.push((t, Intent::Leave));
            }
        }
    }

    /// A slip already sent can be locked even without our Finish (the host's timer).
    pub(crate) fn begin_leave(&mut self, now: f32) {
        self.request_leave();
        if self.view.as_ref().is_some_and(|v| v.phase == Phase::Betting && self.sent_round == Some(v.round)) {
            self.closing = Some(now);
        } else {
            self.at = None;
        }
    }

    /// Called only once the menu is back to betting, with any locked spin paid.
    pub(crate) fn leave_complete(&mut self, now: f32, retry: f32) -> bool {
        if self.at.is_none() {
            return true;
        }
        // A burst of edits can exhaust the host's rate allowance for Leave too.
        if self.closing.is_some_and(|sent| now - sent >= retry) {
            self.request_leave();
            self.closing = Some(now);
        }
        // The result also resolves the stake if the removal is still in flight.
        self.view.as_ref().is_some_and(|v| v.phase == Phase::Spinning)
    }

    /// The menu leaves its wheel, including a forced close without an Exit.
    pub fn leave(&mut self) {
        if self.closing.take().is_none() {
            self.request_leave();
        }
        self.at = None;
        self.view = None;
        self.spins.clear();
        self.refused = None;
    }

    /// Only a bettor needs the missed animation and its settlement.
    pub(crate) fn menu_view(&mut self, seen: Option<u32>) -> Option<&View> {
        // A fresh menu has not sent any bets. Otherwise drop only rounds it played.
        while self.spins.front().is_some_and(|v| seen.is_none_or(|round| v.round <= round)) {
            self.spins.pop_front();
        }
        self.spins.front().or(self.view.as_ref())
    }

    fn hear(&mut self, table: u32, tell: Tell, me: u8) {
        if self.at != Some(table) {
            return;
        }
        match tell {
            Tell::State(v) => {
                // Reject broadcasts from before our arrival, including ones
                // that still name our player number from a previous visit.
                let Some(seat) = v.seats.iter().find(|s| s.player == me) else {
                    // Only wait after a confirmed seat. On the ordered stream any
                    // locked spin precedes this removal, even in the same batch.
                    if self.closing.is_some() && self.view.as_ref().is_some_and(|held| not_older(held, &v)) {
                        self.at = None;
                    }
                    return;
                };
                if seat.visit != self.visit || self.view.as_ref().is_some_and(|held| !not_older(held, &v))
                    || self.ignored_through.is_some_and(|round| v.round <= round)
                {
                    return;
                }
                if v.phase == Phase::Spinning && seat.in_spin && self.spins.back().is_none_or(|last| last.round < v.round) {
                    if self.spins.len() >= MAX_PENDING_SPINS {
                        // Also keep this round out of the latest-view fallback.
                        self.ignored_through = Some(v.round);
                        return;
                    }
                    self.spins.push_back(v.clone());
                }
                self.view = Some(v);
            }
            Tell::Refused { player, visit, why } if player == me && visit == self.visit => self.refused = Some(why),
            Tell::Refused { .. } => {}
        }
    }
}

/// Each frame: what the games asked and told, the host's wheels, and what is to go out.
pub fn pump(real: Res<Time<Real>>, tables: Option<ResMut<Tables>>, mut net: ResMut<RouletteNet>, script: Option<Res<ScriptState>>) {
    let Some(mut tables) = tables else { return };
    if !tables.on {
        if net.at.is_some() || net.view.is_some() || !net.host.is_empty() || !net.out.is_empty() {
            let force = net.force;
            *net = RouletteNet { force, ..Default::default() };
        }
        return;
    }
    let now = real.elapsed_secs();
    let me = tables.me.unwrap_or(0);
    let host = tables.host;
    if let Some(reset) = tables.seat_resets.remove(&game::ROULETTE) {
        net.host.gone(|p| !reset.contains(&p));
    }
    let known = |id: u32| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.data.casinos.contains_key(&fnv_sim::FormId(id)));
    for (from, table, blob) in tables.take_actions(game::ROULETTE) {
        if host {
            if from != me && tables.names.contains_key(&from) {
                if let Some(intent) = Intent::decode(&blob) {
                    let refusal = net.host.handle(now, from, table, &intent, &known, None);
                    if let (Some(why), Intent::Arrive { visit, .. }) = (refusal, intent) {
                        tables.send(table, game::ROULETTE, Tell::Refused { player: from, visit, why }.encode().unwrap_or_default());
                    }
                }
            }
        } else if from == 0 {
            if let Some(tell) = Tell::decode(&blob) {
                net.hear(table, tell, me);
            }
        }
    }
    for (table, intent) in net.take_out() {
        if host {
            let force = if matches!(intent, Intent::Spin(_)) { net.force.take() } else { None };
            match net.host.handle(now, me, table, &intent, &known, force) {
                Some(why) => {
                    let Intent::Arrive { visit, .. } = intent else { continue };
                    let refusal = Tell::Refused { player: me, visit, why };
                    tables.send(table, game::ROULETTE, refusal.encode().unwrap_or_default());
                    net.hear(table, refusal, me);
                }
                // The table's limits are the host's: its script's, not the first guest's.
                None => {
                    if let Intent::Arrive { min, max, .. } = intent {
                        if net.host.host_limits(table, min, max) {
                            info!("roulette: host limits at wheel {table:08X}: {min} to {max}");
                        }
                    }
                }
            }
        } else {
            tables.send(table, game::ROULETTE, intent.encode());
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
            Some(blob) => tables.send(table, game::ROULETTE, blob),
            None => warn!("co-op tables: the wheel {table:08X} is too big to tell"),
        }
        net.hear(table, Tell::State(view), me);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u32 = 0x1234;

    fn known(id: u32) -> bool {
        id == 7
    }

    fn arrive() -> Intent {
        Intent::Arrive { visit: 1, casino: 7, min: 1, max: 100 }
    }

    fn host() -> RouletteHost {
        RouletteHost::default()
    }

    #[test]
    fn every_intent_round_trips_and_nothing_else_parses() {
        for i in [arrive(), Intent::Bets(42, vec![(0, 5), (150, 100)]), Intent::Bets(0, vec![]), Intent::Spin(42), Intent::Leave] {
            assert_eq!(Intent::decode(&i.encode()), Some(i.clone()), "{i:?}");
        }
        assert_eq!(Intent::decode(&[]), None);
        assert_eq!(Intent::decode(&[99]), None);
        let mut long = Intent::Spin(0).encode();
        long.push(0);
        assert_eq!(Intent::decode(&long), None, "trailing bytes");
        let mut short = arrive().encode();
        short.pop();
        assert_eq!(Intent::decode(&short), None);
        assert_eq!(Intent::decode(&[I_BETS, 0, 0, 0, 0, (MAX_BETS + 1) as u8]), None, "more bets than a player may show");
        assert_eq!(Intent::decode(&[I_BETS, 0, 0, 0, 0, 2, 0, 5, 0, 0, 0]), None, "bets cut short");
    }

    #[test]
    fn an_intents_numbers_are_bounded() {
        assert!(arrive().in_bounds());
        assert!(!Intent::Arrive { visit: 1, casino: 7, min: 0, max: 100 }.in_bounds(), "a least bet of nothing");
        assert!(!Intent::Arrive { visit: 1, casino: 7, min: 50, max: 10 }.in_bounds());
        assert!(!Intent::Arrive { visit: 1, casino: 7, min: 1, max: BET_MAX + 1 }.in_bounds());
        assert!(Intent::Bets(0, vec![(0, 1), (POINTS as u8 - 1, BET_MAX)]).in_bounds());
        assert!(!Intent::Bets(0, vec![(POINTS as u8, 1)]).in_bounds(), "no such point");
        assert!(!Intent::Bets(0, vec![(0, 0)]).in_bounds(), "a stake of nothing");
        assert!(!Intent::Bets(0, vec![(0, BET_MAX + 1)]).in_bounds());
        assert!(!Intent::Bets(0, vec![(3, 5), (3, 5)]).in_bounds(), "a point twice");
        assert!(!Intent::Bets(0, (0..=MAX_BETS as u8).map(|p| (p, 1)).collect()).in_bounds(), "too many");
        assert!(point_of(POINTS as u8 - 1).is_some() && point_of(POINTS as u8).is_none());
        assert_eq!(point_index("d12").and_then(point_of).as_deref(), Some("D12"));
    }

    #[test]
    fn the_wheel_round_trips_and_a_cut_or_hostile_blob_is_not_one() {
        let v = View {
            casino: 7,
            min: 1,
            max: 100,
            round: 3,
            phase: Phase::Spinning,
            pocket: 37,
            clip: 2,
            seats: vec![SeatView { player: 0, visit: 1, bets: vec![(1, 5), (100, 20)], in_spin: true, done: false }, SeatView { player: 2, visit: 1, bets: vec![], in_spin: false, done: true }],
        };
        let blob = Tell::State(v.clone()).encode().unwrap();
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v)));
        for n in 0..blob.len() {
            assert_eq!(Tell::decode(&blob[..n]), None, "cut at {n}");
        }
        for why in [Why::Closed, Why::Full] {
            let t = Tell::Refused { player: 3, visit: 1, why };
            assert_eq!(Tell::decode(&t.encode().unwrap()), Some(t));
        }
        let at = |n: usize, b: u8| {
            let mut bad = blob.clone();
            bad[n] = b;
            Tell::decode(&bad)
        };
        let phase_at = 1 + 4 * 4;
        assert_eq!(at(phase_at, 9), None, "phase 9");
        assert_eq!(at(phase_at + 1, 38), None, "pocket 38");
        assert_eq!(at(phase_at + 2, 0), None, "no spin sequence 0");
        assert_eq!(at(phase_at + 2, 4), None, "no spin sequence 4");
        assert_eq!(at(phase_at + 3, 7), None, "seven seats");
    }

    #[test]
    fn the_biggest_wheel_fits_the_blob() {
        let bets: Vec<Bet> = (0..MAX_BETS as u8).map(|p| (p, BET_MAX)).collect();
        let v = View { casino: u32::MAX, min: 1, max: BET_MAX, round: u32::MAX, phase: Phase::Spinning, pocket: 37, clip: 3, seats: (0..MAX_SEATS as u8).map(|p| SeatView { player: p, visit: 1, bets: bets.clone(), in_spin: true, done: true }).collect() };
        let blob = Tell::State(v.clone()).encode().expect("six full seats fit under the blob limit");
        assert!(blob.len() <= BLOB_MAX, "{}", blob.len());
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v.clone())));
        let mut big = v;
        big.seats[0].bets.push((200, 1));
        assert_eq!(Tell::State(big).encode(), None, "a seat past the bound is never sent");
    }

    #[test]
    fn the_host_makes_a_wheel_from_the_casino_and_turns_back_an_unknown_one() {
        let mut h = host();
        assert_eq!(h.handle(0.0, 1, T, &Intent::Arrive { visit: 1, casino: 99, min: 1, max: 100 }, &known, None), Some(Why::Closed));
        assert!(h.is_empty(), "no wheel for an unknown casino");
        assert_eq!(h.handle(0.0, 1, T, &arrive(), &known, None), None);
        assert_eq!(h.handle(0.0, 1, T, &Intent::Arrive { visit: 1, casino: 7, min: 0, max: 0 }, &known, None), None, "out of bounds: ignored");
        let v = h.view(T).unwrap();
        assert_eq!((v.casino, v.min, v.max, v.seats.len()), (7, 1, 100, 1));
    }

    #[test]
    fn a_wheel_seats_six_and_a_player_is_at_one_wheel() {
        let mut h = host();
        for p in 0..MAX_SEATS as u8 {
            assert_eq!(h.handle(0.0, p, T, &arrive(), &known, None), None);
        }
        assert_eq!(h.handle(0.0, 9, T, &arrive(), &known, None), Some(Why::Full));
        let before = h.tells();
        assert_eq!(h.handle(0.0, 0, T, &arrive(), &known, None), None, "arriving again is not a second seat");
        assert_eq!(h.tells(), before, "resend without adding a seat");
        assert_eq!(h.view(T).unwrap().seats.len(), MAX_SEATS);
        assert_eq!(h.handle(0.0, 1, 0x99, &arrive(), &known, None), None);
        assert_eq!(h.view(T).unwrap().seats.len(), MAX_SEATS - 1, "arriving elsewhere got up from the first");
        for i in 0..MAX_TABLES as u32 {
            h.handle(0.0, 3, 1000 + i, &arrive(), &known, None);
        }
        assert_eq!(h.handle(0.0, 4, 5000, &arrive(), &known, None), Some(Why::Full), "no more wheels");
    }

    #[test]
    fn a_spin_takes_the_bets_down_pays_nobody_here_and_gives_the_wheel_back() {
        let mut h = host();
        h.handle(0.0, 0, T, &arrive(), &known, None);
        h.handle(0.0, 1, T, &arrive(), &known, None);
        h.handle(0.0, 2, T, &arrive(), &known, None);
        h.handle(0.0, 0, T, &Intent::Bets(0, vec![(5, 10)]), &known, None);
        h.handle(0.0, 1, T, &Intent::Bets(0, vec![(6, 20), (7, 5)]), &known, None);
        h.handle(0.0, 1, T, &Intent::Bets(0, vec![(6, 101)]), &known, None);
        assert_eq!(h.view(T).unwrap().seats[1].bets.len(), 2, "a stake over the wheel's maximum is not taken");
        // A player with nothing down cannot finish the betting.
        h.handle(1.0, 2, T, &Intent::Spin(0), &known, Some(3));
        assert_eq!(h.view(T).unwrap().phase, Phase::Betting);
        assert!(!h.view(T).unwrap().seats[2].done);
        // The ball waits for everyone with bets down.
        h.handle(1.0, 1, T, &Intent::Spin(0), &known, None);
        let v = h.view(T).unwrap();
        assert_eq!((v.phase, v.seats[1].done, v.seats[0].done), (Phase::Betting, true, false));
        h.handle(1.5, 0, T, &Intent::Spin(0), &known, Some(17));
        let v = h.view(T).unwrap();
        assert_eq!((v.phase, v.pocket, v.round), (Phase::Spinning, 17, 1));
        assert!((1..=3).contains(&v.clip));
        assert_eq!(v.seats.iter().map(|s| s.in_spin).collect::<Vec<_>>(), vec![true, true, false], "everyone with bets is in, the others watch");
        assert!(v.seats.iter().all(|s| !s.done), "finished for this spin only");
        // While it turns, nothing more is taken or thrown.
        h.handle(2.0, 0, T, &Intent::Bets(0, vec![(9, 9)]), &known, None);
        h.handle(2.0, 0, T, &Intent::Spin(0), &known, Some(1));
        let v2 = h.view(T).unwrap();
        assert_eq!((v2.round, v2.pocket, v2.seats[0].bets.clone()), (1, 17, vec![(5, 10)]));
        h.tick(1.5 + ROUND_SECONDS - 0.1);
        assert_eq!(h.view(T).unwrap().phase, Phase::Spinning);
        h.tick(1.5 + ROUND_SECONDS);
        let v3 = h.view(T).unwrap();
        assert_eq!((v3.phase, v3.round), (Phase::Betting, 2));
        assert!(v3.seats.iter().all(|s| s.bets.is_empty() && !s.in_spin), "the bets are paid and cleared");
    }

    #[test]
    fn a_change_of_bets_takes_the_finish_back_and_a_slow_player_is_not_waited_on_for_ever() {
        let mut h = host();
        for p in 0..2 {
            h.handle(0.0, p, T, &arrive(), &known, None);
            h.handle(0.0, p, T, &Intent::Bets(0, vec![(4, 5)]), &known, None);
        }
        h.handle(1.0, 0, T, &Intent::Spin(0), &known, None);
        assert!(h.view(T).unwrap().seats[0].done);
        h.handle(2.0, 0, T, &Intent::Bets(0, vec![(4, 10)]), &known, None);
        assert!(!h.view(T).unwrap().seats[0].done, "new bets, not finished");
        h.handle(3.0, 0, T, &Intent::Spin(0), &known, None);
        h.tick(3.0 + BET_WAIT - 5.0);
        assert_eq!(h.view(T).unwrap().phase, Phase::Betting, "still waiting for the other player's bets");
        h.tick(3.0 + BET_WAIT);
        assert_eq!(h.view(T).unwrap().phase, Phase::Spinning, "the first to finish waited long enough");
        // A player that leaves does not hold the ball.
        let mut h = host();
        for p in 0..2 {
            h.handle(0.0, p, T, &arrive(), &known, None);
            h.handle(0.0, p, T, &Intent::Bets(0, vec![(4, 5)]), &known, None);
        }
        h.handle(1.0, 0, T, &Intent::Spin(0), &known, None);
        h.handle(1.0, 1, T, &Intent::Leave, &known, None);
        assert_eq!(h.view(T).unwrap().phase, Phase::Spinning);
        // A player with no bets does not hold it either.
        let mut h = host();
        for p in 0..3 {
            h.handle(0.0, p, T, &arrive(), &known, None);
        }
        h.handle(0.0, 0, T, &Intent::Bets(0, vec![(4, 5)]), &known, None);
        h.handle(1.0, 0, T, &Intent::Spin(0), &known, None);
        assert_eq!(h.view(T).unwrap().phase, Phase::Spinning);
    }

    #[test]
    fn the_pocket_is_the_hosts_and_always_a_pocket() {
        let mut h = host();
        h.handle(0.0, 0, T, &arrive(), &known, None);
        for round in 0..30 {
            h.handle(0.0, 0, T, &Intent::Bets(round * 2, vec![(1, 1)]), &known, None);
            h.handle(0.0, 0, T, &Intent::Spin(round * 2), &known, if round == 0 { Some(200) } else { None });
            let v = h.view(T).unwrap();
            assert!((v.pocket as usize) < rules::POCKETS, "{}", v.pocket);
            h.tick(f32::MAX / 2.0);
        }
    }

    #[test]
    fn a_player_gone_or_leaving_frees_its_seat_and_an_empty_wheel_is_let_go() {
        let mut h = host();
        h.handle(0.0, 0, T, &arrive(), &known, None);
        h.handle(0.0, 1, T, &arrive(), &known, None);
        h.tells();
        h.gone(|p| p == 0);
        assert_eq!(h.view(T).unwrap().seats.len(), 1);
        assert_eq!(h.tells().len(), 1, "the change is told");
        assert!(h.tells().is_empty(), "and only once");
        h.handle(0.0, 0, T, &Intent::Leave, &known, None);
        assert_eq!(h.tells().len(), 1);
        assert!(h.is_empty());
    }

    #[test]
    fn an_empty_wheel_cannot_mask_the_first_round_of_a_new_visit() {
        let mut h = host();
        let mut n = RouletteNet::default();
        n.arrive(T, 7, 1, 100);
        h.handle(0.0, 1, T, &n.out.pop().unwrap().1, &known, None);
        h.handle(0.0, 1, T, &Intent::Bets(0, vec![(1, 5)]), &known, None);
        h.handle(0.0, 1, T, &Intent::Spin(0), &known, Some(17));
        let spin = h.tells().pop().unwrap().1;
        h.tick(ROUND_SECONDS);
        let seated = h.tells().pop().unwrap().1;
        n.leave();
        h.handle(ROUND_SECONDS, 1, T, &n.out.pop().unwrap().1, &known, None);
        let empty = h.tells().pop().unwrap().1;
        assert!(empty.seats.is_empty() && empty.round > 0 && h.is_empty());
        n.arrive(T, 7, 1, 100);
        for old in [spin, seated, empty] {
            n.hear(T, Tell::State(old), 1);
            assert!(n.view.is_none() && n.spins.is_empty());
        }
        n.hear(T, Tell::Refused { player: 1, visit: 1, why: Why::Full }, 1);
        assert!(n.refused.is_none());
        let request = Intent::decode(&n.out.pop().unwrap().1.encode()).unwrap();
        h.handle(ROUND_SECONDS, 1, T, &request, &known, None);
        let blob = Tell::State(h.view(T).unwrap()).encode().unwrap();
        n.hear(T, Tell::decode(&blob).unwrap(), 1);
        let v = n.menu_view(None).unwrap();
        assert_eq!((v.round, v.seats[0].player, v.seats[0].visit), (0, 1, 2));
    }

    #[test]
    fn only_a_new_visit_releases_a_previous_slip() {
        let mut h = host();
        h.handle(0.0, 1, T, &arrive(), &known, None);
        h.handle(0.0, 1, T, &Intent::Bets(0, vec![(1, 5)]), &known, None);
        h.handle(0.0, 1, T, &arrive(), &known, None);
        assert_eq!(h.view(T).unwrap().seats[0].bets, [(1, 5)]);
        let next = Intent::Arrive { visit: 2, casino: 7, min: 1, max: 100 };
        h.handle(0.0, 1, T, &next, &known, None);
        let v = h.view(T).unwrap();
        assert_eq!(v.seats.len(), 1);
        assert!(v.seats[0].bets.is_empty());
        assert_eq!(v.seats[0].visit, 2);
    }

    #[test]
    fn a_stream_of_spin_views_keeps_a_bounded_ordered_backlog() {
        let mut n = RouletteNet::default();
        n.arrive(T, 7, 1, 100);
        let mut h = host();
        h.handle(0.0, 1, T, &arrive(), &known, None);
        h.handle(0.0, 1, T, &Intent::Bets(0, vec![(1, 5)]), &known, None);
        h.handle(0.0, 1, T, &Intent::Spin(0), &known, Some(17));
        let mut v = h.view(T).unwrap();
        for i in 0..MAX_PENDING_SPINS * 4 {
            v.round = 2 * i as u32 + 1;
            n.hear(T, Tell::State(v.clone()), 1);
        }
        assert_eq!(n.spins.len(), MAX_PENDING_SPINS);
        for i in 0..MAX_PENDING_SPINS as u32 {
            assert_eq!(n.menu_view(Some(2 * i)).unwrap().round, 2 * i + 1);
        }
        let last = 2 * MAX_PENDING_SPINS as u32 - 1;
        assert_eq!(n.menu_view(Some(last)).unwrap().round, last);
        n.hear(T, Tell::State(v.clone()), 1);
        assert!(n.spins.is_empty());
        v.round += 2;
        n.hear(T, Tell::State(v), 1);
        assert_eq!(n.spins.len(), 1);
    }

    #[test]
    fn an_old_state_is_not_followed() {
        let mut n = RouletteNet::default();
        n.arrive(T, 7, 1, 100);
        let v = |round| View {
            casino: 7, min: 1, max: 100, round, phase: Phase::Betting, pocket: 0, clip: 1,
            seats: vec![SeatView { player: 1, visit: 1, bets: vec![], in_spin: false, done: false }],
        };
        n.hear(T, Tell::State(v(4)), 1);
        n.hear(T, Tell::State(v(3)), 1);
        assert_eq!(n.view.as_ref().map(|v| v.round), Some(4));
        n.hear(T, Tell::State(v(4)), 1);
        n.hear(T, Tell::State(v(5)), 1);
        assert_eq!(n.view.as_ref().map(|v| v.round), Some(5));
        n.hear(0x99, Tell::State(v(9)), 1);
        assert_eq!(n.view.as_ref().map(|v| v.round), Some(5), "another wheel's state is not this one's");
        n.hear(T, Tell::Refused { player: 2, visit: 1, why: Why::Full }, 1);
        assert_eq!(n.refused, None, "another player's refusal is not this one's");
        n.hear(T, Tell::Refused { player: 1, visit: 1, why: Why::Full }, 1);
        assert_eq!(n.refused, Some(Why::Full));
    }

    #[test]
    fn the_hosts_limits_are_the_wheels_whichever_guest_made_it() {
        let mut h = host();
        // A guest walks up first, with limits of its own.
        assert_eq!(h.handle(0.0, 1, T, &Intent::Arrive { visit: 1, casino: 7, min: 1, max: 500 }, &known, None), None);
        assert_eq!((h.view(T).unwrap().min, h.view(T).unwrap().max), (1, 500));
        // The host's own game walks up with the table's limits.
        assert_eq!(h.handle(0.0, 0, T, &Intent::Arrive { visit: 1, casino: 7, min: 5, max: 50 }, &known, None), None);
        h.host_limits(T, 5, 50);
        let v = h.view(T).unwrap();
        assert_eq!((v.min, v.max), (5, 50));
        assert_eq!(h.handle(0.0, 1, T, &Intent::Bets(0, vec![(0, 60)]), &known, None), None);
        assert!(h.view(T).unwrap().seats.iter().all(|s| s.bets.is_empty()), "a bet over the host's most is not taken");
        // Bets already above a lower most keep the wheel as it is.
        h.handle(0.0, 1, T, &Intent::Bets(0, vec![(0, 40)]), &known, None);
        h.host_limits(T, 5, 30);
        assert_eq!(h.view(T).unwrap().max, 50);
    }

    #[test]
    fn a_run_of_bets_is_one_ask_and_leaving_is_told_once() {
        let mut n = RouletteNet::default();
        n.ask(Intent::Spin(0));
        assert!(n.out.is_empty(), "no wheel, no ask");
        n.arrive(T, 7, 1, 100);
        n.ask(Intent::Bets(0, vec![(1, 1)]));
        n.ask(Intent::Bets(0, vec![(1, 1), (2, 2)]));
        assert_eq!(n.out.iter().filter(|(_, i)| matches!(i, Intent::Bets(..))).count(), 1);
        n.out.clear(); // the Arrive and the bets have gone out: a seat is taken
        n.leave();
        n.leave();
        assert_eq!(n.out.iter().filter(|(_, i)| *i == Intent::Leave).count(), 1);
    }

    #[test]
    fn leaving_a_wheel_that_was_never_sat_at_tells_nothing() {
        // The Arrive had not gone out: no seat to give up, and the Arrive is not sent either.
        let mut n = RouletteNet::default();
        n.arrive(T, 7, 1, 100);
        n.leave();
        assert!(n.out.is_empty(), "{:?}", n.out);
        // The wheel turned this player away: nothing to leave.
        n.arrive(T, 7, 1, 100);
        n.out.clear();
        n.hear(T, Tell::Refused { player: 1, visit: 2, why: Why::Full }, 1);
        n.leave();
        assert!(n.out.is_empty(), "{:?}", n.out);
    }

    #[test]
    fn two_games_play_one_spin_over_the_stepped_link() {
        // The host's game and a guest's: the guest's asks go to the host, the host's tells
        // come back, both see the same pocket.
        let mut host = RouletteNet::default();
        let mut guest = RouletteNet::default();
        host.arrive(T, 7, 1, 100);
        guest.arrive(T, 7, 1, 100);
        let step = |host: &mut RouletteNet, guest: &mut RouletteNet, now: f32| {
            for (t, i) in host.take_out() {
                let force = matches!(i, Intent::Spin(_)).then(|| host.force.take()).flatten();
                host.host.handle(now, 0, t, &i, &known, force);
            }
            for (t, i) in guest.take_out() {
                // Over the wire and the guard's own read.
                let i = Intent::decode(&i.encode()).filter(Intent::in_bounds).unwrap();
                host.host.handle(now, 1, t, &i, &known, None);
            }
            host.host.tick(now);
            for (t, v) in host.host.tells() {
                let blob = Tell::State(v).encode().unwrap();
                let tell = Tell::decode(&blob).unwrap();
                host.hear(t, tell.clone(), 0);
                guest.hear(t, tell, 1);
            }
        };
        step(&mut host, &mut guest, 0.0);
        assert_eq!(host.view.as_ref().unwrap().seats.len(), 2);
        guest.ask(Intent::Bets(0, vec![(14, 25)]));
        host.ask(Intent::Bets(0, vec![(2, 5)]));
        step(&mut host, &mut guest, 1.0);
        host.force = Some(14);
        host.ask(Intent::Spin(0));
        guest.ask(Intent::Spin(0));
        step(&mut host, &mut guest, 2.0);
        for n in [&host, &guest] {
            let v = n.view.as_ref().unwrap();
            assert_eq!((v.phase, v.round, v.seats.iter().filter(|s| s.in_spin).count()), (Phase::Spinning, 1, 2));
        }
        assert_eq!(host.view.as_ref().unwrap().pocket, guest.view.as_ref().unwrap().pocket, "one ball");
        step(&mut host, &mut guest, 2.0 + ROUND_SECONDS);
        assert_eq!(guest.view.as_ref().unwrap().phase, Phase::Betting);
        guest.leave();
        step(&mut host, &mut guest, 40.0);
        assert_eq!(host.view.as_ref().unwrap().seats.len(), 1);
    }
}
