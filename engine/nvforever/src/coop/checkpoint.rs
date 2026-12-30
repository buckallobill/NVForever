//! Co-op: a casino's weapon check for guests that agreed to feature 5189
//! [design, 2026-11-30].
//!
//! The check is the casino's own: the greeter's conversation on the host's world runs the
//! host's scripts, which put the player's weapons into the casino's container
//! (`RemoveAllTypedItems`, a [`fnv_game::Game::coop_checkpoints`] entry) and give them back at the
//! door out. A guest's own game runs no world script, so the host tells each guest that is
//! with the host's player to do the same with its own weapons ([`nvf_coop::repl::Effect::Checkpoint`],
//! applied by `fnv_game::Game::coop_check_in` and `coop_check_out`): each player's own
//! weapons go into the casino's container for that player, and come back to the same player.
//!
//! **The party rule.** The host's answer is the party's: the guests in the host's place
//! when the check happens answer with it, and so do those who come in while the greeting
//! is still playing ([`PARTY_WINDOW`] seconds from the check), with no second dialogue. The
//! host's choice carries after that too: while the host's player is in the place and the
//! container holds its own (the check was made and has not given back, or a loaded save has its
//! weapons there: `fnv_game::Game::coop_host_checked`),
//! a guest that comes in later hands over at the door on the host's verdict ([`door_call`]),
//! unless its link lacks weapon checks. With the host's player in and not checked
//! (not asked yet, or it has its own back), a guest that comes in keeps its own until the
//! host answers. Only guests on links with checks join the party.
//!
//! **Back.** As in the original, the casino keeps a player's weapons until that player walks
//! out of its door: each player gets its own back at its own door out, when its game's place
//! is outdoors again after being in (`fnv_game::Game::coop_checked` held something), with
//! the host, before it or after it. The container giving the host's weapons back at the door
//! ends the party and tells each member (kept until delivered: a give-back made while no
//! guest is in is sent with the next frame that has one); a member still inside stays
//! disarmed until it leaves itself, and only one whose hand-over came while it was outdoors
//! and that has not been in since gets its own back from that ([`host_back_returns`]: it has
//! no door out to pass). Nothing is lost: a player that really leaves a host's game (it left the lobby, or the link
//! is gone) gets its weapons back at once, and Dead Money's strip too unless shared progression
//! carries that quest state into its own world (then its own way out gives it back), before its leaving save
//! ([`check_out_on_leave`]); a run that was never in a host's game (a solo load of a guest's
//! save) gets back its weapons, and Dead Money's strip too unless shared progression left its
//! own world at that quest state. Hidden Valley's strip stays only when shared progression
//! leaves the footlocker available now or later. A run whose join is not answered yet gets nothing
//! ([`not_guest_back`]). What a save holds is held again after loading ([`back_due`],
//! [`settle`], [`adopt`]).
//!
//! **Dead Money's strip.** The bunker takes the host's whole inventory (`RemoveAllItems`, type
//! code -1). The guests in the host's place answer with it as a weapon check's party, sharing
//! quest progress or not, and so does one that comes in within [`PARTY_WINDOW`]; each game holds
//! its own player's gear, which is what lets the hand-outs that follow (the collar) reach it. The
//! word travels on the same ordered stream as those hand-outs, and a guest's game takes it first
//! in a frame that brings both. A game that holds its gear already takes nothing more, so the
//! word can come twice. No door gives it back: the host's way out does, to every guest
//! ([`Parties::told_of_return`]). A guest that was away then, or that joins a host with no strip
//! in force, still holds: it gets its own back once the host's story and place say so
//! (`fnv_game::Game::coop_strip_over`, for [`STRIP_OVER_FOR`]).
//!
//! **Hidden Valley's strip.** The bunker's box takes the host's gear the same way, but its party
//! is only the guests there that share quest progress with the host ([`answers`]), counted where
//! the host's player stood before the frame ([`party_place`]). No script gives it back: the
//! player loots the footlocker, so each guest gets its own back when the host's player opens it
//! ([`strip_opened`]). A player opening a strip container that holds its own gets it back there
//! too [design, owner 2026-12-11: with shared progression the guest is stripped with the host and
//! gets the gear back with the host's].
//!
//! **In step with the host's world.** A host that loads a save starts a new run, which may stand
//! before Hidden Valley's strip, after it or past the give-back, while its guests still hold what
//! they handed over. So the host looks once at each guest that takes its place in the run (and
//! again when its stream started anew): with the host's player stripped, the guest is told of the
//! give-back when it comes; otherwise its own comes back at once ([`strips_in_step`]).
//!
//! **At the door, the host's verdict.** A guest that comes into a place with a weapon check
//! without the host is disarmed at the door, as the guard would have it; one that comes in
//! where the host's player is going is not (the host's check decides there), and where the
//! host's player is, the host's choice carries (the party rule). The host decides this, not the guest: the host hears each guest's
//! place change ([`Doors`]) and knows where its own player is and where its own travel is
//! taking it ([`door`]), which a guest cannot know: a travelling host's state says the place
//! it left until its loading screen is down. Its verdict goes to that guest alone
//! ([`nvf_coop::repl::Effect::DoorCheck`]), whose game hands over with its own Sneak's list
//! if it is still in that place ([`door_verdict`], [`guest_door`]); a verdict that finds it
//! gone again, or already disarmed there, does nothing. A guest is in a moment before it is
//! disarmed (its place is heard once its loading screen is down). The first place a guest is
//! heard in once it has joined and been taken beside the host (its states say it is joining
//! until then, `nvf_coop::net::more_flag::JOINING`) is a coming in like any other, so one
//! that joins, or drops and joins again, inside a place with a check is checked by the same
//! rule; so is every guest when a host's load starts its game anew. When the host's player
//! comes in later and is checked, a guest disarmed at the door keeps its own hand-over
//! ([`skip_host_part`]).

use super::{Coop, Peer, Place};
use bevy::prelude::*;
use fnv_sim::FormId;
use nvf_coop::net::more_flag;
use nvf_coop::repl::Effect;
use nvf_play::{script::ScriptState, Location};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// How long after the host's check a player coming in still answers with the party
/// (seconds): the greeting's length [design: the greeter's lines play about this long].
pub(super) const PARTY_WINDOW: f32 = 20.0;

/// How long the host's state must say its strip is over before a guest that still holds gets
/// its own back (seconds) [design: a page of the story and the strip's own word can cross].
pub(super) const STRIP_OVER_FOR: f32 = 5.0;

/// One check the host's player went through: what was taken, when, and who answered with it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Party {
    pub container: u32,
    pub code: i32,
    pub except: u32,
    pub at: f32,
    /// The place of the check (the casino's interior).
    pub place: Place,
    pub members: BTreeSet<u8>,
}

/// A guest's held container: whether the hand-over was made indoors or the game has been
/// indoors since (only its own door out then returns it), or was made outdoors (the host's
/// give-back returns it while it has not been in).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Held {
    /// Just handed over: the next frame says where.
    Fresh,
    /// Handed over indoors.
    Indoors,
    /// Handed over outdoors, not in since: the host's give-back returns it.
    Outdoors,
    /// A respawn was requested. Wait until travel actually leaves this interior.
    Respawning(u32),
}

pub(super) fn respawning(held: &mut BTreeMap<u32, Held>, here: Place, target: Place) {
    let Place::Interior(from) = here else { return };
    if target != here {
        for state in held.values_mut() {
            *state = Held::Respawning(from);
        }
    }
}

/// [design] Whole-gear deposits are negotiated alongside typed checks.
pub(super) fn accept_part(code: i32, back: bool) -> bool {
    back || fnv_game::coop::is_typed_weapon_check(code) || fnv_game::coop::is_whole_gear_strip(code)
}

/// The checks of the casinos, kept while their members hold something.
#[derive(Debug, Default)]
pub(super) struct Parties(pub Vec<Party>);

impl Parties {
    /// The host's player was checked at `place` (`now`): a party of the guests in `place`.
    /// The effect to send each member.
    /// A whole-gear strip (`RemoveAllItems`) takes only the guests that answer it (`sharing`:
    /// for Dead Money's all of them); a weapon check every guest there.
    pub fn check(&mut self, now: f32, place: Place, container: u32, code: i32, except: u32, (guests, sharing): (&[(u8, Place)], &[u8])) -> Vec<(u8, Effect)> {
        if !fnv_game::coop::is_typed_weapon_check(code) && !fnv_game::coop::is_whole_gear_strip(code) {
            return Vec::new();
        }
        let members: BTreeSet<u8> = guests.iter().filter(|&&(id, p)| p == place && answers(code, id, sharing)).map(|(id, _)| *id).collect();
        let out = members.iter().map(|&id| (id, Effect::Checkpoint { container, code, except, back: false })).collect();
        // Replace the greeting, not the obligation to return earlier deposits.
        // Someone absent this time may come back during the new window.
        if let Some(i) = self.0.iter().position(|p| p.container == container && p.code == code && p.except == except && p.place == place && p.at.is_finite()) {
            let previous = self.0.remove(i);
            for &id in previous.members.difference(&members) {
                self.told_of_return(container, id);
            }
        }
        self.0.push(Party { container, code, except, at: now, place, members });
        out
    }

    /// Guests that came into a party's place while its greeting still plays: they answer
    /// with it. The effects to send them. `shares`: whether a guest shares the story of the
    /// strip at a container with the host (a weapon check does not ask).
    pub fn late(&mut self, now: f32, guests: &[(u8, Place)], shares: impl Fn(u32, u8) -> bool) -> Vec<(u8, Effect)> {
        let mut out = Vec::new();
        for party in &mut self.0 {
            if now - party.at > PARTY_WINDOW {
                continue;
            }
            for &(id, place) in guests {
                if place == party.place && (!fnv_game::coop::is_whole_gear_strip(party.code) || shares(party.container, id)) && party.members.insert(id) {
                    out.push((id, Effect::Checkpoint { container: party.container, code: party.code, except: party.except, back: false }));
                }
            }
        }
        out
    }

    /// Drop members no longer eligible for checks and empty parties whose greeting is over.
    pub fn prune(&mut self, now: f32, known: &[u8]) {
        for p in &mut self.0 {
            p.members.retain(|id| known.contains(id));
        }
        self.0.retain(|p| !p.members.is_empty() || now - p.at <= PARTY_WINDOW);
    }

    /// The player in slot `id` left or started its game again: it answered nothing yet.
    pub fn forget(&mut self, id: u8) {
        for p in &mut self.0 {
            p.members.remove(&id);
        }
    }

    /// The host's player is stripped at `container` already (a save loaded after the strip, or a
    /// guest that joined since): `id` is told of the give-back too. No window: it hands nothing
    /// over now.
    pub fn told_of_return(&mut self, container: u32, id: u8) {
        match self.0.iter_mut().find(|p| p.container == container && p.at == f32::NEG_INFINITY) {
            Some(p) => {
                p.members.insert(id);
            }
            None => self.0.push(Party { container, code: -1, except: 0, at: f32::NEG_INFINITY, place: Place::Interior(0), members: BTreeSet::from([id]) }),
        }
    }

    /// The container gave the host's player's things back: the party is over and each member is
    /// told (its own game returns its own at its door out, [`host_back_returns`]).
    pub fn give_back(&mut self, container: u32) -> Vec<(u8, Effect)> {
        let mut members = BTreeSet::new();
        self.0.retain(|p| {
            if p.container != container {
                return true;
            }
            members.extend(p.members.iter().copied());
            false
        });
        members.into_iter().map(|id| (id, Effect::Checkpoint { container, code: -1, except: 0, back: true })).collect()
    }
}

/// The host's: the checkpoint effects on their way to one guest each. They are events, not
/// state: one its full reliable stream refuses waits here and goes again, before any later one
/// to the same guest; another guest's are not held up.
#[derive(Debug, Default)]
pub(super) struct PendingChecks(BTreeMap<u8, VecDeque<Effect>>);

impl PendingChecks {
    pub fn push(&mut self, id: u8, effect: Effect) {
        let pending = self.0.entry(id).or_default();
        if pending.back() != Some(&effect) {
            pending.push_back(effect);
        }
    }

    /// The player in slot `id` left or started its game again: nothing waits for it.
    pub fn forget(&mut self, id: u8) {
        self.0.remove(&id);
    }

    /// A retry belongs to the agreement under which it was queued.
    pub fn prune(&mut self, known: &[u8]) {
        self.0.retain(|id, _| known.contains(id));
    }

    /// Send what waits through `send` (false: refused), for each guest up to the first refused.
    pub fn flush(&mut self, mut send: impl FnMut(u8, &Effect) -> bool) {
        self.0.retain(|&id, effects| {
            while effects.front().is_some_and(|e| send(id, e)) {
                effects.pop_front();
            }
            !effects.is_empty()
        });
    }
}

/// Whether guest `id` answers a check of type `code` with the host: a weapon check every
/// guest there, a whole-gear strip only a guest that answers it (`sharing`): for Hidden
/// Valley's one that shares quest progress with the host, since a guest playing its own story
/// is not stripped by the host's [design, owner 2026-12-11: with shared progression the guest
/// is stripped with the host and gets the gear back with the host's]; for Dead Money's every
/// one, since each needs its gear held there [design].
pub(super) fn answers(code: i32, id: u8, sharing: &[u8]) -> bool {
    !fnv_game::coop::is_whole_gear_strip(code) || sharing.contains(&id)
}

/// The place a check counts the party in: a whole-gear strip's is where the host's player
/// stood before the frame (`was`; Hidden Valley's escort box takes the gear and moves the
/// player to another cell in one script run), a weapon check's where it stands now. `None`
/// outdoors: there "the host's place" would be the whole worldspace.
pub(super) fn party_place(code: i32, now: Option<Place>, was: Option<Place>) -> Option<Place> {
    let was = was.filter(|p| matches!(p, Place::Interior(_)));
    if fnv_game::coop::is_whole_gear_strip(code) {
        was.or(now)
    } else {
        now
    }
}

/// The give-backs a host keeps when no guest is in (to send with the next frame that has one);
/// the rest of the frame's checks are dropped (nobody to tell).
pub(super) fn keep_backs(checkpoints: &mut Vec<(FormId, i32, Option<FormId>, bool)>) {
    let mut kept = BTreeSet::new();
    checkpoints.retain(|c| c.3 && kept.insert(c.0));
}

/// A guest's held containers after this frame: those handed over outdoors that the game has
/// since been indoors with become indoors; a fresh one takes where the game is. The containers
/// whose door out this is (outdoors after being in), removed.
pub(super) fn settle(held: &mut BTreeMap<u32, Held>, indoors: bool) -> Vec<u32> {
    for h in held.values_mut() {
        match *h {
            Held::Fresh => *h = if indoors { Held::Indoors } else { Held::Outdoors },
            Held::Outdoors if indoors => *h = Held::Indoors,
            _ => {}
        }
    }
    if indoors {
        return Vec::new();
    }
    let out: Vec<u32> = held.iter().filter(|(_, h)| **h == Held::Indoors).map(|(c, _)| *c).collect();
    for c in &out {
        held.remove(c);
    }
    out
}

/// Bring the held containers in line with what the game (and its save) holds: a container
/// held but not known (a loaded save, a reset) counts as handed over indoors: no host give-back
/// will come after a reload, so the next time this game is outdoors (at once, when it loaded
/// outdoors) it comes back; one no longer held is forgotten.
pub(super) fn adopt(held: &mut BTreeMap<u32, Held>, checked: &[u32]) {
    held.retain(|c, _| checked.contains(c));
    for &c in checked {
        held.entry(c).or_insert(Held::Indoors);
    }
}

/// Whether the host's give-back returns what a guest's game holds in that container (`held`,
/// None: no weapon hold of this game's, as Dead Money's strip) at once: not while this game is
/// in the place with it ([`Held::Indoors`], or `indoors` now with a hold [`settle`] has not
/// looked at yet: the hand-over and the give-back heard in one frame), where the casino keeps a player's weapons until
/// that player walks out itself ([`back_due`] returns them then); a hand-over that came
/// outdoors has no door out to wait for.
pub(super) fn host_back_returns(held: Option<Held>, indoors: bool) -> bool {
    match held {
        None => true,
        Some(Held::Indoors | Held::Respawning(_)) => false,
        Some(Held::Fresh | Held::Outdoors) => !indoors,
    }
}

/// What comes back to this player this frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Back {
    /// Checks ended. Settle all holds under the leave rule.
    All,
    /// A guest: the containers whose door out this is.
    Doors(Vec<u32>),
}

/// When checks end, settle every hold under the leave rule, including strips.
/// Otherwise return only the weapon holds (`checked`, [`adopt`]) whose door out the
/// guest crossed ([`settle`], with `indoors` true in an interior).
pub(super) fn back_due(held: &mut BTreeMap<u32, Held>, guest: bool, checked: &[u32], indoors: bool) -> Back {
    if !guest {
        held.clear();
        return Back::All;
    }
    adopt(held, checked);
    Back::Doors(settle(held, indoors))
}

/// Both strip reconciliation and live parties use the same per-link roster.
pub(super) fn agreeing_guests(peers: &BTreeMap<u8, Peer>, agreed: impl Fn(u8) -> bool) -> Vec<u8> {
    peers.keys().copied().filter(|&id| agreed(id)).collect()
}

/// Where the host counts a guest for its checks: the place it was last heard in, and none while
/// that place is not where it stands: out of touch, still joining (its own save's place), or
/// behind a loading screen (the place it is leaving).
pub(super) fn placed_guest(id: u8, peer: &Peer) -> Option<(u8, Place)> {
    let state = peer.newest()?;
    (!peer.lost && !state.loading() && state.more & more_flag::JOINING == 0).then_some((id, state.place))
}

/// The host's: where each guest in its place in the session was last heard, to tell when one
/// comes into a place.
#[derive(Debug, Default)]
pub(super) struct Doors {
    seen: BTreeMap<u8, Place>,
}

impl Doors {
    /// The player in slot `id` left or started its game again: the next place it is heard in
    /// is a coming in.
    pub fn forget(&mut self, id: u8) {
        self.seen.remove(&id);
    }

    /// The guests heard in an interior they were not heard in before, each with that interior
    /// (`guests`: where each is heard now; `known`: the ids of the players the host has that
    /// are in their place in the session; the others, gone or joining, are forgotten). The
    /// first place a guest is heard in is a coming in too: a guest that joins, or drops and
    /// joins again, standing in a place with a check is checked as one walking in.
    pub fn entered(&mut self, guests: &[(u8, Place)], known: &[u8]) -> Vec<(u8, u32)> {
        self.seen.retain(|id, _| known.contains(id));
        let mut out = Vec::new();
        for &(id, place) in guests {
            let was = self.seen.insert(id, place);
            let Place::Interior(cell) = place else { continue };
            if was != Some(place) {
                out.push((id, cell));
            }
        }
        out
    }
}

/// The host's verdict for a guest heard coming into a place with a weapon check ([`door`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Door {
    /// The host's player is elsewhere: the guest hands over at the door.
    HandOver,
    /// The host's player is in that place: its check decides.
    HostThere,
    /// The host's player is on its way there (its travel is under way, or a script has put it
    /// there and its game follows): its check decides.
    HostComing,
    /// The host's own place is not known (no player in its world yet): no check.
    HostUnknown,
}

/// The host's verdict for a guest heard coming into the interior `cell`, which has a weapon
/// check. `host`: where the host's own player is; `going`: where its travel is taking it
/// (its loading screen is up), or where a script has just put it.
pub(super) fn door(host: Option<Place>, going: Option<Place>, cell: u32) -> Door {
    let there = Some(Place::Interior(cell));
    if host == there {
        Door::HostThere
    } else if going == there {
        Door::HostComing
    } else if host.is_none() {
        Door::HostUnknown
    } else {
        Door::HandOver
    }
}

/// What the host says to a guest heard coming into a place with a weapon check, for one of
/// the place's containers ([`door_call`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DoorCall {
    /// The host's player is elsewhere: the guest hands over at the door.
    Alone,
    /// The host's player is there and its check took this guest with the party this frame
    /// (the check itself, or its greeting still playing): nothing more is sent.
    Party,
    /// The host's player is there and handed over its own, its greeting over: the guest hands
    /// over at the door too.
    HostDisarmed,
    /// The host's player is there and has not handed over (not asked yet, or it has its own
    /// back): the guest keeps its own; the host's check, when it comes, takes everyone there.
    HostArmed,
    /// The host's player is on its way there: its check decides.
    HostComing,
    /// The host's own place is not known: no check.
    HostUnknown,
}

impl DoorCall {
    /// Whether the guest is sent the door's hand-over ([`nvf_coop::repl::Effect::DoorCheck`]).
    pub fn sends(self) -> bool {
        matches!(self, DoorCall::Alone | DoorCall::HostDisarmed)
    }

    /// The host's log line for it.
    pub fn says(self) -> &'static str {
        match self {
            DoorCall::Alone => "the host elsewhere: it hands over at the door",
            DoorCall::Party => "the host's greeting still plays: it answers with the party",
            DoorCall::HostDisarmed => "the host is there and handed over its own: it hands over at the door too",
            DoorCall::HostArmed => "the host is there and has not handed over: the host's check decides",
            DoorCall::HostComing => "the host is on its way there: the host's check decides",
            DoorCall::HostUnknown => "the host's own place is not known: no check at the door",
        }
    }
}

/// What the host says to a guest heard coming in, for one container of the place: `door`,
/// where the host's player is ([`door`]); `host_checked`, whether the host's player handed
/// over at that container and has not got its own back (`fnv_game::Game::coop_host_checked`:
/// the game's own record, or a loaded save's container);
/// `party_took`, whether the party's check reaches this guest for it this frame
/// ([`Parties::check`], [`Parties::late`]).
pub(super) fn door_call(door: Door, host_checked: bool, party_took: bool) -> DoorCall {
    match door {
        Door::HandOver => DoorCall::Alone,
        Door::HostComing => DoorCall::HostComing,
        Door::HostUnknown => DoorCall::HostUnknown,
        Door::HostThere if party_took => DoorCall::Party,
        Door::HostThere if host_checked => DoorCall::HostDisarmed,
        Door::HostThere => DoorCall::HostArmed,
    }
}

/// What a guest's game does with the host's door verdict ([`door_verdict`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
    /// Still in that place, nothing handed over there yet: its own weapons go to the container.
    HandOver,
    /// Not in that place any more (it went out again, or on): nothing is taken, so nothing
    /// is held with no door out to pass.
    Left,
    /// That container holds its own already (the host's check reached it first, or the
    /// verdict came twice): not taken twice.
    Held,
}

/// What a guest's game does with the host's door verdict for the interior `cell`: `here`,
/// the interior its game is in now; `held`, whether the check's container holds its own already.
pub(super) fn door_verdict(here: Option<u32>, cell: u32, held: bool) -> Verdict {
    if here != Some(cell) {
        Verdict::Left
    } else if held {
        Verdict::Held
    } else {
        Verdict::HandOver
    }
}

/// Whether the host's hand-over for a container the game holds from its own entry
/// (`guest_door`) is skipped: its own Sneak list stands. A container held from the host's
/// earlier part (another type) is not: each part of a check applies.
pub(super) fn skip_host_part(held: bool, from_host: bool) -> bool {
    held && !from_host
}

/// Refusal must settle story holds even when the weapon list is empty.
pub(super) fn nothing_held(keep: bool, weapon_holds: usize, held_typed: usize) -> bool {
    keep && weapon_holds == 0 && held_typed == 0
}

/// A checkout may close an empty hold or defer every stack until a later load.
pub(super) fn log_return(n: i32, log: impl FnOnce()) {
    if n > 0 {
        log();
    }
}

/// Wait for a reconnect to answer before deciding whether the old holds still apply.
fn keep_checks(guest: bool, agreed: Option<bool>) -> bool {
    guest && agreed != Some(false)
}

/// What a game that is not a guest this frame gets back of what the checkpoints hold of its.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NotGuestBack {
    /// Nothing: this run handed its lobby to the run a load starts, or a join is on its way.
    Nothing,
    /// A run that was never in a host's game, as a solo load of a guest's save: the weapon
    /// holds (a casino's) come back. Each strip is checked against its solo-load retention rule
    /// (`fnv_game::Game::coop_strip_held_on_solo_load`).
    Weapons,
    /// A real leave applies the claim rule before autosave.
    All,
}

/// [`NotGuestBack`] of a game that is not a guest this frame: `handed_off`, this run handed
/// its lobby to the run a load starts; `join_pending`, a join (a load's carried one among
/// them) has not been answered yet; `was_in_hosts_game`, the host welcomed this run (its own
/// game is kept apart, `nvf_play::save::SoloBase`), so it is a guest that left.
pub(super) fn not_guest_back(handed_off: bool, join_pending: bool, was_in_hosts_game: bool) -> NotGuestBack {
    if handed_off || join_pending {
        NotGuestBack::Nothing
    } else if was_in_hosts_game {
        NotGuestBack::All
    } else {
        NotGuestBack::Weapons
    }
}

// A kept bunker hold can survive many frames after the link ends.
pub(super) fn leave_due(game: &mut fnv_game::Game<'_>) -> bool {
    if game.coop_checked.is_empty() && game.coop_checkpoint_gear.is_empty() {
        return false;
    }
    if game.coop_checked.len() == 1 && game.coop_strip_kept_on_leave() {
        if let Some(kept) = game.coop_dead_money_hold() {
            return game.coop_checkpoint_gear.keys().any(|&id| id != kept);
        }
    }
    true
}

/// A real leave from a host's game: every checkpoint gives this player its own back (the
/// add-on's gear the host's story handed it goes first), before anything saves the character
/// ([`super::leave::guest_leaves`]) or the game plays on without the host. Dead Money's strip
/// and the add-on's gear stay when shared progression carries that quest state into the
/// player's own world (`fnv_game::Game::coop_strip_kept_on_leave`): its own story gives them
/// back at the way out.
pub(super) fn check_out_on_leave(coop: &mut Coop, rt: &mut nvf_play::script::Runtime, sim: &mut nvf_play::sim::SimState) {
    coop.repl.held_typed.clear();
    coop.repl.host_held.clear();
    if !leave_due(&mut rt.game) {
        return;
    }
    let (n, kept) = nvf_play::script::with_world(rt, sim, |rt| rt.game.coop_check_out_on_leave());
    log_return(n, || {
        if kept {
            info!("co-op: this player leaves the host's game with Dead Money's quest state shared: the strip and the add-on's gear stay for its own way out; the weapon checks give their own back: {n} item(s)");
        } else {
            info!("co-op: this player leaves the host's game: every checkpoint gives its own back: {n} item(s)");
        }
    });
}

/// The container to give back now: `over` (`fnv_game::Game::coop_strip_over`) has said so for
/// [`STRIP_OVER_FOR`] without a break, `since` when.
fn strip_over_for(since: &mut Option<f32>, over: Option<FormId>, now: f32) -> Option<FormId> {
    let Some(container) = over else {
        *since = None;
        return None;
    };
    let at = *since.get_or_insert(now);
    (now - at >= STRIP_OVER_FOR).then_some(container)
}

/// Whether a game that is no guest's leaves Dead Money's strip alone: `held`, the strip holds
/// this player's items; `rule`, what a load says of it
/// (`fnv_game::Game::coop_strip_kept_on_solo_load`). A strip once left alone (`kept`) stays so
/// until the bunker's own way out has given the items back: the finale's stage is done some way
/// before that door, and only a load made in between asks the rule again.
fn strip_stays(kept: &mut bool, held: bool, rule: bool) -> bool {
    *kept = held && (*kept || rule);
    *kept
}

/// Sample the link once. No reply yet is distinct from a refused feature.
pub(super) fn agreement(coop: Res<Coop>) -> (bool, Option<bool>) {
    (coop.is_guest(), coop.link.as_ref().and_then(|link| link.guest_weapon_checks()))
}

/// A guest: the weapons its game handed over at a casino's container come back at the door
/// out, when its game is outdoors again after being in (a member who leaves before the host
/// does); all of them when this player left a host's game ([`not_guest_back`]).
/// A game that is no guest waits while a load is being put back
/// ([`nvf_play::save::PendingEngine`]): the strip rule reads the claimed stages that load
/// replays.
pub(super) fn guest_checkout(
    In((is_guest, agreed)): In<(bool, Option<bool>)>,
    mut coop: ResMut<Coop>,
    loc: Option<Res<Location>>,
    mut script: Option<ResMut<ScriptState>>,
    sim: Option<ResMut<nvf_play::sim::SimState>>,
    (solo, loading, time): (Option<Res<nvf_play::save::SoloBase>>, Option<Res<nvf_play::save::PendingEngine>>, Res<Time>),
    (mut strip_kept, corner): (Local<bool>, Option<ResMut<nvf_play::corner_messages::CornerMessages>>),
) {
    let (Some(loc), Some(rt), Some(mut sim)) = (loc, script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim) else { return };
    if !is_guest {
        rt.game.coop_skip_weapon_checks = false;
        // A solo script may use a typed locker. No future session was there.
        if coop.link.is_none() {
            rt.game.coop_checkpoints.clear();
        }
        // A load still being put back: its claimed stages are not replayed into this world
        // yet (`nvf_play::save::replay_claims`, run as the engine part lands), so a guest's
        // save from inside Dead Money's strip would read as one with no shared progression
        // and give the strip back. Asked again once the load has landed.
        if loading.is_some() {
            *strip_kept = false;
            return;
        }
        let join_pending = matches!(coop.joining, nvf_play::lobby::Joining::Finding | nvf_play::lobby::Joining::Found);
        let was_in_hosts_game = solo.as_deref().is_some_and(|s| s.0.is_some());
        match not_guest_back(coop.handed_off, join_pending, was_in_hosts_game) {
            NotGuestBack::Nothing => {}
            NotGuestBack::All => check_out_on_leave(&mut coop, rt, &mut sim),
            NotGuestBack::Weapons => {
                coop.repl.held_typed.clear();
                coop.repl.host_held.clear();
                // apply_engine defers claims during a carried join. A timeout,
                // refusal or cancellation can leave us in the restored solo world.
                let claims = &rt.game.player.claims;
                if coop.link.is_none() && !rt.game.coop_guest && (!claims.stages.is_empty() || !claims.reputation.is_empty()) {
                    let lines = nvf_play::script::with_world(rt, &mut sim, |rt| rt.game.replay_claims());
                    if let Some(mut messages) = corner {
                        for line in lines {
                            messages.push(line.into());
                        }
                    }
                }
                if rt.game.coop_checked.is_empty() && rt.game.coop_checkpoint_gear.is_empty() {
                    return;
                }
                let held = rt.game.coop_dead_money_hold().is_some();
                let keep_strip = strip_stays(&mut strip_kept, held, rt.game.coop_strip_kept_on_solo_load());
                if keep_strip && rt.game.coop_checked.len() == 1 {
                    return;
                }
                let n = nvf_play::script::with_world(rt, &mut sim, |rt| rt.game.coop_check_out_on_solo_load(keep_strip));
                if n > 0 {
                    info!("co-op: solo load: checkpoints give this player back {n} item(s)");
                }
            }
        }
        return;
    }
    *strip_kept = false;
    // Dead Money's strip the host's way out can no longer return (module notes). Only in the
    // host's world, the load over and the host heard.
    rt.game.coop_skip_weapon_checks = agreed != Some(true);
    if loading.is_some() || coop.handed_off || agreed.is_none() {
        coop.story.host_run.strip_over_since = None;
        return;
    }
    let in_hosts_game = solo.as_deref().is_some_and(|s| s.0.is_some()) && !coop.host_lost;
    let host_at = coop.host_place.filter(|_| in_hosts_game).map(|(Place::Interior(at) | Place::Exterior(at), _)| FormId(at));
    let run = &coop.story.host_run;
    let over = host_at.and_then(|at| rt.game.coop_strip_over(at, run.all_heard(), |quest| run.heard(quest)));
    if let Some(container) = strip_over_for(&mut coop.story.host_run.strip_over_since, over, time.elapsed_secs()) {
        let n = nvf_play::script::with_world(rt, &mut sim, |rt| rt.game.coop_check_out_at_way_out(container));
        log_return(n, || info!("co-op: the host has no strip in force: the checkpoint {container} gives this player's own back: {n} item(s)"));
    }
    let keep = keep_checks(true, agreed);
    // Until placement this is the character's saved location, not a door out.
    if keep && !coop.placed {
        return;
    }
    // Only weapon holds: whole-gear strip containers give their own back.
    let checked: Vec<u32> = rt.game.coop_weapon_holds().into_iter().map(|c| c.0).collect();
    if nothing_held(keep, checked.len(), coop.repl.held_typed.len()) {
        return;
    }
    match back_due(&mut coop.repl.held_typed, keep, &checked, loc.interior.is_some()) {
        Back::All => check_out_on_leave(&mut coop, rt, &mut sim),
        Back::Doors(mut out) => {
            // A cross-interior respawn bypasses the usual outdoor frame.
            coop.repl.held_typed.retain(|&id, state| {
                if matches!(*state, Held::Respawning(from) if loc.interior != Some(from)) {
                    out.push(id);
                    return false;
                }
                true
            });
            for container in out {
                coop.repl.host_held.remove(&container);
                let n = nvf_play::script::with_world(rt, &mut sim, |rt| rt.game.coop_check_out(FormId(container)));
                log_return(n, || info!("co-op: this player left the checkpoint: {} gives its own back: {n} item(s)", FormId(container)));
            }
        }
    }
}

/// Runs before the container menu is built so the player list shows the returned gear.
///
/// A strip container opened in this game (the Hidden Valley footlocker, as the player loots
/// its gear from it in the base game): what it holds of this player's own comes back (a guest
/// stripped with the host, or a solo load that kept the strip, `NotGuestBack::Weapons`); on
/// the host, the host's player getting its gear there gives every member of the strip's party
/// its own back ([`Parties::give_back`], through `fnv_game::Game::coop_checkpoints`) [design,
/// owner 2026-12-11: with shared progression the guest gets the gear back with the host's].
pub(super) fn strip_opened(coop: Res<Coop>, mut opened: MessageReader<nvf_play::OpenContainer>, mut script: Option<ResMut<ScriptState>>, sim: Option<ResMut<nvf_play::sim::SimState>>) {
    let opened: Vec<FormId> = opened.read().map(|o| FormId(o.container)).collect();
    let (Some(rt), Some(mut sim)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim) else { return };
    for c in opened {
        // Dead Money returns gear at its story exit, where the collar comes off.
        if rt.game.coop_dead_money_strip() == Some(c) || !rt.game.is_strip_container(c) {
            continue;
        }
        if !coop.is_guest() && rt.game.coop_checkpoint_holds.remove(&c) {
            info!("co-op: the host's player opens the strip container {c}: the guests stripped with it get their own back");
            rt.game.coop_checkpoints.push((c, -1, None, true));
        }
        if rt.game.coop_checked.contains_key(&c) {
            let n = nvf_play::script::with_world(rt, &mut sim, |rt| rt.game.coop_check_out(c));
            log_return(n, || info!("co-op: this player opens the strip container {c}: its own come back: {n} item(s)"));
        }
    }
}

/// The host's, once for each guest that takes its place in this run: what the guest may still
/// hold in each whole-gear strip container but Dead Money's follows the world the host plays.
/// The host's player stripped there (`fnv_game::Game::coop_host_stripped_in`): the guest is told
/// when the container gives the host's back. Not stripped (a save from before the strip, or the
/// gear given back while the guest was away): the guest gets its own back now, which does nothing
/// for one that holds nothing [design: held gear always comes back]. Dead Money's is the guest's
/// own game to settle (`fnv_game::Game::coop_strip_over`): it stands in the add-on's places, and
/// for a guest whose own story is at it. Not while a load is being put back.
pub(super) fn strips_in_step(mut coop: ResMut<Coop>, mut script: Option<ResMut<ScriptState>>, sim: Option<Res<nvf_play::sim::SimState>>, loading: Option<Res<nvf_play::save::PendingEngine>>) {
    if !coop.is_host() || loading.is_some() {
        return;
    }
    let Some(link) = coop.link.as_ref() else { return };
    let new: Vec<u8> = agreeing_guests(&coop.peers, |id| link.supports_peer(id, nvf_coop::net::WEAPON_CHECK_FEATURE))
        .into_iter()
        .filter(|id| !coop.repl.strips_told.contains(id) && placed_guest(*id, &coop.peers[id]).is_some())
        .collect();
    if new.is_empty() {
        return;
    }
    let (Some(rt), Some(sim)) = (script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim) else { return };
    let dead_money = rt.game.coop_dead_money_strip();
    for c in rt.game.coop_strip_containers().into_iter().filter(|&c| Some(c) != dead_money) {
        let stripped = rt.game.coop_host_stripped_in(&sim.world, c);
        for &id in &new {
            info!("co-op: the strip container {c} and player {}: {}", id + 1, if stripped { "the host is stripped, its own come back with the host's" } else { "the host is not stripped, anything it holds comes back" });
            coop.repl.strip_in_step(id, c.0, stripped);
        }
    }
    coop.repl.strips_told.extend(new);
}

/// What [`guest_door`] keeps between frames: the load order's weapon checks.
#[derive(Default)]
pub(super) struct Casinos {
    checks: Option<Vec<fnv_game::coop::WeaponCheck>>,
}

/// A guest the host's verdict disarms at a door ([`nvf_coop::repl::Effect::DoorCheck`]: it came
/// into a place with a weapon check, the host's player elsewhere or in and disarmed): its own game runs the check's
/// hand-over on its own inventory, as the guard's result does for the host's player (its own
/// Sneak picks the list), and it gets them back at its door out ([`guest_checkout`]). Only
/// while this game is still in that place, and once ([`door_verdict`]).
pub(super) fn guest_door(
    mut coop: ResMut<Coop>,
    loc: Option<Res<Location>>,
    mut script: Option<ResMut<ScriptState>>,
    sim: Option<ResMut<nvf_play::sim::SimState>>,
    mut st: Local<Casinos>,
    mut corner: Option<ResMut<nvf_play::corner_messages::CornerMessages>>,
) {
    if coop.repl.door_verdicts.is_empty() {
        return;
    }
    if coop.link.as_ref().and_then(|link| link.guest_weapon_checks()) != Some(true) {
        coop.repl.door_verdicts.clear();
        return;
    }
    let (Some(loc), Some(rt), Some(mut sim)) = (loc, script.as_deref_mut().and_then(|s| s.rt.as_mut()), sim) else { return };
    let checks = st.checks.get_or_insert_with(|| {
        let found = fnv_game::coop::weapon_checks_of(rt.game.data);
        info!("co-op: {} weapon check(s) found in the data", found.len());
        found
    });
    for (container, cell) in std::mem::take(&mut coop.repl.door_verdicts) {
        let c = FormId(container);
        match door_verdict(loc.interior, cell, rt.game.coop_weapons_checked(c)) {
            Verdict::Left => info!("co-op: the host's door check for {c} in {} finds this player gone from there: nothing handed over", FormId(cell)),
            Verdict::Held => info!("co-op: the host's door check for {c}: this player's own are held there already, nothing more"),
            Verdict::HandOver => {
                let Some(check) = checks.iter().find(|k| k.container == c) else {
                    info!("co-op: the host's door check for {c}: no such weapon check in this game's data, nothing handed over");
                    continue;
                };
                let n = nvf_play::script::with_world(rt, &mut sim, |rt| rt.game.coop_weapon_check_in(check));
                info!("co-op: this player enters a place with a weapon check ({c}), on the host's verdict: {n} item(s) handed over, kept for it");
                coop.repl.held_typed.insert(container, Held::Indoors);
                hand_over_notice(corner.as_deref_mut(), n);
            }
        }
    }
}

/// Tell this player in the corner that `taken` of its weapons were handed over, by the door's
/// check or with the host's party; nothing when none were.
pub(super) fn hand_over_notice(corner: Option<&mut nvf_play::corner_messages::CornerMessages>, taken: i32) {
    if let Some(m) = corner.filter(|_| taken > 0) {
        m.push(fnv_util::words::tr("Your weapons are held until you leave.").into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_items_actually_returned_are_reported() {
        let mut reported = Vec::new();
        for n in [0, 3, 0] {
            log_return(n, || reported.push(n));
        }
        assert_eq!(reported, [3]);
    }

    const CASINO: Place = Place::Interior(0x10);
    const STREET: Place = Place::Exterior(0x20);
    const BOX: u32 = 0x30;

    #[test]
    fn accept_each_negotiated_deposit_and_its_return() {
        for code in [40, -1] {
            assert!(accept_part(code, false));
            assert!(accept_part(code, true));
        }
        assert!(!accept_part(47, false));
    }

    #[test]
    fn a_kept_strip_waits_for_the_way_out_past_the_finale() {
        let mut kept = false;
        assert!(strip_stays(&mut kept, true, true));
        // The finale's stage is done, the bunker's door still ahead.
        assert!(strip_stays(&mut kept, true, false));
        // The door gave the items back.
        assert!(!strip_stays(&mut kept, false, false));
        // A load made past the finale: never kept, so given back.
        assert!(!strip_stays(&mut kept, true, false));
    }

    #[test]
    fn a_strip_is_given_back_once_it_was_over_for_a_while_without_a_break() {
        let (mut since, over) = (None, Some(FormId(BOX)));
        assert_eq!(strip_over_for(&mut since, over, 10.0), None);
        assert_eq!(strip_over_for(&mut since, over, 14.0), None);
        // The host lost, loading or stripped again: from the start.
        assert_eq!(strip_over_for(&mut since, None, 14.5), None);
        assert_eq!(strip_over_for(&mut since, over, 16.0), None);
        assert_eq!(strip_over_for(&mut since, over, 20.0), None);
        assert_eq!(strip_over_for(&mut since, over, 21.0), over);
    }

    #[test]
    fn a_guest_joining_or_behind_a_loading_screen_is_checked_once_it_stands_there() {
        use nvf_coop::net::PlayerState;
        for bit in [more_flag::JOINING, more_flag::LOADING] {
            let mut peer = Peer::default();
            let mut state = PlayerState::at(CASINO, [0.0; 3], 0.0);
            state.more |= bit;
            peer.samples.push_back((0.0, state));
            let guests: Vec<_> = placed_guest(1, &peer).into_iter().collect();
            let mut parties = Parties::default();
            assert!(parties.check(0.0, CASINO, BOX, 40, 0, (&guests, &[])).is_empty());
            assert!(parties.late(1.0, &guests, |_, _| false).is_empty());

            state.more &= !bit;
            peer.samples.push_back((2.0, state));
            let guests: Vec<_> = placed_guest(1, &peer).into_iter().collect();
            assert_eq!(Doors::default().entered(&guests, &[1]), [(1, 0x10)]);
            assert_eq!(ids(&parties.late(2.0, &guests, |_, _| false)), [1]);
            peer.lost = true;
            assert_eq!(placed_guest(1, &peer), None);
        }
    }

    #[test]
    fn a_refused_check_goes_again_before_a_later_one_and_holds_up_no_other_guest() {
        let door = Effect::DoorCheck { container: BOX, cell: 0x10 };
        let back = Effect::Checkpoint { container: BOX, code: -1, except: 0, back: true };
        let mut pending = PendingChecks::default();
        pending.push(1, door.clone());
        pending.push(2, door.clone());
        let mut sent = Vec::new();
        pending.flush(|id, e| {
            if id == 1 {
                return false;
            }
            sent.push((id, e.clone()));
            true
        });
        assert_eq!(sent, [(2, door.clone())]);
        pending.push(1, back.clone());
        pending.push(3, door.clone());
        pending.forget(3);
        for _ in 0..2 {
            pending.flush(|id, e| {
                sent.push((id, e.clone()));
                true
            });
        }
        assert_eq!(sent, [(2, door.clone()), (1, door), (1, back)], "once each, in order, none to a player that left");
    }

    #[test]
    fn a_player_that_starts_its_game_again_is_checked_anew() {
        let guests = [(1, CASINO)];
        let mut doors = Doors::default();
        assert_eq!(doors.entered(&guests, &[1]), [(1, 0x10)]);
        assert!(doors.entered(&guests, &[1]).is_empty());
        doors.forget(1);
        assert_eq!(doors.entered(&guests, &[1]), [(1, 0x10)]);
        let mut parties = Parties::default();
        assert_eq!(ids(&parties.check(0.0, CASINO, BOX, 40, 0, (&guests, &[]))), [1]);
        parties.forget(1);
        assert_eq!(ids(&parties.late(1.0, &guests, |_, _| false)), [1]);
    }

    #[test]
    fn a_guest_told_of_the_hosts_older_strip_gets_its_own_back_with_the_hosts_and_hands_nothing_over() {
        let mut p = Parties::default();
        p.told_of_return(BOX, 1);
        p.told_of_return(BOX, 2);
        p.told_of_return(BOX, 2);
        assert!(p.late(0.0, &[(3, Place::Interior(0))], |_, _| true).is_empty(), "no window");
        p.prune(0.0, &[1, 2]);
        assert_eq!(ids(&p.give_back(BOX)), [1, 2]);
        assert!(p.give_back(BOX).is_empty());
    }

    #[test]
    fn strip_parties_and_retries_follow_each_guests_agreement() {
        let peers = BTreeMap::from([(1, Peer::default()), (2, Peer::default()), (3, Peer::default())]);
        let known = agreeing_guests(&peers, |id| id != 2);
        assert_eq!(known, [1, 3]);
        let placed: Vec<_> = known.iter().map(|&id| (id, CASINO)).collect();
        let mut parties = Parties::default();
        let mut pending = PendingChecks::default();
        let sent = parties.check(0.0, CASINO, BOX, -1, 0, (&placed, &[1, 2]));
        assert_eq!(ids(&sent), [1], "sharing alone is insufficient");
        for (id, effect) in sent {
            pending.push(id, effect);
        }
        pending.flush(|_, _| false);
        parties.told_of_return(BOX, 3);
        let remaining = agreeing_guests(&peers, |id| id == 3);
        pending.prune(&remaining);
        parties.prune(1.0, &remaining);
        pending.flush(|_, _| panic!("a stale strip was retried"));
        assert_eq!(ids(&parties.give_back(BOX)), [3]);
    }

    #[test]
    fn a_stream_reset_during_a_strip_returns_each_guests_gear_once() {
        let mut p = Parties::default();
        p.check(0.0, CASINO, BOX, -1, 0, (&[(1, CASINO)], &[1]));
        p.told_of_return(BOX, 1);
        p.told_of_return(BOX, 2);
        assert_eq!(ids(&p.give_back(BOX)), [1, 2]);
    }

    fn ids(v: &[(u8, Effect)]) -> Vec<u8> {
        v.iter().map(|(i, _)| *i).collect()
    }

    #[test]
    fn a_load_whose_carried_join_is_not_answered_yet_gives_nothing_back() {
        // The run a guest's load starts: its join is on its way, the host has not welcomed it.
        assert_eq!(not_guest_back(false, true, false), NotGuestBack::Nothing);
        // The run that handed its lobby to that one.
        assert_eq!(not_guest_back(true, false, true), NotGuestBack::Nothing);
    }

    #[test]
    fn a_solo_load_of_a_save_made_inside_the_sierra_madre_keeps_the_strip_and_the_collar() {
        // No lobby, no join: a casino's weapons come back; Dead Money's strip and the add-on's
        // gear stay for the way out only with shared progression at that quest state
        // (`Game::coop_strip_kept_on_solo_load`, tested in fnv-game).
        assert_eq!(not_guest_back(false, false, false), NotGuestBack::Weapons);
    }

    #[test]
    fn only_a_real_leave_from_a_hosts_game_gives_everything_back() {
        assert_eq!(not_guest_back(false, false, true), NotGuestBack::All);
    }

    #[test]
    fn refusal_checks_for_a_story_hold_even_without_weapons() {
        assert!(!nothing_held(false, 0, 0));
        assert!(nothing_held(true, 0, 0));
        assert!(!nothing_held(true, 1, 0));
        assert!(!nothing_held(true, 0, 1));
    }

    #[test]
    fn the_guests_with_the_host_answer_with_it_and_a_guest_elsewhere_does_not() {
        let mut p = Parties::default();
        let sent = p.check(100.0, CASINO, BOX, 40, 0x40, (&[(1, CASINO), (2, STREET), (3, CASINO)], &[]));
        assert_eq!(ids(&sent), vec![1, 3], "the two in the casino, the one outside not");
        assert!(sent.iter().all(|(_, e)| matches!(e, Effect::Checkpoint { container: BOX, code: 40, back: false, .. })));
    }

    #[test]
    fn a_guest_coming_in_during_the_greeting_answers_with_the_party_once() {
        let mut p = Parties::default();
        p.check(100.0, CASINO, BOX, 40, 0, (&[(1, CASINO)], &[]));
        // Player 2 walks in 5 s later: handed over, once.
        let guests = [(1, CASINO), (2, CASINO)];
        assert_eq!(ids(&p.late(105.0, &guests, |_, _| false)), vec![2]);
        assert!(p.late(106.0, &guests, |_, _| false).is_empty(), "no second dialogue, no second hand-over");
    }

    #[test]
    fn a_guest_coming_in_after_the_greeting_is_not_in_the_party() {
        let mut p = Parties::default();
        p.check(100.0, CASINO, BOX, 40, 0, (&[(1, CASINO)], &[]));
        assert!(p.late(100.0 + PARTY_WINDOW + 1.0, &[(2, CASINO)], |_, _| false).is_empty());
    }

    #[test]
    fn the_container_giving_back_gives_each_member_its_own_back_and_ends_the_party() {
        let mut p = Parties::default();
        p.check(100.0, CASINO, BOX, 40, 0, (&[(1, CASINO), (3, CASINO)], &[]));
        let back = p.give_back(BOX);
        assert_eq!(ids(&back), vec![1, 3]);
        assert!(back.iter().all(|(_, e)| matches!(e, Effect::Checkpoint { back: true, .. })));
        assert!(p.give_back(BOX).is_empty(), "once");
        assert!(p.0.is_empty());
    }

    #[test]
    fn a_give_back_with_no_guest_in_is_kept_the_checks_are_not() {
        let mut v = vec![(FormId(BOX), 40, None, false), (FormId(BOX), -1, None, true)];
        v.push((FormId(BOX), -1, None, true));
        keep_backs(&mut v);
        assert_eq!(v, vec![(FormId(BOX), -1, None, true)]);
    }

    #[test]
    fn a_party_whose_members_are_gone_goes_after_its_greeting() {
        let mut p = Parties::default();
        p.check(100.0, CASINO, BOX, 40, 0, (&[(1, CASINO), (3, CASINO)], &[]));
        assert!(p.check(100.0, CASINO, BOX + 1, 47, 0, (&[(1, CASINO)], &[])).is_empty(), "ammo is no weapon check");
        p.prune(105.0, &[1]);
        assert_eq!(p.0[0].members.iter().copied().collect::<Vec<_>>(), vec![1]);
        p.prune(106.0, &[]);
        assert_eq!(p.0.len(), 1, "an empty party stays while a late guest may still come");
        p.prune(100.0 + PARTY_WINDOW + 1.0, &[]);
        assert!(p.0.is_empty());
        // A member whose give-back was dropped is cleaned up with it.
        p.check(200.0, CASINO, BOX, 40, 0, (&[(1, CASINO)], &[]));
        p.give_back(BOX);
        assert!(p.0.is_empty());
    }

    #[test]
    fn a_late_guest_hands_over_at_the_door_when_the_host_inside_handed_over() {
        let cell = 0x10;
        let mut p = Parties::default();
        // The host was checked alone, long ago, and is still in.
        p.check(100.0, CASINO, BOX, 40, 0, (&[], &[]));
        let now = 100.0 + PARTY_WINDOW + 60.0;
        p.prune(now, &[1]);
        let late = p.late(now, &[(1, CASINO)], |_, _| false);
        assert!(late.is_empty(), "the greeting is over: no party for it");
        // The host's game says its player's weapons are at the container (its record of the
        // check, or a loaded save's container holding them).
        let call = door_call(door(Some(CASINO), None, cell), true, !late.is_empty());
        assert_eq!(call, DoorCall::HostDisarmed);
        assert!(call.sends());
        // The guest's game: handed over once, back at its own door out; the host's later
        // give-back names no member, and one that did reach it would not arm it inside.
        assert_eq!(door_verdict(Some(cell), cell, false), Verdict::HandOver);
        assert!(p.give_back(BOX).is_empty(), "no member: no give-back message");
        assert!(!host_back_returns(Some(Held::Indoors), true));
        let mut held = BTreeMap::from([(BOX, Held::Indoors)]);
        assert_eq!(back_due(&mut held, true, &[BOX], false), Back::Doors(vec![BOX]));
    }

    #[test]
    fn a_guest_coming_in_while_the_greeting_plays_answers_with_the_party_and_gets_no_door_check() {
        let cell = 0x10;
        let mut p = Parties::default();
        p.check(100.0, CASINO, BOX, 40, 0, (&[], &[]));
        let late = p.late(105.0, &[(1, CASINO)], |_, _| false);
        assert_eq!(ids(&late), vec![1]);
        let call = door_call(door(Some(CASINO), None, cell), true, !late.is_empty());
        assert_eq!(call, DoorCall::Party);
        assert!(!call.sends(), "one message, the party's");
        // A member that went out (its own back at its door out) and comes in again while the
        // greeting still plays is not taken by the party twice: the door takes it.
        assert!(p.late(110.0, &[(1, CASINO)], |_, _| false).is_empty());
        assert_eq!(door_call(door(Some(CASINO), None, cell), true, false), DoorCall::HostDisarmed);
    }

    #[test]
    fn a_guest_in_before_the_host_answers_keeps_its_own_until_the_answer_takes_it() {
        let cell = 0x10;
        let mut p = Parties::default();
        // The host is in, the greeter not answered: no check made yet.
        let call = door_call(door(Some(CASINO), None, cell), false, false);
        assert_eq!(call, DoorCall::HostArmed);
        assert!(!call.sends());
        // The answer, minutes later: everyone in the place, however long it has been there.
        assert_eq!(ids(&p.check(500.0, CASINO, BOX, 40, 0, (&[(1, CASINO), (2, STREET)], &[]))), vec![1]);
    }

    #[test]
    fn a_guest_coming_in_to_a_host_that_is_not_disarmed_gets_no_door_check() {
        let cell = 0x10;
        // Never checked, its own given back while still in, or a save loaded with the host
        // inside and its weapons on it: the host's game says not checked.
        let call = door_call(door(Some(CASINO), None, cell), false, false);
        assert_eq!(call, DoorCall::HostArmed);
        assert!(!call.sends());
        // A save loaded with the host outside: the alone case by where the host is, whatever
        // a container holds.
        assert_eq!(door_call(door(Some(STREET), None, cell), false, false), DoorCall::Alone);
        // A save loaded with the host inside and disarmed: checked, read from the container.
        assert!(door_call(door(Some(CASINO), None, cell), true, false).sends());
        // The host elsewhere is the alone case whatever its checks; on its way, its check decides.
        assert!(door_call(Door::HandOver, false, false).sends());
        assert!(!door_call(Door::HostComing, true, false).sends());
        assert!(!door_call(Door::HostUnknown, true, false).sends());
    }

    #[test]
    fn the_whole_gear_strip_takes_only_the_guests_sharing_progress_with_the_host() {
        let mut p = Parties::default();
        // Players 1 and 3 with the host in the bunker, 1 sharing quest progress; 2 elsewhere.
        let sent = p.check(100.0, CASINO, BOX, -1, 0, (&[(1, CASINO), (2, STREET), (3, CASINO)], &[1, 2]));
        assert_eq!(ids(&sent), vec![1], "3 plays its own story, 2 is not there");
        assert!(sent.iter().all(|(_, e)| matches!(e, Effect::Checkpoint { container: BOX, code: -1, back: false, .. })));
        // A sharing guest coming in at once answers with it; one that does not share, not.
        assert_eq!(ids(&p.late(105.0, &[(2, CASINO), (4, CASINO)], |_, id| id == 2)), vec![2]);
        // The host's gear given back: each member's comes back with it.
        assert_eq!(ids(&p.give_back(BOX)), vec![1, 2]);
    }

    #[test]
    fn with_nobody_sharing_the_whole_gear_strip_takes_no_guest() {
        let mut p = Parties::default();
        assert!(p.check(100.0, CASINO, BOX, -1, 0, (&[(1, CASINO)], &[])).is_empty());
    }

    #[test]
    fn a_weapon_check_takes_every_guest_there_sharing_or_not() {
        let mut p = Parties::default();
        assert_eq!(ids(&p.check(100.0, CASINO, BOX, 40, 0, (&[(1, CASINO), (3, CASINO)], &[3]))), vec![1, 3]);
    }

    #[test]
    fn the_strip_counts_the_party_where_the_host_stood_before_the_script_moved_it() {
        let bunker = Place::Interior(0x50);
        let below = Place::Interior(0x51);
        assert_eq!(party_place(-1, Some(below), Some(bunker)), Some(bunker), "the escort's box strips and moves the host in one run");
        assert_eq!(party_place(40, Some(below), Some(bunker)), Some(below), "a casino's check: where the host is");
        assert_eq!(party_place(-1, Some(below), Some(STREET)), Some(below), "came in from outdoors: where it is now");
        assert_eq!(party_place(-1, Some(below), None), Some(below));
        assert_eq!(party_place(-1, None, Some(STREET)), None, "outdoors: no party");
    }

    #[test]
    fn repeated_deposits_do_not_accumulate_parties_or_identical_retries() {
        let mut parties = Parties::default();
        let mut pending = PendingChecks::default();
        for tick in 0..100 {
            for (id, e) in parties.check(tick as f32, CASINO, BOX, 40, 0, (&[(1, CASINO)], &[])) {
                pending.push(id, e);
            }
            pending.flush(|_, _| false);
            parties.prune(tick as f32, &[1, 2]);
        }
        assert_eq!(parties.0.len(), 1);
        assert_eq!(pending.0[&1].len(), 1);
        pending.push(1, Effect::Checkpoint { container: BOX, code: -1, except: 0, back: true });
        pending.push(1, Effect::Checkpoint { container: BOX, code: 40, except: 0, back: false });
        assert_eq!(pending.0[&1].len(), 3, "a return separates two checks");
        assert_eq!(ids(&parties.late(100.0, &[(2, CASINO)], |_, _| false)), [2]);
        assert_eq!(ids(&parties.give_back(BOX)), [1, 2]);
    }

    #[test]
    fn a_renewed_greeting_can_take_an_old_member_again_and_still_owes_absentees() {
        let mut parties = Parties::default();
        parties.check(0.0, CASINO, BOX, 40, 0, (&[(1, CASINO), (2, CASINO)], &[]));
        parties.check(30.0, CASINO, BOX, 40, 0, (&[(3, CASINO)], &[]));
        assert_eq!(ids(&parties.late(31.0, &[(1, CASINO)], |_, _| false)), [1]);
        assert_eq!(ids(&parties.give_back(BOX)), [1, 2, 3]);
    }

    #[test]
    fn dead_moneys_strip_takes_the_guests_there_once_each_and_returns_them_once() {
        // Sharing or not: the caller names every guest beside the host for it.
        let mut p = Parties::default();
        let sent = p.check(100.0, CASINO, BOX, -1, 0, (&[(1, CASINO), (2, STREET)], &[1]));
        assert_eq!(ids(&sent), vec![1], "2 is not there");
        assert!(matches!(sent[0].1, Effect::Checkpoint { container: BOX, code: -1, back: false, .. }));
        // One still behind its loading screen at the strip is taken when it stands there.
        assert_eq!(ids(&p.late(105.0, &[(1, CASINO), (3, CASINO)], |_, _| true)), vec![3]);
        assert!(p.late(106.0, &[(1, CASINO), (3, CASINO)], |_, _| true).is_empty());
        // The strip told twice still makes one return each.
        p.check(107.0, CASINO, BOX, -1, 0, (&[(1, CASINO)], &[1]));
        assert_eq!(ids(&p.give_back(BOX)), vec![1, 3]);
        assert!(p.give_back(BOX).is_empty());
        assert!(p.late(108.0, &[(4, CASINO)], |_, _| true).is_empty(), "over: a late guest is not stripped after the return");
    }

    #[test]
    fn a_host_that_loaded_since_the_strip_still_returns_each_guests_gear_once() {
        // A new run knows no party; one guest was named by both the strip and the way out.
        let mut p = Parties::default();
        p.check(0.0, CASINO, BOX, -1, 0, (&[(1, CASINO)], &[1]));
        p.told_of_return(BOX, 1);
        p.told_of_return(BOX, 2);
        assert!(p.late(1.0, &[(3, Place::Interior(0))], |_, _| true).is_empty(), "nobody hands over for a return");
        assert_eq!(ids(&p.give_back(BOX)), vec![1, 2]);
        assert!(p.give_back(BOX).is_empty());
        // The guest's game gives a strip back wherever it stands: it has no door out.
        assert!(host_back_returns(None, true) && host_back_returns(None, false));
        // And a strip told again finds the gear held: nothing more is taken.
        assert!(skip_host_part(true, false));
    }

    #[test]
    fn a_hand_over_made_outdoors_is_returned_at_the_door_out_too() {
        let mut held = BTreeMap::from([(BOX, Held::Fresh)]);
        assert!(settle(&mut held, false).is_empty(), "handed over outdoors: nothing yet");
        assert_eq!(held[&BOX], Held::Outdoors);
        assert!(settle(&mut held, true).is_empty());
        assert_eq!(held[&BOX], Held::Indoors, "in now");
        assert_eq!(settle(&mut held, false), vec![BOX], "out again: back");
        assert!(held.is_empty());
    }

    #[test]
    fn held_weapons_are_held_again_after_a_load_and_forgotten_once_returned() {
        let mut held = BTreeMap::new();
        adopt(&mut held, &[BOX]);
        assert_eq!(held[&BOX], Held::Indoors);
        assert_eq!(settle(&mut held, false), vec![BOX], "loaded outdoors: back at once, no host give-back will come");
        adopt(&mut held, &[BOX]);
        adopt(&mut held, &[]);
        assert!(held.is_empty());
    }

    #[test]
    fn the_host_leaving_does_not_arm_a_guest_still_inside_its_own_door_out_does() {
        // Handed over with the party, in the casino.
        let mut held = BTreeMap::from([(BOX, Held::Fresh)]);
        assert_eq!(back_due(&mut held, true, &[BOX], true), Back::Doors(vec![]));
        assert_eq!(held[&BOX], Held::Indoors);
        // The host walks out: its give-back reaches this game, still inside.
        assert!(!host_back_returns(held.get(&BOX).copied(), true), "the casino keeps them until this player leaves");
        assert_eq!(back_due(&mut held, true, &[BOX], true), Back::Doors(vec![]), "still inside: still held");
        assert_eq!(held[&BOX], Held::Indoors);
        // This player walks out: back, once.
        assert_eq!(back_due(&mut held, true, &[BOX], false), Back::Doors(vec![BOX]));
        assert!(held.is_empty());
        assert_eq!(back_due(&mut held, true, &[], false), Back::Doors(vec![]), "once");
    }

    #[test]
    fn a_guest_leaving_with_the_host_gets_its_own_at_the_door_out_once() {
        // The host's give-back comes while this game still travels out (its place still the
        // casino): not returned by it, then by the door out.
        let mut held = BTreeMap::from([(BOX, Held::Indoors)]);
        assert!(!host_back_returns(held.get(&BOX).copied(), true));
        assert_eq!(back_due(&mut held, true, &[BOX], false), Back::Doors(vec![BOX]));
        assert_eq!(back_due(&mut held, true, &[], false), Back::Doors(vec![]), "not twice");
        // The other order: out first (the door out returned them), the give-back after it finds
        // no hold of this game's and returns what the game still holds there: nothing.
        let mut held = BTreeMap::from([(BOX, Held::Indoors)]);
        assert_eq!(back_due(&mut held, true, &[BOX], false), Back::Doors(vec![BOX]));
        assert!(host_back_returns(held.get(&BOX).copied(), false));
        assert!(held.is_empty());
    }

    #[test]
    fn a_hand_over_that_came_outdoors_comes_back_with_the_hosts_give_back() {
        let mut held = BTreeMap::from([(BOX, Held::Fresh)]);
        assert!(host_back_returns(held.get(&BOX).copied(), false), "check and give-back in one frame, outdoors");
        assert!(!host_back_returns(held.get(&BOX).copied(), true), "the same inside: its own door out gives them back");
        assert_eq!(back_due(&mut held, true, &[BOX], false), Back::Doors(vec![]));
        assert!(host_back_returns(held.get(&BOX).copied(), false), "never in: no door out to pass");
        assert!(host_back_returns(None, true), "no weapon hold of this game's (Dead Money's strip): its story's give-back");
    }

    #[test]
    fn reconnecting_to_a_host_without_checks_returns_weapons_even_indoors() {
        let mut held = BTreeMap::from([(BOX, Held::Indoors)]);
        for agreed in [Some(true), None] {
            assert_eq!(back_due(&mut held, keep_checks(true, agreed), &[BOX], true), Back::Doors(vec![]));
        }
        assert_eq!(back_due(&mut held, keep_checks(true, Some(false)), &[BOX], true), Back::All);
        assert!(held.is_empty());
    }

    #[test]
    fn a_player_that_is_no_guest_any_more_gets_everything_back_at_once() {
        // Inside, the host gone or the link lost: nothing waits for a door.
        let mut held = BTreeMap::from([(BOX, Held::Indoors), (BOX + 1, Held::Outdoors), (BOX + 2, Held::Fresh)]);
        assert_eq!(back_due(&mut held, false, &[], true), Back::All);
        assert!(held.is_empty(), "nothing stays held");
        assert_eq!(back_due(&mut held, false, &[], false), Back::All);
    }

    #[test]
    fn the_host_hears_a_guest_come_into_an_interior_once() {
        let mut d = Doors::default();
        assert!(d.entered(&[(1, STREET)], &[1]).is_empty(), "first heard outdoors: no door");
        assert_eq!(d.entered(&[(1, CASINO), (2, STREET)], &[1, 2]), vec![(1, 0x10)]);
        assert!(d.entered(&[(1, CASINO), (2, STREET)], &[1, 2]).is_empty(), "once");
        // Out and in again is a coming in again.
        assert!(d.entered(&[(1, STREET)], &[1, 2]).is_empty(), "out: no door check outdoors");
        assert_eq!(d.entered(&[(1, CASINO)], &[1, 2]), vec![(1, 0x10)]);
    }

    #[test]
    fn the_first_place_a_guest_is_heard_in_is_a_coming_in() {
        let cell = 0x10;
        // Joined (or dropped and joined again) standing in the casino: an entry, by the same rule.
        let mut d = Doors::default();
        assert_eq!(d.entered(&[(1, CASINO)], &[1]), vec![(1, cell)]);
        assert!(door_call(door(Some(STREET), None, cell), false, false).sends(), "the host elsewhere: it hands over");
        assert!(door_call(door(Some(CASINO), None, cell), true, false).sends(), "the host there and disarmed: it hands over");
        assert!(!door_call(door(Some(CASINO), None, cell), false, false).sends(), "the host there, not checked: nothing");
        // While it is joining it is not heard (its place is its own save's); gone or joining
        // again it is forgotten, and its first place after that is a coming in again.
        assert!(d.entered(&[], &[]).is_empty());
        assert_eq!(d.entered(&[(1, CASINO)], &[1]), vec![(1, cell)]);
        // First heard outdoors: nothing; in an interior, the caller finds whether it has a check
        // (one without has no container, and nothing is sent).
        let mut d = Doors::default();
        assert!(d.entered(&[(2, STREET)], &[2]).is_empty());
        assert_eq!(d.entered(&[(3, Place::Interior(0x11))], &[2, 3]), vec![(3, 0x11)]);
        // A guest whose own are held there already (its save holds them, or it kept its link
        // through the host's load) takes nothing more.
        assert_eq!(door_verdict(Some(cell), cell, true), Verdict::Held);
        assert_eq!(door_verdict(Some(cell), cell, false), Verdict::HandOver);
    }

    #[test]
    fn a_guest_the_hosts_travel_brings_in_is_not_checked_at_the_door_and_answers_with_the_host() {
        let cell = 0x10;
        // A script moved the host into the casino and the guest went along. The guest is heard
        // there once its loading screen is down; the host's own game is there.
        let mut d = Doors::default();
        d.entered(&[(1, STREET)], &[1]);
        assert_eq!(d.entered(&[(1, CASINO)], &[1]), vec![(1, cell)]);
        assert_eq!(door(Some(CASINO), Some(CASINO), cell), Door::HostThere);
        // The script has put the host's player there, its game's travel not yet gone out.
        assert_eq!(door(Some(STREET), Some(CASINO), cell), Door::HostComing);
        // Nothing was taken at the door: the host's check takes the guest's own.
        let mut p = Parties::default();
        assert_eq!(ids(&p.check(100.0, CASINO, BOX, 40, 0, (&[(1, CASINO)], &[]))), vec![1]);
        assert!(!skip_host_part(false, false), "not held from the door: the host's check applies");
    }

    #[test]
    fn a_guest_walking_in_behind_a_host_still_behind_its_loading_screen_is_not_checked_at_the_door() {
        let cell = 0x10;
        // The host went through the door first; its loading screen is up and its state still
        // says the street to the guests. Its own game knows better: its travel has gone out
        // (its place is the casino), or waits for the screen (it is going there).
        assert_eq!(door(Some(CASINO), Some(CASINO), cell), Door::HostThere);
        assert_eq!(door(Some(STREET), Some(CASINO), cell), Door::HostComing);
        // The screen down: there, no travel.
        assert_eq!(door(Some(CASINO), None, cell), Door::HostThere);
    }

    #[test]
    fn a_guest_coming_in_alone_hands_over_at_the_door_on_the_hosts_verdict() {
        let cell = 0x10;
        assert_eq!(door(Some(STREET), None, cell), Door::HandOver, "the host elsewhere, standing still");
        assert_eq!(door(Some(STREET), Some(Place::Interior(0x11)), cell), Door::HandOver, "the host on its way to another place");
        assert_eq!(door(Some(Place::Interior(0x11)), Some(STREET), cell), Door::HandOver);
        assert_eq!(door(None, None, cell), Door::HostUnknown, "no player in the host's world yet");
        // The guest, still in the place: its own go to the container, once.
        assert_eq!(door_verdict(Some(cell), cell, false), Verdict::HandOver);
        assert_eq!(door_verdict(Some(cell), cell, true), Verdict::Held, "the verdict again: not taken twice");
        // The host comes in later and is checked: the guest's own hand-over stands.
        assert!(skip_host_part(true, false));
    }

    #[test]
    fn a_guest_coming_in_where_the_host_is_is_not_checked_at_the_door() {
        let cell = 0x10;
        assert_eq!(door(Some(CASINO), None, cell), Door::HostThere);
        assert_eq!(door(Some(CASINO), Some(STREET), cell), Door::HostThere, "the host about to leave is still there");
        // Not checked itself: no door check for the guest.
        assert_eq!(door_call(door(Some(CASINO), None, cell), false, false), DoorCall::HostArmed);
    }

    #[test]
    fn a_verdict_that_comes_after_the_guest_left_takes_nothing_and_leaves_nothing_stuck() {
        let cell = 0x10;
        // Out again before the verdict came, or on into another interior: nothing is taken.
        assert_eq!(door_verdict(None, cell, false), Verdict::Left);
        assert_eq!(door_verdict(Some(0x11), cell, false), Verdict::Left);
        assert_eq!(door_verdict(None, cell, true), Verdict::Left);
        // On its way out, its game still in the place: handed over, and the door out returns it, once.
        assert_eq!(door_verdict(Some(cell), cell, false), Verdict::HandOver);
        let mut held = BTreeMap::from([(BOX, Held::Indoors)]);
        assert_eq!(back_due(&mut held, true, &[BOX], false), Back::Doors(vec![BOX]));
        assert_eq!(back_due(&mut held, true, &[], false), Back::Doors(vec![]), "not twice");
        // A verdict heard again after that finds it gone: nothing taken outdoors.
        assert_eq!(door_verdict(None, cell, false), Verdict::Left);
    }

    #[test]
    fn a_guest_disarmed_at_the_door_stays_so_when_the_host_leaves_and_gets_its_own_at_its_door_out() {
        // Disarmed at the door on the host's verdict; the host came in after it, was checked and left.
        let mut held = BTreeMap::from([(BOX, Held::Indoors)]);
        assert!(skip_host_part(true, false), "the host's check does not take again");
        assert!(!host_back_returns(held.get(&BOX).copied(), true), "the host's give-back does not arm it inside");
        assert_eq!(back_due(&mut held, true, &[BOX], true), Back::Doors(vec![]));
        assert_eq!(back_due(&mut held, true, &[BOX], false), Back::Doors(vec![BOX]), "its own door out");
        assert!(held.is_empty());
        // Or it stops being a guest while disarmed: everything back at once.
        let mut held = BTreeMap::from([(BOX, Held::Indoors)]);
        assert_eq!(back_due(&mut held, false, &[], true), Back::All);
        assert!(held.is_empty());
    }

    #[test]
    fn each_part_of_the_hosts_check_applies_only_its_own_entry_is_skipped() {
        assert!(skip_host_part(true, false), "this game's own entry took them");
        assert!(!skip_host_part(true, true), "the host's first part: the second applies too");
        assert!(!skip_host_part(false, false));
    }
}
