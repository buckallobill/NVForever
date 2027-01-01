//! The players' actions (`nvf_play::coop_tables`) on the session's reliable stream
//! (`nvf_coop::action`), and the host's checks on the guests' ones.
//!
//! - [`pump`], each frame: this game's actions out ([`Tables::actions_out`]), each as one
//!   reliable item; the others' in ([`Tables::actions_in`]). The host takes a guest's
//!   action (its guard admitted it: [`host_rules`]), stamps the sender on it
//!   (`nvf_coop::action::relay`) and passes it on to every other guest; a guest takes
//!   the host's items as they come, the sender already stamped.
//! - [`host_rules`]: what the host lets through, per game, beyond the guard's parse and
//!   blob size: a rate per guest, and the game's own check of what the blob says
//!   (module tests). A duel's or a trade's messages must name one the host saw begin
//!   ([`Open`]: the invitations it let through and its own).
//! - [`EmoteBounds`]: a guest's state names an emote of this build's catalog.
//! - Chat ([`ChatPart`]): a guest's parts are the host's alone, never relayed; the host's game
//!   sends each player its own copy of a message, the action's table naming that player.
//!
//! Log lines: `co-op actions: …` (a refused send, the first of each game heard).

use super::{label, Coop};
use bevy::prelude::*;
use nvf_coop::action::{self, Action, Actions, GameRule, ANYONE};
use nvf_coop::guard::{Ctx, Rate, Reason, Rule, Subject, Verdict};
use nvf_coop::net::MAX_GUESTS;
use nvf_play::coop_social::duel::DELAY_MS;
use nvf_play::coop_social::trade::{cost, PRICE_MAX};
use nvf_coop::repl::ItemData;
use nvf_play::coop_listen::Msg as ListenMsg;
use nvf_play::coop_social::wire::{Data, Msg, Units};
use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use nvf_play::coop_tables::{game, Tables, R};
use nvf_play::world_marks::PingMsg;

/// Players' ids: the host 0, the guests 1 to [`MAX_GUESTS`].
fn a_player(id: u32) -> bool {
    id <= MAX_GUESTS as u32
}

/// The duels and trades under way, as the host saw them begin: (nonce, inviter, invited),
/// the newest last, at most [`OPEN_PER_INVITER`] of each inviter's (a new one forgets only
/// the inviter's own oldest, never another player's); and when each player last invited. Shared by the
/// guard's rule ([`Social`]) and [`pump`] (the host's own invitations) [design: a guest
/// cannot speak for a duel or a trade it is not in].
#[derive(Clone, Default)]
pub(super) struct Open(Arc<Mutex<OpenInner>>, Arc<AtomicBool>, Arc<AtomicU32>);

#[derive(Default)]
struct OpenInner {
    sessions: VecDeque<(u16, u8, u8)>,
    invited_at: BTreeMap<u8, Instant>,
    /// The last actor reported by each guest, cleared when its slot changes hands.
    talking: BTreeMap<u8, u32>,
    /// The trade buys let through, (session nonce, buyer, deal), the newest
    /// [`DEALS_KEPT`]: a deal passes once.
    deals: VecDeque<(u16, u8, u32)>,
}

/// How many trade deals the host remembers [design: as many as the owner does, per
/// session of one inviter's two at a time, with room].
const DEALS_KEPT: usize = 1024;

/// How many duels and trades the host remembers for each inviter [design: a duel and a
/// trade at once; the players are few ([`MAX_GUESTS`]), so the whole is bounded too].
const OPEN_PER_INVITER: usize = 2;
/// The least time between one player's invitations [design: one a second].
const INVITE_GAP: Duration = Duration::from_secs(1);

impl Open {
    /// The host's "Extra co-op games" row (`nvf_play::extra_games`), told each frame by
    /// [`pump`]: off, the host takes no Caravan invitation or message from a guest.
    pub(super) fn set_extra(&self, on: bool) {
        self.1.store(on, Ordering::Relaxed);
    }

    fn extra(&self) -> bool {
        self.1.load(Ordering::Relaxed)
    }

    /// The host's "Extra co-op games" row as [`pump`] last told it (for the other games'
    /// rules, `arm.rs`).
    pub(super) fn extra_on(&self) -> bool {
        self.extra()
    }

    /// The key arm wrestling matches go under in the host's game (the saloon's cell, found
    /// by editor ID: `nvf_minigames::armwrestle_coop::ArmBodies::table`), told each frame by
    /// [`pump`]; `None` while the host is not at the table. A guest's message for any other
    /// table is dropped (`arm.rs`).
    pub(super) fn set_arm_table(&self, key: Option<u32>) {
        self.2.store(key.unwrap_or(0), Ordering::Relaxed);
    }

    pub(super) fn arm_table(&self) -> Option<u32> {
        Some(self.2.load(Ordering::Relaxed)).filter(|k| *k != 0)
    }

    fn lock(&self) -> MutexGuard<'_, OpenInner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// `by` invited `to` to the session `nonce`.
    pub(super) fn invited(&self, nonce: u16, by: u8, to: u8) {
        let mut o = self.lock();
        o.sessions.retain(|e| !(e.0 == nonce && e.1 == by));
        o.sessions.push_back((nonce, by, to));
        // Only this inviter's own oldest go: one player's invitations never end another
        // pair's duel or trade.
        while o.sessions.iter().filter(|e| e.1 == by).count() > OPEN_PER_INVITER {
            if let Some(i) = o.sessions.iter().position(|e| e.1 == by) {
                o.sessions.remove(i);
            }
        }
    }

    /// Player `id` left or joined: its duels and trades are over, and its deals with them
    /// (a guest that comes back counts its nonces and deals from the start again, so its
    /// first buys are not the old ones'), and its invitation clock starts again.
    pub(super) fn forget(&self, id: u8) {
        let mut o = self.lock();
        o.sessions.retain(|e| e.1 != id && e.2 != id);
        o.deals.retain(|d| d.1 != id);
        o.invited_at.remove(&id);
        o.talking.remove(&id);
    }

    /// `a` and `b` are the two players of the session `nonce`.
    fn between(&self, nonce: u16, a: u8, b: u8) -> bool {
        self.lock().sessions.iter().any(|&(n, x, y)| n == nonce && ((x, y) == (a, b) || (x, y) == (b, a)))
    }

    /// `a` is one of the session's players.
    fn with(&self, nonce: u16, a: u8) -> bool {
        self.lock().sessions.iter().any(|&(n, x, y)| n == nonce && (x == a || y == a))
    }

    /// The buy `deal` of session `nonce` by `from` passes: once (a resent or replayed buy
    /// is the host's to drop, before it reaches the owner).
    fn deal_once(&self, nonce: u16, from: u8, deal: u32) -> bool {
        let mut o = self.lock();
        if o.deals.contains(&(nonce, from, deal)) {
            return false;
        }
        o.deals.push_back((nonce, from, deal));
        // The oldest go first.
        while o.deals.len() > DEALS_KEPT {
            o.deals.pop_front();
        }
        true
    }

    /// `by` may invite now (and is counted as having invited): at most one a [`INVITE_GAP`].
    fn may_invite(&self, by: u8, now: Instant) -> bool {
        let mut o = self.lock();
        if o.invited_at.get(&by).is_some_and(|&t| now.saturating_duration_since(t) < INVITE_GAP) {
            return false;
        }
        o.invited_at.insert(by, now);
        true
    }
}

/// The interaction wheel's messages [design]:
/// - one a guest can read, for another player;
/// - an invitation under the sender's own nonce (its id in the top 4 bits, as
///   `nvf_play::coop_social` makes them), at most one a second;
/// - any other message of a duel or a trade between the sender and that player that the
///   host saw begin; a thrown body's, of one the sender is in, since it goes to everyone;
/// - a duel's countdown within the duel's own (`nvf_play::coop_social::duel::DELAY_MS`), its
///   winner one of its two players or nobody, a thrown body's velocity within what a duel
///   throws (`nvf_play::coop_social::duel::THROW`, with room).
struct Social(Open);

/// The fastest a duel's thrown body may go, game units a second, along each axis [design].
const THROW_MAX: i32 = 1000;

impl GameRule for Social {
    fn check(&self, ctx: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        let Some(m) = Msg::decode(blob) else { return Verdict::Drop(Reason::Rule("social: unreadable")) };
        if !a_player(table) || table == u32::from(from) {
            return Verdict::Drop(Reason::Rule("social: for no other player"));
        }
        let to = table as u8;
        let nonce = m.nonce();
        // Play Caravan is a game NVForever adds: with the Extra co-op games off nobody may
        // start one on this host's party; a game already begun is carried on, and its messages
        // still pass, whatever the row says now [design].
        let caravan = matches!(m, Msg::Invite { kind: nvf_play::coop_social::wire::Kind::Caravan, .. });
        if caravan && !self.0.extra() {
            return Verdict::Drop(Reason::Rule("social: the extra co-op games are off"));
        }
        let known = match m {
            Msg::Invite { .. } => {
                if nonce >> 12 != u16::from(from & 0xF) {
                    return Verdict::Drop(Reason::Rule("social: an invitation under another's nonce"));
                }
                if !self.0.may_invite(from, ctx.now) {
                    return Verdict::Drop(Reason::Rate);
                }
                self.0.invited(nonce, from, to);
                return Verdict::Accept;
            }
            Msg::Thrown { .. } => self.0.with(nonce, from),
            _ => self.0.between(nonce, from, to),
        };
        if !known {
            return Verdict::Drop(Reason::Rule("social: no such duel or trade"));
        }
        // A buy passes once: its deal is the buyer's number for it (0 is none).
        if let Msg::TradeBuy { deal, .. } = m {
            if deal == 0 || !self.0.deal_once(nonce, from, deal) {
                return Verdict::Drop(Reason::Rule("social: a trade deal that was heard before"));
            }
        }
        let item_ok = |item: u32| ctx.forms.is_none_or(|f| f.item(item));
        // What a line or a sale names of an item's units and data: in bounds, and what that
        // item can have (mods only in its own slots).
        let units_ok = |item: u32, u: &Units| u.in_bounds() && ctx.forms.is_none_or(|f| f.item_data(item, &ItemData { condition: u.at, mods: u.mods, ..Default::default() }));
        let data_ok = |item: u32, d: &Data| d.in_bounds() && ctx.forms.is_none_or(|f| f.item_data(item, &ItemData { condition: d.condition, mods: d.mods, magazine: d.magazine, owner: d.owner }));
        // A price is 1 to PRICE_MAX (a price of 0 is the owner declining); what a count of
        // them costs fits in the caps a player holds (`trade::cost`).
        let priced = |item: u32, units: &Units, count: u16, each: u32| count >= 1 && (1..=PRICE_MAX).contains(&each) && cost(each, count).is_some() && item_ok(item) && units_ok(item, units);
        let in_bounds = match m {
            Msg::TradeStock { items, .. } => items.iter().all(|(item, units, count)| *count >= 1 && item_ok(*item) && units_ok(*item, units)),
            // (a count of 0 withdraws the request)
            Msg::TradeRequest { item, units, .. } => item_ok(item) && units_ok(item, &units),
            Msg::TradePrice { item, units, each, .. } => each <= PRICE_MAX && item_ok(item) && units_ok(item, &units),
            Msg::TradeBuy { item, units, count, each, .. } | Msg::TradeRefused { item, units, count, each, .. } => priced(item, &units, count, each),
            // The units a sale hands over add up to what was bought, each in bounds.
            Msg::TradeSold { item, units, count, each, groups, .. } => priced(item, &units, count, each) && groups.iter().map(|g| u32::from(g.1)).sum::<u32>() == u32::from(count) && groups.iter().all(|(d, n)| *n >= 1 && data_ok(item, d)),
            Msg::DuelFreeze { delay_ms, .. } => (DELAY_MS.0..=DELAY_MS.1).contains(&delay_ms),
            Msg::DuelOver { winner, .. } => winner == from || winner == to || winner == u8::MAX, // 255: nobody
            Msg::Thrown { velocity, .. } => velocity.iter().all(|v| v.abs() <= THROW_MAX),
            // A Caravan deck: card forms this load order has, at most what a deck holds.
            Msg::CaravanDeck { cards, .. } => cards.len() <= nvf_play::coop_social::wire::DECK_PAGE && cards.iter().all(|&c| ctx.forms.is_none_or(|f| f.caravan_card(c))),
            // A move's side is one of the two, its track and cards within the board's.
            Msg::CaravanMove { mv, .. } => nvf_play::coop_social::wire::CaravanMove::in_bounds(&mv),
            // A stake offer is no more than the caps the sender says it holds, and only the
            // inviter (whose id is in the nonce) announces the stake as agreed.
            Msg::CaravanBet { funds, offer, agreed, .. } => offer.is_none_or(|o| o <= funds) && (!agreed || nonce >> 12 == u16::from(from & 0xF)),
            // The rest carry nothing to bound: a session's own words.
            Msg::Invite { .. } | Msg::Answer { .. } | Msg::Quit { .. } | Msg::DuelReady { .. } | Msg::DuelHit { .. } | Msg::TradeBrowse { .. } => true,
        };
        if !in_bounds {
            return Verdict::Drop(Reason::Bounds);
        }
        Verdict::Accept
    }
}

/// A guest's state: its emote one of this build's (`nvf_play::emotes::CATALOG`; 0 none),
/// in a phase there is (`nvf_coop::net::emote`) [design: the others' games look the emote
/// up by its number].
pub(super) struct EmoteBounds;

impl Rule for EmoteBounds {
    fn check(&self, _: &Ctx, subject: &Subject) -> Verdict {
        if let Subject::Msg(nvf_coop::net::Msg::State { state, .. }) = subject {
            let e = &state.emote;
            if usize::from(e.id) > nvf_play::emotes::CATALOG.len() || e.phase > nvf_coop::net::emote::ONCE {
                return Verdict::Drop(Reason::Bounds);
            }
        }
        Verdict::Accept
    }
}

/// A ping: for everyone, readable, at a place the host knows, its point near where the
/// guest last stood [design: a ping is something the guest can see; the guard's
/// `Reason::Moved` reach is the guest's own movement, this is the ping's].
struct Ping;

/// How far from the guest's last state a ping's point may be (game units) [design: past a
/// long sight line].
const PING_REACH: f32 = 30_000.0;

impl GameRule for Ping {
    fn check(&self, ctx: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        let Some(p) = PingMsg::decode(blob) else { return Verdict::Drop(Reason::Rule("ping: unreadable")) };
        if table != game::EVERYONE {
            return Verdict::Drop(Reason::Rule("ping: not for everyone"));
        }
        if p.clear {
            return Verdict::Accept;
        }
        let place = if p.interior != 0 { nvf_coop::net::Place::Interior(p.interior) } else { nvf_coop::net::Place::Exterior(p.world) };
        if ctx.forms.is_some_and(|f| !f.place(place)) {
            return Verdict::Drop(Reason::Bounds);
        }
        if let Some(last) = ctx.last {
            let d = (0..3).map(|i| (p.pos[i] - last.feet[i]).powi(2)).sum::<f32>().sqrt();
            if d > PING_REACH {
                return Verdict::Drop(Reason::Moved);
            }
        }
        Verdict::Accept
    }
}

/// The actor a guest talks to: table 0, one reference (0: none), a placed actor the host
/// knows. Not measured against the guest: the host's rule sees the actor's place in the
/// plugins, not where it is now (a companion or a scheduled NPC is far from it) [design].
struct Talk(Open);

impl GameRule for Talk {
    fn check(&self, ctx: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        let mut r = R(blob);
        let (0, Some(actor), true) = (table, r.u32(), r.done()) else { return Verdict::Drop(Reason::Rule("talk: not one reference")) };
        if actor == 0 {
            self.0.lock().talking.remove(&from);
            return Verdict::Accept; // the talk is over
        }
        let Some(forms) = ctx.forms else {
            self.0.lock().talking.insert(from, actor);
            return Verdict::Accept;
        };
        if forms.actor(actor) {
            self.0.lock().talking.insert(from, actor);
            return Verdict::Accept;
        }
        // A reference made at run time (0xFF...) is in no plugin: the host's table cannot
        // judge it, and the guest did nothing wrong in naming it.
        if actor >> 24 == 0xFF {
            return Verdict::Drop(Reason::Unknown);
        }
        Verdict::Drop(Reason::Rule("talk: not a placed actor"))
    }
}

/// A guest's party-mode request (`nvf_play::coop_party`): table 0, a message that parses, one
/// the guest sends (its items, its character, what its listeners lend it within
/// [`lent_in_bounds`], and its requests; the host's answers are never a guest's), and an opened
/// actor a placed one. The reach, who else is talking and the choice are the host's
/// game's to check (`fnv_game::coop_party`).
struct Party;

impl GameRule for Party {
    fn check(&self, ctx: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        use nvf_play::coop_party::Msg;
        if table != 0 {
            return Verdict::Drop(Reason::Rule("party: not for the host"));
        }
        match Msg::decode(blob) {
            Some(Msg::Open { actor, .. }) => match ctx.forms {
                Some(forms) if !forms.actor(actor) && actor >> 24 != 0xFF => Verdict::Drop(Reason::Rule("party: not a placed actor")),
                _ => Verdict::Accept,
            },
            Some(Msg::Activate { reference, .. } | Msg::Terminal { reference, .. } | Msg::Mechanism { reference, .. }) => {
                if reference == 0 {
                    Verdict::Drop(Reason::Bounds)
                } else {
                    Verdict::Accept
                }
            }
            // Whether a guest's weapon makes this explosion, and where, is the host's game's to
            // check (`Game::explode_for_guest`).
            Some(Msg::Blast { explosion, .. }) => match ctx.forms {
                Some(forms) if !forms.explosion(explosion) => Verdict::Drop(Reason::Rule("party: not an explosion")),
                _ => Verdict::Accept,
            },
            Some(Msg::TerminalChoice { reference: 0, .. } | Msg::TerminalChoice { menu: 0, .. }) => Verdict::Drop(Reason::Bounds),
            Some(Msg::TerminalChoice { .. }) => Verdict::Accept,
            Some(Msg::Listeners { lent, .. }) if !lent_in_bounds(&lent) => Verdict::Drop(Reason::Bounds),
            Some(Msg::Items { .. } | Msg::Stats { .. } | Msg::Pick { .. } | Msg::Leave { .. } | Msg::Button { .. } | Msg::Listeners { .. }) => Verdict::Accept,
            Some(Msg::Reply { .. } | Msg::MenuReply { .. } | Msg::Traits { .. } | Msg::Show { .. }) => Verdict::Drop(Reason::HostOnly),
            None => Verdict::Drop(Reason::Rule("party: unreadable")),
        }
    }
}

// Feature 6648. These tags cannot begin a legacy Part. The address is public and
// changes on slot reuse. Never send a session's join token.
const ROSTER: u8 = 255;
const ADDRESSED: u8 = 254;

pub(super) fn request_body(blob: &[u8]) -> (Option<u64>, &[u8]) {
    if blob.first() == Some(&ADDRESSED) && blob.len() >= 9 {
        (Some(u64::from_le_bytes(blob[1..9].try_into().unwrap())), &blob[9..])
    } else {
        (None, blob)
    }
}

pub(super) fn address_request(t: &Tables, blob: &[u8]) -> Option<Vec<u8>> {
    let id = nvf_play::coop_chat::Part::decode(blob)?.other;
    if !t.can_whisper(id) {
        return None;
    }
    let mut out = vec![ADDRESSED];
    out.extend_from_slice(&t.whisper_keys.get(&id)?.0.to_le_bytes());
    out.extend_from_slice(blob);
    Some(out)
}

fn guest_part<'a>(t: &Tables, extended: bool, blob: &'a [u8]) -> Option<&'a [u8]> {
    use nvf_play::coop_chat::{Kind, Part};
    let (key, body) = request_body(blob);
    let part = Part::decode(body)?;
    match part.kind {
        Kind::Public if key.is_none() => Some(body),
        Kind::Whisper if extended && key.is_some() && key == t.whisper_keys.get(&part.other).map(|p| p.0) => Some(body),
        _ => None,
    }
}

fn roster_blob(t: &Tables) -> Vec<u8> {
    let mut w = nvf_play::coop_tables::W(vec![ROSTER, t.chat_peers.len() as u8]);
    for &id in &t.chat_peers {
        let (key, name) = &t.whisper_keys[&id];
        w.u8(id).0.extend_from_slice(&key.to_le_bytes());
        w.str(name);
    }
    w.0
}

pub(super) fn take_roster(t: &mut Tables, blob: &[u8]) -> Option<()> {
    let mut r = R(blob.strip_prefix(&[ROSTER])?);
    let me = t.me?;
    let count = usize::from(r.u8()?);
    let mut keys = nvf_coop::net::ChatRoster::new();
    for _ in 0..count {
        let id = r.u8()?;
        let key = u64::from(r.u32()?) | (u64::from(r.u32()?) << 32);
        let name = std::str::from_utf8(r.bytes()?).ok()?;
        if !a_player(id.into()) || key == 0 || nvf_coop::guard::clean_name(name) != name || keys.insert(id, (key, label(id, name))).is_some() {
            return None;
        }
    }
    if !r.done() || !keys.contains_key(&0) || !keys.contains_key(&me) {
        return None;
    }
    nvf_play::coop_chat::install_roster(t, keys);
    Some(())
}

fn sync_whispers(t: &mut Tables, link: &nvf_coop::net::Link) {
    if std::mem::take(&mut t.whisper_sync) {
        t.whisper_pending.clear();
        for &id in &t.chat_peers {
            if id != 0 && link.supports_peer(id, nvf_coop::net::WHISPER_FEATURE) {
                t.whisper_pending.push(id);
            }
        }
    }
    if t.whisper_pending.is_empty() {
        return;
    }
    let blob = roster_blob(t);
    let keys = &t.whisper_keys;
    t.whisper_pending.retain(|&id| {
        let a = Action { game: game::CHAT, from: 0, table: id.into(), blob: blob.clone() };
        !link.send_chat(id, keys[&id].0, true, a.encode().expect("six bounded names and addresses"))
    });
}

const _: () = assert!(game::CHAT == action::CHAT);

/// A guest's chat message part (`nvf_play::coop_chat`): one that parses, of a kind a guest
/// sends (an overheard whisper is the host's to make), a public one for everyone and a
/// whisper for the other player it names, never the sender. The host's game puts the parts
/// together, cleans and cuts the text at the lobby's limit and keeps each sender's message
/// budget (`nvf_play::coop_chat::HostChat`); this is the parse and the names [design, #8124].
struct ChatPart;

impl GameRule for ChatPart {
    fn check(&self, _: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        use nvf_play::coop_chat::{Kind, Part};
        let (key, body) = request_body(blob);
        let Some(p) = Part::decode(body) else { return Verdict::Drop(Reason::Rule("chat: unreadable")) };
        match p.kind {
            Kind::Overheard => Verdict::Drop(Reason::HostOnly),
            Kind::Public if key.is_some() => Verdict::Drop(Reason::Rule("chat: addressed public message")),
            Kind::Public if table != game::EVERYONE => Verdict::Drop(Reason::Rule("chat: a public message for one player")),
            Kind::Whisper if table != u32::from(p.other) || !a_player(table) || table == u32::from(from) => Verdict::Drop(Reason::Rule("chat: a whisper for no other player")),
            _ => Verdict::Accept,
        }
    }
}

/// A guest's companion request (`nvf_play::coop_companions`): a line or a wheel command, for
/// the host (table 0), naming a placed actor the host knows. Only a guest's requests are
/// taken: the party, the offers and the answers are the host's to tell. What the line is, who leads the
/// companion and whether the guest is near enough are the host's game's to judge: it knows
/// the world and the party; this is the parse and the names [design].
struct Companions;

impl GameRule for Companions {
    fn check(&self, ctx: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        use nvf_play::coop_companions::Msg as C;
        let Some(m) = C::decode(blob) else {
            return Verdict::Drop(Reason::Rule("companions: unreadable"));
        };
        if table != 0 {
            return Verdict::Drop(Reason::Rule("companions: not for the host"));
        }
        let item_ok = |item: u32| item != 0 && ctx.forms.is_none_or(|f| f.item(item));
        let actor = match m {
            C::Line { actor, info } if info != 0 => actor,
            C::Wheel { actor, command }
                if usize::from(command) < fnv_game::companion_wheel::Command::ALL.len() =>
            {
                actor
            }
            C::Stimpak { actor, item } | C::Spent { actor, item, .. } if item_ok(item) => actor,
            C::InvOpen { actor, .. } => actor,
            // The moves are of at least one and of items the game has: what the companion
            // holds and what it may be given is the host's game's to judge.
            C::InvMoves { actor, moves, .. }
                if !moves.is_empty()
                    && moves.len() <= fnv_game::coop_companions::MOVES_MAX
                    && moves.iter().all(|&(item, count, _)| count >= 1 && item_ok(item)) =>
            {
                actor
            }
            // What the guest is: no actor, within bounds when it parses.
            C::Stats { .. } => return Verdict::Accept,
            C::Line { .. }
            | C::Wheel { .. }
            | C::Stimpak { .. }
            | C::Spent { .. }
            | C::InvMoves { .. } => return Verdict::Drop(Reason::Bounds),
            _ => return Verdict::Drop(Reason::Rule("companions: only the host tells the party")),
        };
        if actor == 0 {
            return Verdict::Drop(Reason::Bounds);
        }
        let Some(forms) = ctx.forms else {
            return Verdict::Accept;
        };
        if forms.actor(actor) {
            return Verdict::Accept;
        }
        // As a talk: a reference made at run time is in no plugin, and no fault of the guest's.
        if actor >> 24 == 0xFF {
            return Verdict::Drop(Reason::Unknown);
        }
        Verdict::Drop(Reason::Rule("companions: not a placed actor"))
    }
}

/// A guest's audio message: its Pip-Boy station or the stations it hears, table 0, within
/// the layout's bounds. The clock and the stations' lines are the host's to say.
struct Audio;

const _: () = assert!(game::AUDIO == action::AUDIO);

impl GameRule for Audio {
    fn check(&self, _: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        if table != 0 || !nvf_play::coop_audio::guest_may_send(blob) {
            return Verdict::Drop(Reason::Rule("audio: not a guest's station message"));
        }
        Verdict::Accept
    }
}

/// A guest's skip of the host's scene (`nvf_play::coop_skip`): only a press, and only to
/// the host (table 0); the offers, skips and ends are the host's alone.
struct Skip;

impl GameRule for Skip {
    fn check(&self, _: &Ctx, _: u8, table: u32, blob: &[u8]) -> Verdict {
        match nvf_play::coop_skip::Msg::decode(blob) {
            None => Verdict::Drop(Reason::Rule("skip: unreadable")),
            Some(nvf_play::coop_skip::Msg::Press { .. }) if table == 0 => Verdict::Accept,
            Some(nvf_play::coop_skip::Msg::Press { .. }) => Verdict::Drop(Reason::Rule("skip: a press is for the host")),
            Some(_) => Verdict::Drop(Reason::Rule("skip: only the host offers")),
        }
    }
}

/// Whether what listeners lend a speaker is what a game sends: each skill and S.P.E.C.I.A.L.
/// attribute at most once, a number within `fnv_game::coop_listen::LENT_MAX`.
fn lent_in_bounds(values: &[(u16, f32)]) -> bool {
    values.iter().enumerate().all(|(i, &(code, v))| fnv_game::coop_listen::lendable(code, v) && !values[..i].iter().any(|&(c, _)| c == code))
}

/// Listen to Conversation's messages (`nvf_play::coop_listen`) [design]:
/// - readable and exactly as the game writes them (a longer list, a longer tag or an extra
///   byte is not one a game sends);
/// - a listener's (a join, a leave, a vote) for another player: the speaker, who answers;
/// - a speaker's (a view, an end of the conversation) under the sender's own id, and a view
///   only while the sender has told the host it talks, about that actor, with a line or
///   choices, not both, and votes by players and for choices the view lists;
/// - a vote names both its topic and its line, or neither (taken back);
/// - a join's values are [`lent_in_bounds`].
struct Listen(Open);

impl GameRule for Listen {
    fn check(&self, _: &Ctx, from: u8, table: u32, blob: &[u8]) -> Verdict {
        let Some(m) = ListenMsg::decode(blob) else { return Verdict::Drop(Reason::Rule("listen: unreadable")) };
        if m.encode() != blob {
            return Verdict::Drop(Reason::Bounds);
        }
        match &m {
            ListenMsg::Join { .. } | ListenMsg::Leave | ListenMsg::Vote { .. } => {
                if !a_player(table) || table == u32::from(from) {
                    return Verdict::Drop(Reason::Rule("listen: for no other player"));
                }
            }
            ListenMsg::View(_) | ListenMsg::End | ListenMsg::Open { .. } => {
                if table != u32::from(from) {
                    return Verdict::Drop(Reason::Rule("listen: not under the sender's own id"));
                }
            }
        }
        let in_bounds = match &m {
            ListenMsg::Join { values } => lent_in_bounds(values),
            ListenMsg::View(v) => {
                self.0.lock().talking.get(&from) == Some(&v.actor)
                    && (v.line.is_none() || v.choices.is_empty())
                    && v.choices.iter().all(|c| c.topic != 0 && c.info != 0 && c.flags & !0xF == 0)
                    && v.votes.iter().all(|&(who, at)| a_player(u32::from(who)) && usize::from(at) < v.choices.len())
            }
            ListenMsg::Vote { choice, .. } => choice.is_none_or(|(topic, info)| topic != 0 && info != 0),
            ListenMsg::Leave | ListenMsg::End | ListenMsg::Open { .. } => true,
        };
        if in_bounds {
            Verdict::Accept
        } else {
            Verdict::Drop(Reason::Bounds)
        }
    }
}

/// The host's checks on actions, for its guard ([`Actions::kind`]).
pub(super) fn host_rules(open: Open) -> Actions {
    let mut a = Actions::default();
    // [design: a wheel's exchange is a few messages a second; a trade's stock pages come
    // in a burst.]
    a.register(game::SOCIAL, Rate { burst: 24.0, per_sec: 12.0 }, Box::new(Social(open.clone())));
    // [design: a ping a second is plenty; a few at once to place one and clear it.]
    a.register(game::PING, Rate { burst: 4.0, per_sec: 1.0 }, Box::new(Ping));
    // [design: told on a change and again every few seconds.]
    a.register(
        game::TALK,
        Rate {
            burst: 4.0,
            per_sec: 2.0,
        },
        Box::new(Talk(open.clone())),
    );
    // [design: a hire or a command now and then; a few at once to give several.]
    a.register(
        game::COMPANION,
        Rate {
            burst: 6.0,
            per_sec: 3.0,
        },
        Box::new(Companions),
    );
    // The shared blackjack table's asks (`super::tables`).
    super::tables::register(&mut a);
    // The shared roulette, slots and poker tables' asks (`super::casino_tables`).
    super::casino_tables::register(&mut a);
    // [design: a request is a few messages (its character, its items, then the ask), a guest
    // asks at most one each `fnv_game::coop_party::MIN_GAP` (0.35 s), and a big inventory is
    // up to eight items messages: burst 40 / 24 per sec leaves room for normal inventories
    // and short rapid-click bursts without dropping an ask unanswered.]
    a.register(game::PARTY, Rate { burst: 40.0, per_sec: 24.0 }, Box::new(Party));
    // [design: a guest presses once a scene; a few for a run of short scenes.]
    a.register(game::SKIP, Rate { burst: 4.0, per_sec: 1.0 }, Box::new(Skip));
    // The co-op matches' asks (`super::matches`).
    super::matches::register(&mut a);
    // [design: the guest's own Pip-Boy station on a change and every few seconds, its heard
    // stations every few seconds; the clock and the lines are the host's only.]
    a.register(game::AUDIO, Rate { burst: 8.0, per_sec: 2.0 }, Box::new(Audio));
    // [design: a drinking contest's steering goes 12 times a second; answers, a leave and the rest are a
    // few a minute.]
    a.register(game::DRINK, Rate { burst: 30.0, per_sec: 20.0 }, Box::new(super::drink::Drink::new(open.clone())));
    // [design: the count of taps goes every 0.08 s while tapping and again every few seconds; a
    // seat, a leave and a call for the opponent are a few a minute.]
    a.register(game::ARMWRESTLE, Rate { burst: 20.0, per_sec: 14.0 }, Box::new(super::arm::ArmWrestle::new(open.clone())));
    // [design: a message is one part, or up to 45 for the longest; the host's game keeps the
    // message budget (`nvf_play::coop_chat::SPAM_BURST`), this bounds the parts.]
    a.register(game::CHAT, Rate { burst: 48.0, per_sec: 24.0 }, Box::new(ChatPart));
    // [design: a listener's join once a second and its votes; a speaker's view twice a
    // second and when the list, the line or a vote changes.]
    a.register(game::LISTEN, Rate { burst: 12.0, per_sec: 6.0 }, Box::new(Listen(open)));
    a
}

/// Leave only unsent pack moves for the guest to reverse on departure.
fn disconnected(tables: &mut Tables) {
    use nvf_play::coop_companions::Msg as Companion;
    tables.actions_out.retain(|(_, kind, blob)| {
        *kind == game::COMPANION && matches!(Companion::decode(blob), Some(Companion::InvMoves { .. }))
    });
    tables.reset_companion_pack = !tables.actions_out.is_empty();
}

/// Keep refused Party actions at the front of next frame's outbox. Once a peer
/// is blocked, even a slot freed mid-frame must go to its oldest action first.
fn send_party(tables: &mut Tables, waiting: &mut BTreeMap<u32, usize>, action: Action, send: impl FnOnce(Vec<u8>) -> bool) {
    let table = action.table;
    if tables.host && !u8::try_from(table).is_ok_and(|id| tables.names.contains_key(&id)) {
        return;
    }
    let n = waiting.entry(table).or_default();
    if *n == 0 {
        let Some(item) = action.encode() else {
            warn!("co-op actions: a Party action is too long to send");
            return;
        };
        if send(item) {
            return;
        }
    }
    // [design] At most one stream's worth per peer. Leave room for the
    // answer if the last slot would hold only its Show.
    const LIMIT: usize = nvf_coop::rel::MAX_UNACKED;
    use nvf_play::coop_party::Msg as PartyMsg;
    if *n >= LIMIT || (*n == LIMIT - 1 && matches!(PartyMsg::decode(&action.blob), Some(PartyMsg::Show { .. }))) {
        *n = LIMIT;
        warn!("co-op actions: Party retry queue full for table {table}");
        return;
    }
    tables.send(table, game::PARTY, action.blob);
    *n += 1;
}

// The Party system can be absent for several pumps while a world loads.
fn retire_party_actions(tables: &mut Tables, started_over: &[u8]) {
    tables.actions_in.retain(|(from, _, game_id, _)| *game_id != game::PARTY || !started_over.contains(from));
    tables.actions_out.retain(|(to, game_id, _)| *game_id != game::PARTY || !started_over.iter().any(|&id| u32::from(id) == *to));
    for &id in started_over {
        if !tables.started_over.contains(&id) {
            tables.started_over.push(id);
        }
    }
}

/// The optional co-op feature an action of game `g` belongs to: it goes only to, and is taken
/// only from, a game that agreed to it.
fn feature_of(g: u8) -> Option<u32> {
    match g {
        game::CHAT => Some(nvf_coop::net::CHAT_FEATURE),
        game::LISTEN => Some(nvf_coop::net::LISTEN_FEATURE),
        _ => None,
    }
}

/// The host's word that player `id`'s game started again, its `run`th time: a table view from
/// that player and for everyone, of that number alone
/// (`nvf_play::coop_tables::matches::take_views`). Only the host says it: `matches::View`
/// refuses a guest's own.
fn again_item(id: u8, run: u8) -> Option<Vec<u8>> {
    (Action { game: game::VIEW, from: id, table: game::EVERYONE, blob: vec![run] }).encode()
}

/// Which guest the host tells of which player's restart: every guest of the `new` ones, and a
/// guest whose stream started again (`reset`: what was on its way is lost) of all of them
/// again. The number makes one heard twice count once. A player is not told of its own.
fn restarts_to_tell(restarts: &std::collections::BTreeMap<u8, u8>, new: &[u8], reset: &[u8], guests: impl Iterator<Item = u8>) -> Vec<(u8, u8, u8)> {
    guests
        .filter(|g| *g != 0)
        .flat_map(|g| restarts.iter().filter(move |(id, _)| **id != g && (new.contains(id) || reset.contains(&g))).map(move |(&id, &run)| (g, id, run)))
        .collect()
}

/// The actions out and in (module notes), and the session [`Tables`] shows.
pub(super) fn pump(
    mut coop: ResMut<Coop>,
    mut tables: ResMut<Tables>,
    mut heard: Local<Vec<u8>>,
    arm: Option<Res<nvf_minigames::armwrestle_coop::ArmBodies>>,
    rigs: Query<&crate::object_anims::GroupRig>,
) {
    use nvf_coop::net::MECHANISMS_FEATURE;
    use nvf_play::coop_party::Msg as PartyMsg;
    let coop = &mut *coop;
    coop.social_open.set_extra(coop.extra_games);
    coop.social_open.set_arm_table(arm.and_then(|a| a.table));
    let inbox = std::mem::take(&mut coop.actions_in);
    let started_over = std::mem::take(&mut coop.started_over);
    let new_runs = std::mem::take(&mut coop.new_runs);
    let told_again = std::mem::take(&mut coop.told_again);
    let Some(link) = coop.link.as_ref() else {
        // Left, closed or dropped: over for the tables open here too (`Tables::over`).
        coop.restarts.clear();
        if tables.on || !tables.over {
            let queued = std::mem::take(&mut tables.actions_out);
            *tables = Tables::default();
            tables.actions_out = queued;
            disconnected(&mut tables);
            tables.over = true;
        }
        return;
    };
    // The host ended the session or is gone, or this player was removed: the link stays a
    // while, until the guest's autosave (`leave::guest_leaves`).
    let over = coop.ended || matches!(coop.leaving, super::leave::Leaving::Ended { .. });
    if tables.over != over {
        tables.over = over;
    }
    let me = link.id();
    let host = link.is_host();
    let names: std::collections::HashMap<u8, String> = coop.peers.iter().map(|(&id, p)| (id, label(id, &p.name))).chain(me.map(|id| (id, coop.name.clone()))).collect();
    let on = me.is_some();
    let mechanism_peers: Vec<_> = if host {
        coop.peers.keys().copied().filter(|&id| id != 0 && link.supports_peer(id, MECHANISMS_FEATURE)).collect()
    } else if on && link.supports_peer(0, MECHANISMS_FEATURE) {
        vec![0]
    } else {
        Vec::new()
    };
    if !started_over.is_empty() {
        // Retire both directions before appending the new run's inbox.
        retire_party_actions(&mut tables, &started_over);
    }
    if tables.mechanism_peers != mechanism_peers {
        tables.mechanism_peers = mechanism_peers;
    }
    let radio_sync = on && link.radio_sync();
    if tables.radio_sync != radio_sync {
        tables.radio_sync = radio_sync;
    }
    let chat = on && link.supports_peer(0, nvf_coop::net::CHAT_FEATURE);
    let listen = on && link.supports_peer(0, nvf_coop::net::LISTEN_FEATURE);
    // The host: itself and the guests that agreed to a feature it has.
    let agreed = |has: bool, feature: u32| -> Vec<u8> {
        if !host || !has {
            return Vec::new();
        }
        // Keep chat membership and addresses from the same event drain.
        let supports = |id: &u8| match feature {
            nvf_coop::net::CHAT_FEATURE => tables.whisper_keys.contains_key(id),
            _ => link.supports_peer(*id, feature),
        };
        let mut ids: Vec<u8> = std::iter::once(0).chain(coop.peers.keys().copied().filter(supports)).collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    };
    let chat_peers = agreed(chat, nvf_coop::net::CHAT_FEATURE);
    let listen_peers = agreed(listen, nvf_coop::net::LISTEN_FEATURE);
    let queued_stream = tables.terminal_stream;
    let stream = if on && !host { link.terminal_stream() } else { None };
    if queued_stream != stream {
        tables.terminal_stream = stream;
    }
    // The last place seen before a loading screen or a lost link is no proof of reach.
    let mut terminal_peers: Vec<u8> = coop.peers.iter().filter_map(|(&id, peer)| {
        (host && !peer.lost && !peer.newest()?.loading() && link.supports_peer(id, nvf_coop::net::TERMINAL_CHOICE_FEATURE)).then_some(id)
    }).collect();
    terminal_peers.sort_unstable();
    if tables.terminal_peers != terminal_peers {
        tables.terminal_peers = terminal_peers;
    }
    // The guests a Party-mode box's numbers go to (#8621, optional feature 8621).
    let mut box_vars_peers: Vec<u8> = if host { coop.peers.keys().copied().filter(|&id| link.supports_peer(id, nvf_coop::net::PARTY_BOX_VARS_FEATURE)).collect() } else { Vec::new() };
    box_vars_peers.sort_unstable();
    let mut party_use_peers: Vec<u8> = if host {
        coop.peers.keys().copied().filter(|&id| id != 0 && link.supports_peer(id, nvf_coop::net::PARTY_USE_FEATURE)).collect()
    } else if on && link.supports_peer(0, nvf_coop::net::PARTY_USE_FEATURE) {
        vec![0]
    } else {
        Vec::new()
    };
    party_use_peers.sort_unstable();
    if tables.on != on || tables.me != me || tables.host != host || tables.names != names || tables.chat != chat || tables.chat_peers != chat_peers {
        tables.whisper_sync = host && chat;
        if !host && (tables.host || tables.me != me) {
            tables.whisper_keys.clear();
        }
        if !chat {
            tables.whisper_keys.clear();
            tables.whisper_pending.clear();
            tables.chat_departures.clear();
        }
        // Chat queued before the roster refresh still addresses the previous occupants.
        if tables.names != names {
            let tables = &mut *tables;
            let previous = &tables.names;
            tables.actions_out.retain(|&(table, g, _)| {
                g != game::CHAT || table == game::EVERYONE || u8::try_from(table).is_ok_and(|id| {
                    previous.get(&id).is_some_and(|old| names.get(&id) == Some(old))
                })
            });
        }
        (tables.on, tables.me, tables.host, tables.names, tables.chat, tables.chat_peers) = (on, me, host, names, chat, chat_peers);
    }
    if tables.listen != listen || tables.listen_peers != listen_peers {
        (tables.listen, tables.listen_peers) = (listen, listen_peers);
    }
    if tables.box_vars_peers != box_vars_peers {
        tables.box_vars_peers = box_vars_peers;
    }
    if tables.party_use_peers != party_use_peers {
        tables.party_use_peers = party_use_peers;
    }
    // Whose talk or box, if one is open for them, nobody will answer (`nvf_play::coop_party`).
    let party_down: Vec<u8> = if host { coop.peers.iter().filter(|(_, p)| p.newest().is_some_and(|s| s.has(nvf_coop::net::flag::DOWN))).map(|(&id, _)| id).collect() } else { Vec::new() };
    if tables.party_down != party_down {
        tables.party_down = party_down;
    }
    // The guests' actors in this world, for the host's party-mode reach checks.
    let actors: std::collections::HashMap<u8, u32> = if host { coop.peers.iter().filter_map(|(&id, p)| Some((id, p.actor?.0))).collect() } else { Default::default() };
    if tables.actors != actors {
        tables.actors = actors;
    }
    let spots: std::collections::HashMap<u8, (u32, [f32; 3])> = if host { coop.peers.iter().filter_map(|(&id, p)| p.newest().map(|s| (id, (super::space_of(s.place), s.feet)))).collect() } else { Default::default() };
    // A player behind a loading screen, or whose link is lost, hears nothing where it was last seen.
    let chat_spots: std::collections::HashMap<u8, (u32, [f32; 3])> = if host && chat {
        spots.iter().filter_map(|(&id, &spot)| {
            let peer = coop.peers.get(&id)?;
            (!peer.stale_chat_position && !peer.lost && !peer.newest()?.loading()).then_some((id, spot))
        }).collect()
    } else {
        Default::default()
    };
    if tables.chat_spots != chat_spots {
        tables.chat_spots = chat_spots;
    }
    if tables.spots != spots {
        tables.spots = spots;
    }
    if host && chat && (tables.whisper_sync || !tables.whisper_pending.is_empty()) {
        sync_whispers(&mut tables, link);
    }
    if !on {
        disconnected(&mut tables);
        return;
    }
    // A game that started again, on every game in the session: here, and from the host to
    // the other guests, ahead of anything the new run sends.
    for &id in &new_runs {
        let run = coop.restarts.entry(id).or_default();
        *run = run.wrapping_add(1);
        tables.actions_in.push((id, game::EVERYONE, game::VIEW, vec![*run]));
    }
    if host {
        for (guest, id, run) in restarts_to_tell(&coop.restarts, &new_runs, &told_again, coop.peers.keys().copied()) {
            if again_item(id, run).is_some_and(|item| !link.send_reliable(Some(guest), item)) && !coop.told_again.contains(&guest) {
                // Its stream is full: told again until it takes it.
                debug!("co-op actions: player {}'s stream refused the word of a restarted game (full)", guest + 1);
                coop.told_again.push(guest);
            }
        }
    }
    // The host's own drinking contest messages, noted for its checks before they go.
    super::drink::note_own(&tables);
    let mut waiting = BTreeMap::new();
    let mut actions = std::mem::take(&mut tables.actions_out).into_iter();
    while !actions.as_slice().is_empty() {
        if let Some(n) = nvf_play::coop_party::terminal_batch_len(actions.as_slice()) {
            let batch = actions.by_ref().take(n);
            if let Some(stream) = queued_stream.filter(|s| Some(*s) == stream) {
                // Behind older requests that wait for room, it waits with them, whole.
                let ahead = waiting.entry(0).or_default();
                if *ahead > 0 {
                    if *ahead + n > nvf_coop::rel::MAX_UNACKED {
                        batch.for_each(drop);
                        warn!("co-op terminal: could not queue the complete choice");
                    } else {
                        batch.for_each(|(table, game, blob)| tables.send(table, game, blob));
                        *ahead += n;
                    }
                    continue;
                }
                let items: Option<Vec<_>> = batch.map(|(table, game, blob)| Action { game, from: ANYONE, table, blob }.encode()).collect();
                if !items.is_some_and(|items| link.send_terminal(stream, items)) {
                    warn!("co-op terminal: could not queue the complete choice");
                }
            } else {
                batch.for_each(drop);
            }
            continue;
        }
        let Some((table, g, blob)) = actions.next() else { break };
        // A choice without its snapshot cannot be attached to a new stream.
        if g == game::PARTY && blob.first() == Some(&action::TERMINAL_CHOICE) {
            continue;
        }
        let pack_paused = (coop.ended || coop.host_lost)
            && g == game::COMPANION
            && matches!(nvf_play::coop_companions::Msg::decode(&blob), Some(nvf_play::coop_companions::Msg::InvMoves { .. }));
        if !host && g == game::COMPANION
            && (pack_paused || tables.reset_companion_pack || !matches!(coop.leaving, super::leave::Leaving::No))
        {
            // Leave unsent moves for the guest to undo before it forgets the old pack.
            tables.actions_out.push((table, g, blob));
            continue;
        }
        // A guest's sender byte is never read: the host stamps it.
        let from = if host { me.unwrap_or(0) } else { ANYONE };
        // The host's own invitations open a duel or trade its checks know of.
        if host && g == game::SOCIAL {
            if let Some(Msg::Invite { nonce, .. }) = Msg::decode(&blob) {
                coop.social_open.invited(nonce, from, table as u8);
            }
        }
        if (g == game::CHAT && !chat) || (g == game::LISTEN && !listen) {
            continue;
        }
        if !host && g == game::PARTY && !tables.mechanism_peers.contains(&0) && matches!(PartyMsg::decode(&blob), Some(PartyMsg::Mechanism { .. })) {
            continue;
        }
        let (blob, extended) = if g == game::CHAT && host {
            let Ok(id) = u8::try_from(table) else { continue };
            let (name, body) = nvf_play::coop_chat::public_body(&blob);
            if name.is_some() && !link.supports_peer(id, nvf_coop::net::WHISPER_FEATURE) {
                (body.to_vec(), false)
            } else {
                let named = name.is_some();
                (blob, named)
            }
        } else if g == game::CHAT && blob.first() == Some(&(nvf_play::coop_chat::Kind::Whisper as u8)) {
            let Some(request) = address_request(&tables, &blob) else { continue };
            (request, true)
        } else {
            (blob, false)
        };
        let action = Action { game: g, from, table, blob };
        // A strike the host returns goes the checked way below: never to a game started again.
        if g == game::PARTY && !(host && nvf_play::coop_party::is_blast(&action.blob)) {
            let to = host.then_some(table as u8);
            send_party(&mut tables, &mut waiting, action, |item| link.send_reliable(to, item));
            continue;
        }
        // Listen to Conversation's messages go to the guests that agreed to it.
        if host && g == game::LISTEN {
            let Some(item) = action.encode() else {
                warn!("co-op actions: an action of game {g} is too long to send");
                continue;
            };
            for &guest in tables.listen_peers.iter().filter(|&&p| p != 0) {
                if !link.send_reliable(Some(guest), item.clone()) {
                    warn!("co-op actions: player {}'s stream refused an action of game {g} (full)", guest + 1);
                }
            }
            continue;
        }
        // Older guests also act on companion replies addressed to somebody else. A returned
        // strike is for the one guest it names. The host sends each negotiated player its
        // own chat copy (`nvf_play::coop_chat`).
        let to = action_target(host, g, table);
        if g == game::CHAT {
            let Some(item) = action.encode() else {
                warn!("co-op actions: an action of game {g} is too long to send");
                continue;
            };
            let id = to.unwrap_or(0);
            let address = tables.whisper_keys.get(&id).map_or(0, |p| p.0);
            if !link.send_chat(id, address, extended, item) {
                warn!("co-op actions: the stream refused an action of game {g} (full or destination changed)");
            }
            continue;
        }
        if host && g == game::PARTY && nvf_play::coop_party::is_blast(&action.blob) {
            let Some(id) = to else { continue };
            let Some(item) = action.encode() else {
                warn!("co-op actions: an action of game {g} is too long to send");
                continue;
            };
            match link.send_to_current_guest(id, item) {
                Some(true) => {}
                // A known token's first pose or ping will settle this. Leave the
                // reply where forget_quest_blast can still retire it on restart.
                None if tables.actions_out.len() < nvf_coop::rel::MAX_UNACKED => {
                    tables.actions_out.push((table, g, action.blob));
                }
                Some(false) | None => warn!("co-op actions: the stream refused an action of game {g} (full)"),
            }
            continue;
        }
        let reply_to = to.filter(|_| pack_reply(g, &action.blob));
        send_action(&mut tables, action, |item| match reply_to {
            Some(id) => link.send_pack_reply(id, item),
            None => link.send_reliable(to, item),
        });
    }
    for (id, item) in inbox {
        let Some(a) = Action::decode(&item) else { continue };
        let feature = feature_of(a.game);
        let sender = if host { id } else { 0 };
        // A later departure on the link thread must not erase an admitted public goodbye.
        let accepted = match feature {
            Some(nvf_coop::net::CHAT_FEATURE) => chat && (!host || tables.chat_peers.contains(&id)),
            Some(f) => link.supports_peer(sender, f),
            None => true,
        };
        if !accepted {
            continue;
        }
        let mut a = if host {
            // Admitted by the guard already; to the other guests, the sender stamped.
            let a = action::relay(id, a);
            // A guest's party-mode request and chat parts are the host's alone to take.
            if let Some(item) = a.encode().filter(|_| relays_to_guests(&a)) {
                for &guest in coop.peers.keys().filter(|&&g| g != id && g != 0 && feature.is_none_or(|f| link.supports_peer(g, f))) {
                    if !link.send_reliable(Some(guest), item.clone()) {
                        warn!("co-op actions: player {}'s stream refused a relayed action (full)", guest + 1);
                    }
                }
            }
            a
        } else {
            a
        };
        if a.game == game::CHAT {
            let extended = link.supports_peer(sender, nvf_coop::net::WHISPER_FEATURE);
            if host {
                let Some(body) = guest_part(&tables, extended, &a.blob) else { continue };
                if body.len() != a.blob.len() {
                    a.blob = body.to_vec();
                }
            } else if a.from != 0 || Some(a.table) != me.map(u32::from) {
                continue;
            } else if a.blob.first() == Some(&ROSTER) {
                if extended {
                    let _ = take_roster(&mut tables, &a.blob);
                }
                continue;
            } else if extended && tables.whisper_keys.is_empty() {
                // An addressed stream cannot identify private deliveries before its first roster.
                if nvf_play::coop_chat::Part::decode(&a.blob).is_some_and(|p| p.kind != nvf_play::coop_chat::Kind::Public) {
                    continue;
                }
            } else if !extended && nvf_play::coop_chat::public_body(&a.blob).0.is_some() {
                continue;
            }
        }
        if !heard.contains(&a.game) {
            heard.push(a.game);
            info!("co-op actions: the first of game {} heard, from player {}", a.game, a.from + 1);
        }
        tables.actions_in.push((a.from, a.table, a.game, a.blob));
    }
    // Only inspect rigs while a press is queued. A guest's area can be loaded
    // for simulation without any model on the host to advance the animation.
    if host {
        find_drawn_mechanisms(&mut tables, |from| mechanism_sender(coop, from), || rigs.iter().map(|r| r.form_id));
    }
}

fn find_drawn_mechanisms<I: Iterator<Item = u32>>(tables: &mut Tables, live: impl Fn(u8) -> bool, rigs: impl Fn() -> I) {
    use nvf_play::coop_party::Msg as PartyMsg;
    let mut wanted = std::collections::HashSet::new();
    let agreed = &tables.mechanism_peers;
    tables.actions_in.retain(|(from, _, game_id, blob)| {
        if *game_id != game::PARTY {
            return true;
        }
        let Some(PartyMsg::Mechanism { reference, .. }) = PartyMsg::decode(blob) else { return true };
        // A stand-in can outlive its last pose. Only a live sender may use a rig.
        if !agreed.contains(from) || !live(*from) {
            return false;
        }
        wanted.insert(reference);
        true
    });
    tables.mechanisms_drawn.clear();
    let Some(&first) = wanted.iter().next() else { return };
    // Keep the common single-target scan a direct comparison per rig.
    if wanted.len() == 1 {
        if rigs().any(|id| id == first) {
            tables.mechanisms_drawn.insert(first);
        }
        return;
    }
    for id in rigs() {
        if wanted.remove(&id) {
            tables.mechanisms_drawn.insert(id);
            if wanted.is_empty() {
                break;
            }
        }
    }
}

fn mechanism_sender(coop: &Coop, from: u8) -> bool {
    from != 0 && coop.peers.get(&from).is_some_and(|p| {
        !p.lost && p.newest().is_some_and(|s| !s.loading() && !s.has(nvf_coop::net::flag::DOWN))
    })
}

/// A failed wheel command with zero info looks like a pack error.
pub(super) fn pack_reply(kind: u8, blob: &[u8]) -> bool {
    use nvf_play::coop_companions::{Answer, Msg as C};
    kind == game::COMPANION && matches!(C::decode(blob), Some(
        C::InvRefused { .. } | C::InvList { .. } | C::Answer { info: 0, answer: Answer::Refused(_), .. }
    ))
}

fn send_action(tables: &mut Tables, action: Action, send: impl FnOnce(Vec<u8>) -> bool) {
    use nvf_play::coop_companions::Msg as Companion;
    let g = action.game;
    let Some(item) = action.encode() else {
        warn!("co-op actions: an action of game {g} is too long to send");
        return;
    };
    if send(item) {
        return;
    }
    // A guest has just one stream. False means nothing was numbered.
    // A host broadcast can already have reached some of its recipients.
    if !tables.host && g == game::COMPANION && matches!(Companion::decode(&action.blob), Some(Companion::InvMoves { .. })) {
        tables.actions_out.push((action.table, g, action.blob));
    } else {
        warn!("co-op actions: the stream refused an action of game {g} (full)");
    }
}

fn action_target(host: bool, game: u8, table: u32) -> Option<u8> {
    if host && matches!(game, game::PARTY | game::CHAT | game::COMPANION) {
        u8::try_from(table).ok()
    } else {
        None
    }
}

/// Whether the host passes a guest's action on to the other guests: not a party-mode request or
/// a chat part (the host's alone), nor a guest's heard-stations list (only the host reads it).
fn relays_to_guests(a: &Action) -> bool {
    a.game != game::PARTY && a.game != game::CHAT && !(a.game == game::AUDIO && nvf_play::coop_audio::is_heard(&a.blob))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest_with_queued_pack_page() -> (App, Vec<u8>) {
        use nvf_coop::net::{Link, Session};
        use nvf_coop::seam::{SharedSecret, Transport};
        use nvf_play::coop_companions::Msg as Companion;
        use std::net::{Ipv4Addr, SocketAddr};
        use std::sync::mpsc::{channel, Receiver, Sender};

        // A guest needs a Welcome to reach the send loop. Carry it in memory.
        struct End(SocketAddr, Sender<(Vec<u8>, SocketAddr)>, Receiver<(Vec<u8>, SocketAddr)>);
        impl Transport for End {
            fn send_to(&self, bytes: &[u8], _: SocketAddr) -> std::io::Result<usize> {
                let _ = self.1.send((bytes.to_vec(), self.0));
                Ok(bytes.len())
            }
            fn recv_from(&mut self, buf: &mut [u8]) -> std::io::Result<Option<(usize, SocketAddr)>> {
                let Ok((bytes, from)) = self.2.try_recv() else { return Ok(None) };
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok(Some((bytes.len(), from)))
            }
            fn local_addr(&self) -> std::io::Result<SocketAddr> { Ok(self.0) }
        }
        let (to_host, at_host) = channel();
        let (to_guest, at_guest) = channel();
        let addr = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let secret = || Box::new(SharedSecret::new(7).unwrap());
        let mut host = Session::host_on(Box::new(End(addr(1), to_guest, at_host)), secret());
        let mut guest = Session::join_on(Box::new(End(addr(2), to_host, at_guest)), secret(), &[addr(1)], 0, "", 9);
        let now = Instant::now();
        guest.tick(now);
        host.tick(now);
        guest.tick(now);
        assert_eq!(guest.id(), Some(1));

        let mut coop = Coop::new(String::new());
        coop.link = Some(Link::new(guest).unwrap());
        let mut app = App::new();
        app.insert_resource(coop).init_resource::<Tables>().add_systems(Update, pump);
        let page = Companion::InvMoves { id: 1, actor: 1, moves: vec![(2, 1, true)] }.encode();
        app.world_mut().resource_mut::<Tables>().actions_out.push((0, game::COMPANION, page.clone()));
        (app, page)
    }

    #[test]
    fn the_last_page_stays_local_while_the_host_is_lost_or_gone() {
        let (mut app, page) = guest_with_queued_pack_page();
        // A guest still has its id before the leave save starts.
        for ended in [false, true] {
            let mut coop = app.world_mut().resource_mut::<Coop>();
            coop.ended = ended;
            coop.host_lost = !ended;
            app.update();
            assert_eq!(app.world().resource::<Tables>().actions_out, [(0, game::COMPANION, page.clone())]);
        }
    }

    #[test]
    fn pump_holds_a_leaving_guests_page_even_with_room_on_the_live_link() {
        let (mut app, page) = guest_with_queued_pack_page();
        app.world_mut().resource_mut::<Coop>().leaving = crate::coop::leave::Leaving::Exit { since: 0.0, asked: false };
        app.update();
        let tables = app.world().resource::<Tables>();
        assert!(tables.on && !tables.host && !tables.reset_companion_pack);
        assert_eq!(tables.actions_out, [(0, game::COMPANION, page)]);
        app.world_mut().resource_mut::<Coop>().leaving = crate::coop::leave::Leaving::No;
        app.update();
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn a_full_guest_stream_keeps_the_page_until_one_send_succeeds_or_the_guest_leaves() {
        use nvf_coop::rel::{Reliable, MAX_UNACKED};
        use nvf_play::coop_companions::Msg as Companion;
        let mut stream = Reliable::new();
        for _ in 0..MAX_UNACKED {
            assert!(stream.push(vec![1]));
        }
        let mut tables = Tables::default();
        let blob = Companion::InvMoves { id: 1, actor: 1, moves: vec![(2, 1, true), (3, 2, false)] }.encode();
        let page = Action { game: game::COMPANION, from: ANYONE, table: 0, blob: blob.clone() };
        send_action(&mut tables, page.clone(), |item| stream.push(item));
        assert_eq!(tables.actions_out, [(0, game::COMPANION, blob.clone())]);
        let (table, kind, queued) = tables.actions_out.pop().unwrap();
        stream.acked(MAX_UNACKED as u32);
        send_action(&mut tables, Action { table, game: kind, from: ANYONE, blob: queued }, |item| stream.push(item));
        assert_eq!(stream.pending(), 1);
        assert!(tables.actions_out.is_empty());

        send_action(&mut tables, page, |_| false);
        disconnected(&mut tables);
        assert_eq!(tables.actions_out, [(0, game::COMPANION, blob)]);
        assert!(tables.reset_companion_pack);
    }

    #[test]
    fn leaving_keeps_only_unsent_pack_moves_for_rollback() {
        use nvf_play::coop_companions::Msg as Companion;
        let moves = Companion::InvMoves { id: 1, actor: 1, moves: vec![(2, 1, true)] }.encode();
        let mut tables = Tables::default();
        tables.actions_out.push((0, game::COMPANION, moves.clone()));
        tables.actions_out.push((0, game::COMPANION, Companion::InvOpen { id: 1, actor: 1 }.encode()));
        tables.actions_out.push((0, game::SOCIAL, vec![]));
        disconnected(&mut tables);
        assert!(tables.reset_companion_pack);
        assert_eq!(tables.actions_out, [(0, game::COMPANION, moves)]);
    }

    #[test]
    fn only_pack_answers_and_indistinguishable_errors_need_reply_space() {
        use nvf_play::coop_companions::{Answer, Msg as C, Why};
        let reply = |msg: C| pack_reply(game::COMPANION, &msg.encode());
        assert!(reply(C::InvRefused { id: 1, actor: 7, moves: vec![(8, 1, false)] }));
        assert!(reply(C::InvList { id: 1, refused: vec![], actor: 7, open: false, items: vec![] }));
        assert!(reply(C::Answer { actor: 7, info: 0, answer: Answer::Refused(Why::NotYours) }));
        assert!(!reply(C::Answer { actor: 7, info: 0, answer: Answer::Done }));
        assert!(!reply(C::Party { led: vec![], perks: vec![] }));
        let page = C::InvMoves { id: 1, actor: 7, moves: vec![(8, 1, false)] }.encode();
        let item = Action { game: game::COMPANION, from: ANYONE, table: 0, blob: page }.encode().unwrap();
        assert!(nvf_coop::action::is_pack_page(&item));
    }

    #[test]
    fn a_companion_reply_goes_to_one_guest_but_the_roster_goes_to_everyone() {
        assert_eq!(action_target(true, game::COMPANION, 2), Some(2));
        assert_eq!(action_target(true, game::COMPANION, game::EVERYONE), None);
        assert_eq!(action_target(false, game::COMPANION, 0), None);
    }

    #[test]
    fn repeated_restarts_retire_newly_queued_actions_but_need_one_reset_per_slot() {
        let mut tables = Tables::default();
        retire_party_actions(&mut tables, &[2, 1]);
        tables.actions_in.push((2, 0, game::PARTY, vec![]));
        tables.actions_in.push((1, 0, game::PARTY, vec![]));
        tables.actions_out.push((2, game::PARTY, vec![]));
        tables.actions_out.push((2, game::CHAT, vec![]));
        retire_party_actions(&mut tables, &[2, 2]);
        assert_eq!(tables.started_over, [2, 1]);
        assert_eq!(tables.actions_in, [(1, 0, game::PARTY, Vec::<u8>::new())]);
        assert_eq!(tables.actions_out, [(2, game::CHAT, Vec::<u8>::new())]);
    }

    #[test]
    fn a_batch_of_presses_checks_each_rig_at_most_once() {
        use nvf_play::coop_party::Msg as PartyMsg;
        let mut tables = Tables::default();
        tables.mechanism_peers.extend([1, 2]);
        let press = |from: u8, reference| (from, 0u32, game::PARTY, PartyMsg::Mechanism { seq: 1, reference }.encode());
        let other = (2u8, 0u32, game::CHAT, Vec::<u8>::new());
        tables.actions_in.extend([press(1, 7), press(1, 7), press(1, 9), press(2, 8), press(3, 8), other.clone()]);
        let seen = std::cell::Cell::new(0);
        let rigs = || [7, 8].into_iter().inspect(|_| seen.set(seen.get() + 1));
        find_drawn_mechanisms(&mut tables, |id| id == 1 || id == 3, rigs);
        assert_eq!(seen.get(), 2);
        assert_eq!(tables.actions_in, [press(1, 7), press(1, 7), press(1, 9), other]);
        assert_eq!(tables.mechanisms_drawn, std::collections::HashSet::from([7]));

        tables.actions_in = vec![press(1, 7), press(1, 7)];
        seen.set(0);
        find_drawn_mechanisms(&mut tables, |_| true, rigs);
        assert_eq!(seen.get(), 1);
        tables.actions_in.clear();
        find_drawn_mechanisms(&mut tables, |_| true, rigs);
        assert_eq!(seen.get(), 1);
        assert!(tables.mechanisms_drawn.is_empty());
    }

    #[test]
    fn the_host_keeps_a_guests_heard_list_from_the_other_guests() {
        let act = |blob: Vec<u8>| Action { game: game::AUDIO, from: 1, table: 0, blob };
        // Message::Heard: tag 2, a count, then the references (little endian).
        let heard = vec![2, 2, 0, 0x10, 0, 0, 0, 0x20, 0, 0, 0];
        assert!(!relays_to_guests(&act(heard)), "the Heard list stays with the host");
        // Message::PipBoy: tag 3, the station.
        let pipboy = vec![3, 7, 0, 0, 0];
        assert!(relays_to_guests(&act(pipboy)), "a Pip-Boy station goes to the others");
        assert!(!relays_to_guests(&Action { game: game::PARTY, from: 1, table: 0, blob: vec![1] }));
        assert!(!relays_to_guests(&Action { game: game::CHAT, from: 1, table: 0, blob: vec![1] }));
    }

    /// Plain units: no condition, no mods.
    const P: Units = Units { at: None, mods: 0 };
    use nvf_coop::net::{EmoteState, Place, PlayerState};
    use nvf_play::coop_social::wire::Kind;

    fn check(acts: &Actions, from: u8, g: u8, table: u32, blob: Vec<u8>, now: Instant) -> Verdict {
        let item = Action { game: g, from: ANYONE, table, blob }.encode().unwrap();
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: None, forms: None }, &Subject::Item(&item))
    }

    #[test]
    fn the_host_takes_a_guests_skip_press_only_for_itself() {
        use nvf_play::coop_skip::{Msg as SkipMsg, SkipRule};
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let press = SkipMsg::Press { scene: 3 }.encode();
        assert_eq!(check(&acts, 1, game::SKIP, 0, press.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SKIP, game::EVERYONE, press, now), Verdict::Drop(Reason::Rule("skip: a press is for the host")));
        let offer = SkipMsg::Offer { scene: 3, rule: SkipRule::Anyone, film: false, votes: 0, needed: 1 }.encode();
        assert_eq!(check(&acts, 2, game::SKIP, game::EVERYONE, offer, now), Verdict::Drop(Reason::Rule("skip: only the host offers")));
        assert_eq!(check(&acts, 2, game::SKIP, 0, SkipMsg::Skip { scene: 3, film: true }.encode(), now), Verdict::Drop(Reason::Rule("skip: only the host offers")));
        assert_eq!(check(&acts, 2, game::SKIP, 0, vec![2, 1], now), Verdict::Drop(Reason::Rule("skip: unreadable")));
    }

    #[test]
    fn a_session_that_ended_is_over_for_the_tables_while_the_link_is_still_there() {
        use nvf_minigames::coop_tables::matches::joined_end;
        use nvf_minigames::stake::End;
        struct Silent;
        impl nvf_coop::seam::Transport for Silent {
            fn send_to(&self, bytes: &[u8], _: std::net::SocketAddr) -> std::io::Result<usize> { Ok(bytes.len()) }
            fn recv_from(&mut self, _: &mut [u8]) -> std::io::Result<Option<(usize, std::net::SocketAddr)>> { Ok(None) }
            fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> { Ok("127.0.0.1:0".parse().unwrap()) }
        }
        let secret = Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        let session = nvf_coop::net::Session::join_on(Box::new(Silent), secret, &["127.0.0.1:7777".parse().unwrap()], 0, "A", 9);
        let mut app = App::new();
        app.insert_resource(Coop::new("A".into()));
        app.init_resource::<Tables>();
        let mut tables = app.world_mut().resource_mut::<Tables>();
        tables.on = true;
        tables.me = Some(1);
        tables.around = vec![0];
        app.add_systems(Update, pump);
        app.world_mut().resource_mut::<Coop>().link = Some(nvf_coop::net::Link::new(session).unwrap());
        app.update();
        let end = |app: &App| joined_end(app.world().resource::<Tables>(), 0, 7, false);
        assert_eq!(end(&app), None, "the link is only not answered now");
        // The host said goodbye: the guest's autosave comes next, with the link still there.
        app.world_mut().resource_mut::<Coop>().ended = true;
        app.update();
        assert_eq!(end(&app), Some(End::Back), "every stake goes back at once");
        app.world_mut().resource_mut::<Coop>().ended = false;
        app.world_mut().resource_mut::<Coop>().leaving = super::super::leave::Leaving::Ended { since: 0.0, asked: false };
        app.update();
        assert_eq!(end(&app), Some(End::Back), "and while it saves");
        // No link at all: left, closed or dropped.
        app.world_mut().resource_mut::<Coop>().leaving = super::super::leave::Leaving::No;
        app.world_mut().resource_mut::<Coop>().link = None;
        app.update();
        assert!(app.world().resource::<Tables>().over && !app.world().resource::<Tables>().on);
    }

    #[test]
    fn the_hosts_word_of_a_restarted_game_reads_back() {
        let a = Action::decode(&again_item(2, 3).expect("an item")).expect("reads");
        assert_eq!((a.game, a.from, a.table, a.blob), (game::VIEW, 2, game::EVERYONE, vec![3]));
    }

    #[test]
    fn a_guest_whose_stream_started_again_is_told_every_restart_again() {
        let restarts = [(1, 1), (3, 2)].into();
        let guests = || [0, 1, 2, 3].into_iter();
        assert_eq!(restarts_to_tell(&restarts, &[1], &[], guests()), [(2, 1, 1), (3, 1, 1)], "a new one goes to the others");
        // Player 3's link reset as that went out: it hears it again, not of itself.
        assert_eq!(restarts_to_tell(&restarts, &[], &[3], guests()), [(3, 1, 1)]);
        assert_eq!(restarts_to_tell(&restarts, &[], &[2], guests()), [(2, 1, 1), (2, 3, 2)]);
        assert!(restarts_to_tell(&restarts, &[], &[], guests()).is_empty());
        assert!(restarts_to_tell(&restarts, &[], &[4], guests()).is_empty(), "gone meanwhile");
    }

    #[test]
    fn each_restart_reaches_the_tables_with_its_own_number() {
        struct Silent;
        impl nvf_coop::seam::Transport for Silent {
            fn send_to(&self, bytes: &[u8], _: std::net::SocketAddr) -> std::io::Result<usize> { Ok(bytes.len()) }
            fn recv_from(&mut self, _: &mut [u8]) -> std::io::Result<Option<(usize, std::net::SocketAddr)>> { Ok(None) }
            fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> { Ok("127.0.0.1:0".parse().unwrap()) }
        }
        let session = nvf_coop::net::Session::host_on(Box::new(Silent), Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap()));
        let mut app = App::new();
        app.insert_resource(Coop::new("A".into())).init_resource::<Tables>().add_systems(Update, pump);
        app.world_mut().resource_mut::<Coop>().link = Some(nvf_coop::net::Link::new(session).unwrap());
        for run in 1..=2 {
            app.world_mut().resource_mut::<Coop>().new_runs.push(1);
            app.update();
            let said = std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_in);
            assert_eq!(said, vec![(1, game::EVERYONE, game::VIEW, vec![run])]);
        }
    }

    const NO_SUCH: Verdict = Verdict::Drop(Reason::Rule("social: no such duel or trade"));

    #[test]
    fn the_host_takes_a_guests_social_messages_only_for_another_player() {
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let invite = |nonce| Msg::Invite { kind: Kind::Duel, nonce }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 1, invite(1 << 12 | 1), now), Verdict::Drop(Reason::Rule("social: for no other player")), "to itself");
        assert_eq!(check(&acts, 1, game::SOCIAL, 9, invite(1 << 12 | 1), now), Verdict::Drop(Reason::Rule("social: for no other player")), "no such player");
        assert_eq!(check(&acts, 1, game::SOCIAL, 0, vec![99, 0, 0], now), Verdict::Drop(Reason::Rule("social: unreadable")));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(2 << 12 | 1), now), Verdict::Drop(Reason::Rule("social: an invitation under another's nonce")));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(1 << 12 | 1), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SOCIAL, 3, invite(1 << 12 | 2), now), Verdict::Drop(Reason::Rate), "one invitation a second");
        assert_eq!(check(&acts, 1, game::SOCIAL, 3, invite(1 << 12 | 2), now + Duration::from_secs(1)), Verdict::Accept);
    }

    #[test]
    fn a_duel_or_trade_is_spoken_for_only_by_its_two_players() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 2 << 12 | 7;
        let answer = Msg::Answer { nonce, yes: true }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, answer.clone(), now), NO_SUCH, "before any invitation");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, Msg::Invite { kind: Kind::Trade, nonce }.encode(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, answer.clone(), now), Verdict::Accept, "the invited answers");
        assert_eq!(check(&acts, 3, game::SOCIAL, 2, answer, now), NO_SUCH, "a third player cannot");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, Msg::TradeRequest { nonce, item: 0xF, units: Units::default(), count: 1 }.encode(), now), Verdict::Accept);
        assert_eq!(check(&acts, 3, game::SOCIAL, 1, Msg::Quit { nonce }.encode(), now), NO_SUCH);
        // The host's own invitation (`pump` records it).
        open.invited(5, 0, 3);
        assert_eq!(check(&acts, 3, game::SOCIAL, 0, Msg::Answer { nonce: 5, yes: false }.encode(), now), Verdict::Accept);
        // Bounded per inviter: one player's many invitations forget its own oldest, never
        // another pair's session.
        for n in 0..200u16 {
            open.invited(100 + n, 4, 5);
        }
        assert_eq!(check(&acts, 3, game::SOCIAL, 0, Msg::Quit { nonce: 5 }.encode(), now), Verdict::Accept, "the host's invitation to player 3 is still open");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, answer_to(nonce), now), Verdict::Accept, "so is the pair's trade");
        assert_eq!(check(&acts, 5, game::SOCIAL, 4, Msg::Quit { nonce: 100 }.encode(), now), NO_SUCH, "the spammer's oldest are gone");
        assert_eq!(check(&acts, 5, game::SOCIAL, 4, Msg::Quit { nonce: 299 }.encode(), now), Verdict::Accept, "its newest stay");
        assert_eq!(open.lock().sessions.iter().filter(|e| e.1 == 4).count(), OPEN_PER_INVITER);
    }

    #[test]
    fn a_trade_buy_passes_the_host_once() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        let n = std::cell::Cell::new(0u64);
        let ok = |from: u8, to: u32, m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, from, game::SOCIAL, to, m.encode(), now + Duration::from_secs(n.get()))
        };
        let buy = |deal| Msg::TradeBuy { nonce, deal, item: 0x100, units: Units::default(), count: 2, each: 10 };
        let replay = Verdict::Drop(Reason::Rule("social: a trade deal that was heard before"));
        assert_eq!(ok(1, 2, buy(7)), Verdict::Accept);
        assert_eq!(ok(1, 2, buy(7)), replay, "the same buy again is not passed on");
        assert_eq!(ok(1, 2, buy(7)), replay, "nor a third time");
        assert_eq!(ok(1, 2, buy(8)), Verdict::Accept, "the next deal is its own");
        assert_eq!(ok(1, 2, buy(0)), replay, "no deal number: no buy");
        // Another buyer's deal 7 of another session is another deal.
        open.invited(2 << 12 | 1, 2, 1);
        assert_eq!(ok(2, 1, Msg::TradeBuy { nonce: 2 << 12 | 1, deal: 7, item: 0x100, units: Units::default(), count: 2, each: 10 }), Verdict::Accept);
    }

    #[test]
    fn a_guest_that_comes_back_buys_again_under_its_restarted_nonces_and_deals() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        let n = std::cell::Cell::new(0u64);
        let ok = |m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, 1, game::SOCIAL, 2, m.encode(), now + Duration::from_secs(n.get()))
        };
        let buy = |deal| Msg::TradeBuy { nonce, deal, item: 0x100, units: Units::default(), count: 2, each: 10 };
        let replay = Verdict::Drop(Reason::Rule("social: a trade deal that was heard before"));
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), Verdict::Accept);
        // The same session invited again (a repeated invitation): its deals stay.
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), replay, "a repeated invitation does not forget the deal");
        // The guest left co-op and came back: the host's leave handling forgets it (the
        // same call `Event::Left` and `Event::Joined` make), and its counters start again
        // at the same nonce and deal 1.
        crate::coop::forget_player(&open, 1);
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), Verdict::Accept, "the first buy of the new session passes");
        assert_eq!(ok(buy(1)), replay, "and still only once");
        // A guest whose game crashed and came back within the grace keeps its slot: the
        // host sees a Hello with a new token (`Event::Restarted`), which also forgets it.
        let hello = nvf_coop::net::Event::Restarted { id: 1 };
        let id = crate::coop::guest_started_over(&hello, true).expect("a restarted game starts the guest over");
        // A known token's Hello (the host was silent a while) does not: the session goes on.
        assert_eq!(crate::coop::guest_started_over(&nvf_coop::net::Event::RelReset { id: 1 }, true), None);
        crate::coop::forget_player(&open, id);
        open.invited(nonce, 1, 2);
        assert_eq!(ok(buy(1)), Verdict::Accept, "the restarted guest's first buy passes");
        assert_eq!(crate::coop::guest_started_over(&hello, false), None, "a guest's own game forgets nothing");
        assert_eq!(crate::coop::guest_started_over(&nvf_coop::net::Event::Restarted { id: 0 }, true), None, "the host's stream is not a guest");
    }

    #[test]
    fn the_hosts_deal_memory_forgets_the_oldest_first() {
        let open = Open::default();
        for deal in 1..=(DEALS_KEPT as u32 + 10) {
            assert!(open.deal_once(1 << 12 | 1, 1, deal));
        }
        assert_eq!(open.lock().deals.len(), DEALS_KEPT);
        assert!(open.deal_once(1 << 12 | 1, 1, 1), "the oldest was forgotten");
        assert!(!open.deal_once(1 << 12 | 1, 1, DEALS_KEPT as u32 + 10), "the newest is remembered");
    }

    #[test]
    fn a_trades_units_and_what_a_sale_hands_over_are_bounded() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        let n = std::cell::Cell::new(0u64);
        let ok = |m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, 1, game::SOCIAL, 2, m.encode(), now + Duration::from_secs(n.get()))
        };
        let refused = Verdict::Drop(Reason::Bounds);
        let worn = Units { at: Some(0.37), mods: 1 };
        // A damaged weapon with a mod it has: listed, asked for, priced, bought.
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x101, worn, 1), (0x101, Units { at: Some(1.0), mods: 0 }, 2)] }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x101, units: worn, count: 1 }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeBuy { nonce, deal: 1, item: 0x101, units: worn, count: 1, each: 40 }), Verdict::Accept);
        // A condition past full or below none, a mod slot that does not exist, a mod the
        // weapon does not have: refused, in a line, an ask, a price and a buy.
        for (i, bad) in [Units { at: Some(1.5), mods: 0 }, Units { at: Some(-0.2), mods: 0 }, Units { at: None, mods: 4 }].into_iter().enumerate() {
            assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x101, bad, 1)] }), refused, "{bad:?}");
            assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x101, units: bad, count: 1 }), refused, "{bad:?}");
            assert_eq!(ok(Msg::TradePrice { nonce, item: 0x101, units: bad, each: 5 }), refused, "{bad:?}");
            assert_eq!(ok(Msg::TradeBuy { nonce, deal: 2 + i as u32, item: 0x101, units: bad, count: 1, each: 5 }), refused, "{bad:?}");
        }
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x100, units: Units { at: None, mods: 1 }, count: 1 }), refused, "an item with no mod slot");
        // What a sale hands over: groups that add up to the count, each in bounds and
        // fitting the item.
        let sold = |count: u16, groups: Vec<(Data, u16)>| Msg::TradeSold { nonce, deal: 1, item: 0x101, units: worn, count, each: 40, groups };
        let data = Data { condition: Some(0.37), mods: 1, magazine: Some(6), owner: Some(0x14) };
        assert_eq!(ok(sold(3, vec![(data, 1), (Data { magazine: Some(0), ..data }, 2)])), Verdict::Accept);
        assert_eq!(ok(sold(3, vec![(data, 1), (data, 1)])), refused, "fewer than bought");
        assert_eq!(ok(sold(1, vec![(data, 1), (data, 1)])), refused, "more than bought");
        assert_eq!(ok(sold(1, vec![(Data { condition: Some(2.0), ..data }, 1)])), refused, "a condition past full");
        assert_eq!(ok(sold(1, vec![(Data { mods: 4, ..data }, 1)])), refused, "a mod the weapon does not have");
        assert_eq!(ok(sold(1, vec![(Data { magazine: Some(Data::MAGAZINE_MAX + 1), ..data }, 1)])), refused, "a magazine past any clip");
        assert_eq!(ok(sold(1, vec![(Data { owner: Some(0xBAD), ..data }, 1)])), refused, "an owner the host does not know");
        assert_eq!(ok(sold(1, vec![])), refused, "no units at all");
    }

    fn answer_to(nonce: u16) -> Vec<u8> {
        Msg::Answer { nonce, yes: true }.encode()
    }

    /// The items 0x100 to 0x1FF are a player's; the placed actors 0x10C1DB and 0x10C1DC.
    struct Forms;

    impl nvf_coop::guard::FormCheck for Forms {
        fn carriable(&self, _: u32) -> bool {
            false
        }
        fn wearable(&self, _: u32) -> bool {
            false
        }
        fn furniture(&self, _: u32) -> bool {
            false
        }
        fn item(&self, form: u32) -> bool {
            (0x100..0x200).contains(&form) || form == 0xF
        }
        /// Item 0x101 has its first two mod slots; no other has any.
        fn item_data(&self, form: u32, data: &ItemData) -> bool {
            data.mods & !(if form == 0x101 { 0b011 } else { 0 }) == 0 && data.owner.is_none_or(|o| o != 0xBAD)
        }
        fn caravan_card(&self, form: u32) -> bool {
            (0x300..0x400).contains(&form)
        }
        fn actor(&self, reference: u32) -> bool {
            matches!(reference, 0x0010_C1DB | 0x0010_C1DC)
        }
    }

    fn check_forms(acts: &Actions, from: u8, g: u8, table: u32, blob: Vec<u8>, now: Instant) -> Verdict {
        let item = Action { game: g, from: ANYONE, table, blob }.encode().unwrap();
        let last = nvf_coop::guard::LastState { place: Place::Exterior(0xDA726), feet: [0.0; 3], weapon: 0, weapon_before: None, at: now };
        acts.check(&Ctx { from_id: Some(from), kind: Actions::kind(), now, last: Some(last), forms: Some(&Forms) }, &Subject::Item(&item))
    }

    #[test]
    fn a_trades_items_prices_and_totals_are_bounded() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        // Each a second on from the last: this is the bounds' test, not the rate's.
        let n = std::cell::Cell::new(0u64);
        let ok = |m: Msg| {
            n.set(n.get() + 1);
            check_forms(&acts, 1, game::SOCIAL, 2, m.encode(), now + Duration::from_secs(n.get()))
        };
        let refused = Verdict::Drop(Reason::Bounds);
        // Stock: items a player can hold, each at least one.
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x100, P, 3), (0xF, P, 40)] }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x100, P, 0)] }), refused, "none of it");
        assert_eq!(ok(Msg::TradeStock { nonce, page: 0, pages: 1, items: vec![(0x100, P, 1), (0x9999, P, 1)] }), refused, "not an item");
        // A request.
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x100, units: P, count: 1 }), Verdict::Accept);
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x100, units: P, count: 0 }), Verdict::Accept, "a request withdrawn");
        assert_eq!(ok(Msg::TradeRequest { nonce, item: 0x9999, units: P, count: 1 }), refused);
        // A price: 0 declines, over PRICE_MAX is refused.
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x100, units: P, each: 0 }), Verdict::Accept);
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x100, units: P, each: PRICE_MAX }), Verdict::Accept);
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x100, units: P, each: PRICE_MAX + 1 }), refused);
        assert_eq!(ok(Msg::TradePrice { nonce, item: 0x9999, units: P, each: 5 }), refused);
        // A buy, a sale and a refusal: count, price, total and item.
        // (each buy under a deal of its own: a deal passes once)
        let deals = std::cell::Cell::new(100u32);
        let deal = || {
            deals.set(deals.get() + 1);
            deals.get()
        };
        for make in [
            (|nonce, item, count, each, deal| Msg::TradeBuy { nonce, deal, item, units: P, count, each }) as fn(u16, u32, u16, u32, u32) -> Msg,
            |nonce, item, count, each, deal| Msg::TradeSold { nonce, deal, item, units: P, count, each, groups: vec![(Data::default(), count)] },
            |nonce, item, count, each, deal| Msg::TradeRefused { nonce, deal, item, units: P, count, each },
        ] {
            assert_eq!(ok(make(nonce, 0x100, 3, 40, deal())), Verdict::Accept);
            assert_eq!(ok(make(nonce, 0x100, 0, 40, deal())), refused, "no count");
            assert_eq!(ok(make(nonce, 0x100, 3, 0, deal())), refused, "no price");
            assert_eq!(ok(make(nonce, 0x100, 3, PRICE_MAX + 1, deal())), refused, "over the price cap");
            assert_eq!(ok(make(nonce, 0x100, u16::MAX, PRICE_MAX, deal())), refused, "a total past i32::MAX");
            assert_eq!(ok(make(nonce, 0x100, 21_475, PRICE_MAX, deal())), Verdict::Accept, "just under it");
            assert_eq!(ok(make(nonce, 0x100, 21_476, PRICE_MAX, deal())), refused, "just over it");
            assert_eq!(ok(make(nonce, 0x9999, 3, 40, deal())), refused, "not an item");
        }
    }

    #[test]
    fn the_host_has_a_rule_for_a_guests_audio_messages() {
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let no = Verdict::Drop(Reason::Rule("audio: not a guest's station message"));
        // The game byte is registered (an unregistered one is dropped as of no known game), and
        // the rule refuses a blob that is not one of a guest's own messages.
        assert_eq!(check(&acts, 1, game::AUDIO, 0, vec![0xEE; 3], now), no);
        assert_eq!(check(&acts, 1, game::AUDIO, 5, vec![], now), no, "only table 0");
    }

    #[test]
    fn a_talk_names_a_placed_actor() {
        let acts = host_rules(Open::default());
        let now = Instant::now();
        // Each a few seconds on from the last: this is the rule's test, not the rate's.
        let n = std::cell::Cell::new(0u64);
        let talk = |actor: u32| {
            n.set(n.get() + 1);
            check_forms(&acts, 2, game::TALK, 0, actor.to_le_bytes().to_vec(), now + Duration::from_secs(5 * n.get()))
        };
        assert_eq!(talk(0x0010_C1DB), Verdict::Accept, "a placed actor");
        // A companion or a scheduled NPC is far from its place in the plugins: its live place
        // is not the table's, so the guest is not refused for it.
        assert_eq!(talk(0x0010_C1DC), Verdict::Accept, "an actor far from where the guest stood");
        assert_eq!(talk(0), Verdict::Accept, "the talk is over");
        assert_eq!(talk(0xDEAD_BEEF), Verdict::Drop(Reason::Rule("talk: not a placed actor")), "a reference the host does not know");
        // Made at run time: not in the plugins, refused, and not counted as the guest's fault.
        assert_eq!(talk(0xFF00_0123), Verdict::Drop(Reason::Unknown), "a spawned actor");
    }

    #[test]
    fn a_companion_request_names_a_placed_actor_for_the_host() {
        use nvf_play::coop_companions::{Answer, Msg as C};
        let acts = host_rules(Open::default());
        let now = Instant::now();
        // Each a few seconds on from the last: this is the rule's test, not the rate's.
        let n = std::cell::Cell::new(0u64);
        let ask = |table: u32, m: C| {
            n.set(n.get() + 1);
            check_forms(
                &acts,
                1,
                game::COMPANION,
                table,
                m.encode(),
                now + Duration::from_secs(5 * n.get()),
            )
        };
        let (boone, hire) = (0x0010_C1DB, 0x0015_F30D);
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: boone,
                    info: hire
                }
            ),
            Verdict::Accept,
            "a placed companion's line"
        );
        assert_eq!(
            ask(
                0,
                C::Wheel {
                    actor: boone,
                    command: 2
                }
            ),
            Verdict::Accept,
            "a wheel command"
        );
        assert_eq!(
            ask(
                0,
                C::Stimpak {
                    actor: boone,
                    item: 0x150
                }
            ),
            Verdict::Accept,
            "a stimpak on a placed companion"
        );
        assert_eq!(
            ask(0, C::InvOpen { id: 1, actor: boone }),
            Verdict::Accept,
            "open the companion's inventory"
        );
        assert_eq!(
            ask(
                0,
                C::InvMoves {
                    id: 1,
                    actor: boone,
                    moves: vec![(0x150, 2, true), (0x151, 1, false)]
                }
            ),
            Verdict::Accept,
            "a take and a give"
        );
        for moves in [
            vec![],
            vec![(0x150, 0, true)],
            vec![(0, 1, false)],
        ] {
            assert_eq!(
                ask(
                    0,
                    C::InvMoves {
                        id: 1,
                        actor: boone,
                        moves
                    }
                ),
                Verdict::Drop(Reason::Bounds),
                "no moves, none of an item, no item"
            );
        }
        // Too many moves never reaches the rule: the encoder cuts a list short, so the
        // oversized request is raw bytes, and it does not parse.
        let mut raw = vec![9];
        raw.extend(boone.to_le_bytes());
        raw.push((fnv_game::coop_companions::MOVES_MAX + 1) as u8);
        raw.extend(vec![0u8; (fnv_game::coop_companions::MOVES_MAX + 1) * 7]);
        raw.extend([0; 4]); // request number
        assert_eq!(
            check_forms(&acts, 1, game::COMPANION, 0, raw, now + Duration::from_secs(900)),
            Verdict::Drop(Reason::Rule("companions: unreadable")),
            "too many moves"
        );
        assert_eq!(
            ask(
                0,
                C::Spent {
                    actor: boone,
                    item: 0x150,
                    ok: true
                }
            ),
            Verdict::Accept,
            "the guest's game says it spent the item"
        );
        for m in [
            C::Spend {
                actor: boone,
                item: 0x150,
            },
            C::InvList {
                id: 1,
                refused: vec![],
                actor: boone,
                open: true,
                items: vec![],
            },
            C::InvRefused {
                id: 1,
                actor: boone,
                moves: vec![],
            },
        ] {
            assert_eq!(
                ask(0, m),
                Verdict::Drop(Reason::Rule("companions: only the host tells the party")),
                "the host's to tell"
            );
        }
        assert_eq!(
            ask(
                0,
                C::Stats {
                    stats: vec![(5, 7.0)],
                    perks: vec![]
                }
            ),
            Verdict::Accept,
            "what the guest is"
        );
        assert_eq!(
            ask(
                0,
                C::Stimpak {
                    actor: boone,
                    item: 0
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no item"
        );
        assert_eq!(
            ask(
                2,
                C::Line {
                    actor: boone,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Rule("companions: not for the host")),
            "for another player"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: boone,
                    info: 0
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no line"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: 0,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no companion"
        );
        assert_eq!(
            ask(
                0,
                C::Wheel {
                    actor: boone,
                    command: 8
                }
            ),
            Verdict::Drop(Reason::Bounds),
            "no such button"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: 0xDEAD_BEEF,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Rule("companions: not a placed actor")),
            "not an actor the host knows"
        );
        assert_eq!(
            ask(
                0,
                C::Line {
                    actor: 0xFF00_0123,
                    info: hire
                }
            ),
            Verdict::Drop(Reason::Unknown),
            "made at run time"
        );
        // The party, the offers and the answers are the host's to tell, never a guest's.
        for m in [
            C::Party {
                led: vec![(boone, 1, 0)],
                perks: vec![1],
            },
            C::Offers {
                actor: boone,
                infos: vec![hire],
            },
            C::Answer {
                actor: boone,
                info: hire,
                answer: Answer::Joined,
            },
        ] {
            assert_eq!(
                ask(0, m),
                Verdict::Drop(Reason::Rule("companions: only the host tells the party"))
            );
        }
        assert_eq!(
            check_forms(
                &acts,
                1,
                game::COMPANION,
                0,
                vec![1, 2, 3],
                now + Duration::from_secs(900)
            ),
            Verdict::Drop(Reason::Rule("companions: unreadable"))
        );
        // A flood is kept to the rate.
        let flood = |i: u64| {
            check_forms(
                &acts,
                3,
                game::COMPANION,
                0,
                C::Wheel {
                    actor: boone,
                    command: 1,
                }
                .encode(),
                now + Duration::from_millis(i),
            )
        };
        let verdicts: Vec<Verdict> = (0..8).map(flood).collect();
        assert!(
            verdicts[..6].iter().all(|v| *v == Verdict::Accept),
            "the burst"
        );
        assert_eq!(verdicts[7], Verdict::Drop(Reason::Rate), "past it");
    }

    #[test]
    fn an_unknown_reference_is_not_a_bad_message() {
        let mut g = nvf_coop::guard::Guard::default();
        g.note(nvf_coop::guard::Kind::State, Reason::Unknown, Some(1));
        assert_eq!(g.bad(1), 0);
        g.note(nvf_coop::guard::Kind::State, Reason::Bounds, Some(1));
        assert_eq!(g.bad(1), 1);
    }

    /// A listener's and a speaker's messages as the host's rule takes them
    /// (`nvf_play::coop_listen`).
    #[test]
    fn a_conversations_messages_are_read_and_bounded() {
        use nvf_play::coop_listen::{RemoteChoice, View, MOST_CHOICES, MOST_TAG};
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        // Each a second on from the last: this is the rule's test, not the rate's.
        let n = std::cell::Cell::new(0u64);
        let send = |from: u8, g: u8, table: u32, blob: Vec<u8>| {
            n.set(n.get() + 1);
            check(&acts, from, g, table, blob, now + Duration::from_secs(n.get()))
        };
        let listen = |from: u8, table: u32, m: &ListenMsg| send(from, game::LISTEN, table, m.encode());
        let bounds = Verdict::Drop(Reason::Bounds);
        let skill = *fnv_game::actor_values::SKILLS.start();
        let special = *fnv_game::actor_values::SPECIALS.start();
        // A listener's messages go to another player: the speaker.
        let join = ListenMsg::Join { values: vec![(skill, 60.0), (special, 7.0)] };
        assert_eq!(listen(1, 0, &join), Verdict::Accept, "to the host");
        assert_eq!(listen(1, 2, &join), Verdict::Accept, "to another guest");
        assert_eq!(listen(1, 1, &join), Verdict::Drop(Reason::Rule("listen: for no other player")), "to itself");
        assert_eq!(listen(1, 9, &join), Verdict::Drop(Reason::Rule("listen: for no other player")), "to no player");
        assert_eq!(listen(1, 0, &ListenMsg::Leave), Verdict::Accept);
        assert_eq!(listen(1, 0, &ListenMsg::Vote { actor: 3, list: 7, choice: Some((0x100, 0x200)) }), Verdict::Accept);
        assert_eq!(listen(1, 0, &ListenMsg::Vote { actor: 3, list: 7, choice: None }), Verdict::Accept, "a vote taken back");
        assert_eq!(listen(1, 1, &ListenMsg::Leave), Verdict::Drop(Reason::Rule("listen: for no other player")));
        // What is not one a game writes.
        assert_eq!(send(1, game::LISTEN, 0, vec![99]), Verdict::Drop(Reason::Rule("listen: unreadable")));
        assert_eq!(send(1, game::LISTEN, 0, vec![]), Verdict::Drop(Reason::Rule("listen: unreadable")));
        let mut padded = ListenMsg::Leave.encode();
        padded.push(0);
        assert_eq!(send(1, game::LISTEN, 0, padded), bounds, "a byte too many");
        // A join lends skills and attributes, each once, finite, within the cap.
        assert_eq!(listen(1, 0, &ListenMsg::Join { values: vec![(skill, 60.0), (skill, 70.0)] }), bounds, "a skill twice");
        assert_eq!(listen(1, 0, &ListenMsg::Join { values: vec![(0, 60.0)] }), bounds, "not a skill");
        assert_eq!(listen(1, 0, &ListenMsg::Join { values: vec![(skill, f32::NAN)] }), bounds, "not finite");
        assert_eq!(listen(1, 0, &ListenMsg::Join { values: vec![(skill, -1.0)] }), bounds, "below none");
        assert_eq!(listen(1, 0, &ListenMsg::Join { values: vec![(skill, 1000.0)] }), bounds, "past the cap");
        assert_eq!(listen(1, 0, &ListenMsg::Join { values: vec![(skill, 255.0)] }), Verdict::Accept, "at the cap");
        // A speaker's messages are under its own id.
        let actor = 0x0010_C1DB;
        let choice = |topic: u32| RemoteChoice { topic, info: topic + 1, flags: 0, tag: "[Speech 50]".into() };
        let view = |actor: u32| ListenMsg::View(View { actor, through: 0, list: 3, line: None, choices: vec![choice(0x100), choice(0x110)], votes: vec![(0, 1)] });
        assert_eq!(listen(2, 2, &ListenMsg::End), Verdict::Accept);
        assert_eq!(listen(2, 2, &ListenMsg::Open { open: false }), Verdict::Accept, "a player closes its own talks");
        assert_eq!(listen(2, 1, &ListenMsg::Open { open: false }), Verdict::Drop(Reason::Rule("listen: not under the sender's own id")), "closing another's");
        assert_eq!(listen(2, 1, &ListenMsg::End), Verdict::Drop(Reason::Rule("listen: not under the sender's own id")), "an end for another");
        assert_eq!(listen(2, 2, &view(actor)), bounds, "a view before the talk was told");
        assert_eq!(send(2, game::TALK, 0, actor.to_le_bytes().to_vec()), Verdict::Accept);
        assert_eq!(listen(2, 2, &view(actor)), Verdict::Accept, "a view of the talk");
        assert_eq!(listen(2, 1, &view(actor)), Verdict::Drop(Reason::Rule("listen: not under the sender's own id")), "a view in another's name");
        assert_eq!(listen(2, 2, &view(0x0010_C1DC)), bounds, "a view of another actor than it talks to");
        assert_eq!(listen(3, 3, &view(actor)), bounds, "a view from a guest that does not talk");
        let shaped = |f: &dyn Fn(&mut View)| {
            let ListenMsg::View(mut v) = view(actor) else { unreachable!() };
            f(&mut v);
            ListenMsg::View(v)
        };
        assert_eq!(listen(2, 2, &shaped(&|v| v.line = Some((0x300, 1)))), bounds, "a line and choices at once");
        assert_eq!(listen(2, 0, &ListenMsg::Vote { actor: 3, list: 7, choice: Some((0x100, 0)) }), bounds, "a vote without its line");
        assert_eq!(listen(2, 2, &shaped(&|v| v.votes = vec![(9, 0)])), bounds, "a vote by no player");
        assert_eq!(listen(2, 2, &shaped(&|v| v.votes = vec![(0, 2)])), bounds, "a vote for no choice");
        assert_eq!(listen(2, 2, &shaped(&|v| v.choices[0].topic = 0)), bounds, "a choice of no topic");
        assert_eq!(listen(2, 2, &shaped(&|v| v.choices[0].flags = 0x40)), bounds, "a flag there is none of");
        assert_eq!(listen(2, 2, &shaped(&|v| v.choices = (1..=MOST_CHOICES as u32).map(choice).collect())), Verdict::Accept, "as many choices as a view carries");
        // More than a game's writer sends: it cuts a list at MOST_CHOICES and a tag at MOST_TAG
        // (a view's head is 19 bytes, then the count of choices, each 9 bytes and a tag).
        let mut wire = ListenMsg::View(View { actor, through: 0, list: 1, line: None, choices: (1..=MOST_CHOICES as u32).map(|t| RemoteChoice { tag: String::new(), ..choice(t) }).collect(), votes: vec![] }).encode();
        wire[19] += 1;
        let votes_at = wire.len() - 1;
        wire.splice(votes_at..votes_at, [9, 0, 0, 0, 9, 0, 0, 0, 0, 0]);
        assert!(ListenMsg::decode(&wire).is_some(), "a list one too long reads");
        assert_eq!(send(2, game::LISTEN, 2, wire), bounds, "a longer list than a game sends");
        let mut wire = ListenMsg::View(View { actor, through: 0, list: 1, line: None, choices: vec![RemoteChoice { tag: String::new(), ..choice(1) }], votes: vec![] }).encode();
        wire[29] = (MOST_TAG + 1) as u8;
        wire.splice(30..30, std::iter::repeat_n(b'x', MOST_TAG + 1));
        assert!(ListenMsg::decode(&wire).is_some(), "a tag one too long reads");
        assert_eq!(send(2, game::LISTEN, 2, wire), bounds, "a longer tag than a game sends");

        open.forget(2);
        assert_eq!(listen(2, 2, &view(actor)), bounds, "a new occupant has not announced a talk");
        assert_eq!(send(2, game::TALK, 0, actor.to_le_bytes().to_vec()), Verdict::Accept);
        // A talk over: the views stop being taken.
        assert_eq!(send(2, game::TALK, 0, 0u32.to_le_bytes().to_vec()), Verdict::Accept);
        assert_eq!(listen(2, 2, &view(actor)), bounds, "a view after the talk");
    }

    #[test]
    fn a_duels_countdown_winner_and_throw_are_bounded() {
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 3;
        open.invited(nonce, 1, 2);
        let freeze = |delay_ms| Msg::DuelFreeze { nonce, delay_ms }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, freeze(DELAY_MS.0), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, freeze(DELAY_MS.1 + 1), now), Verdict::Drop(Reason::Bounds));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, freeze(0), now), Verdict::Drop(Reason::Bounds));
        let over = |winner| Msg::DuelOver { nonce, winner }.encode();
        for winner in [1, 2, 255] {
            assert_eq!(check(&acts, 1, game::SOCIAL, 2, over(winner), now), Verdict::Accept, "winner {winner}");
        }
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, over(3), now), Verdict::Drop(Reason::Bounds), "not in the duel");
        // A thrown body goes to everyone: any table but the sender, of a duel it is in.
        let thrown = |velocity| Msg::Thrown { nonce, velocity }.encode();
        assert_eq!(check(&acts, 2, game::SOCIAL, 0, thrown([-226, 226, 180]), now), Verdict::Accept);
        assert_eq!(check(&acts, 2, game::SOCIAL, 0, thrown([0, 0, 50_000]), now), Verdict::Drop(Reason::Bounds), "faster than a duel throws");
        assert_eq!(check(&acts, 3, game::SOCIAL, 0, thrown([0, 0, 10]), now), NO_SUCH, "not in the duel");
    }

    #[test]
    fn a_caravan_deck_is_checked_as_caravan_cards_not_as_inventory_items() {
        let open = Open::default();
        open.set_extra(true);
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 6;
        open.invited(nonce, 1, 2);
        let deck = |cards: Vec<u32>| Msg::CaravanDeck { nonce, page: 0, pages: 1, cards }.encode();
        // 0x300..0x400 are cards in the test's load order, and are not items.
        assert_eq!(check_forms(&acts, 1, game::SOCIAL, 2, deck(vec![0x300, 0x301, 0x3FF]), now), Verdict::Accept, "cards the load order has");
        assert_eq!(check_forms(&acts, 1, game::SOCIAL, 2, deck(vec![0x300, 0x100]), now + Duration::from_secs(5)), Verdict::Drop(Reason::Bounds), "an item is no card");
        assert_eq!(check_forms(&acts, 1, game::SOCIAL, 2, deck(vec![0x300, 0x9999]), now + Duration::from_secs(10)), Verdict::Drop(Reason::Bounds), "a form it does not have");
    }

    #[test]
    fn a_caravan_move_may_go_deep_and_only_the_inviter_announces_the_stake() {
        use nvf_play::coop_social::wire::CaravanMove;
        let open = Open::default();
        open.set_extra(true);
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 5;
        open.invited(nonce, 1, 2);
        let mv = |on| Msg::CaravanMove { nonce, mv: CaravanMove::Play { card: 3, side: 1, track: 2, on } }.encode();
        for on in [None, Some(0), Some(16), Some(17), Some(60)] {
            assert_eq!(check(&acts, 1, game::SOCIAL, 2, mv(on), now), Verdict::Accept, "a legal place {on:?}");
        }
        let off_board = Msg::CaravanMove { nonce, mv: CaravanMove::Play { card: 9, side: 1, track: 2, on: None } }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, off_board, now), Verdict::Drop(Reason::Bounds));
        let bet = |funds, offer, agreed| Msg::CaravanBet { nonce, funds, offer, agreed }.encode();
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, bet(100, Some(40), true), now), Verdict::Accept, "the inviter agrees");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, bet(100, Some(40), true), now), Verdict::Drop(Reason::Bounds), "the other cannot announce");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, bet(100, Some(40), false), now), Verdict::Accept, "but may offer");
        assert_eq!(check(&acts, 2, game::SOCIAL, 1, bet(30, Some(40), false), now), Verdict::Drop(Reason::Bounds), "more than it holds");
    }

    #[test]
    fn a_caravan_invitation_is_dropped_while_the_extra_games_are_off() {
        use nvf_play::coop_social::wire::{CaravanMove, Kind};
        let open = Open::default();
        let acts = host_rules(open.clone());
        let now = Instant::now();
        let nonce = 1 << 12 | 7;
        let invite = |kind| Msg::Invite { kind, nonce }.encode();
        let off = Verdict::Drop(Reason::Rule("social: the extra co-op games are off"));
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Caravan), now), off, "off by default");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Duel), now + Duration::from_secs(2)), Verdict::Accept, "duels are not gated: they are NVForever's own");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Trade), now + Duration::from_secs(4)), Verdict::Accept, "trades too");
        open.invited(nonce, 1, 2);
        let mv = Msg::CaravanMove { nonce, mv: CaravanMove::Play { card: 3, side: 1, track: 2, on: None } }.encode();
        let bet = Msg::CaravanBet { nonce, funds: 10, offer: None, agreed: false }.encode();
        // A game already begun carries on whatever the row says now.
        for blob in [mv.clone(), bet] {
            assert_eq!(check(&acts, 1, game::SOCIAL, 2, blob, now), Verdict::Accept);
        }
        open.set_extra(true);
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, mv, now), Verdict::Accept, "on: the host lets it through");
        assert_eq!(check(&acts, 1, game::SOCIAL, 2, invite(Kind::Caravan), now + Duration::from_secs(6)), Verdict::Accept);
    }

    #[test]
    fn a_guests_emote_is_one_of_the_catalog() {
        let state = |id, phase| {
            let mut state = PlayerState::at(Place::Exterior(0xDA726), [0.0; 3], 0.0);
            state.emote = EmoteState { id, phase, ..EmoteState::default() };
            nvf_coop::net::Msg::State { id: 1, seq: 1, state }
        };
        let ctx = Ctx { from_id: Some(1), kind: nvf_coop::guard::Kind::State, now: Instant::now(), last: None, forms: None };
        let n = nvf_play::emotes::CATALOG.len() as u8;
        for (id, phase, want) in [(0, 0, Verdict::Accept), (n, nvf_coop::net::emote::ONCE, Verdict::Accept), (n + 1, 0, Verdict::Drop(Reason::Bounds)), (1, 9, Verdict::Drop(Reason::Bounds))] {
            assert_eq!(EmoteBounds.check(&ctx, &Subject::Msg(&state(id, phase))), want, "emote {id}, phase {phase}");
        }
    }

    #[test]
    fn a_guest_tells_what_its_listeners_lend_within_bounds() {
        use nvf_play::coop_party::Msg;
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let skill = fnv_game::actor_values::SPEECH;
        let tell = |from: u8, table: u32, lent: Vec<(u16, f32)>| check(&acts, from, game::PARTY, table, Msg::Listeners { seq: 1, refresh: true, lent }.encode(), now);
        assert_eq!(tell(1, 0, vec![(skill, 80.0), (skill + 1, 255.0)]), Verdict::Accept);
        assert_eq!(tell(1, 0, vec![]), Verdict::Accept, "nobody listens any more");
        assert_eq!(tell(1, 1, vec![]), Verdict::Drop(Reason::Rule("party: not for the host")));
        for (lent, why) in [
            (vec![(skill, 80.0), (skill, 81.0)], "a skill twice"),
            (vec![(0, 80.0)], "not a skill"),
            (vec![(skill, -1.0)], "below none"),
            (vec![(skill, 256.0)], "past the cap"),
        ] {
            assert_eq!(tell(2, 0, lent), Verdict::Drop(Reason::Bounds), "{why}");
        }
    }

    #[test]
    fn party_menu_messages_check_sender_table_bounds_and_host_only() {
        use fnv_game::coop_party::Refusal;
        use fnv_game::coop_party_menu::MenuReply;
        use nvf_play::coop_party::Msg;
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let activate = Msg::Activate { seq: 1, reference: 0x000A_CDA3 }.encode();
        let zero_ref = Msg::Activate { seq: 1, reference: 0 }.encode();
        let mechanism = Msg::Mechanism { seq: 3, reference: 0x345 }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, mechanism.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 1, mechanism, now), Verdict::Drop(Reason::Rule("party: not for the host")));
        assert_eq!(check(&acts, 1, game::PARTY, 0, Msg::Mechanism { seq: 4, reference: 0 }.encode(), now), Verdict::Drop(Reason::Bounds));
        let button = Msg::Button { seq: 2, index: 2 }.encode();
        let reply = Msg::MenuReply { seq: 1, reply: MenuReply::refused(Refusal::Busy) }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, activate.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 1, activate, now), Verdict::Drop(Reason::Rule("party: not for the host")));
        assert_eq!(check(&acts, 1, game::PARTY, 0, zero_ref, now), Verdict::Drop(Reason::Bounds));
        assert_eq!(check(&acts, 1, game::PARTY, 0, button, now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 0, reply, now), Verdict::Drop(Reason::HostOnly));
        // A terminal's pick names its terminal; a quest weapon's blast is somewhere (#10012).
        let pick = |reference| Msg::Terminal { seq: 4, reference, base: 7, item: 1 }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, pick(9), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 0, pick(0), now), Verdict::Drop(Reason::Bounds));
        let blast = |x| Msg::Blast { explosion: 5, at: [x, 0.0, 0.0] }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, blast(1.0), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 0, blast(f32::NAN), now), Verdict::Drop(Reason::Rule("party: unreadable")));
        let terminal = |reference, menu| Msg::TerminalChoice { seq: 3, reference, menu, item: 0, password: false }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, terminal(0xB10, 0x911), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::PARTY, 1, terminal(0xB10, 0x911), now), Verdict::Drop(Reason::Rule("party: not for the host")));
        assert_eq!(check(&acts, 1, game::PARTY, 0, terminal(0, 0x911), now), Verdict::Drop(Reason::Bounds));
        assert_eq!(check(&acts, 1, game::PARTY, 0, terminal(0xB10, 0), now), Verdict::Drop(Reason::Bounds));
        // A guest cannot give itself karma, perks or reputation: the report is the host's to send (#8660).
        let traits = Msg::Traits { karma: 500.0, perks: vec![(1, 1)], reps: vec![(2, 0.0, 9.0)], source: None }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, traits, now), Verdict::Drop(Reason::HostOnly));
        // Nor open a talk on the host's screen (#9950).
        let show = Msg::Show { seq: (1 << 31) | 1, actor: 0x000A_CDA3, through: 0 }.encode();
        assert_eq!(check(&acts, 1, game::PARTY, 0, show, now), Verdict::Drop(Reason::HostOnly));
    }

    #[test]
    fn pings_and_talks_are_checked_and_kept_to_their_rates() {
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let ping = PingMsg { world: 0xDA726, interior: 0, pos: [1.0, 2.0, 3.0], target: 0, clear: false, actor: false }.encode();
        assert_eq!(check(&acts, 1, game::PING, 0, ping.clone(), now), Verdict::Drop(Reason::Rule("ping: not for everyone")));
        for _ in 0..3 {
            assert_eq!(check(&acts, 1, game::PING, game::EVERYONE, ping.clone(), now), Verdict::Accept);
        }
        assert_eq!(check(&acts, 1, game::PING, game::EVERYONE, ping.clone(), now), Verdict::Drop(Reason::Rate), "over the burst");
        assert_eq!(check(&acts, 1, game::PING, game::EVERYONE, ping, now + Duration::from_secs(2)), Verdict::Accept, "refilled");
        assert_eq!(check(&acts, 2, game::TALK, 0, 0x0010_C1DBu32.to_le_bytes().to_vec(), now), Verdict::Accept);
        assert_eq!(check(&acts, 2, game::TALK, 0, vec![1, 2, 3], now), Verdict::Drop(Reason::Rule("talk: not one reference")));
        assert_eq!(check(&acts, 2, game::TALK, 5, 0u32.to_le_bytes().to_vec(), now), Verdict::Drop(Reason::Rule("talk: not one reference")));
        assert_eq!(check(&acts, 2, 99, 0, Vec::new(), now), Verdict::Drop(Reason::Rule("action of no known game")));
    }

    #[test]
    fn a_delayed_whisper_is_bound_to_the_occupant_even_with_the_same_name() {
        use nvf_play::coop_chat::{split, Kind, NO_ONE};
        let mut host = Tables::default();
        host.chat_peers.extend([0, 1, 2]);
        host.whisper_keys.insert(1, (9, "Ann".into()));
        host.whisper_keys.insert(0, (10, "Host".into()));
        host.whisper_keys.insert(2, (11, "Bo".into()));
        let mut guest = Tables::default();
        guest.names.insert(2, "Bo".into());
        guest.me = Some(1);
        guest.chat = true;
        let blob = split("private", Kind::Whisper, 2, NO_ONE, 1).remove(0);
        assert!(address_request(&guest, &blob).is_none());
        take_roster(&mut guest, &roster_blob(&host)).unwrap();
        let pending = address_request(&guest, &blob).unwrap();
        assert_eq!(check(&host_rules(Open::default()), 1, game::CHAT, 2, pending.clone(), Instant::now()), Verdict::Accept);
        assert_eq!(guest_part(&host, true, &pending), Some(blob.as_slice()));
        assert!(guest_part(&host, false, &pending).is_none());
        assert!(guest_part(&host, true, &blob).is_none());
        host.whisper_keys.get_mut(&2).unwrap().0 = 12;
        assert!(guest_part(&host, true, &pending).is_none());
        let roster = roster_blob(&host);
        let unrelated = split("current", Kind::Whisper, 1, 0, 2).remove(0);
        guest.actions_in.push((0, 1, game::CHAT, unrelated.clone()));
        guest.actions_in.push((0, 1, game::CHAT, split("old", Kind::Whisper, 1, 2, 3).remove(0)));
        for end in 0..roster.len() {
            assert!(take_roster(&mut guest, &roster[..end]).is_none());
        }
        assert_eq!(guest.whisper_keys[&2].0, 11);
        assert_eq!(guest.actions_in.len(), 2);
        take_roster(&mut guest, &roster).unwrap();
        assert_eq!(guest.actions_in, [(0, 1, game::CHAT, unrelated)]);
        assert!(guest.chat_resets.contains(&2));
        assert!(guest_part(&host, true, &address_request(&guest, &blob).unwrap()).is_some());
        let public = split("hello", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        assert_eq!(guest_part(&host, false, &public), Some(public.as_slice()));
    }

    #[test]
    fn chat_parts_are_checked_at_the_host_and_overheard_from_a_guest_is_refused() {
        use nvf_play::coop_chat::{split, Kind, Part, NO_ONE};
        let acts = host_rules(Open::default());
        let now = Instant::now();
        let pub_blob = split("hello", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        assert_eq!(check(&acts, 1, game::CHAT, game::EVERYONE, pub_blob.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::CHAT, 2, pub_blob, now), Verdict::Drop(Reason::Rule("chat: a public message for one player")));
        let w_blob = split("psst", Kind::Whisper, 2, NO_ONE, 2).remove(0);
        assert_eq!(check(&acts, 1, game::CHAT, 2, w_blob.clone(), now), Verdict::Accept);
        assert_eq!(check(&acts, 1, game::CHAT, 0, w_blob.clone(), now), Verdict::Drop(Reason::Rule("chat: a whisper for no other player")));
        let self_w = split("psst", Kind::Whisper, 1, NO_ONE, 3).remove(0);
        assert_eq!(check(&acts, 1, game::CHAT, 1, self_w, now), Verdict::Drop(Reason::Rule("chat: a whisper for no other player")));
        let overheard = Part { kind: Kind::Overheard, other: 2, sender: 1, id: 4, index: 0, count: 1, text: b"hi".to_vec() }.encode();
        assert_eq!(check(&acts, 1, game::CHAT, 0, overheard, now), Verdict::Drop(Reason::HostOnly));
        assert_eq!(check(&acts, 1, game::CHAT, game::EVERYONE, vec![0, 1], now), Verdict::Drop(Reason::Rule("chat: unreadable")));
    }

    #[test]
    fn a_full_party_stream_retries_the_answer_once_before_later_actions() {
        use fnv_game::coop_party_menu::{MenuReply, MenuThen};
        use nvf_coop::rel::{Reliable, MAX_UNACKED};
        use nvf_play::coop_party::Msg as PartyMsg;

        let mut stream = Reliable::new();
        for _ in 1..MAX_UNACKED {
            assert!(stream.push(vec![0]));
        }
        let mut tables = Tables::default();
        (tables.on, tables.host) = (true, true);
        tables.names.insert(1, String::new());
        tables.names.insert(2, String::new());
        let seq = (1 << 31) | 1;
        let show = PartyMsg::Show { seq, actor: 0, through: 0 };
        let reply = PartyMsg::MenuReply { seq, reply: MenuReply { then: MenuThen::Done, items: vec![(fnv_sim::FormId(7), 2)] } };
        let action = |table, msg: &PartyMsg| Action { game: game::PARTY, from: 0, table, blob: msg.encode() };
        let mut waiting = BTreeMap::new();
        send_party(&mut tables, &mut waiting, action(1, &show), |item| stream.push(item));
        send_party(&mut tables, &mut waiting, action(1, &reply), |item| stream.push(item));
        assert_eq!(stream.pending(), MAX_UNACKED);
        assert_eq!(tables.actions_out, vec![(1, game::PARTY, reply.encode())]);
        stream.acked(MAX_UNACKED as u32 - 1);
        let later = PartyMsg::MenuReply { seq: 2, reply: MenuReply::refused(fnv_game::coop_party::Refusal::Busy) };
        send_party(&mut tables, &mut waiting, action(1, &later), |_| panic!("overtook the answer"));
        send_party(&mut tables, &mut waiting, action(2, &later), |_| true);
        waiting.clear();
        for (table, game, blob) in std::mem::take(&mut tables.actions_out) {
            send_party(&mut tables, &mut waiting, Action { table, game, from: 0, blob }, |item| stream.push(item));
        }
        let sent: Vec<_> = stream.frames(Instant::now(), 4).into_iter().flat_map(|f| f.items)
            .map(|item| PartyMsg::decode(&Action::decode(&item).unwrap().blob).unwrap()).collect();
        assert_eq!(sent, [show, reply, later]);
        assert!(tables.actions_out.is_empty());
    }

    #[test]
    fn pump_never_returns_a_strike_to_a_restarted_guest() {
        use nvf_coop::net::{Event, Link, Session};
        use nvf_coop::seam::{SharedSecret, Transport};
        use std::net::SocketAddr;

        // Pass only the Hellos to the host. No acknowledgements can change pending().
        type Packet = (Vec<u8>, SocketAddr);
        struct Hellos {
            here: SocketAddr,
            host: SocketAddr,
            queue: Arc<Mutex<VecDeque<Packet>>>,
        }
        impl Transport for Hellos {
            fn send_to(&self, bytes: &[u8], to: SocketAddr) -> std::io::Result<usize> {
                if to == self.host {
                    self.queue.lock().unwrap().push_back((bytes.to_vec(), self.here));
                }
                Ok(bytes.len())
            }
            fn recv_from(&mut self, buf: &mut [u8]) -> std::io::Result<Option<(usize, SocketAddr)>> {
                if self.here != self.host {
                    return Ok(None);
                }
                Ok(self.queue.lock().unwrap().pop_front().map(|(bytes, from)| {
                    buf[..bytes.len()].copy_from_slice(&bytes);
                    (bytes.len(), from)
                }))
            }
            fn local_addr(&self) -> std::io::Result<SocketAddr> { Ok(self.here) }
        }
        let host = SocketAddr::from(([127, 0, 0, 1], 1));
        let guest = SocketAddr::from(([127, 0, 0, 1], 2));
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let endpoint = |here| Box::new(Hellos { here, host, queue: queue.clone() });
        let secret = || Box::new(SharedSecret::new(7).unwrap());
        let mut session = Session::host_on(endpoint(host), secret());
        let hello = |token| Session::join_on(endpoint(guest), secret(), &[host], 0, "A", token).tick(Instant::now());
        hello(1);
        session.tick(Instant::now());
        assert!(session.take_events().iter().any(|e| matches!(e, Event::Joined { id: 1, .. })));
        hello(2);
        session.tick(Instant::now());

        let mut coop = Coop::new("Host".into());
        coop.link = Some(Link::new(session).unwrap());
        let mut app = App::new();
        app.insert_resource(coop).init_resource::<Tables>().add_systems(Update, pump);
        let strike = nvf_play::coop_party::Msg::Blast { explosion: 7, at: [1.0; 3] }.encode();
        let send = |app: &mut App| {
            app.world_mut().resource_mut::<Tables>().actions_out.push((1, game::PARTY, strike.clone()));
            app.update();
            app.world().resource::<Coop>().link.as_ref().unwrap().traffic()[0].pending
        };
        assert_eq!(send(&mut app), 0);
        assert!(app.world().resource::<Coop>().link.as_ref().unwrap().events().contains(&Event::Restarted { id: 1 }));
        assert_eq!(send(&mut app), 1);
    }

    #[test]
    fn pump_gates_chat_by_peer_negotiation_and_drops_unsolicited_inbound() {
        use nvf_play::coop_chat::{split, Kind, NO_ONE};
        struct NullTransport;
        impl nvf_coop::seam::Transport for NullTransport {
            fn send_to(&self, bytes: &[u8], _: std::net::SocketAddr) -> std::io::Result<usize> { Ok(bytes.len()) }
            fn recv_from(&mut self, _: &mut [u8]) -> std::io::Result<Option<(usize, std::net::SocketAddr)>> { Ok(None) }
            fn local_addr(&self) -> std::io::Result<std::net::SocketAddr> {
                Ok("127.0.0.1:0".parse().unwrap())
            }
        }
        let secret = || Box::new(nvf_coop::seam::SharedSecret::new(7).unwrap());
        // Host with unnegotiated peer 1: host tables.chat is true, chat_peers has only [0],
        // unsolicited inbound CHAT from peer 1 is dropped and outbound CHAT to peer 1 is skipped.
        // Listen to Conversation is gated the same way.
        let host_session = nvf_coop::net::Session::host_on(Box::new(NullTransport), secret());
        let mut app = App::new();
        app.insert_resource(Coop::new("Host".into()));
        app.world_mut().resource_mut::<Coop>().link = Some(nvf_coop::net::Link::new(host_session).unwrap());
        let bad_blob = split("unsolicited", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        let item = Action { game: game::CHAT, from: ANYONE, table: game::EVERYONE, blob: bad_blob.clone() }.encode().unwrap();
        app.world_mut().resource_mut::<Coop>().actions_in.push((1, item));
        let leave = Action { game: game::LISTEN, from: ANYONE, table: 0, blob: ListenMsg::Leave.encode() }.encode().unwrap();
        app.world_mut().resource_mut::<Coop>().actions_in.push((1, leave.clone()));
        app.init_resource::<Tables>();
        app.world_mut().resource_mut::<Tables>().actions_out.push((1, game::CHAT, bad_blob));
        app.world_mut().resource_mut::<Coop>().started_over.push(1);
        app.add_systems(Update, pump);
        app.update();
        let tables = app.world().resource::<Tables>();
        assert!(tables.chat);
        assert_eq!(tables.chat_peers, vec![0]);
        assert_eq!(tables.started_over, vec![1], "a guest that started over is told to Party mode");
        assert!(tables.listen);
        assert_eq!(tables.listen_peers, vec![0]);
        assert!(tables.actions_in.is_empty(), "unsolicited CHAT and LISTEN from unnegotiated peer 1 dropped");

        // Peer 1 agreed to chat at the event drain and left the link before pump.
        // Its goodbye survives, but that chat roster grants no listening rights.
        let bye = split("bye", Kind::Public, NO_ONE, NO_ONE, 2).remove(0);
        let item = Action { game: game::CHAT, from: ANYONE, table: game::EVERYONE, blob: bye.clone() }.encode().unwrap();
        {
            let mut coop = app.world_mut().resource_mut::<Coop>();
            coop.peers.entry(1).or_default().name = "Ann".into();
            coop.actions_in.extend([(1, item), (1, leave.clone())]);
        }
        app.world_mut().resource_mut::<Tables>().whisper_keys = [(0, (10, "Host".into())), (1, (11, "Ann".into()))].into();
        app.update();
        let tables = app.world().resource::<Tables>();
        assert_eq!(tables.chat_peers, [0, 1]);
        assert_eq!(tables.listen_peers, [0]);
        assert_eq!(tables.actions_in, [(1, game::EVERYONE, game::CHAT, bye)]);

        // Unnegotiated guest (no Welcome agreement yet): tables.chat is false, CHAT actions skipped.
        let guest_session = nvf_coop::net::Session::join_on(
            Box::new(NullTransport),
            secret(),
            &["127.0.0.1:7777".parse().unwrap()],
            0,
            "Guest",
            9,
        );
        let mut g_app = App::new();
        g_app.insert_resource(Coop::new("Guest".into()));
        g_app.world_mut().resource_mut::<Coop>().link = Some(nvf_coop::net::Link::new(guest_session).unwrap());
        g_app.world_mut().resource_mut::<Coop>().actions_in.push((0, leave));
        g_app.init_resource::<Tables>();
        g_app.add_systems(Update, pump);
        g_app.update();
        let tables = g_app.world().resource::<Tables>();
        assert!(!tables.chat && !tables.listen);
        assert!(tables.terminal_stream.is_none(), "no terminal choices to a host that has not agreed");
        assert!(tables.chat_peers.is_empty() && tables.listen_peers.is_empty());
        assert!(tables.actions_in.is_empty());
    }
}
