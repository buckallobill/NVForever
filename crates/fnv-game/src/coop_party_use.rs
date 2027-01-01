//! Party mode: a talk or a box that a guest's use of an object opens later, on that guest's
//! screen (`docs/design/coop-quest-sync.md` §8, #9950) [design: NVForever's own; the original
//! has one player].
//!
//! `crate::coop_party_menu` runs a guest's use of a story object on the host and answers with
//! the box its script left up. Some scripts open more than that: their OnActivate only sets
//! a flag, and the GameMode block then activates the object itself, which is its talk, or
//! shows a box; and a line said in that talk may set a flag that shows the object's box when
//! the talk is over [observed: `fnvtool script decompile`, OldWorldBlues.esm SCPT
//! `0x0100F05D` and `0x0100F077` (the Sink and the Toaster), INFO `0x0100F07C`].
//! That GameMode block ran in the host's own next frame,
//! where the player is the host's, so the talk opened on the host's screen [observed: a
//! two-player run, 2026-12-24].
//!
//! Who "the player" is while a guest's use runs is [`PartyState::acting`]'s swap
//! (`Game::party_swap`). This module keeps such a script inside it:
//!
//! - **The next GameMode run is the guest's** (`Game::party_use_frame`): right after its
//!   OnActivate, after a pick, and once a talk through the object is over, unless a box is
//!   up. A talk begun there (`Game::party_talk_started`) is opened for the guest by the same
//!   way as one it asks for ([`Game::party_open_topic`]), and a box waits for its button
//!   as any box of a guest's does ([`Shown`]).
//! - **While that guest's box or talk is up, the object's GameMode waits**
//!   (`Game::party_use_holds`), as it does under a box or a talk in a game of one player:
//!   the host's own frames do not run on what the guest's use set. Once the host uses the same
//!   object meanwhile it is the host's frames' again (`Game::party_host_used`), or the host's
//!   use would do nothing.
//! - **When nobody will answer any more it is given up** ([`Game::party_use_tick`]): the guest
//!   left, started again, is down or out of reach, or Party mode or the session is over. The
//!   block runs once more for that guest and its talk or box is dropped
//!   (`Game::party_use_dropped`), so nothing of it opens for the host later; under a loading
//!   screen, where no script runs, that waits for its end ([`MenuState::owed`]). A guest that
//!   is still there is told that its box is gone.
//! - **Only talking activators** (`Game::party_use_object`): the object must have a talk to
//!   open. Every other object whose box a guest's use shows, a door or a terminal say, stays
//!   as `crate::coop_party_menu` has it.
//! - **Only for a guest whose game takes it unasked** ([`PartyState::shows_to`], the optional
//!   wire feature 9950). For any other guest the host does what it did before.
//!
//! The guest's game opens such a talk when it is free ([`Game::party_talk_shown`]), else the
//! host is told the talk is left; a box waits until the talk it came from, or a menu, is over
//! ([`Game::party_box_shown`]).
//!
//! Nothing here runs for a game alone or with Party mode off.
//!
//! [`PartyState::acting`]: crate::coop_party::PartyState::acting
//! [`PartyState::shows_to`]: crate::coop_party::PartyState::shows_to
//! [`MenuState::owed`]: crate::coop_party_menu::MenuState::owed

use crate::coop_party::{talk_free, within, Reply, Then, PICK_REACH};
use crate::coop_party_menu::{MenuReply, MenuThen, HOST_BOX};
use crate::dialogue::Conversation;
use crate::game::{event, Game, InstKey, MessageBox};
use crate::trace::EventKind;
use fnv_sim::FormId;
use std::collections::BTreeMap;

/// What the host opens on a guest's screen that the guest's game is not waiting for.
#[derive(Debug, Clone, PartialEq)]
pub enum Shown {
    /// A conversation with `actor` (`through` a talking activator), as `reply` has it.
    Talk { actor: FormId, through: Option<FormId>, reply: Reply },
    /// A box to answer once the guest is free; [`MenuThen::Done`]: no box of the host's is the
    /// guest's to answer any more, with what changed in its items.
    Box(MenuReply),
}

/// A talk a script began while it ran for a guest.
pub(crate) enum Started {
    /// The player activated this one, whose default action is to talk.
    Activated(FormId),
    /// A script's StartConversation: it opened at once, and its lines are said.
    Speaking { actor: FormId, through: Option<FormId>, lines: Vec<(FormId, FormId)>, conv: Option<Box<Conversation>> },
}

/// The one talked to, when `kind` is the player's activation of someone to talk to.
fn talk_of(kind: &EventKind) -> Option<FormId> {
    match kind {
        EventKind::Activated { by, outcome: Some(v), .. } if *by == FormId::PLAYER_REF && v["result"] == "talk" => serde_json::from_value(v["actor"].clone()).ok(),
        _ => None,
    }
}

/// `items` after `changed`.
fn after(items: &BTreeMap<FormId, i32>, changed: &[(FormId, i32)]) -> BTreeMap<FormId, i32> {
    let mut out = items.clone();
    for &(item, n) in changed {
        *out.entry(item).or_default() += n;
    }
    out.retain(|_, n| *n > 0);
    out
}

impl Game<'_> {
    // ---- the host ------------------------------------------------------------------

    /// A talking activator that passes the same script checks as a guest's use.
    fn party_use_object(&self, reference: FormId) -> bool {
        self.is_talking_activator(reference) && self.party_menu_object(reference)
    }

    /// [design] A late request must not start a device script or spend a button
    /// after the host has seen DOWN. The menu step also runs for older guests.
    pub fn party_device_action(&self, reference: FormId) -> bool {
        self.party_menu_object(reference) && (self.is_talking_activator(reference) || self.party_button_in_menu(reference))
    }

    /// What `reference`'s script opens later for guest `guest` opens on that guest's screen.
    pub(crate) fn party_shows(&self, guest: u8, reference: FormId) -> bool {
        self.party.shows_to.contains(&guest) && self.party_use_object(reference)
    }

    /// One GameMode run of `reference`'s script inside a guest's run (module notes); none
    /// while a box waits for the player or a conversation is open, as in the game's own frame.
    pub(crate) fn party_use_frame(&mut self, reference: FormId) {
        if !self.is_talking_activator(reference) || self.dialogue.is_some() || self.message_box.as_ref().is_some_and(MessageBox::waiting) {
            return;
        }
        self.ref_blocks(reference, event::GAME_MODE, None, None);
    }

    /// The talk the scripts began since event `from`, inside a guest's run: taken away from
    /// this game, whose player is not the one who talks.
    pub(crate) fn party_talk_started(&mut self, from: usize) -> Option<Started> {
        if let Some(c) = self.dialogue.as_ref() {
            let (actor, through) = (c.actor, c.through);
            let mut lines = Vec::new();
            self.party_run(&mut lines, 0);
            return Some(Started::Speaking { actor, through, lines, conv: self.dialogue.take().map(Box::new) });
        }
        let target = self.events[from..].iter().find_map(|e| talk_of(&e.kind))?;
        let mut at = 0;
        self.events.retain(|e| {
            at += 1;
            at <= from || talk_of(&e.kind) != Some(target)
        });
        self.script_talks.retain(|t| *t != target);
        Some(Started::Activated(target))
    }

    /// Open `started` for guest `guest` (at `at`; `items` before its run, `changed` by it).
    /// Refused as a talk it asks for would be; the guest is told why.
    pub(crate) fn party_show_talk(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, changed: &[(FormId, i32)], started: Started, previous: Option<FormId>) {
        // A guest that uses an object or answers its box is in no talk: one still recorded is
        // let go ([`Game::party_activate`] does so before its run).
        self.party_talk_dropped(guest);
        // A box the talk leads to is told after the talk.
        let place = self.party.shows.len();
        let now = after(items, changed);
        let (actor, through, reply) = match started {
            Started::Activated(target) => {
                let (actor, through) = self.talker(target);
                (actor, through, self.party_begin_topic(guest, at, &now, target, None, previous))
            }
            Started::Speaking { actor, through, lines, conv } => {
                let heard: Vec<FormId> = self.coop_talking.iter().map(|t| self.talker(*t).0).collect();
                if self.party_reach(guest, at, through.unwrap_or(actor), PICK_REACH).is_err() || !talk_free(actor, &self.party_speakers(guest), &heard, previous == Some(actor)) {
                    tracing::info!("party mode: the talk with {} that guest {guest}'s use began is dropped: too far, or in another talk", self.data.name(actor));
                    return;
                }
                let then = self.party_then(guest, at, conv.map(|c| *c), actor);
                self.party_echo(guest, actor, through, at, &lines);
                if previous.is_none() && matches!(then, Then::Ended) {
                    self.party_after_talk(guest, at, &now, &[], (actor, through));
                }
                (actor, through, Reply { lines, then, items: Vec::new() })
            }
        };
        tracing::info!("party mode: the talk with {} that guest {guest}'s use began opens for that guest", self.data.name(actor));
        self.party.shows.insert(place, (guest, Shown::Talk { actor, through, reply }));
    }

    /// Guest `guest`'s talk `through` an object is over: what its lines set the object's
    /// script to do is done for the guest (module notes). `items` before its last request,
    /// `changed` by that.
    pub(crate) fn party_after_talk(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, changed: &[(FormId, i32)], (speaker, through): (FormId, Option<FormId>)) {
        let Some(reference) = through.filter(|&r| self.party_shows(guest, r)) else { return };
        let boxed = self.party.menu.boxes.get(&guest).map(|b| b.reference);
        // The box it answers is this object's: its pick runs what the talk set, and the object
        // waits until then.
        if boxed == Some(reference) || self.party.menu.host_uses.contains(&reference) {
            return;
        }
        // A guest that walked off is shown no box it could not answer, and one that has
        // another object's box to answer no second one.
        if !self.party.on || self.loading || boxed.is_some() || self.party_out_of_reach(guest, reference) {
            self.party_use_dropped(guest, through);
            return;
        }
        let now = after(items, changed);
        let (started, left, delta) = self.party_box_swap(guest, Some(self.party_device_turn(at, Some(speaker))), &now, None, |g| {
            let from = g.events.len();
            g.party_use_frame(reference);
            g.party_talk_started(from)
        });
        let then = self.party_box_then(guest, reference, left);
        let place = self.party.shows.len();
        if let Some(started) = started {
            // Starting a talk normally cuts the old echo. This one follows
            // the final choice in the same turn, before its lines could play.
            let ending = self.party.echo.remove(&guest);
            self.party_show_talk(guest, at, &now, &delta, started, Some(speaker));
            if let Some(mut echo) = ending {
                echo.next = self.party.echo.remove(&guest).map(Box::new);
                self.party.echo.insert(guest, echo);
            }
        }
        if !matches!(then, MenuThen::Done) || !delta.is_empty() {
            // The frame's items precede anything the next greeting takes.
            self.party.shows.insert(place, (guest, Shown::Box(MenuReply { then, items: delta })));
        }
    }

    /// Guest `guest` left its conversation ([`Game::party_leave`]), with `items` as it last
    /// told them: a talk through an object is over as any other is.
    pub fn party_left(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>) -> bool {
        let talk = self.party.talks.get(&guest).map(|t| (t.speaker, t.conv.through));
        let left = self.party_leave(guest);
        if let Some(talk) = talk {
            self.party_after_talk(guest, at, items, &[], talk);
        }
        left
    }

    /// `reference`'s GameMode waits: a guest answers its box or talks through it now (module
    /// notes), or what one left is given up when the loading is over. Not with Party mode off,
    /// nor when the host has a box of the same object up itself or has used it since.
    pub(crate) fn party_use_holds(&self, reference: FormId) -> bool {
        if self.party.menu.owed.iter().any(|&(_, r, _)| r == reference) {
            return true;
        }
        self.party.on
            && self.party_use_up(reference)
            && !self.party.menu.host_uses.contains(&reference)
            && self.message_box.as_ref().and_then(|b| b.owner.as_deref()) != Some(InstKey::Ref { reference }.label().as_str())
    }

    /// A guest has `reference`'s box up, or talks through it.
    fn party_use_up(&self, reference: FormId) -> bool {
        self.party_use_up_except(reference, None)
    }

    /// [design] A device has one script instance. Another guest cannot
    /// change what its current user will run on a button or a talk's end.
    pub(crate) fn party_use_up_except(&self, reference: FormId, except: Option<u8>) -> bool {
        let party = &self.party;
        let holds = |g: &u8| Some(*g) != except && party.shows_to.contains(g);
        let boxed = party.menu.boxes.iter().any(|(g, b)| b.reference == reference && holds(g));
        let talked = party.talks.iter().any(|(g, t)| t.conv.through == Some(reference) && holds(g));
        (boxed || talked) && self.party_use_object(reference)
    }

    /// The player activated `reference`. When that is the host's own player while a guest has
    /// the object's box or talk up, the object's GameMode is the host's frames' again until the
    /// guest is done, so the host's use does what it does without a guest [design]. That is safe
    /// for the items: whoever answers the box, the block that trades runs with that player's
    /// items ([`Game::party_button`] for the guest). The script's variables are one set, though:
    /// with a box up on both screens the first answer counts and the other does nothing.
    pub(crate) fn party_host_used(&mut self, reference: FormId) {
        if self.party.on && self.party.acting.is_none() && self.party_use_up(reference) && self.party.menu.host_uses.insert(reference) {
            tracing::info!("party mode: the host uses {} while a guest does: its script runs in the host's frames again", self.data.name(reference));
        }
    }

    /// Guest `guest` is known to stand too far from `reference` to answer it.
    fn party_out_of_reach(&self, guest: u8, reference: FormId) -> bool {
        self.party.spots.get(&guest).is_some_and(|&s| !within(Some(s), self.space_pos(reference), PICK_REACH))
    }

    /// Guest `guest`'s use of `reference` is given up: what it had left to do is done once,
    /// for nobody (module notes).
    pub(crate) fn party_use_dropped(&mut self, guest: u8, reference: Option<FormId>) {
        if let Some(reference) = reference.filter(|&r| self.party_shows(guest, r)) {
            self.party_give_up(guest, reference);
        }
    }

    /// [`Game::party_use_dropped`]'s run, once the game does not load.
    fn party_give_up(&mut self, guest: u8, reference: FormId) {
        // The host's own frames run it: what is set now is the host's use ([`Game::party_host_used`]).
        if self.party.menu.host_uses.contains(&reference) {
            return;
        }
        let traits = self.party.traits.get(&guest).cloned().unwrap_or_default();
        if self.loading {
            if !self.party.menu.owed.iter().any(|&(id, r, _)| (id, r) == (guest, reference)) {
                self.party.menu.owed.push((guest, reference, traits));
            }
            return;
        }
        self.party_discard_frame(guest, reference, traits);
    }

    // [design] Spend the abandoned activation with its own character.
    // A replacement may already have submitted stats for this slot.
    fn party_discard_frame(&mut self, guest: u8, reference: FormId, traits: crate::coop_party::Traits) {
        let current = self.party.traits.insert(guest, traits);
        let mark = self.party.changed.len();
        tracing::info!("party mode: what guest {guest}'s use of {} had left to do is given up", self.data.name(reference));
        self.party_box_swap(guest, Some(self.party_device_turn(None, None)), &BTreeMap::new(), None, |g| {
            let from = g.events.len();
            g.party_use_frame(reference);
            g.party_talk_started(from);
        });
        self.party.changed.truncate(mark);
        if let Some(t) = current {
            self.party.traits.insert(guest, t);
        } else {
            self.party.traits.remove(&guest);
        }
    }

    /// Guest `guest`'s box is given up ([`Game::party_use_dropped`]).
    pub fn party_box_dropped(&mut self, guest: u8) {
        let reference = self.party.menu.boxes.remove(&guest).map(|b| b.reference);
        self.party_use_dropped(guest, reference);
    }

    /// Guest `guest`'s talk is given up: over as when it leaves it, and what its object had left
    /// to do is done for nobody.
    pub fn party_talk_dropped(&mut self, guest: u8) {
        let through = self.party.talks.get(&guest).and_then(|t| t.conv.through);
        if self.party_leave(guest) {
            self.party_use_dropped(guest, through);
        }
    }

    /// Guest `guest`'s game says it has nothing of the host's open any more (it loaded a save):
    /// its talk is given up, and its box where this module is for its object.
    pub fn party_nothing_open(&mut self, guest: u8) {
        self.party_talk_dropped(guest);
        if self.party.menu.boxes.get(&guest).is_some_and(|b| self.party_shows(guest, b.reference)) {
            self.party_box_dropped(guest);
        }
    }

    /// The host, each frame, before it hears its guests: what a loading screen held back is
    /// given up, and the talks and boxes of guests that are not `here` any more, and of all with
    /// Party mode off. So are those of this module's objects whose guest is not `up` (it is
    /// down) or went out of reach; such a guest is told that its box is gone.
    pub fn party_use_tick(&mut self, here: impl Fn(u8) -> bool, up: impl Fn(u8) -> bool) {
        if !self.loading {
            for (guest, reference, traits) in std::mem::take(&mut self.party.menu.owed) {
                if !self.party.menu.host_uses.contains(&reference) {
                    self.party_discard_frame(guest, reference, traits);
                }
            }
        }
        let off = |g: &Self, guest: u8| !g.party.on || !here(guest);
        // [design] Even an older guest can trade in MenuMode.
        // Invalidate its old button on DOWN, before a revival can hide it.
        let gone = |g: &Self, guest: u8, object: FormId| {
            (!up(guest) && g.party_device_action(object)) || (g.party_shows(guest, object) && g.party_out_of_reach(guest, object))
        };
        let boxes: Vec<u8> = self
            .party
            .menu
            .boxes
            .iter()
            .filter(|&(&g, b)| off(self, g) || gone(self, g, b.reference))
            .map(|(&g, _)| g)
            .collect();
        for guest in boxes {
            let tell = !off(self, guest) && self.party.shows_to.contains(&guest);
            self.party_box_dropped(guest);
            if tell {
                self.party.shows.push((guest, Shown::Box(MenuReply { then: MenuThen::Done, items: Vec::new() })));
            }
        }
        let talks: Vec<u8> =
            self.party.talks.iter().filter(|&(&g, t)| off(self, g) || t.conv.through.is_some_and(|o| gone(self, g, o))).map(|(&g, _)| g).collect();
        for guest in talks {
            self.party_talk_dropped(guest);
        }
        // The host's own use counts while the guest's lasts.
        let mut used = std::mem::take(&mut self.party.menu.host_uses);
        used.retain(|&r| self.party_use_up(r));
        self.party.menu.host_uses = used;
    }

    /// Something of a guest's use is open or left to give up in this host's world.
    pub fn party_use_open(&self) -> bool {
        !self.party.talks.is_empty() || !self.party.menu.boxes.is_empty() || !self.party.menu.owed.is_empty()
    }

    /// The host's session is over: all of it is given up. `false`: the game loads, and it is to
    /// be asked again.
    pub fn party_use_end(&mut self) -> bool {
        self.party.on = false;
        self.party_use_tick(|_| false, |_| true);
        self.party.menu.owed.is_empty()
    }

    // ---- the guest -----------------------------------------------------------------

    /// The host opens a talk with `actor` (`through` an activator) for this player, whose use
    /// of an object began it: taken as one this game asked for, so its lines and choices come
    /// as any talk's ([`Game::party_reply`]). `false`: not taken, because this game is no
    /// guest in Party mode, is loading, is in a talk or a menu, or knows no such actor.
    pub fn party_talk_shown(&mut self, actor: FormId, through: Option<FormId>) -> bool {
        let talks = self.is_talking_activator(actor) || self.world.placed.get(actor).is_some_and(|p| matches!(&p.sig, b"ACHR" | b"ACRE"));
        let known = talks && through.is_none_or(|t| self.is_talking_activator(t));
        if !self.coop_guest || !self.party.remote || !known || self.loading || self.in_menu() || self.party.opening.is_some() {
            tracing::info!("party mode: the host's talk with {actor} is not taken (known {known}, in a menu or a talk {})", self.in_menu());
            return false;
        }
        // A talk record with no conversation on screen is left over ([`Game::party_ask_open`]).
        self.party.guest = None;
        self.party.opening = Some((actor, self.party.clock));
        self.party.opening_forced = None;
        self.party.opening_through = through;
        true
    }

    /// The host's script shows this player a box this game did not ask for: its item changes are
    /// taken now, the box when the player is free (`Game::party_box_due`). With no box, one
    /// from before, waiting or up, is nobody's to answer any more: it goes.
    /// Returns false when the guest cannot show the box and the host must release it.
    pub fn party_box_shown(&mut self, reply: MenuReply) -> bool {
        self.party_menu_reply_late(&reply);
        match &reply.then {
            MenuThen::Shown { message, .. } if self.coop_guest && self.party.remote && self.data.messages.contains_key(message) => {
                self.party.menu.later = Some(reply.then);
            }
            MenuThen::Shown { .. } => return false,
            MenuThen::Done => self.party_box_closed(),
            _ => {}
        }
        true
    }

    /// The box waiting for this player ([`Game::party_box_shown`]) opens once no talk, menu or
    /// other box is up. Called each frame.
    pub(crate) fn party_box_due(&mut self) {
        let boxed = self.message_box.as_ref().is_some_and(|b| b.waiting() || b.owner.as_deref() == Some(HOST_BOX));
        if self.party.menu.later.is_none() || self.loading || self.in_menu() || boxed {
            return;
        }
        if self.party.opening.is_some() || self.party.menu.waiting.is_some() {
            return;
        }
        if let Some(then) = self.party.menu.later.take() {
            self.party_menu_reply(MenuReply { then, items: Vec::new() });
        }
    }
}
