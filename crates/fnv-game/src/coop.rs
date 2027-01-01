//! The other players of a co-op game (docs/design/coop-save.md): what a save keeps of
//! players 2–4. Player 1 is the game's own player (`FormId::PLAYER_REF`, [`PlayerState`],
//! its `RefExtra`); each other player has a [`CoopPlayer`] holding the same kinds of state
//! for that character alone. The quests, the world and everything else the game saves
//! stay shared and are saved once, as before.
//!
//! This is the save format's groundwork: nothing plays these characters yet. The game
//! keeps them ([`Game::coop`]) so that a save loaded and saved again keeps them unchanged.

use crate::data::{Compiled, GameData, InfoDef};
use crate::game::{ActiveEffect, Game, PlayerState, RefExtra};
use fnv_script::ir::{Arg, Call, Expr, Op, RefIndex, Stmt, Token, VarSlot};
use fnv_script::unit::RefSlot;
use fnv_sim::world::RefState;
use fnv_sim::FormId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Players in a co-op game, the game's own player included.
pub const MAX_PLAYERS: u8 = 4;
/// The first slot a [`CoopPlayer`] takes (slot 1 is the game's own player).
pub const FIRST_COOP_SLOT: u8 = 2;
/// How long (game seconds) a guest's refused force greet keeps the actor's E on "wait for
/// the host" ([`Game::host_holds_talk`]) [design: a story's scripts ask again every few
/// seconds while their talk waits; a minute after the last ask it is forgotten].
pub const HOST_TALK_HOLD: f64 = 60.0;
/// How long (game seconds) a hand-out waits for the host's word that a script put it on the
/// host's player ([`Game::coop_wear_hand_outs`]) [design: the word goes out at least twice a
/// second, so some lost packets do not matter; an equip long after is another script's].
const HAND_OUT_WORN_WAIT: f64 = 10.0;
/// A locked hand-out comes off once the host's word has left it out for this long (game
/// seconds) [design: the word is not ordered, so one older packet must not take it off].
const HAND_OUT_GONE: f64 = 3.0;
/// How long (game seconds) a stripped guest's own hand-outs may take to come after the host's
/// story says their stage is done, before it is lent them ([`Game::coop_lend_missing_gear`])
/// [design: both go out within a second].
const GEAR_LATE: f64 = 5.0;
/// Dead Money's bunker stage (NVDLC01MQ01), which hands out its gear, and the stage of its way
/// out (NVDLC01MQ03) [observed: DeadMoney.esm QUST 0x01000FBF and 0x01000FC1,
/// fnvtool script decompile, 2026-12-24].
const BUNKER_STAGE: i32 = 5;
const WAY_OUT_STAGE: i32 = 100;
/// The stage of NVDLC01MQ00 the bunker's trap sets as it springs, seconds before it strips the
/// player [observed: DeadMoney.esm SCPT 0x0100C59E, fnvtool script decompile, 2026-12-24].
const TRAP_STAGE: i32 = 100;

/// ShowBarterMenu and ShowCaravanMenu (`crate::functions`).
const SHOW_BARTER_MENU: u16 = 0x1173;
const SHOW_CARAVAN_MENU: u16 = 0x125A;
/// ShowRepairMenu and ShowRecipeMenu (`crate::functions`): the repair and crafting
/// services a vendor's line opens.
const SHOW_REPAIR_MENU: u16 = 0x117A;
const SHOW_RECIPE_MENU: u16 = 0x1250;
/// AddItem and RemoveItem (`crate::functions`).
const ADD_ITEM: u16 = 0x1002;
const REMOVE_ITEM: u16 = 0x1052;

/// Whether a script changes chips for something else: it both adds and removes items, and
/// one of those items is a casino chip (CHIP). That is a casino cashier's exchange, in
/// either direction [observed: FalloutNV.esm, the casino cashiers' lines that buy chips
/// for money and cash them in; the lines that only hand out free chips, a casino's comps,
/// add without removing].
fn exchanges_chips(data: &GameData, unit: &Compiled) -> bool {
    let (mut adds, mut removes, mut chip) = (false, false, false);
    unit.program.walk(&mut |s| {
        let Stmt::Call { call } = s else { return };
        if call.opcode != ADD_ITEM && call.opcode != REMOVE_ITEM {
            return;
        }
        adds |= call.opcode == ADD_ITEM;
        removes |= call.opcode == REMOVE_ITEM;
        let item = match call.args.first() {
            Some(Arg::Ref(r)) => unit.unit.slot(*r),
            _ => None,
        };
        if let Some(RefSlot::Form(f)) = item {
            chip |= data.sig(FormId(f)) == Some(*b"CHIP");
        }
    });
    adds && removes && chip
}

/// A line that does nothing but end the conversation: flagged Goodbye, offering no
/// topics, and with no script that calls anything (a quest's farewell that sets a stage
/// or gives an item stays the host's).
fn only_takes_leave(data: &GameData, d: &InfoDef) -> bool {
    let calls_nothing = |u: crate::data::UnitId| {
        let mut n = BTreeMap::new();
        crate::intro::calls(&data.unit(u).program, &mut n);
        n.is_empty()
    };
    d.has(crate::data::info_flag::GOODBYE) && d.choices.is_empty() && d.begin.into_iter().chain(d.end).all(calls_nothing)
}

/// A line the guest set may follow through the topics it offers or adds (TCLT, NAME): its own scripts call
/// nothing but the trade menus and name no quest. A line that moves a story quest and also adds a shop's
/// topic stays the host's, whatever it adds [design].
fn follows_topics(data: &GameData, d: &InfoDef) -> bool {
    let menus_only = |u: crate::data::UnitId| {
        let mut n = BTreeMap::new();
        crate::intro::calls(&data.unit(u).program, &mut n);
        // No quest named either: setting a quest's variable moves its story too.
        n.keys().all(|o| [SHOW_BARTER_MENU, SHOW_CARAVAN_MENU, SHOW_REPAIR_MENU, SHOW_RECIPE_MENU].contains(o)) && crate::coop_services::quests_named(data, u).is_empty()
    };
    d.begin.into_iter().chain(d.end).all(menus_only)
}

/// [`Game::guest_lines`]: the lines that trade, deal Caravan, open the repair or crafting
/// menu or exchange a casino's chips, and `services` (a doctor's heal, cure and rad
/// removal, `crate::coop_services`), then ([`lines_leading_to`]) the lines that lead to one.
fn guest_lines(data: &GameData, services: &BTreeSet<FormId>) -> BTreeSet<FormId> {
    let names = |u: crate::data::UnitId| {
        let mut n = BTreeMap::new();
        crate::intro::calls(&data.unit(u).program, &mut n);
        n
    };
    let calls = |u: crate::data::UnitId| {
        let n = names(u);
        [SHOW_BARTER_MENU, SHOW_CARAVAN_MENU, SHOW_REPAIR_MENU, SHOW_RECIPE_MENU].iter().any(|o| n.contains_key(o)) || exchanges_chips(data, data.unit(u))
    };
    let mut seeds: BTreeSet<FormId> = data.infos.iter().filter(|(_, d)| d.begin.into_iter().chain(d.end).any(calls)).map(|(i, _)| *i).collect();
    seeds.extend(services.iter().copied());
    let links = data.infos.iter().map(|(i, d)| GuestLink {
        info: *i,
        topic: d.topic,
        choices: &d.choices,
        adds: &d.add_topics,
        quiet: d.begin.into_iter().chain(d.end).all(|u| says_nothing(data.unit(u))) || follows_topics(data, d),
        story: d.begin.into_iter().chain(d.end).any(|u| !crate::coop_services::quests_named(data, u).is_empty()),
    });
    lines_leading_to(seeds, links.collect())
}

/// What [`lines_leading_to`] reads of a line.
struct GuestLink<'a> {
    info: FormId,
    topic: Option<FormId>,
    /// Its choices (TCLT).
    choices: &'a [FormId],
    /// The topics it adds to those the player knows (NAME, AddTopic).
    adds: &'a [FormId],
    /// It has no result script, or its scripts hold no statement, or they call nothing but
    /// the trade menus and name no quest ([`follows_topics`]): saying it changes no story.
    /// A script that names a quest is not quiet: a quest's variable can move its story as a
    /// stage does.
    quiet: bool,
    /// Its scripts name a quest (a stage set, a quest variable read or set): saying it can
    /// move a story, so it is the host's even when it offers a trade as a choice.
    story: bool,
}

/// A compiled result script with no statement in it (an empty begin or end script).
fn says_nothing(c: &crate::data::Compiled) -> bool {
    c.raw == 0 && c.program.top.is_empty() && c.program.blocks.is_empty()
}

/// The `seeds` (a guest's trade, game and chip lines) and, until nothing more is added,
/// the lines that lead to a topic with one of them:
/// - by their choices (TCLT), when their scripts name no quest: a vendor whose greeting
///   offers its trade. A greeting whose script moves a story stays the host's: Old Lady Gibson's
///   greeting offers her store and repairs but sets vDialogueEDE stage 10 and shows the
///   HELIOS One marker [observed: FalloutNV.esm INFO 0x000841E7 (TCLT to INFO 0x001424BC
///   ShowBarterMenu and 0x001424C2 ShowRepairMenu)]; the guest still reaches her trade
///   through its own lines;
/// - by the topics they add (AddTopic), when they run no script: a vendor whose
///   trade topic is no top-level topic and is learned only by asking first. Cliff Briscoe's
///   store opens on CliffBriscoeOpenStore, which only his top-level question about what he
///   sells (adding CliffBriscoeHaveGuns) and CliffBriscoeHaveGuns (adding CliffBriscoeOpenStore)
///   lead to, through their added topics, and neither has a script [observed:
///   FalloutNV.esm INFO 0x0008D08E, 0x00090A73, 0x0008D08B (its begin script
///   ShowBarterMenu)]. Without them a guest that had not learned that topic in its own game
///   was never offered Cliff's store: Cliff showed only his name (#6942). A line that
///   adds a topic and runs a script, even one that only sets variables, stays the host's
///   [design: its script may move the story].
fn lines_leading_to(seeds: BTreeSet<FormId>, links: Vec<GuestLink>) -> BTreeSet<FormId> {
    let mut out = seeds;
    loop {
        let topics: BTreeSet<FormId> = links.iter().filter(|l| out.contains(&l.info)).filter_map(|l| l.topic).collect();
        let leads = |l: &GuestLink| (!l.story && l.choices.iter().any(|t| topics.contains(t))) || (l.quiet && l.adds.iter().any(|t| topics.contains(t)));
        let more: Vec<FormId> = links.iter().filter(|l| !out.contains(&l.info) && leads(l)).map(|l| l.info).collect();
        if more.is_empty() {
            return out;
        }
        out.extend(more);
    }
}

// ---- random encounters every player sets off ---------------------------------------
//
// In co-op a random encounter is set off by any player, not only the host: in its
// scripts the player is any player [design]:
// - `player.GetDistance X` and `GetDistance player`: the nearest player's distance;
// - `player.GetInCell X`: whether any player is in that cell;
// - `StartCombat player`: the fight is with the player nearest the attacker;
// - `OnTriggerEnter player`, `OnHit player`, `OnDeath player`: any player's.
//
// The encounter still runs once, in the host's world (a guest's game runs no world
// scripts), so each fires once per world. A trigger volume of one is set off by a guest
// under the rules for triggers that only set the world up (below), so its message and sound
// are the player's who walked in (#8260), as is `player.HasPerk` in that run; in an
// encounter's other blocks, which nobody walks into, they stay the host's.
// `player.GetItemCount` is the host's everywhere.
//
// ---- triggers that ask the player's perks -------------------------------------------
//
// A placed trigger whose `OnTriggerEnter player` (or `OnTrigger player`) block asks
// `player.HasPerk` and names no story (the Wild Wasteland traits' messages at the
// special places: SCPT GenericWildWastelandTriggerSCRIPT, WWRatCaveSoundScript,
// WWHolyFragGrenadeSoundScript, WWOwenBeruSoundScript) is
// set off by any player who walks into it, run on the host for that player
// ([`Game::coop_acting`]):
// - `player.HasPerk` is that player's character's, as its own game told the host
//   ([`Game::coop_player_perks`]);
// - what the script shows and plays for "the player" (`ShowMessage`, `PlaySound`) goes to
//   that player alone ([`CoopNotice`]), as in the original it reaches only the one
//   player there is;
// - what it does to the world (enabling things) is the world's, seen by all.
// Each player gets such a trigger once, as each would in its own game [design]: a guest's
// run has variables of its own (its `doonce`), and the trigger's own `disable` or
// `MarkForDelete` spends it for the player it ran for ([`Game::coop_trigger_spent`]) and
// leaves it standing for the others. In a co-op game the host's own player is kept the
// same way, also alone, so a trigger it set off before anyone joined is still there for a guest who comes
// later; the host never sees it again, as when it was disabled. The host's spent set is in
// the save ([`GameSnapshot::perk_triggers_spent`]); a guest's, and the guests' variables,
// are kept for the session. A save made before this keeps its triggers already disabled
// disabled: a guest does not get those. Single player is as it was.
//
// Ambient creatures count too (a perched bird that takes off when someone comes near): the
// script of a placed creature that names no story and reacts to the player's distance in
// a GameMode block takes the nearest player's distance as the encounters' do, so such a
// creature reacts to a guest as it does to the host. Without it the creature sat still
// beside a guest while the host was far off, and it was still there when the guest walked
// up to it [design, #6205].
//
// ---- triggers that only set the world up ----------------------------------------------
//
// A guest who came to a place before the host set off none of its trigger volumes, so what
// a place brings in for the player's step was missing until the host came too (#6200). A
// placed trigger whose script does nothing but set the world up ([`find_coop_shared_triggers`],
// docs/spec-notes/coop-guest-first-triggers.md) is set off by any player [design]:
// - it runs in the host's world, `player` in its trigger blocks being whoever walked in;
//   the action reference stays that player's own actor, so nothing the script does to
//   whoever walked in reaches the host's player;
// - what it shows or plays for "the player" goes to the player who walked in
//   ([`Game::coop_acting`]), and to nobody else: the host, who may be far off, does not see
//   it, and will not if the trigger spends itself. A script with a message that cannot be
//   passed on (a box, buttons, variables to fill in) waits for the host;
// - a random encounter's trigger is one of them where its script passes the same tests;
// - the players are one side: it runs for the first of them in and the last one out
//   ([`Game::another_player_in`]).
//
// Which scripts are encounters is read from the load order's scripts themselves
// ([`find_coop_encounters`]), so a mod's encounters built the same way count too:
// - **A core:** a script, on a placed reference or a quest, that names no story (no
//   stage, objective or quest-state function, no quest but its own) and has one of
//   - a GameMode block that stores GameDaysPassed in a variable and tests it against
//     that variable plus some days, and enables a placed actor or asks two or more
//     whether they are dead (an encounter that comes back days after it was cleared);
//   - a GameMode block that asks the player's distance and then enables a placed actor
//     or starts a fight (an ambush as the player comes near);
//   - an `OnTriggerEnter player` block that enables two or more placed actors, each of
//     them disabled from the start (an ambush brought in, not people already there);
//   and none of the references it enables, gives a package, sets fighting or asks dead
//   is named by the story: a quest's script or stage result (but an encounter quest's
//   own) or a dialogue line's result script (a scene with people the story talks to).
// - **Its parts:** a script on a placed reference, naming no story but the cores'
//   quests, that sets a variable on a core's reference or quest, starts a core's quest,
//   or runs on a reference a core enables, gives a package, sets fighting or asks dead
//   (the encounter's triggers and creatures).
//
// [hypothesis, fit to the data: the official masters' respawning encounters, ambushes
// and their triggers are built this way; compared against the hand-picked list it
// replaces, outside the source]

/// Enable, GetDead, AddScriptPackage, StartCombat, GetDistance and StartQuest
/// (`crate::functions`).
const ENABLE: u16 = 0x1021;
const GET_DEAD: u16 = 0x102E;
const ADD_SCRIPT_PACKAGE: u16 = 0x1097;
const START_COMBAT: u16 = 0x1016;
const GET_DISTANCE: u16 = 0x1001;
const START_QUEST: u16 = 0x1036;
/// HasPerk (`crate::functions::player`).
const HAS_PERK: u16 = 0x11C1;
/// GetLinkedRef and IsActionRef (`crate::functions::refs`).
const GET_LINKED_REF: u16 = 0x116B;
const IS_ACTION_REF: u16 = 0x1069;
/// GetSelf and PlaceAtMe (`crate::functions`).
const GET_SELF: u16 = 0x10CE;
const PLACE_AT_ME: u16 = 0x1025;
/// ShowMessage (`crate::functions::misc`).
const SHOW_MESSAGE: u16 = 0x1059;
/// What a script may call and still only set the world up ([`EncounterFacts::world_only`]),
/// besides the functions conditions may use, which only read [documented: GECK wiki,
/// Condition Functions]. By name, a list of what is known to act on the reference it is
/// called on alone: a function not named here (the player's controls and view, the map, the
/// music, the weather, saves, notes, reputation, faction relations, any extender's) leaves
/// the trigger to the host's own player. Nor speech (Say, SayTo, StartConversation), whose
/// lines have result scripts that may move a quest; nor Activate, which runs another
/// script; nor GetActionRef, after which a script acts on whoever walked in [design].
const WORLD_CALLS: [&str; 41] = [
    "AddItem",
    "AddScriptPackage",
    "AddToFaction",
    "DamageObject",
    "Disable",
    "Enable",
    "EquipItem",
    "EvaluatePackage",
    "FireWeapon",
    "GetLinkedRef",
    "GetSelf",
    "IsActionRef",
    "IsAnimPlaying",
    "KillActor",
    "Lock",
    "MarkForDelete",
    "MoveTo",
    "PlaceAtMe",
    "PlayGroup",
    "PlayIdle",
    "PlaySound",
    "PlaySound3D",
    "RemoveFromFaction",
    "RemoveItem",
    "RemoveScriptPackage",
    "Reset3DState",
    "ResetAI",
    "ResurrectActor",
    "SetActorValue",
    "SetAlert",
    "SetAngle",
    "SetDestroyed",
    "SetGhost",
    "SetOpenState",
    "SetPos",
    "SetRestrained",
    "SetUnconscious",
    "ShowMessage",
    "StartCombat",
    "StopCombat",
    "Unlock",
];
/// The functions that read or move a quest's story: SetStage, GetStage, GetStageDone,
/// SetObjectiveDisplayed, SetObjectiveCompleted, CompleteQuest, GetQuestRunning and
/// GetQuestCompleted (`crate::functions`).
const STORY_CALLS: [u16; 8] = [0x1039, 0x103A, 0x103B, 0x11A3, 0x11A2, 0x1071, 0x1038, 0x1222];

/// What one script does, for [`find_coop_encounters`].
#[derive(Debug, Default)]
struct EncounterFacts {
    /// It calls one of [`STORY_CALLS`].
    story: bool,
    /// The quests it names.
    quests: BTreeSet<FormId>,
    /// The references and quests whose variables it sets.
    sets_on: BTreeSet<FormId>,
    /// The quests it starts.
    starts: BTreeSet<FormId>,
    /// The references it enables, gives a package, sets fighting or asks dead.
    controls: BTreeSet<FormId>,
    /// One of its blocks makes it a core.
    core: bool,
    /// One of its trigger blocks for the player asks the player's perks
    /// ([`Game::coop_perk_trigger`]).
    perk_trigger: bool,
    /// A GameMode block asks the player's distance.
    near: bool,
    /// All it does, in every block, is read, keep variables of its own and of other
    /// references, and call [`WORLD_CALLS`] on references known from the script; nothing it does names the player but a
    /// fight started with it: the script only sets the world up.
    world_only: bool,
    /// It calls GetLinkedRef.
    linked: bool,
    /// The references it calls more than a read on, and those it keeps in a variable, which
    /// it may call on later.
    acts_on: BTreeSet<FormId>,
    /// Every form it names but the player.
    refs: BTreeSet<FormId>,
    /// The packages it gives.
    packages: BTreeSet<FormId>,
    /// It shows a message another player would not get ([`message_reaches_a_guest`]).
    guest_misses: bool,
}

/// One block's calls and its use of GameDaysPassed.
#[derive(Default)]
struct BlockScan {
    /// (opcode, the reference it runs on, its first reference argument).
    calls: Vec<(u16, Option<FormId>, Option<FormId>)>,
    days_tested: bool,
    days_stored: bool,
    sets_on: Vec<FormId>,
    /// The functions called with the player among their arguments.
    given_player: Vec<u16>,
    /// The local variables it calls more than a read on, or gives to such a call.
    on_vars: BTreeSet<u32>,
    /// The local variables it sets, each with whether every value set is a reference it names,
    /// its linked reference, itself or what it places ([`trigger_reaches`] knows those).
    vars_known: BTreeMap<u32, bool>,
    /// The references it keeps in variables.
    kept: Vec<FormId>,
    /// It shows a message another player would not get.
    guest_misses: bool,
    /// It holds something this scan does not follow (an extended statement or expression,
    /// undecoded bytes, a variable of a reference held in a variable), sets a global, or
    /// keeps the player in a variable.
    opaque: bool,
}

/// Whether a ShowMessage call run on another player's behalf reaches that player
/// (`crate::functions::misc::show_message`): a corner message without buttons, given no
/// variables to fill in. Any other is dropped there, and so is lost for good where the trigger
/// spends itself.
fn message_reaches_a_guest(g: &Game, call: &Call, form: &dyn Fn(RefIndex) -> Option<FormId>) -> bool {
    let plain = match call.args.first() {
        Some(Arg::Ref(r)) => form(*r).is_some_and(|m| g.data.messages.get(&m).is_some_and(|d| d.buttons.is_empty()) && g.message_flags(m) & 1 == 0),
        _ => false,
    };
    plain && call.args.iter().skip(1).all(|a| matches!(a, Arg::Int32(_)) || matches!(a, Arg::FormatVars(v) if v.is_empty()))
}

fn encounter_facts(g: &Game, unit: &Compiled, days: Option<FormId>) -> EncounterFacts {
    let data = g.data;
    let form = |r: RefIndex| match unit.unit.slot(r) {
        Some(RefSlot::Form(f)) => Some(FormId(f)),
        _ => None,
    };
    let is_days = |t: &Token| matches!(t, Token::Var { var } if var.on.is_none() && matches!(var.var, VarSlot::Global { global } if days.is_some() && form(global) == days));
    let is_player = |r: &RefIndex| form(*r) == Some(FormId::PLAYER_REF);
    // Whether a function only reads, and whether it only reads or acts on the world.
    let reads = |op: u16| data.table.functions.get(&op).is_some_and(|f| f.condition_index.is_some());
    let world_call = |op: u16| reads(op) || data.table.functions.get(&op).is_some_and(|f| WORLD_CALLS.contains(&f.name.as_str()));
    let note_args = |call: &Call, b: &mut BlockScan| {
        b.guest_misses |= call.opcode == SHOW_MESSAGE && !message_reaches_a_guest(g, call, &form);
        if !reads(call.opcode) && call.opcode != IS_ACTION_REF {
            let args = call.args.iter().filter_map(|a| if let Arg::Ref(r) = a { Some(*r) } else { None });
            for r in call.on.into_iter().chain(args) {
                match unit.unit.slot(r) {
                    Some(RefSlot::Form(_)) => {}
                    Some(RefSlot::Local(v)) => {
                        b.on_vars.insert(v);
                    }
                    _ => b.opaque = true,
                }
            }
        }
        if call.args.iter().any(|a| matches!(a, Arg::Ref(r) if is_player(r))) {
            b.given_player.push(call.opcode);
        }
        b.opaque |= call.args.iter().any(|a| matches!(a, Arg::Raw(_)));
    };
    let scan_expr = |e: &Expr, b: &mut BlockScan| {
        for t in &e.0 {
            b.opaque |= matches!(t, Token::X { .. } | Token::Raw { .. });
            if let Token::Call { call } = t {
                note_args(call, b);
                let arg = match call.args.first() {
                    Some(Arg::Ref(r)) => form(*r),
                    _ => None,
                };
                b.calls.push((call.opcode, call.on.and_then(form), arg));
            }
        }
        e.0.iter().any(&is_days)
    };
    fn rec(s: &[Stmt], b: &mut BlockScan, scan: &dyn Fn(&Expr, &mut BlockScan) -> bool, note_args: &dyn Fn(&Call, &mut BlockScan), form: &dyn Fn(RefIndex) -> Option<FormId>) {
        for st in s {
            match st {
                Stmt::Set { target, expr } => {
                    let days = scan(expr, b);
                    b.opaque |= matches!(target.var, VarSlot::Global { .. })
                        || target.on.is_some_and(|r| form(r).is_none())
                        || expr.0.iter().any(|t| matches!(t, Token::Ref { r } if form(*r) == Some(FormId::PLAYER_REF)));
                    let named = expr.0.iter().filter_map(|t| if let Token::Ref { r } = t { form(*r) } else { None });
                    b.kept.extend(named.filter(|r| *r != FormId::PLAYER_REF));
                    if let (None, VarSlot::Local { index, .. }) = (target.on, target.var) {
                        let known = match expr.0.as_slice() {
                            [Token::Ref { r }] => form(*r).is_some(),
                            [Token::Call { call }] => matches!(call.opcode, GET_LINKED_REF | GET_SELF | PLACE_AT_ME),
                            _ => false,
                        };
                        let k = b.vars_known.entry(u32::from(index)).or_insert(true);
                        *k &= known;
                    }
                    match target.on {
                        Some(r) => b.sets_on.extend(form(r)),
                        None => b.days_stored |= days && matches!(target.var, VarSlot::Local { .. }),
                    }
                }
                Stmt::If { arms, otherwise } => {
                    for a in arms {
                        let days = scan(&a.cond, b);
                        let has = |op: Op| a.cond.0.iter().any(|t| matches!(t, Token::Op { op: o } if *o == op));
                        b.days_tested |= days && has(Op::Add) && has(Op::Ge);
                        rec(&a.body, b, scan, note_args, form);
                    }
                    if let Some(o) = otherwise {
                        rec(o, b, scan, note_args, form);
                    }
                }
                Stmt::Call { call } => {
                    note_args(call, b);
                    let arg = match call.args.first() {
                        Some(Arg::Ref(r)) => form(*r),
                        _ => None,
                    };
                    b.calls.push((call.opcode, call.on.and_then(form), arg));
                }
                Stmt::Unmatched { cond: Some(c), .. } => {
                    scan(c, b);
                }
                Stmt::While { body, .. } | Stmt::ForEach { body, .. } => {
                    b.opaque = true;
                    rec(body, b, scan, note_args, form);
                }
                Stmt::Let { .. } | Stmt::Eval { .. } | Stmt::GoToExpr { .. } | Stmt::Raw { .. } => b.opaque = true,
                _ => {}
            }
        }
    }
    let actor = |r: &FormId| g.world.placed.get(*r).is_some_and(|p| &p.sig == b"ACHR" || &p.sig == b"ACRE");
    let player = Some(FormId::PLAYER_REF);
    let mut f = EncounterFacts { world_only: true, refs: unit.unit.refs.iter().filter_map(|s| if let RefSlot::Form(x) = s { Some(FormId(*x)) } else { None }).filter(|r| *r != FormId::PLAYER_REF).collect(), quests: unit.unit.refs.iter().filter_map(|s| if let RefSlot::Form(x) = s { Some(FormId(*x)) } else { None }).filter(|q| data.quests.contains_key(q)).collect(), ..Default::default() };
    let mut on_vars: BTreeSet<u32> = BTreeSet::new();
    let mut vars_known: BTreeMap<u32, bool> = BTreeMap::new();
    let tops = std::iter::once((None, None, &unit.program.top)).chain(unit.program.blocks.iter().map(|b| (Some(b.event), b.params.as_ref(), &b.body)));
    for (event, params, body) in tops {
        let mut b = BlockScan::default();
        rec(body, &mut b, &scan_expr, &note_args, &form);
        f.world_only &= !b.opaque
            && b.calls.iter().all(|c| world_call(c.0) && (c.1 != player || reads(c.0)))
            && b.given_player.iter().all(|&op| reads(op) || matches!(op, START_COMBAT | IS_ACTION_REF));
        f.linked |= b.calls.iter().any(|c| c.0 == GET_LINKED_REF);
        f.acts_on.extend(b.calls.iter().filter(|c| c.1 != player && !reads(c.0)).filter_map(|c| c.1));
        f.acts_on.extend(b.kept.iter().copied());
        f.guest_misses |= b.guest_misses;
        on_vars.append(&mut b.on_vars);
        for (v, known) in std::mem::take(&mut b.vars_known) {
            *vars_known.entry(v).or_insert(true) &= known;
        }
        f.packages.extend(b.calls.iter().filter(|c| c.0 == ADD_SCRIPT_PACKAGE).filter_map(|c| c.2));
        let on_of = |op: u16| b.calls.iter().filter(move |c| c.0 == op).filter_map(|c| c.1);
        let enabled: BTreeSet<FormId> = on_of(ENABLE).filter(|r| actor(r)).collect();
        let dead: BTreeSet<FormId> = on_of(GET_DEAD).filter(|r| actor(r)).collect();
        f.story |= b.calls.iter().any(|c| STORY_CALLS.contains(&c.0));
        f.sets_on.extend(b.sets_on.iter().copied());
        f.starts.extend(b.calls.iter().filter(|c| c.0 == START_QUEST).filter_map(|c| c.2));
        for op in [ENABLE, ADD_SCRIPT_PACKAGE, START_COMBAT, GET_DEAD] {
            f.controls.extend(on_of(op));
        }
        let respawn = event == Some(crate::game::event::GAME_MODE) && b.days_tested && b.days_stored && (!enabled.is_empty() || dead.len() >= 2);
        let near = b.calls.iter().any(|c| c.0 == GET_DISTANCE && (c.1 == player || c.2 == player));
        let ambush = event == Some(crate::game::event::GAME_MODE) && near && (!enabled.is_empty() || b.calls.iter().any(|c| c.0 == START_COMBAT && c.1.is_some()));
        let by_player = matches!(params.and_then(|p| p.first()), Some(Arg::Ref(r)) if form(*r) == player);
        // Every actor it brings in starts disabled: a trigger that enables actors already
        // standing there sets off a scene, not an ambush.
        let starts_off = enabled.iter().all(|r| g.world.placed.get(*r).is_some_and(|p| p.initially_disabled()));
        let trigger = event == Some(crate::game::event::ON_TRIGGER_ENTER) && by_player && enabled.len() >= 2 && starts_off;
        f.core |= respawn || ambush || trigger;
        let on_trigger = matches!(event, Some(crate::game::event::ON_TRIGGER_ENTER | crate::game::event::ON_TRIGGER));
        f.perk_trigger |= on_trigger && by_player && b.calls.iter().any(|c| c.0 == HAS_PERK && c.1 == player);
        f.near |= event == Some(crate::game::event::GAME_MODE) && near;
    }
    // What a variable holds that it acts on must be known: one it never sets here, or sets to
    // anything else, may hold whoever walked in, or somebody of the story's.
    f.world_only &= on_vars.iter().all(|v| vars_known.get(v) == Some(&true));
    f
}

/// The scripts on placed references with a trigger block for the player that asks the
/// player's perks and name no story (the notes above).
fn find_coop_perk_triggers(g: &Game) -> BTreeSet<FormId> {
    let data = g.data;
    let days = data.by_edid("GameDaysPassed");
    let mut scripts: BTreeSet<FormId> = BTreeSet::new();
    for &r in data.scripted_by_cell.values().chain(data.template_scripted_by_cell.values()).flatten() {
        if let Some(s) = g.ref_script(r) {
            scripts.insert(s);
        }
    }
    scripts.into_iter().filter(|&s| data.enabled_script(s).is_some_and(|u| u.has_block(crate::game::event::ON_TRIGGER_ENTER) || u.has_block(crate::game::event::ON_TRIGGER))).filter(|&s| data.enabled_script(s).is_some_and(|u| {
        let f = encounter_facts(g, u, days);
        f.perk_trigger && !f.story
    })).collect()
}

/// What a co-op host shows or plays for one other player alone: a script run on that
/// player's behalf ([`Game::coop_acting`]) asked for it. The network side sends it to
/// that player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoopNotice {
    /// `ShowMessage` of a buttonless, non-box message without format arguments, for
    /// player `to` (its actor).
    Shown { to: FormId, message: FormId },
    /// `PlaySound` (not placed), for player `to`.
    Heard { to: FormId, sound: FormId, system: bool },
}

/// The forms the story's scripts name: every quest's script and stage results but those
/// of the quests in `except` (the encounters' own), and every dialogue line's result
/// scripts.
fn story_named(g: &Game, except: &BTreeSet<FormId>) -> BTreeSet<FormId> {
    let data = g.data;
    let forms = |c: &Compiled| -> Vec<FormId> { c.unit.refs.iter().filter_map(|s| if let RefSlot::Form(x) = s { Some(FormId(*x)) } else { None }).collect() };
    let mut out = BTreeSet::new();
    for def in data.quests.iter().filter(|(q, _)| !except.contains(*q)).map(|(_, d)| d) {
        if let Some(c) = def.script.and_then(|s| data.enabled_script(s)) {
            out.extend(forms(c));
        }
        for e in def.stages.values().flatten() {
            if let Some(u) = e.unit {
                out.extend(forms(data.unit(u)));
            }
        }
    }
    for info in data.infos.values() {
        for u in [info.begin, info.end].into_iter().flatten() {
            out.extend(forms(data.unit(u)));
        }
    }
    out
}

/// The scripts of the random encounters every player sets off (the module notes above):
/// the cores on placed references and their parts.
/// How near the host a guest must be for a script's move of the host to take it along
/// [design: about the distance the HUD's compass shows].
pub const STORY_NEAR: f32 = 2000.0;

fn find_coop_encounters(g: &Game) -> BTreeSet<FormId> {
    let data = g.data;
    let days = data.by_edid("GameDaysPassed");
    // Script → what holds it: placed references and quests.
    let mut holders: BTreeMap<FormId, Vec<FormId>> = BTreeMap::new();
    let mut on_refs: BTreeSet<FormId> = BTreeSet::new();
    for &r in data.scripted_by_cell.values().chain(data.template_scripted_by_cell.values()).flatten() {
        if let Some(s) = g.ref_script(r) {
            holders.entry(s).or_default().push(r);
            on_refs.insert(s);
        }
    }
    for (q, def) in &data.quests {
        if let Some(s) = def.script {
            holders.entry(s).or_default().push(*q);
        }
    }
    let facts: BTreeMap<FormId, EncounterFacts> = holders.keys().filter_map(|&s| Some((s, encounter_facts(g, data.enabled_script(s)?, days)))).collect();
    let own_quests = |s: &FormId| -> BTreeSet<FormId> { holders.get(s).into_iter().flatten().copied().filter(|h| data.quests.contains_key(h)).collect() };
    let candidates: BTreeSet<FormId> = facts.iter().filter(|(s, f)| f.core && !f.story && f.quests.is_subset(&own_quests(s))).map(|(s, _)| *s).collect();
    let candidate_quests: BTreeSet<FormId> = candidates.iter().flat_map(own_quests).collect();
    let named = story_named(g, &candidate_quests);
    let cores: BTreeSet<FormId> = candidates.into_iter().filter(|s| facts.get(s).is_some_and(|f| f.controls.is_disjoint(&named))).collect();
    let core_quests: BTreeSet<FormId> = cores.iter().flat_map(own_quests).collect();
    let core_holders: BTreeSet<FormId> = cores.iter().filter_map(|s| holders.get(s)).flatten().copied().collect();
    let controlled: BTreeSet<FormId> = cores.iter().filter_map(|s| facts.get(s)).flat_map(|f| f.controls.iter().copied()).collect();
    let mut out: BTreeSet<FormId> = cores.intersection(&on_refs).copied().collect();
    // Ambient creatures: a script on placed creatures only (ACRE), no story, that reacts to
    // the player's distance and names nothing the story names.
    let creature_script = |s: &FormId| holders.get(s).is_some_and(|h| !h.is_empty() && h.iter().all(|r| g.world.placed.get(*r).is_some_and(|p| &p.sig == b"ACRE")));
    for (s, f) in &facts {
        if f.near && !f.story && f.quests.is_empty() && f.controls.is_disjoint(&named) && creature_script(s) {
            out.insert(*s);
        }
    }
    for (s, f) in &facts {
        if cores.contains(s) || !on_refs.contains(s) || f.story || !f.quests.is_subset(&core_quests) {
            continue;
        }
        let controls_it = holders.get(s).is_some_and(|h| h.iter().any(|r| controlled.contains(r)));
        if !f.sets_on.is_disjoint(&core_holders) || !f.starts.is_disjoint(&core_holders) || controls_it {
            out.insert(*s);
        }
    }
    out
}

/// The story as the setup triggers' rule sees it ([`find_coop_shared_triggers`]).
struct Story {
    /// The quests a script may name and still be the world's.
    quests: BTreeSet<FormId>,
    /// What the story's own scripts name ([`story_named`]).
    named: BTreeSet<FormId>,
    /// That, and what any other script that tells the story names ([`Story::told_by`]): a
    /// variable of one of these may be what a quest waits for.
    told: BTreeSet<FormId>,
}

impl Story {
    fn new(g: &Game, quests: BTreeSet<FormId>) -> Story {
        let named = story_named(g, &quests);
        let mut story = Story { quests, told: BTreeSet::new(), named };
        let tell = g.data.units.iter().filter(|c| story.told_by(g, c));
        let told: BTreeSet<FormId> = tell.flat_map(|c| &c.unit.refs).filter_map(|s| if let RefSlot::Form(x) = s { Some(FormId(*x)) } else { None }).collect();
        story.told = &told | &story.named;
        story
    }

    /// Whether a script moves or reads the story: it calls one of [`STORY_CALLS`] or names a
    /// quest that is not one of [`Story::quests`].
    fn told_by(&self, g: &Game, c: &Compiled) -> bool {
        let mut calls = BTreeMap::new();
        crate::intro::calls(&c.program, &mut calls);
        STORY_CALLS.iter().any(|op| calls.contains_key(op)) || c.unit.refs.iter().any(|s| matches!(s, RefSlot::Form(x) if g.data.quests.contains_key(&FormId(*x)) && !self.quests.contains(&FormId(*x))))
    }

    /// Whether a package's result scripts tell the story.
    fn told_by_package(&self, g: &Game, p: &FormId) -> bool {
        g.data.packages.get(p).is_some_and(|units| units.iter().flatten().any(|&u| self.told_by(g, g.data.unit(u))))
    }

    /// The scripts that reach the story when they run: they tell it, act on somebody it
    /// names, or act on a reference whose script does.
    fn loud(&self, g: &Game, facts: &BTreeMap<FormId, EncounterFacts>) -> BTreeSet<FormId> {
        let mut loud: BTreeSet<FormId> = facts.iter().filter(|(_, f)| f.story || !f.quests.is_subset(&self.quests) || [&f.acts_on, &f.sets_on].into_iter().any(|r| !r.is_disjoint(&self.named))).map(|(s, _)| *s).collect();
        loop {
            let more: Vec<FormId> = facts
                .iter()
                .filter(|(s, f)| !loud.contains(*s) && f.acts_on.iter().chain(&f.sets_on).any(|r| g.ref_script(*r).is_some_and(|t| loud.contains(&t))))
                .map(|(s, _)| *s)
                .collect();
            if more.is_empty() {
                return loud;
            }
            loud.extend(more);
        }
    }
}

/// The placed references a trigger `t`'s script can reach: those it names, for any use; where
/// it asks for a linked reference, the ones linked from `t` and from those, on down the
/// chain; and the enable children of all of them and of `t`, which come and go with their parent.
fn trigger_reaches(g: &Game, t: FormId, f: &EncounterFacts) -> BTreeSet<FormId> {
    let mut out: BTreeSet<FormId> = f.refs.iter().copied().filter(|r| g.world.placed.get(*r).is_some()).collect();
    if f.linked {
        let mut from: Vec<FormId> = out.iter().copied().chain([t]).collect();
        while let Some(r) = from.pop() {
            from.extend(g.linked_ref(r).filter(|l| out.insert(*l)));
        }
    }
    let mut from: Vec<FormId> = out.iter().copied().chain([t]).collect();
    while let Some(r) = from.pop() {
        from.extend(g.world.placed.refs.enable_children(r).iter().copied().filter(|c| out.insert(*c)));
    }
    out
}

/// The placed triggers that only set the world up, which any player sets off (the notes
/// above, "triggers that only set the world up"): a trigger block's script that is
/// - **the world's**: [`EncounterFacts::world_only`];
/// - **no story's**: it names no quest, calls none of [`STORY_CALLS`], and gives nobody a
///   Dialogue package (a talk is the host's to have);
/// - **no loss**: every message it shows reaches the player who walked in
///   ([`message_reaches_a_guest`]);
/// - **the same one step on**: a reference it sets variables of has no script, or one that
///   passes these tests too;
///
/// and that reaches nothing of the story's ([`Story`]):
/// - no quest's or dialogue line's script names a reference it reaches ([`trigger_reaches`]);
/// - no script that tells the story names the trigger, or a reference it sets variables of;
/// - nobody it reaches has a script or a package that tells the story (an actor whose death a
///   quest counts), nor has a base it places, nor does a package it gives.
///
/// A random encounter's script ([`find_coop_encounters`]) may name the encounters' own quests,
/// where their scripts are the world's as well, and what those quests name is not the story's
/// to it. Where this cannot tell, the trigger is the host's own player's. Not a trigger that
/// asks the player's perks ([`find_coop_perk_triggers`]: each player's own).
fn find_coop_shared_triggers(g: &Game) -> BTreeSet<FormId> {
    use crate::game::event::{ON_TRIGGER, ON_TRIGGER_ENTER, ON_TRIGGER_LEAVE};
    let data = g.data;
    let days = data.by_edid("GameDaysPassed");
    let placed: BTreeMap<FormId, FormId> = data.scripted_by_cell.values().chain(data.template_scripted_by_cell.values()).flatten().filter_map(|&r| Some((r, g.ref_script(r)?))).collect();
    let facts: BTreeMap<FormId, EncounterFacts> = data.scripts.keys().filter_map(|&s| Some((s, encounter_facts(g, data.enabled_script(s)?, days)))).collect();
    // The encounters' own quests: the story to every other script, not to theirs.
    let encounters = g.coop_encounters();
    let world_quest = |q: &FormId| data.quests.get(q).and_then(|d| d.script).and_then(|s| facts.get(&s)).is_none_or(|f| f.world_only);
    let own_quests: BTreeSet<FormId> = facts.iter().filter(|(s, _)| encounters.contains(*s)).flat_map(|(_, f)| f.quests.iter().copied()).filter(world_quest).collect();
    let views = [BTreeSet::new(), own_quests].map(|quests| {
        let story = Story::new(g, quests);
        let loud = story.loud(g, &facts);
        (story, loud)
    });
    let view = |s: &FormId| &views[usize::from(encounters.contains(s))];
    let talk = |p: &FormId| g.package_def(p).is_some_and(|d| d.ty == crate::package::PackageType::Dialogue);
    let mut setup: BTreeSet<FormId> = facts
        .iter()
        .filter(|(s, f)| {
            let (story, loud) = view(s);
            let brings_story = |r: &FormId| {
                story.told_by_package(g, r)
                    || data.script_of_base(*r).is_some_and(|s| loud.contains(&s))
                    // A spawned actor has no placed reference to inspect below.
                    || (data.actors.contains_key(r) && data.base_package_list(*r, *r).iter().any(|p| story.told_by_package(g, p)))
            };
            f.world_only && !f.guest_misses && !loud.contains(*s) && !f.packages.iter().any(talk) && f.sets_on.is_disjoint(&story.told) && !f.refs.iter().any(brings_story)
        })
        .map(|(s, _)| *s)
        .collect();
    // A script that sets a variable for one that fails the tests fails them itself, and so
    // on back until none is left.
    loop {
        let fails = |s: &FormId| facts.get(s).is_some_and(|f| f.sets_on.iter().any(|r| g.ref_script(*r).is_some_and(|t| !setup.contains(&t))));
        let out: Vec<FormId> = setup.iter().copied().filter(fails).collect();
        if out.is_empty() {
            break;
        }
        for s in out {
            setup.remove(&s);
        }
    }
    let has_trigger = |s: FormId| data.enabled_script(s).is_some_and(|u| [ON_TRIGGER_ENTER, ON_TRIGGER, ON_TRIGGER_LEAVE].iter().any(|&b| u.has_block(b)));
    let actor = |r: FormId| g.world.placed.get(r).is_some_and(|p| &p.sig == b"ACHR" || &p.sig == b"ACRE");
    let storied = |r: &FormId, (story, loud): &(Story, BTreeSet<FormId>)| {
        story.named.contains(r) || g.ref_script(*r).is_some_and(|s| loud.contains(&s)) || (actor(*r) && g.package_list(*r).iter().any(|p| story.told_by_package(g, p)))
    };
    placed
        .into_iter()
        .filter(|(r, s)| setup.contains(s) && has_trigger(*s) && !view(s).0.told.contains(r) && !g.coop_perk_triggers().contains(s))
        .filter(|(r, s)| facts.get(s).is_some_and(|f| !trigger_reaches(g, *r, f).iter().any(|x| *x == FormId::PLAYER_REF || storied(x, view(s)))))
        .map(|(r, _)| r)
        .collect()
}

/// What a co-op guest's quest list shows: the host's active quest ([`Game::coop_host_quest`]).
#[derive(Debug, Clone, PartialEq)]
pub struct HostQuest {
    pub quest: FormId,
    /// Its objectives shown or done, by index: whether each is done.
    pub objectives: BTreeMap<i32, bool>,
    pub completed: bool,
    pub failed: bool,
}

/// Stages done a [`HostQuestState`] carries at most: the highest ones.
pub const HOST_STAGES_DONE: usize = 32;

/// The host's story as a co-op guest's world reads it ([`Game::coop_host_story`]).
///
/// A guest leaves the story to the host: its own game's quests stay where its save had
/// them (it never talks to the quest NPCs), so a door or activator whose script asks
/// the story found the guest's own quest instead of the host's: a gate whose OnActivate
/// opens only once a quest variable is set by talking to a guard, which the host did and
/// the guest never does, ran the script's other branch on the guest (the guard's
/// conversation, which no script starts with a guest), and the gate did nothing
/// [design].
///
/// - **What it holds.** Each quest the host's game has a state for (its stage, the
///   highest [`HOST_STAGES_DONE`] stages done, running, ended), every variable of the
///   quests' scripts, the variables of placed references that some script reads by name
///   (`SomeREF.var`) and the deaths of the actor bases scripts ask GetDeadCount of
///   ([`StoryReads`]), as the host's game has them now ([`Game::story_view`]). nvforever's
///   `coop` sends them; a guest's game keeps the newest of each here.
/// - **Who reads it.** A script on a placed reference (a door, an activator, a trigger:
///   [`InstKey::Ref`]): `Quest.var`, `OtherREF.var` (another reference's variable, not its
///   own), GetStage, GetStageDone, GetQuestRunning, GetQuestCompleted and GetDeadCount give
///   the host's when it sent that one [design]. The Silver Rush's door asks whether Simon
///   searched the player (`VFSSimonREF.simonsearched`), whether he is dead and the quest's
///   stage before it opens; the guest's own Simon had searched nobody, so the door started
///   his search conversation on the guest where the host's world was past it (#5178
///   [observed: co-op pilot, birds-of-a-feather]). The world's
///   references are the host's world's; a quest's own script (a mod's settings, the
///   guest's own story), a result script and a condition read the guest's own game, so
///   a guest's mod settings kept in quest variables stay its own [design].
/// - **A reference's own variable** is the guest's own copy, but for one case: the
///   OnActivate block of an object (not an actor) that the guest's player activates by hand
///   reads the host's, when the host sent that one (`Game::guest_hand_value`). A device
///   the host unlocked is unlocked for the guest who uses it: the Sink's Central
///   Intelligence Unit and light switches keep that in a variable of their own [observed:
///   OldWorldBlues.esm SCPT 0x0100F075, 0x0100F073, 0x0100F074], so a guest without the
///   holotape was told they were locked after the host had put it in. One the host has not
///   unlocked is locked, whatever the guest's own save has [design, #9917].
/// - Nothing is written into the guest's quests: its own game, and its saves, keep them
///   [design: `save::KeepSolo`]. Not saved.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostStory {
    /// Host-evaluated markers by quest and slot.
    pub targets: BTreeMap<(FormId, u32), crate::quest_targets::TargetCheck>,
    pub quests: BTreeMap<FormId, HostQuestState>,
    /// Script variables: (quest or placed reference, variable index) to value.
    pub vars: BTreeMap<(FormId, u16), fnv_script::vm::Value>,
    /// GetDeadCount: deaths by actor base.
    pub dead: BTreeMap<FormId, u32>,
}

/// GetDeadCount's opcode (`crate::functions` table).
const GET_DEAD_COUNT: u16 = 0x1054;

/// What the host's story carries besides its quests ([`HostStory`]), found once in every
/// compiled unit of the load order ([`GameData::story_reads`]): the variables of placed
/// references that a script reads by name (`SomeREF.var`), and the actor bases a script
/// asks GetDeadCount of. Classic expressions and calls are looked into; extended
/// expressions (`let`, `eval`) are not [design: few, and a mod's].
#[derive(Debug, Default)]
pub struct StoryReads {
    pub ref_vars: BTreeSet<(FormId, u16)>,
    pub dead: BTreeSet<FormId>,
}

/// [`StoryReads`] of the load order's units.
pub(crate) fn story_reads(data: &GameData) -> StoryReads {
    let mut out = StoryReads::default();
    for c in &data.units {
        let form = |r: RefIndex| match c.unit.slot(r) {
            Some(RefSlot::Form(f)) => Some(FormId(f)),
            _ => None,
        };
        let var = |v: &fnv_script::VarRef, out: &mut StoryReads| {
            if let (Some(r), VarSlot::Local { index, .. }) = (v.on, v.var) {
                if let Some(f) = form(r).filter(|f| !data.is_quest(*f)) {
                    out.ref_vars.insert((f, index));
                }
            }
        };
        let call = |call: &fnv_script::Call, out: &mut StoryReads| {
            if call.opcode == GET_DEAD_COUNT {
                if let Some(b) = call.args.first().and_then(|a| if let Arg::Ref(r) = a { form(*r) } else { None }) {
                    out.dead.insert(b);
                }
            }
            for a in &call.args {
                match a {
                    Arg::Var(v) => var(v, out),
                    Arg::FormatVars(vs) => vs.iter().for_each(|a| if let Arg::Var(v) = a { var(v, out) }),
                    _ => {}
                }
            }
        };
        let expr = |e: &Expr, out: &mut StoryReads| {
            for t in &e.0 {
                match t {
                    Token::Var { var: v } => var(v, out),
                    Token::Call { call: k } => call(k, out),
                    _ => {}
                }
            }
        };
        c.program.walk(&mut |s| match s {
            Stmt::Set { expr: e, .. } => expr(e, &mut out),
            Stmt::If { arms, .. } => arms.iter().for_each(|a| expr(&a.cond, &mut out)),
            Stmt::Unmatched { cond: Some(e), .. } => expr(e, &mut out),
            Stmt::Call { call: k } => call(k, &mut out),
            _ => {}
        });
    }
    out
}

/// One quest of the [`HostStory`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HostQuestState {
    /// GetStage.
    pub stage: i32,
    pub running: bool,
    /// Completed or failed (GetQuestCompleted).
    pub ended: bool,
    /// The highest stages done, at most [`HOST_STAGES_DONE`], in order.
    pub done: Vec<i32>,
    /// Failed (a Fail Quest stage, FailQuest); `ended` too.
    pub failed: bool,
    /// Its objectives shown or done, by index: whether each is done. A guest's quest list
    /// and objectives are the host's from these.
    pub objectives: BTreeMap<i32, bool>,
    /// When the host's quest list first showed it (the host's Pip-Boy's running count,
    /// larger is newer; 0: not yet), so a guest's list is in the host's order.
    pub seen: u64,
}

impl HostQuestState {
    /// GetStageDone: from the stages carried; a stage below the lowest carried, when some
    /// were left out, counts as done if it is not above the stage reached [hypothesis:
    /// close enough for a gate's check; the cap only bites on quests of more than
    /// [`HOST_STAGES_DONE`] stages].
    pub fn stage_done(&self, stage: i32) -> bool {
        if self.done.contains(&stage) {
            return true;
        }
        self.done.len() >= HOST_STAGES_DONE && self.done.first().is_some_and(|&low| stage < low)
    }
}

/// One of players 2–4 as saved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoopPlayer {
    /// The player's number, [`FIRST_COOP_SLOT`]..=[`MAX_PLAYERS`].
    pub slot: u8,
    /// The character's actor as the simulation keeps the player's: base form, cell,
    /// position and rotation, inventory (equipped items and their condition), the
    /// S.P.E.C.I.A.L. the world holds, scale, equip locks.
    pub actor: RefState,
    /// Heading and view pitch, degrees (the player's are in the save header's place).
    #[serde(default)]
    pub heading_deg: f32,
    #[serde(default)]
    pub pitch_deg: f32,
    /// Health and every other actor value (base, permanent and temporary modifiers,
    /// damage), dead, unconscious, factions, level: what `Game::extra` holds for the
    /// player's reference.
    #[serde(default, skip_serializing_if = "is_default_extra")]
    pub extra: RefExtra,
    /// Name, look and progression ([`Character`]).
    pub character: Character,
    /// Magic effects active on the character (aid items, abilities, worn enchantments,
    /// radiation and need stages' effects). `target` is written as the game's own player
    /// was when the effect was taken; it names this character, not that player.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<ActiveEffect>,
}

fn is_default_extra(e: &RefExtra) -> bool {
    *e == RefExtra::default()
}

/// What [`PlayerState`] holds that belongs to one character and not to the shared game:
/// who the character is and how it has grown. The fields have [`PlayerState`]'s names
/// and meanings. Left shared (in [`PlayerState`] only): map markers and fast travel (the markers a guest
/// found are carried by the engine's guest save, `nvf-play` `save::carry_found_markers`),
/// dialogue topics, reputation and crimes, factions the player is an enemy of,
/// challenges, achievements, casino winnings and bans, the controls scripts disabled,
/// hardcore, the character-generation flag, Pip-Boy display switches.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Character {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub female: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub look: Option<crate::chargen::Look>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub race: Option<FormId>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub level: Option<i32>,
    #[serde(default)]
    pub xp: f64,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub perks: BTreeMap<FormId, u8>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub perk_order: Vec<FormId>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty", default)]
    pub tag_skills: BTreeSet<u16>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub tag_slots: BTreeMap<u8, u16>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub skill_points: BTreeMap<u16, f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub need_stages: BTreeMap<u16, FormId>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub misc_stats: BTreeMap<u16, f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub dead_count: BTreeMap<FormId, u32>,
    /// Notes and holotapes the character carries in its Pip-Boy.
    #[serde(skip_serializing_if = "BTreeSet::is_empty", default)]
    pub notes: BTreeSet<FormId>,
    /// `PlayerState::note_order`.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub note_order: Vec<FormId>,
    #[serde(skip_serializing_if = "std::ops::Not::not", default)]
    pub power_armor: bool,
    #[serde(skip_serializing_if = "crate::caravan::CaravanState::is_empty", default)]
    pub caravan: crate::caravan::CaravanState,
    /// The character's stable ID and its claimed quest stages (`crate::coop_joint`):
    /// they travel with the character into its own save.
    #[serde(skip_serializing_if = "crate::game::is_zero_u64", default)]
    pub character_id: u64,
    #[serde(skip_serializing_if = "crate::coop_joint::ClaimLedger::is_empty", default)]
    pub claims: crate::coop_joint::ClaimLedger,
    /// Its quest progression sync and the questlines it sits out
    /// (`crate::coop_questlines::QuestSync`): they go with it to every host.
    #[serde(skip_serializing_if = "crate::coop_questlines::QuestSync::is_empty", default)]
    pub quest_sync: crate::coop_questlines::QuestSync,
    /// What it was paid of its hosts' awards (`crate::coop_rewards::CoopAwards`): with its XP.
    #[serde(skip_serializing_if = "crate::coop_rewards::CoopAwards::is_empty", default)]
    pub coop_awards: crate::coop_rewards::CoopAwards,
    /// What its hosts' quests lent it (`crate::coop_loans`): with its items.
    #[serde(skip_serializing_if = "crate::coop_loans::CoopLoans::is_empty", default)]
    pub coop_loans: crate::coop_loans::CoopLoans,
}

impl Character {
    /// The character part of the game's own player.
    pub fn of(p: &PlayerState) -> Character {
        Character {
            name: p.name.clone(),
            female: p.female,
            look: p.look.clone(),
            race: p.race,
            level: p.level,
            xp: p.xp,
            perks: p.perks.clone(),
            perk_order: p.perk_order.clone(),
            tag_skills: p.tag_skills.clone(),
            tag_slots: p.tag_slots.clone(),
            skill_points: p.skill_points.clone(),
            need_stages: p.need_stages.clone(),
            misc_stats: p.misc_stats.clone(),
            dead_count: p.dead_count.clone(),
            notes: p.notes.clone(),
            note_order: p.note_order.clone(),
            power_armor: p.power_armor,
            caravan: p.caravan.clone(),
            character_id: p.character_id,
            claims: p.claims.clone(),
            quest_sync: p.quest_sync.clone(),
            coop_awards: p.coop_awards.clone(),
            coop_loans: p.coop_loans.clone(),
        }
    }
}

impl Character {
    /// Put this character on the game's own player (the inverse of [`Character::of`]):
    /// the fields that are the character's; the rest of `p` (reputation, notes read,
    /// achievements and the like) stays as it is.
    pub fn put_on(&self, p: &mut PlayerState) {
        p.name = self.name.clone();
        p.female = self.female;
        p.look = self.look.clone();
        p.race = self.race;
        p.level = self.level;
        p.xp = self.xp;
        p.perks = self.perks.clone();
        p.perk_order = self.perk_order.clone();
        p.tag_skills = self.tag_skills.clone();
        p.tag_slots = self.tag_slots.clone();
        p.skill_points = self.skill_points.clone();
        p.need_stages = self.need_stages.clone();
        p.misc_stats = self.misc_stats.clone();
        p.dead_count = self.dead_count.clone();
        p.notes = self.notes.clone();
        p.note_order = self.note_order.clone();
        p.power_armor = self.power_armor;
        p.caravan = self.caravan.clone();
        p.character_id = self.character_id;
        p.claims = self.claims.clone();
        p.quest_sync = self.quest_sync.clone();
        p.coop_awards = self.coop_awards.clone();
        p.coop_loans = self.coop_loans.clone();
    }
}

impl crate::game::GameSnapshot {
    /// A co-op guest's save: this snapshot is the guest's own game as it was when it
    /// joined another player's world, and `now` is the game as it is in that world. The
    /// result is this game with the player's character as `now` has it (the actor's
    /// inventory, equipped items and S.P.E.C.I.A.L., health and every other actor value,
    /// level, XP, perks, skills, needs, statistics, notes, Caravan cards, the effects on
    /// the player, play time), and everything else as this one has it: the player's cell,
    /// position and rotation, the world, quests, globals and time. So a guest comes back
    /// to its own game where it left it, with what it gained.
    pub fn with_character_of(mut self, now: &crate::game::GameSnapshot) -> crate::game::GameSnapshot {
        let p = FormId::PLAYER_REF;
        if let Some(mut actor) = now.sim.refs.get(&p).cloned() {
            if let Some(old) = self.sim.refs.get(&p) {
                actor.cell = old.cell;
                actor.pos = old.pos;
                actor.rot = old.rot;
            }
            self.sim.refs.insert(p, actor);
        }
        // A dose used since joining may have replaced a coating or run out.
        self.player.weapon_poisons.clone_from(&now.player.weapon_poisons);
        match now.extra.get(&p) {
            Some(e) => {
                self.extra.insert(p, e.clone());
            }
            None => {
                self.extra.remove(&p);
            }
        }
        Character::of(&now.player).put_on(&mut self.player);
        // The checkpoints' records go with the inventory they were taken from:
        // a guest saved inside the Sierra Madre has its items back at the way out
        // (a solo load of that save keeps them held only with shared progression at that
        // quest state, `Game::coop_strip_kept_on_solo_load`, else gives them back; a real
        // leave from a host's game asks the same rule before its save: `Game::coop_check_out_on_leave`).
        self.coop_checked = now.coop_checked.clone();
        self.coop_pending_returns = now.coop_pending_returns.clone();
        self.coop_checkpoint_gear = now.coop_checkpoint_gear.clone();
        self.coop_checkpoint_lent = now.coop_checkpoint_lent.clone();
        self.coop_loan_stacks = now.coop_loan_stacks.clone();
        self.coop_checkpoint_handed = now.coop_checkpoint_handed.clone();
        // The player's effects as they are now, numbered after this game's own.
        self.effects.retain(|e| e.target != p);
        let mut next = self.next_effect.max(now.next_effect);
        for e in now.effects.iter().filter(|e| e.target == p) {
            let mut e = e.clone();
            e.id = next;
            next += 1;
            self.effects.push(e);
        }
        self.next_effect = next;
        self.time = self.time.max(now.time);
        self.sim.next_dynamic = self.sim.next_dynamic.max(now.sim.next_dynamic);
        self
    }
}

impl CoopPlayer {
    /// Player `slot` as a copy of the game's own player now (its actor, values, effects
    /// and character); `None` before the player's actor exists in the world.
    pub fn copy_of_player(g: &Game, slot: u8) -> Option<CoopPlayer> {
        let actor = g.world.peek(FormId::PLAYER_REF)?.clone();
        Some(CoopPlayer {
            slot,
            actor,
            heading_deg: 0.0,
            pitch_deg: 0.0,
            extra: g.extra.get(&FormId::PLAYER_REF).cloned().unwrap_or_default(),
            character: Character::of(&g.player),
            effects: g.effects.iter().filter(|e| e.target == FormId::PLAYER_REF).cloned().collect(),
        })
    }
}

/// Why a list of co-op players cannot be kept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoopError {
    #[error("co-op player slot {0}: slots are {FIRST_COOP_SLOT} to {MAX_PLAYERS}")]
    BadSlot(u8),
    #[error("co-op player slot {0} given twice")]
    Twice(u8),
}

/// Check a list of co-op players and put it in slot order.
pub fn checked(mut players: Vec<CoopPlayer>) -> Result<Vec<CoopPlayer>, CoopError> {
    players.sort_by_key(|p| p.slot);
    for (i, p) in players.iter().enumerate() {
        if !(FIRST_COOP_SLOT..=MAX_PLAYERS).contains(&p.slot) {
            return Err(CoopError::BadSlot(p.slot));
        }
        if i > 0 && players[i - 1].slot == p.slot {
            return Err(CoopError::Twice(p.slot));
        }
    }
    Ok(players)
}

/// Engine-only player puppets, by seat, on guests.
pub const PUPPET_BASE: u32 = 0xFE00_C000;
pub const PUPPET_COUNT: u32 = 0x100;

/// The local player, a host stand-in, or a guest's puppet.
pub fn is_player_actor(id: u32, stand_in: bool) -> bool {
    id == FormId::PLAYER_REF.0 || stand_in || (PUPPET_BASE..PUPPET_BASE + PUPPET_COUNT).contains(&id)
}

impl Game<'_> {
    /// On a guest: the host's quest view is `new` now (nvforever `coop`). The quest it
    /// showed before keeps its objectives, for that quest's page once it ended.
    pub fn coop_set_host_quest(&mut self, new: Option<HostQuest>) {
        if self.coop_host_quest == new {
            return;
        }
        if let Some(old) = self.coop_host_quest.take() {
            self.coop_host_objectives.insert(old.quest, old.objectives);
        }
        self.coop_host_quest = new;
    }

    /// On a guest: the host's `quest` ended, failed or completed. The guest's
    /// quest list shows it as done, as the host's own does ([`HostQuest`]). Whether this
    /// is news: a quest failed once is not told again; a completed quest that fails after
    /// is (a Fail Quest stage also reads as completed, `Game::set_stage`).
    pub fn coop_host_quest_ended(&mut self, quest: FormId, failed: bool) -> bool {
        match self.coop_host_ended.iter().position(|(q, _)| *q == quest) {
            Some(i) if self.coop_host_ended[i].1 || !failed => false,
            Some(i) => {
                self.coop_host_ended[i].1 = true;
                true
            }
            None => {
                self.coop_host_ended.push((quest, failed));
                true
            }
        }
    }

    /// The host's quest view and ended quests are forgotten: this game is no guest now.
    pub fn coop_forget_host_quests(&mut self) {
        self.guest_wrote.clear();
        self.guest_wrote_own.clear();
        self.guest_tool_wrote.clear();
        self.coop_host_quest = None;
        self.coop_host_ended.clear();
        self.coop_host_objectives.clear();
        self.coop_rewards_taken.clear();
        self.coop_rewards.choice = Default::default();
    }

    /// The host's: its story now, for the guests ([`HostStory`]): each quest with a state
    /// (running, ended or with a stage done) and every variable of the quests' scripts.
    pub fn story_view(&self) -> HostStory {
        let quests = self
            .quests
            .iter()
            .filter(|(_, s)| s.running || s.completed || s.failed || !s.stages_done.is_empty())
            .map(|(q, s)| {
                let skip = s.stages_done.len().saturating_sub(HOST_STAGES_DONE);
                let objectives = s.objectives.iter().filter(|(_, o)| o.displayed || o.completed).map(|(i, o)| (*i, o.completed)).collect();
                (*q, HostQuestState { stage: s.stage(), running: s.running, ended: s.completed || s.failed, done: s.stages_done.iter().skip(skip).copied().collect(), failed: s.failed, objectives, seen: 0 })
            })
            .collect();
        let vars = self
            .instances
            .iter()
            .filter_map(|(k, i)| match k {
                crate::game::InstKey::Quest { quest } => Some((*quest, i)),
                _ => None,
            })
            .flat_map(|(q, i)| i.vars.iter().map(move |(ix, v)| ((q, *ix), *v)))
            .collect::<BTreeMap<_, _>>();
        // Placed references' variables read by name elsewhere, and GetDeadCount's bases
        // ([`StoryReads`]): every one, 0 too, so a value going back to 0 reaches the guests.
        let reads = self.data.story_reads();
        let mut vars = vars;
        for &(r, ix) in &reads.ref_vars {
            if let Some((key @ crate::game::InstKey::Ref { .. }, _)) = self.instance_of(r) {
                vars.insert((r, ix), self.var(key, ix));
            }
        }
        let dead = reads.dead.iter().map(|b| (*b, self.dead_count(*b))).collect();
        HostStory { quests, vars, dead, ..HostStory::default() }
    }

    /// A guest's: the host's story for a script running as `inst`, when it reads the
    /// host's ([`HostStory`]: a guest's game, a placed reference's script, a quest weapon's
    /// (`crate::coop_quest_tools`), or anything while [`Game::reads_host`]).
    pub fn host_story(&self, inst: Option<crate::game::InstKey>) -> Option<&HostStory> {
        (self.coop_guest && (self.reads_host || matches!(inst, Some(crate::game::InstKey::Ref { .. })) || self.guest_tool(inst))).then_some(&self.coop_host_story)
    }

    /// A guest's: the host's value of variable `index` of `own`, for the script of `own`
    /// itself, while this game's player activates that reference by hand
    /// ([`Game::guest_hand_run`]). `None`: the guest's own value is read [design]:
    /// - outside such a run: its other blocks (GameMode, a trigger, a script's `Activate`)
    ///   work on what this game's own run left, so a flag that says "in use" on the host does
    ///   not run the guest's screen;
    /// - for an actor: what one keeps in its variables is between it and the player who
    ///   spoke to it (a key it gave once), and its talk has its own rules
    ///   (`crate::coop_party`);
    /// - for a variable the host did not send: only those another script reads by name are
    ///   ([`StoryReads`]);
    /// - where the script itself wrote it in this game, until the host's value is another
    ///   than it was at that write: a guest's own unlock or switch stays, and a later
    ///   change of the host's counts, for good ([`Game::coop_apply_story_pages`]).
    ///
    /// Else the host's counts, 0 too: the guest plays the host's world, so what only its own
    /// save had unlocked is locked here.
    pub(crate) fn guest_hand_value(&self, own: &crate::game::InstKey, index: u16) -> Option<fnv_script::vm::Value> {
        let run = self.guest_hand_run?;
        if *own != (crate::game::InstKey::Ref { reference: run }) || self.world.placed.get(run).is_none_or(|p| matches!(&p.sig, b"ACHR" | b"ACRE")) {
            return None;
        }
        let host = *self.host_story(Some(*own))?.vars.get(&(run, index))?;
        (self.guest_wrote_own.get(&(run, index)) != Some(&host)).then_some(host)
    }

    /// Apply the pages a guest heard this frame in order. A change ends the guest's
    /// own write even if the next page changes it back ([`Game::guest_hand_value`]).
    /// The engine supplies the page reader [design, #9917].
    pub fn coop_apply_story_pages<P>(&mut self, pages: impl IntoIterator<Item = P>, mut apply: impl FnMut(&mut Self, P)) {
        for page in pages {
            apply(self, page);
            let host = &self.coop_host_story.vars;
            self.guest_wrote_own.retain(|at, then| host.get(at).is_none_or(|now| now == then));
        }
    }

    /// Whether this game still has anything of a host's quests or story, for one that is no guest
    /// now to forget ([`Game::coop_forget_host_quests`]).
    pub fn coop_holds_host_story(&self) -> bool {
        self.coop_host_quest.is_some()
            || !self.coop_host_ended.is_empty()
            || self.coop_host_name.is_some()
            || !self.coop_rewards_taken.is_empty()
            || !self.guest_wrote.is_empty()
            || !self.guest_wrote_own.is_empty()
            || !self.guest_tool_wrote.is_empty()
            || self.coop_host_story != HostStory::default()
    }

    /// A guest's: the script of `own` is about to write its variable `index`. What the host's
    /// value is now is kept beside it ([`Game::guest_hand_value`]); with none heard yet, the
    /// value this game had before its first write, so a host whose first word is the same has
    /// changed nothing. Only the variables a host sends are kept.
    pub(crate) fn guest_writes_own(&mut self, own: &crate::game::InstKey, index: u16) {
        let crate::game::InstKey::Ref { reference } = *own else { return };
        if !self.coop_guest || !self.data.story_reads().ref_vars.contains(&(reference, index)) {
            return;
        }
        match self.coop_host_story.vars.get(&(reference, index)).copied() {
            Some(host) => {
                self.guest_wrote_own.insert((reference, index), host);
            }
            None => {
                let was = self.var(*own, index);
                self.guest_wrote_own.entry((reference, index)).or_insert(was);
            }
        }
    }

    /// Player `slot` (2–4), when the game has one.
    pub fn coop_player(&self, slot: u8) -> Option<&CoopPlayer> {
        self.coop.iter().find(|p| p.slot == slot)
    }

    /// Put in (or replace) the player of `p.slot`.
    pub fn set_coop_player(&mut self, p: CoopPlayer) -> Result<(), CoopError> {
        let mut all: Vec<CoopPlayer> = self.coop.iter().filter(|q| q.slot != p.slot).cloned().collect();
        all.push(p);
        self.coop = checked(all)?;
        Ok(())
    }

    /// Take player `slot` out of the game.
    pub fn remove_coop_player(&mut self, slot: u8) -> Option<CoopPlayer> {
        let i = self.coop.iter().position(|p| p.slot == slot)?;
        Some(self.coop.remove(i))
    }

    /// The lines a co-op guest may choose ([`Game::coop_guest`]), found once: those whose
    /// result scripts open the barter, repair or crafting menu, deal a game of Caravan or
    /// exchange a casino's chips (a cashier, `exchanges_chips`), a doctor's service lines
    /// ([`Game::coop_services`]), and those whose choices, or added topics, lead to one
    /// (`lines_leading_to`) [design: a guest trades, plays, repairs, crafts, is healed and
    /// buys or cashes in chips, and leaves the quests to the host]. Each runs in the guest's
    /// own game, on the guest's own inventory and character.
    pub fn guest_lines(&self) -> &BTreeSet<FormId> {
        self.guest_lines.get_or_init(|| guest_lines(self.data, &self.coop_services().lines))
    }

    /// A replication guest's own script started (`started`) or stopped quest `q`: a story
    /// quest it started runs its script here until it stops ([`Game::guest_own_quests`]).
    /// True when the set changed; nothing off a replication guest.
    pub fn guest_own_quest(&mut self, q: FormId, started: bool) -> bool {
        if !self.world_logic_off {
            return false;
        }
        if started {
            self.guest_own_quests.insert(q)
        } else {
            self.guest_own_quests.remove(&q)
        }
    }

    /// A guest: `actor`, dead in this game and alive in the host's world, stands up again
    /// here (nvforever `coop`), and its death is taken back while in the host's world
    /// ([`Game::coop_deaths_taken_back`]), so GetDeadCount reads as it does in the world
    /// being played: a guest whose own save had killed a quest's targets would otherwise
    /// see the host's quest objectives on them as done, as objectives conditioned on
    /// GetDeadCount of a base being 0 are [observed: FalloutNV.esm QUST conditions;
    /// design]. The count itself stays, for the guest's own game. A script's
    /// ResurrectActor keeps the count [hypothesis]. Every base the death counted under is
    /// taken back (`Game::dead_count_keys`: a leveled spawn's list and its pick, #7073),
    /// read before the actor stands up again.
    pub fn coop_revive(&mut self, actor: FormId) {
        for b in self.dead_count_keys(actor) {
            let counted = self.player.dead_count.get(&b).copied().unwrap_or(0);
            let back = self.coop_deaths_taken_back.entry(b).or_default();
            if *back < counted {
                *back += 1;
            }
        }
        self.resurrect(actor, false);
    }

    /// The deaths of `base` GetDeadCount reads: the player's count less those a co-op
    /// guest took back ([`Game::coop_revive`]).
    pub fn dead_count(&self, base: FormId) -> u32 {
        let counted = self.player.dead_count.get(&base).copied().unwrap_or(0);
        counted.saturating_sub(self.coop_deaths_taken_back.get(&base).copied().unwrap_or(0))
    }

    /// Whether a guest's conversation with `actor` would offer anything but a way out
    /// ([`Game::guest_offers`]). Without it the guest gets no Talk on that actor and no
    /// conversation opens. This does not suppress OnActivate [design, #7757].
    pub fn guest_can_talk(&mut self, actor: FormId) -> bool {
        let Some(greeting) = self.data.greeting else { return false };
        let choices = self.guest_opening(actor, greeting);
        choices.iter().any(|c| self.guest_offers(c))
    }

    /// An owned box is a stock fallback, not evidence that its owner trades.
    /// Dialogue can open a shop even when the actor sells no item categories.
    pub fn guest_barter_vendor(&mut self, actor: FormId) -> bool {
        use crate::services::*;
        let items = WEAPONS | ARMOR | ALCOHOL | BOOKS | FOOD | CHEMS | STIMPAKS | MISC;
        self.services(actor) & items != 0 || self.merchant_container(actor).is_some()
            || self.guest_menu(actor, SHOW_BARTER_MENU)
    }

    pub fn guest_repair_vendor(&mut self, actor: FormId) -> bool {
        self.services(actor) & crate::services::REPAIR != 0 || self.guest_menu(actor, SHOW_REPAIR_MENU)
    }

    /// Follow the speaker's choices and learned topics (e.g. Cliff's store).
    /// A doctor, cashier or Caravan line alone authorizes neither menu.
    fn guest_menu(&mut self, actor: FormId, opcode: u16) -> bool {
        let data = self.data;
        let opens = |def: &InfoDef| def.begin.into_iter().chain(def.end).any(|unit| {
            let mut calls = BTreeMap::new();
            crate::intro::calls(&data.unit(unit).program, &mut calls);
            calls.contains_key(&opcode)
        });
        // The guest may have different learned topics or player conditions. A menu
        // explicitly assigned to this speaker need not be in the host's choices.
        let base = crate::functions::base_of(self, actor);
        if self.guest_lines().iter().filter_map(|id| data.infos.get(id)).any(|def| {
            def.speaker.is_some_and(|s| s == actor || Some(s) == base) && opens(def)
        }) {
            return true;
        }
        let Some(greeting) = data.greeting else { return false };
        let mut pending = self.guest_opening(actor, greeting);
        let mut seen = BTreeSet::new();
        while let Some(choice) = pending.pop() {
            if !seen.insert(choice.info) || !self.guest_lines().contains(&choice.info) { continue; }
            let Some(def) = data.infos.get(&choice.info) else { continue };
            if opens(def) { return true; }
            for &topic in def.choices.iter().chain(&def.add_topics) {
                pending.extend(self.offer_topic(actor, topic));
            }
        }
        false
    }

    /// Whether `c` gives a guest something to do: not the game's GOODBYE and not a line of
    /// the speaker's own that only takes leave ([`only_takes_leave`]), which
    /// [`Game::guest_choices`] keeps as the way out.
    pub(crate) fn guest_offers(&self, c: &crate::dialogue::Choice) -> bool {
        let data = self.data;
        Some(c.topic) != data.goodbye && !data.infos.get(&c.info).is_some_and(|d| only_takes_leave(data, d))
    }

    /// What a guest's conversation with `actor` opens on: the choices of the line of
    /// `topic` (the greeting) the actor would say, the first it can say (no random draw),
    /// whose words the guest does not hear; with no such line, or one without choices, the
    /// choices `topic` offers by itself (the top-level topics). That is what a player
    /// alone gets ([`Game::build_choices`]: a line's own choices replace the top-level
    /// list): many vendors offer their trade only in their greeting's choices, and no
    /// top-level topic does [observed: FalloutNV.esm, Freeside vendors' greetings].
    /// Never both: a cashier whose greeting lists its own exchange and who also answers the
    /// casino cashiers' top-level exchange topics would offer each exchange twice
    /// [design].
    pub(crate) fn guest_opening(&mut self, actor: FormId, topic: FormId) -> Vec<crate::dialogue::Choice> {
        let data = self.data;
        let said = data.lines_tried(topic).iter().copied().find(|&i| self.can_say(actor, Some(FormId::PLAYER_REF), i));
        let Some(def) = said.and_then(|i| data.infos.get(&i)).filter(|d| !d.choices.is_empty()) else {
            return self.build_choices(actor, topic, &InfoDef::default());
        };
        let mut out = self.build_choices(actor, topic, def);
        // Goodbye last.
        let goodbye = data.goodbye;
        out.sort_by_key(|c| Some(c.topic) == goodbye);
        out
    }

    /// A guest's choices: only [`Game::guest_lines`], and Goodbye: the game's GOODBYE
    /// topic, or a line of the speaker's own that only takes leave ([`only_takes_leave`]),
    /// as a cashier of a casino outside the masters ends its talk with a topic of its own
    /// [design]. The game's GOODBYE is added only where the speaker offers no way out of
    /// its own.
    pub(crate) fn guest_choices(&mut self, actor: FormId, mut out: Vec<crate::dialogue::Choice>) -> Vec<crate::dialogue::Choice> {
        let data = self.data;
        let goodbye = data.goodbye;
        let lines = self.guest_lines();
        let leaves = |c: &crate::dialogue::Choice| Some(c.topic) == goodbye || data.infos.get(&c.info).is_some_and(|d| only_takes_leave(data, d));
        out.retain(|c| lines.contains(&c.info) || leaves(c));
        // The companion's own lines the host offers this guest (`crate::coop_companions`):
        // its hire line where the host's world has it available, its fire line when this
        // guest leads it. Said by the host, not here.
        if let Some(infos) = self.coop_view.offers.get(&actor).cloned() {
            let dv = self.dialogue_view();
            for info in infos {
                let Some(def) = dv
                    .info(&info)
                    .filter(|_| !out.iter().any(|c| c.info == info))
                else {
                    continue;
                };
                let Some(topic) = def.topic else { continue };
                out.push(crate::dialogue::Choice {
                    topic,
                    info,
                    chars: dv.choice_text(topic, info).chars().count(),
                    prompt: def.prompt.is_some(),
                    goodbye: self.ends_conversation(actor, topic, def),
                    darkened: false,
                    challenge: None,
                    dumb: false,
                });
            }
        }
        if let Some(bye) = goodbye.filter(|_| !out.iter().any(leaves)) {
            out.extend(self.offer_topic(actor, bye));
        }
        out
    }

    /// Whether `r` is another player's actor in a co-op game being played
    /// ([`Game::coop_actors`]).
    pub fn is_coop_actor(&self, r: FormId) -> bool {
        self.coop_actors.contains_key(&r)
    }

    pub(crate) fn living_players(&self) -> impl Iterator<Item = FormId> + '_ {
        std::iter::once(FormId::PLAYER_REF)
            .chain(self.coop_actors.keys().copied().filter(move |&r| self.present(r)))
            .filter(move |&r| !self.is_dead(r))
    }

    pub fn is_coop_player(&self, r: FormId) -> bool {
        is_player_actor(r.0, self.is_coop_actor(r))
    }

    pub fn is_coop_companion(&self, r: FormId) -> bool {
        if self.coop_guest {
            return self.coop_hit_companions.contains(&r);
        }
        self.is_teammate(r) || self.coop_led(r) || self.extra.get(&r)
            .filter(|e| !e.dead)
            .and_then(|e| self.package_def(&e.current_package?))
            .is_some_and(|d| {
                use crate::package::PackageType;
                matches!(d.ty, PackageType::Follow | PackageType::Accompany)
                    && self.package_target(r, d).is_some_and(|t| t != r && self.is_coop_player(t))
            })
    }

    /// The host uses its current roles; a guest uses the host's roster.
    pub fn coop_blocks_hit(&self, by: Option<FormId>, target: FormId) -> bool {
        self.coop_no_friendly_fire && self.coop_friendly_hit(by, target)
    }

    pub fn coop_friendly_hit(&self, by: Option<FormId>, target: FormId) -> bool {
        let Some(by) = by.filter(|&by| by != target) else { return false };
        let player = self.is_coop_player(by);
        let on_player = self.is_coop_player(target);
        (player && (on_player || self.is_coop_companion(target))) || (on_player && self.is_coop_companion(by))
    }

    /// `r`, or the player for another player's actor: whom the world's actors take it
    /// for in friendship and enmity [design: the players are one side].
    pub fn as_player(&self, r: FormId) -> FormId {
        if self.is_coop_actor(r) {
            FormId::PLAYER_REF
        } else {
            r
        }
    }

    /// Whether `event` on `r`'s own script is left to the host's world in a co-op
    /// guest's game: `r` is an NPC or creature placed in the world (ACHR, ACRE), not the
    /// player's teammate, and the block is not OnActivate (the guest's own use of it).
    /// The host's world runs its NPCs (a guest's actors' AI is off and they follow the
    /// host's, nvforever `coop`); their scripts' GameMode, OnDeath, OnHit and the rest
    /// run there, on the host's story. Run here as well they would act on the guest's own
    /// story: an NPC's GameMode that fails a quest when the NPC is dead before some stage
    /// would fail it in a guest's game that has not reached that stage when the host's
    /// fight kills the NPC [design].
    pub fn host_runs_script_of(&self, r: FormId, event: u16) -> bool {
        self.coop_guest
            && event != crate::game::event::ON_ACTIVATE
            && r != FormId::PLAYER_REF
            && self.world.placed.get(r).is_some_and(|p| &p.sig == b"ACHR" || &p.sig == b"ACRE")
            && !self.is_teammate(r)
    }

    /// The load order's random-encounter scripts (the notes before
    /// [`find_coop_encounters`]), found once.
    pub fn coop_encounters(&self) -> &BTreeSet<FormId> {
        self.coop_encounters.get_or_init(|| find_coop_encounters(self))
    }

    /// `r`'s script is one of the random encounters every player sets off
    /// ([`Game::coop_encounters`]), with other players in the game.
    pub fn coop_encounter(&self, r: FormId) -> bool {
        !self.coop_actors.is_empty() && self.ref_script(r).is_some_and(|s| self.coop_encounters().contains(&s))
    }

    /// Whether another player's hit or kill is the player's in `event`'s block of a world
    /// actor's own script, in the host's game with party mode on ([`PartyState::on`]):
    /// `OnHit player` and `OnDeath player` take it, as they do on a co-op encounter
    /// ([`Game::coop_encounter`]) [design]. Without party
    /// mode, or in a guest's game (whose world actors' scripts the host runs,
    /// [`Game::host_runs_script_of`]), nothing changes.
    ///
    /// [`PartyState::on`]: crate::coop_party::PartyState::on
    pub fn party_hit_counts(&self, event: u16) -> bool {
        use crate::game::event::{ON_DEATH, ON_HIT};
        !self.coop_guest && self.party.on && !self.coop_actors.is_empty() && matches!(event, ON_HIT | ON_DEATH)
    }

    /// The load order's triggers that ask the player's perks (the notes before
    /// [`find_coop_encounters`]), found once.
    pub fn coop_perk_triggers(&self) -> &BTreeSet<FormId> {
        self.coop_perk_triggers.get_or_init(|| find_coop_perk_triggers(self))
    }

    /// `r`'s script is a trigger any player sets off that asks the player's perks
    /// ([`Game::coop_perk_triggers`]) in a co-op game (a lobby hosted or joined, with or
    /// without another player in it yet; single player is as it was): each
    /// player has it once, the host's own too (its own `disable` is kept as "spent" so a
    /// player who joins later still gets it; [`Game::spend_perk_trigger`]).
    pub fn perk_trigger_script(&self, r: FormId) -> bool {
        (self.coop_game || !self.coop_actors.is_empty())
            && self.ref_script(r).is_some_and(|s| self.coop_perk_triggers().contains(&s))
    }

    /// `r`'s script is a trigger any player sets off that asks the player's perks
    /// ([`Game::coop_perk_triggers`]), with other players in the game.
    pub fn coop_perk_trigger(&self, r: FormId) -> bool {
        !self.coop_actors.is_empty() && self.ref_script(r).is_some_and(|s| self.coop_perk_triggers().contains(&s))
    }

    /// A runtime link edit can change the end of any trigger's chain.
    pub fn trigger_links_changed(&mut self) {
        self.coop_shared_triggers.take();
    }

    /// The load order's placed triggers that every player sets off as one side
    /// ([`find_coop_shared_triggers`]), found once.
    pub fn coop_shared_triggers(&self) -> &BTreeSet<FormId> {
        self.coop_shared_triggers.get_or_init(|| find_coop_shared_triggers(self))
    }

    /// `r` is a trigger every player sets off as one side ([`Game::coop_shared_triggers`]),
    /// with other players in the game.
    pub fn coop_shared_trigger(&self, r: FormId) -> bool {
        !self.coop_actors.is_empty() && self.coop_shared_triggers().contains(&r)
    }

    /// Whether `actor` can set off trigger `t`: any actor but another player's does.
    /// Another player's sets off a trigger that asks the player's perks, for itself
    /// ([`Game::coop_perk_trigger`]), and one that only sets the world up, a random
    /// encounter's among them, for all ([`Game::coop_shared_trigger`]) unless its volume is
    /// its model's (`from_model`: a trap, which that player's own game springs). Every other
    /// trigger waits for the host's own player.
    pub fn trigger_admits(&self, t: FormId, actor: FormId, from_model: bool) -> bool {
        !self.is_coop_actor(actor) || self.coop_perk_trigger(t) || (!from_model && self.coop_shared_trigger(t))
    }

    /// Whether a player other than `player` is among the (trigger, actor) pairs `inside`
    /// for `t`, a trigger the players set off as one side ([`Game::coop_shared_triggers`]):
    /// it ran for the first of them in and runs again for the last one out, so a host who
    /// comes to where a guest already stands does not set it off again [design].
    pub fn another_player_in<'p>(&self, t: FormId, player: FormId, inside: impl IntoIterator<Item = &'p (FormId, FormId)>) -> bool {
        inside.into_iter().any(|&(x, a)| x == t && a != player && self.is_coop_player(a)) && self.coop_shared_triggers().contains(&t)
    }

    /// Whether in `r`'s script "the player" is any of the players where it asks the
    /// player's distance or cell, or starts a fight with the player: a random encounter
    /// ([`Game::coop_encounter`]) or a trigger that every player sets off
    /// ([`Game::coop_shared_trigger`]).
    pub fn any_player_is_the_player(&self, r: FormId) -> bool {
        self.coop_encounter(r) || self.coop_shared_trigger(r)
    }

    /// A perk trigger's script (`Game::coop_trigger_run`) disables or deletes the trigger
    /// itself: it spends the trigger for the player it runs for, and the trigger stays for
    /// the others. Whether `r` was that trigger (and so is left as it is).
    pub fn spend_perk_trigger(&mut self, r: FormId) -> bool {
        match self.coop_trigger_run {
            Some((t, player)) if t == r => {
                self.coop_trigger_spent.insert((t, player));
                true
            }
            _ => false,
        }
    }

    /// Whether another player's character holds `perk` ([`Game::coop_player_perks`]; a player
    /// whose game has not told the host yet holds none).
    pub fn coop_has_perk(&self, player: FormId, perk: FormId) -> bool {
        self.coop_player_perks.get(&player).is_some_and(|p| p.contains(&perk))
    }

    /// Take a guest's perks (the forms it names that are perks of the load order) for its
    /// actor `player`. A forged or stale form changes nothing it should not: the host asks
    /// only about perks of its own data. Returns how many were kept.
    pub fn set_coop_perks(&mut self, player: FormId, perks: &[u32]) -> usize {
        if !self.is_coop_actor(player) {
            return 0;
        }
        let kept: BTreeSet<FormId> = perks.iter().map(|&p| FormId(p)).filter(|p| self.data.perks.contains_key(p)).collect();
        let n = kept.len();
        self.coop_player_perks.insert(player, kept);
        n
    }

    /// The messages and sounds for one other player alone that scripts asked for since
    /// the last call.
    pub fn take_coop_notices(&mut self) -> Vec<CoopNotice> {
        std::mem::take(&mut self.coop_notices)
    }

    /// A message a co-op host's script showed for this player (a guest's game): shown in
    /// the corner as `ShowMessage` shows one without buttons. A message with buttons or
    /// format codes is not the host's to show here (it needs the script's variables or
    /// the player's answer) and is left out.
    pub fn coop_notice_message(&mut self, m: FormId) -> bool {
        let Some(def) = self.data.messages.get(&m) else { return false };
        if !def.buttons.is_empty() || self.message_flags(m) & 1 != 0 || self.message_disabled(m) {
            return false;
        }
        let Some(text) = self.message_text(m).and_then(|t| crate::functions::misc::format_message(&t, &[])) else { return false };
        let (icon, seconds) = (def.icon, def.display_seconds);
        let text = self.expand_codes(&text);
        self.emit(crate::trace::EventKind::MessageShown { message: m, text: Some(text.clone()), buttons: Vec::new(), hidden: Vec::new() });
        let icon = match icon.and_then(|i| crate::live_reads::record_value(self, i, "ICON", "")) {
            Some(fnv_script::vm::XVal::Str(p)) => p,
            _ => String::new(),
        };
        (crate::ext_calls::EXTENDER.queue_corner_message)(self, &text, &icon, seconds.map_or(crate::ext_state::nvse_hud::CORNER_SECONDS, f64::from));
        true
    }

    /// Where `r` is: its cell's space (worldspace or interior) and position.
    pub fn space_pos(&self, r: FormId) -> Option<(FormId, [f32; 3])> {
        // A reference nothing has changed (a seated NPC on its furniture, one on its
        // package's spot) has no state of its own yet: it is where the plugin placed it.
        let (c, pos) = match self.world.peek(r) {
            Some(s) => (s.cell?, s.pos),
            None => {
                let p = self.world.placed.get(r)?;
                (p.cell?, p.pos)
            }
        };
        Some((self.world.placed.world_of(c).unwrap_or(c), pos))
    }

    /// The player nearest `t`, the host's own or another player's actor, and its
    /// distance (`None`: `t` is nowhere, or no player is in its space).
    pub fn nearest_player(&self, t: FormId) -> Option<(FormId, f32)> {
        let (space, at) = self.space_pos(t)?;
        std::iter::once(FormId::PLAYER_REF)
            .chain(self.coop_actors.keys().copied())
            .filter_map(|p| self.space_pos(p).filter(|(s, _)| *s == space).map(|(_, q)| (p, (0..3).map(|i| (q[i] - at[i]).powi(2)).sum::<f32>().sqrt())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// Whether (and why) `actor`, one of the host's actors that the host simulates away from every
    /// drawn place (`nvforever` `coop::far_combat`), starts a fight with the guest's actor
    /// `guest` standing `distance` units off [design, #6205]:
    /// - one that would attack the guest by the rules of [`Game::would_attack`]: the players
    ///   are one side there (a guest's actor is taken for the player), and the guest's own
    ///   grudges and the guest's own StartCombat count for it as the host's do;
    /// - one whose AI data gives an aggro radius that it attacks within half of, without
    ///   warning (`crate::aggro`), unless it is the guest's ally or friend, its package
    ///   allows no such behaviour, or it is down, restrained or a teammate.
    ///
    /// An Unaggressive creature with neither (a perched bird, a grazing herd) never starts a
    /// fight with a guest on its own. Before this only the host's own relations were asked
    /// (`would_attack` towards the host's player), so what a guest had done to a creature out
    /// here (a grudge from its hit) was not read.
    pub fn far_fight_starts(&mut self, actor: FormId, guest: FormId, distance: f32) -> Option<String> {
        if !self.is_coop_actor(guest) || self.is_dead(actor) {
            return None;
        }
        if self.would_attack(actor, guest) {
            return Some(self.combat_reason(actor, guest));
        }
        let out = self.has_teammate_flag(actor)
            || self.extra.get(&actor).is_some_and(|e| e.dead || e.out_cold() || e.restrained);
        let radius = self.aggro_radius(actor)?;
        (!out
            && f64::from(distance) <= radius * crate::aggro::AGGRO_ATTACK_SHARE
            && !matches!(self.reaction_to(actor, guest), crate::provocation::ALLY | crate::provocation::FRIEND)
            && self.package_allows_aggro(actor))
        .then(|| format!("it is {distance:.0} units from the guest, inside half its aggro radius of {radius:.0}: it attacks without a warning"))
    }

    /// The distance from `t` to the nearest player ([`Game::nearest_player`]).
    pub fn nearest_player_distance(&self, t: FormId) -> Option<f32> {
        self.nearest_player(t).map(|(_, d)| d)
    }

    /// A co-op guest without Party mode: a script of this game asked `actor` (or the actor
    /// that speaks for it) to talk to this player in the last [`HOST_TALK_HOLD`] game
    /// seconds and was refused, the talk being the host's ([`Game::coop_host_talks`]). E on it
    /// says to wait for the host instead of nothing (#7518) [design].
    pub fn host_holds_talk(&self, actor: FormId) -> bool {
        let actor = self.talker(actor).0;
        self.coop_guest && !self.party.remote && self.coop_host_talks.get(&actor).is_some_and(|&at| (self.time - at).abs() <= HOST_TALK_HOLD)
    }

    /// Whether `is_in` holds for any player, the host's own or another player's actor.
    pub fn any_player(&self, mut is_in: impl FnMut(&Self, FormId) -> bool) -> bool {
        std::iter::once(FormId::PLAYER_REF).chain(self.coop_actors.keys().copied()).collect::<Vec<_>>().into_iter().any(|p| is_in(self, p))
    }

    /// Co-op: `actor` (or the actor that speaks for it) is in a conversation with another
    /// player ([`Game::coop_talking`] holds it, this game's own conversation does not): it
    /// waits until that talk ends [design: if a player is talking to an NPC, someone else
    /// has to wait to talk to them too].
    pub fn in_another_players_talk(&self, actor: FormId) -> bool {
        let actor = self.talker(actor).0;
        let own = self.dialogue.as_ref().map(|c| self.talker(c.actor).0);
        own != Some(actor) && self.coop_talking.iter().any(|t| self.talker(*t).0 == actor)
    }

    /// What scripts put on the player that it still wears ([`Game::script_worn`]), with
    /// whether locked on: a co-op host's story gear, for the guests to wear too.
    pub fn story_gear(&self) -> Vec<(FormId, bool)> {
        self.story_gear_in(&self.world)
    }

    /// [`Game::story_gear`] with the player as it is in `world`: the engine's played world,
    /// which this game holds only while its scripts run.
    pub fn story_gear_in(&self, world: &fnv_sim::World<'_>) -> Vec<(FormId, bool)> {
        let worn = |item: FormId| world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.is_equipped(item));
        self.script_worn.iter().filter(|(item, _)| worn(**item)).map(|(item, locked)| (*item, *locked)).collect()
    }

    /// A co-op guest wears what the host's story put on the host's player (`host`, the
    /// host's [`Game::story_gear`]), and takes off what it no longer wears: a DLC start
    /// dresses every player alike (Dead Money's collar and jumpsuit,
    /// QUST 0x01000FBF stage 5; Old World Blues' patient gown, QUST 0x03002FCB stage 10)
    /// [observed: the ESM's script records, fnvtool script decompile; design]. An item the
    /// player lacks is added (as AddItem gives it, 99.9% health); a locked one is locked
    /// on here too. Taken off, an added item is taken away again, so nothing the host's
    /// story gave stays with the guest ([`Game::coop_story_gear`]). An item the guest
    /// already wears is its own and is left as it is, on and off ([`Game::coop_story_kept`]).
    /// `host` empty takes everything off (the guest left). Returns the items put on and
    /// taken off.
    pub fn follow_story_gear(&mut self, host: &[(FormId, bool)]) -> (Vec<FormId>, Vec<FormId>) {
        let me = FormId::PLAYER_REF;
        // An add-on checkpoint's gear only while this player's items are in it.
        let host: Vec<(FormId, bool)> = host.iter().copied().filter(|&(item, _)| self.coop_checkpoint_of(item) != CheckpointGear::Out).collect();
        let host = &host[..];
        let mut on = Vec::new();
        let wears = |g: &Self, item: FormId| g.world.peek(me).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.is_equipped(item));
        for &(item, locked) in host {
            if self.coop_story_gear.contains_key(&item) || self.coop_story_kept.contains(&item) {
                continue;
            }
            // Worn already (the guest's own Pip-Boy): its own, nothing to put on and
            // nothing to take off later.
            if wears(self, item) {
                self.coop_story_kept.insert(item);
                continue;
            }
            let had = self.world.item_count(me, item).unwrap_or(0) > 0;
            if !had && self.world.add_item_at_condition(me, item, 1, Some(0.999)).is_err() {
                continue;
            }
            let _ = self.world.lock_equip(me, item, None);
            if self.world.equip(me, item).is_ok() {
                if locked {
                    let _ = self.world.lock_equip(me, item, Some(fnv_sim::world::EquipLock::NoUnequip));
                }
                on.push(item);
            }
            self.coop_story_gear.insert(item, !had);
        }
        // The guest's own copy of an add-on checkpoint's gear the host's story took off
        // inside it goes too: NVDLC01MQ03 stage 100 takes the player's collar, whoever's
        // it is (design: guest B kept its own collar from its save).
        let dropped: Vec<FormId> = self.coop_story_kept.iter().copied().filter(|i| !host.iter().any(|(h, _)| h == i)).collect();
        for item in dropped {
            self.coop_story_kept.remove(&item);
            if matches!(self.coop_checkpoint_of(item), CheckpointGear::In(_)) {
                let _ = self.world.lock_equip(me, item, None);
                let _ = self.world.unequip(me, item);
                let _ = self.world.remove_item(me, item, 1);
                tracing::info!("co-op: {} taken from this player: the host's story took its own off inside the checkpoint", self.data.name(item));
            }
        }
        let gone: Vec<FormId> = self.coop_story_gear.keys().copied().filter(|i| !host.iter().any(|(h, _)| h == i)).collect();
        for &item in &gone {
            let added = self.coop_story_gear.remove(&item).unwrap_or(false);
            // An add-on checkpoint's gear the host's story took off inside it (Dead
            // Money's collar, NVDLC01MQ03 stage 100) goes from this player too.
            let mut checkpoint = false;
            for held in self.coop_checkpoint_gear.values_mut() {
                if let Some(i) = held.iter().position(|(h, _)| *h == item) {
                    held.remove(i);
                    checkpoint = true;
                }
            }
            let _ = self.world.lock_equip(me, item, None);
            let _ = self.world.unequip(me, item);
            if added || checkpoint {
                let _ = self.world.remove_item(me, item, 1);
            }
        }
        if !on.is_empty() || !gone.is_empty() {
            self.sync_actor_effects(me);
        }
        (on, gone)
    }

    /// Whether [`Game::coop_wear_hand_outs`] has anything to do.
    pub fn coop_hand_outs_wait(&self) -> bool {
        !self.coop_hand_outs_new.is_empty() || !self.coop_hand_outs_locked.is_empty() || (!self.coop_gear_checked && !self.coop_checkpoint_gear.is_empty())
    }

    /// A co-op guest equips the hand-outs it just took that a script also equipped on the
    /// host's player, locked on where the host's is (Dead Money's collar, QUST 0x01000FBF
    /// stage 5 [observed: DeadMoney.esm, fnvtool script decompile, 2026-12-24]).
    /// `host` is the host's [`Game::story_gear`], heard
    /// again and again. Only a hand-out this guest took counts: what it refused or had already
    /// is left alone. A locked one comes off here once the host's script has taken it off
    /// there. A strip the guest keeps for its own way out keeps its lock too, until the
    /// current host's story also reaches the strip [design].
    pub fn coop_wear_hand_outs(&mut self, host: &[(FormId, bool)]) {
        self.coop_wear_hand_outs_in_scene(host, true);
    }

    /// A full wire list may omit a worn item. Only a complete list proves absence.
    pub fn coop_wear_hand_outs_in_scene(&mut self, host: &[(FormId, bool)], complete: bool) {
        self.coop_wear_hand_outs_in_run(host, complete, |_| true);
    }

    /// Only quests heard since the host's last load can put a kept strip under its control.
    pub fn coop_wear_hand_outs_in_run(&mut self, host: &[(FormId, bool)], complete: bool, heard: impl Fn(FormId) -> bool) {
        use crate::functions::{items, Args, Ctx};
        use fnv_script::vm::{ArgValue, Value};
        use fnv_sim::world::EquipLock;
        let me = FormId::PLAYER_REF;
        let now = self.time;
        self.coop_hand_outs_new.retain(|_, at| (now - *at).abs() <= HAND_OUT_WORN_WAIT);
        let gear: BTreeSet<FormId> = self.coop_checkpoint_gear.values().flatten().map(|(item, _)| *item).collect();
        // Older hosts send an empty worn list even when the collar is still on.
        let first = !self.coop_gear_checked && !self.coop_skip_weapon_checks
            && (gear.iter().any(|&item| self.world.equip_lock(me, item) == Some(EquipLock::NoUnequip))
                || host.iter().any(|(item, locked)| *locked && gear.contains(item)));
        if first {
            self.coop_gear_checked = true;
            // A loaded lock may already be absent from the host's first scene.
            for &item in &gear {
                if self.world.equip_lock(me, item) == Some(EquipLock::NoUnequip) {
                    self.coop_hand_outs_locked.insert(item, now);
                } else if host.contains(&(item, true)) && self.world.item_count(me, item).unwrap_or(0) > 0 {
                    self.coop_hand_outs_new.insert(item, now);
                }
            }
        }
        let ctx = Ctx { unit: "co-op: worn hand-out".into(), opcode: 0, on: Some(me), self_ref: None, action_ref: None, quest: None, inst: None, in_condition: false };
        for &(item, locked) in host {
            if let Some(at) = self.coop_hand_outs_locked.get_mut(&item) {
                *at = now;
                if !locked && !self.coop_own_strip_lock(item, &heard) {
                    // The host may have taken it off and put it back on between samples.
                    if self.world.equip_lock(me, item) == Some(EquipLock::NoUnequip) {
                        if let Err(e) = self.world.lock_equip(me, item, None) {
                            tracing::warn!("co-op: could not unlock the worn hand-out {item}: {e}");
                            continue;
                        }
                        if let Some(flag) = self.script_worn.get_mut(&item) {
                            *flag = false;
                        }
                    }
                    self.coop_hand_outs_locked.remove(&item);
                    self.coop_story.locked.remove(&item);
                }
            }
            if self.coop_hand_outs_new.remove(&item).is_none() {
                continue;
            }
            let args = [ArgValue::Value(Value::Ref(item.0)), ArgValue::Value(Value::Num(if locked { 1.0 } else { 0.0 }))];
            if let Err(e) = items::equip_item(self, &ctx, &Args(&args)) {
                tracing::warn!("co-op: the hand-out {} could not be put on as on the host: {e}", self.data.name(item));
                continue;
            }
            let on = self.world.peek(me).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.is_equipped(item));
            let held = on && self.world.equip_lock(me, item) == Some(EquipLock::NoUnequip);
            tracing::info!("co-op: the hand-out {} {}", self.data.name(item), if held { "is locked on this player, as on the host's" } else if on { "is put on this player, as on the host's" } else { "could not be put on this player" });
            if held {
                self.coop_hand_outs_locked.insert(item, now);
                if !self.coop_checkpoint_gear.values().flatten().any(|(gear, _)| *gear == item) {
                    self.coop_story.locked.insert(item);
                }
            }
        }
        if first {
            self.coop_log_gear(&gear);
        }
        if !complete {
            for at in self.coop_hand_outs_locked.values_mut() {
                *at = now;
            }
            return;
        }
        let gone: Vec<FormId> = self.coop_hand_outs_locked.iter().filter(|(_, at)| (now - **at).abs() > HAND_OUT_GONE).map(|(item, _)| *item).collect();
        for item in gone {
            // An empty scene can arrive before the story, or from a host that never
            // reached the bunker. Neither can release this guest's own checkpoint gear.
            if self.coop_own_strip_lock(item, &heard) {
                self.coop_hand_outs_locked.insert(item, now);
                continue;
            }
            if self.world.equip_lock(me, item) == Some(EquipLock::NoUnequip) {
                if let Err(e) = items::unequip_item(self, &ctx, &Args(&[ArgValue::Value(Value::Ref(item.0))])) {
                    tracing::warn!("co-op: the hand-out {} could not be taken off: {e}", self.data.name(item));
                }
                // A script veto returns success. Keep the retry and save cleanup while locked.
                if self.world.equip_lock(me, item) == Some(EquipLock::NoUnequip) {
                    continue;
                }
                tracing::info!("co-op: the hand-out {} comes off: the host's story took its own off", self.data.name(item));
            }
            self.coop_hand_outs_locked.remove(&item);
            self.coop_story.locked.remove(&item);
        }
    }

    /// Whether `item` is the bunker gear of a strip this guest keeps for its own way out,
    /// and the current host's story has not reached the strip or the way out.
    fn coop_own_strip_lock(&self, item: FormId, heard: impl Fn(FormId) -> bool) -> bool {
        let bunker_gear = self.coop_dead_money_hold().and_then(|c| self.coop_checkpoint_gear.get(&c));
        bunker_gear.is_some_and(|items| items.iter().any(|&(id, _)| id == item))
            && self.coop_strip_kept_on_leave()
            && self.coop_host_strip_stages(heard) == (false, false)
    }

    /// Whether `actor` is a story NPC: one with a line of a story quest not yet completed
    /// or failed, or a line whose scripts set a stage of (or start) one ([`story_quest`]).
    /// Its speakers are found once, by the line's fixed speaker or its own GetIsID
    /// condition, as the coverage report finds them.
    pub fn story_npc(&mut self, actor: FormId) -> bool {
        let data = self.data;
        let base = crate::functions::base_of(self, actor);
        let speakers = self.story_speakers.get_or_insert_with(|| story_speakers(data));
        let quests: Vec<FormId> = [Some(actor), base].into_iter().flatten().filter_map(|k| speakers.get(&k)).flatten().copied().collect();
        quests.into_iter().any(|q| !self.quests.get(&q).is_some_and(|s| s.completed || s.failed))
    }

    /// The other players not within [`STORY_NEAR`] units of `actor` in its space.
    pub fn players_far_from(&self, actor: FormId) -> Vec<FormId> {
        let Some((space, at)) = self.space_pos(actor) else { return Vec::new() };
        self.coop_actors
            .keys()
            .copied()
            .filter(|p| !self.space_pos(*p).is_some_and(|(s, q)| s == space && (0..3).map(|i| (q[i] - at[i]).powi(2)).sum::<f32>() <= STORY_NEAR * STORY_NEAR))
            .collect()
    }

    /// A co-op host's talk with a story NPC waits until every other player is near it
    /// [design: the host could not talk to important NPCs when
    /// guests were too far; story NPCs, within sight]: true while one is not, with the
    /// wait put in [`Game::coop_story_wait`] for the host's screen and the far players'
    /// prompts. Asked when the host's player starts a conversation and when an NPC's
    /// Dialogue package or Find would greet it (`fnv_ai`: with Party mode on, any NPC's
    /// greet, [`Game::story_gate_npc`]); a script's StartConversation is
    /// not held (its scene goes on). No gate for a guest's game or a game alone; never a
    /// choice for the host [design: the host never has to choose to
    /// wait].
    pub fn story_gate(&mut self, actor: FormId) -> bool {
        self.story_hold(actor, false)
    }

    /// [`Game::story_gate`] for an NPC's own force greet or Say To line (`fnv_ai`): held
    /// the same way, but the hold is shown on the screens only for its first
    /// [`NPC_WAIT_SHOWN`] seconds. The NPC's package asks again every update for as long
    /// as a guest is away, so a banner would stay up through the host's normal play
    /// [design: "WAITING FOR PLAYERS..." on the Strip while the host played,
    /// "it reads as a stuck co-op message"; a Strip Securitron's greet held for 16 s
    /// while the guest stayed in Freeside].
    pub fn story_gate_npc(&mut self, actor: FormId) -> bool {
        self.story_hold(actor, true)
    }

    /// The story hold the screens show now, with the players still not near its NPC: the
    /// story NPC and its far players' actors, for the host's guests to be offered a
    /// teleport (`nvf_coop::net::SceneView::waiting`). Not cut off by [`StoryWait::shown`]:
    /// that only hides the host's own banner, while the guests stay offered the teleport for
    /// as long as the NPC's greet keeps asking. Empty once the host's last ask is
    /// older than [`STORY_WAIT_LIVE`] (a host that walked away), or every player is near
    /// it. The far players are measured again here, all of them, not only those far when
    /// it was asked: one that walked off since holds the host's talk as much (the gate
    /// measures every player, `Game::story_hold`). Measures in the game's world, so asked
    /// with it in place.
    pub fn story_wait_live(&self) -> Option<(FormId, Vec<FormId>)> {
        let w = self.coop_story_wait.as_ref().filter(|w| !self.coop_guest && self.time - w.at <= STORY_WAIT_LIVE)?;
        let far = self.players_far_from(w.actor);
        (!far.is_empty()).then_some((w.actor, far))
    }

    /// Whether a story script's DisablePlayerControls holds the host's movement: the host
    /// can go neither to the far players nor away from the talk that waits for them. A
    /// plugin's own Alt lock (a mod's menu or travel) is not counted [design, #9673].
    pub fn story_script_holds(&self) -> bool {
        self.player.controls_disabled[0] && self.story_locked[0]
    }

    /// Of the `far` players, those a held talk waits for: all of them, but while a story
    /// script holds the host ([`Game::story_script_holds`]) one that is down
    /// counts for [`DOWN_WAIT`] seconds only. It cannot come, and the host can neither
    /// revive it nor leave [design, #9673]. How long is counted over the asks; a break of
    /// [`STORY_WAIT_LIVE`] in them starts it anew. One whose game is not in this world
    /// ([`Game::coop_away`], on its character picker) does not count while the host is held:
    /// it cannot come until it has picked, which has no limit [design, #10895]. One behind a
    /// loading screen is on its way, and one out of touch is back or out of the lobby within
    /// `nvf_coop::net::GRACE`: both are waited for.
    fn waited_for(&mut self, far: Vec<FormId>) -> Vec<FormId> {
        let (now, held) = (self.time, self.story_script_holds());
        let down: BTreeSet<FormId> = far.iter().copied().filter(|&p| held && self.is_dead(p)).collect();
        self.coop_story_down.retain(|p, (_, last)| down.contains(p) && (0.0..=STORY_WAIT_LIVE).contains(&(now - *last)));
        for &p in &down {
            self.coop_story_down.entry(p).or_insert((now, now)).1 = now;
        }
        far.into_iter().filter(|p| !(held && self.coop_away.contains(p))).filter(|p| self.coop_story_down.get(p).is_none_or(|(since, _)| now - since < DOWN_WAIT)).collect()
    }

    fn story_hold(&mut self, actor: FormId, by_npc: bool) -> bool {
        if self.coop_guest || self.coop_actors.is_empty() {
            self.coop_story_wait = None;
            return false;
        }
        let (actor, _) = self.talker(actor);
        let far = self.players_far_from(actor);
        let far = self.waited_for(far);
        // Party mode: every quest is the party's, so an NPC's own greet of the host (a
        // scripted scene: Vulpes's at Nipton, Ramos's in Hidden Valley) waits for every
        // player too, not only a main quest NPC's [design, 2026-12-11: with Party
        // mode on, guests must be part of scripted conversations]. The host's own try to
        // talk still waits only for a story NPC.
        let held_for = (by_npc && self.party.on) || self.story_npc(actor);
        if far.is_empty() || !held_for {
            if self.coop_story_wait.as_ref().is_some_and(|w| w.actor == actor) {
                self.coop_story_wait = None;
            }
            return false;
        }
        // The same hold asked again keeps its start; the host's own try shows it again.
        let since = match &self.coop_story_wait {
            Some(w) if w.actor == actor && self.time - w.at <= NPC_WAIT_SHOWN && (by_npc || !w.by_npc) => w.since,
            _ => self.time,
        };
        let by_npc = by_npc && self.coop_story_wait.as_ref().is_none_or(|w| w.actor != actor || w.by_npc || self.time - w.at > NPC_WAIT_SHOWN);
        self.coop_story_wait = Some(StoryWait { actor, far, at: self.time, since, by_npc });
        true
    }
}

/// A co-op host's talk held for the other players ([`Game::story_gate`]).
#[derive(Debug, Clone, PartialEq)]
pub struct StoryWait {
    /// The story NPC.
    pub actor: FormId,
    /// The other players' actors that are not near it.
    pub far: Vec<FormId>,
    /// When the talk was last asked for ([`Game::time`]).
    pub at: f64,
    /// When this hold began ([`Game::time`]): asked again without a break, it keeps it.
    pub since: f64,
    /// Asked by the NPC's own greet, not the host's try to talk
    /// ([`Game::story_gate_npc`]).
    pub by_npc: bool,
}

/// How long (game seconds) after the host last asked to talk a hold still offers the far
/// guests a teleport [design: a host that walked away from the NPC stops the offer; an
/// NPC's greet asks again every update, so it lasts while it does].
pub const STORY_WAIT_LIVE: f64 = 20.0;

/// How long (game seconds) a talk in a story scene that holds the host waits for a far
/// player that is down [design, #9673: time for one that is just getting up; a respawn
/// takes 60 s by default].
pub const DOWN_WAIT: f64 = 15.0;

/// How long (game seconds) a hold an NPC's greet asked for shows on the screens
/// ([`Game::story_gate_npc`]) [design: long enough to read the banner once].
pub const NPC_WAIT_SHOWN: f64 = 6.0;

impl StoryWait {
    /// Whether the screens show this hold at `now` ([`NPC_WAIT_SHOWN`]): always for the
    /// host's own try to talk, only at first for an NPC's greet.
    pub fn shown(&self, now: f64) -> bool {
        !self.by_npc || now - self.since < NPC_WAIT_SHOWN
    }
}

/// A story quest: the main quest's (by its Editor ID prefixes in FalloutNV.esm, as the
/// coverage report ranks them) or a DLC's main quest (NVDLC01MQ… to NVDLC04MQ…)
/// [observed: the Editor IDs of the four story add-ons' main quests].
pub(crate) fn story_quest(data: &GameData, q: FormId) -> bool {
    let Some(e) = data.edid_of.get(&q) else { return false };
    let e = e.to_ascii_lowercase();
    let plugin = data.load_order.get((q.0 >> 24) as usize).map(|p| p.to_ascii_lowercase()).unwrap_or_default();
    (plugin == "falloutnv.esm" && crate::coverage::MAIN_PREFIXES.iter().any(|p| e.starts_with(p))) || dlc_main_quest(&e)
}

/// NVDLC0nMQ…: an add-on's main quest.
fn dlc_main_quest(edid: &str) -> bool {
    edid.len() > 9 && edid.starts_with("nvdlc0") && edid.as_bytes()[6].is_ascii_digit() && &edid[7..9] == "mq"
}

/// The quests a compiled script names: the quests in its reference list (SetStage,
/// StartQuest, a quest variable set or read). A unit without compiled data falls back on
/// its source, the Editor ID after a SetStage or StartQuest [observed: Honest Hearts' Jed
/// greeting, line 0x0100F195, starts NVDLC02MQ01 by its reference list; the source scan
/// alone left Jed out [design: a found bug].
fn unit_quests(data: &GameData, unit: &fnv_script::unit::ScriptUnit) -> Vec<FormId> {
    if unit.has_scda {
        return unit
            .refs
            .iter()
            .copied()
            .filter_map(|r| match r {
                fnv_script::unit::RefSlot::Form(f) if data.is_quest(FormId(f)) => Some(FormId(f)),
                _ => None,
            })
            .collect();
    }
    unit.source.as_deref().map(|src| quests_named(data, src)).unwrap_or_default()
}

/// The quests a script's source sets a stage of or starts (SetStage, StartQuest), by the
/// Editor ID after the call.
fn quests_named(data: &GameData, source: &str) -> Vec<FormId> {
    let low = source.to_ascii_lowercase();
    let mut out = Vec::new();
    for call in ["setstage", "startquest"] {
        for (i, _) in low.match_indices(call) {
            let rest = low[i + call.len()..].trim_start();
            let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            if let Some(q) = data.by_edid(&name) {
                out.push(q);
            }
        }
    }
    out
}

/// Every story quest's speakers ([`Game::story_npc`]).
fn story_speakers(data: &GameData) -> std::collections::HashMap<FormId, Vec<FormId>> {
    let mut out: std::collections::HashMap<FormId, Vec<FormId>> = std::collections::HashMap::new();
    for info in data.infos.values() {
        let mut quests: Vec<FormId> = info.quest.into_iter().filter(|q| story_quest(data, *q)).collect();
        for u in [info.begin, info.end].into_iter().flatten() {
            quests.extend(unit_quests(data, &data.unit(u).unit).into_iter().filter(|q| story_quest(data, *q)));
        }
        if quests.is_empty() {
            continue;
        }
        let Some(speaker) = info.speaker.or_else(|| crate::coverage::line_actor(data, info)) else { continue };
        let list = out.entry(speaker).or_default();
        for q in quests {
            if !list.contains(&q) {
                list.push(q);
            }
        }
    }
    out
}

/// The form-type code of a weapon (the casinos' and the Fort's weapon checks).
pub const WEAPON_TYPE: i32 = 40;

/// Whether a `RemoveAllTypedItems` type code is a weapon check's hand-over, the only kind
/// the guests answer with the host: weapons. Not -1 (everything: [`is_whole_gear_strip`]),
/// 0, nor another type (a mod's ammo or aid sorter).
pub fn is_typed_weapon_check(code: i32) -> bool {
    code == WEAPON_TYPE
}

/// A co-op guest at the host's checkpoint (observed: buckallobill, in game, FNV 1.4.0.525; `Game::coop_checked`):
/// a Strip casino's weapon check took the host's player's weapons into a container, all
/// but those in an exception list (the guard's dialogue result, `RemoveAllTypedItems`
/// with type 40), and the door that lets the player out gives them back (the container's
/// `RemoveAllItems player`) [observed: FalloutNV.esm INFO 0x0012793B / 0x0012793F and
/// the Gomorrah door script SCPT 0x00127959, script records, fnvtool script decompile]. The Fort's gate takes
/// them by several such calls (types 40 and 47, each with its own list) and gives them
/// back with RemoveAllTypedItems [observed: SCPT 0x00164763].
/// Guests follow the host's checkpoints and can also run a local weapon check
/// (the Tops, SCPT 0x001287E2), using the same per-container store.
impl Game<'_> {
    /// Other types in a local multi-part deposit do not satisfy a weapon check.
    pub fn coop_weapons_checked(&self, container: FormId) -> bool {
        self.coop_checked.contains_key(&container) && !self.coop_nonweapon_only.contains(&container)
    }

    /// Hand over this player's items of form type `code` (-1: all), but those in
    /// `except` (a form list), to checkpoint `container`; what it took, counted.
    pub fn coop_check_in(&mut self, container: FormId, code: i32, except: Option<FormId>) -> i32 {
        // A local checkpoint can take several types. Leave whole-gear strips (-1) alone.
        if code == 0 || (self.coop_guest && self.coop_skip_weapon_checks && code > 0) {
            return 0;
        }
        // A typed deposit in a story locker would be skipped by coop_weapon_holds
        // and could wait forever for a strip that never happened.
        if code > 0 && self.coop_guest && self.is_strip_container(container) {
            return 0;
        }
        let except = except.map(|l| crate::functions::refs::list_members(self, l)).unwrap_or_default();
        // In the checkpoint even with nothing to hand over (`Game::coop_checkpoint_of`).
        if is_typed_weapon_check(code) || code == -1 {
            self.coop_nonweapon_only.remove(&container);
        } else if !self.coop_checked.contains_key(&container) {
            self.coop_nonweapon_only.insert(container);
        }
        let start = self.coop_checked.entry(container).or_default().len();
        let forms = self.world.forms;
        let stacks: Vec<(FormId, i32)> = self.world.peek(FormId::PLAYER_REF).and_then(|s| s.inventory.as_ref()).map(|i| i.iter().collect()).unwrap_or_default();
        let mut took = 0;
        let carried = stacks.len();
        let (mut other_type, mut kept) = (0, 0);
        for (item, n) in stacks {
            if forms.item(item).is_none() {
                continue;
            }
            if self.world.effective_non_playable_biped(item) || except.contains(&item) || self.world.is_quest_item(item) {
                kept += 1;
                continue;
            }
            if code != -1 && forms.sig(item).as_ref().and_then(crate::functions::items::form_type_code) != Some(code) {
                other_type += 1;
                continue;
            }
            let Ok(inv) = self.world.inventory_mut(FormId::PLAYER_REF) else { continue };
            let groups = fnv_sim::inventory::unequipped(inv.take(item, n));
            let held = self.coop_checked.entry(container).or_default();
            for (extra, c) in groups {
                took += c;
                held.push((item, c, extra));
            }
        }
        if took > 0 {
            self.world.prune_equip_locks(FormId::PLAYER_REF);
            if self.coop_guest && !self.coop_story.is_empty() {
                self.coop_story.record_deposit(container, start, &self.coop_checked[&container]);
            }
        }
        tracing::info!("co-op: checkpoint {container}: {carried} stack(s) carried, {took} item(s) handed over (type {code}); {other_type} of another type, {kept} kept (excepted, quest or unplayable armour)");
        took
    }

    /// Give this player back everything every checkpoint holds of its; how many. Only for a
    /// real leave from a host's game (it left the lobby, or the link to the host is gone:
    /// nobody else will). Dead Money's whole-gear strip container is one of them: its own
    /// return is the host's story (SCPT 0x01013FB4), which a player that is no guest any more
    /// never plays, so what it holds comes back with the rest [design: a guest keeps its items
    /// when it leaves a host; they are missing only while it is in the add-on]. A solo load
    /// decides each strip by its own rule instead ([`Game::coop_check_out_on_solo_load`]).
    pub fn coop_check_out_all(&mut self) -> i32 {
        let all = self.coop_held_checkpoints();
        let back = self.coop_recover_checkpoints(all);
        self.coop_checkpoint_lent.clear();
        self.coop_loan_stacks.clear();
        self.coop_checkpoint_handed.clear();
        back
    }

    /// Recover checkpoints that this world cannot play the way out of, after a solo load
    /// has replayed the character's claimed quest stages. `keep_dead_money`: Dead Money's strip
    /// stays ([`Game::coop_strip_kept_on_solo_load`], which the caller asks, since a strip once
    /// kept stays until the bunker's own way out).
    pub fn coop_check_out_on_solo_load(&mut self, keep_dead_money: bool) -> i32 {
        let dead_money = self.coop_dead_money_strip();
        let mut lost = self.coop_held_checkpoints();
        lost.retain(|&c| if Some(c) == dead_money { !keep_dead_money } else { !self.coop_strip_held_on_solo_load(c) });
        self.coop_recover_checkpoints(lost)
    }

    fn coop_held_checkpoints(&self) -> BTreeSet<FormId> {
        self.coop_checked.keys().chain(self.coop_checkpoint_gear.keys()).copied().collect()
    }

    fn coop_recover_checkpoints(&mut self, containers: BTreeSet<FormId>) -> i32 {
        // The add-on's gear the host's story handed this player stays in the add-on: with the
        // host gone, nothing takes it off, so it goes before the items come back
        // (what the way out's NVDLC01MQ03 stage 100 and the story gear do for a guest that
        // stays) [design].
        let mut taken_off: Vec<String> = Vec::new();
        for container in &containers {
            self.coop_settle_grants(*container, false);
            for (item, n) in self.coop_checkpoint_gear.remove(container).unwrap_or_default() {
                self.coop_take_gear_back(item, n.max(1), true);
                self.coop_checkpoint_lent.remove(&item);
                self.coop_loan_stacks.remove(&item);
                taken_off.push(format!("{} x{}", self.data.name(item), n.max(1)));
            }
        }
        if !taken_off.is_empty() {
            tracing::info!("co-op: the add-on's gear taken off this player as it leaves: {} item(s): {}", taken_off.len(), taken_off.join(", "));
        }
        containers.into_iter().map(|c| self.coop_check_out(c)).sum()
    }

    /// Whether a solo load of a guest's save made inside the Sierra Madre keeps Dead Money's
    /// strip and the add-on's gear (the items come back at the way out): only when the
    /// character shared quest progress there (its claim ledger, `coop_joint::ClaimLedger`,
    /// has the bunker quest NVDLC01MQ01) and its own world is at that state now (NVDLC01MQ01
    /// stage 5 done, where the bunker takes the items and hands the collar; NVDLC01MQ03 stage
    /// 100, the way out, not done) [observed: DeadMoney.esm QUST 0x01000FBF and
    /// 0x01000FC1, SCPT 0x0100C59E, fnvtool script decompile, 2026-12-24]. Otherwise
    /// its own world has no way out to play, so the load returns the add-on's held items
    /// ([`Game::coop_check_out_on_solo_load`]) and nobody is soft-locked [design, owner 2026-12-09: strip kept on a solo load only with shared progression at that quest state, so nobody is soft-locked].
    pub fn coop_strip_kept_on_solo_load(&self) -> bool {
        let (Some(bunker), Some(way_out)) = (self.data.by_edid("NVDLC01MQ01"), self.data.by_edid("NVDLC01MQ03")) else { return false };
        let claims = &self.player.claims;
        let shared = claims.done.contains_key(&bunker) || claims.stages.contains_key(&bunker);
        let done = |q: FormId, stage: i32| self.quests.get(&q).is_some_and(|st| st.stages_done.contains(&stage));
        strip_kept_on_solo_load(shared, done(bunker, 5), done(way_out, 100))
    }

    /// Whether a solo load of a guest's save keeps what strip container `container` holds
    /// of this player: Hidden Valley's by [`Game::coop_hidden_valley_kept_on_solo_load`],
    /// Dead Money's by [`Game::coop_strip_kept_on_solo_load`], any other
    /// strip never, so nobody is soft-locked [design, owner 2026-12-09: strip kept on a solo
    /// load only with shared progression at that quest state, so nobody is soft-locked].
    pub fn coop_strip_held_on_solo_load(&self, container: FormId) -> bool {
        if self.data.by_edid("HVStripContainer") == Some(container) {
            return self.coop_hidden_valley_kept_on_solo_load();
        }
        self.data.by_edid("NVDLC01PlayerEquipmentContainerRef") == Some(container) && self.coop_strip_kept_on_solo_load()
    }

    /// Whether a solo load of a guest's save made in the Hidden Valley bunker after the
    /// Brotherhood took its gear keeps it held (it comes back when the player opens the
    /// bunker's strip container, as the base game's footlocker): only when the character
    /// shared quest progress there (its claim ledger has Still in the Dark, VMS55), its own
    /// world is at that state (VMS55 stage 1 or 2 done, set where the escort's box takes
    /// the gear) and that world can still open the container (HVStripContainer enabled,
    /// or VMS55 stage 10 not done yet: the deal's line sets that stage and enables it; the arrival
    /// script after the capture enables it too) [observed: FalloutNV.esm SCPT 0x0015E57A,
    /// INFO 0x000E2849, INFO 0x0016329B, SCPT 0x00176982, fnvtool script decompile, 2026-12-24].
    /// Otherwise it gives the gear back ([`hidden_valley_strip_kept_on_solo_load`]).
    pub fn coop_hidden_valley_kept_on_solo_load(&self) -> bool {
        let Some(quest) = self.data.by_edid("VMS55") else { return false };
        let claims = &self.player.claims;
        let shared = claims.done.contains_key(&quest) || claims.stages.contains_key(&quest);
        // A stage claimed in the host's world counts as reached here: the claims replay with
        // the load (`replay_claims`), so this world's own stage may not be set yet.
        let claimed = |stage: i32| claims.done.get(&quest).is_some_and(|d| d.contains(&stage)) || claims.stages.get(&quest).is_some_and(|v| v.iter().any(|c| c.stage == stage));
        let done = |stage: i32| claimed(stage) || self.quests.get(&quest).is_some_and(|st| st.stages_done.contains(&stage));
        let open = self.data.by_edid("HVStripContainer").and_then(|c| self.world.peek(c)).is_some_and(|s| s.enabled());
        // Replay skips ended quests, so a missing deal stage cannot open the locker later.
        let ended = self.quests.get(&quest).is_some_and(|s| s.completed || s.failed);
        hidden_valley_strip_kept_on_solo_load(shared, done(1) || done(2), done(10) || ended, open)
    }

    /// Whether `container` is one of the load order's whole-gear strip containers
    /// ([`strip_containers_of`]), Dead Money's among them.
    pub fn is_strip_container(&mut self, container: FormId) -> bool {
        let data = self.data;
        self.coop_dead_money_strip() == Some(container) || self.strip_containers.get_or_insert_with(|| strip_containers_of(data)).contains(&container)
    }

    /// The load order's whole-gear strip containers ([`strip_containers_of`]).
    pub fn coop_strip_containers(&mut self) -> BTreeSet<FormId> {
        let data = self.data;
        self.strip_containers.get_or_insert_with(|| strip_containers_of(data)).clone()
    }

    /// The strip containers whose story is a questline a guest can sit out, each with that
    /// quest's lines (Hidden Valley's VMS55): a guest that sits it out plays its own story there
    /// and is not stripped with the host [design]. Dead Money's is not one: its strip takes every
    /// guest beside the host, and one that shares nothing is lent the add-on's gear
    /// ([`Game::coop_checkpoint_lends`]).
    pub fn coop_strip_lines(&self) -> Vec<(FormId, crate::coop_questlines::Mask)> {
        [("HVStripContainer", "VMS55")]
            .into_iter()
            .filter_map(|(container, quest)| Some((self.data.by_edid(container)?, self.coop_questlines().lines_of(self.data.by_edid(quest)?))))
            .collect()
    }

    /// [design] The host may have sent the strip before our last change of settings.
    pub fn coop_accepts_strip(&self, to: FormId) -> bool {
        self.coop_dead_money_strip() == Some(to)
            || (self.player.quest_sync.on == Some(true)
                && self.coop_strip_lines().iter().all(|&(c, lines)| c != to || self.player.quest_sync.takes(Some(lines))))
    }

    /// The host's: whether its player's gear is in strip container `container` of the played
    /// `world`: this run saw it go in, or a loaded save stands past Hidden Valley's strip by its
    /// quest (VMS55 stage 1 or 2 done) with things in the container. Read from a save, it is
    /// recorded, so the container giving the host's back tells the guests. Any other container a
    /// save holds things in is not known for a strip: its guests get their own back rather than
    /// wait for nothing [design]. Not asked of Dead Money's, whose guests go by the host's story
    /// and place ([`Game::coop_strip_over`]).
    pub fn coop_host_stripped_in(&mut self, world: &fnv_sim::World<'_>, container: FormId) -> bool {
        if self.coop_checkpoint_holds.contains(&container) {
            return true;
        }
        let done = |stage: i32| self.data.by_edid("VMS55").and_then(|q| self.quests.get(&q)).is_some_and(|st| st.stages_done.contains(&stage));
        let at_strip = self.data.by_edid("HVStripContainer") == Some(container) && (done(1) || done(2));
        // A former guest can host a save whose strip is in its personal hold.
        let stripped = at_strip
            && (self.coop_checked.contains_key(&container) || world.peek(container).and_then(|s| s.inventory.as_ref()).is_some_and(|i| i.iter().any(|(_, n)| n > 0)));
        if stripped {
            self.coop_checkpoint_holds.insert(container);
        }
        stripped
    }

    /// Whether a real leave from a host's game keeps Dead Money's strip and the add-on's gear:
    /// the same rule as a solo load ([`Game::coop_strip_kept_on_solo_load`]), asked of the
    /// world the leaving save loads into. That is the character's own world with its claimed
    /// stages replayed ([`Game::replay_claims`]), so the claim ledger answers: it shared the
    /// bunker quest and claimed NVDLC01MQ01 stage 5 (where the bunker takes the items and
    /// hands the collar), and did not claim the way out (NVDLC01MQ03 stage 100). Its own
    /// world then stands at that quest state, and its story gives the items back at the way
    /// out, as in the base game. With no such claim its own world has no way out to play, so
    /// the leave gives everything back [design, owner 2026-12-09: strip kept on a solo load only with shared progression at that quest state, so nobody is soft-locked].
    /// The load asks again with the world it really has
    /// ([`Game::coop_strip_kept_on_solo_load`]): an own world already past the way out
    /// gives everything back there.
    pub fn coop_strip_kept_on_leave(&self) -> bool {
        let (Some(bunker), Some(way_out)) = (self.data.by_edid("NVDLC01MQ01"), self.data.by_edid("NVDLC01MQ03")) else { return false };
        let claims = &self.player.claims;
        let claimed = |q: FormId, stage: i32| {
            claims.done.get(&q).is_some_and(|done| done.contains(&stage)) || claims.stages.get(&q).is_some_and(|waiting| waiting.iter().any(|c| c.stage == stage))
        };
        let shared = claims.done.contains_key(&bunker) || claims.stages.contains_key(&bunker);
        strip_kept_on_solo_load(shared, claimed(bunker, 5), claimed(way_out, 100))
    }

    /// A real leave from a host's game (it left the lobby, or the link to the host is gone):
    /// what the checkpoints give this player back, and whether the strip stays. The weapon
    /// checks always give their own back. Dead Money's strip and the add-on's gear stay only
    /// under [`Game::coop_strip_kept_on_leave`]; otherwise everything comes back
    /// ([`Game::coop_check_out_all`]).
    pub fn coop_check_out_on_leave(&mut self) -> (i32, bool) {
        if !self.coop_strip_kept_on_leave() || self.coop_dead_money_hold().is_none() {
            return (self.coop_check_out_all(), false);
        }
        (self.coop_check_out_except_dead_money(), true)
    }

    /// Only Dead Money's own strip has a way out in the replayed bunker quest.
    /// A Hidden Valley hold must neither follow it to the Villa nor send the player there.
    pub fn coop_dead_money_hold(&self) -> Option<FormId> {
        self.coop_dead_money_strip().filter(|c| self.coop_checked.contains_key(c))
    }

    /// Return every other checkpoint on a leave with the bunker stage shared.
    pub fn coop_check_out_except_dead_money(&mut self) -> i32 {
        let mut due = self.coop_held_checkpoints();
        if let Some(kept) = self.coop_dead_money_hold() {
            due.remove(&kept);
        }
        self.coop_recover_checkpoints(due)
    }

    /// The checkpoints that hold this player's weapons: not the whole-gear strip
    /// containers ([`strip_containers_of`]), which give theirs back with the host's
    /// (or, in a game of its own, when the player opens the container or its story does).
    pub fn coop_weapon_holds(&mut self) -> Vec<FormId> {
        // Asked every frame, in solo too: the scripts are not scanned for a game that holds nothing.
        if self.coop_checked.is_empty() {
            return Vec::new();
        }
        let data = self.data;
        let strip = self.strip_containers.get_or_insert_with(|| strip_containers_of(data));
        self.coop_checked.keys().copied().filter(|c| !strip.contains(c)).collect()
    }

    /// After a load, say what this player has of its checkpoint's gear, and that its own items
    /// are held.
    fn coop_log_gear(&self, gear: &BTreeSet<FormId>) {
        let me = FormId::PLAYER_REF;
        let Some(inv) = self.world.peek(me).and_then(|s| s.inventory.as_ref()) else { return };
        let has: Vec<String> = gear
            .iter()
            .map(|&item| {
                let how = if self.world.equip_lock(me, item) == Some(fnv_sim::world::EquipLock::NoUnequip) {
                    " locked on"
                } else if inv.is_equipped(item) {
                    " worn"
                } else {
                    ""
                };
                format!("{} x{}{how}", self.data.name(item), inv.count(item))
            })
            .collect();
        let held: Vec<FormId> = self.coop_checked.values().flatten().map(|(item, ..)| *item).filter(|item| !gear.contains(item)).collect();
        let carried = held.iter().filter(|item| inv.count(**item) > 0).count();
        tracing::info!("co-op: this player's add-on gear after the load: {}; {} of its own stack(s) held, {carried} of them carried too", has.join(", "), held.len());
    }

    /// Whether this guest is stripped in the host's Dead Money, past the stage that hands the
    /// gear out and before the way out, and that gear was due [`GEAR_LATE`] ago.
    pub fn coop_gear_missing(&mut self) -> bool {
        self.coop_gear_missing_in_run(true, |_| true)
    }

    /// The engine keeps the previous story on screen during a host reload.
    /// Only stages sent by this run may start or stop the loan timer.
    pub fn coop_gear_missing_in_run(&mut self, all_heard: bool, heard: impl Fn(FormId) -> bool) -> bool {
        let done = |edid: &str, stage: i32| self.data.by_edid(edid).is_some_and(&heard) && self.coop_host_stage_done(edid, stage);
        // The way out's page can still be coming until the whole story came (`all_heard`).
        let inside = self.coop_guest
            && !self.coop_skip_weapon_checks
            && self.coop_dead_money_hold().is_some()
            && done("NVDLC01MQ01", BUNKER_STAGE)
            && (all_heard || self.data.by_edid("NVDLC01MQ03").is_some_and(&heard))
            && !done("NVDLC01MQ03", WAY_OUT_STAGE);
        if !inside {
            self.coop_gear_due = None;
            return false;
        }
        let now = self.time;
        now - *self.coop_gear_due.get_or_insert(now) >= GEAR_LATE
    }

    /// The container of Dead Money's strip that still holds this guest's items though the
    /// host's own strip is over: the host's way out was told while this guest was away, or it
    /// joined a host that has not been stripped. `host_at` is the host's cell or worldspace. In
    /// the add-on's own places the strip stands. Outside, it is over with the way out's stage
    /// done, or with the trap not sprung and the bunker's stage not done. The second is not for
    /// a guest whose own story is at the strip ([`Game::coop_strip_kept_on_leave`]): that story
    /// gives its items back at its own way out. `heard` says whether
    /// this run of the host's game sent that quest (what an earlier run sent does not count),
    /// `all_heard` whether its whole story came: until then a missing stage says nothing.
    /// [design, owner 2026-12-09: no soft locks]
    pub fn coop_strip_over(&mut self, host_at: FormId, all_heard: bool, heard: impl Fn(FormId) -> bool) -> Option<FormId> {
        if !self.coop_guest {
            return None;
        }
        let hold = self.coop_dead_money_hold()?;
        if host_at.0 >> 24 == hold.0 >> 24 {
            return None;
        }
        let (started, exited) = self.coop_host_strip_stages(heard);
        let over = exited || (all_heard && !started && !self.coop_strip_kept_on_leave());
        over.then_some(hold)
    }

    /// Whether this run of the host's story has shown the strip and the way out, respectively.
    fn coop_host_strip_stages(&self, heard: impl Fn(FormId) -> bool) -> (bool, bool) {
        let done = |edid: &str, stage: i32| self.data.by_edid(edid).is_some_and(&heard) && self.coop_host_stage_done(edid, stage);
        let started = done("NVDLC01MQ00", TRAP_STAGE) || done("NVDLC01MQ01", BUNKER_STAGE);
        (started, done("NVDLC01MQ03", WAY_OUT_STAGE))
    }

    /// Whether the host's story ([`Game::coop_host_story`]) has `stage` of the quest `edid` done.
    fn coop_host_stage_done(&self, edid: &str, stage: i32) -> bool {
        self.data.by_edid(edid).and_then(|q| self.coop_host_story.quests.get(&q)).is_some_and(|q| q.stage_done(stage))
    }

    /// Lend this guest what Dead Money's bunker stage hands out and it has not been handed
    /// ([`Game::coop_gear_missing`]). The host hands out once, as the stage is set. A guest that
    /// loads a save made between the strip and that stage, or that did the stage in its own
    /// game, stands in the Villa stripped and with nothing otherwise [design, owner 2026-12-09:
    /// no soft locks]. The list is the stage's own script's ([`stage_hand_outs_of`]). Once: what
    /// it was handed before does not come again.
    pub fn coop_lend_missing_gear(&mut self) {
        self.coop_lend_missing_gear_in_run(true, |_| true);
    }

    /// As above, restricted to the quests heard from the current host run.
    pub fn coop_lend_missing_gear_in_run(&mut self, all_heard: bool, heard: impl Fn(FormId) -> bool) {
        if !self.coop_gear_missing_in_run(all_heard, heard) {
            return;
        }
        self.coop_gear_due = Some(f64::INFINITY);
        let Some(bunker) = self.data.by_edid("NVDLC01MQ01") else { return };
        let mut lent: Vec<String> = Vec::new();
        for (item, count) in stage_hand_outs_of(self.data, bunker, BUNKER_STAGE) {
            let gift = crate::coop_rewards::Gift { batch: 0, item, count, quest: Some(bunker), stage: Some(BUNKER_STAGE) };
            if !self.coop_checkpoint_lends(&gift) || self.world.item_count(FormId::PLAYER_REF, item).unwrap_or(0) > 0 {
                continue;
            }
            match self.take_coop_gift_or_loan(&gift, &mut None, false, true) {
                Ok(0) => {}
                Ok(n) => lent.push(format!("{} x{n}", self.data.name(item))),
                Err(e) => tracing::warn!("co-op: the add-on's {} could not be lent: {e}", self.data.name(item)),
            }
        }
        if !lent.is_empty() {
            tracing::info!("co-op: this player is stripped in the add-on without its gear: lent {} item(s): {}", lent.len(), lent.join(", "));
        }
    }

    // [design] Charge spent units to the loan first. Reserve every other
    // grant of this form. Live unclaimed grants still have their own save undo.
    fn coop_settle_grants(&mut self, container: FormId, at_way_out: bool) {
        let Some(gear) = self.coop_checkpoint_gear.get(&container) else { return };
        let mut totals = BTreeMap::<FormId, i32>::new();
        for &(item, n) in gear {
            *totals.entry(item).or_default() += n;
        }
        for (item, total) in totals {
            // Full recovery takes every recorded collar below. Only the scripted
            // exit has a separate step to remove the granted one after a loan.
            if !at_way_out && self.data.by_edid("NVDLC01ExplosiveCollar") == Some(item) {
                continue;
            }
            let debt: i32 = self.coop_loan_stacks.get(&item).into_iter().flatten().sum();
            // On leave the whole grant is taken back below. At the way out even
            // a grant with no loan needs its save undo limited to what remains.
            if total <= debt || (debt == 0 && (!at_way_out || self.coop_checkpoint_lent.contains(&item))) {
                continue;
            }
            let reserve = total - debt;
            let have = self.world.item_count(FormId::PLAYER_REF, item).unwrap_or(0);
            let take = (have - reserve).clamp(0, debt);
            // [design] After exhausting the loan, spending reduces unearned
            // grants before earned ones, as on reload. Limit the later undo
            // before the locker puts the guest's own units back.
            let mut spent = (reserve - have).max(0);
            let claims = &self.player.claims;
            self.coop_story.hand_outs.retain_mut(|h| {
                if spent > 0 && h.item == item && h.kind == crate::coop_story::HandOutKind::Item
                    && h.quest.is_some_and(|q| q.0 >> 24 == container.0 >> 24)
                    && !crate::coop_uniques::hand_out_earned(claims, h)
                {
                    let used = spent.min(h.count);
                    spent -= used;
                    h.count -= used;
                    return h.count > 0;
                }
                true
            });
            if debt == 0 {
                continue;
            }
            if take > 0 {
                self.coop_take_gear_back(item, take, false);
            } else {
                // Only the grant remains. It must stop following the host too.
                self.coop_release_grant(item);
            }
            if let Some(gear) = self.coop_checkpoint_gear.get_mut(&container) {
                gear.retain(|(id, _)| *id != item);
            }
            self.coop_checkpoint_lent.remove(&item);
            self.coop_loan_stacks.remove(&item);
        }
    }

    /// `count` of an add-on checkpoint's gear goes from this player, off and unlocked, before
    /// the checkpoint gives its own items back.
    fn coop_take_gear_back(&mut self, item: FormId, count: i32, recorded: bool) {
        let me = FormId::PLAYER_REF;
        self.coop_story_gear.remove(&item);
        self.coop_hand_outs_new.remove(&item);
        self.coop_hand_outs_locked.remove(&item);
        let _ = self.world.lock_equip(me, item, None);
        let _ = self.world.unequip(me, item);
        let _ = self.world.remove_item(me, item, count);
        if recorded {
            self.coop_story.forget_hand_out(item, count);
        }
    }

    /// Give this player back what checkpoint `container` holds of its; how many. The
    /// checkpoint's gear it was handed meanwhile goes first ([`Game::coop_checkpoint_of`]).
    pub fn coop_check_out(&mut self, container: FormId) -> i32 {
        self.coop_settle_grants(container, true);
        self.coop_finish_check_out(container)
    }

    fn coop_release_grant(&mut self, item: FormId) {
        // A delayed worn list must not equip or relock a released grant.
        self.coop_hand_outs_new.remove(&item);
        self.coop_hand_outs_locked.remove(&item);
        if self.coop_story_gear.remove(&item).is_some() || self.coop_guest {
            let _ = self.world.lock_equip(FormId::PLAYER_REF, item, None);
        }
    }

    fn coop_finish_check_out(&mut self, container: FormId) -> i32 {
        let me = FormId::PLAYER_REF;
        // What the checkpoint's story handed this player and the host's story did not take
        // back is its own now, as the original leaves it with the host.
        let gear = self.coop_checkpoint_gear.remove(&container).unwrap_or_default();
        for &(item, n) in &gear {
            // Only lent: this player does not share the quest that handed it out.
            let borrowed = match self.coop_loan_stacks.get_mut(&item) {
                Some(stacks) => stacks.iter().position(|&size| size == n).map(|i| stacks.swap_remove(i)).is_some(),
                // A save predating the stack counts only marked whole forms.
                None => self.coop_checkpoint_lent.contains(&item),
            };
            if borrowed {
                self.coop_take_gear_back(item, n.max(1), !self.coop_loan_stacks.contains_key(&item));
                tracing::info!("co-op: the add-on's gear taken back: {} x{}: the checkpoint {container} gives this player's items back", self.data.name(item), n.max(1));
                continue;
            }
            self.coop_release_grant(item);
            if self.world.item_count(me, item).unwrap_or(0) > 0 {
                tracing::info!("co-op: {} is this player's now: the checkpoint {container} gives its items back", self.data.name(item));
            }
        }
        for (item, _) in &gear {
            self.coop_checkpoint_lent.remove(item);
            self.coop_loan_stacks.remove(item);
        }
        // Receipts are shared by plugin. A different locker can return first.
        let plugin = container.0 >> 24;
        if !self.coop_checkpoint_gear.keys().any(|c| c.0 >> 24 == plugin) {
            self.coop_checkpoint_handed.retain(|(_, quest, _)| quest.0 >> 24 != plugin);
        }
        self.coop_nonweapon_only.remove(&container);
        self.coop_story.deposits.retain(|d| d.container != container);
        let Some(held) = self.coop_checked.remove(&container) else { return 0 };
        self.coop_return_stacks(&held)
    }

    pub(crate) fn coop_restore_checkpoints(&mut self, save: &crate::game::GameSnapshot) {
        self.coop_return_stacks(&save.coop_pending_returns);
        for (&container, stacks) in &save.coop_checked {
            // Older saves kept rejected stacks in the locker. An empty check still
            // counts, and a story strip can have gear due even with no usable items.
            if !stacks.is_empty() && stacks.iter().all(|&(item, n, _)| n <= 0 || self.world.resolve_item(item).is_none())
                && !save.coop_checkpoint_gear.contains_key(&container) && !self.is_strip_container(container)
            {
                self.coop_pending_returns.extend_from_slice(stacks);
            } else {
                self.coop_checked.insert(container, stacks.clone());
            }
        }
    }

    fn coop_return_stacks(&mut self, stacks: &[(FormId, i32, fnv_sim::inventory::Extra)]) -> i32 {
        let mut gave = 0;
        for &(item, c, extra) in stacks {
            if self.world.add_item_extra(FormId::PLAYER_REF, item, c, extra).is_ok() {
                gave += c;
            } else {
                self.coop_pending_returns.push((item, c, extra));
            }
        }
        gave
    }

    /// The container Dead Money's bunker strips the player into and its way out gives back
    /// from [observed: DeadMoney.esm SCPT 0x0100C59E and 0x01013FB4,
    /// fnvtool script decompile, 2026-12-24].
    pub fn coop_dead_money_strip(&self) -> Option<FormId> {
        self.data.by_edid("NVDLC01PlayerEquipmentContainerRef")
    }

    /// A guest at a checkpoint's own way out ([`Game::coop_check_out`]). At Dead Money's the
    /// collar goes first: the host's quest script takes the host's before the gear comes back
    /// (NVDLC01MQ03 stage 100 [observed: DeadMoney.esm QUST 0x01000FC1,
    /// fnvtool script decompile, 2026-12-24]), and nothing runs
    /// that script for a guest. A guest that holds nothing there keeps what it has.
    pub fn coop_check_out_at_way_out(&mut self, container: FormId) -> i32 {
        // Settle a mixed loan first so only its granted collar remains. A pure
        // loan stays marked for the ordinary return below.
        self.coop_settle_grants(container, true);
        if self.coop_checked.contains_key(&container) && self.coop_dead_money_strip() == Some(container) {
            if let Some(collar) = self.data.by_edid("NVDLC01ExplosiveCollar") {
                if !self.coop_checkpoint_lent.contains(&collar) {
                    self.coop_take_gear_back(collar, 1, true);
                }
                self.coop_story_kept.remove(&collar);
            }
        }
        self.coop_finish_check_out(container)
    }
}

/// Where an add-on checkpoint's gear may go [design: guests
/// were seen in Dead Money's gear].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointGear {
    /// Not an add-on checkpoint's: it goes anywhere.
    Free,
    /// The checkpoint of this container holds this player's items now: it goes, and is
    /// taken away again when the checkpoint gives them back.
    In(FormId),
    /// An add-on checkpoint's, and this player's items are not in it: it does not go.
    Out,
}

/// [`Game::coop_strip_kept_on_solo_load`] (pure): the strip stays only with shared progression
/// in the add-on and the own world between the bunker and the way out.
pub fn strip_kept_on_solo_load(shared: bool, bunker_done: bool, way_out_done: bool) -> bool {
    shared && bunker_done && !way_out_done
}

/// [`Game::coop_hidden_valley_kept_on_solo_load`] (pure): the strip stays only with shared
/// progression in Still in the Dark, the own world past the strip, and the strip container
/// open to it now or later (the deal still ahead).
pub fn hidden_valley_strip_kept_on_solo_load(shared: bool, stripped: bool, deal_done: bool, container_enabled: bool) -> bool {
    shared && stripped && (container_enabled || !deal_done)
}

/// Whether a checkpoint's type code is a whole-gear strip (`RemoveAllItems`: -1, everything).
pub fn is_whole_gear_strip(code: i32) -> bool {
    code == -1
}

/// The containers the load order's scripts put the player's whole inventory in: a
/// `player.RemoveAllItems <container>` call (Dead Money's bunker, SCPT 0x0100C59E into
/// NVDLC01PlayerEquipmentContainerRef 0x0100EFCC; FalloutNV.esm SCPT 0x0015E57A and INFO
/// 0x000E2849 into 0x000E3669) [observed: the ESM's script records, fnvtool script decompile].
pub fn strip_containers_of(data: &GameData) -> BTreeSet<FormId> {
    use fnv_script::ir::{Arg, Stmt};
    use fnv_script::unit::RefSlot;
    let remove_all = data.table.by_name("RemoveAllItems");
    // The local bunker path also recognises this locker without a literal script target.
    let mut out = BTreeSet::new();
    out.extend(data.by_edid("NVDLC01PlayerEquipmentContainerRef"));
    for c in &data.units {
        c.program.walk(&mut |s| {
            let Stmt::Call { call } = s else { return };
            if Some(call.opcode) != remove_all || !matches!(call.on.and_then(|r| c.unit.slot(r)), Some(RefSlot::Form(f)) if f == FormId::PLAYER_REF.0) {
                return;
            }
            if let Some(Arg::Ref(r)) = call.args.first() {
                if let Some(RefSlot::Form(f)) = c.unit.slot(*r) {
                    out.insert(FormId(f));
                }
            }
        });
    }
    out
}

/// What the result scripts of `stage` of `quest` add to the player: each `player.AddItem` (or
/// AddItemHealthPercent) line's item and count, in order. The lines' conditions are not read.
pub fn stage_hand_outs_of(data: &GameData, quest: FormId, stage: i32) -> Vec<(FormId, i32)> {
    let adds = [data.table.by_name("AddItem"), data.table.by_name("AddItemHealthPercent")];
    let mut out = Vec::new();
    let entries = data.quests.get(&quest).and_then(|q| q.stages.get(&stage)).into_iter().flatten();
    for c in entries.filter_map(|e| e.unit).map(|u| &data.units[u]) {
        c.program.walk(&mut |s| {
            let Stmt::Call { call } = s else { return };
            if !adds.contains(&Some(call.opcode)) || !matches!(call.on.and_then(|r| c.unit.slot(r)), Some(RefSlot::Form(f)) if f == FormId::PLAYER_REF.0) {
                return;
            }
            if let (Some(Arg::Ref(r)), Some(Arg::Int(count))) = (call.args.first(), call.args.get(1)) {
                if let Some(RefSlot::Form(f)) = c.unit.slot(*r) {
                    out.push((FormId(f), *count));
                }
            }
        });
    }
    out
}

/// One weapon check in the data: a script result that puts the player's items of a form type
/// into a container (`player.RemoveAllTypedItems <container> .. <type> <exception list>`),
/// as the Strip casinos' guards do. `parts` are its calls in source order: calls of one type
/// are alternatives (the list picked when the player's Sneak is high first, the other list
/// last), calls of
/// different types all apply [hypothesis: read from the load order's scripts by
/// `weapon_checks_of`, not checked in play; docs/spec-notes/coop-weapon-check.md].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeaponCheck {
    pub container: FormId,
    pub parts: Vec<(i32, Option<FormId>)>,
}

impl WeaponCheck {
    /// What a player hands over: per type the first alternative with high Sneak, else the last.
    pub fn plan(&self, high_sneak: bool) -> Vec<(i32, Option<FormId>)> {
        let mut codes: Vec<i32> = Vec::new();
        for (c, _) in &self.parts {
            if !codes.contains(c) {
                codes.push(*c);
            }
        }
        codes
            .into_iter()
            .filter_map(|code| {
                let mut alts = self.parts.iter().filter(|(c, _)| *c == code);
                if high_sneak { alts.next() } else { alts.next_back() }.copied()
            })
            .collect()
    }
}

/// Every weapon check the load order's scripts make on the player ([`WeaponCheck`]), by container.
/// Not into a whole-gear strip's container ([`strip_containers_of`]): Dead Money's lost ending
/// puts weapons into the bunker's [observed: DeadMoney.esm SCPT 0x01001D1D,
/// fnvtool script decompile, 2026-12-24],
/// and a guest disarmed for it at the bunker's door would count as stripped with the rest of
/// its gear still on it.
pub fn weapon_checks_of(data: &GameData) -> Vec<WeaponCheck> {
    use fnv_script::ir::Stmt;
    let typed = data.table.by_name("RemoveAllTypedItems");
    let strips = strip_containers_of(data);
    let mut out: Vec<WeaponCheck> = Vec::new();
    for c in &data.units {
        let mut calls: Vec<(FormId, i32, Option<FormId>)> = Vec::new();
        c.program.walk(&mut |s| {
            let Stmt::Call { call } = s else { return };
            if Some(call.opcode) != typed || !matches!(call.on.and_then(|r| c.unit.slot(r)), Some(RefSlot::Form(f)) if f == FormId::PLAYER_REF.0) {
                return;
            }
            let form = |a: Option<&Arg>| match a {
                Some(Arg::Ref(r)) => match c.unit.slot(*r) {
                    Some(RefSlot::Form(f)) if f != 0 => Some(FormId(f)),
                    _ => None,
                },
                _ => None,
            };
            let num = |a: Option<&Arg>| match a {
                Some(Arg::Int(i)) => Some(*i),
                Some(Arg::Float(f)) => Some(*f as i32),
                _ => None,
            };
            // Weapons only (type 40): the casinos' check; a mod's sorting of other types into a container is not one.
            if let (Some(container), Some(code @ 40)) = (form(call.args.first()), num(call.args.get(3))) {
                if !strips.contains(&container) {
                    calls.push((container, code, form(call.args.get(4))));
                }
            }
        });
        for (container, ..) in calls.clone() {
            let parts: Vec<(i32, Option<FormId>)> = calls.iter().filter(|c| c.0 == container).map(|c| (c.1, c.2)).collect();
            let check = WeaponCheck { container, parts };
            if !out.contains(&check) {
                out.push(check);
            }
        }
    }
    one_check_per_container(out)
}

/// One check per container. Scripts that hand over to one container are one place's ways in,
/// and a guest has no dialogue to pick one with. The Ultra-Luxe's greeter offers two
/// (INFO 0x001602F5 keeps some weapons, INFO 0x001602F6 none; scripts 0x00165689
/// and 0x00165687, one locker) [observed: the ESM's records], and the keeping offer is there
/// whenever the player has weapons it keeps [observed: its conditions]. A player with none has
/// nothing to keep, so the keeping script hands over the same as the plain one. So the
/// check that carries exception lists stands for the container, and the plain one is dropped
/// [design]. Among equals the first stays.
pub fn one_check_per_container(checks: Vec<WeaponCheck>) -> Vec<WeaponCheck> {
    let lists = |c: &WeaponCheck| c.parts.iter().filter(|(_, except)| except.is_some()).count();
    let mut out: Vec<WeaponCheck> = Vec::new();
    for check in checks {
        match out.iter().position(|o| o.container == check.container) {
            Some(i) if lists(&check) > lists(&out[i]) => out[i] = check,
            Some(_) => {}
            None => out.push(check),
        }
    }
    out
}

/// Whether the host's player counts as checked at a weapon check's container: `recorded`,
/// this run saw the check put its items there and not give them back
/// ([`Game::coop_checkpoint_holds`]); `held`, what the container holds now, each stack's form
/// type code ([`crate::functions::items::form_type_code`]) and count. A run started by loading
/// a save has no record: the save's world says it, a container that holds weapons holds the
/// host's (the check's container takes nothing else, and the door out empties it).
pub fn host_checked_at(recorded: bool, held: impl IntoIterator<Item = (Option<i32>, i32)>) -> bool {
    recorded || held.into_iter().any(|(code, n)| n > 0 && code == Some(WEAPON_TYPE))
}

/// What `container` holds in `world`: each stack's form type code and count.
fn held_stacks(world: &fnv_sim::World<'_>, container: FormId) -> Vec<(Option<i32>, i32)> {
    let forms = world.forms;
    world
        .peek(container)
        .and_then(|s| s.inventory.as_ref())
        .map(|i| i.iter().map(|(item, n)| (forms.sig(item).as_ref().and_then(crate::functions::items::form_type_code), n)).collect())
        .unwrap_or_default()
}

impl Game<'_> {
    /// The host's: whether its player handed over its weapons at checkpoint `container` and
    /// has not got them back ([`host_checked_at`]). A hold read from the container alone (a
    /// loaded save's) is recorded, so the door out tells the guests of its give-back as after
    /// a check this run saw.
    pub fn coop_host_checked(&mut self, container: FormId) -> bool {
        let held = held_stacks(&self.world, container);
        self.coop_host_checked_held(container, held)
    }

    /// [`Game::coop_host_checked`] read from `world`, the played world, when this game's own
    /// world is not in place (the engine's systems hold the played world apart from the
    /// script runtime's game and swap it in only for a script's run).
    pub fn coop_host_checked_in(&mut self, world: &fnv_sim::World<'_>, container: FormId) -> bool {
        let held = held_stacks(world, container);
        self.coop_host_checked_held(container, held)
    }

    fn coop_host_checked_held(&mut self, container: FormId, held: Vec<(Option<i32>, i32)>) -> bool {
        let recorded = self.coop_checkpoint_holds.contains(&container);
        let checked = host_checked_at(recorded, held);
        if checked && !recorded {
            self.coop_checkpoint_holds.insert(container);
        }
        checked
    }

    /// This player's own hand-over for `check` (its Sneak picks the exception list): how many
    /// items it handed over.
    pub fn coop_weapon_check_in(&mut self, check: &WeaponCheck) -> i32 {
        let high = crate::functions::actor::actor_value(self, FormId::PLAYER_REF, crate::actor_values::SNEAK).unwrap_or(0.0) >= 50.0;
        check.plan(high).into_iter().map(|(code, except)| self.coop_check_in(check.container, code, except)).sum()
    }
}

/// An add-on whose story takes the player's whole inventory into a container (Dead
/// Money's Sierra Madre) owns the gear its story hands out there: its quests' hand-outs
/// and the story gear of its own forms (the collar, the jumpsuit, the holorifle and its
/// cells, QUST 0x01000FBF stage 5) [design]. In the original that gear is the
/// player's from the bunker on, where the player's own items are taken (SCPT
/// 0x0100C59E), to the way out, where NVDLC01MQ03 stage 100 takes the collar and the
/// container gives the player's items back (SCPT 0x01013FB4) [observed: the ESM's script
/// records, fnvtool script decompile]; nothing else on the way out takes the jumpsuit, the holorifle, the cells
/// or the Sierra Madre chips (0x01011236; only dialogue lines that exchange chips take
/// them) [observed: the same]. So a co-op guest gets that gear only while that
/// checkpoint holds its own items (`Game::coop_check_in`), loses what the
/// host's story takes off inside (the collar), and keeps the rest as its own when the
/// checkpoint gives its items back, as the host does [design: the
/// original wins]. A guest that joins later, or a host that set the stage outside (a
/// console `SetStage NVDLC01MQ01 5` in Goodsprings), hands it to no guest.
/// The base game's own such container (0x000E3669) makes no gear of its quests.
impl Game<'_> {
    /// Where `form` (a hand-out's quest, or an item of the host's story gear) may go on
    /// this player ([`CheckpointGear`]).
    pub fn coop_checkpoint_of(&mut self, form: FormId) -> CheckpointGear {
        let data = self.data;
        let plugin = form.0 >> 24;
        if plugin == 0 || form.0 >= 0xFF00_0000 {
            return CheckpointGear::Free;
        }
        let strip = self.strip_containers.get_or_insert_with(|| strip_containers_of(data));
        if !strip.iter().any(|c| c.0 >> 24 == plugin) {
            return CheckpointGear::Free;
        }
        match self.coop_checked.keys().find(|c| c.0 >> 24 == plugin && strip.contains(c)) {
            Some(c) => CheckpointGear::In(*c),
            None => CheckpointGear::Out,
        }
    }

    /// Whether this guest is lent `gift` though it does not share the quest: an item of an
    /// add-on's quest while that add-on's checkpoint holds this guest's own, which is the gear
    /// a guest that shares it is given there ([`Game::coop_checkpoint_of`]). A note or a
    /// Caravan card is no gear and could not be taken back at the way out [design: a guest
    /// stripped with the host must not stand in the add-on with nothing].
    pub fn coop_checkpoint_lends(&mut self, gift: &crate::coop_rewards::Gift) -> bool {
        use fnv_sim::forms::ItemKind;
        let Some(quest) = gift.quest else { return false };
        let kind = self.world.forms.item(gift.item).map(|i| i.kind);
        !matches!(kind, None | Some(ItemKind::Note | ItemKind::CaravanCard))
            && !self.data.caravan_cards.contains_key(&gift.item)
            && matches!(self.coop_checkpoint_of(quest), CheckpointGear::In(_))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_solo_load_with_shared_progression_at_the_add_ons_state_keeps_the_strip() {
        assert!(super::strip_kept_on_solo_load(true, true, false));
    }

    #[test]
    fn a_solo_load_in_hidden_valley_keeps_the_strip_only_with_shared_progression_and_a_way_to_the_gear() {
        use super::hidden_valley_strip_kept_on_solo_load as kept;
        assert!(kept(true, true, false, false), "shared, stripped, the deal (which opens the container) still ahead");
        assert!(kept(true, true, true, true), "shared, past the deal, the container open");
        assert!(!kept(false, true, false, true), "no shared progression: its own world never stripped it");
        assert!(!kept(true, false, false, true), "shared, but its own world is not past the strip");
        assert!(!kept(true, true, true, false), "past the deal with the container shut: no way to the gear");
    }

    #[test]
    fn only_remove_all_items_is_a_whole_gear_strip() {
        assert!(super::is_whole_gear_strip(-1));
        assert!(!super::is_whole_gear_strip(40));
        assert!(!super::is_whole_gear_strip(0));
    }

    #[test]
    fn a_solo_load_without_shared_progression_gives_everything_back() {
        assert!(!super::strip_kept_on_solo_load(false, true, false), "its own world went through the bunker on its own: no claims");
        assert!(!super::strip_kept_on_solo_load(false, false, false));
    }

    #[test]
    fn a_solo_load_whose_own_world_is_not_at_that_state_gives_everything_back() {
        assert!(!super::strip_kept_on_solo_load(true, false, false), "shared, but its own world never reached the bunker");
        assert!(!super::strip_kept_on_solo_load(true, true, true), "shared, but its own world is past the way out");
    }

    /// #6942: a vendor whose trade topic is learned only by AddTopic (Cliff Briscoe's
    /// shape: a top-level question adds a topic, which adds the trade topic) is reached by
    /// a guest through both; a line that adds the trade topic but runs a script, or leads
    /// nowhere, is not offered.
    #[test]
    fn a_guest_reaches_a_trade_learned_by_added_topics() {
        use super::{lines_leading_to, GuestLink};
        use fnv_sim::FormId;
        let (ask, guns, store, other) = (FormId(0x10), FormId(0x11), FormId(0x12), FormId(0x13));
        let (ask_line, guns_line, store_line, scripted, idle, picked) = (FormId(0x20), FormId(0x21), FormId(0x22), FormId(0x23), FormId(0x24), FormId(0x25));
        let link = |info, topic, choices: &'static [FormId], adds: &'static [FormId], quiet| GuestLink { info, topic: Some(topic), choices, adds, quiet, story: false };
        const STORE: &[FormId] = &[FormId(0x12)];
        const GUNS: &[FormId] = &[FormId(0x11)];
        let links = vec![
            link(ask_line, ask, &[], GUNS, true),
            link(guns_line, guns, &[], STORE, true),
            link(store_line, store, &[], &[], false),
            // Adds the trade topic, but its script may move the story: the host's.
            link(scripted, other, &[], STORE, false),
            // Leads nowhere.
            link(idle, other, &[], &[], true),
            // Offers the trade as a choice: a guest's, script or not (as before).
            link(picked, other, STORE, &[], false),
            // Offers the trade as a choice, but its script names a quest (Old Lady Gibson's
            // greeting sets vDialogueEDE stage 10): the host's.
            GuestLink { story: true, ..link(FormId(0x26), other, STORE, &[], false) },
        ];
        let out = lines_leading_to([store_line].into_iter().collect(), links);
        assert_eq!(out, [ask_line, guns_line, store_line, picked].into_iter().collect());
    }

    /// #6942 review: only a result script with no statement counts as quiet; one that
    /// does anything (here a lone statement, as a script that only sets a quest variable
    /// would be) stays the host's.
    #[test]
    fn only_an_empty_result_script_is_quiet() {
        use crate::data::Compiled;
        use fnv_script::{Program, ScriptKind, ScriptUnit, Stmt, UnitOwner};
        let compiled = |top: Vec<Stmt>| {
            let unit = ScriptUnit {
                plugin: "Test.esp".into(),
                owner: UnitOwner::Info { form: 0x20, end: false },
                kind: ScriptKind::Object,
                header: Default::default(),
                variables: Vec::new(),
                refs: Vec::new(),
                has_scda: true,
                bytes: Vec::new(),
                source: None,
            };
            Compiled::new(unit, Program { script_name: false, blocks: Vec::new(), top }, 0)
        };
        assert!(super::says_nothing(&compiled(Vec::new())));
        assert!(!super::says_nothing(&compiled(vec![Stmt::Return])));
    }

    /// A host that loads a save starts a new run with no record of its checks: the save's
    /// world says whether its player is disarmed at a container.
    #[test]
    fn the_host_counts_as_checked_by_this_runs_record_or_by_the_weapons_the_container_holds() {
        use super::{host_checked_at, WEAPON_TYPE};
        // This run saw the check: checked, even with nothing to hand over.
        assert!(host_checked_at(true, []));
        // A save loaded with the host inside and disarmed: its weapons are in the container.
        assert!(host_checked_at(false, [(Some(47), 30), (Some(WEAPON_TYPE), 1)]));
        // A save loaded with the host outside, or inside and never checked: the container
        // holds no weapon (nothing, other things, or a stack taken out again).
        assert!(!host_checked_at(false, []));
        assert!(!host_checked_at(false, [(Some(47), 30), (None, 1), (Some(WEAPON_TYPE), 0)]));
    }

    #[test]
    fn only_a_typed_hand_over_is_a_weapon_check_not_the_whole_gear_strip() {
        assert!(super::is_typed_weapon_check(40));
        assert!(!super::is_typed_weapon_check(47), "a mod's ammo sorter is no weapon check");
        assert!(!super::is_typed_weapon_check(-1), "Dead Money's RemoveAllItems");
        assert!(!super::is_typed_weapon_check(0));
    }

    #[test]
    fn a_container_with_two_scripts_is_one_check_that_keeps_the_exempt_weapons() {
        use super::{one_check_per_container, WeaponCheck};
        use fnv_sim::FormId;
        let (locker, other) = (FormId(1), FormId(9));
        let (improved, holdout) = (Some(FormId(2)), Some(FormId(3)));
        // The Ultra-Luxe's two frisk scripts (0x00165687, 0x00165689) hand over to one locker: the
        // plain one takes every weapon, the holdout one all but its Sneak-picked list.
        let plain = WeaponCheck { container: locker, parts: vec![(40, None)] };
        let keeping = WeaponCheck { container: locker, parts: vec![(40, improved), (40, holdout)] };
        let elsewhere = WeaponCheck { container: other, parts: vec![(40, None)] };
        for order in [vec![plain.clone(), keeping.clone(), elsewhere.clone()], vec![keeping.clone(), plain.clone(), elsewhere.clone()]] {
            let one = one_check_per_container(order);
            assert_eq!(one.iter().filter(|c| c.container == locker).count(), 1, "one check at the locker");
            let at = one.iter().find(|c| c.container == locker).unwrap();
            assert_eq!(at.plan(true), vec![(40, improved)], "a high Sneak keeps the improved list's weapons");
            assert_eq!(at.plan(false), vec![(40, holdout)]);
            assert!(one.contains(&elsewhere), "another container's check stays");
        }
    }

    #[test]
    fn a_weapon_check_hands_over_the_list_its_sneak_picks_per_type() {
        use super::WeaponCheck;
        use fnv_sim::FormId;
        let c = FormId(1);
        let (a, b) = (Some(FormId(2)), Some(FormId(3)));
        // Made-up forms (the test needs no data): two alternatives of one type.
        let gate = WeaponCheck { container: c, parts: vec![(40, a), (40, b)] };
        assert_eq!(gate.plan(true), vec![(40, a)]);
        assert_eq!(gate.plan(false), vec![(40, b)]);
        // Different types all apply.
        let fort = WeaponCheck { container: c, parts: vec![(40, None), (47, None)] };
        assert_eq!(fort.plan(false), vec![(40, None), (47, None)]);
    }

    #[test]
    fn the_hosts_stages_done_are_read_from_what_came() {
        use super::{HostQuestState, HOST_STAGES_DONE};
        let few = HostQuestState {
            stage: 20,
            running: true,
            ended: false,
            done: vec![10, 20],
            ..Default::default()
        };
        assert!(few.stage_done(10) && few.stage_done(20));
        assert!(!few.stage_done(5) && !few.stage_done(30));
        // A quest of more stages than came: the ones below the lowest carried were done.
        let many = HostQuestState { stage: 400, running: true, ended: false, done: (0..HOST_STAGES_DONE as i32).map(|i| 100 + 10 * i).collect(), ..Default::default() };
        assert!(many.stage_done(50));
        assert!(many.stage_done(110));
        assert!(!many.stage_done(105));
    }
}
