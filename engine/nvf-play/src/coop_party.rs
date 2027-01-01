//! Party mode, the engine side (`fnv_game::coop_party` has the rules; docs/design/coop-quest-sync.md §8):
//! the host's lobby choice and the messages a guest's game and
//! the host's send each other for a conversation the host runs.
//!
//! - **The choice** (the lobby settings row [`KEY`], `crate::lobby_settings`): off by default, the
//!   host's own row counts for the whole party; a guest reads what the host told it, with the
//!   other rows.
//! - **Independent of Quest sync**: the host's world advances whoever moves a quest; what a
//!   guest's own save keeps of it follows that guest's Quest sync choice, as it always did.
//! - **The messages** ([`Msg`], actions of game [`game::PARTY`](crate::coop_tables::game::PARTY)):
//!   a guest sends its items ([`Msg::Items`], the player's place for the request), then its
//!   request ([`Msg::Open`], [`Msg::Pick`], [`Msg::Leave`], [`Msg::Activate`], [`Msg::Button`]);
//!   the host answers a guest alone with [`Msg::Reply`] or [`Msg::MenuReply`]. The host's own
//!   game applies them with `Game::party_open` and the others; every check is there, and the
//!   host's guard only checks that a blob parses and is for the host.
//! - **What the guest did not ask for** (#9950, `fnv_game::coop_party_use`): a talk or a box
//!   that a guest's use of an object opens later. [`Msg::Show`] says that the next
//!   [`Msg::Reply`] or [`Msg::MenuReply`] of that sequence is to be opened, and everything
//!   after is the messages above. Only for a guest that negotiated it
//!   ([`Tables::party_use_peers`]).
//! - **A guest's choice in a terminal** ([`Msg::TerminalChoice`], `fnv_game::coop_terminal`) goes the
//!   same way with Party mode on or off, one way and unanswered, to a host that has the
//!   optional feature for it ([`Tables::terminal_stream`]).
//!
//! Log: `party mode: ...`.

use crate::coop_tables::{game, Tables, R, W};
use crate::lobby_settings::LobbySettings;
use crate::script::{with_world, ScriptState};
use crate::sim::SimState;
use crate::PlaySet;
use bevy::prelude::*;
use fnv_game::coop_joint::Source;
use fnv_game::coop_party::{Notice, Refusal, Reply, Request, Then};
use fnv_game::coop_party_menu::{MenuReply, MenuThen, BUTTONS_MAX, VARS_MAX};
use fnv_game::coop_party_use::Shown;
use fnv_game::coop_terminal::TerminalPick;
use fnv_game::dialogue::{Challenge, Choice};
use fnv_sim::FormId;
use fnv_util::words::tr;
use std::collections::HashMap;

/// The Lobby row's and the test aid's name.
pub const KEY: &str = "party-mode";

/// Items one [`Msg::Items`] carries at most (a blob is at most `nvf_coop::action::BLOB_MAX`)
/// [design: eight bytes an item, so a message stays well under the blob's size].
pub const ITEMS_PER_MSG: usize = 100;
/// Item kinds a guest's snapshot holds at most ([`ITEMS_PER_MSG`] times 8) [design: more than
/// a character carries kinds of].
pub const ITEMS_MAX: usize = fnv_game::coop_terminal::ITEMS_MAX;
/// Real seconds between two blasts of one guest's quest weapon the host takes [design: such a
/// weapon's procedure takes longer].
const BLAST_EVERY: f64 = 2.0;
/// The most lines a [`Msg::Reply`] carries [design: the most one request's answer holds, a chain
/// of lines being cut at `fnv_game::coop_party::MAX_STEPS`, so this is that many; a longer one
/// is a malformed message, and 32 lines of 8 bytes stay far under the blob's size].
pub const LINES_MAX: usize = fnv_game::coop_party::MAX_STEPS;
/// The most choices a [`Msg::Reply`] carries [design: the most one question offers; a longer list
/// is cut, and a longer one on the wire is a malformed message].
pub const CHOICES_MAX: usize = 16;
/// The most item changes a [`Msg::Reply`] carries [design: the most one answer gives or takes; a
/// longer list is cut, and a longer one on the wire is a malformed message].
pub const CHANGES_MAX: usize = 32;

/// Whether party mode is on for this game: the lobby row (the host's word for a guest).
fn party_on(lobby: Option<&LobbySettings>) -> bool {
    lobby.is_some_and(|l| l.on(KEY))
}

// ---- the messages --------------------------------------------------------------------

/// A message of game [`game::PARTY`].
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// A guest's items (item form, count), the player's place for the request `seq` that
    /// follows; `last`: the whole list has come.
    Items { seq: u32, last: bool, entries: Vec<(u32, i32)> },
    /// A guest's character for the conditions of the lines: values (actor value, number) and
    /// perks (form, rank), sent before each request.
    Stats { stats: Vec<(u16, f32)>, perks: Vec<(u32, u8)>, reps: Vec<(u32, f32, f32)> },
    /// Talk to `actor`; `topic` 0: the greeting, else the topic a script's force greet named
    /// (sent as [`T_GREET`], so a no-topic open is the message it always was).
    Open { seq: u32, actor: u32, topic: u32 },
    Pick { seq: u32, index: u8, info: u32 },
    Leave { seq: u32 },
    /// A guest uses a story object the host runs (`fnv_game::coop_party_menu`).
    Activate { seq: u32, reference: u32 },
    /// Same object request, explicitly without a menu or character swap (#9023).
    Mechanism { seq: u32, reference: u32 },
    /// A guest picks button `index` of the box the host sent it.
    Button { seq: u32, index: u8 },
    /// A guest picks item `item` of menu `base` at terminal `reference` (#10012).
    Terminal { seq: u32, reference: u32, base: u32, item: u8 },
    /// A guest's quest weapon sets off `explosion` at `at` in the host's world (#10012); sent
    /// with Party mode off too. The host sends it back when it cannot, for the guest's game to
    /// set it off alone.
    Blast { explosion: u32, at: [f32; 3] },
    /// What the players listening to a guest lend its lines' checks (`fnv_game::coop_listen`:
    /// actor value, number), apart from its own [`Msg::Stats`] and after them, for the request
    /// `seq`. `refresh`: this is the request itself, the guest asks for its choices again
    /// (`Game::party_refresh`); else the open, pick or other request follows. Only between
    /// games that both have Listen to Conversation ([`Tables::listen`]).
    Listeners { seq: u32, refresh: bool, lent: Vec<(u16, f32)> },
    /// A guest chose item `item` of menu `menu` at terminal `reference`, and its own game ran it
    /// (one the host runs in its place is a [`Msg::Terminal`]); `password`: it holds the
    /// terminal's password note.
    TerminalChoice { seq: u32, reference: u32, menu: u32, item: u8, password: bool },
    /// The host's answer to request `seq`.
    Reply { seq: u32, reply: Reply },
    /// What a result script changed in the guest's character (#8660), sent after the reply it
    /// came with: karma gained, perks (form, new rank) and reputation points (form, infamy, fame).
    /// A guest game that does not know the message drops it, as it does any it cannot decode.
    /// `source`: the stage or line the karma and perks came from, when a claimed stage's replay
    /// runs it again.
    Traits { karma: f32, perks: Vec<(u32, u8)>, reps: Vec<(u32, f32, f32)>, source: Option<Source> },
    /// The host's answer to an [`Msg::Activate`], [`Msg::Mechanism`], [`Msg::Button`] or
    /// [`Msg::Terminal`].
    MenuReply { seq: u32, reply: MenuReply },
    /// The host opens something this guest did not ask for: its answer of sequence `seq`
    /// ([`SHOWN`]) follows, a [`Msg::Reply`] of a talk with `actor` (`through` an activator, 0
    /// for none), or with `actor` 0 a [`Msg::MenuReply`]. Never a guest's to send.
    Show { seq: u32, actor: u32, through: u32 },
}

/// Set in the sequence of what the host opens unasked, so it is never one of the guest's own
/// requests (those count up from 1). Alone it is no sequence of the host's: a guest's
/// [`Msg::Leave`] with it says that nothing of the host's, a box neither, is open in its game
/// any more (it loaded a save); a host without the feature reads a plain Leave.
const SHOWN: u32 = 1 << 31;

/// [design] A numbered Leave for an ordinary answer must never be a normal
/// conversation exit, a save load, or the refusal of an unsolicited Show.
/// The two high bits distinguish it even after the screen has been replaced.
const ASKED: u32 = 1 << 30;

fn declined(seq: u32) -> u32 {
    SHOWN | ASKED | seq
}

fn decline_late(tables: &mut Tables, seq: u32) {
    if seq & SHOWN == 0 && tables.party_use_peers.contains(&0) {
        tables.send(0, game::PARTY, Msg::Leave { seq: declined(seq) }.encode());
    }
}

const T_ITEMS: u8 = 0;
const T_OPEN: u8 = 1;
const T_PICK: u8 = 2;
const T_LEAVE: u8 = 3;
const T_STATS: u8 = 4;
/// An open with a topic: a guest's script force greet (#7518).
const T_GREET: u8 = 5;
/// A guest's activation of a story object with a message box (#8122).
const T_ACTIVATE: u8 = 6;
/// A guest's button choice on a relayed message box (#8122).
const T_BUTTON: u8 = 7;
/// A guest's pick on a terminal's menu that moves a quest (#10012).
const T_TERMINAL: u8 = 9;
/// A guest's quest weapon's explosion, and the host's return of it (#10012).
const T_BLAST: u8 = 10;
/// A guest's [`Msg::Listeners`] (`crate::coop_listen`), part of the optional co-op feature
/// Listen to Conversation (5218): never sent to a host without it, and one from a guest
/// without it is not taken [design: the numbers below it are other party messages'].
const T_LISTENERS: u8 = 13;
/// A guest's choice in a terminal, only to a host with the feature ([`Tables::terminal_stream`]).
const T_TERMINAL_CHOICE: u8 = nvf_coop::action::TERMINAL_CHOICE;

/// A terminal snapshot is contiguous in the outgoing actions. Keep ordinary
/// Party requests on their existing path even when sent in the same frame.
pub fn terminal_batch_len(actions: &[(u32, u8, Vec<u8>)]) -> Option<usize> {
    let tag = |i: usize| {
        let (0, game::PARTY, blob) = actions.get(i)? else { return None };
        blob.first().copied()
    };
    if tag(0) != Some(T_STATS) {
        return None;
    }
    let mut i = 1;
    while tag(i) == Some(T_ITEMS) {
        i += 1;
    }
    (i > 1 && tag(i) == Some(T_TERMINAL_CHOICE)).then_some(i + 1)
}
/// Values a [`Msg::Stats`] or a [`Msg::Listeners`] carries at most [design: S.P.E.C.I.A.L., karma,
/// the skills and the guest's body (`fnv_game::coop_party::body_codes`) are fewer, so this leaves
/// room for more].
const STATS_MAX: usize = 40;
/// Perks and reputations a [`Msg::Stats`] carries at most: the game side's limits (tagged there).
const PERKS_MAX: usize = fnv_game::coop_party::PERKS_MAX;
const REPS_MAX: usize = fnv_game::coop_party::REPS_MAX;
/// The host's report of a script's change to a guest's character (#8660).
const T_TRAITS: u8 = 8;
/// A guest's use of a shared mechanism (#9023). 11, 13 and 14 are for #9950, #9524 and #9790.
const T_MECHANISM: u8 = 12;
/// A [`Msg::Traits`]' source: none, a quest's stage, a line's script.
const S_NONE: u8 = 0;
const S_STAGE: u8 = 1;
const S_LINE: u8 = 2;
/// The host's word that an unasked answer follows (#9950, optional feature 9950 revision 1,
/// `engine/nvf-coop/features/party-use-screen.wire`).
const T_SHOW: u8 = 11;
const T_REPLY: u8 = 16;
const T_MENU_REPLY: u8 = 17;
const MENU_SHOWN: u8 = 0;
const MENU_DONE: u8 = 1;
const MENU_REFUSED: u8 = 2;
/// A box with its text's numbers (#8621): only to a guest that negotiated optional feature
/// 8621 (`Tables::box_vars_peers`); an older guest does not know this kind.
const MENU_SHOWN_VARS: u8 = 3;

const THEN_CHOICES: u8 = 0;
const THEN_ENDED: u8 = 1;
const THEN_REFUSED: u8 = 2;

const C_PROMPT: u8 = 1;
const C_GOODBYE: u8 = 2;
const C_DARKENED: u8 = 4;
const C_DUMB: u8 = 8;
const C_CHALLENGE: u8 = 16;
const K_NEEDED: u8 = 1;
const K_HAVE: u8 = 2;
const K_SKILL: u8 = 4;

/// The choices a message holds: at most [`CHOICES_MAX`]. When the list is longer the middle
/// is cut and its end kept: the way out and the few entries before it (the host adds a guest's
/// trade and the like just before the way out), whichever way the way out is marked.
fn cut_choices(choices: &[Choice]) -> Vec<Choice> {
    if choices.len() <= CHOICES_MAX {
        return choices.to_vec();
    }
    let ways_out = choices.iter().rev().take_while(|c| c.goodbye).count();
    let tail = (ways_out + CHOICES_MAX / 4).min(CHOICES_MAX / 2);
    let mut out = choices[..CHOICES_MAX - tail].to_vec();
    out.extend_from_slice(&choices[choices.len() - tail..]);
    out
}

fn put_choice(w: &mut W, c: &Choice) {
    w.u32(c.topic.0).u32(c.info.0).u16(c.chars.min(u16::MAX as usize) as u16);
    let flags = [(c.prompt, C_PROMPT), (c.goodbye, C_GOODBYE), (c.darkened, C_DARKENED), (c.dumb, C_DUMB), (c.challenge.is_some(), C_CHALLENGE)];
    w.u8(flags.iter().filter(|(on, _)| *on).fold(0, |a, (_, f)| a | f));
    if let Some(ch) = &c.challenge {
        let k = [(ch.needed.is_some(), K_NEEDED), (ch.have.is_some(), K_HAVE), (ch.skill.is_some(), K_SKILL)];
        w.u32(ch.form.0).u8(k.iter().filter(|(on, _)| *on).fold(0, |a, (_, f)| a | f));
        w.f32(ch.needed.unwrap_or(0.0) as f32).f32(ch.have.unwrap_or(0.0) as f32).u16(ch.skill.unwrap_or(0));
    }
}

fn get_choice(r: &mut R) -> Option<Choice> {
    let (topic, info, chars, flags) = (FormId(r.u32()?), FormId(r.u32()?), r.u16()?, r.u8()?);
    let challenge = if flags & C_CHALLENGE != 0 {
        let (form, k) = (FormId(r.u32()?), r.u8()?);
        let (needed, have, skill) = (r.f32()?, r.f32()?, r.u16()?);
        Some(Challenge { form, difficulty: None, chance: None, needed: (k & K_NEEDED != 0).then_some(f64::from(needed)), have: (k & K_HAVE != 0).then_some(f64::from(have)), skill: (k & K_SKILL != 0).then_some(skill) })
    } else {
        None
    };
    Some(Choice { topic, info, chars: usize::from(chars), prompt: flags & C_PROMPT != 0, goodbye: flags & C_GOODBYE != 0, darkened: flags & C_DARKENED != 0, challenge, dumb: flags & C_DUMB != 0 })
}

/// Recognize a quest strike without decoding other party messages.
pub fn is_blast(blob: &[u8]) -> bool {
    blob.first() == Some(&T_BLAST) && matches!(Msg::decode(blob), Some(Msg::Blast { .. }))
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = W::default();
        match self {
            Msg::Items { seq, last, entries } => {
                w.u8(T_ITEMS).u32(*seq).u8(u8::from(*last)).u8(entries.len().min(ITEMS_PER_MSG) as u8);
                for (item, n) in entries.iter().take(ITEMS_PER_MSG) {
                    w.u32(*item).u32(*n as u32);
                }
            }
            Msg::Stats { stats, perks, reps } => {
                let (stats, perks, reps) = (&stats[..stats.len().min(STATS_MAX)], &perks[..perks.len().min(PERKS_MAX)], &reps[..reps.len().min(REPS_MAX)]);
                w.u8(T_STATS).u8(stats.len() as u8);
                for (code, v) in stats {
                    w.u16(*code).f32(*v);
                }
                w.u8(perks.len() as u8);
                for (perk, rank) in perks {
                    w.u32(*perk).u8(*rank);
                }
                w.u8(reps.len() as u8);
                for (rep, infamy, fame) in reps {
                    w.u32(*rep).f32(*infamy).f32(*fame);
                }
            }
            Msg::Traits { karma, perks, reps, source } => {
                let (perks, reps) = (&perks[..perks.len().min(PERKS_MAX)], &reps[..reps.len().min(REPS_MAX)]);
                w.u8(T_TRAITS).f32(*karma).u8(perks.len() as u8);
                for (perk, rank) in perks {
                    w.u32(*perk).u8(*rank);
                }
                w.u8(reps.len() as u8);
                for (rep, infamy, fame) in reps {
                    w.u32(*rep).f32(*infamy).f32(*fame);
                }
                match source {
                    None => w.u8(S_NONE),
                    Some(Source::Stage { quest, stage }) => w.u8(S_STAGE).u32(quest.0).u32(*stage as u32),
                    Some(Source::Line { info, end }) => w.u8(S_LINE).u32(info.0).u8(u8::from(*end)),
                };
            }
            Msg::Open { seq, actor, topic: 0 } => {
                w.u8(T_OPEN).u32(*seq).u32(*actor);
            }
            Msg::Open { seq, actor, topic } => {
                w.u8(T_GREET).u32(*seq).u32(*actor).u32(*topic);
            }
            Msg::Pick { seq, index, info } => {
                w.u8(T_PICK).u32(*seq).u8(*index).u32(*info);
            }
            Msg::Leave { seq } => {
                w.u8(T_LEAVE).u32(*seq);
            }
            Msg::Activate { seq, reference } | Msg::Mechanism { seq, reference } => {
                let tag = if matches!(self, Msg::Mechanism { .. }) { T_MECHANISM } else { T_ACTIVATE };
                w.u8(tag).u32(*seq).u32(*reference);
            }
            Msg::Button { seq, index } => {
                w.u8(T_BUTTON).u32(*seq).u8(*index);
            }
            Msg::Terminal { seq, reference, base, item } => {
                w.u8(T_TERMINAL).u32(*seq).u32(*reference).u32(*base).u8(*item);
            }
            Msg::Blast { explosion, at } => {
                w.u8(T_BLAST).u32(*explosion).f32(at[0]).f32(at[1]).f32(at[2]);
            }
            Msg::Show { seq, actor, through } => {
                w.u8(T_SHOW).u32(*seq).u32(*actor).u32(*through);
            }
            Msg::Listeners { seq, refresh, lent } => {
                let lent = &lent[..lent.len().min(STATS_MAX)];
                w.u8(T_LISTENERS).u32(*seq).u8(u8::from(*refresh)).u8(lent.len() as u8);
                for (code, v) in lent {
                    w.u16(*code).f32(*v);
                }
            }
            Msg::TerminalChoice { seq, reference, menu, item, password } => {
                w.u8(T_TERMINAL_CHOICE).u32(*seq).u32(*reference).u32(*menu).u8(*item).u8(u8::from(*password));
            }
            Msg::MenuReply { seq, reply } => {
                w.u8(T_MENU_REPLY).u32(*seq);
                match &reply.then {
                    MenuThen::Shown { message, buttons, hidden, vars } => {
                        let hidden = &hidden[..hidden.len().min(BUTTONS_MAX)];
                        // A box without numbers keeps the first kind's bytes, which every guest reads.
                        let vars = &vars[..vars.len().min(VARS_MAX)];
                        let kind = if vars.is_empty() { MENU_SHOWN } else { MENU_SHOWN_VARS };
                        w.u8(kind).u32(message.0).u8((*buttons).min(BUTTONS_MAX as u8)).u8(hidden.len() as u8);
                        for h in hidden {
                            w.u8(*h);
                        }
                        if !vars.is_empty() {
                            // The text's numbers (#8621), each as its 64 bits, low word first; a
                            // number that is not finite goes as 0 (a script's division by zero),
                            // which the guest's decoder would refuse with the whole reply.
                            w.u8(vars.len() as u8);
                            for v in vars {
                                let bits = if v.is_finite() { v.to_bits() } else { 0f64.to_bits() };
                                w.u32(bits as u32).u32((bits >> 32) as u32);
                            }
                        }
                    }
                    MenuThen::Done => {
                        w.u8(MENU_DONE);
                    }
                    MenuThen::Refused(why) => {
                        w.u8(MENU_REFUSED).u8(why.code());
                    }
                }
                let items = &reply.items[..reply.items.len().min(CHANGES_MAX)];
                w.u8(items.len() as u8);
                for (item, n) in items {
                    w.u32(item.0).u32(*n as u32);
                }
            }
            Msg::Reply { seq, reply } => {
                w.u8(T_REPLY).u32(*seq);
                match &reply.then {
                    Then::Choices { topic_list, .. } => w.u8(THEN_CHOICES).u8(0).u8(u8::from(*topic_list)),
                    Then::Ended => w.u8(THEN_ENDED).u8(0).u8(0),
                    Then::Refused(why) => w.u8(THEN_REFUSED).u8(why.code()).u8(0),
                };
                let lines = &reply.lines[..reply.lines.len().min(LINES_MAX)];
                w.u8(lines.len() as u8);
                for (t, i) in lines {
                    w.u32(t.0).u32(i.0);
                }
                let choices = match &reply.then {
                    Then::Choices { choices, .. } => cut_choices(choices),
                    _ => Vec::new(),
                };
                w.u8(choices.len() as u8);
                for c in &choices {
                    put_choice(&mut w, c);
                }
                let items = &reply.items[..reply.items.len().min(CHANGES_MAX)];
                w.u8(items.len() as u8);
                for (item, n) in items {
                    w.u32(item.0).u32(*n as u32);
                }
            }
        }
        w.0
    }

    pub fn decode(blob: &[u8]) -> Option<Msg> {
        let mut r = R(blob);
        let m = match r.u8()? {
            T_ITEMS => {
                let (seq, last, n) = (r.u32()?, r.u8()? != 0, r.u8()? as usize);
                if n > ITEMS_PER_MSG {
                    return None;
                }
                let mut entries = Vec::with_capacity(n);
                for _ in 0..n {
                    entries.push((r.u32()?, r.u32()? as i32));
                }
                Msg::Items { seq, last, entries }
            }
            T_STATS => {
                let n = r.u8()? as usize;
                if n > STATS_MAX {
                    return None;
                }
                let mut stats = Vec::with_capacity(n);
                for _ in 0..n {
                    stats.push((r.u16()?, r.f32()?));
                }
                let n = r.u8()? as usize;
                if n > PERKS_MAX {
                    return None;
                }
                let mut perks = Vec::with_capacity(n);
                for _ in 0..n {
                    perks.push((r.u32()?, r.u8()?));
                }
                let n = r.u8()? as usize;
                if n > REPS_MAX {
                    return None;
                }
                let mut reps = Vec::with_capacity(n);
                for _ in 0..n {
                    reps.push((r.u32()?, r.f32()?, r.f32()?));
                }
                Msg::Stats { stats, perks, reps }
            }
            T_TRAITS => {
                let karma = r.f32()?;
                let n = r.u8()? as usize;
                if n > PERKS_MAX {
                    return None;
                }
                let mut perks = Vec::with_capacity(n);
                for _ in 0..n {
                    perks.push((r.u32()?, r.u8()?));
                }
                let n = r.u8()? as usize;
                if n > REPS_MAX {
                    return None;
                }
                let mut reps = Vec::with_capacity(n);
                for _ in 0..n {
                    reps.push((r.u32()?, r.f32()?, r.f32()?));
                }
                let source = match r.u8()? {
                    S_NONE => None,
                    S_STAGE => Some(Source::Stage { quest: FormId(r.u32()?), stage: r.u32()? as i32 }),
                    S_LINE => Some(Source::Line { info: FormId(r.u32()?), end: r.u8()? != 0 }),
                    _ => return None,
                };
                Msg::Traits { karma, perks, reps, source }
            }
            T_OPEN => Msg::Open { seq: r.u32()?, actor: r.u32()?, topic: 0 },
            T_GREET => match (r.u32()?, r.u32()?, r.u32()?) {
                (_, _, 0) => return None,
                (seq, actor, topic) => Msg::Open { seq, actor, topic },
            },
            T_PICK => Msg::Pick { seq: r.u32()?, index: r.u8()?, info: r.u32()? },
            T_LEAVE => Msg::Leave { seq: r.u32()? },
            T_ACTIVATE => Msg::Activate { seq: r.u32()?, reference: r.u32()? },
            T_MECHANISM => Msg::Mechanism { seq: r.u32()?, reference: r.u32()? },
            T_BUTTON => Msg::Button { seq: r.u32()?, index: r.u8()? },
            T_TERMINAL => Msg::Terminal { seq: r.u32()?, reference: r.u32()?, base: r.u32()?, item: r.u8()? },
            T_BLAST => Msg::Blast { explosion: r.u32()?, at: [r.f32()?, r.f32()?, r.f32()?] },
            T_SHOW => match (r.u32()?, r.u32()?, r.u32()?) {
                (seq, _, _) if seq & SHOWN == 0 => return None,
                // A box is through nothing.
                (_, 0, through) if through != 0 => return None,
                (seq, actor, through) => Msg::Show { seq, actor, through },
            },
            T_LISTENERS => {
                let seq = r.u32()?;
                let refresh = match r.u8()? {
                    0 => false,
                    1 => true,
                    _ => return None,
                };
                let n = r.u8()? as usize;
                if n > STATS_MAX {
                    return None;
                }
                let mut lent = Vec::with_capacity(n);
                for _ in 0..n {
                    lent.push((r.u16()?, r.f32()?));
                }
                Msg::Listeners { seq, refresh, lent }
            }
            T_TERMINAL_CHOICE => Msg::TerminalChoice {
                seq: r.u32()?, reference: r.u32()?, menu: r.u32()?, item: r.u8()?,
                password: match r.u8()? { 0 => false, 1 => true, _ => return None },
            },
            T_MENU_REPLY => {
                let seq = r.u32()?;
                let then = match r.u8()? {
                    kind @ (MENU_SHOWN | MENU_SHOWN_VARS) => {
                        let (message, buttons, n) = (FormId(r.u32()?), r.u8()?, r.u8()? as usize);
                        if usize::from(buttons) > BUTTONS_MAX || n > BUTTONS_MAX {
                            return None;
                        }
                        let mut hidden = Vec::with_capacity(n);
                        for _ in 0..n {
                            hidden.push(r.u8()?);
                        }
                        let n = if kind == MENU_SHOWN_VARS { r.u8()? as usize } else { 0 };
                        if n > VARS_MAX || (kind == MENU_SHOWN_VARS && n == 0) {
                            return None;
                        }
                        let mut vars = Vec::with_capacity(n);
                        for _ in 0..n {
                            let (lo, hi) = (r.u32()?, r.u32()?);
                            vars.push(Some(f64::from_bits(u64::from(lo) | (u64::from(hi) << 32))).filter(|v| v.is_finite())?);
                        }
                        MenuThen::Shown { message, buttons, hidden, vars }
                    }
                    MENU_DONE => MenuThen::Done,
                    MENU_REFUSED => MenuThen::Refused(Refusal::from_code(r.u8()?)?),
                    _ => return None,
                };
                let n = r.u8()? as usize;
                if n > CHANGES_MAX {
                    return None;
                }
                let mut items = Vec::with_capacity(n);
                for _ in 0..n {
                    items.push((FormId(r.u32()?), r.u32()? as i32));
                }
                Msg::MenuReply { seq, reply: MenuReply { then, items } }
            }
            T_REPLY => {
                let (seq, kind, why, topic_list) = (r.u32()?, r.u8()?, r.u8()?, r.u8()? != 0);
                let n = r.u8()? as usize;
                if n > LINES_MAX {
                    return None;
                }
                let mut lines = Vec::new();
                for _ in 0..n {
                    lines.push((FormId(r.u32()?), FormId(r.u32()?)));
                }
                let n = r.u8()? as usize;
                if n > CHOICES_MAX {
                    return None;
                }
                let mut choices = Vec::new();
                for _ in 0..n {
                    choices.push(get_choice(&mut r)?);
                }
                let n = r.u8()? as usize;
                if n > CHANGES_MAX {
                    return None;
                }
                let mut items = Vec::new();
                for _ in 0..n {
                    items.push((FormId(r.u32()?), r.u32()? as i32));
                }
                let then = match kind {
                    THEN_CHOICES => Then::Choices { choices, topic_list },
                    THEN_ENDED => Then::Ended,
                    THEN_REFUSED => Then::Refused(Refusal::from_code(why)?),
                    _ => return None,
                };
                Msg::Reply { seq, reply: Reply { lines, then, items } }
            }
            _ => return None,
        };
        r.done().then_some(m)
    }
}

/// A guest's items as the messages that carry them: at most [`ITEMS_MAX`] kinds, the
/// whole list marked `last` on the final one (an empty list is one empty message).
pub fn items_msgs(seq: u32, items: &[(FormId, i32)]) -> Vec<Msg> {
    let items = &items[..items.len().min(ITEMS_MAX)];
    let mut chunks: Vec<&[(FormId, i32)]> = items.chunks(ITEMS_PER_MSG).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let n = chunks.len();
    chunks.into_iter().enumerate().map(|(k, c)| Msg::Items { seq, last: k + 1 == n, entries: c.iter().map(|(i, n)| (i.0, *n)).collect() }).collect()
}

/// A change to a guest's character as the messages that carry it: the perks and reputations in
/// parts of at most [`PERKS_MAX`] and [`REPS_MAX`], the karma in the first only.
fn traits_msgs(c: &fnv_game::coop_party::TraitChange) -> Vec<Msg> {
    let (mut perks, mut reps) = (c.perks.chunks(PERKS_MAX), c.reps.chunks(REPS_MAX));
    let n = perks.len().max(reps.len()).max(1);
    (0..n)
        .map(|k| Msg::Traits {
            karma: if k == 0 { c.karma as f32 } else { 0.0 },
            perks: perks.next().unwrap_or_default().iter().map(|(p, r)| (p.0, *r)).collect(),
            reps: reps.next().unwrap_or_default().iter().map(|(r, [i, f])| (r.0, *i as f32, *f as f32)).collect(),
            source: c.source,
        })
        .collect()
}

// ---- the game's systems --------------------------------------------------------------

/// One guest's items: the request's sequence, the list, and whether it is whole.
type Snapshot = (u32, Vec<(FormId, i32)>, bool);

/// A Show and its answer can arrive in separate frames, or while the last line
/// of the preceding conversation is still playing.
struct ShownTalk {
    seq: u32,
    actor: FormId,
    through: Option<FormId>,
    reply: Option<Reply>,
}

/// What the host has of each guest's items (the request's sequence, the list, whole or not).
#[derive(Default)]
struct Held {
    items: HashMap<u8, Snapshot>,
    /// Last ordinary request that took effect for each guest on this stream.
    handled: HashMap<u8, u32>,
    /// Last mechanism press per negotiated guest on the ordered stream.
    mechanisms: HashMap<u8, u32>,
    /// A guest: the next request's sequence.
    seq: u32,
    /// A guest: the refresh of its choices it waits for the host's answer to, by sequence; a
    /// pick meanwhile has its own ([`Held::pending`]).
    refresh: Option<u32>,
    /// A guest: the open or pick it waits for the host's answer to, by sequence; an answer to
    /// any other is late (the guest gave it up or asked again since) and only its item changes
    /// are taken.
    pending: Option<u32>,
    /// A guest: the object activate or button it waits for the host's menu answer to, by sequence.
    menu_pending: Option<u32>,
    /// An expired use's ordinary reply precedes all its Shows on this stream.
    /// Keep refusing them across frames until the next ordinary answer.
    decline_shows: bool,
    /// A guest: the box the host said follows unasked, by sequence.
    box_shown: Option<u32>,
    talk_shown: Option<ShownTalk>,
    /// After a load, only a reply to a fresh request puts us past the old screens.
    restored: bool,
    /// [design] Last guest sequence before the save changed. A new reply
    /// crosses the boundary even if its UI request has since timed out.
    loaded_after: u32,
    /// The host: how many it opened unasked, for the next one's sequence.
    shows: u32,
    /// The host: the talk each guest was shown last, until a replacement succeeds.
    shown: HashMap<u8, u32>,
    /// The host: a numbered Leave for a box may only release that very box.
    shown_boxes: HashMap<u8, u32>,
    /// Party was active on this link, possibly before the setting went off.
    guest_seen: bool,
    /// Guest: identify the newest press for logging only. It never blocks the next one.
    last_mechanism: Option<u32>,
    /// The host: its rule that listeners' skills count (`crate::coop_listen::SKILLS_ROW`) is off.
    skills_off: bool,
    /// The host: the guests' terminal choices to run, once it is not loading ([`host_terminals`]).
    terminals: Vec<TerminalAsk>,
    // Stats precede Items on the ordered stream. Bind them to just that snapshot.
    terminal_stats: HashMap<u8, Option<u32>>,
    last_terminal: HashMap<u8, u32>,
    /// The guest's agreement when the game queued its requests.
    terminal_stream: Option<u64>,
}

/// A guest's choice in a terminal, with what it carried then.
struct TerminalAsk {
    from: u8,
    items: std::collections::BTreeMap<FormId, i32>,
    traits: fnv_game::coop_party::Traits,
    pick: TerminalPick,
}

/// A guest load starts a new App. Carry the last issued sequence across the
/// handoff so the old stream's ordinary replies cannot look like new requests.
#[derive(Resource, Default)]
pub struct PartyHandoff {
    pub last: Option<u32>,
    pub restore: Option<u32>,
}

// Other Party requests can use the high bit for host-initiated replies.
// Compare the low 31 bits on both builds, keeping the full sequence for replies.
fn newer_press(seq: u32, last: u32) -> bool {
    matches!(seq.wrapping_sub(last) & 0x7fff_ffff, 1..=0x3fff_ffff)
}

pub struct CoopPartyPlugin;

impl Plugin for CoopPartyPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PartyHandoff>().add_systems(Update, talks.after(crate::coop_talk::share).in_set(PlaySet::Ui));
    }
}

#[allow(clippy::too_many_arguments)]
fn talks(
    mut script: Option<ResMut<ScriptState>>,
    mut tables: Option<ResMut<Tables>>,
    lobby: Option<Res<LobbySettings>>,
    mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>,
    time: Option<Res<Time<Real>>>,
    phys: Option<Res<crate::phys::PhysState>>,
    mut sim: Option<ResMut<SimState>>,
    mut held: Local<Held>,
    mut handoff: ResMut<PartyHandoff>,
) {
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { return };
    let Some(tables) = tables.as_deref_mut().filter(|t| t.on) else {
        // What a guest's use left open is given up in the played world before it is
        // forgotten, or its object's script would open it for the host (#9950). Under a
        // loading screen that waits a frame.
        let over = !rt.game.party_use_open() || sim.as_deref_mut().is_none_or(|sim| with_world(rt, sim, |rt| rt.game.party_use_end()));
        rt.game.party_menu_clear();
        if over {
            rt.game.party = Default::default();
        }
        held.items.clear();
        held.handled.clear();
        held.terminals.clear();
        held.terminal_stats.clear();
        held.last_terminal.clear();
        held.terminal_stream = None;
        held.mechanisms.clear();
        if let Some(tables) = tables.as_deref_mut() {
            tables.quest_blasts.clear();
        }
        held.last_mechanism = None;
        held.pending = None;
        held.refresh = None;
        held.menu_pending = None;
        held.box_shown = None;
        held.talk_shown = None;
        held.restored = false;
        held.decline_shows = false;
        held.shown.clear();
        held.shown_boxes.clear();
        held.guest_seen = false;
        handoff.last = None;
        return;
    };
    let g = &mut rt.game;
    // On the host too: how often a guest's quest weapon may go off here is counted on it.
    if let Some(time) = time.as_deref() {
        g.party.clock = time.elapsed_secs_f64();
    }
    if tables.host {
        // Where each actor is drawn in the host's current place (`phys.location()`), for the
        // reach checks: only while a guest's request waits. Keyed by reference, so an actor's
        // parts (which carry its `RefVisual` with their own local transforms) never stand in
        // for it. An actor drawn standing this frame without a character counts where it is
        // drawn standing: the residents walk the actors and the world's state keeps where the
        // data placed them, so a guest walking up to an NPC that had walked off and stopped
        // (Johnson Nash in Primm after his greeting) was judged by the placement, 470 units
        // away, and refused [observed: rt4, 0.10.0]. `drawn_space` carries that place's space.
        // Only an actor with neither falls back to its place in the world's state.
        g.party.drawn.clear();
        g.party.drawn_space = None;
        if let Some(phys) = phys.as_deref().filter(|_| tables.actions_in.iter().any(|a| a.2 == game::PARTY)) {
            let loc = phys.location();
            let space = loc.interior.unwrap_or(loc.world);
            g.party.drawn_space = (space != 0).then_some(FormId(space));
            g.party.drawn = phys.standing_drawn().map(|(id, f)| (FormId(id), f)).collect();
            g.party.drawn.extend(phys.npcs.keys().filter_map(|&id| phys.npc_drawn_feet(id).map(|f| (FormId(id), f))));
        }
    }
    // In the played world: outside it the game holds an empty stand-in, so the items a guest
    // told the host of were none, and what the host's scripts gave or took never reached it.
    let Some(sim) = sim.as_deref_mut() else { return };
    let party = party_on(lobby.as_deref());
    with_world(rt, sim, |rt| {
        if tables.host {
            held.skills_off = lobby.as_deref().is_some_and(|l| !l.on(crate::coop_listen::SKILLS_ROW));
            host_talks(&mut rt.game, tables, party, &mut held);
        } else {
            let screens = tables.party_use_peers.contains(&0);
            if let Some(seq) = handoff.restore.take().filter(|_| screens) {
                held.seq = seq;
                // Restore the old Local marker. The loaded game starts unseen.
                held.guest_seen = true;
            }
            guest_talks(&mut rt.game, tables, party, &mut held, &mut corner);
            handoff.last = (screens && held.guest_seen).then_some(held.seq);
        }
    });
}

/// The host observes every pose before the pump publishes the latest one.
/// An old button may be between DOWN and revival in this same batch.
pub fn note_pose(tables: &mut Tables, id: u8, state: &nvf_coop::net::PlayerState) {
    if state.has(nvf_coop::net::flag::DOWN) && !tables.party_downed.contains(&id) {
        tables.party_downed.push(id);
    }
}

/// [design] Called in event order, before the action pump, on a 9950 link.
/// A Hello can split Show from its answer. Strip old presentation and
/// unhandled requests, but keep received or unsent results for this character.
/// Items already accepted by the old stream cannot safely be sent again.
pub fn stream_reset(tables: &mut Tables, inbox: &mut Vec<(u8, Vec<u8>)>, id: u8, host: bool) {
    if host {
        // A first join has no screens to close.
        if !tables.party_use_peers.contains(&id) {
            return;
        }
    } else if !std::mem::replace(&mut tables.party_stream_seen, true) {
        return;
    }
    if !tables.party_stream_resets.contains(&id) {
        tables.party_stream_resets.push(id);
    }
    let stale = |game_id: u8, blob: &[u8], request: bool| {
        if game_id != game::PARTY {
            return false;
        }
        match Msg::decode(blob) {
            Some(Msg::Blast { .. }) => false,
            Some(Msg::Show { .. }) => true,
            // The guest's own game ran its terminal choice: one that arrived whole still
            // counts, with the report before it (`Msg::TerminalChoice`).
            Some(Msg::Stats { .. } | Msg::Items { .. } | Msg::TerminalChoice { .. }) => !host,
            _ => request,
        }
    };
    inbox.retain(|(from, item)| {
        *from != id || nvf_coop::action::Action::decode(item).is_none_or(|a| !stale(a.game, &a.blob, host))
    });
    tables.actions_in.retain(|(from, _, game_id, blob)| *from != id || !stale(*game_id, blob, host));
    tables.actions_out.retain(|(table, game_id, blob)| *table != u32::from(id) || !stale(*game_id, blob, !host));
}

/// The host's side of a frame; `g` holds the played world ([`with_world`]).
fn host_talks(g: &mut fnv_game::Game, tables: &mut Tables, party: bool, held: &mut Held) {
    if g.party.on != party {
        info!("party mode: {} for this host: another player's hit or kill is the player's in a world actor's OnHit and OnDeath blocks", if party { "on" } else { "off" });
        if !party {
            g.party.clear_hires();
        }
        g.party.on = party;
    }
    g.party.spots = tables.spots.iter().map(|(&id, &(space, feet))| (id, (FormId(space), feet))).collect();
    // What a guest's use left open is given up before that guest is forgotten (#9950).
    // [design] The link says a restart at once (`party_resets`), the social pump again
    // (`started_over`).
    let mut restarted: Vec<u8> = std::mem::take(&mut tables.party_resets).into_iter().collect();
    restarted.extend(std::mem::take(&mut tables.started_over));
    let resets = std::mem::take(&mut tables.party_stream_resets);
    held.handled.retain(|id, _| tables.names.contains_key(id) && !restarted.contains(id) && !resets.contains(id));
    // Same for its mechanism presses: the reset already dropped the unhandled ones.
    held.mechanisms.retain(|id, _| tables.mechanism_peers.contains(id) && !resets.contains(id));
    let downed = std::mem::take(&mut tables.party_downed);
    let down = |tables: &Tables, id| downed.contains(&id) || tables.party_down.contains(&id);
    g.party_use_tick(
        |id| tables.names.contains_key(&id) && !restarted.contains(&id) && !resets.contains(&id),
        |id| !down(tables, id),
    );
    for id in resets {
        held.items.remove(&id);
        if party && !restarted.contains(&id) {
            // Give even an idle guest a first frame of the new stream.
            g.party.shows.push((id, Shown::Box(MenuReply { then: MenuThen::Done, items: vec![] })));
        }
    }
    g.party.shows_to = tables.party_use_peers.iter().copied().collect();
    held.shown.retain(|id, _| g.party.talks.contains_key(id));
    held.shown_boxes.retain(|id, _| g.party.menu.boxes.contains_key(id));
    // Turning party mode off clears all open host boxes.
    if !party {
        g.party.menu.boxes.clear();
    } else {
        g.party.menu.boxes.retain(|id, _| tables.names.contains_key(id));
    }
    held.last_terminal.retain(|id, _| tables.names.contains_key(id));
    held.terminal_stats.retain(|id, _| tables.terminal_peers.contains(id));
    let mut children = std::mem::take(&mut g.party.terminal_child);
    children.retain(|id, (reference, _)| {
        use fnv_game::coop_party::{within, TALK_REACH};
        tables.terminal_peers.contains(id) && within(g.party.spots.get(id).copied(), g.space_pos(*reference), TALK_REACH)
    });
    g.party.terminal_child = children;
    held.items.retain(|id, _| tables.names.contains_key(id));
    held.terminals.retain(|t| tables.names.contains_key(&t.from) && tables.terminal_peers.contains(&t.from));
    // Deferred cleanup (`Game::party_use_tick`) owns a copy of the old character.
    // A restart keeps the slot in names and can reuse the last snapshot's
    // sequence. Forget the old run before taking any new request fragments.
    for id in restarted {
        held.mechanisms.remove(&id);
        tables.quest_blasts.remove(&id);
        held.items.remove(&id);
        g.party_leave(id);
        // Its unanswered questions and pending companion pick go too, not to the new run.
        g.party.retain_talks(|guest| *guest != id);
        g.party_menu_forget(id);
        g.party.traits.remove(&id);
        g.party.echo.remove(&id);
        g.party.changed.retain(|(guest, _)| *guest != id);
        g.party.terminal_child.remove(&id);
        held.terminal_stats.remove(&id);
        held.last_terminal.remove(&id);
        held.terminals.retain(|t| t.from != id);
    }
    // A departed guest is already absent from names. Let party_leave finish
    // the speaker's Dialogue package before pruning any remaining talks.
    g.party.retain_talks(|id| tables.names.contains_key(id));
    g.party.traits.retain(|id, _| tables.names.contains_key(id));
    g.party.echo.retain(|id, _| tables.names.contains_key(id));
    // Older choices must take effect before any new Party request is checked.
    host_terminals(g, tables, held);
    // The lines of the guests' talks, heard in this world (`Game::party_echo_tick`).
    g.party_echo_tick();
    // The guests whose box was given up are told.
    send_shows(g, tables, held);
    for (from, table, blob) in tables.take_actions(game::PARTY) {
        let (0, Some(msg)) = (table, Msg::decode(&blob)) else { continue };
        // [design] Two separately submitted actions can carry the same request.
        // A repeated button or Leave must not act on the next screen.
        // Only 9950 reserves the high bit. Older guests can use all 32 bits.
        let screens = g.party.shows_to.contains(&from);
        let ordinary = match &msg {
            Msg::Items { seq, .. } | Msg::Open { seq, .. } | Msg::Pick { seq, .. }
            | Msg::Listeners { seq, .. } | Msg::Activate { seq, .. } | Msg::Button { seq, .. } | Msg::Terminal { seq, .. } => Some(*seq),
            Msg::Leave { seq } if !screens || seq & SHOWN == 0 => Some(*seq),
            _ => None,
        };
        if let (Some(seq), Some(&last)) = (ordinary, held.handled.get(&from)) {
            if seq == last || (screens && (seq.wrapping_sub(last) & !SHOWN) >= ASKED) {
                continue;
            }
        }
        let at = tables.actors.get(&from).map(|r| FormId(*r));
        let reply = |seq: u32, reply: Reply| Msg::Reply { seq, reply }.encode();
        // What its listeners lend a guest, before its request; from a game that agreed to
        // Listen to Conversation only. With the host's rule off they count for nothing,
        // whatever the guest sends.
        if let Msg::Listeners { lent, .. } = &msg {
            if !tables.listen_peers.contains(&from) {
                continue;
            }
            // A refresh or a listener report belongs to a conversation, never a terminal choice.
            held.terminal_stats.remove(&from);
            g.party_set_listeners(from, if held.skills_off { &[] } else { lent });
        }
        // A guest without optional feature 8621 gets a box without its numbers, which it
        // shows as written, as before #8621.
        let vars_ok = tables.box_vars_peers.contains(&from);
        let menu_reply = |seq: u32, reply: MenuReply| Msg::MenuReply { seq, reply: for_guest(reply, vars_ok) }.encode();
        // The report belongs to one request. A dialogue or menu request
        // has spent it even when that request was refused.
        if matches!(msg, Msg::Open { .. } | Msg::Pick { .. } | Msg::Leave { .. } | Msg::Activate { .. } | Msg::Button { .. } | Msg::Terminal { .. }) {
            held.terminal_stats.remove(&from);
        }
        match msg {
            Msg::Items { seq, last, entries } => {
                // One report covers one uninterrupted list, through its last chunk.
                if held.items.get(&from).is_some_and(|(s, _, whole)| *s != seq || *whole) {
                    held.terminal_stats.remove(&from);
                }
                if let Some(snapshot) = held.terminal_stats.get_mut(&from) {
                    snapshot.get_or_insert(seq);
                }
                let e = held.items.entry(from).or_insert((seq, Vec::new(), false));
                if e.0 != seq {
                    *e = (seq, Vec::new(), false);
                }
                let room = ITEMS_MAX.saturating_sub(e.1.len());
                if entries.len() > room {
                    held.terminal_stats.remove(&from);
                }
                e.1.extend(entries.into_iter().take(room).map(|(i, n)| (FormId(i), n)));
                e.2 = last;
            }
            Msg::Stats { stats, perks, reps } => {
                if tables.terminal_peers.contains(&from) {
                    // Do not append a new report to an abandoned list with the same sequence.
                    held.items.remove(&from);
                    held.terminal_stats.insert(from, None);
                }
                let perks = perks.into_iter().map(|(p, r)| (FormId(p), r)).collect();
                let reps = reps.into_iter().map(|(r, i, f)| (FormId(r), [i, f])).collect();
                g.party_set_traits(from, &fnv_game::coop_party::Told { stats, perks, reps });
            }
            Msg::Listeners { refresh: false, .. } => {}
            // Nothing of the host's is open in that guest's game any more: the box too.
            Msg::Leave { seq: SHOWN } if g.party.shows_to.contains(&from) => {
                held.shown.remove(&from);
                held.shown_boxes.remove(&from);
                info!("party mode: {} has nothing of the host's open any more", tables.name(from));
                g.party_nothing_open(from);
            }
            Msg::Leave { seq } if g.party.shows_to.contains(&from) && held.shown_boxes.get(&from) == Some(&seq) => {
                held.shown_boxes.remove(&from);
                g.party_box_dropped(from);
            }
            // A guest that did not take a talk opened for it says so with that talk's
            // sequence: the one it asked for since stays.
            Msg::Leave { seq } if seq & SHOWN != 0 && g.party.shows_to.contains(&from) => {
                // A refusal must not start yet another talk on a busy guest.
                if held.shown.get(&from) == Some(&seq) {
                    held.shown.remove(&from);
                    g.party_talk_dropped(from);
                }
            }
            Msg::Leave { seq } => {
                held.handled.insert(from, seq);
                held.shown.remove(&from);
                let items: std::collections::BTreeMap<FormId, i32> = held.items.get(&from).map(|(_, items, _)| items.iter().copied().collect()).unwrap_or_default();
                if g.party_left(from, at, &items) {
                    info!("party mode: {} left its conversation", tables.name(from));
                }
            }
            Msg::Open { seq, .. } | Msg::Pick { seq, .. } | Msg::Listeners { seq, .. } if !party => {
                tables.send(u32::from(from), game::PARTY, reply(seq, Reply::refused(Refusal::Off)));
            }
            // Incomplete or missing item snapshot for this sequence (e.g. a dropped items
            // message): retryable `Busy` rather than `NotAvailable`, so the guest keeps the
            // choice on screen and can try again. So with no word yet of the guest's character:
            // the run would read and change the host's.
            Msg::Open { seq, .. } | Msg::Pick { seq, .. } | Msg::Listeners { seq, .. } if !g.party.traits.contains_key(&from) || held.items.get(&from).is_none_or(|(s, _, whole)| *s != seq || !*whole) => {
                tables.send(u32::from(from), game::PARTY, reply(seq, Reply::refused(Refusal::Busy)));
            }
            // A force greet names the speaker, even when it opens through a device.
            Msg::Open { seq, actor, .. } if down(tables, from) && g.party_device_action(g.party_talked_to(from, at, FormId(actor))) => {
                tables.send(u32::from(from), game::PARTY, reply(seq, Reply::refused(Refusal::Busy)));
            }
            Msg::Open { seq, actor, topic } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let topic = (topic != 0).then_some(FormId(topic));
                let r = g.party_open_topic(from, at, &items, FormId(actor), topic);
                remember_talk(held, tables, from, seq, &r);
                let asked = topic.map_or(String::new(), |t| format!(" (its script's force greet, topic {})", g.data.name(t)));
                info!("party mode: {} asks to talk to {}{asked}: {}", tables.name(from), g.data.name(FormId(actor)), outcome(&r));
                took(held, from, &r.items);
                tables.send(u32::from(from), game::PARTY, reply(seq, r));
            }
            // Cleanup ran before this batch. A delayed use could start a new
            // greeting here, and an older guest can still have a trade box.
            Msg::Activate { seq, reference } if party && down(tables, from) && g.party_device_action(FormId(reference)) => {
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, MenuReply::refused(Refusal::Busy)));
            }
            Msg::Button { seq, .. } if party && down(tables, from) && g.party.menu.boxes.get(&from).is_some_and(|b| g.party_device_action(b.reference)) => {
                g.party_box_dropped(from);
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, MenuReply::refused(Refusal::NoTalk)));
            }
            Msg::Mechanism { seq, reference } => {
                if from == 0 || !tables.mechanism_peers.contains(&from) {
                    continue;
                }
                if held.mechanisms.get(&from).is_some_and(|&last| !newer_press(seq, last)) {
                    continue;
                }
                held.mechanisms.insert(from, seq);
                let r = g.party_mechanism(from, at, FormId(reference), tables.mechanisms_drawn.contains(&reference));
                info!("co-op: guest {from} uses mechanism {reference:08X}: {}", menu_outcome(&r));
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, r));
            }
            Msg::Activate { seq, .. } | Msg::Button { seq, .. } | Msg::Terminal { seq, .. } if !party => {
                g.party_menu_forget(from);
                tables.send(u32::from(from), game::PARTY, menu_reply(seq, MenuReply::refused(Refusal::Off)));
            }
            Msg::Activate { seq, .. } | Msg::Button { seq, .. } | Msg::Terminal { seq, .. } if !g.party.traits.contains_key(&from) || held.items.get(&from).is_none_or(|(s, _, whole)| *s != seq || !*whole) => {
                let r = if matches!(msg, Msg::Button { .. }) { g.party_button_busy(from) } else { MenuReply::refused(Refusal::Busy) };
                answer_menu(held, tables, from, seq, r);
            }
            Msg::Activate { seq, reference } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_activate(from, at, &items, FormId(reference));
                info!("party mode: {} uses {}: {}", tables.name(from), g.data.name(FormId(reference)), menu_outcome(&r));
                answer_menu(held, tables, from, seq, r);
            }
            Msg::Terminal { seq, reference, base, item } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_terminal(from, at, &items, FormId(reference), FormId(base), usize::from(item));
                info!("party mode: {} picks item {item} of {}: {}", tables.name(from), g.data.name(FormId(base)), menu_outcome(&r));
                answer_menu(held, tables, from, seq, r);
            }
            Msg::Blast { .. } if tables.quest_blasts.get(&from).is_some_and(|t| (g.party.clock - t).abs() < BLAST_EVERY) => {
                info!("co-op: {}'s quest weapon is still cooling down", tables.name(from));
            }
            Msg::Blast { explosion, at } => {
                let gone_off = g.explode_for_guest(from, FormId(explosion), at);
                info!("co-op: {}'s quest weapon sets off {} at {at:?}: {}", tables.name(from), g.data.name(FormId(explosion)), if gone_off { "in this world" } else { "not here (another place, or refused)" });
                if gone_off {
                    tables.quest_blasts.insert(from, g.party.clock);
                } else {
                    tables.send(u32::from(from), game::PARTY, Msg::Blast { explosion, at }.encode());
                }
            }
            Msg::Button { seq, index } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_button(from, at, &items, usize::from(index));
                info!("party mode: {} picks button {index}: {}", tables.name(from), menu_outcome(&r));
                answer_menu(held, tables, from, seq, r);
            }
            Msg::Pick { seq, index, info } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_pick(from, at, &items, usize::from(index), FormId(info));
                remember_talk(held, tables, from, seq, &r);
                info!("party mode: {} picks {} ({}): {}", tables.name(from), index, g.data.name(FormId(info)), outcome(&r));
                took(held, from, &r.items);
                tables.send(u32::from(from), game::PARTY, reply(seq, r));
            }
            Msg::Reply { .. } | Msg::MenuReply { .. } | Msg::Traits { .. } | Msg::Show { .. } => {}
            Msg::Listeners { seq, refresh: true, .. } => {
                let items: std::collections::BTreeMap<FormId, i32> = held.items[&from].1.iter().copied().collect();
                let r = g.party_refresh(from, at, &items);
                // Refreshing choices keeps the same talk and its original Leave number.
                if !matches!(r.then, Then::Refused(_)) {
                    held.handled.insert(from, seq);
                }
                info!("party mode: {} asks for its choices again: {}", tables.name(from), outcome(&r));
                tables.send(u32::from(from), game::PARTY, reply(seq, r));
            }
            // The items that came with it are used up: the same message again finds none.
            Msg::TerminalChoice { seq, reference, menu, item, password } => {
                // A late choice cannot consume the next request's items.
                if tables.terminal_peers.contains(&from) && held.terminal_stats.get(&from) == Some(&Some(seq))
                    && held.items.get(&from).is_some_and(|(s, _, whole)| *s == seq && *whole)
                {
                    held.terminal_stats.remove(&from);
                    let Some((_, items, _)) = held.items.remove(&from) else { continue };
                    let Some(traits) = g.party.traits.get(&from) else { continue };
                    // The reliable stream is ordered. A replay can include the items too.
                    if held.last_terminal.get(&from).is_some_and(|&last| !newer_press(seq, last)) {
                        continue;
                    }
                    held.last_terminal.insert(from, seq);
                    // [design] Keep the first four in order per guest during a load.
                    // Consume later sequences too, so a replay cannot run them after it.
                    if (g.loading || !g.coop_rewards.on) && held.terminals.iter().filter(|t| t.from == from).count() >= 4 {
                        continue;
                    }
                    let traits = traits.clone();
                    let pick = TerminalPick { reference: FormId(reference), menu: FormId(menu), item: usize::from(item), password };
                    held.terminals.push(TerminalAsk { from, traits, items: items.into_iter().collect(), pick });
                    host_terminals(g, tables, held);
                } else {
                    info!("co-op terminal: choice {seq} missing its snapshot or feature, or repeated: not run");
                }
            }
        }
        send_shows(g, tables, held);
        // Keep each request's changes immediately after its reply on the reliable
        // stream, even when several requests arrive in one frame.
        send_traits(g, tables);
    }
}

fn remember_talk(held: &mut Held, tables: &Tables, guest: u8, seq: u32, reply: &Reply) {
    if !matches!(reply.then, Then::Refused(_)) {
        held.handled.insert(guest, seq);
    }
    if tables.party_use_peers.contains(&guest) {
        match reply.then {
            Then::Choices { .. } => { held.shown.insert(guest, declined(seq)); }
            Then::Ended => { held.shown.remove(&guest); }
            Then::Refused(_) => {}
        }
    }
}

/// A Busy reoffer is a fresh answer to the button, even when the snapshot
/// was incomplete. Keep the previous number only if the request was refused.
fn answer_menu(held: &mut Held, tables: &mut Tables, guest: u8, seq: u32, reply: MenuReply) {
    if !matches!(reply.then, MenuThen::Refused(_)) {
        held.handled.insert(guest, seq);
    }
    if tables.party_use_peers.contains(&guest) {
        match reply.then {
            MenuThen::Shown { .. } => { held.shown_boxes.insert(guest, declined(seq)); }
            MenuThen::Done => { held.shown_boxes.remove(&guest); }
            MenuThen::Refused(_) => {}
        }
    }
    took(held, guest, &reply.items);
    let reply = for_guest(reply, tables.box_vars_peers.contains(&guest));
    tables.send(u32::from(guest), game::PARTY, Msg::MenuReply { seq, reply }.encode());
}

/// The host's scripts changed `items` of guest `from`: the list it told holds them too, so what
/// runs before its next one (a talk's end, [`fnv_game::Game::party_left`]) counts what it
/// carries now.
fn took(held: &mut Held, from: u8, items: &[(FormId, i32)]) {
    let Some((_, list, _)) = held.items.get_mut(&from) else { return };
    for &(item, n) in items {
        match list.iter_mut().find(|(i, _)| *i == item) {
            Some((_, have)) => *have = have.saturating_add(n),
            None => list.push((item, n)),
        }
    }
    list.retain(|(_, n)| *n > 0);
}

/// What the host opens on a guest's screen unasked ([`Msg::Show`]), after the reply it came
/// with.
fn send_shows(g: &mut fnv_game::Game, tables: &mut Tables, held: &mut Held) {
    for (guest, shown) in std::mem::take(&mut g.party.shows) {
        if !tables.names.contains_key(&guest) || !tables.party_use_peers.contains(&guest) {
            continue;
        }
        held.shows = (held.shows.wrapping_add(1) & (ASKED - 1)).max(1);
        let seq = SHOWN | held.shows;
        let (show, answer) = match shown {
            Shown::Talk { actor, through, reply } => {
                info!("party mode: a talk with {} opens for {}: {}", g.data.name(actor), tables.name(guest), outcome(&reply));
                held.shown.insert(guest, seq);
                took(held, guest, &reply.items);
                (Msg::Show { seq, actor: actor.0, through: through.map_or(0, |t| t.0) }, Msg::Reply { seq, reply })
            }
            Shown::Box(reply) => {
                if matches!(reply.then, MenuThen::Shown { .. }) {
                    held.shown_boxes.insert(guest, seq);
                } else {
                    held.shown_boxes.remove(&guest);
                }
                match reply.then {
                    MenuThen::Done => info!("party mode: {} has no box of the host's to answer: {}", tables.name(guest), menu_outcome(&reply)),
                    _ => info!("party mode: a box opens for {}: {}", tables.name(guest), menu_outcome(&reply)),
                }
                took(held, guest, &reply.items);
                let reply = for_guest(reply, tables.box_vars_peers.contains(&guest));
                (Msg::Show { seq, actor: 0, through: 0 }, Msg::MenuReply { seq, reply })
            }
        };
        tables.send(u32::from(guest), game::PARTY, show.encode());
        tables.send(u32::from(guest), game::PARTY, answer.encode());
    }
}

fn send_traits(g: &mut fnv_game::Game, tables: &mut Tables) {
    for (guest, c) in std::mem::take(&mut g.party.changed) {
        if !tables.names.contains_key(&guest) {
            continue;
        }
        info!("party mode: {}'s character: karma {:+}, {} perk changes, {} reputation changes by the host's script", tables.name(guest), c.karma, c.perks.len(), c.reps.len());
        for m in traits_msgs(&c) {
            tables.send(u32::from(guest), game::PARTY, m.encode());
        }
    }
}

/// Run the guests' terminal choices in the played world, which `g` holds
/// (`Game::coop_terminal_choose`).
fn host_terminals(g: &mut fnv_game::Game, tables: &Tables, held: &mut Held) {
    // The first frame after a host load may precede reward collection.
    // Do not run a paying choice until the new ledger has its award seed.
    if g.loading || !g.coop_rewards.on {
        return;
    }
    for TerminalAsk { from, items, traits, pick } in std::mem::take(&mut held.terminals) {
        let at = tables.actors.get(&from).copied().map(FormId);
        let Some(current) = g.party.traits.get_mut(&from) else { continue };
        let latest = std::mem::replace(current, traits);
        let ran = g.coop_terminal_choose(from, at, &items, pick);
        g.party.traits.insert(from, latest);
        info!("co-op terminal: {} chose item {} of {} at {}: {ran:?}", tables.name(from), pick.item, g.data.name(pick.menu), pick.reference);
    }
}

/// `reply` as it goes to a guest: without its box's numbers unless the guest negotiated
/// optional feature 8621 (`vars_ok`), so an older guest gets the bytes it reads (#8621).
fn for_guest(mut reply: MenuReply, vars_ok: bool) -> MenuReply {
    if let (false, MenuThen::Shown { vars, .. }) = (vars_ok, &mut reply.then) {
        vars.clear();
    }
    reply
}

/// What the log says of a menu reply.
fn menu_outcome(r: &MenuReply) -> String {
    let items = if r.items.is_empty() { String::new() } else { format!(", {} item changes", r.items.len()) };
    match &r.then {
        MenuThen::Shown { message, buttons, .. } => format!("box {message} ({buttons} buttons){items}"),
        MenuThen::Done => format!("done{items}"),
        MenuThen::Refused(why) => format!("refused ({why:?})"),
    }
}

/// What the log says of a reply.
fn outcome(r: &Reply) -> String {
    let lines = r.lines.len();
    let items = if r.items.is_empty() { String::new() } else { format!(", items changed {:?}", r.items.iter().map(|(i, n)| format!("{i}:{n:+}")).collect::<Vec<_>>()) };
    match &r.then {
        Then::Choices { choices, .. } => format!("{lines} lines, {} choices{items}", choices.len()),
        Then::Ended => format!("{lines} lines, over{items}"),
        Then::Refused(why) => format!("refused ({why:?})"),
    }
}

/// Open a complete announcement once the preceding final line has finished.
fn open_shown(g: &mut fnv_game::Game, tables: &mut Tables, held: &mut Held) {
    if g.party.guest.as_ref().is_some_and(|t| t.finishing()) {
        return;
    }
    let Some(ShownTalk { seq, actor, through, reply: Some(reply) }) = held.talk_shown.take_if(|t| t.reply.is_some()) else { return };
    if g.party.out.contains(&Request::Leave) {
        return; // The guest broke off the preceding line and is already telling the host.
    }
    // On this stream a use is answered before the talk it starts. A use
    // still outstanding here supersedes this announcement.
    let awaiting_menu = held.menu_pending.is_some() || g.party.menu.waiting.is_some();
    if held.pending.is_none() && !awaiting_menu && g.party_talk_shown(actor, through) {
        info!("party mode: the host opens a talk with {} for this player", g.data.name(actor));
        g.party_reply(reply);
    } else {
        tables.send(0, game::PARTY, Msg::Leave { seq }.encode());
    }
}

/// The guest's side of a frame; `g` holds the played world ([`with_world`]).
fn guest_talks(
    g: &mut fnv_game::Game,
    tables: &mut Tables,
    on: bool,
    held: &mut Held,
    corner: &mut Option<ResMut<crate::corner_messages::CornerMessages>>,
) {
    if !std::mem::take(&mut tables.party_stream_resets).is_empty() {
        g.party_stream_closed();
        held.decline_shows = false;
        (held.pending, held.refresh, held.menu_pending, held.box_shown) = (None, None, None, None);
        held.talk_shown = None;
    }
    // A save was loaded: the talk or the box this game had open is gone with the game it was,
    // and the host is told (#9950).
    if held.guest_seen && !g.party.guest_seen {
        (held.pending, held.refresh, held.menu_pending, held.box_shown) = (None, None, None, None);
        held.talk_shown = None;
        held.decline_shows = false;
        held.restored = true;
        held.loaded_after = held.seq;
        // Requests still waiting for space have not committed a trade.
        tables.actions_out.retain(|(_, id, _)| *id != game::PARTY);
        // Even a talk already closed here can have a follow-up in flight.
        info!("party mode: this game was loaded anew: the host is told that nothing of its is open here");
        tables.send(0, game::PARTY, Msg::Leave { seq: SHOWN }.encode());
    }
    held.guest_seen |= on;
    g.party.guest_seen = held.guest_seen;
    g.party.mechanisms = tables.mechanism_peers.contains(&0);
    if g.party.remote != on {
        info!("party mode: {} for this game", if on { "on" } else { "off" });
        g.party.remote = on;
        if !on {
            // The host has dropped its conversations as well as its boxes.
            g.party_stream_closed();
            (held.pending, held.refresh) = (None, None);
        }
    }
    // Only a host with Listen to Conversation answers a refresh ([`Msg::Listeners`]).
    g.party.asks_first = tables.listen;
    if !on {
        g.party_menu_clear();
        held.menu_pending = None;
        // Party can switch off between an announcement and its reply.
        for seq in [held.box_shown.take(), held.talk_shown.take().map(|t| t.seq)].into_iter().flatten() {
            tables.send(0, game::PARTY, Msg::Leave { seq }.encode());
        }
    }
    open_shown(g, tables, held);
    for (from, table, blob) in tables.take_actions(game::PARTY) {
        if from != 0 || u8::try_from(table).ok() != tables.me {
            continue;
        }
        let msg = Msg::decode(&blob);
        if held.restored {
            let seq = match &msg {
                Some(Msg::Reply { seq, .. } | Msg::MenuReply { seq, .. }) => Some(*seq),
                _ => None,
            };
            let issued = held.seq.wrapping_sub(held.loaded_after) & !SHOWN;
            if seq.is_some_and(|n| n & SHOWN == 0 && (1..=issued).contains(&(n.wrapping_sub(held.loaded_after) & !SHOWN))) {
                held.restored = false;
            } else {
                // Keep standalone grants. Never charge this save for a
                // previous inventory or give just the credit half of a trade.
                match &msg {
                    Some(Msg::Reply { reply, .. }) if reply.items.iter().any(|&(_, n)| n < 0) => continue,
                    Some(Msg::MenuReply { reply, .. }) if reply.items.iter().any(|&(_, n)| n < 0) => continue,
                    Some(Msg::Traits { .. }) => continue,
                    _ => {}
                }
            }
        }
        match msg {
            Some(Msg::Reply { seq, mut reply }) => {
                if seq & SHOWN == 0 {
                    held.decline_shows = false;
                }
                g.party_begin_traits();
                if held.pending == Some(seq) {
                    held.pending = None;
                    held.restored = false;
                    g.party_reply(reply);
                } else if let Some(talk) = held.talk_shown.as_mut().filter(|t| t.seq == seq) {
                    g.party_reply_late(&reply);
                    reply.items.clear();
                    talk.reply = Some(reply);
                    open_shown(g, tables, held);
                } else if held.refresh == Some(seq) {
                    held.refresh = None;
                    g.party_refresh_reply(reply);
                } else {
                    info!("party mode: the host's answer to request {seq} came after this game stopped waiting for it ({}): only its item changes are taken", outcome(&reply));
                    g.party_reply_late(&reply);
                    if matches!(reply.then, Then::Choices { .. }) {
                        decline_late(tables, seq);
                    }
                }
            }
            // The host's world could not set it off: seen here alone.
            Some(Msg::Blast { explosion, at }) => g.explode_alone(FormId(explosion), at),
            // The host sends each request's Shows after its reply. The first
            // new reply after a load puts all pre-load Shows behind us.
            Some(Msg::Show { .. }) if held.restored => {}
            Some(Msg::Show { seq, .. }) if !on || held.decline_shows => tables.send(0, game::PARTY, Msg::Leave { seq }.encode()),
            Some(Msg::Show { seq, actor: 0, .. }) => held.box_shown = Some(seq),
            Some(Msg::Show { seq, actor, through }) => {
                if on && held.pending.is_none() && held.talk_shown.as_ref().is_none_or(|t| t.reply.is_none()) {
                    held.talk_shown = Some(ShownTalk { seq, actor: FormId(actor), through: (through != 0).then_some(FormId(through)), reply: None });
                } else {
                    tables.send(0, game::PARTY, Msg::Leave { seq }.encode());
                }
            }
            // The host ran the line already: taken even when Party mode went off since.
            Some(Msg::Traits { karma, perks, reps, source }) => {
                let c = fnv_game::coop_party::TraitChange {
                    karma: f64::from(karma),
                    perks: perks.into_iter().map(|(p, r)| (FormId(p), r)).collect(),
                    reps: reps.into_iter().map(|(r, i, f)| (FormId(r), [f64::from(i), f64::from(f)])).collect(),
                    source,
                };
                info!("party mode: the host's script changed this game's character: karma {:+}, {} perks, {} reputations", c.karma, c.perks.len(), c.reps.len());
                g.party_apply_traits(&c);
            }
            Some(Msg::MenuReply { seq, reply }) if held.last_mechanism == Some(seq) => {
                held.last_mechanism = None;
                info!("co-op: mechanism request {seq}: {}", menu_outcome(&reply));
            }
            Some(Msg::MenuReply { seq, reply }) => {
                if seq & SHOWN == 0 {
                    held.decline_shows = held.menu_pending != Some(seq) && !matches!(reply.then, MenuThen::Refused(_));
                }
                g.party_begin_traits();
                if on && held.menu_pending == Some(seq) {
                    held.menu_pending = None;
                    held.restored = false;
                    if reply.items.iter().any(|&(_, n)| n < 0) && reply.items.iter().any(|&(_, n)| n > 0) {
                        info!("party mode: received an exchange for menu request {seq}");
                    }
                    g.party_menu_reply(reply);
                } else if on && held.box_shown == Some(seq) {
                    held.box_shown = None;
                    if !g.party_box_shown(reply) {
                        tables.send(0, game::PARTY, Msg::Leave { seq }.encode());
                    }
                } else {
                    info!("party mode: the host's menu answer to request {seq} came after this game stopped waiting for it ({}): only its item changes are taken", menu_outcome(&reply));
                    g.party_menu_reply_late(&reply);
                    if matches!(reply.then, MenuThen::Shown { .. }) {
                        decline_late(tables, seq);
                    }
                }
            }
            _ => {}
        }
    }
    g.party_tick();
    g.party_menu_tick();
    if let Some(notice) = g.party.notice.take() {
        if matches!(notice, Notice::NoAnswer) {
            held.pending = None;
            if g.party.menu.waiting.is_none() {
                held.menu_pending = None;
            }
        }
        let line = match notice {
            Notice::NoAnswer => tr("The host did not answer."),
            Notice::PickRefused(Refusal::Busy | Refusal::HostBusy) => tr("The host is busy. Try again in a moment."),
            Notice::PickRefused(Refusal::OutOfReach) => tr("Too far away to talk."),
            Notice::PickRefused(Refusal::Off) => tr("Party mode is off."),
            Notice::PickRefused(Refusal::NoPlace) => tr("The host cannot find you yet."),
            Notice::PickRefused(Refusal::NoTalk) => tr("The conversation is over."),
            Notice::PickRefused(Refusal::NothingToSay | Refusal::NotAvailable) => tr("Nothing to say."),
        };
        info!("party mode: the host did not run the request: {notice:?}");
        if let Some(c) = corner.as_mut() {
            c.push(line.to_string().into());
        }
    }
    if let Some(why) = g.party.refused.take() {
        let line = match why {
            Refusal::Busy => tr("Someone else is talking to them."),
            // The host is in a menu or loading, nobody is talking to the NPC (#8167).
            Refusal::HostBusy => tr("The host is busy. Try again in a moment."),
            Refusal::OutOfReach => tr("Too far away to talk."),
            Refusal::Off => tr("Party mode is off."),
            Refusal::NoPlace => tr("The host cannot find you yet."),
            Refusal::NothingToSay | Refusal::NotAvailable | Refusal::NoTalk => tr("Nothing to say."),
        };
        info!("party mode: the host did not open the conversation: {why:?}");
        if let Some(c) = corner.as_mut() {
            c.push(line.to_string().into());
        }
    }
    let same_stream = tables.terminal_stream.is_some() && held.terminal_stream == tables.terminal_stream;
    held.terminal_stream = tables.terminal_stream;
    g.party.terminals_shared = tables.terminal_stream.is_some();
    for req in std::mem::take(&mut g.party.out) {
        if matches!(req, Request::Mechanism { .. }) && !g.party.mechanisms {
            continue;
        }
        if !on && matches!(req, Request::Activate { .. } | Request::Button { .. } | Request::Terminal { .. }) {
            continue;
        }
        // No answer is waited for, and nothing of the guest's is asked.
        if let Request::Blast { explosion, at } = req {
            tables.send(0, game::PARTY, Msg::Blast { explosion: explosion.0, at }.encode());
            continue;
        }
        // A host without Listen to Conversation is asked nothing of it.
        if !tables.listen && matches!(req, Request::Refresh) {
            continue;
        }
        // An older host does not know the message: the choice stays this game's, as before.
        if !same_stream && matches!(req, Request::TerminalChoice { .. }) {
            continue;
        }
        held.seq = (held.seq.wrapping_add(1) & !SHOWN).max(1);
        let seq = held.seq;
        if let Request::TerminalChoice { pick, items, told } = req {
            let Ok(item) = u8::try_from(pick.item) else { continue };
            send_guest(tables, seq, &items, told, Vec::new());
            tables.send(0, game::PARTY, Msg::TerminalChoice { seq, reference: pick.reference.0, menu: pick.menu.0, item, password: pick.password }.encode());
            continue;
        }
        if !matches!(req, Request::Leave | Request::Mechanism { .. }) {
            let mut items: Vec<(FormId, i32)> = g.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map(|i| i.iter().filter(|(_, n)| *n > 0).collect()).unwrap_or_default();
            items.sort_by_key(|(i, _)| i.0);
            let told = g.party_my_traits();
            // A refresh carries the listeners itself.
            let lent = if matches!(req, Request::Refresh) { Vec::new() } else { g.party_my_listeners() };
            send_guest(tables, seq, &items, told, lent);
        }
        let m = match req {
            Request::Open { actor, topic } => Msg::Open { seq, actor: actor.0, topic: topic.map_or(0, |t| t.0) },
            Request::Pick { index, info } => Msg::Pick { seq, index: index.min(255) as u8, info: info.0 },
            Request::Leave => Msg::Leave { seq },
            Request::Activate { reference } => Msg::Activate { seq, reference: reference.0 },
            Request::Mechanism { reference } => Msg::Mechanism { seq, reference: reference.0 },
            Request::Button { index } => Msg::Button { seq, index: index.min(255) as u8 },
            Request::Terminal { reference, base, item } => Msg::Terminal { seq, reference: reference.0, base: base.0, item: item.min(255) as u8 },
            Request::Refresh => Msg::Listeners { seq, refresh: true, lent: g.party_my_listeners() },
            // Sent above.
            Request::Blast { .. } | Request::TerminalChoice { .. } => continue,
        };
        // The answer waited for; a Leave has none, and drops what was waited for.
        match req {
            Request::Open { .. } | Request::Pick { .. } => held.pending = Some(seq),
            Request::Refresh => held.refresh = Some(seq),
            Request::Leave => held.pending = None,
            Request::Activate { .. } | Request::Button { .. } | Request::Terminal { .. } => held.menu_pending = Some(seq),
            // Its answer carries no items or box. Never hold up another press.
            Request::Mechanism { .. } => held.last_mechanism = Some(seq),
            Request::Blast { .. } | Request::TerminalChoice { .. } => {}
        }
        tables.send(0, game::PARTY, m.encode());
    }
}

/// What the host puts in the player's place for request `seq`: the guest's character and items.
fn send_guest(tables: &mut Tables, seq: u32, items: &[(FormId, i32)], told: fnv_game::coop_party::Told, lent: Vec<(u16, f32)>) {
    let (perks, reps) = (told.perks.iter().map(|(p, r)| (p.0, *r)).collect(), told.reps.iter().map(|(r, [i, f])| (r.0, *i, *f)).collect());
    tables.send(0, game::PARTY, Msg::Stats { stats: told.stats, perks, reps }.encode());
    // Stats clear any previous listeners on the host.
    if tables.listen && !lent.is_empty() {
        tables.send(0, game::PARTY, Msg::Listeners { seq, refresh: false, lent }.encode());
    }
    for m in items_msgs(seq, items) {
        tables.send(0, game::PARTY, m.encode());
    }
}

#[cfg(test)]
#[path = "../../../crates/fnv-game/tests/common/mod.rs"]
mod plugin;

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(topic: u32, info: u32) -> Choice {
        Choice { topic: FormId(topic), info: FormId(info), chars: 12, prompt: false, goodbye: false, darkened: false, challenge: None, dumb: false }
    }

    #[test]
    fn mechanism_wire_tag_and_request_wrap() {
        let press = Msg::Mechanism { seq: 1, reference: 2 };
        assert_eq!(press.encode(), [12, 1, 0, 0, 0, 2, 0, 0, 0]);
        assert!(newer_press(1, 0x7fff_ffff));
        assert!(newer_press(0, u32::MAX));
        assert!(newer_press(0x8000_0000, 0x7fff_ffff));
        assert!(!newer_press(1, 1));
        assert!(!newer_press(0x7fff_ffff, 1));
    }

    #[test]
    fn every_message_encodes_and_decodes() {
        assert!(fnv_game::coop_party::trait_codes().len() + fnv_game::coop_party::body_codes().len() <= STATS_MAX);
        let challenge = Choice { challenge: Some(Challenge { form: FormId(0x4BB), difficulty: None, chance: None, needed: Some(40.0), have: Some(35.0), skill: Some(43) }), prompt: true, darkened: true, ..choice(3, 4) };
        let msgs = [
            Msg::Items { seq: 7, last: false, entries: vec![(0x0F, 250), (0x1234, 1)] },
            Msg::Items { seq: 7, last: true, entries: vec![] },
            Msg::Stats { stats: vec![(43, 61.0), (23, -250.0)], perks: vec![(0x1234, 2)], reps: vec![(0x55, 3.5, 120.0)] },
            Msg::Stats { stats: vec![], perks: vec![], reps: vec![] },
            Msg::Open { seq: 8, actor: 0x0010_4C16, topic: 0 },
            Msg::Open { seq: 8, actor: 0x0010_4C16, topic: 0x0300_1234 },
            Msg::Pick { seq: 9, index: 3, info: 0x0012_3456 },
            Msg::Leave { seq: 10 },
            Msg::Activate { seq: 11, reference: 0x000A_CDA3 },
            Msg::Mechanism { seq: 12, reference: 0x437 },
            Msg::Button { seq: 12, index: 2 },
            Msg::MenuReply { seq: 11, reply: MenuReply { then: MenuThen::Shown { message: FormId(0x000A_F687), buttons: 3, hidden: vec![1], vars: vec![] }, items: vec![] } },
            Msg::MenuReply { seq: 12, reply: MenuReply { then: MenuThen::Shown { message: FormId(0x0003_1000), buttons: 0, hidden: vec![], vars: vec![28.0, -0.5, 1e12] }, items: vec![] } },
            Msg::Terminal { seq: 13, reference: 0x0012_0001, base: 0x0012_0002, item: 4 },
            Msg::Blast { explosion: 0x0012_0003, at: [10.5, -20.0, 300.0] },
            Msg::Listeners { seq: 13, refresh: false, lent: vec![(43, 80.0), (9, 7.0)] },
            Msg::Listeners { seq: 14, refresh: true, lent: vec![] },
            Msg::TerminalChoice { seq: 13, reference: 0xB10, menu: 0x911, item: 4, password: true },
            Msg::MenuReply { seq: 12, reply: MenuReply { then: MenuThen::Done, items: vec![(FormId(0x0F), -5)] } },
            Msg::MenuReply { seq: 12, reply: MenuReply::refused(Refusal::OutOfReach) },
            Msg::Reply { seq: 8, reply: Reply { lines: vec![(FormId(1), FormId(2)), (FormId(3), FormId(4))], then: Then::Choices { choices: vec![choice(5, 6), challenge], topic_list: true }, items: vec![(FormId(0x0F), -30), (FormId(0x22), 1)] } },
            Msg::Reply { seq: 9, reply: Reply { lines: vec![], then: Then::Ended, items: vec![] } },
            Msg::Reply { seq: 9, reply: Reply::refused(Refusal::Busy) },
            Msg::Reply { seq: 9, reply: Reply::refused(Refusal::NoPlace) },
            Msg::Reply { seq: 9, reply: Reply::refused(Refusal::HostBusy) },
        ];
        for m in msgs {
            assert_eq!(Msg::decode(&m.encode()), Some(m.clone()), "{m:?}");
            assert_eq!(is_blast(&m.encode()), matches!(m, Msg::Blast { .. }));
        }
    }

    #[test]
    fn a_box_without_numbers_keeps_the_older_bytes_and_numbers_go_only_to_a_guest_with_8621() {
        // #8621 is an optional feature: a box without numbers is the first kind's bytes, which
        // a build without 8621 reads, and the host leaves the numbers out for such a guest.
        let shown = |vars: Vec<f64>| MenuReply { then: MenuThen::Shown { message: FormId(0x0003_1000), buttons: 2, hidden: vec![1], vars }, items: vec![] };
        let older = Msg::MenuReply { seq: 5, reply: shown(vec![]) }.encode();
        let mut expected = vec![T_MENU_REPLY];
        expected.extend_from_slice(&5u32.to_le_bytes());
        expected.push(MENU_SHOWN);
        expected.extend_from_slice(&0x0003_1000u32.to_le_bytes());
        expected.extend_from_slice(&[2, 1, 1, 0]);
        assert_eq!(older, expected, "a box without numbers is the revision-1 layout");
        assert_eq!(for_guest(shown(vec![28.0]), false), shown(vec![]));
        assert_eq!(for_guest(shown(vec![28.0]), true), shown(vec![28.0]));
        let with = Msg::MenuReply { seq: 5, reply: shown(vec![28.0]) }.encode();
        assert_eq!(with[5], MENU_SHOWN_VARS);
        // A number that is not finite goes as 0, so the guest's decoder keeps the reply.
        let odd = Msg::MenuReply { seq: 5, reply: shown(vec![f64::NAN, f64::INFINITY, 3.0]) }.encode();
        assert_eq!(Msg::decode(&odd), Some(Msg::MenuReply { seq: 5, reply: shown(vec![0.0, 0.0, 3.0]) }));
        // The numbered kind with no numbers is never sent, so it is refused.
        let mut empty = with.clone();
        empty[5 + 1 + 4 + 1 + 1 + 1] = 0;
        empty.drain(5 + 1 + 4 + 1 + 1 + 1 + 1..5 + 1 + 4 + 1 + 1 + 1 + 1 + 8);
        assert!(Msg::decode(&empty).is_none());
    }

    #[test]
    fn a_list_cut_to_the_messages_size_keeps_the_way_out() {
        let mut list: Vec<Choice> = (0..20).map(|i| choice(i, 100 + i)).collect();
        list.last_mut().unwrap().goodbye = true;
        let cut = cut_choices(&list);
        assert_eq!(cut.len(), CHOICES_MAX);
        assert!(cut.last().unwrap().goodbye && cut.last().unwrap().info == FormId(119));
        // The entries just before the way out (a guest's trade) are kept with it.
        assert!(cut.iter().any(|c| c.info == FormId(118)) && cut.iter().any(|c| c.info == FormId(116)));
        assert_eq!(cut[0].info, FormId(100));
        assert_eq!(cut_choices(&list[..5]).len(), 5);
    }

    #[test]
    fn a_message_that_does_not_parse_is_refused() {
        let ok = Msg::Pick { seq: 1, index: 2, info: 3 }.encode();
        assert!(Msg::decode(&ok[..ok.len() - 1]).is_none(), "short");
        assert!(Msg::decode(&[ok.clone(), vec![0]].concat()).is_none(), "trailing bytes");
        assert!(Msg::decode(&[99]).is_none(), "unknown tag");
        assert!(Msg::decode(&[]).is_none());
        // A refusal with a code this build does not know, a list of items too long.
        let mut bad = Msg::Reply { seq: 1, reply: Reply::refused(Refusal::Busy) }.encode();
        bad[6] = 200;
        assert!(Msg::decode(&bad).is_none());
        let mut long = Msg::Items { seq: 1, last: true, entries: vec![(1, 1)] }.encode();
        long[6] = 101;
        assert!(Msg::decode(&long).is_none());
    }

    /// #9950: what the host opens unasked is announced by a message of its own, tag 11, which
    /// no other build's party message uses.
    #[test]
    fn a_show_message_round_trips_and_a_malformed_one_is_dropped() {
        for m in [Msg::Show { seq: SHOWN | 1, actor: 0x320, through: 0 }, Msg::Show { seq: u32::MAX, actor: 0x320, through: 0x340 }, Msg::Show { seq: SHOWN, actor: 0, through: 0 }] {
            let bytes = m.encode();
            assert_eq!((bytes[0], bytes.len()), (11, 13));
            assert_eq!(Msg::decode(&bytes), Some(m));
            assert!(Msg::decode(&bytes[..12]).is_none(), "short");
            assert!(Msg::decode(&[bytes, vec![0]].concat()).is_none(), "trailing bytes");
        }
        assert!(Msg::decode(&Msg::Show { seq: 1, actor: 0x320, through: 0 }.encode()).is_none(), "a guest's own sequence");
        assert!(Msg::decode(&Msg::Show { seq: SHOWN, actor: 0, through: 0x340 }.encode()).is_none(), "a box through an activator");
    }

    #[test]
    fn the_stats_message_is_the_one_a_game_without_listening_reads() {
        // Byte for byte, so a build with Listen to Conversation (#5218) and one without it read
        // each other's: the tag, then a count and the entries of each list.
        let m = Msg::Stats { stats: vec![(43, 61.0)], perks: vec![(0x1234, 2)], reps: vec![(0x55, 3.5, 120.0)] };
        let wire = [&[4u8, 1, 43, 0][..], &61f32.to_le_bytes(), &[1, 0x34, 0x12, 0, 0, 2, 1, 0x55, 0, 0, 0], &3.5f32.to_le_bytes(), &120f32.to_le_bytes()].concat();
        assert_eq!(m.encode(), wire);
        assert_eq!(Msg::decode(&wire), Some(m));
    }

    #[test]
    fn a_listeners_message_is_bounded_and_read_only_as_it_is_written() {
        let m = Msg::Listeners { seq: 7, refresh: true, lent: vec![(43, 80.0)] };
        let wire = [&[13u8, 7, 0, 0, 0, 1, 1, 43, 0][..], &80f32.to_le_bytes()].concat();
        assert_eq!(m.encode(), wire);
        for end in 0..wire.len() {
            assert_eq!(Msg::decode(&wire[..end]), None, "cut at {end}");
        }
        assert_eq!(Msg::decode(&[wire.clone(), vec![0]].concat()), None, "a byte too many");
        let mut flag = wire.clone();
        flag[5] = 2;
        assert_eq!(Msg::decode(&flag), None, "a refresh is 0 or 1");
        let nan = [&wire[..9], &f32::NAN.to_le_bytes()].concat();
        assert_eq!(Msg::decode(&nan), None, "not a number");
        // The writer cuts at the cap, and one more on the wire is not read.
        let long = Msg::Listeners { seq: 7, refresh: false, lent: (0..60).map(|i| (i, 1.0)).collect() }.encode();
        assert!(matches!(Msg::decode(&long), Some(Msg::Listeners { lent, .. }) if lent.len() == STATS_MAX));
        let mut over = [long, vec![0; 6]].concat();
        over[6] = STATS_MAX as u8 + 1;
        assert_eq!(Msg::decode(&over), None, "one value too many");
    }

    #[test]
    fn a_traits_message_round_trips_and_its_counts_are_capped() {
        for source in [None, Some(Source::Stage { quest: FormId(0x900), stage: -1 }), Some(Source::Line { info: FormId(0x901), end: true })] {
            let m = Msg::Traits { karma: -25.0, perks: vec![(7, 1), (8, 0)], reps: vec![(9, 0.0, 12.5)], source };
            assert_eq!(Msg::decode(&m.encode()), Some(m));
        }
        let big = Msg::Traits { karma: 0.0, perks: (0..200).map(|i| (i, 1)).collect(), reps: (0..200).map(|i| (i, 1.0, 1.0)).collect(), source: None };
        assert!(big.encode().len() <= 1024, "{} bytes", big.encode().len());
        match Msg::decode(&big.encode()) {
            Some(Msg::Traits { perks, reps, .. }) => assert!(perks.len() == PERKS_MAX && reps.len() == REPS_MAX),
            other => panic!("{other:?}"),
        }
        // A count over the caps on the wire is a malformed message.
        let mut bad = Msg::Traits { karma: 0.0, perks: vec![], reps: vec![], source: None }.encode();
        bad[5] = PERKS_MAX as u8 + 1;
        assert!(Msg::decode(&bad).is_none());
    }

    #[test]
    fn a_large_change_goes_whole_in_several_messages_and_its_karma_once() {
        let c = fnv_game::coop_party::TraitChange {
            karma: 25.0,
            perks: (0..PERKS_MAX as u32 + 1).map(|i| (FormId(i), 1)).collect(),
            reps: (0..REPS_MAX as u32 * 2 + 1).map(|i| (FormId(i), [0.0, 1.0])).collect(),
            source: Some(Source::Stage { quest: FormId(0x900), stage: 10 }),
        };
        let (mut karma, mut perks, mut reps) = (0.0, 0, 0);
        let msgs = traits_msgs(&c);
        assert_eq!(msgs.len(), 3);
        for m in msgs {
            match Msg::decode(&m.encode()) {
                Some(Msg::Traits { karma: k, perks: p, reps: r, source }) => {
                    assert_eq!(source, c.source);
                    karma += k;
                    perks += p.len();
                    reps += r.len();
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((karma, perks, reps), (25.0, c.perks.len(), c.reps.len()));
        let only_karma = fnv_game::coop_party::TraitChange { karma: -5.0, ..Default::default() };
        assert_eq!(traits_msgs(&only_karma), vec![Msg::Traits { karma: -5.0, perks: vec![], reps: vec![], source: None }]);
    }

    #[test]
    fn the_biggest_reply_and_every_items_message_fit_an_action() {
        let big = Reply {
            lines: (0..40).map(|i| (FormId(i), FormId(i))).collect(),
            then: Then::Choices { choices: (0..40).map(|i| Choice { challenge: Some(Challenge { form: FormId(i), difficulty: None, chance: None, needed: Some(1.0), have: Some(2.0), skill: Some(3) }), ..choice(i, i) }).collect(), topic_list: false },
            items: (0..60).map(|i| (FormId(i), 1)).collect(),
        };
        let m = Msg::Reply { seq: 1, reply: big }.encode();
        assert!(m.len() <= 1024, "{} bytes", m.len());
        match Msg::decode(&m) {
            Some(Msg::Reply { reply, .. }) => {
                assert_eq!(reply.lines.len(), LINES_MAX);
                assert!(matches!(&reply.then, Then::Choices { choices, .. } if choices.len() == CHOICES_MAX));
                assert_eq!(reply.items.len(), CHANGES_MAX);
            }
            other => panic!("{other:?}"),
        }
        // A count over the caps on the wire is a malformed message.
        let empty = Msg::Reply { seq: 1, reply: Reply { lines: vec![], then: Then::Ended, items: vec![] } }.encode();
        assert!(Msg::decode(&empty).is_some());
        for (at, max) in [(8, LINES_MAX), (9, CHOICES_MAX), (10, CHANGES_MAX)] {
            let mut bad = empty.clone();
            bad[at] = max as u8 + 1;
            assert!(Msg::decode(&bad).is_none(), "byte {at}");
        }
        let items: Vec<(FormId, i32)> = (0..1000).map(|i| (FormId(i), 1)).collect();
        let msgs = items_msgs(5, &items);
        assert_eq!(msgs.len(), ITEMS_MAX / ITEMS_PER_MSG, "kinds past the cap are left out");
        assert!(msgs.iter().all(|m| m.encode().len() <= 1024));
        assert!(matches!(msgs.last(), Some(Msg::Items { last: true, .. })));
        assert!(matches!(&msgs[0], Msg::Items { last: false, .. }));
        assert_eq!(items_msgs(5, &[]), vec![Msg::Items { seq: 5, last: true, entries: vec![] }], "no items is one empty message");
    }

    #[test]
    fn party_mode_is_off_until_chosen_needs_no_quest_sync_and_a_guest_follows_the_host() {
        use crate::lobby_settings::LobbySettings;
        let mut l = LobbySettings::default();
        assert!(!party_on(Some(&l)) && !party_on(None), "off by default");
        assert!(l.set_own(KEY, "1"));
        assert!(party_on(Some(&l)), "no other condition holds it (not Quest sync)");
        l.set_host(Some(vec![(KEY.to_string(), "0".to_string())]));
        assert!(!party_on(Some(&l)), "a guest follows the host's word");
        l.set_host(Some(vec![(KEY.to_string(), "1".to_string())]));
        assert!(party_on(Some(&l)));
        l.set_host(None);
        assert!(party_on(Some(&l)), "the session ended: its own row");
    }

    #[test]
    fn incomplete_or_missing_item_snapshot_refuses_as_busy_not_not_available() {
        use fnv_esm::{LoadOrder, Plugin, Schema};
        use fnv_game::game::GameConfig;
        use fnv_game::GameData;
        use fnv_sim::{FormStore, RefTable, SimConfig, World};

        let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
        let sub = [&b"HEDR"[..], &(hedr.len() as u16).to_le_bytes(), &hedr].concat();
        let tes4 = [&b"TES4"[..], &(sub.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &[0; 4], &[0; 4], &15u16.to_le_bytes(), &[0; 2], &sub].concat();
        let plugins = vec![Plugin::parse(&tes4, "PartyHost.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
        let data = GameData::build(&lo, &schema, fnv_script::FunctionTable::load(&functions).unwrap(), &json, &refs);
        let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

        let mut tables = Tables { on: true, host: true, ..Default::default() };
        tables.names.insert(1, "Guest".into());
        let mut held = Held::default();

        // 1. Missing item snapshot for seq 1: host answers Busy (retryable), not NotAvailable.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Pick { seq: 1, index: 0, info: 42 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert!(g.party.on);
        assert_eq!(tables.actions_out.len(), 1);
        let (table, kind, blob) = tables.actions_out.remove(0);
        assert_eq!((table, kind), (1, game::PARTY));
        assert_eq!(Msg::decode(&blob), Some(Msg::Reply { seq: 1, reply: Reply::refused(Refusal::Busy) }));

        // 2. Incomplete item snapshot (last: false) for seq 2: still Busy.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 2, last: false, entries: vec![(0xF, 10)] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Pick { seq: 2, index: 0, info: 42 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(tables.actions_out.len(), 1);
        let (_, _, blob) = tables.actions_out.remove(0);
        assert_eq!(Msg::decode(&blob), Some(Msg::Reply { seq: 2, reply: Reply::refused(Refusal::Busy) }));

        // 3. Stale snapshot (seq 2 complete, request is seq 3): still Busy.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 2, last: true, entries: vec![] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Open { seq: 3, actor: 100, topic: 0 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(tables.actions_out.len(), 1);
        let (_, _, blob) = tables.actions_out.remove(0);
        assert_eq!(Msg::decode(&blob), Some(Msg::Reply { seq: 3, reply: Reply::refused(Refusal::Busy) }));

        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(!g.party.on);

        // 4. A terminal choice (Party mode off): kept to run once, with its items; the same
        // message again, or one without its items, does nothing. It has no answer.
        let choice = Msg::TerminalChoice { seq: 4, reference: 0xB00, menu: 0x910, item: 2, password: true }.encode();
        tables.actions_out.clear();
        let stats = |value| Msg::Stats { stats: vec![(fnv_game::actor_values::KARMA, value)], perks: vec![], reps: vec![] }.encode();
        tables.actions_in.push((1, 0, game::PARTY, stats(20.0)));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 4, last: true, entries: vec![] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, choice.clone()));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty(), "no agreement");
        tables.terminal_peers.push(1);
        g.party.terminal_child.insert(1, (FormId(0xB00), [FormId(0x910), FormId(0x911)].into()));
        tables.actions_in.push((1, 0, game::PARTY, stats(20.0)));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 4, last: true, entries: vec![(0xF, 10)] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, choice.clone()));
        tables.actions_in.push((1, 0, game::PARTY, choice.clone()));
        tables.actions_in.push((1, 0, game::PARTY, stats(30.0)));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert_eq!(held.terminals.len(), 1);
        assert!(g.party.terminal_child.is_empty(), "no pose left at this terminal");
        let ask = &held.terminals[0];
        assert_eq!(ask.pick, TerminalPick { reference: FormId(0xB00), menu: FormId(0x910), item: 2, password: true });
        assert_eq!(ask.items.get(&FormId(0xF)), Some(&10));
        assert_eq!(ask.traits.stats[&fnv_game::actor_values::KARMA], 20.0);
        host_terminals(&mut g, &tables, &mut held);
        assert_eq!(held.terminals.len(), 1, "the host has no reward ledger yet");
        g.coop_rewards.on = true;
        host_terminals(&mut g, &tables, &mut held);
        assert_eq!(g.party.traits[&1].stats[&fnv_game::actor_values::KARMA], 30.0);
        // Keep the next requests inspectable while waiting for the seed.
        g.coop_rewards.on = false;
        // A stale pick must leave a newer request's snapshot intact.
        let next = Msg::TerminalChoice { seq: 5, reference: 0xB00, menu: 0x910, item: 1, password: false }.encode();
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 5, last: true, entries: vec![] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, choice.clone()));
        tables.actions_in.push((1, 0, game::PARTY, next));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert_eq!(held.terminals.len(), 1);
        assert_eq!(held.terminals[0].pick.item, 1);
        held.terminals.clear();
        // No new character report. The previous guest values must not stand in again.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 6, last: true, entries: vec![] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, Msg::TerminalChoice { seq: 6, reference: 0xB00, menu: 0x910, item: 2, password: false }.encode()));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty());
        for reset in [false, true] {
            if reset {
                tables.party_resets.insert(1);
            }
            tables.actions_in.push((1, 0, game::PARTY, stats(20.0)));
            tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 4, last: true, entries: vec![] }.encode()));
            tables.actions_in.push((1, 0, game::PARTY, choice.clone()));
            host_talks(&mut g, &mut tables, true, &mut held);
            assert_eq!(!held.terminals.is_empty(), reset, "only a new run may reuse the sequence");
        }
        tables.party_resets.insert(1);
        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty());
        tables.actions_in.push((1, 0, game::PARTY, choice));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty(), "the same message a second time");
        assert!(tables.actions_out.is_empty());

        // During a load the queue survives frames. Each guest gets its own allowance.
        g.loading = true;
        tables.names.insert(2, String::new());
        tables.terminal_peers.push(2);
        for from in [1, 2] {
            for seq in 5..=10 {
                tables.actions_in.push((from, 0, game::PARTY, stats(20.0)));
                tables.actions_in.push((from, 0, game::PARTY, Msg::Items { seq, last: true, entries: vec![] }.encode()));
                let pick = Msg::TerminalChoice { seq, reference: 0xB00, menu: 0x910, item: seq as u8, password: false };
                tables.actions_in.push((from, 0, game::PARTY, pick.encode()));
                host_talks(&mut g, &mut tables, false, &mut held);
            }
            let kept: Vec<_> = held.terminals.iter().filter(|t| t.from == from).map(|t| t.pick.item).collect();
            assert_eq!(kept, [5, 6, 7, 8]);
            assert_eq!(held.last_terminal[&from], 10);
        }
        tables.terminal_peers.retain(|&id| id != 1);
        host_talks(&mut g, &mut tables, false, &mut held);
        assert_eq!(held.terminals.len(), 4);
        assert!(held.terminals.iter().all(|t| t.from == 2));
        g.loading = false;
        g.coop_rewards.on = true;
        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty());

        // 5. The guest sends its choice with its items to a host that takes it, else nothing.
        let mut guest_tables = Tables { on: true, me: Some(1), ..Default::default() };
        let mut guest_held = Held::default();
        let mut corner = None;
        let ask = Request::TerminalChoice {
            pick: TerminalPick { reference: FormId(0xB00), menu: FormId(0x910), item: 2, password: false },
            items: vec![(FormId(0xF), 10)],
            told: Default::default(),
        };
        g.party.out = vec![ask.clone()];
        guest_talks(&mut g, &mut guest_tables, false, &mut guest_held, &mut corner);
        assert!(guest_tables.actions_out.is_empty() && g.party.out.is_empty(), "an older host");
        guest_tables.terminal_stream = Some(7);
        guest_talks(&mut g, &mut guest_tables, false, &mut guest_held, &mut corner);
        guest_tables.listen = true;
        g.coop_listen_boost.insert(SPEECH, 80.0);
        g.party.out = vec![ask];
        guest_talks(&mut g, &mut guest_tables, false, &mut guest_held, &mut corner);
        let sent: Vec<Msg> = guest_tables.actions_out.iter().filter_map(|(_, _, blob)| Msg::decode(blob)).collect();
        assert!(matches!(sent[0], Msg::Stats { .. }));
        assert_eq!(sent[1], Msg::Items { seq: 1, last: true, entries: vec![(0xF, 10)] });
        assert_eq!(sent[2], Msg::TerminalChoice { seq: 1, reference: 0xB00, menu: 0x910, item: 2, password: false });
        assert_eq!(sent.len(), 3);
        assert_eq!(terminal_batch_len(&guest_tables.actions_out), Some(3));
        assert!(guest_held.pending.is_none() && guest_held.menu_pending.is_none(), "nothing to wait for");

        // Neither a short read nor the old XP tail is a valid choice.
        let blob = &guest_tables.actions_out[2].2;
        assert_eq!(blob[0], 14);
        assert_eq!(blob.len(), 15);
        for xp in [0_u32, 17, u32::MAX] {
            let mut old = blob.clone();
            old.extend_from_slice(&xp.to_le_bytes());
            assert!(Msg::decode(&old).is_none());
        }
        assert!(Msg::decode(&blob[..blob.len() - 1]).is_none());
        let mut host = Tables { on: true, host: true, terminal_peers: vec![1], ..default() };
        let mut held = Held::default();
        g.loading = true;
        for from in [1, 2, 1] {
            host.names.insert(from, String::new());
            host.actions_in.extend(guest_tables.actions_out.iter().map(|(table, kind, bytes)| (from, *table, *kind, bytes.clone())));
            host_talks(&mut g, &mut host, false, &mut held);
        }
        assert_eq!(held.terminals.len(), 1, "no repeated snapshot or unnegotiated sender");
        assert_eq!(held.terminals[0].from, 1);
        host.party_resets.insert(1);
        host_talks(&mut g, &mut host, false, &mut held);
        assert!(held.terminals.is_empty(), "a replacement cannot inherit the choice");
    }

    #[test]
    fn a_party_pick_sees_the_preceding_unlock_even_across_a_load() {
        use super::plugin::{group, le16, record, st, sub, tes4, top, u32s, unit, z};
        use fnv_game::cond::{Cmp, Condition, Operand, RunOn};

        let (cell, term, door, quest, panel, gate) = (0x210_u32, 0x811, 0x812, 0x813, 0x814, 0x815);
        let unlock = [le16(0x1C), le16(1), st(0x1073, &le16(0))].concat();
        let stage = st(0x1039, &[le16(2), vec![b'r'], le16(1), vec![b'n'], 10_i32.to_le_bytes().to_vec()].concat());
        let mut menu = vec![sub(b"EDID", z("OrderPanel")), sub(b"DNAM", vec![1, 0, 0, 0])];
        for (label, script, target) in [("Unlock", unlock, gate), ("Advance", stage, quest)] {
            menu.extend([sub(b"ITXT", z(label)), sub(b"RNAM", z("")), sub(b"ANAM", vec![0])]);
            menu.extend(unit(0, &script, &[], &[target]));
        }
        let placed = |id, base| record(b"REFR", 0, id, &[sub(b"NAME", u32s(&[base])), sub(b"DATA", vec![0; 24])]);
        let refs = [placed(panel, term), placed(gate, door)].concat();
        let cells = [record(b"CELL", 0, cell, &[sub(b"EDID", z("OrderCell"))]), group(cell.to_le_bytes(), 6, &group(cell.to_le_bytes(), 9, &refs))].concat();
        let bytes = [
            tes4(),
            top(b"NPC_", &record(b"NPC_", 0, 7, &[sub(b"EDID", z("Player"))])),
            top(b"DOOR", &record(b"DOOR", 0, door, &[sub(b"EDID", z("OrderGate"))])),
            top(b"TERM", &record(b"TERM", 0, term, &menu)),
            top(b"QUST", &record(b"QUST", 0, quest, &[sub(b"EDID", z("OrderQuest")), sub(b"DATA", vec![0; 8]), sub(b"INDX", le16(10)), sub(b"QSDT", vec![0])])),
            top(b"CELL", &group(0_i32.to_le_bytes(), 2, &group(0_i32.to_le_bytes(), 3, &cells))),
        ].concat();
        let plugins = [fnv_esm::Plugin::parse(&bytes, "Order.esm".into()).unwrap()];
        for (loading, seeded) in [(false, true), (true, true), (false, false)] {
            let mut script = ScriptState::over_plugins_with(&plugins, |data| {
                data.terminals.get_mut(&FormId(term)).unwrap().items[1].conditions.push(Condition {
                    cmp: Cmp::Eq, or: false, run_on: RunOn::Reference(Some(gate)), function: 5, params: vec![], rhs: Operand::Value(0.0),
                });
            });
            let g = &mut script.rt.as_mut().unwrap().game;
            g.new_game();
            g.story_plugins = vec![0];
            g.player_entered(Some(FormId(cell)));
            g.world.lock(FormId(gate), Some(50)).unwrap();
            g.terminals.access.insert(FormId(panel), fnv_game::terminal::Access::Hacked);
            assert!(!fnv_game::terminal::items(g, FormId(panel), FormId(term)).contains(&1));
            let (space, feet) = g.space_pos(FormId(panel)).unwrap();
            let mut tables = Tables { on: true, host: true, terminal_peers: vec![1], ..default() };
            tables.names.insert(1, String::new());
            tables.spots.insert(1, (space.0, feet));
            let mut held = Held::default();
            let request = |tables: &mut Tables, seq, msg| {
                for m in [Msg::Stats { stats: vec![], perks: vec![], reps: vec![] }, Msg::Items { seq, last: true, entries: vec![] }, msg] {
                    tables.actions_in.push((1, 0, game::PARTY, m.encode()));
                }
            };
            request(&mut tables, 1, Msg::TerminalChoice { seq: 1, reference: panel, menu: term, item: 0, password: false });
            if loading || !seeded {
                g.loading = loading;
                g.coop_rewards.on = seeded;
                host_talks(g, &mut tables, true, &mut held);
                assert_eq!(held.terminals.len(), 1);
            }
            g.loading = false;
            g.coop_rewards.on = true;
            request(&mut tables, 2, Msg::Terminal { seq: 2, reference: panel, base: term, item: 1 });
            host_talks(g, &mut tables, true, &mut held);
            assert!(held.terminals.is_empty());
            assert!(g.quests[&FormId(quest)].stages_done.contains(&10));
        }
    }

    #[test]
    fn a_terminal_cannot_reuse_a_party_request_or_an_abandoned_item_list() {
        let mut script = ScriptState::over_no_plugins();
        let g = &mut script.rt.as_mut().unwrap().game;
        let mut tables = Tables { on: true, host: true, terminal_peers: vec![1], ..default() };
        tables.names.insert(1, String::new());
        let mut held = Held::default();
        let stats = Msg::Stats { stats: vec![], perks: vec![], reps: vec![] };
        let items = Msg::Items { seq: 1, last: true, entries: vec![] };
        let pick = Msg::TerminalChoice { seq: 1, reference: 1, menu: 2, item: 0, password: false };
        tables.listen_peers.push(1);
        for refresh in [false, true] {
            let listeners = Msg::Listeners { seq: 1, refresh, lent: vec![(SPEECH, 80.0)] };
            let pair = if refresh { [items.clone(), listeners] } else { [listeners, items.clone()] };
            for msg in [stats.clone()].into_iter().chain(pair).chain([pick.clone()]) {
                tables.actions_in.push((1, 0, game::PARTY, msg.encode()));
            }
            host_talks(g, &mut tables, false, &mut held);
            assert!(held.terminals.is_empty(), "a conversation snapshot with refresh={refresh}");
        }
        for msg in [stats.clone(), items.clone(), Msg::Pick { seq: 1, index: 0, info: 42 }, pick.clone()] {
            tables.actions_in.push((1, 0, game::PARTY, msg.encode()));
        }
        host_talks(g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty());
        for msg in [stats.clone(), items.clone(), Msg::Items { seq: 2, last: true, entries: vec![] }, items.clone(), pick.clone()] {
            tables.actions_in.push((1, 0, game::PARTY, msg.encode()));
        }
        host_talks(g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty());
        tables.actions_in.push((1, 0, game::PARTY, stats.encode()));
        for chunk in 0..=ITEMS_MAX / ITEMS_PER_MSG {
            let last = chunk == ITEMS_MAX / ITEMS_PER_MSG;
            let entries = vec![(7, 1); if last { 1 } else { ITEMS_PER_MSG }];
            tables.actions_in.push((1, 0, game::PARTY, Msg::Items { seq: 1, last, entries }.encode()));
        }
        tables.actions_in.push((1, 0, game::PARTY, pick.encode()));
        host_talks(g, &mut tables, false, &mut held);
        assert!(held.terminals.is_empty(), "an oversized snapshot cannot be complete");
        for msg in [stats.clone(), Msg::Items { seq: 1, last: false, entries: vec![(7, 1)] }, stats, items, pick] {
            tables.actions_in.push((1, 0, game::PARTY, msg.encode()));
        }
        host_talks(g, &mut tables, false, &mut held);
        assert_eq!(held.terminals.len(), 1);
        assert!(held.terminals[0].items.is_empty());
    }

    #[test]
    fn a_replaced_stream_drops_the_queued_pick_and_all_its_chunks() {
        let mut script = ScriptState::over_no_plugins();
        let g = &mut script.rt.as_mut().unwrap().game;
        let mut tables = Tables { on: true, me: Some(1), terminal_stream: Some(7), ..default() };
        let mut held = Held::default();
        guest_talks(g, &mut tables, false, &mut held, &mut None);
        let ask = Request::TerminalChoice {
            pick: TerminalPick { reference: FormId(1), menu: FormId(2), item: 0, password: false },
            items: vec![(FormId(3), 1); ITEMS_PER_MSG + 1],
            told: default(),
        };
        g.party.out.push(ask.clone());
        tables.terminal_stream = Some(8);
        guest_talks(g, &mut tables, false, &mut held, &mut None);
        assert!(tables.actions_out.is_empty());
        g.party.out.push(ask);
        guest_talks(g, &mut tables, false, &mut held, &mut None);
        assert_eq!(terminal_batch_len(&tables.actions_out), Some(4));
    }

    #[test]
    fn a_bad_password_flag_cannot_claim_a_terminal_note() {
        let mut bytes = Msg::TerminalChoice { seq: 1, reference: 1, menu: 2, item: 0, password: false }.encode();
        *bytes.last_mut().unwrap() = 2;
        assert!(Msg::decode(&bytes).is_none());
    }

    #[test]
    fn party_menu_wire_tags_do_not_collide_and_host_guest_flow_handles_busy_off_and_late_replies() {
        use fnv_esm::{LoadOrder, Plugin, Schema};
        use fnv_game::game::GameConfig;
        use fnv_game::GameData;
        use fnv_sim::{FormStore, RefTable, SimConfig, World};

        // Tags T_GREET (5), T_ACTIVATE (6), T_BUTTON (7) remain distinct on the wire.
        assert_ne!(T_GREET, T_ACTIVATE);
        assert_ne!(T_ACTIVATE, T_BUTTON);
        assert_eq!(Msg::Open { seq: 1, actor: 10, topic: 20 }.encode()[0], T_GREET);
        assert_eq!(Msg::Activate { seq: 1, reference: 10 }.encode()[0], T_ACTIVATE);
        assert_eq!(Msg::Button { seq: 1, index: 2 }.encode()[0], T_BUTTON);
        assert_eq!(Msg::Listeners { seq: 1, refresh: true, lent: vec![] }.encode()[0], T_LISTENERS);
        let tags = [T_ITEMS, T_OPEN, T_PICK, T_LEAVE, T_STATS, T_GREET, T_ACTIVATE, T_BUTTON, T_TRAITS, T_TERMINAL, T_BLAST, T_SHOW, T_MECHANISM, T_LISTENERS, T_TERMINAL_CHOICE, T_REPLY, T_MENU_REPLY];
        assert_eq!(tags.iter().collect::<std::collections::BTreeSet<_>>().len(), tags.len());

        // Over-limit MenuReply bounds and unknown MenuThen tags are rejected.
        let shown = Msg::MenuReply { seq: 1, reply: MenuReply { then: MenuThen::Shown { message: FormId(10), buttons: 3, hidden: vec![1], vars: vec![] }, items: vec![] } }.encode();
        assert!(Msg::decode(&shown[..shown.len() - 1]).is_none());
        let mut bad_btns = shown.clone();
        bad_btns[10] = BUTTONS_MAX as u8 + 1;
        assert!(Msg::decode(&bad_btns).is_none());
        let mut bad_hidden = shown.clone();
        bad_hidden[11] = BUTTONS_MAX as u8 + 1;
        assert!(Msg::decode(&bad_hidden).is_none());
        let mut bad_then = Msg::MenuReply { seq: 1, reply: MenuReply { then: MenuThen::Done, items: vec![] } }.encode();
        bad_then[5] = 9;
        assert!(Msg::decode(&bad_then).is_none());

        let hedr = [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat();
        let sub = [&b"HEDR"[..], &(hedr.len() as u16).to_le_bytes(), &hedr].concat();
        let tes4 = [&b"TES4"[..], &(sub.len() as u32).to_le_bytes(), &1u32.to_le_bytes(), &[0; 4], &[0; 4], &15u16.to_le_bytes(), &[0; 2], &sub].concat();
        let plugins = vec![Plugin::parse(&tes4, "PartyMenuHost.esm".into()).unwrap()];
        let lo = LoadOrder::new(&plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = Schema::load_dir(root.join("fnv")).unwrap();
        let functions = root.join("script/functions.json");
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&functions).unwrap()).unwrap();
        let (forms, refs) = (FormStore::build(&lo, &schema), RefTable::build(&lo, &schema));
        let data = GameData::build(&lo, &schema, fnv_script::FunctionTable::load(&functions).unwrap(), &json, &refs);
        let mut g = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());

        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(1, "Guest".into());
        let mut held = Held::default();

        // Missing snapshot -> Busy; Party mode off -> Off.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Activate { seq: 1, reference: 0xB00 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 1, reply: MenuReply::refused(Refusal::Busy) }));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Button { seq: 2, index: 0 }.encode()));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 2, reply: MenuReply::refused(Refusal::Off) }));
        // A terminal's pick is refused with Party mode off too; a blast is not Party mode's, and one
        // this world cannot set off goes back to the guest that asked.
        tables.actions_in.push((1, 0, game::PARTY, Msg::Terminal { seq: 3, reference: 1, base: 2, item: 0 }.encode()));
        let blast = Msg::Blast { explosion: 0x123, at: [1.0, 2.0, 3.0] };
        tables.actions_in.push((1, 0, game::PARTY, blast.encode()));
        host_talks(&mut g, &mut tables, false, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 3, reply: MenuReply::refused(Refusal::Off) }));
        let (to, _, back) = tables.actions_out.remove(0);
        assert_eq!((to, Msg::decode(&back)), (1, Some(blast)));

        // Guest sends Request::Activate and ignores late MenuReply box (seq mismatch).
        let mut guest_tables = Tables { on: true, host: false, me: Some(1), ..Default::default() };
        let mut guest_held = Held::default();
        let mut corner = None;
        g.party.out.push(Request::Activate { reference: FormId(0xB00) });
        guest_talks(&mut g, &mut guest_tables, true, &mut guest_held, &mut corner);
        let seq = guest_held.menu_pending.expect("waiting for Activate reply");
        assert!(guest_tables.actions_out.iter().any(|(_, game_id, blob)| *game_id == game::PARTY && matches!(Msg::decode(blob), Some(Msg::Activate { seq: s, reference: 0xB00 }) if s == seq)));
        // Late/mismatched sequence does not clear menu_pending or open a box.
        let stale = MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 3, hidden: vec![], vars: vec![] }, items: vec![] };
        guest_tables.actions_in.push((0, 1, game::PARTY, Msg::MenuReply { seq: seq.wrapping_add(1), reply: stale }.encode()));
        guest_talks(&mut g, &mut guest_tables, true, &mut guest_held, &mut corner);
        assert_eq!(guest_held.menu_pending, Some(seq));
        assert!(g.message_box.is_none());

        // Host clears g.party.menu.boxes on party=false with zero incoming messages, and rejects
        // a subsequent stale Msg::Button with Refusal::NoTalk after re-enable and complete snapshot.
        g.party.menu.boxes.insert(
            1,
            fnv_game::coop_party_menu::HostBox {
                reference: FormId(0xB00),
                vars: vec![],
                state: fnv_game::game::MessageBox {
                    message: FormId(0x300),
                    buttons: 3,
                    pressed: None,
                    owner: Some("host-box".into()),
                    hidden: Vec::new(),
                },
            },
        );
        tables.actions_in.clear();
        tables.actions_out.clear();
        host_talks(&mut g, &mut tables, false, &mut held);
        assert!(g.party.menu.boxes.is_empty());
        assert!(tables.actions_out.is_empty());

        // No word yet of the guest's character: Busy, so nothing runs on the host's own.
        let snap = Msg::Items { seq: 11, last: true, entries: Vec::new() }.encode();
        tables.actions_in.push((1, 0, game::PARTY, snap.clone()));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Button { seq: 11, index: 0 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 11, reply: MenuReply::refused(Refusal::Busy) }));

        tables.actions_in.push((1, 0, game::PARTY, Msg::Stats { stats: vec![], perks: vec![], reps: vec![] }.encode()));
        tables.actions_in.push((1, 0, game::PARTY, snap));
        tables.actions_in.push((1, 0, game::PARTY, Msg::Button { seq: 11, index: 0 }.encode()));
        host_talks(&mut g, &mut tables, true, &mut held);
        assert_eq!(Msg::decode(&tables.actions_out.remove(0).2), Some(Msg::MenuReply { seq: 11, reply: MenuReply::refused(Refusal::NoTalk) }));

        // Guest clears HOST_BOX, waiting, and menu_pending on party off, suppresses queued stale
        // Request::Button, preserves unrelated MessageBox, and handles late MenuReply safely after re-enable.
        let mut g2 = fnv_extender::new_game(&data, World::new(&forms, &refs, SimConfig::default()), GameConfig::default());
        g2.coop_guest = true;
        g2.party.remote = true;
        g2.party.guest_seen = true;
        g2.cfg.modal_message_boxes = true;
        g2.show_box_buttons(FormId(0x302), 1);
        g2.party_menu_reply(MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 3, hidden: vec![], vars: vec![] }, items: vec![] });
        if let Some(b) = &mut g2.message_box {
            b.pressed = Some(1);
        }
        g2.party.out.push(Request::Button { index: 1 });
        guest_held.menu_pending = Some(seq);
        guest_tables.actions_out.clear();
        guest_talks(&mut g2, &mut guest_tables, false, &mut guest_held, &mut corner);
        assert!(!g2.party.remote);
        assert!(g2.party.menu.waiting.is_none());
        assert!(g2.party.menu.box_serial.is_none());
        assert!(guest_held.menu_pending.is_none());
        assert!(g2.message_box.is_none());
        assert_eq!(g2.boxes, vec![FormId(0x302)]);
        assert!(!guest_tables.actions_out.iter().any(|(_, id, _)| *id == game::PARTY));

        // Unrelated non-HOST_BOX message box is untouched across party off->on, and old seq reply stays late.
        g2.message_box = Some(fnv_game::game::MessageBox { message: FormId(0x302), buttons: 1, pressed: None, owner: Some("local".into()), hidden: Vec::new() });
        guest_tables.actions_in.push((
            0,
            1,
            game::PARTY,
            Msg::MenuReply { seq, reply: MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 3, hidden: vec![], vars: vec![] }, items: vec![] } }.encode(),
        ));
        guest_talks(&mut g2, &mut guest_tables, true, &mut guest_held, &mut corner);
        assert_eq!(g2.message_box.as_ref().and_then(|b| b.owner.as_deref()), Some("local"));
        assert_eq!(g2.boxes, vec![FormId(0x302)]);
    }

    // ---- the whole system, over a played world the game holds only in its turns ----------

    const TOKEN: FormId = FormId(0x700);
    const PAY: FormId = FormId(0x701);
    const CLERK: FormId = FormId(0x320);
    const SHOP: FormId = FormId(0x200);
    const DELIVER: FormId = FormId(0xA03);
    const VALVE: FormId = FormId(0x345);
    const BLAST: FormId = FormId(0x346);
    const STRIKE: u32 = 0xB03;

    /// A clerk in a shop with a greeting, a chat, a goodbye and a delivery: offered to a player
    /// holding a token (`GetItemCount >= 1` on the target), its result takes the token and
    /// gives five of the pay.
    fn clerk_plugin(device_action: &str) -> fnv_esm::Plugin {
        use fnv_esm::raw::{write_subrecords, Subrecord};
        let sub = |sig: &[u8; 4], data: Vec<u8>| Subrecord { sig: *sig, data, extended: false };
        let z = |text: &str| [text.as_bytes(), &[0]].concat();
        let id = |v: u32| v.to_le_bytes().to_vec();
        let record = |sig: &[u8; 4], form: u32, subs: &[Subrecord]| {
            let body = write_subrecords(subs);
            [&sig[..], &(body.len() as u32).to_le_bytes(), &[0; 4], &form.to_le_bytes(), &[0; 4], &15u16.to_le_bytes(), &[0; 2], &body].concat()
        };
        let group = |label: [u8; 4], kind: i32, body: &[u8]| [&b"GRUP"[..], &((24 + body.len()) as u32).to_le_bytes(), &label, &kind.to_le_bytes(), &[0; 8], body].concat();
        // `player.<op> <item slot> <count>`, the player reference 1 of the script.
        let call = |op: u16, slot: u16, count: i32| {
            let params = [&2u16.to_le_bytes()[..], b"r", &slot.to_le_bytes(), b"n", &count.to_le_bytes()].concat();
            [&0x1Cu16.to_le_bytes()[..], &1u16.to_le_bytes(), &op.to_le_bytes(), &(params.len() as u16).to_le_bytes(), &params].concat()
        };
        let unit = |kind: u16, code: &[u8], refs: &[u32]| {
            let head = [&[0u8; 4][..], &(refs.len() as u32).to_le_bytes(), &(code.len() as u32).to_le_bytes(), &[0; 4], &kind.to_le_bytes(), &1u16.to_le_bytes()].concat();
            let mut out = vec![sub(b"SCHR", head)];
            if !code.is_empty() {
                out.push(sub(b"SCDA", code.to_vec()));
            }
            out.extend(refs.iter().map(|r| sub(b"SCRO", id(*r))));
            out
        };
        let holds_token = [&[0x60u8, 0, 0, 0][..], &1f32.to_le_bytes(), &47u16.to_le_bytes(), &[0; 2], &TOKEN.0.to_le_bytes(), &[0; 4], &1u32.to_le_bytes(), &[0; 4]].concat();
        // A topic with its one line; `kind` its type, `flags` 2 for the top level.
        let topic = |form: u32, edid: &str, kind: u8, flags: u8, info: u32, goodbye: u8, cond: Option<Vec<u8>>, end: Vec<Subrecord>| {
            let trdt = [id(0), id(50), vec![0; 4], vec![1, 0, 0, 0], id(0), vec![0; 4]].concat();
            let mut line = vec![sub(b"DATA", vec![0, 0, goodbye, 0]), sub(b"QSTI", id(0x900)), sub(b"TRDT", trdt), sub(b"NAM1", z(edid)), sub(b"NAM2", z("")), sub(b"NAM3", z(""))];
            line.extend(cond.map(|c| sub(b"CTDA", c)));
            line.extend(unit(0, &[], &[]));
            line.push(sub(b"NEXT", vec![]));
            line.extend(end);
            line.push(sub(b"ANAM", id(0x920)));
            let subs = [sub(b"EDID", z(edid)), sub(b"FULL", z(edid)), sub(b"PNAM", 50f32.to_le_bytes().to_vec()), sub(b"DATA", vec![kind, flags])];
            [record(b"DIAL", form, &subs), group(form.to_le_bytes(), 7, &record(b"INFO", info, &line))].concat()
        };
        // A button that makes an exchange and immediately offers another box.
        let mut kiosk = vec![sub(b"EDID", z("KioskScript"))];
        kiosk.extend(unit(0, &0x1Du32.to_le_bytes(), &[]));
        kiosk.push(sub(b"SCTX", z("scn KioskScript\nstring_var sTemp\n\
            begin OnActivate\nShowMessage KioskBox\nend\n\
            begin MenuMode 1001\nif GetButtonPressed == 0\nplayer.RemoveItem ShopToken 1\nplayer.AddItem ShopPay 2\nShowMessage KioskBox\nendif\nend\n")));
        let stand = record(b"REFR", 0x351, &[sub(b"NAME", id(0x951)), sub(b"DATA", vec![0; 24])]);
        let room = [record(b"CELL", 0x201, &[sub(b"EDID", z("KioskRoom")), sub(b"DATA", vec![1])]), group(0x201u32.to_le_bytes(), 6, &group(0x201u32.to_le_bytes(), 9, &stand))].concat();
        let deliver = unit(0, &[call(0x1052, 2, 1), call(0x1002, 3, 5)].concat(), &[FormId::PLAYER_REF.0, TOKEN.0, PAY.0]);
        let misc = |form: u32, edid: &str| record(b"MISC", form, &[sub(b"EDID", z(edid)), sub(b"DATA", [1i32.to_le_bytes(), 0f32.to_le_bytes()].concat())]);
        let npc = |form: u32, edid: &str| record(b"NPC_", form, &[sub(b"EDID", z(edid))]);
        let quest = record(b"QUST", 0x900, &[sub(b"EDID", z("ShopQuest")), sub(b"DATA", vec![1, 50, 0, 0, 0, 0, 0, 0])]);
        let mut placed = record(b"ACHR", CLERK.0, &[sub(b"EDID", z("ShopClerkREF")), sub(b"NAME", id(0x920)), sub(b"DATA", vec![0; 24])]);
        placed.extend(record(b"REFR", VALVE.0, &[sub(b"NAME", id(0x925)), sub(b"DATA", vec![0; 24])]));
        // Compile from synthetic source. An unconditional play makes a replay observable.
        let mut valve = vec![sub(b"EDID", z("ShopValveScript"))];
        valve.extend(unit(0, &[0x1D, 0, 0, 0], &[]));
        let source = "scn ShopValveScript\nstring_var scratch\nshort turns\n\
                      begin OnActivate\nPlayGroup Right 1\nset turns to turns + 1\nend\n\
                      begin GameMode\nif turns > 3\nset turns to 0\nendif\nend\n";
        valve.push(sub(b"SCTX", source.as_bytes().to_vec()));
        // A quest weapon whose OnFire starts a scripted quest and names an explosion.
        let mut fire = vec![sub(b"EDID", z("ShopFireScript"))];
        fire.extend(unit(0, &[0x1D, 0, 0, 0], &[]));
        let source = "scn ShopFireScript\nstring_var scratch\nbegin OnFire\nStartQuest ShopShot\nPlaceAtMe ShopBlast 1\nend\n";
        fire.push(sub(b"SCTX", source.as_bytes().to_vec()));
        let shot = record(b"QUST", 0x927, &[sub(b"EDID", z("ShopShot")), sub(b"SCRI", id(0x928)), sub(b"DATA", vec![0; 8])]);
        // A synthetic trading device. Its activation also pays one item,
        // so a late activation is detectable even after the box is cleaned up.
        let device = record(b"REFR", DEVICE.0, &[sub(b"NAME", id(0x940)), sub(b"DATA", vec![0; 24])]);
        let mut device_script = vec![sub(b"EDID", z("ShopDeviceScript"))];
        device_script.extend(unit(0, &0x1Du32.to_le_bytes(), &[]));
        device_script.push(sub(b"SCTX", z(&format!("scn ShopDeviceScript\nstring_var sScratch\n\
            begin OnActivate\nplayer.AddItem ShopPay 1\n{device_action}\nend\n\
            begin MenuMode 1001\nif GetButtonPressed == 0\nplayer.RemoveItem ShopToken 1\nplayer.AddItem ShopPay 2\nendif\nend\n"))));
        // A synthetic quest weapon for the real host validator. Its OnFire starts
        // a scripted quest and the weapon script names the explosion (#10012).
        let stmt = |op: u16, body: &[u8]| [&op.to_le_bytes()[..], &(body.len() as u16).to_le_bytes(), body].concat();
        let start = stmt(0x1036, &[1, 0, b'r', 1, 0]);
        let block = [&fnv_game::game::event::ON_FIRE.to_le_bytes()[..], &((start.len() + 4) as u32).to_le_bytes()].concat();
        let strike = [stmt(0x1D, &[]), stmt(0x10, &block), start, stmt(0x11, &[])].concat();
        let launcher = record(b"WEAP", 0xB00, &[sub(b"EDID", z("TestLauncher")), sub(b"SCRI", id(0xB01))]);
        let launch = record(b"SCPT", 0xB01, &[vec![sub(b"EDID", z("TestFire"))], unit(0, &strike, &[0xB02, STRIKE])].concat());
        let procedure = record(b"QUST", 0xB02, &[sub(b"EDID", z("TestStrike")), sub(b"SCRI", id(0xB04)), sub(b"DATA", vec![0; 8])]);
        let body = unit(1, &stmt(0x1D, &[]), &[]);
        let script = record(b"SCPT", 0xB04, &[vec![sub(b"EDID", z("TestProcedure"))], body].concat());
        let shop = [record(b"CELL", SHOP.0, &[sub(b"EDID", z("Shop")), sub(b"DATA", vec![1])]), group(SHOP.0.to_le_bytes(), 6, &group(SHOP.0.to_le_bytes(), 9, &[placed, device].concat()))].concat();
        let end = || unit(0, &[], &[]);
        let bytes = [
            record(b"TES4", 0, &[sub(b"HEDR", [1.34f32.to_le_bytes(), 0i32.to_le_bytes(), 0x800u32.to_le_bytes()].concat())]),
            group(*b"SCPT", 0, &record(b"SCPT", 0x941, &device_script)),
            group(*b"TACT", 0, &record(b"TACT", 0x940, &[sub(b"EDID", z("ShopDevice")), sub(b"SCRI", id(0x941))])),
            group(*b"MESG", 0, &record(b"MESG", 0x942, &[sub(b"EDID", z("ShopBox")), sub(b"DESC", z("Exchange")), sub(b"ITXT", z("Accept")), sub(b"DNAM", id(1))])),
            group(*b"MISC", 0, &[misc(TOKEN.0, "ShopToken"), misc(PAY.0, "ShopPay")].concat()),
            group(*b"NPC_", 0, &[npc(FormId::PLAYER_BASE.0, "Player"), npc(0x920, "ShopClerk")].concat()),
            group(*b"QUST", 0, &[quest, shot, procedure].concat()),
            group(*b"SCPT", 0, &[
                record(b"SCPT", 0x926, &valve),
                record(b"SCPT", 0x928, &unit(0, &[], &[])),
                record(b"SCPT", 0x929, &fire),
                launch,
                script,
            ].concat()),
            group(*b"WEAP", 0, &[record(b"WEAP", 0x92A, &[sub(b"EDID", z("ShopGun")), sub(b"SCRI", id(0x929))]), launcher].concat()),
            group(*b"EXPL", 0, &[record(b"EXPL", BLAST.0, &[sub(b"EDID", z("ShopBlast"))]), record(b"EXPL", STRIKE, &[sub(b"EDID", z("TestBlast"))])].concat()),
            group(*b"ACTI", 0, &record(b"ACTI", 0x925, &[sub(b"SCRI", id(0x926))])),
            group(
                *b"DIAL",
                0,
                &[
                    topic(0x930, "GREETING", 0, 0, 0xA01, 0, None, end()),
                    topic(0x931, "GOODBYE", 1, 0, 0xA02, 1, None, end()),
                    topic(0x932, "ShopDeliver", 0, 2, DELIVER.0, 0, Some(holds_token), deliver),
                    topic(0x933, "ShopChat", 0, 2, 0xA04, 0, None, end()),
                ]
                .concat(),
            ),
            group(*b"SCPT", 0, &record(b"SCPT", 0x952, &kiosk)),
            group(*b"TACT", 0, &record(b"TACT", 0x951, &[sub(b"EDID", z("Kiosk")), sub(b"SCRI", id(0x952))])),
            group(*b"MESG", 0, &record(b"MESG", 0x953, &[sub(b"EDID", z("KioskBox")), sub(b"DESC", z("Trade")), sub(b"ITXT", z("Swap")), sub(b"DNAM", id(1))])),
            group(*b"CELL", 0, &group([0; 4], 2, &group([0; 4], 3, &[shop, room].concat()))),
        ]
        .concat();
        fnv_esm::Plugin::parse(&bytes, "Shop.esm".into()).unwrap()
    }

    /// One player's game with [`talks`], as the engine keeps it: the played world in
    /// [`SimState`], an empty stand-in in the game.
    fn player_app(host: bool) -> App {
        player_app_with(host, |_| {})
    }

    fn player_app_with(host: bool, tweak: impl FnOnce(&mut fnv_game::GameData)) -> App {
        let mut app = tweaked_before_update(host, "ShowMessage ShopBox", tweak);
        app.update();
        app
    }

    fn player_before_update(host: bool, device_action: &str) -> App {
        tweaked_before_update(host, device_action, |_| {})
    }

    fn tweaked_before_update(host: bool, device_action: &str, tweak: impl FnOnce(&mut fnv_game::GameData)) -> App {
        let mut script = ScriptState::over_plugins_with(&[clerk_plugin(device_action)], tweak);
        let rt = script.rt.as_mut().unwrap();
        let (forms, refs) = (rt.game.world.forms, rt.game.world.placed);
        let world = std::mem::replace(&mut rt.game.world, fnv_sim::World::new(forms, refs, Default::default()));
        let mut sim = SimState { forms, refs, world };
        with_world(rt, &mut sim, |rt| rt.game.new_game());
        rt.game.coop_guest = !host;
        sim.world.get(CLERK).unwrap().cell = Some(SHOP);
        let mut tables = Tables { on: true, host, me: Some(u8::from(!host)), ..Default::default() };
        if host {
            tables.names.insert(1, "Guest".into());
            tables.spots.insert(1, (SHOP.0, [100.0, 0.0, 0.0]));
        }
        let mut lobby = LobbySettings::default();
        assert!(lobby.set_own(KEY, "1"));
        let mut app = App::new();
        app.insert_resource(script).insert_resource(sim).insert_resource(tables).insert_resource(lobby).init_resource::<PartyHandoff>().add_systems(Update, talks);
        app
    }

    /// What the player does in `app`'s game, in the played world as the menus do it.
    fn play<R>(app: &mut App, f: impl FnOnce(&mut fnv_game::Game) -> R) -> R {
        app.world_mut().resource_scope(|world, mut script: Mut<ScriptState>| {
            let mut sim = world.resource_mut::<SimState>();
            with_world(script.rt.as_mut().unwrap(), &mut sim, |rt| f(&mut rt.game))
        })
    }

    /// `from`'s messages reach `to`, whose game takes them; they are returned decoded.
    fn deliver_messages(from: &mut App, sender: u8, to: &mut App) -> Vec<Msg> {
        let sent = std::mem::take(&mut from.world_mut().resource_mut::<Tables>().actions_out);
        let msgs = sent.iter().filter_map(|(_, _, blob)| Msg::decode(blob)).collect();
        to.world_mut().resource_mut::<Tables>().actions_in.extend(sent.into_iter().map(|(table, game, blob)| (sender, table, game, blob)));
        to.update();
        msgs
    }

    /// The guest talks to the clerk and the host answers; the guest's greeting is skipped over.
    /// Returns what the guest sent.
    fn open_talk(guest: &mut App, host: &mut App) -> Vec<Msg> {
        play(guest, |g| g.start_dialogue(CLERK, None)).unwrap();
        guest.update();
        let asked = deliver_messages(guest, 1, host);
        deliver_messages(host, 0, guest);
        play(guest, |g| {
            for _ in 0..8 {
                if g.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
                    g.skip_response();
                }
            }
            // Past the pause between two requests.
            g.party.clock += 1.0;
        });
        asked
    }

    fn offered(app: &mut App) -> Vec<FormId> {
        play(app, |g| g.dialogue.as_ref().expect("the conversation opened").choices.iter().map(|c| c.info).collect())
    }

    fn give(app: &mut App, item: FormId, count: i32) {
        app.world_mut().resource_mut::<SimState>().world.add_item(FormId::PLAYER_REF, item, count).unwrap();
    }

    fn carried(app: &mut App, item: FormId) -> i32 {
        app.world_mut().resource_mut::<SimState>().world.item_count(FormId::PLAYER_REF, item).unwrap()
    }

    const DEVICE: FormId = FormId(0x340);

    #[test]
    fn down_before_a_device_request_prevents_the_use_and_the_trade() {
        for agreed in [false, true] {
            let (mut host, mut guest) = (player_app(true), player_app(false));
            give(&mut guest, TOKEN, 1);
            play(&mut host, |g| {
                g.world.get(DEVICE).unwrap().cell = Some(SHOP);
                let extra = g.extra.entry(DEVICE).or_default();
                extra.talking_actor = Some(CLERK);
                extra.talking_actor_set = true;
            });
            if agreed {
                host.world_mut().resource_mut::<Tables>().party_use_peers.push(1);
            }
            let ask = |guest: &mut App, host: &mut App, req, down| {
                play(guest, |g| g.party.out.push(req));
                guest.update();
                host.world_mut().resource_mut::<Tables>().party_down = if down { vec![1] } else { vec![] };
                let sent = deliver_messages(guest, 1, host);
                assert!(matches!(sent[..], [Msg::Stats { .. }, Msg::Items { last: true, .. }, _]));
                deliver_messages(host, 0, guest)
            };
            let activate = || Request::Activate { reference: DEVICE };
            let answer = ask(&mut guest, &mut host, activate(), true);
            assert!(matches!(answer.as_slice(), [Msg::MenuReply { reply, .. }] if *reply == MenuReply::refused(Refusal::Busy)));
            assert!(play(&mut host, |g| !g.party_use_open() && g.party.echo.is_empty()));
            assert_eq!(carried(&mut guest, PAY), 0);

            let answer = ask(&mut guest, &mut host, activate(), false);
            assert!(matches!(answer.as_slice(), [Msg::MenuReply { reply, .. }] if matches!(reply.then, MenuThen::Shown { .. })));
            assert_eq!(carried(&mut guest, PAY), 1);
            play(&mut guest, |g| g.message_box.as_mut().unwrap().pressed = Some(0));
            guest.update();
            host.world_mut().resource_mut::<Tables>().party_down = vec![1];
            assert!(matches!(deliver_messages(&mut guest, 1, &mut host).last(), Some(Msg::Button { index: 0, .. })));
            deliver_messages(&mut host, 0, &mut guest);
            assert!(play(&mut host, |g| !g.party_use_open()));
            assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (1, 1));
            assert_eq!(carried(&mut host, PAY), 0);

            ask(&mut guest, &mut host, activate(), false);
            play(&mut guest, |g| g.message_box.as_mut().unwrap().pressed = Some(0));
            guest.update();
            deliver_messages(&mut guest, 1, &mut host);
            deliver_messages(&mut host, 0, &mut guest);
            assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (0, 4));

            // Only the device is in reach. Even an Open naming the remote actor
            // must be stopped before its greeting runs.
            play(&mut host, |g| { g.party.undrawn.insert(CLERK, (SHOP, [5000.0, 0.0, 0.0])); });
            let open = Request::Open { actor: CLERK, topic: Some(FormId(0x933)) };
            let answer = ask(&mut guest, &mut host, open, true);
            assert!(matches!(answer.as_slice(), [Msg::Reply { reply, .. }] if *reply == Reply::refused(Refusal::Busy)));
            assert!(play(&mut host, |g| !g.party_use_open() && g.party.echo.is_empty()));
        }
    }

    #[test]
    fn a_button_sent_before_down_cannot_trade_after_revival() {
        use nvf_coop::net::{flag, Place, PlayerState};

        for (agreed, same_batch) in [(false, false), (true, false), (false, true), (true, true)] {
            let (mut host, mut guest) = (player_app(true), player_app(false));
            if agreed {
                host.world_mut().resource_mut::<Tables>().party_use_peers.push(1);
                guest.world_mut().resource_mut::<Tables>().party_use_peers.push(0);
            }
            give(&mut guest, TOKEN, 1);
            play(&mut host, |g| g.world.get(DEVICE).unwrap().cell = Some(SHOP));
            play(&mut guest, |g| g.party.out.push(Request::Activate { reference: DEVICE }));
            guest.update();
            deliver_messages(&mut guest, 1, &mut host);
            deliver_messages(&mut host, 0, &mut guest);
            play(&mut guest, |g| g.message_box.as_mut().unwrap().pressed = Some(0));
            guest.update();

            if same_batch {
                // One drain: DOWN, the reliable button, then upright. The pump
                // publishes an empty party_down before the only host update.
                let up = PlayerState::at(Place::Interior(SHOP.0), [0.0; 3], 0.0);
                let mut t = host.world_mut().resource_mut::<Tables>();
                note_pose(&mut t, 1, &PlayerState { flags: flag::DOWN, ..up });
                let sent = std::mem::take(&mut guest.world_mut().resource_mut::<Tables>().actions_out);
                assert!(matches!(Msg::decode(&sent.last().unwrap().2), Some(Msg::Button { .. })));
                t.actions_in.extend(sent.into_iter().map(|(table, game, blob)| (1, table, game, blob)));
                note_pose(&mut t, 1, &up);
                assert!(t.party_down.is_empty());
                host.update();
                assert!(host.world().resource::<Tables>().party_downed.is_empty());
            } else {
                host.world_mut().resource_mut::<Tables>().party_down.push(1);
                host.update();
                let close = deliver_messages(&mut host, 0, &mut guest);
                assert_eq!(close.len(), if agreed { 2 } else { 0 });
                host.world_mut().resource_mut::<Tables>().party_down.clear();
                assert!(matches!(deliver_messages(&mut guest, 1, &mut host).last(), Some(Msg::Button { .. })));
            }
            let answer = deliver_messages(&mut host, 0, &mut guest);
            assert_eq!(answer.len(), if same_batch && agreed { 3 } else { 1 });
            assert!(matches!(answer.last(), Some(Msg::MenuReply { reply, .. }) if *reply == MenuReply::refused(Refusal::NoTalk)));
            assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (1, 1));
            assert!(play(&mut host, |g| !g.party_use_open()));
        }
    }

    /// A stopped clock would hold back every quest weapon blast of a guest after its first
    /// ([`BLAST_EVERY`]).
    #[test]
    fn the_party_clock_runs_in_the_hosts_game_as_in_a_guests() {
        for host in [true, false] {
            let mut app = player_app(host);
            app.init_resource::<Time<Real>>();
            app.update();
            let before = play(&mut app, |g| g.party.clock);
            app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f64(BLAST_EVERY));
            app.update();
            let after = play(&mut app, |g| g.party.clock);
            assert!((after - before - BLAST_EVERY).abs() < 1e-3, "host {host}: {before} then {after}");
        }
    }

    #[test]
    fn a_blast_waits_only_for_that_guests_last_success() {
        let mut app = player_app(true);
        app.init_resource::<Time<Real>>();
        play(&mut app, |g| g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(SHOP));
        let blast = Msg::Blast { explosion: STRIKE, at: [100.0, 0.0, 0.0] }.encode();
        let count = |app: &mut App| play(app, |g| g.combat_requests.iter().filter(|r| {
            matches!(r, fnv_game::combat::CombatRequest::Explode { explosion: FormId(STRIKE), .. })
        }).count());
        {
            let mut tables = app.world_mut().resource_mut::<Tables>();
            tables.names.insert(2, String::new());
            tables.spots.insert(2, (SHOP.0, [100.0, 0.0, 0.0]));
            for id in [1, 1, 2] {
                tables.actions_in.push((id, 0, game::PARTY, blast.clone()));
            }
        }
        app.update();
        assert_eq!(count(&mut app), 2, "one per guest, even with a duplicate");
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
        let advance = |app: &mut App| app.world_mut().resource_mut::<Time<Real>>().advance_by(std::time::Duration::from_secs_f64(BLAST_EVERY / 2.0));
        advance(&mut app);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, 0, game::PARTY, blast.clone()));
        app.update();
        assert_eq!(count(&mut app), 2);
        advance(&mut app);
        {
            let mut tables = app.world_mut().resource_mut::<Tables>();
            tables.spots.get_mut(&1).unwrap().0 = 0x201;
            tables.actions_in.push((1, 0, game::PARTY, blast.clone()));
        }
        app.update();
        assert_eq!(count(&mut app), 2);
        {
            let mut tables = app.world_mut().resource_mut::<Tables>();
            assert_eq!(tables.actions_out, vec![(1, game::PARTY, blast.clone())]);
            tables.spots.get_mut(&1).unwrap().0 = SHOP.0;
            tables.actions_in.push((1, 0, game::PARTY, blast));
        }
        app.update();
        assert_eq!(count(&mut app), 3, "eligible at the deadline, a refusal did not extend it");
    }

    #[test]
    fn a_loading_host_returns_the_strike_even_with_party_mode_off() {
        let mut host = player_app(true);
        let mut guest = player_app(false);
        for app in [&mut host, &mut guest] {
            app.world_mut().remove_resource::<LobbySettings>();
            play(app, |g| g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(SHOP));
        }
        play(&mut host, |g| g.loading = true);
        play(&mut guest, |g| g.party.out.push(Request::Blast { explosion: FormId(STRIKE), at: [100.0, 0.0, 0.0] }));
        guest.update();
        let asked = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(asked.as_slice(), [Msg::Blast { explosion: STRIKE, .. }]));
        assert!(host.world().resource::<Tables>().quest_blasts.is_empty());
        assert!(play(&mut host, |g| g.combat_requests.is_empty()));
        assert_eq!(deliver_messages(&mut host, 0, &mut guest), asked);
        assert_eq!(play(&mut guest, |g| std::mem::take(&mut g.combat_requests)), [fnv_game::combat::CombatRequest::ShowBlast { explosion: FormId(STRIKE), at: [100.0, 0.0, 0.0] }]);
        assert!(guest.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn a_reused_slot_starts_without_the_old_talk_or_trait_change() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        open_talk(&mut guest, &mut host);
        play(&mut host, |g| {
            assert!(g.party.talks.contains_key(&1));
            g.party.changed.push((1, fnv_game::coop_party::TraitChange { karma: 7.0, ..Default::default() }));
        });
        // Leave and rejoin between UI ticks. The replacement starts at sequence one.
        let mut tables = host.world_mut().resource_mut::<Tables>();
        tables.party_resets.insert(1);
        tables.actions_in.push((1, 0, game::PARTY, Msg::Pick { seq: 1, index: 0, info: 42 }.encode()));
        host.update();
        let sent = &host.world().resource::<Tables>().actions_out;
        assert_eq!(sent, &[(1, game::PARTY, Msg::Reply { seq: 1, reply: Reply::refused(Refusal::Busy) }.encode())]);
        play(&mut host, |g| assert!(!g.party.talks.contains_key(&1)));
    }

    #[test]
    fn a_negotiated_mechanism_needs_no_party_or_items_and_a_refused_press_can_be_retried() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        for app in [&mut host, &mut guest] {
            assert!(app.world_mut().resource_mut::<LobbySettings>().set_own(KEY, "0"));
            play(app, |g| {
                g.player_entered(Some(SHOP));
                g.anims.driven = true;
            });
        }
        // Even with a listener lending a skill, a press carries no character snapshot.
        set_listening(&mut host, true, &[0, 1]);
        set_listening(&mut guest, true, &[]);
        play(&mut guest, |g| g.coop_listen_boost = [(SPEECH, 80.0)].into_iter().collect());
        guest.world_mut().resource_mut::<Tables>().mechanism_peers.push(0);
        guest.update();
        let press = |guest: &mut App| {
            play(guest, |g| {
                g.activate(FormId::PLAYER_REF, VALVE, fnv_game::game::ActMode::Hand).unwrap();
                assert!(g.anims.requests.is_empty() && g.party.menu.waiting.is_none());
            });
            guest.update();
        };
        // No agreement at the receiver. Even a forged request gets no execution.
        press(&mut guest);
        assert!(matches!(&deliver_messages(&mut guest, 1, &mut host)[..], [Msg::Mechanism { .. }]));
        assert!(deliver_messages(&mut host, 0, &mut guest).is_empty());
        host.world_mut().resource_mut::<Tables>().mechanism_peers.push(1);
        press(&mut guest);
        deliver_messages(&mut guest, 1, &mut host);
        // Not drawn. Leave the refusal in flight and press again after the host draws it.
        assert_eq!(play(&mut host, |g| g.anims.requests.len()), 0);
        host.world_mut().resource_mut::<Tables>().mechanisms_drawn.insert(VALVE.0);
        press(&mut guest);
        let sent = deliver_messages(&mut guest, 1, &mut host);
        let [Msg::Mechanism { seq, .. }] = &sent[..] else { panic!("unexpected snapshot or request: {sent:?}") };
        host.world_mut().resource_mut::<Tables>().actions_in.push((1, 0, game::PARTY, sent[0].encode()));
        host.update();
        assert_eq!(play(&mut host, |g| g.anims.requests.len()), 1);
        let replies = deliver_messages(&mut host, 0, &mut guest);
        assert_eq!(replies, [
            Msg::MenuReply { seq: *seq - 1, reply: MenuReply::refused(Refusal::NotAvailable) },
            Msg::MenuReply { seq: *seq, reply: MenuReply { then: MenuThen::Done, items: vec![] } },
        ]);
        press(&mut guest);
        assert_eq!(guest.world().resource::<Tables>().actions_out.len(), 1);
        guest.world_mut().resource_mut::<Tables>().actions_out.clear();
        // A game that crashed and came back in its slot numbers its presses from 1 again:
        // the old numbers do not swallow them.
        let first = Msg::Mechanism { seq: 1, reference: VALVE.0 };
        for (anew, answers) in [(false, 0), (true, 1)] {
            let mut tables = host.world_mut().resource_mut::<Tables>();
            if anew {
                tables.started_over.push(1);
            }
            tables.actions_in.push((1, 0, game::PARTY, first.encode()));
            host.update();
            assert_eq!(deliver_messages(&mut host, 0, &mut guest).len(), answers);
            assert_eq!(play(&mut host, |g| g.anims.requests.len()), 1 + answers);
        }
    }

    #[test]
    fn disconnect_without_a_replacement_finishes_the_speakers_dialogue_package() {
        use fnv_game::package::{PackageDef, PackageType};

        let (talk, work) = (FormId(0x950), FormId(0x951));
        let mut host = player_app_with(true, |data| {
            data.package_defs.insert(talk, PackageDef { ty: PackageType::Dialogue, ..Default::default() });
            data.package_defs.insert(work, PackageDef { ty: PackageType::Sandbox, ..Default::default() });
            data.actors.get_mut(&FormId(0x920)).unwrap().packages = vec![talk, work];
        });
        play(&mut host, |g| {
            g.cfg.package_interval = Some(fnv_game::ai::PACKAGE_INTERVAL);
            assert_eq!(g.evaluate_package(CLERK), Some(talk));
        });
        let mut guest = player_app(false);
        open_talk(&mut guest, &mut host);
        play(&mut host, |g| {
            assert!(g.party.talks.contains_key(&1));
            assert_eq!(g.extra[&CLERK].current_package, Some(talk));
        });
        let mut tables = host.world_mut().resource_mut::<Tables>();
        tables.names.remove(&1);
        tables.spots.remove(&1);
        tables.started_over.push(1);
        host.update();
        play(&mut host, |g| {
            assert!(!g.party.talks.contains_key(&1));
            assert_eq!(g.extra[&CLERK].talked_package, Some(talk));
            assert_eq!(g.extra[&CLERK].current_package, Some(work));
        });
    }

    #[test]
    fn a_quest_weapon_cooldown_belongs_to_one_guest_in_one_session() {
        use fnv_game::combat::CombatRequest;

        let mut host = player_app(true);
        play(&mut host, |g| {
            g.world.get(FormId::PLAYER_REF).unwrap().cell = Some(SHOP);
            assert!(g.data.quest_tools().blasts.contains(&BLAST));
        });
        let fire = |host: &mut App| {
            let blast = Msg::Blast { explosion: BLAST.0, at: [100.0, 0.0, 0.0] };
            host.world_mut().resource_mut::<Tables>().actions_in.push((1, 0, game::PARTY, blast.encode()));
            host.update();
            assert!(host.world().resource::<Tables>().actions_out.is_empty());
            play(host, |g| g.combat_requests.iter().filter(|r| matches!(r, CombatRequest::Explode { explosion, .. } if *explosion == BLAST)).count())
        };
        // The host clock stays fixed throughout, inside the same cooldown.
        assert_eq!(fire(&mut host), 1);
        assert_eq!(fire(&mut host), 1);
        host.world_mut().resource_mut::<Tables>().started_over.push(1);
        assert_eq!(fire(&mut host), 2);
        assert_eq!(fire(&mut host), 2);

        host.world_mut().resource_mut::<Tables>().on = false;
        host.update();
        host.world_mut().resource_mut::<Tables>().on = true;
        assert_eq!(fire(&mut host), 3);
    }

    #[test]
    fn restarting_in_the_same_slot_retires_the_talk_and_its_inventory() {
        let (mut host, mut first) = (player_app(true), player_app(false));
        give(&mut first, TOKEN, 1);
        let old = open_talk(&mut first, &mut host);
        assert!(offered(&mut first).contains(&DELIVER));
        assert!(old.iter().any(|m| matches!(m, Msg::Open { seq: 1, .. })));

        // A waiting box is keyed by the same slot. A different guest keeps its box.
        play(&mut host, |g| {
            let state = fnv_game::game::MessageBox { message: FormId(0x300), buttons: 1, pressed: None, owner: None, hidden: vec![] };
            let waiting = fnv_game::coop_party_menu::HostBox { reference: VALVE, state, vars: vec![] };
            g.party.menu.boxes.insert(1, waiting.clone());
            g.party.menu.boxes.insert(2, waiting);
        });
        {
            let mut tables = host.world_mut().resource_mut::<Tables>();
            tables.names.insert(2, "Other".into());
            tables.started_over.push(1);
        }
        host.update();
        play(&mut host, |g| {
            assert!(!g.party.talks.contains_key(&1));
            assert!(!g.party.traits.contains_key(&1));
            assert!(!g.party.echo.contains_key(&1));
            assert!(!g.party.menu.boxes.contains_key(&1));
            assert!(g.party.menu.boxes.contains_key(&2));
        });

        let mut fresh = player_app(false);
        let new = open_talk(&mut fresh, &mut host);
        assert!(new.iter().any(|m| matches!(m, Msg::Items { seq: 1, last: true, entries } if entries.is_empty())));
        assert!(!offered(&mut fresh).contains(&DELIVER));
    }

    #[test]
    fn a_guests_own_items_reach_the_host_and_show_the_choice_they_open() {
        for tokens in [0, 2] {
            let (mut host, mut guest) = (player_app(true), player_app(false));
            // The host's own token never counts for the guest.
            give(&mut host, TOKEN, 1);
            if tokens > 0 {
                give(&mut guest, TOKEN, tokens);
            }
            let asked = open_talk(&mut guest, &mut host);
            let told: Vec<(u32, i32)> = (tokens > 0).then_some((TOKEN.0, tokens)).into_iter().collect();
            assert!(asked.iter().any(|m| matches!(m, Msg::Items { last: true, entries, .. } if *entries == told)), "{asked:?}");
            let list = offered(&mut guest);
            assert!(!list.is_empty(), "the clerk always has something to say");
            assert_eq!(list.contains(&DELIVER), tokens > 0, "{tokens} tokens: {list:?}");
        }
    }

    const SPEECH: u16 = fnv_game::actor_values::SPEECH;

    /// The guest's game says players listen to it and lend Speech 80; whether it asks the host
    /// for its choices again now.
    fn listened_to(guest: &mut App) -> bool {
        play(guest, |g| {
            g.coop_listen_boost = [(SPEECH, 80.0)].into_iter().collect();
            g.refresh_listen_choices()
        })
    }

    /// What the host holds of the listeners' values for guest 1.
    fn lent_at_host(host: &mut App) -> Vec<(u16, f64)> {
        play(host, |g| g.party.traits.get(&1).map(|t| t.listen_boost.iter().map(|(&c, &v)| (c, v)).collect()).unwrap_or_default())
    }

    fn set_listening(app: &mut App, link: bool, peers: &[u8]) {
        let mut tables = app.world_mut().resource_mut::<Tables>();
        (tables.listen, tables.listen_peers) = (link, peers.to_vec());
    }

    #[test]
    fn a_guests_listeners_reach_a_host_that_has_listening_too() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        set_listening(&mut host, true, &[0, 1]);
        set_listening(&mut guest, true, &[]);
        let asked = open_talk(&mut guest, &mut host);
        assert!(!asked.iter().any(|m| matches!(m, Msg::Listeners { .. })), "nobody listens: {asked:?}");
        assert!(play(&mut guest, |g| g.party.asks_first), "and this host is asked before a trade");
        assert!(listened_to(&mut guest), "the choices are on screen");
        guest.update();
        let asked = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(asked.last(), Some(Msg::Listeners { refresh: true, lent, .. }) if *lent == [(SPEECH, 80.0)]), "{asked:?}");
        assert_eq!(asked.iter().filter(|m| matches!(m, Msg::Listeners { .. })).count(), 1);
        assert_eq!(lent_at_host(&mut host), [(SPEECH, 80.0)]);
        let answer = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(&answer[..], [Msg::Reply { reply: Reply { lines, then: Then::Choices { .. }, .. }, .. }] if lines.is_empty()), "{answer:?}");
        // The next pick tells them again, after the stats that clear them.
        play(&mut guest, |g| {
            g.party.clock += 1.0;
            g.choose(0)
        })
        .unwrap();
        guest.update();
        let asked = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(&asked[..], [Msg::Stats { .. }, Msg::Listeners { refresh: false, .. }, Msg::Items { .. }, Msg::Pick { .. }]), "{asked:?}");
        assert_eq!(lent_at_host(&mut host), [(SPEECH, 80.0)]);
    }

    #[test]
    fn a_host_whose_rule_is_off_takes_no_listeners_values() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        set_listening(&mut host, true, &[0, 1]);
        set_listening(&mut guest, true, &[]);
        assert!(host.world_mut().resource_mut::<LobbySettings>().set_own(crate::coop_listen::SKILLS_ROW, "0"));
        open_talk(&mut guest, &mut host);
        // This guest's game sends them all the same.
        assert!(listened_to(&mut guest));
        guest.update();
        let asked = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(asked.last(), Some(Msg::Listeners { refresh: true, lent, .. }) if !lent.is_empty()), "{asked:?}");
        assert!(lent_at_host(&mut host).is_empty());
        let answer = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(&answer[..], [Msg::Reply { reply: Reply { then: Then::Choices { .. }, .. }, .. }]), "answered as ever: {answer:?}");
    }

    #[test]
    fn a_host_without_listening_is_sent_none_of_it_and_the_talk_goes_on() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        set_listening(&mut guest, false, &[]);
        open_talk(&mut guest, &mut host);
        listened_to(&mut guest);
        guest.update();
        assert!(guest.world().resource::<Tables>().actions_out.is_empty(), "no refresh goes out");
        assert!(!play(&mut guest, |g| g.party.asks_first), "a trade is said at once");
        play(&mut guest, |g| g.choose(0)).unwrap();
        guest.update();
        let asked = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(&asked[..], [Msg::Stats { .. }, Msg::Items { .. }, Msg::Pick { .. }]), "as before the feature: {asked:?}");
        let answer = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(&answer[..], [Msg::Reply { reply, .. }] if !matches!(reply.then, Then::Refused(_))), "{answer:?}");
    }

    #[test]
    fn a_guest_without_listening_talks_as_before_and_its_listeners_are_not_taken() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        // The host has it; guest 1 did not agree to it.
        set_listening(&mut host, true, &[0]);
        open_talk(&mut guest, &mut host);
        assert!(!offered(&mut guest).is_empty());
        for refresh in [false, true] {
            let blob = Msg::Listeners { seq: 1, refresh, lent: vec![(SPEECH, 80.0)] }.encode();
            host.world_mut().resource_mut::<Tables>().actions_in.push((1, 0, game::PARTY, blob));
            host.update();
            assert!(lent_at_host(&mut host).is_empty());
            assert!(host.world().resource::<Tables>().actions_out.is_empty(), "and nothing is answered");
        }
    }

    #[test]
    fn what_the_hosts_script_takes_and_gives_changes_the_guests_own_inventory() {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        give(&mut host, TOKEN, 1);
        give(&mut guest, TOKEN, 2);
        open_talk(&mut guest, &mut host);
        let at = offered(&mut guest).iter().position(|i| *i == DELIVER).expect("the delivery is offered");
        play(&mut guest, |g| g.choose(at)).unwrap();
        guest.update();
        deliver_messages(&mut guest, 1, &mut host);
        deliver_messages(&mut host, 0, &mut guest);
        assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (1, 5), "one token taken, the pay given");
        assert_eq!((carried(&mut host, TOKEN), carried(&mut host, PAY)), (1, 0), "the host's own items stay");
    }

    /// The host's game opened a talk with the clerk for the guest unasked, as a guest's use of an
    /// object does (`fnv_game::coop_party_use`); the host's app sends it with its next answer.
    fn show_talk(host: &mut App) {
        play(host, |g| {
            let reply = g.party_open(1, None, &Default::default(), CLERK);
            assert!(matches!(reply.then, Then::Choices { .. }), "{reply:?}");
            g.party.shows.push((1, Shown::Talk { actor: CLERK, through: None, reply }));
        });
        host.world_mut().resource_mut::<Tables>().actions_in.push((1, 0, game::PARTY, Msg::Stats { stats: vec![], perks: vec![], reps: vec![] }.encode()));
        host.update();
    }

    fn talk_open(host: &mut App) -> bool {
        play(host, |g| g.party.talks.contains_key(&1))
    }

    /// Both games agreed to feature 9950.
    fn agreed() -> (App, App) {
        let (mut host, mut guest) = (player_app(true), player_app(false));
        guest.world_mut().resource_mut::<Tables>().party_use_peers = vec![0];
        host.world_mut().resource_mut::<Tables>().party_use_peers = vec![1];
        host.update();
        (host, guest)
    }

    #[test]
    fn a_talk_opened_unasked_goes_on_over_the_messages_of_any_talk() {
        let (mut host, mut guest) = agreed();
        show_talk(&mut host);
        let sent = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(sent[..], [Msg::Show { seq: a, actor: 0x320, through: 0 }, Msg::Reply { seq: b, .. }] if a == b && a & SHOWN != 0), "{sent:?}");
        assert!(play(&mut host, |g| g.dialogue.is_none()), "not on the host's screen");
        play(&mut guest, |g| {
            for _ in 0..8 {
                if g.dialogue.as_ref().is_some_and(|c| c.line.is_some()) {
                    g.skip_response();
                }
            }
            g.party.clock += 1.0;
        });
        let at = offered(&mut guest).iter().position(|i| *i == FormId(0xA04)).expect("the chat is offered");
        play(&mut guest, |g| g.choose(at)).unwrap();
        guest.update();
        deliver_messages(&mut guest, 1, &mut host);
        let sent = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(&sent[..], [Msg::Reply { seq, reply }] if seq & SHOWN == 0 && matches!(reply.then, Then::Choices { .. })), "{sent:?}");
    }

    #[test]
    fn a_guest_without_the_feature_is_sent_nothing_unasked() {
        let mut host = player_app(true);
        show_talk(&mut host);
        assert!(host.world().resource::<Tables>().actions_out.is_empty());
        assert!(play(&mut host, |g| g.party.shows.is_empty() && g.dialogue.is_none()));
        // Before 9950 a plain Leave could use all 32 bits of the sequence.
        host.world_mut().resource_mut::<Tables>().actions_in.push((1, 0, game::PARTY, Msg::Leave { seq: SHOWN | 1 }.encode()));
        host.update();
        assert!(!talk_open(&mut host));
    }

    #[test]
    fn a_busy_guest_turns_the_talk_down_and_the_host_lets_it_go() {
        let (mut host, mut guest) = agreed();
        play(&mut guest, |g| g.menu = Some(fnv_game::game::menus::MESSAGE));
        show_talk(&mut host);
        assert!(talk_open(&mut host));
        deliver_messages(&mut host, 0, &mut guest);
        assert!(play(&mut guest, |g| g.dialogue.is_none() && g.party.opening.is_none()));
        let sent = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(sent[..], [Msg::Leave { seq }] if seq & SHOWN != 0), "{sent:?}");
        assert!(!talk_open(&mut host));
        // Turned down after the guest asked for a talk of its own: that one stays.
        show_talk(&mut host);
        deliver_messages(&mut host, 0, &mut guest);
        play(&mut guest, |g| g.menu = None);
        let late = std::mem::take(&mut guest.world_mut().resource_mut::<Tables>().actions_out);
        open_talk(&mut guest, &mut host);
        host.world_mut().resource_mut::<Tables>().actions_in.extend(late.into_iter().map(|(table, game, blob)| (1, table, game, blob)));
        host.update();
        assert!(talk_open(&mut host), "the talk the guest asked for since");
    }

    #[test]
    fn a_refused_open_keeps_the_sequence_of_the_talk_being_declined() {
        let (mut host, mut guest) = agreed();
        show_talk(&mut host);
        play(&mut guest, |g| g.start_dialogue(CLERK, None)).unwrap();
        guest.update();
        play(&mut host, |g| g.loading = true);
        deliver_messages(&mut host, 0, &mut guest);
        let sent = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(sent.last(), Some(Msg::Leave { seq }) if *seq & SHOWN != 0));
        assert!(!talk_open(&mut host));
        assert!(matches!(&deliver_messages(&mut host, 0, &mut guest)[..],
            [Msg::Reply { reply: Reply { then: Then::Refused(Refusal::HostBusy), .. }, .. }]));
    }

    #[test]
    fn a_follow_up_talk_waits_for_the_guests_last_line_and_pays_once() {
        let (mut host, mut guest) = agreed();
        let seq = SHOWN | 20;
        let last = Reply { lines: vec![(FormId(0x931), FormId(0xA02))], then: Then::Ended, items: vec![] };
        let mut tables = host.world_mut().resource_mut::<Tables>();
        tables.send(1, game::PARTY, Msg::Show { seq, actor: CLERK.0, through: 0 }.encode());
        tables.send(1, game::PARTY, Msg::Reply { seq, reply: last }.encode());
        play(&mut host, |g| {
            let mut reply = g.party_open(1, None, &Default::default(), CLERK);
            reply.items.push((PAY, 2));
            g.party.shows.push((1, Shown::Talk { actor: CLERK, through: None, reply }));
        });
        host.update();
        deliver_messages(&mut host, 0, &mut guest);
        assert_eq!(carried(&mut guest, PAY), 2);
        play(&mut guest, |g| {
            assert!(g.party.guest.as_ref().unwrap().finishing());
            g.skip_response();
            assert!(g.dialogue.is_none());
        });
        guest.update();
        play(&mut guest, |g| g.skip_response());
        assert!(!offered(&mut guest).is_empty());
        assert_eq!(carried(&mut guest, PAY), 2);
        assert!(guest.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn a_repeated_leave_does_not_close_a_follow_up_even_at_wrap() {
        let (mut host, _) = agreed();
        let leave = |host: &mut App, seq| {
            host.world_mut().resource_mut::<Tables>().actions_in.push((1, 0, game::PARTY, Msg::Leave { seq }.encode()));
            host.update();
        };
        show_talk(&mut host);
        leave(&mut host, SHOWN - 1);
        assert!(!talk_open(&mut host));
        show_talk(&mut host);
        leave(&mut host, SHOWN - 1);
        assert!(talk_open(&mut host));
        leave(&mut host, 1);
        assert!(!talk_open(&mut host));

        // A guest without 9950 has no special Leave values.
        let mut host = player_app(true);
        for seq in [SHOWN, SHOWN | ASKED, u32::MAX, 0] {
            show_talk(&mut host);
            leave(&mut host, seq);
            assert!(!talk_open(&mut host));
        }
    }

    #[test]
    fn a_repeated_button_cannot_spend_the_box_its_trade_opened() {
        let (mut host, mut guest) = agreed();
        let kiosk = FormId(0x351);
        give(&mut guest, TOKEN, 2);
        play(&mut host, |g| g.world.get(kiosk).unwrap().cell = Some(FormId(0x201)));
        host.world_mut().resource_mut::<Tables>().spots.insert(1, (0x201, [0.0; 3]));
        play(&mut guest, |g| g.party.out.push(Request::Activate { reference: kiosk }));
        guest.update();
        deliver_messages(&mut guest, 1, &mut host);
        deliver_messages(&mut host, 0, &mut guest);

        for left in [1, 0] {
            play(&mut guest, |g| g.message_box.as_mut().unwrap().pressed = Some(0));
            guest.update();
            let mut t = guest.world_mut().resource_mut::<Tables>();
            let button = t.actions_out.last().unwrap().clone();
            assert!(matches!(Msg::decode(&button.2), Some(Msg::Button { .. })));
            t.actions_out.push(button);
            deliver_messages(&mut guest, 1, &mut host);
            let sent = deliver_messages(&mut host, 0, &mut guest);
            assert_eq!(sent.len(), 1);
            assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (left, 2 * (2 - left)));
            assert!(play(&mut guest, |g| g.message_box.is_some()));
            assert_eq!(carried(&mut host, PAY), 0);
        }
    }

    #[test]
    fn a_late_open_releases_its_speaker_but_never_a_newer_talk() {
        let (mut host, mut guest) = agreed();
        for replace in [false, true] {
            play(&mut guest, |g| g.start_dialogue(CLERK, None)).unwrap();
            guest.update();
            deliver_messages(&mut guest, 1, &mut host);
            assert!(talk_open(&mut host));
            play(&mut guest, |g| g.party.clock += fnv_game::coop_party::WAIT + 1.0);
            guest.update();
            deliver_messages(&mut host, 0, &mut guest);
            assert!(play(&mut guest, |g| g.dialogue.is_none()));
            if replace {
                show_talk(&mut host);
            }
            let sent = deliver_messages(&mut guest, 1, &mut host);
            assert!(matches!(sent.as_slice(), [Msg::Leave { seq }] if seq & SHOWN != 0));
            assert_eq!(talk_open(&mut host), replace);
        }
    }

    #[test]
    fn a_late_button_answer_releases_only_its_own_box_and_keeps_the_trade() {
        let (mut host, mut guest) = agreed();
        let kiosk = FormId(0x351);
        give(&mut guest, TOKEN, 1);
        play(&mut host, |g| g.world.get(kiosk).unwrap().cell = Some(FormId(0x201)));
        host.world_mut().resource_mut::<Tables>().spots.insert(1, (0x201, [0.0; 3]));
        let use_box = |guest: &mut App, host: &mut App| {
            if play(guest, |g| g.message_box.is_none()) {
                play(guest, |g| g.party.out.push(Request::Activate { reference: kiosk }));
                guest.update();
                deliver_messages(guest, 1, host);
                deliver_messages(host, 0, guest);
            }
            play(guest, |g| g.message_box.as_mut().unwrap().pressed = Some(0));
            guest.update();
        };
        for (busy, replace) in [(true, false), (true, true), (false, false)] {
            use_box(&mut guest, &mut host);
            play(&mut host, |g| g.loading = busy);
            let asked = deliver_messages(&mut guest, 1, &mut host);
            assert!(matches!(asked.last(), Some(Msg::Button { index: 0, .. })));
            play(&mut host, |g| g.loading = false);
            assert!(play(&mut host, |g| g.party.menu.boxes.contains_key(&1)));
            play(&mut guest, |g| g.party.clock += fnv_game::coop_party::WAIT + 1.0);
            guest.update();
            let sent = deliver_messages(&mut host, 0, &mut guest);
            assert!(matches!(sent.as_slice(), [Msg::MenuReply { reply, .. }] if matches!(reply.then, MenuThen::Shown { .. })));
            assert!(play(&mut guest, |g| g.message_box.is_none()));
            let stale = std::mem::take(&mut guest.world_mut().resource_mut::<Tables>().actions_out);
            assert_eq!(stale.len(), 1);
            if replace {
                play(&mut guest, |g| g.party.out.push(Request::Activate { reference: kiosk }));
                guest.update();
                deliver_messages(&mut guest, 1, &mut host);
                deliver_messages(&mut host, 0, &mut guest);
                assert!(play(&mut guest, |g| g.message_box.is_some()));
            }
            guest.world_mut().resource_mut::<Tables>().actions_out = stale;
            deliver_messages(&mut guest, 1, &mut host);
            assert_eq!(play(&mut host, |g| g.party.menu.boxes.contains_key(&1)), replace);
            assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), if busy { (1, 0) } else { (0, 2) });
            assert_eq!(carried(&mut host, PAY), 0);
        }
    }

    #[test]
    fn an_expired_activation_declines_its_split_show_and_keeps_the_payment_once() {
        use fnv_game::game::ActMode;
        let action = "StartConversation player ShopChat";
        let mut host = player_before_update(true, action);
        let mut guest = player_before_update(false, action);
        host.world_mut().resource_mut::<Tables>().party_use_peers.push(1);
        guest.world_mut().resource_mut::<Tables>().party_use_peers.push(0);
        for app in [&mut host, &mut guest] {
            app.update();
            play(app, |g| {
                g.world.get(DEVICE).unwrap().cell = Some(SHOP);
                let extra = g.extra.entry(DEVICE).or_default();
                extra.talking_actor = Some(CLERK);
                extra.talking_actor_set = true;
            });
        }
        let ask = |guest: &mut App, host: &mut App| {
            play(guest, |g| g.activate(FormId::PLAYER_REF, DEVICE, ActMode::Hand)).unwrap();
            guest.update();
            assert!(matches!(deliver_messages(guest, 1, host).last(), Some(Msg::Activate { .. })));
            assert!(talk_open(host));
        };
        ask(&mut guest, &mut host);
        play(&mut guest, |g| g.party.clock += fnv_game::coop_party::WAIT + 1.0);
        guest.update();
        assert!(play(&mut guest, |g| g.party.menu.waiting.is_none()));

        let (_, _, bytes) = host.world_mut().resource_mut::<Tables>().actions_out.pop().unwrap();
        let Some(Msg::Reply { seq, mut reply }) = Msg::decode(&bytes) else { panic!("no talk") };
        let first = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(&first[..], [Msg::MenuReply { reply, .. }, Msg::Show { seq: shown, .. }]
            if reply.then == MenuThen::Done && *shown == seq));
        reply.items.push((PAY, 2));
        host.world_mut().resource_mut::<Tables>().send(1, game::PARTY, Msg::Reply { seq, reply }.encode());
        deliver_messages(&mut host, 0, &mut guest);
        assert!(play(&mut guest, |g| g.dialogue.is_none() && g.party.guest.is_none()));
        // A second screen in the same result is still part of the expired use.
        let then = MenuThen::Shown { message: FormId(0x942), buttons: 1, hidden: vec![], vars: vec![] };
        play(&mut host, |g| g.party.shows.push((1, Shown::Box(MenuReply { then, items: vec![] }))));
        host.update();
        let more = deliver_messages(&mut host, 0, &mut guest);
        let [Msg::Show { seq: box_seq, .. }, Msg::MenuReply { .. }] = more[..] else { panic!("no box") };
        assert!(play(&mut guest, |g| g.message_box.is_none() && g.party.menu.later.is_none()));
        assert_eq!(deliver_messages(&mut guest, 1, &mut host), vec![Msg::Leave { seq }, Msg::Leave { seq: box_seq }]);
        assert!(!talk_open(&mut host));
        assert_eq!(carried(&mut guest, PAY), 3);

        ask(&mut guest, &mut host);
        deliver_messages(&mut host, 0, &mut guest);
        assert!(play(&mut guest, |g| g.dialogue.is_some()));
        assert_eq!(carried(&mut guest, PAY), 4);
    }

    #[test]
    fn a_second_use_supersedes_a_delayed_talk_but_keeps_its_items() {
        let (mut host, mut guest) = agreed();
        play(&mut host, |g| g.world.get(DEVICE).unwrap().cell = Some(SHOP));
        let ask = |guest: &mut App| {
            play(guest, |g| {
                g.party.menu.waiting = Some(g.party.clock);
                g.party.out.push(Request::Activate { reference: DEVICE });
            });
            guest.update();
        };
        ask(&mut guest);
        // Deliver the first use's Done, then hold the two parts of its talk apart.
        let first = std::mem::take(&mut guest.world_mut().resource_mut::<Tables>().actions_out);
        let Some(Msg::Activate { seq, .. }) = Msg::decode(&first.last().unwrap().2) else { panic!("no activation") };
        let done = MenuReply { then: MenuThen::Done, items: vec![] };
        host.world_mut().resource_mut::<Tables>().send(1, game::PARTY, Msg::MenuReply { seq, reply: done }.encode());
        show_talk(&mut host);
        let (_, _, bytes) = host.world_mut().resource_mut::<Tables>().actions_out.pop().unwrap();
        let Some(Msg::Reply { seq, mut reply }) = Msg::decode(&bytes) else { panic!("no talk") };
        deliver_messages(&mut host, 0, &mut guest);
        ask(&mut guest);
        reply.items.push((PAY, 2));
        host.world_mut().resource_mut::<Tables>().send(1, game::PARTY, Msg::Reply { seq, reply }.encode());
        deliver_messages(&mut host, 0, &mut guest);
        assert!(play(&mut guest, |g| g.dialogue.is_none() && g.party.menu.waiting.is_some()));
        assert_eq!(carried(&mut guest, PAY), 2);
        let sent = deliver_messages(&mut guest, 1, &mut host);
        assert_eq!(sent.last(), Some(&Msg::Leave { seq }));
        assert!(!talk_open(&mut host));
        assert!(play(&mut host, |g| g.party.menu.boxes.contains_key(&1)));
        deliver_messages(&mut host, 0, &mut guest);
        assert!(play(&mut guest, |g| g.dialogue.is_none() && g.message_box.is_some()));
        assert_eq!(carried(&mut guest, PAY), 3, "two from the delayed talk and one from the new use");
    }

    #[test]
    fn party_off_closes_a_shown_talk_and_cancels_an_unanswered_open() {
        for shown in [false, true] {
            let (mut host, mut guest) = agreed();
            if shown {
                show_talk(&mut host);
                deliver_messages(&mut host, 0, &mut guest);
                assert!(play(&mut guest, |g| g.dialogue.is_some()));
            } else {
                play(&mut guest, |g| g.start_dialogue(CLERK, None)).unwrap();
                guest.update();
                deliver_messages(&mut guest, 1, &mut host);
            }
            assert!(talk_open(&mut host));
            if !shown {
                let (_, _, bytes) = host.world_mut().resource_mut::<Tables>().actions_out.pop().unwrap();
                let Some(Msg::Reply { seq, mut reply }) = Msg::decode(&bytes) else { panic!("no open reply") };
                reply.items.push((PAY, 2));
                host.world_mut().resource_mut::<Tables>().send(1, game::PARTY, Msg::Reply { seq, reply }.encode());
            }
            for app in [&mut host, &mut guest] {
                assert!(app.world_mut().resource_mut::<LobbySettings>().set_own(KEY, "0"));
                app.update();
            }
            deliver_messages(&mut host, 0, &mut guest);
            assert!(!talk_open(&mut host));
            assert_eq!(carried(&mut guest, PAY), if shown { 0 } else { 2 });
            assert!(play(&mut guest, |g| g.dialogue.is_none() && g.party.guest.is_none() && g.party.opening.is_none()));
        }
    }

    #[test]
    fn switching_off_between_show_and_reply_releases_the_announced_talk() {
        let (mut host, mut guest) = agreed();
        show_talk(&mut host);
        let answer = host.world_mut().resource_mut::<Tables>().actions_out.pop().unwrap();
        let sent = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(sent.as_slice(), [Msg::Show { .. }]));
        assert!(guest.world_mut().resource_mut::<LobbySettings>().set_own(KEY, "0"));
        host.world_mut().resource_mut::<Tables>().actions_out.push(answer);
        deliver_messages(&mut host, 0, &mut guest);
        let left = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!((&sent[..], &left[..]), ([Msg::Show { seq, .. }], [Msg::Leave { seq: dropped }]) if seq == dropped));
        assert!(!talk_open(&mut host));
        assert!(play(&mut guest, |g| g.dialogue.is_none()));
    }

    #[test]
    fn a_guest_that_leaves_in_the_middle_of_a_talk_opened_for_it_frees_the_clerk() {
        let (mut host, mut guest) = agreed();
        show_talk(&mut host);
        deliver_messages(&mut host, 0, &mut guest);
        let mut tables = host.world_mut().resource_mut::<Tables>();
        tables.names.remove(&1);
        tables.party_use_peers.clear();
        host.update();
        assert!(!talk_open(&mut host));
        assert!(play(&mut host, |g| g.party.shows_to.is_empty() && g.dialogue.is_none()));
    }

    #[test]
    fn a_guest_that_loads_a_save_tells_the_host_that_its_talk_is_gone() {
        let (mut host, mut guest) = agreed();
        show_talk(&mut host);
        deliver_messages(&mut host, 0, &mut guest);
        assert!(play(&mut guest, |g| g.party.guest.is_some()) && talk_open(&mut host));
        // The game of the save knows of no talk.
        play(&mut guest, |g| {
            g.dialogue = None;
            g.party = Default::default();
        });
        guest.update();
        let sent = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(sent[..], [Msg::Leave { seq: SHOWN }]), "{sent:?}");
        assert!(!talk_open(&mut host));
        guest.update();
        assert!(guest.world().resource::<Tables>().actions_out.is_empty(), "said once");
    }

    #[test]
    fn a_fresh_app_rejects_the_queued_exchange_before_the_host_detects_the_restart() {
        let (mut host, mut old) = agreed();
        play(&mut host, |g| g.world.get(DEVICE).unwrap().cell = Some(SHOP));
        let trade = |guest: &mut App, host: &mut App| {
            play(guest, |g| g.party.out.push(Request::Activate { reference: DEVICE }));
            guest.update();
            deliver_messages(guest, 1, host);
            deliver_messages(host, 0, guest);
            play(guest, |g| g.message_box.as_mut().unwrap().pressed = Some(0));
            guest.update();
            deliver_messages(guest, 1, host);
        };
        give(&mut old, TOKEN, 1);
        trade(&mut old, &mut host);
        let last = old.world().resource::<PartyHandoff>().last.unwrap();
        let mut t = host.world_mut().resource_mut::<Tables>();
        t.send(1, game::PARTY, Msg::Traits { karma: 7.0, perks: vec![], reps: vec![], source: None }.encode());
        stream_reset(&mut t, &mut Vec::new(), 1, true);
        host.update();

        // Same-token Hello. The old results reach the new App's very first drain.
        let mut fresh = player_before_update(false, "ShowMessage ShopBox");
        fresh.world_mut().resource_mut::<PartyHandoff>().restore = Some(last);
        fresh.world_mut().resource_mut::<Tables>().party_use_peers.push(0);
        give(&mut fresh, TOKEN, 1);
        let stats = play(&mut fresh, |g| g.party_my_traits().stats);
        let sent = deliver_messages(&mut host, 0, &mut fresh);
        assert!(matches!(&sent[..], [Msg::MenuReply { seq, reply }, Msg::Traits { .. }, ..]
            if *seq == last && reply.items.contains(&(TOKEN, -1)) && reply.items.contains(&(PAY, 2))));
        assert_eq!((carried(&mut fresh, TOKEN), carried(&mut fresh, PAY)), (1, 0));
        assert_eq!(play(&mut fresh, |g| g.party_my_traits().stats), stats);
        host.world_mut().resource_mut::<Tables>().started_over.push(1);
        assert_eq!(deliver_messages(&mut fresh, 1, &mut host), vec![Msg::Leave { seq: SHOWN }]);
        fresh.update();
        assert!(fresh.world().resource::<Tables>().actions_out.is_empty());
        trade(&mut fresh, &mut host);
        assert_eq!(fresh.world().resource::<PartyHandoff>().last, Some(last + 2));
        deliver_messages(&mut host, 0, &mut fresh);
        assert_eq!((carried(&mut fresh, TOKEN), carried(&mut fresh, PAY)), (0, 3));
    }

    #[test]
    fn loading_does_not_pay_for_the_previous_inventory() {
        let (_, mut guest) = agreed();
        give(&mut guest, TOKEN, 1);
        play(&mut guest, |g| g.party.out.push(Request::Button { index: 0 }));
        guest.update();
        let seq = guest.world().resource::<Tables>().actions_out.iter().find_map(|(_, _, blob)| match Msg::decode(blob) {
            Some(Msg::Button { seq, .. }) => Some(seq),
            _ => None,
        }).unwrap();
        play(&mut guest, |g| g.party = Default::default());
        let trade = |seq| Msg::MenuReply { seq, reply: MenuReply { then: MenuThen::Done, items: vec![(TOKEN, -1), (PAY, 2)] } }.encode();
        guest.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::PARTY, trade(seq)));
        guest.update();
        assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (1, 0));
        assert_eq!(guest.world().resource::<Tables>().actions_out, vec![(0, game::PARTY, Msg::Leave { seq: SHOWN }.encode())]);
        play(&mut guest, |g| g.party.out.push(Request::Button { index: 0 }));
        guest.update();
        guest.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::PARTY, trade(seq + 1)));
        guest.update();
        assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (0, 2));
    }

    #[test]
    fn a_load_after_party_went_off_still_rejects_the_old_trade() {
        let (_, mut guest) = agreed();
        give(&mut guest, TOKEN, 1);
        play(&mut guest, |g| g.party.out.push(Request::Button { index: 0 }));
        guest.update();
        let seq = guest.world().resource::<Tables>().actions_out.iter().find_map(|(_, _, blob)| match Msg::decode(blob) {
            Some(Msg::Button { seq, .. }) => Some(seq),
            _ => None,
        }).unwrap();
        assert!(guest.world_mut().resource_mut::<LobbySettings>().set_own(KEY, "0"));
        guest.update();
        play(&mut guest, |g| {
            assert!(!g.party.remote);
            g.party = Default::default();
        });
        let trade = MenuReply { then: MenuThen::Done, items: vec![(TOKEN, -1), (PAY, 2)] };
        guest.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::PARTY, Msg::MenuReply { seq, reply: trade }.encode()));
        guest.update();
        assert_eq!((carried(&mut guest, TOKEN), carried(&mut guest, PAY)), (1, 0));
    }

    #[test]
    fn a_load_ignores_in_flight_screens_until_a_new_request_is_answered() {
        let (mut host, mut guest) = agreed();
        let ask = |guest: &mut App| {
            play(guest, |g| {
                g.party.menu.waiting = Some(g.party.clock);
                g.party.out.push(Request::Activate { reference: CLERK });
            });
            guest.update();
        };
        ask(&mut guest);
        deliver_messages(&mut guest, 1, &mut host);
        show_talk(&mut host);
        let stale = MenuReply { then: MenuThen::Done, items: vec![(PAY, 3)] };
        play(&mut host, |g| g.party.shows.push((1, Shown::Box(stale))));
        host.update();
        play(&mut guest, |g| g.party = Default::default());
        let sent = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(sent[..], [Msg::MenuReply { .. }, Msg::Show { .. }, Msg::Reply { .. }, Msg::Show { .. }, Msg::MenuReply { .. }]));
        assert_eq!(carried(&mut guest, PAY), 3);
        assert!(play(&mut guest, |g| g.dialogue.is_none() && g.party.opening.is_none() && g.party.menu.later.is_none()));
        let reset = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!(reset[..], [Msg::Leave { seq: SHOWN }]));
        assert!(!talk_open(&mut host));
        ask(&mut guest);
        deliver_messages(&mut guest, 1, &mut host);
        show_talk(&mut host);
        deliver_messages(&mut host, 0, &mut guest);
        assert!(play(&mut guest, |g| g.dialogue.is_some()));
    }

    #[test]
    fn same_token_hello_between_show_and_reply_frees_the_speaker() {
        use nvf_coop::action::Action;
        use nvf_coop::net::{Event, Session, LOST_AFTER, TICK};
        use nvf_coop::seam::{SharedSecret, Transport};
        use std::net::{Ipv4Addr, SocketAddr};
        use std::sync::mpsc::{channel, Receiver, Sender};
        use std::time::Instant;

        // Two endpoints in memory. Advance the session clock without sleeping.
        struct Port(SocketAddr, SocketAddr, Sender<Vec<u8>>, Receiver<Vec<u8>>);
        impl Transport for Port {
            fn local_addr(&self) -> std::io::Result<SocketAddr> { Ok(self.0) }
            fn send_to(&self, bytes: &[u8], to: SocketAddr) -> std::io::Result<usize> {
                assert_eq!(to, self.1);
                self.2.send(bytes.to_vec()).unwrap();
                Ok(bytes.len())
            }
            fn recv_from(&mut self, buf: &mut [u8]) -> std::io::Result<Option<(usize, SocketAddr)>> {
                let Ok(bytes) = self.3.try_recv() else { return Ok(None) };
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok(Some((bytes.len(), self.1)))
            }
        }
        let address = |port| SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
        let (a, b) = (address(1), address(2));
        let ((tx, rx), (back, inbox)) = (channel(), channel());
        let secret = || Box::new(SharedSecret::new(7).unwrap());
        let mut h = Session::host_on(Box::new(Port(a, b, tx, inbox)), secret());
        let mut c = Session::join_on(Box::new(Port(b, a, back, rx)), secret(), &[a], 0, "", 42);
        let mut now = Instant::now();
        let (mut host, mut guest) = agreed();
        c.tick(now);
        h.tick(now);
        c.tick(now);
        assert_eq!(c.id(), Some(1));
        assert!(h.supports_peer(1, nvf_coop::net::PARTY_USE_FEATURE));
        h.take_events();
        c.take_events();
        let send = |h: &mut Session, (table, game, blob)| {
            let item = Action { from: 0, table, game, blob }.encode().unwrap();
            assert!(h.send_reliable(Some(1), item));
        };
        let receive = |c: &mut Session, guest: &mut App| {
            let mut t = guest.world_mut().resource_mut::<Tables>();
            let mut reset = false;
            for e in c.take_events() {
                match e {
                    Event::RelReset { id } => {
                        stream_reset(&mut t, &mut Vec::new(), id, false);
                        reset = true;
                    }
                    Event::Reliable { item, .. } => {
                        let a = Action::decode(&item).unwrap();
                        t.actions_in.push((a.from, a.table, a.game, a.blob));
                    }
                    _ => {}
                }
            }
            assert!(reset);
        };

        show_talk(&mut host);
        let mut pair = std::mem::take(&mut host.world_mut().resource_mut::<Tables>().actions_out);
        assert_eq!(pair.len(), 2);
        send(&mut h, pair.remove(0));
        now += TICK;
        h.tick(now);
        c.tick(now);
        receive(&mut c, &mut guest);
        assert!(matches!(Msg::decode(&guest.world().resource::<Tables>().actions_in[0].3), Some(Msg::Show { .. })));
        guest.update();
        assert!(talk_open(&mut host));
        let answer = pair.pop().unwrap();
        let late = answer.clone();
        send(&mut h, answer); // Accepted, but the host has not sent its next frame.

        now += LOST_AFTER + TICK;
        c.tick(now); // Silence makes the same guest send Hello again.
        h.tick(now);
        let events = h.take_events();
        assert!(!events.iter().any(|e| matches!(e, Event::Restarted { .. })));
        assert!(events.contains(&Event::RelReset { id: 1 }));
        for event in events {
            if let Event::RelReset { id } = event {
                stream_reset(&mut host.world_mut().resource_mut::<Tables>(), &mut Vec::new(), id, true);
            }
        }
        host.update();
        assert!(!talk_open(&mut host));
        assert!(play(&mut host, |g| g.party.traits.contains_key(&1)));
        for action in std::mem::take(&mut host.world_mut().resource_mut::<Tables>().actions_out) {
            send(&mut h, action);
        }
        now += TICK;
        h.tick(now);
        c.tick(now);
        receive(&mut c, &mut guest);
        assert_eq!(guest.world().resource::<Tables>().actions_in.len(), 2, "only the new close pair");
        guest.update();
        // Even a matching answer still in an application queue cannot use
        // the old Show. Its item change belongs to this same character.
        let Some(Msg::Reply { seq, mut reply }) = Msg::decode(&late.2) else { panic!("no reply") };
        reply.items.push((PAY, 1));
        guest.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::PARTY, Msg::Reply { seq, reply }.encode()));
        guest.update();
        assert!(play(&mut guest, |g| g.dialogue.is_none()));
        assert_eq!(carried(&mut guest, PAY), 1);
        open_talk(&mut guest, &mut host);
        assert!(talk_open(&mut host));
    }

    #[test]
    fn a_stream_change_closes_a_box_and_discards_the_old_button_but_keeps_results() {
        let (mut host, mut guest) = agreed();
        let then = MenuThen::Shown { message: FormId(0x300), buttons: 1, hidden: vec![], vars: vec![] };
        play(&mut guest, |g| g.party_menu_reply(MenuReply { then, items: vec![] }));
        let mut t = guest.world_mut().resource_mut::<Tables>();
        stream_reset(&mut t, &mut Vec::new(), 0, false); // first epoch
        t.send(0, game::PARTY, Msg::Button { seq: 1, index: 0 }.encode());
        let payment = MenuReply { then: MenuThen::Done, items: vec![(PAY, 2)] };
        t.actions_in.push((0, 1, game::PARTY, Msg::MenuReply { seq: 1, reply: payment }.encode()));
        stream_reset(&mut t, &mut Vec::new(), 0, false);
        guest.update();
        assert!(guest.world().resource::<Tables>().actions_out.is_empty());
        assert!(play(&mut guest, |g| g.message_box.is_none()));
        assert_eq!(carried(&mut guest, PAY), 2);

        show_talk(&mut host);
        let mut t = host.world_mut().resource_mut::<Tables>();
        t.actions_in.push((1, 0, game::PARTY, Msg::Button { seq: 1, index: 0 }.encode()));
        stream_reset(&mut t, &mut Vec::new(), 1, true);
        assert!(t.actions_in.is_empty());
        assert_eq!(t.actions_out.len(), 1);
        assert!(matches!(Msg::decode(&t.actions_out[0].2), Some(Msg::Reply { .. })));
        host.update();
        assert!(!talk_open(&mut host));
    }

    #[test]
    fn a_guest_whose_game_started_again_is_in_no_talk() {
        let (mut host, _) = agreed();
        show_talk(&mut host);
        // Down, it keeps a talk with someone, which is not an object's.
        host.world_mut().resource_mut::<Tables>().party_down = vec![1];
        host.update();
        assert!(talk_open(&mut host));
        host.world_mut().resource_mut::<Tables>().started_over = vec![1];
        host.update();
        assert!(!talk_open(&mut host));
        assert!(host.world().resource::<Tables>().started_over.is_empty());
    }

    #[test]
    fn a_guest_is_told_that_the_host_gave_its_box_up() {
        let (mut host, mut guest) = agreed();
        play(&mut guest, |g| g.party.menu.later = Some(MenuThen::Shown { message: FormId(0x300), buttons: 2, hidden: vec![], vars: vec![] }));
        play(&mut host, |g| g.party.shows.push((1, Shown::Box(MenuReply { then: MenuThen::Done, items: vec![] }))));
        host.update();
        let sent = deliver_messages(&mut host, 0, &mut guest);
        assert!(matches!(sent[..], [Msg::Show { actor: 0, .. }, Msg::MenuReply { .. }]), "{sent:?}");
        assert!(play(&mut guest, |g| g.party.menu.later.is_none() && g.message_box.is_none()));
    }

    /// What the host runs for a guest after its last request (a talk's end) counts what the
    /// answers before gave and took.
    #[test]
    fn the_items_the_host_has_of_a_guest_follow_its_answers() {
        let mut host = player_app(true);
        let mut tables = Tables { on: true, host: true, me: Some(0), ..Default::default() };
        tables.names.insert(1, "Guest".into());
        tables.spots.insert(1, (SHOP.0, [100.0, 0.0, 0.0]));
        let mut held = Held::default();
        let mut hear = |msgs: Vec<Msg>, held: &mut Held| {
            tables.actions_in.extend(msgs.into_iter().map(|m| (1, 0, game::PARTY, m.encode())));
            play(&mut host, |g| host_talks(g, &mut tables, true, held));
        };
        let told = |seq: u32| Msg::Items { seq, last: true, entries: vec![(TOKEN.0, 1)] };
        hear(vec![Msg::Stats { stats: vec![], perks: vec![], reps: vec![] }, told(1), Msg::Open { seq: 1, actor: CLERK.0, topic: 0 }], &mut held);
        assert_eq!(held.items[&1].1, vec![(TOKEN, 1)]);
        hear(vec![told(2), Msg::Pick { seq: 2, index: 0, info: DELIVER.0 }], &mut held);
        assert_eq!(held.items[&1].1, vec![(PAY, 5)]);
    }

    #[test]
    fn an_unasked_box_sends_numbers_only_to_a_guest_that_takes_them() {
        for numbers in [false, true] {
            let (mut host, mut guest) = agreed();
            if numbers {
                host.world_mut().resource_mut::<Tables>().box_vars_peers = vec![1];
            }
            let boxed = |vars| MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 2, hidden: vec![1], vars }, items: vec![] };
            play(&mut host, |g| g.party.shows.push((1, Shown::Box(boxed(vec![7.0])))));
            host.update();
            let sent = deliver_messages(&mut host, 0, &mut guest);
            let [Msg::Show { seq, actor: 0, through: 0 }, answer] = &sent[..] else { panic!("{sent:?}") };
            assert_eq!(*answer, Msg::MenuReply { seq: *seq, reply: boxed(if numbers { vec![7.0] } else { vec![] }) });
        }
    }

    #[test]
    fn refusing_an_unknown_box_releases_only_the_announced_box() {
        use fnv_game::coop_party_menu::HostBox;
        use fnv_game::game::MessageBox;
        let (mut host, mut guest) = agreed();
        let show = |host: &mut App, message| {
            play(host, |g| {
                let state = MessageBox { message, buttons: 2, pressed: None, owner: Some("fixture".into()), hidden: vec![] };
                g.party.menu.boxes.insert(1, HostBox { reference: CLERK, state, vars: vec![] });
                let then = MenuThen::Shown { message, buttons: 2, hidden: vec![], vars: vec![] };
                g.party.shows.push((1, Shown::Box(MenuReply { then, items: vec![(PAY, 1)] })));
            });
            host.update();
        };
        show(&mut host, FormId(0x300));
        let first = deliver_messages(&mut host, 0, &mut guest);
        show(&mut host, FormId(0x301));
        let refused = deliver_messages(&mut guest, 1, &mut host);
        assert!(matches!((&first[..], &refused[..]), ([Msg::Show { seq, .. }, _], [Msg::Leave { seq: left }]) if seq == left));
        assert_eq!(play(&mut host, |g| g.party.menu.boxes[&1].state.message), FormId(0x301));
        deliver_messages(&mut host, 0, &mut guest);
        deliver_messages(&mut guest, 1, &mut host);
        assert!(play(&mut host, |g| g.party.menu.boxes.is_empty()));
        assert_eq!(carried(&mut guest, PAY), 2);
        assert!(play(&mut guest, |g| g.message_box.is_none() && g.party.menu.later.is_none()));
    }

    #[test]
    fn a_box_of_an_unknown_message_or_not_announced_gives_its_items_and_opens_nothing() {
        let mut guest = player_app(false);
        let answer = |seq: u32| Msg::MenuReply { seq, reply: MenuReply { then: MenuThen::Shown { message: FormId(0x300), buttons: 2, hidden: vec![], vars: vec![] }, items: vec![(PAY, 1)] } }.encode();
        let hear = |guest: &mut App, blobs: Vec<Vec<u8>>| {
            guest.world_mut().resource_mut::<Tables>().actions_in.extend(blobs.into_iter().map(|b| (0, 1, game::PARTY, b)));
            guest.update();
        };
        hear(&mut guest, vec![answer(SHOWN | 1)]);
        assert_eq!(carried(&mut guest, PAY), 1, "its items are the guest's in any case");
        // Announced, but of a message this game does not know.
        hear(&mut guest, vec![Msg::Show { seq: SHOWN | 2, actor: 0, through: 0 }.encode(), answer(SHOWN | 2)]);
        assert_eq!(carried(&mut guest, PAY), 2);
        assert!(play(&mut guest, |g| g.message_box.is_none() && g.party.menu.later.is_none()));
    }
}
