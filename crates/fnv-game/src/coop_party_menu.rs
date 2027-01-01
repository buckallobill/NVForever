//! Party mode: a guest's use of a story object whose answer the host's world reads
//! (`docs/design/coop-quest-sync.md` §8) [design: NVForever's own; the original has one player].
//!
//! A world object's script shows a message box when the player uses it and reads the
//! player's button in its own GameMode block (e.g. `HVRangerRadioScript`, SCPT `0x000ACD53`,
//! on REFR `0x000ACDA3`, showing MESG `0x000AF687` from `OnActivate` and reading
//! `GetButtonPressed` in `GameMode`). A co-op guest's game runs no world object's GameMode
//! (`Game::world_logic_off`), so the guest saw the box and its pick was lost.
//!
//! With Party mode on, such an object runs on the host's world for the guest, as the guest's
//! conversations do (`crate::coop_party`):
//!
//! - **The guest asks** ([`Request::Activate`]) instead of running the object's OnActivate
//!   itself ([`Game::party_routes_activation`]): an object, not an actor, whose script has an
//!   OnActivate block and reads a button (`GetButtonPressed`), and that is not one a guest's
//!   game already runs itself (`Game::guest_own_refs`).
//! - **The host uses it for the guest** ([`Game::party_activate`]): within reach of that guest,
//!   with the guest's items and character in the player's place (`Game::party_swap`), so the
//!   box's button conditions (a skill check, etc.) are the guest's. A box the script shows
//!   is not shown on the host's screen; it goes back to the guest ([`MenuThen::Shown`]).
//! - **The guest's game shows that box** and sends the button picked ([`Request::Button`]).
//! - **The host runs the pick** ([`Game::party_button`]): the button goes to the script that
//!   showed the box and that script's GameMode block runs at once, in the same swap; a script
//!   that reads its button in a MenuMode block instead has that one run first, as if the box
//!   were still up (`Game::party_button_in_menu`, #9950). What it
//!   does acts on the host's world and reaches every player as the host's world does; a change
//!   to the guest's items comes back in the answer ([`MenuReply::items`]). A next box the
//!   script shows goes back the same way, a box with no choices too (e.g. MESG `0x000AF683`):
//!   the guest reads it and its OK goes back as button 0, which a script waiting on an OK box
//!   reads (`crate::functions::misc` ShowMessage: a box without buttons answers 0).
//!
//! **An object or a terminal that moves a quest** (#10012) runs on the host the same way, box or
//! not: its script is the story's, and a guest's own run of it asked and changed the guest's own
//! quests (HELIOS One's Reflector Control Panel, REFR `0x000E07DF`, told a guest to configure
//! the satellites the host had configured; its mainframe, TERM `0x000E28B8`, listed no item to
//! arm them) [observed: two games, issue #10012].
//!
//! - An object whose OnActivate block changes a story quest ([`Game::party_quest_object`]). One
//!   that does anything only the user's own game can do (a menu on the screen, the player's
//!   place or controls, a conversation, the object's own default use) stays the guest's own, and
//!   reads the host's quests (`Game::host_story`).
//! - A terminal's menu is asked of the host's quests (`Game::reads_host`), and a picked item
//!   whose result script changes a story quest is run by the host ([`Request::Terminal`],
//!   [`Game::party_terminal`]). The guest's screen shows the item's text, note and sub menu.
//!
//! A talk the script begins, and a box it shows later than that, are `crate::coop_party_use`'s
//! (#9950).
//!
//! Nothing above runs for a game alone or with Party mode off: single player is unchanged.
//!
//! Shared mechanisms (#9023) use the object route with either Party setting. The guest
//! waits for the world's animation, so even a lost answer cannot leave a local latch set.
//! Their scripts change no quest and read no button, so none is also one of the above.

use crate::coop_party::{Notice, Refusal, Request, PICK_REACH, TALK_REACH, WAIT};
use crate::data::Compiled;
use crate::game::{event, menus, ActMode, Game, InstKey, MessageBox};
use crate::trace::EventKind;
use fnv_script::ir::{Arg, Call, Expr, Op, RefIndex, Stmt, Token, VarRef, VarSlot};
use fnv_script::unit::RefSlot;
use fnv_script::vm::Value;
use fnv_sim::FormId;
use std::collections::{BTreeMap, BTreeSet};

/// `GetButtonPressed`'s opcode (`crate::functions`): an object whose script calls it reads
/// the player's button.
pub(crate) const GET_BUTTON_PRESSED: u16 = 0x101F;

/// ResetHealth, CastImmediateOnSelf and both player control switches.
const ON_THE_BODY: [u16; 4] = [0x1150, 0x11D9, 0x1061, 0x1060];
/// Direct player calls that the temporary inventory cannot redirect
/// during movement, actor value changes and life state changes.
const PLAYER_WRITES: [u16; 11] = [
    0x109E, 0x124F, 0x1007, 0x1009, // MoveTo, MoveToMarkerWithFade, SetPos, SetAngle
    0x100F, 0x1010, 0x110E, 0x1181, 0x1182, // Set, Mod, Force, Damage and RestoreActorValue
    0x108B, 0x108C, // KillActor, ResurrectActor
];

/// A dynamic receiver or an extended expression may only resolve at dispatch.
pub(crate) fn affects_host_body(ctx: &crate::functions::Ctx) -> bool {
    ON_THE_BODY.contains(&ctx.opcode)
        || (PLAYER_WRITES.contains(&ctx.opcode) && ctx.subject() == Ok(FormId::PLAYER_REF))
}

/// SetStage, StartQuest, StopQuest, SetObjectiveDisplayed, SetObjectiveCompleted,
/// CompleteQuest, CompleteAllObjectives, ResetQuest (`crate::functions`): what changes the
/// quest they name.
const QUEST_CHANGES: [u16; 8] = [0x1039, 0x1036, 0x1037, 0x11A3, 0x11A2, 0x1071, 0x11AD, 0x11DB];
/// Calls that act on the screen, the controls or the talk of the player whose game runs them
/// [design]: Activate (the object's own default use too), StartConversation, SayTo,
/// DisablePlayerControls, EnablePlayerControls, PlayBink, SexChange, WakeUpPC.
const OWN_GAMES: [u16; 8] = [0x100D, 0x1056, 0x1034, 0x1061, 0x1060, 0x1114, 0x11E7, 0x10AE];
/// Calls on the player that the host makes for the guest in the player's place
/// (`Game::party_swap`): AddItem, RemoveItem, GetItemCount, GetActorValue, GetBaseActorValue,
/// HasPerk, AddPerk, RewardKarma.
const FOR_THE_GUEST: [u16; 8] = [0x1002, 0x1052, 0x102F, 0x100E, 0x1115, 0x11C1, 0x1176, 0x1204];
/// ForceTerminalBack (`crate::functions`).
const FORCE_TERMINAL_BACK: u16 = 0x1223;
// As in crate::functions and crate::npc_doors.
const PLAY_GROUP: u16 = 0x1013;
const IS_ANIM_PLAYING: u16 = 0x1128;
const IS_ACTION_REF: u16 = 0x1069;
const GET_ACTION_REF: u16 = 0x10CD;
const GET_LINKED_REF: u16 = 0x116B;
const GET_DISABLED: u16 = 0x1023;
const GET_IS_REFERENCE: u16 = 0x1088;

fn local(v: &VarRef) -> Option<u16> {
    match v {
        VarRef { on: None, var: VarSlot::Local { index, .. } } => Some(*index),
        _ => None,
    }
}

fn number(a: &Arg) -> bool {
    matches!(a, Arg::Int(_) | Arg::Float(_) | Arg::Enum(_)) || matches!(a, Arg::Var(v) if local(v).is_some())
}

fn own_playback(c: &Call) -> bool {
    c.on.is_none() && c.opcode == IS_ANIM_PLAYING && c.args.len() <= 1 && c.args.iter().all(number)
}

/// Only the identity of the user may be tested. Never follow a reference or read
/// the player's state. Unknown and extended instructions fail closed.
fn own_expr(unit: &Compiled, expr: &Expr) -> bool {
    let player = |r: RefIndex| unit.unit.slot(r) == Some(RefSlot::Form(FormId::PLAYER_REF.0));
    let mut tokens = expr.0.as_slice();
    while let Some((first, rest)) = tokens.split_first() {
        match tokens {
            [Token::Call { call }, Token::Ref { r }, Token::Op { op: Op::Eq | Op::Ne }, tail @ ..]
            | [Token::Ref { r }, Token::Call { call }, Token::Op { op: Op::Eq | Op::Ne }, tail @ ..]
                if call.on.is_none() && call.opcode == GET_ACTION_REF && call.args.is_empty() && player(*r) =>
            {
                tokens = tail;
                continue;
            }
            _ => {}
        }
        match first {
            Token::Num { .. } | Token::Op { .. } => {}
            Token::Var { var } if local(var).is_some() => {}
            Token::Call { call } if own_playback(call) => {}
            Token::Call { call } if call.on.is_none() && call.opcode == IS_ACTION_REF && matches!(&call.args[..], [Arg::Ref(r)] if player(*r)) => {}
            _ => return false,
        }
        tokens = rest;
    }
    true
}

/// A write by itself is not a read. Check the owner as well as the slot number,
/// including reads in call arguments and nested branches.
fn reads_mechanism(body: &[Stmt], writes: &BTreeSet<u16>) -> bool {
    let reads = |v: &VarRef| local(v).is_some_and(|i| writes.contains(&i));
    let call_reads = |c: &Call| own_playback(c) || c.args.iter().any(|a| matches!(a, Arg::Var(v) if reads(v)));
    let expr_reads = |e: &Expr| e.0.iter().any(|t| match t {
        Token::Call { call } => call_reads(call),
        Token::Var { var } => reads(var),
        _ => false,
    });
    body.iter().any(|s| match s {
        Stmt::If { arms, otherwise } => arms.iter().any(|a| expr_reads(&a.cond) || reads_mechanism(&a.body, writes))
            || otherwise.as_deref().is_some_and(|o| reads_mechanism(o, writes)),
        Stmt::While { body, .. } | Stmt::ForEach { body, .. } => reads_mechanism(body, writes),
        Stmt::Set { expr, .. } => expr_reads(expr),
        Stmt::Call { call } => call_reads(call),
        _ => false,
    })
}

fn own_link(c: &Call) -> bool {
    c.on.is_none() && c.opcode == GET_LINKED_REF && c.args.is_empty()
}

// Only query a local this program assigns exclusively from its own link.
// Check all branches and events, including writes in the press itself.
fn link_slots(unit: &Compiled, reference: FormId, self_link: bool) -> BTreeSet<u32> {
    let mut links = BTreeSet::new();
    let mut other = BTreeSet::new();
    unit.program.walk(&mut |s| {
        let Stmt::Set { target, expr } = s else { return };
        let VarSlot::Local { index, .. } = target.var else { return };
        let i = u32::from(index);
        if matches!(&expr.0[..], [Token::Call { call }] if own_link(call)) {
            if target.on.is_none() {
                links.insert(i);
            }
        } else if target.on.is_none_or(|r| match unit.unit.slot(r) {
            // A qualified Set addresses the same instance slot when its owner is self.
            Some(RefSlot::Form(id)) => id == reference.0,
            Some(RefSlot::Local(_)) => self_link,
            _ => false,
        }) {
            other.insert(i);
        }
    });
    links.retain(|i| !other.contains(i));
    links
}

fn link_query(unit: &Compiled, links: &BTreeSet<u32>, c: &Call) -> bool {
    let Some(RefSlot::Local(i)) = c.on.and_then(|r| unit.unit.slot(r)) else { return false };
    links.contains(&i) && match (c.opcode, &c.args[..]) {
        (GET_DISABLED, []) | (IS_ANIM_PLAYING, [Arg::Enum(_)]) => true,
        (GET_IS_REFERENCE, [Arg::Ref(r)]) => matches!(unit.unit.slot(*r), Some(RefSlot::Form(id)) if id != 0 && id != FormId::PLAYER_REF.0),
        _ => false,
    }
}

// No character is seated for a later block. Permit the mechanism's
// bookkeeping and a linked counter, but no deferred commands on a player.
fn world_block(unit: &Compiled, links: &BTreeSet<u32>, event_id: u16, body: &[Stmt], is_quest: &dyn Fn(FormId) -> bool) -> bool {
    let counter = |v: &VarRef, write: bool| matches!(v.var, VarSlot::Local { .. }) && v.on.is_none_or(|r| match unit.unit.slot(r) {
        Some(RefSlot::Form(id)) => id != 0 && id != FormId::PLAYER_REF.0 && (!write || !is_quest(FormId(id))),
        Some(RefSlot::Local(i)) => links.contains(&i),
        _ => false,
    });
    let expr = |e: &Expr, guard: bool| e.0.iter().all(|t| match t {
        Token::Num { .. } | Token::Op { .. } => true,
        Token::Var { var } => counter(var, false),
        Token::Call { call } => own_playback(call) || own_link(call) || (guard && event_id == event::GAME_MODE && link_query(unit, links, call)),
        _ => false,
    });
    body.iter().all(|s| match s {
        Stmt::If { arms, otherwise } => arms.iter().all(|a| expr(&a.cond, true) && world_block(unit, links, event_id, &a.body, is_quest))
            && otherwise.as_deref().is_none_or(|b| world_block(unit, links, event_id, b, is_quest)),
        Stmt::Set { target, expr: value } => counter(target, true) && expr(value, false),
        Stmt::Call { call } => matches!(event_id, event::GAME_MODE | event::ON_LOAD)
            && call.on.is_none() && call.opcode == PLAY_GROUP && matches!(&call.args[..], [Arg::Enum(_), Arg::Int(_)]),
        Stmt::Return => true,
        _ => false,
    })
}

fn shared_mechanism(unit: &Compiled, reference: FormId, self_link: bool, is_quest: &dyn Fn(FormId) -> bool) -> bool {
    let classify = || {
        let mut plays = false;
        let mut writes = BTreeSet::new();
        if unit.raw != 0 || !unit.program.top.is_empty() {
            return false;
        }
        let mut safe = true;
        for b in unit.program.blocks.iter().filter(|b| b.event == event::ON_ACTIVATE) {
            match b.params.as_deref().unwrap_or_default() {
                [] => {}
                [Arg::Ref(r)] if unit.unit.slot(*r) == Some(RefSlot::Form(FormId::PLAYER_REF.0)) => {}
                _ => return false,
            }
        }
        unit.program.walk_event(event::ON_ACTIVATE, &mut |s| match s {
            Stmt::If { arms, .. } => safe &= arms.iter().all(|a| own_expr(unit, &a.cond)),
            Stmt::Return => {}
            Stmt::Set { target, expr } => match local(target) {
                Some(slot) => {
                    writes.insert(slot);
                    safe &= own_expr(unit, expr);
                }
                None => safe = false,
            },
            Stmt::Call { call } if call.on.is_none() && call.opcode == PLAY_GROUP && (1..=2).contains(&call.args.len()) && call.args.iter().all(number) => plays = true,
            _ => safe = false,
        });
        let other = || unit.program.blocks.iter().filter(|b| b.event != event::ON_ACTIVATE);
        if !safe || !plays || !other().any(|b| reads_mechanism(&b.body, &writes)) {
            return false;
        }
        let links = link_slots(unit, reference, self_link);
        if !other().all(|b| world_block(unit, &links, b.event, &b.body, is_quest)) {
            return false;
        }
        // The first press precedes the guest's grant of local ticks for a travel panel or menu.
        let mut calls = BTreeMap::new();
        crate::intro::calls(&unit.program, &mut calls);
        !calls.contains_key(&GET_BUTTON_PRESSED) && !crate::coop_party::opens_screen_menu(&calls) && !unit.game_mode_activates_link_with_player()
    };
    // Only placements that cannot name themselves share a verdict. A live link
    // can change between presses, even on the same placement.
    if self_link || unit.unit.refs.contains(&RefSlot::Form(reference.0)) {
        classify()
    } else {
        *unit.mechanism.get_or_init(classify)
    }
}

/// The owner a box the host sent carries on the guest's game: no local script reads its
/// button ([`MessageBox::owner`]); [`Game::party_menu_tick`] sends it to the host.
pub const HOST_BOX: &str = "party:host";
/// Buttons a message box has at most [design: more than any message of the game has].
pub const BUTTONS_MAX: usize = 16;
/// Numbers a relayed box's text takes at most: `ShowMessage` takes nine variables
/// [documented: GECK wiki ShowMessage].
pub const VARS_MAX: usize = 9;

/// What follows a guest's use of an object or its button.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuThen {
    /// The script showed a message box: the guest picks one of its `buttons`; `hidden` are the
    /// ones whose conditions failed for the guest; `vars` are the numbers `ShowMessage` gave
    /// for the text's `%` codes, which the guest's game formats as the host's did (#8621: a
    /// trap's refusal, whose text takes the skill needed, showed its raw code). At most [`VARS_MAX`].
    Shown { message: FormId, buttons: u8, hidden: Vec<u8>, vars: Vec<f64> },
    /// Nothing more to pick.
    Done,
    /// The request was not run.
    Refused(Refusal),
}

/// The host's answer to an object use or button.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuReply {
    pub then: MenuThen,
    /// The change to the guest's items the script made: (item, net count).
    pub items: Vec<(FormId, i32)>,
}

impl MenuReply {
    pub fn refused(why: Refusal) -> MenuReply {
        MenuReply { then: MenuThen::Refused(why), items: Vec::new() }
    }
}

/// A box the script left waiting for the guest, with the numbers its text was formatted
/// with (#8621).
type LeftBox = (MessageBox, Vec<f64>);

fn shown(state: &MessageBox, vars: Vec<f64>) -> MenuThen {
    MenuThen::Shown {
        message: state.message,
        buttons: state.buttons.min(BUTTONS_MAX) as u8,
        hidden: state.hidden.iter().filter(|&&h| h < BUTTONS_MAX).map(|&h| h as u8).collect(),
        vars,
    }
}

/// The host's record of a box shown for a guest, waiting for its button.
#[derive(Debug, Clone, PartialEq)]
pub struct HostBox {
    /// The object used.
    pub reference: FormId,
    pub state: MessageBox,
    /// Keep the text's numbers when a busy host offers this box again.
    pub vars: Vec<f64>,
}

/// A talking device runs with the host's conversation put aside. Its
/// script may start a talk with a different speaker from the device's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct DeviceTurn {
    at: Option<FormId>,
    host: Option<FormId>,
    previous: Option<FormId>,
}

/// Party mode's state for objects, in one game.
#[derive(Debug, Default)]
pub struct MenuState {
    /// The host is running a guest's message MenuMode block. Its menu queries
    /// see the guest's box without opening or closing a real host menu.
    pub(crate) reading_button: bool,
    device: Option<DeviceTurn>,
    /// The host: each guest's box waiting for its button.
    pub boxes: BTreeMap<u8, HostBox>,
    /// The host: a guest's use of this object is to be given up once the game does not load
    /// (`Game::party_use_dropped`); its GameMode waits until then.
    pub owed: Vec<(u8, FormId, crate::coop_party::Traits)>,
    /// The host: objects its own player used while a guest has their box or talk up
    /// (`Game::party_host_used`).
    pub(crate) host_uses: BTreeSet<FormId>,
    /// A guest: a request is out, since this [`PartyState::clock`] time; nothing more is
    /// asked until the answer.
    pub waiting: Option<f64>,
    /// A guest: queue serial of the open host-owned [`HOST_BOX`] message box, if modal.
    pub box_serial: Option<u64>,
    /// A guest: a box of the host's that waits until this player is free
    /// ([`Game::party_box_shown`]).
    pub later: Option<MenuThen>,
}

impl Game<'_> {
    /// Recheck the live reference on both sides. Only the program decision is cached.
    fn mechanism_object(&self, reference: FormId) -> bool {
        let Some(p) = self.world.placed.get(reference) else { return false };
        let Some(script) = self.ref_script(reference) else { return false };
        &p.sig == b"REFR" && !p.parent_activate_only
            && crate::functions::base_of(self, reference).and_then(|b| self.data.sig(b)) == Some(*b"ACTI")
            && self.present(reference) && !self.activation_refused(reference)
            && !self.guest_own_refs.contains_key(&reference)
            && !self.script_blocked(InstKey::Ref { reference }, script, event::ON_ACTIVATE)
            && self.data.enabled_script(script).is_some_and(|unit| {
                shared_mechanism(unit, reference, self.linked_ref(reference) == Some(reference), &|id| self.data.is_quest(id))
            })
    }

    /// The guest has already run the hand callbacks and vetoes. No menu, local
    /// playback or wait state to undo on refusal, timeout or a late answer.
    pub(crate) fn ask_mechanism(&mut self, reference: FormId) -> bool {
        if !self.coop_guest || !self.party.mechanisms || !self.mechanism_object(reference) {
            return false;
        }
        self.party.out.push(Request::Mechanism { reference });
        true
    }

    /// A negotiated use in the world's simulation. Only the object's own blocks
    /// run here. Supply the player identity without swapping either character.
    /// `drawn`: the host draws the object, so its groups can play. The blocks read the
    /// same playback as at the host's own press.
    pub fn party_mechanism(&mut self, guest: u8, at: Option<FormId>, reference: FormId, drawn: bool) -> MenuReply {
        if self.loading || self.world_logic_off || self.toggles.scripts_off || !self.anims.driven {
            return MenuReply::refused(Refusal::Busy);
        }
        if !drawn || guest == 0 || self.coop_guest || !self.mechanism_object(reference)
            || !self.cell_of(reference).is_some_and(|c| self.loaded_cells.contains(&c) && self.own_cells.contains(&c))
        {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        if let Err(why) = self.party_reach(guest, at, reference, TALK_REACH) {
            return MenuReply::refused(why);
        }
        let player = FormId::PLAYER_REF;
        let outer = self.party.mechanism_run.replace(reference);
        let ran = self.ref_blocks(reference, event::ON_ACTIVATE, Some(Value::Ref(player.0)), Some(player));
        self.party.mechanism_run = outer;
        if !ran {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        MenuReply { then: MenuThen::Done, items: Vec::new() }
    }

    // ---- the guest -----------------------------------------------------------------

    /// A guest with Party mode on leaves the use of `target` to the host (module notes): an
    /// object, not an actor, whose script has an OnActivate block and calls
    /// `GetButtonPressed`, and that this game does not run itself.
    pub fn party_routes_activation(&self, target: FormId) -> bool {
        self.coop_guest && self.party.remote && !self.guest_own_refs.contains_key(&target) && self.party_host_object(target)
    }

    /// `target` is an object whose use by a guest the host runs in Party mode: its box's button
    /// is read by its script, or it moves a quest (module notes).
    pub fn party_host_object(&self, target: FormId) -> bool {
        self.party_menu_object(target) || self.party_quest_object(target)
    }

    /// `target` is an object whose OnActivate block changes a story quest and does nothing the
    /// host cannot do for a guest (module notes). Not an actor, nor a door, which takes its
    /// user somewhere; one whose script reads a box's button is [`Self::party_menu_object`]'s
    /// to judge.
    pub fn party_quest_object(&self, target: FormId) -> bool {
        if self.world.placed.get(target).is_some_and(|p| &p.sig == b"ACHR" || &p.sig == b"ACRE" || self.data.sig(p.base) == Some(*b"DOOR")) {
            return false;
        }
        let Some(unit) = self.ref_script(target).and_then(|s| self.data.enabled_script(s)) else { return false };
        let mut calls = BTreeMap::new();
        crate::intro::calls(&unit.program, &mut calls);
        if calls.contains_key(&GET_BUTTON_PRESSED) {
            return false;
        }
        let bodies: Vec<&[Stmt]> = unit.program.blocks.iter().filter(|b| b.event == event::ON_ACTIVATE).map(|b| &b.body[..]).collect();
        self.host_moves_quest(unit, &bodies)
    }

    /// Whether the statements `bodies` of `unit` change a story quest, with nothing in them for
    /// the user's own game alone.
    fn host_moves_quest(&self, unit: &crate::data::Compiled, bodies: &[&[Stmt]]) -> bool {
        let form = |r: RefIndex| match unit.unit.slot(r) {
            Some(RefSlot::Form(f)) => Some(FormId(f)),
            _ => None,
        };
        let story = |r: RefIndex| form(r).is_some_and(|q| self.data.is_quest(q) && self.story_quest(q));
        let part = fnv_script::ir::Program { top: bodies.concat(), ..Default::default() };
        let (mut moves, mut plain) = (false, true);
        part.walk(&mut |s| match s {
            Stmt::Set { target, .. } => moves |= target.on.is_some_and(story),
            Stmt::Call { call } => {
                moves |= QUEST_CHANGES.contains(&call.opcode) && matches!(call.args.first(), Some(Arg::Ref(r)) if story(*r));
                plain &= call.on.and_then(form) != Some(FormId::PLAYER_REF) || FOR_THE_GUEST.contains(&call.opcode);
            }
            Stmt::If { .. } | Stmt::Return => {}
            // Extended statements are not looked into: left to the guest's own game.
            _ => plain = false,
        });
        let mut calls = BTreeMap::new();
        crate::intro::calls(&part, &mut calls);
        moves && plain && !OWN_GAMES.iter().any(|o| calls.contains_key(o)) && !crate::coop_party::opens_screen_menu(&calls)
    }

    /// A guest with Party mode on picked an item of terminal `reference` whose result script
    /// `unit` changes a story quest: the host is asked to run it. `None`: this game runs it.
    /// Else whether the script sends the terminal back a level (ForceTerminalBack, outside any
    /// `If`).
    pub(crate) fn party_ask_terminal(&mut self, reference: FormId, base: FormId, item: usize, unit: crate::data::UnitId) -> Option<bool> {
        if !self.coop_guest || !self.party.remote {
            return None;
        }
        let unit = self.data.unit(unit);
        if !self.host_moves_quest(unit, &[&unit.program.top]) {
            return None;
        }
        // One request at a time, as for objects: a pick while one is out is not run.
        if self.party.menu.waiting.is_none() {
            tracing::info!("party mode: item {item} of {} is the host's to run: asked", self.data.name(base));
            self.party.menu.waiting = Some(self.party.clock);
            self.party.out.push(Request::Terminal { reference, base, item });
        }
        Some(unit.program.top.iter().any(|s| matches!(s, Stmt::Call { call } if call.opcode == FORCE_TERMINAL_BACK)))
    }

    /// `target` is an object (not an actor) whose script has an OnActivate block and calls
    /// `GetButtonPressed`: the box its use shows is read by the script (module notes).
    /// Chosen from the script's program, never by name.
    pub fn party_menu_object(&self, target: FormId) -> bool {
        if self.world.placed.get(target).is_some_and(|p| &p.sig == b"ACHR" || &p.sig == b"ACRE") {
            return false;
        }
        let Some(unit) = self.ref_script(target).and_then(|s| self.data.script(s)) else { return false };
        if !unit.has_block(event::ON_ACTIVATE) {
            return false;
        }
        let mut calls = BTreeMap::new();
        crate::intro::calls(&unit.program, &mut calls);
        // A script that opens a menu on the screen (a campfire's or a workbench's recipe menu)
        // is the user's own to run: the menu is drawn on, and reads the items of, the game that
        // runs it ([`Game::party_own_menu_script`]).
        calls.contains_key(&GET_BUTTON_PRESSED) && !crate::coop_party::opens_screen_menu(&calls)
    }

    /// `script` shows a box, reads its button and opens a menu on the screen
    /// ([`Game::party_menu_object`] leaves it to the game of the player who used it): a
    /// campfire, a workbench, a reloading bench. A guest's own game runs its GameMode block
    /// for a while after the guest used it, so the guest's button is read and its menu opens
    /// on its own screen with its own items (`Game::guest_own_refs`).
    pub(crate) fn party_own_menu_script(&self, script: FormId) -> bool {
        let Some(unit) = self.data.script(script) else { return false };
        if !unit.has_block(event::ON_ACTIVATE) || !unit.has_block(event::GAME_MODE) {
            return false;
        }
        let mut calls = BTreeMap::new();
        crate::intro::calls(&unit.program, &mut calls);
        calls.contains_key(&GET_BUTTON_PRESSED) && crate::coop_party::opens_screen_menu(&calls)
    }

    /// Whether the script of `target` takes its box's button in a MenuMode block, and the host
    /// runs that block for a guest's pick (#9950). Such a script reads the button while the
    /// message menu is up; its GameMode block never asks for it, so a pick that ran GameMode
    /// alone lost the button [observed: two-player run, 2026-12-24]. The Sink and
    /// the Toaster read GetButtonPressed only in MenuMode 1001 and direct their
    /// item calls there to the player [observed: `fnvtool script decompile`,
    /// OldWorldBlues.esm SCPT `0x0100F05D` and `0x0100F077`].
    ///
    /// [design] Skip blocks that act on the host's body (a call in [`ON_THE_BODY`],
    /// as in an auto-doc [observed: `fnvtool script decompile`, DeadMoney.esm
    /// SCPT `0x0100A4EF`]). Skip load doors by their placed teleport link, since
    /// activation could move the host. One possible example [hypothesis:
    /// LonesomeRoad.esm REFR `0x010039EB`, check with `fnvtool esm decode`].
    /// The script and placement decide both exclusions without matching a name.
    pub(crate) fn party_button_in_menu(&self, target: FormId) -> bool {
        if self.world.placed.get(target).is_some_and(|p| p.teleport.is_some()) {
            return false;
        }
        let Some(unit) = self.ref_script(target).and_then(|s| self.data.script(s)) else { return false };
        let (mut reads_button, mut unsafe_call) = (false, false);
        for block in unit.program.blocks.iter().filter(|b| b.event == event::MENU_MODE) {
            // A write in a different menu cannot run on this button. As in
            // block_accepts, an uncoded block also runs for a message.
            let code = match block.params.as_ref().and_then(|p| p.first()) {
                Some(Arg::Int(n)) => f64::from(*n) as u16,
                Some(Arg::Float(n)) => *n as u16,
                Some(Arg::Enum(n)) => *n,
                _ => menus::MESSAGE, // Include dynamic parameters conservatively.
            };
            if !menus::answers(code, menus::MESSAGE) {
                continue;
            }
            fnv_script::ir::walk_body(&block.body, &mut |s| {
                crate::intro::visit_calls(s, &mut |call| {
                    reads_button |= call.opcode == GET_BUTTON_PRESSED;
                    let on = call.on.and_then(|r| unit.unit.slot(r));
                    unsafe_call |= ON_THE_BODY.contains(&call.opcode)
                        || (PLAYER_WRITES.contains(&call.opcode) && on == Some(RefSlot::Form(FormId::PLAYER_REF.0)));
                });
            });
        }
        reads_button && !unsafe_call
    }

    /// This game's player used `target` and the host runs it: the request goes out. A request
    /// already out (the host has not answered) is not repeated.
    pub(crate) fn party_ask_activate(&mut self, target: FormId) -> serde_json::Value {
        if self.party.menu.waiting.is_some() {
            return serde_json::json!({"result": "party: waiting for the host"});
        }
        tracing::info!("party mode: {} is the host's to run: asked", self.data.name(target));
        self.party.menu.waiting = Some(self.party.clock);
        self.party.out.push(Request::Activate { reference: target });
        serde_json::json!({"result": "party: asked the host"})
    }

    /// Clear guest-side host-box menu state when party mode stops, preserving unrelated boxes.
    pub fn party_menu_clear(&mut self) {
        self.party.menu.waiting = None;
        self.party_box_closed();
    }

    /// The host's box is not this player's to answer any more: up or waiting, it goes.
    pub(crate) fn party_box_closed(&mut self) {
        self.party.menu.later = None;
        if self.message_box.as_ref().and_then(|b| b.owner.as_deref()) == Some(HOST_BOX) {
            self.message_box = None;
        }
        if let Some(serial) = self.party.menu.box_serial.take() {
            self.remove_queued_boxes(&[serial]);
        }
    }

    /// The host answered a use or a button: the items change, and a box shown for this player
    /// opens here; its button goes back to the host ([`Game::party_menu_tick`]).
    pub fn party_menu_reply(&mut self, reply: MenuReply) {
        self.party.menu.waiting = None;
        if !self.coop_guest || !self.party.remote {
            self.party_menu_reply_late(&reply);
            return;
        }
        if !reply.items.is_empty() {
            self.party_apply_items(&reply.items);
        }
        // The host ran a newer use or pick: a box of its own from before is not to be answered.
        if !matches!(reply.then, MenuThen::Refused(_)) {
            self.party.menu.later = None;
        }
        match reply.then {
            MenuThen::Shown { message, buttons, hidden, vars } => {
                self.party_menu_clear();
                let (buttons, hidden): (usize, Vec<usize>) = (usize::from(buttons), hidden.into_iter().map(usize::from).collect());
                let def = self.data.messages.get(&message);
                // Formatted with the host's numbers, as `ShowMessage` formats it; a text that
                // wants more than were sent shows as written [design].
                let text = self.message_text(message).map(std::borrow::Cow::into_owned).map(|t| crate::functions::misc::format_message(&t, &vars).unwrap_or(t)).map(|t| self.expand_codes(&t));
                let names = def.map(|d| d.buttons.clone()).unwrap_or_default();
                self.message_box = Some(MessageBox { message, buttons, pressed: None, owner: Some(HOST_BOX.into()), hidden: hidden.clone() });
                self.emit(EventKind::MessageShown { message, text, buttons: names, hidden });
                self.show_box_buttons(message, buttons);
                self.party.menu.box_serial =
                    self.queued.last().filter(|_| self.cfg.modal_message_boxes && self.boxes.last() == Some(&message)).map(|q| q.serial);
            }
            MenuThen::Done => {}
            // Logged only: the conversation's refusal lines (`Game::party_reply`) speak of a talk.
            MenuThen::Refused(why) => tracing::info!("party mode: the host did not run the object: {why:?}"),
        }
    }

    /// An answer came after the guest gave up waiting for it (stale sequence): only its item
    /// changes apply so rewards or removals are not dropped, without reopening an old box.
    pub fn party_menu_reply_late(&mut self, reply: &MenuReply) {
        if !reply.items.is_empty() {
            self.party_apply_items(&reply.items);
        }
    }

    /// A box the host sent was answered: its button goes to the host. The host not answering
    /// in [`WAIT`] real seconds frees the next request and raises [`Notice::NoAnswer`]. Called
    /// each frame after [`PartyState::clock`] is updated.
    pub fn party_menu_tick(&mut self) {
        if !self.coop_guest || !self.party.remote {
            self.party_menu_clear();
            return;
        }
        self.party_box_due();
        let now = self.party.clock;
        if self.party.menu.waiting.is_some_and(|at| (now - at).abs() > WAIT) {
            tracing::info!("party mode: the host did not answer the object's use in {WAIT} s");
            self.party.menu.waiting = None;
            self.party.notice = Some(Notice::NoAnswer);
        }
        let Some(b) = self.message_box.as_ref().filter(|b| b.owner.as_deref() == Some(HOST_BOX)) else { return };
        let Some(index) = b.pressed else { return };
        self.message_box = None;
        self.party.menu.box_serial = None;
        let Ok(index) = usize::try_from(index) else { return };
        self.party.menu.waiting = Some(now);
        self.party.out.push(Request::Button { index });
    }

    // ---- the host ------------------------------------------------------------------

    pub(crate) fn party_device_turn(&self, at: Option<FormId>, previous: Option<FormId>) -> DeviceTurn {
        DeviceTurn { at, host: self.dialogue.as_ref().map(|c| self.talker(c.actor).0), previous }
    }

    /// Check the resolved speaker before a scripted greeting can run its results.
    pub(crate) fn party_device_busy(&self, speaker: FormId) -> bool {
        let Some(turn) = self.party.menu.device else { return false };
        turn.host == Some(speaker)
            || self.party.talks.iter().any(|(&id, t)| Some(id) != self.party.acting && t.speaker == speaker)
            || (turn.previous != Some(speaker) && self.coop_talking.iter().any(|&r| self.talker(r).0 == speaker))
    }

    /// Run `f` for guest `guest` with its items and character in the player's place
    /// (`Game::party_swap`), the host's own message box put aside and no box shown on the
    /// host's screen. Returns `f`'s result, the box the script left waiting for the player (one
    /// shown in `f`: a choice, or a box with only OK), and the change to the guest's items.
    pub(crate) fn party_box_swap<R>(&mut self, guest: u8, device: Option<DeviceTurn>, items: &BTreeMap<FormId, i32>, mine: Option<MessageBox>, f: impl FnOnce(&mut Self) -> R) -> (R, Option<LeftBox>, Vec<(FormId, i32)>) {
        let host_box = std::mem::replace(&mut self.message_box, mine);
        let host_vars = std::mem::take(&mut self.message_box_vars);
        let modal = std::mem::replace(&mut self.cfg.modal_message_boxes, false);
        let mark = self.events.len();
        // A talk started inside the script asks about the guest's place just as an Open does.
        let was = std::mem::replace(&mut self.party.acting_at, device.and_then(|d| d.at));
        let outer = std::mem::replace(&mut self.party.menu.device, device);
        let (r, _, changed) = self.party_swap(guest, items, None, f);
        self.party.menu.device = outer;
        self.party.acting_at = was;
        self.cfg.modal_message_boxes = modal;
        let left = std::mem::replace(&mut self.message_box, host_box).filter(|b| b.owner.is_some() && b.waiting());
        let vars = std::mem::replace(&mut self.message_box_vars, host_vars);
        // The box is the guest's to see.
        let mut at = 0;
        self.events.retain(|e| {
            at += 1;
            at <= mark || !matches!(e.kind, EventKind::MessageShown { .. })
        });
        (r, left.map(|b| (b, vars)), changed)
    }

    /// What goes back to guest `guest` after its use or pick: the box left waiting, kept for
    /// the guest's button, or nothing more.
    pub(crate) fn party_box_then(&mut self, guest: u8, reference: FormId, left: Option<LeftBox>) -> MenuThen {
        match left {
            Some((state, mut vars)) => {
                vars.truncate(VARS_MAX);
                let then = shown(&state, vars.clone());
                self.party.menu.boxes.insert(guest, HostBox { reference, state, vars });
                then
            }
            None => {
                self.party.menu.boxes.remove(&guest);
                MenuThen::Done
            }
        }
    }

    /// Guest `guest` (its actor here `at`, its items `items`) uses `reference`: the host checks
    /// the request (within [`TALK_REACH`] of the guest, an object the guest's game leaves to the
    /// host, not refused) and activates it as the player with the guest in the player's place.
    pub fn party_activate(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, reference: FormId) -> MenuReply {
        if let Err(why) = self.party_reach(guest, at, reference, TALK_REACH) {
            return MenuReply::refused(why);
        }
        if self.loading {
            return MenuReply::refused(Refusal::Busy);
        }
        if !self.party_host_object(reference) || self.activation_refused(reference) {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        if self.party_use_up_except(reference, Some(guest)) {
            return MenuReply::refused(Refusal::Busy);
        }
        let shows = self.party_shows(guest, reference);
        // A direct StartConversation can run the greeting's result before party_show_talk
        // sees the conversation. Check the object's speaker before running its script.
        if shows && (self.party_held() || self.in_another_players_talk(reference)
            || self.party_speakers(guest).contains(&self.talker(reference).0)) {
            return MenuReply::refused(Refusal::Busy);
        }
        self.party_box_dropped(guest);
        // A guest that uses an object is in no talk: one it lost (it loaded a save) is over.
        if shows {
            self.party_talk_dropped(guest);
        }
        let mut started = None;
        let (r, left, changed) = self.party_box_swap(guest, shows.then(|| self.party_device_turn(at, None)), items, None, |g| {
            let from = g.events.len();
            let r = g.activate(FormId::PLAYER_REF, reference, ActMode::Hand);
            if shows {
                // A veto or a skipped block leaves any pending frame to its owner.
                if r.as_ref().is_ok_and(|v| v["result"] == "script" && v["ran"].as_bool() == Some(true)) {
                    g.party_use_frame(reference);
                }
                started = g.party_talk_started(from);
            }
            r
        });
        tracing::info!("party mode: guest {guest} used {}: {r:?}, box {:?}", self.data.name(reference), left.as_ref().map(|(b, _)| b.message));
        let then = self.party_box_then(guest, reference, left);
        if let Some(started) = started {
            self.party_show_talk(guest, at, items, &changed, started, None);
        }
        MenuReply { then, items: changed }
    }

    /// The guest dismissed the box when it sent the button. Offer a held box again
    /// so its script is not left waiting for a button nobody can press.
    pub fn party_button_busy(&self, guest: u8) -> MenuReply {
        match self.party.menu.boxes.get(&guest) {
            Some(b) if self.party_shows(guest, b.reference) => MenuReply { then: shown(&b.state, b.vars.clone()), items: Vec::new() },
            _ => MenuReply::refused(Refusal::Busy),
        }
    }

    /// Guest `guest` picks item `item` of the menu `base` at terminal `reference`: the host checks
    /// the reach, that the terminal has the menu and lists the item for that guest, and runs the
    /// item's result script with the guest in the player's place.
    pub fn party_terminal(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, reference: FormId, base: FormId, item: usize) -> MenuReply {
        if let Err(why) = self.party_reach(guest, at, reference, TALK_REACH) {
            return MenuReply::refused(why);
        }
        if self.loading {
            return MenuReply::refused(Refusal::Busy);
        }
        if !self.terminal_has_menu(reference, base) {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        self.party_box_dropped(guest);
        let (ran, left, changed) = self.party_box_swap(guest, None, items, None, |g| {
            if !crate::terminal::items(g, reference, base).contains(&item) {
                return false;
            }
            let Some(unit) = crate::terminal::item(g, base, item).and_then(|i| i.unit) else { return false };
            if !g.host_moves_quest(g.data.unit(unit), &[&g.data.unit(unit).program.top]) {
                return false;
            }
            // Its ForceTerminalBack is for the guest's screen, not for a terminal the host has open.
            let back = g.terminals.back;
            g.run_result(unit, crate::game::RunCtx { self_ref: Some(reference), action_ref: Some(FormId::PLAYER_REF), quest: None });
            g.terminals.back = back;
            true
        });
        tracing::info!("party mode: guest {guest} picked item {item} of {}: ran {ran}", self.data.name(base));
        if !ran {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        let then = self.party_box_then(guest, reference, left);
        MenuReply { then, items: changed }
    }

    /// Whether menu `base` is that of terminal `reference` or one of its sub menus, at any depth.
    fn terminal_has_menu(&self, reference: FormId, base: FormId) -> bool {
        let Some(top) = self.world.placed.get(reference).map(|p| p.base) else { return false };
        let (mut seen, mut next) = (std::collections::BTreeSet::new(), vec![top]);
        while let Some(t) = next.pop() {
            if t == base {
                return self.data.terminals.contains_key(&base);
            }
            if seen.insert(t) {
                next.extend((0..crate::terminal::item_count(self, t)).filter_map(|i| crate::terminal::item(self, t, i)?.submenu));
            }
        }
        false
    }

    /// Guest `guest` picks button `index` of the box shown for it: the script that showed it
    /// gets the button and its GameMode block runs now, after its MenuMode block where that is
    /// the one that reads it (`Game::party_button_in_menu`), with the guest in the player's
    /// place: the items the script counts, takes and gives are the guest's.
    /// Refused without a box waiting, beyond [`PICK_REACH`], or for a button not on the box.
    pub fn party_button(&mut self, guest: u8, at: Option<FormId>, items: &BTreeMap<FormId, i32>, index: usize) -> MenuReply {
        let Some(hb) = self.party.menu.boxes.get(&guest).cloned() else { return MenuReply::refused(Refusal::NoTalk) };
        if let Err(why) = self.party_reach(guest, at, hb.reference, PICK_REACH) {
            self.party_box_dropped(guest);
            return MenuReply::refused(why);
        }
        // An older guest can still have a button from before this use.
        if self.party_use_up_except(hb.reference, Some(guest)) {
            self.party_menu_forget(guest);
            return MenuReply::refused(Refusal::Busy);
        }
        if self.loading || (self.party_held() && self.party_shows(guest, hb.reference)) {
            return self.party_button_busy(guest);
        }
        let Ok(button) = i32::try_from(index) else { return MenuReply::refused(Refusal::NotAvailable) };
        // A box without buttons has OK, button 0.
        if hb.state.can_press(button).is_err() || index >= hb.state.buttons.max(1) {
            return MenuReply::refused(Refusal::NotAvailable);
        }
        self.party.menu.boxes.remove(&guest);
        let pressed = MessageBox { pressed: Some(button), ..hb.state.clone() };
        let in_menu = self.party_button_in_menu(hb.reference);
        let shows = self.party_shows(guest, hb.reference);
        let mut started = None;
        let (ran, left, changed) = self.party_box_swap(guest, shows.then(|| self.party_device_turn(at, None)), items, Some(pressed), |g| {
            let from = g.events.len();
            if in_menu {
                let outer = std::mem::replace(&mut g.party.menu.reading_button, true);
                g.ref_blocks(hb.reference, event::MENU_MODE, Some(Value::Num(f64::from(menus::MESSAGE))), None);
                g.party.menu.reading_button = outer;
            }
            // Between the host's activation and its tick, only the trade is the guest's.
            let host_turn = shows && in_menu && g.party.menu.host_uses.contains(&hb.reference);
            let ran = !host_turn && (!shows || g.dialogue.is_none())
                && !g.message_box.as_ref().is_some_and(MessageBox::waiting)
                && g.ref_blocks(hb.reference, event::GAME_MODE, None, None);
            if shows {
                started = g.party_talk_started(from);
            }
            ran
        });
        tracing::info!("party mode: guest {guest} picked button {index} of {} on {}: MenuMode ran {in_menu}, GameMode ran {ran}, next box {:?}", self.data.name(hb.state.message), self.data.name(hb.reference), left.as_ref().map(|(b, _)| b.message));
        let then = self.party_box_then(guest, hb.reference, left);
        if let Some(started) = started {
            self.party_show_talk(guest, at, items, &changed, started, None);
        }
        MenuReply { then, items: changed }
    }

    /// Guest `guest` left: its box is forgotten.
    pub fn party_menu_forget(&mut self, guest: u8) {
        self.party.menu.boxes.remove(&guest);
    }
}

#[cfg(test)]
mod mechanisms {
    use super::*;
    use fnv_script::ir::{Arm, Block, Program, VarLetter, XExpr};
    use fnv_script::unit::{ScriptUnit, UnitOwner};

    fn call(opcode: u16, on: Option<RefIndex>, args: Vec<Arg>) -> Call {
        Call { opcode, on, has_params: !args.is_empty(), args }
    }

    fn valve(press: Vec<Stmt>, watch: Vec<Stmt>) -> Compiled {
        let unit = ScriptUnit {
            plugin: "Steam.esm".into(), owner: UnitOwner::Script { form: 70 }, kind: fnv_script::ScriptKind::Object,
            header: Default::default(), variables: Vec::new(), refs: vec![RefSlot::Form(71), RefSlot::Form(FormId::PLAYER_REF.0)],
            has_scda: true, bytes: Vec::new(), source: None,
        };
        let blocks = vec![
            Block { event: event::ON_ACTIVATE, params: None, body: press },
            Block { event: event::GAME_MODE, params: None, body: watch },
        ];
        Compiled::new(unit, Program { blocks, ..Default::default() }, 0)
    }

    fn play() -> Stmt {
        Stmt::Call { call: call(PLAY_GROUP, None, vec![Arg::Enum(3)]) }
    }

    fn branch(token: Token, body: Vec<Stmt>) -> Stmt {
        Stmt::If { arms: vec![Arm { cond: Expr(vec![token]), body }], otherwise: None }
    }

    fn playback(on: Option<RefIndex>) -> Stmt {
        branch(Token::Call { call: call(IS_ANIM_PLAYING, on, vec![]) }, vec![Stmt::Return])
    }

    fn mechanism_script(unit: &Compiled) -> bool {
        shared_mechanism(unit, FormId(72), false, &|_| false)
    }

    #[test]
    fn only_writes_to_a_fixed_quest_are_excluded() {
        let var = VarRef { on: Some(RefIndex(1)), var: VarSlot::Local { index: 4, letter: VarLetter::Short } };
        let read = branch(Token::Var { var }, vec![Stmt::Return]);
        let write = Stmt::Set { target: var, expr: Expr(vec![Token::Num { value: 1.0, text: "1".into() }]) };
        let watch = branch(Token::Call { call: call(IS_ANIM_PLAYING, None, vec![]) }, vec![write]);
        let quest = |id| id == FormId(71);
        assert!(shared_mechanism(&valve(vec![play()], vec![playback(None), read]), FormId(72), false, &quest));
        assert!(mechanism_script(&valve(vec![play()], vec![watch.clone()])));
        assert!(!shared_mechanism(&valve(vec![play()], vec![watch]), FormId(72), false, &quest));
    }

    #[test]
    fn a_qualified_write_can_replace_a_link_only_on_the_placement_it_names() {
        let flag = VarRef { on: None, var: VarSlot::Local { index: 1, letter: VarLetter::Short } };
        let link = VarRef { on: None, var: VarSlot::Local { index: 8, letter: VarLetter::Float } };
        let counter = VarRef { on: Some(RefIndex(3)), ..flag };
        let set = |target| Stmt::Set { target, expr: Expr(vec![Token::Num { value: 79.0, text: "79".into() }]) };
        let script = |owner| {
            let body = vec![
                Stmt::Set { target: link, expr: Expr(vec![Token::Call { call: call(GET_LINKED_REF, None, vec![]) }]) },
                set(VarRef { on: Some(owner), ..link }),
                set(counter),
            ];
            let mut unit = valve(vec![play(), set(flag)], vec![branch(Token::Var { var: flag }, body)]);
            unit.unit.refs.push(RefSlot::Local(8));
            unit
        };
        let named = script(RefIndex(1)); // Fixed owner 71, shared program on 71 and 72.
        let quest = |id| id == FormId(79);
        assert!(shared_mechanism(&named, FormId(72), false, &quest));
        assert!(!shared_mechanism(&named, FormId(71), false, &quest));
        assert!(shared_mechanism(&named, FormId(72), false, &quest));

        let linked = script(RefIndex(3));
        assert!(!shared_mechanism(&linked, FormId(72), true, &quest));
        assert!(shared_mechanism(&linked, FormId(72), false, &quest));
    }

    #[test]
    fn linked_valve_can_resume_motion_but_cannot_charge_the_player() {
        let pipe = VarRef { on: None, var: VarSlot::Local { index: 8, letter: VarLetter::Float } };
        let linked = Some(RefIndex(3));
        let start = Stmt::Set { target: pipe, expr: Expr(vec![Token::Call { call: call(GET_LINKED_REF, None, vec![]) }]) };
        let resume = |on| Stmt::Call { call: call(PLAY_GROUP, on, vec![Arg::Enum(7), Arg::Int(0)]) };
        let query = |op, args| branch(Token::Call { call: call(op, linked, args) }, vec![Stmt::Return]);
        let accepts = |extra: Stmt| {
            let mut unit = valve(vec![play()], vec![
                playback(None), start.clone(), query(GET_DISABLED, vec![]),
                query(GET_IS_REFERENCE, vec![Arg::Ref(RefIndex(1))]), query(IS_ANIM_PLAYING, vec![Arg::Enum(6)]),
                branch(Token::Var { var: pipe }, vec![resume(None), extra]),
            ]);
            unit.unit.refs.push(RefSlot::Local(8));
            mechanism_script(&unit)
        };
        assert!(accepts(Stmt::Return));
        assert!(!accepts(resume(linked)));
        assert!(!accepts(query(GET_IS_REFERENCE, vec![Arg::Ref(RefIndex(2))])));
        assert!(!accepts(Stmt::Set { target: pipe, expr: Expr(vec![Token::Num { value: 0.0, text: "0".into() }]) }));
        let gauge = VarRef { on: Some(RefIndex(1)), ..pipe };
        // The linked counter is allowed, but the same slot on an arbitrary
        // stored reference cannot be changed by a guest's press.
        let write = Stmt::Set { target: VarRef { on: linked, ..pipe }, expr: Expr(vec![Token::Num { value: 1.0, text: "1".into() }]) };
        assert!(accepts(write.clone()));
        let mut unknown = valve(vec![play()], vec![playback(None), write]);
        unknown.unit.refs.push(RefSlot::Local(8));
        assert!(!mechanism_script(&unknown));
        let reading = Expr(vec![Token::Call { call: call(GET_DISABLED, linked, vec![]) }]);
        assert!(!accepts(Stmt::Set { target: gauge, expr: reading }));
        for on in [linked, Some(RefIndex(2))] {
            assert!(!accepts(Stmt::Call { call: call(0x1052, on, vec![Arg::Ref(RefIndex(1)), Arg::Int(1)]) }));
        }
    }

    #[test]
    fn load_blocks_can_replay_only_on_self() {
        for (on, expected) in [(None, true), (Some(RefIndex(2)), false)] {
            let mut unit = valve(vec![play()], vec![playback(None)]);
            let replay = Stmt::Call { call: call(PLAY_GROUP, on, vec![Arg::Enum(9), Arg::Int(1)]) };
            unit.program.blocks.push(Block { event: event::ON_LOAD, params: None, body: vec![replay] });
            assert_eq!(mechanism_script(&unit), expected);
        }
    }

    #[test]
    fn playback_must_not_trigger_a_deferred_player_charge() {
        for opcode in [0x1002, 0x1052] {
            let charge = Stmt::Call { call: call(opcode, Some(RefIndex(2)), vec![Arg::Ref(RefIndex(1)), Arg::Int(1)]) };
            let delayed = branch(Token::Call { call: call(IS_ANIM_PLAYING, None, vec![]) }, vec![charge]);
            // Even a separate, otherwise safe reader cannot admit this program.
            assert!(!mechanism_script(&valve(vec![play()], vec![playback(None), delayed])));
        }
    }

    #[test]
    fn only_another_blocks_own_playback_or_read_of_the_written_slot_counts() {
        let slot = VarRef { on: None, var: VarSlot::Local { index: 4, letter: VarLetter::Short } };
        let other = VarRef { on: Some(RefIndex(1)), ..slot };
        let global = VarRef { on: None, var: VarSlot::Global { global: RefIndex(1) } };
        let set = |target| Stmt::Set { target, expr: Expr(vec![Token::Num { value: 8.0, text: "8".into() }]) };
        let read = |var| branch(Token::Var { var }, vec![Stmt::Return]);
        let press = vec![play(), set(slot)];
        assert!(mechanism_script(&valve(press.clone(), vec![read(slot)])));
        assert!(mechanism_script(&valve(vec![play()], vec![playback(None)])));
        assert!(!mechanism_script(&valve(vec![set(slot)], vec![read(slot)])));
        assert!(!mechanism_script(&valve(vec![play(), playback(None)], vec![])));
        for watch in [set(slot), read(other), read(global), playback(Some(RefIndex(1)))] {
            assert!(!mechanism_script(&valve(press.clone(), vec![watch])));
        }
        for bad in [set(other), set(global), read(other), read(global), playback(Some(RefIndex(1))),
            Stmt::Call { call: call(PLAY_GROUP, Some(RefIndex(1)), vec![Arg::Enum(3)]) },
            Stmt::Call { call: call(PLAY_GROUP, None, vec![Arg::Enum(3), Arg::Var(other)]) },
            Stmt::Call { call: call(PLAY_GROUP, None, vec![Arg::Raw(vec![7])]) },
            Stmt::Raw { opcode: 7, body: vec![] }, Stmt::Eval { expr: XExpr::Ref { r: RefIndex(1) } },
        ] {
            assert!(!mechanism_script(&valve(vec![play(), bad], vec![playback(None)])));
        }
    }

    #[test]
    fn a_player_comparison_can_guard_a_press_but_guest_panels_and_menus_keep_it() {
        let action = Token::Call { call: call(GET_ACTION_REF, None, vec![]) };
        let cond = Expr(vec![action, Token::Ref { r: RefIndex(2) }, Token::Op { op: Op::Eq }]);
        let press = vec![Stmt::If { arms: vec![Arm { cond, body: vec![play()] }], otherwise: None }];
        assert!(mechanism_script(&valve(press.clone(), vec![playback(None)])));
        for op in [GET_BUTTON_PRESSED, 0x1250] {
            let watch = vec![playback(None), Stmt::Call { call: call(op, None, vec![]) }];
            assert!(!mechanism_script(&valve(press.clone(), watch)));
        }
        let link = VarRef { on: None, var: VarSlot::Local { index: 3, letter: VarLetter::Float } };
        let get_link = Expr(vec![Token::Call { call: call(0x116B, None, vec![]) }]);
        let mut panel = valve(press, vec![
            playback(None),
            Stmt::Set { target: link, expr: get_link },
            Stmt::Call { call: call(0x100D, Some(RefIndex(3)), vec![Arg::Ref(RefIndex(2))]) },
        ]);
        panel.unit.refs.push(RefSlot::Local(3));
        assert!(!mechanism_script(&panel));
    }

    #[test]
    fn every_use_block_and_nested_arm_must_be_safe() {
        // Inventory, speech, movement, messages, sound, menus, activation,
        // quest, world and character changes, and an unknown command.
        for op in [0x1002, 0x1052, 0x1033, 0x109E, 0x1059, 0x1026, 0x1250, 0x100D, 0x1039, 0x1022, 0x1025, 0x1181, 0xFFFF] {
            let mut unit = valve(vec![play()], vec![playback(None)]);
            let hidden = branch(Token::Call { call: call(IS_ANIM_PLAYING, None, vec![]) }, vec![Stmt::Call { call: call(op, None, vec![]) }]);
            unit.program.blocks.push(Block { event: event::ON_ACTIVATE, params: None, body: vec![hidden] });
            assert!(!mechanism_script(&unit), "opcode {op:X}");
        }
        // Actor, item, linked reference, quest and button queries are calls too.
        for op in [0x100E, 0x102F, 0x116B, 0x103A, GET_BUTTON_PRESSED] {
            let press = branch(Token::Call { call: call(op, None, vec![]) }, vec![play()]);
            assert!(!mechanism_script(&valve(vec![press], vec![playback(None)])), "query {op:X}");
        }
        for (r, expected) in [(1, false), (2, true), (3, false)] {
            let press = branch(Token::Call { call: call(IS_ACTION_REF, None, vec![Arg::Ref(RefIndex(r))]) }, vec![play()]);
            assert_eq!(mechanism_script(&valve(vec![press], vec![playback(None)])), expected);
        }
    }
}
