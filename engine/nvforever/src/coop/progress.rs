//! Shared progress between the link and `nvf_play::coop_progress`
//! (docs/design/coop-shared-progress.md): what one side's game gives the other's travels
//! as `nvf_coop::progress` items on the reliable stream.
//!
//! - **The host** passes its quest rewards, hand-outs, quest ends, stage offers, kill and
//!   hit credit and saves to its guests (an offer, a catch-up and a credit only to the
//!   players they are for), and its active quest, level and story every while
//!   (`nvf_coop::progress::HostViews`). Each stage offer it sends opens an answer for
//!   the guests it names (`HostChecks::offered`), and a guest that leaves closes its own
//!   (`HostChecks::left`).
//! - **What the host takes from a guest** passed the guard's rules first
//!   (`nvf_coop::progress::HostChecks`, registered when the lobby opens). A guest's save
//!   never makes a save of the host's kind: at most it brings the host's own autosave
//!   forward, once per `SAVE_FORWARD_EVERY` [design].
//! - **A guest** takes these items from the host only. The host's active quest replaces
//!   its own on the HUD and in the Pip-Boy (`Game::coop_set_host_quest`), its quest
//!   messages are shown as the host's game showed them, and its story pages go to
//!   `super::story`.
//!
//! What this part leaves to the world sync: each other player's actor in this world and
//! whether it is down (`CoopProgress::peer_actors`, `everyone_down`, `alone_down`,
//! `syncing`), and the guest flag on the game (`Game::coop_guest`).
//!
//! Log: `co-op: the host's quest: <notice>`, `co-op: the host is level <n> with <x> XP`,
//! `co-op: player <n> saved: the host's autosave comes forward`.

use super::*;
use fnv_game::coop::HostQuest;
use nvf_coop::progress::{self as wire, HostChecks, HostViews, Item, LevelView, Progress, QuestView, SaveForward};
use nvf_play::coop_progress::{CoopProgress, Role, Shared as Out};
use nvf_play::script_events::{Objective, QuestNotice};

/// Shared progress's state on this side.
#[derive(Default)]
pub(super) struct Shared {
    /// Items heard (sender, item), not yet taken.
    pub(super) heard: Vec<(u8, Vec<u8>)>,
    /// Early quest completion rewards heard from the host on the optional kind-32 lane (#8652).
    pub(super) early_heard: Vec<nvf_coop::reward_early::RewardEarly>,
    /// The host's checks on what guests send (module notes).
    pub(super) checks: HostChecks,
    /// The host's quest, level and story, for the guests.
    pub(super) views: HostViews,
    forward: SaveForward,
    renew_join: bool,
    renewed_on_welcome: bool,
    /// A guest's: the host's level and XP as last heard.
    pub(super) host_level: Option<LevelView>,
    /// A guest's: the host's active quest as last heard, and the one last told (its
    /// messages wait until this game's scripts are there to name them).
    host_quest: Option<HostQuest>,
    quest_untold: Option<Option<HostQuest>>,
    /// Guests' places kept in the host's save and given back on joining (`super::places`).
    pub(super) places: super::places::Places,
}

impl Shared {
    /// A quick host restart can change the stream before the guest even reports a lost
    /// host. When a Welcome already renewed the join, the first frame confirms it.
    pub(super) fn host_stream(&mut self, event: &Event) {
        match event {
            Event::HostBack => {
                self.renew_join = true;
                self.renewed_on_welcome = true;
            }
            Event::HostNewRun if !self.renewed_on_welcome => self.renew_join = true,
            Event::RelReset { id: 0 } => self.renewed_on_welcome = false,
            _ => {}
        }
    }

    /// A lobby opened or closed: nothing of the last one is kept.
    pub(super) fn reset(&mut self) {
        *self = Shared::default();
    }
}

/// The save kind a heard [`Progress::Save`] names.
fn kind_in(k: u8) -> fnv_save::SaveKind {
    match k {
        Progress::QUICK => fnv_save::SaveKind::Quick,
        Progress::AUTO => fnv_save::SaveKind::Auto,
        Progress::SYSTEM => fnv_save::SaveKind::System,
        _ => fnv_save::SaveKind::Manual,
    }
}

/// A heard [`Progress`] as `nvf_play::coop_progress` takes it.
/// (`None`: the host's answer about a place, which only the guest's own trip takes.)
fn shared_of(what: Progress) -> Option<Out> {
    Some(match what {
        Progress::Reward { quest, award, xp, caps } => Out::Reward { quest, award, xp, caps },
        Progress::Save { stamp, kind } => Out::Save { stamp, kind: kind_in(kind) },
        Progress::Reload { stamp } => Out::Reload { stamp },
        Progress::Gift { batch, item, count, quest, stage } => Out::Gift { batch, item, count, quest, stage },
        Progress::QuestEnded { quest, failed } => Out::QuestEnded { quest, failed },
        Progress::JointChoice { character, on, sat_out } => Out::JointChoice { character, on, sat_out },
        Progress::Stage { quest, stage, line, line_end, prior, to } => Out::Stage { quest, stage, line, line_end, prior, to },
        Progress::StageResult { quest, stage, taken } => Out::StageResult { quest, stage, taken },
        Progress::KillCredit { to, target, target_base, npc, xp, karma, killer, infamy } => Out::KillCredit { to, target, target_base, npc, xp, karma, killer, infamy },
        Progress::HitCredit { to, target, weapon, part, dealt, critical, crippled } => Out::HitCredit { to, target, weapon, part, dealt, critical, crippled },
        Progress::For { to, what } => Out::For { to, what: Box::new(shared_of(*what)?) },
        Progress::Spawn { .. } => return None,
        Progress::Loan { id, item, count, quest, who, lent } => Out::Loan { id, item, count, quest, who, lent },
    })
}

/// An [`Out`] to send.
fn net_of(what: Out) -> Progress {
    match what {
        Out::Reward { quest, award, xp, caps } => Progress::Reward { quest, award, xp, caps },
        Out::Gift { batch, item, count, quest, stage } => Progress::Gift { batch, item, count, quest, stage },
        Out::QuestEnded { quest, failed } => Progress::QuestEnded { quest, failed },
        Out::JointChoice { character, on, sat_out } => Progress::JointChoice { character, on, sat_out },
        Out::Stage { quest, stage, line, line_end, prior, to } => Progress::Stage { quest, stage, line, line_end, prior, to },
        Out::StageResult { quest, stage, taken } => Progress::StageResult { quest, stage, taken },
        Out::KillCredit { to, target, target_base, npc, xp, karma, killer, infamy } => Progress::KillCredit { to, target, target_base, npc, xp, karma, killer, infamy },
        Out::HitCredit { to, target, weapon, part, dealt, critical, crippled } => Progress::HitCredit { to, target, weapon, part, dealt, critical, crippled },
        Out::Save { stamp, kind } => Progress::Save {
            stamp,
            kind: match kind {
                fnv_save::SaveKind::Quick => Progress::QUICK,
                fnv_save::SaveKind::Auto => Progress::AUTO,
                fnv_save::SaveKind::System => Progress::SYSTEM,
                fnv_save::SaveKind::Manual => Progress::MANUAL,
            },
        },
        Out::Reload { stamp } => Progress::Reload { stamp },
        Out::For { to, what } => Progress::For { to, what: Box::new(net_of(*what)) },
        Out::Loan { id, item, count, quest, who, lent } => Progress::Loan { id, item, count, quest, who, lent },
    }
}

/// The one player a host's item is for (`None`: every guest).
fn addressee(what: &Progress) -> Option<u8> {
    match what {
        Progress::For { to, .. } | Progress::KillCredit { to, .. } | Progress::HitCredit { to, .. } => Some(*to),
        _ => None,
    }
}

/// The stage offers in a host's item, for the checks: (players' bits, quest, stage).
fn offers(what: &Progress) -> Option<(u8, u32, i32)> {
    match what {
        Progress::Stage { quest, stage, to, .. } => Some((*to, *quest, *stage)),
        Progress::For { to, what } => match &**what {
            Progress::Stage { quest, stage, .. } => Some((1 << *to, *quest, *stage)),
            _ => None,
        },
        _ => None,
    }
}

/// The host's active quest as its guests show it ([`QuestView`]).
fn quest_view(st: Option<&nvf_play::pipboy::data::DataState>, g: &fnv_game::Game) -> QuestView {
    let Some(q) = nvf_play::pipboy::data::active_quest(st, g) else { return QuestView::default() };
    let Some(s) = g.quests.get(&q) else { return QuestView::default() };
    let objectives = s.objectives.iter().filter(|(_, o)| o.displayed || o.completed).map(|(i, o)| (*i, o.completed)).collect();
    QuestView { quest: q.0, completed: s.completed, failed: s.failed, objectives }
}

/// What a guest's game shows of a [`QuestView`] (`None`: the host has no quest).
fn host_quest(q: &QuestView) -> Option<HostQuest> {
    (q.quest != 0).then(|| HostQuest { quest: FormId(q.quest), objectives: q.objectives.iter().copied().collect(), completed: q.completed, failed: q.failed })
}

/// The quest messages a guest shows as the host's quest changes, as the host's own game
/// showed them (`nvf_play::script_events`): a new quest is added with its open
/// objectives; on the same quest, each objective shown or done. A quest's completed and
/// failed lines come with its own message, in the order the host's quests ended
/// (`Progress::QuestEnded`). `def`: the new quest's record.
fn host_quest_notices(def: Option<&fnv_game::quest::QuestDef>, old: Option<&HostQuest>, new: Option<&HostQuest>) -> Vec<QuestNotice> {
    let (Some(n), Some(def)) = (new, def) else { return Vec::new() };
    let name = def.name.clone().unwrap_or_default();
    let same = old.filter(|o| o.quest == n.quest);
    let mut out = Vec::new();
    if same.is_none() && !n.completed && !n.failed {
        out.push(QuestNotice::Added(name));
    }
    let mut objectives = Vec::new();
    for (i, &done) in &n.objectives {
        let before = same.and_then(|o| o.objectives.get(i).copied());
        let tell = match before {
            None => same.is_some() || !done,
            Some(was) => done && !was,
        };
        let text = def.objectives.get(i).and_then(|o| o.text.as_deref()).map(str::trim).unwrap_or("");
        if tell && !text.is_empty() {
            objectives.push(Objective { quest: n.quest.0, index: *i, text: text.to_string(), completed: done });
        }
    }
    if !objectives.is_empty() {
        out.push(QuestNotice::Objectives(objectives));
    }
    out
}

/// The items heard, taken: a guest's from the host, the host's from its guests (each
/// passed the guard's rules).
pub(super) fn take_heard(coop: &mut Coop, p: &mut CoopProgress, now: std::time::Instant) {
    let is_host = coop.is_host();
    if is_host {
        coop.progress.early_heard.clear();
    } else {
        if std::mem::take(&mut coop.progress.renew_join) {
            p.joint_sent = false; // Keep the ordinary rate limit.
        }
        p.early_inbox.extend(std::mem::take(&mut coop.progress.early_heard));
    }
    for (id, item) in std::mem::take(&mut coop.progress.heard) {
        let got = if is_host { wire::decode(&item) } else { wire::from_host(id, &item) };
        let Some(got) = got else {
            warn!("co-op: player {} sent a progress item this game cannot read", id + 1);
            continue;
        };
        match &got {
            // A guest's join choice: the host answers it with the character's saved place
            // (`super::places`).
            Item::Progress(Progress::JointChoice { character, on, .. }) if is_host => coop.progress.places.asks.push((id, *character, *on)),
            // The host's answer to this guest's join choice: not a catch-up.
            Item::Progress(Progress::For { to, what }) if !is_host && matches!(**what, Progress::Spawn { .. }) => {
                if p.my_id == Some(*to) {
                    coop.progress.places.reply = super::places::reply_of(what);
                    coop.progress.places.answered = true;
                }
                continue;
            }
            _ => {}
        }
        match got {
            Item::Progress(Progress::Save { stamp, .. }) if is_host => {
                if coop.progress.forward.take(now) {
                    info!("co-op: player {} saved: the host's autosave comes forward", id + 1);
                    p.inbox.push((id, Out::Save { stamp, kind: fnv_save::SaveKind::Auto }));
                } else {
                    info!("co-op: player {} saved: the host autosaved a moment ago", id + 1);
                }
            }
            Item::Progress(what) => p.inbox.extend(shared_of(what).map(|o| (id, o))),
            Item::Quest(q) if !is_host => {
                // Told from the quest last told, even when messages for a later one wait.
                let told = coop.progress.quest_untold.take().unwrap_or_else(|| coop.progress.host_quest.clone());
                coop.progress.host_quest = host_quest(&q);
                coop.progress.quest_untold = Some(told);
            }
            Item::Level(l) if !is_host => {
                if coop.progress.host_level.is_none_or(|h| h.level != l.level) {
                    info!("co-op: the host is level {} with {} XP", l.level, l.xp);
                }
                coop.progress.host_level = Some(l);
            }
            Item::Story(entries) if !is_host => coop.story.heard.push(entries),
            // A host's kind on the host: the guard dropped it already.
            Item::Quest(_) | Item::Level(_) | Item::Story(_) => {}
        }
    }
}

/// The awards player `id` did not acknowledge ([`Event::Unacked`]), kept for its character.
pub(super) fn keep_unacked(p: &mut CoopProgress, id: u8, items: &[Vec<u8>]) {
    let awards: Vec<Out> = items
        .iter()
        .filter_map(|item| match wire::decode(item) {
            // One of an earlier catch-up, lost on the way too.
            Some(Item::Progress(Progress::For { what, .. })) => shared_of(*what),
            Some(Item::Progress(what)) => shared_of(what),
            _ => None,
        })
        .collect();
    info!("co-op: player {} did not acknowledge {} award(s): kept for its return", id + 1, awards.len());
    p.keep_unacked(id, awards);
}

/// What `nvf_play::coop_progress` has to send, sent.
fn send_out(coop: &mut Coop, p: &mut CoopProgress) {
    let out = p.take_outbox();
    let early = std::mem::take(&mut p.early_outbox);
    let Some(link) = coop.link.as_ref() else { return };
    let is_host = link.is_host();
    if is_host {
        p.send_waiting(|id, item| {
            let what = net_of(item.clone());
            if !link.send_to_same_guest(id, what.encode()) {
                return false;
            }
            if let Some((_, quest, stage)) = offers(&what) {
                coop.progress.checks.offered(1 << id, quest, stage);
            }
            true
        });
        for r in early {
            let to: Vec<u8> = coop.peers.keys().copied().filter(|id| link.supports_peer(*id, nvf_coop::net::REWARD_EARLY_FEATURE)).collect();
            let sent = link.send_reward_early(r);
            info!("co-op: early reward for quest {:#010X}, award {} ({} XP, {} caps): sent {sent}, guests with the lane: {to:?}", r.quest, r.award, r.xp, r.caps);
        }
    }
    for item in out {
        // Lost peers have a catch-up instead. In particular an unnumbered
        // loose reward must not also wait on their live stream.
        let live = match &item {
            Out::Reward { award, .. } if is_host && (p.has_waiting() || p.returns.away() != 0 || coop.peers.values().any(|peer| peer.lost)) => Some(*award),
            _ => None,
        };
        if let Some(award) = live {
            let bytes = net_of(item.clone()).encode();
            for id in p.connected.clone() {
                let queued = p.defer_if_blocked(id, &item) || link.send_reliable(Some(id), bytes.clone());
                if !queued || link.supports_peer(id, nvf_coop::net::REWARD_EARLY_FEATURE) {
                    p.returns.keep_copy(id, Some(award));
                }
                if !queued {
                    warn!("co-op: a reward was not sent: the stream to player {} is full", id + 1);
                }
            }
            continue;
        }
        let recipients = p.live_recipients(&item);
        let what = net_of(item);
        // A guest sends only its own kinds; the host's are its alone.
        if !is_host && what.host_only() {
            continue;
        }
        if let Some((to, quest, stage)) = offers(&what).filter(|_| is_host) {
            coop.progress.checks.offered(to, quest, stage);
        }
        if let Some(ids) = recipients {
            let bytes = what.encode();
            for id in ids {
                if !link.send_reliable(Some(id), bytes.clone()) {
                    warn!("co-op: a progress item was not sent: the stream to player {} is full", id + 1);
                }
            }
            continue;
        }
        let to = if is_host { addressee(&what) } else { None };
        if !link.send_reliable(to, what.encode()) {
            warn!("co-op: a progress item was not sent: the stream to {} is full", to.map_or("the others".to_string(), |t| format!("player {}", t + 1)));
        }
    }
}

/// The host's players' stand-in actors by player id (none on a guest or alone, nor for a
/// player with no actor yet).
fn stand_ins(host: bool, peers: impl Iterator<Item = (u8, Option<FormId>)>) -> std::collections::BTreeMap<u8, FormId> {
    if !host {
        return Default::default();
    }
    peers.filter_map(|(id, a)| Some((id, a?))).collect()
}

/// The downed players, handed to the progress side, which acts on them.
fn feed_downed(p: &mut CoopProgress, downed: Option<&nvf_play::coop_downed::DownedPlayers>) {
    let d = downed.copied().unwrap_or_default();
    p.everyone_down = d.everyone;
    p.alone_down = d.alone;
}

/// Each frame: the mailbox between the link and `nvf_play::coop_progress` (module notes).
#[allow(clippy::type_complexity)]
pub(super) fn progress(
    mut coop: ResMut<Coop>,
    mut p: ResMut<CoopProgress>,
    mut script: Option<ResMut<nvf_play::script::ScriptState>>,
    data: Option<Res<nvf_play::pipboy::data::DataState>>,
    main_menu: Option<Res<nvf_play::main_menu::MainMenu>>,
    mut quest_lines: Option<ResMut<nvf_play::quest_messages::QuestMessages>>,
    (time, sim, loc, player, downed): (Res<Time>, Option<Res<nvf_play::sim::SimState>>, Option<Res<Location>>, Option<Res<nvf_play::player::Player>>, Option<Res<nvf_play::coop_downed::DownedPlayers>>),
) {
    let here = loc.as_deref().map(place_of).zip(player.as_deref().map(|p| p.feet));
    let coop = &mut *coop;
    let p = &mut *p;
    let role = match coop.link.as_ref() {
        None => Role::Solo,
        Some(l) if l.is_host() => Role::Host,
        Some(_) => Role::Guest,
    };
    p.role = role;
    p.my_id = coop.link.as_ref().and_then(Link::id);
    // Who is down (`coop.rs` `downed`): what takes everyone back to the last shared save,
    // and a guest down on its own back to its own.
    feed_downed(p, downed.as_deref());
    // The handshake precedes the welcome. Keep the key for this visit, including
    // while the host reloads. Only a proven key can remember quest sync.
    if role != Role::Guest {
        p.host_key = None;
        p.loot_peer = None;
        coop.clock_heard = None;
    } else if p.my_id.is_some() && p.host_key.is_none() && p.loot_peer.is_none() {
        if let Some(control) = &coop.control {
            p.host_key = control.host_key().as_ref().map(nvf_signal::wire::key_hex);
            if p.host_key.is_none() {
                p.loot_peer = coop.link.as_ref().and_then(Link::host_addr)
                    .and_then(|addr| control.key_at(addr)).as_ref().map(nvf_signal::wire::key_hex);
            }
        }
    }
    p.host_clock = role == Role::Guest && coop.clock_heard.is_some();
    // Who is here, who is heard from now, and their names (the host's catch-up for a
    // player that drops and comes back, `nvf_play::coop_progress::Returns`).
    p.present = coop.peers.keys().copied().collect();
    p.connected = coop.peers.iter().filter(|(_, q)| !q.lost).map(|(id, _)| *id).collect();
    // The host: each player's stand-in actor in this world, which the kill, hit and stage
    // credits are addressed by. Without it every guest credit is dropped (no kill XP for a
    // guest) and no stage offer reaches a guest.
    p.peer_actors = stand_ins(role == Role::Host, coop.peers.iter().map(|(&id, q)| (id, q.actor)));
    p.peer_spots = if role == Role::Host { coop.peers.iter().filter_map(|(&id, q)| q.newest().map(|s| (id, (space_of(s.place), s.feet)))).collect() } else { Default::default() };
    // Kept after a player leaves: its drop is told by its name, not "Player 2".
    let names: Vec<(u8, String)> = coop.peers.iter().map(|(id, q)| (*id, q.shown_name(*id))).collect();
    p.peer_names.extend(names);
    let now = std::time::Instant::now();
    take_heard(coop, p, now);
    send_out(coop, p);
    let g = script.as_deref_mut().and_then(|s| s.rt.as_mut()).map(|rt| &mut rt.game);
    let Some(g) = g else { return };
    match role {
        Role::Host if !main_menu.is_some_and(|m| m.open) => {
            coop.progress.views.set_quest(quest_view(data.as_deref(), g));
            coop.progress.views.set_level(LevelView { level: g.player_level().clamp(0.0, f64::from(u16::MAX)) as u16, xp: g.player.xp.clamp(0.0, f64::from(u32::MAX)) as u32 });
            super::places::host_places(coop, g, sim.as_deref(), here, time.elapsed_secs());
            let Some(link) = coop.link.as_ref() else { return };
            for item in coop.progress.views.due(now) {
                // A full stream sends the whole view again once it starts again.
                let _ = link.send_reliable(None, item);
            }
        }
        Role::Guest => {
            // The host's quest messages, once this game's scripts are there to name them.
            if let Some(told) = coop.progress.quest_untold.take() {
                let new = coop.progress.host_quest.as_ref();
                let notices = host_quest_notices(new.and_then(|n| g.data.quests.get(&n.quest)), told.as_ref(), new);
                // Not what the story's lines showed already (`story::untold`).
                for n in super::story::untold(&mut coop.story.told, new.map_or(0, |n| n.quest.0), notices) {
                    info!("co-op: the host's quest: {}", nvf_play::quest_messages::describe(&n));
                    if let Some(l) = quest_lines.as_deref_mut() {
                        l.push(n);
                    }
                }
            }
            if g.coop_guest && g.coop_host_quest != coop.progress.host_quest {
                g.coop_set_host_quest(coop.progress.host_quest.clone());
            }
            let host_name = coop.peers.get(&0).map(|p| p.name.clone()).filter(|n| !n.is_empty());
            if g.coop_host_name != host_name {
                g.coop_host_name = host_name;
            }
        }
        // Not a guest (any more): the host's quests and story are this game's no longer.
        _ if g.coop_holds_host_story() => {
            g.coop_forget_host_quests();
            g.coop_host_story = Default::default();
            g.coop_host_name = None;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_load_renews_the_join_even_in_the_same_slot() {
        let mut coop = Coop::new(String::new());
        let mut p = CoopProgress { role: Role::Guest, my_id: Some(1), joint_sent: true, joint_sent_as: Some((false, 0)), ..Default::default() };
        let now = std::time::Instant::now();
        let _ = coop.host_event(&Event::HostRestarting);
        let _ = coop.host_event(&Event::HostBack);
        take_heard(&mut coop, &mut p, now);
        assert!(!p.joint_sent);
        assert_eq!(p.my_id, Some(1));
        p.joint_sent = true;
        coop.progress.host_stream(&Event::HostNewRun);
        coop.progress.host_stream(&Event::RelReset { id: 0 });
        take_heard(&mut coop, &mut p, now);
        assert!(p.joint_sent, "one introduction per return");
        coop.progress.host_stream(&Event::HostNewRun);
        coop.progress.host_stream(&Event::RelReset { id: 0 });
        take_heard(&mut coop, &mut p, now);
        assert!(!p.joint_sent, "a restart detected only by the new stream");
    }

    /// A host with a guest in slot 1, all events taken. With `replaced`, a second run said
    /// Hello from that address since, and its events wait.
    fn host_with_a_guest(replaced: bool) -> Coop {
        use std::net::SocketAddr;
        use std::sync::Mutex;

        // Pass only the Hellos to the host. No acknowledgements can change pending().
        type Packet = (Vec<u8>, SocketAddr);
        struct Hellos {
            here: SocketAddr,
            host: SocketAddr,
            queue: Arc<Mutex<VecDeque<Packet>>>,
        }
        impl Transport for Hellos {
            fn send_to(&self, bytes: &[u8], to: SocketAddr) -> std::io::Result<usize> {
                if to == self.host {
                    self.queue.lock().unwrap().push_back((bytes.to_vec(), self.here));
                }
                Ok(bytes.len())
            }
            fn recv_from(&mut self, buf: &mut [u8]) -> std::io::Result<Option<(usize, SocketAddr)>> {
                if self.here != self.host {
                    return Ok(None);
                }
                Ok(self.queue.lock().unwrap().pop_front().map(|(bytes, from)| {
                    buf[..bytes.len()].copy_from_slice(&bytes);
                    (bytes.len(), from)
                }))
            }
            fn local_addr(&self) -> std::io::Result<SocketAddr> { Ok(self.here) }
        }
        let host = SocketAddr::from(([127, 0, 0, 1], 1));
        let guest = SocketAddr::from(([127, 0, 0, 1], 2));
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let endpoint = |here| Box::new(Hellos { here, host, queue: queue.clone() });
        let secret = || Box::new(SharedSecret::new(7).unwrap());
        let mut session = Session::host_on(endpoint(host), secret());
        let hello = |token| Session::join_on(endpoint(guest), secret(), &[host], 0, "A", token).tick(std::time::Instant::now());
        hello(1);
        session.tick(std::time::Instant::now());
        assert!(session.take_events().iter().any(|e| matches!(e, Event::Joined { id: 1, .. })));
        if replaced {
            hello(2);
            session.tick(std::time::Instant::now());
        }
        let mut coop = Coop::new("Host".into());
        coop.link = Some(Link::new(session).unwrap());
        coop
    }

    fn pending(coop: &Coop) -> usize {
        coop.link.as_ref().unwrap().traffic()[0].pending
    }

    #[test]
    fn a_catch_up_never_goes_to_the_slots_next_run() {
        let mut coop = host_with_a_guest(true);
        let what = Out::Reward { quest: 0, award: 7, xp: 50, caps: 0 };
        let mut p = CoopProgress {
            role: Role::Host,
            connected: [1].into(),
            joint_peers: [(1, (81, false))].into(),
            outbox: vec![Out::For { to: 1, what: Box::new(what.clone()) }],
            ..Default::default()
        };
        send_out(&mut coop, &mut p);
        assert_eq!(pending(&coop), 0, "the new run gets nothing of the old character's");
        assert!(p.has_waiting());
        // The host's game hears of the new run: the award waits for its character.
        assert!(coop.link.as_ref().unwrap().events().contains(&Event::Restarted { id: 1 }));
        p.forget_join(1);
        p.joint_peers = [(1, (82, false)), (2, (81, false))].into();
        p.connected.insert(2);
        send_out(&mut coop, &mut p);
        assert_eq!(pending(&coop), 0);
        let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &p.peer_names, std::time::Instant::now());
        assert_eq!(back[0].items, [Out::For { to: 2, what: Box::new(what) }]);
    }

    #[test]
    fn a_numbered_live_award_before_identification_is_sent_and_kept_for_the_catch_up() {
        let mut coop = host_with_a_guest(false);
        let full = Out::Reward { quest: 0, award: 42, xp: 50, caps: 0 };
        let mut p = CoopProgress { role: Role::Host, joint_peers: [(1, (81, false))].into(), ..Default::default() };
        p.forget_join(1);
        let now = std::time::Instant::now();
        p.returns.record(&full, |_| None, now);
        p.outbox.push(full.clone());
        // Slot 1 is taken again, by a player who has not said which character it is.
        p.connected.insert(1);
        send_out(&mut coop, &mut p);
        assert_eq!(pending(&coop), 1, "live");
        p.joint_peers.insert(1, (81, false));
        let (_, back) = p.returns.track(&p.joint_peers, &p.connected, &p.peer_names, now);
        assert_eq!(back[0].items, [Out::For { to: 1, what: Box::new(full) }], "the same award again, by number");
    }

    /// A host and a guest over a line that can be cut each way. The host's events go to its
    /// progress as `take_events` passes them, and the guest's game takes what it hears.
    struct Cut {
        coop: Coop,
        p: CoopProgress,
        guest: Session,
        game: nvf_play::script::ScriptState,
        down: Arc<std::sync::atomic::AtomicBool>,
        up: Arc<std::sync::atomic::AtomicBool>,
        /// How far the guest's clock is ahead.
        ahead: std::time::Duration,
        paid: usize,
        refused: usize,
    }

    impl Cut {
        fn new() -> Cut {
            use std::net::SocketAddr;
            use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
            use std::sync::Mutex;
            type Queue = Arc<Mutex<VecDeque<Vec<u8>>>>;
            struct End {
                here: SocketAddr,
                there: SocketAddr,
                out: Queue,
                back: Queue,
                cut: Arc<AtomicBool>,
            }
            impl Transport for End {
                fn send_to(&self, bytes: &[u8], _: SocketAddr) -> std::io::Result<usize> {
                    if !self.cut.load(Relaxed) {
                        self.out.lock().unwrap().push_back(bytes.to_vec());
                    }
                    Ok(bytes.len())
                }
                fn recv_from(&mut self, buf: &mut [u8]) -> std::io::Result<Option<(usize, SocketAddr)>> {
                    Ok(self.back.lock().unwrap().pop_front().map(|b| {
                        buf[..b.len()].copy_from_slice(&b);
                        (b.len(), self.there)
                    }))
                }
                fn local_addr(&self) -> std::io::Result<SocketAddr> { Ok(self.here) }
            }
            let (h, g) = (SocketAddr::from(([127, 0, 0, 1], 1)), SocketAddr::from(([127, 0, 0, 1], 2)));
            let (to_guest, to_host) = (Queue::default(), Queue::default());
            let (down, up) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
            let secret = || Box::new(SharedSecret::new(7).unwrap());
            let host = Session::host_on(Box::new(End { here: h, there: g, out: to_guest.clone(), back: to_host.clone(), cut: down.clone() }), secret());
            let guest = Session::join_on(Box::new(End { here: g, there: h, out: to_host, back: to_guest, cut: up.clone() }), secret(), &[h], 0, "A", 1);
            let mut coop = Coop::new("Host".into());
            coop.link = Some(Link::new(host).unwrap());
            let mut game = nvf_play::script::ScriptState::over_no_plugins();
            game.rt.as_mut().unwrap().game.new_game();
            let p = CoopProgress { role: Role::Host, joint_peers: [(1, (81, false))].into(), ..Default::default() };
            let mut c = Cut { coop, p, guest, game, down, up, ahead: Default::default(), paid: 0, refused: 0 };
            c.until("the guest joins", |c| c.p.connected.contains(&1) && c.guest.id() == Some(1));
            c
        }

        fn xp(&self) -> f64 {
            self.game.rt.as_ref().unwrap().game.player.xp
        }

        /// Both games' frames until `done`.
        fn until(&mut self, what: &str, done: impl Fn(&Cut) -> bool) {
            let start = std::time::Instant::now();
            while !done(self) {
                assert!(start.elapsed() < std::time::Duration::from_secs(20), "{what}");
                self.frame();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }

        fn frame(&mut self) {
            for e in self.coop.link.as_ref().unwrap().events() {
                match e {
                    Event::Joined { id, .. } | Event::Back(id) => {
                        self.p.connected.insert(id);
                    }
                    Event::Lost(id) => {
                        self.p.connected.remove(&id);
                    }
                    Event::Unacked { id, items } => keep_unacked(&mut self.p, id, &items),
                    _ => {}
                }
            }
            send_out(&mut self.coop, &mut self.p);
            let (_, back) = self.p.returns.track(&self.p.joint_peers, &self.p.connected, &self.p.peer_names, std::time::Instant::now());
            self.p.outbox.extend(back.into_iter().flat_map(|b| b.items));
            self.guest.tick(std::time::Instant::now() + self.ahead);
            for e in self.guest.take_events() {
                let Event::Reliable { item, .. } = e else { continue };
                let what = match wire::from_host(0, &item) {
                    Some(Item::Progress(Progress::For { to: 1, what })) => *what,
                    Some(Item::Progress(what)) => what,
                    _ => continue,
                };
                let Progress::Reward { quest, award, xp, caps } = what else { continue };
                let g = &mut self.game.rt.as_mut().unwrap().game;
                match g.take_coop_award(FormId(quest), award, f64::from(xp), caps as i32).unwrap() {
                    Some(_) => self.paid += 1,
                    None => self.refused += 1,
                }
            }
        }

        /// The guest misses the host for long enough to say Hello again, and is heard again.
        /// An acknowledgement still due goes while the line is cut, so none comes before it.
        fn come_back(&mut self) {
            use std::sync::atomic::Ordering::Relaxed;
            self.down.store(true, Relaxed);
            self.up.store(true, Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(20));
            for wait in [std::time::Duration::from_secs(1), nvf_coop::net::LOST_AFTER] {
                self.guest.tick(std::time::Instant::now() + self.ahead);
                self.ahead += wait;
            }
            self.up.store(false, Relaxed);
            self.guest.tick(std::time::Instant::now() + self.ahead);
            self.down.store(false, Relaxed);
        }
    }

    const AWARD: Out = Out::Reward { quest: 0, award: 7, xp: 100, caps: 0 };

    /// #11273: the host's award is on its way when the link dies, and is never acknowledged.
    /// The guest is paid once on its return, also when the link dies under the catch-up.
    #[test]
    fn an_award_lost_with_the_link_is_paid_once_on_the_guests_return() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut c = Cut::new();
        let xp = c.xp();
        c.down.store(true, Relaxed);
        c.up.store(true, Relaxed);
        c.p.outbox.push(AWARD);
        for _ in 0..3 {
            c.frame();
        }
        assert_eq!((pending(&c.coop), c.xp()), (1, xp), "sent, not heard");
        c.until("the host notices", |c| c.p.returns.away() == 1);
        // Back for the catch-up, whose stream dies too: the guest hears nothing of it.
        c.up.store(false, Relaxed);
        c.ahead += nvf_coop::net::LOST_AFTER;
        c.until("the catch-up goes out", |c| c.p.returns.away() == 0 && pending(&c.coop) == 1);
        assert_eq!(c.xp(), xp);
        c.come_back();
        c.until("paid and acknowledged", |c| c.paid == 1 && pending(&c.coop) == 0 && !c.p.has_waiting());
        for _ in 0..50 {
            c.frame();
        }
        assert_eq!((c.paid, c.xp()), (1, xp + 100.0));
    }

    /// #11273: the award arrived and was paid, and only its acknowledgement was lost. The
    /// host sends it again on the guest's return, and the guest refuses it by its number.
    #[test]
    fn an_award_whose_acknowledgement_was_lost_is_not_paid_again() {
        use std::sync::atomic::Ordering::Relaxed;
        let mut c = Cut::new();
        let xp = c.xp();
        c.up.store(true, Relaxed);
        c.p.outbox.push(AWARD);
        c.until("paid", |c| c.paid == 1);
        assert_eq!((pending(&c.coop), c.xp()), (1, xp + 100.0), "not acknowledged");
        c.come_back();
        c.until("sent again and refused", |c| c.refused > 0 && pending(&c.coop) == 0);
        assert_eq!((c.paid, c.xp()), (1, xp + 100.0));
    }

    #[test]
    fn every_progress_maps_to_the_game_and_back() {
        let all = [
            Progress::Reward { quest: 1, award: 4, xp: 2, caps: 3 },
            Progress::Save { stamp: 4, kind: Progress::QUICK },
            Progress::Reload { stamp: 5 },
            Progress::Gift { batch: 1, item: 2, count: 3, quest: 4, stage: Progress::NO_STAGE },
            Progress::QuestEnded { quest: 6, failed: true },
            Progress::JointChoice { character: 7, on: true, sat_out: 0b100 },
            Progress::Stage { quest: 8, stage: 10, line: 9, line_end: false, prior: vec![1], to: 0b10 },
            Progress::StageResult { quest: 8, stage: 10, taken: true },
            Progress::KillCredit { to: 1, target: 2, target_base: 3, npc: true, xp: 4, karma: -5, killer: false, infamy: vec![(6, 7)] },
            Progress::HitCredit { to: 2, target: 3, weapon: 0, part: u32::MAX, dealt: 4, critical: false, crippled: true },
            Progress::For { to: 1, what: Box::new(Progress::Reward { quest: 1, award: 4, xp: 2, caps: 3 }) },
            Progress::Loan { id: 1, item: 2, count: 3, quest: 4, who: 5, lent: true },
        ];
        for p in all {
            assert_eq!(net_of(shared_of(p.clone()).unwrap()), p);
        }
    }

    #[test]
    fn who_is_down_reaches_the_progress_side() {
        let mut p = CoopProgress::default();
        let d = nvf_play::coop_downed::DownedPlayers { everyone: true, alone: false };
        feed_downed(&mut p, Some(&d));
        assert!(p.everyone_down && !p.alone_down);
        let d = nvf_play::coop_downed::DownedPlayers { everyone: false, alone: true };
        feed_downed(&mut p, Some(&d));
        assert!(!p.everyone_down && p.alone_down);
        feed_downed(&mut p, None);
        assert!(!p.everyone_down && !p.alone_down);
    }

    #[test]
    fn the_host_addresses_credits_by_each_players_stand_in() {
        let peers = || [(0u8, Some(FormId(0x301))), (1, None), (2, Some(FormId(0x302)))].into_iter();
        let m = stand_ins(true, peers());
        assert_eq!(m.get(&0), Some(&FormId(0x301)));
        assert_eq!(m.get(&1), None);
        assert_eq!(m.get(&2), Some(&FormId(0x302)));
        assert!(stand_ins(false, peers()).is_empty());
    }

    #[test]
    fn an_offer_a_catch_up_and_a_credit_go_only_to_their_players() {
        let stage = Progress::Stage { quest: 8, stage: 10, line: 0, line_end: false, prior: vec![], to: 0b0110 };
        assert_eq!(addressee(&stage), None);
        assert_eq!(offers(&stage), Some((0b0110, 8, 10)));
        let back = Progress::For { to: 3, what: Box::new(stage) };
        assert_eq!(addressee(&back), Some(3));
        assert_eq!(offers(&back), Some((0b1000, 8, 10)));
        assert_eq!(addressee(&Progress::HitCredit { to: 2, target: 0, weapon: 0, part: 0, dealt: 0, critical: false, crippled: false }), Some(2));
        assert_eq!(offers(&Progress::Reward { quest: 1, award: 0, xp: 1, caps: 1 }), None);
    }

    #[test]
    fn a_new_host_quest_is_added_and_an_objective_done_is_told_once() {
        let q = |objectives: &[(i32, bool)]| HostQuest { quest: FormId(9), objectives: objectives.iter().copied().collect(), completed: false, failed: false };
        let mut def = fnv_game::quest::QuestDef { name: Some("Q".into()), ..Default::default() };
        def.objectives.insert(10, fnv_game::quest::Objective { index: 10, text: Some("Do it".into()), ..Default::default() });
        let def = Some(&def);
        let first = host_quest_notices(def, None, Some(&q(&[(10, false)])));
        assert!(matches!(&first[0], QuestNotice::Added(n) if n == "Q"));
        let done = host_quest_notices(def, Some(&q(&[(10, false)])), Some(&q(&[(10, true)])));
        assert!(matches!(&done[..], [QuestNotice::Objectives(o)] if o[0].completed));
        assert!(host_quest_notices(def, Some(&q(&[(10, true)])), Some(&q(&[(10, true)]))).is_empty());
    }
}
