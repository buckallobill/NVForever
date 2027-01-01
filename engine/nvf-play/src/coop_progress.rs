//! Shared co-op progression:
//!
//! - **Quest rewards.** When the host completes a quest, each guest gets that quest's XP
//!   and caps (`fnv_game::coop_rewards`: the host's game measures what its scripts gave
//!   for it; a guest takes it with `Game::take_coop_reward`). Item rewards stay the
//!   host's: they belong to a later "synced progression" option, not built.
//! - **Quests ended**. Each quest the host completes or fails (a Fail Quest
//!   stage, FailQuest) reaches each guest at once and in order ([`Shared::QuestEnded`]),
//!   apart from the completion's reward: its "Quest completed" or "Quest failed" line
//!   ("Quest failed" is NVForever's own words with no sound: the data has neither,
//!   docs/spec-notes/quest-messages.md §5) and a done row in the guest's quest list,
//!   beside the host's active quest (`Game::coop_host_ended`).
//!   Objectives have no failed state in this game (no SetObjectiveFailed among the
//!   functions [observed: schemas/script/functions.json]), so none is sent.
//! - **A save by anyone saves everyone** (anti-exploit: nobody keeps a save the others
//!   lack). A save this game makes is announced ([`Shared::Save`] out), and a save
//!   another player made is followed: this game saves the same kind as soon as saving is
//!   allowed (`save::not_now`). A burst of quicksaves is merged: a quicksave is followed
//!   at most once in [`FOLLOW_WINDOW`] seconds of real time, and the one heard last is
//!   written when the window ends, or at once when this game's character changed since
//!   the last followed one (items moved, level up: so the save everyone falls back to
//!   never lacks what this player did), or when the game quits or loads. Every other
//!   kind is followed at once. A followed save is not announced again, and an autosave
//!   (or system save) within [`AUTO_QUIET`] seconds of the last shared save is not
//!   announced either, so a trip that autosaves in every game does not set off rounds of
//!   saves. A guest's save is still its own game where it left it, with the character as
//!   it is now (`save::SoloBase`).
//! - **Everyone down: back to the last shared save.** When every player is down at once
//!   (the others lost or down: nobody left to revive) for [`DOWN_HOLD`] seconds, the
//!   host tells every game to load its last shared save ([`Shared::Reload`]) and loads
//!   its own [`RELOAD_DELAY`] seconds later, so the message is out before its game starts
//!   again. A load restarts the game with its lobby (nvforever `coop`), so the guests
//!   come back into the host's world as it was at that save. The last shared save's path
//!   is kept in [`SHARED_ENV`] across those restarts. A guest's save is its own game where
//!   it left it, so its new run is taken beside the host ([`REJOIN_ENV`]).
//!
//! - **A guest down far from everyone: its own last save.** A guest whose health runs out
//!   with no other player up near it (nobody to revive it; nvforever `coop` decides,
//!   [`CoopProgress::alone_down`]) loads its last save after [`ALONE_HOLD`] seconds, as a
//!   player alone does (observed: buckallobill, in game, FNV 1.4.0.525). The load restarts its game, which rejoins the
//!   host's session as the same player. Without a save it respawns by another player.
//!
//! nvforever's `coop` moves the messages: it sets [`CoopProgress::role`] and
//! [`CoopProgress::everyone_down`], puts what it heard in `inbox` and sends `outbox`.

use crate::save::{LoadRequest, SaveConfig, SaveDone, SaveRequest};
use crate::script::ScriptState;
use bevy::prelude::*;
use fnv_util::words::{tr, trf};
use fnv_save::SaveKind;
use fnv_sim::FormId;
use std::path::{Path, PathBuf};

/// An autosave or system save this soon (seconds) after the last shared save is not
/// announced.
pub const AUTO_QUIET: f64 = 20.0;
/// A quicksave another player made is followed at most once in this many seconds of
/// real time (the latest one heard, kept until the window ends or the game quits,
/// never dropped) [design]: a host that
/// quicksaves every few seconds made a guest write a whole save, and hitch, each time.
/// 10 s is above the median 7 s gap between quicksaves of a busy session (issue #6211),
/// so a burst costs one save a window, and the shared save the others fall back to
/// (everyone down) is at most this far behind.
pub const FOLLOW_WINDOW: f64 = 10.0;
/// While a quicksave waits, the character is looked at this often (seconds) [design].
pub const CHANGE_POLL: f64 = 0.5;
/// Everyone must stay down this long before the host reloads (a revive in flight).
pub const DOWN_HOLD: f64 = 3.0;
/// The host loads this long after telling the guests to.
pub const RELOAD_DELAY: f64 = 0.5;
/// A guest down with nobody near loads its last save after this long (seconds).
pub const ALONE_HOLD: f64 = 5.0;
/// A guest told to load the last shared save is taken to be loading it for this long
/// (seconds): past it, the load failed, and a guest down alone goes back to its own [design].
pub const RELOAD_UNDER_WAY: f64 = 30.0;
/// The last shared save's path, kept across the restart a load makes.
pub const SHARED_ENV: &str = "NVF_COOP_SHARED_SAVE";
/// Set on a guest that loads for everyone being down: its new run goes beside the host
/// (a guest's save is its own game where it left it; nvforever `coop::rejoin`).
pub const REJOIN_ENV: &str = "NVF_COOP_REJOIN_HOST";
/// Set for the run a load starts when that run must hold the syncing screen until it has
/// the host's world (a first join, or a save loaded after going down;
/// nvforever `coop::syncing`). Not set for ordinary loads.
pub const SYNC_ENV: &str = "NVF_COOP_SYNC_SCREEN";

/// This game's part in a co-op session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Role {
    #[default]
    Solo,
    Host,
    Guest,
}

/// Shared progression between the games (nvf-coop `progress::Progress`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shared {
    /// `award`: the host's number for it (0: none; `fnv_game::coop_rewards::QuestReward`).
    Reward { quest: u32, award: u64, xp: u32, caps: u32 },
    Save { stamp: u32, kind: SaveKind },
    Reload { stamp: u32 },
    /// A hand-out of the host's scripts (`fnv_game::coop_rewards`):
    /// `quest` 0 and `stage` `u32::MAX` for none (`nvf_coop::progress::Progress::Gift`).
    Gift { batch: u32, item: u32, count: u32, quest: u32, stage: u32 },
    /// The host's quest completed or failed (`nvf_coop::progress::Progress::QuestEnded`).
    QuestEnded { quest: u32, failed: bool },
    /// Joint progression (`fnv_game::coop_joint`): a guest's join choice and character.
    /// `sat_out`: the questlines it sits out (`fnv_game::coop_questlines::Mask`).
    JointChoice { character: u64, on: bool, sat_out: u64 },
    /// The host set a claimable stage, for the players whose bit is set in `to`.
    Stage { quest: u32, stage: i32, line: u32, line_end: bool, prior: Vec<i32>, to: u8 },
    StageResult { quest: u32, stage: i32, taken: bool },
    /// Kill credit for player `to` (coop-shared-progress.md §4.2).
    KillCredit { to: u8, target: u32, target_base: u32, npc: bool, xp: u32, karma: i32, killer: bool, infamy: Vec<(u32, i32)> },
    HitCredit { to: u8, target: u32, weapon: u32, part: u32, dealt: u32, critical: bool, crippled: bool },
    /// `what` for player `to` alone: the host's catch-up for a player that came back
    /// ([`Returns`]; nvf-coop `progress::Progress::For`).
    For { to: u8, what: Box<Shared> },
    /// What the host's quest lent player `who`, or takes back from everyone but `who`
    /// (`fnv_game::coop_loans::LoanNote`; `quest` 0: none).
    Loan { id: u64, item: u32, count: u32, quest: u32, who: u8, lent: bool },
}

/// The mailbox between this module and nvforever's `coop`.
#[derive(Resource, Debug, Default)]
pub struct CoopProgress {
    pub role: Role,
    /// Every player is down now (the host's view; module notes).
    pub everyone_down: bool,
    /// A guest: this player is down with no other player up near it (module notes).
    pub alone_down: bool,
    /// Heard from player `id`.
    pub inbox: Vec<(u8, Shared)>,
    /// To send.
    pub outbox: Vec<Shared>,
    /// Host: early quest completion rewards to send immediately on the optional kind-32 lane
    /// (`nvf_coop::reward_early`, feature 8652); drained by nvforever's `coop::progress`.
    pub early_outbox: Vec<nvf_coop::reward_early::RewardEarly>,
    /// Guest: early quest completion rewards heard from the host on the optional kind-32 lane;
    /// filled by nvforever's `coop::progress`.
    pub early_inbox: Vec<nvf_coop::reward_early::RewardEarly>,
    pub saves: SharedSaves,
    /// A guest: the hand-out batch being taken, and whether it had Caravan cards before it.
    pub gift_batch: Option<(u32, bool)>,
    /// A guest: hand-outs taken, waiting for their corner lines ([`HandOuts`]).
    pub hand_outs: HandOuts,
    /// This player's id in the session (nvforever `coop` sets it).
    pub my_id: Option<u8>,
    /// A guest: its join choice for joint progression (the join question, coop-shared-progress.md §3.1);
    /// `None` until chosen. Sent to the host once with the character's ID.
    pub joint_on: Option<bool>,
    pub joint_sent: bool,
    /// A guest: the host's proven key as hex (nvforever `coop` sets it), whose sync choice is
    /// remembered with the character; `None` when it joined by address.
    pub host_key: Option<String>,
    /// Session peer key for private loot only. Never grants quest sync trust.
    pub loot_peer: Option<String>,
    /// A guest: the host's clock was heard this session (nvforever `coop` sets it), so this
    /// world's clock is the host's.
    pub host_clock: bool,
    /// A guest: the corner line saying whether quest sync is on was shown this join.
    pub joint_told: bool,
    /// A guest: this join's choice came from what was remembered for the host.
    pub joint_restored: bool,
    /// A guest: the join question is open, and the answer it got ([`joint_question`]
    /// takes it). [`joint_box`] asks it; [`JOINT_ENV`] or the lobby's Quest Sync toggle
    /// answer it too. While it is open the host has the character with sharing off
    /// ([`joint_choice`]), and nothing is claimed.
    pub joint_ask: bool,
    pub joint_answer: Option<bool>,
    /// A guest: the message box asking the join question
    /// (`fnv_game::Game::show_engine_box`), while it is up.
    pub joint_box: Option<u64>,
    /// A guest: the question was put off this join, and is not shown again until the next.
    pub joint_put_off: bool,
    /// The host: the story hold the corner line was shown for (the NPC, when the hold began), so one
    /// hold says it once ([`story_wait_notice`]).
    pub wait_told: Option<(FormId, u64)>,
    /// The host: each guest's character and choice ([`Shared::JointChoice`]), by id.
    pub joint_peers: std::collections::BTreeMap<u8, (u64, bool)>,
    /// The host: the questlines each guest sits out ([`Shared::JointChoice`]), by id
    /// (docs/design/coop-quest-sync.md §5).
    pub joint_sat_out: std::collections::BTreeMap<u8, u64>,
    /// A guest: the choice last sent to the host (sync on, lines sat out); sent again
    /// when the lobby's toggle or Questlines menu changes it.
    pub joint_sent_as: Option<(bool, u64)>,
    /// A guest: when the last [`Shared::JointChoice`] went; the host lets one in a second
    /// through ([`JOINT_EVERY`]), so a quicker change waits here and its latest goes.
    pub joint_sent_at: Option<std::time::Instant>,
    /// A guest: `NVF_COOP_JOINT` answered the join question this session (once, so the
    /// lobby's toggle can change it after).
    pub joint_env_taken: bool,
    /// The host: each other player's actor in this world, by id (nvforever `coop`).
    pub peer_actors: std::collections::BTreeMap<u8, FormId>,
    /// The host: where each other player is by the pose heard of it (space, feet; nvforever
    /// `coop`). A stand-in actor's place is stale while its player is away from this world.
    pub peer_spots: std::collections::BTreeMap<u8, (u32, [f32; 3])>,
    /// The other players in the session now, connected or not, and those heard from
    /// now (not lost), by id (nvforever `coop`).
    pub present: std::collections::BTreeSet<u8>,
    pub connected: std::collections::BTreeSet<u8>,
    /// The other players' names, by id (nvforever `coop`).
    pub peer_names: std::collections::BTreeMap<u8, String>,
    /// The host: the players that dropped, and what they would have got ([`Returns`]).
    pub returns: Returns,
    /// A guest: the quests it was told the host went on without it in.
    pub unshared_told: std::collections::BTreeSet<u32>,
    /// A guest: stage offers and their gifts heard before the guest's own
    /// game was kept (`save::SoloBase`), and since when.
    /// Taken in order once it is kept, at most [`HOLD_FOR`] later (design:
    /// a returning guest's catch-up stages were lost this way).
    pub held: Vec<Shared>,
    pub held_since: Option<std::time::Instant>,
}

impl CoopProgress {
    /// A slot started over. Preserve the old character's backlog even if the
    /// slot was never empty between two updates.
    pub fn forget_join(&mut self, id: u8) {
        self.inbox.retain(|(from, item)| *from != id || !matches!(item, Shared::JointChoice { .. }));
        self.returns.keep_copy(id, None);
        self.keep_unsent(id);
        self.returns.waiting.remove(&id);
        // Credits are for an actor in the old run. A replacement must
        // neither receive them nor claim the old slot's pending offers.
        self.outbox.retain_mut(|w| match w {
            Shared::KillCredit { to, .. } | Shared::HitCredit { to, .. } | Shared::Loan { who: to, lent: true, .. } => *to != id,
            Shared::Stage { to, .. } if id < 8 => {
                *to &= !(1 << id);
                *to != 0
            }
            _ => true,
        });
        self.joint_peers.remove(&id);
        self.joint_sat_out.remove(&id);
    }

    /// Preserve addressed offers, broadcast progress and undelivered
    /// catch-up in collection order if the link drops before dispatch.
    fn keep_unsent(&mut self, id: u8) {
        let Some(&join) = self.joint_peers.get(&id) else {
            self.outbox.retain(|w| !matches!(w, Shared::For { to, .. } if *to == id));
            return;
        };
        // If already away, Returns::record kept the broadcasts at collection.
        let just_left = !self.returns.away.contains_key(&join.0);
        let left = [(id, join)].into();
        self.returns.track(&left, &default(), &self.peer_names, std::time::Instant::now());
        self.returns.note_sat_out(&left, &self.joint_sat_out);
        let Some(away) = self.returns.away.get_mut(&join.0) else { return };
        self.outbox.retain(|item| {
            let (copy, live) = match item {
                Shared::For { to, what } if *to == id => (what.as_ref(), false),
                Shared::Stage { to, .. } if just_left && id < 8 && *to & (1 << id) != 0 => (item, true),
                Shared::Reward { .. } | Shared::Gift { .. } | Shared::QuestEnded { .. } if just_left => (item, true),
                Shared::Loan { who, lent: false, .. } if just_left && *who != id => (item, true),
                _ => return true,
            };
            if away.backlog.len() < Returns::KEEP_MAX {
                away.backlog.push((copy.clone(), 0));
            }
            live
        });
    }

    /// Awards sent to slot `id` and never acknowledged (#11273): ahead of what its character
    /// missed since, or of what waits for the slot while the loss is not noticed yet. One that
    /// did arrive is refused by its number in the guest's game.
    pub fn keep_unacked(&mut self, id: u8, unacked: Vec<Shared>) {
        // The same award live and in a catch-up, both on the way.
        let mut awards: Vec<Shared> = Vec::new();
        for w in unacked {
            if !awards.contains(&w) {
                awards.push(w);
            }
        }
        if let Some(away) = self.joint_peers.get(&id).and_then(|(character, _)| self.returns.away.get_mut(character)) {
            awards.retain(|w| !away.backlog.iter().any(|(kept, _)| kept == w));
            awards.truncate(Returns::KEEP_MAX.saturating_sub(away.backlog.len()));
            away.backlog.splice(0..0, awards.into_iter().map(|w| (w, 0)));
            return;
        }
        let waiting = self.returns.waiting.entry(id).or_default();
        let mut awards: Vec<_> = awards.into_iter().map(|w| Shared::For { to: id, what: Box::new(w) }).filter(|w| !waiting.contains(w)).collect();
        awards.truncate(Returns::KEEP_MAX.saturating_sub(waiting.len()));
        waiting.splice(0..0, awards);
        if waiting.is_empty() {
            self.returns.waiting.remove(&id);
        }
    }

    /// Both a new character's deferred broadcasts and a return's addressed
    /// catch-up stay queued until that stream accepts them. A full stream
    /// holds only its own suffix, ahead of later live progress.
    pub fn send_waiting(&mut self, mut send: impl FnMut(u8, &Shared) -> bool) {
        for &id in &self.connected {
            let Some((character, _)) = self.joint_peers.get(&id) else { continue };
            if self.returns.away.contains_key(character) {
                continue;
            }
            if let Some(items) = self.returns.waiting.get_mut(&id) {
                let accepted = items.iter().take_while(|w| send(id, w)).count();
                items.drain(..accepted);
                if items.is_empty() {
                    self.returns.waiting.remove(&id);
                }
            }
        }
    }

    /// Append behind an identified player's blocked prefix, if any.
    pub fn defer_if_blocked(&mut self, id: u8, item: &Shared) -> bool {
        if !self.joint_peers.contains_key(&id) {
            return false;
        }
        let Some(waiting) = self.returns.waiting.get_mut(&id) else { return false };
        if waiting.len() < Returns::KEEP_MAX {
            waiting.push(item.clone());
        }
        true
    }

    pub fn has_waiting(&self) -> bool {
        !self.returns.waiting.is_empty()
    }

    /// Restrict live delivery while a catch-up overlaps this broadcast.
    /// A lost stream may resume without resetting its reliable queue.
    /// A returning character needs the stage before its gift, even if
    /// the slot connects before its JointChoice arrives.
    pub fn live_recipients(&mut self, item: &Shared) -> Option<Vec<u8>> {
        if self.role != Role::Host || (self.returns.away.is_empty() && self.returns.waiting.is_empty())
            || !matches!(item, Shared::Stage { .. } | Shared::Gift { .. } | Shared::Loan { lent: false, .. } | Shared::QuestEnded { .. })
        {
            return None;
        }
        let mut ids = Vec::new();
        for id in self.connected.clone() {
            if matches!(item, Shared::Stage { to, .. } if id >= 8 || *to & (1 << id) == 0)
                || matches!(item, Shared::Loan { who, .. } if *who == id)
                || self.defer_if_blocked(id, item)
            {
                continue;
            }
            if matches!(item, Shared::Stage { .. }) {
                ids.push(id);
            } else if let Some((character, _)) = self.joint_peers.get(&id) {
                if !self.returns.away.contains_key(character) {
                    ids.push(id);
                }
            } else if self.returns.away.is_empty() && !self.returns.waiting.contains_key(&id) {
                ids.push(id);
            } else {
                let waiting = self.returns.waiting.entry(id).or_default();
                if waiting.len() < Returns::KEEP_MAX {
                    waiting.push(item.clone());
                }
            }
        }
        Some(ids)
    }

    /// Drain after refreshing the connected slots for this frame.
    pub fn take_outbox(&mut self) -> Vec<Shared> {
        if self.role == Role::Host && self.outbox.iter().any(|w| matches!(w,
            Shared::Reward { .. } | Shared::Gift { .. } | Shared::Loan { lent: false, .. } | Shared::Stage { .. } | Shared::QuestEnded { .. } | Shared::For { .. }
        )) {
            let lost: Vec<_> = self.joint_peers.keys().copied().filter(|id| !self.connected.contains(id)).collect();
            for id in lost {
                self.keep_unsent(id);
            }
            // A returning slot may get a live broadcast before its character
            // is known. Mark only that exact award in each overlapping backlog.
            // The sender keeps the replay for numbered links and failed sends.
            if !self.returns.away.is_empty() {
                let slots = self.connected.iter().filter(|&&id| id < 8).fold(0u8, |mask, &id| mask | (1 << id));
                for w in &self.outbox {
                    if let Shared::Reward { award, .. } = w {
                        self.returns.live(*award, slots);
                    }
                }
            }
        }
        // A returned character's backlog joins the same retry path as
        // deferred gifts. keep_unsent above first removes any lost slots.
        if self.role == Role::Host {
            self.outbox.retain(|w| {
                let Shared::For { to, .. } = w else { return true };
                self.returns.waiting.entry(*to).or_default().push(w.clone());
                false
            });
        }
        std::mem::take(&mut self.outbox)
    }
}

/// How long a guest holds the host's stage offers while its own game is not kept yet.
pub const HOLD_FOR: std::time::Duration = std::time::Duration::from_secs(120);

/// The host's catch-up for players that drop and come back [design: "when
/// someone reconnects they will get whatever they would've gotten had they been there"].
///
/// - A player (its character's stable ID, [`Shared::JointChoice`]) that no connected id
///   answers for any more, lost or gone, is **away** from that moment.
/// - Everything the host sends its players while one is away (stage offers, quest
///   rewards, hand-outs, quests ended) is kept for it, at most [`Returns::KEEP_MAX`], for
///   as long as the host's game runs. So is a reward sent before that and never
///   acknowledged ([`CoopProgress::keep_unacked`]).
/// - When it is back (its connection heard again, or a new join with the same
///   character), it gets all of it, in order, for it alone ([`Shared::For`]): a stage
///   offer only when it shares quest progress this time. Its own game's checks decide
///   each one as they would have then, so the quest stays shared.
/// - For [`Returns::WARN_FOR`] after a player dropped, the host is told when it moves a
///   quest on or turns one in: a warning, never a block (design: "it should warn the host,
///   not prevent").
#[derive(Debug, Default)]
pub struct Returns {
    away: std::collections::BTreeMap<u64, Away>,
    // While a backlog exists a new slot may be its owner. Hold live
    // gifts and endings until JointChoice tells us which stream to use.
    waiting: std::collections::BTreeMap<u8, Vec<Shared>>,
}

#[derive(Debug)]
struct Away {
    name: String,
    /// It shared quest progress when it dropped.
    on: bool,
    /// It sat out a questline then.
    sat_out: bool,
    since: std::time::Instant,
    // Item and the slots already sent this award without a number.
    backlog: Vec<(Shared, u8)>,
    warned: std::collections::BTreeSet<u32>,
}

/// A player back: its id, name and what it gets.
#[derive(Debug, PartialEq)]
pub struct Back {
    pub id: u8,
    pub name: String,
    pub items: Vec<Shared>,
}

impl Returns {
    /// How long after a drop the host is warned about moving quests on.
    pub const WARN_FOR: std::time::Duration = std::time::Duration::from_secs(60);
    /// At most this much is kept for one player.
    pub const KEEP_MAX: usize = 2000;

    fn live(&mut self, award: u64, slots: u8) {
        for a in self.away.values_mut() {
            if let Some((_, sent)) = a.backlog.iter_mut().rev().find(|(w, _)| matches!(w, Shared::Reward { award: n, .. } if *n == award)) {
                *sent |= slots;
            }
        }
    }

    /// Keep the catch-up for a numbered or refused send, or for a new occupant.
    pub fn keep_copy(&mut self, id: u8, award: Option<u64>) {
        if id >= 8 {
            return;
        }
        for a in self.away.values_mut() {
            for (w, sent) in a.backlog.iter_mut().rev() {
                if award.is_none() || matches!(w, Shared::Reward { award: n, .. } if Some(*n) == award) {
                    *sent &= !(1 << id);
                    if award.is_some() {
                        break;
                    }
                }
            }
        }
    }

    /// Who went away and who came back: `joint` is each player's character and choice by
    /// id, `connected` the ids heard from now. Returns the names of the newly away, and
    /// the players back with their catch-up.
    pub fn track(&mut self, joint: &std::collections::BTreeMap<u8, (u64, bool)>, connected: &std::collections::BTreeSet<u8>, names: &std::collections::BTreeMap<u8, String>, now: std::time::Instant) -> (Vec<String>, Vec<Back>) {
        let here = |ch: u64| joint.iter().find(|(id, (c, _))| *c == ch && connected.contains(id)).map(|(id, (_, on))| (*id, *on));
        let mut gone = Vec::new();
        for (id, &(ch, on)) in joint {
            if here(ch).is_none() && !self.away.contains_key(&ch) {
                let name = names.get(id).cloned().unwrap_or_else(|| trf("Player {n}", &[("n", &(id + 1))]));
                gone.push(name.clone());
                // A retry belongs to the character. Strip the old slot before
                // the next return addresses it, possibly to a different id.
                let backlog = self.waiting.remove(id).unwrap_or_default().into_iter().map(|w| match w {
                    Shared::For { what, .. } => (*what, 0),
                    w => (w, 0),
                }).collect();
                self.away.insert(ch, Away { name, on, sat_out: false, since: now, backlog, warned: Default::default() });
            }
        }
        let mut back = Vec::new();
        let chars: Vec<u64> = self.away.keys().copied().collect();
        for ch in chars {
            let Some((id, on)) = here(ch) else { continue };
            let Some(a) = self.away.remove(&ch) else { continue };
            self.waiting.remove(&id);
            let items = a
                .backlog
                .into_iter()
                .filter_map(|(w, sent)| match w {
                    Shared::Reward { .. } if id < 8 && sent & (1 << id) != 0 => None,
                    Shared::Stage { quest, stage, line, line_end, prior, .. } if on && id < 8 => Some(Shared::Stage { quest, stage, line, line_end, prior, to: 1 << id }),
                    Shared::Stage { .. } => None,
                    // A take-back kept while away or behind a full stream
                    // still applies if the player returns in the actor's slot.
                    Shared::Loan { id, item, count, quest, lent: false, .. } => Some(Shared::Loan { id, item, count, quest, who: 0, lent: false }),
                    w => Some(w),
                })
                .map(|w| Shared::For { to: id, what: Box::new(w) })
                .collect();
            back.push(Back { id, name: names.get(&id).cloned().unwrap_or(a.name), items });
        }
        (gone, back)
    }

    /// Keeps `what`, just sent to the players here, for each player away; returns the
    /// host's warnings: one per quest and player while that player dropped less than
    /// [`Returns::WARN_FOR`] ago. `quest_name` names a quest the Pip-Boy lists.
    pub fn record(&mut self, what: &Shared, quest_name: impl Fn(u32) -> Option<String>, now: std::time::Instant) -> Vec<String> {
        let quest = match what {
            Shared::Stage { quest, .. } | Shared::QuestEnded { quest, .. } => Some(*quest),
            Shared::Reward { quest, .. } | Shared::Gift { quest, .. } => Some(*quest).filter(|q| *q != 0),
            Shared::Loan { quest, lent: false, .. } => Some(*quest).filter(|q| *q != 0),
            _ => return Vec::new(),
        };
        let mut warn = Vec::new();
        for a in self.away.values_mut() {
            if a.backlog.len() < Self::KEEP_MAX {
                a.backlog.push((what.clone(), 0));
            }
            let Some(q) = quest else { continue };
            let since = now.saturating_duration_since(a.since);
            if since < Self::WARN_FOR && a.warned.insert(q) {
                if let Some(n) = quest_name(q) {
                    warn.push(trf("{name} dropped {secs} s ago: they get {quest} when they are back", &[("name", &a.name), ("secs", &since.as_secs().max(1)), ("quest", &n)]));
                }
            }
        }
        warn
    }

    /// Whether each player away sat out a questline (`sat_out`: masks by id), while its id's
    /// entries are still there: they go once it has left.
    pub fn note_sat_out(&mut self, joint: &std::collections::BTreeMap<u8, (u64, bool)>, sat_out: &std::collections::BTreeMap<u8, u64>) {
        for (id, (ch, _)) in joint {
            if let Some(a) = self.away.get_mut(ch) {
                a.sat_out = sat_out.get(id).is_some_and(|m| *m != 0);
            }
        }
    }

    /// Players away now.
    pub fn away(&self) -> usize {
        self.away.len()
    }

    /// Whether a player away shared quest progress (its stages must still be offered,
    /// `fnv_game::Game::coop_joint_away`).
    pub fn away_sharing(&self) -> bool {
        self.away.values().any(|a| a.on)
    }

    /// Whether a player away shared quest progress and sat out a questline.
    pub fn away_sitting_out(&self) -> bool {
        self.away.values().any(|a| a.on && a.sat_out)
    }
}

/// A guest's hand-outs taken and not yet told: their lines ([`gift_lines`]) wait until
/// no hand-out has come for [`HandOuts::HOLD`], so a stack the host's script adds a piece
/// at a time is one line even when the pieces arrive over several frames (design: Doc
/// Mitchell's 22 single 9mm rounds came in two frames 5 ms apart, "9mm Round (7)" then
/// "9mm Round (15)") [design].
#[derive(Debug, Default)]
pub struct HandOuts {
    pending: Vec<(u32, String, i32)>,
    last: Option<std::time::Instant>,
}

impl HandOuts {
    /// How long the lines wait for more of the same hand-out.
    pub const HOLD: std::time::Duration = std::time::Duration::from_millis(500);

    pub fn add(&mut self, now: std::time::Instant, item: u32, name: String, n: i32) {
        self.pending.push((item, name, n));
        self.last = Some(now);
    }

    /// The lines to show now: all of them once [`Self::HOLD`] has passed since the last.
    pub fn due(&mut self, host: &str, now: std::time::Instant) -> Vec<String> {
        match self.last {
            Some(t) if now.duration_since(t) >= Self::HOLD => {
                self.last = None;
                gift_lines(host, &std::mem::take(&mut self.pending))
            }
            _ => Vec::new(),
        }
    }
}

/// What a game does about its own save just written ([`SharedSaves::saved`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Announce {
    /// Tell the others to save too.
    Tell,
    /// One another player asked for: already shared.
    Followed,
    /// An autosave right after a shared save: not told.
    Quiet,
}

/// What the host's all-down watch asks for ([`SharedSaves::down`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownStep {
    Wait,
    /// Tell the guests to load their last shared save.
    TellReload,
    /// Load this game's last shared save.
    Load(PathBuf),
    /// Everyone is down and there is no shared save to go back to.
    NoSave,
}

/// The shared saves' bookkeeping (module notes); pure, so it is tested alone.
#[derive(Debug, Clone, Default)]
pub struct SharedSaves {
    /// Saves another player asked for, still to be asked of the save system.
    pub waiting: Vec<SaveKind>,
    /// Saves asked for because another player saved: not announced when written.
    following: Vec<PathBuf>,
    /// When this game last asked for followed saves ([`FOLLOW_WINDOW`]).
    followed_at: Option<f64>,
    followed_print: u64,
    polled_at: f64,
    /// The last shared save, and when it was written (seconds).
    pub last: Option<PathBuf>,
    last_at: Option<f64>,
    /// The host's all-down watch: since when everyone is down, and when the reload was told.
    down_since: Option<f64>,
    told_at: Option<(f64, PathBuf)>,
    loaded: bool,
    told_no_save: bool,
    /// A guest's watch while down alone: since when, and whether it loaded or said so.
    alone_since: Option<f64>,
    alone_done: bool,
    /// A guest told to load the last shared save: heard, and since when it is loading
    /// ([`RELOAD_UNDER_WAY`]).
    reload_heard: bool,
    reload_at: Option<f64>,
}

impl SharedSaves {
    /// Another player saved `kind`: this game saves it too (once, however often heard
    /// before it could).
    pub fn heard_save(&mut self, kind: SaveKind) {
        // Heard again: it is the latest, and the one kept.
        self.waiting.retain(|k| *k != kind);
        self.waiting.push(kind);
    }

    /// The saves to ask of the save system now, at `now` (real seconds). A quicksave
    /// inside the [`FOLLOW_WINDOW`] after the last followed one waits (merged), unless
    /// `flush` (the game quits or loads) or the character changed since then (`print`,
    /// asked at most every [`CHANGE_POLL`] seconds); every other kind goes at once.
    pub fn due(&mut self, now: f64, flush: bool, mut print: impl FnMut() -> u64) -> Vec<SaveKind> {
        if self.waiting.is_empty() {
            return Vec::new();
        }
        let mut hold = !flush && self.waiting.contains(&SaveKind::Quick) && self.followed_at.is_some_and(|t| now - t < FOLLOW_WINDOW);
        if hold && now - self.polled_at >= CHANGE_POLL {
            self.polled_at = now;
            hold = print() == self.followed_print;
        }
        let (kept, due): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting).into_iter().partition(|k| hold && *k == SaveKind::Quick);
        self.waiting = kept;
        if due.contains(&SaveKind::Quick) {
            self.followed_at = Some(now);
            self.followed_print = print();
        }
        due
    }

    /// The game is about to load a save: a held save of a kind for which `loading` is true
    /// is dropped, not flushed (the load reads that very file, and flushing would write this
    /// game's own state into it first).
    pub fn forget_loading(&mut self, loading: impl Fn(SaveKind) -> bool) {
        self.waiting.retain(|k| !loading(*k));
    }

    /// A followed save was asked for, to be written at `path`.
    pub fn following(&mut self, path: PathBuf) {
        self.following.push(path);
    }

    /// This game wrote the save at `path` (`auto`: an autosave or system save) at `now`.
    pub fn saved(&mut self, path: &Path, auto: bool, now: f64) -> Announce {
        let what = if let Some(i) = self.following.iter().position(|p| p == path) {
            self.following.remove(i);
            Announce::Followed
        } else if auto && self.last_at.is_some_and(|t| now - t < AUTO_QUIET) {
            Announce::Quiet
        } else {
            Announce::Tell
        };
        if what != Announce::Quiet {
            self.last = Some(path.to_path_buf());
            self.last_at = Some(now);
        }
        what
    }

    /// The host's watch, each frame: `all_down` now, at `now` (seconds).
    pub fn down(&mut self, all_down: bool, now: f64) -> DownStep {
        // Guests can disappear or respawn as soon as they hear the order.
        // Finish that same reload before considering a change of roster.
        if let Some((t, path)) = &self.told_at {
            if now - t < RELOAD_DELAY {
                return DownStep::Wait;
            }
            let path = path.clone();
            self.told_at = None;
            self.loaded = true;
            return DownStep::Load(path);
        }
        if !all_down {
            self.down_since = None;
            self.told_at = None;
            self.loaded = false;
            self.told_no_save = false;
            return DownStep::Wait;
        }
        let since = *self.down_since.get_or_insert(now);
        if self.loaded || now - since < DOWN_HOLD {
            return DownStep::Wait;
        }
        let Some(path) = self.last.clone() else {
            if self.told_no_save {
                return DownStep::Wait;
            }
            self.told_no_save = true;
            return DownStep::NoSave;
        };
        self.told_at = Some((now, path));
        DownStep::TellReload
    }
}

impl SharedSaves {
    /// A guest's watch, each frame: down with nobody near (`alone`) at `now`.
    pub fn alone(&mut self, alone: bool, now: f64) -> DownStep {
        if std::mem::take(&mut self.reload_heard) {
            self.reload_at = Some(now);
        }
        // Everyone's reload is on its way (the host, loading too, is gone for a while):
        // this game's own save is not loaded over it.
        let reloading = self.reload_at.is_some_and(|t| now - t < RELOAD_UNDER_WAY);
        if !alone || reloading {
            self.alone_since = None;
            self.alone_done = false;
            return DownStep::Wait;
        }
        let since = *self.alone_since.get_or_insert(now);
        if self.alone_done || now - since < ALONE_HOLD {
            return DownStep::Wait;
        }
        self.alone_done = true;
        match self.last.clone() {
            Some(path) => DownStep::Load(path),
            None => DownStep::NoSave,
        }
    }
}

/// Every player is down: this one, and each other one down or lost (nobody left to
/// revive); `others` is (down, lost) per other player, and there must be one.
pub fn everyone_down(me_down: bool, others: impl IntoIterator<Item = (bool, bool)>) -> bool {
    let mut any = false;
    for (down, lost) in others {
        any = true;
        if !down && !lost {
            return false;
        }
    }
    me_down && any
}

/// The save request a followed save of `kind` makes (a manual save gets a new name).
fn follow_request(kind: SaveKind, cfg: &SaveConfig) -> SaveRequest {
    let name = match kind {
        SaveKind::Quick => fnv_save::QUICK_NAME.to_string(),
        SaveKind::Auto => fnv_save::AUTO_NAME.to_string(),
        SaveKind::System => fnv_save::SYSTEM_NAME.to_string(),
        SaveKind::Manual => crate::pause::new_save_name(cfg),
    };
    SaveRequest { name, kind }
}

fn stamp() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u32)
}

pub struct CoopProgressPlugin;

impl Plugin for CoopProgressPlugin {
    fn build(&self, app: &mut App) {
        let mut p = CoopProgress::default();
        p.saves.last = std::env::var_os(SHARED_ENV).map(PathBuf::from).filter(|p| p.exists());
        app.insert_resource(p).add_systems(Update, (quest_sync_asks, take_inbox, joint_question, joint_box, joint_notice, rewards, announce_saves, story_wait_notice, all_down, alone_down, quest_sync_view).chain().in_set(crate::PlaySet::Ui)).add_systems(Update, follow_saves.after(crate::PlaySet::Ui)).add_systems(Last, follow_on_exit.before(crate::save::flush_on_exit));
    }
}

/// The corner line for a quest reward the host's completion brought: the quest by its shown
/// name, or "a quest" when it has none (an editor ID is not for the player's eyes).
fn reward_line(host: &str, quest: Option<&str>, xp: impl std::fmt::Display, caps: u32) -> String {
    let caps = if caps > 0 { trf(", +{n} caps", &[("n", &caps)]) } else { String::new() };
    match quest {
        Some(q) => trf("{host} completed {quest}: +{xp} XP{caps}", &[("host", &host), ("quest", &q), ("xp", &xp), ("caps", &caps)]),
        None => trf("{host} completed a quest: +{xp} XP{caps}", &[("host", &host), ("xp", &xp), ("caps", &caps)]),
    }
}

/// The name a hand-out's line shows: the item's FULL, as the player sees it elsewhere;
/// its Editor ID only when it has none (design showed an editor ID there).
fn item_label(full_names: &std::collections::HashMap<FormId, String>, item: FormId, edid: impl FnOnce() -> String) -> String {
    full_names.get(&item).filter(|n| !n.is_empty()).cloned().unwrap_or_else(edid)
}

fn say(corner: &mut Option<ResMut<crate::corner_messages::CornerMessages>>, n: String) {
    info!("co-op: {n}");
    if let Some(c) = corner.as_mut() {
        c.push(n.into());
    }
}

/// Exercise the real progress mailboxes in combat tests without the save and UI systems.
#[cfg(test)]
pub(crate) fn add_credit_systems(app: &mut App) {
    app.add_message::<LoadRequest>().add_systems(Update, (take_inbox, rewards).chain());
}

/// What the other players sent: rewards taken, saves to follow, the reload.
fn take_inbox(
    mut p: ResMut<CoopProgress>,
    script: Option<ResMut<ScriptState>>,
    mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>,
    mut load: MessageWriter<LoadRequest>,
    mut quest_lines: Option<ResMut<crate::quest_messages::QuestMessages>>,
    (mut sim, solo): (Option<ResMut<crate::sim::SimState>>, Option<Res<crate::save::SoloBase>>),
) {
    let p = &mut *p;
    let mut script = script;
    // The host by its name in the lobby (nvforever `coop`).
    let host_name = p.peer_names.get(&0).filter(|n| !n.is_empty()).cloned();
    let now = std::time::Instant::now();
    if p.role != Role::Guest {
        p.unshared_told.clear();
    }
    // The host's catch-up for this player ([`Returns`]): taken as if heard now, in order.
    let mut caught_up = 0;
    let (role, me) = (p.role, p.my_id);
    let inbox: Vec<(u8, Shared)> = std::mem::take(&mut p.inbox)
        .into_iter()
        .filter_map(|(id, w)| match w {
            Shared::For { to, what } if id == 0 && role == Role::Guest && me == Some(to) => {
                caught_up += 1;
                Some((0, *what))
            }
            Shared::For { .. } => None,
            w => Some((id, w)),
        })
        .collect();
    // Stage offers held until this game is kept as the guest's own: first, in order.
    let kept = solo.is_some();
    let mut inbox = inbox;
    if role != Role::Guest {
        p.held.clear();
        p.held_since = None;
    } else if kept && !p.held.is_empty() {
        info!("co-op: {} held offers and gifts taken now this game is kept as its own", p.held.len());
        let mut all: Vec<(u8, Shared)> = std::mem::take(&mut p.held).into_iter().map(|w| (0, w)).collect();
        all.append(&mut inbox);
        inbox = all;
        p.held_since = None;
    }
    if caught_up > 0 {
        let host = host_name.as_deref().unwrap_or(tr("The host"));
        say(&mut corner, trf("Back with {host}: caught up on what you missed", &[("host", &host)]));
        info!("co-op: {caught_up} catch-up messages from the host");
    }
    // Optional early quest completion rewards from the host (#8652): paid on first receipt
    // and recorded in CoopAwards so the later reliable Shared::Reward pays only the remainder.
    let early_inbox = std::mem::take(&mut p.early_inbox);
    if p.role == Role::Guest {
        for r in early_inbox {
            let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
                warn!("co-op: an early quest reward came before the scripts run: {} XP, {} caps skipped", r.xp, r.caps);
                continue;
            };
            let quest = FormId(r.quest);
            let name = rt.game.data.name(quest);
            let host = host_name.as_deref().unwrap_or("The host").to_string();
            // Sync off still takes every reward (design §3), so the early part is paid then too.
            if !rt.game.coop_takes_quest_reward((quest != fnv_game::coop_rewards::SCRIPT_XP).then_some(quest)) {
                info!("co-op: the host's early reward for {name} ({} XP, {} caps): not taken, this player does not sync it", r.xp, r.caps);
                continue;
            }
            if rt.game.coop_reward_done_here(quest) {
                info!("co-op: the host completed {name} (early, {} XP, {} caps): this player completed it in its own game", r.xp, r.caps);
                continue;
            }
            // Only stage caps can already be in the guest's inventory. Take
            // the XP now and let the reliable award settle those caps.
            let caps_i32 = if rt.game.coop_rewards.choice.pays(rt.game.frame, quest) { 0 } else { r.caps.min(i32::MAX as u32) as i32 };
            let taken = match sim.as_deref_mut() {
                Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.take_coop_early_reward(r.award, f64::from(r.xp), caps_i32)),
                None => Err("no simulation world".to_string()),
            };
            match taken {
                Ok(None) => info!("co-op: the host's early reward for {name} (award {}, {} XP, {} caps): already taken", r.award, r.xp, r.caps),
                Ok(Some(gained)) => {
                    let shown = rt.game.data.quests.get(&quest).and_then(|d| d.name.clone()).filter(|n| !n.trim().is_empty());
                    say(&mut corner, reward_line(&host, shown.as_deref(), gained, caps_i32 as u32));
                }
                Err(e) => warn!("co-op: the early reward for {name} could not be given: {e}"),
            }
        }
    }
    for (id, what) in inbox {
        match what {
            Shared::Reward { quest, award, xp, caps } if p.role == Role::Guest && id == 0 => {
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
                    warn!("co-op: a quest reward came before the scripts run: {xp} XP, {caps} caps lost");
                    continue;
                };
                let name = rt.game.data.name(FormId(quest));
                let host = host_name.as_deref().unwrap_or("The host").to_string();
                // A sat-out line (sync on) skips the reward; sync off still takes completion
                // XP, caps and loose script XP (docs/design/coop-quest-sync.md §3).
                if !rt.game.coop_takes_quest_reward((FormId(quest) != fnv_game::coop_rewards::SCRIPT_XP).then_some(FormId(quest))) {
                    info!("co-op: the host's reward for {name} ({xp} XP, {caps} caps): not taken, this player does not sync it");
                    rt.game.coop_rewards.choice.caps_left(rt.game.frame, FormId(quest), caps.min(i32::MAX as u32) as i32);
                    continue;
                }
                // Completed in this player's own game: its reward was this player's then
                // (`fnv_game::coop_rewards::REPEAT_DONE_REWARDS`).
                if rt.game.coop_reward_done_here(FormId(quest)) {
                    info!("co-op: the host completed {name} ({xp} XP, {caps} caps): this player completed it in its own game");
                    continue;
                }
                // Into the played world (`crate::script::with_world`): outside it the
                // runtime holds a stand-in, whose caps no menu shows (a guest's +50 caps
                // never reached its Pip-Boy [design: a found bug]).
                let caps_i32 = caps.min(i32::MAX as u32) as i32;
                let taken = match sim.as_deref_mut() {
                    Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.take_coop_award(FormId(quest), award, xp as f64, caps_i32)),
                    None => Err("no simulation world".to_string()),
                };
                match taken {
                    Ok(None) => info!("co-op: the host's reward for {name} ({xp} XP, {caps} caps): already taken for this completion"),
                    // (`fnv_game::coop_rewards::ChoicePay`.)
                    Ok(Some((gained, 0))) if gained <= 0.0 => info!("co-op: the host's reward for {name} ({xp} XP, {caps} caps): this player's own terminal choice paid it"),
                    // Script XP no completion claimed (`fnv_game::coop_rewards::SCRIPT_XP`).
                    Ok(Some((gained, _))) if FormId(quest) == fnv_game::coop_rewards::SCRIPT_XP => say(&mut corner, trf("+{xp} XP, earned with {host}", &[("xp", &gained), ("host", &host)])),
                    // The host by its character's name (its name in the lobby).
                    // The quest's COMPLETED line came with its own message ([`Shared::QuestEnded`]).
                    // By the quest's shown name (its FULL), never its editor ID ("VMS19" on
                    // screen [design: a found bug]); a quest with none: "a quest".
                    Ok(Some((gained, rem_caps))) => {
                        let shown = rt.game.data.quests.get(&FormId(quest)).and_then(|d| d.name.clone()).filter(|n| !n.trim().is_empty());
                        say(&mut corner, reward_line(&host, shown.as_deref(), gained, rem_caps.max(0) as u32))
                    }
                    Err(e) => warn!("co-op: the reward for {name} could not be given: {e}"),
                }
            }
            // A quest unique can only be accepted after its offer. If the
            // guest is still loading, keep that order across frames too.
            // A take-back must also wait for a held gift of that item,
            // even when another quest asks for it.
            pending @ (Shared::Gift { .. } | Shared::Loan { lent: false, .. })
                if role == Role::Guest && id == 0 && p.held.iter().any(|held| match (held, &pending) {
                    (Shared::Stage { quest: q, .. }, Shared::Gift { quest, .. }) => q == quest,
                    (Shared::Gift { item: i, .. }, Shared::Loan { item, .. }) => i == item,
                    _ => false,
                }) =>
            {
                if p.held.len() < Returns::KEEP_MAX && p.held_since.is_some_and(|t| now.saturating_duration_since(t) < HOLD_FOR) {
                    p.held.push(pending);
                }
            }
            Shared::Gift { batch, item, count, quest, stage } if p.role == Role::Guest && id == 0 => {
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
                    warn!("co-op: a hand-out came before the scripts run: {count} of {} lost", FormId(item));
                    continue;
                };
                let name = item_label(&rt.game.data.full_names, FormId(item), || rt.game.data.name(FormId(item)));
                let gift = fnv_game::coop_rewards::Gift { batch, item: FormId(item), count: count as i32, quest: (quest != 0).then_some(FormId(quest)), stage: (stage != u32::MAX).then_some(stage as i32) };
                // Not shared: only the gear of an add-on checkpoint that holds this player's items.
                if !rt.game.coop_takes_quest(gift.quest) {
                    if !rt.game.coop_checkpoint_lends(&gift) {
                        info!("co-op: the host's hand-out {name} ({count}): not taken, this player does not sync {}", rt.game.data.name(FormId(quest)));
                        continue;
                    }
                    info!("co-op: the host's hand-out {name} ({count}): lent while the add-on's checkpoint holds this player's items, this player does not sync {}", rt.game.data.name(FormId(quest)));
                }
                // Caravan cards (Ringo's deck: 54 of them) join the player's cards; one
                // corner line for the first, not one per card.
                let card = rt.game.data.caravan_cards.contains_key(&FormId(item));
                let first_card = card && rt.game.player.caravan.cards.is_empty();
                let done_here = rt.game.coop_gift_done_here(&gift);
                // Into the played world, as the reward above; an online guest keeps its
                // own.
                let every = false;
                let taken = match sim.as_deref_mut() {
                    Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.take_coop_gift_as(&gift, &mut p.gift_batch, every)),
                    None => Err("no simulation world".to_string()),
                };
                match taken {
                    Ok(0) if done_here => info!("co-op: the host's hand-out {name} ({count}): this player did {} in its own game", rt.game.data.name(FormId(quest))),
                    Ok(0) => info!("co-op: the host's hand-out {name} ({count}): this player has its own"),
                    Ok(_) if card && !first_card => {}
                    Ok(_) if card => say(&mut corner, trf("{host} handed out Caravan cards", &[("host", &host_name.as_deref().unwrap_or(tr("The host")))])),
                    Ok(n) => {
                        debug!("co-op: the host's hand-out {name}: {n} taken (batch {batch})");
                        p.hand_outs.add(now, item, name, n);
                    }
                    Err(e) => warn!("co-op: the hand-out {name} could not be given: {e}"),
                }
            }
            Shared::Loan { id: note, item, count, quest, who, lent } if p.role == Role::Guest && id == 0 => {
                let mine = me == Some(who);
                if lent != mine {
                    continue;
                }
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
                    warn!("co-op: a quest's loan came before the scripts run: {count} of {} not noted", FormId(item));
                    continue;
                };
                let name = item_label(&rt.game.data.full_names, FormId(item), || rt.game.data.name(FormId(item)));
                let quest = (quest != 0).then_some(FormId(quest));
                let loan = fnv_game::coop_loans::Loan { item: FormId(item), count: count.min(i32::MAX as u32) as i32, quest };
                if lent {
                    if rt.game.coop_note_loan(note, loan) {
                        info!("co-op: {name} ({count}) is lent to this player");
                    }
                    continue;
                }
                if !rt.game.coop_takes_quest(quest) {
                    info!("co-op: the host's quest took {name} back ({count}): not from this player, it does not sync {}", quest.map_or_else(String::new, |q| rt.game.data.name(q)));
                    continue;
                }
                let taken = match sim.as_deref_mut() {
                    Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.coop_take_back(note, loan)),
                    None => Err("no simulation world".to_string()),
                };
                match taken {
                    Ok(0) => info!("co-op: the host's quest took {name} back ({count}): this player has none that was lent"),
                    // The "removed" line shows as for any item a script takes.
                    Ok(n) => info!("co-op: the host's quest took {name} back: {n} gone from this player"),
                    Err(e) => warn!("co-op: {name} could not be taken back: {e}"),
                }
            }
            // The host's quest completed or failed: listed as done, and its line, in the
            // order the host's quests ended (design: the host showed 10
            // failed quests, the guest none; another: VMS39, completed and failed a second
            // apart, showed neither). Come Fly With Me, not the host's active
            // quest, showed no COMPLETED line on the guest before such lines were sent.
            Shared::QuestEnded { quest, failed } if p.role == Role::Guest && id == 0 => {
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
                    warn!("co-op: the host's quest {} ended before the scripts run", FormId(quest));
                    continue;
                };
                let name = rt.game.data.name(FormId(quest));
                let how = if failed { "failed" } else { "completed" };
                if !rt.game.coop_host_quest_ended(FormId(quest), failed) {
                    info!("co-op: the host {how} {name}: told already");
                    continue;
                }
                // This player's own terminal choice ended it here too, with its line.
                if rt.game.coop_rewards.choice.told(rt.game.frame, FormId(quest), failed) {
                    info!("co-op: the host {how} {name}: this player's own choice showed the line");
                    continue;
                }
                // Listed as the host's world has it; sync off still gets the "Quest completed"
                // line (not "Quest failed"), while a sat-out line gets neither
                // (docs/design/coop-quest-sync.md §3).
                let takes = if failed { rt.game.coop_takes_quest(Some(FormId(quest))) } else { rt.game.coop_takes_quest_reward(Some(FormId(quest))) };
                if !takes {
                    info!("co-op: the host {how} {name}: no line, this player does not sync it");
                    continue;
                }
                let quest_name = rt.game.data.quests.get(&FormId(quest)).and_then(|q| q.name.clone()).filter(|n| !n.trim().is_empty());
                match (quest_lines.as_deref_mut(), quest_name) {
                    (Some(lines), Some(qn)) => {
                        let n = if failed { crate::script_events::QuestNotice::Failed(qn) } else { crate::script_events::QuestNotice::Completed(qn) };
                        if !lines.holds(&n) {
                            info!("co-op: the host's quest: {}", crate::quest_messages::describe(&n));
                            lines.push(n);
                        }
                    }
                    // A quest the Pip-Boy does not list (no name) shows no line in the
                    // host's game either (docs/spec-notes/quest-messages.md §5).
                    _ => info!("co-op: the host {how} {name}: no quest line"),
                }
            }
            Shared::Save { kind, .. } if p.role != Role::Solo => {
                info!("co-op: player {} saved ({kind:?}): this game saves too", id + 1);
                p.saves.heard_save(kind);
            }
            Shared::Reload { .. } if p.role == Role::Guest && id == 0 => match p.saves.last.clone() {
                Some(path) => {
                    say(&mut corner, tr("Everyone is down: back to the last shared save").into());
                    // The save is this game's own spot: the new run goes beside the host
                    // (nvforever `coop::rejoin`).
                    std::env::set_var(REJOIN_ENV, "1");
                    std::env::set_var(SYNC_ENV, "1");
                    p.saves.reload_heard = true;
                    load.write(LoadRequest { path });
                }
                None => say(&mut corner, tr("Everyone is down, and this game has no shared save to go back to").into()),
            },
            // Joint progression (`fnv_game::coop_joint`; coop-shared-progress.md §3).
            Shared::JointChoice { character, on, sat_out } if p.role == Role::Host && id != 0 => {
                let out = fnv_game::coop_questlines::names(sat_out);
                let sitting = if out.is_empty() { String::new() } else { format!(", sitting out {}", out.join(", ")) };
                info!("co-op: player {} shares quest progress: {} (character {character:016x}){sitting}", id + 1, if on { "yes" } else { "no" });
                // Only a disconnected character can move to a different slot.
                if let Some(other) = p.joint_peers.iter().find_map(|(&other, &(ch, _))| (other != id && ch == character).then_some(other)) {
                    if p.connected.contains(&other) {
                        continue;
                    }
                    p.forget_join(other);
                }
                if p.joint_peers.get(&id).is_some_and(|&(old, _)| old != character) {
                    p.forget_join(id);
                }
                p.joint_peers.insert(id, (character, on));
                p.joint_sat_out.insert(id, sat_out);
            }
            Shared::StageResult { quest, stage, taken } if p.role == Role::Host => {
                info!("co-op: player {} {} {} stage {stage}", id + 1, if taken { "claimed" } else { "turned down" }, FormId(quest));
            }
            Shared::Stage { quest, stage, line, line_end, prior, to } if p.role == Role::Guest && id == 0 => {
                if !p.my_id.is_some_and(|m| m < 8 && to & (1 << m) != 0) || p.joint_on != Some(true) {
                    continue;
                }
                // Not kept as its own yet (just joined): held, in order, until it is.
                if !kept || script.as_deref().is_none_or(|s| s.rt.is_none()) {
                    let since = *p.held_since.get_or_insert(now);
                    if now.saturating_duration_since(since) < HOLD_FOR {
                        p.held.push(Shared::Stage { quest, stage, line, line_end, prior, to });
                    } else {
                        warn!("co-op: the host set {} stage {stage}: this game was not kept as its own in {} s, so nothing is claimed", FormId(quest), HOLD_FOR.as_secs());
                    }
                    continue;
                }
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { continue };
                // The guest's own game as it was at join (`save::SoloBase`): its quests decide.
                let Some(own) = solo.as_deref().and_then(|s| s.0.as_deref()).map(|s| &s.game.quests) else {
                    warn!("co-op: the host set {} stage {stage}: this game's own save is not kept, so nothing is claimed", FormId(quest));
                    continue;
                };
                let q = FormId(quest);
                // A line this player sits out: its own save keeps its own stage (the host
                // leaves it out of the offer; one sent before the choice reached it ends here).
                if !rt.game.coop_takes_quest(Some(q)) {
                    info!("co-op: the host set {} stage {stage}: not claimed (this player sits its line out)", rt.game.data.name(q));
                    p.outbox.push(Shared::StageResult { quest, stage, taken: false });
                    continue;
                }
                let offer = fnv_game::coop_joint::StageOffer { quest: q, stage, prior, line: (line != 0).then_some((FormId(line), line_end)), to: Vec::new() };
                let name = rt.game.data.quests.get(&q).and_then(|d| d.name.clone()).filter(|n| !n.trim().is_empty());
                let taken = rt.game.take_joint_offer(own, &offer);
                match &taken {
                    Ok(()) => {
                        info!("co-op: claimed {} stage {stage} for this character's own game", rt.game.data.name(q));
                        let first = rt.game.player.claims.stages.get(&q).is_some_and(|s| s.len() == 1);
                        if let (true, Some(n)) = (first, name) {
                            say(&mut corner, trf("Shared quest progress: {quest}", &[("quest", &n)]));
                        }
                    }
                    Err(why) => {
                        info!("co-op: the host set {} stage {stage}: not claimed ({why})", rt.game.data.name(q));
                        // The host went on without this player [design]: told
                        // once per quest; rewards still come, the quest is not shared.
                        if let (fnv_game::coop_joint::TurnedDown::Missed(_), Some(n)) = (why, name) {
                            if p.unshared_told.insert(quest) {
                                let host = host_name.as_deref().unwrap_or(tr("The host"));
                                say(&mut corner, trf("{host} went on without you: {quest} is no longer shared. You still get XP and caps", &[("host", &host), ("quest", &n)]));
                            }
                        }
                    }
                }
                p.outbox.push(Shared::StageResult { quest, stage, taken: taken.is_ok() });
            }
            Shared::KillCredit { to, target, target_base, npc, xp, karma, killer, infamy } if p.role == Role::Guest && id == 0 && p.my_id == Some(to) => {
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
                    warn!("co-op: a kill credit came before the scripts run: {xp} XP for {} lost", FormId(target));
                    continue;
                };
                let c = fnv_game::coop_kills::KillCredit {
                    player: FormId::PLAYER_REF,
                    target: FormId(target),
                    target_base: (target_base != 0).then_some(FormId(target_base)),
                    npc,
                    xp: f64::from(xp),
                    karma: f64::from(karma),
                    killer,
                    infamy: infamy.iter().map(|(r, d)| (FormId(*r), f64::from(*d))).collect(),
                };
                let got = rt.game.take_coop_kill_credit(&c);
                // What the host sent and what this game made of it: its perks, XP tweak and
                // code mods come between (the `xp:` line before this one) (#6327).
                info!("co-op: kill credit for {}: +{got} XP of the {xp} the host sent, karma {karma:+}{}", FormId(target), if killer { " (the kill)" } else { "" });
                if got > 0.0 {
                    say(&mut corner, trf("+{xp} XP", &[("xp", &got)]));
                }
            }
            Shared::HitCredit { to, target, weapon, part, dealt, critical, crippled } if p.role == Role::Guest && id == 0 && p.my_id == Some(to) => {
                let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else { continue };
                let h = fnv_game::coop_kills::HitCredit {
                    player: FormId::PLAYER_REF,
                    target: FormId(target),
                    weapon: (weapon != 0).then_some(FormId(weapon)),
                    part: (part != u32::MAX).then_some(part),
                    dealt: f64::from(dealt),
                    critical,
                    crippled,
                };
                // Challenge victim filters need the live base of a spawned actor.
                match sim.as_deref_mut() {
                    Some(sim) => crate::script::with_world(rt, sim, |rt| rt.game.take_coop_hit_credit(&h)),
                    None => rt.game.take_coop_hit_credit(&h),
                }
            }
            other => debug!("co-op: dropped {other:?} from player {}", id + 1),
        }
    }
    let host = host_name.as_deref().unwrap_or(tr("The host"));
    for line in p.hand_outs.due(host, now) {
        say(&mut corner, line);
    }
}

/// The corner lines of hand-outs taken together (item, name, count given; [`HandOuts`]):
/// one per item, its counts added up, in the order the items first came. A script that adds a
/// stack a round at a time (Doc Mitchell's 9mm rounds: 25 AddItem calls of 1 [observed: buckallobill, in game, FNV 1.4.0.525])
/// was one uncounted "9mm Round" line. The count in brackets after the name, as this
/// game's own item lines have it (`script_events`) [design: the original's wording for a
/// counted hand-out is not in the data files; observer-checks.md].
fn gift_lines(host: &str, handed: &[(u32, String, i32)]) -> Vec<String> {
    let mut order: Vec<(u32, &str, i32)> = Vec::new();
    for (item, name, n) in handed {
        match order.iter_mut().find(|(i, _, _)| i == item) {
            Some(o) => o.2 += n,
            None => order.push((*item, name, *n)),
        }
    }
    order.into_iter().map(|(_, name, n)| if n > 1 { trf("{host} handed out {item} ({n})", &[("host", &host), ("item", &name), ("n", &n)]) } else { trf("{host} handed out {item}", &[("host", &host), ("item", &name)]) }).collect()
}

/// `NVF_COOP_JOINT=1` / `0`: the join question answered without asking (test runs).
pub const JOINT_ENV: &str = "NVF_COOP_JOINT";

/// A guest's quest progression sync (docs/design/coop-quest-sync.md §1). The join
/// question (coop-shared-progress.md §3.1), open once the host has let the guest in
/// ([`CoopProgress::joint_ask`]; [`joint_box`] shows it once the syncing screen is down) and answered ([`CoopProgress::joint_answer`]), is kept
/// with the character (`QuestSync::on`): a character that answered is not asked again, and
/// the lobby's toggle ([`quest_sync_asks`]) changes it at any time. A host or a solo game
/// forgets this run's answer.
fn joint_question(mut p: ResMut<CoopProgress>, script: Option<ResMut<ScriptState>>, lobby: Option<Res<crate::lobby_settings::LobbySettings>>, mut commands: Commands) {
    let mut script = script;
    let mut rt = script.as_deref_mut().and_then(|s| s.rt.as_mut());
    if p.role != Role::Guest {
        p.joint_on = None;
        p.joint_env_taken = false;
        p.joint_ask = false;
        p.joint_answer = None;
        p.joint_put_off = false;
        p.joint_told = false;
        p.joint_restored = false;
        return;
    }
    // Nothing is settled before the host has let this guest in: the host's key is known by then.
    // Between two lobbies an open question is withdrawn, and asked again in the next.
    if p.my_id.is_none() {
        p.joint_ask = false;
        p.joint_put_off = false;
        return;
    }
    // Joining a host this character chose for before, with the host's proven key: its choice
    // stands without asking, and the lobby's toggle can still change it [design].
    if p.joint_on.is_none() && p.joint_answer.is_none() {
        if let (Some(key), Some(rt)) = (p.host_key.clone(), rt.as_deref_mut()) {
            if let Some(on) = rt.game.player.quest_sync.host_choice(&key) {
                info!("co-op: share quest progress: {} (remembered for this host)", if on { "yes" } else { "no" });
                rt.game.player.quest_sync.on = Some(on);
                p.joint_restored = true;
            }
        }
    }
    // The test aid answers the question once a join, as a pressed answer would; the
    // lobby's toggle changes the choice after that.
    if !p.joint_env_taken && rt.is_some() {
        if let Some(on) = std::env::var(JOINT_ENV).ok().filter(|v| v == "0" || v == "1").map(|v| v == "1") {
            info!("co-op: share quest progress: {} ({JOINT_ENV})", if on { "yes" } else { "no" });
            p.joint_env_taken = true;
            p.joint_answer = Some(on);
        }
    }
    if let Some(yes) = p.joint_answer.take() {
        info!("co-op: share quest progress: {}", if yes { "yes" } else { "no" });
        remember_answer(&mut commands, yes);
        p.joint_on = Some(yes);
        p.joint_restored = false;
        p.joint_ask = false;
        match rt {
            Some(rt) => rt.game.player.quest_sync.on = Some(yes),
            None => warn!("co-op: share quest progress answered before the scripts run: for this session only"),
        }
        return;
    }
    // The character's own choice (an earlier answer, or the lobby's toggle just now).
    if let Some(on) = rt.as_ref().and_then(|rt| rt.game.player.quest_sync.on) {
        if p.joint_on != Some(on) {
            info!("co-op: share quest progress: {} (this character's choice)", if on { "yes" } else { "no" });
            p.joint_on = Some(on);
        }
        p.joint_ask = false;
        return;
    }
    if p.joint_on.is_some() {
        return;
    }
    // The answer given before (the Lobby menu's "Share quest progress with the host") is
    // this character's answer to the question, so it is not asked again.
    if p.my_id.is_some() && rt.is_some() {
        if let Some(on) = lobby.as_deref().filter(|l| l.is_set("quest-sync")).map(|l| l.own_on("quest-sync")) {
            info!("co-op: share quest progress: {} (the lobby settings)", if on { "yes" } else { "no" });
            p.joint_ask = false;
            p.joint_answer = Some(on);
            return;
        }
    }
    if !p.joint_ask && p.my_id.is_some() {
        info!("co-op: asking whether to share quest progress this session");
        p.joint_ask = true;
    }
}

/// The join question's buttons. The first decides nothing: it is the one framed when the
/// box opens, and the one a box closed from outside answers (`fnv_game::engine_box`).
const PUT_OFF: usize = 0;
const YES: usize = 1;

/// Ask the guest the join question ([`CoopProgress::joint_ask`]) in a message box, which
/// takes the keyboard, the mouse and the controller as every message box does
/// (`crate::script_hud`): Not now, Yes or No. It opens only over the plain game, so behind
/// no loading or syncing screen, over no menu, conversation or other box, not under the lobby
/// screen the guest joined from, and not while the player is down. Put off, it comes back at the next join [design:
/// coop-quest-sync.md §1].
fn joint_box(
    mut p: ResMut<CoopProgress>,
    script: Option<ResMut<ScriptState>>,
    state: Option<Res<State<crate::PlayState>>>,
    downed: Option<Res<crate::coop_downed::DownedScreen>>,
    syncing: Option<Res<crate::coop_downed::SyncingScreen>>,
    lobby: Option<Res<crate::lobby::LobbyScreen>>,
) {
    if !p.joint_ask && p.joint_box.is_none() {
        return;
    }
    let mut script = script;
    let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
        // The game the box was in is gone; the next one gets a new box.
        p.joint_box = None;
        return;
    };
    use fnv_game::engine_box::EngineBox;
    if let Some(serial) = p.joint_box {
        // Answered in the lobby, or this lobby was left.
        if !p.joint_ask {
            rt.game.withdraw_engine_box(serial);
            p.joint_box = None;
            return;
        }
        match rt.game.engine_box(serial) {
            EngineBox::Waiting => return,
            EngineBox::Answered(PUT_OFF) => {
                info!("co-op: share quest progress: not answered, asked again at the next join");
                p.joint_put_off = true;
            }
            EngineBox::Answered(b) => p.joint_answer = Some(b == YES),
            EngineBox::Gone => {}
        }
        p.joint_box = None;
        return;
    }
    let plain = state.is_some_and(|s| *s.get() == crate::PlayState::Playing) && !rt.game.in_menu() && rt.game.boxes.is_empty();
    let covered = downed.is_some_and(|d| d.0.is_some()) || syncing.is_some_and(|s| s.0) || lobby.is_some_and(|l| l.is_open());
    if covered || p.joint_put_off || p.joint_answer.is_some() || !plain {
        return;
    }
    let text = tr("Share quest progress with the host? If you do, the quests you do together also count in your own save. If you don't, you still get their rewards. You can change this at any time in the Co-op menu.");
    p.joint_box = rt.game.show_engine_box(text.into(), vec![tr("Not now").into(), tr("Yes").into(), tr("No").into()]);
}

/// Keep a guest's answer for its next lobby (`crate::lobby_settings`, `quest-sync`).
fn remember_answer(commands: &mut Commands, yes: bool) {
    commands.queue(move |world: &mut World| {
        crate::lobby_settings::set_text(world, "quest-sync", if yes { "1" } else { "0" });
    });
}

/// A guest, once its choice is known: say once whether quest sync is on with this host, and
/// keep the choice (the question's answer, or the lobby's toggle) for this host's key, so
/// joining it again keeps it [design: coop-quest-sync.md §1].
fn joint_notice(mut p: ResMut<CoopProgress>, script: Option<ResMut<ScriptState>>, mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>) {
    if p.role != Role::Guest {
        return;
    }
    let Some(on) = p.joint_on else { return };
    if p.my_id.is_none() {
        return;
    }
    if !p.joint_told {
        p.joint_told = true;
        let line = match (on, p.joint_restored) {
            (true, false) => tr("Quest sync is on with this host"),
            (false, false) => tr("Quest sync is off with this host"),
            (true, true) => tr("Quest sync is on: kept from your last visit to this host"),
            (false, true) => tr("Quest sync is off: kept from your last visit to this host"),
        };
        say(&mut corner, line.into());
    }
    let mut script = script;
    if let (Some(key), Some(rt)) = (p.host_key.as_deref(), script.as_deref_mut().and_then(|s| s.rt.as_mut())) {
        if rt.game.player.quest_sync.remember_host(key, on) {
            info!("co-op: quest progression sync {} kept for this host", if on { "on" } else { "off" });
        }
    }
}

/// The lobby's Quest Sync toggle and Questlines menu (`crate::lobby`): kept on this
/// guest's character (docs/design/coop-quest-sync.md §1), from where [`joint_question`] and
/// [`rewards`] take them.
fn quest_sync_asks(mut asks: MessageReader<crate::lobby::LobbyRequest>, p: Res<CoopProgress>, script: Option<ResMut<ScriptState>>, mut commands: Commands) {
    let mut script = script;
    for ask in asks.read() {
        let (on, line) = match ask {
            crate::lobby::LobbyRequest::QuestSync(on) => (Some(*on), None),
            crate::lobby::LobbyRequest::SitOut { line, out } => (None, Some((*line, *out))),
            _ => continue,
        };
        if p.role != Role::Guest {
            continue;
        }
        let Some(rt) = script.as_deref_mut().and_then(|s| s.rt.as_mut()) else {
            warn!("co-op: quest progression sync changed before the scripts run: not kept");
            continue;
        };
        let sync = &mut rt.game.player.quest_sync;
        if let Some(on) = on {
            info!("co-op: quest progression sync {} (the lobby)", if on { "on" } else { "off" });
            sync.on = Some(on);
            remember_answer(&mut commands, on);
        }
        if let Some((i, out)) = line {
            sync.set_sat_out(i, out);
            let name = fnv_game::coop_questlines::LINES.get(i).map_or("?", |l| l.name);
            info!("co-op: questline {name}: {}", if out { "sitting out" } else { "synced" });
        }
    }
}

/// What the lobby's guest rows show ([`crate::lobby::QuestSyncView`]), while it is open:
/// the choice, and the shared quests part way through for its warning (design §4).
fn quest_sync_view(
    p: Res<CoopProgress>,
    screen: Option<Res<crate::lobby::LobbyScreen>>,
    view: Option<ResMut<crate::lobby::QuestSyncView>>,
    script: Option<Res<ScriptState>>,
    solo: Option<Res<crate::save::SoloBase>>,
) {
    let Some(mut view) = view else { return };
    let open = screen.is_some_and(|s| s.is_open());
    let rt = script.as_deref().and_then(|s| s.rt.as_ref());
    let next = match rt {
        Some(rt) if open && p.role == Role::Guest => {
            let empty = std::collections::BTreeMap::new();
            let own = solo.as_deref().and_then(|s| s.0.as_deref()).map_or(&empty, |s| &s.game.quests);
            let busy = rt.game.coop_sync_in_progress(own, 0);
            let mut busy_by_line = Vec::new();
            if !busy.is_empty() {
                for i in 0..fnv_game::coop_questlines::LINES.len() {
                    let n = rt.game.coop_sync_in_progress(own, fnv_game::coop_questlines::bit(i));
                    if !n.is_empty() {
                        busy_by_line.push((i, n));
                    }
                }
            }
            crate::lobby::QuestSyncView { guest: true, on: p.joint_on.or(rt.game.player.quest_sync.on), sat_out: rt.game.player.quest_sync.mask(), busy, busy_by_line }
        }
        _ => crate::lobby::QuestSyncView::default(),
    };
    view.set_if_neq(next);
}

/// Whether the host's script XP waits for its quest's completion instead of going to the
/// guests at once (#8656). A guest with Quest Sync off takes both quest rewards and questless
/// `SCRIPT_XP` (#8636), so sending at once does not mis-route for it. One with sync on that
/// sits out a questline refuses that line's quests but takes `SCRIPT_XP`: while one is here,
/// or is away and gets a catch-up when it is back, the XP must keep its quest.
fn holds_script_xp(p: &CoopProgress) -> bool {
    p.returns.away_sitting_out() || p.joint_peers.iter().any(|(id, &(_, on))| on && p.joint_sat_out.get(id).copied().unwrap_or(0) != 0)
}

/// The host's word about a loan, to send.
fn shared_loan(l: &fnv_game::coop_loans::LoanNote) -> Shared {
    Shared::Loan { id: l.id, item: l.loan.item.0, count: l.loan.count.max(0) as u32, quest: l.loan.quest.map_or(0, |q| q.0), who: l.who, lent: l.lent }
}

/// A new run's ledger. Its award numbers start at a random one: a guest remembers those of
/// other hosts and of this one's earlier runs.
fn host_ledger() -> fnv_game::coop_rewards::RewardLedger {
    let mut l = fnv_game::coop_rewards::RewardLedger::default();
    l.on = true;
    l.last_award = nvf_coop::net::new_token();
    l
}

/// What a guest tells the host of its join choice; `None` while there is nothing to tell.
/// With the question still open the host gets the character all the same, with sharing off:
/// Party mode knows whose companion is whose by it (`crate::coop_companions`), and nothing is
/// shared before a yes. The answer then goes as a changed choice.
fn joint_choice(p: &CoopProgress) -> Option<bool> {
    p.joint_on.or(p.joint_ask.then_some(false))
}

/// The host: rewards of the quests it completed, for the guests.
fn rewards(mut p: ResMut<CoopProgress>, script: Option<ResMut<ScriptState>>, mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>) {
    let Some(mut st) = script else { return };
    let Some(rt) = st.rt.as_mut() else { return };
    let host = p.role == Role::Host;
    if rt.game.coop_rewards.on != host {
        rt.game.coop_rewards = if host { host_ledger() } else { fnv_game::coop_rewards::RewardLedger::default() };
    }
    // Joint progression (`fnv_game::coop_joint`): a guest tells the host its choice and
    // character once; the host keeps the game's guest list current and sends its offers.
    if joint_choice_forgotten(p.role, p.my_id) {
        p.joint_sent = false;
        p.joint_sent_as = None;
        p.joint_sent_at = None;
    }
    if p.role != Role::Host {
        p.joint_peers.clear();
        p.joint_sat_out.clear();
        p.returns = Returns::default();
    }
    rt.game.coop_joint_on = p.role == Role::Guest && p.joint_on == Some(true);
    // Sent once, and again whenever the lobby changes it (docs/design/coop-quest-sync.md §5).
    if p.role == Role::Guest && p.my_id.is_some() {
        if let Some(on) = joint_choice(&p) {
            let sat_out = rt.game.player.quest_sync.mask();
            let now = std::time::Instant::now();
            if joint_choice_due(p.joint_sent, p.joint_sent_as, (on, sat_out), p.joint_sent_at, now) {
                let character = rt.game.ensure_character_id();
                p.outbox.push(Shared::JointChoice { character, on, sat_out });
                p.joint_sent = true;
                p.joint_sent_as = Some((on, sat_out));
                p.joint_sent_at = Some(now);
            }
        }
    }
    if !host {
        p.early_outbox.clear();
        rt.game.coop_joint_away = false;
        return;
    }
    // Players that dropped and came back ([`Returns`]).
    let now = std::time::Instant::now();
    {
        let p = &mut *p;
        let (gone, back) = p.returns.track(&p.joint_peers, &p.connected, &p.peer_names, now);
        p.returns.note_sat_out(&p.joint_peers, &p.joint_sat_out);
        for n in gone {
            say(&mut corner, trf("{name} dropped: what they miss reaches them when they are back", &[("name", &n)]));
        }
        for b in back {
            info!("co-op: {} is back: {} catch-up messages", b.name, b.items.len());
            if !b.items.is_empty() {
                say(&mut corner, trf("{name} is back: caught up on what they missed", &[("name", &b.name)]));
            }
            p.outbox.extend(b.items);
        }
        // Players that left: their entries go (their character waits in `returns`).
        let present = p.present.clone();
        p.returns.waiting.retain(|id, _| present.contains(id));
        p.joint_peers.retain(|id, _| present.contains(id));
        p.joint_sat_out.retain(|id, _| present.contains(id));
    }
    rt.game.coop_joint_away = p.returns.away_sharing();
    let before = p.outbox.len();
    rt.game.coop_joint_guests = p
        .joint_peers
        .iter()
        .filter(|(id, _)| p.connected.contains(id))
        .filter_map(|(id, &(character, on))| p.peer_actors.get(id).map(|a| (*a, fnv_game::coop_joint::JointGuest { character, on, sat_out: p.joint_sat_out.get(id).copied().unwrap_or(0) })))
        .collect();
    for o in rt.game.take_joint_offers() {
        let to = o.to.iter().filter_map(|a| p.peer_actors.iter().find(|(_, x)| *x == a).map(|(id, _)| *id)).filter(|id| *id < 8).fold(0u8, |m, id| m | (1 << id));
        info!("co-op: {} stage {}: offered to the players sharing quest progress", rt.game.data.name(o.quest), o.stage);
        let (line, line_end) = o.line.map_or((0, false), |(i, e)| (i.0, e));
        p.outbox.push(Shared::Stage { quest: o.quest.0, stage: o.stage, line, line_end, prior: o.prior, to });
    }
    // Kill and hit credit for the guests (`fnv_game::coop_kills`, coop-shared-progress.md §4.2).
    let id_of = |a: FormId| p.peer_actors.iter().find(|(_, x)| **x == a).map(|(id, _)| *id);
    let mut credits = Vec::new();
    for c in rt.game.take_coop_kill_credits() {
        let Some(to) = id_of(c.player) else {
            warn!("co-op: a kill credit for {} was dropped: no player has that actor", c.player);
            continue;
        };
        let xp = c.xp.max(0.0).round() as u32;
        // The guest logs the same number as it comes in (#6327).
        info!("co-op: kill credit for {} to player {}: {xp} XP, karma {:+}{}", c.target, to + 1, c.karma, if c.killer { " (the kill)" } else { "" });
        credits.push(Shared::KillCredit { to, target: c.target.0, target_base: c.target_base.map_or(0, |b| b.0), npc: c.npc, xp, karma: c.karma.round() as i32, killer: c.killer, infamy: c.infamy.iter().map(|(r, d)| (r.0, d.round() as i32)).collect() });
    }
    for h in rt.game.take_coop_hit_credits() {
        let Some(to) = id_of(h.player) else { continue };
        credits.push(Shared::HitCredit { to, target: h.target.0, weapon: h.weapon.map_or(0, |w| w.0), part: h.part.unwrap_or(u32::MAX), dealt: h.dealt.max(0.0).round() as u32, critical: h.critical, crippled: h.crippled });
    }
    p.outbox.extend(credits);
    for o in rt.game.coop_rewards.outgoing() {
        let g = match o {
            fnv_game::coop_rewards::Outgoing::Gift(g) => g,
            fnv_game::coop_rewards::Outgoing::Loan(l) => {
                info!("co-op: a quest {} {} ({}), player {}'s script", if l.lent { "lent" } else { "took back" }, rt.game.data.name(l.loan.item), l.loan.count, l.who + 1);
                p.outbox.push(shared_loan(&l));
                continue;
            }
        };
        let of = match (g.quest, g.stage) {
            (Some(q), Some(s)) => format!(" by {} stage {s}", rt.game.data.name(q)),
            (Some(q), None) => format!(" by {}", rt.game.data.name(q)),
            _ => String::new(),
        };
        info!("co-op: a script handed the player {} ({}){of}: to the guests too", rt.game.data.name(g.item), g.count);
        p.outbox.push(Shared::Gift { batch: g.batch, item: g.item.0, count: g.count.max(0) as u32, quest: g.quest.map_or(0, |q| q.0), stage: g.stage.map_or(u32::MAX, |s| s as u32) });
    }
    for (q, failed) in std::mem::take(&mut rt.game.coop_rewards.ended) {
        info!("co-op: {} {}: to the guests", rt.game.data.name(q), if failed { "failed" } else { "completed" });
        p.outbox.push(Shared::QuestEnded { quest: q.0, failed });
    }
    rt.game.coop_rewards.send_loose_now = !holds_script_xp(&p);
    for r in rt.game.coop_rewards.due(rt.game.frame) {
        if r.quest == fnv_game::coop_rewards::SCRIPT_XP {
            info!("co-op: {} XP from the host's scripts, no quest completed: to the guests", r.xp);
        } else {
            info!("co-op: {} completed: {} XP and {} caps to the guests", rt.game.data.name(r.quest), r.xp, r.caps);
        }
        p.outbox.push(Shared::Reward { quest: r.quest.0, award: r.award, xp: r.xp.max(0.0) as u32, caps: r.caps.max(0) as u32 });
    }
    for r in rt.game.coop_rewards.early(rt.game.frame) {
        let xp = r.xp.clamp(0.0, f64::from(u32::MAX)).trunc() as u32;
        let caps = r.caps.max(0) as u32;
        if xp > 0 || caps > 0 {
            info!("co-op: {} completed (early, award {}): {} XP and {} caps to the guests", rt.game.data.name(r.quest), r.award, xp, caps);
            p.early_outbox.push(nvf_coop::reward_early::RewardEarly { quest: r.quest.0, award: r.award, xp, caps });
        }
    }
    // Kept for the players away, and the host warned while one dropped just now.
    if p.returns.away() > 0 {
        let sent: Vec<Shared> = p.outbox[before..].to_vec();
        let name = |q: u32| rt.game.data.quests.get(&FormId(q)).and_then(|d| d.name.clone()).filter(|n| !n.trim().is_empty());
        for w in &sent {
            for line in p.returns.record(w, name, now) {
                say(&mut corner, line);
            }
        }
    }
}

/// This game's saves: announced to the others unless followed or quiet.
fn announce_saves(mut p: ResMut<CoopProgress>, mut done: MessageReader<SaveDone>, cfg: Res<SaveConfig>, time: Res<Time>) {
    let now = time.elapsed_secs_f64();
    for d in done.read() {
        if d.result.is_err() || p.role == Role::Solo {
            continue;
        }
        let slot = |n: &str| cfg.path_of(n).ok();
        let kind = if Some(&d.path) == slot(fnv_save::QUICK_NAME).as_ref() {
            SaveKind::Quick
        } else if Some(&d.path) == slot(fnv_save::AUTO_NAME).as_ref() {
            SaveKind::Auto
        } else if Some(&d.path) == slot(fnv_save::SYSTEM_NAME).as_ref() {
            SaveKind::System
        } else {
            SaveKind::Manual
        };
        let what = p.saves.saved(&d.path, matches!(kind, SaveKind::Auto | SaveKind::System), now);
        if what != Announce::Quiet {
            std::env::set_var(SHARED_ENV, &d.path);
        }
        if what == Announce::Tell {
            let stamp = stamp();
            info!("co-op: saved {} ({kind:?}): every game saves too (shared save {stamp:08x})", d.path.display());
            p.outbox.push(Shared::Save { stamp, kind });
        }
    }
}

/// Saves another player made, written here as soon as saving is allowed.
fn follow_saves(world: &mut World) {
    follow(world, false);
}

/// The game quits or loads: the saves still held by the window are written now, before
/// the writer threads are waited for (`save::flush_on_exit`).
fn follow_on_exit(world: &mut World) {
    let quitting = !world.resource::<Messages<AppExit>>().is_empty();
    let loads: Vec<PathBuf> = world.resource::<Messages<LoadRequest>>().iter_current_update_messages().map(|l| l.path.clone()).collect();
    if !quitting && loads.is_empty() {
        return;
    }
    // A held save that is the very file being loaded is not written: it would put this
    // game's state into the save about to be read.
    if !quitting && world.contains_resource::<CoopProgress>() && world.contains_resource::<SaveConfig>() {
        let cfg = world.resource::<SaveConfig>().clone();
        world.resource_mut::<CoopProgress>().saves.forget_loading(|k| cfg.path_of(&follow_request(k, &cfg).name).is_ok_and(|p| loads.contains(&p)));
    }
    follow(world, true);
}

fn follow(world: &mut World, flush: bool) {
    if world.get_resource::<CoopProgress>().is_none_or(|p| p.saves.waiting.is_empty()) || world.contains_resource::<crate::save::PendingEngine>() {
        return;
    }
    if crate::save::not_now(world).is_some() {
        return;
    }
    let cfg = world.resource::<SaveConfig>().clone();
    // Real time: the game's own clock stands still while every player is in a menu.
    let now = world.get_resource::<Time<Real>>().map_or(f64::MAX, |t| t.elapsed_secs_f64());
    let mut saves = std::mem::take(&mut world.resource_mut::<CoopProgress>().saves);
    let kinds = saves.due(now, flush, || character_print(world));
    world.resource_mut::<CoopProgress>().saves = saves;
    for kind in kinds {
        let r = follow_request(kind, &cfg);
        match cfg.path_of(&r.name) {
            Ok(path) => {
                info!("save: a co-op save: {:?} because another player saved", r.name);
                world.resource_mut::<CoopProgress>().saves.following(path);
                if flush {
                    if let Err(e) = crate::save::save_now_for_exit(world, &r) {
                        warn!("save: a co-op save cannot be made: {e}");
                    }
                } else {
                    world.write_message(r);
                }
            }
            Err(e) => warn!("save: a co-op save cannot be made: {e}"),
        }
    }
}

/// A fingerprint of this player's character (inventory, level, XP): what a followed save
/// carries over, so a change in it must not wait ([`SharedSaves::due`]).
fn character_print(world: &World) -> u64 {
    use std::hash::{Hash, Hasher};
    let Some(rt) = world.get_resource::<ScriptState>().and_then(|s| s.rt.as_ref()) else { return 0 };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{:?}", rt.game.world.peek(FormId::PLAYER_REF).map(|a| &a.inventory)).hash(&mut h);
    (rt.game.player.level, rt.game.player.xp.to_bits()).hash(&mut h);
    h.finish()
}

/// What the host's corner says while a story NPC waits for the other players
/// (`fnv_game::coop::StoryWait`): their names.
fn wait_line(names: &[String]) -> String {
    trf("Waiting for {names} to come near", &[("names", &names.join(", "))])
}

/// The host: its talk with a story NPC is held until every other player is near
/// (`Game::story_gate`): the corner says for whom, once for each hold [design].
fn story_wait_notice(mut p: ResMut<CoopProgress>, script: Option<Res<ScriptState>>, mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>) {
    if p.role != Role::Host {
        return;
    }
    let Some(rt) = script.as_deref().and_then(|s| s.rt.as_ref()) else { return };
    let hold = rt.game.coop_story_wait.as_ref().filter(|w| w.shown(rt.game.time));
    let key = hold.map(|w| (w.actor, w.since.to_bits()));
    if key == p.wait_told {
        return;
    }
    p.wait_told = key;
    if let Some(w) = hold {
        let names: Vec<String> = w.far.iter().filter_map(|a| rt.game.coop_actors.get(a).cloned()).collect();
        if !names.is_empty() {
            say(&mut corner, wait_line(&names));
        }
    }
}

/// The host: everyone down for [`DOWN_HOLD`]: every game back to its last shared save.
fn all_down(mut p: ResMut<CoopProgress>, time: Res<Time>, mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>, mut load: MessageWriter<LoadRequest>) {
    let p = &mut *p;
    if p.role != Role::Host {
        return;
    }
    match p.saves.down(p.everyone_down, time.elapsed_secs_f64()) {
        DownStep::Wait => {}
        DownStep::TellReload => {
            say(&mut corner, tr("Everyone is down: back to the last shared save").into());
            p.outbox.push(Shared::Reload { stamp: stamp() });
        }
        DownStep::Load(path) => {
            info!("co-op: everyone down: loading the last shared save {}", path.display());
            load.write(LoadRequest { path });
        }
        DownStep::NoSave => say(&mut corner, tr("Everyone is down, and there is no shared save to go back to").into()),
    }
}

/// A guest down with nobody near: its own last save (module notes).
fn alone_down(mut p: ResMut<CoopProgress>, time: Res<Time>, mut corner: Option<ResMut<crate::corner_messages::CornerMessages>>, mut load: MessageWriter<LoadRequest>) {
    let p = &mut *p;
    let alone = p.role == Role::Guest && p.alone_down;
    match p.saves.alone(alone, time.elapsed_secs_f64()) {
        DownStep::Load(path) => {
            say(&mut corner, tr("Down with nobody near: back to your last save").into());
            info!("co-op: down far from the other players: loading this game's last save {}", path.display());
            std::env::set_var(SYNC_ENV, "1");
            load.write(LoadRequest { path });
        }
        DownStep::NoSave => say(&mut corner, tr("Down with nobody near, and no save to go back to: respawn by another player").into()),
        _ => {}
    }
}

/// The least time between a guest's [`Shared::JointChoice`] messages: the host's
/// `JOINT_RATE` is a burst of 2 and then one a second, and a message over it is dropped.
const JOINT_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// A guest tells the host its choice again after each join: the choice is forgotten while this
/// game is not a guest, and while it has no player number (between leaving a lobby and being
/// let into the next one, with the role never leaving Guest).
fn joint_choice_forgotten(role: Role, my_id: Option<u8>) -> bool {
    role != Role::Guest || my_id.is_none()
}

/// Whether a guest sends its joint choice now: it has not sent one, or the lobby changed
/// what it last sent, and the last one went at least [`JOINT_EVERY`] ago. A change that
/// comes sooner is held (the choice read each frame is the latest) and goes when due, so
/// the host never drops one and the guest never records one as sent that was not.
fn joint_choice_due(sent: bool, sent_as: Option<(bool, u64)>, want: (bool, u64), sent_at: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    let changed = !sent || sent_as != Some(want);
    changed && sent_at.is_none_or(|at| now.duration_since(at) >= JOINT_EVERY)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_live_slot_cannot_move_a_characters_catch_up() {
        let mut p = CoopProgress { role: Role::Host, connected: [1, 2].into(), ..default() };
        p.joint_peers.insert(1, (81, false));
        let claim = (2, Shared::JointChoice { character: 81, on: true, sat_out: 1 });
        p.inbox.push(claim.clone());
        let mut app = App::new();
        app.insert_resource(p).add_message::<LoadRequest>().add_systems(Update, take_inbox);
        app.update();
        {
            let mut p = progress(&mut app);
            assert_eq!(p.joint_peers, [(1, (81, false))].into());
            assert!(!p.joint_sat_out.contains_key(&2));
            p.connected.remove(&1);
            p.inbox.push(claim);
        }
        app.update();
        assert_eq!(progress(&mut app).joint_peers, [(2, (81, true))].into());
    }

    #[test]
    fn a_disconnect_before_dispatch_keeps_the_stage_and_loot_in_order() {
        let now = std::time::Instant::now();
        let stage = |to| Shared::Stage { quest: 7, stage: 10, line: 0, line_end: false, prior: vec![], to };
        let gift = Shared::Gift { batch: 1, item: 11, count: 4, quest: 7, stage: 10 };
        let ended = Shared::QuestEnded { quest: 7, failed: false };
        for replaced in [false, true] {
            let mut p = CoopProgress {
                role: Role::Host, connected: [2].into(), joint_peers: [(1, (81, true)), (2, (82, true))].into(), ..default()
            };
            p.outbox = vec![stage(6), gift.clone(), ended.clone()];
            if replaced {
                p.outbox.push(Shared::HitCredit { to: 1, target: 7, weapon: 8, part: 0, dealt: 5, critical: false, crippled: false });
                p.outbox.push(Shared::KillCredit { to: 1, target: 7, target_base: 8, npc: true, xp: 4, karma: 0, killer: true, infamy: vec![] });
                p.forget_join(1);
                p.connected.insert(1);
            }
            let live = p.take_outbox();
            assert_eq!(live, [stage(if replaced { 4 } else { 6 }), gift.clone(), ended.clone()]);
            let (_, back) = p.returns.track(&[(3, (81, true))].into(), &[3].into(), &default(), now);
            assert_eq!(back[0].items, [stage(8), gift.clone(), ended.clone()].map(|what| Shared::For { to: 3, what: Box::new(what) }));
        }
    }

    #[test]
    fn a_returning_character_gets_the_offer_before_both_stacks_and_a_new_join_only_gets_live_loot() {
        let now = std::time::Instant::now();
        let mut p = CoopProgress { role: Role::Host, connected: [2, 3, 4, 5].into(), ..default() };
        p.joint_peers.insert(1, (81, true));
        p.forget_join(1);
        let stage = |to| Shared::Stage { quest: 7, stage: 10, line: 0, line_end: false, prior: vec![], to };
        let gift = Shared::Gift { batch: 1, item: 11, count: 4, quest: 7, stage: 10 };
        p.joint_peers.insert(5, (85, true));
        p.returns.record(&stage(0), |_| None, now);
        assert_eq!(p.live_recipients(&stage(34)), Some(vec![5]));
        for _ in 0..2 {
            p.returns.record(&gift, |_| None, now);
            assert_eq!(p.live_recipients(&gift), Some(vec![5]));
        }
        p.forget_join(4);
        p.joint_peers = [(2, (81, true)), (3, (83, true)), (4, (84, true))].into();
        let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &default(), now);
        assert_eq!(back.len(), 1);
        let to = |id, what| Shared::For { to: id, what: Box::new(what) };
        assert_eq!(back[0].items, [to(2, stage(4)), to(2, gift.clone()), to(2, gift.clone())]);
        let mut sent = Vec::new();
        p.send_waiting(|id, w| { sent.push((id, w.clone())); true });
        assert_eq!(sent, [(3, gift.clone()), (3, gift)]);
        p.send_waiting(|_, _| panic!("already delivered"));
    }

    #[test]
    fn a_full_stream_retains_only_the_unsent_suffix_for_the_same_character() {
        use nvf_coop::rel::{Reliable, MAX_UNACKED};

        let now = std::time::Instant::now();
        let stage = Shared::Stage { quest: 7, stage: 10, line: 0, line_end: false, prior: vec![], to: 0 };
        let gift = |batch| Shared::Gift { batch, item: 11, count: 4, quest: 7, stage: 10 };
        let ended = Shared::QuestEnded { quest: 7, failed: false };
        let to = |id, what| Shared::For { to: id, what: Box::new(what) };
        let mut p = CoopProgress { role: Role::Host, connected: [2, 3].into(), ..default() };
        p.joint_peers.insert(1, (81, true));
        p.forget_join(1);
        p.returns.record(&stage, |_| None, now);
        for g in [gift(1), gift(2)] {
            p.returns.record(&g, |_| None, now);
            assert_eq!(p.live_recipients(&g), Some(vec![]));
        }
        p.joint_peers = [(2, (81, true)), (3, (83, true))].into();
        let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &default(), now);
        p.outbox.extend(back.into_iter().flat_map(|b| b.items));
        assert!(p.take_outbox().is_empty());
        // One free slot each. The return gets its offer, the new player its first gift.
        let mut streams = [Reliable::new(), Reliable::new()];
        for stream in &mut streams {
            for _ in 1..MAX_UNACKED {
                assert!(stream.push(vec![1]));
            }
        }
        let mut sent = Vec::new();
        p.send_waiting(|id, w| {
            if !streams[usize::from(id - 2)].push(vec![2]) {
                return false;
            }
            sent.push((id, w.clone()));
            true
        });
        assert!(matches!(&sent[0], (2, Shared::For { what, .. }) if matches!(**what, Shared::Stage { to: 4, .. })));
        assert_eq!(&sent[1..], &[(3, gift(1))]);
        assert_eq!(p.live_recipients(&ended), Some(vec![]));
        // Slot 2 changes hands before a retry. Only the old character gets its suffix.
        p.forget_join(2);
        p.connected.insert(4);
        p.joint_peers.insert(2, (82, true));
        p.joint_peers.insert(4, (81, true));
        let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &default(), now);
        p.outbox.extend(back.into_iter().flat_map(|b| b.items));
        assert!(p.take_outbox().is_empty());
        sent.clear();
        p.send_waiting(|id, w| { sent.push((id, w.clone())); true });
        assert_eq!(sent, [(3, gift(2)), (3, ended.clone()), (4, to(4, gift(1))), (4, to(4, gift(2))), (4, to(4, ended))]);
        assert!(!p.has_waiting());
    }

    #[test]
    fn a_take_back_stays_behind_the_gift_across_a_drop_and_a_slot_change() {
        let now = std::time::Instant::now();
        let gift = Shared::Gift { batch: 1, item: 11, count: 1, quest: 7, stage: 10 };
        let note = |who, lent| Shared::Loan { id: 9, item: 11, count: 1, quest: 7, who, lent };
        let mut p = CoopProgress { role: Role::Host, connected: [2].into(), joint_peers: [(1, (81, true))].into(), ..default() };
        p.outbox = vec![gift.clone(), note(2, false), note(1, true)];
        p.forget_join(1);
        assert_eq!(p.take_outbox(), [gift.clone(), note(2, false)]);
        // A second slot is still waiting to identify itself. The acting guest
        // has already given its own copy back.
        p.connected.insert(3);
        assert_eq!(p.live_recipients(&gift), Some(vec![]));
        assert_eq!(p.live_recipients(&note(2, false)), Some(vec![]));
        p.joint_peers = [(2, (81, true)), (3, (83, true))].into();
        let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &default(), now);
        assert_eq!(back[0].items, [gift.clone(), note(0, false)].map(|what| Shared::For { to: 2, what: Box::new(what) }));
        let mut sent = Vec::new();
        p.send_waiting(|id, w| { sent.push((id, w.clone())); true });
        assert_eq!(sent, [(3, gift), (3, note(2, false))]);
    }

    #[test]
    fn a_gift_waits_for_its_offer_while_the_guests_own_save_is_loading() {
        let stage = Shared::Stage { quest: 7, stage: 10, line: 0, line_end: false, prior: vec![], to: 2 };
        let gift = Shared::Gift { batch: 1, item: 11, count: 1, quest: 7, stage: 10 };
        let take = Shared::Loan { id: 9, item: 11, count: 1, quest: 8, who: 0, lent: false };
        let p = CoopProgress {
            role: Role::Guest, my_id: Some(1), joint_on: Some(true), inbox: vec![(0, stage.clone()), (0, gift.clone()), (0, take.clone())], ..default()
        };
        let mut app = App::new();
        app.insert_resource(p).add_message::<LoadRequest>().add_systems(Update, take_inbox);
        app.update();
        assert_eq!(progress(&mut app).held, [stage, gift, take]);
    }

    #[test]
    fn a_drop_between_collection_and_dispatch_keeps_the_live_award_once() {
        let mut p = CoopProgress {
            role: Role::Host, connected: [2].into(), joint_peers: [(1, (81, false)), (2, (82, true))].into(), ..default()
        };
        let full = Shared::Reward { quest: 0, award: 9, xp: 55, caps: 0 };
        p.outbox.push(full.clone());
        assert_eq!(p.take_outbox().as_slice(), std::slice::from_ref(&full));
        let now = std::time::Instant::now();
        let next = Shared::Reward { quest: 0, award: 10, xp: 55, caps: 0 };
        p.returns.record(&next, |_| None, now);
        p.outbox.push(next.clone());
        assert_eq!(p.take_outbox().as_slice(), std::slice::from_ref(&next));
        let joint = [(2, (82, true)), (3, (81, false))].into();
        let (_, back) = p.returns.track(&joint, &[2, 3].into(), &default(), now);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].items, [full, next].map(|what| Shared::For { to: 3, what: Box::new(what) }));
    }

    /// #11273: what a character did not acknowledge comes first in its catch-up, once however
    /// often it is told, through a second loss, and never to another character in its slot.
    #[test]
    fn an_unacknowledged_award_goes_back_to_its_character_once() {
        let now = std::time::Instant::now();
        let reward = |award| Shared::Reward { quest: 0, award, xp: 40, caps: 0 };
        let to = |to, n| Shared::For { to, what: Box::new(reward(n)) };
        for replaced in [false, true] {
            let mut p = CoopProgress { role: Role::Host, connected: [1].into(), joint_peers: [(1, (81, false))].into(), ..default() };
            // Told at the loss, before this game marks the character away.
            p.keep_unacked(1, vec![reward(7)]);
            p.connected.clear();
            p.returns.track(&p.joint_peers, &p.connected, &default(), now);
            p.returns.record(&reward(8), |_| None, now);
            // Told again when the stream ends, with an older one.
            p.keep_unacked(1, vec![reward(6), reward(7)]);
            if replaced {
                p.forget_join(1);
                p.joint_peers = [(1, (82, false)), (2, (81, false))].into();
            }
            let slot = if replaced { 2 } else { 1 };
            p.connected = p.joint_peers.keys().copied().collect();
            let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &default(), now);
            assert_eq!(back.len(), 1);
            assert_eq!(back[0].items, [to(slot, 6), to(slot, 7), to(slot, 8)]);
            // The catch-up went out, and the link ended again before the loss was noticed.
            p.keep_unacked(slot, vec![reward(7), reward(8), reward(7)]);
            let mut sent = Vec::new();
            p.send_waiting(|id, w| {
                sent.push((id, w.clone()));
                true
            });
            assert_eq!(sent, [(slot, to(slot, 7)), (slot, to(slot, 8))]);
            assert!(!p.has_waiting());
        }
    }

    #[test]
    fn a_full_catch_up_takes_no_unacknowledged_award() {
        let now = std::time::Instant::now();
        let reward = |award| Shared::Reward { quest: 0, award, xp: 1, caps: 0 };
        let mut p = CoopProgress { role: Role::Host, joint_peers: [(1, (81, false))].into(), ..default() };
        p.returns.track(&p.joint_peers, &p.connected, &default(), now);
        for n in 1..Returns::KEEP_MAX as u64 {
            p.returns.record(&reward(n), |_| None, now);
        }
        p.keep_unacked(1, vec![reward(90_001), reward(90_002)]);
        let (_, back) = p.returns.track(&p.joint_peers, &[1].into(), &default(), now);
        assert_eq!(back[0].items.len(), Returns::KEEP_MAX);
    }

    #[test]
    fn an_unnumbered_live_award_before_identification_is_not_replayed() {
        let now = std::time::Instant::now();
        let reward = |award| Shared::Reward { quest: 0, award, xp: 40, caps: 0 };
        for replaced in [false, true] {
            let mut p = CoopProgress { role: Role::Host, ..default() };
            p.joint_peers.insert(1, (81, false));
            p.forget_join(1);
            p.returns.record(&reward(7), |_| None, now);
            // The next 40 is collected while away and sent just as slot 2 connects.
            p.returns.record(&reward(8), |_| None, now);
            p.outbox.push(reward(8));
            p.connected.insert(2);
            assert_eq!(p.take_outbox(), [reward(8)]);
            if replaced {
                p.forget_join(2);
            }
            p.joint_peers.insert(2, (81, false));
            let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &default(), now);
            let expected = if replaced { vec![7, 8] } else { vec![7] };
            let items: Vec<_> = expected.into_iter().map(|n| Shared::For { to: 2, what: Box::new(reward(n)) }).collect();
            assert_eq!(back[0].items, items);
        }
    }

    #[test]
    fn a_numbered_or_refused_live_send_keeps_the_catch_up() {
        let now = std::time::Instant::now();
        let mut p = CoopProgress { role: Role::Host, connected: [2].into(), ..default() };
        p.joint_peers.insert(1, (81, false));
        p.forget_join(1);
        let w = Shared::Reward { quest: 0, award: 42, xp: 40, caps: 0 };
        p.returns.record(&w, |_| None, now);
        p.outbox.push(w.clone());
        assert_eq!(p.take_outbox().len(), 1);
        p.returns.keep_copy(2, Some(42));
        let (_, back) = p.returns.track(&[(2, (81, false))].into(), &p.connected, &default(), now);
        assert_eq!(back[0].items, [Shared::For { to: 2, what: Box::new(w) }]);
    }

    #[test]
    fn early_then_live_before_identification_and_catch_up_pay_once() {
        use fnv_script::vm::{ArgValue, Value};
        let mut script = ScriptState::over_no_plugins();
        let g = &mut script.rt.as_mut().unwrap().game;
        g.new_game();
        g.coop_guest = true;
        g.player.quest_sync.on = Some(false);
        let xp = g.player.xp;
        let quest = FormId(0x920);
        // The nested call waits for the host. Early XP survives a disconnect.
        g.coop_rewards.choice.unit = Some("choice".into());
        g.coop_rewards.stage = Some((quest, 10));
        let ctx = fnv_game::functions::Ctx { unit: "stage".into(), opcode: 0x1177, on: None, self_ref: None, action_ref: None, quest: Some(quest), inst: None, in_condition: false };
        g.call_function(&ctx, &[ArgValue::Value(Value::Num(15.0))]);
        g.coop_rewards.stage = None;
        g.coop_rewards.choice.unit = None;
        assert_eq!(g.player.xp, xp);
        let (forms, refs) = (g.world.forms, g.world.placed);
        let world = std::mem::replace(&mut g.world, fnv_sim::World::new(forms, refs, default()));
        let sim = crate::sim::SimState { forms, refs, world };
        let mut progress = CoopProgress { role: Role::Guest, my_id: Some(1), ..default() };
        progress.early_inbox.push(nvf_coop::reward_early::RewardEarly { quest: quest.0, award: 7, xp: 40, caps: 0 });
        let mut app = App::new();
        app.insert_resource(script).insert_resource(sim).insert_resource(progress).add_message::<LoadRequest>().add_systems(Update, take_inbox);
        app.update();
        assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.player.xp, xp + 40.0);
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.coop_forget_host_quests();
        let full = Shared::Reward { quest: quest.0, award: 7, xp: 50, caps: 0 };
        app.world_mut().resource_mut::<CoopProgress>().inbox.push((0, full.clone()));
        app.update();
        assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.player.xp, xp + 50.0);
        for _ in 0..2 {
            app.world_mut().resource_mut::<CoopProgress>().inbox.push((0, Shared::For { to: 1, what: Box::new(full.clone()) }));
            app.update();
            assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.player.xp, xp + 50.0);
        }
    }

    #[test]
    fn a_reused_slot_does_not_inherit_the_old_characters_terminal_xp() {
        let mut p = CoopProgress::default();
        p.joint_peers.insert(1, (81, false));
        p.joint_peers.insert(2, (82, true));
        p.inbox.push((1, Shared::JointChoice { character: 81, on: false, sat_out: 0 }));
        let reward = |award| Shared::Reward { quest: 0, award, xp: 50, caps: 0 };
        let to = |to, what| Shared::For { to, what: Box::new(what) };
        p.outbox = vec![to(1, reward(7)), to(2, reward(6)), reward(8)];
        p.forget_join(1);
        assert_eq!(p.outbox, [to(2, reward(6)), reward(8)]);
        assert!(p.inbox.is_empty());
        assert_eq!(p.joint_peers, [(2, (82, true))].into());
        assert_eq!(p.returns.away(), 1);
        p.joint_peers.insert(1, (83, true));
        let now = std::time::Instant::now();
        p.returns.record(&reward(9), |_| None, now);
        p.joint_peers.insert(3, (81, false));
        let (_, back) = p.returns.track(&p.joint_peers, &[1, 2, 3].into(), &p.peer_names, now);
        assert_eq!(back[0].items, [to(3, reward(7)), to(3, reward(8)), to(3, reward(9))]);
    }

    /// The join choice goes to the host again on every new join, even when the role stays Guest.
    #[test]
    fn a_guest_forgets_its_sent_choice_between_joins() {
        assert!(joint_choice_forgotten(Role::Solo, Some(1)));
        assert!(joint_choice_forgotten(Role::Host, Some(0)));
        assert!(joint_choice_forgotten(Role::Guest, None), "between two lobbies");
        assert!(!joint_choice_forgotten(Role::Guest, Some(1)));
    }


    /// Fast toggles of the lobby's Quest Sync: the guest sends at most one a second, the
    /// latest one goes when due, and each is marked sent only when it goes.
    #[test]
    fn a_guests_fast_toggles_send_the_latest_once_a_second() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let (mut sent, mut sent_as, mut sent_at) = (false, None, None);
        let mut went = Vec::new();
        // The lobby changes its choice every 100 ms for 3 s.
        for step in 0..30u64 {
            let want = (step % 2 == 0, step);
            let now = at(step * 100);
            if joint_choice_due(sent, sent_as, want, sent_at, now) {
                sent = true;
                sent_as = Some(want);
                sent_at = Some(now);
                went.push((step * 100, want.1));
            }
        }
        assert_eq!(went, vec![(0, 0), (1000, 10), (2000, 20)], "one a second, and the choice read when it goes");
        // A change held at the end of the second goes at once when it is due, then is not resent.
        let want = (false, 30);
        assert!(!joint_choice_due(sent, sent_as, want, sent_at, at(2900)));
        assert!(joint_choice_due(sent, sent_as, want, sent_at, at(3000)));
        assert!(!joint_choice_due(true, Some(want), want, Some(at(3000)), at(9000)), "unchanged: nothing to send");
    }

    fn path(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn one_line_per_item_handed_out_with_its_count() {
        let mut handed = vec![(0x15, "Stimlet".to_string(), 4), (0x0A, "Bent Wire".to_string(), 6), (0xE3778, "7mm Pistol".to_string(), 1)];
        // Doc Mitchell's 9mm rounds: one AddItem of 1 each, 25 times.
        handed.extend(std::iter::repeat_n((0x4241, "7mm Round".to_string(), 1), 25));
        assert_eq!(
            gift_lines("Host", &handed),
            ["Host handed out Stimlet (4)", "Host handed out Bent Wire (6)", "Host handed out 7mm Pistol", "Host handed out 7mm Round (25)"]
        );
        // An item that comes again later in the same inbox joins its first line.
        let again = [(1, "A".to_string(), 1), (2, "B".to_string(), 2), (1, "A".to_string(), 2)];
        assert_eq!(gift_lines("Host", &again), ["Host handed out A (3)", "Host handed out B (2)"]);
        assert!(gift_lines("Host", &[]).is_empty());
    }

    #[test]
    fn a_stack_over_two_frames_is_one_line() {
        let t0 = std::time::Instant::now();
        let ms = |n: u64| t0 + std::time::Duration::from_millis(n);
        let mut h = HandOuts::default();
        h.add(t0, 0xE3778, "7mm Pistol".into(), 1);
        for _ in 0..7 {
            h.add(t0, 0x4241, "7mm Round".into(), 1);
        }
        // The next frame: still waiting for more.
        assert!(h.due("Host", ms(5)).is_empty());
        for _ in 0..15 {
            h.add(ms(5), 0x4241, "7mm Round".into(), 1);
        }
        assert!(h.due("Host", ms(400)).is_empty(), "under HOLD since the last piece");
        assert_eq!(h.due("Host", ms(505)), ["Host handed out 7mm Pistol", "Host handed out 7mm Round (22)"]);
        assert!(h.due("Host", ms(2000)).is_empty(), "told once");
    }

    #[test]
    fn hand_outs_show_the_items_name_not_its_editor_id() {
        let mut full = std::collections::HashMap::new();
        full.insert(FormId(0x000E3778), "7mm Pistol".to_string());
        full.insert(FormId(0x0000000F), String::new());
        assert_eq!(item_label(&full, FormId(0x000E3778), || "WeapNV9mmPistol".into()), "7mm Pistol");
        // No name to show: the Editor ID, as before.
        assert_eq!(item_label(&full, FormId(0x00001234), || "SomeItem".into()), "SomeItem");
        assert_eq!(item_label(&full, FormId(0x0000000F), || "Caps001".into()), "Caps001");
    }

    #[test]
    fn own_saves_are_told_followed_ones_are_not() {
        let mut s = SharedSaves::default();
        assert_eq!(s.saved(&path("a.nvs"), false, 0.0), Announce::Tell);
        assert_eq!(s.last, Some(path("a.nvs")));
        // Another player saved: this game follows, and does not tell again.
        s.heard_save(SaveKind::Quick);
        s.heard_save(SaveKind::Quick);
        assert_eq!(s.waiting, [SaveKind::Quick], "one save however often heard");
        s.following(path("quick.nvs"));
        assert_eq!(s.saved(&path("quick.nvs"), false, 100.0), Announce::Followed);
        assert_eq!(s.last, Some(path("quick.nvs")));
        // The same slot written again by this player's own hand: told.
        assert_eq!(s.saved(&path("quick.nvs"), false, 101.0), Announce::Tell);
    }

    #[test]
    fn a_burst_of_host_saves_is_followed_once_a_window_and_the_last_is_kept() {
        let mut s = SharedSaves::default();
        // The first one is followed at once.
        s.heard_save(SaveKind::Quick);
        assert_eq!(s.due(0.0, false, || 1), [SaveKind::Quick]);
        // A host quicksaving every second: nothing inside the window.
        for t in 1..10 {
            s.heard_save(SaveKind::Quick);
            assert!(s.due(t as f64, false, || 1).is_empty(), "t={t}");
        }
        assert_eq!(s.waiting, [SaveKind::Quick], "merged into one");
        // The window ends: one save for the whole burst, and the next burst waits again.
        assert_eq!(s.due(FOLLOW_WINDOW, false, || 1), [SaveKind::Quick]);
        s.heard_save(SaveKind::Quick);
        assert!(s.due(FOLLOW_WINDOW + 0.5, false, || 1).is_empty());
        assert_eq!(s.due(2.0 * FOLLOW_WINDOW, false, || 1), [SaveKind::Quick], "the last one is always followed");
        assert!(s.waiting.is_empty());
    }

    #[test]
    fn only_quicksaves_wait_and_the_others_are_followed_at_once() {
        let mut s = SharedSaves::default();
        s.heard_save(SaveKind::Quick);
        assert_eq!(s.due(0.0, false, || 1).len(), 1);
        s.heard_save(SaveKind::Quick);
        s.heard_save(SaveKind::Manual);
        assert_eq!(s.due(1.0, false, || 1), [SaveKind::Manual]);
        assert_eq!(s.waiting, [SaveKind::Quick]);
    }

    #[test]
    fn a_held_save_is_written_when_the_game_quits_or_loads() {
        let mut s = SharedSaves::default();
        s.heard_save(SaveKind::Quick);
        s.due(0.0, false, || 1);
        s.heard_save(SaveKind::Quick);
        assert!(s.due(4.0, false, || 1).is_empty());
        assert_eq!(s.due(4.1, true, || 1), [SaveKind::Quick], "flush ignores the window");
        assert!(s.waiting.is_empty());
    }

    #[test]
    fn a_held_quicksave_is_not_written_over_the_save_being_loaded() {
        // The guest presses QuickLoad within the window of a host quicksave: the held
        // quicksave must not be flushed into the very file being loaded.
        let mut s = SharedSaves::default();
        s.heard_save(SaveKind::Quick);
        s.due(0.0, false, || 1);
        s.heard_save(SaveKind::Quick);
        s.heard_save(SaveKind::Manual);
        s.forget_loading(|k| k == SaveKind::Quick);
        assert_eq!(s.due(4.0, true, || 1), [SaveKind::Manual], "only the quicksave is dropped");
        assert!(s.waiting.is_empty());
        // Loading some other save still flushes the held quicksave.
        s.heard_save(SaveKind::Quick);
        s.forget_loading(|k| k == SaveKind::Auto);
        assert_eq!(s.due(4.1, true, || 1), [SaveKind::Quick]);
    }

    #[test]
    fn a_changed_character_does_not_wait_for_the_window() {
        // A guest that moved items since the last followed save: the save everyone falls
        // back to after a wipe must have them.
        let mut s = SharedSaves::default();
        s.heard_save(SaveKind::Quick);
        s.due(0.0, false, || 1);
        s.heard_save(SaveKind::Quick);
        assert!(s.due(1.0, false, || 1).is_empty(), "same character: waits");
        assert_eq!(s.due(2.0, false, || 2), [SaveKind::Quick], "changed: followed at once");
        // Looked at only every CHANGE_POLL seconds, not every frame.
        s.heard_save(SaveKind::Quick);
        let mut looks = 0;
        for i in 0..20 {
            s.due(2.0 + 0.01 * i as f64, false, || {
                looks += 1;
                2
            });
        }
        assert!(looks <= 2, "looks={looks}");
    }

    #[test]
    fn a_save_not_asked_for_yet_stays_waiting() {
        // `follow` asks `due` only when `save::not_now` allows: until then nothing is lost.
        let mut s = SharedSaves::default();
        s.heard_save(SaveKind::Quick);
        s.heard_save(SaveKind::Manual);
        assert_eq!(s.waiting.len(), 2);
        assert_eq!(s.due(100.0, false, || 1).len(), 2);
    }

    #[test]
    fn autosaves_right_after_a_shared_save_are_quiet() {
        let mut s = SharedSaves::default();
        // The first autosave of a session is told.
        assert_eq!(s.saved(&path("auto.nvs"), true, 0.0), Announce::Tell);
        // The trip's autosave in each game: not another round.
        assert_eq!(s.saved(&path("auto.nvs"), true, 5.0), Announce::Quiet);
        // A manual save is always told.
        assert_eq!(s.saved(&path("Save 3.nvs"), false, 6.0), Announce::Tell);
        assert_eq!(s.last, Some(path("Save 3.nvs")));
        assert_eq!(s.saved(&path("auto.nvs"), true, 6.0 + AUTO_QUIET), Announce::Tell);
    }

    #[test]
    fn a_guest_down_alone_loads_its_last_save_once() {
        let mut s = SharedSaves { last: Some(path("q.nvs")), ..Default::default() };
        assert_eq!(s.alone(true, 0.0), DownStep::Wait);
        assert_eq!(s.alone(true, ALONE_HOLD - 0.1), DownStep::Wait);
        assert_eq!(s.alone(true, ALONE_HOLD), DownStep::Load(path("q.nvs")));
        assert_eq!(s.alone(true, ALONE_HOLD + 1.0), DownStep::Wait, "once");
        // Revived (or someone came near): the watch starts over.
        assert_eq!(s.alone(false, 20.0), DownStep::Wait);
        assert_eq!(s.alone(true, 21.0), DownStep::Wait);
        let mut n = SharedSaves::default();
        n.alone(true, 0.0);
        assert_eq!(n.alone(true, ALONE_HOLD), DownStep::NoSave);
    }

    #[test]
    fn a_guest_loading_for_everyone_does_not_also_load_as_if_alone() {
        let mut s = SharedSaves { last: Some(path("q.nvs")), reload_heard: true, ..Default::default() };
        // The host has left for its own load: the guest is alone, but already loading.
        assert_eq!(s.alone(true, 100.0), DownStep::Wait);
        assert_eq!(s.alone(true, 100.0 + ALONE_HOLD), DownStep::Wait);
        // The load never happened: down alone counts again, from the start.
        let after = 100.0 + RELOAD_UNDER_WAY;
        assert_eq!(s.alone(true, after), DownStep::Wait);
        assert_eq!(s.alone(true, after + ALONE_HOLD), DownStep::Load(path("q.nvs")));
    }

    #[test]
    fn everyone_down_needs_every_player() {
        assert!(everyone_down(true, [(true, false), (false, true)]), "a lost player cannot revive");
        assert!(!everyone_down(true, [(true, false), (false, false)]));
        assert!(!everyone_down(false, [(true, false)]));
        assert!(!everyone_down(true, []), "alone: not a co-op wipe");
    }

    #[test]
    fn the_waiting_line_names_the_players_to_come() {
        assert_eq!(wait_line(&["Ann".to_string()]), "Waiting for Ann to come near");
        assert_eq!(wait_line(&["Ann".to_string(), "Bo".to_string()]), "Waiting for Ann, Bo to come near");
    }

    #[test]
    fn all_down_tells_then_loads_once() {
        let mut s = SharedSaves::default();
        s.saved(&path("shared.nvs"), false, 0.0);
        assert_eq!(s.down(true, 10.0), DownStep::Wait);
        assert_eq!(s.down(true, 10.0 + DOWN_HOLD - 0.1), DownStep::Wait);
        // A revive in time: the watch starts again.
        assert_eq!(s.down(false, 12.0), DownStep::Wait);
        assert_eq!(s.down(true, 20.0), DownStep::Wait);
        assert_eq!(s.down(true, 20.0 + DOWN_HOLD), DownStep::TellReload);
        assert_eq!(s.down(true, 20.0 + DOWN_HOLD + 0.1), DownStep::Wait, "the message goes out first");
        assert_eq!(s.down(true, 20.0 + DOWN_HOLD + RELOAD_DELAY), DownStep::Load(path("shared.nvs")));
        assert_eq!(s.down(true, 30.0), DownStep::Wait, "once");
    }

    #[test]
    fn the_host_finishes_the_reload_it_announced_even_if_the_last_guest_leaves() {
        let mut s = SharedSaves::default();
        s.saved(&path("shared.nvs"), false, 0.0);
        assert_eq!(s.down(true, 0.0), DownStep::Wait);
        assert_eq!(s.down(true, DOWN_HOLD), DownStep::TellReload);
        assert_eq!(s.down(false, DOWN_HOLD + 0.1), DownStep::Wait);
        s.saved(&path("later.nvs"), false, DOWN_HOLD + 0.2);
        assert_eq!(s.down(false, DOWN_HOLD + RELOAD_DELAY), DownStep::Load(path("shared.nvs")));
        assert_eq!(s.down(false, DOWN_HOLD + 1.0), DownStep::Wait);
    }

    #[test]
    fn all_down_without_a_shared_save_says_so_once() {
        let mut s = SharedSaves::default();
        s.down(true, 0.0);
        assert_eq!(s.down(true, DOWN_HOLD), DownStep::NoSave);
        assert_eq!(s.down(true, DOWN_HOLD + 1.0), DownStep::Wait);
    }

    #[test]
    fn a_followed_manual_save_gets_a_new_name() {
        let cfg = SaveConfig { dir: None, autosave_travel: true, autosave_fast_travel: true, autosave_wait: true, autosave_sleep: true, autosave_scripts: true };
        assert_eq!(follow_request(SaveKind::Quick, &cfg).name, fnv_save::QUICK_NAME);
        assert_eq!(follow_request(SaveKind::Auto, &cfg).kind, SaveKind::Auto);
        assert_eq!(follow_request(SaveKind::Manual, &cfg).kind, SaveKind::Manual);
    }

    /// A player that drops gets, when back, what the host sent meanwhile, for it alone
    /// [design]; the host is warned once per quest in the first minute only.
    #[test]
    fn a_returning_player_gets_what_it_missed_and_the_host_is_warned_in_the_first_minute() {
        use std::collections::{BTreeMap, BTreeSet};
        use std::time::Duration;
        let t0 = std::time::Instant::now();
        let mut r = Returns::default();
        let joint: BTreeMap<u8, (u64, bool)> = [(1, (0xAAAA, true)), (2, (0xBBBB, true))].into();
        let names: BTreeMap<u8, String> = [(1, "Rowan".to_string()), (2, "Guest".to_string())].into();
        let both: BTreeSet<u8> = [1, 2].into();
        assert_eq!(r.track(&joint, &both, &names, t0), (vec![], vec![]));
        // Player 1 drops.
        let only2: BTreeSet<u8> = [2].into();
        let (gone, back) = r.track(&joint, &only2, &names, t0);
        assert_eq!((gone, back), (vec!["Rowan".to_string()], vec![]));
        assert!(r.away_sharing(), "its stages are still offered while it is away");
        assert_eq!(r.track(&joint, &only2, &names, t0).0, Vec::<String>::new(), "told once");
        let stage = |s: i32, prior: Vec<i32>| Shared::Stage { quest: 0x21A, stage: s, line: 0, line_end: false, prior, to: 0b100 };
        let name = |q: u32| (q == 0x21A).then(|| "Two Tin Spoons".to_string());
        let w = r.record(&stage(40, vec![5, 10, 20, 30]), name, t0 + Duration::from_secs(10));
        assert_eq!(w, vec!["Rowan dropped 10 s ago: they get Two Tin Spoons when they are back".to_string()]);
        assert!(r.record(&stage(50, vec![5, 10, 20, 30, 40]), name, t0 + Duration::from_secs(12)).is_empty(), "once per quest");
        assert!(r.record(&Shared::Reward { quest: 0x19, award: 5, xp: 100, caps: 0 }, name, t0 + Duration::from_secs(70)).is_empty(), "past the minute: no warning");
        assert!(r.record(&Shared::Save { stamp: 1, kind: SaveKind::Auto }, name, t0).is_empty());
        // Back with a new id (a new join, same character): all three, in order, for it alone.
        let joint2: BTreeMap<u8, (u64, bool)> = [(3, (0xAAAA, true)), (2, (0xBBBB, true))].into();
        let names2: BTreeMap<u8, String> = [(3, "Rowan".to_string()), (2, "Guest".to_string())].into();
        let now: BTreeSet<u8> = [2, 3].into();
        let (gone, back) = r.track(&joint2, &now, &names2, t0 + Duration::from_secs(80));
        assert!(gone.is_empty());
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, 3);
        let to3 = |w: Shared| Shared::For { to: 3, what: Box::new(w) };
        let st = |s: i32, prior: Vec<i32>| Shared::Stage { quest: 0x21A, stage: s, line: 0, line_end: false, prior, to: 0b1000 };
        assert_eq!(back[0].items, vec![to3(st(40, vec![5, 10, 20, 30])), to3(st(50, vec![5, 10, 20, 30, 40])), to3(Shared::Reward { quest: 0x19, award: 5, xp: 100, caps: 0 })]);
        assert_eq!(r.away(), 0);
        // Back without sharing quest progress: rewards only.
        let (_, _) = r.track(&joint2, &[2].into(), &names2, t0);
        r.record(&stage(60, vec![]), name, t0);
        r.record(&Shared::QuestEnded { quest: 0x21A, failed: false }, name, t0);
        let off: BTreeMap<u8, (u64, bool)> = [(3, (0xAAAA, false))].into();
        let (_, back) = r.track(&off, &[3].into(), &names2, t0);
        assert_eq!(back[0].items, vec![to3(Shared::QuestEnded { quest: 0x21A, failed: false })]);
    }

    /// What a quest takes back while a player is away goes from it when it is back, whoever's
    /// talk took it and whatever number the player has then; what that talk's guest was lent
    /// is that guest's alone.
    #[test]
    fn a_returning_player_gives_back_what_a_quest_took_while_it_was_away() {
        use std::collections::{BTreeMap, BTreeSet};
        let t0 = std::time::Instant::now();
        let mut r = Returns::default();
        let joint: BTreeMap<u8, (u64, bool)> = [(1, (0xAAAA, true)), (2, (0xBBBB, true))].into();
        let none = BTreeMap::new();
        r.track(&joint, &BTreeSet::from([1]), &none, t0);
        assert_eq!(r.away(), 1);
        let note = |id: u64, lent: bool, who: u8| {
            shared_loan(&fnv_game::coop_loans::LoanNote { id, loan: fnv_game::coop_loans::Loan { item: FormId(0x500), count: 2, quest: Some(FormId(0x21A)) }, lent, who })
        };
        assert_eq!(note(7, false, 1), Shared::Loan { id: 7, item: 0x500, count: 2, quest: 0x21A, who: 1, lent: false });
        let warned = r.record(&note(7, false, 1), |_| Some("Q".to_string()), t0);
        assert_eq!(warned.len(), 1, "the host is told the quest went on");
        r.record(&note(8, true, 1), |_| None, t0);
        // Back under the number of the player whose talk it was.
        let (_, back) = r.track(&BTreeMap::from([(1, (0xBBBB, true))]), &BTreeSet::from([1]), &none, t0);
        let mine = back.iter().find(|b| b.id == 1).expect("back");
        assert_eq!(mine.items, vec![Shared::For { to: 1, what: Box::new(note(7, false, 0)) }]);
    }

    /// A guest that left while it sat out a questline is caught up under the quest that paid,
    /// which it can refuse, never with the same XP as questless script XP; one that sat
    /// nothing out, or did not share, holds nothing back.
    #[test]
    fn script_xp_keeps_its_quest_for_an_away_guest_that_sat_out_a_questline() {
        use fnv_game::coop_rewards::{RewardLedger, AFTER};
        let t0 = std::time::Instant::now();
        let quest = FormId(0x21A);
        for (on, mask, held) in [(true, 0b10, true), (true, 0, false), (false, 0b10, false)] {
            let mut p = CoopProgress::default();
            p.joint_peers.insert(1, (0xAAAA, on));
            p.joint_sat_out.insert(1, mask);
            assert_eq!(holds_script_xp(&p), held, "here: {on} {mask:b}");
            // It drops, and later its id's entries go.
            p.returns.track(&p.joint_peers, &p.connected, &p.peer_names, t0);
            p.returns.note_sat_out(&p.joint_peers, &p.joint_sat_out);
            p.joint_peers.clear();
            p.joint_sat_out.clear();
            p.returns.track(&p.joint_peers, &p.connected, &p.peer_names, t0);
            p.returns.note_sat_out(&p.joint_peers, &p.joint_sat_out);
            assert_eq!(holds_script_xp(&p), held, "away: {on} {mask:b}");

            // The line's script pays, and its quest completes a frame later.
            let mut l = RewardLedger::default();
            l.on = true;
            l.send_loose_now = !holds_script_xp(&p);
            l.paying(Some(quest));
            l.gain(100, 50.0, 0);
            l.paying(None);
            let mut due = l.due(100);
            l.completed(101, quest);
            due.extend(l.due(101 + AFTER));
            assert_eq!(due.iter().map(|r| (r.quest, r.xp)).collect::<Vec<_>>(), vec![(if held { quest } else { fnv_game::coop_rewards::SCRIPT_XP }, 50.0)]);

            // Back: nothing is held for it as an away player any more.
            p.connected.insert(2);
            p.joint_peers.insert(2, (0xAAAA, on));
            p.returns.track(&p.joint_peers, &p.connected, &p.peer_names, t0);
            assert!(!p.returns.away_sitting_out());
        }
    }

    /// Two runs of a host (or two hosts) started at the same moment number the same quest's
    /// completion apart.
    #[test]
    fn two_host_runs_never_give_the_same_award() {
        let award = || {
            let mut l = host_ledger();
            l.gain(1, 100.0, 0);
            l.completed(1, FormId(0x21A));
            l.early(1)[0].award
        };
        let (a, b) = (award(), award());
        assert!(a != 0 && b != 0 && a.abs_diff(b) > 1 << 20, "{a:#x} {b:#x}");
    }

    /// A reward's corner line names the quest as the player sees it, never by editor ID.
    #[test]
    fn a_reward_line_names_the_quest_by_its_shown_name() {
        assert_eq!(reward_line("Host", Some("Soup Night"), 1200, 0), "Host completed Soup Night: +1200 XP");
        assert_eq!(reward_line("Host", Some("Two Tin Spoons"), 200, 50), "Host completed Two Tin Spoons: +200 XP, +50 caps");
        assert_eq!(reward_line("Host", None, 100, 0), "Host completed a quest: +100 XP");
    }

    /// The join question is open once the host has let the guest in, takes the answer, and is
    /// asked again after the guest has left (coop-shared-progress.md §3.1). Its box waits for
    /// the syncing screen ([`joint_box`]).
    #[test]
    fn a_guest_is_asked_once_let_in_and_again_after_leaving() {
        if std::env::var(JOINT_ENV).is_ok() {
            return;
        }
        let mut app = App::new();
        app.insert_resource(CoopProgress { role: Role::Guest, my_id: None, ..default() }).add_systems(Update, joint_question);
        let p = |app: &App| -> (bool, Option<bool>) {
            let p = app.world().resource::<CoopProgress>();
            (p.joint_ask, p.joint_on)
        };
        app.update();
        assert_eq!(p(&app), (false, None), "not before the host has let it in");
        app.world_mut().resource_mut::<CoopProgress>().my_id = Some(1);
        app.update();
        assert_eq!(p(&app), (true, None));
        app.world_mut().resource_mut::<CoopProgress>().joint_answer = Some(false);
        app.update();
        assert_eq!(p(&app), (false, Some(false)));
        app.update();
        assert_eq!(p(&app), (false, Some(false)), "answered: not asked again");
        app.world_mut().resource_mut::<CoopProgress>().role = Role::Solo;
        app.update();
        assert_eq!(p(&app).1, None);
        app.world_mut().resource_mut::<CoopProgress>().role = Role::Guest;
        app.update();
        assert!(p(&app).0, "a new join asks again");
    }

    /// A guest's game with the join question, its message box and the keys that answer one.
    fn asked_guest() -> App {
        fn finish_answer(mut script: ResMut<ScriptState>) {
            script.rt.as_mut().unwrap().finish_answer();
        }
        let mut app = App::new();
        app.insert_resource(CoopProgress { role: Role::Guest, my_id: Some(1), ..default() })
            .insert_resource(crate::coop_downed::SyncingScreen(true))
            .init_resource::<crate::lobby::LobbyScreen>()
            .insert_resource(ScriptState::over_no_plugins())
            .insert_resource(State::new(crate::PlayState::Playing))
            .init_resource::<crate::coop_downed::DownedScreen>()
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<crate::script_hud::ScriptHud>()
            .init_resource::<crate::message_menu::MessagePanel>()
            .add_systems(Update, (crate::script_hud::menu_keys, finish_answer, joint_question, joint_box, rewards).chain());
        app
    }

    fn progress(app: &mut App) -> Mut<'_, CoopProgress> {
        app.world_mut().resource_mut::<CoopProgress>()
    }

    fn synced(app: &mut App) {
        app.insert_resource(crate::coop_downed::SyncingScreen(false));
    }

    fn box_up(app: &App) -> bool {
        app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.menu == Some(crate::script::MENU_MESSAGE)
    }

    fn press(app: &mut App, key: KeyCode) {
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().press(key);
        app.update();
        app.world_mut().resource_mut::<ButtonInput<KeyCode>>().reset(key);
        app.update();
    }

    /// The question is a message box of the plain game: it waits for the syncing screen, a
    /// menu, another box and a revive, and opens once they are over.
    #[test]
    fn the_join_question_waits_until_nothing_else_is_up() {
        if std::env::var(JOINT_ENV).is_ok() {
            return;
        }
        let mut app = asked_guest();
        app.update();
        assert!(!box_up(&app), "syncing");
        app.insert_resource(State::new(crate::PlayState::Menu));
        synced(&mut app);
        app.update();
        app.update();
        assert!(progress(&mut app).joint_ask && !box_up(&app), "a menu is open");
        app.insert_resource(State::new(crate::PlayState::Playing));
        app.world_mut().resource_mut::<crate::lobby::LobbyScreen>().open(crate::lobby::Mode::Join);
        app.update();
        assert!(!box_up(&app), "the lobby screen it joined from is open");
        app.insert_resource(crate::lobby::LobbyScreen::default());
        app.insert_resource(crate::coop_downed::DownedScreen(Some(crate::coop_downed::Downed::Waiting { seconds: 3 })));
        app.update();
        assert!(!box_up(&app), "down");
        app.insert_resource(crate::coop_downed::DownedScreen(None));
        let game = |app: &mut App, f: &dyn Fn(&mut fnv_game::Game<'_>)| f(&mut app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game);
        game(&mut app, &|g| g.show_box_buttons(FormId(0x820), 1));
        app.update();
        assert_eq!(progress(&mut app).joint_box, None, "another box is up");
        game(&mut app, &|g| {
            g.close_menu();
        });
        app.update();
        assert!(box_up(&app) && progress(&mut app).joint_box.is_some());
    }

    /// Yes and No by a number key, by a click, and by a controller's buttons.
    #[test]
    fn the_join_question_takes_keyboard_mouse_and_controller() {
        if std::env::var(JOINT_ENV).is_ok() {
            return;
        }
        let asked = || {
            let mut app = asked_guest();
            synced(&mut app);
            app.update();
            assert!(box_up(&app));
            app
        };
        for (key, yes) in [(KeyCode::Digit2, true), (KeyCode::Digit3, false)] {
            let mut app = asked();
            press(&mut app, key);
            assert_eq!((progress(&mut app).joint_on, box_up(&app)), (Some(yes), false), "{key:?}");
        }
        for (button, yes) in [(YES, true), (2, false)] {
            let mut app = asked();
            app.world_mut().spawn((crate::ui_pointer::PointerState::Pressed, crate::script_hud::BoxButton(button)));
            app.update();
            app.update();
            assert_eq!((progress(&mut app).joint_on, box_up(&app)), (Some(yes), false), "a click on button {button}");
        }
        // A controller's buttons stand for keys in a message box (`crate::pad`).
        let pad = |b| crate::pad::menu_key_at(b, crate::pad::at_menu(crate::script::MENU_MESSAGE)).unwrap();
        for (downs, yes) in [(1, true), (2, false)] {
            let mut app = asked();
            let buttons = ["Not now", "Yes", "No"].map(String::from).to_vec();
            app.world_mut().resource_mut::<crate::message_menu::MessagePanel>().set(Some(crate::message_menu::PanelView { buttons, ..default() }));
            for _ in 0..downs {
                press(&mut app, pad(GamepadButton::DPadDown));
            }
            press(&mut app, pad(GamepadButton::South));
            assert_eq!((progress(&mut app).joint_on, box_up(&app)), (Some(yes), false), "{downs} down, then A");
        }
    }

    /// Not now decides nothing: the question stays away for this join and comes back at the
    /// next. Answered in the lobby meanwhile, its box goes.
    #[test]
    fn a_question_put_off_comes_back_at_the_next_join() {
        if std::env::var(JOINT_ENV).is_ok() {
            return;
        }
        let mut app = asked_guest();
        synced(&mut app);
        app.update();
        press(&mut app, KeyCode::Enter);
        app.update();
        assert_eq!((progress(&mut app).joint_on, box_up(&app)), (None, false));
        assert_eq!(app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.player.quest_sync.on, None, "nothing kept with the character");
        progress(&mut app).my_id = None;
        app.update();
        progress(&mut app).my_id = Some(2);
        app.update();
        assert!(box_up(&app), "the next join asks again");
        app.world_mut().resource_mut::<ScriptState>().rt.as_mut().unwrap().game.player.quest_sync.on = Some(true);
        app.update();
        assert_eq!((progress(&mut app).joint_on, box_up(&app)), (Some(true), false), "the lobby's toggle answered");
    }

    /// The host hears of the character while the question is open, with sharing off, and
    /// keeps the same character when the answer comes.
    #[test]
    fn the_host_knows_the_character_before_the_answer() {
        if std::env::var(JOINT_ENV).is_ok() {
            return;
        }
        let choices = |app: &mut App| -> Vec<(u64, bool)> {
            std::mem::take(&mut progress(app).outbox).into_iter().filter_map(|w| match w {
                Shared::JointChoice { character, on, .. } => Some((character, on)),
                _ => None,
            }).collect()
        };
        for yes in [true, false] {
            let mut app = asked_guest();
            app.update();
            let first = choices(&mut app);
            assert!(matches!(first[..], [(c, false)] if c != 0), "{first:?}");
            assert!(!app.world().resource::<ScriptState>().rt.as_ref().unwrap().game.coop_joint_on, "nothing is claimed yet");
            assert!(!box_up(&app), "the character is told while the syncing screen is up");
            synced(&mut app);
            app.update();
            assert!(box_up(&app) && choices(&mut app).is_empty());
            press(&mut app, if yes { KeyCode::Digit2 } else { KeyCode::Digit3 });
            // The host lets one choice a second through.
            progress(&mut app).joint_sent_at = None;
            app.update();
            assert_eq!(choices(&mut app), if yes { vec![(first[0].0, true)] } else { vec![] });

            let mut host = App::new();
            host.add_message::<LoadRequest>()
                .insert_resource(ScriptState::over_no_plugins())
                .insert_resource(CoopProgress { role: Role::Host, my_id: Some(0), inbox: vec![(1, Shared::JointChoice { character: first[0].0, on: false, sat_out: 0 })], ..default() })
                .add_systems(Update, take_inbox);
            host.update();
            assert_eq!(progress(&mut host).joint_peers.get(&1), Some(&(first[0].0, false)));
        }
    }
}
