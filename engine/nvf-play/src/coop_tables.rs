//! What the players' games send each other in co-op beyond their states: actions, short
//! messages one game sends for the others' (an invitation, a duel's signal, a trade's
//! offer, a ping). nvforever `coop.rs` carries them on the session's reliable stream
//! (`nvf_coop::action`: each once, in order, the host passing a guest's on to the other
//! guests after its checks) from [`Tables::actions_out`], and fills
//! [`Tables::actions_in`] with the others'.
//!
//! An action names its layout with a `game` byte ([`game`]) and whom or what it is for
//! with a `table` (a player's id, or [`game::EVERYONE`]); every player's game gets every
//! action and takes the ones for it. Every blob is little-endian, its game's own layout
//! ([`W`], [`R`]); one that does not parse is ignored.

use fnv_util::words::{tr, trf};
use bevy::prelude::*;
use std::collections::{HashMap, HashSet};

/// A view not heard again for this long is dropped (seconds; they come every
/// [`VIEW_EVERY`]).
pub const VIEW_STALE: f32 = 3.0;
/// A view that stays the same goes again this often (seconds) [design].
pub const VIEW_EVERY: f32 = 0.25;
/// A view that changes goes at most this often (seconds) [design].
pub const VIEW_GAP: f32 = 0.1;
/// The most a view's game blob may take: an action's blob (1024) less the game's byte.
pub const VIEW_MAX: usize = 1023;
/// Other players this close (game units, same cell) are at the same table or watching it.
pub const WATCH_RANGE: f32 = 600.0;

/// How a staked match ended [design] (#5457).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StakeEnd {
    /// Won by these players: the pot is theirs, in equal parts.
    Won(Vec<u8>),
    /// These players left it: they lose their stakes to the others, in equal parts.
    Left(Vec<u8>),
    /// A player is gone without a word (its game stopped or started again, its link or the
    /// session ended). Its own game never paid, or pays itself back, so nobody takes its
    /// stake: each player takes its own back.
    Back,
}

impl StakeEnd {
    /// The end with only the match's `seats` in it, each once. An end that then names nobody,
    /// or has every seat gone, gives every stake back: the caps paid never come to more than
    /// the pot, whatever the owner's game sent.
    pub fn among(self, seats: &[u8]) -> StakeEnd {
        let named = |mut who: Vec<u8>| {
            who.retain(|p| seats.contains(p));
            who.sort_unstable();
            who.dedup();
            who
        };
        match self {
            StakeEnd::Won(who) => Some(named(who)).filter(|w| !w.is_empty()).map_or(StakeEnd::Back, StakeEnd::Won),
            StakeEnd::Left(who) => Some(named(who)).filter(|w| !w.is_empty() && w.len() < seats.len()).map_or(StakeEnd::Back, StakeEnd::Left),
            StakeEnd::Back => StakeEnd::Back,
        }
    }

    /// What player `me`'s game pays it out of a match of `n` players at `v` caps each.
    pub fn pays(&self, me: u8, v: u32, n: u32) -> u32 {
        match self {
            StakeEnd::Won(w) if w.contains(&me) => v.saturating_mul(n) / w.len() as u32,
            StakeEnd::Left(gone) if !gone.contains(&me) => left_share(v, n, gone.len() as u32),
            StakeEnd::Won(_) | StakeEnd::Left(_) => 0,
            StakeEnd::Back => v,
        }
    }
}

/// What each player still in is paid when `gone` of the `n` left the staked match: its
/// own stake and an equal part of theirs (rounded down).
pub fn left_share(v: u32, n: u32, gone: u32) -> u32 {
    if gone >= n {
        return 0;
    }
    v.saturating_mul(n) / (n - gone)
}

/// The games whose joined players send a bare heartbeat view (the game byte alone: here, nothing to show).
pub fn is_beat_game(g: u8) -> bool {
    matches!(g, game::DARTS | game::POOL)
}

/// What a player's table shows: table, game, blob.
pub type TableView = (u32, u8, Vec<u8>);

/// The table open now, if any (game and table).
#[derive(Resource, Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenTable(pub Option<(u8, u32)>);

/// Whether the native co-op matches run: in a session, with the host's Extra Co-op Games
/// on. Outside one every table plays as the mods play it, unchanged.
pub fn native_on(tables: Option<&Tables>, extra: Option<&crate::extra_games::ExtraGames>) -> bool {
    tables.is_some_and(|t| t.on) && crate::extra_games::enabled(extra)
}

/// A view's blob: the game's byte, then the game's view.
pub fn view_blob(g: u8, blob: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(blob.len() + 1);
    v.push(g);
    v.extend_from_slice(blob);
    v
}

/// A view's blob read: `Some(None)` the player left its table, `Some(Some((game, view)))`
/// a view; `None` for a game byte of 0.
pub fn read_view(blob: &[u8]) -> Option<Option<(u8, &[u8])>> {
    match blob.split_first() {
        None => Some(None),
        Some((0, _)) => None,
        Some((g, rest)) => Some(Some((*g, rest))),
    }
}

/// The layouts of the actions, by their `game` byte (never 0).
pub mod game {
    /// A blackjack table shared by the players at it (`nvf_minigames::coop_tables::blackjack`;
    /// the table is the one in the world, its reference).
    pub const BLACKJACK: u8 = 1;
    /// A roulette wheel shared by the players at it (`nvf_minigames::coop_tables::roulette`).
    pub const ROULETTE: u8 = 2;
    /// The slot machines in use by the players (`nvf_minigames::coop_tables::slots`; the table the
    /// machine in the world).
    pub const SLOTS: u8 = 3;
    /// A poker table shared by the players at it (`nvf_minigames::coop_tables::poker`).
    pub const POKER: u8 = 6;
    /// A darts board (`nvf_minigames::coop_tables::matches::DartsView`; the table the board).
    pub const DARTS: u8 = 20;
    /// A Five Finger Fillet knife (`FilletView`; the table the knife).
    pub const FILLET: u8 = 22;
    /// The interaction wheel's messages between two players (`crate::coop_social::wire`;
    /// their table the player they are for).
    pub const SOCIAL: u8 = 7;
    /// Music and radio on one timeline (`crate::coop_audio`): the host's clock and line
    /// per station, the stations a guest hears, a player's Pip-Boy station (table 0).
    pub const AUDIO: u8 = 13;
    /// A ping (`crate::world_marks`; table [`EVERYONE`]).
    pub const PING: u8 = 10;
    /// An arm wrestling match's messages (`nvf_minigames::armwrestle_coop::ArmAction`; their table
    /// the saloon's cell, `nvf_minigames::armwrestle_coop::ArmBodies::table`).
    pub const ARMWRESTLE: u8 = 15;
    /// A drinking contest's messages (`nvf_minigames::drink_coop::Msg`; table the player they are
    /// for, or [`EVERYONE`]).
    pub const DRINK: u8 = 16;
    /// A pool table (`nvf_minigames::pool::PoolView`; the table the placed table).
    pub const POOL: u8 = 21;
    /// A table's view (`matches::Tables::send_view`): its table the table, its blob the
    /// game's byte then the game's view; an empty blob: the player left its table.
    pub const VIEW: u8 = 23;
    /// The actor a player is in a conversation with, 0 for none (`crate::coop_talk`;
    /// table 0).
    pub const TALK: u8 = 40;
    /// A guest's conversation run by the host, in party mode (`crate::coop_party`): the
    /// guest's requests (table 0) and the host's answers (table the guest's id).
    pub const PARTY: u8 = nvf_coop::action::PARTY;
    /// A chat message's part, public or a whisper (`crate::coop_chat`; the table [`EVERYONE`]
    /// for a public message, the target for a whisper). A guest's go to the host alone, which
    /// cleans them and sends them on to whoever should have them, so they are not relayed
    /// to every guest as other actions are.
    pub const CHAT: u8 = 70;
    /// Skipping the host's scenes and films together (`crate::coop_skip`): the host's
    /// offers to everyone ([`EVERYONE`]), a guest's presses to the host (table 0).
    pub const SKIP: u8 = 42;
    /// A co-op companion's lines and commands to the host and the host's party, offers and
    /// answers back (`crate::coop_companions`; table 0 to the host, a guest's id or
    /// [`EVERYONE`] from it).
    pub const COMPANION: u8 = 61;
    /// Listen to Conversation (`crate::coop_listen`; the conversation's own part of the
    /// action kind's range [design: 0x58-0x5F]; to the speaker, table its id, and from it,
    /// table its own id).
    pub const LISTEN: u8 = 0x58;
    /// The table of an action for every player.
    pub const EVERYONE: u32 = u32::MAX;

    /// The game's name, as the lobby and the notes say it.
    pub fn word(g: u8) -> &'static str {
        match g {
            BLACKJACK => "blackjack",
            DARTS => "darts",
            FILLET => "five finger fillet",
            POOL => "pool",
            _ => "a table",
        }
    }
}

/// The co-op side of the actions, kept by nvforever `coop.rs`.
#[derive(Resource, Default, Debug)]
pub struct Tables {
    /// A co-op session is on.
    pub on: bool,
    /// A guest must discard its old companion menu on a host stream restart.
    pub reset_companion_pack: bool,
    /// Follow the host's programme only on a negotiated radio link.
    pub radio_sync: bool,
    /// This player's id in it.
    pub me: Option<u8>,
    /// This game hosts the session.
    pub host: bool,
    pub names: HashMap<u8, String>,
    /// Guest slots whose old seats and views the host must forget before the next spin.
    pub slot_resets: std::collections::BTreeSet<u8>,
    /// Each table pump consumes its own pending guest changes before reading asks.
    pub seat_resets: HashMap<u8, std::collections::BTreeSet<u8>>,
    /// The reliable stream restarted. Refresh the machines without evicting a player.
    pub slot_refresh: bool,
    /// The host: each guest's actor in this world (the reference), when it has one.
    pub actors: HashMap<u8, u32>,
    /// A fresh address for each current chat participant, paired with its wire name.
    pub whisper_keys: nvf_coop::net::ChatRoster,
    /// The ordered stream from the host restarted. Old fragments cannot cross it.
    pub chat_stream_reset: bool,
    /// The host owes the negotiated guests an updated address list.
    pub whisper_sync: bool,
    /// Retry only the guests whose reliable stream refused the roster.
    pub whisper_pending: Vec<u8>,
    /// Public parts already admitted when a slot was retired, before any replacement's parts.
    pub chat_departures: Vec<crate::coop_chat::Departure>,
    /// The host: each guest's place by the pose the host heard (space, feet).
    pub spots: HashMap<u8, (u32, [f32; 3])>,
    /// The host: chat positions for peers that are connected and out of loading screens.
    pub chat_spots: HashMap<u8, (u32, [f32; 3])>,
    /// Slots that changed hands since chat last ran, even if the names match.
    pub chat_resets: std::collections::BTreeSet<u8>,
    /// Host real time of each guest's last accepted quest weapon blast, for this session.
    pub quest_blasts: HashMap<u8, f64>,
    /// Negotiated text chat (`nvf_coop::net::CHAT_FEATURE`) is active with our peer link
    /// (for a host, host supports chat; for a guest, host agreed on feature 8124).
    pub chat: bool,
    /// The host: players in the session that negotiated text chat (the host too).
    pub chat_peers: Vec<u8>,
    /// Links with shared mechanisms (on a guest, the host's id only).
    pub mechanism_peers: Vec<u8>,
    /// The host: the objects of pending mechanism requests that it draws.
    pub mechanisms_drawn: HashSet<u32>,
    /// The host: guests whose game joined, left or started again since this was last read:
    /// nothing opened for them before is on their screen.
    pub started_over: Vec<u8>,
    /// Negotiated Listen to Conversation (`nvf_coop::net::LISTEN_FEATURE`) is active with our
    /// peer link (as [`Tables::chat`]).
    pub listen: bool,
    /// The host: players in the session that negotiated Listen to Conversation (the host too).
    pub listen_peers: Vec<u8>,
    /// A guest: the host runs what a terminal's item does in its world when told of the choice
    /// (`nvf_coop::net::TERMINAL_CHOICE_FEATURE`, `fnv_game::coop_terminal`).
    pub terminal_stream: Option<u64>,
    pub terminal_peers: Vec<u8>,
    pub party_resets: std::collections::BTreeSet<u8>,
    /// The host: guests that negotiated optional feature 8621 (`nvf_coop::net::PARTY_BOX_VARS_FEATURE`),
    /// whose Party-mode boxes carry their text's numbers (#8621). Others get the box without them.
    pub box_vars_peers: Vec<u8>,
    /// Peers that take a talk or a box a use opens later (on a guest, 0 for the host)
    /// (`nvf_coop::net::PARTY_USE_FEATURE`, `crate::coop_party::Msg::Show`).
    pub party_use_peers: Vec<u8>,
    /// The host: the guests that are down.
    pub party_down: Vec<u8>,
    /// DOWN seen since the last Party cleanup, even if the latest pose is upright.
    pub party_downed: Vec<u8>,
    /// [design] The first host stream keeps requests queued before it was heard.
    pub party_stream_seen: bool,
    /// Screens lost on a replacement stream, separate from a character restart.
    pub party_stream_resets: Vec<u8>,
    /// Actions to send: table, game, blob.
    pub actions_out: Vec<(u32, u8, Vec<u8>)>,
    /// Actions from the others: from, table, game, blob.
    pub actions_in: Vec<(u8, u32, u8, Vec<u8>)>,
    /// The players near this one (same place, within [`WATCH_RANGE`]); matches' view layer.
    pub near: Vec<u8>,
    /// What this player's table shows now (table, game, blob).
    pub out: Option<TableView>,
    /// The others' views: table, game, blob, when heard (real seconds).
    pub seen: HashMap<u8, (u32, u8, Vec<u8>, f32)>,
    /// Joined players' bare heartbeats: table, game, when (real seconds); the match owner's proof they are still there.
    pub here: HashMap<u8, (u32, u8, f32)>,
    /// Players who said they left a table (an empty view) while this player had that table
    /// open: the player and the table. Kept while that table stays open here.
    pub left: Vec<(u8, u32)>,
    /// The players in the session and in this place, near or far, a lost link or not
    /// ([`Tables::near`] leaves out the far and the lost).
    pub around: Vec<u8>,
    /// Those of [`Tables::around`] whose link is lost for now (the session waits for them).
    pub lost: Vec<u8>,
    /// Seats counted as left because their player is gone without a word (`matches::presence`):
    /// out of the session, or its game started again. Nobody takes such a player's stake.
    pub dropped: Vec<u8>,
    /// Players whose game started again while a table was open here: the new run knows of no
    /// match and never paid a stake. The host tells the guests of one another's
    /// (nvforever `social::pump`), and a guest sees the host's own.
    pub new_run: Vec<u8>,
    /// Each player's newest run the host told of (a count): the host says it again on a stream
    /// that started again, and one heard before does nothing.
    pub runs: HashMap<u8, u8>,
    /// A guest: the host's game started again while a table was open here. What the old run
    /// was passing on is lost and the new one may number the players anew, so every staked
    /// match still open is off. Until the next stake is agreed or the table closes.
    pub host_again: bool,
    /// How the staked match at a player's table ended, by its owner's views: the table and
    /// the end. Kept past the view that said it, which a next one may replace unread.
    pub ended: HashMap<u8, (u32, StakeEnd)>,
    /// The session is over for this game: the host ended it or is gone, or this player was
    /// removed or left. A link that is only lost for now is not.
    pub over: bool,
    /// This player's caps are in a staked match not settled yet: a guest's autosave as the
    /// session ends waits for them to come back.
    pub stake_held: bool,
    /// A joined seat has offered caps the owner could still agree to.
    pub stake_offered: bool,
    /// The view last sent and when (real seconds).
    pub sent: Option<(f32, Option<TableView>)>,
}

impl Tables {
    /// The host knows each agreement. A guest waits for the host's addressed roster.
    pub fn can_whisper(&self, id: u8) -> bool {
        if !self.chat || self.me == Some(id) || (self.host && !self.chat_peers.contains(&id)) {
            return false;
        }
        let Some((_, name)) = self.whisper_keys.get(&id) else { return false };
        // The host keeps the raw wire name. An unnamed guest has a numbered Social row.
        if self.host && name.is_empty() {
            return self.names.get(&id) == Some(&trf("Player {n}", &[("n", &(u16::from(id) + 1))]));
        }
        self.names.get(&id) == Some(name)
    }

    /// A co-op session is on, from what this game may have of it (`None`: no co-op side in
    /// this app). The social layer (the emote wheel, pings, name tags, the interaction
    /// wheel, one talk per NPC) works only then [owner decision 2026-11-28, #4875: nothing
    /// in the social layer works in single player].
    pub fn in_session(tables: Option<&Tables>) -> bool {
        tables.is_some_and(|t| t.on)
    }

    /// An action for the others (nothing outside a session).
    pub fn send(&mut self, table: u32, game: u8, blob: Vec<u8>) {
        if self.on {
            self.actions_out.push((table, game, blob));
        }
    }

    /// The actions of `game` heard since the last call: from, table, blob.
    pub fn take_actions(&mut self, game: u8) -> Vec<(u8, u32, Vec<u8>)> {
        let mut out = Vec::new();
        self.actions_in.retain(|(from, table, g, blob)| {
            if *g == game {
                out.push((*from, *table, blob.clone()));
                false
            } else {
                true
            }
        });
        out
    }

    pub fn name(&self, player: u8) -> String {
        self.names.get(&player).filter(|n| !n.is_empty()).cloned().unwrap_or_else(|| if player == 0 { tr("Host").into() } else { trf("Player {n}", &[("n", &player)]) })
    }

    /// The view of `player`'s table, if fresh.
    pub fn view(&self, player: u8) -> Option<(u32, u8, &[u8])> {
        self.seen.get(&player).map(|(t, g, b, _)| (*t, *g, b.as_slice()))
    }

    /// The game `player` is at, if any.
    pub fn at_table(&self, player: u8) -> Option<u8> {
        self.view(player).map(|v| v.1)
    }

    /// Every nearby player at `table` playing `game`, with its view.
    pub fn near_at_all(&self, table: u32, game: u8) -> impl Iterator<Item = (u8, &[u8])> + '_ {
        self.near.iter().filter_map(move |p| self.view(*p).filter(|v| v.0 == table && v.1 == game).map(|v| (*p, v.2)))
    }

    /// A near player whose view is of `table` at `game`, and the view (the first found).
    pub fn near_at(&self, table: u32, game: u8) -> Option<(u8, &[u8])> {
        self.near.iter().find_map(|p| self.view(*p).filter(|v| v.0 == table && v.1 == game).map(|v| (*p, v.2)))
    }

    /// This player's view out as an action of [`game::VIEW`], when it is due: changed, and
    /// [`VIEW_GAP`] since the last went; or the same, and [`VIEW_EVERY`] since. `now` is
    /// real seconds.
    pub fn send_view(&mut self, now: f32) {
        if !self.on {
            self.sent = None;
            return;
        }
        let v = &*self;
        let due = match &v.sent {
            None => v.out.is_some(),
            Some((at, last)) if *last != v.out => now - at >= VIEW_GAP,
            Some((at, _)) => v.out.is_some() && now - at >= VIEW_EVERY,
        };
        if !due {
            return;
        }
        let (table, blob) = match &self.out {
            Some((_, g, b)) if b.len() > VIEW_MAX => {
                warn!("co-op matches: a view of {} is too long to send ({} bytes)", game::word(*g), b.len());
                self.sent = Some((now, self.out.clone()));
                return;
            }
            Some((t, g, b)) => (*t, view_blob(*g, b)),
            // Leaving: the empty view names the table left, for the players at it.
            None => (self.sent.as_ref().and_then(|s| s.1.as_ref()).map_or(game::EVERYONE, |v| v.0), Vec::new()),
        };
        self.send(table, game::VIEW, blob);
        self.sent = Some((now, self.out.clone()));
    }

    /// This player's table closes: its last view goes first if [`VIEW_GAP`] still held it
    /// back, so the end of a staked match is never lost to a quick leave.
    pub fn close_view(&mut self) {
        let Some((t, g, b)) = self.out.take() else { return };
        if self.on && b.len() <= VIEW_MAX && self.sent.as_ref().is_none_or(|s| s.1.as_ref() != Some(&(t, g, b.clone()))) {
            self.send(t, game::VIEW, view_blob(g, &b));
            // Older than any gap: the empty view that says the table is left goes next.
            self.sent = Some((f32::MIN, Some((t, g, b))));
        }
    }

    /// The host says `from`'s game started again (`run`, its count of that player's runs), or
    /// this guest found the host's own did (`from` 0). `open`: a table is open here.
    pub fn started_again(&mut self, from: u8, run: u8, open: bool) {
        if from == 0 && !self.host {
            // The new host run counts the players' runs from the start.
            self.runs.clear();
            self.host_again |= open;
        }
        if self.runs.insert(from, run) == Some(run) {
            return;
        }
        if open && !self.new_run.contains(&from) {
            info!("co-op matches: {}'s game started again: it is in no match now", self.name(from));
            self.new_run.push(from);
        }
        self.here.remove(&from);
        self.seen.remove(&from);
    }

    /// A joined player has agreed to a new stake. Keep the run counter for
    /// duplicate notices, but the old match's end no longer applies.
    pub fn joined_stake(&mut self, owner: u8) {
        self.ended.remove(&owner);
        self.new_run.retain(|&p| p != owner);
        self.host_again = false;
    }

    /// Whether `player` was counted as gone without a word ([`Tables::dropped`]), once.
    pub fn take_dropped(&mut self, player: u8) -> bool {
        let was = self.dropped.contains(&player);
        self.dropped.retain(|p| *p != player);
        was
    }

    /// How the staked match at `owner`'s `table` ended, if it said so.
    pub fn end_heard(&self, owner: u8, table: u32) -> Option<StakeEnd> {
        self.ended.get(&owner).filter(|e| e.0 == table).map(|e| e.1.clone())
    }

    /// The first of a staked match's `players` whose link is lost for now: the match waits
    /// for it, so that no pot is won with a stake that may turn out never paid.
    pub fn waits_for(&self, players: &[u8]) -> Option<u8> {
        players.iter().copied().find(|p| self.lost.contains(p))
    }

    /// A bare view marks a joined seat. Keep the host's link until its game
    /// has acted on the owner's result, even if the view is already here.
    pub fn waits_to_close(&self) -> bool {
        (self.stake_held || self.stake_offered) && self.out.as_ref().is_some_and(|(_, g, b)| is_beat_game(*g) && b.is_empty())
    }
}

// ---- the blobs ----------------------------------------------------------------------

#[derive(Default)]
pub struct W(pub Vec<u8>);

impl W {
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32(&mut self, v: f32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.u8(v.len().min(255) as u8);
        self.0.extend_from_slice(&v[..v.len().min(255)]);
        self
    }
    pub fn str(&mut self, s: &str) -> &mut Self {
        self.bytes(s.as_bytes())
    }
}

pub struct R<'a>(pub &'a [u8]);

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    pub fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    pub fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
    }
    pub fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    /// A float, finite only.
    pub fn f32(&mut self) -> Option<f32> {
        self.take(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).filter(|v| v.is_finite())
    }
    pub fn bytes(&mut self) -> Option<&'a [u8]> {
        let n = self.u8()? as usize;
        self.take(n)
    }
    pub fn str(&mut self) -> Option<String> {
        self.bytes().map(|b| String::from_utf8_lossy(b).into_owned())
    }
    pub fn done(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_chat_recipient_can_be_selected_for_a_whisper() {
        let mut t = Tables { chat: true, host: true, me: Some(0), ..default() };
        t.names.insert(2, "Bo".into());
        assert!(!t.can_whisper(2));
        t.chat_peers.push(2);
        assert!(!t.can_whisper(2));
        t.whisper_keys.insert(2, (12, "Cy".into()));
        assert!(!t.can_whisper(2), "the Social row still names the old run");
        t.whisper_keys.insert(2, (12, "Bo".into()));
        assert!(t.can_whisper(2));
        t.host = false;
        t.whisper_keys.clear();
        assert!(!t.can_whisper(2));
        t.whisper_keys.insert(2, (12, "Bo".into()));
        assert!(t.can_whisper(2));
        t.names.insert(2, "Cy".into());
        assert!(!t.can_whisper(2));
    }

    #[test]
    fn actions_go_out_only_in_a_session_and_come_in_by_game() {
        let mut t = Tables::default();
        t.send(1, game::SOCIAL, vec![1]);
        assert!(t.actions_out.is_empty(), "no session");
        t.on = true;
        t.send(1, game::SOCIAL, vec![1]);
        assert_eq!(t.actions_out, vec![(1, game::SOCIAL, vec![1])]);
        t.actions_in = vec![(2, 0, game::PING, vec![9]), (3, 1, game::SOCIAL, vec![8])];
        assert_eq!(t.take_actions(game::SOCIAL), vec![(3, 1, vec![8])]);
        assert_eq!(t.actions_in, vec![(2, 0, game::PING, vec![9])], "the others stay");
    }

    #[test]
    fn a_blob_reads_back_and_refuses_what_is_short_or_not_finite() {
        let mut w = W::default();
        w.u8(1).u16(2).u32(3).f32(4.5).str("Doc");
        let mut r = R(&w.0);
        assert_eq!((r.u8(), r.u16(), r.u32(), r.f32(), r.str()), (Some(1), Some(2), Some(3), Some(4.5), Some("Doc".into())));
        assert!(r.done());
        assert_eq!(R(&f32::NAN.to_le_bytes()).f32(), None);
        assert_eq!(R(&[1, 0]).u32(), None);
    }
}
