//! Co-op: shared loot on the game's inventories (`nvf_coop::loot` holds the messages and the
//! host's arbitration; the host's lobby row `shared-loot`, `nvf_play::lobby_settings`, decides
//! whether it runs: the host's own row, and a guest's copy of what the host sent).
//!
//! **The host** keeps no copy of its own: its containers and bodies are the one copy. A guest's
//! open of a container or a dead body, and each request on it, is checked against the host's
//! world first (`checks::loot`: loaded, a container not locked or an actor that is dead, in the
//! guest's space within reach), then decided by `nvf_coop::loot::Shared` against what the
//! container holds right now ([`Inventories`]). What the host's own player (or a script) takes
//! goes to the guests looking at it by a sweep each frame. Switched off, opens are ignored,
//! private story pickups are heard and every request is refused so the guest can settle its
//! inventory.
//!
//! **A guest** opens its container menu on its own copy at once, and `nvf_coop::loot::Guest`
//! keeps what the host confirmed, what it asked for since and what its copy shows. Each frame
//! the copy of every open container is read, and what changed since the last read is the
//! player's take or put: it goes to the host as a request. The host's words (the contents on
//! open, the answer to a request, what the others did) become fixes of the guest's copies, and
//! the open menu is listed again. A take the host refuses is taken out of the guest's pockets
//! again, as a pickup of a dropped item is (`Loose::Refused`).
//!
//! **A body's worn items.** The host's look of an actor dresses a guest's copy of it
//! (`World::wear_as`, which adds a worn item the copy lacks): that is not a put. A guest's
//! apply of a look to a container it has open first reads what the player did, then dresses,
//! then takes the copy as it is ([`flush`], [`resync`]).
//!
//! Not a game's own business: nothing here runs without a lobby, and a game with the switch
//! off (the host's word for a guest) only settles earlier requests. What the original's scripts see of a
//! guest's take (an OnRemove, a theft's crime) is the guest's own game's as before; the host's
//! world applies the move as a plain add and remove (no scripts), so a host with a script on
//! the container is not told of a guest's take.
//!
//! **An item whose pickup moves a story** (#6105, `fnv_game::coop_story_items`) is the one
//! exception to both, switch on or off [design]: the host's game runs the story half of the
//! item's script when a guest takes one, once for each unit of the host's own copy ([`Story`],
//! [`tell_story`]). With the switch off nothing else is shared: a guest says only that it took
//! such an item, from the world (`Loose::Took`, [`story_picks`]) or out of a container or body
//! it had open in the menu or the Quick Loot list (`Loot::Request`, [`story_takes`]); the host
//! checks the take as with the switch on, moves nothing and answers no request. Required
//! feature 6105 keeps both peers on the same pickup rules.
//! The switch can go on while such a word is under way: the host then refuses it as a take of
//! the shared copy, and the guest, whose item came from its own copy, keeps it
//! ([`State::own_take_refused`]). The story of a request refused so is not counted [design].

use nvf_play::sim::RefNames as _;
use super::*;
use fnv_game::coop_story_items::Pickup;
use fnv_game::ext_state::nvse_data::is_clone_alias;
use nvf_play::crime::ItemsTaken;
use nvf_coop::loot::{self as wire, Fix, Holder, Loot, Out};
use nvf_play::menu::model::Mode;
use nvf_play::menu::ActiveMenu;
use nvf_play::lobby_settings::LobbySettings;
use nvf_play::quick_loot::{Kind, QuickLoot};
use std::collections::BTreeSet;

/// What this game keeps of shared loot (`replication::Repl::loot`).
#[derive(Default)]
pub(super) struct State {
    /// The host's: which guests look at what, and what they were told.
    pub shared: wire::Shared,
    /// A guest's: what the host confirmed and what it asked for.
    pub guest: wire::Guest,
    /// The host's: what guests took and put since the game was last told ([`tell_story`]).
    story: Vec<Story>,
    /// Each private copy starts at the first unit again in a fresh game.
    progress: BTreeMap<(u8, u32, u32), i32>,
    /// A single private stack spanning several full requests, at most one per guest.
    partial: BTreeMap<u8, (u32, u32, i32)>,
    /// A shared take that continues in the next request.
    more: BTreeMap<u8, (u32, u32)>,
    /// Guests whose current shared stack already ran its story block.
    ran_parts: BTreeSet<u8>,
    /// Moves admitted per guest while the script runtime is loading.
    waiting: Option<BTreeMap<u8, usize>>,
    world: Option<(u64, u64)>,
    /// A guest's, the switch off: the takes out of its own copies it told the host about last
    /// (the container or body and the moves), and the items picked up it told of and has no
    /// answer for ([`State::own_take_refused`]).
    own_takes: Vec<(u32, Vec<(u32, i32)>)>,
    /// Even after the detailed receipt expires, a refusal before stock is still private.
    expired_private: BTreeSet<u32>,
    pub own_picks: BTreeSet<u32>,
    /// Only words not yet accepted by this peer's reliable stream.
    out: BTreeMap<Option<u8>, VecDeque<Pending>>,
    /// Guest requests share one allowance, including private reports and fresh opens.
    next_loot: Option<std::time::Instant>,
    /// Takes and puts applied by the host, and refused (both whole: a move applied in part
    /// counts in the first).
    applied: u64,
    refused: u64,
    /// A guest's: what [`flush`] asked to take from, until [`tick`] notes it (kept by a
    /// reset: the requests went out).
    flushed: BTreeSet<u32>,
}

/// Preserve reliable receive order between containers and already decided loose items.
pub(super) enum Incoming {
    Menu(Loot),
    Loose(Story),
    Resync,
    Restart,
}

/// What a guest did with an item of the host's world, checked by the host, for the story the
/// item's pickup moves (`fnv_game::coop_story_items`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Story {
    /// `guest` took `count` of `item` from `source` (a loose item, container or body).
    Took { guest: u8, source: u32, item: u32, count: i32, pickup: Pickup },
    /// One granted part of a shared take spanning several requests.
    Part { guest: u8, source: u32, item: u32, count: i32, held: i32, continued: bool },
    /// A guest put `count` of `item` into the container `source`, or dropped it as `source`.
    Put { source: u32, item: u32, count: i32 },
    /// A guest took the player's drop `source` of `item`: it moves no story, and one counted
    /// stays so when it is dropped again.
    TookDrop { source: u32, item: u32 },
}

/// Recent private container requests kept to recognize refusals [design].
const OWN_TAKES_MAX: usize = 32;
/// A guest can have sixteen full requests waiting for the script runtime [design].
const WAITING_MAX: usize = 16 * wire::MOVES_MAX;

impl State {
    /// A load replaces the world, including pending work. A temporary absence of the
    /// runtime in the same world leaves accepted moves in order.
    pub fn begin_frame(&mut self, world: Option<(u64, u64)>) {
        if let Some(world) = world {
            // A first runtime can already have restored a save over the initial simulation.
            if self.world.map_or(world.1 != 0, |old| old != world) {
                self.reset();
            }
            self.world = Some(world);
            self.waiting = None;
        } else {
            self.waiting.get_or_insert_default();
        }
    }

    /// Reserve the entire request before changing any inventory or accepting a drop.
    pub fn admit(&mut self, guest: u8, moves: usize) -> bool {
        let Some(waiting) = &mut self.waiting else { return true };
        let n = waiting.entry(guest).or_default();
        if moves > WAITING_MAX - *n {
            return false;
        }
        *n += moves;
        true
    }

    /// The session or loaded world ended.
    pub fn reset(&mut self) {
        self.shared = wire::Shared::default();
        self.out.clear();
        self.guest.clear();
        self.story.clear();
        self.progress.clear();
        self.more.clear();
        self.ran_parts.clear();
        self.partial.clear();
        self.waiting = None;
        self.world = None;
        self.own_takes.clear();
        self.expired_private.clear();
        self.own_picks.clear();
    }

    /// A new stream forgets open stock and unfinished request groups.
    fn resync(&mut self, guest: u8) {
        self.shared.forget(guest);
        self.more.remove(&guest);
        self.partial.remove(&guest);
    }

    /// A new game or a new occupant of the slot also starts a new private copy.
    pub fn stream_restarted(&mut self, guest: u8) {
        self.resync(guest);
        self.progress.retain(|&(id, _, _), _| id != guest);
    }

    /// A guest's: the host's stream starts again: what was open is asked for anew when the
    /// menu is next up.
    pub fn host_restarted(&mut self) {
        self.guest.clear();
        self.own_takes.clear();
        self.expired_private.clear();
        self.own_picks.clear();
    }

    /// A guest's: whether `l` refuses a take out of its own copy, told to the host while the
    /// switch was off and heard there with it on. It is not to be followed: the item did not
    /// come from the shared copy, so it is not given back. The words of both sides keep their
    /// order, so the answer to such a take comes before the host's first word on the same
    /// container's opening; from that word on, a refusal is one of a shared take.
    fn own_take_refused(&mut self, l: &Loot) -> bool {
        match l {
            Loot::Stock { reference, .. } | Loot::Refused { reference } => {
                self.own_takes.retain(|(r, _)| r != reference);
                self.expired_private.remove(reference);
                false
            }
            Loot::Result { reference, moves } if moves.iter().all(|m| m.2 == 0) => {
                let told = |(r, told): &(u32, Vec<(u32, i32)>)| r == reference && told.iter().copied().eq(moves.iter().map(|m| (m.0, m.1)));
                let Some(i) = self.own_takes.iter().position(told) else { return self.expired_private.contains(reference) };
                self.own_takes.remove(i);
                true
            }
            _ => false,
        }
    }

    /// A drop must follow the take that earns its story credit.
    pub(super) fn take_waiting(&self, item: u32) -> bool {
        self.out.get(&None).is_some_and(|q| q.iter().any(|word| match word {
            Pending::Private(Loot::Request { moves, .. }) | Pending::Shared(Loot::Request { moves, .. }) =>
                moves.iter().any(|&(base, delta)| base == item && delta < 0),
            _ => false,
        }))
    }

    /// Whether this guest has `reference` open.
    pub fn watching(&self, reference: u32) -> bool {
        self.guest.open_ones().any(|r| r == reference)
    }
}

/// The host's inventories as the arbiter's [`Holder`].
struct Inventories<'a>(&'a mut fnv_sim::World<'static>);

impl Holder for Inventories<'_> {
    fn items(&mut self, reference: u32) -> Option<BTreeMap<u32, i32>> {
        let rf = FormId(reference);
        // A reference nobody has touched has no state yet: made as the plugins place it.
        if self.0.peek(rf).is_none() && self.0.get(rf).is_err() {
            return None;
        }
        let s = self.0.peek(rf).filter(|s| !s.deleted())?;
        s.inventory.as_ref().map(|inv| inv.free_iter().filter(|&(b, n)| n > 0 && !is_clone_alias(b)).map(|(b, n)| (b.0, n)).collect())
    }

    fn take(&mut self, reference: u32, base: u32, n: i32) -> i32 {
        self.0.remove_item(FormId(reference), FormId(base), n).unwrap_or(0)
    }

    fn put(&mut self, reference: u32, base: u32, n: i32) -> i32 {
        self.0.add_item(FormId(reference), FormId(base), n).map_or(0, |added| added.iter().map(|&(_, c)| c).sum())
    }
}

/// What this game's copy of `reference` holds, by item.
fn local_items(world: &mut fnv_sim::World<'static>, reference: u32) -> BTreeMap<u32, i32> {
    Inventories(world).items(reference).unwrap_or_default()
}

/// Whether the shared-loot row is on for this game: the host's own row, and for a guest what
/// the host sent (its defaults before the host's first word: off).
pub(super) fn is_on(lobby: Option<&LobbySettings>) -> bool {
    lobby.is_some_and(|l| l.on(KEY))
}

/// The lobby row (`nvf_play::lobby_settings`).
pub(super) const KEY: &str = "shared-loot";

/// Every frame, after replication: the host decides what the guests asked, a guest follows
/// the host and asks for what its player did (module notes). `picked` is what this game's
/// player picked up this frame ([`nvf_play::RefChanged`]).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn tick(
    mut coop: ResMut<Coop>,
    sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    (mut active, quick): (Option<ResMut<ActiveMenu>>, Option<Res<nvf_play::quick_loot::QuickLoot>>),
    lobby: Option<Res<LobbySettings>>,
    pack: Option<ResMut<nvf_play::coop_companions::GuestSide>>,
    mut picked: MessageReader<nvf_play::RefChanged>,
    mut taken: MessageReader<ItemsTaken>,
    mut history: Option<ResMut<nvf_play::save::GuestLoot>>,
    time: Res<Time>,
    (real, state, loading, mut arrived): (Option<Res<Time<Real>>>, Option<Res<bevy::prelude::State<PlayState>>>, Option<Res<Loading>>, Local<Option<f32>>),
) {
    let coop = &mut *coop;
    // Replication may already have heard "off". Do not submit this frame's
    // moves against the previous row. The opposite switch still finishes the
    // private receipts below before lobby sync.
    let heard = coop.host_lobby.as_ref().and_then(|rows| rows.iter().rev().find(|(k, _)| k == KEY)).map(|(_, v)| v.as_str());
    let on = is_on(lobby.as_deref()) && !(coop.is_guest() && heard == Some("0"));
    // The replication reads this for the world's items (`Repl::shared_items`).
    coop.repl.shared_items = on && coop.link.is_some();
    let picks: Vec<u32> = picked.read().filter(|c| c.taker == Some(FormId::PLAYER_REF.0) && !c.restored && !c.bought).map(|c| c.form_id).collect();
    let receipts: Vec<ItemsTaken> = taken.read().cloned().collect();
    // Save only receipts already visible to this reader when the host turns
    // sharing on. Keep this boundary by reference, as for submitted pickups.
    if !on && (!picks.is_empty() || !receipts.is_empty()) && heard == Some("1") {
        if let Some(loot) = history.as_deref_mut() {
            loot.closing_pickups(picks.iter().copied().chain(receipts.iter().map(|t| t.container.0)));
        }
    }
    note_submitted(&mut coop.repl.loot, history.as_deref_mut());
    let Some(link) = coop.link.as_ref() else {
        if !coop.repl.loot_in.is_empty() {
            coop.repl.loot_in.clear();
        }
        coop.repl.loot.reset();
        return;
    };
    let Some(mut sim) = sim else { return };
    let inbox = std::mem::take(&mut coop.repl.loot_in);
    if link.is_host() {
        let guests: Vec<(u8, Place, [f32; 3])> = coop.peers.iter().filter(|(_, p)| !p.lost).filter_map(|(&id, p)| p.samples.back().map(|(_, s)| (id, s.place, s.feet))).collect();
        let dead = |x: FormId| script.as_deref().and_then(|s| s.rt.as_ref()).is_some_and(|rt| rt.game.is_dead(x) || rt.game.starts_dead(x));
        let answers = host_decide(&mut coop.repl.loot, &mut coop.checks, &guests, &mut sim, active.as_deref_mut(), &dead, on, inbox, time.elapsed_secs());
        coop.repl.loot.answers(answers);
        if !coop.repl.loot.story.is_empty() {
            tell_story(&mut coop.repl.loot, &mut sim, script.as_deref_mut());
        }
    } else {
        // Once this body belongs to shared loot, its stock is authoritative.
        // A late pack decision must not look like a new put into the body.
        if let (true, Some(mut pack), Some(reference)) = (
            on, pack, active.as_deref().and_then(|a| a.0.as_ref()).and_then(shared_container),
        ) {
            pack.shared_body(FormId(reference));
        }
        let current = open_container(active.as_deref(), quick.as_deref());
        // The same words `super::send` tells the host this player is loading by.
        let loading = state.as_deref().is_some_and(|s| *s.get() == PlayState::Loading) || loading.as_deref().is_some_and(|l| l.travelling());
        let current = after_loading(&coop.repl.loot, &mut arrived, loading, real.as_deref().map_or(0.0, Time::elapsed_secs), current);
        guest_exchange(&mut coop.repl.loot, &mut sim, active.as_deref_mut(), on, current, inbox);
        // Private history must never claim a take that is the host's to answer.
        note_submitted(&mut coop.repl.loot, history.as_deref_mut());
        if !on {
            let rt = script.as_deref().and_then(|s| s.rt.as_ref());
            let story = |item: FormId| rt.is_some_and(|rt| rt.game.story_item(item));
            for k in story_picks(&sim, &picks, &story) {
                info!("replication: this player took {} {k:#010X}, whose pickup moves a story: the host is told", sim.ref_name(None, k).as_deref().unwrap_or("?"));
                coop.repl.loot.own_picks.insert(k);
                coop.repl.send_kept(link, nvf_coop::repl::pack_loose(&nvf_coop::repl::Loose::Took { reference: k }));
            }
            for t in &receipts {
                for l in story_takes(&mut coop.repl.loot, t, &story) {
                    info!("replication: this player took an item whose pickup moves a story: the host is told ({l:?})");
                    coop.repl.loot.out.entry(None).or_default().push_back(Pending::Private(l));
                }
            }
        }
    }
    // Replication can still be waiting for the solo snapshot or a peer's first pose.
    let r = &mut coop.repl;
    let events = &r.inbox;
    r.loot.retry(|to, bytes| {
        !events.iter().any(|e| matches!(e, Event::RelReset { id } | Event::Restarted { id } if *id == to.unwrap_or(0)))
            && link.try_send_loot(to, bytes)
    });
    if on && !link.is_host() {
        ask_for_pickups(link, r, &mut sim, &picks, time.elapsed_secs(), history.as_deref_mut());
    }
}

/// How long after a loading screen a refused look is asked again (real seconds). [design:
/// the host has this player's new place and its answer is back by then]
const ASK_AGAIN: f32 = 1.0;

/// What this guest looks into, `current`, minded for a loading screen: the host knows no place
/// for a player behind one and would refuse the look, so it is not asked until the screen is
/// gone. A look that still overtook this player's new place is closed once, to be asked again
/// the next frame; one refused later stays so while it is open.
fn after_loading(st: &State, arrived: &mut Option<f32>, loading: bool, now: f32, current: Option<u32>) -> Option<u32> {
    if loading {
        *arrived = Some(now);
        return None;
    }
    if arrived.is_some_and(|t| now - t >= ASK_AGAIN) {
        *arrived = None;
        return current.filter(|&r| !st.guest.refused(r));
    }
    current
}

/// The full menu takes precedence. Quick Loot can show a body's items on its ash pile. Its
/// list stays away from what is empty in this game; that is asked for too, as the host's may
/// hold something [design].
fn open_container(active: Option<&ActiveMenu>, quick: Option<&QuickLoot>) -> Option<u32> {
    match active.and_then(|a| a.0.as_ref()) {
        Some(m) => shared_container(m),
        None => quick.and_then(|q| match &q.shown {
            Some(s) => (s.kind != Kind::Pocket).then_some(s.holder.0),
            None => q.empty_in.map(|r| r.0),
        }),
    }
}

/// A guest, shared loot off: of the references its player picked up (`picks`), the items the
/// plugins placed whose pickup moves a story (`story`). A player's drop has its own path, and
/// a reference made in play has no number both games are sure to share.
fn story_picks(sim: &nvf_play::sim::SimState, picks: &[u32], story: &dyn Fn(FormId) -> bool) -> Vec<u32> {
    picks.iter().copied().filter(|&k| !FormId(k).is_dynamic() && sim.world.peek(FormId(k)).is_some_and(|s| !s.player_drop && story(s.base))).collect()
}

/// Only successful transfers, even if a script changed the list or Take All closed it.
/// Keep the steps of one stack together. A stack filling an entire request by itself
/// continues in a final shorter request, so the host runs its block just once [design].
fn story_takes(st: &mut State, taken: &ItemsTaken, story: &dyn Fn(FormId) -> bool) -> Vec<Loot> {
    let reference = taken.container.0;
    let mut out = Vec::new();
    let mut send = |moves: Vec<wire::Move>| {
        if st.own_takes.len() >= OWN_TAKES_MAX {
            let (old, _) = st.own_takes.remove(0);
            st.expired_private.insert(old);
        }
        st.own_takes.push((reference, moves.clone()));
        out.push(Loot::Request { reference, moves });
    };
    let mut moves = Vec::new();
    let mut stacks = BTreeMap::<FormId, i32>::new();
    for &(item, n) in &taken.items {
        if n > 0 && !is_clone_alias(item) && story(item) {
            let total = stacks.entry(item).or_default();
            *total = total.saturating_add(n);
        }
    }
    for (item, mut n) in stacks {
        let steps = (n as usize).div_ceil(wire::COUNT_MAX as usize);
        if !moves.is_empty() && moves.len() + steps > wire::MOVES_MAX {
            send(std::mem::take(&mut moves));
        }
        // Split the first step in two if the last batch would otherwise be full.
        if steps.is_multiple_of(wire::MOVES_MAX) {
            moves.extend([(item.0, -1), (item.0, 1 - wire::COUNT_MAX)]);
            n -= wire::COUNT_MAX;
        }
        while n > 0 {
            let step = n.min(wire::COUNT_MAX);
            moves.push((item.0, -step));
            n -= step;
            if moves.len() == wire::MOVES_MAX {
                send(std::mem::take(&mut moves));
            }
        }
    }
    if !moves.is_empty() {
        send(moves);
    }
    out
}

/// The host: what guests took and put goes to the game, which runs the story half of an
/// item's script for a take not counted yet (`Game::guest_took`). Without a running game
/// (one is loading) it waits.
fn tell_story(st: &mut State, sim: &mut nvf_play::sim::SimState, script: Option<&mut nvf_play::script::ScriptState>) {
    let Some(rt) = script.and_then(|s| s.rt.as_mut()) else { return };
    let news = std::mem::take(&mut st.story);
    nvf_play::script::with_world(rt, sim, |rt| {
        for n in news {
            match n {
                Story::Took { guest, source, item, count, pickup } => {
                    let item = FormId(item);
                    if !rt.game.story_item(item) {
                        continue;
                    }
                    let ran = rt.player_action(|g| g.guest_took(FormId(source), item, count, pickup));
                    let what = rt.game.data.name(item);
                    if ran == Some(true) {
                        info!("replication: player {} took {what} {item} x{count} from {source:#010X}: its story is counted in this game", guest + 1);
                    } else {
                        info!("replication: player {} took {what} {item} x{count} from {source:#010X}: no story block ran", guest + 1);
                    }
                }
                Story::Part { guest, source, item, count, held, continued } => {
                    // Blocked or fully marked grants may have run nothing.
                    if !continued {
                        st.ran_parts.remove(&guest);
                    }
                    let item = FormId(item);
                    if rt.game.story_item(item) {
                        let pickup = if st.ran_parts.contains(&guest) { Pickup::SharedTail(held) } else { Pickup::Shared(held) };
                        if rt.player_action(|g| g.guest_took(FormId(source), item, count, pickup)) == Some(true) {
                            st.ran_parts.insert(guest);
                        }
                    }
                }
                Story::Put { source, item, count } => rt.game.guest_put(FormId(source), FormId(item), count),
                Story::TookDrop { source, item } => rt.game.guest_took_drop(FormId(source), FormId(item)),
            }
        }
        rt.game.finish_guest_loot();
    });
}

// [design] Private reports stay ahead of a later shared open, but their
// items belong to the guest even when a stream ends before delivery.
enum Pending {
    Shared(Loot),
    Private(Loot),
}

impl State {
    fn answers(&mut self, answers: Vec<Out>) {
        for (id, word) in answers {
            self.out.entry(Some(id)).or_default().push_back(Pending::Shared(word));
        }
    }

    pub(super) fn forget_answers(&mut self, id: u8) {
        self.out.remove(&Some(id));
    }

    fn queue(&mut self, words: Vec<Loot>) {
        for word in words {
            self.flushed.extend(taken_from(&word));
            let queue = self.out.entry(None).or_default();
            // An unsent visit with no edits needs no close.
            if matches!((queue.back(), &word), (Some(Pending::Shared(Loot::Open { reference: a })), Loot::Close { reference: b }) if a == b) {
                queue.pop_back();
            } else {
                queue.push_back(Pending::Shared(word));
            }
        }
    }

    // A successful push transfers ownership to Reliable, including retransmission.
    // A refusal blocks just this destination, even half way through a batch.
    fn retry(&mut self, push: impl FnMut(Option<u8>, Vec<u8>) -> bool) {
        self.retry_at(std::time::Instant::now(), push);
    }

    fn retry_at(&mut self, now: std::time::Instant, mut push: impl FnMut(Option<u8>, Vec<u8>) -> bool) {
        // [design] Start with ten sends, then eight a second. Leave room under the
        // host's 20/10 limit for packets arriving together. Never pace host replies.
        const STEP: std::time::Duration = std::time::Duration::from_millis(125);
        let next = &mut self.next_loot;
        self.out.retain(|&to, queue| {
            while let Some(Pending::Shared(word) | Pending::Private(word)) = queue.front() {
                if to.is_none() && next.is_some_and(|at| at > now + STEP * 9) {
                    return true;
                }
                if !push(to, wire::pack_loot(word)) {
                    return true;
                }
                if to.is_none() {
                    *next = Some(next.unwrap_or(now).max(now) + STEP);
                }
                queue.pop_front();
            }
            false
        });
    }
}

/// A guest's: tell the private history which containers' takes were submitted to the host.
fn note_submitted(st: &mut State, mut history: Option<&mut nvf_play::save::GuestLoot>) {
    for reference in std::mem::take(&mut st.flushed) {
        if let Some(loot) = history.as_deref_mut() {
            loot.submitted_pickup(reference);
        }
    }
}

/// The container a guest's request takes something out of.
fn taken_from(l: &Loot) -> Option<u32> {
    match l {
        Loot::Request { reference, moves } if moves.iter().any(|&(_, n)| n < 0) => Some(*reference),
        _ => None,
    }
}

/// A guest, shared loot on: each item of the world its own player picked up this frame is
/// held out of its inventory until the host answers and sent as a request
/// ([`nvf_coop::repl::Loose::Took`]); the host grants it (`Loose::Granted`) and deletes
/// it for everyone, or refuses (`Loose::Refused`) and the held units are dropped. A
/// player's dropped item has its own path (`replication::guest_drops`), and a pickup the
/// host's word caused is not asked twice.
fn take_world_picks(r: &mut replication::Repl, sim: &mut nvf_play::sim::SimState, picks: &[u32], now: f32) -> Vec<u32> {
    let mut ask = Vec::new();
    for &k in picks {
        let rf = FormId(k);
        let Some((base, extra, count, player_drop)) = sim.world.peek(rf).map(|s| (s.base, s.extra, s.count, s.player_drop)) else { continue };
        if player_drop || is_clone_alias(base) || sim.forms.item(base).is_none() || r.shared.contains_key(&k) || r.held.contains_key(&k) {
            continue;
        }
        r.loose += 1;
        if let Some(held) = replication::hold_pickup(sim, base, &extra, count, now) {
            r.held.insert(k, held);
        }
        info!("replication: this player took {} {k:#010X} from the world: asked of the host (shared loot)", sim.ref_name(None, k).as_deref().unwrap_or("?"));
        ask.push(k);
    }
    ask
}

pub(super) fn ask_for_pickups(link: &Link, r: &mut replication::Repl, sim: &mut nvf_play::sim::SimState, picks: &[u32], now: f32, mut history: Option<&mut nvf_play::save::GuestLoot>) {
    for k in take_world_picks(r, sim, picks, now) {
        if let Some(loot) = history.as_deref_mut() {
            loot.submitted_pickup(k);
        }
        r.send_kept(link, nvf_coop::repl::pack_loose(&nvf_coop::repl::Loose::Took { reference: k }));
    }
}

/// What the host answers and tells the guests, decided against its world (no sending).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn host_decide(st: &mut State, checks: &mut checks::HostChecks, guests: &[(u8, Place, [f32; 3])], sim: &mut nvf_play::sim::SimState, mut active: Option<&mut ActiveMenu>, dead: &dyn Fn(FormId) -> bool, on: bool, inbox: Vec<(u8, Incoming)>, now: f32) -> Vec<Out> {
    if on {
        st.partial.clear();
    } else {
        st.more.clear();
        if st.shared.watched().next().is_some() {
            st.shared = wire::Shared::default();
        }
    }
    let forms = sim.forms;
    let is_item = |b: u32| !is_clone_alias(FormId(b)) && forms.item(FormId(b)).is_some();
    let mut out: Vec<Out> = Vec::new();
    // The containers a guest's request changed: the host's own open menu lists them again.
    let mut changed: Vec<u32> = Vec::new();
    for (id, incoming) in inbox {
        // Stream markers retire earlier answers, even those made in this batch.
        // Other watchers still need their deltas for moves already decided.
        if !matches!(incoming, Incoming::Menu(_) | Incoming::Loose(_)) {
            st.forget_answers(id);
            out.retain(|(to, _)| *to != id);
        }
        let l = match incoming {
            Incoming::Menu(l) => l,
            Incoming::Loose(n) => {
                st.story.push(n);
                continue;
            }
            Incoming::Resync => {
                st.resync(id);
                continue;
            }
            Incoming::Restart => {
                st.stream_restarted(id);
                continue;
            }
        };
        if !matches!(l, Loot::Request { .. }) {
            st.more.remove(&id);
        }
        if let Loot::Request { reference, moves } = &l {
            if !st.admit(id, moves.len()) {
                st.more.remove(&id);
                st.partial.remove(&id);
                out.extend(st.shared.refuse(id, *reference, moves));
                continue;
            }
        }
        if !on {
            let Loot::Request { reference, moves } = l else { continue };
            match may_loot(sim, guests, id, reference, dead) {
                Ok(()) => private_moves(st, sim, id, reference, &moves),
                Err(why) => {
                    st.partial.remove(&id);
                    super::refused_by(checks, id, why, now);
                }
            }
            // It may have been sent before the guest heard "off": then it settles its
            // inventory. A take from its own copy it knows (`State::own_takes`) and keeps.
            out.extend(st.shared.refuse(id, reference, &moves));
            continue;
        }
        match l {
            Loot::Open { reference } => {
                match may_loot(sim, guests, id, reference, dead) {
                    Ok(()) => {
                        // Stock replaces this guest's private copy with the host's.
                        st.progress.retain(|&(guest, source, _), _| guest != id || source != reference);
                        out.extend(st.shared.open(&mut Inventories(&mut sim.world), id, reference));
                        info!("replication: player {} looks into {} {reference:#010X}: it sees the host's contents", id + 1, sim.ref_name(None, reference).as_deref().unwrap_or("?"));
                    }
                    Err(why) => {
                        super::refused_by(checks, id, why, now);
                        out.extend(st.shared.refuse_open(id, reference));
                    }
                }
            }
            Loot::Close { reference } => st.shared.close(id, reference),
            Loot::Request { reference, moves } => {
                let answer = match may_loot(sim, guests, id, reference, dead) {
                    Ok(()) => st.shared.request(&mut Inventories(&mut sim.world), id, reference, &moves, is_item),
                    Err(why) => {
                        super::refused_by(checks, id, why, now);
                        st.shared.refuse(id, reference, &moves)
                    }
                };
                note_moves(st, sim, id, reference, &answer);
                if answer.iter().any(|(_, l)| matches!(l, Loot::Result { moves, .. } if moves.iter().any(|m| m.2 != 0))) && !changed.contains(&reference) {
                    changed.push(reference);
                }
                out.extend(answer);
            }
            // The host's own messages: a guest's are dropped before they get here.
            Loot::Stock { .. } | Loot::Result { .. } | Loot::Delta { .. } | Loot::Refused { .. } => {}
        }
    }
    for reference in changed {
        if let Some(m) = active.as_deref_mut().and_then(|a| a.0.as_mut()).filter(|m| m.mode == Mode::Container(FormId(reference))) {
            if let Err(e) = m.refresh(&mut sim.world) {
                warn!("replication: the open container {reference:#010X} cannot be listed again: {e}");
            }
        }
    }
    // What the host's own play (or a script) took or put since the guests were last told.
    out.extend(st.shared.sweep(&mut Inventories(&mut sim.world)));
    out
}

/// A private stack is counted through the furthest unit any copy reached. Check stock
/// before remembering a cursor, so arbitrary item numbers cannot grow the map.
fn private_moves(st: &mut State, sim: &mut nvf_play::sim::SimState, guest: u8, source: u32, moves: &[wire::Move]) {
    let mut partial = st.partial.remove(&guest);
    for group in moves.chunk_by(|a, b| a.0 == b.0) {
        let item = group[0].0;
        let mut count = group.iter().map(|&(_, n)| n.saturating_neg().max(0)).sum::<i32>();
        if count == 0 {
            continue;
        }
        if let Some((r, b, n)) = partial.take() {
            if (r, b) == (source, item) {
                count = count.saturating_add(n);
            }
        }
        if group.len() == wire::MOVES_MAX {
            st.partial.insert(guest, (source, item, count));
            continue;
        }
        let held = sim.world.item_count(FormId(source), FormId(item)).unwrap_or(0);
        if held <= 0 {
            continue;
        }
        let through = if held == 1 {
            1
        } else {
            let n = st.progress.entry((guest, source, item)).or_default();
            *n = n.saturating_add(count).min(held);
            *n
        };
        st.story.push(Story::Took { guest, source, item, count: count.min(held), pickup: Pickup::Private(through) });
    }
}

/// Whether guest `id` may loot `reference` where it stands (`checks::loot`).
fn may_loot(sim: &nvf_play::sim::SimState, guests: &[(u8, Place, [f32; 3])], id: u8, reference: u32, dead: &dyn Fn(FormId) -> bool) -> checks::Verdict {
    let Some(&(_, place, feet)) = guests.iter().find(|g| g.0 == id) else { return Err(checks::why::LOOT_TARGET) };
    let guest = checks::Guest { space: super::space_of(place), feet };
    checks::loot(&checks::SimWorld { sim, combat: None, phys: None }, &guest, reference, dead(FormId(reference)))
}

/// Count and log what a request came to, and note what moved for the items' stories.
fn note_moves(st: &mut State, sim: &nvf_play::sim::SimState, id: u8, reference: u32, answer: &[Out]) {
    for (to, l) in answer {
        let Loot::Result { moves, .. } = l else { continue };
        if *to != id {
            continue;
        }
        // Walk backwards from the result's stock so even two moves of the same base
        // in one request see the quantity right after each grant.
        let start = st.story.len();
        let tail = st.more.remove(&id);
        let more = moves.len() == wire::MOVES_MAX && moves[0].1 == -1 && moves[1].1 == 1 - wire::COUNT_MAX
            && moves.iter().all(|m| m.0 == moves[0].0) && moves[2..].iter().all(|m| m.1 == -wire::COUNT_MAX);
        if more && (moves.iter().any(|m| m.2 < 0) || tail == Some((reference, moves[0].0))) {
            st.more.insert(id, (reference, moves[0].0));
        }
        let mut stock = BTreeMap::new();
        for &(base, asked, applied) in moves.iter().rev() {
            let what = sim.name(FormId(base));
            let what = what.as_deref().unwrap_or("?");
            let from = sim.ref_name(None, reference);
            let from = from.as_deref().unwrap_or("?");
            let verb = if asked < 0 { "took" } else { "put" };
            if applied != 0 {
                let held = stock.entry(base).or_insert_with(|| sim.world.peek(FormId(reference)).and_then(|s| s.inventory.as_ref()).map_or(0, |inv| inv.count(FormId(base))));
                if applied < 0 {
                    // Reverse order keeps the stock after the last step.
                    match st.story[start..].last_mut() {
                        Some(Story::Took { item, count, .. }) if *item == base => *count -= applied,
                        _ => st.story.push(Story::Took { guest: id, source: reference, item: base, count: -applied, pickup: Pickup::Shared(*held) }),
                    }
                } else {
                    st.story.push(Story::Put { source: reference, item: base, count: applied });
                }
                *held -= applied;
            }
            if applied == 0 {
                st.refused += 1;
                info!("replication: player {} {verb} {what} x{} {} {from} {reference:#010X}: refused ({})", id + 1, asked.abs(), if asked < 0 { "from" } else { "into" }, if asked < 0 { "gone, or not there" } else { "not accepted" });
            } else {
                st.applied += 1;
                info!("replication: player {} {verb} {what} x{} {} {from} {reference:#010X}{}", id + 1, applied.abs(), if asked < 0 { "from" } else { "into" }, if applied == asked { String::new() } else { format!(" (asked {})", asked.abs()) });
            }
        }
        st.story[start..].reverse();
        if let Some(Story::Took { item, count, pickup: Pickup::Shared(held), .. }) = st.story.get(start).copied() {
            let continued = tail == Some((reference, item)) && moves.first().is_some_and(|m| m.0 == item && m.2 < 0);
            if continued || more {
                st.story[start] = Story::Part { guest: id, source: reference, item, count, held, continued };
            }
        }
    }
}

/// Apply guest-side container/player fixes to `sim.world` and refresh an open container menu.
fn apply_fixes(st: &mut State, sim: &mut nvf_play::sim::SimState, mut active: Option<&mut ActiveMenu>, reply: Option<u32>, fixes: &[Fix]) {
    if fixes.is_empty() {
        return;
    }
    let mut touched: Vec<u32> = Vec::new();
    for f in fixes {
        match *f {
            Fix::Container { base, .. } | Fix::Player { base, .. } if is_clone_alias(FormId(base)) => continue,
            Fix::Container { reference, base, to } => {
                let (rf, b) = (FormId(reference), FormId(base));
                let have = sim.world.item_count(rf, b).unwrap_or(0);
                if to > have {
                    let _ = sim.world.add_item(rf, b, to - have);
                } else if to < have {
                    let _ = sim.world.remove_item(rf, b, have - to);
                }
                if !touched.contains(&reference) {
                    touched.push(reference);
                }
            }
            Fix::Player { base, delta } => {
                let b = FormId(base);
                if delta > 0 {
                    let _ = sim.world.add_item(FormId::PLAYER_REF, b, delta);
                } else if delta < 0 {
                    let back = sim.world.remove_item(FormId::PLAYER_REF, b, -delta).unwrap_or(0);
                    if let Some(reference) = reply {
                        st.guest.missing_take(reference, base, -delta - back);
                    }
                    info!("replication: the host refused a take of {} x{}: {back} given back", sim.name(b).as_deref().unwrap_or("?"), -delta);
                }
            }
        }
    }
    for reference in touched {
        let local = local_items(&mut sim.world, reference);
        st.guest.wrote(reference, &local);
        if let Some(m) = active.as_deref_mut().and_then(|a| a.0.as_mut()).filter(|m| m.mode == Mode::Container(FormId(reference))) {
            if let Err(e) = m.refresh(&mut sim.world) {
                warn!("replication: the open container {reference:#010X} cannot be listed again: {e}");
            }
        }
    }
}

fn guest_exchange(st: &mut State, sim: &mut nvf_play::sim::SimState, active: Option<&mut ActiveMenu>, on: bool, current: Option<u32>, inbox: Vec<(u8, Incoming)>) {
    let words = guest_tick(st, sim, active, on, current, inbox);
    st.queue(words);
}

/// Settle replies already delivered, including a refusal just before RelReset.
/// The last local edits have not gone out either. Never replay an accepted
/// request whose answer may have been lost with the stream [design].
pub(super) fn finish_stream(st: &mut State, sim: &mut nvf_play::sim::SimState, inbox: Vec<(u8, Incoming)>) {
    guest_exchange(st, sim, None, true, None, inbox);
    cancel_unsent(st, sim, None);
    st.out.remove(&None);
    st.host_restarted();
}

/// Only the unsent suffix is known to have moved nothing on the host.
/// Undo it even if Take All closed the menu and the watch is gone.
fn cancel_unsent(st: &mut State, sim: &mut nvf_play::sim::SimState, active: Option<&mut ActiveMenu>) {
    let Some(queue) = st.out.get_mut(&None) else { return };
    let mut edits = BTreeMap::new();
    let mut unasked = Vec::new();
    queue.retain(|pending| {
        if let Pending::Shared(Loot::Request { reference, moves }) = pending {
            unasked.push(Loot::Result { reference: *reference, moves: moves.iter().map(|&(base, delta)| (base, delta, 0)).collect() });
            for &(base, delta) in moves {
                *edits.entry((*reference, base)).or_insert(0i32) += delta;
            }
        }
        matches!(pending, Pending::Private(_))
    });
    let mut fixes = Vec::new();
    for ((reference, base), delta) in edits {
        if delta != 0 {
            let have = sim.world.item_count(FormId(reference), FormId(base)).unwrap_or(0);
            let to = st.guest.without_unsent(reference, base, delta, have);
            fixes.push(Fix::Container { reference, base, to });
            fixes.push(Fix::Player { base, delta: st.guest.pocket_undo(reference, base, delta) });
        }
    }
    apply_fixes(st, sim, active, None, &fixes);
    // No answer will come for these. They are undone above already.
    for word in &unasked {
        let _ = st.guest.hear(word);
    }
}

/// A guest: the host's switch and words, what its player did at the containers it has open.
fn guest_tick(st: &mut State, sim: &mut nvf_play::sim::SimState, mut active: Option<&mut ActiveMenu>, on: bool, current: Option<u32>, inbox: Vec<(u8, Incoming)>) -> Vec<Loot> {
    let mut out = Vec::new();
    if !on {
        // Close without reading private edits. Closed views keep pending asks
        // and accept only their player corrections, never new container stock.
        for reference in st.guest.open_ones().collect::<Vec<_>>() {
            let _ = st.guest.close(reference);
        }
    }
    // Another guest may have taken the same last item. Record our move before the
    // incoming delta overwrites the local copy, so the host can still refuse it.
    if on && !inbox.is_empty() {
        for reference in st.guest.open_ones().collect::<Vec<_>>() {
            out.extend(st.guest.frame(reference, &local_items(&mut sim.world, reference)));
        }
    }
    for (_, word) in inbox {
        let Incoming::Menu(ref l) = word else { continue };
        if st.own_take_refused(l) {
            info!("replication: the host refused a take this player made from its own copy, not from the shared one: it keeps the item");
            continue;
        }
        let fixes = st.guest.hear(l);
        let reply = match l {
            Loot::Result { reference, .. } => Some(*reference),
            _ => None,
        };
        apply_fixes(st, sim, active.as_deref_mut(), reply, &fixes);
    }
    if !on {
        cancel_unsent(st, sim, active);
        return out;
    }
    // Any refused open stays intact and read-only: revert local edits before reading/closing.
    for reference in st.guest.open_ones().collect::<Vec<_>>() {
        let local = local_items(&mut sim.world, reference);
        let revert = st.guest.revert_refused(reference, &local);
        apply_fixes(st, sim, active.as_deref_mut(), None, &revert);
    }
    out.extend(guest_reads(st, sim, current));
    out
}

fn shared_container(m: &nvf_play::menu::model::MenuModel) -> Option<u32> {
    match m.mode {
        Mode::Container(rf) if m.steal.is_none() && !m.companion_pack => Some(rf.0),
        _ => None,
    }
}

/// A guest's words to the host for this frame, in the order they go out: `current` is the
/// container whose menu is open (none: no container menu).
///
/// A container whose menu closed is read once more before its close is said: a Take All
/// takes the items and closes the menu in one frame, and a close said first would leave that
/// last take unread, the items in the guest's pockets and still in the host's container.
/// The host answers a request before it hears the close, and the answer is still heard
/// here after it (`nvf_coop::loot::Guest::close`).
fn guest_reads(st: &mut State, sim: &mut nvf_play::sim::SimState, current: Option<u32>) -> Vec<Loot> {
    let mut out = Vec::new();
    for reference in st.guest.open_ones().filter(|&r| Some(r) != current).collect::<Vec<_>>() {
        let local = local_items(&mut sim.world, reference);
        out.extend(st.guest.frame(reference, &local));
        out.extend(st.guest.close(reference));
    }
    if let Some(reference) = current.filter(|&r| !st.watching(r)) {
        let local = local_items(&mut sim.world, reference);
        let l = st.guest.open(reference, local);
        info!("replication: this player looks into {} {reference:#010X}: the host's contents are asked for", sim.ref_name(None, reference).as_deref().unwrap_or("?"));
        out.push(l);
    }
    // What the player did since the last read.
    for reference in st.guest.open_ones().collect::<Vec<_>>() {
        let local = local_items(&mut sim.world, reference);
        out.extend(st.guest.frame(reference, &local));
    }
    out
}

/// A guest, about to dress `reference` as the host has it: what its player did at the
/// container (if it is open) is queued before its local copy changes.
pub(super) fn flush(st: &mut State, sim: &mut nvf_play::sim::SimState, reference: u32) {
    if !st.watching(reference) {
        return;
    }
    let local = local_items(&mut sim.world, reference);
    let words = st.guest.frame(reference, &local);
    st.queue(words);
}

/// A guest, having dressed `reference`: the copy is taken as it is (a worn item added to it is
/// no put).
pub(super) fn resync(st: &mut State, sim: &mut nvf_play::sim::SimState, reference: u32) {
    if st.watching(reference) {
        let local = local_items(&mut sim.world, reference);
        st.guest.wrote(reference, &local);
    }
}

pub(super) fn before_leave_save(r: &mut replication::Repl, sim: &mut nvf_play::sim::SimState) {
    if r.loot.out.get(&None).is_some_and(|q| q.iter().any(|w| matches!(w, Pending::Shared(Loot::Request { .. })))) {
        r.finish_loot(sim);
    }
}

/// Counts for the replication readout: moves the host applied and refused.
pub(super) fn counts(st: &State) -> (u64, u64) {
    (st.applied, st.refused)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn the_row_is_off_without_settings_and_by_default() {
        assert!(!is_on(None));
        assert!(!is_on(Some(&LobbySettings::default())), "off until chosen");
        let mut l = LobbySettings::default();
        assert!(l.set_own(KEY, "1"));
        assert!(is_on(Some(&l)), "a host or a game in no session: its own row");
        l.set_host(Some(vec![(KEY.into(), "0".into())]));
        assert!(!is_on(Some(&l)), "a guest follows the host, not its own row");
        l.set_host(Some(vec![(KEY.into(), "1".into())]));
        assert!(is_on(Some(&l)));
        l.set_host(Some(Vec::new()));
        assert!(!is_on(Some(&l)), "before the host's word: its defaults");
    }

    #[test]
    fn a_living_companions_menu_is_left_to_the_companion_exchange() {
        let mut sim = host_world();
        let mut st = State::default();
        let mut menu = nvf_play::menu::model::MenuModel::open_container(&mut sim.world, FormId(NPC_BODY)).unwrap();
        menu.companion_pack = true;
        assert!(guest_reads(&mut st, &mut sim, shared_container(&menu)).is_empty());
        menu.companion_pack = false;
        assert_eq!(guest_reads(&mut st, &mut sim, shared_container(&menu)), [Loot::Open { reference: NPC_BODY }]);
    }

    use fnv_sim::forms::{ActorBase, BaseData, BaseForm, Container, Item, ItemKind};

    const CELL: u32 = 0x0010_C000;
    const CAN: u32 = 0x0010_0001;
    pub(in crate::coop) const NPC_BODY: u32 = 0x0010_0002;
    const ANIMAL_BODY: u32 = 0x0010_0003;
    pub(in crate::coop) const CAPS: u32 = 0x0000_000F;
    const STIMPAK: u32 = 0x0001_5169;

    fn base(id: u32, sig: &[u8; 4], data: BaseData) -> BaseForm {
        BaseForm { id: FormId(id), sig: *sig, edid: None, name: None, script: None, prompt: None, voice_filter: false, data }
    }

    fn item() -> BaseData {
        BaseData::Item(Item { kind: ItemKind::Misc, value: Some(1), money: None, auto_worth: None, weight: Some(0.5), slots: None, projectile: None, health: None, non_playable: false, cant_drop: false, armor_class: Default::default(), power_armor: false, armor_dr: None, armor_dt: None, weapon_damage: None, weight_mods: [0.0; 3], drawable: false, not_for_npcs: false, thrown: false, quest_item: false, icon: None, placed_count: None, teaches: None, cant_be_taken: false, modulates_voice: false, weapon_traits: None })
    }

    fn placed(id: u32, sig: &[u8; 4], base: u32, pos: [f32; 3]) -> fnv_sim::refs::PlacedRef {
        fnv_sim::refs::PlacedRef {
            id: FormId(id), sig: *sig, edid: None, base: FormId(base), cell: Some(FormId(CELL)), stored_in: None, plugin: 0, flags: 0,
            in_persistent_group: false, pos, rot: [0.0; 3], scale: None, count: None, ammo: None,
            health: None, owner: None, lock: None, teleport: None, enable_parent: None, linked: None,
            patrol_idle: None, patrol_topic: None, merchant_container: None, marker_reputation: None,
            open_by_default: false, primitive: None, activate_parents: Vec::new(), parent_activate_only: false, ignored_by_sandbox: false,
            prompt: None, radiation: None, radius: None, encounter_zone: None, level_modifier: None, map_marker: None, radio: None,
        }
    }

    /// The host's world: a container, an NPC's body and an animal's body, each holding some
    /// caps and a stimpak.
    pub(in crate::coop) fn host_world() -> nvf_play::sim::SimState {
        let mut forms = fnv_sim::forms::FormStore::default();
        for (id, sig, data) in [
            (FormId::PLAYER_BASE.0, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
            (CAPS, b"MISC", item()),
            (STIMPAK, b"ALCH", item()),
            (0x0020_0001, b"CONT", BaseData::Container(Container { respawns: false, entries: Vec::new() })),
            (0x0020_0002, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
            (0x0020_0003, b"CREA", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })),
        ] {
            let mut form = base(id, sig, data);
            form.name = Some(format!("Test {id}"));
            forms.bases.insert(FormId(id), form);
            forms.sigs.insert(FormId(id), *sig);
        }
        forms.bases.insert(FormId::PLAYER_BASE, base(FormId::PLAYER_BASE.0, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })));
        forms.sigs.insert(FormId::PLAYER_BASE, *b"NPC_");
        let mut refs = fnv_sim::RefTable::default();
        for p in [placed(CAN, b"REFR", 0x0020_0001, [100.0, 0.0, 0.0]), placed(NPC_BODY, b"ACHR", 0x0020_0002, [150.0, 0.0, 0.0]), placed(ANIMAL_BODY, b"ACRE", 0x0020_0003, [200.0, 0.0, 0.0])] {
            refs.refs.insert(p.id, p);
        }
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::new(refs)));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        for r in [CAN, NPC_BODY, ANIMAL_BODY] {
            sim.world.add_item(FormId(r), FormId(CAPS), 100).unwrap();
            sim.world.add_item(FormId(r), FormId(STIMPAK), 2).unwrap();
        }
        sim
    }

    #[test]
    fn refusing_a_take_and_its_return_cannot_create_a_refund() {
        for current in [Some(CAN), None] {
            let (mut st, mut sim) = (State::default(), host_world());
            let player = FormId::PLAYER_REF;
            let (source, item) = (FormId(CAN), FormId(CAPS));
            guest_exchange(&mut st, &mut sim, None, true, Some(CAN), vec![]);
            sim.world.transfer(source, player, item, 1).unwrap();
            guest_exchange(&mut st, &mut sim, None, true, Some(CAN), vec![]);
            sim.world.transfer(player, source, item, 1).unwrap();
            guest_exchange(&mut st, &mut sim, None, true, current, vec![]);
            st.retry(|_, _| true);
            for asked in [-1, 1] {
                let result = Loot::Result { reference: CAN, moves: vec![(CAPS, asked, 0)] };
                guest_exchange(&mut st, &mut sim, None, true, current, menus(vec![(0, result)]));
            }
            assert_eq!(sim.world.item_count(player, item).unwrap(), 0);
            assert_eq!(sim.world.item_count(source, item).unwrap(), 100);
        }
    }

    #[test]
    fn shared_loot_leaves_temporary_items_in_their_own_game() {
        let mut sim = host_world();
        let alias = 0x00FE_0018;
        sim.forms.upsert_runtime_base(base(alias, b"MISC", item()));
        sim.world.add_item(FormId(CAN), FormId(alias), 1).unwrap();
        assert!(!local_items(&mut sim.world, CAN).contains_key(&alias));
        apply_fixes(&mut State::default(), &mut sim, None, None, &[
            Fix::Container { reference: CAN, base: alias, to: 3 },
            Fix::Player { base: alias, delta: 2 },
        ]);
        assert_eq!(sim.world.item_count(FormId(CAN), FormId(alias)).unwrap(), 1);
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(alias)).unwrap(), 0);
    }

    fn held(sim: &mut nvf_play::sim::SimState, r: u32) -> BTreeMap<u32, i32> {
        local_items(&mut sim.world, r)
    }

    /// What the host does with `inbox` (guest id, message) with the guests standing at the origin.
    fn decide(st: &mut State, sim: &mut nvf_play::sim::SimState, on: bool, inbox: Vec<(u8, Loot)>) -> Vec<Out> {
        let place = Place::Interior(CELL);
        let guests = [(0u8, place, [0.0; 3]), (1, place, [0.0; 3])];
        let dead = |x: FormId| x.0 == NPC_BODY || x.0 == ANIMAL_BODY;
        host_decide(st, &mut checks::HostChecks::default(), &guests, sim, None, &dead, on, menus(inbox), 0.0)
    }

    fn menus(inbox: Vec<(u8, Loot)>) -> Vec<(u8, Incoming)> {
        inbox.into_iter().map(|(id, l)| (id, Incoming::Menu(l))).collect()
    }

    fn results_to(out: &[Out], guest: u8) -> Vec<(u32, i32, i32)> {
        out.iter().filter_map(|(g, l)| match l { Loot::Result { moves, .. } if *g == guest => Some(moves.clone()), _ => None }).flatten().collect()
    }

    fn deltas_to(out: &[Out], guest: u8) -> Vec<(u32, i32)> {
        out.iter().filter_map(|(g, l)| match l { Loot::Delta { moves, .. } if *g == guest => Some(moves.clone()), _ => None }).flatten().collect()
    }

    /// Shared loot on, each kind of holder (a container, an NPC's body, an animal's body): a
    /// guest opening it is told the host's contents, what one takes is gone for the other, what
    /// one puts in is there for the other.
    #[test]
    fn on_a_container_a_body_and_an_animal_are_one_copy_for_every_player() {
        for holder in [CAN, NPC_BODY, ANIMAL_BODY] {
            let mut sim = host_world();
            let mut st = State::default();
            let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: holder }), (1, Loot::Open { reference: holder })]);
            let stock = |g: u8| out.iter().rev().find_map(|(to, l)| match l { Loot::Stock { items, .. } if *to == g => Some(items.clone()), _ => None });
            assert_eq!(stock(0), Some(vec![(CAPS, 100), (STIMPAK, 2)]), "{holder:#x}: the host's contents");
            assert_eq!(stock(1), Some(vec![(CAPS, 100), (STIMPAK, 2)]));
            // Guest 0 takes 60 caps and a stimpak: the host's copy holds the rest, guest 1 is told.
            let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: holder, moves: vec![(CAPS, -60), (STIMPAK, -1)] })]);
            assert_eq!(results_to(&out, 0), vec![(CAPS, -60, -60), (STIMPAK, -1, -1)], "{holder:#x}");
            assert_eq!(held(&mut sim, holder), BTreeMap::from([(CAPS, 40), (STIMPAK, 1)]));
            assert_eq!(deltas_to(&out, 1), vec![(CAPS, -60), (STIMPAK, -1)], "the other player's open menu follows");
            // Guest 1 asks for 60 more caps: only 40 are left, it gets those, and the host's copy is empty of them.
            let out = decide(&mut st, &mut sim, true, vec![(1, Loot::Request { reference: holder, moves: vec![(CAPS, -60)] })]);
            assert_eq!(results_to(&out, 1), vec![(CAPS, -60, -40)], "applied for what was there");
            assert_eq!(held(&mut sim, holder).get(&CAPS), None);
            // Guest 1 puts a stimpak in: it is there for guest 0, and the host's copy has it.
            let out = decide(&mut st, &mut sim, true, vec![(1, Loot::Request { reference: holder, moves: vec![(STIMPAK, 1)] })]);
            assert_eq!(results_to(&out, 1), vec![(STIMPAK, 1, 1)]);
            assert!(deltas_to(&out, 0).contains(&(STIMPAK, 1)), "guest 0 sees the put");
            assert_eq!(held(&mut sim, holder).get(&STIMPAK), Some(&2));
        }
    }

    /// Two players taking the last item: the first request gets it, the second is applied for
    /// nothing (its own game gives the item back).
    #[test]
    fn two_players_taking_the_last_item_one_gets_it() {
        let mut sim = host_world();
        let mut st = State::default();
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN }), (1, Loot::Open { reference: CAN })]);
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, -100)] }), (1, Loot::Request { reference: CAN, moves: vec![(CAPS, -100)] })]);
        assert_eq!(results_to(&out, 0), vec![(CAPS, -100, -100)]);
        assert_eq!(results_to(&out, 1), vec![(CAPS, -100, 0)], "gone: refused for the second");
        assert_eq!(held(&mut sim, CAN).get(&CAPS), None, "nothing doubled, nothing lost");
    }

    /// Off: opens are ignored and in-flight moves refused without changing the host.
    #[test]
    fn off_nothing_is_shared_and_outstanding_requests_are_refused() {
        let mut sim = host_world();
        let mut st = State::default();
        let out = decide(&mut st, &mut sim, false, vec![(0, Loot::Open { reference: CAN }), (0, Loot::Request { reference: CAN, moves: vec![(CAPS, -100)] })]);
        assert_eq!(out, vec![(0, Loot::Result { reference: CAN, moves: vec![(CAPS, -100, 0)] })]);
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&100));
        assert!(st.shared.watched().next().is_none());
        // On, then off again: the views end.
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        assert!(st.shared.watched().next().is_some());
        decide(&mut st, &mut sim, false, vec![]);
        assert!(st.shared.watched().next().is_none());
    }

    /// Off, a guest's take out of a container it told the host about: noted for the item's
    /// story, with nothing moved (the answer says so); a put is not heard.
    #[test]
    fn off_a_guests_take_is_noted_for_its_story_and_moves_nothing() {
        for holder in [CAN, NPC_BODY, ANIMAL_BODY] {
            let mut sim = host_world();
            let mut st = State::default();
            let out = decide(&mut st, &mut sim, false, vec![(1, Loot::Request { reference: holder, moves: vec![(STIMPAK, -1), (CAPS, 5)] })]);
            assert_eq!(results_to(&out, 1), vec![(STIMPAK, -1, 0), (CAPS, 5, 0)]);
            assert_eq!(st.story, vec![Story::Took { guest: 1, source: holder, item: STIMPAK, count: 1, pickup: Pickup::Private(1) }], "{holder:#x}");
            assert_eq!(held(&mut sim, holder), BTreeMap::from([(CAPS, 100), (STIMPAK, 2)]), "the host's copy is untouched");
        }
    }

    /// Off, a take the host's world does not allow is refused and counted as a refusal, and
    /// nothing is noted: too far away, a living NPC, a guest the host does not know.
    #[test]
    fn off_a_take_out_of_reach_or_from_the_living_notes_no_story() {
        let mut sim = host_world();
        let place = Place::Interior(CELL);
        let ask = |reference: u32| vec![(0u8, Loot::Request { reference, moves: vec![(STIMPAK, -1)] })];
        let (near, far) = ([(0u8, place, [0.0; 3])], [(0u8, place, [5000.0, 0.0, 0.0])]);
        for (guests, reference, dead) in [(&far[..], CAN, true), (&near[..], NPC_BODY, false), (&near[..0], CAN, true), (&near[..], 0x0010_9999, true)] {
            let mut st = State::default();
            let mut checks = checks::HostChecks::default();
            let out = host_decide(&mut st, &mut checks, guests, &mut sim, None, &|_| dead, false, menus(ask(reference)), 0.0);
            assert_eq!(out, vec![(0, Loot::Result { reference, moves: vec![(STIMPAK, -1, 0)] })]);
            assert!(st.story.is_empty(), "{reference:#x}");
            assert!(!checks.refused.is_empty(), "{reference:#x}: the refusal is counted");
        }
    }

    /// On, each take and put the host applied is noted once, as much as it applied.
    #[test]
    fn on_what_the_host_applied_is_noted_once_for_the_items_stories() {
        let mut sim = host_world();
        let mut st = State::default();
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN }), (1, Loot::Open { reference: CAN })]);
        let ask = |n: i32| Loot::Request { reference: CAN, moves: vec![(STIMPAK, n)] };
        decide(&mut st, &mut sim, true, vec![(0, ask(-2)), (1, ask(-2)), (0, ask(1))]);
        assert_eq!(
            st.story,
            vec![Story::Took { guest: 0, source: CAN, item: STIMPAK, count: 2, pickup: Pickup::Shared(0) }, Story::Put { source: CAN, item: STIMPAK, count: 1 }],
            "the second player's take came too late"
        );
    }

    #[test]
    fn off_only_receipts_count_even_if_a_script_emptied_the_holder() {
        let mut sim = host_world();
        let mut st = State::default();
        let story = |item: FormId| item.0 == STIMPAK;
        let mut menu = nvf_play::menu::model::MenuModel::open_container(&mut sim.world, FormId(CAN)).unwrap();
        // The activation removed the story item. The player took everything left.
        sim.world.remove_item(FormId(CAN), FormId(STIMPAK), 2).unwrap();
        menu.refresh(&mut sim.world).unwrap();
        let result = menu.apply(&mut sim.world, nvf_play::menu::model::Command::TakeAll);
        assert!(result.close);
        assert_eq!(result.taken, vec![(FormId(CAPS), 100)]);
        let receipt = ItemsTaken { container: FormId(CAN), items: result.taken };
        assert!(story_takes(&mut st, &receipt, &story).is_empty());
        assert!(st.own_takes.is_empty());
    }

    #[test]
    fn quick_loot_without_a_menu_shares_the_body_only_when_on() {
        let mut script = nvf_play::script::fixtures::over_plugins(&[]);
        let rt = script.rt.as_mut().unwrap();
        for (kind, holder) in [(Kind::Body, NPC_BODY), (Kind::Container, CAN)] {
            let (mut guest, mut host) = (host_world(), host_world());
            let (mut gs, mut hs) = (State::default(), State::default());
            let mut quick = nvf_play::quick_loot::fixture(&mut guest, rt, FormId(holder), kind);
            let current = open_container(None, Some(&quick));
            let opened = guest_tick(&mut gs, &mut guest, None, true, current, vec![]);
            assert_eq!(opened, vec![Loot::Open { reference: holder }]);
            let stock = decide(&mut hs, &mut host, true, vec![(0, opened[0].clone()), (1, opened[0].clone())]);
            let own = menus(stock.into_iter().filter(|(to, _)| *to == 0).collect());
            assert!(guest_tick(&mut gs, &mut guest, None, true, current, own).is_empty());
            let shown = quick.shown.as_mut().unwrap();
            let result = shown.model.apply(&mut guest.world, nvf_play::menu::model::Command::TakeAll);
            let receipt = ItemsTaken { container: shown.holder, items: result.taken };
            let said = guest_tick(&mut gs, &mut guest, None, true, open_container(None, Some(&quick)), vec![]);
            let out = decide(&mut hs, &mut host, true, said.into_iter().map(|l| (0, l)).collect());
            assert_eq!(deltas_to(&out, 1), vec![(CAPS, -100), (STIMPAK, -2)]);
            assert!(held(&mut host, holder).is_empty());
            // The same Take All with private copies reports only the story item.
            assert!(guest_tick(&mut gs, &mut guest, None, false, current, vec![]).is_empty());
            assert!(!gs.watching(holder));
            let private = story_takes(&mut gs, &receipt, &|b| b.0 == STIMPAK);
            assert_eq!(private, vec![Loot::Request { reference: holder, moves: vec![(STIMPAK, -2)] }]);
            let mut host = host_world();
            decide(&mut hs, &mut host, false, vec![(0, private[0].clone())]);
            assert_eq!(held(&mut host, holder).get(&STIMPAK), Some(&2));
            quick.shown.as_mut().unwrap().kind = Kind::Pocket;
            assert_eq!(open_container(None, Some(&quick)), None);
        }
    }

    #[test]
    fn a_container_empty_in_this_game_only_is_asked_for_and_filled() {
        let mut script = nvf_play::script::fixtures::over_plugins(&[]);
        let (mut guest, mut host) = (host_world(), host_world());
        let (mut gs, mut hs) = (State::default(), State::default());
        let full = held(&mut host, CAN);
        assert!(!full.is_empty());
        let mut quick = nvf_play::quick_loot::fixture(&mut guest, script.rt.as_mut().unwrap(), FormId(CAN), Kind::Container);
        for (&base, &n) in &full {
            guest.world.remove_item(FormId(CAN), FormId(base), n).unwrap();
        }
        // No list on it, only the prompt.
        quick.shown = None;
        assert_eq!(open_container(None, Some(&quick)), None);
        quick.empty_in = Some(FormId(CAN));
        let current = open_container(None, Some(&quick));
        let asked = guest_tick(&mut gs, &mut guest, None, true, current, vec![]);
        assert_eq!(asked, vec![Loot::Open { reference: CAN }]);
        let stock = decide(&mut hs, &mut host, true, vec![(0, asked[0].clone())]);
        assert!(guest_tick(&mut gs, &mut guest, None, true, current, menus(stock)).is_empty());
        assert_eq!(held(&mut guest, CAN), full);
        assert_eq!(held(&mut host, CAN), full);
        // Private copies are not asked for.
        assert!(guest_tick(&mut State::default(), &mut guest, None, false, current, vec![]).is_empty());
    }

    use nvf_coop::rel::{MAX_UNACKED, Reliable};

    fn full_stream() -> Reliable {
        let mut rel = Reliable::new();
        for _ in 0..MAX_UNACKED {
            assert!(rel.push(vec![0]));
        }
        rel
    }

    fn sent(rel: &mut Reliable) -> Vec<Loot> {
        rel.frames(std::time::Instant::now(), 16).into_iter()
            .flat_map(|frame| frame.items)
            .map(|item| wire::unpack_loot(&item).unwrap()).collect()
    }

    #[test]
    fn looking_across_bodies_with_a_blocked_stream_keeps_only_the_current_open() {
        let (mut st, mut sim) = (State::default(), host_world());
        for holder in [CAN, NPC_BODY].into_iter().cycle().take(200) {
            guest_exchange(&mut st, &mut sim, None, true, Some(holder), vec![]);
            st.retry(|_, _| false);
            assert_eq!(st.out[&None].len(), 1);
        }
        let mut rel = Reliable::new();
        st.retry(|_, bytes| rel.push(bytes));
        assert_eq!(sent(&mut rel), [Loot::Open { reference: NPC_BODY }]);
        guest_exchange(&mut st, &mut sim, None, true, None, vec![]);
        assert!(matches!(st.out[&None].front(), Some(Pending::Shared(Loot::Close { reference: NPC_BODY }))));
    }

    #[test]
    fn loot_retry_does_not_drain_a_backlog_in_one_tick() {
        let mut st = State::default();
        st.queue((1..=21).map(|reference| Loot::Open { reference }).collect());
        let mut rel = full_stream();
        st.retry(|_, bytes| rel.push(bytes));
        rel.acked(MAX_UNACKED as u32);
        st.retry(|_, bytes| rel.push(bytes));
        assert_eq!(rel.pending(), 10);
        assert_eq!(st.out[&None].len(), 11);
    }

    #[test]
    fn loot_retry_paces_the_guest_after_a_full_stream() {
        use nvf_coop::guard::{Guard, Verdict};
        use std::time::{Duration, Instant};
        let mut st = State::default();
        let private = Loot::Request { reference: CAN, moves: vec![(CAPS, -1)] };
        st.out.entry(None).or_default().push_back(Pending::Private(private.clone()));
        let mut expected = vec![private];
        expected.extend((1..=8).flat_map(|reference| [
            Loot::Open { reference },
            Loot::Request { reference, moves: vec![(CAPS, -1)] },
            Loot::Close { reference },
        ]));
        st.queue(expected[1..].to_vec());
        let mut rel = full_stream();
        st.retry(|_, bytes| rel.push(bytes));
        let start = Instant::now();
        rel.acked(MAX_UNACKED as u32);
        let mut guard = Guard::default();
        nvf_coop::world::add_world_rules(&mut |k, r| guard.add_rule(k, r));
        let mut got = Vec::new();
        for step in 0..=15 {
            let now = start + Duration::from_millis(step * 125);
            // Multiple drains at the same instant must share the same credit.
            for _ in 0..2 {
                st.retry_at(now, |to, bytes| {
                    assert_eq!(to, None);
                    assert_eq!(guard.admit_item(1, &bytes, now), Verdict::Accept);
                    got.push(wire::unpack_loot(&bytes).unwrap());
                    rel.push(bytes)
                });
            }
            assert_eq!(got.len(), 10 + step as usize);
        }
        assert_eq!(got, expected);
        assert!(st.out.is_empty());
        // Even a large host batch goes at once.
        st.answers(vec![(1, Loot::Refused { reference: CAN }); 25]);
        st.retry_at(start + Duration::from_secs(2), |to, _| to == Some(1));
        assert!(st.out.is_empty());
    }

    /// A guest back from a load looks at the container it saved beside while its loading screen
    /// is still up: not asked until the screen is gone, and asked once more if that was refused.
    #[test]
    fn a_look_behind_a_loading_screen_waits_and_a_refused_one_is_asked_once_more() {
        let (mut st, mut sim, mut arrived) = (State::default(), host_world(), None);
        let open = vec![Loot::Open { reference: CAN }];
        let mut look = |st: &mut State, loading, now, said| {
            let current = after_loading(st, &mut arrived, loading, now, Some(CAN));
            guest_tick(st, &mut sim, None, true, current, menus(said))
        };
        let refused = || vec![(0, Loot::Refused { reference: CAN })];
        assert!(look(&mut st, true, 1.0, vec![]).is_empty(), "the host has no place for this player");
        assert_eq!(look(&mut st, false, 1.1, vec![]), open);
        assert!(look(&mut st, false, 1.2, refused()).is_empty());
        assert!(look(&mut st, false, 2.1, vec![]).is_empty(), "closed here; a refused look needs no close there");
        assert_eq!(look(&mut st, false, 2.2, vec![]), open);
        assert!(look(&mut st, false, 2.3, refused()).is_empty());
        assert!(look(&mut st, false, 9.0, vec![]).is_empty(), "refused again: it stays so");
        assert!(st.guest.refused(CAN));
    }

    #[test]
    fn quick_loot_retries_the_unsent_suffix_after_an_ack_without_a_reset() {
        for dressing in [false, true] {
            retry_quick_take(dressing);
        }
    }

    fn retry_quick_take(dressing: bool) {
        let (mut guest, mut host) = (host_world(), host_world());
        let (mut gs, mut hs) = (State::default(), State::default());
        let mut script = nvf_play::script::fixtures::over_plugins(&[]);
        let mut quick = nvf_play::quick_loot::fixture(&mut guest, script.rt.as_mut().unwrap(), FormId(NPC_BODY), Kind::Body);
        let current = open_container(None, Some(&quick));
        let mut rel = full_stream();
        guest_exchange(&mut gs, &mut guest, None, true, current, vec![]);
        gs.retry(|_, bytes| rel.push(bytes));
        rel.acked(MAX_UNACKED as u32);
        guest_exchange(&mut gs, &mut guest, None, true, current, vec![]);
        gs.retry(|_, bytes| rel.push(bytes));
        let open = sent(&mut rel);
        assert_eq!(open, [Loot::Open { reference: NPC_BODY }]);
        let stock = decide(&mut hs, &mut host, true, vec![(1, open[0].clone())]);
        guest_exchange(&mut gs, &mut guest, None, true, current, menus(stock));

        // A Look can read the take early. The list closes in this frame.
        let result = quick.shown.as_mut().unwrap().model.apply(&mut guest.world, nvf_play::menu::model::Command::TakeAll);
        assert!(!result.taken.is_empty());
        if dressing {
            flush(&mut gs, &mut guest, NPC_BODY);
            resync(&mut gs, &mut guest, NPC_BODY);
        }
        guest_exchange(&mut gs, &mut guest, None, true, None, vec![]);
        for _ in 1..MAX_UNACKED {
            assert!(rel.push(vec![0]));
        }
        gs.retry(|_, bytes| rel.push(bytes));
        // Only the request fits. Neither a second attempt nor the next frame
        // can enqueue that request again while the close is waiting.
        rel.acked(MAX_UNACKED as u32 + 1);
        gs.retry(|_, bytes| rel.push(bytes));
        assert_eq!(rel.pending(), MAX_UNACKED);
        gs.retry(|_, bytes| rel.push(bytes));
        rel.acked(2 * MAX_UNACKED as u32);
        guest_exchange(&mut gs, &mut guest, None, true, None, vec![]);
        gs.retry(|_, bytes| rel.push(bytes));
        gs.retry(|_, bytes| rel.push(bytes));
        let words = sent(&mut rel);
        assert_eq!(words, [
            Loot::Request { reference: NPC_BODY, moves: vec![(CAPS, -100), (STIMPAK, -2)] },
            Loot::Close { reference: NPC_BODY },
        ]);
        let replies = decide(&mut hs, &mut host, true, words.into_iter().map(|l| (1, l)).collect());
        assert_eq!(results_to(&replies, 1), [(CAPS, -100, -100), (STIMPAK, -2, -2)]);
        assert!(held(&mut host, NPC_BODY).is_empty());
        assert!(!hs.shared.watching(1, NPC_BODY));
        guest_exchange(&mut gs, &mut guest, None, true, None, menus(replies));
        assert!(!gs.guest.knows(NPC_BODY));
    }

    #[test]
    fn a_blocked_reply_stays_in_order_and_does_not_delay_another_guest() {
        let (mut st, mut host) = (State::default(), host_world());
        let open = Loot::Open { reference: CAN };
        let take = Loot::Request { reference: CAN, moves: vec![(STIMPAK, -2)] };
        let mut blocked = full_stream();
        let mut other = Reliable::new();
        for batch in [vec![(0, open.clone()), (1, open)], vec![(1, take.clone()), (0, take)]] {
            let replies = decide(&mut st, &mut host, true, batch);
            st.answers(replies);
            st.retry(|to, bytes| if to == Some(0) { blocked.push(bytes) } else { other.push(bytes) });
        }
        assert!(matches!(&sent(&mut other)[..], [Loot::Stock { .. }, Loot::Result { .. }]));
        blocked.acked(MAX_UNACKED as u32);
        st.retry(|to, bytes| {
            assert_eq!(to, Some(0));
            blocked.push(bytes)
        });
        let replies = sent(&mut blocked);
        assert!(matches!(&replies[..], [Loot::Stock { .. }, Loot::Delta { .. }, Loot::Result { .. }]));
        assert_eq!(replies[2], Loot::Result { reference: CAN, moves: vec![(STIMPAK, -2, 0)] });
        assert!(st.out.is_empty());
    }

    #[test]
    fn a_leave_save_excludes_a_take_all_that_never_entered_the_stream() {
        use nvf_play::save;
        let mut coop = Coop::new(String::new());
        coop.leaving = leave::Leaving::Left { since: 0.0, asked: false };
        let mut sim = host_world();
        let st = &mut coop.repl.loot;
        guest_exchange(st, &mut sim, None, true, Some(CAN), vec![]);
        let mut menu = nvf_play::menu::model::MenuModel::open_container(&mut sim.world, FormId(CAN)).unwrap();
        assert!(menu.apply(&mut sim.world, nvf_play::menu::model::Command::TakeAll).close);
        guest_exchange(st, &mut sim, None, true, None, vec![]);
        let mut full = full_stream();
        st.retry(|_, bytes| full.push(bytes));
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(CAPS)).unwrap(), 100);
        let mut app = App::new();
        app.insert_resource(coop).insert_resource(sim)
            .init_resource::<Time<Real>>().init_resource::<HoldLeave>()
            .add_message::<save::LoadRequest>().add_message::<nvf_play::pause::MainMenuRequest>()
            .add_message::<save::SaveRequest>().add_message::<save::SaveDone>()
            .add_systems(Update, leave::guest_leaves);
        app.update();
        assert!(app.world().contains_resource::<save::LeaveSave>());
        let mut sim = app.world_mut().resource_mut::<SimState>();
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(CAPS)).unwrap(), 0);
        assert_eq!(held(&mut sim, CAN)[&CAPS], 100);
    }

    #[test]
    fn reset_cancels_only_unsent_moves_and_settles_delivered_refusals() {
        for accepted in [false, true] {
            let (mut st, mut sim) = (State::default(), host_world());
            guest_exchange(&mut st, &mut sim, None, true, Some(CAN), vec![]);
            let mut rel = Reliable::new();
            st.retry(|_, bytes| rel.push(bytes));
            let mut menu = nvf_play::menu::model::MenuModel::open_container(&mut sim.world, FormId(CAN)).unwrap();
            assert!(menu.apply(&mut sim.world, nvf_play::menu::model::Command::TakeAll).close);
            guest_exchange(&mut st, &mut sim, None, true, None, vec![]);
            let mut rel = full_stream();
            if accepted {
                rel.acked(1);
            }
            st.retry(|_, bytes| rel.push(bytes));
            // The host refused the caps and granted the other stack. The close
            // is still waiting. An entirely unsent take has no answer.
            let answers = if accepted {
                menus(vec![(0, Loot::Result { reference: CAN, moves: vec![(CAPS, -100, 0), (STIMPAK, -2, -2)] })])
            } else {
                vec![]
            };
            finish_stream(&mut st, &mut sim, answers);
            assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(CAPS)).unwrap(), 0);
            assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(STIMPAK)).unwrap(), if accepted { 2 } else { 0 });
            assert!(!st.guest.knows(CAN));
            guest_exchange(&mut st, &mut sim, None, true, Some(CAN), vec![]);
            let mut fresh = Reliable::new();
            st.retry(|_, bytes| fresh.push(bytes));
            assert_eq!(sent(&mut fresh), [Loot::Open { reference: CAN }]);
        }
    }

    #[test]
    fn a_stream_boundary_retires_queued_and_same_frame_answers_only_for_that_slot() {
        let (mut st, mut sim) = (State::default(), host_world());
        let open = Loot::Open { reference: CAN };
        let answers = decide(&mut st, &mut sim, true, vec![(0, open.clone()), (1, open.clone())]);
        st.answers(answers);
        let mut full = full_stream();
        st.retry(|_, bytes| full.push(bytes));
        let place = Place::Interior(CELL);
        let guests = [(0, place, [0.0; 3]), (1, place, [0.0; 3])];
        let answers = host_decide(&mut st, &mut checks::HostChecks::default(), &guests, &mut sim, None, &|_| false, true, vec![
            (1, Incoming::Menu(open)), (1, Incoming::Restart),
            (1, Incoming::Menu(Loot::Open { reference: NPC_BODY })),
        ], 0.0);
        st.answers(answers);
        let mut words = Vec::new();
        st.retry(|to, bytes| {
            words.push((to.unwrap(), wire::unpack_loot(&bytes).unwrap()));
            true
        });
        assert!(matches!(&words[..], [
            (0, Loot::Stock { reference: CAN, .. }),
            (1, Loot::Refused { reference: NPC_BODY }),
        ]));
        assert!(!st.shared.watching(1, CAN));
        assert!(st.shared.watching(0, CAN));
    }

    #[test]
    fn a_simultaneous_take_is_still_asked_when_the_other_guests_delta_arrives() {
        let (mut guest, mut host) = (host_world(), host_world());
        let (mut gs, mut hs) = (State::default(), State::default());
        let open = guest_tick(&mut gs, &mut guest, None, true, Some(CAN), vec![]);
        let stock = decide(&mut hs, &mut host, true, vec![(0, open[0].clone()), (1, open[0].clone())]);
        let own = menus(stock.into_iter().filter(|(to, _)| *to == 0).collect());
        assert!(guest_tick(&mut gs, &mut guest, None, true, Some(CAN), own).is_empty());
        let take = Loot::Request { reference: CAN, moves: vec![(STIMPAK, -2)] };
        let first = decide(&mut hs, &mut host, true, vec![(1, take.clone())]);
        let delta = menus(first.into_iter().filter(|(to, _)| *to == 0).collect());
        guest.world.remove_item(FormId(CAN), FormId(STIMPAK), 2).unwrap();
        guest.world.add_item(FormId::PLAYER_REF, FormId(STIMPAK), 2).unwrap();
        let said = guest_tick(&mut gs, &mut guest, None, true, Some(CAN), delta);
        assert_eq!(said, vec![take]);
        let refused = decide(&mut hs, &mut host, true, vec![(0, said[0].clone())]);
        assert_eq!(results_to(&refused, 0), vec![(STIMPAK, -2, 0)]);
        assert!(guest_tick(&mut gs, &mut guest, None, true, Some(CAN), menus(refused)).is_empty());
        assert_eq!(guest.world.item_count(FormId::PLAYER_REF, FormId(STIMPAK)).unwrap(), 0);
    }

    #[test]
    fn a_private_refusal_after_receipt_eviction_cannot_spend_a_players_item() {
        let (mut st, mut sim) = (State::default(), host_world());
        let receipt = ItemsTaken { container: FormId(CAN), items: vec![(FormId(STIMPAK), 1)] };
        let _ = story_takes(&mut st, &receipt, &|_| true);
        for n in 0..OWN_TAKES_MAX {
            let other = ItemsTaken { container: FormId(CAN + 1 + n as u32), items: receipt.items.clone() };
            let _ = story_takes(&mut st, &other, &|_| true);
        }
        sim.world.add_item(FormId::PLAYER_REF, FormId(STIMPAK), 1).unwrap();
        guest_reads(&mut st, &mut sim, Some(CAN));
        let no = Loot::Result { reference: CAN, moves: vec![(STIMPAK, -1, 0)] };
        guest_tick(&mut st, &mut sim, None, true, Some(CAN), menus(vec![(0, no.clone())]));
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(STIMPAK)).unwrap(), 1);
        assert!(!st.own_take_refused(&Loot::Stock { reference: CAN, last: true, items: vec![] }));
        assert!(!st.own_take_refused(&no), "a later shared refusal still counts");
    }

    /// A guest's take from its own copy, told with the switch off and heard by a host whose
    /// switch went on: the refusal takes nothing from the guest, also when it has the
    /// container open again by then. A shared take refused after that is given back.
    #[test]
    fn a_take_told_off_and_refused_on_leaves_the_guest_its_item() {
        let (mut host, mut guest) = (host_world(), host_world());
        let (mut host_st, mut guest_st) = (State::default(), State::default());
        let story = |item: FormId| item.0 == STIMPAK;
        guest.world.remove_item(FormId(CAN), FormId(STIMPAK), 1).unwrap();
        let receipt = ItemsTaken { container: FormId(CAN), items: vec![(FormId(STIMPAK), 1)] };
        let told = story_takes(&mut guest_st, &receipt, &story).pop().expect("the take is told");
        // The switch goes on: the guest asks for the contents, the host hears both words.
        let mut said = vec![(0, told)];
        said.extend(guest_reads(&mut guest_st, &mut guest, Some(CAN)).into_iter().map(|l| (0, l)));
        let out = decide(&mut host_st, &mut host, true, said);
        assert_eq!(results_to(&out, 0), vec![(STIMPAK, -1, 0)], "refused: the guest was not looking there");
        assert!(host_st.story.is_empty(), "and its story is not counted");
        assert!(guest_st.own_take_refused(&out[0].1), "the refusal of its own take");
        assert!(!guest_st.own_take_refused(&out[0].1), "once");
        // From the contents on, the same refusal is one of a shared take.
        guest_st.own_takes.push((CAN, vec![(STIMPAK, -1)]));
        for (_, l) in &out[1..] {
            assert!(!guest_st.own_take_refused(l));
        }
        assert!(!guest_st.own_take_refused(&Loot::Result { reference: CAN, moves: vec![(STIMPAK, -1, 0)] }));
    }

    use crate::pilot::collection_loot_tests::{loot_plugin, CELL as ROOM, CONTAINER, ITEM, QUEST};
    use nvf_play::script::ScriptState;
    use nvf_play::sim::SimState;

    // The pilot's synthetic item increments one quest variable on each pickup.
    fn story_world(n: i32) -> (State, SimState, ScriptState) {
        let mut script = nvf_play::script::fixtures::over_plugins(&[loot_plugin()]);
        let game = &mut script.rt.as_mut().unwrap().game;
        game.world.get(FormId::PLAYER_REF).unwrap().cell = Some(ROOM);
        game.player_entered(Some(ROOM));
        let (forms, refs) = (game.world.forms, game.world.placed);
        let mut sim = SimState { forms, refs, world: fnv_sim::World::new(forms, refs, Default::default()) };
        std::mem::swap(&mut game.world, &mut sim.world);
        sim.world.add_item(CONTAINER, ITEM, n).unwrap();
        (State::default(), sim, script)
    }

    fn receive(st: &mut State, sim: &mut SimState, on: bool, inbox: Vec<(u8, Incoming)>) -> Vec<Out> {
        let place = Place::Interior(ROOM.0);
        let guests = [(0, place, [0.0; 3]), (1, place, [0.0; 3])];
        host_decide(st, &mut checks::HostChecks::default(), &guests, sim, None, &|_| false, on, inbox, 0.0)
    }

    fn request(n: i32) -> Incoming {
        Incoming::Menu(Loot::Request { reference: CONTAINER.0, moves: vec![(ITEM.0, n)] })
    }

    fn counted(script: &ScriptState) -> f64 {
        script.rt.as_ref().unwrap().game.var(fnv_game::game::InstKey::Quest { quest: QUEST }, 1).num()
    }

    #[test]
    fn an_unsent_take_keeps_a_later_drop_behind_it() {
        let at = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 7777));
        let session = Session::join_on(Box::new(super::super::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()), &[at], 0, "", 9);
        let link = Link::new(session).unwrap();
        let mut sim = host_world();
        sim.world.number_created_from(GUEST_CREATED);
        let drop = sim.world.place(FormId(CAPS), None, [0.0; 3], [0.0; 3], 1).unwrap();
        sim.world.get(drop).unwrap().player_drop = true;
        let mut r = replication::Repl::default();
        r.loot.out.entry(None).or_default().push_back(Pending::Private(Loot::Request { reference: CAN, moves: vec![(CAPS, -1)] }));
        for now in [0.0, 2.0] {
            replication::guest_drops(&link, &mut r, &mut sim, None, now);
        }
        assert_eq!(link.traffic()[0].pending, 0);
        r.loot.retry(|to, item| link.send_reliable(to, item));
        replication::guest_drops(&link, &mut r, &mut sim, None, 3.0);
        assert_eq!(link.traffic()[0].pending, 2);
    }

    #[test]
    fn a_container_take_precedes_its_drop_and_a_retake_in_one_update() {
        let (mut st, mut sim, mut script) = story_world(1);
        let drop = |sim: &mut SimState| sim.world.place(ITEM, Some(ROOM), [0.0; 3], [0.0; 3], 1).unwrap();
        let first = drop(&mut sim);
        let second = drop(&mut sim);
        sim.world.set_deleted(first, true).unwrap();
        let put = |r: FormId| Incoming::Loose(Story::Put { source: r.0, item: ITEM.0, count: 1 });
        receive(&mut st, &mut sim, false, vec![
            (0, request(-1)),
            (0, put(first)),
            (1, Incoming::Loose(Story::TookDrop { source: first.0, item: ITEM.0 })),
            (1, put(second)),
        ]);
        tell_story(&mut st, &mut sim, Some(&mut script));
        let g = &script.rt.as_ref().unwrap().game;
        assert_eq!(counted(&script), 1.0);
        assert_eq!(g.coop_story_counted.get(&(second, ITEM)), Some(&1));
        assert!(!g.coop_story_counted.contains_key(&(first, ITEM)));
        assert!(g.coop_story_credit.is_empty());
    }

    #[test]
    fn a_later_put_does_not_change_the_stock_seen_by_a_shared_take() {
        let (mut st, mut sim, mut script) = story_world(1);
        receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(Loot::Open { reference: CONTAINER.0 })), (0, request(-1)), (0, request(1))]);
        tell_story(&mut st, &mut sim, Some(&mut script));
        assert_eq!(counted(&script), 1.0);
        for batch in [vec![(0, request(-1)), (0, request(1))], vec![(0, Incoming::Menu(Loot::Request {
            reference: CONTAINER.0, moves: vec![(ITEM.0, -1), (ITEM.0, 1)],
        }))]] {
            receive(&mut st, &mut sim, true, batch);
            tell_story(&mut st, &mut sim, Some(&mut script));
            let g = &script.rt.as_ref().unwrap().game;
            assert_eq!(counted(&script), 1.0);
            assert_eq!(g.coop_story_counted.get(&(CONTAINER, ITEM)), Some(&1));
            assert!(g.coop_story_credit.is_empty());
            assert_eq!(sim.world.item_count(CONTAINER, ITEM).unwrap(), 1);
        }
    }

    #[test]
    fn a_stream_resync_keeps_the_same_private_stack() {
        let (_, sim, script) = story_world(2);
        let mut coop = Coop::new(String::new());
        let session = Session::host_on(Box::new(super::super::tests::NoTransport), Box::new(SharedSecret::new(7).unwrap()));
        coop.link = Some(Link::new(session).unwrap());
        coop.peers.entry(1).or_default().samples.push_back((0.0, PlayerState::at(Place::Interior(ROOM.0), [0.0; 3], 0.0)));
        let mut app = App::new();
        app.insert_resource(coop).insert_resource(sim).insert_resource(script)
            .init_resource::<Time>()
            .add_message::<nvf_play::RefRepose>()
            .add_message::<nvf_play::RefChanged>()
            .add_message::<ItemsTaken>()
            .add_systems(Update, (replication::replicate, tick).chain());
        let take = || Event::Reliable {
            id: 1,
            item: wire::pack_loot(&Loot::Request { reference: CONTAINER.0, moves: vec![(ITEM.0, -1)] }),
        };
        for (events, expected) in [
            (vec![take()], 1.0),
            // A new run takes its first unit. The host already counted that one.
            (vec![Event::RelReset { id: 1 }, Event::Restarted { id: 1 }, take()], 1.0),
            // The same run reconnects and empties its copy.
            (vec![Event::RelReset { id: 1 }, take()], 2.0),
        ] {
            app.world_mut().resource_mut::<Coop>().repl.inbox.extend(events);
            app.update();
            assert_eq!(counted(app.world().resource::<ScriptState>()), expected);
        }
    }

    #[test]
    fn private_stacks_count_the_furthest_copy_even_after_rejoin() {
        let (mut st, mut sim, mut script) = story_world(2);
        for (batch, expected) in [
            (vec![(0, request(-1)), (1, request(-1))], 1),
            (vec![(1, Incoming::Restart), (1, request(-1))], 1),
            (vec![(0, request(-1))], 2),
            (vec![(0, Incoming::Restart), (0, request(-2))], 2),
        ] {
            receive(&mut st, &mut sim, false, batch);
            tell_story(&mut st, &mut sim, Some(&mut script));
            assert_eq!(counted(&script), f64::from(expected));
            let g = &script.rt.as_ref().unwrap().game;
            assert_eq!(g.coop_story_counted[&(CONTAINER, ITEM)], expected);
            assert_eq!(g.coop_story_credit[&ITEM], expected);
        }
    }

    #[test]
    fn one_shared_stack_runs_once_across_wire_steps_and_requests() {
        for n in [wire::COUNT_MAX + 1, wire::COUNT_MAX * wire::MOVES_MAX as i32 + 1] {
            let (mut st, mut sim, mut script) = story_world(n);
            let mut guest = wire::Guest::default();
            let open = guest.open(CONTAINER.0, BTreeMap::from([(ITEM.0, n)]));
            receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(open))]);
            for word in guest.frame(CONTAINER.0, &BTreeMap::new()) {
                let word = wire::unpack_loot(&wire::pack_loot(&word)).unwrap();
                receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(word))]);
                tell_story(&mut st, &mut sim, Some(&mut script));
            }
            assert_eq!(counted(&script), 1.0);
            assert_eq!(sim.world.item_count(CONTAINER, ITEM).unwrap(), 0);
            assert_eq!(script.rt.as_ref().unwrap().game.coop_story_credit[&ITEM], n);
        }
    }

    #[test]
    fn a_disabled_first_part_does_not_earn_credit_or_suppress_a_later_grant() {
        let n = wire::COUNT_MAX * wire::MOVES_MAX as i32 + 1;
        let (mut st, mut sim, mut script) = story_world(n);
        let mut guest = wire::Guest::default();
        let open = guest.open(CONTAINER.0, BTreeMap::from([(ITEM.0, n)]));
        receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(open))]);
        let words = guest.frame(CONTAINER.0, &BTreeMap::new());
        assert_eq!(words.len(), 2);
        for (i, word) in words.into_iter().enumerate() {
            let disabled = &mut script.rt.as_mut().unwrap().game.other.jip10.disabled_events;
            if i == 0 {
                disabled.entry(ITEM).or_default().insert(fnv_game::game::event::ON_ADD);
            } else {
                disabled.remove(&ITEM);
            }
            receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(word))]);
            tell_story(&mut st, &mut sim, Some(&mut script));
        }
        assert_eq!(counted(&script), 1.0);
        assert_eq!(script.rt.as_ref().unwrap().game.coop_story_credit[&ITEM], wire::COUNT_MAX + 1);
    }

    #[test]
    fn separate_shared_takes_still_run_separately_after_a_partial_grant() {
        let n = wire::COUNT_MAX + 1;
        let (mut st, mut sim, mut script) = story_world(n);
        let mut guest = wire::Guest::default();
        let open = guest.open(CONTAINER.0, BTreeMap::from([(ITEM.0, n + 1)]));
        receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(open))]);
        for word in guest.frame(CONTAINER.0, &BTreeMap::new()) {
            let answer = receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(word))]);
            assert_eq!(results_to(&answer, 0), [(ITEM.0, -wire::COUNT_MAX, -wire::COUNT_MAX), (ITEM.0, -2, -1)]);
        }
        tell_story(&mut st, &mut sim, Some(&mut script));
        assert_eq!(counted(&script), 1.0);
        sim.world.add_item(CONTAINER, ITEM, 1).unwrap();
        receive(&mut st, &mut sim, true, vec![(0, request(-1))]);
        tell_story(&mut st, &mut sim, Some(&mut script));
        assert_eq!(counted(&script), 2.0);
        assert_eq!(script.rt.as_ref().unwrap().game.coop_story_credit[&ITEM], n + 1);
    }

    #[test]
    fn private_take_all_sends_every_base_and_runs_one_block_per_stack() {
        let mut guest = State::default();
        let items = (0..=wire::MOVES_MAX).map(|i| (FormId(0x1000 + i as u32), 1)).collect();
        let words = story_takes(&mut guest, &ItemsTaken { container: CONTAINER, items }, &|_| true);
        assert_eq!(words.len(), 2);
        assert_eq!(guest.own_takes.len(), 2);
        assert_eq!(guest.own_takes[0].1.len(), wire::MOVES_MAX);
        assert_eq!(guest.own_takes[1].1, vec![(0x1000 + wire::MOVES_MAX as u32, -1)]);
        let full = wire::COUNT_MAX * wire::MOVES_MAX as i32;
        for n in [wire::COUNT_MAX + 1, full - wire::COUNT_MAX + 1, full, full + 1] {
            let (mut st, mut sim, mut script) = story_world(n);
            let receipt = ItemsTaken { container: CONTAINER, items: vec![(ITEM, n)] };
            for word in story_takes(&mut guest, &receipt, &|_| true) {
                let decoded = wire::unpack_loot(&wire::pack_loot(&word)).unwrap();
                receive(&mut st, &mut sim, false, vec![(0, Incoming::Menu(decoded))]);
                tell_story(&mut st, &mut sim, Some(&mut script));
            }
            assert_eq!(counted(&script), 1.0);
            assert_eq!(script.rt.as_ref().unwrap().game.coop_story_counted[&(CONTAINER, ITEM)], n);
        }
    }

    #[test]
    fn pending_moves_are_bounded_per_guest_and_end_with_the_world() {
        let (mut st, mut sim, mut script) = story_world(1);
        st.begin_frame(Some((1, 0)));
        for _ in 0..WAITING_MAX + 8 {
            st.begin_frame(None);
            receive(&mut st, &mut sim, false, vec![(0, request(-1))]);
            tell_story(&mut st, &mut sim, None);
        }
        assert_eq!(st.story.len(), WAITING_MAX);
        assert!(!st.admit(0, 1), "no loose move can overtake the limit");
        receive(&mut st, &mut sim, false, vec![(1, request(-1))]);
        assert_eq!(st.story.len(), WAITING_MAX + 1);
        let out = receive(&mut st, &mut sim, true, vec![(0, Incoming::Menu(Loot::Open { reference: CONTAINER.0 })), (0, request(-1))]);
        assert_eq!(results_to(&out, 0), vec![(ITEM.0, -1, 0)]);
        assert_eq!(sim.world.item_count(CONTAINER, ITEM).unwrap(), 1);
        st.begin_frame(Some((1, 0)));
        tell_story(&mut st, &mut sim, Some(&mut script));
        assert!(st.story.is_empty());
        assert_eq!(counted(&script), 1.0);
        st.begin_frame(None);
        receive(&mut st, &mut sim, false, vec![(0, request(-1))]);
        assert_eq!(st.story.len(), 1);
        st.begin_frame(Some((1, 1)));
        assert!(st.story.is_empty(), "a restored world cannot receive the old world's backlog");
        st.reset();
        st.begin_frame(None);
        receive(&mut st, &mut sim, false, vec![(0, request(-1))]);
        st.begin_frame(Some((2, 1)));
        assert!(st.story.is_empty(), "a restore before the first script tick also changes the world");
    }

    /// What guests did waits for a running game, and is not lost without one.
    #[test]
    fn what_guests_took_waits_while_no_game_runs() {
        let mut sim = host_world();
        let mut st = State::default();
        let took = Story::Took { guest: 0, source: CAN, item: STIMPAK, count: 1, pickup: Pickup::Private(1) };
        st.story.push(took);
        tell_story(&mut st, &mut sim, None);
        assert_eq!(st.story, vec![took]);
    }

    /// What the host's world allows: a locked container, a living NPC, a guest out of reach.
    #[test]
    fn the_host_refuses_what_is_not_lootable_or_not_in_reach() {
        let mut sim = host_world();
        sim.world.get(FormId(NPC_BODY)).unwrap();
        let mut st = State::default();
        // A living NPC: the host's world says it is not dead (the `dead` test aid names the two bodies).
        let place = Place::Interior(CELL);
        let mut checks = checks::HostChecks::default();
        let alive = |_: FormId| false;
        let out = host_decide(&mut st, &mut checks, &[(0, place, [0.0; 3])], &mut sim, None, &alive, true, menus(vec![(0, Loot::Request { reference: NPC_BODY, moves: vec![(CAPS, -10)] })]), 0.0);
        assert_eq!(results_to(&out, 0), vec![(CAPS, -10, 0)], "a living NPC is not looted");
        assert_eq!(held(&mut sim, NPC_BODY).get(&CAPS), Some(&100));
        // Out of reach.
        let far = [(0u8, place, [5000.0, 0.0, 0.0])];
        let dead = |_: FormId| true;
        let out = host_decide(&mut st, &mut checks, &far, &mut sim, None, &dead, true, menus(vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, -10)] })]), 0.0);
        assert_eq!(results_to(&out, 0), vec![(CAPS, -10, 0)], "out of reach");
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&100));
        assert!(!checks.refused.is_empty(), "the refusals are counted");
    }

    /// The host's own player taking from a container reaches the guest looking at it.
    #[test]
    fn what_the_hosts_own_player_takes_reaches_the_guest_looking() {
        let mut sim = host_world();
        let mut st = State::default();
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        sim.world.remove_item(FormId(CAN), FormId(CAPS), 30).unwrap();
        let out = decide(&mut st, &mut sim, true, vec![]);
        assert_eq!(deltas_to(&out, 0), vec![(CAPS, -30)]);
    }

    #[test]
    fn a_local_take_reaches_the_host_before_stock_or_a_large_delta_can_erase_it() {
        use nvf_play::menu::model::MenuModel;

        for before_stock in [false, true] {
            let (mut host, mut guest) = (host_world(), host_world());
            let (mut host_st, mut guest_st) = (State::default(), State::default());
            let (can, item, player) = (FormId(CAN), FormId(CAPS), FormId::PLAYER_REF);
            for sim in [&mut host, &mut guest] {
                sim.forms.upsert_runtime_base(base(FormId::PLAYER_BASE.0, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })));
                sim.world.add_item(can, item, 69_900).unwrap();
            }
            let mut menu = ActiveMenu(Some(MenuModel::open_container(&mut guest.world, can).unwrap()));
            let mut tick = |menu: &mut ActiveMenu, guest: &mut nvf_play::sim::SimState, inbox: Vec<(u8, Loot)>| -> Vec<(u8, Loot)> {
                let current = open_container(Some(&*menu), None);
                guest_tick(&mut guest_st, guest, Some(menu), true, current, menus(inbox)).into_iter().map(|l| (0, l)).collect()
            };
            let mut sent = tick(&mut menu, &mut guest, vec![]);
            assert_eq!(sent, vec![(0, Loot::Open { reference: CAN })]);
            if !before_stock {
                let stock = decide(&mut host_st, &mut host, true, std::mem::take(&mut sent));
                assert!(tick(&mut menu, &mut guest, stock).is_empty(), "the copies agree");
            }

            // The host wins the stack. The guest takes one before hearing about it,
            // either in the initial stock or in a two-row change to an open menu.
            assert_eq!(host.world.transfer(can, player, item, 70_000).unwrap(), 70_000);
            let update = decide(&mut host_st, &mut host, true, std::mem::take(&mut sent));
            assert_eq!(guest.world.transfer(can, player, item, 1).unwrap(), 1);
            if before_stock {
                menu.0 = None; // Also close in the frame of the take.
            } else {
                assert_eq!(deltas_to(&update, 0), vec![(CAPS, -65_535), (CAPS, -4_465)]);
            }
            let sent = tick(&mut menu, &mut guest, update);
            let mut expected = vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, -1)] })];
            if before_stock {
                expected.push((0, Loot::Close { reference: CAN }));
            }
            assert_eq!(sent, expected);
            let answer = decide(&mut host_st, &mut host, true, sent);
            assert_eq!(results_to(&answer, 0), vec![(CAPS, -1, 0)]);
            assert!(tick(&mut menu, &mut guest, answer).is_empty(), "no second request");
            assert_eq!(host.world.item_count(player, item).unwrap(), 70_000);
            assert_eq!(guest.world.item_count(player, item).unwrap(), 0);
            assert_eq!(host.world.item_count(can, item).unwrap(), 0);
            assert_eq!(guest.world.item_count(can, item).unwrap(), 0);
        }
    }

    /// What a script added to a host's container whose base lacks the Respawns flag (#9609) is
    /// in a guest's view of it, also after the cell's reset.
    #[test]
    fn a_guest_sees_what_a_script_added_to_the_hosts_container_after_a_cell_reset() {
        let mut sim = host_world();
        sim.world.remove_item(FormId(CAN), FormId(STIMPAK), 2).unwrap();
        // As AddItemHealthPercent adds it (`fnv_game::functions`).
        sim.world.add_item_extra(FormId(CAN), FormId(STIMPAK), 1, fnv_sim::inventory::Extra { condition: Some(0.75), ..Default::default() }).unwrap();
        assert!(sim.world.reset_containers(FormId(CELL)).is_empty(), "no Respawns flag: spared");
        let mut st = State::default();
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        let stock = out.iter().find_map(|(to, l)| match l { Loot::Stock { items, .. } if *to == 0 => Some(items.clone()), _ => None });
        assert_eq!(stock, Some(vec![(CAPS, 100), (STIMPAK, 1)]));
    }

    /// The setting crosses the wire: the host's row goes out with its other lobby rows
    /// (`Effect::Lobby`, as `games::sync_lobby_settings` and the replication send it), and the
    /// guest that hears it follows it, not its own row.
    #[test]
    fn the_hosts_row_crosses_the_wire_and_a_guest_follows_it() {
        use nvf_coop::repl::{pack_effects, unpack_effects, Effect};
        let mut host = LobbySettings::default();
        assert!(host.host_rows().contains(&(KEY.to_string(), "0".to_string())), "sent as off by default");
        assert!(host.set_own(KEY, "1"));
        let rows = host.host_rows();
        assert!(rows.contains(&(KEY.to_string(), "1".to_string())));
        let items = pack_effects(&[Effect::Lobby { rows }], 1100);
        let Some(Effect::Lobby { rows: heard }) = unpack_effects(&items[0]).and_then(|e| e.into_iter().next()) else { panic!("not a lobby effect") };
        let mut guest = LobbySettings::default();
        assert!(!is_on(Some(&guest)));
        guest.set_host(Some(heard));
        assert!(is_on(Some(&guest)), "the guest follows the host's row");
        // The host turns it off again: the guest follows that too, whatever its own row says.
        assert!(guest.set_own(KEY, "1"));
        host.set_own(KEY, "0");
        guest.set_host(Some(host.host_rows()));
        assert!(!is_on(Some(&guest)));
        // The session ends: the guest's own row again.
        guest.set_host(None);
        assert!(is_on(Some(&guest)));
    }

    /// A guest's Take All closes the menu in the frame it takes the items: the take is read
    /// and asked before the close is said, the host applies all of it, and nothing is left
    /// in the host's container to be taken a second time.
    #[test]
    fn a_take_all_that_closes_the_menu_in_the_same_frame_reaches_the_host() {
        for holder in [CAN, NPC_BODY, ANIMAL_BODY] {
            let (mut host, mut guest) = (host_world(), host_world());
            let (mut host_st, mut guest_st) = (State::default(), State::default());
            // The guest opens the menu and hears the host's contents.
            let opened = guest_reads(&mut guest_st, &mut guest, Some(holder));
            assert_eq!(opened, vec![Loot::Open { reference: holder }]);
            let out = decide(&mut host_st, &mut host, true, opened.into_iter().map(|l| (0, l)).collect());
            for (_, l) in &out {
                assert!(guest_st.guest.hear(l).is_empty(), "the copies already agree");
            }
            // Take All: everything leaves the guest's copy and the menu is closed, in one frame.
            for (item, n) in held(&mut guest, holder) {
                guest.world.remove_item(FormId(holder), FormId(item), n).unwrap();
            }
            let said = guest_reads(&mut guest_st, &mut guest, None);
            assert_eq!(said, vec![Loot::Request { reference: holder, moves: vec![(CAPS, -100), (STIMPAK, -2)] }, Loot::Close { reference: holder }], "{holder:#x}: the take, then the close");
            // The host applies all of it and holds nothing more.
            let out = decide(&mut host_st, &mut host, true, said.into_iter().map(|l| (0, l)).collect());
            assert_eq!(results_to(&out, 0), vec![(CAPS, -100, -100), (STIMPAK, -2, -2)], "{holder:#x}");
            assert!(held(&mut host, holder).is_empty(), "{holder:#x}: nothing left to take twice");
            // The answer comes after the close: nothing is given back, and the view is forgotten.
            for (_, l) in &out {
                assert!(guest_st.guest.hear(l).is_empty());
            }
            assert!(!guest_st.guest.knows(holder));
            // Opened again: the host says it is empty, and the guest's copy has nothing to take.
            let opened = guest_reads(&mut guest_st, &mut guest, Some(holder));
            let out = decide(&mut host_st, &mut host, true, opened.into_iter().map(|l| (0, l)).collect());
            for (_, l) in &out {
                assert!(guest_st.guest.hear(l).is_empty());
            }
            assert!(held(&mut guest, holder).is_empty());
        }
    }

    #[test]
    fn a_guests_copy_follows_the_host_and_the_state_resets() {
        let mut st = State::default();
        st.guest.open(0x10, BTreeMap::new());
        assert!(st.watching(0x10) && !st.watching(0x11));
        st.reset();
        assert!(!st.watching(0x10), "a stream that starts again forgets the views");
        assert_eq!(counts(&st), (0, 0));
    }

    /// A refused open (out of reach or living NPC) sends `Loot::Refused`, leaving the guest's
    /// local container intact and read-only rather than wiping it.
    #[test]
    fn a_refused_open_keeps_the_guests_world_container_intact_and_read_only() {
        let (mut host, mut guest) = (host_world(), host_world());
        let (mut host_st, mut guest_st) = (State::default(), State::default());
        let opened = guest_reads(&mut guest_st, &mut guest, Some(CAN));
        assert_eq!(opened, vec![Loot::Open { reference: CAN }]);
        let place = Place::Interior(CELL);
        let far = [(0u8, place, [5000.0, 0.0, 0.0])];
        let mut checks = checks::HostChecks::default();
        let dead = |_: FormId| true;
        let out = host_decide(&mut host_st, &mut checks, &far, &mut host, None, &dead, true, opened.into_iter().map(|l| (0, Incoming::Menu(l))).collect(), 0.0);
        assert_eq!(out, vec![(0, Loot::Refused { reference: CAN })]);
        for (_, l) in &out {
            let fixes = guest_st.guest.hear(l);
            assert!(fixes.is_empty(), "refused open emits no wipe fixes");
            apply_fixes(&mut guest_st, &mut guest, None, None, &fixes);
        }
        assert_eq!(held(&mut guest, CAN), BTreeMap::from([(CAPS, 100), (STIMPAK, 2)]), "local copy stays intact");
        // Attempting a local take while refused sends nothing and reverts cleanly.
        guest.world.remove_item(FormId(CAN), FormId(CAPS), 40).unwrap();
        let local = local_items(&mut guest.world, CAN);
        let revert = guest_st.guest.revert_refused(CAN, &local);
        assert_eq!(revert, vec![Fix::Player { base: CAPS, delta: -40 }, Fix::Container { reference: CAN, base: CAPS, to: 100 }]);
        apply_fixes(&mut guest_st, &mut guest, None, None, &revert);
        assert_eq!(held(&mut guest, CAN), BTreeMap::from([(CAPS, 100), (STIMPAK, 2)]), "reverted to read-only local copy");
        assert!(guest_reads(&mut guest_st, &mut guest, Some(CAN)).is_empty(), "no request sent while refused");
    }

    /// Host caps guest puts per request to `PUT_MAX` while accepting puts within bounds.
    #[test]
    fn the_host_caps_guest_puts_per_request_in_the_world() {
        let mut sim = host_world();
        let mut st = State::default();
        decide(&mut st, &mut sim, true, vec![(0, Loot::Open { reference: CAN })]);
        // Put within bound is accepted in full.
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, 250)] })]);
        assert_eq!(results_to(&out, 0), vec![(CAPS, 250, 250)]);
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&350));
        // Put above PUT_MAX is capped to PUT_MAX and reports exact asked/applied so the guest
        // returns the excess to its pockets.
        let ask = wire::PUT_MAX + 500;
        let out = decide(&mut st, &mut sim, true, vec![(0, Loot::Request { reference: CAN, moves: vec![(CAPS, ask)] })]);
        assert_eq!(results_to(&out, 0), vec![(CAPS, ask, wire::PUT_MAX)]);
        assert_eq!(held(&mut sim, CAN).get(&CAPS), Some(&(350 + wire::PUT_MAX)));
    }

    /// Shared loot on: a guest's pickup of a placed world item is held out of its inventory
    /// until the host answers, preserving its extra data and skipping player drops.
    #[test]
    fn world_item_pickups_are_held_until_the_host_answers() {
        const WORLD_CAPS: u32 = 0x0010_0050;
        const PLAYER_DROP: u32 = 0x0010_0051;
        const NPC_BASE: u32 = 0x7;
        let mut forms = fnv_sim::forms::FormStore::default();
        forms.bases.insert(FormId(CAPS), base(CAPS, b"MISC", item()));
        forms.sigs.insert(FormId(CAPS), *b"MISC");
        forms.bases.insert(FormId(NPC_BASE), base(NPC_BASE, b"NPC_", BaseData::Actor(ActorBase { entries: Vec::new(), attributes: None })));
        forms.sigs.insert(FormId(NPC_BASE), *b"NPC_");
        let mut refs = fnv_sim::RefTable::default();
        for id in [WORLD_CAPS, PLAYER_DROP] {
            let p = placed(id, b"REFR", CAPS, [50.0, 0.0, 0.0]);
            refs.refs.insert(p.id, p);
        }
        let (forms, refs) = (Box::leak(Box::new(forms)), Box::leak(Box::new(refs)));
        let mut sim = nvf_play::sim::SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) };
        sim.world.get(FormId::PLAYER_REF).unwrap();
        sim.world.get(FormId(WORLD_CAPS)).unwrap().count = 3;
        sim.world.get(FormId(PLAYER_DROP)).unwrap().player_drop = true;
        sim.world.activate(FormId::PLAYER_REF, FormId(WORLD_CAPS)).unwrap();
        sim.world.activate(FormId::PLAYER_REF, FormId(PLAYER_DROP)).unwrap();
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(CAPS)).unwrap_or(0), 4);
        // Shared loot off: the host is told of the placed one only when its pickup moves a story.
        assert_eq!(story_picks(&sim, &[WORLD_CAPS, PLAYER_DROP], &|_| true), vec![WORLD_CAPS], "a player's drop has its own path");
        assert!(story_picks(&sim, &[WORLD_CAPS, PLAYER_DROP], &|_| false).is_empty(), "an item without a story: nothing is said");
        let mut r = replication::Repl::default();
        let asked = take_world_picks(&mut r, &mut sim, &[WORLD_CAPS, PLAYER_DROP], 2.0);
        assert_eq!(asked, vec![WORLD_CAPS], "only the placed world item, not the player drop");
        assert!(r.held.contains_key(&WORLD_CAPS));
        assert_eq!(sim.world.item_count(FormId::PLAYER_REF, FormId(CAPS)).unwrap_or(0), 1, "picked world units held out of pockets");
        // Re-running with the same reference already held is a no-op.
        assert!(take_world_picks(&mut r, &mut sim, &[WORLD_CAPS], 2.0).is_empty());
    }
}
