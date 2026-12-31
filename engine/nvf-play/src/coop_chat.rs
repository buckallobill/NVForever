//! Co-op text chat: what a player types, how it travels, what the host lets through, and the
//! text that shows over a player's head (issue #8124). Only in a co-op session where feature
//! `8124` (`coop-chat`) is negotiated; in single player or against an unpatched peer the key
//! does nothing and nothing here runs [owner decision 2026-11-28, #4875: nothing in the social
//! layer works in single player].
//!
//! **Untrusted text.** Chat is typed by other people, so it is never trusted. Every message is
//! cut to a length and cleaned ([`sanitize`]) wherever it enters: when its sender types it,
//! when the host takes it from a guest ([`HostChat::take`]) and when a game receives it
//! ([`Chat::receive`]). Cleaning drops control characters (newlines and tabs become a space),
//! the invisible characters that reorder or hide text, and what the game's font cannot draw
//! (a `?` stands for it). The text is only ever drawn as plain text: no markup, no command
//! and no format string reads it.
//!
//! **The length.** The host's lobby row `chat-limit` (Social tab, 10 to 10,000 characters,
//! [`LIMIT_DEFAULT`] at first) is the limit; the host cuts an over-long message at it, and a
//! guest cannot raise it. Beyond any setting a hard cap on the wire bounds what a peer can make
//! the host buffer ([`WIRE_TEXT_MAX`] bytes, [`MAX_PARTS`] parts).
//!
//! **The wire.** A message rides the players' actions (`crate::coop_tables`, game
//! [`game::CHAT`](crate::coop_tables::game::CHAT)) as one or more parts of at most [`PART_BYTES`]
//! text bytes, because one action's blob is small and the limit can be 10,000 characters. A part
//! is: kind (1 byte: [`Kind`]), the other player (1 byte: a whisper's target, else 255), the
//! sender (1 byte), the message's number (u16), the part's index and the part count (1 byte
//! each), then UTF-8 text. Parts of one message arrive in order on the reliable stream. A guest's
//! parts go to the host alone (its table names who they are for); the host cleans and cuts the
//! whole message, then sends it on, in parts again, to each player who negotiated chat and should
//! have it, one by one (a public message to every negotiated player, the sender included, so the
//! sender sees the text the host kept). The sender byte a guest writes is never read: the host
//! takes who sent it from its own stamp on the action (`nvf_coop::action`), and writes that into
//! the parts it sends on, since every chat action a guest gets comes from the host.
//!
//! **Spam.** The host keeps a message budget for each sender ([`SPAM_BURST`] messages, one more
//! every [`SPAM_REFILL_SECS`] s [design]); a message over it is dropped.
//!
//! **Over the head.** A public message shows over its sender's stand-in for a few seconds
//! ([`bubble_seconds`], the text wrapped to [`BUBBLE_WIDTH`] pixels and at most
//! [`BUBBLE_LINES`] lines, the rest as "..."), and while it shows the sender's name tag moves up
//! above it ([`tag_lift`]). Drawing is `crate::world_marks`'.
//!
//! **Typing.** The Chat control (default Y [design: free in the game's own bindings]; rebindable
//! on the Controls page) opens a line at the screen's foot; Enter sends, Escape drops it.
//!
//! Test aid `NVF_PLAY_TEST_CHAT=<seconds>:<step>[,…]` (on the world aids' clock,
//! `crate::pause::AidTime::world_secs`): `say=<text>` sends a message as if typed and sent;
//! `whisper=<player id>=<text>` whispers to that player;
//! `type=<text>` opens the line showing that text (for a shot); `close` closes it. The text
//! cannot hold a comma.
//!
//! Log lines: `co-op chat: …` (opened, sent, a message refused or cut, the host's limit).

use bevy::prelude::*;
use std::collections::{BTreeMap, HashMap};

/// The length limit's default, in characters [owner request, 2026-12-07, #8124].
pub const LIMIT_DEFAULT: usize = 256;
/// The least and the most the host can set (the `chat-limit` row) [owner request].
pub const LIMIT_MIN: usize = 10;
pub const LIMIT_MAX: usize = 10_000;
/// The most text bytes one part carries [design: the action blob's limit
/// (`nvf_coop::action::BLOB_MAX`, 1024) less the seven header bytes, with room].
pub const PART_BYTES: usize = 900;
/// The most text bytes one whole message can have on the wire: the largest limit in
/// characters, each as long as UTF-8 makes one (4 bytes) [design: the hard cap].
pub const WIRE_TEXT_MAX: usize = LIMIT_MAX * 4;
/// The most parts of one message: [`WIRE_TEXT_MAX`] in [`PART_BYTES`] pieces.
pub const MAX_PARTS: usize = WIRE_TEXT_MAX.div_ceil(PART_BYTES);
/// The header before a part's text.
const HEAD: usize = 7;
/// A sender with no player in `other`.
pub const NO_ONE: u8 = 255;
/// A message half sent is dropped after this many seconds without its next part [design].
const PARTIAL_SECS: f64 = 15.0;
/// Messages a sender can send at once, and the seconds for one more [design: a few at once
/// to talk, then about one a second].
pub const SPAM_BURST: f32 = 4.0;
pub const SPAM_REFILL_SECS: f32 = 1.0;

/// What kind of message it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// For everyone.
    Public = 0,
    /// For one player (the other byte) and whoever the host says is near.
    Whisper = 1,
    /// A whisper heard by a player it was not for (host to guest only).
    Overheard = 2,
}

impl Kind {
    fn from_byte(b: u8) -> Option<Kind> {
        match b {
            0 => Some(Kind::Public),
            1 => Some(Kind::Whisper),
            2 => Some(Kind::Overheard),
            _ => None,
        }
    }
}

/// One part of a message on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub kind: Kind,
    /// A whisper's target (an overheard one's too), else [`NO_ONE`].
    pub other: u8,
    /// Who wrote the message, as the host stamped it ([`NO_ONE`] from a guest, never read).
    pub sender: u8,
    /// The message's number, to tell one sender's messages apart.
    pub id: u16,
    pub index: u8,
    pub count: u8,
    pub text: Vec<u8>,
}

impl Part {
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(HEAD + self.text.len());
        b.extend_from_slice(&[self.kind as u8, self.other, self.sender]);
        b.extend_from_slice(&self.id.to_le_bytes());
        b.extend_from_slice(&[self.index, self.count]);
        b.extend_from_slice(&self.text);
        b
    }

    /// A part from an action's blob; `None`: cut short, a kind or numbers that do not fit
    /// (an index not under the count, a count over [`MAX_PARTS`]) or text over [`PART_BYTES`].
    pub fn decode(blob: &[u8]) -> Option<Part> {
        if blob.len() < HEAD || blob.len() - HEAD > PART_BYTES {
            return None;
        }
        let kind = Kind::from_byte(blob[0])?;
        let (index, count) = (blob[5], blob[6]);
        if count == 0 || count as usize > MAX_PARTS || index >= count {
            return None;
        }
        Some(Part { kind, other: blob[1], sender: blob[2], id: u16::from_le_bytes([blob[3], blob[4]]), index, count, text: blob[HEAD..].to_vec() })
    }
}

/// The blobs of a message of `text` (already cleaned): one part, or more when it is long,
/// each cut at a character's edge.
pub fn split(text: &str, kind: Kind, other: u8, sender: u8, id: u16) -> Vec<Vec<u8>> {
    let mut chunks: Vec<&str> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let mut cut = PART_BYTES.min(rest.len());
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        let (a, b) = rest.split_at(cut);
        chunks.push(a);
        rest = b;
    }
    if chunks.is_empty() {
        chunks.push("");
    }
    let count = chunks.len().min(MAX_PARTS) as u8;
    chunks.iter().take(MAX_PARTS).enumerate().map(|(i, c)| Part { kind, other, sender, id, index: i as u8, count, text: c.as_bytes().to_vec() }.encode()).collect()
}

/// Whether `c` is dropped from chat: controls, and the invisible characters that reorder or
/// hide text (zero-width and joiner characters, the bidirectional marks and overrides, the
/// byte order mark, the interlinear annotation marks).
fn dropped(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}' | '\u{00AD}')
}

/// `text` as chat keeps it: whitespace controls as a space, other controls and the invisible
/// reordering characters dropped, what the game's font cannot draw as `?`, runs of spaces as
/// one, trimmed, and at most `limit` characters (cut at a character, then trimmed again).
pub fn sanitize(text: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    let mut last_space = true;
    for c in text.chars() {
        if count >= limit {
            break;
        }
        let c = if matches!(c, '\n' | '\r' | '\t' | '\u{0B}' | '\u{0C}' | '\u{85}' | '\u{2028}' | '\u{2029}') { ' ' } else { c };
        if dropped(c) {
            continue;
        }
        let c = if c == ' ' || fnv_util::text::encodable(c.encode_utf8(&mut [0; 4])) { c } else { '?' };
        if c.is_whitespace() {
            if last_space {
                continue;
            }
            last_space = true;
            out.push(' ');
        } else {
            last_space = false;
            out.push(c);
        }
        count += 1;
    }
    out.trim_end().to_string()
}

/// A finished message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub from: u8,
    pub kind: Kind,
    pub other: u8,
    pub text: String,
}

/// Messages being put together from their parts, for each sender.
#[derive(Default, Debug)]
pub struct Assembler {
    partial: HashMap<u8, Partial>,
}

#[derive(Debug)]
struct Partial {
    id: u16,
    kind: Kind,
    other: u8,
    count: u8,
    next: u8,
    bytes: Vec<u8>,
    at: f64,
}

impl Assembler {
    fn forget_whispers(&mut self, id: u8) {
        self.partial.retain(|&from, p| p.kind == Kind::Public || (from != id && p.other != id));
    }

    pub fn is_empty(&self) -> bool {
        self.partial.is_empty()
    }

    /// Take `part` from sender `from` at `now` (seconds); the whole message when it was the
    /// last part, raw (not yet cleaned). A part out of order, of another kind or number than
    /// its message, or one that takes the message past [`WIRE_TEXT_MAX`] drops the message.
    pub fn push(&mut self, from: u8, part: Part, now: f64) -> Option<Message> {
        self.partial.retain(|_, p| now - p.at <= PARTIAL_SECS);
        if part.index == 0 {
            self.partial.remove(&from);
        }
        let p = if part.index == 0 {
            self.partial.entry(from).or_insert(Partial { id: part.id, kind: part.kind, other: part.other, count: part.count, next: 0, bytes: Vec::new(), at: now })
        } else {
            match self.partial.get_mut(&from) {
                Some(p) if p.id == part.id && p.kind == part.kind && p.other == part.other && p.count == part.count && p.next == part.index => p,
                _ => {
                    self.partial.remove(&from);
                    return None;
                }
            }
        };
        if p.bytes.len() + part.text.len() > WIRE_TEXT_MAX {
            self.partial.remove(&from);
            return None;
        }
        p.bytes.extend_from_slice(&part.text);
        p.next += 1;
        p.at = now;
        if p.next < p.count {
            return None;
        }
        let p = self.partial.remove(&from)?;
        Some(Message { from, kind: p.kind, other: p.other, text: String::from_utf8_lossy(&p.bytes).into_owned() })
    }
}

/// The host's message budget for each sender (module notes: spam).
#[derive(Default, Debug)]
pub struct SpamGuard {
    budget: HashMap<u8, (f32, f64)>,
}

impl SpamGuard {
    /// Whether `from` may send a message at `now` (seconds): one is taken from its budget.
    pub fn allow(&mut self, from: u8, now: f64) -> bool {
        let b = self.budget.entry(from).or_insert((SPAM_BURST, now));
        b.0 = (b.0 + ((now - b.1).max(0.0) as f32) / SPAM_REFILL_SECS).min(SPAM_BURST);
        b.1 = now;
        if b.0 >= 1.0 {
            b.0 -= 1.0;
            true
        } else {
            false
        }
    }
}

/// What the host sends one player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub to: u8,
    pub from: u8,
    pub kind: Kind,
    pub other: u8,
    /// The parts, as action blobs.
    pub blobs: Vec<Vec<u8>>,
}

/// The players a message reaches, as the host sees the room.
#[derive(Clone, Debug, Default)]
pub struct Room {
    /// Every player in the session that negotiated chat (the host's id too).
    pub players: Vec<u8>,
    /// Places and feet as known by the host.
    pub spots: HashMap<u8, (u32, [f32; 3])>,
}

/// [design] About three metres from either end of a whisper, in game units.
pub const OVERHEAR_RANGE: f32 = 210.0;
const _: () = assert!(OVERHEAR_RANGE > 100.0 && OVERHEAR_RANGE < 400.0);

impl Room {
    fn near(&self, listener: u8, speaker: u8) -> bool {
        let (Some(&(place, at)), Some(&(other, feet))) = (self.spots.get(&listener), self.spots.get(&speaker)) else { return false };
        place == other && Vec3::from(at).distance_squared(Vec3::from(feet)) <= OVERHEAR_RANGE * OVERHEAR_RANGE
    }
}

/// The host's side of chat: puts a guest's parts together, checks them, and says who gets
/// what.
#[derive(Default, Debug)]
pub struct HostChat {
    assembler: Assembler,
    spam: SpamGuard,
    next_id: u16,
}

impl HostChat {
    pub fn is_empty(&self) -> bool {
        self.assembler.is_empty() && self.spam.budget.is_empty() && self.next_id == 0
    }

    /// Take one part from player `from` (a guest, or the host's own): the deliveries that
    /// follow once the message is whole, cleaned, cut at `limit` characters and within the
    /// sender's budget; none otherwise. A guest's [`Kind::Overheard`] is refused (only the
    /// host makes one), a whisper to nobody here or to oneself is dropped.
    pub fn take(&mut self, from: u8, blob: &[u8], now: f64, limit: usize, room: &Room) -> Vec<Delivery> {
        self.take_queued(from, blob, now, limit, room, false)
    }

    fn take_queued(&mut self, from: u8, blob: &[u8], now: f64, limit: usize, room: &Room, left: bool) -> Vec<Delivery> {
        let Some(part) = Part::decode(blob) else { return Vec::new() };
        // A public line admitted before its sender left still goes to the current room.
        if part.kind == Kind::Overheard || !(room.players.contains(&from) || left && part.kind == Kind::Public) {
            return Vec::new();
        }
        let Some(msg) = self.assembler.push(from, part, now) else { return Vec::new() };
        let limit = limit.clamp(LIMIT_MIN, LIMIT_MAX);
        let raw_chars = msg.text.chars().count();
        let text = sanitize(&msg.text, limit);
        if text.is_empty() {
            return Vec::new();
        }
        if !self.spam.allow(from, now) {
            info!("co-op chat: player {}'s message dropped (too fast)", from as u32 + 1);
            return Vec::new();
        }
        if raw_chars > limit {
            info!("co-op chat: player {}'s message cut to {limit} characters", from as u32 + 1);
        }
        match msg.kind {
            Kind::Public => room.players.iter().map(|&to| self.delivery(to, from, Kind::Public, NO_ONE, &text)).collect(),
            Kind::Whisper => {
                if msg.other == from || !room.players.contains(&msg.other) {
                    return Vec::new();
                }
                let mut out = vec![self.delivery(msg.other, from, Kind::Whisper, msg.other, &text)];
                out.push(self.delivery(from, from, Kind::Whisper, msg.other, &text));
                for &near in room.players.iter().filter(|&&n| n != from && n != msg.other && (room.near(n, from) || room.near(n, msg.other))) {
                    out.push(self.delivery(near, from, Kind::Overheard, msg.other, &text));
                }
                out
            }
            Kind::Overheard => Vec::new(),
        }
    }

    fn delivery(&mut self, to: u8, from: u8, kind: Kind, other: u8, text: &str) -> Delivery {
        self.next_id = self.next_id.wrapping_add(1);
        Delivery { to, from, kind, other, blobs: split(text, kind, other, from, self.next_id) }
    }
}

/// What the host's own checks on a guest's blob say, before its game takes it (the guard's
/// rule): a part that parses, of a kind a guest may send.
pub fn guest_blob_ok(blob: &[u8]) -> bool {
    Part::decode(blob).is_some_and(|p| p.kind != Kind::Overheard)
}

// ---- over the head --------------------------------------------------------------------

/// A bubble's text width on the screen, in pixels at the HUD's font [design: about a third of
/// a 1080-pixel-high view's width, a short paragraph].
pub const BUBBLE_WIDTH: f32 = 340.0;
/// The most lines a bubble shows; a longer message ends in "..." there [design].
pub const BUBBLE_LINES: usize = 6;
/// The space round a bubble's text, in pixels [design].
pub const BUBBLE_PAD: f32 = 4.0;

/// How long a message of `chars` characters shows over its sender, in seconds [design: four
/// seconds and a little for each character, reading speed, at most twelve].
pub fn bubble_seconds(chars: usize) -> f32 {
    (4.0 + 0.04 * chars as f32).min(12.0)
}

/// `text` wrapped to lines no wider than `width` as `measure` counts it, breaking at spaces
/// (a word wider than a line is cut where it fills it), at most `max_lines`; when the text is
/// longer, the last line ends in "...".
pub fn wrap(text: &str, width: f32, max_lines: usize, measure: &dyn Fn(&str) -> f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut cut = false;
    'words: for word in text.split_whitespace() {
        let mut word = word.to_string();
        loop {
            let joined = if line.is_empty() { word.clone() } else { format!("{line} {word}") };
            if measure(&joined) <= width {
                line = joined;
                continue 'words;
            }
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                if lines.len() == max_lines {
                    cut = true;
                    break 'words;
                }
                continue;
            }
            // A word wider than a line: the longest start of it that fits (one character at least).
            let mut take = word.chars().count();
            while take > 1 && measure(&word.chars().take(take).collect::<String>()) > width {
                take -= 1;
            }
            let head: String = word.chars().take(take).collect();
            let tail: String = word.chars().skip(take).collect();
            lines.push(head);
            if lines.len() == max_lines {
                cut = !tail.is_empty();
                break 'words;
            }
            if tail.is_empty() {
                continue 'words;
            }
            word = tail;
        }
    }
    if !line.is_empty() && lines.len() < max_lines {
        lines.push(line);
    } else if !line.is_empty() {
        cut = true;
    }
    if cut {
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && measure(&format!("{last}...")) > width {
                last.pop();
            }
            last.push_str("...");
        }
    }
    lines
}

/// How far a name tag moves up for a bubble of `lines` lines of height `line_h`: the bubble's
/// height with its padding, 0 with no bubble [design: the tag stands just over the text].
pub fn tag_lift(lines: usize, line_h: f32) -> f32 {
    if lines == 0 {
        0.0
    } else {
        lines as f32 * line_h + 2.0 * BUBBLE_PAD
    }
}

/// A message shown over a player.
#[derive(Clone, Debug, PartialEq)]
pub struct Bubble {
    pub text: String,
    /// Real seconds (`Time<Real>`) it goes at.
    pub until: f64,
}

/// What this game keeps of the chat: the bubbles showing, the messages to send, the parts
/// being received.
#[derive(Resource, Default, Debug)]
pub struct Chat {
    /// By player id.
    bubbles: BTreeMap<u8, Bubble>,
    next_id: u16,
    inbound: Assembler,
    /// Recent messages since the last [`Chat::take_received`], oldest first.
    received: Vec<Message>,
    /// Every message this player got this session, oldest first, at most [`HISTORY_MAX`].
    history: Vec<Message>,
    // Slot numbers can be reused while old lines are still visible.
    history_names: Vec<(String, String)>,
}

impl Chat {
    /// A message to send, as action blobs (`table`, blob): `text` cleaned and cut at `limit`
    /// characters; empty when nothing is left of it.
    pub fn say(&mut self, text: &str, kind: Kind, to: Option<u8>, limit: usize) -> Vec<(u32, Vec<u8>)> {
        let text = sanitize(text, limit.clamp(LIMIT_MIN, LIMIT_MAX));
        if text.is_empty() {
            return Vec::new();
        }
        self.next_id = self.next_id.wrapping_add(1);
        let other = if kind == Kind::Whisper { to.unwrap_or(NO_ONE) } else { NO_ONE };
        let table = if kind == Kind::Whisper { other as u32 } else { crate::coop_tables::game::EVERYONE };
        split(&text, kind, other, NO_ONE, self.next_id).into_iter().map(|b| (table, b)).collect()
    }

    /// A part the host sent this player (or the host's own delivery to itself): the message
    /// when it was whole, its sender the one the host wrote. The text is cleaned again, to
    /// the hard cap only (the host cut it to its limit already).
    pub fn receive(&mut self, blob: &[u8], now: f64) -> Option<Message> {
        self.receive_named(Part::decode(blob)?, now, |id| id.to_string())
    }

    fn receive_named(&mut self, part: Part, now: f64, name: impl Fn(u8) -> String) -> Option<Message> {
        let from = part.sender;
        if from == NO_ONE {
            return None;
        }
        let mut msg = self.inbound.push(from, part, now)?;
        msg.text = sanitize(&msg.text, LIMIT_MAX);
        if msg.text.is_empty() {
            return None;
        }
        if msg.kind == Kind::Public {
            self.bubbles.insert(from, Bubble { text: msg.text.clone(), until: now + bubble_seconds(msg.text.chars().count()) as f64 });
        }
        if self.received.len() >= HISTORY_MAX {
            self.received.remove(0);
        }
        self.received.push(msg.clone());
        if self.history.len() >= HISTORY_MAX {
            self.history.remove(0);
            self.history_names.remove(0);
        }
        self.history_names.push((name(from), if msg.kind == Kind::Public { String::new() } else { name(msg.other) }));
        self.history.push(msg.clone());
        Some(msg)
    }

    /// The text showing over player `id` at `now` (seconds).
    pub fn bubble(&self, id: u8, now: f64) -> Option<&str> {
        self.bubbles.get(&id).filter(|b| b.until > now).map(|b| b.text.as_str())
    }

    /// Bubbles past their time go.
    pub fn has_expired_bubbles(&self, now: f64) -> bool {
        self.bubbles.values().any(|b| b.until <= now)
    }

    /// Bubbles past their time go.
    pub fn expire(&mut self, now: f64) {
        self.bubbles.retain(|_, b| b.until > now);
    }

    /// The messages this player got this session, oldest first.
    pub fn history(&self) -> &[Message] {
        &self.history
    }

    pub(crate) fn recent_lines(&self, limit: usize) -> Vec<String> {
        let start = self.history.len().saturating_sub(limit);
        self.history[start..].iter().zip(&self.history_names[start..]).map(|(m, (from, to))| {
            shown_text(m, &|id| if id == m.from { from.clone() } else { to.clone() })
        }).collect()
    }

    /// Nothing is kept: no bubble, no message, nothing half received.
    pub fn is_empty(&self) -> bool {
        self.bubbles.is_empty() && self.history.is_empty() && self.received.is_empty() && self.inbound.is_empty()
    }

    /// The session ended: nothing shows.
    pub fn clear(&mut self) {
        *self = Chat::default();
    }

    /// The messages received since the last call.
    pub fn take_received(&mut self) -> Vec<Message> {
        std::mem::take(&mut self.received)
    }
}

// ---- in the game ----------------------------------------------------------------------

/// The most messages kept for the chat line and the Social tab
/// [design: a long evening's talk in memory. The file keeps every received line].
pub const HISTORY_MAX: usize = 1000;
/// The messages shown over the chat line while it is open [design].
pub const LINE_HISTORY: usize = 6;

/// The chat line at the screen's foot while the player types (module notes: typing).
#[derive(Resource, Default, Debug)]
pub struct ChatLine {
    pub open: bool,
    pub text: String,
    /// The most characters the line takes: the host's limit, as the lobby says it.
    pub limit: usize,
    /// The Chat control's key as bound (for the Pip-Boy Social tab's hint).
    pub key: Option<KeyCode>,
    /// The Chat control's mouse binding, used for the Social hint if no key is assigned.
    pub mouse: Option<MouseButton>,
    /// The Pip-Boy Social tab's Chat hint was clicked: the line opens there.
    pub ask_open: bool,
    /// The line is open on the Pip-Boy's Social tab, drawn in its pane (not at the screen's foot).
    pub in_pipboy: bool,
    /// The player the line whispers to; none: for everyone.
    pub to: Option<u8>,
    /// The Pip-Boy Social tab's Whisper asked for this player: the line opens as a whisper.
    pub(crate) ask_whisper: Option<(u8, String)>,
    /// The recipient's name as the session listed it when the whisper was opened: another
    /// name under that id is another player, and the draft is dropped.
    whisper_name: Option<String>,
    /// Lines sent since [`net`] last ran, each with its whisper's target.
    sent: Vec<(String, Option<u8>, Option<String>)>,
}

impl ChatLine {
    /// The line takes what was typed: a key's text (control characters and the like are
    /// left out), at most [`ChatLine::limit`] characters.
    fn type_text(&mut self, t: &str) {
        let limit = if self.limit == 0 { LIMIT_DEFAULT } else { self.limit };
        for c in t.chars().filter(|c| !dropped(*c)) {
            if self.text.chars().count() >= limit {
                break;
            }
            self.text.push(c);
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.ask_open = false;
        self.ask_whisper = None;
        self.to = None;
        self.whisper_name = None;
        self.in_pipboy = false;
        self.text.clear();
    }

    fn has_pending(&self) -> bool {
        self.ask_open || self.ask_whisper.is_some() || self.open || !self.text.is_empty() || !self.sent.is_empty()
    }

    fn clear_pending(&mut self) {
        self.close();
        self.sent.clear();
    }
}

/// The host's own side of chat (module notes: the wire), on the host only.
#[derive(Resource, Default)]
pub struct HostSide(pub HostChat);

/// Process the host's event batch and its chat roster before addressing this frame's lines.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChatUpdate;

pub struct CoopChatPlugin;

impl Plugin for CoopChatPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Chat>()
            .init_resource::<ChatLine>()
            .init_resource::<HostSide>()
            .init_resource::<crate::coop_tables::Tables>()
            // Before anything reads this frame's keys: what the line takes is not the game's.
            .add_systems(PreUpdate, type_line.after(bevy::input::InputSystems).before(crate::pause::CaptureText).before(crate::pad::menu_keys))
            .add_systems(Update, (chat_aid, net.in_set(ChatUpdate), draw_line).chain().in_set(crate::PlaySet::Ui));
    }
}

/// The wheel, an invitation or a story teleport has the keys (Y also opens chat).
fn social_busy(social: Option<&crate::coop_social::Social>) -> bool {
    social.is_some_and(|s| s.holds_input() || s.invites.shown().is_some() || s.story.is_some())
}

/// What can keep the chat line shut: an open menu, a social question on screen, another text box.
type LineGates<'w> = (Option<Res<'w, crate::menu::ActiveMenu>>, Option<Res<'w, crate::coop_social::Social>>, Option<Res<'w, crate::bindings::KeyboardCapture>>);
/// What can sit over the Pip-Boy: the pause menu, a message box (a script's, the stats tiles', the held-key flag).
type PipCovers<'w> = (Option<Res<'w, crate::pause::Paused>>, Option<Res<'w, crate::script::ScriptState>>, Option<Res<'w, crate::tiles::stats_menu::StatsTiles>>, Option<Res<'w, crate::pipboy::KeysTaken>>);

/// Whether the Social tab is the page the keys reach: the Pip-Boy up on its DATA page's Social
/// tab, with nothing over it (the pause menu, a message box).
fn social_tab_live(p: &crate::pipboy::PipBoy, paused: bool, covered: bool) -> bool {
    p.open() && p.social && p.page == crate::pipboy::Page::Data && p.tab() == crate::pipboy::Page::SOCIAL_TAB && !paused && !covered
}
/// What the chat band's words are drawn with: the game's font and its image store.
type FontParams<'w> = (Option<Res<'w, nvf_assets::GameData>>, Option<Res<'w, bevy::image::CompressedImageFormatSupport>>, ResMut<'w, Assets<Image>>);

/// Open the chat line in play or on the Social tab. While typing, consume the keys
/// before the game or the Pip-Boy sees them.
#[allow(clippy::too_many_arguments)]
fn type_line(
    mut typed: MessageReader<bevy::input::keyboard::KeyboardInput>,
    (mut keys, mouse): (ResMut<ButtonInput<KeyCode>>, Res<ButtonInput<MouseButton>>),
    bindings: Option<Res<crate::bindings::Bindings>>,
    mut line: ResMut<ChatLine>,
    tables: Option<Res<crate::coop_tables::Tables>>,
    state: Option<Res<State<crate::PlayState>>>,
    (active, social, capture): LineGates,
    (pip, covers): (Option<Res<crate::pipboy::PipBoy>>, PipCovers),
) {
    use bevy::input::keyboard::Key;
    let events: Vec<_> = typed.read().filter(|k| k.state.is_pressed()).cloned().collect();
    let in_session = crate::coop_tables::Tables::in_session(tables.as_deref()) && tables.as_deref().is_some_and(|t| t.chat);
    let playing = state.as_deref().is_some_and(|s| *s.get() == crate::PlayState::Playing);
    let binding = bindings.as_deref().map(|b| b.get(crate::bindings::Control::Chat)).unwrap_or_default();
    if (line.key, line.mouse) != (binding.key, binding.mouse) {
        line.key = binding.key;
        line.mouse = binding.mouse;
    }
    // The Pip-Boy up on its DATA page's Social tab (`crate::pipboy::Page::SOCIAL_TAB`).
    let (paused, script, tiles, taken) = covers;
    let covered = taken.as_deref().is_some_and(|t| t.held_for_message())
        || crate::pipboy::box_holds_keys(script.as_deref().and_then(|s| s.rt.as_ref()).map(|rt| &rt.game), tiles.as_deref());
    let loading = state.as_deref().is_some_and(|s| *s.get() == crate::PlayState::Loading);
    let social_tab = !loading && pip.as_deref().is_some_and(|p| social_tab_live(p, paused.as_deref().is_some_and(|p| p.0), covered));
    let same_recipient = |id: u8, label: &str| tables.as_deref().is_some_and(|t| t.can_whisper(id) && t.name(id) == label);
    // Only taken when set: an idle frame must not mark the line changed.
    let asked = line.ask_open && std::mem::take(&mut line.ask_open);
    let whisper = if line.ask_whisper.is_some() { line.ask_whisper.take() } else { None };
    let whisper = whisper.filter(|(id, label)| same_recipient(*id, label));
    if !line.open {
        let free = playing && active.as_deref().is_none_or(|a| a.0.is_none());
        // On Social, X and left click belong to the page's buttons. Let the
        // selected button request the right line before consuming the input.
        let pressed = crate::bindings::binding_just_pressed(bindings.as_deref(), crate::bindings::Control::Chat,
            |k| (!social_tab || k != KeyCode::KeyX) && keys.just_pressed(k),
            |m| (!social_tab || m != MouseButton::Left) && mouse.just_pressed(m));
        if in_session && !capture.as_deref().is_some_and(|c| c.0) && !social_busy(social.as_deref())
            && ((free && pressed) || (social_tab && (pressed || asked || whisper.is_some()))) {
            line.open = true;
            line.in_pipboy = social_tab;
            let target = whisper.filter(|_| social_tab);
            line.to = target.as_ref().map(|(id, _)| *id);
            line.whisper_name = target.map(|(_, label)| label);
            line.text.clear();
            info!("co-op chat: line open{}", if social_tab { " (Pip-Boy Social tab)" } else { "" });
            keys.clear();
        }
        return;
    }
    let recipient_changed = line.to.zip(line.whisper_name.as_deref()).is_some_and(|(id, label)| !same_recipient(id, label));
    if !in_session || recipient_changed || if line.in_pipboy { !social_tab } else { !playing } {
        line.close();
        return;
    }
    for k in &events {
        match &k.logical_key {
            Key::Escape => {
                line.close();
                info!("co-op chat: line dropped");
                break;
            }
            Key::Enter => {
                let text = std::mem::take(&mut line.text);
                if !text.trim().is_empty() {
                    let to = line.to;
                    let label = line.whisper_name.take();
                    line.sent.push((text, to, label));
                }
                line.close();
                break;
            }
            Key::Backspace => {
                line.text.pop();
            }
            _ => {
                if let Some(t) = k.text.as_deref() {
                    line.type_text(t);
                }
            }
        }
    }
    keys.clear();
}

/// Test aid `NVF_PLAY_TEST_CHAT` (module notes): its steps, each when its time comes.
fn chat_aid(time: crate::pause::AidTime, mut steps: Local<Option<Vec<(f32, String)>>>, mut line: ResMut<ChatLine>) {
    let steps = steps.get_or_insert_with(|| {
        let Ok(v) = std::env::var("NVF_PLAY_TEST_CHAT") else { return Vec::new() };
        match crate::test_aid::timed(&v) {
            Ok(list) => list.into_iter().map(|(t, s)| (t, s.to_string())).collect(),
            Err(e) => {
                warn!("test aid NVF_PLAY_TEST_CHAT: {e}");
                Vec::new()
            }
        }
    });
    let Some(now) = time.world_secs() else { return };
    while steps.first().is_some_and(|(t, _)| *t <= now) {
        let (_, step) = steps.remove(0);
        info!("test aid NVF_PLAY_TEST_CHAT: {step}");
        match step.split_once('=') {
            Some(("say", text)) => line.sent.push((text.to_string(), None, None)),
            // `whisper=<player id>=<text>`: a whisper to that player.
            Some(("whisper", rest)) => match rest.split_once('=').and_then(|(to, text)| Some((to.trim().parse::<u8>().ok()?, text))) {
                Some((to, text)) => line.sent.push((text.to_string(), Some(to), None)),
                None => warn!("test aid NVF_PLAY_TEST_CHAT: {step:?}: expected whisper=<player id>=<text>"),
            },
            Some(("type", text)) => {
                line.open = true;
                line.text = text.to_string();
            }
            _ if step == "close" => line.close(),
            _ => warn!("test aid NVF_PLAY_TEST_CHAT: {step:?} is not a step (say=, whisper=, type=, close)"),
        }
    }
}

/// The players a message reaches as the host sees the room: every player that negotiated chat.
fn room_of(tables: &crate::coop_tables::Tables, own: Option<(u32, [f32; 3])>) -> Room {
    if !tables.chat {
        return Room::default();
    }
    let mut players = tables.chat_peers.clone();
    players.sort_unstable();
    players.dedup();
    let mut spots = tables.chat_spots.clone();
    if let Some((me, spot)) = tables.me.zip(own) {
        spots.insert(me, spot);
    }
    Room { players, spots }
}

/// The chat log's file for a day: `<home>/logs/chat-YYYY-MM-DD.txt` [design, #6648: one
/// file a day, never deleted].
pub fn log_path(home: &std::path::Path, date: &str) -> std::path::PathBuf {
    home.join("logs").join(format!("chat-{date}.txt"))
}

/// One message as the log writes it: the time, then the sender and how this player got it,
/// then the text, on one line (the text is cleaned already: no line break can be in it).
/// `[21:04:09] Ann: hello`, `[21:04:12] Ann (whisper to Bo): psst`,
/// `[21:04:15] Ann (overheard, whisper to Bo): psst`.
pub fn log_line(time: &str, from: &str, kind: Kind, other: &str, text: &str) -> String {
    let on_one_line = |c: char| dropped(c) || matches!(c, '\u{2028}' | '\u{2029}');
    let name = |s: &str| s.replace(on_one_line, " ").replace([':', '(', ')'], "_");
    let from = name(from);
    let other = name(other);
    let text = text.replace(on_one_line, " ");
    match kind {
        Kind::Public => format!("[{time}] {from}: {text}"),
        Kind::Whisper => format!("[{time}] {from} (whisper to {other}): {text}"),
        Kind::Overheard => format!("[{time}] {from} (overheard, whisper to {other}): {text}"),
    }
}

/// Add `line` to the log of `date` under `home`, making the folder and file as needed.
pub fn append_log(home: &std::path::Path, date: &str, line: &str) -> std::io::Result<()> {
    use std::io::Write;
    if date.len() != 10 || !date.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
        || line.contains(|c: char| dropped(c) || matches!(c, '\u{2028}' | '\u{2029}'))
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid chat log entry"));
    }
    let path = log_path(home, date);
    fnv_install::guard_write(&path, None).map_err(std::io::Error::other)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(format!("{line}\n").as_bytes())
}

/// The time and date now, on this computer's clock (UTC when its zone can't be read): the log's
/// line time ("21:04:09") and its file's day ("2026-12-12").
fn local_now() -> (String, String) {
    let zone = jiff::tz::TimeZone::try_system().unwrap_or_else(|_| jiff::tz::TimeZone::unknown());
    let now = jiff::Timestamp::now().to_zoned_datetime(zone);
    (now.strftime("%H:%M:%S").to_string(), now.strftime("%Y-%m-%d").to_string())
}

fn log_sender(id: u8, tables: &crate::coop_tables::Tables, roster: &HashMap<u8, String>) -> String {
    tables.names.get(&id).or_else(|| roster.get(&id)).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| tables.name(id))
}

/// Apply each reliable roster in stream order. Only earlier parts are queued here.
pub fn install_roster(t: &mut crate::coop_tables::Tables, keys: nvf_coop::net::ChatRoster) {
    let changed = |id: u8| t.whisper_keys.get(&id) != keys.get(&id);
    // The chat update clears earlier frames' private assemblies before taking this batch.
    t.chat_resets.extend(t.whisper_keys.keys().copied().filter(|&id| changed(id)));
    t.actions_in.retain(|(_, _, game, blob)| {
        *game != crate::coop_tables::game::CHAT || !Part::decode(blob).is_some_and(|p| {
            p.kind != Kind::Public && (changed(p.sender) || changed(p.other))
        })
    });
    t.whisper_keys = keys;
}

/// Host-only public parts admitted before a slot was vacated.
#[derive(Debug)]
pub struct Departure {
    pub id: u8,
    pub name: String,
    pub parts: Vec<Vec<u8>>,
}

// Public chat and roster changes travel independently. Carry the author with
// each public delivery, stripping the envelope for older links in the pump.
fn named_public(address: u64, name: &str, blob: &[u8]) -> Vec<u8> {
    let mut w = crate::coop_tables::W(vec![253]);
    w.0.extend_from_slice(&address.to_le_bytes());
    w.str(&nvf_coop::guard::clean_name(name));
    w.0.extend_from_slice(blob);
    w.0
}

pub fn public_body(blob: &[u8]) -> (Option<(u64, &str)>, &[u8]) {
    let Some(rest) = blob.strip_prefix(&[253]) else { return (None, blob) };
    let Some((address, rest)) = rest.split_first_chunk::<8>() else { return (None, blob) };
    let mut r = crate::coop_tables::R(rest);
    let Some(name) = r.bytes().and_then(|b| std::str::from_utf8(b).ok()) else { return (None, blob) };
    if r.0.first() != Some(&(Kind::Public as u8)) || nvf_coop::guard::clean_name(name) != name {
        return (None, blob);
    }
    (Some((u64::from_le_bytes(*address), name)), r.0)
}

/// What this player saw goes into the day's chat log under the NVForever home ([`log_path`]);
/// a log that cannot be written is said once in the game's log and the game goes on.
fn log_seen(m: &Message, names: &(String, String), failed: &mut bool) {
    if cfg!(test) {
        return; // App tests must never append to the player's real log.
    }
    let Some(home) = fnv_install::EngineHome::default_root() else { return };
    let (time, date) = local_now();
    let line = log_line(&time, &names.0, m.kind, &names.1, &m.text);
    match append_log(&home, &date, &line) {
        Ok(()) => *failed = false,
        Err(e) if !*failed => {
            warn!("co-op chat: the chat log for {date} cannot be written: {e}");
            *failed = true;
        }
        Err(_) => {}
    }
}

type ChatLocation<'w> = (Option<Res<'w, crate::Location>>, Option<Res<'w, crate::player::Player>>, Option<Res<'w, State<crate::PlayState>>>);

fn see(chat: &mut Chat, blob: &[u8], now: f64, tables: &crate::coop_tables::Tables, roster: &HashMap<u8, String>, failed: &mut bool) {
    let (author, body) = public_body(blob);
    let Some(part) = Part::decode(body) else { return };
    let private = part.kind != Kind::Public && !tables.host && !tables.whisper_keys.is_empty();
    if private {
        // A departure or name update can overtake this reliable delivery.
        for id in [part.sender, part.other] {
            let Some((_, name)) = tables.whisper_keys.get(&id) else { return };
            // Our own name can hold what the wire's copy of it does not.
            if tables.me != Some(id) && tables.names.get(&id) != Some(name) {
                return;
            }
        }
    }
    let name = |id| {
        if private {
            tables.whisper_keys[&id].1.clone()
        } else {
            author.map_or_else(|| log_sender(id, tables, roster), |(_, name)| name.to_owned())
        }
    };
    if let Some(m) = chat.receive_named(part, now, name) {
        let names = chat.history_names.last().expect("just received");
        let retired = author.is_some_and(|(key, _)| tables.whisper_keys.get(&m.from).map(|p| p.0) != Some(key));
        if m.kind == Kind::Public && (retired || !tables.names.contains_key(&m.from) || tables.name(m.from) != names.0) {
            chat.bubbles.remove(&m.from);
        }
        info!("co-op chat: a message from player {} ({} characters)", m.from as u32 + 1, m.text.chars().count());
        log_seen(&m, names, failed);
    }
}

fn forget_sender(id: u8, host: &mut HostChat, chat: &mut Chat) {
    host.assembler.partial.remove(&id);
    host.spam.budget.remove(&id);
    // A guest's public parts all come from one ordered host stream. A separate
    // departure packet can overtake the tail. A new part zero replaces the old one.
    chat.bubbles.remove(&id);
}

/// Each frame in a session: this player's lines out, the others' messages in; on the host,
/// every message checked, cut and sent on to whoever negotiated chat (module notes).
#[allow(clippy::too_many_arguments)]
fn net(
    tables: Option<ResMut<crate::coop_tables::Tables>>,
    mut chat: ResMut<Chat>,
    mut host: ResMut<HostSide>,
    mut line: ResMut<ChatLine>,
    lobby: Option<Res<crate::lobby_settings::LobbySettings>>,
    real: Res<Time<Real>>,
    (loc, player, state): ChatLocation,
    mut log_failed: Local<bool>,
    mut was_active: Local<bool>,
    mut roster: Local<HashMap<u8, String>>,
) {
    let active = tables.as_deref().is_some_and(|t| t.on && t.chat);
    let active_before = std::mem::replace(&mut *was_active, active);
    if !active {
        let had_chat = !chat.is_empty();
        if active_before || had_chat {
            roster.clear();
            chat.clear();
            if tables.as_deref().is_some_and(|t| t.on) {
                info!("co-op chat: chat unnegotiated, chat cleared");
            } else {
                info!("co-op chat: session over, chat cleared");
            }
        }
        if active_before || !host.0.is_empty() {
            host.0 = HostChat::default();
        }
        if line.has_pending() {
            line.clear_pending();
        }
        if let Some(mut tables) = tables.filter(|t| t.on && t.actions_in.iter().any(|(_, _, g, _)| *g == crate::coop_tables::game::CHAT)) {
            let _ = tables.take_actions(crate::coop_tables::game::CHAT);
        }
        return;
    }
    let Some(mut tables) = tables else { return };
    let now = real.elapsed_secs_f64();
    let limit = lobby.as_deref().map_or(LIMIT_DEFAULT as u32, |l| l.number("chat-limit")) as usize;
    if tables.chat_stream_reset {
        tables.chat_stream_reset = false;
        chat.inbound = Assembler::default();
    }
    if !tables.chat_departures.is_empty() {
        let mut room = room_of(&tables, None);
        // Only the remaining players get the goodbye, never the replacement.
        room.players.retain(|id| !tables.chat_resets.contains(id));
        for old in std::mem::take(&mut tables.chat_departures) {
            for part in old.parts {
                for d in host.0.take_queued(old.id, &part, now, limit, &room, true) {
                    for b in d.blobs {
                        let blob = named_public(0, &old.name, &b);
                        if Some(d.to) == tables.me {
                            see(&mut chat, &blob, now, &tables, &roster, &mut log_failed);
                        } else {
                            tables.send(d.to.into(), crate::coop_tables::game::CHAT, blob);
                        }
                    }
                }
            }
            forget_sender(old.id, &mut host.0, &mut chat);
        }
    }
    let mut reset = std::collections::BTreeSet::new();
    let changed = *roster != tables.names;
    if !tables.chat_resets.is_empty() || changed {
        reset = std::mem::take(&mut tables.chat_resets);
        for (&id, old) in roster.iter() {
            if tables.names.get(&id) != Some(old) {
                reset.insert(id);
            }
        }
        for &id in &reset {
            host.0.assembler.forget_whispers(id);
            chat.inbound.forget_whispers(id);
            // A replacement must never finish the previous occupant's message.
            if tables.names.contains_key(&id) {
                forget_sender(id, &mut host.0, &mut chat);
            }
            if line.to == Some(id) || line.ask_whisper.as_ref().is_some_and(|p| p.0 == id) {
                line.close();
            }
            line.sent.retain(|(_, to, _)| *to != Some(id));
        }
    }
    if line.limit != limit {
        info!("co-op chat: the host's limit is {limit} characters");
        line.limit = limit;
    }
    let me = tables.me;
    let incoming = if tables.actions_in.iter().any(|(_, _, g, _)| *g == crate::coop_tables::game::CHAT) {
        tables.take_actions(crate::coop_tables::game::CHAT)
    } else {
        Vec::new()
    };
    let own = loc.as_deref().zip(player.as_deref())
        .filter(|_| state.as_deref().is_none_or(|s| *s.get() != crate::PlayState::Loading))
        .map(|(l, p)| (l.interior.unwrap_or(l.world), p.feet));
    let room = if tables.host && (!line.sent.is_empty() || !incoming.is_empty()) {
        room_of(&tables, own)
    } else {
        Room::default()
    };
    let mut deliveries = Vec::new();
    if !line.sent.is_empty() {
        for (text, to, label) in std::mem::take(&mut line.sent) {
            if to.is_some_and(|id| !tables.can_whisper(id)) {
                continue;
            }
            if let Some((id, expected)) = to.zip(label) {
                if tables.name(id) != expected {
                    continue;
                }
            }
            let kind = if to.is_some() { Kind::Whisper } else { Kind::Public };
            let parts = chat.say(&text, kind, to, limit);
            info!("co-op chat: sent a message ({} characters)", text.chars().count().min(limit));
            for (table, blob) in parts {
                if tables.host {
                    deliveries.extend(host.0.take(me.unwrap_or(0), &blob, now, limit, &room));
                } else {
                    tables.send(table, crate::coop_tables::game::CHAT, blob);
                }
            }
        }
    }
    for (from, _, blob) in incoming {
        if tables.host {
            deliveries.extend(host.0.take_queued(from, &blob, now, limit, &room, reset.contains(&from)));
        } else {
            see(&mut chat, &blob, now, &tables, &roster, &mut log_failed);
        }
    }
    for d in deliveries {
        if Some(d.to) == me {
            for b in &d.blobs {
                see(&mut chat, b, now, &tables, &roster, &mut log_failed);
            }
        } else {
            for b in d.blobs {
                let b = if d.kind == Kind::Public {
                    let key = tables.whisper_keys.get(&d.from).map_or(0, |p| p.0);
                    named_public(key, &log_sender(d.from, &tables, &roster), &b)
                } else {
                    b
                };
                tables.send(d.to as u32, crate::coop_tables::game::CHAT, b);
            }
        }
    }
    // Keep the leaver's public parts, budget and name through this frame's deliveries.
    for id in reset {
        if !tables.names.contains_key(&id) {
            forget_sender(id, &mut host.0, &mut chat);
        }
    }
    if changed {
        roster.clone_from(&tables.names);
    }
    if chat.has_expired_bubbles(now) {
        chat.expire(now);
    }
}

/// A message as the chat's lists show it, the players named by `name`: "Ann: text", a
/// whisper "Ann (whisper to Bo): text", one overheard "Ann (overheard, to Bo): text".
pub fn shown_text(m: &Message, name: &dyn Fn(u8) -> String) -> String {
    let template = match m.kind {
        Kind::Public => return format!("{}: {}", name(m.from), m.text),
        Kind::Whisper => fnv_util::words::tr("{from} (whisper to {to}): {text}"),
        Kind::Overheard => fnv_util::words::tr("{from} (overheard, to {to}): {text}"),
    };
    // Only the translated template has placeholders. Inserted names are literal.
    let mut out = String::new();
    for piece in template.split_inclusive('}') {
        if let Some(head) = piece.strip_suffix("{from}") {
            out.push_str(head);
            out.push_str(&name(m.from));
        } else if let Some(head) = piece.strip_suffix("{to}") {
            out.push_str(head);
            out.push_str(&name(m.other));
        } else if let Some(head) = piece.strip_suffix("{text}") {
            out.push_str(head);
            out.push_str(&m.text);
        } else {
            out.push_str(piece);
        }
    }
    out
}

/// The chat line's root on the screen.
#[derive(Component)]
struct LineRoot;

/// The chat line at the screen's foot while it is open: the last few messages over it, then
/// "Say:" and what is typed, with a cursor, in the HUD's colour on a dark band [design].
fn draw_line(
    mut commands: Commands,
    line: Res<ChatLine>,
    chat: Res<Chat>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    (data, formats, mut images): FontParams,
    mut face: Local<Option<crate::interface::Face>>,
    mut last: Local<Option<(Vec<String>, Entity)>>,
) {
    use crate::interface::{amber, at, face as make_face, plain_font, set_line, FONT_FILES};
    // On the Pip-Boy's Social tab its pane draws the line (`crate::pipboy::data`).
    let want: Option<Vec<String>> = (line.open && !line.in_pipboy).then(|| {
        let mut rows = chat.recent_lines(LINE_HISTORY);
        rows.push(format!("{} {}_", fnv_util::words::tr("Say:"), line.text));
        rows
    });
    if last.as_ref().map(|(r, _)| r) == want.as_ref() {
        return;
    }
    if let Some((_, e)) = last.take() {
        commands.entity(e).despawn();
    }
    let (Some(rows), Ok(window)) = (want, windows.single()) else { return };
    if face.is_none() {
        let bc = crate::interface::bc_supported(formats.as_deref());
        *face = Some(make_face(FONT_FILES[2], plain_font(20.0, 10.0), data.as_deref(), &mut images, bc));
    }
    let Some(face) = face.as_ref() else { return };
    let size = window.size();
    let width = (size.x * 0.45).max(BUBBLE_WIDTH);
    let line_h = face.font.size.max(16.0);
    let base = crate::interface::line_base(face);
    // Each row wrapped to the band's width; the typed line's end (the cursor) stays in view.
    let mut drawn: Vec<fnv_font::Line> = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let mut ls = face.font.lines(r, Some(width - 2.0 * BUBBLE_PAD));
        if i + 1 == rows.len() && ls.len() > 3 {
            ls.drain(..ls.len() - 3);
        }
        drawn.extend(ls);
    }
    let h = drawn.len() as f32 * line_h + 2.0 * BUBBLE_PAD;
    let (left, top) = (size.x * 0.03, size.y * 0.66 - h);
    let root = commands
        .spawn((LineRoot, crate::safe_zone::SafeZoneIgnore, at(left, top, width, h), BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)), GlobalZIndex(4)))
        .with_children(|p| {
            for (i, l) in drawn.iter().enumerate() {
                set_line(p, face, l, BUBBLE_PAD, BUBBLE_PAD + i as f32 * line_h + base, amber(255.0));
            }
        })
        .id();
    *last = Some((rows, root));
}

#[cfg(test)]
mod tests {

    fn social_pip() -> crate::pipboy::PipBoy {
        let mut p = crate::pipboy::PipBoy::default();
        p.phase = crate::pipboy::Phase::Up;
        p.page = crate::pipboy::Page::Data;
        p.social = true;
        p.tabs[crate::pipboy::Page::Data.index()] = crate::pipboy::Page::SOCIAL_TAB;
        p
    }

    /// The Chat key only reaches the Social tab when nothing sits over the Pip-Boy.
    #[test]
    fn social_tab_gives_way_to_pause_and_message_boxes() {
        let p = social_pip();
        assert!(social_tab_live(&p, false, false));
        assert!(!social_tab_live(&p, true, false), "the pause menu is over the tab");
        assert!(!social_tab_live(&p, false, true), "a message box is over the tab");
    }
    use super::*;

    /// `blob` as the host sends it on: its sender written in.
    fn from(sender: u8, blob: &[u8]) -> Vec<u8> {
        Part { sender, ..Part::decode(blob).unwrap() }.encode()
    }

    fn room() -> Room {
        Room { players: vec![0, 1, 2], spots: HashMap::new() }
    }

    #[test]
    fn sanitizing_drops_controls_and_invisible_reordering_characters() {
        assert_eq!(sanitize("hi\u{0}\u{7}there", 100), "hithere");
        assert_eq!(sanitize("a\nb\r\nc\td", 100), "a b c d", "line breaks and tabs are a space");
        assert_eq!(sanitize("evil\u{202E}txt.exe", 100), "eviltxt.exe", "a bidirectional override is dropped");
        assert_eq!(sanitize("a\u{200B}b\u{FEFF}c\u{2066}d", 100), "abcd");
        assert_eq!(sanitize("   a    b   ", 100), "a b", "runs of spaces and the ends");
        assert_eq!(sanitize("\u{1B}[31mred\u{1B}[0m", 100), "[31mred[0m", "an escape sequence is only plain text once its control is gone");
        assert_eq!(sanitize("", 10), "");
        assert_eq!(sanitize("\n\n \t", 10), "");
    }

    #[test]
    fn sanitizing_leaves_markup_and_commands_as_plain_text() {
        for s in ["<b>bold</b>", "{player}", "%s %n", "/kick 2", "coc Goodsprings", "$(rm -rf)", "[color=red]x[/color]"] {
            assert_eq!(sanitize(s, 100), s, "{s}");
        }
    }

    #[test]
    fn sanitizing_cuts_at_the_limit_in_characters() {
        assert_eq!(sanitize("abcdefghij", 4), "abcd");
        assert_eq!(sanitize("ab  cdef", 3), "ab", "the cut does not leave a trailing space");
        assert_eq!(sanitize("abc", 0), "");
        let long = "x".repeat(50_000);
        assert_eq!(sanitize(&long, LIMIT_MAX).chars().count(), LIMIT_MAX);
        // Characters, not bytes: an accented letter counts once.
        assert_eq!(sanitize("\u{e9}\u{e9}\u{e9}", 2).chars().count(), 2);
    }

    #[test]
    fn a_part_comes_back_whole_and_a_bad_one_does_not_parse() {
        let p = Part { kind: Kind::Whisper, other: 3, sender: 1, id: 513, index: 1, count: 2, text: b"hello".to_vec() };
        assert_eq!(Part::decode(&p.encode()), Some(p.clone()));
        assert_eq!(Part::decode(&p.encode()[..HEAD - 1]), None, "cut short");
        let mut bad = p.encode();
        bad[0] = 9;
        assert_eq!(Part::decode(&bad), None, "no such kind");
        for (index, count) in [(0u8, 0u8), (2, 2), (5, 1), (0, MAX_PARTS as u8 + 1)] {
            let q = Part { index, count, ..p.clone() };
            assert_eq!(Part::decode(&q.encode()), None, "index {index} of {count}");
        }
        let big = Part { text: vec![b'a'; PART_BYTES + 1], ..p };
        assert_eq!(Part::decode(&big.encode()), None, "text over a part");
        const { assert!(MAX_PARTS * PART_BYTES >= WIRE_TEXT_MAX && MAX_PARTS < 256) };
        assert!(HEAD + PART_BYTES <= nvf_coop_blob_max());
    }

    /// `nvf_coop::action::BLOB_MAX` (that crate is not a dependency of this one).
    fn nvf_coop_blob_max() -> usize {
        1024
    }

    #[test]
    fn a_long_message_splits_at_characters_and_puts_itself_back_together() {
        // A multi-byte letter straddling the cut must not be split.
        let text: String = std::iter::repeat_n('\u{e9}', 1000).collect();
        let blobs = split(&text, Kind::Public, NO_ONE, NO_ONE, 7);
        assert!(blobs.len() > 1);
        assert!(blobs.iter().all(|b| b.len() <= HEAD + PART_BYTES));
        let mut asm = Assembler::default();
        let mut done = None;
        for (i, b) in blobs.iter().enumerate() {
            let m = asm.push(4, Part::decode(b).unwrap(), i as f64);
            assert_eq!(m.is_some(), i + 1 == blobs.len());
            done = m.or(done);
        }
        assert_eq!(done.unwrap().text, text);
        assert_eq!(split("", Kind::Public, NO_ONE, NO_ONE, 1).len(), 1);
    }

    #[test]
    fn parts_out_of_order_or_mixed_up_drop_the_message() {
        let blobs = split(&"y".repeat(2000), Kind::Public, NO_ONE, NO_ONE, 1);
        assert_eq!(blobs.len(), 3);
        let part = |i: usize| Part::decode(&blobs[i]).unwrap();
        let mut asm = Assembler::default();
        assert!(asm.push(1, part(0), 0.0).is_none());
        assert!(asm.push(1, part(2), 0.1).is_none(), "skipped a part: dropped");
        assert!(asm.push(1, part(1), 0.2).is_none(), "and the rest of it goes with it");
        // Another sender's parts are its own.
        let mut asm = Assembler::default();
        assert!(asm.push(1, part(0), 0.0).is_none());
        assert!(asm.push(2, part(1), 0.1).is_none(), "player 2 never began this message");
        assert!(asm.push(1, part(1), 0.2).is_none());
        assert!(asm.push(1, part(2), 0.3).is_some(), "player 1's message was not disturbed");
        // A message left half sent times out.
        let mut asm = Assembler::default();
        assert!(asm.push(1, part(0), 0.0).is_none());
        assert!(asm.push(1, part(1), PARTIAL_SECS + 1.0).is_none());
    }

    #[test]
    fn the_wire_cap_bounds_what_a_peer_can_make_the_host_hold() {
        // A message claiming the most parts, each full, is held to WIRE_TEXT_MAX.
        let mut asm = Assembler::default();
        let mut got = None;
        for i in 0..MAX_PARTS {
            let p = Part { kind: Kind::Public, other: NO_ONE, sender: 1, id: 1, index: i as u8, count: MAX_PARTS as u8, text: vec![b'z'; PART_BYTES] };
            got = asm.push(1, p, i as f64 * 0.01).or(got);
        }
        assert!(got.is_none_or(|m| m.text.len() <= WIRE_TEXT_MAX), "never more than the cap");
        const { assert!(MAX_PARTS * PART_BYTES - WIRE_TEXT_MAX < PART_BYTES) };
    }

    #[test]
    fn the_host_cuts_a_message_at_its_limit_and_sends_it_to_everyone_the_sender_included() {
        let mut host = HostChat::default();
        let blob = split(&"a".repeat(40), Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        let out = host.take(1, &blob, 0.0, 25, &room());
        assert_eq!(out.iter().map(|d| d.to).collect::<Vec<_>>(), [0, 1, 2]);
        let mut chat = Chat::default();
        for d in &out {
            assert_eq!((d.from, d.kind), (1, Kind::Public));
            let m = chat.receive(&d.blobs[0], 0.0).unwrap();
            assert_eq!(m.text.chars().count(), 25, "cut at the host's limit");
        }
        // The limit is held to the row's range whatever the caller passes.
        let mut host = HostChat::default();
        let blob = split(&"a".repeat(40), Kind::Public, NO_ONE, NO_ONE, 2).remove(0);
        let out = host.take(1, &blob, 0.0, 0, &room());
        let m = Part::decode(&out[0].blobs[0]).unwrap();
        assert_eq!(m.text.len(), LIMIT_MIN, "a limit of 0 counts as the least");
    }

    #[test]
    fn the_host_cleans_what_a_guest_sent_and_refuses_what_only_it_may_make() {
        let mut host = HostChat::default();
        let evil = split("hi\u{202E}\u{7}\nthere", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        let out = host.take(2, &evil, 0.0, 256, &room());
        let m = Part::decode(&out[0].blobs[0]).unwrap();
        assert_eq!(m.text, b"hi there");
        let overheard = Part { kind: Kind::Overheard, other: 1, sender: 2, id: 1, index: 0, count: 1, text: b"x".to_vec() }.encode();
        assert!(host.take(2, &overheard, 1.0, 256, &room()).is_empty(), "a guest cannot make an overheard whisper");
        assert!(!guest_blob_ok(&overheard));
        assert!(guest_blob_ok(&evil));
        assert!(!guest_blob_ok(&[1, 2, 3]));
        let blank = split("   \u{7}  ", Kind::Public, NO_ONE, NO_ONE, 2).remove(0);
        assert!(host.take(2, &blank, 2.0, 256, &room()).is_empty(), "nothing left of it: nothing sent");
    }

    #[test]
    fn a_flooding_sender_is_dropped_by_the_host_and_budgets_are_each_players_own() {
        let mut host = HostChat::default();
        let msg = |id: u16| split("hey", Kind::Public, NO_ONE, NO_ONE, id).remove(0);
        let sent = (0..10u16).filter(|&i| !host.take(1, &msg(i), 0.0, 256, &room()).is_empty()).count();
        assert_eq!(sent, SPAM_BURST as usize, "the burst, then none");
        assert!(!host.take(2, &msg(1), 0.0, 256, &room()).is_empty(), "another player has its own budget");
        assert!(!host.take(1, &msg(99), SPAM_REFILL_SECS as f64 + 0.01, 256, &room()).is_empty(), "one more after the refill time");
    }

    #[test]
    fn a_whisper_reaches_its_target_and_its_sender_only_while_nobody_is_near() {
        let mut host = HostChat::default();
        let blob = split("psst", Kind::Whisper, 2, NO_ONE, 1).remove(0);
        let out = host.take(1, &blob, 0.0, 256, &room());
        assert_eq!(out.iter().map(|d| (d.to, d.kind)).collect::<Vec<_>>(), [(2, Kind::Whisper), (1, Kind::Whisper)]);
        // To oneself, or to nobody in the session: dropped.
        let me = split("psst", Kind::Whisper, 1, NO_ONE, 2).remove(0);
        assert!(host.take(1, &me, 1.0, 256, &room()).is_empty());
        let nobody = split("psst", Kind::Whisper, 9, NO_ONE, 3).remove(0);
        assert!(host.take(1, &nobody, 2.0, 256, &room()).is_empty());
    }

    #[test]
    fn a_player_near_the_sender_hears_a_whisper_marked_as_overheard() {
        let mut host = HostChat::default();
        let room = Room { players: vec![0, 1, 2, 3], spots: [(0, (7, [0.0; 3])), (1, (7, [0.0; 3])), (2, (7, [0.0; 3]))].into() };
        let blob = split("psst", Kind::Whisper, 2, NO_ONE, 1).remove(0);
        let out = host.take(1, &blob, 0.0, 256, &room);
        let by = |to| out.iter().find(|d| d.to == to).map(|d| (d.kind, d.other));
        assert_eq!(by(2), Some((Kind::Whisper, 2)), "the target");
        assert_eq!(by(1), Some((Kind::Whisper, 2)), "the sender's own copy");
        assert_eq!(by(0), Some((Kind::Overheard, 2)), "a player standing near");
        assert_eq!(by(3), None, "a player far away hears nothing");
        assert_eq!(out.len(), 3, "the sender and the target are not sent a second, overheard copy");
    }

    #[test]
    fn a_public_message_shows_over_its_sender_for_a_time_and_a_whisper_does_not() {
        let mut chat = Chat::default();
        let parts = chat.say("hello there", Kind::Public, None, 256);
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].0, crate::coop_tables::game::EVERYONE);
        chat.receive(&from(3, &parts[0].1), 10.0).unwrap();
        assert_eq!(chat.bubble(3, 11.0), Some("hello there"));
        assert_eq!(chat.bubble(3, 10.0 + bubble_seconds(11) as f64 + 0.1), None, "gone after its time");
        assert_eq!(chat.bubble(1, 11.0), None, "another player's is its own");
        let w = chat.say("secret", Kind::Whisper, Some(2), 256);
        assert_eq!(w[0].0, 2, "a whisper's table is its target");
        chat.receive(&from(3, &w[0].1), 20.0).unwrap();
        assert_eq!(chat.bubble(3, 20.5), None, "a whisper is not shown over a head");
        assert!(chat.say("   ", Kind::Public, None, 256).is_empty());
        assert!(chat.receive(&parts[0].1, 30.0).is_none(), "a part with no sender written in is not taken");
        chat.expire(1000.0);
        assert!(chat.bubbles.is_empty());
    }

    #[test]
    fn a_receiving_game_cleans_again_whatever_the_host_sent() {
        let mut chat = Chat::default();
        let blob = Part { kind: Kind::Public, other: NO_ONE, sender: 0, id: 1, index: 0, count: 1, text: "ok\u{202E}\u{1B}!".as_bytes().to_vec() }.encode();
        assert_eq!(chat.receive(&blob, 0.0).unwrap().text, "ok!");
        let nothing = Part { kind: Kind::Public, other: NO_ONE, sender: 0, id: 2, index: 0, count: 1, text: vec![7, 7] }.encode();
        assert!(chat.receive(&nothing, 0.0).is_none());
    }

    #[test]
    fn a_bubble_lasts_longer_for_a_longer_message_up_to_a_limit() {
        assert!(bubble_seconds(1) > 3.0);
        assert!(bubble_seconds(100) > bubble_seconds(10));
        assert_eq!(bubble_seconds(10_000), 12.0);
    }

    fn fixed(s: &str) -> f32 {
        s.chars().count() as f32 * 10.0
    }

    #[test]
    fn text_wraps_at_the_width_and_ends_in_dots_when_too_long() {
        assert_eq!(wrap("hello world", 1000.0, 6, &fixed), ["hello world"]);
        assert_eq!(wrap("hello brave new world", 100.0, 6, &fixed), ["hello", "brave new", "world"]);
        assert_eq!(wrap("abcdefghijkl", 50.0, 6, &fixed), ["abcde", "fghij", "kl"], "a word wider than a line is cut");
        let lines = wrap("one two three four five six seven eight nine ten", 60.0, 3, &fixed);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with("..."), "{lines:?}");
        assert!(lines.iter().all(|l| fixed(l) <= 60.0));
        assert!(wrap("", 100.0, 6, &fixed).is_empty());
        assert!(wrap("x", 0.0, 6, &fixed).len() <= 6, "a width of nothing still ends");
    }

    #[test]
    fn the_name_tag_stands_above_the_bubble_by_its_height() {
        assert_eq!(tag_lift(0, 20.0), 0.0, "no bubble: the tag stays where it is");
        assert_eq!(tag_lift(1, 20.0), 20.0 + 2.0 * BUBBLE_PAD);
        assert_eq!(tag_lift(3, 20.0), 60.0 + 2.0 * BUBBLE_PAD);
        assert!(tag_lift(BUBBLE_LINES, 20.0) > tag_lift(2, 20.0), "more lines, higher");
    }

    // ---- the game's side, as an app ------------------------------------------------------

    use crate::coop_tables::{game, Tables};
    use bevy::input::keyboard::{Key, KeyboardInput};
    use bevy::input::ButtonState;

    fn net_app(host: bool, me: u8) -> App {
        let mut app = App::new();
        app.init_resource::<Time<Real>>().init_resource::<Chat>().init_resource::<ChatLine>().init_resource::<HostSide>();
        let names = [(0u8, "Host".to_string()), (1, "Ann".to_string()), (2, "Bo".to_string())].into_iter().collect();
        app.insert_resource(Tables { on: true, me: Some(me), host, names, chat: true, chat_peers: vec![0, 1, 2], ..Default::default() });
        app.world_mut().resource_mut::<Tables>().whisper_keys = [
            (0, (10, "Host".into())), (1, (11, "Ann".into())), (2, (12, "Bo".into())),
        ].into();
        app.add_systems(Update, net);
        app
    }

    #[test]
    fn the_host_sends_each_other_player_its_own_copy_and_keeps_its_own() {
        let mut app = net_app(true, 0);
        let blob = split("hello", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, game::EVERYONE, game::CHAT, blob));
        app.update();
        let out = std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out);
        let to: Vec<u32> = out.iter().map(|(t, _, _)| *t).collect();
        assert_eq!(to, [1, 2], "each guest by its id, the sender included; the host's own copy is not sent");
        for (_, g, b) in &out {
            assert_eq!(*g, game::CHAT);
            assert_eq!(Part::decode(public_body(b).1).unwrap().sender, 1, "the sender as the host stamped it");
        }
        let chat = app.world().resource::<Chat>();
        assert_eq!(chat.history().len(), 1);
        assert_eq!(chat.bubble(1, 0.5), Some("hello"), "over the sender's stand-in on the host");
    }

    #[test]
    fn the_host_relays_a_queued_goodbye_after_the_sender_leaves() {
        let mut app = net_app(true, 0);
        {
            let mut t = app.world_mut().resource_mut::<Tables>();
            t.names.remove(&1);
            t.chat_peers.retain(|&id| id != 1);
            t.chat_resets.insert(1);
            let public = split("bye", Kind::Public, NO_ONE, NO_ONE, 1).remove(0);
            t.actions_in.push((1, game::EVERYONE, game::CHAT, public));
            t.actions_in.push((1, 2, game::CHAT, split("x", Kind::Whisper, 2, NO_ONE, 2).remove(0)));
        }
        app.update();
        let out = &app.world().resource::<Tables>().actions_out;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 2);
        assert_eq!(Part::decode(public_body(&out[0].2).1).unwrap().text, b"bye");
        assert_eq!(app.world().resource::<Chat>().history()[0].text, "bye");
    }

    #[test]
    fn a_public_goodbye_can_start_a_frame_before_departure() {
        let mut app = net_app(true, 0);
        let roster = app.world().resource::<Tables>().names.clone();
        let parts = split(&format!("start{}end", " ".repeat(PART_BYTES)), Kind::Public, NO_ONE, NO_ONE, 7);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, game::EVERYONE, game::CHAT, parts[0].clone()));
        app.update();
        assert!(app.world().resource::<Chat>().history().is_empty());
        {
            let mut t = app.world_mut().resource_mut::<Tables>();
            t.names.remove(&1);
            t.chat_peers.retain(|&id| id != 1);
            t.chat_resets.insert(1);
            t.actions_in.push((1, game::EVERYONE, game::CHAT, parts[1].clone()));
            t.actions_in.push((1, game::EVERYONE, game::CHAT, parts[0].clone()));
        }
        app.update();
        let tables = app.world().resource::<Tables>();
        assert_eq!(tables.actions_out.len(), 1);
        assert_eq!(tables.actions_out[0].0, 2);
        assert_eq!(Part::decode(public_body(&tables.actions_out[0].2).1).unwrap().text, b"start end");
        let chat = app.world().resource::<Chat>();
        assert_eq!(chat.history().len(), 1);
        assert_eq!(chat.history()[0].text, "start end");
        assert_eq!(chat.recent_lines(1), [format!("{}: start end", roster[&1])]);
        let host = &app.world().resource::<HostSide>().0;
        assert!(host.assembler.is_empty() && host.spam.budget.is_empty());
        assert!(chat.bubble(1, 0.0).is_none());
    }

    #[test]
    fn the_hosts_own_line_goes_to_every_negotiated_guest_from_the_host() {
        let mut app = net_app(true, 0);
        // Guest 2 unpatched (excluded from chat_peers): only guest 1 receives deliveries.
        app.world_mut().resource_mut::<Tables>().chat_peers = vec![0, 1];
        app.world_mut().resource_mut::<ChatLine>().sent.push(("hi all".into(), None, None));
        app.update();
        let out = std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out);
        assert_eq!(out.iter().map(|(t, _, _)| *t).collect::<Vec<_>>(), [1]);
        assert!(out.iter().all(|(_, _, b)| Part::decode(public_body(b).1).unwrap().sender == 0));
        assert_eq!(app.world().resource::<Chat>().history()[0].text, "hi all");
    }

    #[test]
    fn a_guest_sends_its_line_to_the_host_and_takes_what_the_host_sends_back() {
        let mut app = net_app(false, 1);
        app.world_mut().resource_mut::<ChatLine>().sent.push(("  hey  ".into(), None, None));
        app.update();
        let out = std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out);
        assert_eq!(out.len(), 1);
        assert_eq!((out[0].0, out[0].1), (game::EVERYONE, game::CHAT));
        assert!(app.world().resource::<Chat>().history().is_empty(), "nothing shows until the host sends it back");
        let back = from(1, &out[0].2);
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::CHAT, back));
        app.update();
        let chat = app.world().resource::<Chat>();
        assert_eq!(chat.history()[0], Message { from: 1, kind: Kind::Public, other: NO_ONE, text: "hey".into() });
    }

    #[test]
    fn unnegotiated_session_drops_outbound_and_inbound_chat() {
        let mut app = net_app(false, 1);
        app.world_mut().resource_mut::<Tables>().chat = false;
        app.world_mut().resource_mut::<ChatLine>().sent.push(("blocked".into(), None, None));
        let unsolicited = from(0, &split("unsolicited", Kind::Public, NO_ONE, NO_ONE, 1).remove(0));
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::CHAT, unsolicited));
        app.update();
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
        assert!(app.world().resource::<Chat>().history().is_empty());
        assert!(app.world().resource::<ChatLine>().sent.is_empty());
    }

    #[test]
    fn the_session_ending_clears_the_chat() {
        let mut app = net_app(false, 1);
        let blob = from(2, &split("bye", Kind::Public, NO_ONE, NO_ONE, 1).remove(0));
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::CHAT, blob));
        app.update();
        assert!(!app.world().resource::<Chat>().is_empty());
        app.world_mut().resource_mut::<Tables>().on = false;
        app.update();
        assert!(app.world().resource::<Chat>().is_empty());
    }

    #[test]
    fn partial_inbound_with_no_history_is_cleared_on_teardown_and_reconnect() {
        let mut app = net_app(false, 1);
        let parts = split(&"x".repeat(PART_BYTES + 10), Kind::Public, NO_ONE, NO_ONE, 7);
        assert_eq!(parts.len(), 2);
        let p0 = from(2, &parts[0]);
        let p1 = from(2, &parts[1]);
        // Receive only part 0/2: zero visible bubbles/history/received yet.
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::CHAT, p0));
        app.update();
        {
            let chat = app.world().resource::<Chat>();
            assert!(chat.history().is_empty());
            assert!(!chat.is_empty(), "half-received part keeps chat non-empty");
        }
        // Session tears down before part 1/2 arrives, then guest reconnects to a new session.
        app.world_mut().resource_mut::<Tables>().on = false;
        app.update();
        assert!(app.world().resource::<Chat>().is_empty());
        app.world_mut().resource_mut::<Tables>().on = true;
        // Stranded part 1/2 from the old session must not complete.
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 1, game::CHAT, p1));
        app.update();
        assert!(app.world().resource::<Chat>().history().is_empty());
    }

    #[test]
    fn relay_only_host_resets_partials_and_spam_on_teardown_without_visible_history() {
        let mut app = net_app(true, 0);
        // Host only relays whispers between guests 1 and 2 (host has zero visible Chat history).
        let parts = split(&"w".repeat(PART_BYTES + 10), Kind::Whisper, 2, NO_ONE, 5);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, 2, game::CHAT, parts[0].clone()));
        // Guest 2 exhausts its entire spam burst relaying whispers to guest 1.
        for i in 0..(SPAM_BURST as u16) {
            let b = split("spam", Kind::Whisper, 1, NO_ONE, 10 + i).remove(0);
            app.world_mut().resource_mut::<Tables>().actions_in.push((2, 1, game::CHAT, b));
        }
        app.update();
        assert!(app.world().resource::<Chat>().history().is_empty(), "relay-only host kept zero visible history");
        assert!(!app.world().resource::<HostSide>().0.is_empty());
        // Check guest 2's spam budget is now exhausted before teardown.
        let blocked = split("blocked", Kind::Whisper, 1, NO_ONE, 99).remove(0);
        app.world_mut().resource_mut::<Tables>().actions_in.push((2, 1, game::CHAT, blocked));
        app.update();
        assert!(app.world().resource::<Tables>().actions_out.iter().all(|(to, _, b)| !(*to == 1 && Part::decode(b).unwrap().sender == 2 && Part::decode(b).unwrap().text == b"blocked")));

        // Tear down session even though Chat had zero visible history, then start a new lobby.
        app.world_mut().resource_mut::<Tables>().on = false;
        app.update();
        assert!(app.world().resource::<HostSide>().0.is_empty());

        app.world_mut().resource_mut::<Tables>().on = true;
        app.world_mut().resource_mut::<Tables>().actions_in.clear();
        app.world_mut().resource_mut::<Tables>().actions_out.clear();
        // Stranded part 1/2 from previous lobby's guest 1 whisper must not assemble.
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, 2, game::CHAT, parts[1].clone()));
        // Guest 2's fresh spam budget in the new lobby allows sending immediately.
        let fresh = split("fresh", Kind::Whisper, 1, NO_ONE, 100).remove(0);
        app.world_mut().resource_mut::<Tables>().actions_in.push((2, 1, game::CHAT, fresh));
        app.update();
        let out = std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out);
        assert!(out.iter().any(|(to, _, b)| *to == 1 && Part::decode(b).unwrap().text == b"fresh"));
        assert!(!out.iter().any(|(_, _, b)| Part::decode(b).unwrap().sender == 1));
    }

    #[test]
    fn unnegotiated_transition_clears_partials_host_relay_and_unsent_line() {
        let mut app = net_app(true, 0);
        let parts = split(&"p".repeat(PART_BYTES + 10), Kind::Public, NO_ONE, NO_ONE, 3);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, game::EVERYONE, game::CHAT, parts[0].clone()));
        app.update();
        {
            let mut line = app.world_mut().resource_mut::<ChatLine>();
            line.open = true;
            line.text = "draft".into();
            line.sent.push(("queued".into(), None, None));
        }
        // Lose chat negotiation while still in session (`on = true`, `chat = false`).
        app.world_mut().resource_mut::<Tables>().chat = false;
        app.update();
        assert!(app.world().resource::<Chat>().is_empty());
        assert!(app.world().resource::<HostSide>().0.is_empty());
        let line = app.world().resource::<ChatLine>();
        assert!(!line.open && line.text.is_empty() && line.sent.is_empty());
        // Even if chat becomes negotiated again, the stranded part 1/2 must not complete.
        app.world_mut().resource_mut::<Tables>().chat = true;
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, game::EVERYONE, game::CHAT, parts[1].clone()));
        app.update();
        assert!(app.world().resource::<Chat>().history().is_empty());
    }

    #[test]
    fn idle_ticks_do_not_churn_chat_resources() {
        let mut app = net_app(false, 1);
        app.add_message::<KeyboardInput>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::bindings::Bindings>()
            .insert_resource(State::new(crate::PlayState::Playing))
            .add_systems(PreUpdate, type_line);

        let ticks = |world: &World| {
            (
                world.get_resource_ref::<Chat>().unwrap().last_changed(),
                world.get_resource_ref::<HostSide>().unwrap().last_changed(),
                world.get_resource_ref::<ChatLine>().unwrap().last_changed(),
                world.get_resource_ref::<Tables>().unwrap().last_changed(),
            )
        };

        for (phase, on, chat) in [("inactive", false, false), ("unnegotiated", true, false), ("active idle", true, true)] {
            {
                let mut t = app.world_mut().resource_mut::<Tables>();
                t.on = on;
                t.chat = chat;
            }
            app.update();
            let baseline = ticks(app.world());
            for tick in 0..3 {
                app.update();
                assert_eq!(ticks(app.world()), baseline, "{phase} tick {tick} dirtied chat resources");
            }
        }
    }

    fn key(code: KeyCode, logical_key: Key, text: Option<&str>) -> KeyboardInput {
        KeyboardInput { key_code: code, logical_key, state: ButtonState::Pressed, text: text.map(Into::into), repeat: false, window: Entity::PLACEHOLDER }
    }

    fn line_app(on: bool, chat: bool) -> App {
        let mut app = App::new();
        app.add_message::<KeyboardInput>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<crate::bindings::Bindings>()
            .init_resource::<ChatLine>()
            .insert_resource(State::new(crate::PlayState::Playing))
            .insert_resource(Tables { on, me: Some(1), chat, ..Default::default() })
            .add_systems(Update, type_line);
        app
    }

    #[test]
    fn y_stays_with_the_story_offer_until_it_clears() {
        use crate::coop_social::Social;
        let mut app = line_app(true, true);
        app.init_resource::<Social>();
        app.world_mut().resource_mut::<Social>().story = Some(String::new());
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyY);
        app.update();
        assert!(!app.world().resource::<ChatLine>().open);
        assert!(app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyY));
        app.world_mut().resource_mut::<Social>().story = None;
        let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
        keys.reset(KeyCode::KeyY);
        keys.press(KeyCode::KeyY);
        app.update();
        assert!(app.world().resource::<ChatLine>().open);
    }

    #[test]
    fn the_chat_key_opens_the_line_which_takes_the_keys_and_sends_on_enter() {
        let mut app = line_app(true, true);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyY);
        app.update();
        assert!(app.world().resource::<ChatLine>().open);
        assert!(!app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyY), "the key that opened it is not the game's");
        for k in [key(KeyCode::KeyH, Key::Character("h".into()), Some("h")), key(KeyCode::KeyI, Key::Character("i".into()), Some("i")), key(KeyCode::KeyX, Key::Character("x".into()), Some("x")), key(KeyCode::Backspace, Key::Backspace, None)] {
            app.world_mut().write_message(k);
        }
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyE);
        app.update();
        assert_eq!(app.world().resource::<ChatLine>().text, "hi");
        assert!(!app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyE), "a letter typed is not the game's");
        app.world_mut().write_message(key(KeyCode::Enter, Key::Enter, Some("\r")));
        app.update();
        let line = app.world().resource::<ChatLine>();
        assert!(!line.open);
        assert_eq!(line.sent, [("hi".to_string(), None, None)]);
    }

    /// The typing system itself, with the Social tab up: the Chat key opens the line in the
    /// pane, and does nothing (and stays the cover's) under the pause menu or a message box.
    #[test]
    fn the_chat_key_on_the_social_tab_is_left_to_what_covers_it() {
        let press = |paused: bool, boxed: bool| {
            let mut app = line_app(true, true);
            let mut taken = crate::pipboy::KeysTaken::default();
            if boxed {
                taken.hold_for_message();
            }
            app.insert_resource(State::new(crate::PlayState::Menu)).insert_resource(social_pip()).insert_resource(crate::pause::Paused(paused)).insert_resource(taken);
            app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyY);
            app.update();
            let line = app.world().resource::<ChatLine>();
            (line.open && line.in_pipboy, app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyY))
        };
        assert_eq!(press(false, false), (true, false), "the line opens and takes the key");
        assert_eq!(press(true, false), (false, true), "the pause menu keeps its key");
        assert_eq!(press(false, true), (false, true), "the message box keeps its key");
    }

    #[test]
    fn escape_drops_the_line_and_the_key_does_nothing_outside_a_negotiated_session() {
        let mut app = line_app(true, true);
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyY);
        app.update();
        app.world_mut().write_message(key(KeyCode::KeyA, Key::Character("a".into()), Some("a")));
        app.world_mut().write_message(key(KeyCode::Escape, Key::Escape, None));
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::Escape);
        app.update();
        let line = app.world().resource::<ChatLine>();
        assert!(!line.open && line.sent.is_empty() && line.text.is_empty());
        assert!(!app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::Escape), "Escape closed the line, not opened the pause menu");
        let mut solo = line_app(false, false);
        solo.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyY);
        solo.update();
        assert!(!solo.world().resource::<ChatLine>().open, "single player: nothing");
        let mut unpatched = line_app(true, false);
        unpatched.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyY);
        unpatched.update();
        assert!(!unpatched.world().resource::<ChatLine>().open, "unnegotiated session: nothing");
    }

    #[test]
    fn the_line_takes_no_more_than_the_hosts_limit_and_no_control_characters() {
        let mut line = ChatLine { limit: 10, ..Default::default() };
        line.type_text("a\u{7}b\u{202E}c");
        assert_eq!(line.text, "abc");
        line.type_text(&"z".repeat(50));
        assert_eq!(line.text.chars().count(), 10);
    }

    #[test]
    fn social_whisper_input_cannot_open_a_rebound_public_line() {
        use crate::bindings::{Binding, Bindings, Control};
        let mut app = line_app(true, true);
        app.insert_resource(State::new(crate::PlayState::Menu)).insert_resource(social_pip());
        app.world_mut().resource_mut::<Tables>().names.insert(2, "Bo".into());
        app.world_mut().resource_mut::<Tables>().whisper_keys.insert(2, (12, "Bo".into()));
        app.world_mut().resource_mut::<Bindings>().set(Control::Chat, Binding { key: Some(KeyCode::KeyX), mouse: Some(MouseButton::Left) });
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(KeyCode::KeyX);
        app.world_mut().resource_mut::<ButtonInput<MouseButton>>().press(MouseButton::Left);
        app.update();
        assert!(!app.world().resource::<ChatLine>().open);
        assert!(app.world().resource::<ButtonInput<KeyCode>>().just_pressed(KeyCode::KeyX));
        assert!(app.world().resource::<ButtonInput<MouseButton>>().just_pressed(MouseButton::Left));
        app.world_mut().resource_mut::<ChatLine>().ask_whisper = Some((2, "Bo".into()));
        app.update();
        assert_eq!(app.world().resource::<ChatLine>().to, Some(2));
    }

    #[test]
    fn a_whisper_to_a_player_without_chat_cannot_open_or_queue() {
        let mut app = line_app(true, true);
        app.insert_resource(State::new(crate::PlayState::Menu)).insert_resource(social_pip());
        app.world_mut().resource_mut::<Tables>().names.insert(2, "Bo".into());
        app.world_mut().resource_mut::<ChatLine>().ask_whisper = Some((2, "Bo".into()));
        app.update();
        assert!(!app.world().resource::<ChatLine>().open);

        let mut guest = net_app(false, 1);
        guest.world_mut().resource_mut::<Tables>().whisper_keys.remove(&2);
        guest.world_mut().resource_mut::<ChatLine>().sent.push(("lost".into(), Some(2), Some("Bo".into())));
        guest.update();
        assert!(guest.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn the_old_public_tail_is_delivered_before_reusing_the_slot() {
        let mut app = net_app(true, 0);
        let parts = split(&format!("old{}bye", " ".repeat(PART_BYTES)), Kind::Public, NO_ONE, NO_ONE, 7);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, game::EVERYONE, game::CHAT, parts[0].clone()));
        app.update();
        {
            let mut t = app.world_mut().resource_mut::<Tables>();
            t.chat_resets.insert(1);
            t.names.insert(1, "Cy".into());
            t.chat_departures.push(Departure { id: 1, name: "Ann".into(), parts: vec![parts[1].clone()] });
            t.actions_in.push((1, game::EVERYONE, game::CHAT, split("hi", Kind::Public, NO_ONE, NO_ONE, 7).remove(0)));
        }
        app.update();
        assert_eq!(app.world().resource::<Chat>().recent_lines(2), ["Ann: old bye", "Cy: hi"]);
        let out = &app.world().resource::<Tables>().actions_out;
        assert_eq!(out[0].0, 2);
        assert_eq!(public_body(&out[0].2).0, Some((0, "Ann")));
        assert_eq!(out.len(), 3);
    }

    #[test]
    fn a_roster_between_two_whispers_in_one_drain_keeps_only_the_new_one() {
        let mut app = net_app(false, 2);
        let queued = |blob| (0, 2, game::CHAT, blob);
        // A different sender's public goodbye must not mask a surviving private assembly.
        let parts = split(&"x".repeat(PART_BYTES + 1), Kind::Overheard, 1, 0, 7);
        app.world_mut().resource_mut::<Tables>().actions_in.push(queued(parts[0].clone()));
        app.update();
        {
            let mut t = app.world_mut().resource_mut::<Tables>();
            t.names.insert(1, "Cy".into()); // The name arrived ahead of the reliable stream.
            t.actions_in.push(queued(split("old", Kind::Whisper, 2, 1, 8).remove(0)));
            t.actions_in.push(queued(split("old target", Kind::Overheard, 1, 0, 9).remove(0)));
            let bye = split("bye", Kind::Public, NO_ONE, 1, 10).remove(0);
            t.actions_in.push(queued(named_public(11, "Ann", &bye)));
            let mut keys = t.whisper_keys.clone();
            keys.insert(1, (13, "Cy".into()));
            install_roster(&mut t, keys);
            t.actions_in.push(queued(parts[1].clone()));
            t.actions_in.push(queued(split("new", Kind::Whisper, 2, 1, 8).remove(0)));
        }
        app.update();
        let chat = app.world().resource::<Chat>();
        assert_eq!(chat.recent_lines(10), ["Ann: bye", "Cy (whisper to Bo): new"]);
        let (from, to) = &chat.history_names[1];
        let m = &chat.history()[1];
        assert_eq!(log_line("12:00:00", from, m.kind, to, &m.text), "[12:00:00] Cy (whisper to Bo): new");
    }

    #[test]
    fn private_deliveries_require_both_current_names_on_addressed_links() {
        let mut app = net_app(false, 2);
        let mut t = app.world_mut().resource_mut::<Tables>();
        t.names.insert(1, "Cy".into());
        t.actions_in.push((0, 2, game::CHAT, split("old sender", Kind::Whisper, 2, 1, 1).remove(0)));
        t.actions_in.push((0, 2, game::CHAT, split("old target", Kind::Overheard, 1, 0, 2).remove(0)));
        app.update();
        assert!(app.world().resource::<Chat>().history().is_empty());
        let mut t = app.world_mut().resource_mut::<Tables>();
        t.whisper_keys.remove(&1);
        t.actions_in.push((0, 2, game::CHAT, split("retired", Kind::Overheard, 1, 0, 3).remove(0)));
        t.actions_in.push((0, 2, game::CHAT, split("current", Kind::Whisper, 2, 0, 4).remove(0)));
        app.update();
        assert_eq!(app.world().resource::<Chat>().recent_lines(10), ["Host (whisper to Bo): current"]);

        // An 8124-only link has no addressed roster and still takes ordinary host deliveries.
        let mut legacy = net_app(false, 2);
        let mut t = legacy.world_mut().resource_mut::<Tables>();
        t.whisper_keys.clear();
        t.actions_in.push((0, 2, game::CHAT, split("hello", Kind::Overheard, 1, 0, 5).remove(0)));
        legacy.update();
        assert_eq!(legacy.world().resource::<Chat>().recent_lines(1), ["Host (overheard, to Ann): hello"]);
    }

    #[test]
    fn a_guests_departure_notice_can_overtake_the_tail_of_a_public_line() {
        let mut app = net_app(false, 2);
        let parts = split(&"x".repeat(PART_BYTES + 1), Kind::Public, NO_ONE, 1, 7);
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 2, game::CHAT, named_public(11, "Ann", &parts[0])));
        app.update();
        app.world_mut().resource_mut::<Tables>().names.remove(&1);
        app.update();
        app.world_mut().resource_mut::<Tables>().names.insert(1, "Ann".into());
        app.world_mut().resource_mut::<Tables>().whisper_keys.insert(1, (13, "Ann".into()));
        app.world_mut().resource_mut::<Tables>().actions_in.push((0, 2, game::CHAT, named_public(11, "Ann", &parts[1])));
        app.update();
        let c = app.world().resource::<Chat>();
        assert_eq!(c.recent_lines(1), [format!("Ann: {}", "x".repeat(PART_BYTES + 1))]);
        assert!(c.bubble(1, 0.0).is_none());
    }

    #[test]
    fn a_second_departure_cannot_complete_the_first_players_message() {
        let mut app = net_app(true, 0);
        let parts = split(&"x".repeat(PART_BYTES + 1), Kind::Public, NO_ONE, NO_ONE, 7);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, game::EVERYONE, game::CHAT, parts[0].clone()));
        app.update();
        {
            let mut t = app.world_mut().resource_mut::<Tables>();
            t.chat_resets.insert(1);
            t.chat_departures.push(Departure { id: 1, name: "Ann".into(), parts: vec![] });
            t.chat_departures.push(Departure { id: 1, name: "Cy".into(), parts: vec![parts[1].clone()] });
        }
        app.update();
        assert!(app.world().resource::<Chat>().history().is_empty());
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
    }

    #[test]
    fn names_and_text_are_never_interpreted_as_translation_placeholders() {
        let name = |id: u8| -> String { if id == 1 { "{to}".into() } else { "{text}".into() } };
        let mut msg = Message { from: 1, kind: Kind::Whisper, other: 2, text: "literal {from}".into() };
        assert_eq!(shown_text(&msg, &name), "{to} (whisper to {text}): literal {from}");
        msg.kind = Kind::Overheard;
        assert_eq!(shown_text(&msg, &name), "{to} (overheard, to {text}): literal {from}");
    }

    // ---- whispers overheard, and the log -------------------------------------------------

    #[test]
    fn a_player_overhears_a_whisper_only_within_a_few_feet_in_the_same_place() {
        let mut room = room();
        room.spots = [(1, (7, [0.0; 3])), (2, (7, [OVERHEAR_RANGE, 0.0, 0.0])), (3, (7, [OVERHEAR_RANGE + 1.0, 0.0, 0.0])), (4, (8, [0.0; 3]))].into();
        assert!(room.near(2, 1));
        assert!(!room.near(3, 1));
        assert!(!room.near(4, 1));
        assert!(!room.near(2, 9));
    }

    #[test]
    fn only_negotiated_players_near_either_end_overhear() {
        let mut app = net_app(true, 0);
        {
            let mut t = app.world_mut().resource_mut::<Tables>();
            t.names.insert(3, "Cy".into());
            t.chat_peers.extend([3, 4]);
            t.chat_spots.insert(4, (7, [5000.0, 0.0, OVERHEAR_RANGE]));
            t.chat_spots.insert(5, (7, [0.0; 3])); // Unnegotiated.
            // Ann (1) whispers to Bo (2); Cy (3) stands beside Ann, the host has no position.
            t.chat_spots.insert(1, (7, [0.0, 0.0, 0.0]));
            t.chat_spots.insert(2, (7, [5000.0, 0.0, 0.0]));
            t.chat_spots.insert(3, (7, [60.0, 0.0, 0.0]));
            t.chat_peers.push(6);
            t.spots.insert(6, (7, [0.0; 3])); // Loading: a place, and no ears.
        }
        let blob = split("psst", Kind::Whisper, 2, NO_ONE, 1).remove(0);
        app.world_mut().resource_mut::<Tables>().actions_in.push((1, 2, game::CHAT, blob));
        app.update();
        let out = std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out);
        let mut got: Vec<(u32, Kind)> = out.iter().map(|(t, _, b)| (*t, Part::decode(b).unwrap().kind)).collect();
        got.sort_by_key(|g| g.0);
        assert_eq!(got, [(1, Kind::Whisper), (2, Kind::Whisper), (3, Kind::Overheard), (4, Kind::Overheard)]);
        assert!(app.world().resource::<Chat>().history().is_empty(), "the host only relayed the whisper");
    }

    #[test]
    fn the_host_waits_for_the_new_social_name_and_logs_it_on_delivery() {
        let mut app = net_app(true, 0);
        app.world_mut().resource_mut::<Tables>().whisper_keys.insert(1, (13, "Cy".into()));
        app.world_mut().resource_mut::<ChatLine>().sent.push(("old".into(), Some(1), Some("Ann".into())));
        app.update();
        assert!(app.world().resource::<Tables>().actions_out.is_empty());
        assert!(app.world().resource::<Chat>().history().is_empty());
        let mut t = app.world_mut().resource_mut::<Tables>();
        t.names.insert(1, "Cy".into());
        t.actions_in.push((1, 0, game::CHAT, split("back", Kind::Whisper, 0, NO_ONE, 1).remove(0)));
        app.update();
        let chat = app.world().resource::<Chat>();
        let (from, to) = &chat.history_names[0];
        let m = &chat.history()[0];
        assert_eq!(log_line("12:00:00", from, m.kind, to, &m.text), "[12:00:00] Cy (whisper to Host): back");
    }

    #[test]
    fn the_hosts_whisper_goes_to_the_target_and_its_own_history() {
        let mut app = net_app(true, 0);
        app.world_mut().resource_mut::<ChatLine>().sent.push(("psst".into(), Some(2), None));
        app.update();
        let out = &app.world().resource::<Tables>().actions_out;
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 2);
        let part = Part::decode(&out[0].2).unwrap();
        assert_eq!((part.sender, part.kind, part.other), (0, Kind::Whisper, 2));
        assert_eq!(app.world().resource::<Chat>().history(), &[Message { from: 0, kind: Kind::Whisper, other: 2, text: "psst".into() }]);
        app.world_mut().resource_mut::<Tables>().names.insert(2, "Cy".into());
        app.update();
        assert_eq!(app.world().resource::<Chat>().recent_lines(1), ["Host (whisper to Bo): psst"]);
    }

    /// A whisper opened from the Social tab for Bo is not sent to whoever takes Bo's id.
    #[test]
    fn a_whispers_draft_goes_when_its_recipient_does() {
        let mut app = line_app(true, true);
        app.insert_resource(State::new(crate::PlayState::Menu)).insert_resource(social_pip());
        app.world_mut().resource_mut::<Tables>().names = [(1, "Ann".to_string()), (2, "Bo".to_string())].into();
        app.world_mut().resource_mut::<Tables>().whisper_keys.insert(2, (12, "Bo".into()));
        app.world_mut().resource_mut::<ChatLine>().ask_whisper = Some((2, "Bo".into()));
        app.update();
        assert_eq!(app.world().resource::<ChatLine>().to, Some(2), "the draft is for Bo");
        app.update();
        assert!(app.world().resource::<ChatLine>().open, "and stays while Bo does");
        app.world_mut().resource_mut::<Tables>().names.insert(2, "Cy".into());
        app.world_mut().write_message(key(KeyCode::KeyA, Key::Character("a".into()), Some("a")));
        app.world_mut().write_message(key(KeyCode::Enter, Key::Enter, None));
        app.update();
        let line = app.world().resource::<ChatLine>();
        assert!(!line.open && line.to.is_none() && line.sent.is_empty(), "Cy took the id: nothing is sent");
        app.world_mut().resource_mut::<ChatLine>().ask_whisper = Some((2, "Bo".into()));
        app.update();
        assert!(!app.world().resource::<ChatLine>().open, "nor opened for a player who has gone");
    }

    #[test]
    fn a_whisper_on_the_line_goes_to_its_target() {
        let mut app = net_app(false, 1);
        app.world_mut().resource_mut::<ChatLine>().sent.push(("psst".into(), Some(2), None));
        app.update();
        let out = std::mem::take(&mut app.world_mut().resource_mut::<Tables>().actions_out);
        assert_eq!(out[0].0, 2, "its table the target");
        let p = Part::decode(&out[0].2).unwrap();
        assert_eq!((p.kind, p.other), (Kind::Whisper, 2));
    }

    #[test]
    fn a_new_whisper_can_reuse_a_completed_number() {
        let mut host = HostChat::default();
        let mut guest = Chat::default();
        for text in ["first", "second"] {
            let request = split(text, Kind::Whisper, 2, NO_ONE, 7).remove(0);
            assert!(host.take(3, &request, 0.0, 256, &room()).is_empty());
            host.next_id = 0;
            let out = host.take(1, &request, 0.0, 256, &room());
            assert_eq!(guest.receive(&out[0].blobs[0], 0.0).unwrap().text, text);
        }
        assert_eq!(guest.history().len(), 2);
    }

    #[test]
    fn a_slot_restart_drops_a_draft_and_an_unsent_whisper_but_keeps_public_chat() {
        let mut app = net_app(false, 1);
        app.update();
        {
            let mut line = app.world_mut().resource_mut::<ChatLine>();
            line.open = true;
            line.to = Some(2);
            line.sent.push(("x".into(), Some(2), None));
            line.sent.push(("y".into(), None, None));
        }
        app.world_mut().resource_mut::<Tables>().chat_resets.insert(2);
        app.update();
        assert!(!app.world().resource::<ChatLine>().open);
        let out = &app.world().resource::<Tables>().actions_out;
        assert_eq!(out.len(), 1);
        assert_eq!(Part::decode(&out[0].2).unwrap().kind, Kind::Public);
    }

    #[test]
    fn a_replacement_cannot_finish_or_receive_an_unfinished_whisper() {
        for id in [1, 2] {
            let mut app = net_app(true, 0);
            let parts = split(&"x".repeat(PART_BYTES + 1), Kind::Whisper, 2, NO_ONE, 9);
            app.world_mut().resource_mut::<Tables>().actions_in.push((1, 2, game::CHAT, parts[0].clone()));
            app.update();
            app.world_mut().resource_mut::<Tables>().names.insert(id, "replacement".into());
            app.world_mut().resource_mut::<Tables>().actions_in.push((1, 2, game::CHAT, parts[1].clone()));
            app.update();
            assert!(app.world().resource::<Tables>().actions_out.is_empty());
        }
    }

    #[test]
    fn log_fields_cannot_redirect_or_split_an_entry() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let day = "2026-12-12";
        let line = log_line("00:00:00", "../\r\n(whisper to x):", Kind::Public, "", "\u{061C}\u{202e}x\u{85}\u{2029}y");
        assert!(!line.contains('\u{061C}'));
        assert!(!line.contains("(whisper to"));
        assert!(append_log(home, "../other", &line).is_err());
        assert!(append_log(home, day, "x\ny").is_err());
        append_log(home, day, &line).unwrap();
        let path = log_path(home, day);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{line}\n"));
    }

    #[test]
    fn a_full_day_keeps_whispers_and_overheard_lines_past_the_old_limit() {
        use std::io::{Read, Seek, SeekFrom};
        let home = tempfile::tempdir().unwrap();
        let day = "2026-12-12";
        append_log(home.path(), day, "first").unwrap();
        let mut file = std::fs::File::options().read(true).write(true).open(log_path(home.path(), day)).unwrap();
        let old_limit = 16 * 1024 * 1024;
        file.set_len(old_limit).unwrap();
        file.seek(SeekFrom::Start(old_limit)).unwrap();
        let whisper = log_line("00:00:01", "1", Kind::Whisper, "2", "x");
        let heard = log_line("00:00:02", "1", Kind::Overheard, "2", "y");
        append_log(home.path(), day, &whisper).unwrap();
        append_log(home.path(), day, &heard).unwrap();
        let mut tail = String::new();
        file.read_to_string(&mut tail).unwrap();
        assert_eq!(tail, format!("{whisper}\n{heard}\n"));
    }

    #[cfg(unix)]
    #[test]
    fn another_handles_advisory_lock_does_not_skip_a_line() {
        let home = tempfile::tempdir().unwrap();
        let day = "2026-12-12";
        append_log(home.path(), day, "first").unwrap();
        let path = log_path(home.path(), day);
        let other = std::fs::File::open(&path).unwrap();
        other.lock().unwrap();
        append_log(home.path(), day, "second").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "first\nsecond\n");
    }

    #[test]
    fn the_log_writes_one_line_a_message_in_a_file_a_day() {
        assert_eq!(log_line("21:04:09", "Ann", Kind::Public, "", "hello"), "[21:04:09] Ann: hello");
        assert_eq!(log_line("21:04:12", "Ann", Kind::Whisper, "Bo", "psst"), "[21:04:12] Ann (whisper to Bo): psst");
        assert_eq!(log_line("21:04:12", "A\nn", Kind::Whisper, "B\u{2028}o", "psst"), "[21:04:12] A n (whisper to B o): psst", "a name keeps to the line");
        assert_eq!(log_line("21:04:15", "Ann", Kind::Overheard, "Bo", "psst"), "[21:04:15] Ann (overheard, whisper to Bo): psst");
        let home = tempfile::tempdir().unwrap();
        assert_eq!(log_path(home.path(), "2026-12-12"), home.path().join("logs").join("chat-2026-12-12.txt"));
        append_log(home.path(), "2026-12-12", "[1] a: b").unwrap();
        append_log(home.path(), "2026-12-12", "[2] c: d").unwrap();
        append_log(home.path(), "2026-12-13", "[3] e: f").unwrap();
        assert_eq!(std::fs::read_to_string(log_path(home.path(), "2026-12-12")).unwrap(), "[1] a: b\n[2] c: d\n", "appended, never cut");
        assert_eq!(std::fs::read_to_string(log_path(home.path(), "2026-12-13")).unwrap(), "[3] e: f\n", "a new day, a new file");
    }

    #[test]
    fn the_lists_say_whose_whisper_it_was_and_that_it_was_overheard() {
        let name = |id: u8| ["Host", "Ann", "Bo"][id as usize].to_string();
        let m = |kind| Message { from: 1, kind, other: 2, text: "psst".into() };
        assert_eq!(shown_text(&Message { other: NO_ONE, ..m(Kind::Public) }, &|id| if id == NO_ONE { "?".into() } else { name(id) }), "Ann: psst");
        assert_eq!(shown_text(&m(Kind::Whisper), &name), "Ann (whisper to Bo): psst");
        assert_eq!(shown_text(&m(Kind::Overheard), &name), "Ann (overheard, to Bo): psst");
    }
}
