//! Co-op companions, the wire and the two sides of it (`fnv_game::coop_companions` has the
//! rules). Every player may lead companions in the host's world:
//!
//! - **A guest asks, the host decides.** The guest picks a companion's own hire or fire line
//!   in its conversation menu, or gives a command on the companion wheel of a companion it
//!   leads; its game sends that to the host as [`Msg::Line`] or [`Msg::Wheel`]
//!   ([`game::COMPANION`], table 0). The host runs the line or command in its world with
//!   that guest's own party limits (`Game::coop_companion_line`,
//!   `Game::coop_wheel_command`) and answers with [`Msg::Answer`] (what the guest reads in
//!   its corner messages). A guest's request names a placed actor and a line; the host's
//!   guard checks that before the game sees it (nvforever `coop::social`).
//! - **The host tells.** The party ([`Msg::Party`], for every player, on a change and every
//!   [`PARTY_EVERY`] seconds): which companion has which leader, the wheel switches of the
//!   guests' companions, and the follow perks the party's companions give, which every
//!   guest holds then (`fnv_game::coop_perks::sync_party_perks`: given with the companion
//!   joining, taken back as it goes). The offers ([`Msg::Offers`], each guest its own, every
//!   [`OFFERS_EVERY`] seconds when they change): the companion lines this guest may pick,
//!   those the host's world has available where the guest stands.
//! - **A guest's companion's inventory is the host's.** The wheel's Open Inventory sends
//!   [`Msg::InvOpen`]; the host (leader and reach checked) answers with the companion's
//!   items ([`Msg::InvList`]) and the guest's container menu opens on a picture of them.
//!   What the menu moves is sent in sets ([`Msg::InvMoves`], every [`MOVES_EVERY`] seconds
//!   and when the menu closes); the host checks each move (the companion holds what is
//!   taken, the game knows what is given), does the ones that stand, answers with the moves
//!   it did not do ([`Msg::InvRefused`], which the guest puts back) and the list as it is.
//!   A guest's own items are in its own game: the host never sees them, so a move is as
//!   far as the host can check it (as in a trade, the owner's game answers for its items).
//!   The wheel's Use Stimpak is the same: the host checks, asks the guest's game to spend
//!   the item ([`Msg::Spend`], [`Msg::Spent`]) and heals only when it did.
//! - **The host's tick.** Each frame the host gives its game who leads in the session now
//!   (the roster's grace, a companion following its leader's stand-in, the dismissal after
//!   the grace: all `fnv_game::coop_companions`). When the session ends the roster is
//!   told so (the companions stay tied to their leaders).
//!
//! Outside a session nothing is sent or changed.
//!
//! Log: `co-op companions: …` (requests, answers, the party's changes).

use crate::coop_progress::CoopProgress;
use crate::coop_tables::{game, Tables, R, W};
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::PlaySet;
use bevy::prelude::*;
use fnv_game::coop_companions::{CharacterId, Refusal, Request};
use fnv_sim::FormId;
use fnv_util::words::{tr, trf};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Seconds between two tellings of an unchanged party [design: a joining guest has the
/// whole party within a few seconds].
pub const PARTY_EVERY: f32 = 3.0;
/// Seconds between the host's looks at what each guest may be offered [design].
pub const OFFERS_EVERY: f32 = 1.0;
/// The most led companions and perks one message carries, and the most lines one offer
/// [design: a party of four players with two companions each is 8; the perks are the
/// followers' (11 on the masters)].
pub const MAX_LED: usize = 24;
pub const MAX_PERKS: usize = 24;
pub const MAX_OFFERS: usize = 16;
/// The most values one [`Msg::Stats`] carries (S.P.E.C.I.A.L., karma and the skills: 23)
/// [design: room beyond the 23 for a few more].
pub const MAX_STATS: usize = 40;
/// Seconds the host waits for a guest's game to say it spent the stimpak [design].
pub const SPEND_WAIT: f32 = 5.0;
/// Seconds between two sets of moves a guest sends from the companion's inventory menu:
/// what it did in between goes together [design: the host's guard takes a few messages a
/// second].
pub const MOVES_EVERY: f32 = 0.6;
/// Seconds between the sets of one batch of moves (a Take All of many kinds): under the
/// host rule's 3 a second [design: the rule is burst 6, 3/s for
/// every companion message of a guest; 2.5/s leaves room for a line or a command].
pub const MOVES_GAP: f32 = 0.4;
/// Seconds a guest waits for the menu to open after the list came before it gives up
/// [design: the engine opens it within a frame or two once the wheel is closed].
pub const MENU_WAIT: f32 = 5.0;
/// [design] After close, a missing answer must not hold every pack shut.
const REVERSE_WAIT: f32 = 10.0;

/// What the host answers a request with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The companion joined the guest's party.
    Joined,
    /// The companion left it.
    Left,
    /// A command was given.
    Done,
    /// Refused ([`Refusal`]'s code).
    Refused(Why),
}

/// A [`Refusal`] without its words, for the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    LedByAnother,
    HostsCompanion,
    NotYours,
    NotACompanionLine,
    OutOfReach,
    Conditions,
    NotHired,
    NoSuchCommand,
    UnknownLeader,
    NoItem,
    NoPlace,
}

impl Why {
    pub const ALL: [Why; 11] = [
        Why::LedByAnother,
        Why::HostsCompanion,
        Why::NotYours,
        Why::NotACompanionLine,
        Why::OutOfReach,
        Why::Conditions,
        Why::NotHired,
        Why::NoSuchCommand,
        Why::UnknownLeader,
        Why::NoItem,
        Why::NoPlace,
    ];

    pub fn of(r: &Refusal) -> Why {
        match r {
            Refusal::LedByAnother => Why::LedByAnother,
            Refusal::HostsCompanion => Why::HostsCompanion,
            Refusal::NotYours => Why::NotYours,
            Refusal::NotACompanionLine => Why::NotACompanionLine,
            Refusal::OutOfReach => Why::OutOfReach,
            Refusal::Conditions(_) => Why::Conditions,
            Refusal::NotHired => Why::NotHired,
            Refusal::NoSuchCommand => Why::NoSuchCommand,
            Refusal::UnknownLeader => Why::UnknownLeader,
            Refusal::NoItem => Why::NoItem,
            Refusal::NoPlace => Why::NoPlace,
        }
    }
}

impl Answer {
    fn code(self) -> u8 {
        match self {
            Answer::Joined => 0,
            Answer::Left => 1,
            Answer::Done => 2,
            Answer::Refused(w) => 10 + Why::ALL.iter().position(|x| *x == w).unwrap_or(0) as u8,
        }
    }

    fn from_code(c: u8) -> Option<Answer> {
        Some(match c {
            0 => Answer::Joined,
            1 => Answer::Left,
            2 => Answer::Done,
            c => Answer::Refused(*Why::ALL.get(usize::from(c.checked_sub(10)?))?),
        })
    }
}

/// The messages of [`game::COMPANION`].
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// Guest to host: the guest picked this line of this companion.
    Line { actor: u32, info: u32 },
    /// Guest to host: the guest gave this companion a wheel command (`Command::id`).
    Wheel { actor: u32, command: u8 },
    /// Guest to host: what the guest is, for the conditions of its companions' lines and
    /// scripts: values (actor value, number) and perks (form, rank), sent before a request.
    Stats {
        stats: Vec<(u16, f32)>,
        perks: Vec<(u32, u8)>,
    },
    /// Guest to host: the guest used this item (a stimpak it carried) on its companion.
    Stimpak { actor: u32, item: u32 },
    /// Guest to host: open this companion's inventory.
    InvOpen { actor: u32 },
    /// Guest to host: the guest moved these items (item, count, taken from the companion)
    /// in the companion's inventory menu.
    InvMoves {
        actor: u32,
        moves: Vec<(u32, u16, bool)>,
    },
    /// Host to a guest: what the companion holds now (item, count); `open`: the menu opens
    /// on it.
    InvList {
        actor: u32,
        open: bool,
        items: Vec<(u32, u16)>,
    },
    /// Host to a guest: these moves were not done; put them back.
    InvRefused {
        actor: u32,
        moves: Vec<(u32, u16, bool)>,
    },
    /// Host to a guest: spend this item (a stimpak) on the companion if you hold it.
    Spend { actor: u32, item: u32 },
    /// Guest to host: the item was spent (or the guest holds none).
    Spent { actor: u32, item: u32, ok: bool },
    /// Host to everyone: each companion a guest leads with its leader's player id and its
    /// wheel switches (`fnv_game::coop_companions::flags`), and the party's follow perks.
    Party {
        led: Vec<(u32, u8, u8)>,
        perks: Vec<u32>,
    },
    /// Host to one guest: the lines of this companion it may pick now (none: no more).
    Offers { actor: u32, infos: Vec<u32> },
    /// Host to one guest: the host knows no place for it (`lost`), or knows one again.
    NoPlace { lost: bool },
    /// Host to the guest: what became of its request.
    Answer {
        actor: u32,
        info: u32,
        answer: Answer,
    },
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Msg::Line { actor, info } => {
                w.u8(1).u32(*actor).u32(*info);
            }
            Msg::Wheel { actor, command } => {
                w.u8(2).u32(*actor).u8(*command);
            }
            Msg::Stats { stats, perks } => {
                w.u8(6).u8(stats.len().min(MAX_STATS) as u8);
                for (code, v) in stats.iter().take(MAX_STATS) {
                    w.u16(*code).f32(*v);
                }
                let n = perks.len().min(fnv_game::coop_companions::PERKS_MAX);
                w.u8(n as u8);
                for (p, rank) in perks.iter().take(n) {
                    w.u32(*p).u8(*rank);
                }
            }
            Msg::Stimpak { actor, item } => {
                w.u8(7).u32(*actor).u32(*item);
            }
            Msg::InvOpen { actor } => {
                w.u8(8).u32(*actor);
            }
            Msg::InvMoves { actor, moves } => {
                w.u8(9).u32(*actor);
                put_moves(&mut w, moves);
            }
            Msg::InvRefused { actor, moves } => {
                w.u8(11).u32(*actor);
                put_moves(&mut w, moves);
            }
            Msg::InvList { actor, open, items } => {
                let n = items.len().min(fnv_game::coop_companions::INVENTORY_MAX);
                w.u8(10).u32(*actor).u8(u8::from(*open)).u8(n as u8);
                for (i, c) in items.iter().take(n) {
                    w.u32(*i).u16(*c);
                }
            }
            Msg::Spend { actor, item } => {
                w.u8(12).u32(*actor).u32(*item);
            }
            Msg::Spent { actor, item, ok } => {
                w.u8(13).u32(*actor).u32(*item).u8(u8::from(*ok));
            }
            Msg::Party { led, perks } => {
                w.u8(3).u8(led.len().min(MAX_LED) as u8);
                for (a, p, f) in led.iter().take(MAX_LED) {
                    w.u32(*a).u8(*p).u8(*f);
                }
                w.u8(perks.len().min(MAX_PERKS) as u8);
                for p in perks.iter().take(MAX_PERKS) {
                    w.u32(*p);
                }
            }
            Msg::Offers { actor, infos } => {
                w.u8(4).u32(*actor).u8(infos.len().min(MAX_OFFERS) as u8);
                for i in infos.iter().take(MAX_OFFERS) {
                    w.u32(*i);
                }
            }
            Msg::NoPlace { lost } => {
                w.u8(14).u8(u8::from(*lost));
            }
            Msg::Answer {
                actor,
                info,
                answer,
            } => {
                w.u8(5).u32(*actor).u32(*info).u8(answer.code());
            }
        }
        w.0
    }

    /// A message that parses whole, within its bounds.
    pub fn decode(blob: &[u8]) -> Option<Msg> {
        let mut r = R(blob);
        let m = match r.u8()? {
            1 => Msg::Line {
                actor: r.u32()?,
                info: r.u32()?,
            },
            2 => Msg::Wheel {
                actor: r.u32()?,
                command: r.u8()?,
            },
            6 => {
                let n = usize::from(r.u8()?);
                if n > MAX_STATS {
                    return None;
                }
                let stats = (0..n)
                    .map(|_| Some((r.u16()?, r.f32()?)))
                    .collect::<Option<Vec<_>>>()?;
                let n = usize::from(r.u8()?);
                if n > fnv_game::coop_companions::PERKS_MAX {
                    return None;
                }
                let perks = (0..n)
                    .map(|_| Some((r.u32()?, r.u8()?)))
                    .collect::<Option<Vec<_>>>()?;
                Msg::Stats { stats, perks }
            }
            7 => Msg::Stimpak {
                actor: r.u32()?,
                item: r.u32()?,
            },
            8 => Msg::InvOpen { actor: r.u32()? },
            9 => Msg::InvMoves {
                actor: r.u32()?,
                moves: get_moves(&mut r)?,
            },
            11 => Msg::InvRefused {
                actor: r.u32()?,
                moves: get_moves(&mut r)?,
            },
            10 => {
                let actor = r.u32()?;
                let open = r.u8()? != 0;
                let n = usize::from(r.u8()?);
                if n > fnv_game::coop_companions::INVENTORY_MAX {
                    return None;
                }
                let items = (0..n)
                    .map(|_| Some((r.u32()?, r.u16()?)))
                    .collect::<Option<Vec<_>>>()?;
                Msg::InvList { actor, open, items }
            }
            12 => Msg::Spend {
                actor: r.u32()?,
                item: r.u32()?,
            },
            13 => Msg::Spent {
                actor: r.u32()?,
                item: r.u32()?,
                ok: r.u8()? != 0,
            },
            3 => {
                let n = usize::from(r.u8()?);
                if n > MAX_LED {
                    return None;
                }
                let led = (0..n)
                    .map(|_| Some((r.u32()?, r.u8()?, r.u8()?)))
                    .collect::<Option<Vec<_>>>()?;
                let n = usize::from(r.u8()?);
                if n > MAX_PERKS {
                    return None;
                }
                let perks = (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
                Msg::Party { led, perks }
            }
            4 => {
                let actor = r.u32()?;
                let n = usize::from(r.u8()?);
                if n > MAX_OFFERS {
                    return None;
                }
                Msg::Offers {
                    actor,
                    infos: (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?,
                }
            }
            14 => Msg::NoPlace { lost: r.u8()? != 0 },
            5 => Msg::Answer {
                actor: r.u32()?,
                info: r.u32()?,
                answer: Answer::from_code(r.u8()?)?,
            },
            _ => return None,
        };
        r.done().then_some(m)
    }

    /// A message only a guest sends the host.
    pub fn from_guest(&self) -> bool {
        matches!(
            self,
            Msg::Line { .. }
                | Msg::Wheel { .. }
                | Msg::Stats { .. }
                | Msg::Stimpak { .. }
                | Msg::InvOpen { .. }
                | Msg::InvMoves { .. }
                | Msg::Spent { .. }
        )
    }
}

fn put_moves(w: &mut W, moves: &[(u32, u16, bool)]) {
    let n = moves.len().min(fnv_game::coop_companions::MOVES_MAX);
    w.u8(n as u8);
    for (i, c, take) in moves.iter().take(n) {
        w.u32(*i).u16(*c).u8(u8::from(*take));
    }
}

fn get_moves(r: &mut R<'_>) -> Option<Vec<(u32, u16, bool)>> {
    let n = usize::from(r.u8()?);
    if n > fnv_game::coop_companions::MOVES_MAX {
        return None;
    }
    (0..n)
        .map(|_| Some((r.u32()?, r.u16()?, r.u8()? != 0)))
        .collect()
}

/// Whether the host asked guest `from` to spend `item` for `actor` and the answer is in
/// time. The ask is used up either way: a guest's word that it spent an item counts once,
/// and only for what the host asked.
fn take_asked(pending: &mut BTreeMap<u8, (u32, u32, f32)>, from: u8, actor: u32, item: u32, now: f32) -> bool {
    pending.remove(&from).is_some_and(|(a, i, at)| a == actor && i == item && now - at <= SPEND_WAIT)
}

/// What the host keeps between frames.
#[derive(Resource, Default)]
struct HostSide {
    /// Each guest's stimpak the host asked its game to spend: (companion, item, when).
    pending: BTreeMap<u8, (u32, u32, f32)>,
    on: bool,
    party: Option<Vec<u8>>,
    party_at: f32,
    offers_at: f32,
    /// What each (guest, companion) was last offered.
    offered: BTreeMap<(u8, u32), Vec<u32>>,
    /// Whose place the host could not find when it last looked, and what each guest's place
    /// came from (for the log).
    lost: BTreeSet<u8>,
    place_from: BTreeMap<u8, &'static str>,
}

/// The guest's companion pack and the perks it holds from the party.
#[derive(Resource, Default)]
pub struct GuestSide {
    /// Only the answer to our wheel request can open a pack.
    opening: Option<(FormId, f32)>,
    /// The companion inventory menu this guest has open.
    inv: Option<InvSession>,
    leaving: bool,
    on: bool,
    mirrored: Vec<FormId>,
}

impl GuestSide {
    /// Give the guest system a turn to undo unsent moves before the leave
    /// save. While the link is up, also allow time for sent pages to settle.
    pub fn wait_for_pack(&mut self, late: bool) -> bool {
        let pending = self.inv.is_some() || self.opening.is_some();
        let wait = pending && (!self.leaving || !late);
        self.leaving = true;
        wait
    }
}

/// A guest's open view of a companion's inventory: what the menu showed (and the host
/// held) when the list or the last moves came, to find what the menu moved since.
struct InvSession {
    actor: FormId,
    last: BTreeMap<FormId, i32>,
    /// The player's own items as the host knows them: as they were when the list came,
    /// moved by each set sent. A move is only what the player's side mirrors (#8805).
    mine: BTreeMap<FormId, i32>,
    /// For units moved through the menu, count just its transfers and refunds.
    traded: BTreeMap<FormId, i32>,
    /// The container menu was seen open.
    seen_open: bool,
    /// When the list came, and when moves were last sent.
    at: f32,
    sent: f32,
    /// A set went out and more moves wait for their turn.
    backlog: bool,
    /// When only reverse moves were left after close, without an answer since.
    held_since: Option<f32>,
    /// Reliable actions arrive in order. An empty front set has already
    /// had its refusal applied and still awaits the list or error.
    awaiting: VecDeque<Vec<(u32, u16, bool)>>,
    /// The menu closed and all moves have reached the local outbox.
    drained: bool,
}

impl InvSession {
    fn player_items(&self, sim: &SimState) -> BTreeMap<FormId, i32> {
        let mut items = companion_items(sim, FormId::PLAYER_REF);
        items.extend(self.traded.iter().map(|(&item, &n)| (item, n)));
        items
    }
}

/// A list came in answer to a set: whether it is the answer to the last one sent, and so
/// the picture to show (an earlier answer leaves out the sets sent after it).
fn answer_is_current(awaiting: &mut VecDeque<Vec<(u32, u16, bool)>>) -> bool {
    awaiting.pop_front().is_some() && awaiting.is_empty()
}

fn page_queued(tables: &Tables) -> bool {
    tables.actions_out.iter().any(|(_, kind, blob)| {
        *kind == game::COMPANION && matches!(Msg::decode(blob), Some(Msg::InvMoves { .. }))
    })
}

/// The next page of moves, skipping reversals before filling the page so
/// that even a full page of held items cannot hide a sendable move.
fn next_moves(
    last: &BTreeMap<FormId, i32>,
    cur: &BTreeMap<FormId, i32>,
    awaiting: &VecDeque<Vec<(u32, u16, bool)>>,
) -> (Vec<(u32, u16, bool)>, bool) {
    let mut more = false;
    let all: Vec<(u32, u16, bool)> = last
        .keys()
        .chain(cur.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|i| {
            let d = cur.get(i).copied().unwrap_or(0) - last.get(i).copied().unwrap_or(0);
            if d == 0 {
                return None;
            }
            // A gift taken back too soon may leave nothing to refund.
            if awaiting.iter().flatten().any(|&(item, _, take)| item == i.0 && take != (d < 0)) {
                more = true;
                return None;
            }
            more |= d.unsigned_abs() > u32::from(u16::MAX);
            Some((i.0, d.unsigned_abs().min(u32::from(u16::MAX)) as u16, d < 0))
        })
        .collect();
    // A single large give can fill a wire count and still leave units
    // waiting. A closed menu must keep that tail just like a second page.
    more |= all.len() > fnv_game::coop_companions::MOVES_MAX;
    (
        all.into_iter()
            .take(fnv_game::coop_companions::MOVES_MAX)
            .collect(),
        more,
    )
}

/// What the host holds after a set went to it.
fn sent_moves(last: &mut BTreeMap<FormId, i32>, moves: &[(u32, u16, bool)]) {
    for &(item, n, take) in moves {
        let e = last.entry(FormId(item)).or_insert(0);
        *e += if take { -i32::from(n) } else { i32::from(n) };
        if *e == 0 {
            last.remove(&FormId(item));
        }
    }
}

/// The companion's picture as far as the player's own items account for it: `last` (what
/// the host holds) with each item's change since then kept only as far as the player's
/// count of that item moved the other way. A take counts as far as the player gained the
/// item, a give as far as the player lost it. Any other change to the picture (the
/// companion's worn items leaving it as the menu opened, #8805) is no move of the player's,
/// so it is never sent and the picture goes back to the host's list.
fn paired_picture(
    last: &BTreeMap<FormId, i32>,
    cur: &BTreeMap<FormId, i32>,
    mine: &BTreeMap<FormId, i32>,
    mine_now: &BTreeMap<FormId, i32>,
) -> BTreeMap<FormId, i32> {
    let get = |m: &BTreeMap<FormId, i32>, i: &FormId| m.get(i).copied().unwrap_or(0);
    let mut out = last.clone();
    for i in last.keys().chain(cur.keys()).collect::<BTreeSet<_>>() {
        let d = get(cur, i) - get(last, i);
        let p = get(mine_now, i) - get(mine, i);
        // The companion's change and the player's must go opposite ways.
        let kept = if d < 0 && p > 0 {
            -(p.min(-d))
        } else if d > 0 && p < 0 {
            d.min(-p)
        } else {
            0
        };
        if kept != 0 {
            *out.entry(*i).or_insert(0) += kept;
        }
    }
    out.retain(|_, n| *n > 0);
    out
}

/// The player's own items as the host knows them after a set went to it: a take gave the
/// player the item, a give took it.
fn sent_mine(mine: &mut BTreeMap<FormId, i32>, moves: &[(u32, u16, bool)]) {
    for &(item, n, take) in moves {
        let e = mine.entry(FormId(item)).or_insert(0);
        *e += if take { i32::from(n) } else { -i32::from(n) };
        if *e == 0 {
            mine.remove(&FormId(item));
        }
    }
}

/// The host's list with what the menu moved since the last set went out put back on it:
/// the picture the menu goes on with, so that a reply does not wipe a move not yet sent.
fn with_unsent(
    host: &[(FormId, i32)],
    last: &BTreeMap<FormId, i32>,
    cur: &BTreeMap<FormId, i32>,
) -> Vec<(FormId, i32)> {
    let mut out: BTreeMap<FormId, i32> = host.iter().copied().collect();
    for i in last.keys().chain(cur.keys()).collect::<BTreeSet<_>>() {
        let d = cur.get(i).copied().unwrap_or(0) - last.get(i).copied().unwrap_or(0);
        if d != 0 {
            *out.entry(*i).or_insert(0) += d;
        }
    }
    out.into_iter().filter(|(_, n)| *n > 0).collect()
}

/// Consume a stream reset together with the replies delivered before it.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PackReplies;

pub struct CoopCompanionsPlugin;

impl Plugin for CoopCompanionsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<HostSide>()
            .init_resource::<GuestSide>()
            .add_systems(Update, (host, guest.in_set(PackReplies)).in_set(PlaySet::Ui));
    }
}

/// Outside with_world the menu's inventories are in the simulation.
fn companion_items(sim: &SimState, actor: FormId) -> BTreeMap<FormId, i32> {
    sim.world
        .peek(actor)
        .and_then(|x| x.inventory.as_ref())
        .map(|i| i.iter().collect())
        .unwrap_or_default()
}

fn say(corner: &mut Option<ResMut<crate::corner_messages::CornerMessages>>, n: String) {
    info!("co-op companions: {n}");
    if let Some(c) = corner.as_mut() {
        c.push(n.into());
    }
}

/// The words a guest reads for what became of its request about `name`.
pub fn answer_words(answer: Answer, name: &str) -> String {
    match answer {
        Answer::Joined => trf("{name} joined your party", &[("name", &name)]),
        Answer::Left => trf("{name} left your party", &[("name", &name)]),
        Answer::Done => String::new(),
        Answer::Refused(Why::LedByAnother) => trf(
            "{name} is already another player's companion",
            &[("name", &name)],
        ),
        Answer::Refused(Why::HostsCompanion) => {
            trf("{name} is the host's companion", &[("name", &name)])
        }
        Answer::Refused(Why::NotYours) => trf("{name} is not in your party", &[("name", &name)]),
        Answer::Refused(Why::OutOfReach) => trf("{name} is too far away", &[("name", &name)]),
        Answer::Refused(Why::Conditions) => trf(
            "{name} is not offering to join right now",
            &[("name", &name)],
        ),
        Answer::Refused(Why::NotHired) => trf(
            "{name} did not join: your party is full",
            &[("name", &name)],
        ),
        Answer::Refused(Why::UnknownLeader) => {
            tr("The host does not know your character yet. Try again in a moment.").to_string()
        }
        Answer::Refused(Why::NoPlace) => tr("The host cannot find you yet.").to_string(),
        Answer::Refused(Why::NoItem) => {
            trf("You have no stimpak for {name}", &[("name", &name)])
        }
        Answer::Refused(Why::NotACompanionLine | Why::NoSuchCommand) => {
            tr("The host did not accept that command").to_string()
        }
    }
}

/// The companion's inventory as a message to a guest.
fn inv_list(actor: u32, open: bool, items: &[(FormId, i32)]) -> Msg {
    Msg::InvList {
        actor,
        open,
        items: items
            .iter()
            .map(|(i, n)| (i.0, (*n).clamp(1, i32::from(u16::MAX)) as u16))
            .collect(),
    }
}

/// The host's side (module notes).
#[allow(clippy::too_many_arguments)]
fn host(
    time: Res<Time<Real>>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: Option<ResMut<SimState>>,
    mut tables: Option<ResMut<Tables>>,
    progress: Option<Res<CoopProgress>>,
    mut st: ResMut<HostSide>,
) {
    let (Some(script), Some(sim), Some(tables), Some(progress)) = (
        script.as_deref_mut(),
        sim.as_deref_mut(),
        tables.as_deref_mut(),
        progress.as_deref(),
    ) else {
        return;
    };
    let Some(rt) = script.rt.as_mut() else { return };
    if !(tables.on && tables.host) {
        if st.on {
            *st = HostSide::default();
            rt.game.coop_party.session_ended();
            info!("co-op companions: the session ended: the guests' companions stay tied to them");
        }
        return;
    }
    st.on = true;
    let now = time.elapsed_secs();
    let connected: Vec<(u8, CharacterId)> = progress
        .joint_peers
        .iter()
        .filter(|(id, _)| progress.connected.contains(id))
        .map(|(id, (c, _))| (*id, *c))
        .collect();
    let present: BTreeMap<CharacterId, FormId> = connected
        .iter()
        .filter_map(|(id, c)| progress.peer_actors.get(id).map(|a| (*c, *a)))
        .collect();
    // Where each guest is by the pose the host heard of it: its stand-in actor's place is
    // stale while the guest is away from this world.
    rt.game.coop_party.set_spots(
        connected
            .iter()
            .filter_map(|(id, c)| {
                let &(space, feet) = progress.peer_spots.get(id)?;
                Some((*c, (FormId(space), feet)))
            })
            .collect(),
    );
    for n in with_world(rt, sim, |rt| {
        rt.game.coop_companions_tick(true, present.clone())
    }) {
        info!("co-op companions: {n}");
    }
    // What the guests asked.
    for (from, table, blob) in tables.take_actions(game::COMPANION) {
        let Some(msg) = Msg::decode(&blob).filter(|m| m.from_guest()) else {
            continue;
        };
        if from == 0 || table != 0 {
            continue;
        }
        let leader = progress.joint_peers.get(&from).map(|(c, _)| *c);
        // What the guest is, for the requests that follow.
        if let (Msg::Stats { stats, perks }, Some(ch)) = (&msg, leader) {
            let perks: Vec<(FormId, u8)> = perks.iter().map(|(p, r)| (FormId(*p), *r)).collect();
            rt.game.coop_set_traits(ch, stats, &perks);
            continue;
        }
        let (actor, info, result) = match (msg, leader) {
            // The host checks what it sees, then asks the guest's game to spend the item (a
            // guest's items are in its own game); it heals when that says it did.
            (Msg::Stimpak { actor, item }, Some(ch)) => {
                match with_world(rt, sim, |rt| {
                    rt.game
                        .coop_stimpak_check(ch, FormId(actor), FormId(item))
                }) {
                    Ok(()) => {
                        st.pending.insert(from, (actor, item, now));
                        tables.send(
                            u32::from(from),
                            game::COMPANION,
                            Msg::Spend { actor, item }.encode(),
                        );
                        continue;
                    }
                    Err(r) => (actor, item, Err(r)),
                }
            }
            (Msg::Spent { actor, item, ok }, Some(ch)) => {
                if !take_asked(&mut st.pending, from, actor, item, now) {
                    continue;
                }
                if ok {
                    (
                        actor,
                        item,
                        with_world(rt, sim, |rt| {
                            rt.game.coop_stimpak(ch, FormId(actor), FormId(item))
                        })
                        .map(|()| Answer::Done),
                    )
                } else {
                    (actor, item, Err(Refusal::NoItem))
                }
            }
            (Msg::InvOpen { actor }, Some(ch)) => {
                match with_world(rt, sim, |rt| {
                    rt.game.coop_inventory_list(ch, FormId(actor))
                }) {
                    Ok(items) => {
                        tables.send(
                            u32::from(from),
                            game::COMPANION,
                            inv_list(actor, true, &items).encode(),
                        );
                        continue;
                    }
                    Err(r) => (actor, 0, Err(r)),
                }
            }
            (Msg::InvMoves { actor, moves }, Some(ch)) => {
                let mv: Vec<(FormId, u16, bool)> = moves
                    .iter()
                    .map(|(i, c, t)| (FormId(*i), *c, *t))
                    .collect();
                let done = with_world(rt, sim, |rt| {
                    rt.game.coop_inventory_moves(ch, FormId(actor), &mv)
                });
                let refused: Vec<(u32, u16, bool)> = match &done {
                    Ok(r) => r.iter().map(|(i, c, t)| (i.0, *c, *t)).collect(),
                    // Nothing was done: the guest puts every move back.
                    Err(_) => moves.clone(),
                };
                if !refused.is_empty() {
                    info!(
                        "co-op companions: player {}: {} move(s) in {}'s inventory refused",
                        from + 1,
                        refused.len(),
                        rt.game.data.name(FormId(actor))
                    );
                    tables.send(
                        u32::from(from),
                        game::COMPANION,
                        Msg::InvRefused {
                            actor,
                            moves: refused,
                        }
                        .encode(),
                    );
                }
                // The host's list, as the guest's menu shows from now on.
                match with_world(rt, sim, |rt| {
                    rt.game.coop_inventory_list(ch, FormId(actor))
                }) {
                    Ok(items) => {
                        tables.send(
                            u32::from(from),
                            game::COMPANION,
                            inv_list(actor, false, &items).encode(),
                        );
                        continue;
                    }
                    Err(r) => (actor, 0, Err(r)),
                }
            }
            (Msg::Stimpak { actor, item }, None) => (actor, item, Err(Refusal::UnknownLeader)),
            (Msg::InvMoves { actor, moves }, None) => {
                tables.send(u32::from(from), game::COMPANION, Msg::InvRefused { actor, moves }.encode());
                (actor, 0, Err(Refusal::UnknownLeader))
            }
            (Msg::InvOpen { actor }, None) => {
                (actor, 0, Err(Refusal::UnknownLeader))
            }
            (Msg::Line { actor, info }, Some(ch)) => (
                actor,
                info,
                with_world(rt, sim, |rt| {
                    rt.game.coop_companion_line(ch, FormId(actor), FormId(info))
                })
                .map(|joined| if joined { Answer::Joined } else { Answer::Left }),
            ),
            (Msg::Wheel { actor, command }, Some(ch)) => (
                actor,
                0,
                with_world(rt, sim, |rt| {
                    rt.game.coop_wheel_command(ch, FormId(actor), command)
                })
                .map(|()| Answer::Done),
            ),
            (Msg::Line { actor, info }, None) => (actor, info, Err(Refusal::UnknownLeader)),
            (Msg::Wheel { actor, .. }, None) => (actor, 0, Err(Refusal::UnknownLeader)),
            _ => continue,
        };
        let answer = match &result {
            Ok(a) => *a,
            Err(r) => {
                info!(
                    "co-op companions: player {}'s request for {} ({info:#X}) refused: {r}{}",
                    from + 1,
                    rt.game.data.name(FormId(actor)),
                    if let Refusal::Conditions(why) = r {
                        format!(" ({why})")
                    } else {
                        String::new()
                    }
                );
                Answer::Refused(Why::of(r))
            }
        };
        if let Ok(a) = &result {
            info!(
                "co-op companions: player {}'s request for {}: {a:?}",
                from + 1,
                rt.game.data.name(FormId(actor))
            );
        }
        tables.send(
            u32::from(from),
            game::COMPANION,
            Msg::Answer {
                actor,
                info,
                answer,
            }
            .encode(),
        );
    }
    st.pending.retain(|_, (_, _, at)| now - *at <= SPEND_WAIT);
    // The party, for everyone.
    let by_character: BTreeMap<CharacterId, u8> =
        connected.iter().map(|(id, c)| (*c, *id)).collect();
    let led: Vec<(u32, u8, u8)> = rt
        .game
        .coop_party
        .links()
        .filter_map(|(a, l)| {
            Some((
                a.0,
                *by_character.get(&l.leader)?,
                rt.game.coop_led_flags(a),
            ))
        })
        .collect();
    let perks: Vec<u32> = rt
        .game
        .coop_party_perk_list()
        .into_iter()
        .map(|p| p.0)
        .collect();
    let party = Msg::Party { led, perks }.encode();
    if st.party.as_ref() != Some(&party) || now - st.party_at >= PARTY_EVERY {
        if st.party.as_ref() != Some(&party) {
            info!("co-op companions: the party: {} led companion(s)", party[1]);
        }
        tables.send(game::EVERYONE, game::COMPANION, party.clone());
        st.party = Some(party);
        st.party_at = now;
    }
    // What each guest may be offered.
    if now - st.offers_at >= OFFERS_EVERY {
        st.offers_at = now;
        let actors: Vec<FormId> = rt
            .game
            .coop_companion_lines()
            .actors
            .keys()
            .copied()
            .collect();
        let mut sends: Vec<(u8, u32, Vec<u32>)> = Vec::new();
        let mut places: Vec<(u8, &'static str, bool)> = Vec::new();
        with_world(rt, sim, |rt| {
            for &(id, ch) in &connected {
                let from = rt.game.coop_place_source(ch);
                places.push((id, from, from == "none"));
                for &a in &actors {
                    let infos: Vec<u32> = if rt.game.coop_in_reach(ch, a) {
                        rt.game
                            .coop_offers_for(ch, a)
                            .into_iter()
                            .map(|i| i.0)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    if infos != st.offered.get(&(id, a.0)).cloned().unwrap_or_default() {
                        sends.push((id, a.0, infos));
                    }
                }
            }
        });
        for (id, from, lost) in places {
            if st.place_from.insert(id, from) != Some(from) {
                info!("co-op companions: guest {id}'s place is judged by its {from}");
            }
            if lost != st.lost.contains(&id) {
                if lost {
                    st.lost.insert(id);
                } else {
                    st.lost.remove(&id);
                }
                tables.send(u32::from(id), game::COMPANION, Msg::NoPlace { lost }.encode());
            }
        }
        for (id, a, infos) in sends {
            if infos.is_empty() {
                st.offered.remove(&(id, a));
            } else {
                st.offered.insert((id, a), infos.clone());
            }
            tables.send(
                u32::from(id),
                game::COMPANION,
                Msg::Offers { actor: a, infos }.encode(),
            );
        }
        let here: BTreeSet<u8> = connected.iter().map(|(id, _)| *id).collect();
        st.offered.retain(|(id, _), _| here.contains(id));
        st.lost.retain(|id| here.contains(id));
        st.place_from.retain(|id, _| here.contains(id));
    }
}

/// A new opening list replaces the session. Queue it behind every
/// outstanding page, including the last take made while closing.
fn ready_requests(out: &mut Vec<Request>, draining: bool) -> Vec<Request> {
    let mut ready = Vec::new();
    for request in std::mem::take(out) {
        if matches!(request, Request::Inventory { .. }) {
            if draining {
                out.push(request);
                continue;
            }
            if ready.iter().any(|r| matches!(r, Request::Inventory { .. })) {
                continue;
            }
        }
        ready.push(request);
    }
    ready
}

/// An explicit refusal and an older host's unknown leader error undo the
/// same moves. Keep both counts while a local page could still be cancelled.
fn undo_refused(s: &mut InvSession, sim: &mut SimState, queued: bool, moves: &[(u32, u16, bool)]) {
    if !s.drained || queued {
        sent_mine(&mut s.last, moves);
        sent_moves(&mut s.mine, moves);
    }
    for &(item, count, take) in moves {
        let (item, n) = (FormId(item), i32::from(count));
        if !s.drained || queued {
            // A give already taken back before the refusal needs no second refund.
            let (from, to) = if take { (FormId::PLAYER_REF, s.actor) } else { (s.actor, FormId::PLAYER_REF) };
            let moved = sim.world.transfer(from, to, item, n).unwrap_or(0);
            if moved < n {
                // Some units were used or returned already. Do not send the
                // refused move again on the strength of an old menu count.
                s.traded.remove(&item);
            } else if let Some(total) = s.traded.get_mut(&item) {
                *total += if take { -n } else { n };
            }
        } else if take {
            let _ = sim.world.remove_item(FormId::PLAYER_REF, item, n);
        } else {
            let _ = sim.world.add_item(FormId::PLAYER_REF, item, n);
        }
    }
}

/// On leave, a new stream or a stalled reversal, undo only what never went to the host.
/// A sent page may already have been applied even if its answer was lost.
fn cancel_pack(mut session: Option<&mut InvSession>, sim: &mut SimState, tables: &mut Tables) {
    tables.actions_out.retain(|(_, kind, blob)| {
        if *kind != game::COMPANION {
            return true;
        }
        match Msg::decode(blob) {
            Some(Msg::InvMoves { actor, moves }) => {
                if let Some(s) = session.as_mut().filter(|s| s.actor.0 == actor) {
                    s.awaiting.pop_back();
                    sent_mine(&mut s.last, &moves);
                    sent_moves(&mut s.mine, &moves);
                    s.drained = false;
                }
                false
            }
            Some(Msg::InvOpen { .. }) => false,
            _ => true,
        }
    });
    let Some(s) = session.filter(|s| !s.drained) else { return };
    s.drained = true;
    let cur = companion_items(sim, s.actor);
    let mine = s.player_items(sim);
    let paired = paired_picture(&s.last, &cur, &s.mine, &mine);
    for &item in s.last.keys().chain(paired.keys()).collect::<BTreeSet<_>>() {
        let d = paired.get(&item).copied().unwrap_or(0) - s.last.get(&item).copied().unwrap_or(0);
        if d > 0 {
            let _ = sim.world.transfer(s.actor, FormId::PLAYER_REF, item, d);
        } else if d < 0 {
            let _ = sim.world.transfer(FormId::PLAYER_REF, s.actor, item, -d);
        }
    }
}

/// A guest's side (module notes).
fn guest(
    time: Res<Time<Real>>,
    active: Option<Res<crate::menu::ActiveMenu>>,
    mut script: Option<ResMut<ScriptState>>,
    mut sim: Option<ResMut<SimState>>,
    mut tables: Option<ResMut<Tables>>,
    mut st: ResMut<GuestSide>,
    mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>,
) {
    let (Some(script), Some(sim), Some(tables)) = (
        script.as_deref_mut(),
        sim.as_deref_mut(),
        tables.as_deref_mut(),
    ) else {
        return;
    };
    let Some(rt) = script.rt.as_mut() else { return };
    let changes = std::mem::take(&mut rt.game.coop_view.inventory_changes);
    if let Some(s) = st.inv.as_mut().filter(|s| !s.drained) {
        for (item, delta) in changes {
            let start = s.mine.get(&item).copied().unwrap_or_default();
            *s.traded.entry(item).or_insert(start) += delta;
        }
    }
    let reset = tables.reset_companion_pack || (st.on && (!tables.on || tables.host));
    if reset || st.leaving {
        tables.reset_companion_pack = false;
        st.opening = None;
        if let Some(s) = st.inv.as_ref() {
            rt.game.teammate_containers.retain(|&a| a != s.actor);
            rt.game.gaps.jip3.refresh_items_list = true;
        }
        cancel_pack(st.inv.as_mut(), sim, tables);
        // On a live guest the same inbox can already hold the old host's
        // refusal. Keep the drained session until we have read that inbox.
        if !tables.on || tables.host {
            st.inv = None;
        }
        rt.game.coop_view.inventory_actor = None;
        rt.game.coop_view.out.retain(|r| !matches!(r, Request::Inventory { .. }));
    }
    if !(tables.on && !tables.host) {
        st.leaving = false;
        if st.on
            || !st.mirrored.is_empty()
            || !rt.game.coop_view.led.is_empty()
            || !rt.game.coop_view.offers.is_empty()
        {
            st.on = false;
            let mut mirrored = std::mem::take(&mut st.mirrored);
            with_world(rt, sim, |rt| {
                fnv_game::coop_perks::sync_party_perks(&mut rt.game, &mut mirrored, &[])
            });
            rt.game.coop_view_set_led(BTreeMap::new());
            rt.game.coop_view = Default::default();
        }
        return;
    }
    st.on = true;
    let me = tables.me;
    let now = time.elapsed_secs();
    // The local outbox holds at most the last page. Only earlier pages
    // can have answers, and we still need both counts for cancellation.
    let mut queued = st.inv.is_some() && page_queued(tables);
    for (from, table, blob) in tables.take_actions(game::COMPANION) {
        // Only the host speaks to a guest here.
        let Some(msg) = Msg::decode(&blob)
            .filter(|m| !m.from_guest())
            .filter(|m| from == 0 && match m {
                Msg::Party { .. } => table == game::EVERYONE,
                _ => Some(table) == me.map(u32::from),
            })
        else {
            continue;
        };
        match msg {
            Msg::Party { led, perks } => {
                let mine: BTreeMap<FormId, u8> = led
                    .iter()
                    .filter(|(_, p, _)| Some(*p) == me)
                    .map(|(a, _, f)| (FormId(*a), *f))
                    .collect();
                if mine != rt.game.coop_view.led {
                    info!(
                        "co-op companions: this player leads {} companion(s)",
                        mine.len()
                    );
                }
                if st.opening.is_some_and(|(a, _)| !mine.contains_key(&a)) {
                    st.opening = None;
                }
                rt.game.coop_view.out.retain(|r| !matches!(r, Request::Inventory { actor } if !mine.contains_key(actor)));
                if let Some(s) = st.inv.as_mut().filter(|s| !mine.contains_key(&s.actor)) {
                    rt.game.teammate_containers.retain(|&a| a != s.actor);
                    cancel_pack(Some(s), sim, tables);
                    queued = false;
                }
                rt.game.coop_view_set_led(mine);
                let want: Vec<FormId> = perks.into_iter().map(FormId).collect();
                let mut mirrored = std::mem::take(&mut st.mirrored);
                let (given, taken) = with_world(rt, sim, |rt| {
                    fnv_game::coop_perks::sync_party_perks(&mut rt.game, &mut mirrored, &want)
                });
                st.mirrored = mirrored;
                if !given.is_empty() || !taken.is_empty() {
                    info!(
                        "co-op companions: the party's perks: {} given, {} taken back",
                        given.len(),
                        taken.len()
                    );
                }
            }
            Msg::Offers { actor, infos } => {
                let infos: Vec<FormId> = infos.into_iter().map(FormId).collect();
                if infos.is_empty() {
                    rt.game.coop_view.offers.remove(&FormId(actor));
                } else {
                    rt.game.coop_view.offers.insert(FormId(actor), infos);
                }
            }
            Msg::NoPlace { lost } => {
                if rt.game.coop_view.lost != lost {
                    info!("co-op companions: the host {} this player", if lost { "cannot find" } else { "found" });
                }
                rt.game.coop_view.lost = lost;
            }
            Msg::Answer { actor, answer, info } => {
                if info == 0 && matches!(answer, Answer::Refused(_)) {
                    // An error can end a refusal instead of a list. Older hosts
                    // sent only the error when they did not know the leader.
                    if let Some(s) = st.inv.as_mut().filter(|s| {
                        s.actor.0 == actor && s.awaiting.len() > usize::from(queued)
                            && (s.awaiting[0].is_empty() || answer == Answer::Refused(Why::UnknownLeader))
                    }) {
                        let page = s.awaiting.pop_front().unwrap();
                        s.held_since = None;
                        if !page.is_empty() {
                            undo_refused(s, sim, queued, &page);
                            rt.game.gaps.jip3.refresh_items_list = true;
                        }
                    } else if st.opening.is_some_and(|(a, _)| a.0 == actor) {
                        st.opening = None;
                    }
                }
                let words = answer_words(answer, &rt.game.data.name(FormId(actor)));
                if !words.is_empty() {
                    say(&mut corner, words);
                }
            }
            // The host asks this game to spend the stimpak it checked: it does when it has one.
            Msg::Spend { actor, item } => {
                let ok = with_world(rt, sim, |rt| rt.game.coop_spend_item(FormId(item)));
                if !ok {
                    say(
                        &mut corner,
                        answer_words(
                            Answer::Refused(Why::NoItem),
                            &rt.game.data.name(FormId(actor)),
                        ),
                    );
                }
                tables.send(0, game::COMPANION, Msg::Spent { actor, item, ok }.encode());
            }
            // The host's list of the companion's items: the menu shows it.
            Msg::InvList { actor, open, items } => {
                let items: Vec<(FormId, i32)> = items
                    .into_iter()
                    .map(|(i, n)| (FormId(i), i32::from(n)))
                    .collect();
                let actor = FormId(actor);
                // A list that is not asked for (no menu of this companion open, not the
                // one just asked) shows nothing.
                let current = if open {
                    st.opening.take_if(|(a, _)| *a == actor).is_some() && !rt.game.is_dead(actor)
                } else {
                    st.inv.as_mut().filter(|s| s.actor == actor).is_some_and(|s| {
                        if s.awaiting.len() <= usize::from(queued) {
                            return false;
                        }
                        s.held_since = None;
                        answer_is_current(&mut s.awaiting) && !s.drained
                    })
                };
                if current {
                    let last: BTreeMap<FormId, i32> = items.iter().copied().collect();
                    // A reply to a set sent a moment ago must not wipe the moves made
                    // since: they stay on the picture and are sent next.
                    let shown = match st.inv.as_mut() {
                        Some(s) if !open && s.actor == actor => {
                            let cur = companion_items(sim, actor);
                            let mine = s.player_items(sim);
                            let paired = paired_picture(&s.last, &cur, &s.mine, &mine);
                            // The host may have spent a unit the menu just took.
                            // A picture cannot go below zero, so undo the excess
                            // before rebasing or that take would never be sent.
                            for (&item, &before) in &s.last {
                                let taken = before - paired.get(&item).copied().unwrap_or(0);
                                let excess = taken - last.get(&item).copied().unwrap_or(0);
                                if excess > 0 {
                                    let _ = sim.world.remove_item(FormId::PLAYER_REF, item, excess);
                                    if let Some(n) = s.traded.get_mut(&item) {
                                        *n -= excess;
                                    }
                                }
                            }
                            with_unsent(&items, &s.last, &paired)
                        }
                        _ => items,
                    };
                    with_world(rt, sim, |rt| rt.game.coop_inventory_show(actor, &shown, open));
                    if open {
                        let mine = sim.world.inventory_mut(FormId::PLAYER_REF)
                            .map(|i| i.iter().collect()).unwrap_or_default();
                        st.inv = Some(InvSession {
                            actor,
                            last,
                            mine,
                            traded: BTreeMap::new(),
                            seen_open: false,
                            at: now,
                            sent: now,
                            backlog: false,
                            held_since: None,
                            awaiting: VecDeque::new(),
                            drained: false,
                        });
                    } else if let Some(s) = st.inv.as_mut() {
                        s.last = last;
                        rt.game.gaps.jip3.refresh_items_list = true;
                    }
                }
            }
            // Moves the host did not do: the player's side goes back.
            Msg::InvRefused { actor, moves } => {
                let Some(s) = st.inv.as_mut().filter(|s| s.actor.0 == actor) else { continue };
                if moves.is_empty()
                    || moves.iter().map(|m| m.0).collect::<BTreeSet<_>>().len() != moves.len()
                {
                    continue;
                }
                // Replies are ordered. A matching later page means the
                // earlier answers were lost. Never match the local outbox.
                let sent = s.awaiting.len().saturating_sub(usize::from(queued));
                let Some(index) = s.awaiting.iter().take(sent)
                    .position(|page| moves.iter().all(|m| page.contains(m)))
                else { continue };
                s.awaiting.drain(..index);
                s.awaiting[0].clear();
                s.held_since = None;
                let took = moves.iter().any(|m| m.2);
                undo_refused(s, sim, queued, &moves);
                rt.game.gaps.jip3.refresh_items_list = true;
                let name = rt.game.data.name(FormId(actor));
                say(
                    &mut corner,
                    if took {
                        trf("{name} no longer has that", &[("name", &name)])
                    } else {
                        trf("{name} did not take that", &[("name", &name)])
                    },
                );
            }
            Msg::Line { .. }
            | Msg::Wheel { .. }
            | Msg::Stats { .. }
            | Msg::Stimpak { .. }
            | Msg::InvOpen { .. }
            | Msg::InvMoves { .. }
            | Msg::Spent { .. } => {}
        }
    }
    if let Some(s) = st.inv.as_mut().filter(|s| rt.game.is_dead(s.actor)) {
        rt.game.teammate_containers.retain(|&a| a != s.actor);
        cancel_pack(Some(s), sim, tables);
        queued = false;
    }
    // The companion inventory menu: what it moved goes to the host in sets.
    if let Some(s) = st.inv.as_mut().filter(|s| !s.drained) {
        let open = active.as_deref().and_then(|a| a.0.as_ref())
            .is_some_and(|m| m.companion_pack && m.mode == crate::menu::Mode::Container(s.actor));
        s.seen_open |= open;
        let closed = (s.seen_open && !open) || (!s.seen_open && now - s.at > MENU_WAIT);
        if closed && !s.seen_open {
            // A script opening can wait behind another menu longer than MENU_WAIT.
            // Never let it open later as an ordinary container.
            rt.game.teammate_containers.retain(|&a| a != s.actor);
        }
        let gap = if s.backlog || closed { MOVES_GAP } else { MOVES_EVERY };
        if !queued && now - s.sent >= gap {
            let cur = companion_items(sim, s.actor);
            let mine_now = s.player_items(sim);
            let paired = paired_picture(&s.last, &cur, &s.mine, &mine_now);
            if paired != cur {
                // A change the player's side does not mirror: back to what the host holds.
                info!(
                    "co-op companions: {}'s inventory changed without a move of the player's: shown as the host holds it",
                    rt.game.data.name(s.actor)
                );
                let actor = s.actor;
                with_world(rt, sim, |rt| {
                    let list: Vec<(FormId, i32)> = paired.iter().map(|(i, n)| (*i, *n)).collect();
                    rt.game.coop_inventory_show(actor, &list, false);
                    rt.game.gaps.jip3.refresh_items_list = true;
                });
            }
            let (moves, more) = next_moves(&s.last, &paired, &s.awaiting);
            if !moves.is_empty() {
                tables.send(
                    0,
                    game::COMPANION,
                    Msg::InvMoves {
                        actor: s.actor.0,
                        moves: moves.clone(),
                    }
                    .encode(),
                );
                sent_moves(&mut s.last, &moves);
                sent_mine(&mut s.mine, &moves);
                s.awaiting.push_back(moves);
                queued = true;
            }
            s.backlog = more;
            s.sent = now;
            // A menu that closed with moves waiting stays until the last set went out.
            s.drained = closed && !more;
            if closed && more && !queued {
                if now - *s.held_since.get_or_insert(now) >= REVERSE_WAIT {
                    // Only reversals remain. Leave sent pages for a late refusal.
                    cancel_pack(Some(s), sim, tables);
                }
            } else {
                s.held_since = None;
            }
        }
    }
    if reset || st.inv.as_ref().is_some_and(|s| s.drained && s.awaiting.is_empty()) {
        st.inv = None;
    }
    // Even after close, protect the picture used to cancel a locally queued page.
    rt.game.coop_view.inventory_actor = st.inv.as_ref().filter(|s| !s.drained || queued).map(|s| s.actor);
    // What this guest asks, after what it is (the conditions of the host's run read it).
    if st.opening.is_some_and(|(_, at)| now - at > MENU_WAIT) {
        st.opening = None;
    }
    let draining = rt.game.coop_view.inventory_actor.is_some() || st.opening.is_some();
    let asks = ready_requests(&mut rt.game.coop_view.out, draining);
    if !asks.is_empty() {
        let (stats, perks) = with_world(rt, sim, |rt| rt.game.coop_my_traits());
        let perks = perks.into_iter().map(|(p, r)| (p.0, r)).collect();
        tables.send(0, game::COMPANION, Msg::Stats { stats, perks }.encode());
    }
    for r in asks {
        let msg = match r {
            Request::Stimpak { actor, item } => Msg::Stimpak {
                actor: actor.0,
                item: item.0,
            },
            Request::Inventory { actor } => {
                st.opening = Some((actor, now));
                Msg::InvOpen { actor: actor.0 }
            }
            Request::Line { actor, info } => Msg::Line {
                actor: actor.0,
                info: info.0,
            },
            Request::Wheel { actor, command } => Msg::Wheel {
                actor: actor.0,
                command,
            },
        };
        tables.send(0, game::COMPANION, msg.encode());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inv(list: &[(u32, i32)]) -> BTreeMap<FormId, i32> {
        list.iter().map(|&(i, n)| (FormId(i), n)).collect()
    }

    const ACTOR: FormId = FormId(0x901);
    const TAKE: FormId = FormId(0x902);
    const GIVE: FormId = FormId(0x903);

    fn pack() -> App {
        pack_with(vec![(TAKE.0, 2)])
    }

    fn pack_with(items: Vec<(u32, u16)>) -> App {
        use crate::sim::test_world::{item_base, placed, sim};
        let mut state = sim(
            items.iter().map(|&(id, _)| item_base(id)).chain([item_base(GIVE.0)]).collect(),
            vec![placed(ACTOR.0, FormId::PLAYER_BASE.0)],
        );
        state.world.add_item(FormId::PLAYER_REF, GIVE, 3).unwrap();
        let list = Msg::InvList { actor: ACTOR.0, open: true, items };
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .insert_resource(GuestSide { opening: Some((ACTOR, 0.0)), ..Default::default() })
            .insert_resource(ScriptState::over_no_plugins())
            .insert_resource(state)
            .insert_resource(Tables {
                on: true,
                me: Some(1),
                actions_in: vec![(0, 1, game::COMPANION, list.encode())],
                ..Default::default()
            })
            .add_systems(Update, guest);
        app.update();
        let mut menu = crate::menu::model::MenuModel::test_empty(crate::menu::Mode::Container(ACTOR));
        menu.companion_pack = true;
        app.insert_resource(crate::menu::ActiveMenu(Some(menu)));
        app.update();
        app
    }

    fn exchange(app: &mut App) {
        let mut state = app.world_mut().resource_mut::<SimState>();
        assert_eq!(state.world.transfer(ACTOR, FormId::PLAYER_REF, TAKE, 1).unwrap(), 1);
        assert_eq!(state.world.transfer(FormId::PLAYER_REF, ACTOR, GIVE, 2).unwrap(), 2);
    }

    fn advance(app: &mut App) {
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(1));
        app.update();
    }

    fn sent_exchange() -> App {
        let mut app = pack();
        exchange(&mut app);
        advance(&mut app);
        // The link accepted this page. Its reply has not arrived.
        assert!(page_queued(app.world().resource::<Tables>()));
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        app
    }

    fn close_with_queued_take() -> App {
        let mut app = sent_exchange();
        app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, TAKE, 1).unwrap();
        app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
        advance(&mut app);
        assert!(page_queued(app.world().resource::<Tables>()));
        app
    }

    #[test]
    fn the_host_protects_a_default_weapon_and_a_newly_marked_quest_item() {
        use crate::sim::test_world::{item_base, placed, sim};
        use fnv_sim::forms::{BaseData, ItemKind};
        let mut base = item_base(TAKE.0);
        let BaseData::Item(w) = &mut base.data else { unreachable!() };
        w.kind = ItemKind::Weapon;
        w.non_playable = true;
        let mut actor = placed(ACTOR.0, FormId::PLAYER_BASE.0);
        actor.cell = Some(FormId(7));
        let mut state = sim(vec![base, item_base(GIVE.0)], vec![actor]);
        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
            let g = &mut rt.game;
            g.coop_party.claim(ACTOR, 1).unwrap();
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(7), [0.0; 3]))]));
            g.extra.entry(ACTOR).or_default().actor_values.insert(fnv_game::actor_values::CARRY_WEIGHT, 10.0);
            g.world.add_item(ACTOR, TAKE, 1).unwrap();
            g.world.add_item(ACTOR, GIVE, 1).unwrap();
            g.world.set_quest_object(GIVE, true);
            let ask = [(TAKE, 1, true), (GIVE, 1, true)];
            assert_eq!(g.coop_inventory_moves(1, ACTOR, &ask).unwrap(), ask);
            assert_eq!(g.world.item_count(ACTOR, TAKE).unwrap(), 1);
            assert_eq!(g.world.item_count(ACTOR, GIVE).unwrap(), 1);
        });
    }

    #[test]
    fn a_refused_plain_take_cannot_make_space_for_a_give() {
        use crate::sim::test_world::{item_base, placed, sim};
        let mut actor = placed(ACTOR.0, FormId::PLAYER_BASE.0);
        actor.cell = Some(FormId(7));
        let mut state = sim(vec![item_base(TAKE.0)], vec![actor]);
        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
            let g = &mut rt.game;
            g.coop_party.claim(ACTOR, 1).unwrap();
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(7), [0.0; 3]))]));
            g.world.add_item(ACTOR, TAKE, i32::MAX - 1).unwrap();
            g.world.add_item_at_condition(ACTOR, TAKE, 1, Some(0.5)).unwrap();
            let ask = [(TAKE, 1, true), (TAKE, 1, false)];
            assert_eq!(g.coop_inventory_moves(1, ACTOR, &ask).unwrap(), ask);
            assert_eq!(g.world.item_count(ACTOR, TAKE).unwrap(), i32::MAX);
        });
    }

    #[test]
    fn refreshing_counts_keeps_the_worn_outfit_without_replacing_a_take() {
        use crate::sim::test_world::{item_base, placed, sim};
        use fnv_sim::forms::{BaseData, ItemKind};
        let mut armor = item_base(TAKE.0);
        let mut weapon = item_base(GIVE.0);
        let BaseData::Item(a) = &mut armor.data else { unreachable!() };
        a.kind = ItemKind::Armor;
        a.slots = Some(4);
        let BaseData::Item(w) = &mut weapon.data else { unreachable!() };
        w.kind = ItemKind::Weapon;
        w.non_playable = true;
        let mut state = sim(vec![armor, weapon], vec![placed(ACTOR.0, FormId::PLAYER_BASE.0)]);
        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
            let g = &mut rt.game;
            g.world.wear_as(ACTOR, &[TAKE, GIVE]).unwrap();
            let both = vec![TAKE, GIVE];
            assert_eq!(g.world.equipment(ACTOR).unwrap(), both);
            g.coop_inventory_show(ACTOR, &[(TAKE, 1), (GIVE, 1)], true);
            assert_eq!(g.world.equipment(ACTOR).unwrap(), both);
            g.coop_inventory_show(ACTOR, &[(GIVE, 1)], false);
            assert_eq!(g.world.equipment(ACTOR).unwrap(), [GIVE]);
            assert_eq!(g.world.item_count(ACTOR, TAKE).unwrap(), 0);
        });
    }

    #[test]
    fn a_first_look_uses_the_hosts_starting_items_and_preserves_damaged_units() {
        use crate::sim::test_world::{item_base, placed, sim};
        use fnv_sim::forms::{ActorBase, BaseData, Entry};
        let mut base = item_base(0x904);
        base.sig = *b"NPC_";
        base.data = BaseData::Actor(ActorBase { entries: vec![Entry::new(TAKE, 2)], attributes: None });
        let mut actor = placed(ACTOR.0, base.id.0);
        actor.cell = Some(FormId(7));
        let mut state = sim(vec![base.clone(), item_base(TAKE.0)], vec![actor]);
        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
            let g = &mut rt.game;
            g.coop_party.claim(ACTOR, 1).unwrap();
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(7), [0.0; 3]))]));
            assert_eq!(g.coop_inventory_list(1, ACTOR).unwrap(), [(TAKE, 2)]);
            g.world.add_item_at_condition(ACTOR, TAKE, 1, Some(0.5)).unwrap();
            assert!(g.coop_inventory_list(1, ACTOR).unwrap().is_empty(), "no plain stand-in for a mixed stack");
            let ask = [(TAKE, 1, true)];
            assert_eq!(g.coop_inventory_moves(1, ACTOR, &ask).unwrap(), ask);
            assert_eq!(g.world.item_count(ACTOR, TAKE).unwrap(), 3);
            assert_eq!(g.coop_inventory_moves(2, ACTOR, &ask), Err(Refusal::NotYours));
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(8), [0.0; 3]))]));
            assert_eq!(g.coop_inventory_moves(1, ACTOR, &ask), Err(Refusal::OutOfReach));
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(7), [0.0; 3]))]));
            g.extra.entry(ACTOR).or_default().dead = true;
            assert_eq!(g.coop_inventory_list(1, ACTOR), Err(Refusal::OutOfReach));
            assert_eq!(g.coop_inventory_moves(1, ACTOR, &[(TAKE, 1, false)]), Err(Refusal::OutOfReach));
            assert_eq!(g.world.item_count(ACTOR, TAKE).unwrap(), 3);
        });
        // A fresh guest's own starting items must not be added to the list.
        let mut guest = sim(vec![base, item_base(TAKE.0)], vec![placed(ACTOR.0, 0x904)]);
        with_world(script.rt.as_mut().unwrap(), &mut guest, |rt| rt.game.coop_inventory_show(ACTOR, &[(TAKE, 1)], true));
        assert_eq!(guest.world.item_count(ACTOR, TAKE).unwrap(), 1);
    }

    #[test]
    fn the_host_equips_replacement_armour_after_a_guest_trade() {
        use crate::sim::test_world::{item_base, placed, sim};
        use fnv_sim::forms::{BaseData, ItemKind};
        let armor = |id: FormId| {
            let mut base = item_base(id.0);
            base.sig = *b"ARMO";
            let BaseData::Item(a) = &mut base.data else { unreachable!() };
            a.kind = ItemKind::Armor;
            a.slots = Some(4);
            base
        };
        let mut actor = placed(ACTOR.0, FormId::PLAYER_BASE.0);
        actor.cell = Some(FormId(7));
        let mut state = sim(vec![armor(TAKE), armor(GIVE)], vec![actor]);
        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
            let g = &mut rt.game;
            g.coop_party.claim(ACTOR, 1).unwrap();
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(7), [0.0; 3]))]));
            g.extra.entry(ACTOR).or_default().actor_values.insert(fnv_game::actor_values::CARRY_WEIGHT, 10.0);
            g.world.add_item(ACTOR, TAKE, 1).unwrap();
            g.world.outfit(ACTOR).unwrap();
            assert_eq!(g.world.equipment(ACTOR).unwrap(), [TAKE]);
            let moves = [(TAKE, 1, true), (GIVE, 1, false)];
            assert!(g.coop_inventory_moves(1, ACTOR, &moves).unwrap().is_empty());
            assert_eq!(g.world.equipment(ACTOR).unwrap(), [GIVE]);
        });
    }

    #[test]
    fn a_host_that_lost_the_leader_returns_the_whole_page() {
        let moves = vec![(GIVE.0, 1, false)];
        let ask = Msg::InvMoves { actor: ACTOR.0, moves: moves.clone() };
        let mut app = App::new();
        app.init_resource::<Time<Real>>()
            .init_resource::<HostSide>()
            .init_resource::<CoopProgress>()
            .insert_resource(ScriptState::over_no_plugins())
            .insert_resource(crate::sim::test_world::sim(vec![], vec![]))
            .insert_resource(Tables {
                on: true, host: true, me: Some(0),
                actions_in: vec![(2, 0, game::COMPANION, ask.encode())],
                ..Default::default()
            })
            .add_systems(Update, host);
        app.update();
        let refused = Msg::InvRefused { actor: ACTOR.0, moves };
        assert!(app.world().resource::<Tables>().actions_out.contains(&(2, game::COMPANION, refused.encode())));
    }

    #[test]
    fn using_a_take_or_replacing_a_gift_before_the_next_page_keeps_the_move() {
        use crate::menu::model::{Command, MenuModel};
        use crate::sim::test_world::{item_base, placed, sim};
        for take in [true, false] {
            let mut app = pack();
            let mut bases = [item_base(TAKE.0), item_base(GIVE.0)];
            for b in &mut bases {
                b.name = Some(format!("Item {}", b.id.0));
            }
            let mut state = sim(bases.into(), vec![placed(ACTOR.0, FormId::PLAYER_BASE.0)]);
            state.world.add_item(ACTOR, TAKE, 2).unwrap();
            state.world.add_item(FormId::PLAYER_REF, GIVE, 3).unwrap();
            let mut menu = MenuModel::open_container(&mut state.world, ACTOR).unwrap();
            menu.companion_pack = true;
            let cmd = if take { Command::TakeAll } else { Command::StoreAll };
            let mut script = app.world_mut().resource_mut::<ScriptState>();
            assert!(crate::menu::apply_in_play(&mut menu, &mut state, Some(&mut script), cmd).changed);
            let movement = if take {
                state.world.remove_item(FormId::PLAYER_REF, TAKE, 2).unwrap();
                (TAKE.0, 2, true)
            } else {
                state.world.add_item(FormId::PLAYER_REF, GIVE, 3).unwrap();
                (GIVE.0, 3, false)
            };
            app.insert_resource(state);
            app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
            advance(&mut app);
            let page = Msg::InvMoves { actor: ACTOR.0, moves: vec![movement] };
            assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, page.encode())]);
        }
    }

    #[test]
    fn a_guest_sends_both_sides_of_a_companion_exchange_from_the_played_world() {
        let mut app = pack();
        exchange(&mut app);
        advance(&mut app);
        let moves = Msg::InvMoves { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true), (GIVE.0, 2, false)] };
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, moves.encode())]);
        // A second take precedes the answer to the first. It must wait
        // while the first page is still in the local outbox.
        {
            let mut state = app.world_mut().resource_mut::<SimState>();
            state.world.transfer(ACTOR, FormId::PLAYER_REF, TAKE, 1).unwrap();
        }
        advance(&mut app);
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, moves.encode())]);
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        let list = Msg::InvList { actor: ACTOR.0, open: false, items: vec![(TAKE.0, 1), (GIVE.0, 2)] };
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::COMPANION, list.encode()));
        advance(&mut app);
        let tail = Msg::InvMoves { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true)] };
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, tail.encode())]);
    }

    #[test]
    fn hidden_weight_still_counts_when_the_host_decides_a_gift() {
        use crate::sim::test_world::{item_base, placed, sim};
        let mut actor = placed(ACTOR.0, FormId::PLAYER_BASE.0);
        actor.cell = Some(FormId(7));
        let mut state = sim(vec![item_base(TAKE.0), item_base(GIVE.0)], vec![actor]);
        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
            let g = &mut rt.game;
            g.coop_party.claim(ACTOR, 1).unwrap();
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(7), [0.0; 3]))]));
            g.extra.entry(ACTOR).or_default().actor_values.insert(fnv_game::actor_values::CARRY_WEIGHT, 1.0);
            g.world.add_item_at_condition(ACTOR, TAKE, 1, Some(0.5)).unwrap();
            assert!(g.coop_inventory_list(1, ACTOR).unwrap().is_empty());
            let both = [(GIVE, 2, false)];
            assert_eq!(g.coop_inventory_moves(1, ACTOR, &both).unwrap(), both);
            assert_eq!(g.world.item_count(ACTOR, GIVE).unwrap(), 0);
            assert!(g.coop_inventory_moves(1, ACTOR, &[(GIVE, 1, false)]).unwrap().is_empty());
            assert_eq!(g.world.carried_weight(ACTOR).unwrap(), 1.0);
        });
    }

    #[test]
    fn a_reply_missing_the_last_unit_cannot_grant_an_unsent_take() {
        let mut app = sent_exchange();
        app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, TAKE, 1).unwrap();
        let list = Msg::InvList { actor: ACTOR.0, open: false, items: vec![(GIVE.0, 2)] };
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::COMPANION, list.encode()));
        advance(&mut app);
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF)[&TAKE], 1);
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn an_expired_open_cannot_resurface_as_an_ordinary_container() {
        let mut app = pack();
        app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
        app.world_mut().resource_mut::<GuestSide>().inv.as_mut().unwrap().seen_open = false;
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(6));
        app.update();
        let game = &app.world().resource::<ScriptState>().rt.as_ref().unwrap().game;
        assert!(game.coop_view.inventory_actor.is_none());
        assert!(!game.teammate_containers.contains(&ACTOR));
    }

    #[test]
    fn a_dead_or_reassigned_companion_cancels_the_unsent_trade() {
        for dead in [true, false] {
            let mut app = pack();
            exchange(&mut app);
            advance(&mut app);
            if dead {
                app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.extra.entry(ACTOR).or_default().dead = true;
            } else {
                let party = Msg::Party { led: vec![(ACTOR.0, 2, 0)], perks: vec![] };
                app.world_mut().resource_mut::<Tables>().actions_in.push((0, game::EVERYONE, game::COMPANION, party.encode()));
            }
            advance(&mut app);
            assert!(!page_queued(app.world().resource::<Tables>()));
            assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(GIVE.0, 3)]));
            assert!(app.world().resource::<GuestSide>().inv.is_none());
        }
    }

    #[test]
    fn a_closed_pack_cannot_reopen_ahead_of_a_locally_refused_page() {
        let mut app = pack();
        exchange(&mut app);
        app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.coop_view.out
            .push(Request::Inventory { actor: ACTOR });
        advance(&mut app);
        advance(&mut app);
        let page = Msg::InvMoves { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true), (GIVE.0, 2, false)] };
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, page.encode())]);
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        advance(&mut app);
        let out = &app.world().resource::<Tables>().actions_out;
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].2, Msg::InvOpen { actor: ACTOR.0 }.encode());
    }

    #[test]
    fn a_plain_gift_cannot_disappear_into_a_mixed_stack() {
        use crate::sim::test_world::{item_base, placed, sim};
        let mut actor = placed(ACTOR.0, FormId::PLAYER_BASE.0);
        actor.cell = Some(FormId(7));
        let mut state = sim(vec![item_base(GIVE.0)], vec![actor]);
        let mut script = ScriptState::over_no_plugins();
        with_world(script.rt.as_mut().unwrap(), &mut state, |rt| {
            let g = &mut rt.game;
            g.coop_party.claim(ACTOR, 1).unwrap();
            g.coop_party.set_spots(BTreeMap::from([(1, (FormId(7), [0.0; 3]))]));
            g.extra.entry(ACTOR).or_default().actor_values.insert(fnv_game::actor_values::CARRY_WEIGHT, 10.0);
            g.world.add_item_at_condition(ACTOR, GIVE, 1, Some(0.5)).unwrap();
            assert!(g.coop_inventory_list(1, ACTOR).unwrap().is_empty());
            let gift = [(GIVE, 1, false)];
            assert_eq!(g.coop_inventory_moves(1, ACTOR, &gift).unwrap(), gift);
            assert_eq!(g.world.item_count(ACTOR, GIVE).unwrap(), 1);
        });
    }

    #[test]
    fn a_stall_before_the_first_list_keeps_the_second_refusal_matchable() {
        let mut app = sent_exchange();
        app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, TAKE, 1).unwrap();
        advance(&mut app);
        let second = Msg::InvMoves { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true)] };
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, second.encode())]);
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        let list = Msg::InvList { actor: ACTOR.0, open: false, items: vec![(TAKE.0, 1), (GIVE.0, 2)] };
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::COMPANION, list.encode()));
        app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs(4));
        app.update();
        assert_eq!(companion_items(app.world().resource::<SimState>(), ACTOR), inv(&[(GIVE.0, 2)]));
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true)] };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![
            (0, 1, game::COMPANION, refusal.encode()),
            (0, 1, game::COMPANION, list.encode()),
        ];
        advance(&mut app);
        let state = app.world().resource::<SimState>();
        assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 1)]));
        assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 1), (GIVE.0, 2)]));
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn a_refusal_skips_a_missing_answer_but_never_matches_the_unsent_tail() {
        let mut app = pack();
        app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, TAKE, 1).unwrap();
        advance(&mut app);
        let first = Msg::InvMoves { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true)] };
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, first.encode())]);
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        exchange(&mut app);
        advance(&mut app);
        // The take alone matches the first page. The gift pins this refusal to the second.
        let moves = vec![(TAKE.0, 1, true), (GIVE.0, 2, false)];
        let second = Msg::InvMoves { actor: ACTOR.0, moves: moves.clone() };
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, second.encode())]);
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves };
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::COMPANION, refusal.encode()));
        advance(&mut app);
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(TAKE.0, 2), (GIVE.0, 1)]));
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        let list = Msg::InvList { actor: ACTOR.0, open: false, items: vec![(TAKE.0, 1)] };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![
            (0, 1, game::COMPANION, refusal.encode()),
            (0, 1, game::COMPANION, list.encode()),
        ];
        advance(&mut app);
        let state = app.world().resource::<SimState>();
        assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 3)]));
        assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 1)]));
        assert!(app.world().resource::<GuestSide>().inv.as_ref().unwrap().awaiting.is_empty());
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn an_unknown_leader_error_with_or_without_a_refusal_returns_one_sent_page() {
        for explicit in [false, true] {
            let mut app = close_with_queued_take();
            let error = |info| Msg::Answer { actor: ACTOR.0, info, answer: Answer::Refused(Why::UnknownLeader) }.encode();
            app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::COMPANION, error(7)));
            advance(&mut app);
            assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(TAKE.0, 2), (GIVE.0, 1)]));
            if explicit {
                let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true), (GIVE.0, 2, false)] };
                app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::COMPANION, refusal.encode()));
            }
            app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::COMPANION, error(0)));
            advance(&mut app);
            let state = app.world().resource::<SimState>();
            assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 3)]));
            assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 1)]));
            assert!(page_queued(app.world().resource::<Tables>()));
            assert_eq!(app.world().resource::<GuestSide>().inv.as_ref().unwrap().awaiting.len(), 1);
        }
    }

    #[test]
    fn a_full_page_of_held_reversals_leaves_other_items_free_to_send() {
        let last = 0xa00 + fnv_game::coop_companions::MOVES_MAX as u32;
        let mut app = pack_with((0xa00..=last).map(|id| (id, 1)).collect());
        for id in 0xa00..last {
            app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, FormId(id), 1).unwrap();
        }
        advance(&mut app);
        assert!(page_queued(app.world().resource::<Tables>()));
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        for id in 0xa00..last {
            app.world_mut().resource_mut::<SimState>().world.transfer(FormId::PLAYER_REF, ACTOR, FormId(id), 1).unwrap();
        }
        app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, FormId(last), 1).unwrap();
        app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
        advance(&mut app);
        let page = Msg::InvMoves { actor: ACTOR.0, moves: vec![(last, 1, true)] };
        assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, page.encode())]);
    }

    #[test]
    fn a_closed_pack_releases_a_stalled_reversal_and_still_takes_a_late_refusal() {
        let mut app = sent_exchange();
        app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, GIVE, 1).unwrap();
        app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
        let other = FormId(0x904);
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.coop_view.out
            .push(Request::Inventory { actor: other });
        advance(&mut app);
        for _ in 0..9 {
            advance(&mut app);
        }
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF)[&GIVE], 2);
        advance(&mut app);
        let out = &app.world().resource::<Tables>().actions_out;
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].2, Msg::InvOpen { actor: other.0 }.encode());
        let state = app.world().resource::<SimState>();
        assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 1)]));
        assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 1), (GIVE.0, 2)]));
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(GIVE.0, 2, false)] };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![(0, 1, game::COMPANION, refusal.encode()); 2];
        advance(&mut app);
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 3)]));
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn taking_back_a_gift_before_its_refusal_neither_sends_a_take_nor_refunds_twice() {
        let mut app = sent_exchange();
        app.world_mut().resource_mut::<SimState>().world.transfer(ACTOR, FormId::PLAYER_REF, GIVE, 1).unwrap();
        app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
        advance(&mut app);
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(GIVE.0, 2, false)] };
        let list = Msg::InvList { actor: ACTOR.0, open: false, items: vec![(TAKE.0, 1)] };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![
            (0, 1, game::COMPANION, refusal.encode()),
            (0, 1, game::COMPANION, list.encode()),
        ];
        advance(&mut app);
        let state = app.world().resource::<SimState>();
        assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 3)]));
        assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 1)]));
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn the_leave_save_waits_for_rollback_and_the_reply_to_the_sent_page() {
        let mut app = close_with_queued_take();
        assert!(app.world_mut().resource_mut::<GuestSide>().wait_for_pack(false));
        advance(&mut app);
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 1)]));
        assert!(app.world_mut().resource_mut::<GuestSide>().wait_for_pack(false));
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true), (GIVE.0, 2, false)] };
        let error = Msg::Answer { actor: ACTOR.0, info: 0, answer: Answer::Refused(Why::OutOfReach) };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![
            (0, 1, game::COMPANION, refusal.encode()),
            (0, 1, game::COMPANION, error.encode()),
        ];
        advance(&mut app);
        assert!(!app.world_mut().resource_mut::<GuestSide>().wait_for_pack(false));
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(GIVE.0, 3)]));
    }

    #[test]
    fn the_leave_deadline_never_replays_or_undoes_an_unanswered_sent_page() {
        let mut app = sent_exchange();
        assert!(app.world_mut().resource_mut::<GuestSide>().wait_for_pack(false));
        advance(&mut app);
        assert!(!app.world_mut().resource_mut::<GuestSide>().wait_for_pack(true));
        app.world_mut().resource_mut::<Tables>().on = false;
        advance(&mut app);
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 1)]));
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn a_refusal_after_close_still_allows_the_unsent_last_take_to_be_cancelled() {
        let mut app = close_with_queued_take();
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true)] };
        let list = Msg::InvList { actor: ACTOR.0, open: false, items: vec![(TAKE.0, 2), (GIVE.0, 2)] };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![
            (0, 1, game::COMPANION, refusal.encode()),
            (0, 1, game::COMPANION, list.encode()),
        ];
        advance(&mut app);
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF)[&TAKE], 1);
        app.world_mut().resource_mut::<Tables>().on = false;
        advance(&mut app);
        let state = app.world().resource::<SimState>();
        assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(GIVE.0, 1)]));
        assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 2), (GIVE.0, 2)]));
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn a_restart_does_not_discard_a_refusal_already_in_the_inbox() {
        let mut app = close_with_queued_take();
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(TAKE.0, 1, true), (GIVE.0, 2, false)] };
        let mut tables = app.world_mut().resource_mut::<Tables>();
        tables.actions_in.push((0, 1, game::COMPANION, refusal.encode()));
        tables.reset_companion_pack = true;
        advance(&mut app);
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF), inv(&[(GIVE.0, 3)]));
        assert!(app.world().resource::<GuestSide>().inv.is_none());
        assert!(!page_queued(app.world().resource::<Tables>()));
    }

    #[test]
    fn leaving_or_loading_undoes_only_unsent_pack_moves() {
        for reset in [false, true] {
            let mut app = pack();
            exchange(&mut app);
            if reset {
                advance(&mut app); // queued, but the link has not sent it
                app.world_mut().resource_mut::<Tables>().reset_companion_pack = true;
            } else {
                app.world_mut().resource_mut::<Tables>().on = false;
            }
            advance(&mut app);
            let state = app.world().resource::<SimState>();
            assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(GIVE.0, 3)]));
            assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 2)]));
            assert!(app.world().resource::<GuestSide>().inv.is_none());
            assert!(app.world().resource::<Tables>().actions_out.is_empty());
        }
    }

    #[test]
    fn a_reply_keeps_the_moves_made_since_the_last_set_went_out() {
        // The host holds 5 of item 1 and 3 of item 2 (what the last set left).
        let last = inv(&[(1, 5), (2, 3)]);
        // Since then the menu took 2 of item 1 (companion 3 now) and gave 4 of item 9.
        let cur = inv(&[(1, 3), (2, 3), (9, 4)]);
        // The host's list is what the last set left: the same as `last`.
        let host = [(FormId(1), 5), (FormId(2), 3)];
        let shown = with_unsent(&host, &last, &cur);
        assert_eq!(shown, vec![(FormId(1), 3), (FormId(2), 3), (FormId(9), 4)], "the picture goes on");
        // And what is sent next is still those moves, once: nothing duplicated, nothing lost.
        let (moves, more) = next_moves(&host.iter().copied().collect(), &cur, &VecDeque::new());
        assert!(!more);
        assert_eq!(moves, vec![(1, 2, true), (9, 4, false)]);
        // A list from the host that changed under it (the companion used an item) stands.
        let shown = with_unsent(&[(FormId(1), 4), (FormId(2), 3)], &last, &cur);
        assert_eq!(shown, vec![(FormId(1), 2), (FormId(2), 3), (FormId(9), 4)]);
    }

    #[test]
    fn closing_after_a_large_ammo_give_keeps_the_last_units() {
        let mut last = inv(&[]);
        let cur = inv(&[(1, 65_537)]);
        let (first, more) = next_moves(&last, &cur, &VecDeque::new());
        assert!(more);
        assert_eq!(first, [(1, u16::MAX, false)]);
        sent_moves(&mut last, &first);
        let (tail, more) = next_moves(&last, &cur, &VecDeque::new());
        assert!(!more);
        assert_eq!(tail, [(1, 2, false)]);
        sent_moves(&mut last, &tail);
        assert_eq!(last, cur);
    }

    #[test]
    fn a_companion_item_leaving_the_picture_without_the_player_gaining_it_is_no_move() {
        // The host's list: a worn weapon (1) and armour (2), and 6 of item 3.
        let last = inv(&[(1, 1), (2, 1), (3, 6)]);
        let mine = inv(&[(9, 4)]);
        // The worn items leave the picture as the menu opens; the player gained nothing.
        let cur = inv(&[(3, 6)]);
        let paired = paired_picture(&last, &cur, &mine, &mine);
        assert_eq!(paired, last, "the picture goes back to the host's list");
        let (moves, more) = next_moves(&last, &paired, &VecDeque::new());
        assert!(moves.is_empty() && !more, "nothing is sent");
    }

    #[test]
    fn a_take_or_a_give_the_player_mirrors_is_sent_as_far_as_it_is_mirrored() {
        let last = inv(&[(3, 6)]);
        let mine = inv(&[(9, 4)]);
        // Taken: companion -6, player +6.
        let paired = paired_picture(&last, &inv(&[]), &mine, &inv(&[(3, 6), (9, 4)]));
        assert_eq!(next_moves(&last, &paired, &VecDeque::new()).0, vec![(3, 6, true)]);
        // Given: companion +4 of item 9, player -4.
        let paired = paired_picture(&last, &inv(&[(3, 6), (9, 4)]), &mine, &inv(&[]));
        assert_eq!(next_moves(&last, &paired, &VecDeque::new()).0, vec![(9, 4, false)]);
        // Companion -6 but the player gained only 2: a take of 2.
        let paired = paired_picture(&last, &inv(&[]), &mine, &inv(&[(3, 2), (9, 4)]));
        assert_eq!(paired, inv(&[(3, 4)]));
        assert_eq!(next_moves(&last, &paired, &VecDeque::new()).0, vec![(3, 2, true)]);
        // After a set went out, the player's side as the host knows it moves with it.
        let mut known = mine.clone();
        sent_mine(&mut known, &[(3, 2, true)]);
        assert_eq!(known, inv(&[(3, 2), (9, 4)]));
    }

    #[test]
    fn reopening_waits_for_the_last_take_all_page() {
        let actor = FormId(7);
        let mut out = vec![Request::Inventory { actor }];
        let cur = BTreeMap::new();
        let mut last: BTreeMap<_, _> = (1..=fnv_game::coop_companions::MOVES_MAX as u32 + 1)
            .map(|i| (FormId(i), 1)).collect();
        let (first, backlog) = next_moves(&last, &cur, &VecDeque::new());
        sent_moves(&mut last, &first);
        assert!(ready_requests(&mut out, backlog).is_empty());
        let (tail, backlog) = next_moves(&last, &cur, &VecDeque::new());
        sent_moves(&mut last, &tail);
        assert!(last.is_empty());
        assert_eq!(ready_requests(&mut out, backlog), [Request::Inventory { actor }]);
        assert!(out.is_empty());
    }

    #[test]
    fn a_reply_to_an_earlier_set_is_not_shown_while_a_later_one_is_unanswered() {
        let later = vec![(2, 1, false)];
        let mut awaiting = VecDeque::from([vec![(1, 1, true)], later.clone()]);
        assert!(!answer_is_current(&mut awaiting));
        assert_eq!(awaiting.front(), Some(&later));
        assert!(answer_is_current(&mut awaiting));
        assert!(!answer_is_current(&mut awaiting));
    }

    #[test]
    fn a_refused_give_restores_the_open_pack_without_a_follow_up_list() {
        let mut app = sent_exchange();
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(GIVE.0, 2, false)] };
        let other = Msg::InvList { actor: ACTOR.0, open: true, items: vec![] };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![
            (0, 2, game::COMPANION, refusal.encode()),
            (0, 1, game::COMPANION, other.encode()),
        ];
        app.update();
        assert_eq!(companion_items(app.world().resource::<SimState>(), ACTOR), inv(&[(TAKE.0, 1), (GIVE.0, 2)]));
        app.world_mut().resource_mut::<Tables>().actions_in = vec![(0, 1, game::COMPANION, refusal.encode()); 2];
        app.update();
        let state = app.world().resource::<SimState>();
        assert_eq!(companion_items(state, FormId::PLAYER_REF), inv(&[(TAKE.0, 1), (GIVE.0, 3)]));
        assert_eq!(companion_items(state, ACTOR), inv(&[(TAKE.0, 1)]));
        assert_eq!(app.world().resource::<GuestSide>().inv.as_ref().unwrap().last, inv(&[(TAKE.0, 1)]));
        assert!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.gaps.jip3.refresh_items_list);
    }

    #[test]
    fn a_refusal_after_close_returns_the_gift_once() {
        let mut app = pack();
        exchange(&mut app);
        app.world_mut().resource_mut::<crate::menu::ActiveMenu>().0 = None;
        advance(&mut app);
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        let refusal = Msg::InvRefused { actor: ACTOR.0, moves: vec![(GIVE.0, 2, false)] };
        app.world_mut().resource_mut::<Tables>().actions_in = vec![(0, 1, game::COMPANION, refusal.encode()); 2];
        app.update();
        assert_eq!(companion_items(app.world().resource::<SimState>(), FormId::PLAYER_REF)[&GIVE], 3);
    }

    #[test]
    fn a_take_all_of_many_kinds_goes_in_sets_the_hosts_rate_lets_through() {
        // 200 kinds taken at once: sets of MOVES_MAX, one every MOVES_GAP.
        let mut last = inv(&(1..=200).map(|i| (i, 1)).collect::<Vec<_>>());
        let cur = BTreeMap::new();
        let (mut sent, mut at, mut times) = (0usize, 0.0f32, Vec::new());
        loop {
            let (moves, more) = next_moves(&last, &cur, &VecDeque::new());
            if moves.is_empty() {
                break;
            }
            sent += moves.len();
            times.push(at);
            sent_moves(&mut last, &moves);
            if !more {
                break;
            }
            at += MOVES_GAP;
        }
        assert_eq!(sent, 200, "every kind moved, once");
        assert!(last.is_empty());
        assert!(times.len() > 6, "more than the host's burst of 6");
        // The host's rule: burst 6, 3 a second. Replay the sets through the bucket.
        let (mut tokens, mut t0) = (6.0f32, 0.0f32);
        for &t in &times {
            tokens = (tokens + (t - t0) * 3.0).min(6.0);
            t0 = t;
            assert!(tokens >= 1.0, "set at {t} s would be dropped");
            tokens -= 1.0;
        }
    }

    #[test]
    fn a_guests_spent_word_counts_only_for_what_the_host_asked_once_and_in_time() {
        let ask = |at: f32| BTreeMap::from([(1u8, (7u32, 9u32, at))]);
        assert!(take_asked(&mut ask(10.0), 1, 7, 9, 12.0), "asked, in time");
        assert!(!take_asked(&mut BTreeMap::new(), 1, 7, 9, 12.0), "never asked");
        assert!(!take_asked(&mut ask(10.0), 2, 7, 9, 12.0), "another guest's ask");
        assert!(!take_asked(&mut ask(10.0), 1, 8, 9, 12.0), "another companion");
        assert!(!take_asked(&mut ask(10.0), 1, 7, 10, 12.0), "another item");
        assert!(!take_asked(&mut ask(10.0), 1, 7, 9, 10.0 + SPEND_WAIT + 0.5), "too late");
        let mut once = ask(10.0);
        assert!(take_asked(&mut once, 1, 7, 9, 11.0));
        assert!(!take_asked(&mut once, 1, 7, 9, 11.5), "the ask is used up");
    }

    #[test]
    fn every_message_comes_back_whole() {
        let all = [
            Msg::Line {
                actor: 0x0010_4E85,
                info: 0x0015_F30D,
            },
            Msg::Wheel {
                actor: 0x0010_4E85,
                command: 2,
            },
            Msg::Stats {
                stats: vec![(5, 7.0), (23, -250.0), (40, 85.0)],
                perks: vec![(0x0015_C60B, 1)],
            },
            Msg::Stats {
                stats: vec![],
                perks: vec![],
            },
            Msg::Stimpak {
                actor: 0x0010_4E85,
                item: 0x0015_0000,
            },
            Msg::InvOpen { actor: 0x0010_4E85 },
            Msg::InvMoves {
                actor: 0x0010_4E85,
                moves: vec![(0x0015_0000, 3, true), (0x0015_0001, 1, false)],
            },
            Msg::InvRefused {
                actor: 0x0010_4E85,
                moves: vec![(0x0015_0000, 3, true)],
            },
            Msg::InvList {
                actor: 0x0010_4E85,
                open: true,
                items: vec![(0x0015_0000, 5), (0xF, 400)],
            },
            Msg::InvList {
                actor: 0x0010_4E85,
                open: false,
                items: vec![],
            },
            Msg::Spend {
                actor: 0x0010_4E85,
                item: 0x0015_0000,
            },
            Msg::Spent {
                actor: 0x0010_4E85,
                item: 0x0015_0000,
                ok: false,
            },
            Msg::Party {
                led: vec![(0x0010_4E85, 1, 5), (0x0010_4C79, 2, 0)],
                perks: vec![0x0015_C60B, 0x0010_0000],
            },
            Msg::Party {
                led: vec![],
                perks: vec![],
            },
            Msg::Offers {
                actor: 7,
                infos: vec![1, 2, 3],
            },
            Msg::Offers {
                actor: 7,
                infos: vec![],
            },
            Msg::NoPlace { lost: true },
            Msg::NoPlace { lost: false },
            Msg::Answer {
                actor: 9,
                info: 0,
                answer: Answer::Refused(Why::NoPlace),
            },
            Msg::Answer {
                actor: 9,
                info: 10,
                answer: Answer::Joined,
            },
            Msg::Answer {
                actor: 9,
                info: 0,
                answer: Answer::Done,
            },
        ];
        for m in all {
            assert_eq!(Msg::decode(&m.encode()), Some(m.clone()), "{m:?}");
        }
        for w in Why::ALL {
            let m = Msg::Answer {
                actor: 1,
                info: 2,
                answer: Answer::Refused(w),
            };
            assert_eq!(Msg::decode(&m.encode()), Some(m));
        }
    }

    #[test]
    fn an_inventory_list_and_a_set_of_moves_keep_to_their_bounds() {
        use fnv_game::coop_companions::{INVENTORY_MAX, MOVES_MAX};
        // A list over the bound is cut to it on the way out and refused on the way in.
        let big = Msg::InvList {
            actor: 1,
            open: false,
            items: (0..INVENTORY_MAX as u32 + 30).map(|i| (i, 1)).collect(),
        };
        assert!(
            matches!(Msg::decode(&big.encode()), Some(Msg::InvList { items, .. }) if items.len() == INVENTORY_MAX)
        );
        let mut raw = vec![10, 1, 0, 0, 0, 0, (INVENTORY_MAX + 1) as u8];
        raw.extend(vec![0u8; (INVENTORY_MAX + 1) * 6]);
        assert_eq!(Msg::decode(&raw), None, "more than the list may hold");
        let moves = Msg::InvMoves {
            actor: 1,
            moves: vec![(2, 1, true); MOVES_MAX + 5],
        };
        assert!(
            matches!(Msg::decode(&moves.encode()), Some(Msg::InvMoves { moves, .. }) if moves.len() == MOVES_MAX)
        );
        let mut raw = vec![9, 1, 0, 0, 0, (MOVES_MAX + 1) as u8];
        raw.extend(vec![0u8; (MOVES_MAX + 1) * 7]);
        assert_eq!(Msg::decode(&raw), None, "more moves than a message does");
    }

    #[test]
    fn what_is_cut_short_too_long_or_unknown_is_not_a_message() {
        let line = Msg::Line { actor: 1, info: 2 }.encode();
        assert_eq!(Msg::decode(&line[..line.len() - 1]), None, "cut short");
        assert_eq!(
            Msg::decode(&[line.clone(), vec![0]].concat()),
            None,
            "trailing bytes"
        );
        assert_eq!(Msg::decode(&[]), None);
        assert_eq!(Msg::decode(&[99]), None, "no such message");
        assert_eq!(
            Msg::decode(&[5, 0, 0, 0, 0, 0, 0, 0, 0, 200]),
            None,
            "no such answer"
        );
        // A party with more companions than a message carries.
        let mut big = vec![3, (MAX_LED + 1) as u8];
        big.extend(vec![0u8; (MAX_LED + 1) * 6]);
        big.push(0);
        assert_eq!(Msg::decode(&big), None);
        // An encode over the bound keeps to it.
        let m = Msg::Offers {
            actor: 1,
            infos: (0..40).collect(),
        };
        assert!(
            matches!(Msg::decode(&m.encode()), Some(Msg::Offers { infos, .. }) if infos.len() == MAX_OFFERS)
        );
    }

    #[test]
    fn only_a_guest_sends_requests() {
        assert!(
            Msg::Line { actor: 1, info: 2 }.from_guest()
                && Msg::Wheel {
                    actor: 1,
                    command: 0
                }
                .from_guest()
        );
        assert!(
            Msg::InvOpen { actor: 1 }.from_guest()
                && Msg::InvMoves {
                    actor: 1,
                    moves: vec![]
                }
                .from_guest()
                && Msg::Spent {
                    actor: 1,
                    item: 2,
                    ok: true
                }
                .from_guest()
        );
        assert!(
            !Msg::Spend { actor: 1, item: 2 }.from_guest()
                && !Msg::InvList {
                    actor: 1,
                    open: false,
                    items: vec![]
                }
                .from_guest()
                && !Msg::InvRefused {
                    actor: 1,
                    moves: vec![]
                }
                .from_guest(),
            "the host tells the lists, the refusals and the spending"
        );
        assert!(!Msg::Party {
            led: vec![],
            perks: vec![]
        }
        .from_guest());
        assert!(!Msg::Offers {
            actor: 1,
            infos: vec![]
        }
        .from_guest());
        assert!(!Msg::NoPlace { lost: true }.from_guest());
        assert!(!Msg::Answer {
            actor: 1,
            info: 0,
            answer: Answer::Done
        }
        .from_guest());
    }

    #[test]
    fn a_refusal_has_words_for_the_guest() {
        for w in Why::ALL {
            assert!(
                !answer_words(Answer::Refused(w), "Boone").is_empty(),
                "{w:?}"
            );
        }
        assert!(answer_words(Answer::Joined, "Boone").contains("Boone"));
        assert!(answer_words(Answer::Done, "Boone").is_empty());
    }
}
