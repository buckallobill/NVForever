//! Shared loot: one set of contents for every container and dead body, in the host's world.
//!
//! The host's lobby has a "Shared loot" row (`shared-loot`, off until chosen; it reaches the
//! guests with the other lobby rows, `crate::repl::Effect::Lobby`). Off, every player loots
//! their own copy, as before. On, the host's world holds the one copy: a guest that opens a
//! container or a body is told what the host's holds ([`Loot::Stock`]); what the guest takes
//! or puts is a request ([`Loot::Request`]) the host decides ([`Shared::request`]) and
//! answers ([`Loot::Result`]); what changes for the others, by a guest's request or by the
//! host's own player, goes to every guest looking at it ([`Loot::Delta`]), so an open menu
//! follows. (Items lying in the world are not here: a pickup of one goes through
//! [`crate::repl::Loose::Took`], which the host honours for any item while the row is on.)
//!
//! This module is the arithmetic and the wire, with no world in it: the host's side holds a
//! container through [`Holder`] and decides each move against what it holds *now*, never what
//! a guest says it holds ([`Shared`]); a guest's side ([`Guest`]) keeps what the host last
//! confirmed, what the guest has asked for since, and what its own copy shows, and says how to
//! make its copy follow ([`Fix`]). `nvforever`'s `coop::loot` carries both to the game's
//! inventories.
//!
//! **Races [design].** The host handles requests one at a time, in the order they reach it.
//! Two players taking the last item: the first request is applied (the item moves), the
//! second finds none and is applied for 0, so its answer takes the item back out of that
//! guest's pockets: it is refused cleanly, nothing is doubled and nothing lost. A take for
//! more than is there is applied for what is there. A guest's pickup is its own game's at
//! once (the menu moves the item, as the rest of the game does) and the host's answer
//! corrects it, as a player's pickup of a dropped item is (`Loose::Refused`).
//!
//! **What the host does not trust [design].** The form of every move must be an item
//! ([`Shared::request`]'s `is_item`, and the guard's own check on the wire), a count is
//! between 1 and [`COUNT_MAX`], a request has at most [`MOVES_MAX`] moves, and a guest
//! requests only what it has opened ([`Loot::Open`], which the game side checks for reach and
//! kind first; a refused open answers [`Loot::Refused`] so the guest's own copy stays intact
//! and read-only). What a guest *puts* is the one thing the host cannot check against the
//! guest's pockets (the guest's inventory is its own game's); each request may put at most
//! [`PUT_MAX`] items in total (any excess of a larger legitimate stack is returned to the
//! guest's pockets via [`Loot::Result`], so nothing is silently lost) and LOOT messages are
//! rate-limited.
//!
//! **Condition and mods [design].** The counts above say nothing of a worn or modded weapon. A
//! host also says which units of its container are not plain ([`Loot::Groups`], [`Worn`]), after
//! the counts they are part of. A guest asks for the exact units, plain ones included, once it
//! has heard Groups or negotiated LOOT_GROUPS for requests before the first snapshot. Older
//! hosts which do neither still receive count requests.
//!
//! Wire: a [`crate::repl::kind::LOOT`] item, a tag byte, then little-endian words; every list
//! is bounded and a count is never 0. Items only the host sends (`Stock`,
//! `Result`, `Delta`, `Refused`, `Groups`) are dropped from a guest (`crate::world`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::repl::{kind, Reader};

/// The most of one item a single move may name [design: as a drop's stack].
pub const COUNT_MAX: i32 = 65_535;
/// The most items a guest's single request may put in total [design: bounds unverified guest
/// puts per operation; any excess of a legitimate larger stack is returned to the guest's
/// pockets via [`Loot::Result`] with no silent loss].
pub const PUT_MAX: i32 = 1_000;
/// The most moves in one request, result or delta [design: a "take all" of a large
/// container, in several items when it needs; 12 bytes a move in the reliable item's budget].
pub const MOVES_MAX: usize = 64;
/// The most stacks in one stock item [design: 8 bytes a stack, under the reliable item's
/// budget with room].
pub const STOCK_MAX: usize = 100;

/// One move of a request: `delta` of `base` out of the container (negative: a take) or into
/// it (positive: a put).
pub type Move = (u32, i32);

/// What tells units of one item apart in a menu: their condition and their weapon mods.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Worn {
    /// The bits of the condition (0 to 1); [`Worn::PLAIN`]'s for a unit without one.
    condition: u32,
    mods: u8,
}

impl Worn {
    /// No condition of its own, and no mods.
    pub const PLAIN: Worn = Worn { condition: u32::MAX, mods: 0 };

    pub fn new(condition: Option<f32>, mods: u8) -> Worn {
        // Adding 0 leaves one zero.
        let condition = condition.filter(|c| c.is_finite()).map_or(u32::MAX, |c| (c.clamp(0.0, 1.0) + 0.0).to_bits());
        Worn { condition, mods: mods & 7 }
    }

    pub fn condition(self) -> Option<f32> {
        (self.condition != u32::MAX).then(|| f32::from_bits(self.condition))
    }

    pub fn mods(self) -> u8 {
        self.mods
    }

    /// Its 5 bytes on the wire.
    pub fn bytes(self) -> [u8; 5] {
        let [a, b, c, d] = self.condition.to_le_bytes();
        [a, b, c, d, self.mods]
    }

    /// None: a condition that is not from 0 to 1, or mods no weapon has.
    pub fn read(condition: u32, mods: u8) -> Option<Worn> {
        Some(Worn { condition, mods }).filter(|w| w.valid())
    }

    /// Whether it is one [`Worn::new`] makes, for one that was read from elsewhere.
    pub fn valid(self) -> bool {
        self == Worn::new(self.condition(), self.mods)
    }
}

/// `delta` of the units of `base` that are so worn, as [`Move`].
pub type GroupMove = (u32, Worn, i32);

/// How many a container holds of each item, by condition and mods.
pub type Groups = BTreeMap<(u32, Worn), i32>;

/// A message of shared loot (module notes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Loot {
    /// Guest to host: the guest opened this container or body.
    Open { reference: u32 },
    /// Guest to host: the guest closed it.
    Close { reference: u32 },
    /// Host to guest: what the host's container holds, whole: in items of at most
    /// [`STOCK_MAX`] stacks, the guest taking it up when `last` arrives. An empty list with
    /// `last` is a container the host holds nothing of.
    Stock { reference: u32, last: bool, items: Vec<Move> },
    /// Guest to host: the guest's takes and puts, the guest's own copy already moved.
    Request { reference: u32, moves: Vec<Move> },
    /// Host to the asking guest: of each request move (`asked`, `applied`, the same sign, no
    /// more in number), what the host applied. Short of what was asked, the guest's copy gives
    /// the difference back.
    Result { reference: u32, moves: Vec<(u32, i32, i32)> },
    /// Host to the other guests looking at it: what changed in the container.
    Delta { reference: u32, moves: Vec<Move> },
    /// Host to guest: the guest's open was refused (locked, alive, out of reach); the guest
    /// keeps its own local copy intact and read-only.
    Refused { reference: u32 },
    /// Host to guest, after the counts they are part of: every unit in the container that is not
    /// [`Worn::PLAIN`], in items of at most [`MOVES_MAX`], taken up when `last` arrives. Sent for
    /// every open, also when there are none.
    Groups { reference: u32, last: bool, items: Vec<GroupMove> },
    /// Guest to a host that sends [`Loot::Groups`]: a [`Loot::Request`] for these very units.
    RequestGroups { reference: u32, moves: Vec<GroupMove> },
}

fn write_moves(b: &mut Vec<u8>, moves: &[Move]) {
    b.extend_from_slice(&(moves.len() as u32).to_le_bytes());
    for &(base, n) in moves {
        b.extend_from_slice(&base.to_le_bytes());
        b.extend_from_slice(&n.to_le_bytes());
    }
}

fn read_moves(r: &mut Reader, max: usize, nonzero: bool) -> Option<Vec<Move>> {
    let n = r.u32()? as usize;
    if n > max {
        return None;
    }
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let (base, count) = (r.u32()?, r.i32()?);
        if nonzero && (count == 0 || count.unsigned_abs() > COUNT_MAX as u32) {
            return None;
        }
        v.push((base, count));
    }
    Some(v)
}

fn write_groups(b: &mut Vec<u8>, moves: &[GroupMove]) {
    b.extend_from_slice(&(moves.len() as u32).to_le_bytes());
    for &(base, worn, n) in moves {
        b.extend_from_slice(&base.to_le_bytes());
        b.extend_from_slice(&worn.bytes());
        b.extend_from_slice(&n.to_le_bytes());
    }
}

fn read_groups(r: &mut Reader) -> Option<Vec<GroupMove>> {
    let n = r.u32()? as usize;
    if n > MOVES_MAX {
        return None;
    }
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        let (base, worn, count) = (r.u32()?, Worn::read(r.u32()?, r.u8()?)?, r.i32()?);
        if count == 0 || count.unsigned_abs() > COUNT_MAX as u32 {
            return None;
        }
        v.push((base, worn, count));
    }
    Some(v)
}

pub fn pack_loot(l: &Loot) -> Vec<u8> {
    let mut b = vec![kind::LOOT];
    let tag = |b: &mut Vec<u8>, t: u8, reference: u32| {
        b.push(t);
        b.extend_from_slice(&reference.to_le_bytes());
    };
    match l {
        Loot::Open { reference } => tag(&mut b, 1, *reference),
        Loot::Close { reference } => tag(&mut b, 2, *reference),
        Loot::Stock { reference, last, items } => {
            tag(&mut b, 3, *reference);
            b.push(u8::from(*last));
            write_moves(&mut b, items);
        }
        Loot::Request { reference, moves } => {
            tag(&mut b, 4, *reference);
            write_moves(&mut b, moves);
        }
        Loot::Result { reference, moves } => {
            tag(&mut b, 5, *reference);
            b.extend_from_slice(&(moves.len() as u32).to_le_bytes());
            for &(base, asked, applied) in moves {
                b.extend_from_slice(&base.to_le_bytes());
                b.extend_from_slice(&asked.to_le_bytes());
                b.extend_from_slice(&applied.to_le_bytes());
            }
        }
        Loot::Delta { reference, moves } => {
            tag(&mut b, 6, *reference);
            write_moves(&mut b, moves);
        }
        Loot::Refused { reference } => tag(&mut b, 7, *reference),
        Loot::Groups { reference, last, items } => {
            tag(&mut b, 8, *reference);
            b.push(u8::from(*last));
            write_groups(&mut b, items);
        }
        Loot::RequestGroups { reference, moves } => {
            tag(&mut b, 9, *reference);
            write_groups(&mut b, moves);
        }
    }
    b
}

/// A [`kind::LOOT`] item (None: it does not parse, a list is too long, a count is 0 or past
/// [`COUNT_MAX`], or a stock has a stack that is not positive).
pub fn unpack_loot(item: &[u8]) -> Option<Loot> {
    let (&k, rest) = item.split_first()?;
    if k != kind::LOOT {
        return None;
    }
    let mut r = Reader(rest);
    let l = match r.u8()? {
        1 => Loot::Open { reference: r.u32()? },
        2 => Loot::Close { reference: r.u32()? },
        3 => {
            let (reference, last) = (r.u32()?, r.u8()? != 0);
            let items = read_moves(&mut r, STOCK_MAX, true)?;
            if items.iter().any(|&(_, n)| n < 0) {
                return None;
            }
            Loot::Stock { reference, last, items }
        }
        4 => Loot::Request { reference: r.u32()?, moves: read_moves(&mut r, MOVES_MAX, true)? },
        5 => {
            let reference = r.u32()?;
            let n = r.u32()? as usize;
            if n > MOVES_MAX {
                return None;
            }
            let mut moves = Vec::with_capacity(n);
            for _ in 0..n {
                let (base, asked, applied) = (r.u32()?, r.i32()?, r.i32()?);
                // The same direction, and no more than was asked.
                let fine = asked != 0 && asked.unsigned_abs() <= COUNT_MAX as u32 && applied.signum() * asked.signum() >= 0 && applied.unsigned_abs() <= asked.unsigned_abs();
                if !fine {
                    return None;
                }
                moves.push((base, asked, applied));
            }
            Loot::Result { reference, moves }
        }
        6 => Loot::Delta { reference: r.u32()?, moves: read_moves(&mut r, MOVES_MAX, true)? },
        7 => Loot::Refused { reference: r.u32()? },
        8 => {
            let (reference, last) = (r.u32()?, r.u8()? != 0);
            let items = read_groups(&mut r)?;
            if items.iter().any(|&(_, worn, n)| n < 0 || worn == Worn::PLAIN) {
                return None;
            }
            Loot::Groups { reference, last, items }
        }
        9 => Loot::RequestGroups { reference: r.u32()?, moves: read_groups(&mut r)? },
        _ => return None,
    };
    r.0.is_empty().then_some(l)
}

/// A reliable item already consumed by the stream, but refused by the guard.
/// Queue the refusal alongside admitted requests so it cannot overtake their results.
/// A close can only drop the sender's own watch.
pub(crate) fn denied(item: &[u8]) -> Option<Vec<u8>> {
    let reply = match unpack_loot(item)? {
        Loot::Open { reference } => Loot::Refused { reference },
        Loot::Close { reference } => Loot::Close { reference },
        Loot::Request { reference, moves } => Loot::Result {
            reference, moves: moves.into_iter().map(|(base, n)| (base, n, 0)).collect(),
        },
        Loot::RequestGroups { reference, moves } => Loot::Result {
            reference, moves: moves.into_iter().map(|(base, _, n)| (base, n, 0)).collect(),
        },
        _ => return None,
    };
    Some(pack_loot(&reply))
}

/// The host's containers, as the arbiter needs them: what a reference holds, and takes and
/// puts that report what happened. The game side implements it on the host's world.
pub trait Holder {
    /// What `reference` holds (item, count > 0), by item; None: it holds nothing (not loaded,
    /// no inventory).
    fn items(&mut self, reference: u32) -> Option<BTreeMap<u32, i32>>;
    /// Take up to `n` of `base` out; how many came out.
    fn take(&mut self, reference: u32, base: u32, n: i32) -> i32;
    /// Put `n` of `base` in; how many went in.
    fn put(&mut self, reference: u32, base: u32, n: i32) -> i32;
    /// What `reference` holds by condition and mods, the plain units too; None: not known here,
    /// and the guests are told the counts alone.
    fn groups(&mut self, _reference: u32) -> Option<Groups> {
        None
    }
    /// As [`Holder::take`], of the units that are so worn and no other.
    fn take_group(&mut self, reference: u32, base: u32, _worn: Worn, n: i32) -> i32 {
        self.take(reference, base, n)
    }
    /// As [`Holder::put`], so worn.
    fn put_group(&mut self, reference: u32, base: u32, _worn: Worn, n: i32) -> i32 {
        self.put(reference, base, n)
    }
}

/// What the host knows of a container some guests are looking at.
#[derive(Default)]
struct Watch {
    watchers: BTreeSet<u8>,
    /// What the guests were last told it holds.
    told: BTreeMap<u32, i32>,
    /// Of those, the ones that are not plain ([`Loot::Groups`]).
    told_groups: Groups,
}

/// A message for a guest.
pub type Out = (u8, Loot);

/// The host's side: which guests look at which container, what each was last told, and the
/// decisions (module notes).
#[derive(Default)]
pub struct Shared {
    watches: BTreeMap<u32, Watch>,
}

fn changes<K: Copy + Ord>(told: &BTreeMap<K, i32>, now: &BTreeMap<K, i32>) -> Vec<(K, i32)> {
    let mut v = Vec::new();
    for (&base, &n) in now {
        let was = told.get(&base).copied().unwrap_or(0);
        if n != was {
            v.push((base, n - was));
        }
    }
    for (&base, &was) in told {
        if !now.contains_key(&base) {
            v.push((base, -was));
        }
    }
    v
}

/// Split counts in both directions before dividing the list into packets.
fn steps<K: Copy>(moved: impl IntoIterator<Item = (K, i32)>) -> Vec<(K, i32)> {
    let mut moves = Vec::new();
    for (what, mut d) in moved {
        while d != 0 {
            let step = d.clamp(-COUNT_MAX, COUNT_MAX);
            moves.push((what, step));
            d -= step;
        }
    }
    moves
}

fn stock(reference: u32, items: &BTreeMap<u32, i32>) -> Vec<Loot> {
    let all = steps(items.iter().map(|(&b, &n)| (b, n)));
    let mut chunks: Vec<&[Move]> = all.chunks(STOCK_MAX).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let n = chunks.len();
    chunks.into_iter().enumerate().map(|(i, c)| Loot::Stock { reference, last: i + 1 == n, items: c.to_vec() }).collect()
}

fn deltas(reference: u32, to: &BTreeSet<u8>, moves: Vec<Move>, out: &mut Vec<Out>) {
    for chunk in steps(moves).chunks(MOVES_MAX) {
        for &g in to {
            out.push((g, Loot::Delta { reference, moves: chunk.to_vec() }));
        }
    }
}

/// The guests looking hear of the units that are not plain when those changed, and `opened` in any case.
fn tell_groups(h: &mut impl Holder, reference: u32, w: &mut Watch, opened: Option<u8>, out: &mut Vec<Out>) {
    let Some(mut now) = h.groups(reference) else { return };
    now.retain(|k, n| k.1 != Worn::PLAIN && *n > 0);
    let to: Vec<u8> = if now == w.told_groups { opened.into_iter().collect() } else { w.watchers.iter().copied().collect() };
    if to.is_empty() {
        return;
    }
    let all: Vec<GroupMove> = steps(now.iter().map(|(&key, &n)| (key, n)))
        .into_iter().map(|((base, worn), n)| (base, worn, n)).collect();
    let mut chunks: Vec<&[GroupMove]> = all.chunks(MOVES_MAX).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    for g in to {
        for (i, c) in chunks.iter().enumerate() {
            out.push((g, Loot::Groups { reference, last: i + 1 == chunks.len(), items: c.to_vec() }));
        }
    }
    w.told_groups = now;
}

impl Shared {
    /// The containers some guest is looking at.
    pub fn watched(&self) -> impl Iterator<Item = u32> + '_ {
        self.watches.keys().copied()
    }

    /// Whether `guest` is looking at `reference`.
    pub fn watching(&self, guest: u8, reference: u32) -> bool {
        self.watches.get(&reference).is_some_and(|w| w.watchers.contains(&guest))
    }

    /// Guest `guest` opened `reference` (the game side has checked it is a container or a
    /// dead body within its reach): it is told what the host holds now. Opened again, it is
    /// told again.
    pub fn open(&mut self, h: &mut impl Holder, guest: u8, reference: u32) -> Vec<Out> {
        let now = h.items(reference).unwrap_or_default();
        let w = self.watches.entry(reference).or_default();
        // The others keep what they were told; a guest told the whole again is told what
        // the others were not.
        let mut out = Vec::new();
        if !w.watchers.is_empty() {
            deltas_flush(reference, &w.watchers.clone(), &mut w.told, &now, &mut out);
        } else {
            w.told = now.clone();
        }
        w.watchers.insert(guest);
        out.extend(stock(reference, &now).into_iter().map(|l| (guest, l)));
        tell_groups(h, reference, w, Some(guest), &mut out);
        out
    }

    /// The game side refused `guest`'s open: it is told the open was refused so its own copy
    /// stays intact and read-only instead of being wiped.
    pub fn refuse_open(&mut self, guest: u8, reference: u32) -> Vec<Out> {
        // Not watching: its later requests are refused, and nothing reaches it.
        if let Some(w) = self.watches.get_mut(&reference) {
            w.watchers.remove(&guest);
            if w.watchers.is_empty() {
                self.watches.remove(&reference);
            }
        }
        vec![(guest, Loot::Refused { reference })]
    }

    /// The game side refused `guest`'s request (not within reach, say): every move is
    /// answered as applied for nothing, so the guest's own copy gives it all back.
    pub fn refuse(&self, guest: u8, reference: u32, moves: &[Move]) -> Vec<Out> {
        let moves: Vec<(u32, i32, i32)> = moves.iter().take(MOVES_MAX).filter(|&&(_, d)| d != 0 && d.unsigned_abs() <= COUNT_MAX as u32).map(|&(b, d)| (b, d, 0)).collect();
        vec![(guest, Loot::Result { reference, moves })]
    }

    /// Guest `guest` closed `reference`.
    pub fn close(&mut self, guest: u8, reference: u32) {
        if let Some(w) = self.watches.get_mut(&reference) {
            w.watchers.remove(&guest);
            if w.watchers.is_empty() {
                self.watches.remove(&reference);
            }
        }
    }

    /// Guest `guest` left: it looks at nothing.
    pub fn forget(&mut self, guest: u8) {
        for w in self.watches.values_mut() {
            w.watchers.remove(&guest);
        }
        self.watches.retain(|_, w| !w.watchers.is_empty());
    }

    /// A request of guest `guest` on `reference`, decided against what the host holds now
    /// (module notes): the answer to the guest, and what the others looking at it are told.
    /// What the host's own player changed since the last word goes out first, so every guest
    /// hears the changes in the order they happened. `is_item`: whether a form is an item the
    /// load order has.
    pub fn request(&mut self, h: &mut impl Holder, guest: u8, reference: u32, moves: &[Move], is_item: impl Fn(u32) -> bool) -> Vec<Out> {
        let moves: Vec<_> = moves.iter().map(|&(base, delta)| (base, None, delta)).collect();
        self.decide(h, guest, reference, &moves, is_item)
    }

    /// As [`Shared::request`], for the units a [`Loot::RequestGroups`] names.
    pub fn request_groups(&mut self, h: &mut impl Holder, guest: u8, reference: u32, moves: &[GroupMove], is_item: impl Fn(u32) -> bool) -> Vec<Out> {
        let moves: Vec<_> = moves.iter().map(|&(base, worn, delta)| (base, Some(worn), delta)).collect();
        self.decide(h, guest, reference, &moves, is_item)
    }

    fn decide(&mut self, h: &mut impl Holder, guest: u8, reference: u32, moves: &[(u32, Option<Worn>, i32)], is_item: impl Fn(u32) -> bool) -> Vec<Out> {
        let mut out = Vec::new();
        let watching = self.watching(guest, reference);
        if watching {
            if let Some(w) = self.watches.get_mut(&reference) {
                let now = h.items(reference).unwrap_or_default();
                let to = w.watchers.clone();
                deltas_flush(reference, &to, &mut w.told, &now, &mut out);
                // The host may have taken the same worn unit the guest is putting
                // back. If only the final groups are compared, they look unchanged
                // and the requester applies its result to stale group counts.
                tell_groups(h, reference, w, None, &mut out);
            }
        }
        let mut result = Vec::with_capacity(moves.len());
        let mut applied_all: Vec<Move> = Vec::new();
        let mut put_budget = PUT_MAX;
        for &(base, worn, delta) in moves.iter().take(MOVES_MAX) {
            // A count no guest's item carries (the wire refuses it first): not answered.
            if delta == 0 || delta.unsigned_abs() > COUNT_MAX as u32 {
                continue;
            }
            let n = delta.abs();
            let valid = watching && is_item(base);
            let applied = if !valid {
                0
            } else if delta < 0 {
                let taken = match worn {
                    Some(worn) => h.take_group(reference, base, worn, n),
                    None => h.take(reference, base, n),
                };
                -taken.clamp(0, n)
            } else {
                let cap = n.min(put_budget);
                if cap > 0 {
                    let added = match worn {
                        Some(worn) => h.put_group(reference, base, worn, cap),
                        None => h.put(reference, base, cap),
                    };
                    let added = added.clamp(0, cap);
                    put_budget -= added;
                    added
                } else {
                    0
                }
            };
            result.push((base, delta, applied));
            if applied != 0 {
                applied_all.push((base, applied));
                if let Some(w) = self.watches.get_mut(&reference) {
                    let t = w.told.entry(base).or_insert(0);
                    *t += applied;
                    if *t <= 0 {
                        w.told.remove(&base);
                    }
                }
            }
        }
        out.push((guest, Loot::Result { reference, moves: result }));
        if let Some(w) = self.watches.get(&reference) {
            let others: BTreeSet<u8> = w.watchers.iter().copied().filter(|&g| g != guest).collect();
            deltas(reference, &others, applied_all, &mut out);
        }
        if let Some(w) = self.watches.get_mut(&reference) {
            tell_groups(h, reference, w, None, &mut out);
        }
        out
    }

    /// Every watched container against what the guests were last told: the changes the
    /// host's own play (or a script, or an actor) made go to the guests looking at it. A
    /// container the host no longer holds is told to be empty and let go.
    pub fn sweep(&mut self, h: &mut impl Holder) -> Vec<Out> {
        let mut out = Vec::new();
        let mut gone = Vec::new();
        for (&reference, w) in &mut self.watches {
            let Some(now) = h.items(reference) else {
                for &g in &w.watchers {
                    out.extend(stock(reference, &BTreeMap::new()).into_iter().map(|l| (g, l)));
                }
                gone.push(reference);
                continue;
            };
            let to = w.watchers.clone();
            deltas_flush(reference, &to, &mut w.told, &now, &mut out);
            tell_groups(h, reference, w, None, &mut out);
        }
        for r in gone {
            self.watches.remove(&r);
        }
        out
    }
}

/// What changed from `told` to `now`, to `to`; `told` becomes `now`.
fn deltas_flush(reference: u32, to: &BTreeSet<u8>, told: &mut BTreeMap<u32, i32>, now: &BTreeMap<u32, i32>, out: &mut Vec<Out>) {
    let moves = changes(told, now);
    if !moves.is_empty() {
        deltas(reference, to, moves, out);
        *told = now.clone();
    }
}

/// What a guest's game must do to its own copies so they follow the host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fix {
    /// The container's copy should hold `to` of `base`.
    Container { reference: u32, base: u32, to: i32 },
    /// The player's own pockets change by `delta` of `base` (positive: give back items the
    /// guest put in and the host refused; negative: take out items it took and the host
    /// refused).
    Player { base: u32, delta: i32 },
    /// The same for units that are so worn.
    PlayerGroup { base: u32, worn: Worn, delta: i32 },
    /// A named move made before a refused open. Move the original units back locally.
    RestoreGroup { reference: u32, base: u32, worn: Worn, delta: i32 },
}

/// What a guest keeps of one container it looks at.
#[derive(Default)]
struct Seen {
    /// What the host last confirmed it holds (None: not heard yet).
    host: Option<BTreeMap<u32, i32>>,
    /// A stock in several items, building.
    building: BTreeMap<u32, i32>,
    /// What this guest asked for that the host has not answered, by item (the container's
    /// side: a take is negative).
    pending: BTreeMap<u32, i32>,
    /// What this guest's copy held as of the last frame this side read or wrote it.
    copy: BTreeMap<u32, i32>,
    /// The host tells its units apart ([`Loot::Groups`]).
    exact: bool,
    /// The host's units that are not plain, and such a list in several items, building.
    host_groups: Groups,
    building_groups: Groups,
    /// `copy`, by condition and mods.
    copy_groups: Groups,
    /// Every move asked for and not answered, in order; which units, when it said so.
    asked: VecDeque<(u32, Option<Worn>, i32)>,
    /// Unanswered moves from earlier visits. Only the player's corrections survive a reopen.
    prior: VecDeque<(u32, Option<Worn>, i32)>,
    /// Leading answers still due for moves already undone on Refused.
    restored: usize,
    /// The menu is closed: kept until every ask is answered.
    closed: bool,
    /// The host refused this open: keep the guest's local copy intact and read-only.
    refused: bool,
}

/// A guest's side (module notes): what the host confirmed, what was asked since, and what
/// the guest's own copy shows.
#[derive(Default)]
pub struct Guest {
    early_groups: bool,
    /// In wire order, how many moves preceded each outstanding open's reply.
    /// Even a visit closed without moving anything can still receive Refused.
    opening: BTreeMap<u32, VecDeque<usize>>,
    seen: BTreeMap<u32, Seen>,
}

impl Seen {
    /// Whether the host has yet to answer something.
    fn waits(&self) -> bool {
        !self.asked.is_empty() || !self.prior.is_empty()
    }

    /// What the copy should hold of `base`: the host's word plus what this guest asked for
    /// since, never below 0.
    fn target(&self, base: u32) -> i32 {
        match &self.host {
            // Not heard yet: the copy as it is.
            None => self.copy.get(&base).copied().unwrap_or(0),
            Some(h) => (h.get(&base).copied().unwrap_or(0) + self.pending.get(&base).copied().unwrap_or(0)).max(0),
        }
    }

    /// The fixes that bring the copy to its target, over every item either knows; the copy
    /// then reads as the target.
    fn settle(&mut self, reference: u32) -> Vec<Fix> {
        let bases: BTreeSet<u32> = self.copy.keys().chain(self.pending.keys()).chain(self.host.iter().flat_map(|h| h.keys())).copied().collect();
        let mut fixes = Vec::new();
        for base in bases {
            let to = self.target(base);
            if self.copy.get(&base).copied().unwrap_or(0) != to {
                fixes.push(Fix::Container { reference, base, to });
            }
            if to > 0 {
                self.copy.insert(base, to);
            } else {
                self.copy.remove(&base);
            }
        }
        fixes
    }
}

impl Guest {
    /// Whether this guest holds state for `reference`.
    pub fn knows(&self, reference: u32) -> bool {
        self.seen.contains_key(&reference)
    }

    /// The containers whose menu is open here.
    pub fn open_ones(&self) -> impl Iterator<Item = u32> + '_ {
        self.seen.iter().filter(|(_, s)| !s.closed).map(|(&r, _)| r)
    }

    /// Whether this link accepts group requests before the first Groups snapshot.
    pub fn set_early_groups(&mut self, enabled: bool) {
        self.early_groups = enabled;
    }

    /// The menu of `reference` opened here, its copy holding `copy`: the message to send.
    pub fn open(&mut self, reference: u32, copy: BTreeMap<u32, i32>) -> Loot {
        self.opening.entry(reference).or_default().push_back(0);
        let mut next = Seen { copy, ..Seen::default() };
        if let Some(old) = self.seen.remove(&reference) {
            next.restored = old.restored;
            next.prior = old.prior;
            next.prior.extend(old.asked);
        }
        self.seen.insert(reference, next);
        Loot::Open { reference }
    }

    /// The menu of `reference` closed: the message to send. What it asked and the host has
    /// not answered is still answered for. A refused open needs no close on the wire.
    pub fn close(&mut self, reference: u32) -> Option<Loot> {
        let s = self.seen.get_mut(&reference).filter(|s| !s.closed)?;
        s.closed = true;
        let refused = s.refused;
        if !s.waits() {
            self.seen.remove(&reference);
        }
        (!refused).then_some(Loot::Close { reference })
    }

    /// Everything forgotten (the session ended, or the host's stream started again).
    pub fn clear(&mut self) {
        self.seen.clear();
        self.opening.clear();
        self.early_groups = false;
    }

    /// The copy of `reference` now holds `copy`: what the guest did with it since the last
    /// look goes to the host as a request (its takes and puts), in requests of at most
    /// [`MOVES_MAX`] moves each. Moves larger than [`COUNT_MAX`] are split into wire-valid
    /// steps so large stacks are never dropped silently.
    pub fn frame(&mut self, reference: u32, copy: &BTreeMap<u32, i32>) -> Vec<Loot> {
        self.ask(reference, copy, None)
    }

    /// As [`Guest::frame`], with the copy by condition and mods too: a host that tells them apart is
    /// asked for the very units, even when all the units shown are plain.
    pub fn frame_groups(&mut self, reference: u32, copy: &BTreeMap<u32, i32>, groups: &Groups) -> Vec<Loot> {
        self.ask(reference, copy, Some(groups))
    }

    fn ask(&mut self, reference: u32, copy: &BTreeMap<u32, i32>, groups: Option<&Groups>) -> Vec<Loot> {
        let Some(s) = self.seen.get_mut(&reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
        if &s.copy == copy && groups.is_some_and(|current| current == &s.copy_groups) {
            return Vec::new();
        }
        let named = groups.is_some() && (self.early_groups || s.exact);
        let mut exact: Vec<GroupMove> = Vec::new();
        if let Some(groups) = groups {
            if named {
                let moved = changes(&s.copy_groups, groups);
                exact.extend(steps(moved).into_iter().map(|((base, worn), d)| (base, worn, d)));
            }
            s.copy_groups = groups.clone();
        }
        let moves = if named { Vec::new() } else { steps(changes(&s.copy, copy)) };
        s.copy = copy.clone();
        if let Some(n) = self.opening.get_mut(&reference).and_then(|q| q.back_mut()) {
            *n += moves.len() + exact.len();
        }
        s.asked.extend(moves.iter().map(|&(base, d)| (base, None, d)));
        s.asked.extend(exact.iter().map(|&(base, worn, d)| (base, Some(worn), d)));
        for (base, d) in moves.iter().copied().chain(exact.iter().map(|&(base, _, d)| (base, d))) {
            let p = s.pending.entry(base).or_insert(0);
            *p += d;
            if *p == 0 {
                s.pending.remove(&base);
            }
        }
        moves.chunks(MOVES_MAX).map(|c| Loot::Request { reference, moves: c.to_vec() })
            .chain(exact.chunks(MOVES_MAX).map(|c| Loot::RequestGroups { reference, moves: c.to_vec() })).collect()
    }

    /// What this guest's copy should hold by condition and mods, its counts being as the last fixes
    /// left them (None: the host does not say).
    pub fn groups(&self, reference: u32) -> Option<Groups> {
        let s = self.seen.get(&reference).filter(|s| s.exact && !s.closed && !s.refused)?;
        let mut left: BTreeMap<u32, i32> = s.host.as_ref()?.keys().chain(s.pending.keys()).map(|&base| (base, s.target(base))).collect();
        let mut want = s.host_groups.clone();
        for &(base, worn, d) in &s.asked {
            if let Some(worn) = worn.filter(|&w| w != Worn::PLAIN) {
                *want.entry((base, worn)).or_insert(0) += d;
            }
        }
        for (&(base, _), n) in &mut want {
            let left = left.entry(base).or_insert(0);
            *n = (*n).clamp(0, *left);
            *left -= *n;
        }
        want.extend(left.into_iter().map(|(base, n)| ((base, Worn::PLAIN), n)));
        want.retain(|_, n| *n > 0);
        Some(want)
    }

    /// The guest's copy of `reference` holds `groups` now, by no move of its player's.
    pub fn wrote_groups(&mut self, reference: u32, groups: Groups) {
        if let Some(s) = self.seen.get_mut(&reference) {
            s.copy_groups = groups;
        }
    }

    /// A prior visit may still need to return a refused deposit from this
    /// container. A new visit cannot borrow those units for another request.
    pub fn unconfirmed_takes(&self, reference: u32, now: &Groups) -> Vec<GroupMove> {
        let Some(s) = self.seen.get(&reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
        if s.prior.is_empty() || now == &s.copy_groups { return Vec::new() }
        let mut held = Groups::new();
        for &(base, worn, d) in s.prior.iter().skip(s.restored) {
            if let Some(worn) = worn.filter(|_| d > 0) {
                let n = held.entry((base, worn)).or_default();
                *n = n.saturating_add(d);
            }
        }
        held.into_iter().filter_map(|(key, reserved)| {
            let left = now.get(&key).copied().unwrap_or(0);
            let taken = s.copy_groups.get(&key).copied().unwrap_or(0) - left;
            let back = taken.min(reserved - left);
            (back > 0).then_some((key.0, key.1, -back))
        }).collect()
    }

    /// Which deposits would spend units that may still have to be given back?
    /// Keep enough in the pack for named takes, even from a just-closed menu.
    pub fn unconfirmed_puts(&self, reference: u32, now: &Groups, pack: impl FnOnce() -> Groups) -> Vec<GroupMove> {
        let Some(s) = self.seen.get(&reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
        if now == &s.copy_groups { return Vec::new() }
        let mut held = Groups::new();
        for visit in self.seen.values() {
            for &(base, worn, d) in visit.prior.iter().chain(&visit.asked).skip(visit.restored) {
                if let Some(worn) = worn.filter(|_| d < 0) {
                    let n = held.entry((base, worn)).or_default();
                    *n = n.saturating_sub(d);
                }
            }
        }
        if held.is_empty() { return Vec::new() }
        let pack = pack();
        held.into_iter().filter_map(|(key, reserved)| {
            let put = now.get(&key).copied().unwrap_or(0) - s.copy_groups.get(&key).copied().unwrap_or(0);
            let short = reserved - pack.get(&key).copied().unwrap_or(0);
            (put > 0 && short > 0).then_some((key.0, key.1, put.min(short)))
        }).collect()
    }

    /// Local edits to a read-only view, including exchanges that preserve the base count.
    pub fn refused_edits(&self, reference: u32, read: impl FnOnce() -> Groups) -> Vec<GroupMove> {
        let Some(s) = self.seen.get(&reference).filter(|s| !s.closed && s.refused) else { return Vec::new() };
        changes(&s.copy_groups, &read()).into_iter().map(|((base, worn), d)| (base, worn, d)).collect()
    }

    /// If `reference` is open in refused (read-only) mode and the local copy changed since
    /// the last read, return the fixes that restore the local container and undo the player's
    /// move so the refused container stays intact and read-only.
    pub fn revert_refused(&mut self, reference: u32, copy: &BTreeMap<u32, i32>) -> Vec<Fix> {
        let Some(s) = self.seen.get(&reference).filter(|s| !s.closed && s.refused) else { return Vec::new() };
        let moves = changes(&s.copy, copy);
        if moves.is_empty() {
            return Vec::new();
        }
        let mut fixes = Vec::new();
        for (base, delta) in moves {
            fixes.push(Fix::Player { base, delta });
            let to = s.copy.get(&base).copied().unwrap_or(0);
            fixes.push(Fix::Container { reference, base, to });
        }
        fixes
    }

    /// The guest's copy of `reference` was written as asked ([`Fix`]) and now holds `copy`.
    pub fn wrote(&mut self, reference: u32, copy: &BTreeMap<u32, i32>) {
        if let Some(s) = self.seen.get_mut(&reference) {
            s.copy = copy.clone();
            if s.refused && s.pending.is_empty() {
                s.host = Some(copy.clone());
            }
        }
    }

    /// The first complete stock or refusal answers one open, oldest visit first.
    fn answered_open(&mut self, reference: u32) -> (usize, bool) {
        let Some(q) = self.opening.get_mut(&reference) else { return (0, false) };
        let n = q.pop_front().unwrap_or(0);
        let previous = !q.is_empty();
        if !previous {
            self.opening.remove(&reference);
        }
        (n, previous)
    }

    /// A message from the host: what the guest's copies must do.
    pub fn hear(&mut self, l: &Loot) -> Vec<Fix> {
        match l {
            Loot::Open { .. } | Loot::Close { .. } | Loot::Request { .. } | Loot::RequestGroups { .. } => Vec::new(),
            Loot::Groups { reference, last, items } => {
                // Groups follow Stock. Until this visit's own stock is complete,
                // an earlier visit cannot relabel units needed for a rollback.
                if self.early_groups && self.opening.contains_key(reference) {
                    return Vec::new();
                }
                let Some(s) = self.seen.get_mut(reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
                for &(base, worn, n) in items {
                    if worn != Worn::PLAIN {
                        let total = s.building_groups.entry((base, worn)).or_default();
                        *total = total.saturating_add(n.max(0));
                    }
                }
                if *last {
                    s.host_groups = std::mem::take(&mut s.building_groups);
                    s.exact = true;
                }
                Vec::new()
            }
            Loot::Stock { reference, last, items } => {
                // A later visit may already have exchanged two named units
                // with no change in the base count. Do not settle it against
                // an older snapshot, even if that snapshot spans packets.
                let superseded = self.early_groups && self.opening.get(reference).is_some_and(|q| q.len() > 1);
                if *last {
                    self.answered_open(*reference);
                }
                if superseded { return Vec::new() }
                let Some(s) = self.seen.get_mut(reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
                for &(base, n) in items {
                    *s.building.entry(base).or_insert(0) += n.max(0);
                }
                if !*last {
                    return Vec::new();
                }
                s.host = Some(std::mem::take(&mut s.building));
                s.settle(*reference)
            }
            Loot::Delta { reference, moves } => {
                let Some(s) = self.seen.get_mut(reference).filter(|s| !s.closed && !s.refused) else { return Vec::new() };
                let Some(host) = s.host.as_mut() else { return Vec::new() };
                for &(base, d) in moves {
                    let n = host.entry(base).or_insert(0);
                    *n = (*n + d).max(0);
                    if *n == 0 {
                        host.remove(&base);
                    }
                }
                s.settle(*reference)
            }
            Loot::Refused { reference } => {
                let (n, previous) = self.answered_open(*reference);
                let Some(s) = self.seen.get_mut(reference) else { return Vec::new() };
                // A refusal belongs to one visit. A later open may already be in flight.
                s.host = None;
                s.building.clear();
                s.building_groups.clear();
                s.host_groups.clear();
                s.exact = false;
                s.refused = !previous;
                let queue = if previous { &s.prior } else { &s.asked };
                if n > 0 && queue.len() >= n && queue.iter().take(n).all(|a| a.1.is_some()) {
                    // The host will reject every move from this visit. Undo the net
                    // transfers now, including opposite moves split over several results.
                    let mut net = Groups::new();
                    for &(base, worn, delta) in queue.iter().take(n) {
                        if let Some(worn) = worn {
                            *net.entry((base, worn)).or_default() += delta;
                        }
                    }
                    s.restored = n;
                    if !previous {
                        s.pending.clear();
                    }
                    return net.into_iter().filter(|(_, d)| *d != 0).map(|((base, worn), delta)| {
                        Fix::RestoreGroup { reference: *reference, base, worn, delta }
                    }).collect();
                }
                if previous || s.closed { return Vec::new() }
                // Keep the guest's intact pre-open local inventory (copy - pending) as the
                // read-only baseline so any in-flight request the host refuses settles back
                // to it without wiping the container.
                let mut intact = BTreeMap::new();
                let bases: BTreeSet<u32> = s.copy.keys().chain(s.pending.keys()).copied().collect();
                for base in bases {
                    let orig = (s.copy.get(&base).copied().unwrap_or(0) - s.pending.get(&base).copied().unwrap_or(0)).max(0);
                    if orig > 0 {
                        intact.insert(base, orig);
                    }
                }
                s.host = Some(intact);
                Vec::new()
            }
            Loot::Result { reference, moves } => {
                let Some(s) = self.seen.get_mut(reference) else { return Vec::new() };
                let mut fixes = Vec::new();
                for &(base, asked, applied) in moves {
                    // The ordered stream answers older visits first. What they came to is the
                    // player's pockets' business, never the new visit's pending moves.
                    let previous = !s.prior.is_empty();
                    let queue = if previous { &mut s.prior } else { &mut s.asked };
                    let Some(i) = queue.iter().position(|a| a.0 == base && a.2 == asked) else { continue };
                    let worn = queue.remove(i).and_then(|a| a.1);
                    if s.restored != 0 {
                        s.restored -= 1;
                        continue;
                    }
                    if asked != applied {
                        let delta = asked - applied;
                        fixes.push(worn.map_or(Fix::Player { base, delta }, |worn| Fix::PlayerGroup { base, worn, delta }));
                    }
                    // The new visit's stock is still to come, and has this move in it. One that is
                    // here already was the older visit's, from before the move.
                    if previous && s.host.is_none() {
                        continue;
                    }
                    if let Some(worn) = worn.filter(|&w| w != Worn::PLAIN) {
                        let n = s.host_groups.entry((base, worn)).or_insert(0);
                        *n = (*n + applied).max(0);
                    }
                    // The guest's pending ask is answered: what the host did is the host's
                    // word now; what it did not is given back from the guest's pockets.
                    // Equal opposite asks have no net entry until the first answer.
                    if !previous {
                        let p = s.pending.entry(base).or_default();
                        *p -= asked;
                        if *p == 0 {
                            s.pending.remove(&base);
                        }
                    }
                    if let Some(h) = s.host.as_mut() {
                        let n = h.entry(base).or_insert(0);
                        *n = (*n + applied).max(0);
                        if *n == 0 {
                            h.remove(&base);
                        }
                    }
                }
                if s.closed {
                    if !s.waits() {
                        self.seen.remove(reference);
                    }
                } else {
                    fixes.extend(s.settle(*reference));
                }
                fixes
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAFE: u32 = 0x0010_0001;
    const CAPS: u32 = 0x0F;
    const STIMPAK: u32 = 0x0001_5169;
    const PISTOL: u32 = 0x0001_1111;

    /// A host world of a few containers.
    #[derive(Default)]
    struct World(BTreeMap<u32, BTreeMap<u32, i32>>);

    impl World {
        fn with(reference: u32, items: &[(u32, i32)]) -> World {
            let mut w = World::default();
            w.0.insert(reference, items.iter().copied().collect());
            w
        }
        fn count(&self, reference: u32, base: u32) -> i32 {
            self.0.get(&reference).and_then(|c| c.get(&base)).copied().unwrap_or(0)
        }
    }

    impl Holder for World {
        fn items(&mut self, reference: u32) -> Option<BTreeMap<u32, i32>> {
            self.0.get(&reference).cloned()
        }
        fn take(&mut self, reference: u32, base: u32, n: i32) -> i32 {
            let Some(c) = self.0.get_mut(&reference) else { return 0 };
            let have = c.get(&base).copied().unwrap_or(0);
            let t = have.min(n).max(0);
            if have - t == 0 {
                c.remove(&base);
            } else {
                c.insert(base, have - t);
            }
            t
        }
        fn put(&mut self, reference: u32, base: u32, n: i32) -> i32 {
            let Some(c) = self.0.get_mut(&reference) else { return 0 };
            *c.entry(base).or_insert(0) += n;
            n
        }
    }

    fn items(base: u32) -> bool {
        [CAPS, STIMPAK, PISTOL].contains(&base)
    }

    fn result_of(out: &[Out], guest: u8) -> Vec<(u32, i32, i32)> {
        out.iter()
            .find_map(|(g, l)| match l {
                Loot::Result { moves, .. } if *g == guest => Some(moves.clone()),
                _ => None,
            })
            .expect("a result")
    }

    fn deltas_to(out: &[Out], guest: u8) -> Vec<Move> {
        out.iter()
            .filter_map(|(g, l)| match l {
                Loot::Delta { moves, .. } if *g == guest => Some(moves.clone()),
                _ => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn every_message_round_trips_and_nothing_else_parses() {
        let all = vec![
            Loot::Open { reference: SAFE },
            Loot::Close { reference: SAFE },
            Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 120), (STIMPAK, 3)] },
            Loot::Stock { reference: SAFE, last: true, items: vec![] },
            Loot::Stock { reference: SAFE, last: false, items: vec![(PISTOL, 1)] },
            Loot::Request { reference: SAFE, moves: vec![(CAPS, -50), (STIMPAK, 2)] },
            Loot::Result { reference: SAFE, moves: vec![(CAPS, -50, -20), (STIMPAK, 2, 2), (PISTOL, -1, 0)] },
            Loot::Delta { reference: SAFE, moves: vec![(CAPS, -30), (PISTOL, 1)] },
            Loot::Refused { reference: SAFE },
            Loot::Groups { reference: SAFE, last: true, items: vec![] },
            Loot::Groups { reference: SAFE, last: false, items: vec![(PISTOL, Worn::new(Some(0.4), 0), 1), (PISTOL, Worn::new(None, 4), 2)] },
            Loot::RequestGroups { reference: SAFE, moves: vec![(PISTOL, Worn::new(Some(0.4), 4), -1), (PISTOL, Worn::PLAIN, 1)] },
        ];
        for l in all {
            let b = pack_loot(&l);
            assert_eq!(unpack_loot(&b), Some(l.clone()), "{l:?}");
            assert_eq!(unpack_loot(&b[..b.len() - 1]), None, "short: {l:?}");
            let mut long = b.clone();
            long.push(0);
            assert_eq!(unpack_loot(&long), None, "trailing bytes: {l:?}");
            assert_eq!(crate::repl::unpack_loose(&b), None);
            assert_eq!(crate::repl::unpack_carry(&b), None);
        }
        assert_eq!(unpack_loot(&[]), None);
        assert_eq!(unpack_loot(&[kind::LOOT, 99]), None, "an unknown tag");
        let groups = |worn, n| Loot::Groups { reference: SAFE, last: true, items: vec![(PISTOL, worn, n)] };
        for bad in [groups(Worn::PLAIN, 1), groups(Worn::new(None, 1), -1), groups(Worn { condition: 2.0f32.to_bits(), mods: 0 }, 1), groups(Worn { condition: 0, mods: 8 }, 1)] {
            assert_eq!(unpack_loot(&pack_loot(&bad)), None, "{bad:?}");
        }
        assert_eq!(unpack_loot(&[kind::LOOSE, 0, 1]), None, "another kind");
    }

    #[test]
    fn bad_counts_and_lists_do_not_parse() {
        for moves in [vec![(CAPS, 0)], vec![(CAPS, COUNT_MAX + 1)], vec![(CAPS, -COUNT_MAX - 1)], vec![(CAPS, i32::MIN)]] {
            for l in [Loot::Request { reference: SAFE, moves: moves.clone() }, Loot::Delta { reference: SAFE, moves }] {
                assert_eq!(unpack_loot(&pack_loot(&l)), None, "{l:?}");
            }
        }
        let too_many = vec![(CAPS, 1); MOVES_MAX + 1];
        assert_eq!(unpack_loot(&pack_loot(&Loot::Request { reference: SAFE, moves: too_many })), None);
        assert!(unpack_loot(&pack_loot(&Loot::Request { reference: SAFE, moves: vec![(CAPS, 1); MOVES_MAX] })).is_some());
        assert_eq!(unpack_loot(&pack_loot(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, -1)] })), None, "a stock holds no negative stack");
        assert_eq!(unpack_loot(&pack_loot(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 0)] })), None, "nor an empty one");
        assert_eq!(unpack_loot(&pack_loot(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 1); STOCK_MAX + 1] })), None);
        // A list that says more than the item holds.
        let mut b = pack_loot(&Loot::Request { reference: SAFE, moves: vec![(CAPS, -1)] });
        b[6] = 9;
        assert_eq!(unpack_loot(&b), None);
        // A result that applied more than asked, or the other way.
        for (asked, applied) in [(-2, -3), (-2, 1), (2, -1), (2, 3), (0, 0)] {
            assert_eq!(unpack_loot(&pack_loot(&Loot::Result { reference: SAFE, moves: vec![(CAPS, asked, applied)] })), None, "{asked} {applied}");
        }
    }

    #[test]
    fn opening_tells_the_guest_what_the_host_holds_and_a_big_one_comes_in_parts() {
        let mut w = World::with(SAFE, &[(CAPS, 200), (STIMPAK, 4)]);
        let mut s = Shared::default();
        let out = s.open(&mut w, 1, SAFE);
        assert_eq!(out, vec![(1, Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 200), (STIMPAK, 4)] })]);
        assert!(s.watching(1, SAFE) && !s.watching(2, SAFE));
        // Nothing there (not loaded): an empty stock, not an error.
        let out = s.open(&mut w, 1, 0x999);
        assert_eq!(out, vec![(1, Loot::Stock { reference: 0x999, last: true, items: vec![] })]);
        // Many stacks: several items, the last marked.
        let many: Vec<(u32, i32)> = (0..250u32).map(|i| (0x1000 + i, 1)).collect();
        w.0.insert(0x50, many.iter().copied().collect());
        let out = s.open(&mut w, 2, 0x50);
        assert_eq!(out.len(), 3);
        assert!(matches!(&out[0].1, Loot::Stock { last: false, items, .. } if items.len() == STOCK_MAX));
        assert!(matches!(&out[2].1, Loot::Stock { last: true, items, .. } if items.len() == 50));
        // The guest rebuilds it whole.
        let mut g = Guest::default();
        g.open(0x50, BTreeMap::new());
        let mut fixes = Vec::new();
        for (_, l) in &out {
            fixes.extend(g.hear(l));
        }
        assert_eq!(fixes.len(), 250);
    }

    #[test]
    fn a_take_is_applied_and_the_other_guest_hears_of_it() {
        let mut w = World::with(SAFE, &[(CAPS, 100), (STIMPAK, 4)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -30), (STIMPAK, -1)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -30, -30), (STIMPAK, -1, -1)]);
        assert_eq!((w.count(SAFE, CAPS), w.count(SAFE, STIMPAK)), (70, 3));
        assert_eq!(deltas_to(&out, 2), vec![(CAPS, -30), (STIMPAK, -1)]);
        assert!(deltas_to(&out, 1).is_empty(), "the asker has its answer, not a delta");
        // A put goes in and shows for the other.
        let out = s.request(&mut w, 2, SAFE, &[(PISTOL, 1)], items);
        assert_eq!(result_of(&out, 2), vec![(PISTOL, 1, 1)]);
        assert_eq!(w.count(SAFE, PISTOL), 1);
        assert_eq!(deltas_to(&out, 1), vec![(PISTOL, 1)]);
    }

    #[test]
    fn two_guests_taking_the_last_item_the_first_wins_and_the_second_is_refused() {
        let mut w = World::with(SAFE, &[(STIMPAK, 1)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let first = s.request(&mut w, 2, SAFE, &[(STIMPAK, -1)], items);
        let second = s.request(&mut w, 1, SAFE, &[(STIMPAK, -1)], items);
        assert_eq!(result_of(&first, 2), vec![(STIMPAK, -1, -1)]);
        assert_eq!(result_of(&second, 1), vec![(STIMPAK, -1, 0)], "the loser's take is applied for nothing");
        assert_eq!(w.count(SAFE, STIMPAK), 0);
        // Between the two, the loser was told the item went.
        assert_eq!(deltas_to(&first, 1), vec![(STIMPAK, -1)]);
        assert!(deltas_to(&second, 2).is_empty(), "a refused take changes nothing for the others");
    }

    #[test]
    fn a_take_of_more_than_is_there_is_applied_for_what_is_there() {
        let mut w = World::with(SAFE, &[(CAPS, 5)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -60_000)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -60_000, -5)]);
        assert_eq!(w.count(SAFE, CAPS), 0);
        assert_eq!(deltas_to(&out, 2), vec![(CAPS, -5)]);
        // The same form twice in one request still cannot take more than is there.
        let mut w = World::with(SAFE, &[(CAPS, 5)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -4), (CAPS, -4)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -4, -4), (CAPS, -4, -1)]);
        assert_eq!(w.count(SAFE, CAPS), 0);
    }

    #[test]
    fn what_the_host_does_not_take_from_a_guest() {
        let mut w = World::with(SAFE, &[(CAPS, 5)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        // An unknown form, a put of one, a zero and a count past the bound: applied for 0.
        let out = s.request(&mut w, 1, SAFE, &[(0xBAD, -1), (0xBAD, 5), (CAPS, 0), (CAPS, i32::MIN), (CAPS, COUNT_MAX + 1), (CAPS, -COUNT_MAX - 1)], items);
        assert!(result_of(&out, 1).iter().all(|&(_, _, applied)| applied == 0), "{out:?}");
        assert_eq!(w.0[&SAFE], BTreeMap::from([(CAPS, 5)]), "nothing moved");
        assert!(w.0[&SAFE].keys().all(|&b| items(b)), "no unknown form in it");
        // A guest that did not open it, or opened another: refused whole, others unbothered.
        s.open(&mut w, 2, SAFE);
        let out = s.request(&mut w, 3, SAFE, &[(CAPS, -5)], items);
        assert_eq!(result_of(&out, 3), vec![(CAPS, -5, 0)]);
        assert!(deltas_to(&out, 2).is_empty());
        assert_eq!(w.count(SAFE, CAPS), 5);
        // A reference the host does not hold: nothing to take.
        s.open(&mut w, 1, 0x777);
        let out = s.request(&mut w, 1, 0x777, &[(CAPS, -1)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -1, 0)]);
        // Closed: no more requests count.
        s.close(1, SAFE);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -1)], items);
        assert_eq!(result_of(&out, 1), vec![(CAPS, -1, 0)]);
        assert_eq!(w.count(SAFE, CAPS), 5);
        // A refused open leaves the guest watching nothing, told the open was refused.
        let out = s.refuse_open(2, SAFE);
        assert_eq!(out, vec![(2, Loot::Refused { reference: SAFE })]);
        assert!(!s.watching(2, SAFE));
    }

    #[test]
    fn the_hosts_own_takes_reach_the_guests_and_come_before_a_late_request() {
        let mut w = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        // The host's player took 7 (not through a request): the sweep tells the guest.
        w.take(SAFE, CAPS, 7);
        let out = s.sweep(&mut w);
        assert_eq!(out, vec![(1, Loot::Delta { reference: SAFE, moves: vec![(CAPS, -7)] })]);
        assert!(s.sweep(&mut w).is_empty(), "told once");
        // And a take before a sweep: its request meets what is there now, and the change is
        // told before the answer.
        w.take(SAFE, CAPS, 2);
        let out = s.request(&mut w, 1, SAFE, &[(CAPS, -5)], items);
        assert_eq!(out[0], (1, Loot::Delta { reference: SAFE, moves: vec![(CAPS, -2)] }));
        assert_eq!(result_of(&out, 1), vec![(CAPS, -5, -1)]);
        assert_eq!(w.count(SAFE, CAPS), 0);
        // A container that is gone from the host's world: the guests see it empty, once.
        w.0.remove(&SAFE);
        assert_eq!(s.sweep(&mut w), vec![(1, Loot::Stock { reference: SAFE, last: true, items: vec![] })]);
        assert_eq!(s.watched().count(), 0);
        assert!(s.sweep(&mut w).is_empty());
    }

    #[test]
    fn a_refused_request_gives_everything_back_and_changes_nothing() {
        let mut w = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        let out = s.refuse(1, SAFE, &[(CAPS, -4), (PISTOL, 1), (CAPS, 0)]);
        assert_eq!(out, vec![(1, Loot::Result { reference: SAFE, moves: vec![(CAPS, -4, 0), (PISTOL, 1, 0)] })]);
        assert_eq!(w.count(SAFE, CAPS), 10);
        assert!(s.sweep(&mut w).is_empty(), "nothing changed for anyone");
        // And the guest that was refused takes its items back out of its pockets.
        let mut g = Guest::default();
        g.open(SAFE, BTreeMap::from([(CAPS, 10)]));
        g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 10)] });
        g.frame(SAFE, &BTreeMap::from([(CAPS, 6)]));
        let Loot::Result { moves, .. } = &out[0].1 else { unreachable!() };
        let fixes = g.hear(&Loot::Result { reference: SAFE, moves: vec![moves[0]] });
        assert_eq!(fixes, vec![Fix::Player { base: CAPS, delta: -4 }, Fix::Container { reference: SAFE, base: CAPS, to: 10 }]);
    }

    #[test]
    fn a_guest_that_leaves_looks_at_nothing() {
        let mut w = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        s.open(&mut w, 1, SAFE);
        s.open(&mut w, 2, SAFE);
        s.forget(1);
        assert!(!s.watching(1, SAFE) && s.watching(2, SAFE));
        s.forget(2);
        assert_eq!(s.watched().count(), 0);
    }

    /// A host that knows its units' condition and mods.
    struct Exact(Groups);

    impl Holder for Exact {
        fn items(&mut self, _: u32) -> Option<BTreeMap<u32, i32>> {
            Some(counts(&self.0))
        }
        fn take(&mut self, reference: u32, base: u32, n: i32) -> i32 {
            let Some(worn) = self.0.keys().find(|k| k.0 == base).map(|k| k.1) else { return 0 };
            self.take_group(reference, base, worn, n)
        }
        fn put(&mut self, reference: u32, base: u32, n: i32) -> i32 {
            self.put_group(reference, base, Worn::PLAIN, n)
        }
        fn groups(&mut self, _: u32) -> Option<Groups> {
            Some(self.0.clone())
        }
        fn take_group(&mut self, _: u32, base: u32, worn: Worn, n: i32) -> i32 {
            let have = self.0.get(&(base, worn)).copied().unwrap_or(0);
            let t = have.min(n);
            self.0.insert((base, worn), have - t);
            self.0.retain(|_, n| *n > 0);
            t
        }
        fn put_group(&mut self, _: u32, base: u32, worn: Worn, n: i32) -> i32 {
            *self.0.entry((base, worn)).or_insert(0) += n;
            n
        }
    }

    fn counts(groups: &Groups) -> BTreeMap<u32, i32> {
        let mut all = BTreeMap::new();
        for (&(base, _), &n) in groups {
            *all.entry(base).or_insert(0) += n;
        }
        all
    }

    #[test]
    fn a_guest_sees_and_takes_the_very_units() {
        let (worn, modded) = (Worn::new(Some(0.4), 0), Worn::new(None, 4));
        let all = Groups::from([((CAPS, Worn::PLAIN), 9), ((PISTOL, worn), 1), ((PISTOL, modded), 1)]);
        let mut host = Exact(all.clone());
        let mut shared = Shared::default();
        let mut guests: BTreeMap<u8, Guest> = [1, 2].map(|g| (g, Guest::default())).into();
        fn hears(guests: &mut BTreeMap<u8, Guest>, out: Vec<Out>) -> Vec<(u8, Fix)> {
            let mut fixes = Vec::new();
            for (to, l) in out {
                let g = guests.get_mut(&to).unwrap();
                fixes.extend(g.hear(&l).into_iter().filter(|f| !matches!(f, Fix::Container { .. })).map(|f| (to, f)));
                if let Some(copy) = g.groups(SAFE) {
                    g.wrote(SAFE, &counts(&copy));
                    g.wrote_groups(SAFE, copy);
                }
            }
            fixes
        }
        for id in [1, 2] {
            guests.get_mut(&id).unwrap().open(SAFE, BTreeMap::from([(PISTOL, 2)]));
            let out = shared.open(&mut host, id, SAFE);
            assert!(hears(&mut guests, out).is_empty());
            assert_eq!(guests[&id].groups(SAFE), Some(all.clone()), "as the host has it");
        }
        // Both take the modded one: it is asked for by name, the first gets it, the second gives it back.
        let mut left = all.clone();
        left.remove(&(PISTOL, modded));
        let ask = Loot::RequestGroups { reference: SAFE, moves: vec![(PISTOL, modded, -1)] };
        for id in [1, 2] {
            assert_eq!(guests.get_mut(&id).unwrap().frame_groups(SAFE, &counts(&left), &left), vec![ask.clone()]);
        }
        for (id, fixes) in [(1, vec![]), (2, vec![(2, Fix::PlayerGroup { base: PISTOL, worn: modded, delta: -1 })])] {
            let out = shared.request_groups(&mut host, id, SAFE, &[(PISTOL, modded, -1)], items);
            assert_eq!(hears(&mut guests, out), fixes);
            assert_eq!(host.0, left, "the worn one stays");
            assert_eq!(guests[&id].groups(SAFE), Some(left.clone()));
        }
        // One puts it back in: it is there as it was, for the other too.
        assert_eq!(guests.get_mut(&1).unwrap().frame_groups(SAFE, &counts(&all), &all), vec![Loot::RequestGroups { reference: SAFE, moves: vec![(PISTOL, modded, 1)] }]);
        let out = shared.request_groups(&mut host, 1, SAFE, &[(PISTOL, modded, 1)], items);
        assert!(hears(&mut guests, out).is_empty());
        assert_eq!(guests[&2].groups(SAFE), Some(all.clone()));
        // Plain is an exact choice too.
        let mut fewer = all.clone();
        fewer.insert((CAPS, Worn::PLAIN), 4);
        assert_eq!(guests.get_mut(&1).unwrap().frame_groups(SAFE, &counts(&fewer), &fewer), vec![Loot::RequestGroups { reference: SAFE, moves: vec![(CAPS, Worn::PLAIN, -5)] }]);
        // The host's own repair changes no count, and is told all the same.
        host.0.remove(&(PISTOL, worn));
        host.0.insert((PISTOL, Worn::new(Some(0.9), 0)), 1);
        let out = shared.sweep(&mut host);
        assert!(out.iter().all(|(_, l)| matches!(l, Loot::Groups { .. })) && out.len() == 2, "{out:?}");
        assert!(shared.sweep(&mut host).is_empty());
    }

    #[test]
    fn a_host_take_and_guest_put_of_the_same_group_do_not_hide_the_plain_unit() {
        let modded = Worn::new(None, 4);
        let original = Groups::from([((PISTOL, Worn::PLAIN), 1), ((PISTOL, modded), 1)]);
        let mut host = Exact(original.clone());
        let mut shared = Shared::default();
        let mut guest = Guest::default();
        guest.open(SAFE, counts(&original));
        guest.wrote_groups(SAFE, original.clone());
        for (_, msg) in shared.open(&mut host, 1, SAFE) {
            guest.hear(&msg);
        }
        let mut copy = original.clone();
        copy.insert((PISTOL, modded), 2);
        let ask = guest.frame_groups(SAFE, &counts(&copy), &copy);
        let [Loot::RequestGroups { moves, .. }] = ask.as_slice() else { panic!() };
        assert_eq!(host.take_group(SAFE, PISTOL, modded, 1), 1);
        for (_, msg) in shared.request_groups(&mut host, 1, SAFE, moves, items) {
            guest.hear(&msg);
        }
        assert_eq!(host.0, original);
        assert_eq!(guest.groups(SAFE), Some(original));
        assert!(shared.sweep(&mut host).is_empty());
    }

    #[test]
    fn an_early_or_stale_plain_take_cannot_consume_a_replacement() {
        let plain = Groups::from([((PISTOL, Worn::PLAIN), 1)]);
        let replacement = Groups::from([((PISTOL, Worn::new(Some(0.3), 4)), 1)]);
        for early in [true, false] {
            let mut g = Guest::default();
            let mut h = Exact(plain.clone());
            let mut shared = Shared::default();
            g.set_early_groups(early);
            g.open(SAFE, counts(&plain));
            g.wrote_groups(SAFE, plain.clone());
            let stock = shared.open(&mut h, 1, SAFE);
            if !early {
                for (_, l) in stock { g.hear(&l); }
            }
            h.0 = replacement.clone();
            let requests = g.frame_groups(SAFE, &BTreeMap::new(), &Groups::new());
            let [Loot::RequestGroups { moves, .. }] = requests.as_slice() else { panic!("{requests:?}") };
            assert_eq!(moves, &[(PISTOL, Worn::PLAIN, -1)]);
            let out = shared.request_groups(&mut h, 1, SAFE, moves, items);
            assert_eq!(result_of(&out, 1), [(PISTOL, -1, 0)]);
            assert_eq!(h.0, replacement);
        }
    }

    #[test]
    fn opposing_moves_stay_pending_individually_until_answered() {
        let worn = Worn::new(Some(0.2), 2);
        let one = Groups::from([((PISTOL, worn), 1)]);
        let mut g = Guest::default();
        g.open(SAFE, counts(&one));
        g.wrote_groups(SAFE, one.clone());
        g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(PISTOL, 1)] });
        g.hear(&Loot::Groups { reference: SAFE, last: true, items: vec![(PISTOL, worn, 1)] });
        assert_eq!(g.frame_groups(SAFE, &BTreeMap::new(), &Groups::new()).len(), 1);
        assert_eq!(g.frame_groups(SAFE, &counts(&one), &one).len(), 1);
        assert!(g.hear(&Loot::Result { reference: SAFE, moves: vec![(PISTOL, -1, -1)] }).is_empty());
        assert_eq!(g.groups(SAFE), Some(one.clone()));
        assert!(g.hear(&Loot::Result { reference: SAFE, moves: vec![(PISTOL, 1, 1)] }).is_empty());
        assert_eq!(g.groups(SAFE), Some(one));
    }

    #[test]
    fn a_late_refusal_names_the_unit_from_the_previous_visit() {
        let mut g = Guest::default();
        g.set_early_groups(true);
        for mods in [1, 2] {
            let one = Groups::from([((PISTOL, Worn::new(None, mods)), 1)]);
            g.open(SAFE, counts(&one));
            g.wrote_groups(SAFE, one);
            assert_eq!(g.frame_groups(SAFE, &BTreeMap::new(), &Groups::new()).len(), 1);
            g.close(SAFE);
        }
        for mods in [1, 2] {
            assert_eq!(g.hear(&Loot::Result { reference: SAFE, moves: vec![(PISTOL, -1, 0)] }),
                [Fix::PlayerGroup { base: PISTOL, worn: Worn::new(None, mods), delta: -1 }]);
        }
        assert!(!g.knows(SAFE));
    }

    #[test]
    fn a_late_refused_open_does_not_silence_the_next_visit() {
        for moved in [false, true] {
            let mut g = Guest::default();
            g.set_early_groups(true);
            let worn = Worn::new(Some(0.4), 1);
            let one = Groups::from([((PISTOL, worn), 1)]);
            g.open(SAFE, counts(&one));
            g.wrote_groups(SAFE, one.clone());
            if moved {
                assert_eq!(g.frame_groups(SAFE, &BTreeMap::new(), &Groups::new()).len(), 1);
            }
            g.close(SAFE);
            g.open(SAFE, BTreeMap::new());
            let fixes = g.hear(&Loot::Refused { reference: SAFE });
            if moved {
                assert_eq!(fixes, [Fix::RestoreGroup { reference: SAFE, base: PISTOL, worn, delta: -1 }]);
                assert!(g.hear(&Loot::Result { reference: SAFE, moves: vec![(PISTOL, -1, 0)] }).is_empty());
            } else {
                assert!(fixes.is_empty());
            }
            g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(PISTOL, 1)] });
            g.hear(&Loot::Groups { reference: SAFE, last: true, items: vec![(PISTOL, worn, 1)] });
            assert_eq!(g.groups(SAFE), Some(one.clone()));
            g.wrote_groups(SAFE, one);
            assert_eq!(g.frame_groups(SAFE, &BTreeMap::new(), &Groups::new()),
                [Loot::RequestGroups { reference: SAFE, moves: vec![(PISTOL, worn, -1)] }]);
            assert_eq!(g.close(SAFE), Some(Loot::Close { reference: SAFE }));
            assert!(g.opening.is_empty());
        }
    }

    /// Take, close and open again before the host's first word: that word is from before the take.
    #[test]
    fn a_reopened_view_that_hears_the_older_stock_loses_what_was_taken_since() {
        let mut g = Guest::default();
        g.open(SAFE, BTreeMap::from([(PISTOL, 1)]));
        assert_eq!(g.frame(SAFE, &BTreeMap::new()).len(), 1);
        g.close(SAFE);
        g.open(SAFE, BTreeMap::new());
        let fix = |to| vec![Fix::Container { reference: SAFE, base: PISTOL, to }];
        assert_eq!(g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(PISTOL, 1)] }), fix(1));
        assert_eq!(g.hear(&Loot::Result { reference: SAFE, moves: vec![(PISTOL, -1, -1)] }), fix(0));
        assert!(g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![] }).is_empty());
    }

    /// A host from before [`Loot::Groups`]: nothing it does not know is ever sent to it.
    #[test]
    fn a_host_that_tells_counts_alone_is_asked_by_count() {
        let mut g = Guest::default();
        let (worn, mut copy) = ((PISTOL, Worn::new(Some(0.4), 0)), Groups::new());
        copy.insert(worn, 2);
        g.open(SAFE, counts(&copy));
        g.wrote_groups(SAFE, copy.clone());
        g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(PISTOL, 2)] });
        assert_eq!(g.groups(SAFE), None);
        copy.insert(worn, 1);
        assert_eq!(g.frame_groups(SAFE, &counts(&copy), &copy), vec![Loot::Request { reference: SAFE, moves: vec![(PISTOL, -1)] }]);
        assert_eq!(g.hear(&Loot::Result { reference: SAFE, moves: vec![(PISTOL, -1, 0)] })[0], Fix::Player { base: PISTOL, delta: -1 });
    }

    /// A guest's two copies as the game keeps them, followed by [`Fix`]es.
    #[derive(Default)]
    struct Pockets {
        container: BTreeMap<u32, i32>,
        player: BTreeMap<u32, i32>,
    }

    impl Pockets {
        fn apply(&mut self, fixes: &[Fix]) {
            for f in fixes {
                match *f {
                    Fix::Container { to, base, .. } => {
                        if to > 0 {
                            self.container.insert(base, to);
                        } else {
                            self.container.remove(&base);
                        }
                    }
                    Fix::Player { base, delta } => {
                        let n = (self.player.get(&base).copied().unwrap_or(0) + delta).max(0);
                        if n > 0 {
                            self.player.insert(base, n);
                        } else {
                            self.player.remove(&base);
                        }
                    }
                    Fix::PlayerGroup { .. } | Fix::RestoreGroup { .. } => panic!("this host tells the counts alone"),
                }
            }
        }
        /// What the player's menu does: move `n` of `base` out of the container (a take).
        fn take(&mut self, base: u32, n: i32) {
            let have = self.container.get(&base).copied().unwrap_or(0);
            let t = have.min(n);
            if t <= 0 {
                return;
            }
            if have == t {
                self.container.remove(&base);
            } else {
                self.container.insert(base, have - t);
            }
            *self.player.entry(base).or_insert(0) += t;
        }
    }

    /// Send what `guest` asked, deliver the host's answers back to every guest, run each
    /// side's fixes.
    struct Table {
        host: World,
        shared: Shared,
        guests: BTreeMap<u8, (Guest, Pockets)>,
    }

    impl Table {
        fn new(items: &[(u32, i32)], players: &[u8]) -> Table {
            let mut t = Table { host: World::with(SAFE, items), shared: Shared::default(), guests: BTreeMap::new() };
            for &p in players {
                // A guest's own game holds its own, different copy of the safe.
                let (mut g, mut k) = (Guest::default(), Pockets::default());
                k.container = BTreeMap::from([(CAPS, 999)]);
                let open = g.open(SAFE, k.container.clone());
                assert_eq!(open, Loot::Open { reference: SAFE });
                t.guests.insert(p, (g, k));
                let out = t.shared.open(&mut t.host, p, SAFE);
                t.deliver(out);
            }
            t
        }
        fn deliver(&mut self, out: Vec<Out>) {
            for (to, l) in out {
                let (g, k) = self.guests.get_mut(&to).unwrap();
                let fixes = g.hear(&l);
                k.apply(&fixes);
                g.wrote(SAFE, &k.container);
            }
        }
        /// The guest's menu moved items; its frame sends the asks.
        fn ask(&mut self, p: u8) -> Vec<Loot> {
            let (g, k) = self.guests.get_mut(&p).unwrap();
            g.frame(SAFE, &k.container)
        }
        fn host_decides(&mut self, p: u8, asks: Vec<Loot>) -> Vec<Out> {
            let mut out = Vec::new();
            for l in asks {
                let Loot::Request { reference, moves } = l else { panic!("a request") };
                out.extend(self.shared.request(&mut self.host, p, reference, &moves, items));
            }
            out
        }
    }

    #[test]
    fn a_guest_sees_the_hosts_contents_and_a_take_stays_taken() {
        let mut t = Table::new(&[(CAPS, 100), (STIMPAK, 2)], &[1]);
        // Its own different copy gave way to the host's.
        assert_eq!(t.guests[&1].1.container, BTreeMap::from([(CAPS, 100), (STIMPAK, 2)]));
        t.guests.get_mut(&1).unwrap().1.take(CAPS, 40);
        let asks = t.ask(1);
        assert_eq!(asks, vec![Loot::Request { reference: SAFE, moves: vec![(CAPS, -40)] }]);
        let out = t.host_decides(1, asks);
        t.deliver(out);
        let (_, k) = &t.guests[&1];
        assert_eq!(k.player, BTreeMap::from([(CAPS, 40)]));
        assert_eq!(k.container, BTreeMap::from([(CAPS, 60), (STIMPAK, 2)]));
        assert_eq!(t.host.count(SAFE, CAPS), 60);
        assert!(t.ask(1).is_empty(), "an answered take asks for nothing more");
    }

    #[test]
    fn the_loser_of_a_race_gives_the_item_back_and_nothing_is_doubled() {
        let mut t = Table::new(&[(STIMPAK, 1)], &[1, 2]);
        // Both menus show the one stimpak and both players take it before hearing of the other.
        t.guests.get_mut(&1).unwrap().1.take(STIMPAK, 1);
        t.guests.get_mut(&2).unwrap().1.take(STIMPAK, 1);
        let (a1, a2) = (t.ask(1), t.ask(2));
        // Guest 2's request reaches the host first.
        let out2 = t.host_decides(2, a2);
        let out1 = t.host_decides(1, a1);
        t.deliver(out2);
        t.deliver(out1);
        let total = |t: &Table| t.guests.values().map(|(_, k)| k.player.get(&STIMPAK).copied().unwrap_or(0)).sum::<i32>();
        assert_eq!(t.guests[&2].1.player.get(&STIMPAK), Some(&1), "the first request won");
        assert_eq!(t.guests[&1].1.player.get(&STIMPAK), None, "the loser gave it back");
        assert_eq!(total(&t) + t.host.count(SAFE, STIMPAK), 1, "one item in the world, once");
        for (_, k) in t.guests.values() {
            assert!(k.container.is_empty(), "both menus show it gone");
        }
        assert!(t.ask(1).is_empty() && t.ask(2).is_empty(), "the corrections are not taken for moves");
    }

    #[test]
    fn a_guests_put_and_the_hosts_own_take_both_show_in_an_open_menu() {
        let mut t = Table::new(&[(CAPS, 10)], &[1, 2]);
        // Guest 1 puts a pistol in: moved at once in its copy, the host adds it, guest 2 sees it.
        {
            let k = &mut t.guests.get_mut(&1).unwrap().1;
            k.container.insert(PISTOL, 1);
        }
        let asks = t.ask(1);
        let out = t.host_decides(1, asks);
        t.deliver(out);
        assert_eq!(t.host.count(SAFE, PISTOL), 1);
        assert_eq!(t.guests[&2].1.container.get(&PISTOL), Some(&1));
        // The host's own player takes the caps; both open menus follow.
        t.host.take(SAFE, CAPS, 10);
        let out = t.shared.sweep(&mut t.host);
        t.deliver(out);
        for (_, k) in t.guests.values() {
            assert_eq!(k.container, BTreeMap::from([(PISTOL, 1)]));
        }
    }

    #[test]
    fn a_take_made_before_the_stock_arrives_is_still_decided_by_the_host() {
        // The guest's menu opens on its own copy (999 caps) and the player takes 5 at once.
        let mut host = World::with(SAFE, &[(CAPS, 3)]);
        let mut shared = Shared::default();
        let mut g = Guest::default();
        let mut k = Pockets { container: BTreeMap::from([(CAPS, 999)]), ..Pockets::default() };
        g.open(SAFE, k.container.clone());
        k.take(CAPS, 5);
        let asks = g.frame(SAFE, &k.container);
        // The host hears the open, then the take (the stream is ordered).
        let mut out = shared.open(&mut host, 1, SAFE);
        for l in asks {
            let Loot::Request { reference, moves } = l else { panic!() };
            out.extend(shared.request(&mut host, 1, reference, &moves, items));
        }
        for (_, l) in out {
            let fixes = g.hear(&l);
            k.apply(&fixes);
            g.wrote(SAFE, &k.container);
        }
        assert_eq!(host.count(SAFE, CAPS), 0);
        assert_eq!(k.player.get(&CAPS), Some(&3), "5 asked, 3 there: the guest keeps 3, not 5");
        assert!(k.container.is_empty());
    }

    #[test]
    fn closing_waits_for_the_answers_and_a_stock_for_a_closed_menu_is_ignored() {
        let mut g = Guest::default();
        let mut k = Pockets::default();
        g.open(SAFE, BTreeMap::from([(CAPS, 4)]));
        g.hear(&Loot::Stock { reference: SAFE, last: true, items: vec![(CAPS, 4)] });
        k.container = BTreeMap::from([(CAPS, 4)]);
        g.wrote(SAFE, &k.container);
        k.take(CAPS, 4);
        let asks = g.frame(SAFE, &k.container);
        assert_eq!(asks.len(), 1);
        assert_eq!(g.close(SAFE), Some(Loot::Close { reference: SAFE }));
        assert!(g.knows(SAFE), "an ask is still unanswered");
        assert_eq!(g.open_ones().count(), 0);
        assert!(g.frame(SAFE, &BTreeMap::new()).is_empty(), "a closed menu asks no more");
        assert!(g.hear(&Loot::Delta { reference: SAFE, moves: vec![(CAPS, 1)] }).is_empty());
        // The host refused the take: the guest still gives it back after closing.
        let fixes = g.hear(&Loot::Result { reference: SAFE, moves: vec![(CAPS, -4, 0)] });
        assert_eq!(fixes, vec![Fix::Player { base: CAPS, delta: -4 }]);
        assert!(!g.knows(SAFE), "nothing left to answer");
        assert_eq!(g.close(SAFE), None);
        // A container it never opened: no word of the host's changes anything.
        assert!(g.hear(&Loot::Stock { reference: 0x5, last: true, items: vec![(CAPS, 9)] }).is_empty());
        assert!(g.hear(&Loot::Result { reference: 0x5, moves: vec![(CAPS, -1, 0)] }).is_empty());
        assert!(g.hear(&Loot::Refused { reference: 0x5 }).is_empty());
    }

    #[test]
    fn a_refused_open_leaves_the_guests_copy_intact_and_read_only() {
        let mut s = Shared::default();
        let mut g = Guest::default();
        let mut k = Pockets { container: BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]), player: BTreeMap::from([(PISTOL, 3)]) };
        assert_eq!(g.open(SAFE, k.container.clone()), Loot::Open { reference: SAFE });
        let refused = s.refuse_open(1, SAFE);
        assert_eq!(refused, vec![(1, Loot::Refused { reference: SAFE })]);
        // Refusal does NOT wipe the local container.
        assert!(g.hear(&refused[0].1).is_empty(), "local copy stays intact");
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]));
        // Any take attempt while refused sends nothing to the host and is reverted locally.
        k.take(CAPS, 10);
        assert!(g.frame(SAFE, &k.container).is_empty(), "refused open sends no requests");
        let fixes = g.revert_refused(SAFE, &k.container);
        k.apply(&fixes);
        g.wrote(SAFE, &k.container);
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]));
        assert_eq!(k.player, BTreeMap::from([(PISTOL, 3)]));
        // Any put attempt while refused is also reverted locally.
        k.player.insert(PISTOL, 2);
        k.container.insert(PISTOL, 1);
        assert!(g.frame(SAFE, &k.container).is_empty());
        let fixes = g.revert_refused(SAFE, &k.container);
        k.apply(&fixes);
        g.wrote(SAFE, &k.container);
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50), (STIMPAK, 2)]));
        assert_eq!(k.player, BTreeMap::from([(PISTOL, 3)]));
        // Closing cleans up with no Close on the wire, and a later re-open can succeed.
        assert_eq!(g.close(SAFE), None);
        assert!(!g.knows(SAFE));
        assert_eq!(g.open(SAFE, k.container.clone()), Loot::Open { reference: SAFE });
        let mut host = World::with(SAFE, &[(CAPS, 10)]);
        let stock = s.open(&mut host, 1, SAFE);
        for (_, l) in &stock {
            let fixes = g.hear(l);
            k.apply(&fixes);
            g.wrote(SAFE, &k.container);
        }
        assert_eq!(k.container, BTreeMap::from([(CAPS, 10)]), "accepted re-open syncs normally");
    }

    #[test]
    fn a_take_before_refused_open_arrives_reverts_to_the_intact_local_copy() {
        let mut host = World::with(SAFE, &[(CAPS, 10)]);
        let mut s = Shared::default();
        let mut g = Guest::default();
        let mut k = Pockets { container: BTreeMap::from([(CAPS, 50)]), player: BTreeMap::new() };
        g.open(SAFE, k.container.clone());
        // Guest takes 5 caps before hearing Refused.
        k.take(CAPS, 5);
        let asks = g.frame(SAFE, &k.container);
        assert_eq!(asks, vec![Loot::Request { reference: SAFE, moves: vec![(CAPS, -5)] }]);
        // Host refuses the open, then refuses the in-flight request (guest is not watching).
        let mut out = s.refuse_open(1, SAFE);
        let Loot::Request { reference, moves } = &asks[0] else { panic!() };
        out.extend(s.request(&mut host, 1, *reference, moves, items));
        for (_, l) in &out {
            let fixes = g.hear(l);
            k.apply(&fixes);
            g.wrote(SAFE, &k.container);
        }
        assert_eq!(k.container, BTreeMap::from([(CAPS, 50)]), "container restored to intact local copy");
        assert!(k.player.is_empty(), "taken caps returned from pockets");
        assert_eq!(host.count(SAFE, CAPS), 10, "host untouched");
    }

    #[test]
    fn a_large_stack_does_not_drop_the_stock_or_delta_beside_it() {
        let worn = Worn::new(Some(0.5), 2);
        let all = Groups::from([((CAPS, Worn::PLAIN), 70_000), ((PISTOL, worn), 70_001), ((STIMPAK, Worn::PLAIN), 1)]);
        let mut host = Exact(all.clone());
        let mut shared = Shared::default();
        let mut guest = Guest::default();
        guest.open(SAFE, BTreeMap::new());
        let deliver = |guest: &mut Guest, out: Vec<Out>| {
            for (_, msg) in out {
                let decoded = unpack_loot(&pack_loot(&msg)).expect("wire-valid host message");
                guest.hear(&decoded);
            }
        };
        deliver(&mut guest, shared.open(&mut host, 1, SAFE));
        assert_eq!(guest.groups(SAFE), Some(all));
        host.0.clear();
        deliver(&mut guest, shared.sweep(&mut host));
        assert_eq!(guest.groups(SAFE), Some(Groups::new()));
    }

    #[test]
    fn guest_puts_are_capped_per_request_without_losing_larger_stacks() {
        // Forged request with MOVES_MAX moves of COUNT_MAX each: host caps total to PUT_MAX.
        let mut host = World::with(SAFE, &[]);
        let mut s = Shared::default();
        s.open(&mut host, 1, SAFE);
        let forged = vec![(CAPS, COUNT_MAX); MOVES_MAX];
        let out = s.request(&mut host, 1, SAFE, &forged, items);
        assert_eq!(host.count(SAFE, CAPS), PUT_MAX, "total put capped to PUT_MAX per request");
        let res = result_of(&out, 1);
        assert_eq!(res[0], (CAPS, COUNT_MAX, PUT_MAX));
        assert!(res[1..].iter().all(|&(_, _, applied)| applied == 0));
        // Legitimate larger stack (2,500 caps) put by a guest: host accepts PUT_MAX and returns
        // the excess to the guest's pockets so nothing is silently lost.
        let mut t = Table::new(&[], &[1]);
        {
            let k = &mut t.guests.get_mut(&1).unwrap().1;
            k.container.insert(CAPS, 2_500);
        }
        let asks = t.ask(1);
        let out = t.host_decides(1, asks);
        t.deliver(out);
        let (_, k) = &t.guests[&1];
        assert_eq!(t.host.count(SAFE, CAPS), PUT_MAX);
        assert_eq!(k.container.get(&CAPS), Some(&PUT_MAX));
        assert_eq!(k.player.get(&CAPS), Some(&(2_500 - PUT_MAX)), "excess returned to pockets");
        assert_eq!(k.container.get(&CAPS).copied().unwrap_or(0) + k.player.get(&CAPS).copied().unwrap_or(0), 2_500, "zero silent loss");
        // Even a stack larger than COUNT_MAX (70,000 caps) is split into wire-valid steps and
        // loses nothing.
        let mut t2 = Table::new(&[], &[1]);
        {
            let k = &mut t2.guests.get_mut(&1).unwrap().1;
            k.container.insert(CAPS, 70_000);
        }
        let asks = t2.ask(1);
        assert!(asks.iter().all(|l| unpack_loot(&pack_loot(l)).is_some()), "every split request is wire-valid");
        let out = t2.host_decides(1, asks);
        t2.deliver(out);
        let (_, k2) = &t2.guests[&1];
        assert_eq!(t2.host.count(SAFE, CAPS), PUT_MAX);
        assert_eq!(k2.container.get(&CAPS).copied().unwrap_or(0) + k2.player.get(&CAPS).copied().unwrap_or(0), 70_000, "zero silent loss past COUNT_MAX");
        // Takes are NOT capped by PUT_MAX: taking 5,000 caps that are actually in the host's
        // container still succeeds in full.
        let mut t3 = Table::new(&[(CAPS, 5_000)], &[1]);
        t3.guests.get_mut(&1).unwrap().1.take(CAPS, 5_000);
        let asks = t3.ask(1);
        let out = t3.host_decides(1, asks);
        t3.deliver(out);
        assert_eq!(t3.host.count(SAFE, CAPS), 0);
        assert_eq!(t3.guests[&1].1.player.get(&CAPS), Some(&5_000));
    }
}
