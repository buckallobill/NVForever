//! [design] See docs/spec-notes/shared-trunk-journal.md. No live reservation:
//! an offer is permission to try once, even after the menu has closed.
use super::*;
use serde::{Deserialize, Serialize};

const CAP: usize = 1024;
const WEEK: u64 = 7 * 24 * 60 * 60;
const KEY: &str = "shared_trunks_v1";
pub(super) const TAG: u8 = 25;
type Groups = Vec<(Extra, i32)>;

/// [design] This game's journal is full of transfers that are not in both saves yet.
const JOURNAL_FULL: &str = "both players need to save first.";
/// [design] The host's no before an offer. It does not say which of the two it was.
const HOST_DECLINED: &str = "out of reach, or both players need to save first.";
const INVALID_GROUP: &str = "this item cannot be shared.";
const TOO_MANY: &str = "that is too many at once.";
const SHORT_TAKE: &str = "look in the trunk again.";
const SHORT_STORE: &str = "the trunk is full or out of reach.";

/// [design] How often a transfer that was already settled is asked for again on one link.
/// A host that went back to an older save answers the first it hears. One that never had
/// the transfer (another host, or a row it gave up) never does.
const REPLAYS: u32 = 8;

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

// Original vehicle handle scoped to this guest run. The persistent identity
// travels with the proposal. Never address a restored vehicle by this handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Id {
    net: u64,
    run: u64,
    req: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Proposal {
    car: String,
    base: FormId,
    count: i32,
    // One request per exact store group. None is a take.
    store: Option<Extra>,
    // The units a take is for. A host from before this takes any, as without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    take: Option<Worn>,
}

/// Which units a request is for.
#[derive(Clone, Copy, Debug)]
pub(super) enum Units {
    /// A take of those that are so worn.
    Worn(Worn),
    /// A store of these.
    Store(Extra),
}

impl Proposal {
    fn valid(&self) -> bool {
        stable_form(self.base)
            && !self.car.is_empty() && self.car.len() <= 2 * KEY_MAX + 16
            && (1..=TRANSFER_MAX).contains(&self.count) && self.store.is_none_or(valid_extra)
            && self.take.is_none_or(|w| w.valid() && self.store.is_none())
    }

    fn accepts(&self, groups: &[(Extra, i32)]) -> bool {
        valid_groups(groups) && total(groups) <= self.count
            && self.store.is_none_or(|e| groups.iter().all(|g| g.0 == e))
    }
}

// Runtime bindings are local to a game. A retained row cannot follow a rebind.
fn stable_form(id: FormId) -> bool {
    id.0 != 0 && !id.is_dynamic() && !fnv_save::is_gone(id.0) && !fnv_save::is_codemod_runtime_form(id.0)
}

fn valid_extra(e: Extra) -> bool {
    !e.live && !e.equipped && e.mods <= 7
        && e.condition.is_none_or(|c| c.is_finite() && (0.0..=1.0).contains(&c))
        && e.owner.is_none_or(stable_form)
}

fn valid_groups(groups: &[(Extra, i32)]) -> bool {
    groups.len() <= 7 && groups.iter().all(|&(e, n)| valid_extra(e) && (1..=TRANSFER_MAX).contains(&n))
        && total(groups) <= TRANSFER_MAX
}

fn total(groups: &[(Extra, i32)]) -> i32 {
    groups.iter().map(|g| g.1).sum()
}

/// Only the host issues a ticket and a decision. A poll reveals neither
/// the ticket nor the items to a different host.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Packet {
    Ask(Id, Proposal),
    Ready(Id, u64),
    Accept(Id, u64),
    Poll(Id),
    Decision(Id, u64, Groups, bool),
    Receipt(Id, u64, bool),
    Confirm(Id, u64, bool, bool),
}

impl Packet {
    pub(super) fn is_from_host(&self) -> bool {
        matches!(self, Self::Ready(..) | Self::Decision(..) | Self::Confirm(..))
    }

    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() >= 1024 {
            return None;
        }
        let p: Self = serde_json::from_slice(bytes).ok()?;
        let (id, valid) = match &p {
            Self::Ask(id, a) => (id, a.valid()),
            Self::Poll(id) | Self::Ready(id, _) => (id, true),
            Self::Decision(id, t, g, _) => (id, *t != 0 && valid_groups(g)),
            Self::Accept(id, t) | Self::Receipt(id, t, _) | Self::Confirm(id, t, _, _) => (id, *t != 0),
        };
        (valid && id.net != 0 && id.run != 0 && id.req != 0).then_some(p)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Step {
    Asking,
    /// A store decision arrived, but its refused units do not fit yet.
    Returning(Groups),
    /// A store given up that does not fit back into the pack yet.
    Refund,
    Offered,
    Accepted,
    Done(Groups),
}

// [design] A loaded row has yet to hear from this host. Keep the previous
// confirmation for recovery and eviction, independently of this exchange.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Replay {
    #[default]
    Query,
    AwaitEcho,
    Idle,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    id: Id,
    ask: Proposal,
    host: bool,
    ticket: u64,
    born: u64,
    step: Step,
    peer_saved: bool,
    /// In a save: its units are in the pack too ([`Row::owed`]).
    projected: bool,
    /// In a save: the vehicle this store went into is not in it.
    omitted: bool,
    /// Made in this run, so its handle still names the vehicle.
    #[serde(skip)]
    local_handle: bool,
    #[serde(skip)]
    saved: bool,
    #[serde(skip)]
    peer: Option<u8>,
    #[serde(skip)]
    last: Option<Instant>,
    /// How often it was asked for on this link.
    #[serde(skip)]
    polls: u32,
    #[serde(skip)]
    replay: Replay,
    confirmed: bool,
}

impl Row {
    fn new(id: Id, ask: Proposal, peer: Option<u8>) -> Self {
        let host = peer.is_some();
        Self {
            id, ask, host, peer, born: now(), saved: false, peer_saved: false,
            local_handle: host, replay: Replay::Idle,
            ticket: if host { nvf_coop::net::new_token() } else { 0 },
            step: if host { Step::Offered } else { Step::Asking },
            last: Some(Instant::now()), polls: 0, confirmed: false, projected: false, omitted: false,
        }
    }

    fn answer(&self) -> Packet {
        match &self.step {
            Step::Done(groups) => Packet::Decision(self.id, self.ticket, groups.clone(), self.saved),
            _ => Packet::Ready(self.id, self.ticket),
        }
    }

    fn timed_out(&self, at: Instant) -> bool {
        self.last.is_none_or(|last| at.saturating_duration_since(last) >= ANSWER_WAIT)
    }

    // What goes back to the source's pack if the other side is never heard of
    // again. Only while it is open whether the units arrived: once the other
    // side has said so, they are its own, saved or not. Two players who stop for
    // a week after a trip would find everything they shared a second time else.
    fn recovery(&self) -> Groups {
        if matches!(self.step, Step::Done(_)) && (!self.host || self.confirmed) {
            return Vec::new();
        }
        self.owed()
    }

    // The source's units until the other side's save is known to hold them. A save
    // has them in the pack too, for a game that does not know the journal or has its
    // mod off: the other side may have ended without a save, whatever it said.
    fn owed(&self) -> Groups {
        if let (Step::Returning(g), Some(e)) = (&self.step, self.ask.store) {
            let n = if self.peer_saved { self.ask.count - total(g) } else { self.ask.count };
            return vec![(e, n)];
        }
        if self.peer_saved {
            return Vec::new();
        }
        match (&self.step, self.host, self.ask.store) {
            (Step::Done(g), true, None) | (Step::Done(g), false, Some(_)) => g.clone(),
            (Step::Asking | Step::Refund | Step::Accepted, false, Some(e)) => vec![(e, self.ask.count)],
            _ => Vec::new(),
        }
    }

    // The mod whose vehicle this is, out of its [`key`].
    fn provider(&self) -> Option<&str> {
        let (n, rest) = self.ask.car.split_once(':')?;
        let n = n.parse::<usize>().ok()?;
        let name = rest.get(n..)?;
        let name = name.strip_prefix(":0:").or_else(|| name.strip_prefix(":1:"))?;
        rest.get(..n).filter(|id| !id.is_empty() && !name.is_empty())
    }

    // Whether a full journal may give this row up. One that moved nothing always: at
    // worst the other side waits out the week for a store it still holds. Else what
    // arrived has to be in both games' saves, and both have to have said so. A take's
    // guest needs its own save alone: nothing is owed to it.
    fn settled(&self) -> bool {
        matches!(&self.step, Step::Done(g) if g.is_empty()
            || self.confirmed && self.saved && (self.peer_saved || !self.host && self.ask.store.is_none()))
    }

    // Whether the host may still have something to tell this guest. A confirmed take
    // waits for the guest's own save; a store for the host's save. On a new link each is
    // asked for again until the exchange completes, in case the host rolled back, but no
    // more than [`REPLAYS`] times once it was settled.
    fn unanswered(&self) -> bool {
        match &self.step {
            Step::Accepted | Step::Returning(_) => true,
            Step::Done(g) => !self.confirmed || !g.is_empty()
                && (self.replay != Replay::Idle && self.polls < REPLAYS || self.ask.store.is_some() && !self.peer_saved),
            _ => false,
        }
    }

    fn poll_wait(&self) -> Duration {
        if self.confirmed && self.replay == Replay::Idle {
            Duration::from_secs(30)
        } else {
            GRANT_AGAIN * (1 << self.polls.saturating_sub(1).min(4))
        }
    }

    fn apply(&mut self, ticket: u64, groups: Groups, saved: bool, inv: &mut fnv_sim::Inventory) -> Option<Packet> {
        if self.ticket != ticket || !self.ask.accepts(&groups) {
            return None;
        }
        match &self.step {
            Step::Accepted => {
                let back = self.ask.count - total(&groups);
                let credit = match self.ask.store {
                    Some(e) if back > 0 => vec![(e, back)],
                    Some(_) => Vec::new(),
                    None => groups.clone(),
                };
                if !give(inv, self.ask.base, &credit) {
                    if self.ask.store.is_some() {
                        self.step = Step::Returning(groups);
                        self.peer_saved |= saved;
                    }
                    return None;
                }
                self.step = Step::Done(groups);
            }
            Step::Returning(old) if old == &groups => {
                self.peer_saved |= saved;
                return None;
            }
            Step::Done(old) if old == &groups => {}
            _ => return None,
        }
        self.peer_saved |= saved;
        if self.replay == Replay::Query {
            self.replay = Replay::AwaitEcho;
        }
        Some(Packet::Receipt(self.id, ticket, self.saved))
    }
}

fn give(inv: &mut fnv_sim::Inventory, item: FormId, groups: &[(Extra, i32)]) -> bool {
    if inv.count(item).checked_add(total(groups)).is_none() {
        return false;
    }
    for &(e, n) in groups {
        inv.add_extra(item, n, e);
    }
    true
}

#[derive(Default)]
pub(super) struct Journal {
    run: u64,
    rows: BTreeMap<Id, Row>,
    sweep: Option<Instant>,
    cursor: Option<Id>,
    /// Why the last request came to nothing, for the player to read.
    pub(super) notice: Option<(u64, i32, &'static str)>,
}

impl Journal {
    // A full journal gives up its oldest settled row, one both games have saved
    // before any other. With none settled it takes on nothing new.
    fn room(&mut self) -> bool {
        if self.rows.len() < CAP {
            return true;
        }
        let oldest = self.rows.values().filter(|r| r.settled())
            .min_by_key(|r| (!(r.saved && r.peer_saved), r.born, r.id)).map(|r| r.id);
        oldest.is_some_and(|id| self.rows.remove(&id).is_some())
    }

    pub(super) fn awaiting_credit(&self) -> bool {
        self.rows.values().any(|r| !r.host && matches!(r.step,
            Step::Asking | Step::Accepted | Step::Returning(_) | Step::Refund))
    }

    // One bounded request per group. The caller keeps any store excess.
    pub(super) fn request(&mut self, guest: &mut GuestTrunks, net: u64, car: &str, base: u32, count: i32, which: Units) -> i32 {
        let n = count.min(TRANSFER_MAX);
        if !self.begin(guest, net, car, base, n, which) {
            return 0;
        }
        if n < count {
            self.notice = Some((net, count - n, TOO_MANY));
        }
        n
    }

    fn begin(&mut self, guest: &mut GuestTrunks, net: u64, car: &str, base: u32, count: i32, which: Units) -> bool {
        let (store, take) = match which {
            Units::Worn(worn) => (None, Some(worn)),
            Units::Store(extra) => (Some(extra), None),
        };
        let ask = Proposal { car: car.to_owned(), base: FormId(base), count, store, take };
        if !ask.valid() {
            self.notice = Some((net, count, INVALID_GROUP));
            return false;
        }
        if !self.room() {
            self.notice = Some((net, count, JOURNAL_FULL));
            return false;
        }
        if self.run == 0 || guest.next_req == u32::MAX {
            self.run = nvf_coop::net::new_token();
            if guest.next_req == u32::MAX {
                guest.next_req = 0;
            }
        }
        let id = Id { net, run: self.run, req: guest.next() };
        let msg = Msg::Journal(Packet::Ask(id, ask.clone()));
        if self.rows.contains_key(&id) || msg.encode().len() > 1024 {
            self.notice = Some((net, count, INVALID_GROUP));
            return false;
        }
        self.rows.insert(id, Row::new(id, ask, None));
        guest.say(msg);
        true
    }

    pub(super) fn cancel(&mut self, peer: u8, req: u32) {
        for r in self.rows.values_mut().filter(|r| r.peer == Some(peer) && r.id.req == req && r.step == Step::Offered) {
            r.step = Step::Done(Vec::new());
        }
    }

    pub(super) fn end_link(&mut self) {
        for r in self.rows.values_mut() {
            if r.step == Step::Offered {
                r.step = Step::Done(Vec::new());
            }
            r.peer = None;
            r.replay = Replay::Query;
            r.last = None;
            r.polls = 0;
        }
    }

    pub(super) fn left(&mut self, peer: u8) {
        for r in self.rows.values_mut().filter(|r| r.peer == Some(peer)) {
            if r.step == Step::Offered {
                r.step = Step::Done(Vec::new());
            }
            r.peer = None;
        }
    }

    fn host(&mut self, peer: u8, p: Packet, allowed: impl FnOnce(Id, &Proposal) -> bool,
        commit: impl FnOnce(Id, &Proposal) -> Groups) -> Option<Packet> {
        match p {
            Packet::Ask(id, ask) => {
                if let Some(r) = self.rows.get(&id) {
                    return (r.host && r.peer == Some(peer) && r.ask == ask).then(|| r.answer());
                }
                if !allowed(id, &ask) || !self.room() {
                    return Some(Packet::Ready(id, 0));
                }
                let row = Row::new(id, ask, Some(peer));
                let answer = row.answer();
                self.rows.insert(id, row);
                Some(answer)
            }
            Packet::Accept(id, ticket) => {
                let r = self.rows.get_mut(&id).filter(|r| r.host && r.ticket == ticket)?;
                if r.step == Step::Offered {
                    if r.peer != Some(peer) {
                        return None;
                    }
                    r.step = Step::Done(if r.timed_out(Instant::now()) { Vec::new() } else { commit(id, &r.ask) });
                }
                Some(r.answer())
            }
            Packet::Poll(id) => {
                let r = self.rows.get(&id).filter(|r| r.host && (r.peer == Some(peer) || matches!(r.step, Step::Done(_))))?;
                Some(r.answer())
            }
            Packet::Receipt(id, ticket, saved) => {
                let r = self.rows.get_mut(&id).filter(|r| r.host && r.ticket == ticket && matches!(r.step, Step::Done(_)))?;
                r.peer_saved |= saved;
                r.confirmed = true;
                Some(Packet::Confirm(id, ticket, r.saved, r.peer_saved))
            }
            _ => None,
        }
    }

    fn guest(&mut self, p: Packet, inv: &mut fnv_sim::Inventory) -> Option<Packet> {
        match p {
            Packet::Ready(id, ticket) => {
                let r = self.rows.get_mut(&id).filter(|r| !r.host)?;
                if r.step == Step::Asking && !r.timed_out(Instant::now()) {
                    if ticket == 0 {
                        self.notice = Some((id.net, r.ask.count, HOST_DECLINED));
                        if give(inv, r.ask.base, &r.recovery()) {
                            self.rows.remove(&id);
                        }
                        return None;
                    }
                    r.ticket = ticket;
                    r.step = Step::Accepted;
                }
                (r.step == Step::Accepted && r.ticket == ticket).then_some(Packet::Accept(id, ticket))
            }
            Packet::Decision(id, ticket, groups, saved) => {
                let r = self.rows.get_mut(&id).filter(|r| !r.host)?;
                let first = r.step == Step::Accepted;
                let reply = r.apply(ticket, groups, saved, inv);
                if let (true, Step::Done(g) | Step::Returning(g)) = (first, &r.step) {
                    let missed = r.ask.count - total(g);
                    if missed > 0 {
                        let reason = if r.ask.store.is_some() { SHORT_STORE } else { SHORT_TAKE };
                        self.notice = Some((id.net, missed, reason));
                    }
                }
                reply
            }
            Packet::Confirm(id, ticket, saved, echoed) => {
                let r = self.rows.get_mut(&id).filter(|r| !r.host && r.ticket == ticket && matches!(r.step, Step::Done(_)))?;
                r.peer_saved |= saved;
                if !r.saved || echoed {
                    r.confirmed = true;
                    if r.replay == Replay::AwaitEcho {
                        r.replay = Replay::Idle;
                    }
                }
                None
            }
            _ => None,
        }
    }

    // A save may abandon an Ask, never an Accept. No Ack can follow a
    // successful local refund. Tag 24 also closes the host's short offer.
    pub(super) fn sweep(&mut self, guest: &mut GuestTrunks, sim: &mut crate::sim::SimState, force: bool) {
        if self.rows.is_empty() {
            return;
        }
        let at = Instant::now();
        if !force && self.sweep.is_some_and(|t| at.saturating_duration_since(t) < Duration::from_secs(1)) {
            return;
        }
        self.sweep = Some(at);
        let wall = now();
        if !self.rows.values().any(|r| matches!(r.step, Step::Asking | Step::Refund | Step::Returning(_))
            || wall.saturating_sub(r.born) >= WEEK) {
            for r in self.rows.values_mut().filter(|r| r.step == Step::Offered && (force || r.timed_out(at))) {
                r.step = Step::Done(Vec::new());
            }
            return;
        }
        let Ok(inv) = sim.world.inventory_mut(FormId::PLAYER_REF) else { return };
        self.expire(guest, inv, at, wall, force);
    }

    fn expire(&mut self, guest: &mut GuestTrunks, inv: &mut fnv_sim::Inventory, at: Instant, wall: u64, force: bool) {
        self.rows.retain(|id, r| {
            if let (Step::Returning(g), Some(e)) = (&r.step, r.ask.store) {
                if !give(inv, r.ask.base, &[(e, r.ask.count - total(g))]) {
                    return true;
                }
                r.step = Step::Done(g.clone());
                r.last = None;
                r.polls = 0;
            }
            if r.step == Step::Refund {
                return !give(inv, r.ask.base, &r.recovery());
            }
            let old = wall.saturating_sub(r.born) >= WEEK;
            if force || old || r.timed_out(at) {
                if r.step == Step::Offered {
                    r.step = Step::Done(Vec::new());
                }
                if r.step == Step::Asking {
                    // Given up whether it fits or not: no late Ready may take it on.
                    guest.out.retain(|m| !matches!(m, Msg::Journal(Packet::Ask(k, _)) if k == id));
                    guest.say(Msg::Cancel { req: id.req });
                    r.step = Step::Refund;
                    return !give(inv, r.ask.base, &r.recovery());
                }
            }
            if old {
                let back = r.recovery();
                if !back.is_empty() {
                    if !give(inv, r.ask.base, &back) {
                        return true;
                    }
                    warn!("vehicle share: returned {} units without a destination save receipt", total(&back));
                }
                return false;
            }
            true
        });
    }

    // Round robin, sharing the guest's existing token bucket. Queries never
    // reopen a request. A lost Accept gets another Ready while the offer lives.
    pub(super) fn poll(&mut self, guest: &mut GuestTrunks, at: Instant) {
        if self.rows.is_empty() || !guest.out.is_empty() {
            return;
        }
        use std::ops::Bound::{Excluded, Unbounded};
        let start = self.cursor.map_or(Unbounded, Excluded);
        let keys: Vec<_> = self.rows.range((start, Unbounded)).chain(self.rows.iter().take_while(|(id, _)| Some(**id) <= self.cursor))
            .filter(|(_, r)| !r.host && r.unanswered()
                && r.last.is_none_or(|t| at.saturating_duration_since(t) >= r.poll_wait()))
            .take(8).map(|(&id, _)| id).collect();
        for id in keys {
            self.cursor = Some(id);
            if let Some(r) = self.rows.get_mut(&id) {
                r.last = Some(at);
                r.polls = r.polls.saturating_add(1);
                guest.say(Msg::Journal(Packet::Poll(id)));
            }
        }
    }
}

pub(crate) fn key(mod_id: &str, object: Option<&str>, definition: &str) -> String {
    format!("{}:{mod_id}:{}:{}", mod_id.len(), u8::from(object.is_some()), object.unwrap_or(definition))
}

impl HostStore<'_> {
    fn commit_group(&mut self, trunks: &HostTrunks, id: Id, a: &Proposal) -> Groups {
        let Some(fid) = self.bridge.settlement_trunk(id.net, self.sim) else { return Vec::new() };
        if self.bridge.trunk_identity(id.net).as_deref() != Some(a.car.as_str())
            || self.sim.world.resolve_item(a.base).is_none() || self.sim.forms.leveled(a.base).is_some()
            // The host carries the quests; a quest may be further here than in the guest's game.
            || self.sim.world.is_quest_item(a.base) {
            return Vec::new();
        }
        let Some(e) = a.store else {
            let Ok(inv) = self.sim.world.inventory_mut(fid) else { return Vec::new() };
            return withdraw(inv, a);
        };
        // The trunk's list would not show it, so nobody could take it out.
        if !crate::menu::model::shown(self.sim.forms, a.base, false) {
            return Vec::new();
        }
        let held: Vec<_> = trunks.waiting.values().filter(|w| w.net == id.net).map(|w| (w.base, w.count)).collect();
        let Some(limit) = self.sim.world.peek(fid).and_then(|r| self.bridge.trunk_limit(r.base.0)) else { return Vec::new() };
        let n = crate::codemod_p2d::trunk_fits(&self.sim.world, fid, limit, &held, a.base.0, e.mods, a.count);
        let Ok(inv) = self.sim.world.inventory_mut(fid) else { return Vec::new() };
        let bases = held.iter().map(|h| h.0).collect();
        let mut after = inv.clone();
        let groups = vec![(e, n)];
        if n <= 0 || !give(&mut after, a.base, &groups)
            || crate::codemod_p2d::trunk_stacks(&after, &bases) > fnv_save::MAX_CODEMOD_TRUNK_ITEMS {
            return Vec::new();
        }
        *inv = after;
        groups
    }
}

fn withdraw(inv: &mut fnv_sim::Inventory, a: &Proposal) -> Groups {
    if let Some(worn) = a.take {
        let (mut groups, mut left) = (Vec::new(), a.count);
        for (_, e, n) in inv.groups().filter(|g| g.0 == a.base && !g.1.live && !g.1.equipped && worn_of(&g.1) == worn).take(7) {
            let n = n.min(left);
            left -= n;
            if n > 0 {
                groups.push((e, n));
            }
        }
        return if a.accepts(&groups) && inv.try_remove_groups(a.base, &groups) { groups } else { Vec::new() };
    }
    let mut next = inv.clone();
    let mut groups = next.take(a.base, a.count);
    if groups.len() > 7 {
        // Bound one answer. The menu will show the rest on the next snapshot.
        let count = total(&groups[..7]);
        next = inv.clone();
        groups = next.take(a.base, count);
    }
    if !a.accepts(&groups) {
        return Vec::new();
    }
    *inv = next;
    groups
}

impl Journal {
    pub(super) fn receive_host(&mut self, peer: u8, packet: Packet, trunks: &HostTrunks, store: &mut HostStore<'_>) -> Option<(Packet, bool)> {
        let bridge = store.bridge;
        let mut changed = false;
        let reply = self.host(peer, packet,
            |id, a| trunks.views(peer, id.net) && bridge.trunk_identity(id.net).as_deref() == Some(a.car.as_str()),
            |id, a| {
                let groups = store.commit_group(trunks, id, a);
                changed = !groups.is_empty();
                groups
            })?;
        Some((reply, changed))
    }

    /// Whether this answer may put something into the pack, or is the first to refuse.
    pub(super) fn may_credit(&self, p: &Packet) -> bool {
        match p {
            Packet::Ready(id, 0) => self.rows.get(id).is_some_and(|r| r.step == Step::Asking),
            Packet::Decision(id, ..) => self.rows.get(id).is_some_and(|r| r.step == Step::Accepted),
            _ => false,
        }
    }

    pub(super) fn receive_guest(&mut self, packet: Packet, guest: &mut GuestTrunks, sim: &mut crate::sim::SimState) {
        if let Ok(inv) = sim.world.inventory_mut(FormId::PLAYER_REF) {
            if let Some(p) = self.guest(packet, inv) {
                guest.say(Msg::Journal(p));
            }
        }
    }
}

// Read the writer's snapshot, never the rows current when the worker finishes.
pub(crate) type WrittenTrunks = Vec<(Id, u64)>;

fn restored(value: &serde_json::Value) -> Journal {
    restore_rows(value, |_, _| true)
}

/// The rows of a save that hold together. `keep` gets each with the units it put into the
/// saved pack, named as the pack names them: a removed plugin's owner is still in both.
fn restore_rows(value: &serde_json::Value, mut keep: impl FnMut(&mut Row, Groups) -> bool) -> Journal {
    let mut j = Journal::default();
    let Some(rows) = value.as_array().filter(|rows| rows.len() <= CAP) else { return j };
    for value in rows {
        // v1 writes an explicit null for a take. Serde also accepts a missing
        // Option, which would turn a damaged store into a take.
        if value.pointer("/ask/store").is_none() {
            continue;
        }
        let Ok(mut r) = serde_json::from_value::<Row>(value.clone()) else { continue };
        let raw = r.clone();
        r.projected = false;
        let clear_missing = |e: &mut Extra| {
            e.owner = e.owner.filter(|id| !fnv_save::is_gone(id.0));
        };
        if let Some(e) = &mut r.ask.store {
            clear_missing(e);
        }
        if r.id.run == 0 || r.id.net == 0 || r.id.req == 0 || !r.ask.valid()
            || (r.ticket == 0) != (r.step == Step::Refund) || j.rows.contains_key(&r.id) {
            continue;
        }
        match &mut r.step {
            Step::Done(groups) => {
                groups.iter_mut().for_each(|g| clear_missing(&mut g.0));
                if !r.ask.accepts(groups) {
                    continue;
                }
                r.saved = !r.omitted;
            }
            Step::Returning(groups) if !r.host && r.ask.store.is_some() => {
                groups.iter_mut().for_each(|g| clear_missing(&mut g.0));
                if !r.ask.accepts(groups) || total(groups) >= r.ask.count {
                    continue;
                }
            }
            Step::Refund if !r.host && !r.peer_saved && r.ask.store.is_some() => {}
            Step::Accepted if !r.host && !r.peer_saved => {}
            _ => continue,
        }
        r.born = r.born.min(now());
        // Counted only now that its numbers are known to be sound.
        let projected = if raw.projected { raw.owed() } else { Vec::new() };
        if raw.projected && projected.is_empty() {
            continue;
        }
        if keep(&mut r, projected) {
            j.rows.insert(r.id, r);
        }
    }
    j
}

/// Whether a store went into a vehicle that is not among the saved ones. Such a save
/// is no proof that the units are kept.
fn missing_destination(r: &Row, section: Option<&fnv_save::CodemodVehiclesSection>) -> bool {
    r.host && r.ask.store.is_some() && matches!(&r.step, Step::Done(g) if !g.is_empty())
        && !section.is_some_and(|s| s.vehicles.iter().any(|v| {
            key(&v.mod_id, v.object.as_ref().map(|o| o.persist_id.as_str()), &v.vehicle_key) == r.ask.car
        }))
}

impl CoopVehicles {
    #[cfg(test)]
    pub(crate) fn test_store(net: u64, car: String, base: FormId, e: Extra) -> Msg {
        let id = Id { net, run: 42, req: 91 };
        Msg::Journal(Packet::Ask(id, Proposal { car, base, count: 2, store: Some(e), take: None }))
    }

    /// The journal into a save. Never a reason not to save: what does not fit
    /// into the pack is in the journal alone.
    pub(crate) fn save_trunks(&self, body: &mut crate::save::SaveBody, skipped: &BTreeMap<u64, fnv_sim::Inventory>) {
        body.engine.extra.remove(KEY);
        body.shared_trunks_v1 = None;
        // Old readers see unacknowledged units in the source player's pack.
        // New readers take them out again before the scripts see the save.
        let mut rows = Vec::new();
        // First the skipped trunks' actual contents, once each: they have no other home,
        // and a row has its units without a copy too. Spent items must never be
        // reconstructed from receipts.
        for (base, e, n) in skipped.values().flat_map(|inv| inv.groups()) {
            if !body.game.sim.refs.get_mut(&FormId::PLAYER_REF).and_then(|p| p.inventory.as_mut())
                .is_some_and(|pack| give(pack, base, &[(e, n)])) {
                warn!("vehicle share: no room to rescue {n} units of {base} in this save");
            }
        }
        for mut r in self.journal.rows.values().cloned() {
            let owed = r.owed();
            r.projected = !owed.is_empty()
                && body.game.sim.refs.get_mut(&FormId::PLAYER_REF).and_then(|p| p.inventory.as_mut())
                    .is_some_and(|inv| give(inv, r.ask.base, &owed));
            if !owed.is_empty() && !r.projected {
                warn!("vehicle share: no room for {} units of {}, only the journal has them in this save", total(&owed), r.ask.base);
            }
            match r.step {
                // Nothing moved, or all of it is back: in the save it never began.
                Step::Offered => continue,
                Step::Asking | Step::Refund if r.projected || owed.is_empty() => continue,
                Step::Asking => r.step = Step::Refund,
                _ => {}
            }
            // As in `mark_written`: the host cannot have heard of this save yet.
            r.confirmed &= r.host || r.saved;
            // A definition can name several anonymous vehicles. Only compare
            // handles from this run. A restored handle can belong to another car.
            let skipped_here = r.host && r.local_handle && r.ask.store.is_some()
                && matches!(&r.step, Step::Done(g) if !g.is_empty()) && skipped.contains_key(&r.id.net);
            r.omitted |= skipped_here || missing_destination(&r, body.codemod_vehicles_v1.as_ref());
            rows.push(r);
        }
        match serde_json::to_value(&rows) {
            Ok(_) if rows.is_empty() => {}
            Ok(v) => body.shared_trunks_v1 = Some(v),
            Err(e) => warn!("vehicle share: the trunk journal is not in this save: {e}"),
        }
    }

    /// Remove enabled providers' pack copies. With a provider off, keep the
    /// source fallback playable and retain the destination's replay evidence.
    pub(crate) fn unproject(body: &mut crate::save::SaveBody, enabled: impl Fn(&str) -> bool) {
        body.engine.extra.remove(KEY);
        let Some(value) = body.shared_trunks_v1.take() else { return };
        let journal = restore_rows(&value, |r, fallback| {
            let Some(provider) = r.provider() else { return false };
            if !enabled(provider) {
                // The copy in the pack is what is left of it. Without one the row alone
                // has the units: it stays, and returns them as it would with the mod on.
                if !fallback.is_empty() {
                    return false;
                }
                // A host store decision or guest take receipt owns no fallback.
                // Losing it lets the other side refund an already delivered item.
                if r.host == r.ask.store.is_some() && matches!(&r.step, Step::Done(g) if !g.is_empty()) {
                    r.omitted |= missing_destination(r, body.codemod_vehicles_v1.as_ref());
                    return true;
                }
                if let Step::Returning(g) = &r.step {
                    r.ask.count -= total(g);
                    r.step = Step::Refund;
                    r.ticket = 0;
                    r.peer_saved = false;
                }
                return !r.recovery().is_empty();
            }
            r.omitted |= missing_destination(r, body.codemod_vehicles_v1.as_ref());
            if fallback.is_empty() {
                return true;
            }
            let Some(inv) = body.game.sim.refs.get_mut(&FormId::PLAYER_REF).and_then(|p| p.inventory.as_mut()) else { return false };
            inv.try_remove_groups(r.ask.base, &fallback)
        });
        if journal.rows.is_empty() {
            return;
        }
        body.engine.extra.insert(KEY.into(), serde_json::to_value(journal.rows.values().collect::<Vec<_>>()).unwrap_or_default());
    }

    /// A character made from this save is another one: it gets neither the open transfers
    /// nor the units they put into the saved pack.
    pub fn detach_trunks(body: &mut crate::save::SaveBody) {
        Self::unproject(body, |_| true);
        body.engine.extra.remove(KEY);
    }

    pub(crate) fn load_trunks(&mut self, engine: &fnv_save::EngineSnapshot) {
        if self.journal.rows.is_empty() && self.journal.run == 0 && !engine.extra.contains_key(KEY) {
            return;
        }
        *self = Self::default();
        if let Some(value) = engine.extra.get(KEY) {
            self.journal = restored(value);
        }
    }

    /// Count fallback units without a pack copy before giving up optional history.
    pub(crate) fn discard_trunks(body: &mut crate::save::SaveBody) -> Option<u64> {
        let rows = body.shared_trunks_v1.take()?;
        let mut unprojected = 0;
        restore_rows(&rows, |r, copies| {
            if copies.is_empty() {
                unprojected += total(&r.owed()) as u64;
            }
            false
        });
        Some(unprojected)
    }

    pub(crate) fn written_trunks(body: &crate::save::SaveBody) -> WrittenTrunks {
        body.shared_trunks_v1.as_ref().map(|v| restored(v).rows.into_values()
            .filter(|r| r.saved).map(|r| (r.id, r.ticket)).collect()).unwrap_or_default()
    }

    pub(crate) fn mark_written(&mut self, written: &[(Id, u64)]) {
        for &(id, ticket) in written {
            if let Some(r) = self.journal.rows.get_mut(&id).filter(|r| r.ticket == ticket && matches!(r.step, Step::Done(_))) {
                if !r.saved {
                    r.saved = true;
                    if !r.host {
                        r.confirmed = false;
                    }
                    r.last = None;
                    r.polls = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fnv_sim::Inventory;

    const ITEM: FormId = FormId(0x1234);
    const ID: Id = Id { net: 17, run: 22, req: 1 };

    fn worn() -> Extra {
        Extra { owner: Some(FormId(42)), condition: Some(0.25), mods: 3, magazine: Some(9), ..default() }
    }

    fn wire(p: Packet) -> Packet {
        let bytes = Msg::Journal(p.clone()).encode();
        assert!(is_journal(&bytes) && bytes.len() <= 1024);
        assert!(Msg::decode(&bytes[..bytes.len() - 1]).is_none());
        assert_eq!(Msg::decode(&bytes), Some(Msg::Journal(p.clone())));
        p
    }

    fn ask(put: bool) -> Proposal {
        Proposal { car: key("mod", Some("slot"), "cart"), base: ITEM, count: 5, store: put.then(worn), take: None }
    }

    fn reload(j: &Journal) -> Journal {
        let data = serde_json::to_vec(&j.rows.values().collect::<Vec<_>>()).unwrap();
        restored(&serde_json::from_slice(&data).unwrap())
    }

    fn review_body(inv: Inventory) -> crate::save::SaveBody {
        let mut scripts = crate::script::ScriptState::over_no_plugins();
        let game = &mut scripts.rt.as_mut().unwrap().game;
        game.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(inv);
        crate::save::SaveBody::new(game.snapshot(), fnv_save::EngineSnapshot::new())
    }

    fn review_pack(body: &crate::save::SaveBody) -> &Inventory {
        body.game.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap()
    }

    #[test]
    fn what_moved_nothing_frees_a_full_host_and_a_positive_answer_stays() {
        let mut h = Journal::default();
        for req in 1..=CAP as u32 {
            let id = Id { req, ..ID };
            let mut r = Row::new(id, ask(false), Some(1));
            if req == 1 {
                r.step = Step::Done(vec![(worn(), 1)]);
            }
            h.rows.insert(id, r);
        }
        assert!(!h.room(), "open offers stay");
        h.cancel(1, 2);
        assert!(h.room() && !h.rows.contains_key(&Id { req: 2, ..ID }));
        // A guest that left without a word to its offers blocks nobody either.
        h.left(1);
        for n in 1..CAP - 1 {
            let id = Id { req: (CAP + n) as u32, ..ID };
            h.rows.insert(id, Row::new(id, ask(false), Some(1)));
            assert!(h.room());
        }
        assert_eq!(total(&h.rows[&ID].recovery()), 1);
    }

    #[test]
    fn a_new_link_asks_once_more_and_keeps_settled_rows_free() {
        let mut guest = Journal::default();
        for req in 1..=CAP as u32 {
            let id = Id { req, ..ID };
            let mut r = Row::new(id, ask(true), None);
            r.ticket = 1;
            r.step = Step::Done(vec![(worn(), 5)]);
            (r.confirmed, r.saved, r.peer_saved) = (true, true, true);
            guest.rows.insert(id, r);
        }
        let mut out = GuestTrunks::default();
        guest.poll(&mut out, Instant::now() + Duration::from_secs(600));
        assert!(out.out.is_empty(), "nothing to ask on the same link");
        guest.end_link();
        for mut g in [reload(&guest), guest] {
            let mut out = GuestTrunks::default();
            g.poll(&mut out, Instant::now());
            assert_eq!(out.out.len(), 8);
            assert!(g.room());
            assert_eq!(g.rows.len(), CAP - 1);
        }
    }

    #[test]
    fn a_confirmation_from_before_the_save_frees_nothing_after_a_load() {
        let (mut h, mut g, ready) = offered(false);
        let mut pack = Inventory::new();
        let accept = g.guest(ready, &mut pack).unwrap();
        let answer = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
        let receipt = g.guest(answer, &mut pack).unwrap();
        g.guest(replay(&mut h, receipt).unwrap(), &mut pack);
        assert!(g.rows[&ID].confirmed);
        let mut share = CoopVehicles { journal: g, ..default() };
        let mut body = review_body(pack);
        share.save_trunks(&mut body, &BTreeMap::new());
        CoopVehicles::unproject(&mut body, |_| true);
        share.load_trunks(&body.engine);
        let r = &share.journal.rows[&ID];
        assert!(r.saved && !r.settled(), "the host does not know of this save yet");
    }

    #[test]
    fn a_short_decision_without_a_view_reports_once_for_either_direction() {
        for store in [false, true] {
            for n in [0, 2] {
                let (_, mut g, ready) = offered(store);
                let mut pack = Inventory::new();
                let Packet::Accept(_, ticket) = g.guest(ready, &mut pack).unwrap() else { panic!() };
                let groups = if n == 0 { vec![] } else { vec![(worn(), n)] };
                let answer = Packet::Decision(ID, ticket, groups, false);
                g.guest(answer.clone(), &mut pack).unwrap();
                assert!(g.notice.take().is_some());
                g.guest(answer, &mut pack).unwrap();
                assert!(g.notice.is_none());
                assert_eq!(pack.count(ITEM), if store { 5 - n } else { n });
            }
        }
    }

    #[test]
    fn only_the_admitted_part_of_a_batch_is_held() {
        let mut g = Journal::default();
        for req in 1..CAP as u32 {
            let id = Id { req, ..ID };
            g.rows.insert(id, Row::new(id, ask(true), None));
        }
        let mut out = GuestTrunks::default();
        let held = g.request(&mut out, ID.net, "cart", ITEM.0, TRANSFER_MAX + 1, Units::Store(worn()));
        assert_eq!(held, TRANSFER_MAX);
        assert_eq!(g.notice.take(), Some((ID.net, 1, TOO_MANY)));
        assert_eq!(g.request(&mut out, ID.net, "cart", 99, 1, Units::Store(default())), 0);
        assert_eq!(g.notice.take(), Some((ID.net, 1, JOURNAL_FULL)));
        assert_eq!(g.rows.len(), CAP);
        assert_eq!(out.out.len(), 1);
    }

    #[test]
    fn a_refusal_for_want_of_room_says_what_to_do() {
        for store in [false, true] {
            let (_, mut g, _) = offered(store);
            let mut pack = Inventory::new();
            assert!(g.guest(Packet::Ready(ID, 0), &mut pack).is_none());
            assert_eq!(pack.count(ITEM), if store { 5 } else { 0 });
            assert_eq!(g.notice.take(), Some((ID.net, 5, HOST_DECLINED)));
            for req in 1..=CAP as u32 {
                let id = Id { req, ..ID };
                g.rows.insert(id, Row::new(id, ask(true), None));
            }
            let mut out = GuestTrunks::default();
            assert!(!g.begin(&mut out, ID.net, "cart", ITEM.0, 1, if store { Units::Store(worn()) } else { Units::Worn(Worn::PLAIN) }));
            assert_eq!(g.notice.take(), Some((ID.net, 1, JOURNAL_FULL)));
            assert!(out.out.is_empty());
        }
    }

    #[test]
    fn a_template_has_neither_a_claim_nor_a_pack_copy() {
        let mut inv = Inventory::new();
        inv.add_extra(ITEM, 1, worn());
        let (_, mut g, ready) = offered(true);
        g.guest(ready, &mut inv).unwrap();
        let mut source = review_body(inv);
        CoopVehicles { journal: g, ..default() }.save_trunks(&mut source, &BTreeMap::new());
        let mut copy = source.clone();
        CoopVehicles::detach_trunks(&mut copy);
        assert_eq!(review_pack(&source).count(ITEM), 6);
        assert_eq!(review_pack(&copy).count(ITEM), 1);
        assert!(copy.shared_trunks_v1.is_none() && !copy.engine.extra.contains_key(KEY));
        // Simulate the premade replacing the pack with five matching units.
        let pack = copy.game.sim.refs.get_mut(&FormId::PLAYER_REF).unwrap().inventory.as_mut().unwrap();
        pack.add_extra(ITEM, 4, worn());
        CoopVehicles::unproject(&mut copy, |_| true);
        assert_eq!(review_pack(&copy).count(ITEM), 5);
    }

    #[test]
    fn actual_cargo_precedes_a_fallback_and_outlives_the_receipt() {
        let mut inv = Inventory::new();
        inv.add(ITEM, i32::MAX - 1);
        let mut cargo = Inventory::new();
        cargo.add_extra(ITEM, 1, worn());
        let skipped = BTreeMap::from([(ID.net + 1, cargo)]);
        let mut share = CoopVehicles::default();
        let mut take = Row::new(ID, ask(false), Some(1));
        take.step = Step::Done(vec![(Extra::default(), 1)]);
        share.journal.rows.insert(ID, take);
        let id = Id { net: ID.net + 1, ..ID };
        let mut store = Row::new(id, ask(true), Some(1));
        store.step = Step::Done(vec![(worn(), 1)]);
        share.journal.rows.insert(id, store);
        for expired in [false, true] {
            if expired {
                share.journal.rows.clear();
            }
            let mut body = review_body(inv.clone());
            share.save_trunks(&mut body, &skipped);
            CoopVehicles::unproject(&mut body, |_| true);
            assert_eq!(review_pack(&body).count(ITEM), i32::MAX);
            assert!(review_pack(&body).groups().any(|g| g == (ITEM, worn(), 1)));
            assert_eq!(body.engine.extra.contains_key(KEY), !expired);
        }
    }

    #[test]
    fn no_projection_and_no_provider_keeps_unanswered_sources_until_expiry() {
        for store in [true, false] {
            let mut inv = Inventory::new();
            inv.add(ITEM, i32::MAX);
            let (mut h, mut g, ready) = offered(store);
            let accept = g.guest(ready, &mut inv).unwrap();
            if !store {
                h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 5)]).unwrap();
            }
            let mut share = CoopVehicles { journal: if store { g } else { h }, ..default() };
            let mut body = review_body(inv);
            share.save_trunks(&mut body, &BTreeMap::new());
            CoopVehicles::unproject(&mut body, |_| false);
            share.load_trunks(&body.engine);
            let pack = body.game.sim.refs.get_mut(&FormId::PLAYER_REF).unwrap().inventory.as_mut().unwrap();
            pack.remove(ITEM, 5);
            let born = share.journal.rows[&ID].born;
            for delta in [WEEK - 1, WEEK, WEEK + 1] {
                share.journal.expire(&mut share.guest, pack, Instant::now(), born + delta, true);
                assert_eq!(pack.count(ITEM), if delta < WEEK { i32::MAX - 5 } else { i32::MAX });
            }
            assert_eq!(pack.take_group(ITEM, worn()), 5);
        }
    }

    #[test]
    fn a_damaged_return_is_bounded_before_projection() {
        let mut r = Row::new(ID, ask(true), None);
        r.step = Step::Returning(vec![(worn(), i32::MAX), (worn(), 1)]);
        r.ticket = 1;
        r.projected = true;
        r.peer_saved = true;
        assert!(restored(&serde_json::json!([r])).rows.is_empty());
    }

    fn replay(j: &mut Journal, p: Packet) -> Option<Packet> {
        j.host(2, wire(p), |_, _| false, |_, _| panic!("replayed a trunk mutation"))
    }

    fn offered(put: bool) -> (Journal, Journal, Packet) {
        let (mut h, mut g) = (Journal::default(), Journal::default());
        let a = ask(put);
        g.rows.insert(ID, Row::new(ID, a.clone(), None));
        let p = wire(Packet::Ask(ID, a));
        let ready = h.host(1, p.clone(), |_, _| true, |_, _| unreachable!()).unwrap();
        assert_eq!(h.host(1, p, |_, _| false, |_, _| unreachable!()), Some(ready.clone()));
        assert_eq!(h.rows.len(), 1);
        (h, g, wire(ready))
    }

    #[test]
    fn a_departing_guest_neither_credits_nor_receipts_a_late_answer() {
        use bevy::ecs::{message::Messages, system::RunSystemOnce};
        for store in [false, true] {
            let (mut host, mut journal, ready) = offered(store);
            let accept = journal.guest(ready, &mut Inventory::new()).unwrap();
            let answer = host.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
            let play = crate::script_draw::tests::play_over(&[]);
            let mut sim = crate::sim::SimState::new(play.lo, play.schema, play.index);
            sim.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(Inventory::new());
            let mut share = CoopVehicles { journal, role: Role::Guest, ..default() };
            share.before_save(&mut sim);
            let mut world = World::new();
            world.insert_resource(share);
            world.insert_resource(sim);
            world.insert_resource(Phase2dBridge::new());
            world.insert_resource(State::new(crate::PlayState::Playing));
            world.init_resource::<NextState<crate::PlayState>>();
            world.init_resource::<Messages<crate::OpenContainer>>();
            world.init_resource::<Time>();
            world.init_resource::<crate::save::LeaveSave>();
            world.insert_resource(Tables { on: true, me: Some(1), trunk_peers: vec![0], ..default() });
            for _ in 0..2 {
                let bytes = Msg::Journal(answer.clone()).encode();
                world.resource_mut::<Tables>().actions_in.push((0, 0, game::VEHICLES, bytes));
                world.run_system_once(sync).unwrap();
                assert!(world.resource::<Tables>().actions_out.is_empty());
                assert_eq!(world.resource::<CoopVehicles>().journal.rows[&ID].step, Step::Accepted);
                let sim = world.resource::<crate::sim::SimState>();
                assert_eq!(sim.world.inspect_inventory(FormId::PLAYER_REF).unwrap().count(ITEM), 0);
                world.remove_resource::<crate::save::LeaveSave>();
            }
            // The load it left for did not happen: it is a guest again, and the answer counts.
            world.resource_mut::<CoopVehicles>().stayed();
            // Another menu has opened while this transfer is still pending.
            world.insert_resource(ActiveMenu(Some(crate::menu::model::MenuModel::test_empty(
                Mode::Container(FormId(0x900)),
            ))));
            world.resource_mut::<Tables>().actions_in.push((0, 0, game::VEHICLES, Msg::Journal(answer).encode()));
            world.run_system_once(sync).unwrap();
            assert!(matches!(world.resource::<CoopVehicles>().journal.rows[&ID].step, Step::Done(_)));
            assert_eq!(world.resource_mut::<CoopVehicles>().take_unheard().get(&ITEM.0).copied(),
                Some(if store { 3 } else { 2 }));
            let sim = world.resource::<crate::sim::SimState>();
            assert_eq!(sim.world.inspect_inventory(FormId::PLAYER_REF).unwrap().count(ITEM), if store { 3 } else { 2 });
        }
    }

    #[test]
    fn missing_ask_ready_or_accept_and_late_cancel_cannot_commit() {
        for put in [false, true] {
            for lost in 0..3 {
                let (mut h, mut g, ready) = offered(put);
                let mut pack = Inventory::new();
                let mut guest = GuestTrunks::default();
                if lost == 0 {
                    h = Journal::default();
                }
                let accept = (lost == 2).then(|| g.guest(ready.clone(), &mut pack).unwrap());
                let time = Instant::now() + ANSWER_WAIT;
                g.expire(&mut guest, &mut pack, time, now(), true);
                if let Some(accept) = accept {
                    assert_eq!(pack.count(ITEM), 0);
                    h.expire(&mut guest, &mut pack, time, now(), false);
                    let zero = replay(&mut h, accept).unwrap();
                    g.guest(wire(zero), &mut pack).unwrap();
                } else {
                    assert_eq!(guest.out.pop_front(), Some(Msg::Cancel { req: 1 }));
                    assert_eq!(g.guest(ready, &mut pack), None);
                    h.cancel(1, 1);
                    h.cancel(1, 1);
                    assert!(h.rows.values().all(|r| r.step == Step::Done(Vec::new())));
                }
                assert_eq!(pack.count(ITEM), if put { 5 } else { 0 });
                assert!(pack.groups().all(|(_, e, _)| e == worn()));
            }
        }
    }

    /// A guest that took and left before the host heard its Accept: its save says Accepted, the
    /// host's that nothing was given. The trunk keeps the units whatever comes after.
    #[test]
    fn a_take_the_host_closed_when_the_guest_left_never_credits() {
        let time = Instant::now() + ANSWER_WAIT;
        for by_save in [false, true] {
            let (mut h, mut g, ready) = offered(false);
            let mut pack = Inventory::new();
            let accept = wire(g.guest(ready, &mut pack).unwrap());
            if by_save {
                h.expire(&mut GuestTrunks::default(), &mut Inventory::new(), Instant::now(), now(), true);
            } else {
                h.left(1);
            }
            assert_eq!(h.rows[&ID].step, Step::Done(Vec::new()));
            let (mut host, mut guest) = (reload(&h), reload(&g));
            assert_eq!(guest.rows[&ID].step, Step::Accepted);
            assert!(guest.rows[&ID].owed().is_empty() && host.rows[&ID].owed().is_empty());
            // It joins again and asks what came of it: nothing did, however often it is told.
            let mut out = GuestTrunks::default();
            guest.poll(&mut out, time);
            assert_eq!(out.out.pop_front(), Some(Msg::Journal(Packet::Poll(ID))));
            let answer = wire(replay(&mut host, Packet::Poll(ID)).unwrap());
            assert!(matches!(&answer, Packet::Decision(_, _, g, _) if g.is_empty()));
            assert_eq!(replay(&mut host, accept), Some(answer.clone()), "nor does the late Accept take");
            for _ in 0..2 {
                let receipt = wire(guest.guest(answer.clone(), &mut pack).unwrap());
                let confirm = wire(replay(&mut host, receipt).unwrap());
                assert_eq!(guest.guest(confirm, &mut pack), None);
            }
            assert_eq!(pack.count(ITEM), 0);
            assert!(guest.rows[&ID].settled() && host.rows[&ID].settled(), "both rows may go");
            // A host without the row says nothing, and after a week the guest gives it up.
            let mut guest = reload(&g);
            assert_eq!(replay(&mut Journal::default(), Packet::Poll(ID)), None);
            guest.expire(&mut out, &mut pack, time, now() + WEEK, false);
            assert!(guest.rows.is_empty());
            assert_eq!(pack.count(ITEM), 0);
        }
    }

    #[test]
    fn reconnect_and_rollback_matrix_for_partial_store_and_take() {
        for put in [false, true] {
            let (mut h, mut g, ready) = offered(put);
            let mut pack = Inventory::new();
            let accept = wire(g.guest(ready.clone(), &mut pack).unwrap());
            assert_eq!(g.guest(ready, &mut pack), Some(accept.clone()));
            assert_eq!(replay(&mut h, accept.clone()), None, "another slot cannot accept");
            let mut trunk = Inventory::new();
            if !put {
                trunk.add_extra(ITEM, 2, worn());
            }
            let decision = wire(h.host(1, accept.clone(), |_, _| false, |_, a| {
                if put {
                    trunk.add_extra(ITEM, 2, worn());
                    vec![(worn(), 2)]
                } else {
                    withdraw(&mut trunk, a)
                }
            }).unwrap());
            h.cancel(1, ID.req);
            h.left(1);
            assert_eq!(replay(&mut h, accept), Some(decision.clone()));
            let earlier = reload(&g);
            let receipt = wire(g.guest(decision.clone(), &mut pack).unwrap());
            assert_eq!(g.guest(decision, &mut pack), Some(receipt.clone()));
            let confirm = wire(replay(&mut h, receipt.clone()).unwrap());
            assert_eq!(replay(&mut h, receipt), Some(confirm.clone()));
            assert_eq!(g.guest(confirm, &mut pack), None);
            // Independently restore each prefix. The host never re-executes
            // an acceptance, even if the guest lost the entire result.
            for host_disk in [false, true] {
                for guest_disk in [false, true] {
                    for lost_decision in [false, true] {
                        let mut host = if host_disk { reload(&h) } else { Journal { rows: h.rows.clone(), ..default() } };
                        let old = if lost_decision { &earlier } else { &g };
                        let mut guest = if guest_disk { reload(old) } else { Journal { rows: old.rows.clone(), ..default() } };
                        let mut inv = if lost_decision { Inventory::new() } else { pack.clone() };
                        let reply = wire(replay(&mut host, Packet::Poll(ID)).unwrap());
                        let ack = wire(guest.guest(reply.clone(), &mut inv).unwrap());
                        assert_eq!(guest.guest(reply, &mut inv), Some(ack.clone()));
                        let done = wire(replay(&mut host, ack).unwrap());
                        let _ = guest.guest(done, &mut inv);
                        assert_eq!(trunk.count(ITEM) + inv.count(ITEM), if put { 5 } else { 2 });
                        assert!(inv.groups().all(|(_, e, _)| e == worn()));
                        assert_eq!(guest.rows[&ID].peer_saved, host_disk);
                        assert_eq!(host.rows[&ID].peer_saved, guest_disk && !lost_decision);
                    }
                }
            }
        }
    }

    #[test]
    fn full_or_retired_destination_refunds_every_group_once() {
        let (mut host, mut guest, ready) = offered(true);
        let mut inv = Inventory::new();
        let accept = guest.guest(ready, &mut inv).unwrap();
        let refused = host.host(1, accept, |_, _| false, |_, _| Vec::new()).unwrap();
        for _ in 0..2 {
            guest.guest(wire(refused.clone()), &mut inv).unwrap();
            assert_eq!(inv.groups().collect::<Vec<_>>(), [(ITEM, worn(), 5)]);
        }
    }

    #[test]
    fn a_saved_take_before_and_after_the_receipt_at_the_deadline() {
        let (mut h, mut g, ready) = offered(false);
        let mut guest = Inventory::new();
        let accept = g.guest(ready, &mut guest).unwrap();
        let answer = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
        let mut before = reload(&h);
        let receipt = g.guest(answer, &mut guest).unwrap();
        replay(&mut h, receipt).unwrap();
        let mut after = reload(&h);
        for (source, returned) in [(&mut before, 2), (&mut after, 0)] {
            let mut pack = Inventory::new();
            for _ in 0..2 {
                source.expire(&mut GuestTrunks::default(), &mut pack, Instant::now(), now() + WEEK, false);
            }
            assert_eq!(pack.count(ITEM), returned);
            assert_eq!(guest.count(ITEM), 2);
        }
    }

    #[test]
    fn expired_sources_return_only_what_nobody_said_arrived() {
        for put in [false, true] {
            for heard in [false, true] {
                for applied in [false, true] {
                    let (mut h, mut g, ready) = offered(put);
                    let mut pack = Inventory::new();
                    let accept = g.guest(ready, &mut pack).unwrap();
                    let result = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
                    if applied {
                        let receipt = g.guest(result, &mut pack).unwrap();
                        if heard {
                            replay(&mut h, receipt).unwrap();
                        }
                    }
                    // A store's answer is itself the word that it arrived. A take's is the receipt.
                    let told = applied && (put || heard);
                    let source = if put { &mut g } else { &mut h };
                    let mut recovered = Inventory::new();
                    for _ in 0..2 {
                        source.expire(&mut GuestTrunks::default(), &mut recovered, Instant::now(), now() + WEEK, false);
                    }
                    assert!(source.rows.is_empty());
                    let count = if told { 0 } else if put { 5 } else { 2 };
                    assert_eq!(recovered.count(ITEM), count);
                    assert!(recovered.groups().all(|(_, e, _)| e == worn()));
                }
            }
        }
    }

    #[test]
    fn runtime_items_and_owners_never_enter_a_replayable_transfer() {
        let runtime = FormId(fnv_save::CODEMOD_RUNTIME_FORM_BASE);
        let extra = Extra { owner: Some(runtime), ..worn() };
        for proposal in [
            Proposal { base: runtime, ..ask(false) },
            Proposal { store: Some(extra), ..ask(true) },
        ] {
            let msg = Msg::Journal(Packet::Ask(ID, proposal.clone()));
            assert!(Msg::decode(&msg.encode()).is_none());
            let mut row = Row::new(ID, proposal, None);
            row.step = Step::Accepted;
            row.ticket = 1;
            assert!(restored(&serde_json::json!([row])).rows.is_empty());
        }
        let mut trunk = Inventory::new();
        trunk.add_extra(ITEM, 1, extra);
        assert!(withdraw(&mut trunk, &ask(false)).is_empty());
        assert_eq!(trunk.count(ITEM), 1);
        assert!(ask(true).valid());
    }

    #[test]
    fn reject_overflow_forged_answers_stale_tickets_and_excess_requests() {
        let (mut h, mut g, ready) = offered(false);
        let mut inv = Inventory::new();
        let Packet::Accept(_, ticket) = g.guest(ready, &mut inv).unwrap() else { panic!() };
        let wrong = if ticket == 1 { 2 } else { 1 };
        assert_eq!(replay(&mut h, Packet::Accept(ID, wrong)), None);
        assert_eq!(g.guest(Packet::Decision(ID, wrong, vec![(worn(), 1)], true), &mut inv), None);
        assert_eq!(g.guest(Packet::Decision(ID, ticket, vec![(worn(), 6)], true), &mut inv), None);
        let result = Packet::Decision(ID, ticket, vec![(worn(), 2)], false);
        inv.add(ITEM, i32::MAX);
        assert_eq!(g.guest(result.clone(), &mut inv), None);
        assert_eq!(g.rows[&ID].step, Step::Accepted);
        inv.remove(ITEM, i32::MAX);
        g.guest(result, &mut inv).unwrap();
        assert_eq!(inv.count(ITEM), 2);
        assert_eq!(replay(&mut Journal::default(), Packet::Poll(ID)), None);
        for n in 2..=CAP as u32 {
            let id = Id { req: n, ..ID };
            g.rows.insert(id, Row::new(id, ask(true), None));
        }
        assert!(!g.begin(&mut GuestTrunks::default(), 1, "cart", ITEM.0, 1, Units::Store(worn())));
        assert_eq!(g.rows.len(), CAP);
        assert!(Msg::decode(&Msg::Journal(Packet::Decision(ID, ticket, vec![(worn(), 0)], false)).encode()).is_none());
        assert!(Msg::decode(&Msg::Journal(Packet::Ask(ID, Proposal { count: -1, ..ask(true) })).encode()).is_none());
        let max = Id { net: u64::MAX, run: u64::MAX, req: u32::MAX };
        let e = Extra { magazine: Some(u32::MAX), condition: Some(f32::MIN_POSITIVE), ..worn() };
        wire(Packet::Decision(max, u64::MAX, vec![(e, 100_000); 7], false));
        assert!(Msg::Journal(Packet::Ready(ID, 1)).from_host());
        assert!(!Msg::Journal(Packet::Poll(ID)).from_host());
    }

    #[test]
    fn omitted_live_trunk_saves_actual_cargo_once_without_proving_a_sibling() {
        let mut scripts = crate::script::ScriptState::over_no_plugins();
        let game = &mut scripts.rt.as_mut().unwrap().game;
        game.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(Inventory::new());
        let mut body = crate::save::SaveBody::new(game.snapshot(), fnv_save::EngineSnapshot::new());
        let mut share = CoopVehicles::default();
        for req in [1, 2] {
            let id = Id { req, ..ID };
            let a = Proposal { car: key("mod", None, "cart"), ..ask(true) };
            let mut r = Row::new(id, a, Some(1));
            r.step = Step::Done(vec![(worn(), 2)]);
            share.journal.rows.insert(id, r);
        }
        let sibling = fnv_save::SavedCodemodVehicle {
            mod_id: "mod".into(), vehicle_key: "cart".into(), ..default()
        };
        body.codemod_vehicles_v1 = Some(fnv_save::CodemodVehiclesSection {
            version: 1, vehicles: vec![sibling], ..default()
        });
        let mut actual = Inventory::new();
        actual.add_extra(ITEM, 3, worn()); // One of four was used.
        share.save_trunks(&mut body, &BTreeMap::from([(ID.net, actual)]));
        assert!(CoopVehicles::written_trunks(&body).is_empty());
        CoopVehicles::unproject(&mut body, |_| true);
        let pack = body.game.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap();
        assert_eq!(pack.groups().collect::<Vec<_>>(), [(ITEM, worn(), 3)]);
        share.load_trunks(&body.engine);
        assert!(share.journal.rows.values().all(|r| !r.saved && !r.local_handle));
    }

    #[test]
    fn save_projection_legacy_load_and_written_receipts() {
        let mut scripts = crate::script::ScriptState::over_no_plugins();
        let game = &mut scripts.rt.as_mut().unwrap().game;
        game.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(Inventory::new());
        let mut body = crate::save::SaveBody::new(game.snapshot(), fnv_save::EngineSnapshot::new());
        let mut share = CoopVehicles::default();
        let untouched = serde_json::to_vec(&body).unwrap();
        share.save_trunks(&mut body, &BTreeMap::new());
        CoopVehicles::unproject(&mut body, |_| true);
        assert_eq!(serde_json::to_vec(&body).unwrap(), untouched, "no shared trunk used: nothing written or read");
        let (mut h, g, ready) = offered(true);
        share.journal = g;
        // Not accepted yet: in the save it never began, and the units are in the pack.
        let mut early = body.clone();
        share.save_trunks(&mut early, &BTreeMap::new());
        assert!(early.shared_trunks_v1.is_none());
        assert_eq!(early.game.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap().count(ITEM), 5);
        let mut pack = Inventory::new();
        let accept = share.journal.guest(ready, &mut pack).unwrap();
        share.save_trunks(&mut body, &BTreeMap::new());
        let bytes = serde_json::to_vec(&body).unwrap();
        let mut raw: crate::save::SaveBody = serde_json::from_slice(&bytes).unwrap();
        let count = |b: &crate::save::SaveBody| b.game.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap().count(ITEM);
        assert_eq!(count(&raw), 5);
        // Another mod with vehicles does not claim this one's.
        CoopVehicles::unproject(&mut raw, |id| id == "another");
        assert_eq!(count(&raw), 5);
        assert!(raw.shared_trunks_v1.is_none() && !raw.engine.extra.contains_key(KEY));
        // The owner's plugin is gone: the same units go, not the others like them.
        let mut missing = body.clone();
        let gone = Extra { owner: Some(FormId(0xFE00_002A)), ..worn() };
        let unowned = Extra { owner: None, ..worn() };
        let inv = missing.game.sim.refs.get_mut(&FormId::PLAYER_REF).unwrap().inventory.as_mut().unwrap();
        assert_eq!(inv.take_group(ITEM, worn()), 5);
        inv.add_extra(ITEM, 5, gone);
        inv.add_extra(ITEM, 5, unowned);
        missing.shared_trunks_v1.as_mut().unwrap()[0]["ask"]["store"]["owner"] = serde_json::json!(gone.owner);
        CoopVehicles::unproject(&mut missing, |id| id == "mod");
        let inv = missing.game.sim.refs[&FormId::PLAYER_REF].inventory.as_ref().unwrap();
        assert_eq!(inv.groups().collect::<Vec<_>>(), [(ITEM, unowned, 5)]);
        assert_eq!(restored(&missing.engine.extra[KEY]).rows[&ID].ask.store, Some(unowned));
        let earlier = CoopVehicles::written_trunks(&body);
        CoopVehicles::unproject(&mut body, |id| id == "mod");
        assert_eq!(count(&body), 0);
        share.load_trunks(&body.engine);
        assert_eq!(share.journal.rows[&ID].step, Step::Accepted);
        let result = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
        share.journal.guest(result, &mut pack).unwrap();
        share.mark_written(&earlier);
        assert!(!share.journal.rows[&ID].saved);
        body.game.sim.refs.get_mut(&FormId::PLAYER_REF).unwrap().inventory = Some(pack);
        share.save_trunks(&mut body, &BTreeMap::new());
        assert_eq!(count(&body), 5, "three refused, and two the host has not saved");
        share.mark_written(&CoopVehicles::written_trunks(&body));
        CoopVehicles::unproject(&mut body, |_| true);
        assert_eq!(count(&body), 3);
        assert!(share.journal.rows[&ID].saved);
        share.load_trunks(&fnv_save::EngineSnapshot::new());
        assert!(share.journal.rows.is_empty());

        // The host's save without the vehicle is no proof that it has the units.
        share.journal = h;
        share.save_trunks(&mut body, &BTreeMap::new());
        assert!(CoopVehicles::written_trunks(&body).is_empty());
        CoopVehicles::unproject(&mut body, |_| true);
        share.load_trunks(&body.engine);
        assert!(!share.journal.rows[&ID].saved);

        // A pending take must survive a downgrade too, also one the guest has but
        // not saved. Strip only those two units on a journal load, keeping the
        // three identical ones.
        let (mut h, mut g, ready) = offered(false);
        let accept = g.guest(ready, &mut Inventory::new()).unwrap();
        let result = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
        let receipt = g.guest(result, &mut Inventory::new()).unwrap();
        replay(&mut h, receipt).unwrap();
        share.journal = h;
        share.save_trunks(&mut body, &BTreeMap::new());
        assert_eq!(count(&body), 5);
        CoopVehicles::unproject(&mut body, |_| true);
        assert_eq!(count(&body), 3);
        share.load_trunks(&body.engine);
        assert!(matches!(replay(&mut share.journal, Packet::Poll(ID)), Some(Packet::Decision(_, _, _, true))));

        // No room for the copy: the save is written all the same and the journal has it.
        let inv = body.game.sim.refs.get_mut(&FormId::PLAYER_REF).unwrap().inventory.as_mut().unwrap();
        inv.add(ITEM, i32::MAX - 3);
        share.save_trunks(&mut body, &BTreeMap::new());
        assert_eq!(count(&body), i32::MAX);
        CoopVehicles::unproject(&mut body, |_| true);
        assert_eq!(count(&body), i32::MAX);
        share.load_trunks(&body.engine);
        assert_eq!(total(&share.journal.rows[&ID].owed()), 2);
    }

    #[test]
    fn partial_store_waits_for_only_the_refused_units() {
        for saved in [false, true] {
            let (_, mut g, ready) = offered(true);
            let mut inv = Inventory::new();
            let accept = g.guest(ready, &mut inv).unwrap();
            let Packet::Accept(_, t) = accept else { panic!() };
            inv.add(ITEM, i32::MAX);
            let answer = Packet::Decision(ID, t, vec![(worn(), 2)], saved);
            assert!(g.guest(answer.clone(), &mut inv).is_none());
            let mut g = reload(&g);
            assert!(g.guest(answer, &mut inv).is_none());
            assert_eq!(total(&g.rows[&ID].owed()), if saved { 3 } else { 5 });
            let mut out = GuestTrunks::default();
            g.expire(&mut out, &mut inv, Instant::now(), now() + WEEK, false);
            assert!(g.rows.contains_key(&ID));
            inv.remove(ITEM, 5);
            for _ in 0..2 {
                g.expire(&mut out, &mut inv, Instant::now(), now() + WEEK, false);
            }
            assert_eq!(inv.count(ITEM), i32::MAX - 2);
            assert_eq!(inv.take_group(ITEM, worn()), 3);
            assert!(g.rows.is_empty());
        }
    }

    #[test]
    fn a_missing_or_null_projected_store_cannot_replay_as_a_take() {
        let (_, mut g, ready) = offered(true);
        g.guest(ready, &mut Inventory::new()).unwrap();
        let share = CoopVehicles { journal: g, ..default() };
        for missing in [true, false] {
            let mut body = review_body(Inventory::new());
            share.save_trunks(&mut body, &BTreeMap::new());
            let ask = &mut body.shared_trunks_v1.as_mut().unwrap()[0]["ask"];
            if missing {
                ask.as_object_mut().unwrap().remove("store");
            } else {
                ask["store"] = serde_json::Value::Null;
            }
            CoopVehicles::unproject(&mut body, |_| true);
            assert_eq!(review_pack(&body).count(ITEM), 5);
            assert!(!body.engine.extra.contains_key(KEY));
        }
        let (_, mut take, ready) = offered(false);
        take.guest(ready, &mut Inventory::new()).unwrap();
        assert_eq!(reload(&take).rows[&ID].step, Step::Accepted);
    }

    #[test]
    fn incomplete_or_future_rows_leave_the_fallback_in_place() {
        let (_, mut g, ready) = offered(true);
        g.guest(ready, &mut Inventory::new()).unwrap();
        let mut row = serde_json::to_value(&g.rows[&ID]).unwrap();
        row["projected"] = true.into();
        assert_eq!(restored(&serde_json::json!([row])).rows.len(), 1);
        row["version"] = 2.into();
        assert!(restored(&serde_json::json!([row])).rows.is_empty());
        let obj = row.as_object_mut().unwrap();
        obj.remove("version");
        obj.remove("projected");
        assert!(restored(&serde_json::json!([row])).rows.is_empty());
    }

    #[test]
    fn pressure_keeps_positive_decisions_until_they_are_safe_to_forget() {
        for put in [false, true] {
            let (mut h, mut g, ready) = offered(put);
            let mut inv = Inventory::new();
            let accept = g.guest(ready, &mut inv).unwrap();
            let answer = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
            let receipt = g.guest(answer, &mut inv).unwrap();
            let confirm = replay(&mut h, receipt).unwrap();
            assert!(g.guest(confirm, &mut inv).is_none());
            let source = if put { &mut g } else { &mut h };
            for req in 2..=CAP as u32 {
                let id = Id { req, ..ID };
                source.rows.insert(id, Row::new(id, ask(true), None));
            }
            assert!(!source.room());
            assert_eq!(total(&source.rows[&ID].owed()), 2);
            source.rows.get_mut(&ID).unwrap().saved = true;
            assert!(!source.room());
            source.rows.get_mut(&ID).unwrap().peer_saved = true;
            assert!(source.room());
            assert!(!source.rows.contains_key(&ID));
        }
    }

    #[test]
    fn a_refund_waits_for_room_across_a_save() {
        let (_, mut g, ready) = offered(true);
        let mut pack = Inventory::new();
        pack.add(ITEM, i32::MAX);
        let mut out = GuestTrunks::default();
        g.expire(&mut out, &mut pack, Instant::now(), now(), true);
        assert_eq!(g.rows[&ID].step, Step::Refund);
        assert!(g.guest(ready, &mut pack).is_none(), "given up: a late Ready does not take it on");
        let mut g = reload(&g);
        pack.remove(ITEM, 5);
        for _ in 0..2 {
            g.expire(&mut out, &mut pack, Instant::now(), now(), false);
        }
        assert_eq!(pack.count(ITEM), i32::MAX);
        assert_eq!(pack.take_group(ITEM, worn()), 5);
        assert!(g.rows.is_empty());
    }

    #[test]
    fn a_destination_resaved_while_disabled_can_still_answer_the_source() {
        for put in [false, true] {
            let (mut h, mut g, ready) = offered(put);
            let mut pack = Inventory::new();
            let accept = g.guest(ready, &mut pack).unwrap();
            let answer = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
            if !put {
                // Lose the receipt. For a store lose the decision instead.
                let _ = g.guest(answer, &mut pack).unwrap();
            }
            let mut dest = CoopVehicles { journal: if put { std::mem::take(&mut h) } else { std::mem::take(&mut g) }, ..default() };
            let mut body = review_body(pack);
            for enabled in [false, true] {
                dest.save_trunks(&mut body, &BTreeMap::new());
                CoopVehicles::unproject(&mut body, |_| enabled);
                dest.load_trunks(&body.engine);
                assert_eq!(review_pack(&body).count(ITEM), if put { 0 } else { 2 });
            }
            if put {
                h = dest.journal;
                // No vehicle in this fixture, so no proof of a saved trunk.
                assert!(!h.rows[&ID].saved);
            } else {
                g = dest.journal;
            }
            let mut pack = review_pack(&body).clone();
            let answer = replay(&mut h, Packet::Poll(ID)).unwrap();
            let receipt = g.guest(answer, &mut pack).unwrap();
            replay(&mut h, receipt).unwrap();
            let mut back = Inventory::new();
            h.expire(&mut GuestTrunks::default(), &mut back, Instant::now(), now() + WEEK, false);
            g.expire(&mut GuestTrunks::default(), &mut pack, Instant::now(), now() + WEEK, false);
            assert_eq!(back.count(ITEM), 0);
            assert_eq!(pack.count(ITEM), if put { 3 } else { 2 });
        }
    }

    #[test]
    fn disabled_provider_keeps_a_refund_that_did_not_fit() {
        let mut scripts = crate::script::ScriptState::over_no_plugins();
        let game = &mut scripts.rt.as_mut().unwrap().game;
        let mut inv = Inventory::new();
        inv.add(ITEM, i32::MAX);
        let (_, mut g, _) = offered(true);
        g.expire(&mut GuestTrunks::default(), &mut inv, Instant::now(), now(), true);
        game.world.get(FormId::PLAYER_REF).unwrap().inventory = Some(inv);
        let mut body = crate::save::SaveBody::new(game.snapshot(), fnv_save::EngineSnapshot::new());
        let mut share = CoopVehicles { journal: g, ..default() };
        share.save_trunks(&mut body, &BTreeMap::new());
        CoopVehicles::unproject(&mut body, |_| false);
        share.load_trunks(&body.engine);
        let pack = body.game.sim.refs.get_mut(&FormId::PLAYER_REF).unwrap().inventory.as_mut().unwrap();
        pack.remove(ITEM, 5);
        for _ in 0..2 {
            share.journal.expire(&mut share.guest, pack, Instant::now(), now(), true);
        }
        assert_eq!(pack.count(ITEM), i32::MAX);
        assert_eq!(pack.take_group(ITEM, worn()), 5);
        assert!(share.guest.out.is_empty());
    }

    #[test]
    fn a_vehicle_key_names_its_mod() {
        for (id, object) in [("mod", Some("slot")), ("a:0:b", None), ("wägen", None)] {
            let r = Row::new(ID, Proposal { car: key(id, object, "cart"), ..ask(true) }, None);
            assert_eq!(r.provider(), Some(id));
        }
        for car in ["cart", "9:mod:0:cart", "0::0:cart", "3:mod:0:", "3:mod:2:cart"] {
            let r = Row::new(ID, Proposal { car: car.into(), ..ask(true) }, None);
            assert_eq!(r.provider(), None);
        }
    }

    #[test]
    fn a_confirmed_take_retries_a_lost_reconnect_poll_and_echo_then_stops() {
        let (mut h, mut g, ready) = offered(false);
        let mut pack = Inventory::new();
        let accept = g.guest(ready, &mut pack).unwrap();
        let answer = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
        let mut rollback = reload(&h);
        let _ = g.guest(answer.clone(), &mut pack).unwrap();
        let ticket = g.rows[&ID].ticket;
        let mut share = CoopVehicles { journal: g, ..default() };
        share.mark_written(&[(ID, ticket)]);
        let g = &mut share.journal;
        let receipt = g.guest(answer, &mut pack).unwrap();
        g.guest(replay(&mut h, receipt).unwrap(), &mut pack);
        assert!(g.rows[&ID].settled());
        g.end_link();
        let at = Instant::now();
        let mut out = GuestTrunks::default();
        for i in [0, 1, 3, 7] {
            g.poll(&mut out, at + GRANT_AGAIN * i);
            let Some(Msg::Journal(poll)) = out.out.pop_front() else { panic!("missing poll {i}") };
            if i == 0 {
                continue; // stream full
            }
            let answer = replay(&mut rollback, poll).unwrap();
            let receipt = g.guest(answer, &mut pack).unwrap();
            let echo = replay(&mut rollback, receipt).unwrap();
            if i == 3 {
                g.guest(Packet::Confirm(ID, ticket, true, false), &mut pack);
            } else if i == 7 {
                g.guest(echo, &mut pack);
            }
        }
        g.poll(&mut out, at + Duration::from_secs(600));
        assert!(out.out.is_empty());
        assert!(rollback.rows[&ID].recovery().is_empty());
        assert_eq!(pack.count(ITEM), 2);
    }

    #[test]
    fn a_host_without_the_transfer_is_not_asked_for_ever() {
        let (_, mut g, _) = offered(false);
        let r = g.rows.get_mut(&ID).unwrap();
        (r.step, r.ticket, r.confirmed) = (Step::Done(vec![(worn(), 2)]), 1, true);
        g.end_link();
        let (mut out, at) = (GuestTrunks::default(), Instant::now());
        let mut asked = 0;
        for i in 0..100 {
            g.poll(&mut out, at + GRANT_AGAIN * (20 * i));
            asked += out.out.drain(..).count();
        }
        assert_eq!(asked, REPLAYS as usize);
        // Another link may be to a host that has it.
        g.end_link();
        g.poll(&mut out, at + GRANT_AGAIN * 2000);
        assert_eq!(out.out.len(), 1);
    }

    #[test]
    fn a_lost_poll_or_confirmation_retries_without_an_open_view() {
        let (mut h, mut g, ready) = offered(false);
        let mut inv = Inventory::new();
        let accept = g.guest(ready, &mut inv).unwrap();
        let _ = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
        h.end_link();
        g.end_link();
        let mut out = GuestTrunks::default();
        let at = Instant::now();
        for i in 0..3 {
            // Asked again after two seconds, then after four.
            g.poll(&mut out, at + GRANT_AGAIN * [0, 1, 3][i]);
            let Some(Msg::Journal(poll)) = out.out.pop_front() else { panic!() };
            if i == 0 {
                continue;
            }
            let answer = replay(&mut h, poll).unwrap();
            let receipt = g.guest(wire(answer), &mut inv).unwrap();
            let confirm = replay(&mut h, receipt).unwrap();
            if i == 2 {
                let _ = g.guest(wire(confirm), &mut inv);
            }
        }
        assert_eq!(inv.count(ITEM), 2);
        assert!(g.rows[&ID].confirmed);
        // Nothing more to ask until its own save is written.
        g.poll(&mut out, at + Duration::from_secs(60));
        assert!(out.out.is_empty());
        let mut share = CoopVehicles { journal: g, ..default() };
        let ticket = share.journal.rows[&ID].ticket;
        share.mark_written(&[(ID, ticket)]);
        share.journal.poll(&mut out, at + Duration::from_secs(61));
        assert!(matches!(out.out.pop_front(), Some(Msg::Journal(Packet::Poll(ID)))));
        let g = share.journal;
        let mut next = reload(&g);
        assert!(next.begin(&mut out, ID.net, "cart", ITEM.0, 1, Units::Worn(Worn::PLAIN)));
        assert_eq!(next.rows.len(), 2);
        assert!(next.rows.keys().all(|id| id.req == 1));
    }

    #[test]
    fn a_full_journal_gives_up_its_oldest_settled_row_and_never_an_open_one() {
        let mut j = Journal::default();
        for n in 1..=CAP as u32 {
            let id = Id { req: n, ..ID };
            let mut r = Row::new(id, ask(true), None);
            r.step = Step::Accepted;
            j.rows.insert(id, r);
        }
        assert!(!j.room());
        for (n, born, both_saved) in [(3, 10, false), (4, 30, true), (5, 20, true)] {
            let r = j.rows.get_mut(&Id { req: n, ..ID }).unwrap();
            (r.step, r.confirmed, r.born) = (Step::Done(Vec::new()), true, born);
            (r.saved, r.peer_saved) = (both_saved, both_saved);
        }
        for gone in [5, 4, 3] {
            assert!(j.room());
            assert!(!j.rows.contains_key(&Id { req: gone, ..ID }));
            let id = Id { req: 5000 + gone, ..ID };
            j.rows.insert(id, Row::new(id, ask(true), None));
        }
        assert!(!j.room());
        assert_eq!(j.rows.len(), CAP);
    }

    #[test]
    fn independent_checkpoint_pairs_and_the_limit_of_a_rollback() {
        for put in [false, true] {
            let (mut h, mut g, ready) = offered(put);
            let mut after = Inventory::new();
            let accept = g.guest(ready, &mut after).unwrap();
            let held = reload(&g);
            let result = h.host(1, accept, |_, _| false, |_, _| vec![(worn(), 2)]).unwrap();
            g.guest(result, &mut after).unwrap();
            for host_old in [false, true] {
                for phase in 0..3 {
                    let mut host = if host_old { Journal::default() } else { reload(&h) };
                    let mut guest = match phase {
                        0 => Journal::default(),
                        1 => reload(&held),
                        _ => reload(&g),
                    };
                    let mut pack = if phase == 2 { after.clone() } else { Inventory::new() };
                    if phase == 0 && put {
                        pack.add_extra(ITEM, 5, worn());
                    }
                    if phase != 0 && !host_old {
                        let decision = replay(&mut host, Packet::Poll(ID)).unwrap();
                        guest.guest(decision, &mut pack).unwrap();
                        guest = reload(&guest);
                        let decision = replay(&mut host, Packet::Poll(ID)).unwrap();
                        let proof = guest.guest(decision, &mut pack).unwrap();
                        replay(&mut host, proof).unwrap();
                    }
                    let mut source = Inventory::new();
                    let at = Instant::now();
                    let wall = now() + WEEK;
                    host.expire(&mut GuestTrunks::default(), &mut source, at, wall, false);
                    guest.expire(&mut GuestTrunks::default(), &mut pack, at, wall, false);
                    let trunk = if host_old != put { 2 } else { 0 };
                    let expected = match (put, host_old, phase) {
                        (true, false, 0) => 7,
                        // The host went back to before a store it had confirmed.
                        (true, true, 2) => 3,
                        (false, true, 2) => 4,
                        (true, _, _) => 5,
                        _ => 2,
                    };
                    assert_eq!(trunk + pack.count(ITEM) + source.count(ITEM), expected);
                }
            }
        }
    }

    #[test]
    fn disconnect_reverses_last_frame_edits_in_a_legacy_view() {
        use crate::sim::test_world::{item_base, sim};
        let mut sim = sim(vec![item_base(ITEM.0)], vec![]);
        let player = FormId::PLAYER_REF;
        let container = place_view(&mut sim, 0x1000_0123, "Cart", [0.0; 3]).unwrap();
        sim.world.inventory_mut(container).unwrap().add(ITEM, 1);
        sim.world.inventory_mut(player).unwrap().add_extra(ITEM, 1, worn());
        let mut share = CoopVehicles {
            view: Some(View {
                net: ID.net, journal_key: None, container,
                baseline: stacks(&[(ITEM.0, 1)], &[]), uneven: Vec::new(), shown: true, age: 0.0,
            }),
            ..default()
        };
        assert_eq!(sim.world.transfer(container, player, ITEM, 1).unwrap(), 1);
        let pick = fnv_sim::inventory::Pick::row(worn().condition, worn().mods);
        assert_eq!(sim.world.transfer_at(player, container, ITEM, 1, pick).unwrap(), 1);
        leave_guest(&mut share, &mut sim, None, &State::new(crate::PlayState::Menu), &mut NextState::default());
        assert_eq!(sim.world.inspect_inventory(player).unwrap().groups().collect::<Vec<_>>(), [(ITEM, worn(), 1)]);
        assert!(share.view.is_none() && share.guest.waiting.is_empty() && share.guest.out.is_empty());
    }

    #[test]
    fn taking_the_only_plain_unit_does_not_take_a_later_replacement() {
        use crate::sim::test_world::{item_base, sim};
        let mut sim = sim(vec![item_base(ITEM.0)], vec![]);
        let container = place_view(&mut sim, 0x1000_0123, "Cart", [0.0; 3]).unwrap();
        sim.world.inventory_mut(container).unwrap();
        sim.world.inventory_mut(FormId::PLAYER_REF).unwrap().add(ITEM, 1);
        let mut share = CoopVehicles {
            view: Some(View {
                net: ID.net, journal_key: Some("cart".into()), container,
                baseline: stacks(&[(ITEM.0, 1)], &[]), uneven: Vec::new(), shown: true, age: 0.0,
            }),
            ..default()
        };
        reconcile_view(&mut share, &mut sim, None);
        let Some(Msg::Journal(Packet::Ask(_, ask))) = share.guest.out.pop_front() else { panic!("no take") };
        let mut trunk = Inventory::new();
        trunk.add_extra(ITEM, 1, worn());
        assert!(withdraw(&mut trunk, &ask).is_empty());
        assert_eq!(trunk.count(ITEM), 1);
    }

    #[test]
    fn a_take_gets_the_units_it_names_and_an_old_game_skips_the_name() {
        let named = Proposal { count: 2, take: Some(worn_of(&worn())), ..ask(false) };
        let other = Extra { mods: 0, ..worn() };
        let mut trunk = Inventory::new();
        trunk.add(ITEM, 1);
        trunk.add_extra(ITEM, 1, other);
        trunk.add_extra(ITEM, 1, worn());
        // With all that they are, and never one of the others instead.
        assert_eq!(withdraw(&mut trunk, &named), [(worn(), 1)]);
        assert!(withdraw(&mut trunk, &named).is_empty());
        assert_eq!(trunk.groups().collect::<Vec<_>>(), [(ITEM, Extra::default(), 1), (ITEM, other, 1)]);
        wire(Packet::Ask(ID, named.clone()));
        assert!(!Proposal { store: Some(worn()), ..named.clone() }.valid());
        // The packet as it was before is the same without the name.
        #[derive(Deserialize)]
        struct Old { car: String, base: FormId, count: i32, store: Option<Extra> }
        let old: Old = serde_json::from_slice(&serde_json::to_vec(&named).unwrap()).unwrap();
        assert_eq!(Proposal { car: old.car, base: old.base, count: old.count, store: old.store, take: None }, Proposal { take: None, ..named });
        let plain = serde_json::to_string(&ask(false)).unwrap();
        assert!(!plain.contains("take"), "{plain}");
        assert_eq!(serde_json::from_str::<Proposal>(&plain).unwrap(), ask(false));
    }

    #[test]
    fn mixed_groups_and_last_item_compete_on_actual_inventory() {
        let mut trunk = Inventory::new();
        trunk.add(ITEM, 1);
        trunk.add_extra(ITEM, 2, worn());
        let first = withdraw(&mut trunk, &ask(false));
        assert_eq!(first, [(Extra::default(), 1), (worn(), 2)]);
        assert!(withdraw(&mut trunk, &ask(false)).is_empty());
        let mut inv = Inventory::new();
        assert!(give(&mut inv, ITEM, &first));
        assert!(inv.try_remove_groups(ITEM, &[(Extra::default(), 1)]));
        assert_eq!(inv.groups().collect::<Vec<_>>(), [(ITEM, worn(), 2)]);
        // All of it or nothing, and what stays keeps its order.
        let other = Extra { magazine: Some(5), ..worn() };
        inv.add_extra(ITEM, 1, other);
        assert!(!inv.try_remove_groups(ITEM, &[(worn(), 1), (other, 2)]));
        assert!(inv.try_remove_groups(ITEM, &[(worn(), 1)]));
        assert_eq!(inv.take(ITEM, 1), [(worn(), 1)]);
    }
}
