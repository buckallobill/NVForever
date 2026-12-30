//! Co-op **Listen to Conversation** [design]: while a player is in dialogue with an NPC,
//! the others' interact prompt on that NPC (or the player) turns to "Listen to
//! Conversation"; they listen to the conversation and watch from the speaker's perspective,
//! the zoomed-in camera shot with the blur, see the dialogue options and vote on what to pick
//! with a Vault Boy head and, where it fits, their name in the regular and native touch
//! menus. The speaker picks. While someone listens, their skills count as the speaker's. Design note:
//! docs/design/coop-listen-conversation.md.
//!
//! - **Who speaks.** A conversation runs in the speaking player's own game (`Game::dialogue`,
//!   `crate::coop_talk`), host or guest; that game is the authority for it: it alone
//!   chooses, and it says what the listeners see. The host relays the messages as it does
//!   every table action, so a guest listens to a guest as to the host.
//! - **Activation.** While player A talks to an NPC, player B's prompt on that NPC
//!   ("Wait for A" before) and on A ("Interact", the wheel's) reads "Listen to
//!   Conversation" (`crate::activate::outcome::Action::Listen`); E starts listening
//!   ([`ask`]). The wheel is not opened on a player in a conversation: none of its games
//!   could be answered meanwhile [design].
//! - **The listener's view.** The camera stands at A's eye (its puppet's, a little forward)
//!   and looks at the NPC; A's body is not drawn on the listener's screen meanwhile
//!   [design: the view is A's own, and the camera inside A's puppet showed its torso
//!   without the head, observed in co-op runs 2026-12-01]; `crate::dialogue_zoom` frames the
//!   face and the depth of field follows from it as in a conversation of one's own
//!   ([`ListenCamera`]). The dialogue menu shows A's screen: the line being said, or A's
//!   choices with their tags as A's game made them (the shared skills' numbers included).
//!   The HUD and the crosshair are off, the player held still, the mouse and attacks the
//!   menu's ([`holds_input`]).
//! - **Votes.** Up/Down (W/S, the wheel, the D-pad) move B's own cursor; Enter, Space, E, a
//!   click or a number key votes for that choice (again: takes the vote back). Listeners
//!   see votes in the regular menu. A touch speaker sees them in Normal and its native
//!   fallbacks only. Only A's own choice is ever made.
//! - **Shared skills.** Each listener sends its skills and S.P.E.C.I.A.L. with its
//!   [`Msg::Join`]; A's game gives `fnv_game::Game::coop_listen_boost` the highest of each
//!   (`fnv_game::coop_listen::combine`) and builds the offered choices again when it
//!   changes, so a check passes, fails and shows its numbers by the boosted value. XP,
//!   rewards and quests are A's as ever (`fnv_game::coop_listen`).
//! - **Leaving.** Menu Mode (Tab, or B on a controller) leaves. Listening ends by itself
//!   when the conversation ends ([`Msg::End`], or no view for [`STALE`] seconds), when A
//!   leaves the session, when B's own game starts a conversation, B goes down or a loading
//!   screen comes. A forgets a listener not heard for [`STALE`] seconds or gone from the
//!   session, and its skills with it.
//!
//! The messages ride the co-op wire's table actions ([`game::LISTEN`]): [`Msg::Join`], [`Msg::Leave`] and [`Msg::Vote`] to the speaker (table: its id),
//! [`Msg::View`] and [`Msg::End`] from it (table: its own id). Every game hears every
//! action; each takes only its own.
//!
//! - **The player's switch.** The row "Listen to Conversations" (the Lobby page and the
//!   settings, on by default) is each player's own. Off, this player is not offered the
//!   prompt, and no one listens to its conversations: its game answers a [`Msg::Join`] with
//!   [`Msg::End`] and tells the others it is closed ([`Msg::Open`] every [`OPEN_EVERY`]
//!   seconds while off, once when it turns on), so their prompt on it stays "Wait for"
//!   ([`gate`]) [design].
//! - **Games without it.** Listen to Conversation is an optional co-op feature
//!   (`nvf_coop::net::LISTEN_FEATURE`): nothing of it goes to or is taken from a game that did
//!   not agree to it. The host tells the others which players have no listening (a
//!   [`Msg::Open`] under that player's id, every [`OPEN_EVERY`] seconds), so the prompts on
//!   them are the ones there were before ([`Listen::has_listening`]) [design].
//!
//! Log lines start `co-op listen:`.
//!
//! Test aid `NVF_PLAY_TEST_LISTEN`: `<seconds>:listen` (listen to the first player in a
//! conversation, as E on the prompt), `<seconds>:vote:<n>` (vote for choice n, 0-based,
//! as its number key), `<seconds>:leave` (as Menu Mode), separated by commas, on the
//! world aids' clock.

use crate::bindings::{Control, ControlInput};
use crate::coop_social::SocialMates;
use crate::coop_tables::{game, Tables};
use crate::dialogue_menu::{ChoiceRow, DialogueMenu, MenuView, Vote, TAG_GAP};
use crate::player::MoveIntent;
use crate::script::ScriptState;
use crate::lobby_settings::LobbySettings;
use crate::sim::SimState;
use crate::{PlaySet, PlayState};
use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;
use fnv_sim::FormId;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};

/// The Lobby menu's rows (`crate::lobby_settings`, Social tab): "Listen to Conversations",
/// each player's own (a guest's too), and "Listeners' skills count in conversations", the
/// host's rule for the session (a guest reads the host's).
pub const ROW: &str = "listen";
pub const SKILLS_ROW: &str = "listen-skills";

/// Seconds between two views a speaker sends while nothing changes.
pub const VIEW_EVERY: f32 = 0.5;
/// Seconds between two of a listener's [`Msg::Join`] (its heartbeat and its skills).
pub const JOIN_EVERY: f32 = 1.0;
/// Seconds after which a listener or a speaker not heard is taken as gone.
pub const STALE: f32 = 3.0;
/// Seconds between two of a closed player's [`Msg::Open`] (its row off).
pub const OPEN_EVERY: f32 = 1.0;
/// How far in front of the speaker's eye the listener's camera stands, toward the NPC,
/// game units [engineering choice: clear of the puppet's head and hat at the zoom's narrow
/// view; the framing is the face's, whatever the eye's distance].
pub const EYE_FORWARD: f32 = 16.0;
/// The most choices a view carries (a list longer than this is cut) and the most votes.
/// [design: 16 choices of at most 50 bytes each, plus the header and the votes, come to about
/// 840 bytes, under the wire's 1100 for one action]
pub const MOST_CHOICES: usize = 16;
pub const MOST_VOTES: usize = 8;
/// The longest tag sent, bytes (a tag such as "[Speech 100/100]" is 16).
pub const MOST_TAG: usize = 40;

/// A choice's flags in a [`View`].
pub mod flag {
    pub const DARKENED: u8 = 1;
    /// A check the speaker falls short of (the red frame).
    pub const SHORT: u8 = 2;
    /// The text is the topic's Dumb Response.
    pub const DUMB: u8 = 4;
    pub const GOODBYE: u8 = 8;
}

/// A choice as the speaker's game offers it: the listener's game has the same data, so the
/// text is worked out there; the tag ("[Speech 50]") comes as the speaker's game made it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RemoteChoice {
    pub topic: u32,
    pub info: u32,
    pub flags: u8,
    pub tag: String,
}

/// What a speaker's screen shows, for its listeners.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct View {
    /// The actor spoken to, and the talking activator it speaks through (0: none).
    pub actor: u32,
    pub through: u32,
    /// The list's identity (the conversation's lines said so far): a new list, new votes.
    pub list: u32,
    /// The line being said: its INFO and the response in its order.
    pub line: Option<(u32, u16)>,
    pub choices: Vec<RemoteChoice>,
    /// Who voted for which choice (player id, choice index).
    pub votes: Vec<(u8, u8)>,
}

/// A message of Listen to Conversation.
#[derive(Debug, Clone, PartialEq)]
pub enum Msg {
    /// A listener comes or is still there, with its skills and attributes (code, value).
    Join { values: Vec<(u16, f32)> },
    Leave,
    /// A listener's vote: the choice's topic and line; `None` takes it back.
    Vote { actor: u32, list: u32, choice: Option<(u32, u32)> },
    View(View),
    /// The conversation is over.
    End,
    /// Whether this player's conversations are open to listeners (its row "Listen to
    /// Conversations"). From the host under a guest's id: that player's game has no listening
    /// ([`Listen::has_listening`]).
    Open { open: bool },
}

mod kind {
    pub const JOIN: u8 = 1;
    pub const LEAVE: u8 = 2;
    pub const VOTE: u8 = 3;
    pub const VIEW: u8 = 4;
    pub const END: u8 = 5;
    pub const OPEN: u8 = 6;
}

/// A little-endian reader.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let (&b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(b)
    }
    fn bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let b: [u8; N] = self.0.get(..N)?.try_into().ok()?;
        self.0 = &self.0[N..];
        Some(b)
    }
    fn u16(&mut self) -> Option<u16> {
        self.bytes().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.bytes().map(u32::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.bytes().map(f32::from_le_bytes)
    }
    fn text(&mut self) -> Option<String> {
        let n = self.u8()? as usize;
        let b = self.0.get(..n)?;
        self.0 = &self.0[n..];
        String::from_utf8(b.to_vec()).ok()
    }
}

/// `s` cut to at most `n` bytes, on a character's edge.
fn cut(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    let mut end = n;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::new();
        match self {
            Msg::Join { values } => {
                b.push(kind::JOIN);
                let values = &values[..values.len().min(u8::MAX as usize)];
                b.push(values.len() as u8);
                for (code, v) in values {
                    b.extend_from_slice(&code.to_le_bytes());
                    b.extend_from_slice(&v.to_le_bytes());
                }
            }
            Msg::Leave => b.push(kind::LEAVE),
            Msg::Vote { actor, list, choice } => {
                b.push(kind::VOTE);
                b.extend_from_slice(&actor.to_le_bytes());
                b.extend_from_slice(&list.to_le_bytes());
                let (t, i) = choice.unwrap_or((0, 0));
                b.extend_from_slice(&t.to_le_bytes());
                b.extend_from_slice(&i.to_le_bytes());
            }
            Msg::View(v) => {
                b.push(kind::VIEW);
                for x in [v.actor, v.through, v.list] {
                    b.extend_from_slice(&x.to_le_bytes());
                }
                let (info, response) = v.line.unwrap_or((0, 0));
                b.extend_from_slice(&info.to_le_bytes());
                b.extend_from_slice(&response.to_le_bytes());
                let choices = &v.choices[..v.choices.len().min(MOST_CHOICES)];
                b.push(choices.len() as u8);
                for c in choices {
                    b.extend_from_slice(&c.topic.to_le_bytes());
                    b.extend_from_slice(&c.info.to_le_bytes());
                    b.push(c.flags);
                    let tag = cut(&c.tag, MOST_TAG);
                    b.push(tag.len() as u8);
                    b.extend_from_slice(tag.as_bytes());
                }
                let votes = &v.votes[..v.votes.len().min(MOST_VOTES)];
                b.push(votes.len() as u8);
                for (who, at) in votes {
                    b.extend_from_slice(&[*who, *at]);
                }
            }
            Msg::End => b.push(kind::END),
            Msg::Open { open } => {
                b.push(kind::OPEN);
                b.push(u8::from(*open));
            }
        }
        b
    }

    pub fn decode(b: &[u8]) -> Option<Msg> {
        let mut r = Reader(b);
        Some(match r.u8()? {
            kind::JOIN => {
                let n = r.u8()?;
                let values = (0..n).map(|_| Some((r.u16()?, r.f32()?))).collect::<Option<Vec<_>>>()?;
                Msg::Join { values }
            }
            kind::LEAVE => Msg::Leave,
            kind::VOTE => {
                let (actor, list) = (r.u32()?, r.u32()?);
                let (t, i) = (r.u32()?, r.u32()?);
                Msg::Vote { actor, list, choice: (t != 0 || i != 0).then_some((t, i)) }
            }
            kind::VIEW => {
                let (actor, through, list) = (r.u32()?, r.u32()?, r.u32()?);
                let (info, response) = (r.u32()?, r.u16()?);
                let n = r.u8()?;
                let choices = (0..n).map(|_| Some(RemoteChoice { topic: r.u32()?, info: r.u32()?, flags: r.u8()?, tag: r.text()? })).collect::<Option<Vec<_>>>()?;
                let n = r.u8()?;
                let votes = (0..n).map(|_| Some((r.u8()?, r.u8()?))).collect::<Option<Vec<_>>>()?;
                Msg::View(View { actor, through, list, line: (info != 0).then_some((info, response)), choices, votes })
            }
            kind::END => Msg::End,
            kind::OPEN => Msg::Open { open: r.u8()? != 0 },
            _ => return None,
        })
    }
}

/// The votes a speaker shows: each listener's vote that names a choice still offered, as
/// (listener, index), in the listeners' order. A vote for a choice no longer offered (the
/// list moved on), or past the [`MOST_CHOICES`] a view carries, counts for nothing.
pub fn tally(votes: &BTreeMap<u8, (u32, u32)>, choices: &[RemoteChoice]) -> Vec<(u8, u8)> {
    votes
        .iter()
        .filter_map(|(who, (t, i))| choices.iter().take(MOST_CHOICES).position(|c| c.topic == *t && c.info == *i).map(|at| (*who, at as u8)))
        .take(MOST_VOTES)
        .collect()
}

/// A player listening in, as its speaker's game keeps it.
#[derive(Debug, Clone, PartialEq)]
struct Listener {
    values: BTreeMap<u16, f64>,
    heard: f32,
}

/// This player listening to another's conversation.
#[derive(Debug, Clone, PartialEq)]
struct Listening {
    speaker: u8,
    since: f32,
    /// The last view heard, and when.
    view: Option<View>,
    heard: f32,
    /// This player's cursor on the list, and its vote (topic, line).
    cursor: usize,
    vote: Option<(u32, u32)>,
    /// When the last [`Msg::Join`] went.
    joined: f32,
}

impl Listening {
    fn refresh(&mut self, view: View, now: f32) {
        // Match the speaker's start_list. A skill refresh can hide a vote
        // temporarily, but tally will show it again if the choice returns.
        if self.view.as_ref().is_none_or(|old| (old.actor, old.list) != (view.actor, view.list)) {
            self.cursor = 0;
            self.vote = None;
        } else {
            self.cursor = self.cursor.min(view.choices.len().saturating_sub(1));
        }
        self.view = Some(view);
        self.heard = now;
    }
}

/// Listen to Conversation's state, both ways.
#[derive(Resource, Debug, Default)]
pub struct Listen {
    /// The players listening to this player's conversation, by id.
    listeners: BTreeMap<u8, Listener>,
    /// Their votes (topic, line), by id.
    votes: BTreeMap<u8, (u32, u32)>,
    /// What this game last sent its listeners, and when.
    sent: Option<(View, f32)>,
    /// A Party-mode guest's choices are to be asked of the host again once they are on
    /// screen: its listeners changed while a line was said, and the list it shows next
    /// was built before (`fnv_game::Game::refresh_listen_choices`).
    refresh_due: bool,
    /// This player listening in.
    listening: Option<Listening>,
    /// How often others began to listen (for the exit report).
    pub listened: u32,
    /// The Lobby row "Listeners' skills count in conversations" is off (the host's rule,
    /// [`SKILLS_ROW`]): only this player's own skills count in its conversations.
    skills_off: bool,
    /// The row "Listen to Conversations" is off: this player listens to no one and no one
    /// listens to it.
    off: bool,
    /// What this game last told the others of its switch, and when.
    open_sent: Option<(bool, f32)>,
    /// The players whose switch is off, and when that was last heard.
    closed: BTreeMap<u8, f32>,
    /// The players whose game has no listening, and when the host last said so.
    without: BTreeMap<u8, f32>,
    /// The host's game has none: nobody can be listened to.
    no_link: bool,
    /// The host: when it last told the others who has none.
    without_sent: Option<f32>,
}

impl Listen {
    /// Discard the previous occupant's state before accepting new messages.
    pub fn forget_peer(&mut self, id: u8) {
        self.listeners.remove(&id);
        self.votes.remove(&id);
        self.closed.remove(&id);
        self.without.remove(&id);
        if self.listening.as_ref().is_some_and(|l| l.speaker == id) {
            self.listening = None;
            LISTENING.store(false, Ordering::Relaxed);
        }
    }

    fn accepts_vote(&self, actor: u32, list: u32) -> bool {
        self.sent.as_ref().is_some_and(|(v, _)| (v.actor, v.list) == (actor, list))
    }

    fn start_list(&mut self, actor: u32, list: u32) {
        if self.sent.as_ref().is_some_and(|(v, _)| (v.actor, v.list) != (actor, list)) {
            self.votes.clear();
        }
    }

    /// This player listens to someone now.
    pub fn listening(&self) -> bool {
        self.listening.is_some()
    }

    /// The ids of the players listening to this player.
    pub fn listeners(&self) -> impl Iterator<Item = u8> + '_ {
        self.listeners.keys().copied()
    }

    /// This player's row "Listen to Conversations" is on.
    pub fn on(&self) -> bool {
        !self.off
    }

    /// Whether the listeners' skills count in this player's conversations: the host's rule
    /// ([`SKILLS_ROW`], the host's word on a guest).
    pub fn skills_count(&self) -> bool {
        !self.skills_off
    }

    /// Takes the Lobby rows as they stand (the menu, the file or the host changed them):
    /// this player's own switch ([`ROW`]) and the host's rule ([`SKILLS_ROW`]).
    pub fn take_rows(&mut self, lobby: &LobbySettings) {
        let off = !lobby.own_on(ROW);
        if self.off != off {
            info!("co-op listen: this player's conversations are {} to listeners", if off { "closed" } else { "open" });
            self.off = off;
        }
        let skills_off = !lobby.on(SKILLS_ROW);
        if self.skills_off != skills_off {
            info!("co-op listen: the listeners' skills {} in this player's conversations", if skills_off { "do not count" } else { "count" });
            self.skills_off = skills_off;
        }
    }

    /// Whether this player may listen to `speaker` now: its own switch is on, the speaker's
    /// was not heard off within [`STALE`] seconds and its game has listening.
    pub fn may_listen(&self, speaker: u8, now: f32) -> bool {
        !self.off && self.has_listening(speaker, now) && !fresh(&self.closed, speaker, now)
    }

    /// Whether `player`'s game has Listen to Conversation, as far as this one knows: the host's
    /// has it, and the host did not say within [`STALE`] seconds that this player's has not.
    pub fn has_listening(&self, player: u8, now: f32) -> bool {
        !self.no_link && !fresh(&self.without, player, now)
    }

    /// Takes a [`Msg::Open`] from player `from` under player `table`'s id: a player's own
    /// switch, or the host's word on a guest without listening.
    fn heard_open(&mut self, from: u8, table: u32, open: bool, now: f32) {
        let list = if u32::from(from) == table {
            &mut self.closed
        } else if from == 0 {
            &mut self.without
        } else {
            return;
        };
        let Ok(player) = u8::try_from(table) else { return };
        if open {
            list.remove(&player);
        } else {
            list.insert(player, now);
        }
    }

    /// The link's side of a frame, before the messages: whether the host has listening, and,
    /// on the host, the players without it, told to the others every [`OPEN_EVERY`] seconds.
    fn follow_link(&mut self, tables: &mut Tables, now: f32) {
        self.no_link = !tables.listen;
        if !tables.host {
            return;
        }
        let without: Vec<u8> = tables.names.keys().copied().filter(|p| Some(*p) != tables.me && !tables.listen_peers.contains(p)).collect();
        self.without = without.iter().map(|&p| (p, now)).collect();
        if without.is_empty() || self.without_sent.is_some_and(|at| now - at < OPEN_EVERY) {
            return;
        }
        self.without_sent = Some(now);
        for p in without {
            tables.send(u32::from(p), game::LISTEN, Msg::Open { open: false }.encode());
        }
    }
}

/// Whether `player` is in `list` with a word heard within [`STALE`] seconds.
fn fresh(list: &BTreeMap<u8, f32>, player: u8, now: f32) -> bool {
    list.get(&player).is_some_and(|&at| now - at <= STALE)
}

/// Whether a switch that is `open` goes to the others now: on a change, and every
/// [`OPEN_EVERY`] seconds while closed.
pub fn tell_open(open: bool, sent: Option<(bool, f32)>, now: f32) -> bool {
    match sent {
        None => !open,
        Some((was, at)) => was != open || (!open && now - at >= OPEN_EVERY),
    }
}

/// The prompt on a player in a conversation, or on the NPC it talks to: "Listen to
/// Conversation" only when this player may listen to it ([`Listen::may_listen`]); "Wait
/// for" that player otherwise.
fn gate(real: Res<Time<Real>>, st: Res<Listen>, tables: Option<Res<Tables>>, mut found: ResMut<crate::activate::Target>) {
    let Some(t) = found.0.as_ref() else { return };
    let crate::activate::outcome::Action::Listen { player } = t.action else { return };
    if st.may_listen(player, real.elapsed_secs()) {
        return;
    }
    let host = tables.as_deref().map_or_else(String::new, |t| t.name(player));
    if let Some(t) = found.0.as_mut() {
        t.action = crate::activate::outcome::Action::HostOnly { host };
    }
}

/// Where the listener's camera stands and what it frames, for `crate::dialogue_zoom` and
/// [`place_camera`]: the actor spoken to, whether it is a talking activator's, and the eye.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq)]
pub struct ListenCamera {
    pub now: Option<Eye>,
    /// The one the camera stands at this frame, held while the zoom eases out; none while no
    /// zoom moves the camera (the zoom is off, or has no face to frame).
    pub last: Option<Eye>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eye {
    /// The player listened to: its body is not drawn on this screen while the camera
    /// stands at its eye (nvforever `coop::scene::hide_speaker_while_listening`).
    pub speaker: u8,
    pub actor: FormId,
    pub through: bool,
    pub eye: [f32; 3],
}

/// The player id E asked to listen to (`crate::activate`, `crate::coop_social`), NONE for
/// none; and whether this player listens now (for systems that take no resource).
static ASKED: AtomicU16 = AtomicU16::new(NONE);
const NONE: u16 = u16::MAX;
static LISTENING: AtomicBool = AtomicBool::new(false);

/// E on a prompt "Listen to Conversation": listen to player `speaker`.
pub fn ask(speaker: u8) {
    ASKED.store(u16::from(speaker), Ordering::Relaxed);
}

fn take_asked() -> Option<u8> {
    let v = ASKED.swap(NONE, Ordering::Relaxed);
    (v != NONE).then_some(v as u8)
}

/// This player listens to a conversation: the keys and the mouse are the listening view's,
/// the HUD and the crosshair are off, the world is not activated.
pub fn holds_input() -> bool {
    LISTENING.load(Ordering::Relaxed)
}

pub struct CoopListenPlugin;

impl Plugin for CoopListenPlugin {
    fn build(&self, app: &mut App) {
        crate::player::MoveStep::SocialHold.configure(app);
        app.init_resource::<Listen>()
            .init_resource::<ListenCamera>()
            .add_systems(Update, input.in_set(PlaySet::Input).after(crate::weapon_wheel::WheelRead).after(crate::flashlight::menu_key).before(crate::control::read_controls))
            .add_systems(Update, hold.in_set(crate::player::MoveStep::SocialHold).after(crate::coop_social::hold).after(crate::control::enforce_locks))
            .add_systems(Update, (speak, listen).chain().in_set(PlaySet::Ui).after(crate::coop_talk::share))
            .add_systems(Update, show.in_set(PlaySet::Ui).after(listen).after(crate::dialogue::draw).before(crate::dialogue_menu::DrawMenu))
            .add_systems(Update, place_camera.in_set(PlaySet::Physics).after(crate::control::place_camera).after(crate::free_cam::fly))
            .add_systems(Update, listen_aid.in_set(PlaySet::Ui).before(speak))
            .add_systems(
                Update,
                gate.in_set(PlaySet::Activation)
                    .after(crate::activate::find_target)
                    .after(crate::coop_social::target)
                    .before(crate::vehicle_prompt::show_vehicle_prompt)
                    .before(crate::quick_loot::follow)
                    .before(crate::activate::activate),
            )
            .add_systems(Last, report);
    }
}

/// A choice of the speaker's conversation as its listeners get it.
fn remote_choice(g: &fnv_game::Game, ch: &fnv_game::dialogue::Choice) -> RemoteChoice {
    let short = ch.challenge.as_ref().is_some_and(|t| matches!((t.needed, t.have), (Some(n), Some(h)) if h < n));
    let mut flags = 0;
    for (on, f) in [(ch.darkened, flag::DARKENED), (short, flag::SHORT), (ch.dumb, flag::DUMB), (ch.goodbye, flag::GOODBYE)] {
        if on {
            flags |= f;
        }
    }
    RemoteChoice { topic: ch.topic.0, info: ch.info.0, flags, tag: crate::dialogue::choice_tag(g, ch).unwrap_or_default() }
}

/// The speaker's view of its conversation now.
fn view_of(g: &fnv_game::Game, c: &fnv_game::dialogue::Conversation, votes: &BTreeMap<u8, (u32, u32)>) -> View {
    let line = c.line.as_ref().map(|l| (l.info.0, l.response.min(u16::MAX as usize) as u16));
    let choices: Vec<RemoteChoice> = if line.is_none() && !crate::dialogue::held(g) { c.choices.iter().map(|ch| remote_choice(g, ch)).collect() } else { Vec::new() };
    let votes = tally(votes, &choices);
    View { actor: c.actor.0, through: c.through.map_or(0, |t| t.0), list: c.lines, line, choices, votes }
}

/// This player's skills and attributes, as a listener lends them.
fn my_values(rt: &mut crate::script::Runtime, sim: &mut SimState) -> Vec<(u16, f32)> {
    crate::script::with_world(rt, sim, |rt| {
        fnv_game::actor_values::SKILLS.chain(fnv_game::actor_values::SPECIALS).map(|code| (code, fnv_game::functions::actor_value_capped(&mut rt.game, FormId::PLAYER_REF, code) as f32)).collect()
    })
}

/// The speaker's side: listeners come, vote and go; the boost; the view sent.
fn speak(real: Res<Time<Real>>, mut tables: Option<ResMut<Tables>>, mut script: ResMut<ScriptState>, mut sim: ResMut<SimState>, mut st: ResMut<Listen>, lobby: Option<Res<LobbySettings>>) {
    let now = real.elapsed_secs();
    let st = &mut *st;
    if let Some(l) = lobby.as_deref() {
        st.take_rows(l);
    }
    let Some(tables) = tables.as_deref_mut().filter(|t| t.on) else {
        st.listeners.clear();
        st.votes.clear();
        st.sent = None;
        st.closed.clear();
        st.without.clear();
        st.no_link = false;
        st.without_sent = None;
        st.open_sent = None;
        st.refresh_due = false;
        if let Some(rt) = script.rt.as_mut().filter(|rt| !rt.game.coop_listen_boost.is_empty()) {
            rt.game.coop_listen_boost.clear();
            // A local conversation can outlive its session. Remove the
            // borrowed skills from choices that are already on screen.
            if rt.game.party.guest.is_none() {
                crate::script::with_world(rt, &mut sim, |rt| rt.game.refresh_listen_choices());
            }
        }
        return;
    };
    st.follow_link(tables, now);
    let Some(rt) = script.rt.as_mut() else { return };
    let me = tables.me;
    let mut theirs = Vec::new();
    for (from, table, blob) in tables.take_actions(game::LISTEN) {
        let Some(m) = Msg::decode(&blob) else { continue };
        match m {
            // To this game, as the speaker.
            Msg::Join { .. } | Msg::Leave | Msg::Vote { .. } if Some(table as u8) == me && table <= u8::MAX as u32 => match m {
                Msg::Join { values } if rt.game.dialogue.is_some() && !st.off => {
                    let values: BTreeMap<u16, f64> = values.into_iter().filter(|(c, v)| fnv_game::coop_listen::lent(*c) && v.is_finite()).map(|(c, v)| (c, f64::from(v))).collect();
                    if !st.listeners.contains_key(&from) {
                        info!("co-op listen: {} listens to this player's conversation", tables.name(from));
                        st.listened += 1;
                    }
                    st.listeners.insert(from, Listener { values, heard: now });
                }
                // No conversation: it is over; the listener hears so.
                Msg::Join { .. } => tables.send(u32::from(me.unwrap_or(0)), game::LISTEN, Msg::End.encode()),
                Msg::Leave => {
                    if st.listeners.remove(&from).is_some() {
                        info!("co-op listen: {} stopped listening", tables.name(from));
                    }
                    st.votes.remove(&from);
                }
                Msg::Vote { actor, list, choice } if st.listeners.contains_key(&from) && st.accepts_vote(actor, list) => {
                    let text = choice.map_or_else(|| "nothing".to_string(), |(t, i)| format!("{:?}", rt.game.data.choice_text(FormId(t), FormId(i))));
                    info!("co-op listen: {} votes for {text}", tables.name(from));
                    match choice {
                        Some(c) => st.votes.insert(from, c),
                        None => st.votes.remove(&from),
                    };
                }
                _ => {}
            },
            // From a speaker this player may listen to: for [`listen`].
            Msg::View(_) | Msg::End => theirs.push((from, table, m)),
            // Another player's switch, or the host's word on a player without listening.
            Msg::Open { open } if Some(from) != me => st.heard_open(from, table, open, now),
            _ => {}
        }
    }
    // This player's switch, to the others.
    if tell_open(!st.off, st.open_sent, now) {
        tables.send(u32::from(me.unwrap_or(0)), game::LISTEN, Msg::Open { open: !st.off }.encode());
        st.open_sent = Some((!st.off, now));
    }
    // Turned off while listened to: the listeners are told it is over.
    if st.off && !st.listeners.is_empty() {
        tables.send(u32::from(me.unwrap_or(0)), game::LISTEN, Msg::End.encode());
        info!("co-op listen: listening turned off: {} listener(s) told", st.listeners.len());
        st.listeners.clear();
        st.votes.clear();
        st.sent = None;
    }
    // Put back what the listening side reads (`listen` takes them next).
    for (from, table, m) in theirs {
        tables.actions_in.push((from, table, game::LISTEN, m.encode()));
    }
    // A listener gone: not heard, or out of the session.
    let names = &tables.names;
    let gone: Vec<u8> = st.listeners.iter().filter(|(p, l)| now - l.heard > STALE || !names.contains_key(p)).map(|(p, _)| *p).collect();
    for p in gone {
        info!("co-op listen: {} is no longer listening (not heard, or left the session)", tables.name(p));
        st.listeners.remove(&p);
        st.votes.remove(&p);
    }
    let g = &mut rt.game;
    if g.dialogue.is_none() {
        if !st.listeners.is_empty() || st.sent.is_some() {
            tables.send(u32::from(me.unwrap_or(0)), game::LISTEN, Msg::End.encode());
            info!("co-op listen: the conversation is over: {} listener(s) told", st.listeners.len());
        }
        st.listeners.clear();
        st.votes.clear();
        st.sent = None;
        st.refresh_due = false;
        if !g.coop_listen_boost.is_empty() {
            g.coop_listen_boost.clear();
        }
        return;
    }
    // The listeners' skills count in this conversation (`fnv_game::coop_listen`).
    let boost = if !st.skills_count() { BTreeMap::new() } else { fnv_game::coop_listen::combine(st.listeners.values().map(|l| &l.values)) };
    if boost != g.coop_listen_boost {
        info!("co-op listen: the listeners' skills now count: {:?}", boost.iter().map(|(c, v)| format!("{} {v:.0}", fnv_game::functions::AV_NAMES.get(*c as usize).copied().unwrap_or("?"))).collect::<Vec<_>>());
        g.coop_listen_boost = boost;
        // This game's own talk builds its next list with the boost; a guest's talk in
        // Party mode whose choices are not on screen yet shows a list built with the values
        // it told before, so it is asked again as soon as that list is shown.
        st.refresh_due = true;
    }
    // The host was busy or did not answer (`fnv_game::Game::party_refresh_reply`): again.
    st.refresh_due |= std::mem::take(&mut g.party.refresh_again);
    if st.refresh_due {
        // A rebuilt list checks inventory and placement too. Use the same live
        // world as the original choices, not the script runtime's empty stand-in.
        let asked = crate::script::with_world(rt, &mut sim, |rt| rt.game.refresh_listen_choices());
        st.refresh_due = !asked && rt.game.party.guest.is_some();
        if asked {
            // A guest's talk in Party mode: the host builds it again (`crate::coop_party`).
            let by = if rt.game.party.guest.is_some() { "asked of the host" } else { "built" };
            info!("co-op listen: the choices offered are {by} again with the listeners' skills");
        }
    }
    if st.listeners.is_empty() {
        st.sent = None;
        return;
    }
    // The conversation as it stands after the choices were built again above: the first
    // view a new listener gets already has the boosted list (not the one before it).
    let g = &rt.game;
    let Some(c) = g.dialogue.as_ref() else { return };
    st.start_list(c.actor.0, c.lines);
    let view = view_of(g, c, &st.votes);
    let due = match &st.sent {
        Some((v, at)) => *v != view || now - at >= VIEW_EVERY,
        None => true,
    };
    if due {
        if !view.choices.is_empty() && st.sent.as_ref().is_none_or(|(v, _)| v.choices != view.choices) {
            info!("co-op listen: choices sent to {} listener(s): {}", st.listeners.len(), listed(g, &view.choices));
        }
        if st.sent.as_ref().is_none_or(|(v, _)| v.votes != view.votes) && !view.votes.is_empty() {
            info!("co-op listen: votes shown: {:?}", view.votes.iter().map(|(p, c)| format!("{} on choice {c}", tables.name(*p))).collect::<Vec<_>>());
        }
        tables.send(u32::from(me.unwrap_or(0)), game::LISTEN, Msg::View(view.clone()).encode());
        st.sent = Some((view, now));
    }
}

/// Why this player stops listening now, if it does.
pub fn listen_ends(own_talk: bool, down: bool, loading: bool, speaker_here: bool, heard_for: f32, ended: bool) -> Option<&'static str> {
    if ended {
        Some("the conversation ended")
    } else if own_talk {
        Some("this player is in a conversation of its own")
    } else if down {
        Some("this player is down")
    } else if loading {
        Some("a loading screen")
    } else if !speaker_here {
        Some("the speaker left the session")
    } else if heard_for > STALE {
        Some("the speaker's view is not heard")
    } else {
        None
    }
}

/// The listener's side: a request taken, the speaker's views heard, the heartbeat sent,
/// and the end.
#[allow(clippy::too_many_arguments)]
fn listen(
    real: Res<Time<Real>>,
    mut tables: Option<ResMut<Tables>>,
    mut script: ResMut<ScriptState>,
    mut sim: ResMut<SimState>,
    talk: Option<Res<crate::coop_talk::TalkGuard>>,
    (loading, downed): (Option<Res<crate::loading::Loading>>, Option<Res<crate::coop_downed::DownedScreen>>),
    mut st: ResMut<Listen>,
) {
    let now = real.elapsed_secs();
    let st = &mut *st;
    let asked = take_asked().filter(|&s| {
        let may = st.may_listen(s, now);
        if !may {
            info!("co-op listen: asked to listen to player {s}, but listening is off here or there");
        }
        may
    });
    let Some(tables) = tables.as_deref_mut().filter(|t| t.on) else {
        st.listening = None;
        LISTENING.store(false, Ordering::Relaxed);
        return;
    };
    let Some(rt) = script.rt.as_mut() else { return };
    let mine: Vec<(u8, Msg)> = tables.take_actions(game::LISTEN).into_iter().filter_map(|(from, _, b)| Some((from, Msg::decode(&b)?))).collect();
    if let Some(speaker) = asked {
        let talking = talk.as_deref().and_then(|t| t.talk_of(speaker)).is_some();
        // Asked again while listening to them: nothing new.
        let already = st.listening.as_ref().is_some_and(|l| l.speaker == speaker);
        if !already && (!talking || rt.game.dialogue.is_some() || Some(speaker) == tables.me) {
            info!("co-op listen: asked to listen to {}, who is not in a conversation", tables.name(speaker));
        } else if !already {
            info!("co-op listen: listening to {}'s conversation", tables.name(speaker));
            st.listening = Some(Listening { speaker, since: now, view: None, heard: now, cursor: 0, vote: None, joined: f32::NEG_INFINITY });
        }
    }
    // Either switch turned off while listening ends it.
    let allowed = st.listening.as_ref().is_some_and(|l| st.may_listen(l.speaker, now));
    let Some(l) = st.listening.as_mut() else {
        LISTENING.store(false, Ordering::Relaxed);
        return;
    };
    let mut ended = false;
    for (from, m) in mine {
        if from != l.speaker {
            continue;
        }
        match m {
            Msg::View(v) => {
                if !v.choices.is_empty() && l.view.as_ref().is_none_or(|o| o.choices != v.choices) {
                    info!("co-op listen: {}'s choices: {}", tables.name(l.speaker), listed(&rt.game, &v.choices));
                }
                l.refresh(v, now);
            }
            Msg::End => ended = true,
            _ => {}
        }
    }
    let me_down = rt.game.is_dead(FormId::PLAYER_REF) || downed.as_deref().is_some_and(|d| d.0.is_some());
    let why = listen_ends(rt.game.dialogue.is_some(), me_down, loading.as_deref().is_some_and(|l| l.active()), tables.names.contains_key(&l.speaker), now - l.heard, ended).or((!allowed).then_some("listening was turned off"));
    if let Some(why) = why {
        info!("co-op listen: stopped listening to {} after {:.0} s: {why}", tables.name(l.speaker), now - l.since);
        tables.send(u32::from(l.speaker), game::LISTEN, Msg::Leave.encode());
        st.listening = None;
        LISTENING.store(false, Ordering::Relaxed);
        return;
    }
    if now - l.joined >= JOIN_EVERY {
        let values = my_values(rt, &mut sim);
        tables.send(u32::from(l.speaker), game::LISTEN, Msg::Join { values }.encode());
        l.joined = now;
    }
    LISTENING.store(true, Ordering::Relaxed);
}

pub(crate) fn push_to_talk(voice: Option<&crate::coop_voice::VoiceChat>) -> bool {
    voice.is_some_and(|v| v.enabled && v.mode == crate::coop_voice::TalkMode::PushToTalk)
}

pub(crate) fn voice_pad(input: &ControlInput, p: crate::pad::PadInput) -> bool {
    let ptt = Control::VoicePushToTalk;
    input.bindings.pad(ptt) == Some(p)
        || matches!(input.bindings.pad_binding(ptt), Some(crate::pad::binding::PadBinding::Combo { modifier, .. }) if p == crate::pad::PadInput::Button(modifier))
}

/// Menu Mode leaves; Up and Down move the cursor; Enter, Space, E, a click or a number
/// votes. The game's own controls stay off meanwhile (as under the weapon wheel).
#[allow(clippy::too_many_arguments)]
fn input(
    input: ControlInput,
    scroll: Res<AccumulatedMouseScroll>,
    state: Res<State<PlayState>>,
    clicks: Query<(&crate::ui_pointer::PointerState, &crate::dialogue::ChoiceButton), Changed<crate::ui_pointer::PointerState>>,
    mut st: ResMut<Listen>,
    mut tables: Option<ResMut<Tables>>,
    mut control: ResMut<crate::control::PlayerControl>,
    mut menu_key: Option<ResMut<crate::flashlight::MenuKeyHold>>,
    voice: Option<Res<crate::coop_voice::VoiceChat>>,
) {
    let Some(l) = st.listening.as_mut() else { return };
    control.wheel = true;
    (control.trigger, control.aiming) = (false, false);
    // Chat takes KeyboardCapture before Update. This also covers the raw
    // shortcuts, pointer and scroll wheel that do not go through ControlInput.
    if *state.get() != PlayState::Playing || input.suppressed() {
        return;
    }
    let Some(tables) = tables.as_deref_mut() else { return };
    // The usual back key: Menu Mode (Tab, or B). Its press is used up, so its release opens
    // no Pip-Boy (as the wheel does with it).
    if input.just_pressed(Control::MenuMode) {
        if let Some(hold) = menu_key.as_deref_mut() {
            hold.consume();
        }
        info!("co-op listen: stopped listening to {}: Menu Mode", tables.name(l.speaker));
        tables.send(u32::from(l.speaker), game::LISTEN, Msg::Leave.encode());
        st.listening = None;
        LISTENING.store(false, Ordering::Relaxed);
        return;
    }
    // The choices as (topic, line), owned: the cursor and the vote change below.
    let offered: Vec<(u32, u32)> = l.view.as_ref().map(|v| v.choices.iter().map(|c| (c.topic, c.info)).collect()).unwrap_or_default();
    if offered.is_empty() {
        return;
    }
    let len = offered.len();
    use KeyCode::*;
    // The voice resolver owns a rebound shortcut, even before a hold or
    // combo resolves. Independent buttons still work while speaking.
    let voice = push_to_talk(voice.as_deref());
    let binding = input.bindings.get(Control::VoicePushToTalk);
    let key = |k| (!voice || binding.key != Some(k)) && input.keys.just_pressed(k);
    let reserved = |p| voice && voice_pad(&input, p);
    let wheel = scroll.delta.y;
    // Listening stays in Playing, where the menu does not supply arrow keys.
    let sticks = input.stick_buttons();
    let step = |button, dir| input.controller()
        && ((!reserved(crate::pad::PadInput::Button(button)) && input.pads.iter().any(|p| p.just_pressed(button)))
            || (!reserved(crate::pad::PadInput::Stick(dir)) && sticks.is_some_and(|s| s.just_pressed(dir))));
    let up = key(ArrowUp) || key(KeyW) || wheel > 0.0 || step(GamepadButton::DPadUp, crate::pad::StickDir::Up);
    let down = key(ArrowDown) || key(KeyS) || wheel < 0.0 || step(GamepadButton::DPadDown, crate::pad::StickDir::Down);
    if up {
        l.cursor = l.cursor.saturating_sub(1);
    }
    if down {
        l.cursor = (l.cursor + 1).min(len - 1);
    }
    let mut pick = None;
    for (p, b) in &clicks {
        if b.1.is_some() {
            continue;
        }
        match p {
            crate::ui_pointer::PointerState::Pressed if voice && binding.mouse == Some(MouseButton::Left) => {}
            crate::ui_pointer::PointerState::Pressed => pick = Some(b.0),
            crate::ui_pointer::PointerState::Hovered => l.cursor = b.0.min(len - 1),
            crate::ui_pointer::PointerState::None => {}
        }
    }
    let digits = [Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9];
    if let Some(i) = (0..9).find(|&i| key(digits[i])) {
        pick = Some(i);
    }
    if key(Enter) || key(NumpadEnter) || key(Space) || input.just_pressed(Control::Activate) {
        pick = Some(l.cursor);
    }
    let Some(i) = pick.filter(|&i| i < len) else { return };
    l.cursor = i;
    let choice = Some(offered[i]);
    // The same choice again takes the vote back.
    l.vote = if l.vote == choice { None } else { choice };
    info!("co-op listen: voted for choice {i} ({})", if l.vote.is_some() { "cast" } else { "taken back" });
    let Some(v) = &l.view else { return };
    tables.send(u32::from(l.speaker), game::LISTEN, Msg::Vote { actor: v.actor, list: v.list, choice: l.vote }.encode());
}

/// The listener stands still (its keys are the view's): with the co-op conversation's hold
/// ([`crate::player::MoveStep::SocialHold`]), after it.
fn hold(st: Res<Listen>, mut intent: ResMut<MoveIntent>, mut control: ResMut<crate::control::PlayerControl>) {
    if !st.listening() {
        return;
    }
    let (mut i, mut c) = (*intent, *control);
    (i.forward, i.right, i.jump) = (0.0, 0.0, false);
    (c.trigger, c.aiming, c.reload, c.ammo_swap, c.ready_held, c.auto_move) = (false, false, false, false, None, false);
    intent.set_if_neq(i);
    control.set_if_neq(c);
}

/// The text of a response, as the listener's game reads it (the speaker's screen
/// shows the same data).
fn response_text(g: &fnv_game::Game, info: u32, response: u16) -> Option<String> {
    let def = g.data.infos.get(&FormId(info))?;
    let r = *def.response_order().get(response as usize)?;
    let text = g.expand_codes(&def.responses.get(r)?.text);
    let text = if g.tweaks.keep_acting_notes { text.trim().to_string() } else { crate::dialogue::shown_text(&text) };
    (!text.is_empty()).then_some(text)
}

/// A remote choice's row on the listener's menu.
fn row_of(g: &fnv_game::Game, c: &RemoteChoice) -> ChoiceRow {
    let (topic, info) = (FormId(c.topic), FormId(c.info));
    let dumb = (c.flags & flag::DUMB != 0).then(|| g.data.topic_defs.get(&topic).and_then(|t| t.dumb_response.clone())).flatten();
    let text = crate::dialogue::shown_text(&dumb.unwrap_or_else(|| g.data.choice_text(topic, info).to_string()));
    let text = if text.is_empty() { format!("({})", g.data.name(topic)) } else { text };
    let label = if c.tag.is_empty() { text } else { format!("{}{TAG_GAP}{text}", c.tag) };
    ChoiceRow { label, darkened: c.flags & flag::DARKENED != 0, short: c.flags & flag::SHORT != 0, votes: Vec::new(), alpha: None }
}

/// The head every voter shows: the plain Vault Boy of the game's message icons [design].
const VOTE_HEAD: &str = r"interface\icons\message icons\glow_message_vaultboy_neutral.dds";

/// A voter's head and name.
fn vote_of(id: u8, mates: &SocialMates, tables: &Tables) -> Vote {
    let name = crate::coop_social::mate(mates, id).map_or_else(|| tables.name(id), |m| m.name.clone());
    Vote { name, head: VOTE_HEAD.to_string() }
}

/// The menu: the listener's (the speaker's screen, its own cursor) or the speaker's own
/// with its listeners' heads beside their votes.
#[allow(clippy::too_many_arguments)]
fn show(
    script: Res<ScriptState>,
    sim: Res<SimState>,
    st: Res<Listen>,
    tables: Option<Res<Tables>>,
    mates: Res<SocialMates>,
    mut menu: ResMut<DialogueMenu>,
) {
    let (Some(rt), Some(tables)) = (script.rt.as_ref(), tables.as_deref()) else { return };
    let g = &rt.game;
    let vote = |id: u8| vote_of(id, &mates, tables);
    // The speaker: its own menu, with the heads.
    if let Some(conv) = g.dialogue.as_ref() {
        let Some((view, _)) = st.sent.as_ref() else { return };
        let Some(v) = menu.view.as_ref() else { return };
        // Script-added entries follow the conversation's choices in the local menu.
        if conv.choices.len() != view.choices.len() || v.choices.len() < view.choices.len() {
            return;
        }
        let mut want = v.clone();
        for row in &mut want.choices {
            row.votes.clear();
        }
        for (who, at) in &view.votes {
            if let Some(row) = want.choices.get_mut(*at as usize) {
                row.votes.push(vote(*who));
            }
        }
        if menu.view.as_ref() != Some(&want) {
            menu.view = Some(want);
        }
        return;
    }
    let Some(l) = st.listening.as_ref() else { return };
    let Some(v) = l.view.as_ref() else { return };
    let through = (v.through != 0).then_some(FormId(v.through));
    let speaker = crate::dialogue::speaker_name(g, &sim, through.unwrap_or(FormId(v.actor)));
    let mut want = match v.line {
        Some((info, response)) => MenuView { speaker, line: response_text(g, info, response), choices: Vec::new(), goodbye: false },
        None => MenuView { speaker, line: None, choices: v.choices.iter().map(|c| row_of(g, c)).collect(), goodbye: true },
    };
    for (who, at) in &v.votes {
        if let Some(row) = want.choices.get_mut(*at as usize) {
            row.votes.push(vote(*who));
        }
    }
    if menu.view.as_ref() != Some(&want) {
        menu.view = Some(want);
    }
    let selected = l.cursor.min(v.choices.len().saturating_sub(1));
    if menu.selected != selected {
        menu.selected = selected;
    }
    if menu.list.is_some() {
        menu.list = None;
    }
}

/// The listener's camera at the speaker's eye, looking at the face `crate::dialogue_zoom`
/// frames; eased with the zoom, in and out. After the player's own camera is placed.
#[allow(clippy::too_many_arguments)]
fn place_camera(
    st: Res<Listen>,
    mates: Res<SocialMates>,
    sim: Res<SimState>,
    script: Res<ScriptState>,
    zoom: Option<Res<crate::dialogue_zoom::DialogueZoom>>,
    free: Option<Res<crate::free_cam::FreeCam>>,
    mut cam: ResMut<ListenCamera>,
    mut cams: Query<&mut Transform, With<crate::PlayerCamera>>,
) {
    let own_talk = script.rt.as_ref().is_some_and(|rt| rt.game.dialogue.is_some());
    let now = st.listening.as_ref().filter(|_| !own_talk).and_then(|l| {
        let v = l.view.as_ref()?;
        let m = crate::coop_social::mate(&mates, l.speaker).filter(|m| m.here && !m.lost)?;
        let actor = FormId(v.actor);
        let at = sim.world.peek(actor).map(|s| s.pos).or_else(|| sim.refs.get(actor).map(|p| p.pos))?;
        let eye = [m.feet[0], m.feet[1], m.feet[2] + crate::player::EYE_HEIGHT];
        Some(Eye { speaker: l.speaker, actor, through: v.through != 0, eye: forward_eye(eye, at, EYE_FORWARD) })
    });
    if cam.now.map(|c| c.actor) != now.map(|c| c.actor) {
        if let Some(e) = now {
            let at = sim.world.peek(e.actor).map(|s| s.pos).or_else(|| sim.refs.get(e.actor).map(|p| p.pos)).unwrap_or_default();
            let d = ((at[0] - e.eye[0]).powi(2) + (at[1] - e.eye[1]).powi(2)).sqrt();
            info!("co-op listen: camera at the speaker's eye ({:.0}, {:.0}, {:.0}), {d:.0} units from {:08X} at ({:.0}, {:.0}, {:.0})", e.eye[0], e.eye[1], e.eye[2], e.actor.0, at[0], at[1], at[2]);
        }
    }
    if cam.now != now {
        cam.now = now;
    }
    let framed = zoom.filter(|z| !own_talk && !free.is_some_and(|f| f.on) && z.blend() > 0.0).and_then(|z| Some((z.blend(), z.face()?, z.face_drop())));
    let (Some((s, face, drop)), Some(c), Ok(mut t)) = (framed, now.or(cam.last), cams.single_mut()) else {
        // The camera is this player's own: the speaker's body is drawn.
        if cam.last.is_some() {
            cam.last = None;
        }
        return;
    };
    if cam.last != Some(c) {
        cam.last = Some(c);
    }
    let eye = crate::space::to_bevy(c.eye);
    let aim = crate::space::to_bevy([face[0], face[1], face[2] - drop]);
    let want = Transform::from_translation(eye).looking_at(aim, Vec3::Y);
    t.translation = t.translation.lerp(want.translation, s);
    t.rotation = t.rotation.slerp(want.rotation, s);
}

/// `eye` moved `by` units toward `at`, level (the camera stands in front of the
/// speaker's face, not in it).
pub fn forward_eye(eye: [f32; 3], at: [f32; 3], by: f32) -> [f32; 3] {
    let (dx, dy) = (at[0] - eye[0], at[1] - eye[1]);
    let d = dx.hypot(dy);
    if d <= by * 2.0 || d <= f32::EPSILON {
        return eye;
    }
    [eye[0] + dx / d * by, eye[1] + dy / d * by, eye[2]]
}

/// One step of `NVF_PLAY_TEST_LISTEN` (module notes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AidStep {
    Listen,
    Vote(usize),
    Leave,
}

/// Parse `NVF_PLAY_TEST_LISTEN` (module notes).
pub fn aid_steps(v: &str) -> Result<Vec<(f32, AidStep)>, String> {
    v.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|item| {
            let mut parts = item.split(':').map(str::trim);
            let t: f32 = parts.next().and_then(|t| t.parse().ok()).ok_or_else(|| format!("{item:?}: expected <seconds>:<step>"))?;
            let step = match (parts.next(), parts.next()) {
                (Some("listen"), None) => AidStep::Listen,
                (Some("leave"), None) => AidStep::Leave,
                (Some("vote"), Some(n)) => AidStep::Vote(n.parse().map_err(|_| format!("{item:?}: bad choice {n:?}"))?),
                _ => return Err(format!("{item:?}: expected listen, vote:<n> or leave")),
            };
            Ok((t, step))
        })
        .collect()
}

/// `NVF_PLAY_TEST_LISTEN`: the steps that are due, as the player's own keys would do them.
fn listen_aid(
    time: crate::pause::AidTime,
    mut steps: Local<Option<Vec<(f32, AidStep)>>>,
    talk: Option<Res<crate::coop_talk::TalkGuard>>,
    mut tables: Option<ResMut<Tables>>,
    mut st: ResMut<Listen>,
) {
    let steps = steps.get_or_insert_with(|| match std::env::var("NVF_PLAY_TEST_LISTEN") {
        Ok(v) => aid_steps(&v).unwrap_or_else(|e| {
            warn!("test aid: NVF_PLAY_TEST_LISTEN: {e}");
            Vec::new()
        }),
        Err(_) => Vec::new(),
    });
    if steps.is_empty() {
        return;
    }
    let Some(now) = time.world_secs() else { return };
    let due: Vec<AidStep> = steps.iter().filter(|(t, _)| *t <= now).map(|&(_, s)| s).collect();
    steps.retain(|(t, _)| *t > now);
    let Some(tables) = tables.as_deref_mut().filter(|t| t.on) else { return };
    for step in due {
        match step {
            AidStep::Listen => match talk.as_deref().and_then(|t| t.talking_players().into_iter().next()) {
                Some(p) => {
                    info!("test aid: NVF_PLAY_TEST_LISTEN: listen to {}", tables.name(p));
                    ask(p);
                }
                None => warn!("test aid: NVF_PLAY_TEST_LISTEN: listen: no player is in a conversation"),
            },
            AidStep::Vote(i) => {
                let Some(l) = st.listening.as_mut() else {
                    warn!("test aid: NVF_PLAY_TEST_LISTEN: vote {i}: not listening");
                    continue;
                };
                let Some(c) = l.view.as_ref().and_then(|v| v.choices.get(i)).map(|c| (c.topic, c.info)) else {
                    warn!("test aid: NVF_PLAY_TEST_LISTEN: vote {i}: no such choice on the list");
                    continue;
                };
                l.cursor = i;
                l.vote = if l.vote == Some(c) { None } else { Some(c) };
                info!("test aid: NVF_PLAY_TEST_LISTEN: voted for choice {i} ({})", if l.vote.is_some() { "cast" } else { "taken back" });
                let Some(v) = &l.view else { continue };
                tables.send(u32::from(l.speaker), game::LISTEN, Msg::Vote { actor: v.actor, list: v.list, choice: l.vote }.encode());
            }
            AidStep::Leave => {
                if let Some(l) = st.listening.take() {
                    info!("test aid: NVF_PLAY_TEST_LISTEN: stopped listening to {}: Menu Mode", tables.name(l.speaker));
                    tables.send(u32::from(l.speaker), game::LISTEN, Msg::Leave.encode());
                    LISTENING.store(false, Ordering::Relaxed);
                }
            }
        }
    }
}

/// A list's choices as the log shows them: number, tag, and the red frame.
fn listed(g: &fnv_game::Game, choices: &[RemoteChoice]) -> String {
    choices
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let text = g.data.choice_text(FormId(c.topic), FormId(c.info)).to_string();
            let short = if c.flags & flag::SHORT != 0 { " (short)" } else { "" };
            format!("{i}) {}{:?}{short}", if c.tag.is_empty() { String::new() } else { format!("{} ", c.tag) }, text)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn report(mut exit: MessageReader<AppExit>, st: Res<Listen>, mut told: Local<bool>) {
    // The exit is asked for again on every frame until the program ends.
    if exit.read().next().is_some() && st.listened > 0 && !std::mem::replace(&mut *told, true) {
        info!("co-op listen: other players listened to this player's conversations {} time(s)", st.listened);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_zoom_releases_the_previous_eye() {
        let forms = Box::leak(Box::new(fnv_sim::FormStore::default()));
        let refs = Box::leak(Box::new(fnv_sim::RefTable::default()));
        let eye = Eye { speaker: 1, actor: FormId(7), through: false, eye: [0.0; 3] };
        let mut app = App::new();
        app.init_resource::<Listen>()
            .init_resource::<SocialMates>()
            .insert_resource(ScriptState::over_no_plugins())
            .insert_resource(SimState { forms, refs, world: fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()) })
            .insert_resource(ListenCamera { now: Some(eye), last: Some(eye) })
            .add_systems(Update, place_camera);
        app.update();
        assert_eq!(app.world().resource::<ListenCamera>().last, None);
    }

    /// The switch goes to the others on a change and, while off, every OPEN_EVERY; a
    /// player heard closed is not listened to until STALE has passed, nor by one whose own
    /// switch is off.
    #[test]
    fn the_listen_switch_closes_both_ways() {
        assert!(!tell_open(true, None, 0.0), "on, as by default: nothing to say");
        assert!(tell_open(false, None, 0.0));
        assert!(!tell_open(false, Some((false, 0.0)), 0.5));
        assert!(tell_open(false, Some((false, 0.0)), OPEN_EVERY));
        assert!(tell_open(true, Some((false, 0.0)), 0.1), "on again: once");
        assert!(!tell_open(true, Some((true, 0.1)), 9.0));
        assert_eq!(Msg::decode(&Msg::Open { open: false }.encode()), Some(Msg::Open { open: false }));
        let mut st = Listen::default();
        assert!(st.may_listen(2, 0.0));
        st.closed.insert(2, 10.0);
        assert!(!st.may_listen(2, 11.0));
        assert!(st.may_listen(2, 10.0 + STALE + 0.1), "not heard closed lately");
        assert!(st.may_listen(3, 11.0));
        st.off = true;
        assert!(!st.may_listen(3, 11.0), "this player's own switch off");
    }

    fn tables(me: u8, host: bool, listen: bool, listen_peers: &[u8]) -> Tables {
        let names = [(0, "Host".to_string()), (1, "One".into()), (2, "Two".into())].into();
        Tables { on: true, me: Some(me), host, names, listen, listen_peers: listen_peers.to_vec(), ..Default::default() }
    }

    #[test]
    fn the_host_tells_the_others_who_has_no_listening() {
        // Player 2's game has none.
        let (mut host, mut t) = (Listen::default(), tables(0, true, true, &[0, 1]));
        host.follow_link(&mut t, 0.0);
        assert!(host.has_listening(1, 0.0) && !host.has_listening(2, 0.0) && !host.may_listen(2, 0.0));
        assert_eq!(t.actions_out, vec![(2, game::LISTEN, Msg::Open { open: false }.encode())]);
        host.follow_link(&mut t, 0.5);
        assert_eq!(t.actions_out.len(), 1, "not every frame");
        host.follow_link(&mut t, OPEN_EVERY);
        assert_eq!(t.actions_out.len(), 2);
        // Guest 1 hears it: no listening to player 2, the others as before.
        let mut one = Listen::default();
        one.follow_link(&mut tables(1, false, true, &[]), 0.0);
        assert!(one.may_listen(0, 0.0) && one.may_listen(2, 0.0));
        one.heard_open(0, 2, false, 1.0);
        assert!(!one.has_listening(2, 1.5) && !one.may_listen(2, 1.5) && one.may_listen(0, 1.5));
        assert!(one.has_listening(2, 1.0 + STALE + 0.1), "the player left and another took the place");
        // The host's own switch is another matter, and a guest speaks for itself only.
        one.heard_open(0, 0, false, 5.0);
        assert!(one.has_listening(0, 5.0) && !one.may_listen(0, 5.0));
        one.heard_open(3, 2, false, 5.0);
        one.heard_open(0, u32::MAX, false, 5.0);
        assert!(one.may_listen(2, 5.0));
        // Player 2 comes back with a game that has it.
        t.listen_peers.push(2);
        host.follow_link(&mut t, 2.0);
        assert!(host.may_listen(2, 2.0));
    }

    #[test]
    fn under_a_host_without_listening_nobody_is_listened_to() {
        let mut st = Listen::default();
        let mut t = tables(1, false, false, &[]);
        st.follow_link(&mut t, 0.0);
        assert!(!st.has_listening(0, 0.0) && !st.may_listen(0, 0.0) && !st.may_listen(2, 0.0));
        assert!(t.actions_out.is_empty());
    }

    fn choice(topic: u32, info: u32, tag: &str) -> RemoteChoice {
        RemoteChoice { topic, info, flags: flag::SHORT | flag::GOODBYE, tag: tag.into() }
    }

    fn listening_app() -> App {
        let view = View { choices: vec![choice(1, 2, ""), choice(3, 4, "")], ..Default::default() };
        let listening = Listening { speaker: 0, since: 0.0, view: Some(view), heard: 0.0, cursor: 0, vote: None, joined: 0.0 };
        let mut app = App::new();
        app.insert_resource(Listen { listening: Some(listening), ..Default::default() })
            .insert_resource(tables(1, false, true, &[0]))
            .insert_resource(State::new(PlayState::Playing))
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<crate::control::PlayerControl>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<AccumulatedMouseScroll>()
            .init_resource::<crate::pad::StickButtons>()
            .add_systems(Update, (crate::pad::update_stick_buttons, input).chain());
        app
    }

    #[test]
    fn chat_capture_and_a_rebound_voice_key_do_not_vote() {
        use crate::bindings::{Bindings, Input, KeyboardCapture};
        let mut app = listening_app();
        app.insert_resource(KeyboardCapture(true));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Digit2);
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = -1.0;
        app.update();
        assert_eq!(app.world().resource::<Listen>().listening.as_ref().unwrap().cursor, 0);
        assert!(app.world().resource::<Tables>().actions_out.is_empty());

        app.insert_resource(KeyboardCapture(false));
        app.insert_resource(crate::coop_voice::VoiceChat { enabled: true, ..default() });
        app.world_mut().resource_mut::<AccumulatedMouseScroll>().delta.y = 0.0;
        app.world_mut().resource_mut::<Bindings>().rebind(Control::VoicePushToTalk, Input::Key(KeyCode::Digit2));
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset(KeyCode::Digit2);
        keys.press(KeyCode::Digit2);
        app.update();
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Enter);
        app.update();
        assert_eq!(app.world().resource::<Listen>().listening.as_ref().unwrap().vote, Some((1, 2)));
    }

    #[test]
    fn a_listener_can_move_the_cursor_with_the_pad_while_playing() {
        let mut app = listening_app();
        app.world_mut().resource_mut::<crate::bindings::Bindings>().device = crate::bindings::InputDevice::Controller;
        let mut pad = Gamepad::default();
        pad.digital_mut().press(GamepadButton::DPadDown);
        let id = app.world_mut().spawn(pad).id();
        let cursor = |app: &App| app.world().resource::<Listen>().listening.as_ref().unwrap().cursor;
        app.update();
        assert_eq!(cursor(&app), 1);
        let mut pad = app.world_mut().get_mut::<Gamepad>(id).unwrap();
        pad.digital_mut().clear();
        pad.analog_mut().set(GamepadAxis::LeftStickY, 1.0);
        app.update();
        assert_eq!(cursor(&app), 0);
    }

    #[test]
    fn the_lobby_rows_set_the_switch_and_the_skills_rule() {
        let mut st = Listen::default();
        let mut lobby = LobbySettings::default();
        st.take_rows(&lobby);
        assert!(st.on() && st.skills_count(), "both on by default");
        assert!(lobby.set_own(ROW, "0") && lobby.set_own(SKILLS_ROW, "0"));
        st.take_rows(&lobby);
        assert!(!st.on() && !st.skills_count());
        // A guest: the host's rule counts; its own switch stays its own.
        lobby.set_host(Some(vec![(SKILLS_ROW.to_string(), "1".to_string())]));
        st.take_rows(&lobby);
        assert!(st.skills_count(), "the host's rule");
        assert!(!st.on(), "the guest's own switch");
    }

    #[test]
    fn every_message_goes_and_comes_back_the_same() {
        let view = View {
            actor: 0x0010_4C0C,
            through: 0,
            list: 7,
            line: None,
            choices: vec![choice(0x0010_A1E4, 0x0010_B755, "[Speech 50]"), choice(0x0010_A1E5, 0x0010_B756, "")],
            votes: vec![(1, 0), (2, 1)],
        };
        let said = View { line: Some((0x0010_B755, 2)), choices: Vec::new(), votes: Vec::new(), ..view.clone() };
        for m in [
            Msg::Join { values: vec![(43, 62.0), (9, 7.0)] },
            Msg::Leave,
            Msg::Vote { actor: 3, list: 7, choice: Some((0x0010_A1E4, 0x0010_B755)) },
            Msg::Vote { actor: 3, list: 7, choice: None },
            Msg::View(view),
            Msg::View(said),
            Msg::End,
        ] {
            assert_eq!(Msg::decode(&m.encode()), Some(m.clone()), "{m:?}");
        }
        assert_eq!(Msg::decode(&[]), None);
        assert_eq!(Msg::decode(&[99]), None);
        // A view cut short does not read.
        let b = Msg::View(View { choices: vec![choice(1, 2, "[Science 75]")], ..View::default() }).encode();
        assert_eq!(Msg::decode(&b[..b.len() - 3]), None);
    }

    #[test]
    fn a_view_fits_one_table_action() {
        let long = "[Speech 100] ".repeat(10);
        let view = View { choices: (0..60).map(|i| choice(i, i + 1, &long)).collect(), votes: (0..12).map(|i| (i, 0)).collect(), ..View::default() };
        let b = Msg::View(view).encode();
        // The wire's limit for one action (nvf_coop `net::TABLE_MAX`).
        assert!(b.len() <= 1100, "{} bytes", b.len());
        let Some(Msg::View(back)) = Msg::decode(&b) else { panic!("decodes") };
        assert_eq!(back.choices.len(), MOST_CHOICES);
        assert_eq!(back.votes.len(), MOST_VOTES);
        assert!(back.choices[0].tag.len() <= MOST_TAG);
    }

    #[test]
    fn a_repeatable_choice_needs_a_fresh_vote_on_the_next_list() {
        let mut st = Listen { sent: Some((View { actor: 3, list: 7, ..Default::default() }, 0.0)), ..Default::default() };
        st.votes.insert(2, (10, 11));
        st.start_list(3, 7);
        assert_eq!(st.votes.get(&2), Some(&(10, 11)));
        st.start_list(3, 8);
        assert!(st.votes.is_empty());
        st.sent = Some((View { actor: 3, list: 8, ..Default::default() }, 1.0));
        assert!(!st.accepts_vote(3, 7));
        assert!(!st.accepts_vote(4, 8));
        assert!(st.accepts_vote(3, 8));
    }

    #[test]
    fn a_skill_refresh_keeps_the_listeners_vote_until_the_list_changes() {
        let mut l = Listening { speaker: 1, since: 0.0, view: None, heard: 0.0, cursor: 0, vote: None, joined: 0.0 };
        let mut view = View { actor: 3, list: 7, choices: vec![choice(10, 11, ""), choice(20, 21, "")], ..Default::default() };
        l.refresh(view.clone(), 1.0);
        l.cursor = 1;
        l.vote = Some((20, 21));
        view.choices.remove(0);
        l.refresh(view.clone(), 2.0);
        assert_eq!(l.cursor, 0);
        assert_eq!(l.vote, Some((20, 21)));
        view.list += 1;
        l.refresh(view, 3.0);
        assert_eq!(l.vote, None);
    }

    #[test]
    fn a_reused_slot_inherits_no_skill_and_no_vote() {
        let mut l = Listen::default();
        for id in [2, 3] {
            l.listeners.insert(id, Listener { values: BTreeMap::from([(32, 80.0)]), heard: 1.0 });
            l.votes.insert(id, (10, 11));
        }
        l.forget_peer(2);
        assert_eq!(l.listeners.keys().collect::<Vec<_>>(), [&3], "the other listener stays");
        assert_eq!(l.votes.keys().collect::<Vec<_>>(), [&3]);
        l.listening = Some(Listening { speaker: 3, since: 0.0, view: None, heard: 0.0, cursor: 0, vote: None, joined: 0.0 });
        l.forget_peer(2);
        assert!(l.listening.is_some());
        l.forget_peer(3);
        assert!(l.listening.is_none(), "the speaker left");
    }

    #[test]
    fn votes_count_only_for_a_choice_still_offered() {
        let choices = vec![choice(10, 11, ""), choice(20, 21, ""), choice(30, 31, "")];
        let mut votes = BTreeMap::new();
        votes.insert(2u8, (30, 31));
        votes.insert(1u8, (10, 11));
        // Player 3 voted on the list before: nothing now.
        votes.insert(3u8, (40, 41));
        assert_eq!(tally(&votes, &choices), vec![(1, 0), (2, 2)]);
        // Two listeners on one choice: both heads by it.
        votes.insert(3u8, (30, 31));
        assert_eq!(tally(&votes, &choices), vec![(1, 0), (2, 2), (3, 2)]);
        assert!(tally(&votes, &[]).is_empty());
        // A choice past those a view carries: its listeners do not see it, nor a head by it.
        let long: Vec<RemoteChoice> = (0..=MOST_CHOICES as u32).map(|i| choice(100 + i, 200 + i, "")).collect();
        let last = MOST_CHOICES as u32;
        assert_eq!(tally(&BTreeMap::from([(2u8, (99 + last, 199 + last)), (3, (100 + last, 200 + last))]), &long), vec![(2, last as u8 - 1)]);
    }

    #[test]
    fn listening_ends_with_the_conversation_or_the_speaker() {
        assert_eq!(listen_ends(false, false, false, true, 0.5, false), None);
        assert_eq!(listen_ends(false, false, false, true, 0.5, true), Some("the conversation ended"));
        assert_eq!(listen_ends(false, false, false, false, 0.5, false), Some("the speaker left the session"));
        assert_eq!(listen_ends(false, false, false, true, STALE + 0.1, false), Some("the speaker's view is not heard"));
        assert_eq!(listen_ends(true, false, false, true, 0.5, false), Some("this player is in a conversation of its own"));
        assert_eq!(listen_ends(false, true, false, true, 0.5, false), Some("this player is down"));
        assert_eq!(listen_ends(false, false, true, true, 0.5, false), Some("a loading screen"));
    }

    #[test]
    fn the_camera_stands_in_front_of_the_speakers_face() {
        let eye = forward_eye([0.0, 0.0, 112.0], [100.0, 0.0, 0.0], EYE_FORWARD);
        assert_eq!(eye, [EYE_FORWARD, 0.0, 112.0]);
        // Too near the actor to move: where it is.
        assert_eq!(forward_eye([0.0, 0.0, 112.0], [20.0, 0.0, 0.0], EYE_FORWARD), [0.0, 0.0, 112.0]);
    }

    #[test]
    fn voters_stand_beside_the_box_and_only_a_narrow_screen_brings_them_in() {
        use crate::dialogue_menu::{original_layout, sharp_layout, vote_spots};
        // A 16:9 screen: the box ends at 1000, the screen at 1300, the row at 970.
        let one = vote_spots(1000.0, 1300.0, 970.0, &[80.0]);
        assert!(one.names && one.back.0 == 1000.0 && one.at[0] > 1000.0, "clear of the choice's words: {one:?}");
        assert!(one.back.0 + one.back.1 <= 1300.0);
        let two = vote_spots(1000.0, 1300.0, 970.0, &[60.0, 60.0]);
        assert!(two.names && two.at[1] >= two.at[0] + 60.0, "side by side, apart: {two:?}");
        // Names that do not fit are left out; the heads stay.
        let three = vote_spots(1000.0, 1300.0, 970.0, &[150.0, 150.0, 150.0]);
        assert!(!three.names && three.at.len() == 3 && three.back.0 == 1000.0, "{three:?}");
        assert!(three.back.0 + three.back.1 <= 1300.0);
        // 4:3: no room at the side.
        let narrow = vote_spots(1000.0, 1020.0, 970.0, &[80.0]);
        assert!(!narrow.names && narrow.back.0 + narrow.back.1 == 970.0, "{narrow:?}");

        // A line that fits without votes, but would end under two heads at 4:3.
        let font = crate::interface::plain_font(34.0, 17.0);
        let glyphs = crate::pad::PadGlyphs::default();
        let row = ChoiceRow { label: "echo ".repeat(11), ..default() };
        let mut view = MenuView { choices: vec![row; 5], ..default() };
        for layout in [original_layout, sharp_layout] {
            view.choices[0].votes.clear();
            let place = |v: &MenuView, width, selected| layout(v, 0, selected, width, false, &font, &font, &glyphs);
            let solo = place(&view, 1280.0, 0).list.unwrap();
            assert_eq!(solo.choices.len(), 5);
            let wide = place(&view, 1707.0, 0);
            view.choices[0].votes = vec![Vote::default(); 2];
            assert_eq!(place(&view, 1707.0, 0), wide);
            let menu = place(&view, 1280.0, 0);
            let list = menu.list.unwrap();
            let row = &list.choices[0];
            let [x, _, width, height] = row.area;
            let beside = list.bracket_x + list.bracket_width;
            let spots = vote_spots(beside - x, menu.edge - x, width, &[80.0, 80.0]);
            assert_eq!(row.lines.len(), 2);
            assert!(row.lines.iter().all(|l| l.x + l.line.width < x + spots.back.0));
            assert!(height > solo.choices[0].area[3]);
            assert_eq!(list.choices.len(), 3);
            assert_eq!(place(&view, 1280.0, 4).first, 2);
        }
    }

    #[test]
    fn the_listen_aid_reads_its_steps() {
        assert_eq!(aid_steps("20:listen, 30:vote:1,45:leave").unwrap(), vec![(20.0, AidStep::Listen), (30.0, AidStep::Vote(1)), (45.0, AidStep::Leave)]);
        assert!(aid_steps("20:vote").is_err());
        assert!(aid_steps("x:listen").is_err());
        assert!(aid_steps("5:dance").is_err());
    }

    #[test]
    fn a_request_is_taken_once() {
        ask(3);
        assert_eq!(take_asked(), Some(3));
        assert_eq!(take_asked(), None);
    }
}
