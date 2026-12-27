//! What an actor did, on an optional negotiated lane (`docs/design/coop-net-core.md`,
//! feature `6398` revision `1`; `docs/design/coop-anim-sync.md`): the detail of an attack
//! or a reload that the core pose and state records only count or do not say, so a copy of
//! the actor on another screen plays the same clip.
//!
//! - [`Act`]: who did it ([`Who`]), its count, and what it was ([`What`]). An attack's count
//!   is the one the actor's pose (`crate::repl::ActorPose::attacks`) or state
//!   (`crate::net::PlayerState::attacks`) carries, which ties the two together. A peer
//!   without the lane still plays an attack for each new count, as a plain one.
//! - [`encode`] / [`decode`]: a packet's body, inside the kind 32 envelope: how many acts,
//!   then each act's tag, the length of what follows, and that. A tag this build does not
//!   know is skipped by its length, so a new kind of act needs no new revision.
//! - [`Receiver`]: each act once. The packets are unreliable and each goes
//!   [`crate::net::COPIES`] times.
//! - [`check`]: the host's check on a guest's packet. A guest tells only its own player's
//!   attacks, limp and knockdowns. Player knockdowns travel separately on feature 5983.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::guard::Rate;
use crate::item_use::{newer, RESYNC};
use crate::net::{attack, Place, COPIES, MAX_GUESTS};
use crate::repl::PoseBone;

/// Whose act it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Who {
    /// One of the host's NPCs, by its reference.
    Npc(u32),
    /// A player, by its id.
    Player(u8),
}

/// A swing's attack group and form, so that every game plays the same clip of a combo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Swing {
    /// The attack group: [`Swing::OWN`], [`Swing::RIGHT`], [`Swing::LEFT`], or 3 to
    /// [`Swing::LAST`] for Attack3 to Attack9.
    pub group: u8,
    /// Its `_b` form (else its `_a` form).
    pub form_b: bool,
}

impl Swing {
    /// The weapon's own attack group (the first swing of a run).
    pub const OWN: u8 = 0;
    pub const RIGHT: u8 = 1;
    pub const LEFT: u8 = 2;
    /// The first and last numbered groups.
    pub const FIRST: u8 = 3;
    pub const LAST: u8 = 9;
    const FORM_B: u8 = 0x80;

    fn byte(self) -> u8 {
        self.group | if self.form_b { Self::FORM_B } else { 0 }
    }

    fn of(byte: u8) -> Self {
        Self { group: byte & !Self::FORM_B, form_b: byte & Self::FORM_B != 0 }
    }
}

/// An attack: what [`attack`] kind it was, and for a swing which one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attack {
    /// One of [`attack`]'s kinds: a shot, a swing, or a power attack and its direction.
    pub kind: u8,
    /// Which swing ([`attack::SWING`] only; the default for the others).
    pub swing: Swing,
    /// Which of its attack clips in turn it began with, for an actor whose clips go in turn
    /// (a creature); 0 for the others.
    pub turn: u8,
}

impl Attack {
    /// Whether the protocol defines it: a known kind, a known group, and a swing's group
    /// and form on a swing alone.
    pub fn valid(&self) -> bool {
        self.kind <= attack::POWER_RIGHT && self.swing.group <= Swing::LAST && (self.kind == attack::SWING || self.swing == Swing::default())
    }
}

/// Where and how a knocked-down body lies in the host's game ([`What::Lies`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lie {
    /// The bone of the ragdoll's first body, a person's pelvis (game units, game space).
    pub pelvis: PoseBone,
    /// How its chest is turned, as [`PoseBone::turn`]; `None` for a skeleton without one.
    pub chest: Option<[i16; 4]>,
    /// Its ragdoll came to rest: this holds until told otherwise.
    pub at_rest: bool,
    /// Whether it lies face up, and with its left side up; `None`: not known.
    pub face_up: Option<bool>,
    pub left_up: Option<bool>,
}

/// The farthest a lying body's place may be from the origin along an axis, game units
/// [design: ten times the Mojave's width; past it a place is no place].
pub const PLACE_MAX: f32 = 4_000_000.0;

impl Lie {
    /// Its bytes: the place, two turns, the flags.
    const LEN: usize = 29;
    const AT_REST: u8 = 1;
    const HAS_CHEST: u8 = 2;
    /// The first of the two bits of a side: 0 unknown, 1 up, 2 down.
    const FACE: u8 = 2;
    const LEFT: u8 = 4;

    /// Whether the protocol defines it: a finite place in reach, and turns that are turns.
    pub fn valid(&self) -> bool {
        self.pelvis.at.iter().all(|v| v.is_finite() && v.abs() <= PLACE_MAX) && turns(self.pelvis.turn) && self.chest.is_none_or(turns)
    }

    fn write(&self, b: &mut Vec<u8>) {
        let side = |up: Option<bool>| -> u8 { up.map_or(0, |up| if up { 1 } else { 2 }) };
        b.extend(self.pelvis.at.iter().flat_map(|v| v.to_le_bytes()));
        b.extend(self.pelvis.turn.iter().chain(&self.chest.unwrap_or_default()).flat_map(|v| v.to_le_bytes()));
        b.push(u8::from(self.at_rest) | (u8::from(self.chest.is_some()) << 1) | (side(self.face_up) << Self::FACE) | (side(self.left_up) << Self::LEFT));
    }

    fn read(b: &[u8; Self::LEN]) -> Option<Self> {
        let turn = |from: usize| std::array::from_fn(|i| i16::from_le_bytes([b[from + 2 * i], b[from + 2 * i + 1]]));
        let flags = b[Self::LEN - 1];
        let side = |bit: u8| match (flags >> bit) & 3 {
            0 => Some(None),
            1 => Some(Some(true)),
            2 => Some(Some(false)),
            _ => None,
        };
        let at = std::array::from_fn(|i| f32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]]));
        let chest: [i16; 4] = turn(20);
        let has_chest = flags & Self::HAS_CHEST != 0;
        if flags >> 6 != 0 || (!has_chest && chest != [0; 4]) {
            return None;
        }
        let lie = Self { pelvis: PoseBone { at, turn: turn(12) }, chest: has_chest.then_some(chest), at_rest: flags & Self::AT_REST != 0, face_up: side(Self::FACE)?, left_up: side(Self::LEFT)? };
        lie.valid().then_some(lie)
    }
}

/// Whether four numbers are a turn as [`PoseBone::new`] writes one: a quaternion of length
/// one, but for the rounding.
fn turns(q: [i16; 4]) -> bool {
    let length = q.iter().map(|&v| (f32::from(v) / PoseBone::Q).powi(2)).sum::<f32>().sqrt();
    (length - 1.0).abs() < 0.01
}

/// [design] A knockdown numbered by its own game, across lobby changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FallId {
    pub process: u64,
    pub number: u32,
}

impl FallId {
    const LEN: usize = 12;

    pub fn local(number: u32) -> Self {
        static PROCESS: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
        Self { process: *PROCESS.get_or_init(crate::net::new_token), number }
    }

    fn write(self, b: &mut Vec<u8>) {
        b.extend_from_slice(&self.process.to_le_bytes());
        b.extend_from_slice(&self.number.to_le_bytes());
    }

    fn read(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let (process, bytes) = bytes.split_first_chunk::<8>()?;
        let (number, bytes) = bytes.split_first_chunk::<4>()?;
        Some((Self { process: u64::from_le_bytes(*process), number: u32::from_le_bytes(*number) }, bytes))
    }
}

/// What an actor did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    Attack(Attack),
    /// A reload; `round`: one more round of a weapon loaded round by round (the reload clip
    /// again, after the opening clip or the round before).
    Reload { round: bool },
    /// How it moves from now on, until told otherwise: swimming, in the air, or neither
    /// (never both).
    Moves { swimming: bool, in_air: bool },
    /// A hit reaction, for where it was hit (`GetHitLocation`'s numbering, up to
    /// [`LOCATION_LAST`]; the torso's when its guard was broken).
    Reacts { location: u8 },
    /// Whether it limps on a crippled leg from now on, until told otherwise.
    Limps { on: bool },
    /// A blow killed it: where it struck (`None`: no place), and the shove its body took, at
    /// `point` (game space) by `dv` (game units a second; zero: none).
    Dies { location: Option<u8>, point: [i32; 3], dv: [i16; 3] },
    /// A knockdown threw its body, falling or lying already, with this velocity (game units a
    /// second, game space: [`thrown`]). Whether it lies is its pose's to say.
    Thrown { velocity: [i16; 3] },
    /// Where its knocked-down body is now, falling or at rest; told as it gets up too, where
    /// it got up from. Whether it lies is its pose's to say.
    Lies(Lie),
    /// The player's own knockdown. A further shove is applied at the pelvis.
    PlayerThrow { fall: FallId, place: Place, again: bool, velocity: [i16; 3] },
    /// For a player first seen lying, or out of sight.
    PlayerRest { fall: FallId, place: Place, lie: Lie },
}

/// [design] Well above a duel's throw, finite even for an unbounded script push.
pub const PUSH_MAX: i16 = 4096;

pub fn player_throw(fall: FallId, place: Place, again: bool, v: [f32; 3]) -> Option<What> {
    if !v.iter().all(|x| x.is_finite()) {
        return None;
    }
    let velocity = v.map(|x| (x.round() as i16).clamp(-PUSH_MAX, PUSH_MAX));
    (velocity != [0; 3]).then_some(What::PlayerThrow { fall, place, again, velocity })
}

/// A knockdown's velocity as an act: whole units, held within what the wire carries (a
/// script's push has no limit).
pub fn thrown(velocity: [f32; 3]) -> What {
    // A cast from a float saturates, and takes one that is no number to 0.
    What::Thrown { velocity: velocity.map(|v| v.round() as i16) }
}

/// The last hit location, the weapon's (`BodyPart::location` in `fnv-combat`) [documented:
/// xEdit wbBodyLocationEnum; GECK wiki GetHitLocation].
pub const LOCATION_LAST: u8 = 14;
/// [`What::Dies`] of a blow that struck no place.
const NO_LOCATION: u8 = u8::MAX;

impl What {
    /// Its tag on the wire.
    pub fn tag(&self) -> u8 {
        match self {
            What::Attack(_) => 1,
            What::Reload { .. } => 2,
            What::Moves { .. } => 3,
            What::Reacts { .. } => 4,
            What::Limps { .. } => 5,
            What::Dies { .. } => 6,
            What::Thrown { .. } => 7,
            What::Lies(_) => 8,
            What::PlayerThrow { .. } => 9,
            What::PlayerRest { .. } => 10,
        }
    }

    /// How many bytes [`encode`] writes for it after whose it is and its count.
    fn bytes(&self) -> usize {
        match self {
            What::Attack(_) => 3,
            What::Reload { .. } | What::Moves { .. } | What::Reacts { .. } | What::Limps { .. } => 1,
            What::Dies { .. } => 19,
            What::Thrown { .. } => 6,
            What::Lies(_) => Lie::LEN,
            What::PlayerThrow { .. } => FallId::LEN + 12,
            What::PlayerRest { .. } => FallId::LEN + 5 + Lie::LEN,
        }
    }
}

/// One act of one actor: its `count`th of that kind (wrapping).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Act {
    pub who: Who,
    pub count: u16,
    pub what: What,
}

impl Act {
    pub(crate) fn fall(&self) -> Option<FallId> {
        match self.what {
            What::PlayerThrow { fall, .. } | What::PlayerRest { fall, .. } => Some(fall),
            _ => None,
        }
    }

    fn valid_fall(&self) -> bool {
        matches!(self.who, Who::Player(p) if usize::from(p) <= MAX_GUESTS)
            && self.fall().is_some_and(|f| f.process != 0 && f.number != 0)
            && match self.what {
                What::PlayerThrow { velocity, .. } => velocity != [0; 3] && velocity.iter().all(|v| (-PUSH_MAX..=PUSH_MAX).contains(v)),
                What::PlayerRest { lie, .. } => lie.at_rest && lie.valid(),
                _ => false,
            }
    }
}

/// Acts in one packet at most [design].
pub const PER_PACKET: usize = 64;

/// The longest body of a packet on an optional lane, bytes (`crate::net`'s envelope takes no
/// longer one).
pub const BODY_MAX: usize = 1024;

/// An act's bytes before what it was: tag, length, class, reference, count.
const HEAD: usize = 9;

/// `acts` in as many packets as they take, in order: each at most [`PER_PACKET`] acts and
/// [`BODY_MAX`] bytes.
pub fn packets(mut acts: &[Act]) -> impl Iterator<Item = &[Act]> {
    std::iter::from_fn(move || {
        let mut bytes = 1;
        let fit = acts.iter().take(PER_PACKET).take_while(|a| {
            bytes += HEAD + a.what.bytes();
            bytes <= BODY_MAX
        });
        let (now, later) = acts.split_at(fit.count());
        acts = later;
        (!now.is_empty()).then_some(now)
    })
}

/// The guard's rate for a guest's packets, in copies [design: a packet a swing; an unarmed
/// flurry is a few a second].
pub const RATE: Rate = Rate { burst: 20.0 * COPIES as f32, per_sec: 10.0 * COPIES as f32 };

/// The actors [`Receiver`] keeps the counts of before it forgets the quiet ones [design:
/// far more than fight round a player at once].
const KEPT: usize = 512;

/// A packet's body; `None` when there is nothing to tell, too much, or an act with a value
/// the protocol does not define.
pub fn encode(acts: &[Act]) -> Option<Vec<u8>> {
    if acts.is_empty() || acts.len() > PER_PACKET {
        return None;
    }
    let mut b = vec![acts.len() as u8];
    for a in acts {
        let at = b.len();
        b.extend_from_slice(&[a.what.tag(), 0]);
        let (class, id) = match a.who {
            Who::Npc(r) => (0, r),
            Who::Player(p) => (1, u32::from(p)),
        };
        b.push(class);
        b.extend_from_slice(&id.to_le_bytes());
        b.extend_from_slice(&a.count.to_le_bytes());
        match a.what {
            What::Attack(k) if k.valid() => b.extend_from_slice(&[k.kind, k.swing.byte(), k.turn]),
            What::Attack(_) => return None,
            What::Reload { round } => b.push(u8::from(round)),
            What::Moves { swimming: true, in_air: true } => return None,
            What::Moves { swimming, in_air } => b.push(u8::from(swimming) | u8::from(in_air) << 1),
            What::Reacts { location } if location > LOCATION_LAST => return None,
            What::Reacts { location } => b.push(location),
            What::Limps { on } => b.push(u8::from(on)),
            What::Dies { location: Some(l), .. } if l > LOCATION_LAST => return None,
            What::Dies { location, point, dv } => {
                b.push(location.unwrap_or(NO_LOCATION));
                b.extend(point.iter().flat_map(|v| v.to_le_bytes()));
                b.extend(dv.iter().flat_map(|v| v.to_le_bytes()));
            }
            What::Thrown { velocity } => b.extend(velocity.iter().flat_map(|v| v.to_le_bytes())),
            What::Lies(lie) if !lie.valid() => return None,
            What::Lies(lie) => lie.write(&mut b),
            What::PlayerThrow { fall, place, .. } | What::PlayerRest { fall, place, .. } => {
                if acts.len() != 1 || !a.valid_fall() {
                    return None;
                }
                fall.write(&mut b);
                let (kind, form) = match place {
                    Place::Interior(f) => (0, f),
                    Place::Exterior(f) => (1, f),
                };
                b.push(kind);
                b.extend_from_slice(&form.to_le_bytes());
                if let What::PlayerThrow { again, velocity, .. } = a.what {
                    b.push(u8::from(again));
                    b.extend(velocity.iter().flat_map(|v| v.to_le_bytes()));
                } else if let What::PlayerRest { lie, .. } = a.what {
                    lie.write(&mut b);
                }
            }
        }
        b[at + 1] = (b.len() - at - 2) as u8;
    }
    Some(b)
}

/// A body as [`encode`] wrote it, without the acts whose tag this build does not know.
/// `None` for one cut short or with bytes over, and for an act it does know with a value
/// the protocol does not define.
pub fn decode(b: &[u8]) -> Option<Vec<Act>> {
    let (&n, mut b) = b.split_first()?;
    if n == 0 || usize::from(n) > PER_PACKET {
        return None;
    }
    let mut acts = Vec::new();
    for _ in 0..n {
        let (&[tag, len], rest) = b.split_first_chunk::<2>()?;
        let (body, rest) = rest.split_at_checked(usize::from(len))?;
        b = rest;
        if !matches!(tag, 1..=10) {
            continue;
        }
        let (&[class, i0, i1, i2, i3, c0, c1], what) = body.split_first_chunk::<7>()?;
        let id = u32::from_le_bytes([i0, i1, i2, i3]);
        let who = match class {
            0 => Who::Npc(id),
            1 => Who::Player(u8::try_from(id).ok()?),
            _ => return None,
        };
        let what = match (tag, what) {
            (1, &[kind, swing, turn]) => What::Attack(Some(Attack { kind, swing: Swing::of(swing), turn }).filter(Attack::valid)?),
            (2, &[round @ (0 | 1)]) => What::Reload { round: round == 1 },
            (3, &[m @ 0..=2]) => What::Moves { swimming: m == 1, in_air: m == 2 },
            (4, &[location @ 0..=LOCATION_LAST]) => What::Reacts { location },
            (5, &[on @ (0 | 1)]) => What::Limps { on: on == 1 },
            (6, &[location @ (0..=LOCATION_LAST | NO_LOCATION), ref shove @ ..]) => {
                let (point, dv) = shove.split_first_chunk::<12>()?;
                let dv: &[u8; 6] = dv.try_into().ok()?;
                What::Dies {
                    location: (location != NO_LOCATION).then_some(location),
                    point: std::array::from_fn(|i| i32::from_le_bytes([point[4 * i], point[4 * i + 1], point[4 * i + 2], point[4 * i + 3]])),
                    dv: std::array::from_fn(|i| i16::from_le_bytes([dv[2 * i], dv[2 * i + 1]])),
                }
            }
            (7, &[x0, x1, y0, y1, z0, z1]) => What::Thrown { velocity: [[x0, x1], [y0, y1], [z0, z1]].map(i16::from_le_bytes) },
            (8, lie) => What::Lies(Lie::read(lie.try_into().ok()?)?),
            (9 | 10, bytes) if n == 1 => {
                let (fall, bytes) = FallId::read(bytes)?;
                let (&[kind, f0, f1, f2, f3], rest) = bytes.split_first_chunk::<5>()?;
                let form = u32::from_le_bytes([f0, f1, f2, f3]);
                let place = match kind {
                    0 => Place::Interior(form),
                    1 => Place::Exterior(form),
                    _ => return None,
                };
                match (tag, rest) {
                    (9, &[again @ (0 | 1), x0, x1, y0, y1, z0, z1]) => What::PlayerThrow { fall, place, again: again == 1, velocity: [[x0, x1], [y0, y1], [z0, z1]].map(i16::from_le_bytes) },
                    (10, lie) => What::PlayerRest { fall, place, lie: Lie::read(lie.try_into().ok()?)? },
                    _ => return None,
                }
            }
            _ => return None,
        };
        let a = Act { who, count: u16::from_le_bytes([c0, c1]), what };
        if a.fall().is_some() && !a.valid_fall() {
            return None;
        }
        acts.push(a);
    }
    b.is_empty().then_some(acts)
}

/// The host's check on a guest's packet: its own player's attacks, limp or fall, and
/// nothing else (its reloads are counted in its state, which says too whether it swims or is
/// in the air; how a hit staggers it is the host's to say).
pub fn check(sender: u8, acts: &[Act]) -> bool {
    acts.iter().all(|a| a.who == Who::Player(sender) && (matches!(a.what, What::Attack(_) | What::Limps { .. }) || (acts.len() == 1 && a.valid_fall())))
}

/// A state heard again this long after is no copy of the packet before [design: half the
/// second it is told again in].
const TOLD_AGAIN: Duration = Duration::from_millis(500);

/// How long after an act a new stream cannot be a new game's [design: a game takes longer to
/// load].
const JUST_NOW: Duration = Duration::from_secs(1);

/// Counts belong to a particular fall, independent of reliable stream resets.
#[derive(Default)]
struct FallCounts {
    fall: Option<FallId>,
    previous: Option<FallId>,
    vacant: bool,
    last: [Option<u16>; 2],
}

impl FallCounts {
    fn take(&mut self, fall: FallId, a: &Act) -> bool {
        // A new count can still be a packet from before the departure.
        if self.vacant && self.fall == Some(fall) {
            return false;
        }
        if self.fall != Some(fall) {
            if let Some(old) = self.fall {
                if old.process != fall.process {
                    // [design] A former occupant may rejoin the same slot.
                    // Require both a roster break and a new fall from that process.
                    if self.previous.is_some_and(|p| p.process == fall.process && (!self.vacant || fall.number <= p.number)) {
                        return false;
                    }
                    self.previous = Some(old);
                } else if fall.number < old.number {
                    return false;
                }
            }
            // A resend of the departing fall cannot fill a vacant slot.
            self.vacant = false;
            self.fall = Some(fall);
            self.last = [None; 2];
        }
        let last = &mut self.last[usize::from(matches!(a.what, What::PlayerRest { .. }))];
        if last.is_some_and(|was| !newer(a.count, was)) {
            return false;
        }
        *last = Some(a.count);
        true
    }
}

/// The order and duplicate check on the acts heard: one run of counts per actor and tag.
#[derive(Default)]
pub struct Receiver {
    last: HashMap<(Who, u8), (u16, Instant)>,
    falls: [FallCounts; MAX_GUESTS + 1],
}

impl Receiver {
    /// The acts not heard before: newer than the newest heard of that actor and tag, or the
    /// first in [`RESYNC`] except for player falls, counted by identity.
    /// A state told again
    /// ([`What::Moves`], [`What::Limps`], [`What::Lies`] at rest) is taken too, that it still
    /// lasts being news, but not its copies.
    pub fn take(&mut self, mut acts: Vec<Act>, now: Instant) -> Vec<Act> {
        let quiet = |at: Instant| now.saturating_duration_since(at) >= RESYNC;
        if self.last.len() > KEPT {
            self.last.retain(|_, (_, at)| !quiet(*at));
        }
        acts.retain(|a| {
            if let Some(fall) = a.fall() {
                let Who::Player(id) = a.who else { return false };
                return self.falls.get_mut(usize::from(id)).is_some_and(|c| c.take(fall, a));
            }
            let key = (a.who, a.what.tag());
            let new = self.last.get(&key).is_none_or(|&(last, at)| {
                newer(a.count, last) || quiet(at)
                    || (a.count == last && matches!(a.what, What::Moves { .. } | What::Limps { .. } | What::Lies(_)) && now.saturating_duration_since(at) >= TOLD_AGAIN)
            });
            if new {
                self.last.insert(key, (a.count, now));
            }
            new
        });
        acts
    }

    /// Forget ordinary acts. A fall count belongs to its identity even
    /// when a repeated Hello resets the other streams.
    pub fn forget(&mut self, player: u8) {
        self.last.retain(|(who, _), _| *who != Who::Player(player));
    }

    /// A real departure or replacement, distinct from a repeated Hello.
    pub(crate) fn vacate(&mut self, player: u8) {
        if let Some(slot) = self.falls.get_mut(usize::from(player)) {
            slot.vacant = true;
        }
    }

    /// Forget the host's NPCs (its stream started again, and their counts may have). Not one
    /// heard [`JUST_NOW`]: a host game started again cannot be that quick, so the same one
    /// goes on, and a late copy of that act is no new one.
    pub fn forget_npcs(&mut self, now: Instant) {
        self.last.retain(|(who, _), (_, at)| !matches!(who, Who::Npc(_)) || now.saturating_duration_since(*at) < JUST_NOW);
    }

    /// Forget ordinary acts on a change of host or a break in contact.
    pub fn clear(&mut self) {
        self.last.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn swing(who: Who, count: u16) -> Act {
        Act { who, count, what: What::Attack(Attack { kind: attack::SWING, swing: Swing { group: 7, form_b: true }, turn: 4 }) }
    }

    fn moves(npc: u32, count: u16, swimming: bool, in_air: bool) -> Act {
        Act { who: Who::Npc(npc), count, what: What::Moves { swimming, in_air } }
    }

    fn throw(npc: u32, count: u16, velocity: [f32; 3]) -> Act {
        Act { who: Who::Npc(npc), count, what: thrown(velocity) }
    }

    fn lie() -> Lie {
        Lie { pelvis: PoseBone::new([-69120.5, 49160.25, 4249.0], [0.5, -0.5, 0.5, 0.5]), chest: Some(PoseBone::new([0.0; 3], [0.0, 0.6, 0.0, -0.8]).turn), at_rest: false, face_up: Some(true), left_up: None }
    }

    fn lies(npc: u32, count: u16, lie: Lie) -> Act {
        Act { who: Who::Npc(npc), count, what: What::Lies(lie) }
    }

    fn all() -> Vec<Act> {
        vec![
            swing(Who::Npc(0x0010_A2B3), 65535),
            swing(Who::Player(3), 9),
            Act { who: Who::Npc(0xFF00_0801), count: 1, what: What::Attack(Attack { kind: attack::POWER_LEFT, ..Attack::default() }) },
            Act { who: Who::Npc(7), count: 2, what: What::Attack(Attack::default()) },
            Act { who: Who::Npc(7), count: 3, what: What::Reload { round: true } },
            Act { who: Who::Npc(7), count: 4, what: What::Reload { round: false } },
            moves(7, 1, true, false),
            moves(7, 2, false, true),
            moves(7, 3, false, false),
            Act { who: Who::Npc(7), count: 1, what: What::Reacts { location: LOCATION_LAST } },
            Act { who: Who::Player(2), count: 1, what: What::Reacts { location: 0 } },
            Act { who: Who::Npc(7), count: 1, what: What::Limps { on: true } },
            Act { who: Who::Player(3), count: 2, what: What::Limps { on: false } },
            Act { who: Who::Npc(7), count: 1, what: What::Dies { location: Some(1), point: [26574, -33489, 7043], dv: [120, -30, i16::MIN] } },
            Act { who: Who::Npc(8), count: 1, what: What::Dies { location: None, point: [0; 3], dv: [0; 3] } },
            throw(7, 1, [272.4, -155.0, 75.0]),
            lies(7, 1, lie()),
            lies(8, 65535, Lie { chest: None, at_rest: true, face_up: Some(false), left_up: Some(true), ..lie() }),
            lies(9, 3, Lie { face_up: None, left_up: Some(false), ..lie() }),
        ]
    }

    #[test]
    fn a_packet_goes_over_whole_and_one_cut_short_does_not_parse() {
        let b = encode(&all()).unwrap();
        assert_eq!(decode(&b), Some(all()));
        for end in 0..b.len() {
            assert!(decode(&b[..end]).is_none(), "cut at {end}");
        }
        assert!(decode(&[b.as_slice(), &[0]].concat()).is_none(), "bytes over");
        assert!(encode(&[]).is_none());
        // A full packet fits a lane's body; one act more is refused.
        let full = vec![swing(Who::Npc(1), 1); PER_PACKET];
        assert!(encode(&full).is_some_and(|b| b.len() <= 1024));
        assert!(encode(&[full, vec![swing(Who::Npc(1), 1)]].concat()).is_none());
    }

    /// A later build's kind of act is passed over; what follows it is still heard.
    #[test]
    fn an_unknown_tag_is_skipped_by_its_length() {
        let known = encode(&[swing(Who::Npc(5), 1)]).unwrap();
        let mut b = vec![2, 200, 3, 9, 9, 9];
        b.extend_from_slice(&known[1..]);
        assert_eq!(decode(&b), Some(vec![swing(Who::Npc(5), 1)]));
        b[2] = 250;
        assert!(decode(&b).is_none(), "a length past the end");
    }

    /// A build that does not know the tag reads the acts round one it does not know.
    #[test]
    fn a_build_without_lying_bodies_hears_the_rest() {
        let acts = [swing(Who::Npc(5), 1), lies(5, 1, lie()), throw(6, 2, [1.0; 3])];
        let mut b = encode(&acts).unwrap();
        let at = 1 + HEAD + acts[0].what.bytes();
        assert_eq!((b[at], usize::from(b[at + 1])), (8, HEAD - 2 + Lie::LEN));
        // To that build 8 is what 200 is to this one.
        b[at] = 200;
        assert_eq!(decode(&b), Some(vec![acts[0], acts[2]]));
        let mut b = encode(&acts[1..2]).unwrap();
        b[1] = 200;
        assert_eq!(decode(&b), Some(vec![]), "nothing it knows");
    }

    /// Hostile or broken values of a lying body: refused, and never written.
    #[test]
    fn a_lying_body_is_a_place_and_turns_or_nothing() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, PLACE_MAX * 1.01, -PLACE_MAX * 1.01] {
            for axis in 0..3 {
                let mut l = lie();
                l.pelvis.at[axis] = bad;
                assert!(encode(&[lies(7, 1, l)]).is_none(), "{bad} on {axis}");
                let mut b = encode(&[lies(7, 1, lie())]).unwrap();
                b[1 + HEAD + 4 * axis..][..4].copy_from_slice(&bad.to_le_bytes());
                assert!(decode(&b).is_none(), "{bad} on {axis}");
            }
        }
        for turn in [[0; 4], [1000; 4], [i16::MIN; 4]] {
            let l = lie();
            assert!(encode(&[lies(7, 1, Lie { pelvis: PoseBone { turn, ..l.pelvis }, ..l })]).is_none(), "{turn:?}");
            assert!(encode(&[lies(7, 1, Lie { chest: Some(turn), ..l })]).is_none(), "{turn:?}");
        }
        let good = encode(&[lies(7, 1, lie())]).unwrap();
        let with = |at: usize, v: u8| {
            let mut b = good.clone();
            b[at] = v;
            decode(&b)
        };
        let last = good.len() - 1;
        assert!(with(last, good[last]).is_some());
        // A side both up and down, bits nobody uses, and a chest that is not said to be there.
        for flags in [good[last] | 0b1100, good[last] | 0b11_0000, good[last] | 0x40, good[last] | 0x80, good[last] & !Lie::HAS_CHEST] {
            assert!(with(last, flags).is_none(), "{flags:#010b}");
        }
        // Longer or shorter than a lying body is.
        for off in [-1_i8, 1] {
            let mut b = good.clone();
            b[2] = b[2].wrapping_add_signed(off);
            if off > 0 {
                b.push(0);
            } else {
                b.pop();
            }
            assert!(decode(&b).is_none(), "{off}");
        }
    }

    /// However many lie at once, each goes over, in packets the lane takes.
    #[test]
    fn many_lying_bodies_go_in_packets_that_fit() {
        for a in all() {
            assert_eq!(encode(&[a]).unwrap().len(), 1 + HEAD + a.what.bytes(), "{a:?}");
        }
        let down: Vec<Act> = (0..PER_PACKET as u32).map(|n| lies(n, 1, lie())).collect();
        assert!(encode(&down).is_some_and(|b| b.len() > BODY_MAX), "one packet would be refused whole");
        let sent: Vec<Vec<u8>> = packets(&down).map(|p| encode(p).unwrap()).collect();
        assert!(sent.iter().all(|b| b.len() <= BODY_MAX), "{:?}", sent.iter().map(Vec::len).collect::<Vec<_>>());
        assert_eq!(sent.iter().flat_map(|b| decode(b).unwrap()).collect::<Vec<_>>(), down);
        assert_eq!(sent.len(), 3);
        // Short ones by their number.
        let swings = vec![swing(Who::Npc(1), 1); PER_PACKET + 1];
        assert_eq!(packets(&swings).map(<[Act]>::len).collect::<Vec<_>>(), [PER_PACKET, 1]);
        assert_eq!(packets(&[]).count(), 0);
    }

    /// The newest place wins; one told again as it lies at rest is news once a while, its
    /// copies are not.
    #[test]
    fn an_older_place_never_replaces_a_newer_one() {
        let t = Instant::now();
        let mut r = Receiver::default();
        let mut take = |count, after: Duration| r.take(vec![lies(7, count, lie())], t + after).len();
        assert_eq!((take(2, Duration::ZERO), take(1, Duration::ZERO), take(2, Duration::ZERO)), (1, 0, 0));
        assert_eq!((take(2, TOLD_AGAIN), take(1, TOLD_AGAIN), take(3, TOLD_AGAIN)), (1, 0, 1));
        assert!(!check(2, &[lies(7, 1, lie())]), "a guest has no word on the host's bodies");
        assert!(!check(2, &[Act { who: Who::Player(2), ..lies(7, 1, lie()) }]), "nor on its own this way");
    }

    /// Whole units, held within the wire's reach; one that is no number throws nowhere. A
    /// blast on as many as a packet holds fits a lane's body.
    #[test]
    fn a_throw_is_rounded_and_held_within_the_wire() {
        assert_eq!(thrown([272.4, -155.6, 75.0]), What::Thrown { velocity: [272, -156, 75] });
        assert_eq!(thrown([1e9, f32::NEG_INFINITY, f32::NAN]), What::Thrown { velocity: [i16::MAX, i16::MIN, 0] });
        let full: Vec<Act> = (0..PER_PACKET as u32).map(|n| throw(n, 1, [1e9, -1e9, 75.0])).collect();
        let b = encode(&full).unwrap();
        assert_eq!(b.len(), 961);
        assert_eq!(decode(&b), Some(full));
    }

    /// The bytes of a throw, and what a build that does not know it makes of a packet with
    /// one: it steps over the length told, here as for any tag it does not know.
    #[test]
    fn a_build_without_throws_steps_over_one() {
        let mut b = encode(&[throw(5, 9, [1.0, -1.0, 256.0]), swing(Who::Npc(5), 1)]).unwrap();
        assert_eq!(b[1..16], [7, 13, 0, 5, 0, 0, 0, 9, 0, 1, 0, 0xFF, 0xFF, 0, 1]);
        for other in [100, 200] {
            b[1] = other;
            assert_eq!(decode(&b), Some(vec![swing(Who::Npc(5), 1)]), "tag {other}");
        }
        // Alone in its packet: nothing heard, and the packet still parses.
        let mut b = encode(&[throw(5, 9, [1.0; 3])]).unwrap();
        b[1] = 200;
        assert_eq!(decode(&b), Some(Vec::new()));
    }

    #[test]
    fn a_throw_told_three_times_is_taken_once() {
        let t = Instant::now();
        let mut r = Receiver::default();
        let taken: usize = (0..COPIES).map(|_| r.take(vec![throw(7, 1, [1.0; 3])], t).len()).sum();
        assert_eq!(taken, 1);
        assert_eq!(r.take(vec![throw(7, 2, [1.0; 3])], t).len(), 1, "the next push");
        assert!(!check(2, &[Act { who: Who::Player(2), ..throw(7, 1, [1.0; 3]) }]), "a guest tells of none");
    }

    #[test]
    fn a_value_the_protocol_does_not_define_is_refused_both_ways() {
        let bad = [
            Attack { kind: attack::POWER_RIGHT + 1, ..Attack::default() },
            Attack { kind: attack::SWING, swing: Swing { group: Swing::LAST + 1, form_b: false }, turn: 0 },
            Attack { kind: attack::POWER, swing: Swing { group: 0, form_b: true }, turn: 0 },
            Attack { kind: attack::SHOT, swing: Swing { group: Swing::LEFT, form_b: false }, turn: 0 },
        ];
        let good = encode(&[swing(Who::Npc(5), 1)]).unwrap();
        for k in bad {
            assert!(encode(&[Act { what: What::Attack(k), ..swing(Who::Npc(5), 1) }]).is_none(), "{k:?}");
            let mut b = good.clone();
            let at = b.len() - 3;
            (b[at], b[at + 1]) = (k.kind, k.swing.byte());
            assert!(decode(&b).is_none(), "{k:?}");
        }
        // Swimming and in the air at once.
        assert!(encode(&[moves(5, 1, true, true)]).is_none());
        let mut b = encode(&[moves(5, 1, true, false)]).unwrap();
        *b.last_mut().unwrap() = 3;
        assert!(decode(&b).is_none());
        // A hit location no body has, and a limp that is neither.
        assert!(encode(&[Act { who: Who::Npc(5), count: 1, what: What::Reacts { location: LOCATION_LAST + 1 } }]).is_none());
        for (what, bad) in [(What::Reacts { location: 3 }, LOCATION_LAST + 1), (What::Limps { on: true }, 2)] {
            let mut b = encode(&[Act { who: Who::Npc(5), count: 1, what }]).unwrap();
            *b.last_mut().unwrap() = bad;
            assert!(decode(&b).is_none(), "{what:?}");
        }
        let dies = |location| Act { who: Who::Npc(5), count: 1, what: What::Dies { location, point: [1; 3], dv: [1; 3] } };
        assert!(encode(&[dies(Some(LOCATION_LAST + 1))]).is_none());
        // A class no actor has, and a player id over a byte.
        for (at, v) in [(3, 2), (5, 1)] {
            let mut b = encode(&[swing(Who::Player(1), 1)]).unwrap();
            b[at] = v;
            assert!(decode(&b).is_none(), "at {at}");
        }
    }

    #[test]
    fn player_falls_are_bounded_and_only_the_players_own() {
        let place = Place::Exterior(12);
        let fall = FallId { process: 9, number: 1 };
        let push = |velocity| What::PlayerThrow { fall, place, again: true, velocity };
        let act = |what| Act { who: Who::Player(2), count: 9, what };
        let rest = What::PlayerRest { fall, place: Place::Interior(2), lie: Lie { at_rest: true, ..lie() } };
        assert_eq!(player_throw(fall, place, true, [1.0e9, -1.0e9, 75.6]), Some(push([PUSH_MAX, -PUSH_MAX, 76])));
        assert_eq!(player_throw(fall, place, false, [0.0; 3]), None);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(player_throw(fall, place, false, [1.0, bad, 2.0]), None);
            let mut bytes = encode(&[act(rest)]).unwrap();
            bytes[1 + HEAD + FallId::LEN + 5..][..4].copy_from_slice(&bad.to_le_bytes());
            assert!(decode(&bytes).is_none());
        }
        for a in [act(push([1, -2, 3])), act(rest)] {
            let b = encode(&[a]).unwrap();
            assert_eq!(decode(&b), Some(vec![a]));
            assert_eq!(b.len(), 1 + HEAD + a.what.bytes());
            assert!((0..b.len()).all(|end| decode(&b[..end]).is_none()));
            assert!(decode(&[b.as_slice(), &[0]].concat()).is_none());
            assert!(check(2, &[a]) && !check(1, &[a]) && !check(2, &[a, a]));
            assert!(encode(&[a, a]).is_none());
            for who in [Who::Npc(2), Who::Player(u8::MAX)] {
                assert!(encode(&[Act { who, ..a }]).is_none());
            }
            for offset in [0, 8] {
                let mut bad = b.clone();
                bad[1 + HEAD + offset] = 0;
                assert!(decode(&bad).is_none(), "zero identity field");
            }
            for (at, value) in [(3, 0), (4, u8::MAX), (1 + HEAD + FallId::LEN, 2)] {
                let mut bad = b.clone();
                bad[at] = value;
                assert!(decode(&bad).is_none());
            }
        }
        let good = encode(&[act(push([1, 0, 0]))]).unwrap();
        for v in [i16::MIN, -PUSH_MAX - 1, 0, PUSH_MAX + 1, i16::MAX] {
            assert!(encode(&[act(push([v, 0, 0]))]).is_none());
            let mut bad = good.clone();
            bad[1 + HEAD + FallId::LEN + 6..][..2].copy_from_slice(&v.to_le_bytes());
            assert!(decode(&bad).is_none());
        }
        let mut bad = good;
        bad[1 + HEAD + FallId::LEN + 5] = 2;
        assert!(decode(&bad).is_none());
        assert!(encode(&[act(What::PlayerRest { fall, place, lie: lie() })]).is_none());
    }

    #[test]
    fn a_player_launch_and_push_are_each_taken_once_per_fall() {
        let fall = FallId { process: 7, number: 1 };
        let now = Instant::now();
        let mut r = Receiver::default();
        let launch = Act { who: Who::Player(1), count: u16::MAX, what: player_throw(fall, Place::Interior(1), false, [5.0; 3]).unwrap() };
        let push = Act { count: 0, what: player_throw(fall, Place::Interior(1), true, [5.0; 3]).unwrap(), ..launch };
        for a in [launch, push] {
            assert_eq!(r.take(vec![a], now), [a]);
            assert!(r.take(vec![a], now).is_empty());
        }
        assert!(r.take(vec![launch, push], now + RESYNC).is_empty());
        r.forget(1);
        r.clear();
        assert!(r.take(vec![push], now + RESYNC).is_empty());
        let next = Act { what: player_throw(FallId { number: 2, ..fall }, Place::Interior(1), false, [5.0; 3]).unwrap(), ..launch };
        assert_eq!(r.take(vec![next, push], now + RESYNC), [next]);
        let fresh = FallId { process: 2, number: 1 };
        let rest = Act { what: What::PlayerRest { fall: fresh, place: Place::Interior(1), lie: Lie { at_rest: true, ..lie() } }, ..launch };
        let restarted = Act { what: player_throw(fresh, Place::Interior(1), false, [5.0; 3]).unwrap(), ..launch };
        assert_eq!(r.take(vec![rest, restarted, rest, restarted], now), [rest, restarted]);
        r.forget(1);
        r.clear();
        let late = Act { count: 1, ..next };
        let other = Act { who: Who::Player(2), ..late };
        assert_eq!(r.take(vec![late, rest, restarted, other], now), [other]);
        let back = Act { what: player_throw(FallId { number: 3, ..fall }, Place::Interior(1), false, [5.0; 3]).unwrap(), ..launch };
        assert!(r.take(vec![back], now).is_empty(), "a Hello is not a departure");
        r.vacate(1);
        // A reordered rest for the old fall may still reach another guest.
        let delayed = Act { count: 0, ..rest };
        let delayed_push = Act { count: 0, what: player_throw(fresh, Place::Interior(1), true, [5.0; 3]).unwrap(), ..restarted };
        assert!(r.take(vec![delayed, delayed_push], now).is_empty());
        assert_eq!(r.take(vec![late, back, back, restarted], now), [back]);
    }

    #[test]
    fn each_act_is_taken_once_and_in_order() {
        let t = Instant::now();
        let mut r = Receiver::default();
        let (npc, player) = (Who::Npc(1), Who::Player(1));
        let take = |r: &mut Receiver, who, count, at| !r.take(vec![swing(who, count)], at).is_empty();
        assert!(take(&mut r, npc, 65535, t));
        assert!(!take(&mut r, npc, 65535, t), "a copy");
        assert!(take(&mut r, npc, 0, t), "the count wraps");
        assert!(!take(&mut r, npc, 65535, t), "late");
        assert!(take(&mut r, player, 0, t), "a player's own run, whatever number an NPC has");
        // A state told again is taken, its copies and an older one are not.
        let moves = |count| Act { who: npc, count, what: What::Moves { swimming: true, in_air: false } };
        for (count, after, taken) in [(2, Duration::ZERO, 1), (2, Duration::ZERO, 0), (2, TOLD_AGAIN, 1), (1, TOLD_AGAIN, 0)] {
            assert_eq!(r.take(vec![moves(count)], t + after).len(), taken, "{count} {after:?}");
        }
        // Its reloads are a run of their own.
        assert_eq!(r.take(vec![Act { who: npc, count: 0, what: What::Reload { round: false } }], t).len(), 1);
        // Its game started again: a lower count, after a quiet spell or once forgotten.
        assert!(take(&mut r, npc, 1, t));
        assert!(!take(&mut r, npc, 0, t + RESYNC - Duration::from_millis(1)));
        assert!(take(&mut r, npc, 0, t + RESYNC));
        r.forget(1);
        assert!(take(&mut r, player, 0, t));
        assert!(take(&mut r, player, 5, t));
        // Not forgotten: it was heard just now, so the same game goes on.
        r.forget_npcs(t + RESYNC);
        assert!(!take(&mut r, npc, 0, t + RESYNC));
        r.forget_npcs(t + RESYNC + JUST_NOW);
        assert!(take(&mut r, npc, 0, t) && !take(&mut r, player, 5, t), "the players' counts are not the host's");
        r.clear();
        assert!(take(&mut r, npc, 0, t));
    }

    #[test]
    fn the_receiver_does_not_grow_with_every_actor_heard() {
        let t = Instant::now();
        let mut r = Receiver::default();
        for n in 0..=KEPT as u32 {
            r.take(vec![swing(Who::Npc(n), 1)], t);
        }
        r.take(vec![swing(Who::Npc(u32::MAX), 1)], t + RESYNC);
        assert_eq!(r.last.len(), 1);
    }

    #[test]
    fn a_guest_tells_only_its_own_players_attacks() {
        assert!(check(2, &[swing(Who::Player(2), 1)]));
        let own = |what| check(2, &[Act { who: Who::Player(2), count: 1, what }]);
        assert!(own(What::Limps { on: true }) && !own(What::Reacts { location: 0 }) && !own(What::Moves { swimming: true, in_air: false }));
        assert!(!check(2, &[swing(Who::Player(1), 1)]));
        assert!(!check(2, &[swing(Who::Npc(2), 1)]));
        assert!(!check(2, &[swing(Who::Player(2), 1), Act { who: Who::Player(2), count: 1, what: What::Reload { round: false } }]));
    }
}
