//! A completed quest's reward in co-op: when the host
//! completes a quest, each guest gets that quest's XP and caps.
//!
//! A quest's reward is not data: it is what the scripts that finish it give the player
//! [observed: FalloutNV.esm's completing stage result scripts and the dialogue result
//! scripts that set them call `RewardXP` and `Player.AddItem Caps001`]. So the host's
//! game keeps a [`RewardLedger`] of what its scripts gave the player (XP from `RewardXP`,
//! caps added to the player) and gives the gains around a completion to that quest: the
//! ones of the last [`BEFORE`] frames (a dialogue result script that pays before it sets
//! the completing stage), and the ones of the next [`AFTER`] frames (a quest script that
//! pays on its next run) [design]. Gains a result script of a quest gives (its stages',
//! its dialogue lines') are that quest's and wait for its completion however long it
//! takes: Sunny Smiles pays Back in the Saddle's caps in the end script of a VCG02 line
//! and the quest completes some seconds later, after the next lines [observed: buckallobill, in game, FNV 1.4.0.525; caps paid 5 s before VCG02 completed; FalloutNV.esm INFO 0x0010B3DA's
//! end script `Player.AddItem Caps001 50`] [design]. The engine takes the rewards that are due
//! ([`RewardLedger::due`]) and sends them to the guests, which take them with
//! [`Game::take_coop_reward`]. Item rewards stay the host's: they are for a later
//! "synced progression" option [design].
//!
//! **Script XP outside a completion** goes to the guests at once (#8656) [design]: with
//! [`RewardLedger::send_loose_now`] on (the default when no guest sits out a questline),
//! every XP gain outside an open completion — both loose gains outside any result script
//! and gains held for a paying quest (Deputy Beagle's rescue line INFO 0x000E501C) — is
//! emitted immediately by [`RewardLedger::due`] as a [`QuestReward`] of [`SCRIPT_XP`],
//! recording how much XP was already sent so a later completion claiming those gains
//! excludes it (paying only unsent XP and all caps) and expired gains are never sent
//! twice. With [`RewardLedger::send_loose_now`] off, held XP waits up to [`WAIT`] frames
//! for its quest to complete and loose XP waits [`BEFORE`] frames before going out as
//! [`SCRIPT_XP`]. Caps always wait for a completion (a script's caps may be a sale), and
//! challenges' reward scripts are the host's own (not recorded,
//! `functions::player::reward_xp`).
//!
//! **Hand-outs** are not rewards: the items a quest's or a dialogue line's result script
//! gives the player along the way (Sunny Smiles' varmint rifle and its rounds, Ringo's
//! Caravan deck) go to every player [design]. The ledger keeps
//! them ([`RewardLedger::hand_out`], not caps), unless the same script took money from the
//! player: caps, a faction's money or casino chips (a purchase, or an exchange at a casino's
//! cashier, #10935); each run of a result script is one batch, which names the quest
//! (and stage) whose script gave it ([`Gift`]). Quest items are hand-outs too [design: a
//! guest on a fresh save gets every item the host's quests hand out]. A guest takes them with
//! [`Game::take_coop_gift`]:
//! - nothing of a batch whose quest its own game has completed, or whose stage its own
//!   game has done (a guest whose save finished the story gets none of
//!   the items it already received there, and nothing stacks twice). For a stage
//!   first run here by a shared terminal choice, match actual grants instead [design];
//! - otherwise ammo, aid and chips always (a gun's rounds come with the gun);
//! - Caravan cards only if it had none when the batch began (one deck), into its Caravan
//!   cards as AddCardToPlayer puts them, not its inventory (the card's own script takes the
//!   card away on the host [observed: buckallobill, in game, FNV 1.4.0.525]; a guest's deck builder listed none [design]);
//! - anything else, quest items included, only if it has none of it yet (no second rifle,
//!   no second key).
//!
//! A guest that does not share the quest takes none of this, but for an add-on
//! checkpoint's gear while that holds its own items ([`Game::coop_checkpoint_lends`]).
//!
//! A weapon or armour piece taken this way that the host's script also equipped on its
//! player is equipped here too, locked on if it is there ([`Game::coop_wear_hand_outs`]).
//!
//! What a quest lent and takes back goes from the other players too (`crate::coop_loans`).
//!
//! A quest's own script (its GameMode and other blocks) and an object's script that
//! names a quest hand out too (a fresh guest gets every
//! quest item, also those a quest's script gives) [design]: [`RewardLedger::open_script`]
//! around each such run outside a result script. The quest is the script's own, or the
//! first quest the object's script names in its reference list (Dead Money's Tampico
//! script SCPT 0x0100FFD4 names NVDLC01MQ03b, Honest Hearts' SCPT 0x0200F703 names
//! NVDLC02MQ02c) [observed: the data], else the quest whose stage or objective the run
//! sets; the stage is that quest's stage then (or the stage the run sets). An object's
//! script that names no quest and moves none (a pickup, a vendor) hands out nothing,
//! and a run that takes anything from the player (an exchange such as Old World Blues'
//! or Lonesome Road's book and junk chutes, a purchase) keeps its items the host's.

use crate::coop_loans::{Loan, LoanNote};
use crate::game::Game;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Gains this many frames before a completion are its reward (about half a second).
pub const BEFORE: u64 = 30;
/// Gains this many frames after a completion are its reward too (about a second); the
/// reward is due then.
pub const AFTER: u64 = 60;

/// XP a quest's result script gave waits this many frames (about 15 s) for that quest to
/// complete before it goes to the guests as script XP [design: Sunny Smiles' caps came
/// 5 s before VCG02 completed].
pub const WAIT: u64 = 900;

/// A guest's stage caps from a terminal choice wait this many frames for the host's reward (two
/// minutes at 60 a second: the host's may wait [`WAIT`] frames of a slower game) [design].
pub const CHOICE_KEPT: u64 = 7200;

/// The "quest" of script XP no completion claimed (module notes).
pub const SCRIPT_XP: FormId = FormId(0);

/// Gains held for quests to complete kept at most, but for those with unsent XP (the oldest
/// go first).
const HELD_MAX: usize = 256;

/// The caps item (main's `caravan::CAPS`).
pub use crate::caravan::CAPS;

/// Whether a guest whose own game completed a quest takes that quest's completion XP and
/// caps again when the host completes it. On: every guest takes XP and caps, finished
/// or not; only items keep the no-repeat rule [design].
pub const REPEAT_DONE_REWARDS: bool = true;

/// One item of a hand-out batch (module notes): what the host's result script gave the
/// player, and the quest and stage that script belongs to (`stage` `None`: a dialogue
/// line's script, or a script of the quest's own run).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gift {
    pub batch: u32,
    pub item: FormId,
    pub count: i32,
    pub quest: Option<FormId>,
    pub stage: Option<i32>,
}

/// A completed quest's XP and caps, for the guests.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestReward {
    pub quest: FormId,
    /// Which award this is, the same in its early part, its full amount and a replay of
    /// either (0: none). A quest completed again has a new one, and so has each script XP.
    pub award: u64,
    /// XP as `RewardXP` was given it (before the host's perks changed it).
    pub xp: f64,
    pub caps: i32,
}

impl QuestReward {
    /// Nothing to give.
    pub fn is_empty(&self) -> bool {
        self.xp <= 0.0 && self.caps <= 0
    }
}

/// A completed quest whose reward window is still open inside [`RewardLedger`].
#[derive(Debug, Clone)]
struct OpenReward {
    reward: QuestReward,
    until: u64,
    early_sent: bool,
}

/// A gain outside any result script, waiting in [`RewardLedger::recent`] for a nearby
/// completion to claim it.
#[derive(Debug, Clone)]
struct RecentGain {
    frame: u64,
    xp: f64,
    /// XP from this gain already emitted early as [`SCRIPT_XP`] (#8656).
    xp_sent: f64,
    caps: i32,
}

/// A gain from a quest's result script, waiting in [`RewardLedger::held`] for that quest
/// to complete.
#[derive(Debug, Clone)]
struct HeldGain {
    frame: u64,
    quest: FormId,
    xp: f64,
    /// XP from this gain already emitted early as [`SCRIPT_XP`] (#8656).
    xp_sent: f64,
    caps: i32,
}

/// What the host's scripts gave its player, and the quests they were for (module notes).
/// Off ([`RewardLedger::on`] false) it keeps nothing: only a co-op host turns it on.
#[derive(Debug, Clone)]
pub struct RewardLedger {
    pub on: bool,
    /// Whether unsent XP outside an open completion (loose `recent` gains and `held`
    /// result-script gains) is paid to guests at once as [`SCRIPT_XP`] instead of waiting
    /// [`BEFORE`] / [`WAIT`] frames (#8656). Caps still wait for a completion.
    pub send_loose_now: bool,
    /// Gains no completion has claimed.
    recent: VecDeque<RecentGain>,
    /// Completed quests whose reward is still growing, with the frame it is due.
    open: Vec<OpenReward>,
    /// The quest whose result script runs now ([`RewardLedger::paying`]).
    paying: Option<FormId>,
    /// Gains a quest's result scripts gave, waiting for that quest's completion.
    held: Vec<HeldGain>,
    /// Hand-outs of the result script running now.
    giving: Vec<Given>,
    /// Its `RemoveItem` calls on the player (`crate::coop_loans`).
    taking: Vec<Loan>,
    /// The run that ended last, until [`Game::coop_settle_run`] takes it.
    closed: Option<ClosedRun>,
    /// Loans to tell the guests of, each with the last batch of hand-outs before it.
    loans: Vec<(u32, LoanNote)>,
    /// The quest stage whose result script runs now (`Game::set_stage`): (quest, stage).
    pub stage: Option<(FormId, i32)>,
    /// Hand-outs ready for the guests.
    pub gifts: Vec<Gift>,
    /// Quests that ended in the host's game, in the order they did: completed (`false`)
    /// or failed (`true`, a Fail Quest stage or FailQuest), for the guests' quest lines
    /// and lists. Each goes at once, apart from the completion's reward, which
    /// waits for its window ([`RewardLedger::due`]) and is left out when it gives nothing:
    /// a quest that pays nothing and fails a second after it completes (VMS39
    /// [observed: buckallobill, in game, FNV 1.4.0.525]) showed neither line on the guest when the line rode the reward [design: a found bug].
    pub ended: Vec<(FormId, bool)>,
    batch: u32,
    /// The last [`QuestReward::award`] given out. Each run of a host starts it at a random
    /// 64-bit number, so no two runs or hosts give the same award.
    pub last_award: u64,
    /// The quest or object script running now outside any result script
    /// ([`RewardLedger::open_script`]).
    scripted: Option<ScriptRun>,
    /// A guest: the current terminal item, stage caps and notices.
    pub choice: ChoicePay,
}

/// A guest's stage caps and quest notices expire after [`CHOICE_KEPT`] frames.
/// Only the host awards nested script XP.
#[derive(Debug, Clone, Default)]
pub struct ChoicePay {
    /// The terminal item's own script while it runs (its unit's key): the host pays nothing for
    /// its own calls.
    pub unit: Option<std::sync::Arc<str>>,
    /// Stage runs and actual grants this session, cleared on leaving the host.
    grants: BTreeMap<(FormId, i32), StageGrants>,
    /// A transfer excluded from the host's reward ledger.
    pub(crate) transferring: bool,
    /// (frame, the quest whose stage paid, caps).
    paid: Vec<(u64, FormId, i32)>,
    /// (frame, quest, failed).
    ended: Vec<(u64, FormId, bool)>,
}

/// Match a repeated stage's runs to the host's successive gift batches [design].
/// A positive balance was given here first, a negative one by the host.
#[derive(Debug, Clone, Default)]
struct StageGrants {
    local: usize,
    remote: usize,
    batch: Option<u32>,
    balance: BTreeMap<(usize, FormId), i32>,
}

impl ChoicePay {
    pub(crate) fn start_stage(&mut self, key: (FormId, i32), already_done: bool) {
        if self.unit.is_none() {
            return;
        }
        let grants = self.grants.entry(key).or_default();
        // A stage already done in this character's own game stays protected.
        if !already_done || grants.local != 0 {
            grants.local += 1;
        }
    }

    /// Spend earlier deliveries once, even across successive choices.
    pub(crate) fn local_count(&mut self, key: (FormId, i32), item: FormId, count: i32) -> i32 {
        let Some(g) = self.grants.get_mut(&key) else { return count };
        let Some(balance) = g.balance.get_mut(&(g.local.max(1), item)) else { return count };
        let matched = count.min(balance.saturating_neg().max(0));
        *balance += matched;
        count - matched
    }

    pub(crate) fn granted(&mut self, grant: &crate::coop_story::HandOut) {
        let (Some(q), Some(s)) = (grant.quest, grant.stage) else { return };
        if let Some(g) = self.grants.get_mut(&(q, s)) {
            let balance = g.balance.entry((g.local.max(1), grant.item)).or_default();
            *balance = balance.saturating_add(grant.count);
        }
    }

    fn expire(&mut self, frame: u64) {
        self.paid.retain(|p| frame.saturating_sub(p.0) <= CHOICE_KEPT);
        self.ended.retain(|e| frame.saturating_sub(e.0) <= CHOICE_KEPT);
    }

    pub(crate) fn quest_ended(&mut self, frame: u64, quest: FormId, failed: bool) {
        if self.unit.is_some() {
            self.expire(frame);
            self.ended.push((frame, quest, failed));
        }
    }

    /// Whether this player's own choice ended `quest` this way just now: its line was shown.
    pub fn told(&self, frame: u64, quest: FormId, failed: bool) -> bool {
        self.ended.iter().any(|&(f, q, how)| q == quest && how == failed && frame.saturating_sub(f) <= CHOICE_KEPT)
    }

    // Another completion may claim stage caps only inside the host's window.
    fn matches_payment(ended: &[(u64, FormId, bool)], frame: u64, quest: FormId, paid: u64, source: FormId) -> bool {
        if source == quest {
            return true;
        }
        let completed = |f, failed: bool| !failed && frame.saturating_sub(f) <= CHOICE_KEPT;
        // A stage's own quest can claim it even after the cross-quest window closed.
        if ended.iter().any(|&(f, id, failed)| id == source && completed(f, failed)) {
            return false;
        }
        ended.iter().any(|&(f, id, failed)| {
            id == quest && completed(f, failed) && f.saturating_sub(paid) <= BEFORE && paid.saturating_sub(f) <= AFTER
        })
    }

    /// Wait for the reliable award before settling this stage's caps.
    pub fn pays(&self, frame: u64, quest: FormId) -> bool {
        self.paid.iter().any(|p| frame.saturating_sub(p.0) <= CHOICE_KEPT && Self::matches_payment(&self.ended, frame, quest, p.0, p.1))
    }

    /// Caps still owed after the local stage's payment.
    pub fn caps_left(&mut self, frame: u64, quest: FormId, mut caps: i32) -> i32 {
        self.expire(frame);
        for (paid, q, had) in &mut self.paid {
            if Self::matches_payment(&self.ended, frame, quest, *paid, *q) {
                let used = (*had).min(caps);
                *had -= used;
                caps -= used;
            }
        }
        self.paid.retain(|p| p.2 > 0);
        caps
    }
}

impl Default for RewardLedger {
    fn default() -> Self {
        Self {
            on: false,
            send_loose_now: true,
            recent: VecDeque::new(),
            open: Vec::new(),
            paying: None,
            held: Vec::new(),
            giving: Vec::new(),
            taking: Vec::new(),
            closed: None,
            loans: Vec::new(),
            stage: None,
            gifts: Vec::new(),
            ended: Vec::new(),
            batch: 0,
            last_award: 0,
            scripted: None,
            choice: ChoicePay::default(),
        }
    }
}

/// A quest's or an object's script run (a GameMode or event block), for its hand-outs
/// (module notes).
#[derive(Debug, Clone, Default)]
struct ScriptRun {
    /// The quest it is for, and that quest's stage then.
    quest: Option<(FormId, Option<i32>)>,
    /// It took something from the player (an exchange, a purchase).
    took: bool,
    giving: Vec<Given>,
    /// Its `RemoveItem` calls on the player (`crate::coop_loans`).
    taking: Vec<Loan>,
}

/// One item a running script gave the player.
#[derive(Debug, Clone, Copy)]
struct Given {
    item: FormId,
    count: i32,
    /// The quest and stage whose script gave it (a stage's script may set another quest's
    /// stage).
    quest: Option<FormId>,
    stage: Option<i32>,
    /// The guest whose talk the host runs got it (`crate::coop_party`): its alone.
    to: Option<u8>,
}

impl Given {
    fn loan(&self) -> Loan {
        Loan { item: self.item, count: self.count, quest: self.quest }
    }
}

/// What a script run that ended did with the player's items (`crate::coop_loans`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ClosedRun {
    /// The last batch of hand-outs before this run's.
    pub after: u32,
    pub taken: Vec<Loan>,
    /// Handed to every player.
    pub shared: Vec<Loan>,
    /// Given to the guest whose talk it was.
    pub lent: Vec<Loan>,
}

/// What the host's scripts have for the guests, in order ([`RewardLedger::outgoing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outgoing {
    Gift(Gift),
    Loan(LoanNote),
}

/// Takes `count` of `item` out of `giving`, the newest first: a run that takes what it gave
/// gave nothing. What is left to take.
fn ungive(giving: &mut Vec<Given>, item: FormId, mut count: i32) -> i32 {
    for g in giving.iter_mut().rev().filter(|g| g.item == item) {
        let n = g.count.min(count);
        g.count -= n;
        count -= n;
    }
    giving.retain(|g| g.count > 0);
    count
}

impl RewardLedger {
    /// The scripts gave the player `xp` and `caps` in `frame`: to the newest quest still
    /// taking its reward, else kept for a completion to come.
    pub fn gain(&mut self, frame: u64, xp: f64, caps: i32) {
        if !self.on || (xp <= 0.0 && caps <= 0) {
            return;
        }
        let (xp, caps) = (xp.max(0.0), caps.max(0));
        if let Some(o) = self.open.last_mut() {
            o.reward.xp += xp;
            o.reward.caps += caps;
            return;
        }
        if let Some(q) = self.paying {
            self.held.push(HeldGain { frame, quest: q, xp, xp_sent: 0.0, caps });
            // Pay of quests that never complete (the freeform ones) is not kept for ever: the
            // oldest whose XP has gone to the guests goes. Unsent XP goes within [`WAIT`]
            // (`due`), so it stays.
            if self.held.len() > HELD_MAX {
                let older = self.held.len() - 1;
                if let Some(i) = self.held[..older].iter().position(|h| h.xp <= h.xp_sent) {
                    self.held.remove(i);
                }
            }
            return;
        }
        self.recent.push_back(RecentGain { frame, xp, xp_sent: 0.0, caps });
    }

    /// A result script gave the player `count` of `item` (not caps).
    pub fn hand_out(&mut self, item: FormId, count: i32) {
        self.hand_out_to(item, count, None);
    }

    /// [`Self::hand_out`], or with `to` a gain of that guest alone, whose talk the script
    /// runs for.
    pub(crate) fn hand_out_to(&mut self, item: FormId, count: i32, to: Option<u8>) {
        if !self.on || count <= 0 {
            return;
        }
        if self.paying.is_none() {
            if let Some(r) = self.scripted.as_mut() {
                r.giving.push(Given { item, count, quest: None, stage: None, to });
            }
            return;
        }
        // A stage's script may say another quest's line: that line's hand-outs name
        // no stage.
        let stage = self.stage.filter(|(q, _)| Some(*q) == self.paying).map(|(_, s)| s);
        self.giving.push(Given { item, count, quest: self.paying, stage, to });
    }

    /// Whether a script whose hand-outs count runs now.
    pub(crate) fn running(&self) -> bool {
        self.on && (self.paying.is_some() || self.scripted.is_some())
    }

    /// The running script asked the player for `count` of `item`.
    pub(crate) fn take_back(&mut self, item: FormId, count: i32) {
        let quest = self.paying;
        let (giving, taking) = match (quest, self.scripted.as_mut()) {
            (Some(_), _) => (&mut self.giving, &mut self.taking),
            (None, Some(r)) => (&mut r.giving, &mut r.taking),
            (None, None) => return,
        };
        let count = ungive(giving, item, count);
        crate::coop_loans::lend(taking, Loan { item, count, quest });
    }

    /// The last run that ended, once.
    pub(crate) fn take_closed(&mut self) -> Option<ClosedRun> {
        self.closed.take()
    }

    /// A loan to tell the guests of, after batch `after`.
    pub(crate) fn tell_loan(&mut self, after: u32, loan: Loan, lent: bool, who: u8) {
        let id = self.next_award();
        self.loans.push((after, LoanNote { id, loan, lent, who }));
    }

    /// The hand-outs and loans for the guests, in the order the scripts made them: what a
    /// run takes back goes before what it gives.
    pub fn outgoing(&mut self) -> Vec<Outgoing> {
        let mut loans = std::mem::take(&mut self.loans).into_iter().peekable();
        let mut out = Vec::new();
        for g in std::mem::take(&mut self.gifts) {
            while let Some((_, l)) = loans.next_if(|(after, _)| *after < g.batch) {
                out.push(Outgoing::Loan(l));
            }
            out.push(Outgoing::Gift(g));
        }
        out.extend(loans.map(|(_, l)| Outgoing::Loan(l)));
        out
    }

    /// A run ended: `given` is one batch for the guests, but for what one guest got.
    fn close_run(&mut self, taken: Vec<Loan>, given: Vec<Given>) -> usize {
        if taken.is_empty() && given.is_empty() {
            return 0;
        }
        let after = self.batch;
        let (lent, shared): (Vec<Given>, Vec<Given>) = given.into_iter().partition(|g| g.to.is_some());
        if !shared.is_empty() {
            self.batch = self.batch.wrapping_add(1);
        }
        let batch = self.batch;
        self.gifts.extend(shared.iter().map(|g| Gift { batch, item: g.item, count: g.count, quest: g.quest, stage: g.stage }));
        let n = shared.len();
        let loans = |g: Vec<Given>| g.iter().map(Given::loan).collect();
        self.closed = Some(ClosedRun { after, taken, shared: loans(shared), lent: loans(lent) });
        n
    }

    /// The result script that ran ended: its hand-outs become one batch for the guests,
    /// unless it took money from the player (`bought`: a purchase is the buyer's).
    pub fn handed_out(&mut self, bought: bool) -> usize {
        let mut given = std::mem::take(&mut self.giving);
        let taken = std::mem::take(&mut self.taking);
        if bought {
            given.clear();
        }
        self.close_run(taken, given)
    }

    /// A quest's or an object's script starts running outside any result script, for
    /// `quest` (the quest whose script it is, or the quest an object's script names;
    /// `None`: none yet) at that quest's `stage`. Whether this call opened the run (a run
    /// already open, or a result script running, keeps its own); [`Self::close_script`]
    /// ends what it opened.
    pub fn open_script(&mut self, quest: Option<(FormId, Option<i32>)>) -> bool {
        if !self.on || self.paying.is_some() || self.scripted.is_some() {
            return false;
        }
        self.scripted = Some(ScriptRun { quest, ..ScriptRun::default() });
        true
    }

    /// A quest's stage was set (`Some`) or its objective changed while a script ran: an
    /// object's script that named no quest is for this one, and a stage set of its own
    /// quest is the stage its hand-outs name.
    pub fn quest_moved(&mut self, quest: FormId, stage: Option<i32>) {
        let Some(r) = self.scripted.as_mut() else { return };
        match &mut r.quest {
            None => r.quest = Some((quest, stage)),
            Some((q, s)) if *q == quest && stage.is_some() => *s = stage,
            _ => {}
        }
    }

    /// The player lost an item while a script ran: that run's hand-outs were an exchange
    /// (or a purchase) and stay the host's.
    pub fn took_from_player(&mut self) {
        if let Some(r) = self.scripted.as_mut() {
            r.took = true;
        }
    }

    /// `items` of the script that runs now are not for the guests, who ask for their own
    /// (`crate::coop_quest_tools::Supply`).
    pub fn not_handed_out(&mut self, items: &std::collections::BTreeSet<FormId>) {
        if let Some(r) = self.scripted.as_mut() {
            r.giving.retain(|g| !items.contains(&g.item));
        }
    }

    /// The script run [`Self::open_script`] opened ended: its hand-outs become one batch
    /// for the guests if it is for a quest and took nothing from the player. The count.
    pub fn close_script(&mut self) -> usize {
        let Some(r) = self.scripted.take() else { return 0 };
        let quest = r.quest.map(|(q, _)| q);
        let taken = r.taking.into_iter().map(|l| Loan { quest, ..l }).collect();
        let given = match r.quest {
            Some((_, stage)) if !r.took => r.giving.into_iter().map(|g| Given { quest, stage, ..g }).collect(),
            _ => Vec::new(),
        };
        self.close_run(taken, given)
    }

    /// A result script of `quest` starts running (`Some`), or the one that ran before it
    /// is back (what this returned): its gains are held for `quest`'s completion.
    pub fn paying(&mut self, quest: Option<FormId>) -> Option<FormId> {
        std::mem::replace(&mut self.paying, quest)
    }

    /// The number of a new award (never 0).
    fn next_award(&mut self) -> u64 {
        self.last_award = self.last_award.wrapping_add(1).max(1);
        self.last_award
    }

    /// `quest` was completed in `frame`: it takes what was held for it, the gains of the
    /// last [`BEFORE`] frames (held for another quest or not: a result script may pay,
    /// move one quest on and complete another), and those of the next [`AFTER`].
    pub fn completed(&mut self, frame: u64, quest: FormId) {
        if self.on {
            self.ended.push((quest, false));
        }
        self.completion_gains(frame, quest);
    }

    /// A reversible completion still shares what its script gave the player.
    pub(crate) fn completion_gains(&mut self, frame: u64, quest: FormId) {
        if !self.on {
            return;
        }
        let mut r = QuestReward { quest, award: self.next_award(), xp: 0.0, caps: 0 };
        self.held.retain(|h| {
            let mine = h.quest == quest || h.frame.saturating_add(BEFORE) >= frame;
            if mine {
                r.xp += (h.xp - h.xp_sent).max(0.0);
                r.caps += h.caps;
            }
            !mine
        });
        // Older gains stay: their unsent XP goes as script XP (`due`).
        self.recent.retain(|g| {
            let mine = g.frame.saturating_add(BEFORE) >= frame;
            if mine {
                r.xp += (g.xp - g.xp_sent).max(0.0);
                r.caps += g.caps;
            }
            !mine
        });
        self.open.push(OpenReward { reward: r, until: frame + AFTER, early_sent: false });
    }

    /// The part of each open completion's reward already known at `frame` (before its
    /// [`AFTER`] window closes), yielded once per completion for immediate delivery on the
    /// optional `RewardEarly` lane (#8652). Completions that have not yet paid any whole
    /// XP or caps wait so a script paying on a later frame still goes early; completions
    /// whose window has already closed (`until <= frame`) are left for [`Self::due`].
    pub fn early(&mut self, frame: u64) -> Vec<QuestReward> {
        let mut out = Vec::new();
        for o in &mut self.open {
            if o.early_sent || frame >= o.until || o.reward.quest == SCRIPT_XP {
                continue;
            }
            if o.reward.xp >= 1.0 || o.reward.caps > 0 {
                o.early_sent = true;
                out.push(o.reward.clone());
            }
        }
        out
    }

    /// The rewards due by `frame` (their window closed), in the order the quests were
    /// completed; ones with nothing to give are left out.
    ///
    /// With [`Self::send_loose_now`] on, unsent XP in `recent` and `held` is yielded at
    /// once as [`SCRIPT_XP`] (and marked sent so a later completion or expiry excludes it);
    /// caps still wait for a completion. With [`Self::send_loose_now`] off, loose XP waits
    /// [`BEFORE`] frames and held XP waits [`WAIT`] frames.
    pub fn due(&mut self, frame: u64) -> Vec<QuestReward> {
        let mut out = Vec::new();
        // Script XP no completion can claim any more (or all unsent script XP at once when
        // `send_loose_now` is on) goes on its own (module notes); such caps are the host's.
        let mut loose = 0.0;
        while self.recent.front().is_some_and(|g| g.frame.saturating_add(BEFORE) < frame) {
            if let Some(g) = self.recent.pop_front() {
                loose += (g.xp - g.xp_sent).max(0.0);
            }
        }
        if self.send_loose_now {
            for g in &mut self.recent {
                let unsent = (g.xp - g.xp_sent).max(0.0);
                if unsent > 0.0 {
                    loose += unsent;
                    g.xp_sent = g.xp;
                }
            }
        }
        for h in &mut self.held {
            if self.send_loose_now || h.frame.saturating_add(WAIT) < frame {
                let unsent = (h.xp - h.xp_sent).max(0.0);
                if unsent > 0.0 {
                    loose += unsent;
                    h.xp_sent = h.xp;
                }
            }
        }
        self.held.retain(|h| h.xp > h.xp_sent || h.caps > 0);
        self.open.retain(|o| {
            if o.until <= frame {
                if !o.reward.is_empty() {
                    out.push(o.reward.clone());
                }
                false
            } else {
                true
            }
        });
        if loose > 0.0 {
            out.push(QuestReward { quest: SCRIPT_XP, award: self.next_award(), xp: loose, caps: 0 });
        }
        out
    }
}

/// One quest's taken rewards: the host's stage when they were taken, and the `(xp, caps)` pairs.
type TakenAt = (Option<i32>, BTreeSet<(u32, i32)>);

/// Per-session guard on a co-op guest against taking the same host quest reward twice
/// within one completion (for example, a live broadcast delivery followed by a `Returns`
/// catch-up replay after a `LOADING_CAP` pause or transient disconnect).
///
/// Keyed per quest (`quest != SCRIPT_XP`) by `(host_stage, xp, caps)`, where `host_stage`
/// is the host's stage for `quest` in [`Game::coop_host_story`]. Cleared for a quest when
/// the host's stage for it changes or it restarts after ending, so a genuinely repeatable
/// quest's later completion is still taken.
///
/// For a host that numbers no awards only: numbered ones go by [`CoopAwards`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TakenRewards {
    /// For each quest, the host's stage when its current completion's rewards were taken,
    /// and the `(xp, caps)` pairs already taken at that stage.
    by_quest: BTreeMap<FormId, TakenAt>,
}

impl TakenRewards {
    /// Whether no rewards have been recorded in this session.
    pub fn is_empty(&self) -> bool {
        self.by_quest.is_empty()
    }

    /// Forgets all recorded rewards (leaving a lobby).
    pub fn clear(&mut self) {
        self.by_quest.clear();
    }

    /// Forgets `quest`'s recorded rewards (its host stage changed or it restarted).
    pub fn clear_quest(&mut self, quest: FormId) {
        self.by_quest.remove(&quest);
    }

    /// Updates `quest`'s guard when the host's story entry for `quest` changes: clears it
    /// when the stage moves or a previously ended quest restarts, and binds an earlier
    /// stage-less record when the first story entry arrives already ended.
    pub fn note_host_quest_change(
        &mut self,
        quest: FormId,
        old: Option<&crate::coop::HostQuestState>,
        new: &crate::coop::HostQuestState,
    ) {
        match old {
            Some(o) if o.stage != new.stage || (o.ended && !new.ended) => {
                self.clear_quest(quest);
            }
            None if new.ended => {
                if let Some((stage, _)) = self.by_quest.get_mut(&quest) {
                    if stage.is_none() {
                        *stage = Some(new.stage);
                    }
                }
            }
            None => {
                self.clear_quest(quest);
            }
            _ => {}
        }
    }

    /// Whether `(quest, stage, xp, caps)` was already taken at `stage`.
    /// Returns `false` for [`SCRIPT_XP`] (no quest stage to track).
    pub fn has(&self, quest: FormId, stage: Option<i32>, xp: u32, caps: i32) -> bool {
        if quest == SCRIPT_XP {
            return false;
        }
        self.by_quest
            .get(&quest)
            .is_some_and(|(recorded_stage, taken)| *recorded_stage == stage && taken.contains(&(xp, caps)))
    }

    /// Records `(quest, stage, xp, caps)` as taken for `stage`. If `quest` had entries
    /// from a different host stage, replaces them with `stage`. No-op for [`SCRIPT_XP`].
    pub fn record(&mut self, quest: FormId, stage: Option<i32>, xp: u32, caps: i32) {
        if quest == SCRIPT_XP {
            return;
        }
        let entry = self.by_quest.entry(quest).or_insert_with(|| (stage, BTreeSet::new()));
        if entry.0 != stage {
            entry.0 = stage;
            entry.1.clear();
        }
        entry.1.insert((xp, caps));
    }
}

/// The early part this character was paid of an award.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct Paid {
    /// Nominal XP and caps, before this player's perks.
    xp: u32,
    caps: i32,
    /// Scaled XP minus whole points given, possibly negative after rounding.
    dropped: f64,
}

/// Finished awards remembered at most, the first finished forgotten first: as many as a
/// host's stream can bring before a catch-up repeats them (nvf-coop `rel::MAX_UNACKED`)
/// [design].
pub(crate) const AWARDS_MAX: usize = 4096;

/// What a co-op guest's character was paid of the awards its hosts numbered
/// ([`QuestReward::award`], #8652). Not by the host's quest stage: story pages travel apart
/// from rewards, so the stage held here may be an earlier or a later completion's. Saved
/// with the character, as its XP and caps are: a load takes both back to the same moment.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CoopAwards {
    /// Awards whose full amount has not come yet. Never forgotten before it does.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    early: BTreeMap<u64, Paid>,
    /// Awards paid in full, in the order they were.
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    done: VecDeque<u64>,
}

impl CoopAwards {
    pub fn is_empty(&self) -> bool {
        self.early.is_empty() && self.done.is_empty()
    }

    fn finish(&mut self, award: u64) {
        self.early.remove(&award);
        self.done.push_back(award);
        if self.done.len() > AWARDS_MAX {
            self.done.pop_front();
        }
    }
}

impl Game<'_> {
    /// The money the player carries: caps, faction money and casino chips, each with its
    /// count.
    pub(crate) fn coop_money(&self) -> Vec<(FormId, i32)> {
        let Some(inv) = self.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()) else { return Vec::new() };
        let money = |item: FormId| item == CAPS || self.world.forms.item(item).is_some_and(|i| matches!(i.kind, fnv_sim::forms::ItemKind::CaravanMoney | fnv_sim::forms::ItemKind::CasinoChip));
        inv.iter().filter(|(item, _)| money(*item)).collect()
    }

    /// Whether the player has less of any money than in `before` ([`Self::coop_money`]).
    pub(crate) fn coop_paid(&self, before: &[(FormId, i32)]) -> bool {
        let inv = self.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref());
        before.iter().any(|(item, n)| inv.map_or(0, |i| i.count(*item)) < *n)
    }

    /// Whether this guest leaves out the host's completion reward of `quest`: its own game
    /// completed it already and [`REPEAT_DONE_REWARDS`] is off. Script XP no completion
    /// claimed ([`SCRIPT_XP`]) names no quest and is always taken.
    pub fn coop_reward_done_here(&self, quest: FormId) -> bool {
        !REPEAT_DONE_REWARDS && quest != SCRIPT_XP && self.quests.get(&quest).is_some_and(|q| q.completed)
    }

    /// A co-op guest takes a quest's reward the host completed: the XP as `RewardXP`
    /// gives it (this player's perks change it, `crate::experience::award`), and the
    /// caps added as `AddItem` adds them (the "added" note shows). The XP given.
    pub fn take_coop_reward(&mut self, xp: f64, caps: i32) -> Result<f64, String> {
        Ok(self.take_coop_reward_part(xp, caps, 0.0)?.0)
    }

    /// [`Self::take_coop_reward`] for one part of an award: `carry` is the fraction of a
    /// point an earlier part dropped. The XP given, and the fraction this one dropped.
    fn take_coop_reward_part(&mut self, xp: f64, caps: i32, carry: f64) -> Result<(f64, f64), String> {
        // The caps first: when they cannot be added, no XP is given either.
        if caps > 0 {
            let added = self.world.add_item(FormId::PLAYER_REF, CAPS, caps).map_err(|e| e.to_string())?;
            for (item, count) in added {
                self.emit(crate::trace::EventKind::ItemAdded { to: FormId::PLAYER_REF, item, count, silent: false });
            }
        }
        Ok(if xp > 0.0 { crate::experience::award_part(self, crate::experience::Source::Script, xp.trunc(), carry) } else { (0.0, 0.0) })
    }

    /// A co-op guest takes the early part of the host's `award` (the optional
    /// `RewardEarly` lane, #8652), once and only before the full amount came
    /// ([`Self::take_coop_award`] then pays the rest). The XP given; `None`: nothing taken.
    pub fn take_coop_early_reward(&mut self, award: u64, xp: f64, caps: i32) -> Result<Option<f64>, String> {
        let xp = xp.clamp(0.0, f64::from(u32::MAX)).trunc() as u32;
        let caps = caps.max(0);
        let awards = &self.player.coop_awards;
        if award == 0 || (xp == 0 && caps == 0) || awards.early.contains_key(&award) || awards.done.contains(&award) {
            return Ok(None);
        }
        let (gained, dropped) = self.take_coop_reward_part(f64::from(xp), caps, 0.0)?;
        self.player.coop_awards.early.insert(award, Paid { xp, caps, dropped });
        Ok(Some(gained))
    }

    /// Take the host's full award once, less its early part and any stage caps
    /// already paid locally. Unnumbered awards use [`Self::take_coop_quest_reward`].
    pub fn take_coop_award(&mut self, quest: FormId, award: u64, xp: f64, caps: i32) -> Result<Option<(f64, i32)>, String> {
        if award == 0 {
            return self.take_coop_quest_reward_parts(quest, xp, caps);
        }
        if self.player.coop_awards.done.contains(&award) {
            return Ok(None);
        }
        let paid = self.player.coop_awards.early.get(&award).copied().unwrap_or_default();
        let xp = (xp.clamp(0.0, f64::from(u32::MAX)).trunc() as u32).saturating_sub(paid.xp);
        let caps = (caps.max(0) - paid.caps).max(0);
        let given = self.take_coop_reward_less_choice(quest, f64::from(xp), caps, paid.dropped)?;
        self.player.coop_awards.finish(award);
        Ok((xp > 0 || caps > 0).then_some(given))
    }

    /// Settle local stage caps only when the reward succeeds.
    fn take_coop_reward_less_choice(&mut self, quest: FormId, xp: f64, caps: i32, carry: f64) -> Result<(f64, i32), String> {
        let choice = &self.coop_rewards.choice;
        let before = (choice.paid.clone(), choice.ended.clone());
        let offered = caps;
        let caps = self.coop_rewards.choice.caps_left(self.frame, quest, caps);
        match self.take_coop_reward_part(xp, caps, carry) {
            Ok((gained, _)) => {
                // The local stage's AddItem was logged as reversible story loot.
                // The part that replaces actual shared pay belongs in the save.
                let kept = offered - caps;
                if kept > 0 {
                    self.coop_story.record_items(&[(CAPS, Default::default(), kept)], &[]);
                }
                Ok((gained, caps))
            }
            Err(e) => {
                let choice = &mut self.coop_rewards.choice;
                (choice.paid, choice.ended) = before;
                Err(e)
            }
        }
    }

    /// Stage caps are reversible story items until the host pays for them.
    pub(crate) fn coop_choice_caps(&mut self, caps: i32) {
        let Some((q, stage)) = self.coop_rewards.stage else { return };
        let choice = &mut self.coop_rewards.choice;
        if caps <= 0 || choice.unit.is_none() || choice.transferring {
            return;
        }
        let done = !self.data.quests.get(&q).is_some_and(|d| d.repeated_stages())
            && self.coop_host_story.quests.get(&q).is_some_and(|h| h.stage_done(stage));
        if !done {
            choice.expire(self.frame);
            choice.paid.push((self.frame, q, caps));
        }
    }

    /// A co-op guest takes the host's reward for `quest` at most once per completion
    /// ([`TakenRewards`]): returns `Ok(None)` when the same `(quest, host_stage, xp,
    /// caps)` was already taken this session (e.g. a duplicate `Shared::Reward` or a
    /// catch-up replay alongside a live delivery), and `Ok(Some(gained))` when awarded.
    ///
    /// Script XP with no quest ([`SCRIPT_XP`]) has no quest stage and is always taken so
    /// repeated identical-amount script awards (such as speech checks) are not blocked.
    pub fn take_coop_quest_reward(&mut self, quest: FormId, xp: f64, caps: i32) -> Result<Option<f64>, String> {
        Ok(self.take_coop_quest_reward_parts(quest, xp, caps)?.map(|(gained, _)| gained))
    }

    /// [`Self::take_coop_quest_reward`], with the caps given too.
    fn take_coop_quest_reward_parts(&mut self, quest: FormId, xp: f64, caps: i32) -> Result<Option<(f64, i32)>, String> {
        let stage = self.coop_host_story.quests.get(&quest).map(|s| s.stage);
        let xp_key = xp.clamp(0.0, f64::from(u32::MAX)).trunc() as u32;
        let caps_key = caps.max(0);
        if self.coop_rewards_taken.has(quest, stage, xp_key, caps_key) {
            return Ok(None);
        }
        let given = self.take_coop_reward_less_choice(quest, xp, caps_key, 0.0)?;
        self.coop_rewards_taken.record(quest, stage, xp_key, caps_key);
        Ok(Some(given))
    }

    /// Updates the guest's taken-reward guard when the host's story entry for `quest`
    /// changes ([`TakenRewards::note_host_quest_change`]).
    pub fn coop_note_host_quest_change(
        &mut self,
        quest: FormId,
        old: Option<&crate::coop::HostQuestState>,
        new: &crate::coop::HostQuestState,
    ) {
        self.coop_rewards_taken.note_host_quest_change(quest, old, new);
    }

    /// Whether this player's own game has done what gave the host `gift` already: its
    /// quest completed, or its stage done (module notes).
    pub fn coop_gift_done_here(&self, gift: &Gift) -> bool {
        if self.choice_stage(gift) {
            return false;
        }
        let Some(q) = gift.quest.and_then(|q| self.quests.get(&q)) else { return false };
        q.completed || gift.stage.is_some_and(|s| q.stages_done.contains(&s))
    }

    fn choice_stage(&self, gift: &Gift) -> bool {
        gift.quest.zip(gift.stage).and_then(|key| self.coop_rewards.choice.grants.get(&key)).is_some_and(|g| g.local != 0)
    }

    /// A co-op guest takes a hand-out of the host's scripts (module notes): `gift.batch`
    /// groups one script's items, `last` (the batch and whether this player had cards)
    /// is kept between the calls of a batch. The count given (0: this player keeps what
    /// it has, or did that part of the quest in its own game).
    pub fn take_coop_gift(&mut self, gift: &Gift, last: &mut Option<(u32, bool)>) -> Result<i32, String> {
        self.take_coop_gift_as(gift, last, false)
    }

    /// [`Game::take_coop_gift`], with `every` for split screen's player 2, which gets every
    /// item the host's quests hand out [design: player 2 gets all items, caps
    /// and XP from quests]: a second one of what it holds, and a Caravan deck when it has
    /// cards already ([`gift_given`]). What its own game did already, and an add-on
    /// checkpoint's gear outside it, still stay out (nothing is given twice).
    pub fn take_coop_gift_as(&mut self, gift: &Gift, last: &mut Option<(u32, bool)>, every: bool) -> Result<i32, String> {
        let lent = !self.coop_takes_quest(gift.quest) && self.coop_checkpoint_lends(gift);
        self.take_coop_gift_or_loan(gift, last, every, lent)
    }

    /// [`Game::take_coop_gift_as`], with `lent` for gear only lent, for as long as the
    /// checkpoint holds this player's items: what its own game did and what is unique do not
    /// matter ([`Game::coop_checkpoint_lends`]).
    pub(crate) fn take_coop_gift_or_loan(&mut self, gift: &Gift, last: &mut Option<(u32, bool)>, every: bool, lent: bool) -> Result<i32, String> {
        use fnv_sim::forms::ItemKind;
        let Gift { batch, item, count, .. } = *gift;
        if !lent && self.coop_gift_done_here(gift) {
            return Ok(0);
        }
        // A unique reward only for a character that claimed a stage of its quest
        // (coop-shared-progress.md §4.1, `crate::coop_uniques`).
        if !lent && !self.coop_unique_allowed(item) {
            tracing::info!("co-op: the host's hand-out {}: a unique reward of a quest this character claimed no stage of, so not here", self.data.name(item));
            return Ok(0);
        }
        // An add-on checkpoint's gear (Dead Money's collar): only while its checkpoint
        // holds this player's items (`Game::coop_checkpoint_of`).
        let held_in = match self.coop_checkpoint_of(gift.quest.unwrap_or(item)) {
            crate::coop::CheckpointGear::Free => None,
            crate::coop::CheckpointGear::In(c) => Some(c),
            crate::coop::CheckpointGear::Out => {
                tracing::info!("co-op: the host's hand-out {}: its add-on checkpoint does not hold this player's items, so not here", self.data.name(item));
                return Ok(0);
            }
        };
        // A stage hands that gear out once, also when a host that loaded a save plays the
        // stage again: a stack of cells must not double.
        let handed = held_in.and(gift.quest).zip(gift.stage).map(|(q, stage)| (item, q, stage));
        if handed.is_some_and(|h| self.coop_checkpoint_handed.contains(&h)) {
            return Ok(0);
        }
        let inv = self.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref());
        let has = inv.map_or(0, |i| i.count(item));
        let kind = self.world.forms.item(item).map(|i| i.kind);
        let card = kind == Some(ItemKind::CaravanCard) || self.data.caravan_cards.contains_key(&item);
        // The player's cards are its Caravan collection, not items: each card's script runs
        // AddCardToPlayer and takes the card away (docs/spec-notes/caravan.md §2). A guest
        // owns cards when its collection holds any (design: the deck
        // builder of a guest given Ringo's deck listed none).
        let had_cards = !self.player.caravan.cards.is_empty() || inv.is_some_and(|i| i.groups().any(|(it, _, _)| self.world.forms.item(it).is_some_and(|f| f.kind == ItemKind::CaravanCard)));
        let had = card.then(|| {
            let had = match *last {
                Some((b, had)) if b == batch => had,
                _ => had_cards,
            };
            *last = Some((batch, had));
            had
        });
        // A failed local stage condition counts as zero. A matching local
        // stack, even if spent, covers only that many units of this gift.
        let choice = self.choice_stage(gift) && !card && kind != Some(ItemKind::Note);
        let delivery = gift.quest.zip(gift.stage).filter(|_| !card && kind != Some(ItemKind::Note)
            && (choice || (self.coop_guest && self.party.terminals_shared)));
        let mut count = count;
        if let Some(key) = delivery {
            let repeated = self.data.quests.get(&key.0).is_some_and(|d| d.repeated_stages());
            let g = self.coop_rewards.choice.grants.entry(key).or_default();
            if g.batch.is_none() || (repeated && g.batch != Some(batch)) {
                g.batch = Some(batch);
                g.remote += 1;
            }
            if let Some(balance) = g.balance.get_mut(&(g.remote, item)) {
                let matched = count.max(0).min((*balance).max(0));
                *balance -= matched;
                // The local stage already gave these units. They are as much
                // on loan as the remainder that we add below, and as much given
                // live: a replay of the claimed stage must not owe them again. What a
                // checkpoint only lends has its own record.
                if matched > 0 && !lent {
                    self.coop_note_loan(0, Loan { item, count: matched, quest: gift.quest });
                    self.player.claims.given.entry(key.0).or_default().insert(key.1);
                }
                count -= matched;
                if count == 0 {
                    // All of it was here already: that is this stage's hand-out at the
                    // checkpoint, as if taken below. A rest still to add writes it there.
                    if matched > 0 {
                        self.coop_checkpoint_handed.extend(handed);
                    }
                    return Ok(0);
                }
            }
        }
        let give = gift_given(kind, had, has, self.player.notes.contains(&item), every || choice);
        // Lent by the host's story (`Game::follow_story_gear`: Sunny's script equips the
        // varmint rifle on the host): handed out too, it is this player's to keep.
        // An add-on checkpoint's gear stays that checkpoint's until the way out: what the
        // host's story takes off inside (the collar) goes from here too.
        let mut worn_first = false;
        if let Some(lent) = self.coop_story_gear.get_mut(&item).filter(|l| **l) {
            *lent = false;
            worn_first = true;
            if let Some(c) = held_in {
                self.coop_checkpoint_gear.entry(c).or_default().push((item, 1));
            }
        }
        if !give {
            // The copy it wears is the hand-out: the quest may take it back.
            if worn_first && !lent {
                self.coop_note_loan(0, Loan { item, count: 1, quest: gift.quest });
            }
            return Ok(0);
        }
        // A card joins the collection as its script's AddCardToPlayer does on the host;
        // it is not left in the inventory.
        // What is taken here is recorded with the quest and stage that gave it, for the
        // guest's own save to give back unless it claimed that stage
        // (`crate::coop_story::HandOut`, `Game::coop_story_to_undo`).
        let record = |game: &mut Self, item: FormId, count: i32, kind: crate::coop_story::HandOutKind| {
            // Only a received hand-out counts. An inventory add can fail or resolve to nothing.
            if let (Some(q), Some(stage), false) = (gift.quest, gift.stage, lent) {
                game.player.claims.given.entry(q).or_default().insert(stage);
            }
            game.coop_story.record_hand_out(crate::coop_story::HandOut { item, count, kind, quest: gift.quest, stage: gift.stage });
        };
        if kind == Some(ItemKind::Note) {
            self.file_note(item);
            record(self, item, 1, crate::coop_story::HandOutKind::Note);
            tracing::info!("co-op: the host's hand-out: note {item} filed with this player's notes");
            return Ok(1);
        }
        if card {
            let n = count.max(1);
            for _ in 0..n {
                crate::caravan::add_card(self, item);
            }
            record(self, item, n, crate::coop_story::HandOutKind::Card);
            tracing::info!("co-op: the host's hand-out: Caravan card {item} x{n} to this player's cards ({} now)", self.player.caravan.cards.len());
            return Ok(n);
        }
        // Stacks come whole: Doc Mitchell's 6 bobby pins (a misc item, given only when this
        // player has none) were 1 [design: a found bug]. A weapon or an armour piece is one.
        let n = if matches!(kind, Some(ItemKind::Weapon | ItemKind::Armor)) { 1 } else { count.max(1) };
        let added = self.world.add_item(FormId::PLAYER_REF, item, n).map_err(|e| e.to_string())?;
        if let Some(key) = delivery {
            let g = self.coop_rewards.choice.grants.get_mut(&key).unwrap();
            let balance = g.balance.entry((g.remote, item)).or_default();
            *balance = balance.saturating_sub(n);
        }
        for (item, count) in added {
            // A checkpoint-only loan has its own record. Counting it again as an unearned gift
            // would charge twice after a save.
            if !lent {
                record(self, item, count, crate::coop_story::HandOutKind::Item);
                self.coop_note_loan(0, Loan { item, count, quest: gift.quest });
            }
            self.emit(crate::trace::EventKind::ItemAdded { to: FormId::PLAYER_REF, item, count, silent: false });
        }
        if let Some(c) = held_in {
            // All its gear came in this run: the words below cover it.
            self.coop_gear_checked |= self.coop_checkpoint_gear.is_empty();
            self.coop_checkpoint_gear.entry(c).or_default().push((item, n));
            self.coop_checkpoint_handed.extend(handed);
            if lent {
                self.coop_checkpoint_lent.insert(item);
                self.coop_loan_stacks.entry(item).or_default().push(n);
            }
        }
        // The host's script may have put it on too: the host's word says so.
        if matches!(kind, Some(ItemKind::Weapon | ItemKind::Armor)) {
            self.coop_hand_outs_new.insert(item, self.time);
        }
        Ok(n)
    }
}

/// Supplies a guest receives even when it carries a stack of its own.
pub(crate) fn stackable_supply(kind: fnv_sim::forms::ItemKind) -> bool {
    use fnv_sim::forms::ItemKind;
    matches!(kind, ItemKind::Ammo | ItemKind::Aid | ItemKind::CasinoChip | ItemKind::CaravanMoney)
}

/// Whether a guest takes one item of a hand-out (module notes): `kind` the item's,
/// `had_cards` `Some` for a Caravan card (whether this player had cards when its batch
/// began), `has` how many it carries, `filed` a note it has filed already. `every`: split
/// screen's player 2, which gets every item (`Game::take_coop_gift_as`); a note is filed
/// once all the same (a note is not carried, `Game::file_note`).
pub fn gift_given(kind: Option<fnv_sim::forms::ItemKind>, had_cards: Option<bool>, has: i32, filed: bool, every: bool) -> bool {
    use fnv_sim::forms::ItemKind;
    match (had_cards, kind) {
        (Some(had), _) => every || !had,
        (None, Some(k)) if stackable_supply(k) => true,
        // A note is filed with the player's notes, never carried (`Game::file_note`).
        (None, Some(ItemKind::Note)) => !filed,
        (None, _) => every || has == 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a run takes back goes to the guests before what it, or a later run, gives, and
    /// after what earlier runs gave.
    #[test]
    fn loans_and_hand_outs_go_out_in_the_order_of_their_runs() {
        let mut l = ledger();
        let give = |l: &mut RewardLedger, item| {
            l.hand_out(FormId(item), 1);
        };
        l.paying(Some(Q1));
        give(&mut l, 1);
        assert_eq!(l.handed_out(false), 1);
        assert_eq!(l.take_closed().map(|r| (r.after, r.shared.len())), Some((0, 1)));
        // This run takes 1 back and gives 2; what it gave and took itself is neither.
        l.take_back(FormId(1), 1);
        give(&mut l, 2);
        give(&mut l, 3);
        l.take_back(FormId(3), 1);
        assert_eq!(l.handed_out(false), 1);
        let run = l.take_closed().unwrap();
        let loan = Loan { item: FormId(1), count: 1, quest: Some(Q1) };
        assert_eq!((run.after, &run.taken), (1, &vec![loan]));
        l.tell_loan(run.after, loan, false, 0);
        l.tell_loan(2, loan, false, 0);
        let order: Vec<Option<u32>> = l.outgoing().into_iter().map(|o| if let Outgoing::Gift(g) = o { Some(g.item.0) } else { None }).collect();
        assert_eq!(order, vec![Some(1), None, Some(2), None]);
        assert!(l.outgoing().is_empty() && l.take_closed().is_none());
    }

    const Q1: FormId = FormId(0x0010_4C1D);
    const Q2: FormId = FormId(0x0010_4C1E);

    fn ledger() -> RewardLedger {
        RewardLedger { on: true, ..RewardLedger::default() }
    }

    #[test]
    fn loose_gains_are_not_paid_again_at_completion_or_expiry() {
        let mut l = ledger();
        l.paying(Some(Q1));
        l.gain(1, 10.0, 0);
        l.gain(1, 5.0, 0);
        l.paying(None);
        l.gain(1, 15.0, 0);
        l.gain(1, 15.0, 0);
        let loose = l.due(1).pop().unwrap();
        assert_eq!((loose.quest, loose.xp), (SCRIPT_XP, 45.0));
        l.completed(2, Q1);
        l.gain(3, 15.0, 0);
        let full = l.due(2 + AFTER).pop().unwrap();
        assert_eq!(full.xp, 15.0);
        l.send_loose_now = false;
        l.gain(100, 8.0, 0);
        assert!(l.due(100 + BEFORE).is_empty());
        let expired = l.due(101 + BEFORE).pop().unwrap();
        assert_eq!((expired.quest, expired.xp), (SCRIPT_XP, 8.0));
    }

    #[test]
    fn terminal_xp_can_join_an_open_award_after_its_early_send() {
        let mut l = ledger();
        l.completed(1, Q1);
        l.gain(1, 15.0, 0);
        let early = l.early(1).pop().unwrap();
        l.gain(2, 30.0, 0);
        l.gain(3, 5.0, 0);
        let full = l.due(1 + AFTER).pop().unwrap();
        assert_eq!((early.xp, full.xp, full.award), (15.0, 50.0, early.award));
    }

    #[test]
    fn a_result_scripts_hand_outs_are_one_batch_unless_bought() {
        let mut l = ledger();
        l.hand_out(FormId(0x100), 1);
        assert!(l.gifts.is_empty() && l.handed_out(false) == 0, "outside a result script: nothing");
        // As `Game::run_result`: the batch closes while its quest's script still runs.
        l.paying(Some(Q1));
        l.hand_out(FormId(0x100), 1);
        l.hand_out(FormId(0x101), 20);
        assert_eq!(l.handed_out(false), 2);
        l.paying(None);
        let g = |item, count| Gift { batch: 1, item: FormId(item), count, quest: Some(Q1), stage: None };
        assert_eq!(l.gifts, vec![g(0x100, 1), g(0x101, 20)]);
        l.paying(Some(Q1));
        l.hand_out(FormId(0x102), 1);
        l.paying(None);
        assert_eq!(l.handed_out(true), 0, "a purchase stays the buyer's");
        assert_eq!(l.gifts.len(), 2);
    }

    /// A quest's script hands out for its quest at its stage; an object's script for the
    /// quest it names or moves; one that names and moves none, or takes from the player,
    /// hands out nothing.
    #[test]
    fn quest_and_object_scripts_hand_out_for_their_quest_only() {
        let mut l = ledger();
        // A quest's GameMode block.
        assert!(l.open_script(Some((Q1, Some(10)))));
        assert!(!l.open_script(None), "a run inside a run is the outer one's");
        l.hand_out(FormId(0x100), 1);
        assert_eq!(l.close_script(), 1);
        // An object's script that names no quest but sets Q2's stage 20.
        assert!(l.open_script(None));
        l.hand_out(FormId(0x101), 2);
        l.quest_moved(Q2, Some(20));
        assert_eq!(l.close_script(), 1);
        // A pickup: no quest.
        assert!(l.open_script(None));
        l.hand_out(FormId(0x102), 1);
        assert_eq!(l.close_script(), 0);
        // An exchange: the player gave something.
        assert!(l.open_script(Some((Q1, None))));
        l.took_from_player();
        l.hand_out(FormId(0x103), 1);
        assert_eq!(l.close_script(), 0);
        assert_eq!(
            l.gifts,
            vec![
                Gift { batch: 1, item: FormId(0x100), count: 1, quest: Some(Q1), stage: Some(10) },
                Gift { batch: 2, item: FormId(0x101), count: 2, quest: Some(Q2), stage: Some(20) },
            ]
        );
        // Off (a guest, a solo game): nothing opens.
        let mut off = RewardLedger::default();
        assert!(!off.open_script(Some((Q1, None))));
    }

    /// A stage's hand-out names the stage; a line of another quest said inside that
    /// stage's script names its own quest and no stage, and one batch holds both.
    #[test]
    fn a_hand_out_names_the_stage_of_its_own_quest_only() {
        let mut l = ledger();
        l.stage = Some((Q1, 40));
        l.paying(Some(Q1));
        l.hand_out(FormId(0x100), 1);
        let outer = l.paying(Some(Q2));
        l.hand_out(FormId(0x101), 30);
        l.paying(outer);
        assert_eq!(l.handed_out(false), 2);
        l.paying(None);
        l.stage = None;
        assert_eq!(
            l.gifts,
            vec![
                Gift { batch: 1, item: FormId(0x100), count: 1, quest: Some(Q1), stage: Some(40) },
                Gift { batch: 1, item: FormId(0x101), count: 30, quest: Some(Q2), stage: None },
            ]
        );
    }

    #[test]
    fn pay_from_a_quests_line_waits_for_its_completion() {
        let mut l = ledger();
        // A line of Q1 pays 50 caps in its result scripts ...
        let before = l.paying(Some(Q1));
        l.gain(100, 0.0, 30);
        l.gain(101, 0.0, 20);
        l.paying(before);
        // ... a line of Q2 pays the host alone, and Q1 completes 5 s later with its XP.
        l.paying(Some(Q2));
        l.gain(200, 0.0, 5);
        l.paying(None);
        l.gain(400, 50.0, 0);
        l.completed(400, Q1);
        assert_eq!(l.due(400 + AFTER), vec![QuestReward { quest: Q1, award: 1, xp: 50.0, caps: 50 }]);
        // Held caps are given once.
        l.completed(500, Q1);
        assert_eq!(l.due(500 + AFTER), vec![]);
    }

    #[test]
    fn a_completion_takes_pay_held_for_another_quest_in_its_frame() {
        let mut l = ledger();
        // A line of Q2 pays and completes Q1.
        l.paying(Some(Q2));
        l.gain(100, 0.0, 25);
        l.gain(100, 75.0, 0);
        l.paying(None);
        l.completed(100, Q1);
        assert_eq!(l.due(100 + AFTER), vec![QuestReward { quest: Q1, award: 1, xp: 75.0, caps: 25 }]);
        l.completed(300, Q2);
        assert_eq!(l.due(300 + AFTER), vec![]);
    }

    #[test]
    fn a_gain_outside_the_quests_scripts_is_not_held() {
        let mut l = ledger();
        l.paying(Some(Q1));
        l.paying(None);
        l.gain(101, 0.0, 40);
        l.completed(400, Q1);
        assert_eq!(l.due(400 + AFTER), vec![]);
    }

    #[test]
    fn off_keeps_nothing() {
        let mut l = RewardLedger::default();
        l.gain(10, 100.0, 50);
        l.completed(10, Q1);
        assert!(l.due(1000).is_empty());
    }

    #[test]
    fn a_completion_takes_the_gains_just_before_and_after() {
        let mut l = ledger();
        // Too long before: not this quest's; script XP of its own.
        l.gain(100, 25.0, 0);
        // A dialogue result script pays, then sets the completing stage.
        l.gain(200, 100.0, 0);
        l.gain(200, 0.0, 150);
        l.completed(201, Q1);
        assert_eq!(l.due(201 + AFTER - 1), [QuestReward { quest: SCRIPT_XP, award: 2, xp: 25.0, caps: 0 }], "only the older script XP while the window is open");
        // The quest script pays on its next run.
        l.gain(205, 50.0, 25);
        assert_eq!(l.due(201 + AFTER), [QuestReward { quest: Q1, award: 1, xp: 150.0, caps: 175 }]);
        assert!(l.due(10_000).is_empty(), "each reward once");
        // Gains after the window are not that quest's: script XP of their own.
        l.gain(400, 10.0, 0);
        l.completed(400 + BEFORE + 1, Q2);
        assert_eq!(l.due(10_000), [QuestReward { quest: SCRIPT_XP, award: 4, xp: 10.0, caps: 0 }], "a quest that gave nothing has no reward");
    }

    #[test]
    fn script_xp_no_completion_claims_goes_on_its_own() {
        let mut l = ledger();
        // Hold behaviour (switch off): waits WAIT / BEFORE frames before going as SCRIPT_XP.
        l.send_loose_now = false;
        // Deputy Beagle's rescue line (a line of a quest that does not complete then)
        // gives 25 XP and 10 caps.
        l.paying(Some(Q1));
        l.gain(100, 25.0, 10);
        l.paying(None);
        assert!(l.due(100 + WAIT).is_empty(), "it waits for its quest");
        assert_eq!(l.due(101 + WAIT), [QuestReward { quest: SCRIPT_XP, award: 1, xp: 25.0, caps: 0 }]);
        assert!(l.due(5_000).is_empty(), "once");
        // The caps still wait for the quest's completion; the XP went already.
        l.completed(6_000, Q1);
        assert_eq!(l.due(6_000 + AFTER), [QuestReward { quest: Q1, award: 2, xp: 0.0, caps: 10 }]);
        // XP outside any result script (a quest script's RewardXP): once no completion
        // can claim it.
        l.gain(7_000, 40.0, 0);
        assert!(l.due(7_000 + BEFORE).is_empty());
        assert_eq!(l.due(7_001 + BEFORE), [QuestReward { quest: SCRIPT_XP, award: 3, xp: 40.0, caps: 0 }]);
    }

    /// Issue #8656: a loose XP gain is paid at once via `SCRIPT_XP` (caps stay held), and
    /// a later completion claiming it excludes the already-sent XP while paying any unsent
    /// XP and all caps (both on `early` and `due`).
    #[test]
    fn loose_script_xp_is_paid_at_once_and_later_completion_pays_remainder_and_caps() {
        let mut l = ledger();
        l.gain(100, 40.0, 75);
        assert_eq!(
            l.due(100),
            vec![QuestReward { quest: SCRIPT_XP, award: 1, xp: 40.0, caps: 0 }],
            "loose XP goes immediately; caps wait for a completion"
        );
        assert!(l.due(105).is_empty(), "not emitted again while still inside BEFORE");

        // A completion within BEFORE adds its own XP and caps: early() and due() exclude
        // the 40 XP already paid and keep all caps.
        l.gain(110, 60.0, 25);
        l.completed(110, Q1);
        assert_eq!(
            l.early(110),
            vec![QuestReward { quest: Q1, award: 2, xp: 60.0, caps: 100 }],
            "early lane carries only unsent XP and full caps"
        );
        assert!(l.due(110).is_empty(), "nothing loose left while completion window is open");

        // Extra gains during AFTER belong to Q1's completion.
        l.gain(115, 15.0, 10);
        assert_eq!(
            l.due(110 + AFTER),
            vec![QuestReward { quest: Q1, award: 2, xp: 75.0, caps: 110 }],
            "completion pays only unsent XP and all caps"
        );
        assert!(l.due(10_000).is_empty(), "each reward once");
    }

    /// Issue #8656: XP from a paying quest's result script is paid at once via `SCRIPT_XP`,
    /// is never sent again when `WAIT` expires, and the quest's later completion excludes it
    /// (keeping caps in full, or omitting an empty completion reward).
    #[test]
    fn held_result_script_xp_is_paid_at_once_and_completion_excludes_it() {
        let mut l = ledger();
        l.paying(Some(Q1));
        l.gain(100, 25.0, 50);
        l.paying(None);
        assert_eq!(
            l.due(100),
            vec![QuestReward { quest: SCRIPT_XP, award: 1, xp: 25.0, caps: 0 }],
            "held result-script XP goes at once; caps stay held"
        );
        assert!(l.due(101 + WAIT).is_empty(), "already-sent held XP is not sent again after WAIT");

        l.completed(2_000, Q1);
        assert_eq!(
            l.early(2_000),
            vec![QuestReward { quest: Q1, award: 2, xp: 0.0, caps: 50 }],
            "early lane still delivers the held caps"
        );
        assert_eq!(
            l.due(2_000 + AFTER),
            vec![QuestReward { quest: Q1, award: 2, xp: 0.0, caps: 50 }],
            "completion excludes already-sent XP and pays caps in full"
        );

        // Held XP with no caps: once paid early, an empty completion produces no reward.
        l.paying(Some(Q2));
        l.gain(3_000, 35.0, 0);
        l.paying(None);
        assert_eq!(l.due(3_000), vec![QuestReward { quest: SCRIPT_XP, award: 3, xp: 35.0, caps: 0 }]);
        l.completed(3_100, Q2);
        assert!(l.early(3_100).is_empty());
        assert!(l.due(3_100 + AFTER).is_empty());
        assert!(l.due(5_000).is_empty());
    }

    /// Issue #8656: loose gains already paid at once are not sent a second time when they
    /// expire unclaimed past `BEFORE`.
    #[test]
    fn expired_unclaimed_loose_gains_are_not_sent_twice() {
        let mut l = ledger();
        l.gain(100, 30.0, 20);
        assert_eq!(l.due(100), vec![QuestReward { quest: SCRIPT_XP, award: 1, xp: 30.0, caps: 0 }]);
        assert!(l.due(100 + BEFORE).is_empty());
        assert!(l.due(101 + BEFORE).is_empty(), "expired loose gain is not sent a second time");
        assert!(l.due(1_000).is_empty());
    }

    /// Issue #8656: across loose, held (same-quest and cross-quest within `BEFORE`),
    /// same-frame completion, and `AFTER`-window gains, total XP and claimed caps sent
    /// equal what the host received with zero double pay.
    #[test]
    fn no_double_pay_across_loose_held_and_completion_paths() {
        let mut l = ledger();
        let mut sent_xp = 0.0;
        let mut sent_caps = 0;
        let drain = |l: &mut RewardLedger, frame: u64, xp: &mut f64, caps: &mut i32| {
            for r in l.due(frame) {
                *xp += r.xp;
                *caps += r.caps;
            }
        };

        // Loose gain that will expire unclaimed (caps stay the host's).
        l.gain(10, 10.0, 5);
        drain(&mut l, 10, &mut sent_xp, &mut sent_caps);
        assert_eq!((sent_xp, sent_caps), (10.0, 0));

        // Held gain for Q1.
        l.paying(Some(Q1));
        l.gain(100, 20.0, 15);
        l.paying(None);
        drain(&mut l, 100, &mut sent_xp, &mut sent_caps);
        assert_eq!((sent_xp, sent_caps), (30.0, 0));

        // Held gain for Q2 within BEFORE of Q1's completion.
        l.paying(Some(Q2));
        l.gain(110, 30.0, 25);
        l.paying(None);
        drain(&mut l, 110, &mut sent_xp, &mut sent_caps);
        assert_eq!((sent_xp, sent_caps), (60.0, 0));

        // Loose gain within BEFORE of Q1's completion.
        l.gain(115, 40.0, 35);
        drain(&mut l, 115, &mut sent_xp, &mut sent_caps);
        assert_eq!((sent_xp, sent_caps), (100.0, 0));

        // Same-frame gain + Q1 completion, followed by an AFTER-window gain.
        l.paying(Some(Q1));
        l.gain(120, 50.0, 0);
        l.paying(None);
        l.completed(120, Q1);
        drain(&mut l, 120, &mut sent_xp, &mut sent_caps);
        l.gain(125, 60.0, 45);
        drain(&mut l, 125, &mut sent_xp, &mut sent_caps);
        drain(&mut l, 120 + AFTER, &mut sent_xp, &mut sent_caps);

        // Q2 completing later must not re-pay what Q1 already claimed.
        l.completed(300, Q2);
        drain(&mut l, 300 + AFTER, &mut sent_xp, &mut sent_caps);
        drain(&mut l, 5_000, &mut sent_xp, &mut sent_caps);

        assert_eq!(sent_xp, 10.0 + 20.0 + 30.0 + 40.0 + 50.0 + 60.0);
        assert_eq!(sent_caps, 15 + 25 + 35 + 45);
    }

    /// More result-script gains than the ledger keeps while XP waits for its quest: no XP is
    /// lost, claimed or not, and caps no quest claims still do not pile up.
    #[test]
    fn a_full_ledger_loses_no_waiting_xp() {
        let n = HELD_MAX as u64 + 44;
        let mut l = ledger();
        l.send_loose_now = false;
        let fill = |l: &mut RewardLedger, from: u64| {
            l.paying(Some(Q1));
            for f in from..from + n {
                l.gain(f, 1.0, 1);
                assert!(l.due(f).is_empty());
            }
            l.paying(None);
        };
        fill(&mut l, 100);
        l.completed(100 + n, Q1);
        assert_eq!(l.due(100 + n + AFTER), [QuestReward { quest: Q1, award: 1, xp: n as f64, caps: n as i32 }]);

        fill(&mut l, 2_000);
        let sent: f64 = l.due(2_000 + n + WAIT).iter().map(|r| r.xp).sum();
        assert_eq!(sent, n as f64);
        l.send_loose_now = true;
        l.paying(Some(Q2));
        for f in 5_000..5_000 + n {
            l.gain(f, 0.0, 1);
        }
        assert!(l.held.len() <= n as usize, "{}", l.held.len());
    }

    /// Issue #8656: with `send_loose_now` off (e.g. a guest sitting out a questline),
    /// held and loose XP keep the old hold behaviour and go under the completing quest;
    /// toggling the switch mid-session never double-pays.
    #[test]
    fn switch_off_keeps_old_hold_behaviour_for_loose_and_held_gains() {
        let mut l = ledger();
        l.send_loose_now = false;

        l.paying(Some(Q1));
        l.gain(100, 25.0, 50);
        l.paying(None);
        assert!(l.due(100).is_empty(), "held XP waits while switch is off");
        assert!(l.due(400).is_empty(), "still held before WAIT");

        l.gain(490, 15.0, 10);
        assert!(l.due(490).is_empty(), "loose XP waits BEFORE frames while switch is off");

        l.completed(500, Q1);
        assert_eq!(l.early(500), vec![QuestReward { quest: Q1, award: 1, xp: 40.0, caps: 60 }]);
        assert_eq!(
            l.due(500 + AFTER),
            vec![QuestReward { quest: Q1, award: 1, xp: 40.0, caps: 60 }],
            "completion claims full held and recent XP under Q1"
        );

        // Switching off after an immediate send does not re-send on expiry.
        l.send_loose_now = true;
        l.gain(700, 12.0, 0);
        assert_eq!(l.due(700), vec![QuestReward { quest: SCRIPT_XP, award: 2, xp: 12.0, caps: 0 }]);
        l.send_loose_now = false;
        assert!(l.due(701 + BEFORE).is_empty(), "already-sent XP is not sent again on expiry");
    }

    #[test]
    fn two_quests_in_one_window_each_take_their_own() {
        let mut l = ledger();
        l.gain(10, 100.0, 0);
        l.completed(10, Q1);
        l.gain(11, 0.0, 30);
        l.completed(12, Q2);
        l.gain(13, 200.0, 0);
        assert_eq!(l.due(12 + AFTER), [QuestReward { quest: Q1, award: 1, xp: 100.0, caps: 30 }, QuestReward { quest: Q2, award: 2, xp: 200.0, caps: 0 }]);
    }

    #[test]
    fn a_later_terminal_completion_cannot_consume_an_unrelated_stages_pay() {
        let mut choice = ChoicePay::default();
        choice.paid.push((1, Q1, 5));
        let now = BEFORE + 2;
        choice.ended.push((now, Q2, false));
        assert!(!choice.pays(now, Q2));
        assert_eq!(choice.caps_left(now, Q2, 3), 3);
        assert_eq!(choice.caps_left(now, Q1, 5), 0);
        assert!(choice.paid.is_empty());
        choice.paid.push((1, Q1, 5));
        choice.ended.push((now, Q1, false));
        assert!(!choice.pays(now, SCRIPT_XP));
        assert_eq!(choice.caps_left(now, Q1, 5), 0);
    }

    #[test]
    fn losses_are_not_rewards() {
        let mut l = ledger();
        l.gain(10, -50.0, 0);
        l.gain(10, 0.0, -20);
        l.completed(10, Q1);
        assert!(l.due(10 + AFTER).is_empty());
    }

    /// An online guest keeps what it holds; split screen's player 2 gets every item.
    #[test]
    fn split_screen_player_two_gets_every_item() {
        use fnv_sim::forms::ItemKind;
        let weapon = Some(ItemKind::Weapon);
        assert!(gift_given(weapon, None, 0, false, false), "a guest with none gets one");
        assert!(!gift_given(weapon, None, 1, false, false), "a guest keeps its own");
        assert!(gift_given(weapon, None, 1, false, true), "player 2 gets a second");
        assert!(gift_given(Some(ItemKind::Misc), None, 3, false, true));
        assert!(!gift_given(Some(ItemKind::CaravanCard), Some(true), 0, false, false), "one deck for a guest");
        assert!(gift_given(Some(ItemKind::CaravanCard), Some(true), 0, false, true), "player 2's deck too");
        assert!(gift_given(Some(ItemKind::CaravanCard), Some(false), 0, false, false));
        for every in [false, true] {
            assert!(gift_given(Some(ItemKind::Ammo), None, 50, false, every));
            assert!(gift_given(Some(ItemKind::Aid), None, 5, false, every));
            assert!(!gift_given(Some(ItemKind::Note), None, 0, true, every), "a note is filed once");
            assert!(gift_given(Some(ItemKind::Note), None, 0, false, every));
        }
    }

    fn empty_game() -> (crate::data::GameData, fnv_sim::FormStore, fnv_sim::RefTable) {
        let plugins: &[fnv_esm::Plugin] = &[];
        let lo = fnv_esm::LoadOrder::new(plugins).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
        let schema = fnv_esm::Schema::load_dir(root.join("fnv")).unwrap();
        let path = root.join("script/functions.json");
        let catalog: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let forms = fnv_sim::FormStore::build(&lo, &schema);
        let refs = fnv_sim::RefTable::build(&lo, &schema);
        let data = crate::data::GameData::build(&lo, &schema, fnv_script::FunctionTable::load(&path).unwrap(), &catalog, &refs);
        (data, forms, refs)
    }

    fn guest_game<'a>(data: &'a crate::data::GameData, forms: &'a fnv_sim::FormStore, refs: &'a fnv_sim::RefTable) -> Game<'a> {
        let mut g = Game::new(data, fnv_sim::World::new(forms, refs, fnv_sim::SimConfig::default()), crate::game::GameConfig::default());
        g.new_game();
        g.coop_guest = true;
        g
    }

    /// A duplicate reward for the same quest completion (e.g. live delivery + catch-up
    /// replay) changes the guest's XP once; a different quest with the same XP still lands.
    #[test]
    fn duplicate_quest_reward_is_taken_once() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        let done = crate::coop::HostQuestState { stage: 100, ended: true, ..Default::default() };
        g.coop_host_story.quests.insert(Q1, done.clone());
        g.coop_host_story.quests.insert(Q2, done);

        assert_eq!(g.take_coop_quest_reward(Q1, 250.0, 0).unwrap(), Some(250.0));
        assert_eq!(g.player.xp, xp0 + 250.0);
        assert_eq!(g.take_coop_quest_reward(Q1, 250.0, 0).unwrap(), None, "duplicate delivery is ignored");
        assert_eq!(g.player.xp, xp0 + 250.0, "guest XP unchanged on duplicate");

        assert_eq!(g.take_coop_quest_reward(Q2, 250.0, 0).unwrap(), Some(250.0), "another quest is independent");
        assert_eq!(g.player.xp, xp0 + 500.0);
    }

    /// A genuinely repeatable quest completed again later (reset back to stage 0 then
    /// completed at stage 100 again, or advancing to a later stage, or in a new session)
    /// is still taken once per completion.
    #[test]
    fn repeatable_quest_second_completion_is_taken_after_stage_change() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        let done = crate::coop::HostQuestState { stage: 100, ended: true, ..Default::default() };
        let reset = crate::coop::HostQuestState { stage: 0, running: true, ended: false, ..Default::default() };

        // First completion at stage 100.
        g.coop_host_story.quests.insert(Q1, done.clone());
        assert_eq!(g.take_coop_quest_reward(Q1, 150.0, 0).unwrap(), Some(150.0));
        assert_eq!(g.take_coop_quest_reward(Q1, 150.0, 0).unwrap(), None);
        assert_eq!(g.player.xp, xp0 + 150.0);

        // Host resets the repeatable quest, then completes it at stage 100 a second time.
        g.coop_host_story.quests.insert(Q1, reset.clone());
        g.coop_note_host_quest_change(Q1, Some(&done), &reset);
        g.coop_host_story.quests.insert(Q1, done.clone());
        g.coop_note_host_quest_change(Q1, Some(&reset), &done);
        assert_eq!(g.take_coop_quest_reward(Q1, 150.0, 0).unwrap(), Some(150.0), "second completion is taken");
        assert_eq!(g.take_coop_quest_reward(Q1, 150.0, 0).unwrap(), None, "duplicate of second completion is ignored");
        assert_eq!(g.player.xp, xp0 + 300.0);

        // Moving to a different host stage also allows the new stage's reward.
        let stage200 = crate::coop::HostQuestState { stage: 200, ended: true, ..Default::default() };
        g.coop_host_story.quests.insert(Q1, stage200);
        assert_eq!(g.take_coop_quest_reward(Q1, 150.0, 0).unwrap(), Some(150.0));
        assert_eq!(g.take_coop_quest_reward(Q1, 150.0, 0).unwrap(), None);
        assert_eq!(g.player.xp, xp0 + 450.0);

        // Leaving the lobby forgets the session's taken rewards.
        g.coop_forget_host_quests();
        assert!(g.coop_rewards_taken.is_empty());
        assert_eq!(g.take_coop_quest_reward(Q1, 150.0, 0).unwrap(), Some(150.0));
        assert_eq!(g.player.xp, xp0 + 600.0);
    }

    /// Loose script XP (`SCRIPT_XP`, e.g. speech checks) is not suppressed when the same
    /// amount arrives again; a quest reward arriving before the first ended story entry is
    /// still deduped once that story entry arrives; caps participate in the key.
    #[test]
    fn script_xp_and_pre_story_reward_and_caps_key() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;

        // Two separate 25-XP script awards (no quest) both land.
        assert_eq!(g.take_coop_quest_reward(SCRIPT_XP, 25.0, 0).unwrap(), Some(25.0));
        assert_eq!(g.take_coop_quest_reward(SCRIPT_XP, 25.0, 0).unwrap(), Some(25.0));
        assert_eq!(g.player.xp, xp0 + 50.0);

        // Reward arrives before Q1 is in coop_host_story, then story arrives already ended.
        assert_eq!(g.take_coop_quest_reward(Q1, 100.0, 0).unwrap(), Some(100.0));
        let done = crate::coop::HostQuestState { stage: 100, ended: true, ..Default::default() };
        g.coop_host_story.quests.insert(Q1, done.clone());
        g.coop_note_host_quest_change(Q1, None, &done);
        assert_eq!(g.take_coop_quest_reward(Q1, 100.0, 0).unwrap(), None, "bound to stage 100, duplicate still ignored");
        assert_eq!(g.player.xp, xp0 + 150.0);

        // TakenRewards keys include caps alongside quest, stage, and xp.
        let mut taken = TakenRewards::default();
        assert!(!taken.has(Q2, Some(50), 100, 50));
        taken.record(Q2, Some(50), 100, 50);
        assert!(taken.has(Q2, Some(50), 100, 50));
        assert!(!taken.has(Q2, Some(50), 100, 75), "different caps is distinct");
        assert!(!taken.has(Q2, Some(60), 100, 50), "different stage is distinct");
        // A stage-0 repeatable quest resetting (ended true -> false at same stage 0) clears it.
        let ended0 = crate::coop::HostQuestState { stage: 0, ended: true, ..Default::default() };
        let reset0 = crate::coop::HostQuestState { stage: 0, running: true, ended: false, ..Default::default() };
        taken.record(Q2, Some(0), 100, 50);
        assert!(taken.has(Q2, Some(0), 100, 50));
        taken.note_host_quest_change(Q2, Some(&ended0), &reset0);
        assert!(!taken.has(Q2, Some(0), 100, 50));
    }

    /// `RewardLedger::early` yields each completion's already-known XP/caps once
    /// under its award, while `RewardLedger::due` still emits the full amount after `AFTER`.
    #[test]
    fn ledger_early_yields_known_part_once_while_due_keeps_full_amount() {
        let mut l = ledger();
        // Pre-completion gains (held + recent) are known immediately when the quest completes.
        l.paying(Some(Q1));
        l.gain(100, 0.0, 50);
        l.paying(None);
        l.gain(200, 100.0, 0);
        l.completed(201, Q1);

        assert_eq!(
            l.early(201),
            vec![QuestReward { quest: Q1, award: 1, xp: 100.0, caps: 50 }],
            "early yields known part immediately"
        );
        assert!(l.early(201).is_empty(), "each completion's early part is yielded once");
        assert!(l.early(205).is_empty(), "still once after later frames");

        // A quest script adds more XP/caps during the AFTER window: due() carries the FULL sum.
        l.gain(205, 50.0, 25);
        assert!(l.early(205).is_empty(), "early is not emitted a second time");
        assert_eq!(l.due(201 + AFTER), vec![QuestReward { quest: Q1, award: 1, xp: 150.0, caps: 75 }]);

        // A completion with 0 gains at completion waits; if a script pays on frame + 2, early
        // yields it then (still well before AFTER).
        l.completed(400, Q2);
        assert!(l.early(400).is_empty(), "nothing known yet");
        l.gain(402, 75.0, 0);
        assert_eq!(l.early(402), vec![QuestReward { quest: Q2, award: 2, xp: 75.0, caps: 0 }]);
        assert!(l.early(403).is_empty(), "once");
        assert_eq!(l.due(400 + AFTER), vec![QuestReward { quest: Q2, award: 2, xp: 75.0, caps: 0 }]);
    }

    /// #8656: a guest with quest sync off (design §3 takes every reward then) pays the early
    /// part at once, the reliable full reward pays only the rest, and a re-fire pays nothing.
    #[test]
    fn sharing_off_guest_pays_early_then_reliable_once() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        g.player.quest_sync.on = Some(false);
        let xp0 = g.player.xp;
        assert_eq!(g.take_coop_early_reward(1, 100.0, 0).unwrap(), Some(100.0));
        assert_eq!(g.take_coop_early_reward(1, 100.0, 0).unwrap(), None, "a second copy pays nothing");
        assert_eq!(g.take_coop_award(Q1, 1, 150.0, 0).unwrap(), Some((50.0, 0)), "the reliable reward pays the rest");
        assert_eq!(g.take_coop_award(Q1, 1, 150.0, 0).unwrap(), None, "a re-fire pays nothing");
        assert_eq!(g.player.xp, xp0 + 150.0);
    }

    fn host_quest(stage: i32, ended: bool) -> crate::coop::HostQuestState {
        crate::coop::HostQuestState { stage, running: !ended, ended, ..Default::default() }
    }

    /// The host's story entry for `quest` moves on this guest, as a story page moves it.
    fn story(g: &mut Game, quest: FormId, stage: i32, ended: bool) {
        let new = host_quest(stage, ended);
        let old = g.coop_host_story.quests.insert(quest, new.clone());
        g.coop_note_host_quest_change(quest, old.as_ref(), &new);
    }

    /// The early part pays once whatever its copies, the full amount pays the rest once,
    /// and with every early copy lost it pays the whole.
    #[test]
    fn an_award_pays_its_early_part_then_the_rest_once() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        assert_eq!(g.take_coop_early_reward(7, 100.0, 0).unwrap(), Some(100.0));
        assert_eq!(g.take_coop_early_reward(7, 100.0, 0).unwrap(), None, "a second copy");
        assert_eq!(g.take_coop_award(Q1, 7, 150.0, 0).unwrap(), Some((50.0, 0)));
        assert_eq!(g.take_coop_award(Q1, 7, 150.0, 0).unwrap(), None, "a catch-up replay");
        assert_eq!(g.player.xp, xp0 + 150.0);
        // All of it early.
        assert_eq!(g.take_coop_early_reward(8, 200.0, 0).unwrap(), Some(200.0));
        assert_eq!(g.take_coop_award(Q2, 8, 200.0, 0).unwrap(), None);
        // None of it early.
        assert_eq!(g.take_coop_award(Q2, 9, 125.0, 0).unwrap(), Some((125.0, 0)));
        assert_eq!(g.player.xp, xp0 + 475.0);
        // The same character back in the lobby was paid them already.
        g.coop_forget_host_quests();
        assert_eq!(g.take_coop_award(Q2, 9, 125.0, 0).unwrap(), None);
    }

    /// Story pages that arrive between the two parts of an award (an earlier stage, a first
    /// entry still running, a reset) do not make its early part count again.
    #[test]
    fn late_story_stages_between_early_and_full_reward_pay_the_award_once() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        story(&mut g, Q1, 10, false);
        assert_eq!(g.take_coop_early_reward(1, 100.0, 0).unwrap(), Some(100.0));
        story(&mut g, Q1, 20, false);
        story(&mut g, Q1, 30, true);
        assert_eq!(g.take_coop_award(Q1, 1, 150.0, 0).unwrap(), Some((50.0, 0)));
        assert_eq!(g.player.xp, xp0 + 150.0);

        assert_eq!(g.take_coop_early_reward(2, 40.0, 0).unwrap(), Some(40.0));
        story(&mut g, Q2, 5, false);
        story(&mut g, Q2, 0, false);
        assert_eq!(g.take_coop_award(Q2, 2, 60.0, 0).unwrap(), Some((20.0, 0)));
        assert_eq!(g.player.xp, xp0 + 210.0);
    }

    /// An early copy that arrives after the full amount pays nothing, with no story entry
    /// yet or whatever came since.
    #[test]
    fn an_early_copy_after_the_full_reward_pays_nothing() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        assert_eq!(g.take_coop_award(Q1, 1, 150.0, 0).unwrap(), Some((150.0, 0)));
        assert_eq!(g.take_coop_early_reward(1, 100.0, 0).unwrap(), None);
        story(&mut g, Q1, 30, true);
        story(&mut g, Q1, 0, false);
        assert_eq!(g.take_coop_early_reward(1, 100.0, 0).unwrap(), None);
        assert_eq!(g.player.xp, xp0 + 150.0);
    }

    /// Two completions of a repeatable quest inside one reward window each pay their own
    /// amount, whichever early parts arrive; equal amounts are two awards.
    #[test]
    fn a_quest_completed_twice_within_one_window_pays_both_awards() {
        let mut l = ledger();
        l.gain(100, 100.0, 0);
        l.completed(100, Q1);
        let first = l.early(100);
        l.completed(130, Q1);
        l.gain(130, 100.0, 0);
        let second = l.early(130);
        let due = l.due(130 + AFTER);
        assert_eq!((first.len(), second.len(), due.len()), (1, 1, 2));
        assert_eq!((first[0].award, second[0].award), (due[0].award, due[1].award));
        assert_ne!(due[0].award, due[1].award);

        for (first_heard, second_heard) in [(false, false), (true, false), (false, true), (true, true)] {
            let (data, forms, refs) = empty_game();
            let mut g = guest_game(&data, &forms, &refs);
            let xp0 = g.player.xp;
            for r in first.iter().filter(|_| first_heard) {
                g.take_coop_early_reward(r.award, r.xp, r.caps).unwrap();
            }
            // The reset and the second completion's stage come before either full amount.
            story(&mut g, Q1, 100, true);
            story(&mut g, Q1, 0, false);
            story(&mut g, Q1, 100, true);
            for r in second.iter().filter(|_| second_heard) {
                g.take_coop_early_reward(r.award, r.xp, r.caps).unwrap();
            }
            for r in &due {
                g.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap();
            }
            assert_eq!(g.player.xp, xp0 + 200.0, "early parts heard: {first_heard}, {second_heard}");
        }
    }

    /// Script XP heard live and again in a catch-up pays once; two script awards of the same
    /// amount are two.
    #[test]
    fn replayed_script_xp_pays_once_and_equal_script_awards_both_pay() {
        let mut l = ledger();
        l.gain(100, 25.0, 0);
        let mut due = l.due(100);
        l.gain(101, 25.0, 0);
        due.extend(l.due(101));
        assert_eq!(due.len(), 2);
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        for r in due.iter().chain(&due) {
            g.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap();
        }
        assert_eq!(g.player.xp, xp0 + 50.0);
    }

    #[test]
    fn a_split_award_keeps_the_unrounded_remainder_in_both_directions() {
        let (data, forms, refs) = empty_game();
        for (factor, early, full) in [(0.3332, 1.0, 3.0), (0.9996, 1.0, 2.0), (f64::from(0.9_f32), 10500.0, 21000.0)] {
            let mut split = guest_game(&data, &forms, &refs);
            let mut whole = guest_game(&data, &forms, &refs);
            split.tweaks.xp_multiplier = factor;
            whole.tweaks.xp_multiplier = factor;
            split.take_coop_early_reward(7, early, 0).unwrap();
            for g in [&mut split, &mut whole] {
                g.take_coop_award(Q1, 7, full, 0).unwrap();
                assert_eq!(g.take_coop_early_reward(7, early, 0).unwrap(), None);
            }
            assert_eq!(split.player.xp, whole.player.xp, "factor {factor}");
        }
    }

    /// Paid in two parts or whole, this player's XP factor gives the same total.
    #[test]
    fn an_early_part_does_not_change_the_xp_credited() {
        let (data, forms, refs) = empty_game();
        for (early, full) in [(1.0, 2.0), (101.0, 202.0), (3.0, 3.0), (1.0, 4.0)] {
            let mut whole = guest_game(&data, &forms, &refs);
            let mut parts = guest_game(&data, &forms, &refs);
            whole.tweaks.xp_multiplier = 0.5;
            parts.tweaks.xp_multiplier = 0.5;
            whole.take_coop_award(Q1, 1, full, 0).unwrap();
            parts.take_coop_early_reward(1, early, 0).unwrap();
            parts.take_coop_award(Q1, 1, full, 0).unwrap();
            assert_eq!(parts.player.xp, whole.player.xp, "{early} of {full}");
        }
    }

    /// Script XP that expired unclaimed, heard live and again in a catch-up, pays once; two
    /// awards of the same amount are two.
    #[test]
    fn replayed_expired_script_xp_pays_once_and_equal_awards_both_pay() {
        let mut l = ledger();
        l.gain(100, 25.0, 0);
        let mut due = l.due(101 + BEFORE);
        l.gain(200, 25.0, 0);
        due.extend(l.due(201 + BEFORE));
        assert_eq!(due.len(), 2);
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        for r in due.iter().chain(&due) {
            g.take_coop_award(r.quest, r.award, r.xp, r.caps).unwrap();
        }
        assert_eq!(g.player.xp, xp0 + 50.0);
    }

    /// Past the bound the first finished award is forgotten, whatever its number: never the
    /// newest one, nor an early part whose full amount has not come.
    #[test]
    fn a_full_award_record_keeps_the_newest_and_the_unfinished() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let first = 10_001;
        assert_eq!(g.take_coop_early_reward(first - 1, 100.0, 0).unwrap(), Some(100.0));
        for award in first..first + AWARDS_MAX as u64 {
            g.player.coop_awards.finish(award);
        }
        // A new run of the host starts lower.
        let xp0 = g.player.xp;
        assert_eq!(g.take_coop_early_reward(101, 100.0, 0).unwrap(), Some(100.0));
        assert_eq!(g.take_coop_award(Q1, 101, 150.0, 0).unwrap(), Some((50.0, 0)));
        assert_eq!(g.take_coop_award(Q1, 101, 150.0, 0).unwrap(), None);
        assert_eq!(g.player.xp, xp0 + 150.0);
        assert_eq!(g.take_coop_award(Q1, first - 1, 150.0, 0).unwrap(), Some((50.0, 0)), "the unfinished one");
        let awards = &g.player.coop_awards;
        assert!(awards.early.is_empty());
        assert_eq!((awards.done.len(), awards.done.front()), (AWARDS_MAX, Some(&(first + 2))));
    }

    /// The paid early part goes with the character's XP: into a save and back, into the
    /// guest's own game, and back again with an earlier save.
    #[test]
    fn a_loaded_guest_is_paid_only_what_its_save_lacks() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        let own = g.snapshot();
        assert_eq!(g.take_coop_early_reward(1, 100.0, 0).unwrap(), Some(100.0));
        let early = g.snapshot();
        assert_eq!(g.take_coop_award(Q1, 1, 150.0, 0).unwrap(), Some((50.0, 0)));
        let full = g.snapshot();
        for (mut saved, rest) in [(own.clone(), Some((150.0, 0))), (early.clone(), Some((50.0, 0))), (own.with_character_of(&early), Some((50.0, 0))), (full, None)] {
            saved.player = serde_json::from_str(&serde_json::to_string(&saved.player).unwrap()).unwrap();
            let world = fnv_sim::World::new(&forms, &refs, fnv_sim::SimConfig::default());
            let mut back = Game::restore(&data, world, crate::game::GameConfig::default(), &saved).unwrap();
            assert_eq!(back.take_coop_award(Q1, 1, 150.0, 0).unwrap(), rest);
            assert_eq!(back.player.xp, xp0 + 150.0);
        }
    }

    /// Caps that cannot be added (this game has no caps item) give no XP either, so the
    /// award is still whole when it comes again.
    #[test]
    fn a_reward_whose_caps_fail_gives_nothing_and_stays_unpaid() {
        let (data, forms, refs) = empty_game();
        let mut g = guest_game(&data, &forms, &refs);
        let xp0 = g.player.xp;
        assert!(g.take_coop_early_reward(1, 100.0, 5).is_err());
        assert!(g.take_coop_award(Q1, 1, 150.0, 8).is_err());
        assert_eq!(g.player.xp, xp0);
        assert_eq!(g.take_coop_award(Q1, 1, 150.0, 0).unwrap(), Some((150.0, 0)));
        assert_eq!(g.player.xp, xp0 + 150.0);
    }
}
