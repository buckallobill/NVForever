//! Party mode: a talk or a box that a guest's use of an object opens later, on that guest's
//! screen (`docs/design/coop-quest-sync.md` §8, #9950) [design: NVForever's own; the original
//! has one player].
//!
//! `crate::coop_party_menu` runs a guest's use of a story object on the host and answers with
//! the box its script left up. Some scripts open more than that: their OnActivate only sets
//! a flag, and the GameMode block then activates the object itself, which is its talk, or
//! shows a box; and a line said in that talk may set a flag that shows the object's box when
//! the talk is over [observed: OldWorldBlues.esm SCPT `0x0100F05D` and `0x0100F077`, the Sink
//! and the Toaster; INFO `0x0100F07C`]. That GameMode block ran in the host's own next frame,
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
//!   the host's own frames do not run on what the guest's use set. When nobody will answer
//!   any more (the guest left, went out of reach, Party mode went off) it is given up with one
//!   such run, whose talk or box is dropped (`Game::party_use_dropped`), so nothing of it
//!   opens for the host later.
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

use crate::coop_party::{talk_free, within, Reply, PICK_REACH};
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
    /// A box to answer once the guest is free, or item changes alone.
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

    /// One GameMode run of `reference`'s script inside a guest's run (module notes); none
    /// while a box waits for the player or a conversation is open, as in the game's own frame.
    pub(crate) fn party_use_frame(&mut self, reference: FormId) {
        if self.dialogue.is_some() || self.message_box.as_ref().is_some_and(MessageBox::waiting) {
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
    pub(crate) fn party_show_talk(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, changed: &[(FormId, i32)], started: Started) {
        if self.party.talks.contains_key(&guest) {
            tracing::info!("party mode: guest {guest} is in a talk: the one its use began is dropped");
            return;
        }
        // A box the talk leads to is told after the talk.
        let place = self.party.shows.len();
        let (actor, through, reply) = match started {
            Started::Activated(target) => {
                let (actor, through) = self.talker(target);
                (actor, through, self.party_open_topic(guest, at, &after(items, changed), target, None))
            }
            Started::Speaking { actor, through, lines, conv } => {
                let heard: Vec<FormId> = self.coop_talking.iter().map(|t| self.talker(*t).0).collect();
                if self.party_reach(guest, at, through.unwrap_or(actor), PICK_REACH).is_err() || !talk_free(actor, &self.party_speakers(guest), &heard, false) {
                    tracing::info!("party mode: the talk with {} that guest {guest}'s use began is dropped: too far, or in another talk", self.data.name(actor));
                    return;
                }
                let then = self.party_then(guest, conv.map(|c| *c), actor);
                self.party_echo(guest, actor, at, &lines);
                (actor, through, Reply { lines, then, items: Vec::new() })
            }
        };
        tracing::info!("party mode: the talk with {} that guest {guest}'s use began opens for that guest", self.data.name(actor));
        self.party.shows.insert(place, (guest, Shown::Talk { actor, through, reply }));
    }

    /// Guest `guest`'s talk `through` an object is over: what its lines set the object's
    /// script to do is done for the guest (module notes). `items` before its last request,
    /// `changed` by that.
    pub(crate) fn party_after_talk(&mut self, guest: u8, items: &BTreeMap<FormId, i32>, changed: &[(FormId, i32)], through: Option<FormId>) {
        let Some(reference) = through.filter(|&r| self.party.shows_to.contains(&guest) && self.party_menu_object(r)) else { return };
        // A guest that walked off is shown no box it could not answer.
        if !self.party.on || self.loading || self.party_out_of_reach(guest, reference) {
            self.party_use_dropped(guest, through);
            return;
        }
        if self.party.menu.boxes.contains_key(&guest) {
            return;
        }
        let (again, left, items) = self.party_box_swap(guest, &after(items, changed), None, |g| {
            let from = g.events.len();
            g.party_use_frame(reference);
            g.party_talk_started(from).is_some()
        });
        if again {
            tracing::info!("party mode: {} began another talk in guest {guest}'s: dropped", self.data.name(reference));
        }
        if left.is_none() && items.is_empty() {
            return;
        }
        let then = self.party_box_then(guest, reference, left);
        tracing::info!("party mode: guest {guest}'s talk through {} leads to {then:?}", self.data.name(reference));
        self.party.shows.push((guest, Shown::Box(MenuReply { then, items })));
    }

    /// Guest `guest` left its conversation ([`Game::party_leave`]), with `items` as it last
    /// told them: a talk through an object is over as any other is.
    pub fn party_left(&mut self, guest: u8, items: &BTreeMap<FormId, i32>) -> bool {
        let through = self.party.talks.get(&guest).and_then(|t| t.conv.through);
        let left = self.party_leave(guest);
        if left {
            self.party_after_talk(guest, items, &[], through);
        }
        left
    }

    /// `reference`'s GameMode waits: a guest answers its box or talks through it now (module
    /// notes). Not when the host has a box of the same object up itself.
    pub(crate) fn party_use_holds(&self, reference: FormId) -> bool {
        let party = &self.party;
        let boxed = party.menu.boxes.iter().any(|(g, b)| b.reference == reference && party.shows_to.contains(g));
        let talked = party.talks.iter().any(|(g, t)| t.conv.through == Some(reference) && party.shows_to.contains(g));
        (boxed || (talked && self.party_menu_object(reference))) && self.message_box.as_ref().and_then(|b| b.owner.as_deref()) != Some(InstKey::Ref { reference }.label().as_str())
    }

    /// Guest `guest` is known to stand too far from `reference` to answer it.
    fn party_out_of_reach(&self, guest: u8, reference: FormId) -> bool {
        self.party.spots.get(&guest).is_some_and(|&s| !within(Some(s), self.space_pos(reference), PICK_REACH))
    }

    /// Guest `guest`'s use of `reference` is given up: what it had left to do is done once,
    /// for nobody (module notes).
    pub(crate) fn party_use_dropped(&mut self, guest: u8, reference: Option<FormId>) {
        let Some(reference) = reference.filter(|&r| self.party.shows_to.contains(&guest) && !self.loading && self.party_menu_object(r)) else { return };
        tracing::info!("party mode: what guest {guest}'s use of {} had left to do is given up", self.data.name(reference));
        self.party_box_swap(guest, &BTreeMap::new(), None, |g| {
            let from = g.events.len();
            g.party_use_frame(reference);
            g.party_talk_started(from);
        });
    }

    /// Guest `guest`'s box is given up ([`Game::party_use_dropped`]).
    pub(crate) fn party_box_dropped(&mut self, guest: u8) {
        let reference = self.party.menu.boxes.remove(&guest).map(|b| b.reference);
        self.party_use_dropped(guest, reference);
    }

    /// The host, each frame, before it hears its guests: the talks of guests that are not
    /// `here` any more are given up, and the boxes of those, of guests that went out of
    /// reach, and of all with Party mode off.
    pub fn party_use_tick(&mut self, here: impl Fn(u8) -> bool) {
        let boxes: Vec<u8> = self
            .party
            .menu
            .boxes
            .iter()
            .filter(|&(&g, b)| {
                !self.party.on || !here(g) || (self.party.shows_to.contains(&g) && self.party_out_of_reach(g, b.reference))
            })
            .map(|(&g, _)| g)
            .collect();
        for guest in boxes {
            self.party_box_dropped(guest);
        }
        let talks: Vec<u8> = self.party.talks.keys().copied().filter(|&g| !here(g)).collect();
        for guest in talks {
            let through = self.party.talks.get(&guest).and_then(|t| t.conv.through);
            self.party_leave(guest);
            self.party_use_dropped(guest, through);
        }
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
    /// taken now, the box when the player is free (`Game::party_box_due`).
    pub fn party_box_shown(&mut self, reply: MenuReply) {
        self.party_menu_reply_late(&reply);
        let MenuThen::Shown { message, .. } = &reply.then else { return };
        if self.coop_guest && self.party.remote && self.data.messages.contains_key(message) {
            self.party.menu.later = Some(reply.then);
        }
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
