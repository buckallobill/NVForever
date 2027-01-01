//! The shared slot machines on the players' actions (docs/spec-notes/
//! coop-shared-tables.md §10): what a guest's game asks of the host ([`Intent`]), what the
//! host tells every game ([`Tell`]), and the systems that carry them ([`pump`]). The
//! host's game owns every machine in use: one player at a machine at a time, and **the
//! host rolls every spin** (the stops of the three reels), so no game picks its own luck;
//! it tells the stops to every game, the player at the machine plays its spin (taking its
//! own bet and paying its own line, each player's chips are its own) and the others see the
//! machine's reels turn in the world (`crate::slots::machines`).
//!
//! A machine is named by its reference in the world (`table` of the action), or by its
//! casino when its script gives none. Every blob is far under [`BLOB_MAX`]; one that does
//! not parse, or names something out of bounds, is ignored here and refused by the host's
//! guard first (nvforever `coop/casino_tables.rs`, which reads the same
//! [`Intent::in_bounds`]). [design: NVForever's own co-op addition.]

use super::{game, Tables, R, W};
use nvf_play::script::ScriptState;
use bevy::prelude::*;
use fnv_game::slots::{self as rules, REELS};
use rand_chacha::ChaCha8Rng;
use rand_core::SeedableRng;
use std::collections::BTreeMap;

/// The longest blob an action carries (`nvf_coop::action::BLOB_MAX`).
pub const BLOB_MAX: usize = 1024;
/// The largest bet a machine's script may set [design: far past any casino's].
pub const BET_MAX: u32 = 1_000_000;
/// The most chips a game may say it carries [design].
pub const CHIPS_MAX: u32 = 1_000_000_000;
/// The most machines the host keeps in use at once [design].
pub const MAX_MACHINES: usize = 64;
/// The most reel stops a reel may have [design: the casino records' reels are a few dozen].
pub const STOPS_MAX: u16 = 255;
/// The least time between two spins of a machine on the host (seconds) [design: a spin's reels
/// turn for 4.4 s; a guest asking faster is not at a machine's pace, and a second ask sent while
/// the first is slow to come back is not rolled].
pub const SPIN_GAP: f32 = 5.0;
/// The host can silently ignore a retry. Bound both the requests and the
/// results waiting for the menu, independently of the number of machines.
const MAX_PENDING: usize = 64;

/// What a game asks of the host's machine. The player is the sender (the host stamps it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Intent {
    /// Sit at the machine with the limits of its script.
    Arrive { casino: u32, min: u32, max: u32 },
    /// Pull the lever with this bet, the player carrying `chips`.
    Spin { bet: u32, chips: u32 },
    /// Get up.
    Leave,
}

/// Why the host turned a player away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The host's game has no such casino.
    Closed,
    /// No more machines in use.
    Full,
    /// Another player is at the machine.
    Busy,
}

/// A machine in use as everyone sees it: the whole of it, so one that is missed, repeated
/// or late changes nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub casino: u32,
    /// The player at it, if any.
    pub player: Option<u8>,
    /// Spins made since the player sat down (counts up).
    pub spins: u32,
    /// The stop each reel comes to in the last spin.
    pub stops: [u16; REELS],
    /// The last spin's bet.
    pub bet: u32,
}

/// What the host tells the games.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tell {
    State(View),
    Refused { player: u8, why: Why },
}

const I_ARRIVE: u8 = 1;
const I_SPIN: u8 = 2;
const I_LEAVE: u8 = 3;
const T_STATE: u8 = 16;
const T_REFUSED: u8 = 17;

impl Intent {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match *self {
            Intent::Arrive { casino, min, max } => w.u8(I_ARRIVE).u32(casino).u32(min).u32(max),
            Intent::Spin { bet, chips } => w.u8(I_SPIN).u32(bet).u32(chips),
            Intent::Leave => w.u8(I_LEAVE),
        };
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Intent> {
        let mut r = R(blob);
        let i = match r.u8()? {
            I_ARRIVE => Intent::Arrive { casino: r.u32()?, min: r.u32()?, max: r.u32()? },
            I_SPIN => Intent::Spin { bet: r.u32()?, chips: r.u32()? },
            I_LEAVE => Intent::Leave,
            _ => return None,
        };
        r.done().then_some(i)
    }

    /// Whether its numbers are ones a machine's game makes (the host's guard drops the
    /// rest): limits 1 to [`BET_MAX`] with the least no more than the most, a bet no more
    /// than [`BET_MAX`], the chips no more than [`CHIPS_MAX`].
    pub fn in_bounds(&self) -> bool {
        match *self {
            Intent::Arrive { min, max, .. } => (1..=BET_MAX).contains(&min) && (min..=BET_MAX).contains(&max),
            Intent::Spin { bet, chips } => (1..=BET_MAX).contains(&bet) && chips <= CHIPS_MAX,
            Intent::Leave => true,
        }
    }
}

impl Tell {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = W::default();
        match self {
            Tell::State(v) => {
                w.u8(T_STATE).u32(v.casino).u8(v.player.is_some() as u8).u8(v.player.unwrap_or(0)).u32(v.spins);
                for s in v.stops {
                    w.u16(s);
                }
                w.u32(v.bet);
            }
            Tell::Refused { player, why } => {
                w.u8(T_REFUSED).u8(*player).u8(match why {
                    Why::Closed => 0,
                    Why::Full => 1,
                    Why::Busy => 2,
                });
            }
        }
        (w.0.len() <= BLOB_MAX).then_some(w.0)
    }

    pub fn decode(blob: &[u8]) -> Option<Tell> {
        let mut r = R(blob);
        let t = match r.u8()? {
            T_STATE => {
                let casino = r.u32()?;
                let (some, id) = (r.u8()?, r.u8()?);
                let player = match some {
                    0 if id == 0 => None,
                    1 => Some(id),
                    _ => return None,
                };
                let spins = r.u32()?;
                let mut stops = [0u16; REELS];
                for s in &mut stops {
                    *s = r.u16()?;
                    if *s >= STOPS_MAX {
                        return None;
                    }
                }
                let bet = r.u32()?;
                if bet > BET_MAX {
                    return None;
                }
                Tell::State(View { casino, player, spins, stops, bet })
            }
            T_REFUSED => Tell::Refused {
                player: r.u8()?,
                why: match r.u8()? {
                    0 => Why::Closed,
                    1 => Why::Full,
                    2 => Why::Busy,
                    _ => return None,
                },
            },
            _ => return None,
        };
        r.done().then_some(t)
    }
}

struct Machine {
    casino: u32,
    min: u32,
    max: u32,
    /// A reel of this casino: the symbol at each stop.
    reel: Vec<u8>,
    player: Option<u8>,
    spins: u32,
    stops: [u16; REELS],
    bet: u32,
    /// When the last spin was rolled (the host's real seconds).
    rolled: f32,
    dirty: bool,
    rng: ChaCha8Rng,
}

impl Machine {
    fn view(&self) -> View {
        View { casino: self.casino, player: self.player, spins: self.spins, stops: self.stops, bet: self.bet }
    }
}

fn seed(table: u32) -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
    t ^ (u64::from(table) << 17)
}

/// The machines in use on the host's game (module notes).
#[derive(Default)]
pub struct SlotsHost {
    machines: BTreeMap<u32, Machine>,
    /// Session members who have already been sent the occupied machines.
    viewers: Vec<u8>,
}

impl SlotsHost {
    pub fn is_empty(&self) -> bool {
        self.machines.is_empty()
    }

    pub fn view(&self, id: u32) -> Option<View> {
        self.machines.get(&id).map(Machine::view)
    }

    /// What `from` asked of `table`, at `now`; `casino` gives a reel of a casino
    /// in the host's data, the symbol at each stop (`None`: no such casino). `Some(why)` when the player is
    /// to be told it was turned away. A player is at one machine: arriving at another
    /// leaves the first. `force` is the stops of the next spin (the host's own test aid,
    /// never a guest's).
    pub fn handle(&mut self, now: f32, from: u8, table: u32, intent: &Intent, casino: &dyn Fn(u32) -> Option<Vec<u8>>, force: Option<[u16; REELS]>) -> Option<Why> {
        if !intent.in_bounds() {
            return None;
        }
        match *intent {
            Intent::Arrive { casino: id, min, max } => {
                if self.machines.get(&table).is_some_and(|m| m.player.is_some_and(|p| p != from)) {
                    return Some(Why::Busy);
                }
                self.leave_others(from, table);
                if !self.machines.contains_key(&table) {
                    if self.machines.len() >= MAX_MACHINES {
                        return Some(Why::Full);
                    }
                    let Some(reel) = casino(id).filter(|r| (1..STOPS_MAX as usize).contains(&r.len())) else { return Some(Why::Closed) };
                    self.machines.insert(
                        table,
                        Machine { casino: id, min, max, reel, player: None, spins: 0, stops: [0; REELS], bet: 0, rolled: f32::NEG_INFINITY, dirty: false, rng: ChaCha8Rng::seed_from_u64(seed(table)) },
                    );
                }
                let m = self.machines.get_mut(&table)?;
                // A reset can lose Leave. Only an unchanged seat resumes its count.
                if m.player != Some(from) || m.casino != id || m.min != min || m.max != max {
                    // Keep the machine's spin gap, but use this visit's script and casino.
                    if m.casino != id {
                        let Some(reel) = casino(id).filter(|r| (1..STOPS_MAX as usize).contains(&r.len())) else { return Some(Why::Closed) };
                        m.casino = id;
                        m.reel = reel;
                        m.stops = [0; REELS];
                    }
                    m.min = min;
                    m.max = max;
                    m.player = Some(from);
                    m.spins = 0;
                    m.bet = 0;
                }
                // Repeat the baseline even on an unchanged reconnect.
                m.dirty = true;
                None
            }
            Intent::Spin { bet, chips } => {
                if let Some(m) = self.machines.get_mut(&table).filter(|m| m.player == Some(from)) {
                    if (m.min..=m.max).contains(&bet) && bet <= chips && now - m.rolled >= SPIN_GAP {
                        let n = m.reel.len();
                        // The original's plain odds: the host does not know a guest's Luck.
                        let rolled = rules::spin(&mut m.rng, &m.reel);
                        m.stops = force.filter(|f| f.iter().all(|&s| (s as usize) < n)).unwrap_or(rolled.map(|s| s as u16));
                        m.spins += 1;
                        m.bet = bet;
                        m.rolled = now;
                        m.dirty = true;
                    }
                }
                None
            }
            Intent::Leave => {
                self.leave_others(from, u32::MAX);
                None
            }
        }
    }

    /// `player` gets up from every machine but `except`.
    fn leave_others(&mut self, player: u8, except: u32) {
        for (&t, m) in self.machines.iter_mut() {
            if t != except && m.player == Some(player) {
                m.player = None;
                m.dirty = true;
            }
        }
    }

    /// Every player at a machine not `present` any more is gone.
    pub fn gone(&mut self, present: impl Fn(u8) -> bool) {
        for m in self.machines.values_mut() {
            if m.player.is_some_and(|p| !present(p)) {
                m.player = None;
                m.dirty = true;
            }
        }
    }

    /// The machines that changed, as every game is told; one nobody sits at is let go.
    pub fn tells(&mut self) -> Vec<(u32, View)> {
        let out = self.machines.iter_mut().filter_map(|(&id, m)| std::mem::take(&mut m.dirty).then(|| (id, m.view()))).collect();
        self.machines.retain(|_, m| m.player.is_some());
        out
    }
}

/// What this game's menu holds of the machine it is at, what it has heard of the others',
/// the host's machines, and what it asks of the host.
#[derive(Resource, Default)]
pub struct SlotsNet {
    /// The machines this game keeps, when it hosts.
    pub host: SlotsHost,
    /// The machine the menu is at.
    pub at: Option<u32>,
    /// That machine as the host last told it.
    pub view: Option<View>,
    /// Last seat command, for rejoining a stream without repeating a spin.
    seat: Option<(u32, Intent)>,
    /// The last seat confirmed at zero, even if its Leave was lost on a stream reset.
    confirmed: Option<(u32, Intent)>,
    /// None until the host reports zero for a fresh visit. Survives a stream reset.
    pub(crate) counter: Option<u32>,
    requested: std::collections::VecDeque<u32>,
    /// Only matched rolls, in delivery order. A new baseline never discards them.
    pub(crate) pending: std::collections::VecDeque<View>,
    /// Every machine in use as last told, this game's own included: a machine told free is
    /// dropped. At most [`MAX_MACHINES`].
    pub seen: BTreeMap<u32, View>,
    /// Told this game's player was turned away.
    pub refused: Option<Why>,
    /// Asked of the host, to be sent: table, what.
    pub out: Vec<(u32, Intent)>,
    /// The stops of the host's next spin (the test aid).
    pub force: Option<[u16; REELS]>,
}

impl SlotsNet {
    /// The menu sits down at a machine.
    pub fn arrive(&mut self, table: u32, casino: u32, min: u32, max: u32) {
        self.at = Some(table);
        self.view = None;
        self.counter = None;
        self.requested.clear();
        self.pending.clear();
        self.refused = None;
        let intent = Intent::Arrive { casino, min: min.clamp(1, BET_MAX), max: max.clamp(min.clamp(1, BET_MAX), BET_MAX) };
        self.seat = Some((table, intent));
        self.out.push((table, intent));
    }

    /// The menu asks the host for something at its machine.
    pub fn ask(&mut self, intent: Intent) {
        if let Some(t) = self.at {
            if let Intent::Spin { bet, .. } = intent {
                if self.requested.len() == MAX_PENDING {
                    self.requested.pop_front();
                }
                self.requested.push_back(bet);
            }
            self.out.push((t, intent));
        }
    }

    /// The menu gets up.
    pub fn leave(&mut self) {
        if let Some(t) = self.at.take() {
            // No seat was taken if the Arrive has not gone out yet: nothing to give up, and
            // nothing more to send for this table.
            let unsent = self.out.iter().any(|(tb, i)| *tb == t && matches!(i, Intent::Arrive { .. }));
            if unsent {
                self.seat = None;
                self.out.retain(|(tb, _)| *tb != t);
            } else {
                self.seat = Some((t, Intent::Leave));
                self.out.push((t, Intent::Leave));
            }
        }
        self.view = None;
        self.counter = None;
        self.requested.clear();
        self.pending.clear();
        self.refused = None;
    }

    /// Whether another player (not `me`) is at the machine, as last told.
    pub fn busy(&self, table: u32, me: u8) -> bool {
        self.seen.get(&table).is_some_and(|v| v.player.is_some_and(|p| p != me))
    }

    fn hear_own(&mut self, v: &View) {
        let Some((_, Intent::Arrive { casino, .. })) = self.seat else { return };
        if v.casino != casino {
            return;
        }
        if v.spins == 0 {
            self.confirmed = self.seat;
            self.counter = Some(0);
            return;
        }
        // A replay and a delayed roll can both belong to the previous visit.
        // Only an already seated menu can resume from a nonzero count.
        let Some(last) = self.counter else { return };
        if v.spins <= last || self.pending.len() >= MAX_PENDING {
            return;
        }
        if self.requested.is_empty() {
            // Remember a snapshot seen before a pull so a later replay cannot pay it.
            self.counter = Some(v.spins);
            return;
        }
        // Replies are ordered. Earlier unmatched requests were skipped by the host.
        if let Some(i) = self.requested.iter().position(|&bet| bet == v.bet) {
            self.requested.drain(..=i);
            self.counter = Some(v.spins);
            self.pending.push_back(v.clone());
        }
    }

    fn hear(&mut self, table: u32, tell: Tell, me: u8) {
        match tell {
            Tell::State(v) => {
                if v.player.is_none() {
                    self.seen.remove(&table);
                } else if self.seen.contains_key(&table) || self.seen.len() < MAX_MACHINES {
                    self.seen.insert(table, v.clone());
                }
                if self.at == Some(table) {
                    if v.player == Some(me) {
                        self.hear_own(&v);
                    }
                    self.view = Some(v);
                }
            }
            Tell::Refused { player, why } if player == me && self.at == Some(table) => self.refused = Some(why),
            Tell::Refused { .. } => {}
        }
    }
}

/// How the host's data gives a casino's reel.
fn reel_of(script: Option<&ScriptState>, id: u32) -> Option<Vec<u8>> {
    let def = script?.rt.as_ref()?.game.data.casinos.get(&fnv_sim::FormId(id))?;
    Some(rules::reel(&def.reel_stops))
}

/// Each frame: what the games asked and told, the host's machines, and what is to go out.
pub fn pump(real: Res<Time<Real>>, tables: Option<ResMut<Tables>>, mut net: ResMut<SlotsNet>, script: Option<Res<ScriptState>>) {
    let Some(mut tables) = tables else { return };
    if !tables.on {
        if net.at.is_some() || net.seat.is_some() || net.confirmed.is_some() || !net.seen.is_empty() || !net.host.is_empty() || !net.out.is_empty() {
            let force = net.force;
            *net = SlotsNet { force, ..Default::default() };
        }
        return;
    }
    let now = real.elapsed_secs();
    let me = tables.me.unwrap_or(0);
    let host = tables.host;
    let refresh = std::mem::take(&mut tables.slot_refresh);
    if refresh && !host {
        net.seen.clear();
        if let Some((table, intent)) = net.seat.filter(|_| net.refused.is_none()) {
            // On an identical reopen a lost Leave would make the host replay the
            // old count forever. An open menu keeps its counter and its seat.
            if net.counter.is_none() && net.confirmed == net.seat && !net.out.contains(&(table, Intent::Leave)) {
                tables.send(table, game::SLOTS, Intent::Leave.encode());
            }
            if !net.out.contains(&(table, intent)) {
                tables.send(table, game::SLOTS, intent.encode());
            }
        }
    }
    if host && !tables.slot_resets.is_empty() {
        let reset = std::mem::take(&mut tables.slot_resets);
        net.host.gone(|p| !reset.contains(&p));
        net.host.viewers.retain(|p| !reset.contains(p));
    }
    let lookup = |id: u32| reel_of(script.as_deref(), id);
    for (from, table, blob) in tables.take_actions(game::SLOTS) {
        if host {
            if from != me && tables.names.contains_key(&from) {
                if let Some(intent) = Intent::decode(&blob) {
                    // Preserve the zero count if Arrive and Spin came together.
                    let baseline = if matches!(intent, Intent::Spin { .. }) {
                        net.host.machines.get(&table).filter(|m| m.player == Some(from) && m.dirty && m.spins == 0).map(Machine::view)
                    } else {
                        None
                    };
                    if let Some(why) = net.host.handle(now, from, table, &intent, &lookup, None) {
                        tables.send(table, game::SLOTS, Tell::Refused { player: from, why }.encode().unwrap_or_default());
                    }
                    // A rejected spin leaves the zero dirty for the normal broadcast
                    // and the host's own view. Only send it separately if overwritten.
                    if let Some(v) = baseline.filter(|_| net.host.machines.get(&table).is_some_and(|m| m.spins != 0)) {
                        tables.send(table, game::SLOTS, Tell::State(v).encode().unwrap_or_default());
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
            let force = if matches!(intent, Intent::Spin { .. }) { net.force.take() } else { None };
            if let Some(why) = net.host.handle(now, me, table, &intent, &lookup, force) {
                net.hear(table, Tell::Refused { player: me, why }, me);
                tables.send(table, game::SLOTS, Tell::Refused { player: me, why }.encode().unwrap_or_default());
            }
        } else {
            tables.send(table, game::SLOTS, intent.encode());
        }
    }
    if !host {
        return;
    }
    let names: Vec<u8> = tables.names.keys().copied().collect();
    net.host.gone(|p| names.contains(&p));
    // A guest joining the session missed the last roll, even at a machine still in use.
    // Send the same stops once, without asking for another spin.
    if refresh || names.iter().any(|p| !net.host.viewers.contains(p)) {
        for machine in net.host.machines.values_mut() {
            machine.dirty = true;
        }
    }
    net.host.viewers = names;
    for (table, view) in net.host.tells() {
        match Tell::State(view.clone()).encode() {
            Some(blob) => tables.send(table, game::SLOTS, blob),
            None => warn!("co-op tables: the machine {table:08X} is too big to tell"),
        }
        net.hear(table, Tell::State(view), me);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u32 = 0x2222;

    fn reel(id: u32) -> Option<Vec<u8>> {
        (id == 7).then(|| rules::reel(&[2; rules::SYMBOLS]))
    }

    fn arrive() -> Intent {
        Intent::Arrive { casino: 7, min: 1, max: 75 }
    }

    #[test]
    fn every_intent_round_trips_and_nothing_else_parses() {
        for i in [arrive(), Intent::Spin { bet: 5, chips: 100 }, Intent::Leave] {
            assert_eq!(Intent::decode(&i.encode()), Some(i), "{i:?}");
        }
        assert_eq!(Intent::decode(&[]), None);
        assert_eq!(Intent::decode(&[99]), None);
        let mut long = Intent::Leave.encode();
        long.push(0);
        assert_eq!(Intent::decode(&long), None, "trailing bytes");
        let mut short = Intent::Spin { bet: 1, chips: 1 }.encode();
        short.pop();
        assert_eq!(Intent::decode(&short), None);
    }

    #[test]
    fn an_intents_numbers_are_bounded() {
        assert!(arrive().in_bounds());
        assert!(!Intent::Arrive { casino: 7, min: 0, max: 5 }.in_bounds());
        assert!(!Intent::Arrive { casino: 7, min: 9, max: 5 }.in_bounds());
        assert!(!Intent::Arrive { casino: 7, min: 1, max: BET_MAX + 1 }.in_bounds());
        assert!(!Intent::Spin { bet: 0, chips: 5 }.in_bounds(), "a bet of nothing");
        assert!(!Intent::Spin { bet: BET_MAX + 1, chips: 5 }.in_bounds());
        assert!(!Intent::Spin { bet: 5, chips: CHIPS_MAX + 1 }.in_bounds());
        assert!(Intent::Spin { bet: BET_MAX, chips: CHIPS_MAX }.in_bounds());
    }

    #[test]
    fn the_machine_round_trips_and_a_cut_or_hostile_blob_is_not_one() {
        let v = View { casino: 7, player: Some(2), spins: 9, stops: [1, 13, 7], bet: 25 };
        let blob = Tell::State(v.clone()).encode().unwrap();
        assert_eq!(Tell::decode(&blob), Some(Tell::State(v)));
        let free = Tell::State(View { casino: 7, player: None, spins: 0, stops: [0; 3], bet: 0 });
        assert_eq!(Tell::decode(&free.encode().unwrap()), Some(free));
        for n in 0..blob.len() {
            assert_eq!(Tell::decode(&blob[..n]), None, "cut at {n}");
        }
        for why in [Why::Closed, Why::Full, Why::Busy] {
            let t = Tell::Refused { player: 3, why };
            assert_eq!(Tell::decode(&t.encode().unwrap()), Some(t));
        }
        let at = |n: usize, b: u8| {
            let mut bad = blob.clone();
            bad[n] = b;
            Tell::decode(&bad)
        };
        assert_eq!(at(5, 2), None, "a seated flag of 2");
        let stops_at = 1 + 4 + 1 + 1 + 4;
        assert_eq!(at(stops_at + 1, 1), None, "a reel stop of 256+");
        let mut free_blob = Tell::State(View { casino: 7, player: None, spins: 0, stops: [0; 3], bet: 0 }).encode().unwrap();
        free_blob[6] = 4;
        assert_eq!(Tell::decode(&free_blob), None, "nobody there but a player's id");
        assert!(blob.len() < 40);
    }

    #[test]
    fn the_host_opens_a_machine_for_a_known_casino_only_and_for_one_player() {
        let mut h = SlotsHost::default();
        assert_eq!(h.handle(0.0, 1, T, &Intent::Arrive { casino: 99, min: 1, max: 75 }, &reel, None), Some(Why::Closed));
        assert!(h.is_empty());
        assert_eq!(h.handle(0.0, 1, T, &arrive(), &reel, None), None);
        assert_eq!(h.view(T).unwrap().player, Some(1));
        assert_eq!(h.handle(0.0, 2, T, &arrive(), &reel, None), Some(Why::Busy), "one player at a machine");
        assert_eq!(h.view(T).unwrap().player, Some(1));
        assert_eq!(h.handle(0.0, 1, T, &arrive(), &reel, None), None, "sitting again is the same seat");
        assert_eq!(h.handle(0.0, 2, T, &Intent::Arrive { casino: 7, min: 0, max: 0 }, &reel, None), None, "out of bounds: ignored");
        // A player is at one machine.
        assert_eq!(h.handle(0.0, 1, 0x3333, &arrive(), &reel, None), None);
        assert_eq!(h.view(T).unwrap().player, None, "sitting elsewhere got up from the first");
        assert_eq!(h.handle(0.0, 2, T, &arrive(), &reel, None), None, "and it is free");
    }

    #[test]
    fn sitting_again_resends_the_last_spin_without_rolling_another() {
        let mut h = SlotsHost::default();
        h.handle(0.0, 1, T, &arrive(), &reel, None);
        h.handle(1.0, 1, T, &Intent::Spin { bet: 5, chips: 10 }, &reel, None);
        let before = h.tells();
        assert_eq!(before[0].1.spins, 1);
        assert!(h.tells().is_empty());
        h.handle(2.0, 1, T, &arrive(), &reel, None);
        assert_eq!(h.tells(), before);
    }

    #[test]
    fn the_host_rolls_the_spin_within_the_reel_and_the_bet_and_the_pace() {
        let mut h = SlotsHost::default();
        h.handle(0.0, 1, T, &arrive(), &reel, None);
        h.tells();
        // Not at the machine: nothing.
        h.handle(10.0, 2, T, &Intent::Spin { bet: 5, chips: 50 }, &reel, None);
        assert_eq!(h.view(T).unwrap().spins, 0);
        // A bet over the machine's maximum, under its minimum, or one the player cannot cover.
        h.handle(10.0, 1, T, &Intent::Spin { bet: 76, chips: 500 }, &reel, None);
        h.handle(10.0, 1, T, &Intent::Spin { bet: 60, chips: 59 }, &reel, None);
        assert_eq!(h.view(T).unwrap().spins, 0);
        h.handle(10.0, 1, T, &Intent::Spin { bet: 5, chips: 50 }, &reel, Some([3, 4, 5]));
        let v = h.view(T).unwrap();
        assert_eq!((v.spins, v.stops, v.bet), (1, [3, 4, 5], 5));
        // Too soon after the last.
        h.handle(10.5, 1, T, &Intent::Spin { bet: 5, chips: 50 }, &reel, None);
        assert_eq!(h.view(T).unwrap().spins, 1);
        for i in 0..40 {
            h.handle(20.0 + i as f32 * SPIN_GAP, 1, T, &Intent::Spin { bet: 5, chips: 50 }, &reel, if i == 0 { Some([14, 0, 0]) } else { None });
            let v = h.view(T).unwrap();
            assert!(v.stops.iter().all(|&s| s < 14), "{:?}", v.stops);
        }
        assert_eq!(h.view(T).unwrap().spins, 41);
        assert!(h.tells().len() == 1);
    }

    #[test]
    fn a_shared_machine_pays_at_the_originals_plain_odds() {
        // Cherries pay on any reel: with every stop as likely 39% of the spins would win
        // (slots.md §3, casino-luck.md §5, point 1: 21.6%).
        let mut h = SlotsHost::default();
        h.handle(0.0, 1, T, &arrive(), &reel, None);
        let (r, n, mut won) = (reel(7).unwrap(), 6000, 0);
        for i in 1..=n {
            h.handle(i as f32 * SPIN_GAP, 1, T, &Intent::Spin { bet: 1, chips: 50 }, &reel, None);
            let v = h.view(T).unwrap();
            assert_eq!(v.spins, i);
            won += u32::from(rules::multiple(rules::line_at(&r, v.stops.map(usize::from))) > 0);
        }
        let share = f64::from(won) / f64::from(n);
        assert!((share - 0.216).abs() < 0.02, "{share}");
    }

    #[test]
    fn a_player_gone_or_leaving_frees_the_machine_and_a_free_one_is_let_go() {
        let mut h = SlotsHost::default();
        h.handle(0.0, 1, T, &arrive(), &reel, None);
        h.tells();
        h.gone(|p| p == 0);
        let t = h.tells();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].1.player, None, "told free");
        assert!(h.is_empty());
        h.handle(0.0, 2, T, &arrive(), &reel, None);
        h.handle(0.0, 2, T, &Intent::Leave, &reel, None);
        assert_eq!(h.tells()[0].1.player, None);
        assert!(h.is_empty());
    }

    #[test]
    fn no_more_machines_than_the_host_keeps() {
        let mut h = SlotsHost::default();
        for i in 0..MAX_MACHINES as u32 {
            // A different player each, so none leaves its first machine.
            assert_eq!(h.handle(0.0, (i % 250) as u8, 100 + i, &arrive(), &reel, None), None, "{i}");
            // (the same id arriving elsewhere leaves the first: keep the first alive by id spread)
        }
        assert!(h.machines.len() <= MAX_MACHINES);
        let before = h.machines.len();
        assert_eq!(h.handle(0.0, 250, 9999, &arrive(), &reel, None), if before >= MAX_MACHINES { Some(Why::Full) } else { None });
    }

    #[test]
    fn the_game_follows_the_machines_and_the_busy_one() {
        let mut n = SlotsNet::default();
        n.arrive(T, 7, 1, 75);
        let v = |p: Option<u8>, spins| View { casino: 7, player: p, spins, stops: [1, 2, 3], bet: 5 };
        n.hear(T, Tell::State(v(Some(1), 1)), 0);
        n.hear(0x44, Tell::State(v(Some(2), 4)), 0);
        assert!(n.busy(0x44, 0) && !n.busy(T, 1) && n.busy(T, 0), "another player's machine is busy, my own is not");
        assert_eq!(n.view.as_ref().map(|v| v.spins), Some(1), "the menu's machine is the view");
        n.hear(0x44, Tell::State(v(None, 0)), 0);
        assert!(!n.busy(0x44, 0), "a machine told free is not kept");
        n.hear(T, Tell::Refused { player: 5, why: Why::Busy }, 0);
        assert_eq!(n.refused, None);
        n.hear(T, Tell::Refused { player: 0, why: Why::Busy }, 0);
        assert_eq!(n.refused, Some(Why::Busy));
        n.out.clear(); // the Arrive has gone out
        n.leave();
        n.leave();
        assert_eq!(n.out.iter().filter(|(_, i)| *i == Intent::Leave).count(), 1);
        // Many machines are told, few are kept.
        for i in 0..(MAX_MACHINES as u32 + 20) {
            n.hear(1000 + i, Tell::State(v(Some(3), 1)), 0);
        }
        assert!(n.seen.len() <= MAX_MACHINES);
    }

    #[test]
    fn a_replacement_uses_its_own_limits_and_a_known_casino() {
        let mut h = SlotsHost::default();
        h.handle(0.0, 1, T, &arrive(), &reel, None);
        h.handle(0.0, 1, T, &Intent::Spin { bet: 5, chips: 100 }, &reel, Some([13; REELS]));
        h.gone(|_| false);
        let sit = |casino| Intent::Arrive { casino, min: 80, max: 90 };
        assert_eq!(h.handle(1.0, 2, T, &sit(8), &reel, None), Some(Why::Closed));
        assert_eq!(h.handle(1.0, 2, T, &sit(7), &reel, None), None);
        let pull = |bet| Intent::Spin { bet, chips: 100 };
        h.handle(2.0, 2, T, &pull(85), &reel, None);
        assert_eq!(h.view(T).unwrap().spins, 0, "the gap belongs to the machine");
        h.handle(6.0, 2, T, &pull(5), &reel, None);
        assert_eq!(h.view(T).unwrap().spins, 0);
        h.handle(6.0, 2, T, &pull(85), &reel, Some([13; REELS]));
        assert_eq!(h.view(T).unwrap().bet, 85);
        h.handle(7.0, 2, T, &Intent::Leave, &reel, None);
        let short = |id| (id == 8).then(|| vec![0; 2]);
        assert_eq!(h.handle(7.0, 1, T, &sit(8), &short, None), None);
        let v = h.view(T).unwrap();
        assert_eq!((v.casino, v.stops, v.bet), (8, [0; REELS], 0));
        assert_eq!(h.machines[&T].reel, [0; 2]);
    }

    #[test]
    fn a_new_stream_forgets_a_missed_vacancy_before_the_replay() {
        let mut tables = Tables { on: true, me: Some(2), slot_refresh: true, ..Default::default() };
        let v = View { casino: 7, player: Some(1), spins: 1, stops: [1; REELS], bet: 5 };
        let mut net = SlotsNet::default();
        net.arrive(T + 2, 7, 1, 75);
        net.out.clear(); // the old stream lost the Arrive
        net.hear(T, Tell::State(v.clone()), 2);
        tables.actions_in.push((0, T + 1, game::SLOTS, Tell::State(v).encode().unwrap()));
        let mut app = App::new();
        app.init_resource::<Time<Real>>().insert_resource(tables).insert_resource(net).add_systems(Update, pump);
        app.update();
        app.update();
        let net = app.world().resource::<SlotsNet>();
        assert_eq!(app.world().resource::<Tables>().actions_out, [(T + 2, game::SLOTS, arrive().encode())]);
        assert!(!net.busy(T, 2));
        assert!(net.busy(T + 1, 2));
    }

    #[test]
    fn a_reset_repeats_only_the_last_seat_command() {
        let tables = Tables { on: true, me: Some(2), ..Default::default() };
        let mut net = SlotsNet::default();
        net.arrive(T, 7, 1, 75);
        net.ask(Intent::Spin { bet: 5, chips: 50 });
        let mut app = App::new();
        app.init_resource::<Time<Real>>().insert_resource(tables).insert_resource(net).add_systems(Update, pump);
        let reset = |app: &mut App| {
            {
                let mut tables = app.world_mut().resource_mut::<Tables>();
                tables.actions_out.clear();
                tables.slot_refresh = true;
            }
            app.update();
            std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out)
        };
        app.update();
        assert_eq!(reset(&mut app), [(T, game::SLOTS, arrive().encode())]);
        for (spins, bet) in [(0, 0), (1, 5)] {
            let v = View { casino: 7, player: Some(2), spins, stops: [1; REELS], bet };
            app.world_mut().resource_mut::<SlotsNet>().hear(T, Tell::State(v), 2);
        }
        assert_eq!(reset(&mut app), [(T, game::SLOTS, arrive().encode())], "an open menu keeps its seat");
        assert_eq!(app.world().resource::<SlotsNet>().counter, Some(1));
        app.world_mut().resource_mut::<SlotsNet>().leave();
        app.update();
        assert_eq!(reset(&mut app), [(T, game::SLOTS, Intent::Leave.encode())]);
        app.world_mut().resource_mut::<SlotsNet>().arrive(T + 1, 7, 1, 75);
        assert_eq!(reset(&mut app), [(T + 1, game::SLOTS, arrive().encode())]);
    }

    #[test]
    fn a_reset_after_a_lost_leave_uses_the_reopened_machines_settings() {
        let lookup = |id| if id == 8 { Some(vec![0; 2]) } else { reel(id) };
        let pull = |bet| Intent::Spin { bet, chips: 100 };
        for (casino, min, max, bet) in [(8, 1, 75, 5), (7, 10, 75, 10), (7, 1, 90, 85), (7, 1, 75, 5)] {
            let mut host = SlotsHost::default();
            let mut guest = SlotsNet::default();
            guest.arrive(T, 7, 1, 75);
            guest.out.clear();
            host.handle(0.0, 1, T, &arrive(), &lookup, None);
            guest.hear(T, Tell::State(host.view(T).unwrap()), 1);
            host.handle(0.0, 1, T, &pull(5), &lookup, Some([13; REELS]));
            guest.hear(T, Tell::State(host.view(T).unwrap()), 1);

            guest.leave();
            guest.arrive(T, casino, min, max);
            guest.out.clear(); // The old stream lost both commands. The host still seats player 1.
            let tables = Tables { on: true, me: Some(1), slot_refresh: true, ..Default::default() };
            let mut app = App::new();
            app.init_resource::<Time<Real>>().insert_resource(tables).insert_resource(guest).add_systems(Update, pump);
            app.update();
            let sent = &app.world().resource::<Tables>().actions_out;
            let same = Intent::Arrive { casino, min, max } == arrive();
            assert_eq!(sent.len(), if same { 2 } else { 1 });
            for (table, _, blob) in sent {
                let intent = Intent::decode(blob).unwrap();
                assert_eq!(host.handle(1.0, 1, *table, &intent, &lookup, None), None);
            }
            let v = host.view(T).unwrap();
            assert_eq!((v.player, v.casino, v.spins, v.bet), (Some(1), casino, 0, 0));
            if casino == 8 {
                assert_eq!((host.machines[&T].reel.len(), v.stops), (2, [0; REELS]));
            }
            host.handle(1.0, 1, T, &pull(bet), &lookup, None);
            assert_eq!(host.view(T).unwrap().spins, 0, "the old spin gap still applies");
            if min > 1 {
                host.handle(SPIN_GAP, 1, T, &pull(5), &lookup, None);
                assert_eq!(host.view(T).unwrap().spins, 0, "the old minimum no longer applies");
            }
            host.handle(SPIN_GAP, 1, T, &pull(bet), &lookup, None);
            assert_eq!(host.view(T).unwrap().bet, bet);
        }
    }

    #[test]
    fn an_unknown_casino_cannot_replace_the_same_players_seat() {
        let mut h = SlotsHost::default();
        h.handle(0.0, 1, T, &arrive(), &reel, None);
        h.handle(1.0, 1, T, &Intent::Spin { bet: 5, chips: 10 }, &reel, None);
        let before = h.view(T);
        let invalid = Intent::Arrive { casino: 99, min: 80, max: 90 };
        assert_eq!(h.handle(2.0, 1, T, &invalid, &reel, None), Some(Why::Closed));
        assert_eq!(h.view(T), before);
        assert_eq!((h.machines[&T].min, h.machines[&T].max), (1, 75));
    }

    #[test]
    fn a_new_seat_and_a_pull_together_still_tell_the_zero_count() {
        let mut net = SlotsNet::default();
        net.host.handle(0.0, 1, T, &arrive(), &reel, None);
        net.host.handle(1.0, 1, T, &Intent::Spin { bet: 5, chips: 50 }, &reel, None);
        net.host.tells();
        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(1, String::new());
        tables.slot_resets.insert(1);
        for i in [arrive(), Intent::Spin { bet: 10, chips: 50 }] {
            tables.actions_in.push((1, T, game::SLOTS, i.encode()));
        }
        let mut app = App::new();
        app.init_resource::<Time<Real>>().insert_resource(tables).insert_resource(net).add_systems(Update, pump);
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(7));
        app.update();
        let counts: Vec<_> = app.world().resource::<Tables>().actions_out.iter().map(|(_, _, blob)| {
            let Some(Tell::State(v)) = Tell::decode(blob) else { panic!() };
            (v.spins, v.bet)
        }).collect();
        assert_eq!(counts, [(0, 0), (1, 10)]);
    }

    #[test]
    fn a_too_early_pull_does_not_hide_the_new_seat_from_the_host() {
        let mut net = SlotsNet::default();
        let pull = Intent::Spin { bet: 5, chips: 50 };
        net.host.handle(0.0, 1, T, &arrive(), &reel, None);
        net.host.handle(0.0, 1, T, &pull, &reel, None);
        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(1, String::new());
        tables.names.insert(2, String::new());
        let mut app = App::new();
        app.init_resource::<Time<Real>>().insert_resource(tables).insert_resource(net).add_systems(Update, pump);
        app.update();
        {
            let mut t = app.world_mut().resource_mut::<Tables>();
            t.actions_out.clear();
            for (id, i) in [(1, Intent::Leave), (2, arrive()), (2, pull)] {
                t.actions_in.push((id, T, game::SLOTS, i.encode()));
            }
        }
        app.update();
        let n = app.world().resource::<SlotsNet>();
        assert_eq!((n.seen[&T].player, n.seen[&T].spins), (Some(2), 0));
        assert_eq!(app.world().resource::<Tables>().actions_out.len(), 1);
    }

    #[test]
    fn a_guest_joining_after_a_spin_hears_the_occupied_machine_once() {
        let mut app = App::new();
        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(0, String::new());
        tables.names.insert(1, String::new());
        let mut net = SlotsNet::default();
        net.host.handle(0.0, 1, T, &arrive(), &reel, None);
        net.host.handle(1.0, 1, T, &Intent::Spin { bet: 5, chips: 50 }, &reel, Some([2, 4, 6]));
        app.init_resource::<Time<Real>>().insert_resource(tables).insert_resource(net).add_systems(Update, pump);
        app.update();
        let sent = |app: &mut App| std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out);
        let first = sent(&mut app);
        assert_eq!(first.len(), 1);
        app.update();
        assert!(sent(&mut app).is_empty());
        app.world_mut().resource_mut::<Tables>().names.insert(2, String::new());
        app.update();
        let replay = sent(&mut app);
        assert_eq!(replay, first);
        let mut guest = SlotsNet::default();
        guest.hear(T, Tell::decode(&replay[0].2).unwrap(), 2);
        assert!(guest.busy(T, 2));
        assert_eq!((guest.seen[&T].spins, guest.seen[&T].stops), (1, [2, 4, 6]));
        assert!(guest.view.is_none(), "the watcher has no spin to pay");
        app.update();
        assert!(sent(&mut app).is_empty());
    }

    #[test]
    fn only_requested_bets_queue_and_a_new_zero_keeps_delivered_rolls() {
        let mut n = SlotsNet::default();
        n.arrive(T, 7, 1, 75);
        let state = |spins, bet| Tell::State(View { casino: 7, player: Some(1), spins, stops: [1; REELS], bet });
        n.hear(T, state(0, 0), 1);
        n.hear(T, state(1, 5), 1);
        assert!(n.pending.is_empty());
        n.ask(Intent::Spin { bet: 5, chips: 100 });
        n.hear(T, state(1, 5), 1);
        assert!(n.pending.is_empty(), "the replay predates this request");
        n.hear(T, state(8, 10), 1);
        n.hear(T, state(2, 5), 1);
        n.hear(T, state(2, 5), 1);
        n.hear(T, state(3, 5), 1);
        n.hear(T, state(0, 0), 1);
        assert_eq!(n.counter, Some(0));
        assert_eq!(n.pending.iter().map(|v| v.spins).collect::<Vec<_>>(), [2]);
        n.leave();
        n.arrive(T, 7, 1, 75);
        n.hear(T, state(0, 0), 1);
        for _ in 0..2 * MAX_PENDING {
            n.ask(Intent::Spin { bet: 5, chips: 100 });
        }
        assert_eq!(n.requested.len(), MAX_PENDING);
        for i in 1..1000 {
            n.hear(T, state(i, 5), 1);
        }
        assert_eq!(n.pending.len(), MAX_PENDING);
        n.leave();
        assert!(n.pending.is_empty() && n.requested.is_empty() && n.counter.is_none());
    }

    #[test]
    fn two_games_play_one_spin_over_the_stepped_link() {
        let mut host = SlotsNet::default();
        let mut guest = SlotsNet::default();
        host.arrive(0x10, 7, 1, 75);
        guest.arrive(0x20, 7, 1, 75);
        let step = |host: &mut SlotsNet, guest: &mut SlotsNet, now: f32| {
            for (t, i) in std::mem::take(&mut host.out) {
                let force = matches!(i, Intent::Spin { .. }).then(|| host.force.take()).flatten();
                host.host.handle(now, 0, t, &i, &reel, force);
            }
            for (t, i) in std::mem::take(&mut guest.out) {
                let i = Intent::decode(&i.encode()).filter(Intent::in_bounds).unwrap();
                host.host.handle(now, 1, t, &i, &reel, None);
            }
            for (t, v) in host.host.tells() {
                let tell = Tell::decode(&Tell::State(v).encode().unwrap()).unwrap();
                host.hear(t, tell.clone(), 0);
                guest.hear(t, tell, 1);
            }
        };
        step(&mut host, &mut guest, 0.0);
        assert!(host.busy(0x20, 0) && guest.busy(0x10, 1), "each sees the other's machine in use");
        guest.ask(Intent::Spin { bet: 5, chips: 50 });
        host.force = Some([2, 2, 2]);
        host.ask(Intent::Spin { bet: 10, chips: 50 });
        step(&mut host, &mut guest, 5.0);
        assert_eq!(host.seen[&0x10].stops, [2, 2, 2], "the host's own machine rolled to the aid's line");
        let g = guest.seen[&0x20].clone();
        assert_eq!((g.spins, g.bet), (1, 5));
        assert_eq!(host.seen[&0x20], g, "both games are told the same spin");
        assert!(g.stops.iter().all(|&s| s < 14));
    }

    #[test]
    fn leaving_before_the_arrive_went_out_tells_nothing() {
        let mut n = SlotsNet::default();
        n.arrive(T, 7, 1, 75);
        n.leave();
        assert!(n.out.is_empty(), "{:?}", n.out);
    }
}
