//! Companions in co-op [design]: every player may lead companions, in the host's world.
//!
//! - **One world, many leaders.** The host's game runs the world, so every companion's AI
//!   runs there. The companion's own scripts say "the player", and in the host's game that
//!   is the host. A companion a guest leads is therefore recorded in the host's [`Roster`]
//!   (leader by the character's stable ID, [`CharacterId`]); anything that is a teammate and
//!   is not in the roster is the host's, exactly as in a single player game (an empty
//!   roster changes nothing anywhere).
//! - **Recruiting is the game's own dialogue.** A guest picks the companion's own hire
//!   line ([`Game::coop_companion_lines`]: the lines whose result scripts call
//!   `SetPlayerTeammate`); the host runs that line in its world, so the companion must be
//!   one the host's story has made available (its conditions and variables are the host's:
//!   "unlocked" is the host's) ([`Game::coop_companion_line`]). A companion has one leader
//!   at a time; the host's own companions are never taken.
//! - **The limit is the game's own, per player.** The original keeps its party's limit in
//!   the followers quest's variables (`bHumanoidInParty`, `bCritterInParty`: "only one
//!   humanoid companion can be in the party", "only one critter can be in the party";
//!   `nCurrentFollowers`, `bPlayerHasFollower`) [observed: FalloutNV.esm
//!   VNPCFollowersQuestSCRIPT and Boone's hire line, INFO 0x0015F30D, whose script tests
//!   `bHumanoidInParty == 0` before hiring]. The hire, the fire and the wheel's scripts
//!   run with the leader's own copy of those variables ([`LEADER_VARS`],
//!   [`Game::coop_with_leader`]) swapped in for the host's and swapped back after, so each
//!   player has the original's limit by the original's own scripts. The variables saying
//!   which companion is hired (`bBooneHired`...) stay shared: a companion has one leader.
//! - **The leader's stand-in is the follow target.** Package targets that name the player
//!   resolve, for a companion a guest leads, to the guest's stand-in actor
//!   ([`Game::follow_target`]); a companion comes along when its leader's stand-in changes
//!   space ([`Game::coop_companions_tick`]).
//! - **When the leader is gone** the companion waits (its own Wait package, by its `Waiting`
//!   variable, as the wheel's Wait does) for [`LEAVE_GRACE`] seconds of play. If the leader
//!   is back within it, the companion follows it again. If the whole session ends within
//!   it, the companion stays tied to that character (the roster is saved with the host's
//!   game) and follows again the next time that character joins. Past the grace, in a
//!   session, it is dismissed the game's own way ([`Game::dismissal_line`]): the
//!   companion's own fire line that sends it home, run with the leader's variables, which
//!   also gives back the perk and the party slot.
//! - **Perks are the party's.** The hire scripts give the companion's follow perk to
//!   "the player" (the host), and the fire scripts take it back. Every player holds every
//!   follow perk any companion of the party gives ([`party_perks`](crate::coop_perks::party_perks),
//!   [`sync_party_perks`](crate::coop_perks::sync_party_perks)): the host's list is the
//!   party's ([`Game::coop_party_perk_list`]).
//!
//! The wire is `nvf-play`'s `coop_companions`; the host checks every request there too.

use crate::data::UnitId;
use crate::game::{Game, InstKey};
use fnv_script::ir::{Arg, Stmt};
use fnv_script::vm::Value;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub use crate::coop_joint::CharacterId;

/// How long a companion whose leader has gone waits for it, seconds of play, before it is
/// dismissed [design: long enough that a dropped connection, a reload or a quick quit and
/// rejoin finds the companion still there; short enough that nobody finds a companion
/// standing in a cleared room for an hour. Seconds the game runs (`Game::time`), so a
/// paused game does not count].
pub const LEAVE_GRACE: f64 = 180.0;

/// How near a guest's stand-in must be to a companion to pick one of its lines (game
/// units) [design: the reach a conversation may start from and stay within,
/// `nvf-play`'s `coop_talk::WALKED_AWAY` and a little more for a companion running up].
pub const TALK_REACH: f32 = 700.0;

/// The most lines [`Game::coop_hire_way`] looks at for one hire line [design: a
/// cap, so a talk with many ways through it cannot hold up a frame].
pub const WAY_LINES_MAX: usize = 400;

/// Of those, the most revisits with different learned topics [design: a talk can teach its
/// topics in many orders, so a quarter of [`WAY_LINES_MAX`] goes to lines seen before and
/// the rest is left to unseen ones].
pub const WAY_AGAIN_MAX: usize = 100;

/// A line on a way [`Game::coop_hire_way`] looks at.
#[derive(Debug, Clone)]
struct HireStep {
    line: FormId,
    /// The topic it is said under.
    topic: FormId,
    /// The step before it (its place in [`HireSearch::steps`]); none for a greeting.
    before: Option<usize>,
    /// The topics the way up to it, itself included, taught the player.
    learned: BTreeSet<FormId>,
}

/// The ways [`Game::coop_hire_way`] has looked at.
#[derive(Debug, Default)]
struct HireSearch {
    steps: Vec<HireStep>,
    /// What the ways to each line (under its topic) taught so far.
    taught: BTreeMap<(FormId, FormId), Vec<BTreeSet<FormId>>>,
    /// Lines not looked at yet, looked at before `again`.
    first: VecDeque<usize>,
    /// Lines to revisit with a different set of topics.
    again: VecDeque<usize>,
    /// How many steps went to `again`.
    repeats: usize,
}

impl HireSearch {
    /// A learned topic can shadow a Link From answer. Only identical sets are equivalent.
    fn visit(&mut self, step: HireStep) {
        let earlier = self.taught.entry((step.line, step.topic)).or_default();
        if earlier.contains(&step.learned) {
            return;
        }
        let new = earlier.is_empty();
        if self.steps.len() >= WAY_LINES_MAX || (!new && self.repeats >= WAY_AGAIN_MAX) {
            return;
        }
        earlier.push(step.learned.clone());
        if new {
            self.first.push_back(self.steps.len());
        } else {
            self.repeats += 1;
            self.again.push_back(self.steps.len());
        }
        self.steps.push(step);
    }

    /// The next step to look at.
    fn take(&mut self) -> Option<usize> {
        self.first.pop_front().or_else(|| self.again.pop_front())
    }

    /// The lines from the greeting to step `last`, in the order they are said.
    fn way(&self, last: usize) -> Vec<FormId> {
        let mut way = Vec::new();
        let mut at = Some(last);
        while let Some(i) = at {
            way.push(self.steps[i].line);
            at = self.steps[i].before;
        }
        way.reverse();
        way
    }
}

/// The followers quest's variables that make the party's limit, which each leader has a
/// copy of [observed: FalloutNV.esm VNPCFollowersQuestSCRIPT: `bHumanoidInParty`,
/// `bCritterInParty` (the limit), `nCurrentFollowers` and `bPlayerHasFollower` (the count
/// the fire scripts decrement and the quest's own wait-dismissal reads),
/// `fFollowerWaitingLeaveDay` (the day a waiting companion may be let go)]. A name the
/// load order's script does not declare is left alone.
pub const LEADER_VARS: [&str; 5] = [
    "bHumanoidInParty",
    "bCritterInParty",
    "nCurrentFollowers",
    "bPlayerHasFollower",
    "fFollowerWaitingLeaveDay",
];

/// The wheel's commands a guest gives its companion: those whose lines only set the
/// companion's own variables and the back-up step. Healing, trading and talking use the
/// leader's own items and conversation, which are the guest's game's.
pub const GUEST_COMMANDS: [crate::companion_wheel::Command; 5] = [
    crate::companion_wheel::Command::AggressivePassive,
    crate::companion_wheel::Command::StayFollow,
    crate::companion_wheel::Command::NearFar,
    crate::companion_wheel::Command::RangedMelee,
    crate::companion_wheel::Command::BackUp,
];

/// The followers quest's name (the wheel's).
pub const QUEST: &str = crate::companion_wheel::QUEST;

/// SetPlayerTeammate's opcode [observed: `schemas/script/functions.json`, `opcode_evidence`
/// "observed"; `functions/mod.rs`].
const SET_PLAYER_TEAMMATE: u16 = 0x11C5;
/// MoveTo and MoveToMarkerWithFade, what sends a fired companion home [observed: the same
/// table, `opcode_evidence` "observed" for both].
const MOVE_TO: [u16; 2] = [0x109E, 0x124F];

// ---- the roster ---------------------------------------------------------------------

/// A companion a guest leads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {
    /// The leader: the guest's character.
    pub leader: CharacterId,
    /// The companion waits because its leader is gone (this module put it to wait, so it
    /// is let go again when the leader is back; a companion already waiting is not).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// How long the leader has been gone from the session (seconds of play). Not saved:
    /// a game loaded starts the grace afresh.
    #[serde(skip)]
    pub away: Option<f64>,
}

/// What a guest tells the host of its character, for the conditions of its companions'
/// lines and scripts [design]: the values dialogue reads (S.P.E.C.I.A.L., skills, karma) and
/// its perks. The host checks the ranges and the perks; it cannot see the guest's save, so
/// the guest's word stands within them.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Traits {
    pub stats: BTreeMap<u16, f64>,
    pub perks: BTreeMap<FormId, u8>,
}

/// A guest's values (actor value, number) and perks (form, rank), as it tells them.
pub type TraitsTold = (Vec<(u16, f32)>, Vec<(FormId, u8)>);

/// The actor values a guest tells the host: S.P.E.C.I.A.L., karma and the skills.
pub fn trait_codes() -> Vec<u16> {
    use crate::actor_values::{KARMA, SKILLS, SPECIALS};
    SPECIALS.chain(std::iter::once(KARMA)).chain(SKILLS).collect()
}

/// Perks a guest tells the host at most [design: the game has well under 200 perks and a
/// character holds a few dozen; the cap bounds what a guest's word can ask the host to look up].
pub const PERKS_MAX: usize = 64;
/// The most kinds of item one inventory list carries, and the most moves one message does
/// [design: a companion's pack is dozens of kinds; a list is 6 bytes an item].
pub const INVENTORY_MAX: usize = 120;
pub const MOVES_MAX: usize = 16;

/// Inventory record types accepted by the host's item guard.
pub const ITEM_SIGS: [[u8; 4]; 11] = [*b"ALCH", *b"AMMO", *b"ARMO", *b"BOOK", *b"KEYM", *b"MISC", *b"WEAP", *b"NOTE", *b"CHIP", *b"CMNY", *b"IMOD"];

/// Pack pages name items by id. Temporary clones belong to one game.
pub fn pack_item(forms: &fnv_sim::forms::FormStore, item: FormId) -> bool {
    item.0 != 0 && !crate::ext_state::nvse_data::is_clone_alias(item)
        && forms.sig(item).is_some_and(|sig| ITEM_SIGS.contains(&sig))
        && forms.item(item).is_some()
}

impl Traits {
    /// What a guest said, kept within the game's ranges (S.P.E.C.I.A.L. 1-10, skills 0-100,
    /// karma -1000 to 1000) for the codes of [`trait_codes`], and its perks the game's data
    /// knows at a rank it allows (`ranks`: a perk's most ranks, none for an unknown one).
    pub fn told(stats: &[(u16, f32)], perks: &[(FormId, u8)], ranks: impl Fn(FormId) -> Option<u8>) -> Traits {
        use crate::actor_values::{KARMA, SPECIALS};
        let codes = trait_codes();
        let mut t = Traits::default();
        for &(code, v) in stats {
            if !codes.contains(&code) || !v.is_finite() {
                continue;
            }
            let v = f64::from(v);
            let v = if code == KARMA {
                v.clamp(-1000.0, 1000.0)
            } else if SPECIALS.contains(&code) {
                v.clamp(1.0, 10.0)
            } else {
                v.clamp(0.0, 100.0)
            };
            t.stats.insert(code, v);
        }
        for &(perk, rank) in perks.iter().take(PERKS_MAX) {
            if ranks(perk).is_some_and(|most| (1..=most.max(1)).contains(&rank)) {
                t.perks.insert(perk, rank);
            }
        }
        t
    }
}

/// A script ran with the guest's perks in the player's place: what it added to them or took
/// from them (`before` to `after`) is done to the host's own, which are put back.
pub fn carry_perk_changes(host: &mut BTreeMap<FormId, u8>, before: &BTreeMap<FormId, u8>, after: &BTreeMap<FormId, u8>) {
    for (p, r) in after {
        if before.get(p) != Some(r) {
            host.insert(*p, *r);
        }
    }
    for p in before.keys().filter(|p| !after.contains_key(p)) {
        host.remove(p);
    }
}

/// [design] The pack exchange sends only a base and count. Moving an item takes
/// it off, and an unspecified condition already means full health.
pub fn count_only_item(inv: &fnv_sim::inventory::Inventory, item: FormId) -> bool {
    inv.groups().filter(|g| g.0 == item).all(|g| count_only_unit(g.1))
}

fn count_only_unit(mut extra: fnv_sim::inventory::Extra) -> bool {
    extra.equipped = false;
    if extra.condition == Some(1.0) {
        extra.condition = None;
    }
    extra.is_plain()
}

/// Undo a count-only take. The player may have used or equipped it
/// since the menu closed. Never collect a different, detailed copy.
pub fn reclaim_plain(inv: &mut fnv_sim::inventory::Inventory, item: FormId, n: i32) -> i32 {
    inv.remove_matching(item, n, count_only_unit)
}

/// Which of a guest's `moves` in its companion's inventory menu the host may do, in order,
/// the companion holding `held` of each item to begin with: a move is of at least one, at
/// most [`MOVES_MAX`] are taken, and a take is of what the companion holds then (the
/// moves before it counted).
pub fn judge_moves(mut held: BTreeMap<FormId, i32>, moves: &[(FormId, u16, bool)]) -> Vec<bool> {
    moves
        .iter()
        .enumerate()
        .map(|(i, &(item, count, take))| {
            let n = i32::from(count);
            let have = held.entry(item).or_insert(0);
            if i >= MOVES_MAX || n < 1 || (take && *have < n) || (!take && have.checked_add(n).is_none()) {
                return false;
            }
            *have += if take { -n } else { n };
            true
        })
        .collect()
}

/// What a companion's leader's coming or going asks the game to do ([`Roster::step`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The leader is gone: the companion waits.
    Hold(FormId),
    /// The leader is back: the companion follows again (when it was put to wait).
    Resume(FormId),
    /// The grace is over: dismiss it.
    Dismiss(FormId),
}

/// Why a request is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The companion has another leader.
    LedByAnother,
    /// The companion is the host's.
    HostsCompanion,
    /// The companion is not this player's.
    NotYours,
    /// Not a companion line of that companion.
    NotACompanionLine,
    /// The companion is not here, or too far to talk to.
    OutOfReach,
    /// The line's conditions do not hold in the host's world (the companion is not
    /// available, or is not offering this now).
    Conditions(String),
    /// The line ran and the companion was not hired: the game's own limit (or a refusal in
    /// its script).
    NotHired,
    /// The wheel's command is not one a guest gives.
    NoSuchCommand,
    /// The leader's character is not known to the host yet.
    UnknownLeader,
    /// The guest's game says it holds no such item.
    NoItem,
    /// The host knows no place for the guest (no pose heard, no stand-in placed).
    NoPlace,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::LedByAnother => "the companion has another leader",
            Refusal::HostsCompanion => "the companion is the host's",
            Refusal::NotYours => "the companion is not yours",
            Refusal::NotACompanionLine => "not a line of that companion's",
            Refusal::OutOfReach => "the companion is not near enough",
            Refusal::Conditions(_) => "the companion is not offering that now",
            Refusal::NotHired => "the companion did not join (the party is full, or it will not)",
            Refusal::NoSuchCommand => "no such command for a guest",
            Refusal::UnknownLeader => "the leader is not known yet",
            Refusal::NoItem => "the player has no such item",
            Refusal::NoPlace => "the host cannot find the player",
        })
    }
}

/// Who leads which companion, on the host. Saved with the host's game: the leader link
/// outlives the session (module notes).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Roster {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    links: BTreeMap<FormId, Link>,
    /// Each leader's own copy of [`LEADER_VARS`] (by name) while it is not swapped in.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    context: BTreeMap<CharacterId, BTreeMap<String, f64>>,
    /// The leaders in the session now and their stand-ins. Not saved.
    #[serde(skip)]
    pub stand_ins: BTreeMap<CharacterId, FormId>,
    /// The space each leader's stand-in was last seen in (a change brings its companions).
    /// Not saved.
    #[serde(skip)]
    seen_in: BTreeMap<CharacterId, Option<FormId>>,
    /// `Game::time` at the last tick. Not saved.
    #[serde(skip)]
    last_tick: Option<f64>,
    /// A session was on at the last tick. Not saved.
    #[serde(skip)]
    in_session: bool,
    /// Where each guest is by the pose the host heard of it (space, feet): judged before
    /// its stand-in actor, whose place is stale while the guest is away from this world.
    /// Not saved.
    #[serde(skip)]
    spots: BTreeMap<CharacterId, (FormId, [f32; 3])>,
    /// What each guest said of its character ([`Traits`]). Not saved.
    #[serde(skip)]
    traits: BTreeMap<CharacterId, Traits>,
    /// While a guest's line or command runs: its values that stand for the player's.
    #[serde(skip)]
    acting: Option<BTreeMap<u16, f64>>,
}

impl Roster {
    /// The values standing for the player's while a guest's line or command runs.
    pub fn acting_stats(&self) -> Option<&BTreeMap<u16, f64>> {
        self.acting.as_ref()
    }

    /// The poses the host heard of the guests now (the engine's, each frame): the whole set.
    pub fn set_spots(&mut self, spots: BTreeMap<CharacterId, (FormId, [f32; 3])>) {
        self.spots = spots;
    }

    pub fn set_traits(&mut self, leader: CharacterId, t: Traits) {
        self.traits.insert(leader, t);
    }

    pub fn traits_of(&self, leader: CharacterId) -> Option<&Traits> {
        self.traits.get(&leader)
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty() && self.context.is_empty()
    }

    /// The companions a guest leads and who leads each, sorted by companion.
    pub fn links(&self) -> impl Iterator<Item = (FormId, &Link)> {
        self.links.iter().map(|(a, l)| (*a, l))
    }

    pub fn leader_of(&self, actor: FormId) -> Option<CharacterId> {
        self.links.get(&actor).map(|l| l.leader)
    }

    /// A guest leads `actor`.
    pub fn leads(&self, actor: FormId) -> bool {
        self.links.contains_key(&actor)
    }

    pub fn led_by(&self, leader: CharacterId) -> Vec<FormId> {
        self.links
            .iter()
            .filter(|(_, l)| l.leader == leader)
            .map(|(a, _)| *a)
            .collect()
    }

    /// `leader` takes `actor` into its party. A companion has one leader at a time.
    pub fn claim(&mut self, actor: FormId, leader: CharacterId) -> Result<(), Refusal> {
        match self.links.get(&actor) {
            Some(l) if l.leader != leader => Err(Refusal::LedByAnother),
            Some(_) => Ok(()),
            None => {
                self.links.insert(
                    actor,
                    Link {
                        leader,
                        held: false,
                        away: None,
                    },
                );
                Ok(())
            }
        }
    }

    /// `actor` leaves its leader's party.
    pub fn release(&mut self, actor: FormId) -> Option<Link> {
        let l = self.links.remove(&actor)?;
        if !self.links.values().any(|o| o.leader == l.leader)
            && self
                .context
                .get(&l.leader)
                .is_some_and(|c| c.values().all(|v| *v == 0.0))
        {
            self.context.remove(&l.leader);
        }
        Some(l)
    }

    /// `leader`'s own copy of the limit variables (all zero while it has no party).
    pub fn context_of(&self, leader: CharacterId) -> BTreeMap<String, f64> {
        self.context.get(&leader).cloned().unwrap_or_default()
    }

    pub fn set_context(&mut self, leader: CharacterId, vars: BTreeMap<String, f64>) {
        if vars.values().all(|v| *v == 0.0) && !self.links.values().any(|l| l.leader == leader) {
            self.context.remove(&leader);
        } else {
            self.context.insert(leader, vars);
        }
    }

    /// The companions this module put to wait.
    pub fn held_actors(&self) -> impl Iterator<Item = FormId> + '_ {
        self.links.iter().filter(|(_, l)| l.held).map(|(&a, _)| a)
    }

    /// The companion was put to wait because its leader is gone (`held`), or was waiting
    /// already.
    pub fn set_held(&mut self, actor: FormId, held: bool) {
        if let Some(l) = self.links.get_mut(&actor) {
            l.held = held;
        }
    }

    /// The session ended (the lobby closed, or the game was loaded): every companion stays
    /// tied to its leader and its grace starts afresh when a session is on again [design:
    /// when every player leaves at about the same time, the party is still theirs the next
    /// time they play].
    pub fn session_ended(&mut self) {
        for l in self.links.values_mut() {
            l.away = None;
        }
        self.stand_ins.clear();
        self.spots.clear();
        self.seen_in.clear();
        self.last_tick = None;
        self.in_session = false;
    }

    /// Time passes by `dt` seconds of play. `session`: a session is on; `present`: the
    /// leaders in it now. Returns what the game does about the companions whose leaders
    /// went, came back, or stayed away past [`LEAVE_GRACE`]. Out of a session nothing
    /// counts: the companions wait as they were.
    pub fn step(&mut self, dt: f64, session: bool, present: &BTreeSet<CharacterId>) -> Vec<Step> {
        let mut out = Vec::new();
        if !session {
            if self.in_session {
                self.session_ended();
            }
            return out;
        }
        self.in_session = true;
        for (&actor, link) in &mut self.links {
            if present.contains(&link.leader) {
                link.away = None;
                if link.held {
                    link.held = false;
                    out.push(Step::Resume(actor));
                }
                continue;
            }
            match link.away {
                None => {
                    link.away = Some(0.0);
                    link.held = true;
                    out.push(Step::Hold(actor));
                }
                Some(t) => {
                    let t = t + dt.max(0.0);
                    link.away = Some(t);
                    if t >= LEAVE_GRACE {
                        out.push(Step::Dismiss(actor));
                    }
                }
            }
        }
        out
    }
}

// ---- the guest's side ---------------------------------------------------------------

/// What a guest asks the host for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// The guest would use this stimpak (or scrap) of its own on this companion: the host
    /// checks, has the guest's game spend it, and heals.
    Stimpak { actor: FormId, item: FormId },
    /// The guest opens this companion's inventory.
    Inventory { actor: FormId },
    /// The guest picked this companion's line.
    Line { actor: FormId, info: FormId },
    /// The guest gave this companion a wheel command (`Command::id`).
    Wheel { actor: FormId, command: u8 },
}

/// What the host told a guest, and what the guest asks of it (a guest's game; empty
/// outside co-op).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// The companions this guest leads, with their wheel switches ([`flags`]).
    pub led: BTreeMap<FormId, u8>,
    /// The guest's open inventory picture, including moves draining on close.
    pub inventory_actor: Option<FormId>,
    /// Net gains on the player's side of the current pack since the guest tick.
    pub inventory_changes: BTreeMap<FormId, i32>,
    /// The menu accepted Close, before the state transition removes it.
    pub inventory_closing: bool,
    /// Last worn marks for this pack, even while a take is pending.
    pub inventory_worn: Vec<FormId>,
    /// The companions' lines this guest may pick now, by companion.
    pub offers: BTreeMap<FormId, Vec<FormId>>,
    /// Requests for the engine to send to the host.
    pub out: Vec<Request>,
    /// The host cannot find this guest (no pose heard, no stand-in placed), so it offers
    /// nothing: a talk says so instead of "nothing to trade".
    pub lost: bool,
}

/// Whether a guest is within reach of a companion ([`Game::coop_reach`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Near,
    Far,
    /// The host knows no place for the guest.
    NoPlace,
}

/// A led companion's wheel switches as one byte, host to guest.
pub mod flags {
    pub const WAITING: u8 = 1;
    pub const AGGRESSIVE: u8 = 2;
    pub const FOLLOWING_LONG: u8 = 4;
    pub const RANGED: u8 = 8;
}

// ---- the game's lines ----------------------------------------------------------------

/// The companion lines of the load order, found once: lines whose result scripts call
/// `SetPlayerTeammate` ([`Game::coop_companion_lines`]).
#[derive(Debug, Default)]
pub struct Lines {
    /// Each line: whether it hires (`SetPlayerTeammate` with anything but a literal 0) and
    /// whether it sends the companion home (also calls MoveTo or MoveToMarkerWithFade),
    /// and the actor (base) it is the line of.
    pub lines: BTreeMap<FormId, Line>,
    /// The placed references of the companions' bases.
    pub actors: BTreeMap<FormId, FormId>,
}

/// What still has to run before a leader's companion line ([`Game::coop_companion_run`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lead {
    /// No talk led there: a hire's way is looked for and run ([`Game::coop_hire_way`]).
    Unknown,
    /// The leader's talk came to this choice: the companion line itself, or one that goes on
    /// to it and has not run.
    Choice(FormId),
    /// The leader's talk went on to the line itself, which was judged there with the guest's
    /// items ([`Game::party_line_sayable`]): nothing more is asked.
    Judged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub speaker: FormId,
    pub hires: bool,
    pub home: bool,
}

fn teammate_calls(data: &crate::data::GameData, unit: UnitId) -> (bool, bool, bool) {
    let (mut hires, mut fires, mut home) = (false, false, false);
    let c = data.unit(unit);
    c.program.walk(&mut |s| {
        let Stmt::Call { call } = s else { return };
        if call.opcode == SET_PLAYER_TEAMMATE {
            match call.args.first() {
                Some(Arg::Int(0)) => fires = true,
                _ => hires = true,
            }
        } else if MOVE_TO.contains(&call.opcode) {
            home = true;
        }
    });
    (hires, fires, home)
}

fn find_lines(g: &Game) -> Lines {
    let data = g.data;
    let mut out = Lines::default();
    for (&id, d) in &data.infos {
        let Some(speaker) = crate::coverage::line_actor(data, d) else {
            continue;
        };
        let (mut hires, mut fires, mut home) = (false, false, false);
        for u in d.begin.into_iter().chain(d.end) {
            let (h, f, m) = teammate_calls(data, u);
            (hires, fires, home) = (hires || h, fires || f, home || m);
        }
        if hires || fires {
            out.lines.insert(
                id,
                Line {
                    speaker,
                    hires: hires && !fires,
                    home,
                },
            );
        }
    }
    let bases: BTreeSet<FormId> = out.lines.values().map(|l| l.speaker).collect();
    for (r, p) in g.world.placed.refs.iter() {
        if bases.contains(&p.base) {
            out.actors.insert(*r, p.base);
        }
    }
    out
}

/// Whether `d`'s speaker is `actor` (its reference's base).
fn speaks_for(g: &Game, line: &Line, actor: FormId) -> bool {
    crate::functions::base_of(g, actor) == Some(line.speaker)
}

/// The followers quest's instance, its script, and the indices of [`LEADER_VARS`] it declares.
type LeaderSlots = (InstKey, FormId, Vec<(&'static str, u16)>);

impl Game<'_> {
    /// The companions' lines (module notes), found once.
    pub fn coop_companion_lines(&self) -> &Lines {
        self.coop_companion_cache.get_or_init(|| find_lines(self))
    }

    /// The reference a package that follows "the player" follows for `actor`: the stand-in
    /// of the guest that leads it while that guest is in the session, else the player.
    pub fn follow_target(&self, actor: FormId) -> FormId {
        self.coop_party
            .leader_of(actor)
            .and_then(|l| self.coop_party.stand_ins.get(&l).copied())
            .unwrap_or(FormId::PLAYER_REF)
    }

    /// `actor` is a companion some guest leads.
    pub fn coop_led(&self, actor: FormId) -> bool {
        self.coop_party.leads(actor)
    }

    // -- the leaders' variables --

    /// The followers quest's instance and the indices of [`LEADER_VARS`] its script declares.
    fn leader_slots(&self) -> Option<LeaderSlots> {
        let quest = self.data.by_edid(QUEST)?;
        let script = self.data.quests.get(&quest)?.script?;
        let unit = self.data.script(script)?;
        let slots: Vec<(&'static str, u16)> = LEADER_VARS
            .iter()
            .filter_map(|n| unit.var_index(n).map(|i| (*n, i)))
            .collect();
        Some((InstKey::Quest { quest }, script, slots))
    }

    fn read_leader_vars(&self) -> BTreeMap<String, f64> {
        let Some((key, _, slots)) = self.leader_slots() else {
            return BTreeMap::new();
        };
        slots
            .into_iter()
            .map(|(n, i)| (n.to_string(), self.var(key, i).num()))
            .collect()
    }

    fn write_leader_vars(&mut self, vars: &BTreeMap<String, f64>) {
        let Some((key, script, slots)) = self.leader_slots() else {
            return;
        };
        for (n, i) in slots {
            self.store_raw(
                key,
                Some(script),
                i,
                Value::Num(vars.get(n).copied().unwrap_or(0.0)),
            );
        }
    }

    /// Run `f` with `leader`'s own copy of the limit variables in place of the host's
    /// (module notes), and the host's put back after.
    pub fn coop_with_leader<R>(
        &mut self,
        leader: CharacterId,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let host = self.read_leader_vars();
        let mine = self.coop_party.context_of(leader);
        self.write_leader_vars(&mine);
        // The guest's character stands for the player's while it runs: the conditions and
        // scripts that read the player's values and perks read the guest's.
        let traits = self.coop_party.traits_of(leader).cloned();
        let host_perks = traits.as_ref().map(|t| std::mem::replace(&mut self.player.perks, t.perks.clone()));
        self.coop_party.acting = traits.as_ref().map(|t| t.stats.clone());
        let r = f(self);
        self.coop_party.acting = None;
        if let (Some(mut host_perks), Some(t)) = (host_perks, traits) {
            let after = std::mem::take(&mut self.player.perks);
            carry_perk_changes(&mut host_perks, &t.perks, &after);
            self.player.perks = host_perks;
        }
        let after = self.read_leader_vars();
        self.coop_party.set_context(leader, after);
        self.write_leader_vars(&host);
        r
    }

    /// Take what guest `leader` says of its character ([`Traits::told`]).
    pub fn coop_set_traits(&mut self, leader: CharacterId, stats: &[(u16, f32)], perks: &[(FormId, u8)]) {
        let t = Traits::told(stats, perks, |p| self.data.perks.get(&p).map(|d| d.ranks));
        self.coop_party.set_traits(leader, t);
    }

    /// A guest's: what this game's player is, for [`Game::coop_set_traits`] on the host.
    pub fn coop_my_traits(&mut self) -> TraitsTold {
        let stats = trait_codes()
            .into_iter()
            .filter_map(|c| crate::functions::actor::actor_value(self, FormId::PLAYER_REF, c).ok().map(|v| (c, v as f32)))
            .collect();
        let perks = self.player.perks.iter().take(PERKS_MAX).map(|(p, r)| (*p, *r)).collect();
        (stats, perks)
    }

    // -- recruiting and commanding --

    /// Where `leader` is, as the host knows it: the pose the host heard of the guest
    /// ([`Roster::set_spots`]: the space and the feet), else where its stand-in actor
    /// stands in this world, which is no place once the guest has left it (the actor is
    /// taken away and keeps the position the AI last gave it).
    pub fn coop_place(&self, leader: CharacterId) -> Option<(FormId, [f32; 3])> {
        if let Some(&spot) = self.coop_party.spots.get(&leader) {
            return Some(spot);
        }
        let stand = *self.coop_party.stand_ins.get(&leader)?;
        self.space_pos(stand)
    }

    /// What [`Game::coop_place`] judges `leader` by: its heard pose, its stand-in actor, or
    /// nothing (for the log).
    pub fn coop_place_source(&self, leader: CharacterId) -> &'static str {
        if self.coop_party.spots.contains_key(&leader) {
            "pose"
        } else if self.coop_place(leader).is_some() {
            "stand-in"
        } else {
            "none"
        }
    }

    /// Whether `leader` is within talking reach of `actor`: in the same space and near,
    /// far, or nowhere the host knows of ([`Reach::NoPlace`]).
    pub fn coop_reach(&self, leader: CharacterId, actor: FormId) -> Reach {
        let Some((s1, p1)) = self.coop_place(leader) else {
            return Reach::NoPlace;
        };
        let Some((s2, p2)) = self.space_pos(actor) else {
            return Reach::Far;
        };
        if s1 == s2 && (0..3).map(|i| (p1[i] - p2[i]).powi(2)).sum::<f32>().sqrt() <= TALK_REACH {
            Reach::Near
        } else {
            Reach::Far
        }
    }

    /// `actor` is here and `leader` is within reach of it: else why not.
    fn coop_reach_check(&self, leader: CharacterId, actor: FormId) -> Result<(), Refusal> {
        if !self.present(actor) {
            return Err(Refusal::OutOfReach);
        }
        match self.coop_reach(leader, actor) {
            Reach::Near => Ok(()),
            Reach::Far => Err(Refusal::OutOfReach),
            Reach::NoPlace => Err(Refusal::NoPlace),
        }
    }

    /// `leader` is near enough to `actor` to talk to it (by [`Game::coop_place`]).
    pub fn coop_in_reach(&self, leader: CharacterId, actor: FormId) -> bool {
        self.coop_reach(leader, actor) == Reach::Near
    }

    /// The lines of `actor` that `leader` may pick now: its hire lines when it is nobody's,
    /// the conditions hold in the host's world with the leader's variables and a
    /// conversation with it leads there now ([`Game::coop_hire_way`]), its fire lines when
    /// the leader leads it. A hire line the leader's Party-mode talk offers needs no other
    /// way ([`Game::party_led_to`]). Said by the host's rules for the line: the same ones the
    /// original checks.
    pub fn coop_offers_for(&mut self, leader: CharacterId, actor: FormId) -> Vec<FormId> {
        let led = self.coop_party.leader_of(actor);
        if led.is_some_and(|l| l != leader)
            || (led.is_none() && self.is_teammate(actor))
            || !self.present(actor)
            || self.is_dead(actor)
        {
            return Vec::new();
        }
        let cands: Vec<FormId> = self
            .coop_companion_lines()
            .lines
            .iter()
            .filter(|(_, l)| speaks_for(self, l, actor) && (l.hires == led.is_none()))
            .map(|(i, _)| *i)
            .collect();
        let cands: Vec<(FormId, Option<FormId>)> = cands.into_iter().map(|i| (i, self.party_led_to(leader, actor, i))).collect();
        self.coop_with_leader(leader, |g| {
            cands
                .into_iter()
                .filter(|&(i, lead)| {
                    g.can_say(actor, Some(FormId::PLAYER_REF), i)
                        && (led.is_some() || lead.is_some_and(|l| g.can_say(actor, Some(FormId::PLAYER_REF), l)) || g.coop_hire_way(actor, i).is_some())
                })
                .map(|(i, _)| i)
                .collect()
        })
    }

    /// The lines a conversation with `actor` says before the player may pick its hire line
    /// `info`, as the host's world has them now: from a greeting `actor` could open with,
    /// through the topics each line offers (its choices, or the top-level and known
    /// topics, with what the lines before taught: their Add Topics), to a line that offers
    /// `info`. Unseen lines take priority over shorter revisits. `None` if no way is found (e.g. a
    /// topic not learned yet, a condition not met). The original reaches a companion's
    /// first hire only through its talk: Veronica's hire line (INFO 0x00147789) is reached
    /// only through her introduction (GREETING 0x001467AC and the topics after it), whose
    /// greeting sets the reputation thresholds her quit check reads
    /// (`VVeronicaBoSRepWarn1`, GLOB 0x00167161, above 0); Boone's (0x0015F30D) answers
    /// CraigBooneComeWithMe, a topic his quest's talk teaches (INFO 0x00096526's Add
    /// Topics) [observed: FalloutNV.esm, `fnvtool esm decode` of those records].
    /// A line said before (a talk already walked there, a Party-mode guest's) counts
    /// though Say Once holds it back now ([`Game::player_link_lines`]).
    pub fn coop_hire_way(&mut self, actor: FormId, info: FormId) -> Option<Vec<FormId>> {
        let greeting = self.data.greeting?;
        let dv = self.dialogue_view();
        let base: Vec<FormId> = self.player.topics.iter().copied().collect();
        let taught = |learned: &BTreeSet<FormId>, line: FormId| {
            let mut l = learned.clone();
            l.extend(dv.info(&line).into_iter().flat_map(|d| d.add_topics.iter().copied()).filter(|t| !base.contains(t)));
            l
        };
        let mut search = HireSearch::default();
        // What each link is answered with: the world stands still while the search looks.
        let mut answers: BTreeMap<(FormId, Option<FormId>), Vec<FormId>> = BTreeMap::new();
        for line in self.player_link_lines(actor, crate::dialogue::Link { topic: greeting, from: None }, false) {
            search.visit(HireStep { line, topic: greeting, before: None, learned: taught(&BTreeSet::new(), line) });
        }
        while let Some(at) = search.take() {
            let HireStep { line, topic, learned, .. } = search.steps[at].clone();
            let Some(def) = dv.info(&line) else { continue };
            // A Goodbye line ends the talk: nothing is offered after it.
            if def.has(crate::data::info_flag::GOODBYE) {
                continue;
            }
            // A line with a follow-up (TCFU) goes on to it with no choice between: the
            // first follow-up the speaker can say is said next, and the talk goes on from
            // there ([`Game::next_follow_up`]). Veronica's answer to one of her
            // introduction's choices (INFO 0x001467AD) goes on to INFO 0x001467AE, whose
            // added topic leads on to her hire [observed: FalloutNV.esm, TCFU and
            // NAME, `fnvtool esm decode`].
            if let Some(next) = self.next_follow_up(actor, def) {
                if next == info {
                    return Some(search.way(at));
                }
                let next_topic = dv.info(&next).and_then(|d| d.topic).unwrap_or(topic);
                search.visit(HireStep { line: next, topic: next_topic, before: Some(at), learned: taught(&learned, next) });
                continue;
            }
            let known: Vec<FormId> = base.iter().chain(&learned).copied().collect();
            for link in self.player_links_known(topic, def, &known) {
                let lines = answers.entry((link.topic, link.from)).or_insert_with(|| self.player_link_lines(actor, link, true));
                for &next in lines.iter() {
                    if next == info {
                        return Some(search.way(at));
                    }
                    search.visit(HireStep { line: next, topic: link.topic, before: Some(at), learned: taught(&learned, next) });
                }
            }
        }
        None
    }

    /// Before `actor`'s hire line `info` runs for a guest: the lines of the conversation
    /// that leads there ([`Game::coop_hire_way`]) that the host's world has not said yet
    /// run first, as the original runs them when its player talks there (their result
    /// scripts, the topics they teach, said for Say Once). Lines a talk said before do not
    /// run again.
    fn coop_hire_walk(&mut self, actor: FormId, info: FormId) -> Result<(), String> {
        let name = self.data.name(actor);
        let way = self.coop_hire_way(actor, info).ok_or_else(|| format!("no talk with {name} leads to {info} now"))?;
        let mut once = BTreeSet::new();
        let unsaid: Vec<FormId> = way.into_iter().filter(|l| !self.said.contains(&(actor, *l)) && once.insert(*l)).collect();
        if unsaid.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = unsaid.iter().map(|l| l.to_string()).collect();
        tracing::info!("co-op companions: {name}'s talk up to {info} runs first, unsaid in the host's world: {}", list.join(", "));
        self.coop_run_lines(actor, &unsaid)
    }

    /// `actor`'s lines, as a talk says them: their result scripts, the topics they teach,
    /// said for Say Once.
    fn coop_run_lines(&mut self, actor: FormId, lines: &[FormId]) -> Result<(), String> {
        for &line in lines {
            self.run_info(line, Some(actor), false)?;
            self.mark_said(actor, line, true);
            let added = self.dialogue_view().info(&line).map(|d| d.add_topics.clone()).unwrap_or_default();
            for t in self.player.topics.learn(&added) {
                self.emit(crate::trace::EventKind::TopicAdded { topic: t, by: Some(line) });
            }
        }
        Ok(())
    }

    /// The hire line that `actor`'s line `info` comes to as things stand, with no choice
    /// between: `info` itself, else the first among its follow-ups
    /// ([`Game::next_follow_up`]). Veronica's last introduction choice is answered with INFO
    /// 0x00147788, which goes on to her hire line 0x00147789 [observed: FalloutNV.esm, TCFU,
    /// `fnvtool esm decode`].
    pub(crate) fn coop_hire_after(&mut self, actor: FormId, info: FormId) -> Option<FormId> {
        let dv = self.dialogue_view();
        let (mut seen, mut at) = (BTreeSet::new(), info);
        while seen.insert(at) {
            if let Some(l) = self.coop_companion_lines().lines.get(&at) {
                return l.hires.then_some(at);
            }
            at = self.next_follow_up(actor, dv.info(&at)?)?;
        }
        None
    }

    /// `actor`'s lines from `first` up to its hire line `info`, which is not run here: each
    /// runs, then what it goes on to is asked again, for its result may have changed that.
    fn coop_run_up_to(&mut self, actor: FormId, first: FormId, info: FormId) -> Result<(), String> {
        let (mut seen, mut at) = (BTreeSet::new(), first);
        while at != info {
            let next = if seen.insert(at) {
                self.coop_run_lines(actor, &[at])?;
                let dv = self.dialogue_view();
                dv.info(&at).and_then(|d| self.next_follow_up(actor, d))
            } else {
                None
            };
            // Another companion line on the way is nobody's to run here.
            let next = next.filter(|n| *n == info || !self.coop_companion_lines().lines.contains_key(n));
            at = next.ok_or_else(|| format!("{at} no longer goes on to {info}"))?;
        }
        Ok(())
    }

    /// The companion line `info` of `actor`, if `leader` may be given it: the companion is
    /// nobody else's, the line is of the kind (hire or fire) that fits, and `leader` is in
    /// reach. The line's own conditions are not looked at.
    fn coop_line_open(&self, leader: CharacterId, actor: FormId, info: FormId) -> Result<Line, Refusal> {
        let line = *self
            .coop_companion_lines()
            .lines
            .get(&info)
            .filter(|l| speaks_for(self, l, actor))
            .ok_or(Refusal::NotACompanionLine)?;
        match self.coop_party.leader_of(actor) {
            Some(l) if l != leader => return Err(Refusal::LedByAnother),
            None if self.is_teammate(actor) => return Err(Refusal::HostsCompanion),
            None if !line.hires => return Err(Refusal::NotYours),
            Some(_) if line.hires => return Err(Refusal::NotYours),
            _ => {}
        }
        self.coop_reach_check(leader, actor)?;
        Ok(line)
    }

    /// Whether a talk the host runs for `leader` may go on to `actor`'s companion line
    /// `info` now.
    pub(crate) fn coop_line_sayable(&mut self, leader: CharacterId, actor: FormId, info: FormId) -> bool {
        self.coop_line_open(leader, actor, info).is_ok() && !self.is_dead(actor) && self.coop_with_leader(leader, |g| g.can_say(actor, Some(FormId::PLAYER_REF), info))
    }

    /// `leader` picked `info`, a line of the companion `actor` (module notes): the host
    /// checks it and runs the line as the original does. Returns whether the companion
    /// joined (true) or left the party (false).
    pub fn coop_companion_line(
        &mut self,
        leader: CharacterId,
        actor: FormId,
        info: FormId,
    ) -> Result<bool, Refusal> {
        let guest = self.party.acting.or_else(|| self.party.direct_guest(leader, actor));
        self.coop_companion_line_from(guest, leader, actor, info)
    }

    /// The companions' wire supplies the sender even before its stand-in is known.
    pub fn coop_companion_line_from(
        &mut self,
        guest: Option<u8>,
        leader: CharacterId,
        actor: FormId,
        info: FormId,
    ) -> Result<bool, Refusal> {
        if guest.is_some_and(|id| self.party_companion_interrupted(id, actor)) {
            return Err(Refusal::Conditions(format!("the conversation with {actor} was interrupted")));
        }
        // A Party-mode talk the host ran up to its last choices said the lines before them
        // already, and what they changed may have closed the way for a new talk.
        let lead = self.party_led_to(leader, actor, info).map_or(Lead::Unknown, Lead::Choice);
        let joined = self.coop_companion_run(leader, actor, lead, info)?;
        if let Some(id) = guest {
            self.party_companion_answered(id, actor);
        }
        // The companion's reply is heard and read by the guest: said at its stand-in, the
        // lines the host sends the guests (`nvforever::coop`) carry it.
        if let Some(topic) = self.dialogue_view().info(&info).and_then(|d| d.topic) {
            let to = self.coop_party.stand_ins.get(&leader).copied();
            self.say_line_heard(actor, to, topic, info, None);
        }
        Ok(joined)
    }

    /// [`Game::coop_companion_line`] without saying the line, `lead` being what runs before it.
    pub(crate) fn coop_companion_run(
        &mut self,
        leader: CharacterId,
        actor: FormId,
        lead: Lead,
        info: FormId,
    ) -> Result<bool, Refusal> {
        let line = self.coop_line_open(leader, actor, info)?;
        let ran = self.coop_with_leader(leader, |g| {
            match lead {
                Lead::Choice(l) if g.is_dead(actor) || !g.can_say(actor, Some(FormId::PLAYER_REF), l) => {
                    return Err(format!("the offered hire {info} is no longer available"));
                }
                Lead::Choice(l) => g.coop_run_up_to(actor, l, info)?,
                Lead::Unknown if line.hires => g.coop_hire_walk(actor, info)?,
                Lead::Unknown | Lead::Judged => {}
            }
            g.run_info(info, Some(actor), lead == Lead::Judged)
        });
        if let Err(why) = ran {
            // The lines before it may have run: asked again, they do not run a second time.
            if matches!(lead, Lead::Choice(l) if l != info) {
                self.party.hires.remove(&leader);
            }
            return Err(Refusal::Conditions(why));
        }
        let joined = self.is_teammate(actor);
        if line.hires {
            if !joined {
                return Err(Refusal::NotHired);
            }
            self.coop_party.claim(actor, leader)?;
            self.party.hires.remove(&leader);
            tracing::info!(
                "co-op companions: {} joins character {leader:016x}'s party",
                self.data.name(actor)
            );
            Ok(true)
        } else {
            if !joined {
                self.coop_party.release(actor);
                tracing::info!(
                    "co-op companions: {} leaves character {leader:016x}'s party",
                    self.data.name(actor)
                );
            }
            Ok(joined)
        }
    }

    /// `leader` gave its companion `actor` a wheel command (`Command::id`) that a guest
    /// may give ([`GUEST_COMMANDS`]).
    pub fn coop_wheel_command(
        &mut self,
        leader: CharacterId,
        actor: FormId,
        command: u8,
    ) -> Result<(), Refusal> {
        use crate::companion_wheel::Command;
        let command = Command::from_id(usize::from(command))
            .filter(|c| GUEST_COMMANDS.contains(c))
            .ok_or(Refusal::NoSuchCommand)?;
        if self.coop_party.leader_of(actor) != Some(leader) {
            return Err(Refusal::NotYours);
        }
        if !self.present(actor) {
            return Err(Refusal::OutOfReach);
        }
        // Whoever is asked to wait by its leader is not held by the leader's absence.
        self.coop_with_leader(leader, |g| g.wheel_command_on(actor, command))
            .map_err(Refusal::Conditions)?;
        if command == Command::StayFollow {
            self.coop_party.set_held(actor, false);
        }
        Ok(())
    }

    /// The companion `actor` of `leader` is its own and within reach.
    fn coop_leads_within_reach(&self, leader: CharacterId, actor: FormId) -> Result<(), Refusal> {
        if self.coop_party.leader_of(actor) != Some(leader) {
            return Err(Refusal::NotYours);
        }
        self.coop_reach_check(leader, actor)?;
        Ok(())
    }

    /// `leader` would use `item` of its own on its companion `actor`: a stimpak (or, for a
    /// robot under the Scrap Metal tweak, the scrap). The host checks everything it sees
    /// (the leader, the reach, that the item is one the wheel's button takes, that the
    /// companion is hurt); that the guest holds the item is its game's to say, for the
    /// items of a guest are in its own save: the host has the guest's game spend it
    /// ([`Game::coop_spend_item`]) before it heals ([`Game::coop_stimpak`]).
    pub fn coop_stimpak_check(&mut self, leader: CharacterId, actor: FormId, item: FormId) -> Result<(), Refusal> {
        self.coop_leads_within_reach(leader, actor)?;
        if !self.coop_stimpak_item(actor, item) {
            return Err(Refusal::NoSuchCommand);
        }
        let (now, full) = self.health_now_and_full(actor);
        if now >= full {
            return Err(Refusal::NoSuchCommand);
        }
        Ok(())
    }

    fn coop_stimpak_item(&self, actor: FormId, item: FormId) -> bool {
        let scrap = self.tweaks.robots_heal_with_scrap
            && self.data.by_edid(crate::companion_wheel::SCRAP_METAL) == Some(item)
            && self.creature_type(actor) == Some(crate::companion_wheel::ROBOT);
        scrap || self.ingestible_def(item).is_some_and(|d| d.equip_type == crate::data::IngestibleDef::STIMPAK)
    }

    /// A guest's: the host asks this game to spend `item` on the companion. It does when the
    /// player carries one, and says whether it did.
    pub fn coop_spend_item(&mut self, item: FormId) -> bool {
        let held = self.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.count(item) > 0);
        if !held {
            return false;
        }
        match self.world.remove_item(FormId::PLAYER_REF, item, 1) {
            Ok(n) if n > 0 => {
                self.emit(crate::trace::EventKind::ItemRemoved { from: FormId::PLAYER_REF, item, count: n, silent: false });
                true
            }
            _ => false,
        }
    }

    /// `leader`'s game spent `item` for its companion `actor` (after [`Game::coop_stimpak_check`]):
    /// heal as the wheel does.
    pub fn coop_stimpak(&mut self, leader: CharacterId, actor: FormId, item: FormId) -> Result<(), Refusal> {
        self.coop_leads_within_reach(leader, actor)?;
        if !self.coop_stimpak_item(actor, item) {
            return Err(Refusal::NoSuchCommand);
        }
        let scrap = self.data.by_edid(crate::companion_wheel::SCRAP_METAL) == Some(item);
        let to = self.coop_party.stand_ins.get(&leader).copied();
        if scrap {
            // The guest's Repair and perks set the heal, not the host's.
            let heal = self.coop_with_leader(leader, |g| g.scrap_heal());
            crate::functions::actor::restore(self, actor, crate::combat::HEALTH, heal);
        } else {
            self.ingest(actor, item);
        }
        if let Some(topic) = self.data.by_edid("Regenerating") {
            if !self.is_talking(actor) {
                self.say(actor, to, topic, true);
            }
        }
        Ok(())
    }

    // -- the companion's inventory, a guest's menu on the host's items --

    fn coop_pack_check(&self, leader: CharacterId, actor: FormId) -> Result<(), Refusal> {
        self.coop_leads_within_reach(leader, actor)?;
        // A delayed wheel request must not trade with a body.
        if self.is_dead(actor) {
            return Err(Refusal::OutOfReach);
        }
        Ok(())
    }

    /// The items of the companion `actor` that `leader` may see and move now (item, count),
    /// at most [`INVENTORY_MAX`], sorted. The host's world holds them; the guest's menu
    /// shows this list.
    pub fn coop_inventory_list(&mut self, leader: CharacterId, actor: FormId) -> Result<Vec<(FormId, i32)>, Refusal> {
        self.coop_pack_check(leader, actor)?;
        let Ok(inv) = self.world.inventory_mut(actor) else { return Ok(Vec::new()) };
        // A count-only take would be refused for the entire mixed stack.
        // Do not lend the guest a plain copy while it waits for that refusal.
        let hidden: BTreeSet<_> = inv.groups().filter(|g| !count_only_unit(g.1)).map(|g| g.0).collect();
        // The guest cannot see host overrides. Keep authored non-playable
        // gear for worn marks. The menu already hides it.
        let Ok(inv) = self.world.inspect_inventory(actor) else { return Ok(Vec::new()) };
        Ok(inv.iter().filter(|&(item, n)| {
            n > 0 && !hidden.contains(&item) && pack_item(self.world.forms, item)
                && !self.world.is_quest_item(item)
                && (!self.world.effective_non_playable(item)
                    || self.world.forms.item(item).is_some_and(|i| i.non_playable))
        }).take(INVENTORY_MAX).collect())
    }

    fn coop_gift_fits(&mut self, actor: FormId, item: FormId, n: i32) -> bool {
        let Some(kind) = self.world.resolve_item(item).map(|i| i.kind) else { return false };
        let unit = self.world.weight_rules(actor).counted_unit(
            self.world.effective_weight(item).unwrap_or_default().max(0.0),
            kind, false, self.world.effective_power_armor(item), self.world.config().hardcore,
        );
        if unit <= 0.0 {
            return true;
        }
        let Ok(cap) = crate::functions::actor_value(self, actor, crate::actor_values::CARRY_WEIGHT) else { return false };
        // Same rounding allowance as the menu's teammate_fits.
        self.world.carried_weight(actor).is_ok_and(|load| load + f64::from(unit) * f64::from(n) <= cap + 1e-4)
    }

    /// `leader` moved items in the companion `actor`'s inventory menu: `take` from the
    /// companion to the guest, else from the guest to the companion. Each move is checked
    /// alone: the leader and the reach, a count of at least one and what the companion
    /// holds (a take), an item the game knows (a give: the guest's game took it from its own
    /// items). Returns the moves the host did not do, for the guest to put back.
    pub fn coop_inventory_moves(&mut self, leader: CharacterId, actor: FormId, moves: &[(FormId, u16, bool)]) -> Result<Vec<(FormId, u16, bool)>, Refusal> {
        self.coop_pack_check(leader, actor)?;
        let held: BTreeMap<FormId, i32> = moves
            .iter()
            .map(|m| m.0)
            .map(|item| (item, self.world.peek(actor).and_then(|s| s.inventory.as_ref()).map_or(0, |i| i.count(item))))
            .collect();
        let mut refused = Vec::new();
        for (&(item, count, take), ok) in moves.iter().zip(judge_moves(held, moves)) {
            if !pack_item(self.world.forms, item) || self.world.is_quest_item(item) || self.world.effective_non_playable(item) {
                refused.push((item, count, take));
                continue;
            }
            let n = i32::from(count);
            let done = ok
                && if take {
                    self.world.peek(actor).and_then(|s| s.inventory.as_ref())
                        .is_some_and(|i| count_only_item(i, item) && i.count(item) >= n)
                        && self.world.remove_item(actor, item, n).is_ok_and(|r| r == n)
                } else if !self.world.inventory_mut(actor).is_ok_and(|i| count_only_item(i, item)) {
                    // A plain gift would disappear into a hidden stack.
                    false
                } else {
                    // An earlier take may have passed the count check but been refused.
                    self.world.inventory_mut(actor).is_ok_and(|i| i.count(item).checked_add(n).is_some())
                        && self.coop_gift_fits(actor, item, n)
                        && self.world.add_item(actor, item, n).is_ok()
                };
            if !done {
                refused.push((item, count, take));
            }
        }
        // A guest's menu never closes here. Review the real inventory once
        // per accepted page, after all of its moves have been decided.
        if refused.len() < moves.len() {
            crate::functions::review_after_trade(self, actor);
        }
        Ok(refused)
    }

    /// A guest's: show the host's list as the companion `actor`'s inventory and open its
    /// container menu there ([`Game::teammate_containers`]), or, with `open` false, bring
    /// the inventory the menu shows to the list. The guest's own game never holds the real
    /// items of a companion it does not run, so this is a picture of the host's.
    pub fn coop_inventory_show(&mut self, actor: FormId, items: &[(FormId, i32)], open: bool) {
        let worn = self.world.inventory_mut(actor).map(|i| i.equipped()).unwrap_or_default();
        let have: Vec<(FormId, i32)> = self.world.inventory_mut(actor).map(|i| i.iter().collect()).unwrap_or_default();
        for (item, n) in have {
            let _ = self.world.remove_item(actor, item, n);
        }
        for &(item, n) in items {
            let _ = self.world.add_item(actor, item, n);
        }
        if let Ok(inv) = self.world.inventory_mut(actor) {
            for &item in &worn {
                inv.set_equipped(item);
            }
        }
        if open {
            // Keep even the marks omitted from this count-only picture.
            self.coop_view.inventory_worn = worn;
        }
        if open && !self.teammate_containers.contains(&actor) {
            self.teammate_containers.push(actor);
        }
    }

    /// The companion's own fire line that sends it home: the line of `actor` with a
    /// `SetPlayerTeammate 0` and a move to a marker, the first whose conditions hold now,
    /// else the first; failing any, a line that only fires it.
    pub fn dismissal_line(&mut self, actor: FormId, leader: CharacterId) -> Option<FormId> {
        let mut cands: Vec<(FormId, Line)> = self
            .coop_companion_lines()
            .lines
            .iter()
            .filter(|(_, l)| !l.hires && speaks_for(self, l, actor))
            .map(|(i, l)| (*i, *l))
            .collect();
        cands.sort_by_key(|(i, l)| (!l.home, i.0));
        let passing = self.coop_with_leader(leader, |g| {
            cands
                .iter()
                .find(|(i, _)| g.can_say(actor, Some(FormId::PLAYER_REF), *i))
                .map(|(i, _)| *i)
        });
        passing.or_else(|| cands.first().map(|(i, _)| *i))
    }

    /// The party's follow perks: those the host holds from its scripts (the hire scripts
    /// give them to "the player" whoever leads), for the guests to hold too.
    pub fn coop_party_perk_list(&self) -> Vec<FormId> {
        crate::coop_perks::companion_perks(self)
    }

    /// The companions' wheel switches as the host holds them, for a guest's wheel.
    pub fn coop_led_flags(&self, actor: FormId) -> u8 {
        use crate::companion_wheel::var;
        let on = |n: &str| self.ref_var_named(actor, n).is_some_and(|v| v != 0.0);
        [
            (var::WAITING, flags::WAITING),
            (var::AGGRESSIVE, flags::AGGRESSIVE),
            (var::FOLLOWING_LONG, flags::FOLLOWING_LONG),
            (var::RANGED, flags::RANGED),
        ]
        .into_iter()
        .filter(|(n, _)| on(n))
        .fold(0, |m, (_, f)| m | f)
    }

    /// A guest's: the host told it the companions it leads and their switches. The wheel
    /// reads the switches from the companion's own script variables, so they are put there.
    pub fn coop_view_set_led(&mut self, led: BTreeMap<FormId, u8>) {
        use crate::companion_wheel::var;
        // The guest's game does not run the companion, but its menus treat it as a
        // teammate (the inventory menu is a teammate's, not a pickpocket's) while it leads it.
        let gone: Vec<FormId> = self.coop_view.led.keys().filter(|a| !led.contains_key(a)).copied().collect();
        for a in gone {
            self.extra.entry(a).or_default().teammate = false;
        }
        for &a in led.keys() {
            self.extra.entry(a).or_default().teammate = true;
        }
        for (&actor, &f) in &led {
            for (n, bit) in [
                (var::WAITING, flags::WAITING),
                (var::AGGRESSIVE, flags::AGGRESSIVE),
                (var::FOLLOWING_LONG, flags::FOLLOWING_LONG),
                (var::RANGED, flags::RANGED),
            ] {
                self.set_ref_var_named(actor, n, f64::from(u8::from(f & bit != 0)));
            }
        }
        self.coop_view.led = led;
    }

    /// Set a script variable of a reference by name; false when its script does not
    /// declare it.
    pub fn set_ref_var_named(&mut self, r: FormId, name: &str, value: f64) -> bool {
        let Some((key, script)) = self.instance_of(r) else {
            return false;
        };
        let Some(index) = self.data.script(script).and_then(|c| c.var_index(name)) else {
            return false;
        };
        self.store_raw(key, Some(script), index, Value::Num(value));
        true
    }

    /// The companions' roster moves with time (module notes). `present`: the leaders in the
    /// session now and their stand-ins; `session`: a session is on. Returns the lines for
    /// the log.
    pub fn coop_companions_tick(
        &mut self,
        session: bool,
        present: BTreeMap<CharacterId, FormId>,
    ) -> Vec<String> {
        use crate::companion_wheel::var;
        let now = self.time;
        let dt = self
            .coop_party
            .last_tick
            .map_or(0.0, |t| (now - t).clamp(0.0, 5.0));
        self.coop_party.last_tick = Some(now);
        self.party.hires.retain(|leader, _| session && present.contains_key(leader));
        if self.coop_party.is_empty() && !self.coop_party.in_session && present.is_empty() {
            return Vec::new();
        }
        self.coop_party.stand_ins = present.clone();
        let who: BTreeSet<CharacterId> = present.keys().copied().collect();
        let mut notes = Vec::new();
        // Held before this tick: a companion this module put to wait stays ours to let go
        // again, whatever its WAITING variable says now (a save and load in between).
        let was_held: BTreeSet<FormId> = self.coop_party.held_actors().collect();
        for step in self.coop_party.step(dt, session, &who) {
            match step {
                Step::Hold(a) => {
                    let waiting = self
                        .ref_var_named(a, var::WAITING)
                        .is_some_and(|v| v != 0.0);
                    if !waiting {
                        self.set_ref_var_named(a, var::WAITING, 1.0);
                        self.evaluate_package(a);
                    }
                    self.coop_party.set_held(a, was_held.contains(&a) || !waiting);
                    notes.push(format!(
                        "{} waits: its leader is gone ({LEAVE_GRACE:.0} s)",
                        self.data.name(a)
                    ));
                }
                Step::Resume(a) => {
                    self.set_ref_var_named(a, var::WAITING, 0.0);
                    self.evaluate_package(a);
                    notes.push(format!("{} follows its leader again", self.data.name(a)));
                }
                Step::Dismiss(a) => {
                    let Some(leader) = self.coop_party.leader_of(a) else {
                        continue;
                    };
                    match self.dismissal_line(a, leader) {
                        Some(info) => {
                            let ran =
                                self.coop_with_leader(leader, |g| g.run_info(info, Some(a), true));
                            notes.push(format!(
                                "{} is dismissed: its leader stayed away ({})",
                                self.data.name(a),
                                if ran.is_ok() {
                                    "its own fire line"
                                } else {
                                    "its fire line failed"
                                }
                            ));
                        }
                        None => {
                            self.extra.entry(a).or_default().teammate = false;
                            notes.push(format!("{} is dismissed: its leader stayed away (no fire line: only its teammate state cleared)", self.data.name(a)));
                        }
                    }
                    self.coop_party.release(a);
                }
            }
        }
        // A leader's stand-in that changed space brings the companions that follow it, as
        // the player's door does (`Game::bring_teammates`).
        for (&leader, &stand) in &present {
            let now_in = self.space_of(stand);
            let before = self.coop_party.seen_in.insert(leader, now_in);
            if before.is_some_and(|b| b != now_in) {
                let who: Vec<FormId> = self
                    .coop_party
                    .led_by(leader)
                    .into_iter()
                    .filter(|&a| self.present(a) && !self.told_to_wait(a))
                    .collect();
                for a in self.place_beside(stand, who) {
                    notes.push(format!("{} comes along with its leader", self.data.name(a)));
                }
            }
        }
        notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOONE: FormId = FormId(0x0010_0001);
    const REX: FormId = FormId(0x0010_0002);
    const A: CharacterId = 0xA;
    const B: CharacterId = 0xB;

    fn here(ids: &[CharacterId]) -> BTreeSet<CharacterId> {
        ids.iter().copied().collect()
    }

    #[test]
    fn a_companion_has_one_leader_and_a_leader_releases_it() {
        let mut r = Roster::default();
        assert_eq!(r.claim(BOONE, A), Ok(()));
        assert_eq!(r.claim(BOONE, A), Ok(()), "again, the same leader");
        assert_eq!(r.claim(BOONE, B), Err(Refusal::LedByAnother));
        assert_eq!(
            (r.leader_of(BOONE), r.led_by(A), r.led_by(B)),
            (Some(A), vec![BOONE], vec![])
        );
        assert!(r.release(BOONE).is_some() && r.release(BOONE).is_none());
        assert_eq!(r.claim(BOONE, B), Ok(()), "free to be led by another");
    }

    #[test]
    fn each_leader_has_its_own_limit_variables() {
        let mut r = Roster::default();
        assert!(r.context_of(A).is_empty(), "nothing hired: all zero");
        r.set_context(A, [("bHumanoidInParty".to_string(), 1.0)].into());
        assert_eq!(r.context_of(A).get("bHumanoidInParty"), Some(&1.0));
        assert!(
            r.context_of(B).is_empty(),
            "another leader's copy is its own"
        );
        // An all-zero copy of a leader with no party is not kept.
        r.set_context(A, [("bHumanoidInParty".to_string(), 0.0)].into());
        assert!(r.is_empty());
    }

    #[test]
    fn a_leader_gone_for_a_moment_comes_back_to_its_companion() {
        let mut r = Roster::default();
        r.claim(BOONE, A).unwrap();
        assert!(
            r.step(1.0, true, &here(&[A])).is_empty(),
            "the leader is there"
        );
        assert_eq!(
            r.step(1.0, true, &here(&[])),
            vec![Step::Hold(BOONE)],
            "gone: it waits"
        );
        assert!(r.step(60.0, true, &here(&[])).is_empty(), "waiting");
        assert!(
            r.step(LEAVE_GRACE - 61.0, true, &here(&[])).is_empty(),
            "just inside the grace"
        );
        assert_eq!(
            r.step(1.0, true, &here(&[A])),
            vec![Step::Resume(BOONE)],
            "back inside the grace: it follows again"
        );
        assert!(r.leads(BOONE));
        assert!(r.step(1.0, true, &here(&[A])).is_empty());
        // Gone again: the grace starts afresh.
        assert_eq!(r.step(1.0, true, &here(&[])), vec![Step::Hold(BOONE)]);
        assert!(r.step(LEAVE_GRACE - 1.0, true, &here(&[])).is_empty());
    }

    #[test]
    fn a_companion_whose_leader_stays_away_is_dismissed_after_the_grace() {
        let mut r = Roster::default();
        r.claim(BOONE, A).unwrap();
        r.claim(REX, B).unwrap();
        assert_eq!(r.step(1.0, true, &here(&[B])), vec![Step::Hold(BOONE)]);
        assert!(r.step(LEAVE_GRACE - 2.0, true, &here(&[B])).is_empty());
        assert_eq!(
            r.step(5.0, true, &here(&[B])),
            vec![Step::Dismiss(BOONE)],
            "past the grace"
        );
        // The host releases it; the other leader's companion is untouched.
        r.release(BOONE);
        assert!(r.step(1.0, true, &here(&[B])).is_empty());
        assert!(r.leads(REX) && !r.leads(BOONE));
    }

    #[test]
    fn every_player_leaving_at_once_keeps_the_companions_tied_for_the_next_session() {
        let mut r = Roster::default();
        r.claim(BOONE, A).unwrap();
        r.step(1.0, true, &here(&[A]));
        // The guest goes, the host closes the lobby soon after.
        assert_eq!(r.step(1.0, true, &here(&[])), vec![Step::Hold(BOONE)]);
        r.step(30.0, true, &here(&[]));
        assert!(
            r.step(1.0, false, &here(&[])).is_empty(),
            "the session is over: nothing counts"
        );
        // Solo play for as long as it takes: still tied, never dismissed.
        for _ in 0..100 {
            assert!(r.step(60.0, false, &here(&[])).is_empty());
        }
        assert!(r.leads(BOONE));
        // The saved roster keeps the link and that it was put to wait, not the timer.
        let saved = serde_json::to_string(&r).unwrap();
        let mut loaded: Roster = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded.leader_of(BOONE), Some(A));
        assert!(loaded
            .links()
            .next()
            .is_some_and(|(_, l)| l.held && l.away.is_none()));
        // The next session: the character is back, and the companion follows again.
        assert_eq!(
            loaded.step(1.0, true, &here(&[A])),
            vec![Step::Resume(BOONE)]
        );
        // Had the character not come, the grace would start then, not before.
        let mut other: Roster = serde_json::from_str(&saved).unwrap();
        assert_eq!(other.step(1.0, true, &here(&[B])), vec![Step::Hold(BOONE)]);
        assert!(other.step(LEAVE_GRACE - 2.0, true, &here(&[B])).is_empty());
        assert_eq!(
            other.step(5.0, true, &here(&[B])),
            vec![Step::Dismiss(BOONE)]
        );
    }

    #[test]
    fn an_empty_roster_saves_as_nothing() {
        assert_eq!(serde_json::to_string(&Roster::default()).unwrap(), "{}");
    }

    #[test]
    fn a_guests_word_on_its_character_stays_within_the_games_ranges() {
        use crate::actor_values::{KARMA, SPECIALS};
        let (strength, karma) = (*SPECIALS.start(), KARMA);
        let t = Traits::told(
            &[(strength, 40.0), (karma, -5000.0), (9999, 3.0), (strength + 1, f32::NAN)],
            &[(FormId(0x10), 1), (FormId(0x10), 9), (FormId(0x11), 1), (FormId(0x12), 0)],
            |p| (p.0 == 0x10 || p.0 == 0x12).then_some(2),
        );
        assert_eq!(t.stats.get(&strength), Some(&10.0), "S.P.E.C.I.A.L. tops at 10");
        assert_eq!(t.stats.get(&karma), Some(&-1000.0), "karma is kept to its range");
        assert_eq!(t.stats.len(), 2, "an unknown code and a number that is none are left out");
        assert_eq!(t.perks.get(&FormId(0x10)), Some(&1), "a known perk at a rank it has");
        assert_eq!(t.perks.len(), 1, "a rank it lacks, an unknown perk and rank 0 are left out");
    }

    #[test]
    fn what_a_script_does_to_the_guests_perks_is_done_to_the_hosts() {
        // The hire script gave the guest's stand-in Spotting and took Fire away; the host's
        // own perks are as they were, plus the change.
        let (a, b, c) = (FormId(1), FormId(2), FormId(3));
        let mut host: BTreeMap<FormId, u8> = [(a, 1), (c, 2)].into();
        let before: BTreeMap<FormId, u8> = [(b, 1), (c, 1)].into();
        let after: BTreeMap<FormId, u8> = [(b, 1), (a, 1)].into();
        carry_perk_changes(&mut host, &before, &after);
        assert_eq!(host, [(a, 1)].into(), "the added perk is the host's and the taken one is gone; the guest's other perks are not given to the host");
        let mut same = host.clone();
        carry_perk_changes(&mut same, &after, &after);
        assert_eq!(same, host, "no change, no change");
    }

    #[test]
    fn every_player_has_the_perks_of_every_companion_in_the_party() {
        use crate::coop_perks::party_perks;
        // Boone's, ED-E's, Rex's and Veronica's follow perks, the host's two and the
        // guests' one each; a perk two companions give is held once.
        let (boone, ede, rex, veronica) = (FormId(1), FormId(2), FormId(3), FormId(4));
        let gives = [vec![boone, ede], vec![rex], vec![veronica, boone]];
        for me in 0..3 {
            let others = gives.iter().enumerate().filter(|(j, _)| *j != me).map(|(_, l)| l.as_slice());
            let want = party_perks(others);
            // Each player holds the others' perks and, through its own scripts, its own.
            let mut held: BTreeSet<FormId> = gives[me].iter().copied().collect();
            held.extend(want.iter().copied());
            assert_eq!(held, [boone, ede, rex, veronica].into(), "player {me} holds all four");
            assert_eq!(want.len(), want.iter().collect::<BTreeSet<_>>().len(), "once each");
        }
        // Rex leaves the second guest: the others' lists no longer give his perk, so the
        // others take it back.
        let after = [vec![boone, ede], vec![], vec![veronica, boone]];
        let want = party_perks(after.iter().enumerate().filter(|(j, _)| *j != 0).map(|(_, l)| l.as_slice()));
        assert!(!want.contains(&rex), "the perk of a companion who left is not wanted");
        assert!(want.contains(&veronica) && want.contains(&boone));
    }

    #[test]
    fn a_count_only_exchange_cannot_flatten_a_mixed_stack() {
        use fnv_sim::inventory::{Extra, Inventory};
        let mut inv = Inventory::default();
        let item = FormId(1);
        inv.add_extra(item, 1, Extra { equipped: true, condition: Some(1.0), ..Default::default() });
        assert!(count_only_item(&inv, item));
        inv.add_extra(item, 1, Extra { mods: 1, ..Default::default() });
        assert!(!count_only_item(&inv, item));
        inv.add_extra(FormId(2), 1, Extra { owner: Some(FormId(3)), ..Default::default() });
        assert!(!count_only_item(&inv, FormId(2)));
        assert_eq!(judge_moves(BTreeMap::from([(item, i32::MAX)]), &[(item, 1, false)]), [false]);
    }

    #[test]
    fn a_guest_takes_only_what_the_companion_holds_and_gives_anything() {
        let (a, b) = (FormId(1), FormId(2));
        let held: BTreeMap<FormId, i32> = [(a, 3), (b, 0)].into();
        // Take 2 of 3, then 2 more (only 1 is left), give 5 of b, then take 5 of b back,
        // a move of none, and one past the most a message does.
        let mut moves = vec![(a, 2, true), (a, 2, true), (b, 5, false), (b, 5, true), (a, 0, false)];
        assert_eq!(judge_moves(held.clone(), &moves), vec![true, false, true, true, false]);
        moves = vec![(a, 1, false); MOVES_MAX + 2];
        let v = judge_moves(held, &moves);
        assert_eq!(v.iter().filter(|ok| **ok).count(), MOVES_MAX, "at most one message's worth");
        assert!(!v[MOVES_MAX], "the rest is refused");
    }
}
